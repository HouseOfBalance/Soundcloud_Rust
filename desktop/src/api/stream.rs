use std::collections::HashMap;
use std::time::Duration;

use futures_util::{stream::FuturesOrdered, StreamExt};
use reqwest::header::{AUTHORIZATION, CONTENT_RANGE, CONTENT_TYPE, RANGE};
use reqwest::{Client, Method, StatusCode};
use serde::Deserialize;
use url::Url;

use crate::api::hls_crypto::{
    decrypt_aes128_cbc_pkcs7_in_place, parse_ext_x_key, patch_fmp4_init_duration_in_place,
    resolve_master_m3u8_variant, sanitize_fmp4_media_segment_in_place,
    sanitize_hls_mp3_segment_in_place, segment_iv, unwrap_mpeg_ts_audio_in_place,
    ExpandedAes128Key, HlsKeyDirective,
};
use crate::api::oauth_stream::try_stream_oauth_endpoint;
use crate::api::{append_client_id, read_response_bytes_capped, SoundCloudClient, SC_API_V2};
use crate::models::StreamQuality;

const HLS_MAX_PENDING_SEGMENTS: usize = 3;
const HLS_PREFETCH_SECS: f64 = 12.0;
const HLS_MAX_MANIFEST_BYTES: usize = 1024 * 1024;
const HLS_MAX_SEGMENT_BYTES: usize = 4 * 1024 * 1024;
const HLS_MAX_SEGMENT_SECS: f64 = 86_400.0;
const HLS_FETCH_TIMEOUT: Duration = Duration::from_secs(8);
const HLS_RETRY_DELAYS_MS: [u64; 2] = [150, 450];
const MIN_FULL_MP3_PREVIEW_THRESHOLD_BYTES: u64 = 560_000;
const BLOCKING_TRANSFORM_THRESHOLD_BYTES: usize = 32 * 1024;

/// Receives streaming download bytes sequentially so audio can be written directly
/// to disk with zero whole-track RAM buffering.
pub trait StreamSink: Send + Sync {
    fn on_start(&self, total_bytes: u64);
    fn on_stream_origin(&self, _start_secs: f64, _complete_from_zero: bool) {}
    fn on_resolved_duration(&self, _duration_secs: f64) {}
    fn on_preview_mode(&self, _duration_secs: f64) {}
    fn on_reset(&self) -> Result<(), String>;
    fn on_chunk(&self, bytes: &[u8]) -> Result<(), String>;
}

#[derive(Debug, Clone, Deserialize)]
pub struct TranscodingFormat {
    pub protocol: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Transcoding {
    pub url: String,
    pub preset: Option<String>,
    pub quality: Option<String>,
    pub snipped: Option<bool>,
    pub format: Option<TranscodingFormat>,
}

#[derive(Debug, Deserialize)]
struct TrackMedia {
    transcodings: Option<Vec<Transcoding>>,
}

#[derive(Debug, Deserialize)]
struct ResolvedTrackDto {
    title: Option<String>,
    duration: Option<u64>,
    full_duration: Option<u64>,
    policy: Option<String>,
    monetization_model: Option<String>,
    media: Option<TrackMedia>,
    track_authorization: Option<String>,
    publisher_metadata: Option<crate::api::catalog::RawPublisherMetaDto>,
    user: Option<crate::api::catalog::RawUserDto>,
}

#[derive(Debug, Deserialize)]
struct TranscodingResolveResponse {
    url: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HlsSegment {
    pub url: String,
    pub seq: u64,
    pub start_secs: f64,
    pub duration_secs: f64,
    pub key: HlsKeyDirective,
}

#[derive(Debug, Clone)]
pub struct HlsPlaylist {
    pub init_url: Option<String>,
    pub init_key: HlsKeyDirective,
    pub media_sequence: u64,
    pub segments: Vec<HlsSegment>,
}

impl HlsPlaylist {
    pub fn total_duration_secs(&self) -> f64 {
        self.segments.iter().map(|s| s.duration_secs).sum()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct OffsetStreamOutcome {
    pub quality: StreamQuality,
    pub is_complete_from_zero: bool,
    pub resolved_duration_secs: Option<f64>,
}

/// Detects SoundCloud 30-second snippet / preview URLs so they never masquerade as full streams.
pub fn is_preview_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.contains("/preview/")
        || lower.contains("/0/30/")
        || lower.contains("cf-preview-media.sndcdn.com")
        || lower.contains("preview_mp3")
}

pub fn is_progressive_protocol(proto: &str) -> bool {
    matches!(proto, "progressive" | "http")
}

/// Checks whether initial bytes match a supported unencrypted audio container / frame sync
/// (rejecting HTML errors, JSON blobs, and CENC DRM `enca`/`sinf` atoms).
pub fn is_streamable_audio_prefix(bytes: &[u8]) -> bool {
    if bytes.len() < 4 {
        return false;
    }
    let head = &bytes[..bytes.len().min(2048)];
    if head.windows(4).any(|w| matches!(w, b"enca" | b"sinf" | b"tenc")) {
        return false;
    }
    head.starts_with(b"ID3")
        || (head[0] == 0xff && (head[1] & 0xe0) == 0xe0)
        || head.get(4..8) == Some(b"ftyp")
        || head.starts_with(b"OggS")
        || head.starts_with(b"RIFF")
        || head.starts_with(b"fLaC")
        || head.starts_with(&[0x1a, 0x45, 0xdf, 0xa3])
}

pub fn build_transcoding_target(
    transcoding_url: &str,
    client_id: &str,
    track_authorization: Option<&str>,
) -> String {
    let sep = if transcoding_url.contains('?') {
        '&'
    } else {
        '?'
    };
    let mut target = format!("{transcoding_url}{sep}client_id={client_id}");
    if let Some(auth) = track_authorization.filter(|a| !a.is_empty()) {
        target.push_str("&track_authorization=");
        target.push_str(auth);
    }
    target
}

fn transcoding_priority(t: &Transcoding, prefer_hq: bool, prefer_hls_for_seek: bool) -> (u8, u8) {
    let preset = t.preset.as_deref().unwrap_or("");
    let is_hq_flag = t.quality.as_deref() == Some("hq");
    let proto = t
        .format
        .as_ref()
        .and_then(|f| f.protocol.as_deref())
        .unwrap_or("");
    let is_progressive = is_progressive_protocol(proto);
    let is_aes = proto == "encrypted-hls" || t.url.contains("/encrypted-hls");

    let quality_rank = if prefer_hq {
        if preset == "aac_256k" || is_hq_flag {
            0
        } else if preset == "aac_160k" {
            1
        } else if preset.starts_with("mp3_") {
            2
        } else if preset.starts_with("opus_") {
            3
        } else if preset == "aac_96k" || preset.starts_with("aac_") {
            4
        } else {
            5
        }
    } else if preset.starts_with("mp3_") {
        0
    } else if preset == "aac_160k" {
        1
    } else if preset.starts_with("opus_") {
        2
    } else if preset == "aac_96k" || preset.starts_with("aac_") {
        3
    } else if preset == "aac_256k" || is_hq_flag {
        4
    } else {
        5
    };

    let protocol_rank = if is_aes {
        2
    } else if prefer_hls_for_seek {
        if is_progressive { 1 } else { 0 }
    } else if is_progressive {
        0
    } else {
        1
    };
    (quality_rank, protocol_rank)
}

#[cfg(test)]
/// Filters CENC DRM (`ctr-`/`cbc-`), snipped previews, and `abr_*` master playlists,
/// while allowing AES-128 `encrypted-hls` and sorting by audio quality.
pub fn rank_transcodings(transcodings: &[Transcoding], prefer_hq: bool) -> Vec<&Transcoding> {
    rank_transcodings_inner(transcodings, prefer_hq, false)
}

fn is_hardware_drm_protocol(proto: &str, url: &str) -> bool {
    proto.starts_with("ctr-")
        || proto.starts_with("cbc-")
        || url.contains("/ctr-encrypted-hls")
        || url.contains("/cbc-encrypted-hls")
}

fn rank_transcodings_inner(
    transcodings: &[Transcoding],
    prefer_hq: bool,
    prefer_hls_for_seek: bool,
) -> Vec<&Transcoding> {
    let mut candidates: Vec<&Transcoding> = transcodings
        .iter()
        .filter(|t| {
            let proto = t
                .format
                .as_ref()
                .and_then(|f| f.protocol.as_deref())
                .unwrap_or("");
            let preset = t.preset.as_deref().unwrap_or("");
            !is_hardware_drm_protocol(proto, &t.url)
                && !t.snipped.unwrap_or(false)
                && !t.url.contains("/preview")
                && !preset.starts_with("abr")
        })
        .collect();

    if candidates.is_empty() {
        // Fallback only if SoundCloud literally offered nothing except `abr_*` non-DRM.
        candidates = transcodings
            .iter()
            .filter(|t| {
                let proto = t
                    .format
                    .as_ref()
                    .and_then(|f| f.protocol.as_deref())
                    .unwrap_or("");
                !is_hardware_drm_protocol(proto, &t.url)
                    && !t.snipped.unwrap_or(false)
                    && !t.url.contains("/preview")
            })
            .collect();
    }

    candidates.sort_by_key(|t| transcoding_priority(t, prefer_hq, prefer_hls_for_seek));
    candidates
}

/// Filters non-CENC 30-second preview transcodings (`snipped` or `/preview/`) and puts
/// fast progressive MP3/AAC streams first so previews start immediately.
pub fn rank_preview_transcodings(transcodings: &[Transcoding]) -> Vec<&Transcoding> {
    let mut candidates: Vec<&Transcoding> = transcodings
        .iter()
        .filter(|t| {
            let proto = t
                .format
                .as_ref()
                .and_then(|f| f.protocol.as_deref())
                .unwrap_or("");
            let preset = t.preset.as_deref().unwrap_or("");
            let is_preview = t.snipped.unwrap_or(false)
                || is_preview_url(&t.url)
                || t.url.contains("/preview");
            !is_hardware_drm_protocol(proto, &t.url) && is_preview && !preset.starts_with("abr")
        })
        .collect();

    if candidates.is_empty() {
        candidates = transcodings
            .iter()
            .filter(|t| {
                let proto = t
                    .format
                    .as_ref()
                    .and_then(|f| f.protocol.as_deref())
                    .unwrap_or("");
                let is_preview = t.snipped.unwrap_or(false)
                    || is_preview_url(&t.url)
                    || t.url.contains("/preview");
                !is_hardware_drm_protocol(proto, &t.url) && is_preview
            })
            .collect();
    }

    candidates.sort_by_key(|t| {
        let proto = t
            .format
            .as_ref()
            .and_then(|f| f.protocol.as_deref())
            .unwrap_or("");
        let is_prog = is_progressive_protocol(proto);
        let is_mp3 = t.preset.as_deref().is_some_and(|p| p.starts_with("mp3_"));
        (!is_prog, !is_mp3)
    });
    candidates
}

fn quality_for_transcoding(t: &Transcoding) -> StreamQuality {
    match t.preset.as_deref() {
        Some("aac_256k") => StreamQuality::Hq256,
        Some("aac_160k") => StreamQuality::Hq160,
        Some(p) if p.starts_with("mp3_") => StreamQuality::SqMp3,
        Some(p) if p.starts_with("opus_") => StreamQuality::SqOpus,
        _ if t.quality.as_deref() == Some("hq") => StreamQuality::Hq256,
        _ => StreamQuality::Standard,
    }
}

/// Parses an HLS `.m3u8` playlist preserving exact `#EXTINF` timestamps, `#EXT-X-MEDIA-SEQUENCE`,
/// and per-segment `#EXT-X-KEY` encryption directives for instant segment seeking and AES-128 decrypt.
#[cfg(test)]
pub fn parse_m3u8_timed(content: &str, base_url: &str) -> HlsPlaylist {
    parse_m3u8_timed_with_raw(content, None, base_url)
}

/// Parses a (possibly ad-stripped) HLS `.m3u8` playlist while mapping surviving segments back to
/// their original pre-strip 0-based index in `raw_content` so implicit RFC 8216 AES-128 IVs
/// (`#EXT-X-MEDIA-SEQUENCE + raw_segment_index`) never shift after ad removal.
pub fn parse_m3u8_timed_with_raw(
    content: &str,
    raw_content: Option<&str>,
    base_url: &str,
) -> HlsPlaylist {
    let base = Url::parse(base_url).unwrap_or_else(|_| Url::parse("https://localhost").unwrap());
    let raw_uris: Option<Vec<String>> = raw_content.map(|raw| {
        raw.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| resolve_url(l, &base))
            .collect()
    });
    let mut raw_cursor = 0usize;
    let mut unmapped_idx = 0u64;

    let mut init_url = None;
    let mut init_key = HlsKeyDirective::None;
    let mut media_sequence = 0u64;
    let mut current_key = HlsKeyDirective::None;
    let mut segments = Vec::new();
    let mut next_dur: Option<f64> = None;
    let mut elapsed = 0.0f64;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if let Some(seq_str) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            if let Ok(seq) = seq_str.trim().parse::<u64>() {
                media_sequence = seq;
            }
            continue;
        }
        if let Some(dir) = parse_ext_x_key(line, &base) {
            current_key = dir;
            continue;
        }
        if let Some(start) = line.find("#EXT-X-MAP:URI=\"") {
            let rest = &line[start + 16..];
            if let Some(end) = rest.find('"') {
                let resolved_init = resolve_url(&rest[..end], &base);
                if !(crate::api::adblock::is_enabled()
                    && crate::api::adblock::is_blocked_ad_url(&resolved_init))
                {
                    init_url = Some(resolved_init);
                    init_key = current_key.clone();
                }
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            let num = rest.split(',').next().unwrap_or("").trim();
            next_dur = num.parse::<f64>().ok().filter(|d| *d > 0.0 && *d <= HLS_MAX_SEGMENT_SECS);
            continue;
        }
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        let resolved_seg = resolve_url(line, &base);
        let seg_raw_idx = if let Some(ref raw_list) = raw_uris {
            if let Some(rel) = raw_list
                .get(raw_cursor..)
                .and_then(|s| s.iter().position(|u| u == &resolved_seg))
            {
                let matched = raw_cursor + rel;
                raw_cursor = matched + 1;
                matched as u64
            } else {
                let fallback = raw_cursor as u64;
                raw_cursor = raw_cursor.saturating_add(1);
                fallback
            }
        } else {
            let idx = unmapped_idx;
            unmapped_idx += 1;
            idx
        };
        if crate::api::adblock::is_enabled()
            && crate::api::adblock::is_blocked_ad_url(&resolved_seg)
        {
            let _ = next_dur.take();
            crate::api::adblock::record_blocked_ads(1);
            continue;
        }
        let dur = next_dur.take().unwrap_or(10.0);
        segments.push(HlsSegment {
            url: resolved_seg,
            seq: media_sequence.saturating_add(seg_raw_idx),
            start_secs: elapsed,
            duration_secs: dur,
            key: current_key.clone(),
        });
        elapsed += dur;
    }

    HlsPlaylist {
        init_url,
        init_key,
        media_sequence,
        segments,
    }
}

#[cfg(test)]
pub fn parse_m3u8(content: &str, base_url: &str) -> (Option<String>, Vec<String>) {
    let parsed = parse_m3u8_timed(content, base_url);
    (
        parsed.init_url,
        parsed.segments.into_iter().map(|s| s.url).collect(),
    )
}

/// Finds the HLS segment index & exact segment start timestamp covering `target_secs`.
pub fn find_hls_segment_index(segments: &[HlsSegment], target_secs: f64) -> (usize, f64) {
    if segments.is_empty() || !target_secs.is_finite() || target_secs <= 0.25 {
        return (0, 0.0);
    }
    let mut chosen = 0usize;
    for (idx, seg) in segments.iter().enumerate() {
        if seg.start_secs <= target_secs + 0.05 {
            chosen = idx;
        } else {
            break;
        }
    }
    (chosen, segments[chosen].start_secs)
}

/// Extracts initial Ogg header pages (`OpusHead` + `OpusTags`, `granule_pos == 0`) from segment 0
/// so jumping straight into segment `N` of an Ogg Opus HLS stream produces a valid Ogg container.
pub fn extract_ogg_header_pages(seg0: &[u8]) -> Option<&[u8]> {
    let mut pos = 0usize;
    let mut end_headers = 0usize;
    while pos + 27 <= seg0.len() && &seg0[pos..pos + 4] == b"OggS" {
        let gp = u64::from_le_bytes(seg0[pos + 6..pos + 14].try_into().ok()?);
        let nsegs = seg0[pos + 26] as usize;
        let table_end = pos + 27 + nsegs;
        if table_end > seg0.len() {
            break;
        }
        let body_len: usize = seg0[pos + 27..table_end].iter().map(|&b| b as usize).sum();
        let page_end = table_end + body_len;
        if page_end > seg0.len() {
            break;
        }
        if gp == 0 {
            end_headers = page_end;
            pos = page_end;
        } else {
            break;
        }
    }
    (end_headers > 0).then(|| &seg0[..end_headers])
}

/// Finds the first likely MPEG audio frame sync header (`0xFF` + `0xE0` mask) in a byte-ranged chunk.
pub fn find_mp3_frame_sync(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < 4 {
        return None;
    }
    (0..bytes.len() - 3)
        .find(|&i| bytes[i] == 0xff && (bytes[i + 1] & 0xe0) == 0xe0 && (bytes[i + 2] >> 4) != 0x0f)
}

fn resolve_url(url: &str, base: &Url) -> String {
    if url.starts_with("http://") || url.starts_with("https://") {
        return url.to_string();
    }
    base.join(url)
        .map(|u| u.to_string())
        .unwrap_or_else(|_| url.to_string())
}

async fn send_media_ok(client: &Client, url: &str) -> Result<reqwest::Response, String> {
    crate::api::ensure_safe_external_media_url(url)?;
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Stream request error: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("HTTP {status}"));
    }
    Ok(resp)
}

async fn fetch_hls_body(client: &Client, url: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    crate::api::ensure_safe_external_media_url(url)?;
    for delay in HLS_RETRY_DELAYS_MS.into_iter().map(Some).chain([None]) {
        let result = match client.get(url).timeout(HLS_FETCH_TIMEOUT).send().await {
            Ok(resp) if resp.status().is_success() => read_response_bytes_capped(resp, max_bytes).await,
            Ok(resp) => {
                let status = resp.status();
                if !status.is_server_error()
                    && !matches!(status, StatusCode::REQUEST_TIMEOUT | StatusCode::TOO_MANY_REQUESTS)
                {
                    return Err(format!("HLS HTTP {status}"));
                }
                Err(format!("HLS HTTP {status}"))
            }
            Err(err) => Err(format!("HLS request failed: {}", err.without_url())),
        };
        match (result, delay) {
            (Err(err), Some(ms)) if !err.starts_with("Response body exceed") => {
                crate::audio::cache::record_stream_retry();
                tokio::time::sleep(Duration::from_millis(ms)).await;
            }
            (result, _) => return result,
        }
    }
    unreachable!("the last HLS attempt always returns")
}

async fn fetch_hls_aes_key(
    sc: &SoundCloudClient,
    key_url: &str,
) -> Result<ExpandedAes128Key, String> {
    let parsed = crate::api::ensure_safe_external_media_url(key_url)?;
    let host = parsed
        .host_str()
        .unwrap_or("")
        .trim_end_matches('.')
        .to_ascii_lowercase();

    #[cfg(test)]
    let is_loopback_test = parsed.scheme() == "http" && matches!(host.as_str(), "127.0.0.1" | "localhost");
    #[cfg(not(test))]
    let is_loopback_test = false;

    let is_api_v2 = host == "api-v2.soundcloud.com" || is_loopback_test;
    let is_trusted_cdn = host == "soundcloud.com"
        || host.ends_with(".soundcloud.com")
        || host.ends_with(".sndcdn.com")
        || host.ends_with(".soundcloud.cloud");
    if !is_api_v2 && !is_trusted_cdn {
        return Err(format!("Untrusted HLS AES key host: {host}"));
    }

    let mut target = key_url.to_string();
    if host == "api-v2.soundcloud.com" && !target.contains("client_id=") {
        if let Ok(cid) = sc.get_or_fetch_client_id().await {
            let sep = if target.contains('?') { '&' } else { '?' };
            target.push_str(&format!("{sep}client_id={cid}"));
        }
    }

    let mut req = if is_api_v2 {
        sc.no_redirect_http.get(&target)
    } else {
        sc.media_http.get(&target)
    };
    if is_api_v2 {
        if let Some(tok) = sc.oauth_token_value().await {
            req = req.header(AUTHORIZATION, format!("OAuth {tok}"));
        }
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("HLS key request failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("HLS key HTTP {}", resp.status()));
    }
    let bytes = read_response_bytes_capped(resp, 16).await?;
    if bytes.len() != 16 {
        return Err(format!("Invalid AES-128 key length: {}", bytes.len()));
    }
    let mut key = [0u8; 16];
    key.copy_from_slice(&bytes);
    Ok(ExpandedAes128Key::new(&key))
}

fn transform_segment_in_place(
    buf: &mut Vec<u8>,
    aes: Option<(ExpandedAes128Key, [u8; 16])>,
    unwrap_ts: bool,
) -> Result<(), String> {
    if let Some((round_keys, iv)) = aes {
        decrypt_aes128_cbc_pkcs7_in_place(buf, &round_keys, &iv)?;
    }
    if unwrap_ts {
        unwrap_mpeg_ts_audio_in_place(buf);
    }
    Ok(())
}

async fn decrypt_and_unwrap_segment(
    mut segment: Vec<u8>,
    aes: Option<(ExpandedAes128Key, [u8; 16])>,
    unwrap_ts: bool,
) -> Result<Vec<u8>, String> {
    let needs_work = aes.is_some()
        || (unwrap_ts
            && segment.len() >= 188
            && segment[0] == 0x47
            && (segment.len() < 376 || segment[188] == 0x47));
    if !needs_work {
        return Ok(segment);
    }
    if segment.len() >= BLOCKING_TRANSFORM_THRESHOLD_BYTES {
        tokio::task::spawn_blocking(move || {
            transform_segment_in_place(&mut segment, aes, unwrap_ts)?;
            Ok(segment)
        })
        .await
        .map_err(|e| format!("HLS segment transform panicked: {e}"))?
    } else {
        transform_segment_in_place(&mut segment, aes, unwrap_ts)?;
        Ok(segment)
    }
}

fn parse_content_range_total(header_val: &str) -> Option<u64> {
    let slash = header_val.rfind('/')?;
    header_val[slash + 1..].trim().parse::<u64>().ok()
}

pub async fn stream_progressive_from_offset(
    client: &Client,
    url: &str,
    start_offset_secs: f64,
    duration_hint_secs: f64,
    sink: &dyn StreamSink,
) -> Result<(f64, bool), String> {
    stream_progressive_from_offset_inner(client, url, start_offset_secs, duration_hint_secs, sink, false).await
}

async fn stream_progressive_from_offset_inner(
    client: &Client,
    url: &str,
    start_offset_secs: f64,
    duration_hint_secs: f64,
    sink: &dyn StreamSink,
    allow_preview: bool,
) -> Result<(f64, bool), String> {
    if crate::api::adblock::is_enabled() && crate::api::adblock::is_blocked_ad_url(url) {
        crate::api::adblock::record_blocked_ads(1);
        return Err("Blocked ad/tracker progressive stream URL".to_string());
    }
    if !allow_preview && is_preview_url(url) {
        return Err("Rejected 30s preview stream URL".to_string());
    }
    let mut allow_byte_range = start_offset_secs > 0.5 && duration_hint_secs > 1.0;

    if allow_byte_range {
        // Probe first 512 bytes: MP4 (`ftyp`) & Ogg require their byte-0 headers, whereas
        // MP3/ADTS frames can resync cleanly from an arbitrary HTTP 206 byte offset.
        let probe = client
            .get(url)
            .header(RANGE, "bytes=0-511")
            .send()
            .await
            .map_err(|e| format!("Range probe error: {e}"))?;

        if probe.status() == StatusCode::PARTIAL_CONTENT {
            let total_bytes = probe
                .headers()
                .get(CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .and_then(parse_content_range_total)
                .unwrap_or(0);
            let ct = probe
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_ascii_lowercase();
            let head = probe.bytes().await.unwrap_or_default();
            let is_mp4_or_ogg = ct.contains("mp4")
                || ct.contains("ogg")
                || head.get(4..8) == Some(b"ftyp")
                || head.starts_with(b"OggS")
                || head.starts_with(b"fLaC");

            if !is_mp4_or_ogg && total_bytes >= 64 * 1024 {
                let frac = (start_offset_secs / duration_hint_secs).clamp(0.0, 0.97);
                let byte_offset = (frac * total_bytes as f64) as u64;
                let resp = client
                    .get(url)
                    .header(RANGE, format!("bytes={byte_offset}-"))
                    .send()
                    .await
                    .map_err(|e| format!("Range stream error: {e}"))?;

                if resp.status() == StatusCode::PARTIAL_CONTENT {
                    let remaining = resp.content_length().unwrap_or(0);
                    sink.on_reset()?;
                    sink.on_stream_origin(start_offset_secs, false);
                    sink.on_start(remaining);

                    let mut synced = false;
                    let mut received = 0u64;
                    let mut body = resp.bytes_stream();
                    while let Some(chunk) = body.next().await {
                        let chunk = chunk.map_err(|e| format!("Progressive read error: {e}"))?;
                        if chunk.is_empty() {
                            continue;
                        }
                        if !synced {
                            if let Some(off) = find_mp3_frame_sync(&chunk) {
                                synced = true;
                                let tail = &chunk[off..];
                                if !tail.is_empty() {
                                    received += tail.len() as u64;
                                    sink.on_chunk(tail)?;
                                }
                            }
                        } else {
                            received += chunk.len() as u64;
                            sink.on_chunk(&chunk)?;
                        }
                    }
                    if received > 0 {
                        return Ok((start_offset_secs, false));
                    }
                }
            }
        }
        // Container needs byte-0 (`Moov`) or range unsupported -> fall back to byte-0 full download.
        allow_byte_range = false;
    }

    if !allow_byte_range {
        let resp = send_media_ok(client, url).await?;
        let final_url = resp.url().to_string();
        if crate::api::adblock::is_enabled() && crate::api::adblock::is_blocked_ad_url(&final_url) {
            crate::api::adblock::record_blocked_ads(1);
            return Err("Blocked ad/tracker redirect URL".to_string());
        }
        if !allow_preview && is_preview_url(&final_url) {
            return Err("Rejected 30s preview redirect URL".to_string());
        }
        let ct = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        let is_mpeg = ct.contains("mpeg") || ct.contains("mp3") || final_url.contains(".mp3");
        let total = resp.content_length().unwrap_or(0);
        if !allow_preview
            && start_offset_secs <= 0.5
            && duration_hint_secs >= 50.0
            && is_mpeg
            && total > 0
            && total < MIN_FULL_MP3_PREVIEW_THRESHOLD_BYTES
        {
            return Err("Rejected 30s preview progressive stream".to_string());
        }
        sink.on_reset()?;
        sink.on_stream_origin(0.0, true);
        sink.on_start(total);

        let mut received = 0u64;
        let mut header_checked = false;
        let mut body = resp.bytes_stream();
        while let Some(chunk) = body.next().await {
            let chunk = chunk.map_err(|e| format!("Progressive read error: {e}"))?;
            if chunk.is_empty() {
                continue;
            }
            if !header_checked {
                header_checked = true;
                if !is_streamable_audio_prefix(&chunk) {
                    return Err("Progressive stream did not start with valid audio".to_string());
                }
            }
            received += chunk.len() as u64;
            sink.on_chunk(&chunk)?;
        }

        if received == 0 {
            return Err("Empty progressive stream".to_string());
        }
        if total > 0 && received < total {
            return Err(format!("Truncated progressive stream: {received}/{total}"));
        }
        if !allow_preview
            && start_offset_secs <= 0.5
            && duration_hint_secs >= 50.0
            && is_mpeg
            && received < MIN_FULL_MP3_PREVIEW_THRESHOLD_BYTES
        {
            return Err("Rejected 30s preview progressive body".to_string());
        }
        return Ok((0.0, true));
    }

    unreachable!()
}

pub async fn stream_hls_from_offset(
    sc: &SoundCloudClient,
    m3u8_url: &str,
    start_offset_secs: f64,
    expected_duration_secs: f64,
    sink: &dyn StreamSink,
) -> Result<(f64, bool, Option<f64>), String> {
    stream_hls_from_offset_inner(sc, m3u8_url, start_offset_secs, expected_duration_secs, sink, false).await
}

async fn stream_hls_from_offset_inner(
    sc: &SoundCloudClient,
    m3u8_url: &str,
    start_offset_secs: f64,
    expected_duration_secs: f64,
    sink: &dyn StreamSink,
    allow_preview: bool,
) -> Result<(f64, bool, Option<f64>), String> {
    if crate::api::adblock::is_enabled() && crate::api::adblock::is_blocked_ad_url(m3u8_url) {
        crate::api::adblock::record_blocked_ads(1);
        return Err("Blocked ad/tracker HLS URL".to_string());
    }
    if !allow_preview && is_preview_url(m3u8_url) {
        return Err("Rejected 30s preview HLS URL".to_string());
    }

    let mut playlist_url = m3u8_url.to_string();
    let m3u8_bytes = fetch_hls_body(&sc.media_http, &playlist_url, HLS_MAX_MANIFEST_BYTES).await?;
    let mut m3u8_text = String::from_utf8_lossy(&m3u8_bytes).into_owned();

    if let Some(variant_url) = resolve_master_m3u8_variant(&m3u8_text, &playlist_url) {
        if crate::api::adblock::is_enabled() && crate::api::adblock::is_blocked_ad_url(&variant_url)
        {
            crate::api::adblock::record_blocked_ads(1);
            return Err("Blocked ad/tracker HLS variant".to_string());
        }
        if !allow_preview && is_preview_url(&variant_url) {
            return Err("Rejected 30s preview HLS variant".to_string());
        }
        let variant_bytes = fetch_hls_body(&sc.media_http, &variant_url, HLS_MAX_MANIFEST_BYTES).await?;
        playlist_url = variant_url;
        m3u8_text = String::from_utf8_lossy(&variant_bytes).into_owned();
    }

    let cleaned_m3u8 = if crate::api::adblock::is_enabled() {
        crate::api::adblock::strip_hls_ad_segments(&m3u8_text)
    } else {
        std::borrow::Cow::Borrowed(m3u8_text.as_str())
    };
    let playlist = parse_m3u8_timed_with_raw(&cleaned_m3u8, Some(&m3u8_text), &playlist_url);
    if playlist.segments.is_empty() {
        return Err("No HLS segments found in playlist".to_string());
    }

    let total_dur = playlist.total_duration_secs();
    if !allow_preview && expected_duration_secs >= 50.0 && total_dur > 0.0 && total_dur <= 34.0 {
        return Err("Rejected 30s preview HLS playlist".to_string());
    }

    let (start_idx, actual_start_secs) =
        find_hls_segment_index(&playlist.segments, start_offset_secs);
    let is_complete = start_idx == 0;

    // Validate encryption method up front so Widevine/FairPlay CENC falls back immediately.
    let mut key_cache: HashMap<String, ExpandedAes128Key> = HashMap::new();
    match &playlist.init_key {
        HlsKeyDirective::UnsupportedDrm(m) => {
            return Err(format!("Unsupported HLS init DRM method: {m}"));
        }
        HlsKeyDirective::Aes128 { uri, .. } if !key_cache.contains_key(uri) => {
            let key = fetch_hls_aes_key(sc, uri).await?;
            key_cache.insert(uri.clone(), key);
        }
        _ => {}
    }
    for seg in &playlist.segments[start_idx..] {
        if let HlsKeyDirective::UnsupportedDrm(m) = &seg.key {
            return Err(format!("Unsupported HLS DRM method: {m}"));
        }
    }

    sink.on_reset()?;
    if total_dur > 1.0 {
        sink.on_resolved_duration(total_dur);
    }
    sink.on_stream_origin(actual_start_secs, is_complete);
    sink.on_start(0);

    let has_init_map = playlist.init_url.is_some();
    let mut emitted_audio_header = false;
    if let Some(ref init) = playlist.init_url {
        let mut init_data = fetch_hls_body(&sc.media_http, init, HLS_MAX_SEGMENT_BYTES).await?;
        if let HlsKeyDirective::Aes128 { uri, iv } = &playlist.init_key {
            let round_keys = *key_cache
                .get(uri)
                .ok_or_else(|| "Missing AES-128 init key".to_string())?;
            let computed_iv = segment_iv(*iv, playlist.media_sequence, 0);
            init_data =
                decrypt_and_unwrap_segment(init_data, Some((round_keys, computed_iv)), false)
                    .await?;
        }
        if !is_streamable_audio_prefix(&init_data) {
            return Err("HLS init segment is encrypted or invalid".to_string());
        }
        if is_complete && total_dur > 1.0 {
            patch_fmp4_init_duration_in_place(&mut init_data, total_dur);
        }
        emitted_audio_header = true;
        sink.on_chunk(&init_data)?;
    } else if !is_complete {
        // Check whether segment 0 contains Ogg Opus headers needed when jumping mid-stream.
        let mut seg0 = fetch_hls_body(&sc.media_http, &playlist.segments[0].url, HLS_MAX_SEGMENT_BYTES).await?;
        if let HlsKeyDirective::Aes128 { uri, iv } = &playlist.segments[0].key {
            let round_keys = if let Some(k) = key_cache.get(uri) {
                *k
            } else {
                let k = fetch_hls_aes_key(sc, uri).await?;
                key_cache.insert(uri.clone(), k);
                k
            };
            let computed_iv = segment_iv(*iv, playlist.segments[0].seq, 0);
            seg0 = decrypt_and_unwrap_segment(seg0, Some((round_keys, computed_iv)), false).await?;
        }
        if seg0.starts_with(b"OggS") {
            if let Some(hdr) = extract_ogg_header_pages(&seg0) {
                emitted_audio_header = true;
                sink.on_chunk(hdr)?;
            } else {
                return Err("Ogg stream missing Opus header pages for mid-track seek".to_string());
            }
        }
    }

    // Keep fetches scoped to this stream. Dropping a seek/skip drops outstanding
    // requests, including completed segments waiting behind an earlier one.
    let mut inflight = FuturesOrdered::new();
    let mut next_idx = start_idx;
    let total_segs = playlist.segments.len();
    let mut pending_secs = 0.0;
    let mut emitted_media = false;
    loop {
        while next_idx < total_segs && inflight.len() < HLS_MAX_PENDING_SEGMENTS {
            let idx = next_idx;
            let seg = &playlist.segments[idx];
            // Missing or invalid EXTINF consumes the whole time budget.
            let cost = if seg.duration_secs.is_finite() && seg.duration_secs > 0.0 {
                seg.duration_secs.min(HLS_PREFETCH_SECS)
            } else {
                HLS_PREFETCH_SECS
            };
            if !inflight.is_empty() && pending_secs + cost > HLS_PREFETCH_SECS {
                break;
            }
            next_idx += 1;
            if crate::api::adblock::is_enabled() && crate::api::adblock::is_blocked_ad_url(&seg.url) {
                crate::api::adblock::record_blocked_ads(1);
                continue;
            }
            let client = &sc.media_http;
            pending_secs += cost;
            inflight.push_back(async move {
                (idx, cost, fetch_hls_body(client, &seg.url, HLS_MAX_SEGMENT_BYTES).await)
            });
        }
        let Some((orig_idx, cost, segment)) = inflight.next().await else {
            break;
        };
        pending_secs = (pending_secs - cost).max(0.0);
        let segment = segment.map_err(|e| format!("HLS segment {orig_idx} failed: {e}"))?;
        let seg = &playlist.segments[orig_idx];
        let aes_params = match &seg.key {
            HlsKeyDirective::Aes128 { uri, iv } => {
                let round_keys = if let Some(&key) = key_cache.get(uri) {
                    key
                } else {
                    let key = fetch_hls_aes_key(sc, uri).await?;
                    if key_cache.len() >= 8 {
                        key_cache.clear();
                    }
                    key_cache.insert(uri.clone(), key);
                    key
                };
                Some((round_keys, segment_iv(*iv, seg.seq, 0)))
            }
            _ => None,
        };
        let mut segment = decrypt_and_unwrap_segment(segment, aes_params, true).await?;
        if has_init_map {
            sanitize_fmp4_media_segment_in_place(&mut segment);
        } else {
            sanitize_hls_mp3_segment_in_place(&mut segment, emitted_media, total_segs > 1);
        }
        if !segment.is_empty() {
            if !emitted_audio_header {
                if !is_streamable_audio_prefix(&segment) {
                    return Err("HLS segment is not decodable audio".to_string());
                }
                emitted_audio_header = true;
            }
            sink.on_chunk(&segment)?;
            emitted_media = true;
        }
    }
    if !emitted_media {
        return Err("HLS stream contained no playable segments".to_string());
    }

    let resolved_dur = (total_dur > 1.0).then_some(total_dur);
    Ok((actual_start_secs, is_complete, resolved_dur))
}

impl SoundCloudClient {
    async fn resolve_transcoding_media_url_inner(
        &self,
        transcoding_url: &str,
        track_auth: Option<&str>,
        send_auth: bool,
    ) -> Result<String, String> {
        crate::api::ensure_trusted_sc_api_v2_url(transcoding_url)?;
        let cid = self.get_or_fetch_client_id().await?;
        let target = build_transcoding_target(transcoding_url, &cid, track_auth);
        let mut req = self.http.get(&target);
        if send_auth {
            if let Some(tok) = self.oauth_token.read().await.as_deref() {
                req = req.header(AUTHORIZATION, format!("OAuth {tok}"));
            }
        }

        let resp = req
            .send()
            .await
            .map_err(|e| format!("Transcoding resolve error: {e}"))?;
        if resp.status().is_success() {
            let resolved: TranscodingResolveResponse = resp
                .json()
                .await
                .map_err(|e| format!("Transcoding JSON decode: {e}"))?;
            return Ok(resolved.url);
        }

        let first_status = resp.status();
        if matches!(
            first_status,
            reqwest::StatusCode::UNAUTHORIZED | reqwest::StatusCode::FORBIDDEN
        ) {
            if let Ok(new_cid) = self.coalesced_refresh_client_id(Some(&cid)).await {
                if new_cid != cid {
                    let retry_url = build_transcoding_target(transcoding_url, &new_cid, track_auth);
                    let mut retry_req = self.http.get(&retry_url);
                    if send_auth {
                        if let Some(tok) = self.oauth_token.read().await.as_deref() {
                            retry_req = retry_req.header(AUTHORIZATION, format!("OAuth {tok}"));
                        }
                    }
                    let retry_resp = retry_req
                        .send()
                        .await
                        .map_err(|e| format!("Transcoding retry error: {e}"))?;
                    if retry_resp.status().is_success() {
                        let resolved: TranscodingResolveResponse = retry_resp
                            .json()
                            .await
                            .map_err(|e| format!("Transcoding JSON decode: {e}"))?;
                        return Ok(resolved.url);
                    }
                }
            }
        }

        Err(format!("HTTP {first_status}"))
    }

    async fn fetch_anonymous_track_dto(&self, track_id: u64) -> Result<ResolvedTrackDto, String> {
        let base_url = format!("{SC_API_V2}/tracks/{track_id}?access=playable,preview,blocked");
        let cid = self.get_or_fetch_client_id().await?;
        let resp = self
            .http
            .get(append_client_id(&base_url, &cid))
            .send()
            .await
            .map_err(|e| format!("Anonymous track lookup error: {e}"))?;
        if resp.status().is_success() {
            return resp
                .json::<ResolvedTrackDto>()
                .await
                .map_err(|e| format!("Anonymous track JSON decode: {e}"));
        }
        let status = resp.status();
        if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            if let Ok(new_cid) = self.coalesced_refresh_client_id(Some(&cid)).await {
                if new_cid != cid {
                    let retry = self
                        .http
                        .get(append_client_id(&base_url, &new_cid))
                        .send()
                        .await
                        .map_err(|e| format!("Anonymous track retry error: {e}"))?;
                    if retry.status().is_success() {
                        return retry
                            .json::<ResolvedTrackDto>()
                            .await
                            .map_err(|e| format!("Anonymous track JSON decode: {e}"));
                    }
                }
            }
        }
        Err(format!("HTTP {status}"))
    }

    async fn try_stream_preview_candidates(
        &self,
        candidates: &[&Transcoding],
        track_auth: Option<&str>,
        send_auth: bool,
        preview_dur_secs: f64,
        start_offset_secs: f64,
        sink: &dyn StreamSink,
    ) -> Option<OffsetStreamOutcome> {
        let preview_offset = if start_offset_secs > 0.5 && start_offset_secs < preview_dur_secs - 0.5 {
            start_offset_secs
        } else {
            0.0
        };
        for t in candidates {
            let Ok(media_url) = self
                .resolve_transcoding_media_url_inner(&t.url, track_auth, send_auth)
                .await
            else {
                continue;
            };
            let proto = t
                .format
                .as_ref()
                .and_then(|f| f.protocol.as_deref())
                .unwrap_or("");
            sink.on_preview_mode(preview_dur_secs);
            let res = if is_progressive_protocol(proto) {
                stream_progressive_from_offset_inner(
                    &self.media_http,
                    &media_url,
                    preview_offset,
                    preview_dur_secs,
                    sink,
                    true,
                )
                .await
                .map(|(s, _)| (s, None))
            } else {
                stream_hls_from_offset_inner(
                    self,
                    &media_url,
                    preview_offset,
                    preview_dur_secs,
                    sink,
                    true,
                )
                .await
                .map(|(s, _, dur)| (s, dur))
            };
            if let Ok((_actual_start, hls_dur)) = res {
                return Some(OffsetStreamOutcome {
                    quality: StreamQuality::Preview,
                    // Previews must never finalize into permanent full-track cache.
                    is_complete_from_zero: false,
                    resolved_duration_secs: Some(hls_dur.unwrap_or(preview_dur_secs)),
                });
            }
        }
        None
    }

    async fn try_stream_preview_fallback(
        &self,
        track_id: u64,
        initial_transcodings: &[Transcoding],
        initial_auth: Option<&str>,
        initial_doc_dur_ms: Option<u64>,
        start_offset_secs: f64,
        sink: &dyn StreamSink,
    ) -> Option<OffsetStreamOutcome> {
        let hint_secs = initial_doc_dur_ms
            .filter(|&ms| (5_000..=45_000).contains(&ms))
            .map(|ms| ms as f64 / 1000.0)
            .unwrap_or(30.0);

        let initial_previews = rank_preview_transcodings(initial_transcodings);
        if !initial_previews.is_empty() {
            if let Some(outcome) = self
                .try_stream_preview_candidates(
                    &initial_previews,
                    initial_auth,
                    true,
                    hint_secs,
                    start_offset_secs,
                    sink,
                )
                .await
            {
                return Some(outcome);
            }
        }

        // Paid Go+ OAuth tokens receive only CENC transcodings on authenticated `/tracks/{id}`.
        // Retry unauthenticated `api-v2` lookup once to fetch the public unencrypted 30s preview.
        if self.has_direct_token().await || initial_transcodings.is_empty() {
            if let Ok(anon_track) = self.fetch_anonymous_track_dto(track_id).await {
                let anon_dur = anon_track
                    .duration
                    .filter(|&ms| (5_000..=45_000).contains(&ms))
                    .map(|ms| ms as f64 / 1000.0)
                    .unwrap_or(hint_secs);
                let anon_list = anon_track
                    .media
                    .and_then(|m| m.transcodings)
                    .unwrap_or_default();
                let mut anon_previews = rank_preview_transcodings(&anon_list);
                if anon_previews.is_empty() && anon_track.duration.unwrap_or(0) <= 45_000 {
                    anon_previews = rank_transcodings_inner(&anon_list, false, false);
                }
                if !anon_previews.is_empty() {
                    if let Some(outcome) = self
                        .try_stream_preview_candidates(
                            &anon_previews,
                            anon_track.track_authorization.as_deref(),
                            false,
                            anon_dur,
                            start_offset_secs,
                            sink,
                        )
                        .await
                    {
                        return Some(outcome);
                    }
                }
            }
        }

        None
    }

    /// Resolves a track's highest-quality available stream from `start_offset_secs`
    /// (`0.0` for full download, or mid-track HLS segment / HTTP byte-range for instant seek),
    /// using direct SoundCloud `api-v2` transcodings and the user's OAuth gateway session.
    pub async fn stream_track_from_offset(
        &self,
        track_id: u64,
        prefer_hq: bool,
        start_offset_secs: f64,
        duration_hint_secs: f64,
        allow_preview: bool,
        sink: &dyn StreamSink,
    ) -> Result<OffsetStreamOutcome, String> {
        let has_oauth_session =
            !self.has_direct_token().await && self.current_session_id().await.is_some();
        let mut tried_oauth = false;

        // When signed in solely via OAuth gateway (`motlysuana.org` or backup) and the track duration
        // is already known full-length (> 34s), try the authenticated gateway first before anonymous api-v2.
        // If duration is <= 34s (could be an unhydrated 30s Go+ stub), inspect api-v2 first to recover full_duration.
        if has_oauth_session && duration_hint_secs > 34.0 {
            tried_oauth = true;
            if let Some(outcome) = try_stream_oauth_endpoint(
                self,
                track_id,
                prefer_hq,
                start_offset_secs,
                duration_hint_secs,
                sink,
            )
            .await
            {
                return Ok(outcome);
            }
        }

        let track_url = format!(
            "{SC_API_V2}/tracks/{}?access=playable,preview,blocked",
            track_id
        );
        let track_res: Result<ResolvedTrackDto, String> =
            self.api_request_json(Method::GET, &track_url).await;

        let mut last_err = "All transcodings failed".to_string();
        let mut effective_duration_secs = duration_hint_secs;
        let mut track_is_snipped_or_go_plus = false;
        let mut initial_transcodings: Vec<Transcoding> = Vec::new();
        let mut initial_auth: Option<String> = None;
        let mut initial_dur_ms: Option<u64> = None;
        let mut snipped_title = String::new();
        let mut snipped_artist = String::new();

        if let Ok(track) = track_res {
            initial_dur_ms = track.duration;
            if let Some(ref t) = track.title {
                snipped_title = crate::api::catalog::normalize_nfc(t);
            }
            if let Some(a) = track
                .publisher_metadata
                .as_ref()
                .and_then(|p| p.artist.as_deref())
                .or_else(|| track.user.as_ref().and_then(|u| u.username.as_deref()))
            {
                snipped_artist = crate::api::catalog::normalize_nfc(a);
            }
            if let Some(fd) = track.full_duration.filter(|&d| d > 0) {
                let full_secs = fd as f64 / 1000.0;
                effective_duration_secs = full_secs.max(duration_hint_secs);
                sink.on_resolved_duration(effective_duration_secs);
            } else if effective_duration_secs <= 1.0 {
                if let Some(d) = track.duration.filter(|&d| d > 0) {
                    effective_duration_secs = d as f64 / 1000.0;
                }
            }

            let transcodings = track
                .media
                .and_then(|m| m.transcodings)
                .unwrap_or_default();
            initial_auth = track.track_authorization.clone();

            let all_locked_or_snipped = !transcodings.is_empty()
                && transcodings.iter().all(|t| {
                    let proto = t
                        .format
                        .as_ref()
                        .and_then(|f| f.protocol.as_deref())
                        .unwrap_or("");
                    t.snipped.unwrap_or(false)
                        || t.url.contains("/preview")
                        || is_hardware_drm_protocol(proto, &t.url)
                });
            track_is_snipped_or_go_plus = matches!(track.policy.as_deref(), Some("SNIP"))
                || matches!(
                    track.monetization_model.as_deref(),
                    Some("SUB_HIGH_TIER" | "SUB_MID_TIER")
                )
                || all_locked_or_snipped;

            let seeking_mid = start_offset_secs > 0.5;
            let ranked = rank_transcodings_inner(&transcodings, prefer_hq, seeking_mid);
            let auth = track.track_authorization.as_deref();

            for t in ranked {
                let media_url = match self
                    .resolve_transcoding_media_url_inner(&t.url, auth, true)
                    .await
                {
                    Ok(u) => u,
                    Err(e) => {
                        last_err = e;
                        continue;
                    }
                };
                if is_preview_url(&media_url) {
                    last_err = "Skipped 30s preview transcoding".to_string();
                    continue;
                }
                let proto = t
                    .format
                    .as_ref()
                    .and_then(|f| f.protocol.as_deref())
                    .unwrap_or("");
                let is_progressive = is_progressive_protocol(proto);
                let res = if is_progressive {
                    stream_progressive_from_offset(
                        &self.media_http,
                        &media_url,
                        start_offset_secs,
                        effective_duration_secs,
                        sink,
                    )
                    .await
                    .map(|(s, c)| (s, c, None))
                } else {
                    stream_hls_from_offset(
                        self,
                        &media_url,
                        start_offset_secs,
                        effective_duration_secs,
                        sink,
                    )
                    .await
                };
                match res {
                    Ok((_actual_start_secs, is_complete_from_zero, hls_dur)) => {
                        let resolved_duration_secs = hls_dur
                            .or_else(|| (effective_duration_secs > 1.0).then_some(effective_duration_secs));
                        return Ok(OffsetStreamOutcome {
                            quality: quality_for_transcoding(t),
                            is_complete_from_zero,
                            resolved_duration_secs,
                        });
                    }
                    Err(e) => last_err = e,
                }
            }
            initial_transcodings = transcodings;
        } else if let Err(e) = track_res {
            last_err = e;
        }

        if !tried_oauth {
            if let Some(mut outcome) = try_stream_oauth_endpoint(
                self,
                track_id,
                prefer_hq,
                start_offset_secs,
                effective_duration_secs,
                sink,
            )
            .await
            {
                if outcome.resolved_duration_secs.is_none() && effective_duration_secs > 1.0 {
                    outcome.resolved_duration_secs = Some(effective_duration_secs);
                }
                return Ok(outcome);
            }
        }

        // Before settling for a 29-30s Go+ preview, check SoundCloud `access=playable` for a clean
        // full-length vocal upload of the same song.
        if track_is_snipped_or_go_plus
            && !snipped_title.is_empty()
            && effective_duration_secs >= 40.0
        {
            let target_ms = (effective_duration_secs * 1000.0).round() as u64;
            if let Some(mirror) = self
                .find_full_playable_vocal_mirror(track_id, &snipped_title, &snipped_artist, target_ms)
                .await
            {
                if let Ok(outcome) = self
                    .try_stream_direct_playable_track(
                        mirror.id,
                        prefer_hq,
                        start_offset_secs,
                        mirror.duration_ms as f64 / 1000.0,
                        sink,
                    )
                    .await
                {
                    return Ok(outcome);
                }
            }
        }

        if !allow_preview {
            return Err(if track_is_snipped_or_go_plus {
                "Full recording unavailable; preview playback is disabled".to_string()
            } else { last_err });
        }
        if let Some(preview_outcome) = self
            .try_stream_preview_fallback(
                track_id,
                &initial_transcodings,
                initial_auth.as_deref(),
                initial_dur_ms,
                start_offset_secs,
                sink,
            )
            .await
        {
            return Ok(preview_outcome);
        }

        if track_is_snipped_or_go_plus {
            Err(format!(
                "{last_err} (Full track requires Go+ or uses Widevine/PlayReady DRM and no playable preview was available)"
            ))
        } else {
            Err(last_err)
        }
    }

    async fn try_stream_direct_playable_track(
        &self,
        track_id: u64,
        prefer_hq: bool,
        start_offset_secs: f64,
        duration_hint_secs: f64,
        sink: &dyn StreamSink,
    ) -> Result<OffsetStreamOutcome, String> {
        let track_url = format!("{SC_API_V2}/tracks/{track_id}?access=playable");
        let track: ResolvedTrackDto = self.api_request_json(Method::GET, &track_url).await?;
        if matches!(track.policy.as_deref(), Some("SNIP")) {
            return Err("Mirror candidate is snipped".to_string());
        }
        let mut effective_duration_secs = duration_hint_secs;
        if let Some(fd) = track.full_duration.or(track.duration).filter(|&d| d > 0) {
            effective_duration_secs = (fd as f64 / 1000.0).max(duration_hint_secs);
            sink.on_resolved_duration(effective_duration_secs);
        }
        let transcodings = track
            .media
            .and_then(|m| m.transcodings)
            .unwrap_or_default();
        let ranked = rank_transcodings_inner(&transcodings, prefer_hq, start_offset_secs > 0.5);
        let auth = track.track_authorization.as_deref();
        let mut last_err = "No playable mirror transcoding".to_string();
        for t in ranked {
            let Ok(media_url) = self.resolve_transcoding_media_url_inner(&t.url, auth, true).await
            else {
                continue;
            };
            if is_preview_url(&media_url) {
                continue;
            }
            let proto = t
                .format
                .as_ref()
                .and_then(|f| f.protocol.as_deref())
                .unwrap_or("");
            let res = if is_progressive_protocol(proto) {
                stream_progressive_from_offset(
                    &self.media_http,
                    &media_url,
                    start_offset_secs,
                    effective_duration_secs,
                    sink,
                )
                .await
                .map(|(s, c)| (s, c, None))
            } else {
                stream_hls_from_offset(
                    self,
                    &media_url,
                    start_offset_secs,
                    effective_duration_secs,
                    sink,
                )
                .await
            };
            match res {
                Ok((_start, is_complete_from_zero, hls_dur)) => {
                    let resolved_duration_secs = hls_dur
                        .or_else(|| (effective_duration_secs > 1.0).then_some(effective_duration_secs));
                    return Ok(OffsetStreamOutcome {
                        quality: quality_for_transcoding(t),
                        is_complete_from_zero,
                        resolved_duration_secs,
                    });
                }
                Err(e) => last_err = e,
            }
        }
        Err(last_err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_transcoding(
        preset: &str,
        protocol: &str,
        quality: Option<&str>,
        snipped: bool,
    ) -> Transcoding {
        Transcoding {
            url: format!("https://api-v2.soundcloud.com/media/{preset}"),
            preset: Some(preset.to_string()),
            quality: quality.map(str::to_string),
            snipped: Some(snipped),
            format: Some(TranscodingFormat {
                protocol: Some(protocol.to_string()),
            }),
        }
    }

    #[test]
    fn rank_transcodings_allows_aes_hls_and_filters_cenc_abr_snipped() {
        let items = vec![
            mk_transcoding("mp3_1_0", "progressive", Some("sq"), false),
            mk_transcoding("aac_256k", "encrypted-hls", Some("hq"), false),
            mk_transcoding("aac_256k", "hls", Some("hq"), false),
            mk_transcoding("aac_160k", "hls", Some("sq"), false),
            mk_transcoding("opus_0_0", "hls", Some("sq"), false),
            mk_transcoding("abr_sq", "hls", Some("sq"), false),
            mk_transcoding("aac_256k", "cbc-encrypted-hls", Some("hq"), false),
            mk_transcoding("aac_256k", "ctr-encrypted-hls", Some("hq"), false),
            mk_transcoding("mp3_1_0", "progressive", Some("sq"), true),
        ];

        let ranked = rank_transcodings(&items, true);
        let presets: Vec<(&str, &str)> = ranked
            .iter()
            .map(|t| {
                (
                    t.preset.as_deref().unwrap_or(""),
                    t.format
                        .as_ref()
                        .and_then(|f| f.protocol.as_deref())
                        .unwrap_or(""),
                )
            })
            .collect();

        assert_eq!(
            presets,
            vec![
                ("aac_256k", "hls"),
                ("aac_256k", "encrypted-hls"),
                ("aac_160k", "hls"),
                ("mp3_1_0", "progressive"),
                ("opus_0_0", "hls"),
            ]
        );
    }

    #[test]
    fn parse_m3u8_timed_and_segment_lookup_resolve_exact_offsets() {
        let m3u8 = "\
#EXTM3U
#EXT-X-VERSION:7
#EXT-X-MAP:URI=\"https://cf-hls-media.sndcdn.com/init.mp4\"
#EXTINF:9.5,
https://cf-hls-media.sndcdn.com/seg0.m4s
#EXTINF:10.0,
seg1.m4s
#EXTINF:10.0,
seg2.m4s
";
        let pl = parse_m3u8_timed(m3u8, "https://cf-hls-media.sndcdn.com/playlist.m3u8");
        assert_eq!(
            pl.init_url.as_deref(),
            Some("https://cf-hls-media.sndcdn.com/init.mp4")
        );
        assert_eq!(pl.segments.len(), 3);
        assert_eq!(pl.segments[0].seq, 0);
        assert_eq!(pl.segments[1].seq, 1);
        assert_eq!(pl.segments[2].seq, 2);
        assert!((pl.segments[0].start_secs - 0.0).abs() < 1e-6);
        assert!((pl.segments[1].start_secs - 9.5).abs() < 1e-6);
        assert!((pl.segments[2].start_secs - 19.5).abs() < 1e-6);

        assert_eq!(find_hls_segment_index(&pl.segments, 0.0), (0, 0.0));
        assert_eq!(find_hls_segment_index(&pl.segments, 14.0), (1, 9.5));
        assert_eq!(find_hls_segment_index(&pl.segments, 999.0), (2, 19.5));

        let (init, urls) = parse_m3u8(m3u8, "https://cf-hls-media.sndcdn.com/playlist.m3u8");
        assert_eq!(
            init.as_deref(),
            Some("https://cf-hls-media.sndcdn.com/init.mp4")
        );
        assert_eq!(urls[1], "https://cf-hls-media.sndcdn.com/seg1.m4s");
    }

    #[test]
    fn hls_invalid_extinf_cannot_poison_timeline_or_inherit_previous_duration() {
        for invalid in ["NaN", "inf", "1e300", "0", "-1", "", "💿", "2.5.1"] {
            let input = format!("#EXTM3U\n#EXTINF:2.5,\na.ts\n#EXTINF:3,\n#EXTINF:{invalid},\nb.ts\n#EXTINF:1,\nc.ts\n");
            let playlist = parse_m3u8_timed(&input, "https://audio.example/stream.m3u8");
            assert_eq!(find_hls_segment_index(&playlist.segments, 2.5), (1, 2.5));
            assert_eq!(playlist.segments[1].duration_secs, 10.0);
            assert_eq!(find_hls_segment_index(&playlist.segments, 12.5), (2, 12.5));
            assert_eq!(playlist.total_duration_secs(), 13.5);
        }
    }

    #[test]
    fn extract_ogg_header_pages_isolates_zero_granule_headers() {
        let mut ogg = Vec::new();
        ogg.extend_from_slice(b"OggS");
        ogg.extend_from_slice(&[0u8; 2]);
        ogg.extend_from_slice(&0u64.to_le_bytes());
        ogg.extend_from_slice(&[0u8; 12]);
        ogg.push(1);
        ogg.push(4);
        ogg.extend_from_slice(b"HEAD");
        let header_end = ogg.len();
        ogg.extend_from_slice(b"OggS");
        ogg.extend_from_slice(&[0u8; 2]);
        ogg.extend_from_slice(&960u64.to_le_bytes());
        ogg.extend_from_slice(&[0u8; 12]);
        ogg.push(1);
        ogg.push(4);
        ogg.extend_from_slice(b"DATA");

        let extracted = extract_ogg_header_pages(&ogg).expect("header present");
        assert_eq!(extracted.len(), header_end);
        assert!(extracted.ends_with(b"HEAD"));
    }

    #[test]
    fn is_streamable_audio_prefix_rejects_cenc_and_html() {
        assert!(!is_streamable_audio_prefix(b"<html><body>403</body></html>"));
        let mut enca = Vec::new();
        enca.extend_from_slice(&28u32.to_be_bytes());
        enca.extend_from_slice(b"ftypiso5");
        enca.extend_from_slice(b"enca");
        assert!(!is_streamable_audio_prefix(&enca));

        let mut clean = Vec::new();
        clean.extend_from_slice(&28u32.to_be_bytes());
        clean.extend_from_slice(b"ftypiso5mp41isom");
        assert!(is_streamable_audio_prefix(&clean));
    }

    #[test]
    fn build_transcoding_target_formats_query_params() {
        assert_eq!(
            build_transcoding_target("https://api-v2.soundcloud.com/media/1", "cid", Some("ta")),
            "https://api-v2.soundcloud.com/media/1?client_id=cid&track_authorization=ta"
        );
        assert_eq!(
            build_transcoding_target("https://api-v2.soundcloud.com/media/1?foo=1", "cid", None),
            "https://api-v2.soundcloud.com/media/1?foo=1&client_id=cid"
        );
    }

    #[test]
    fn detects_preview_urls_and_encrypted_init_key() {
        assert!(is_preview_url(
            "https://cf-preview-media.sndcdn.com/preview/0/30/abc.128.mp3"
        ));
        assert!(is_preview_url(
            "https://cf-hls-media.sndcdn.com/playlist/0/30/abc/playlist.m3u8"
        ));
        assert!(!is_preview_url(
            "https://playback.media-streaming.soundcloud.cloud/xyz/aac_160k/playlist.m3u8"
        ));
        assert!(is_progressive_protocol("progressive"));
        assert!(is_progressive_protocol("http"));
        assert!(!is_progressive_protocol("hls"));

        let m3u8 = "\
#EXTM3U
#EXT-X-VERSION:7
#EXT-X-KEY:METHOD=AES-128,URI=\"https://api-v2.soundcloud.com/key/1\",IV=0x01
#EXT-X-MAP:URI=\"https://cf-hls-media.sndcdn.com/init.mp4\"
#EXTINF:10.0,
seg0.m4s
#EXTINF:12.5,
seg1.m4s
";
        let pl = parse_m3u8_timed(m3u8, "https://cf-hls-media.sndcdn.com/playlist.m3u8");
        assert!(matches!(pl.init_key, HlsKeyDirective::Aes128 { .. }));
        assert!((pl.total_duration_secs() - 22.5).abs() < 1e-6);
    }

    #[test]
    fn rank_preview_transcodings_excludes_cenc_and_prefers_progressive_mp3() {
        let mut items = vec![
            mk_transcoding("aac_256k", "ctr-encrypted-hls", Some("hq"), false),
            mk_transcoding("aac_160k", "hls", Some("hq"), true),
            mk_transcoding("mp3_0_0", "progressive", Some("sq"), true),
        ];
        items[1].url = "https://api-v2.soundcloud.com/preview/hls".to_string();
        items[2].url = "https://api-v2.soundcloud.com/preview/prog".to_string();
        let ranked = rank_preview_transcodings(&items);
        assert_eq!(ranked.len(), 2);
        assert_eq!(ranked[0].preset.as_deref(), Some("mp3_0_0"));
        assert_eq!(ranked[1].preset.as_deref(), Some("aac_160k"));
    }

    #[test]
    fn strip_and_parse_m3u8_drops_ad_pods_and_keeps_accurate_segment_timings() {
        crate::api::adblock::set_enabled(true);
        let m3u8 = "\
#EXTM3U
#EXT-X-VERSION:7
#EXT-X-MAP:URI=\"https://cf-hls-media.sndcdn.com/init.mp4\"
#EXT-X-CUE-OUT:15.0
#EXTINF:15.0,
https://ads.adswizz.com/preroll.m4s
#EXT-X-CUE-IN
#EXTINF:10.0,
https://cf-hls-media.sndcdn.com/seg0.m4s
#EXTINF:6.0,
https://pubads.g.doubleclick.net/gampad/ads/midroll.m4s
#EXTINF:11.5,
https://cf-hls-media.sndcdn.com/seg1.m4s
#EXT-X-ENDLIST
";
        let cleaned = crate::api::adblock::strip_hls_ad_segments(m3u8);
        let pl = parse_m3u8_timed_with_raw(
            &cleaned,
            Some(m3u8),
            "https://cf-hls-media.sndcdn.com/playlist.m3u8",
        );
        assert_eq!(pl.segments.len(), 2);
        assert_eq!(pl.segments[0].url, "https://cf-hls-media.sndcdn.com/seg0.m4s");
        assert_eq!(pl.segments[0].seq, 1);
        assert!((pl.segments[0].start_secs - 0.0).abs() < 1e-6);
        assert_eq!(pl.segments[1].url, "https://cf-hls-media.sndcdn.com/seg1.m4s");
        assert_eq!(pl.segments[1].seq, 3);
        assert!((pl.segments[1].start_secs - 10.0).abs() < 1e-6);
        assert!((pl.total_duration_secs() - 21.5).abs() < 1e-6);
    }

    #[test]
    fn encrypted_hls_ad_strip_preserves_rfc8216_implicit_segment_iv_sequence() {
        crate::api::adblock::set_enabled(true);
        let raw_m3u8 = "\
#EXTM3U
#EXT-X-VERSION:3
#EXT-X-MEDIA-SEQUENCE:100
#EXT-X-KEY:METHOD=AES-128,URI=\"https://api-v2.soundcloud.com/key/1\"
#EXT-X-CUE-OUT:15.0
#EXTINF:15.0,
https://ads.adswizz.com/preroll.ts
#EXT-X-CUE-IN
#EXTINF:10.0,
seg0.ts
#EXTINF:6.0,
https://pubads.g.doubleclick.net/gampad/ads/midroll.ts
#EXTINF:9.5,
seg1.ts
#EXT-X-ENDLIST
";
        let cleaned = crate::api::adblock::strip_hls_ad_segments(raw_m3u8);
        let pl = parse_m3u8_timed_with_raw(
            &cleaned,
            Some(raw_m3u8),
            "https://cf-hls-media.sndcdn.com/playlist.m3u8",
        );
        assert_eq!(pl.media_sequence, 100);
        assert_eq!(pl.segments.len(), 2);
        assert_eq!(pl.segments[0].seq, 101);
        assert_eq!(pl.segments[1].seq, 103);
        assert_eq!(
            segment_iv(None, pl.segments[0].seq, 0),
            101u128.to_be_bytes()
        );
        assert_eq!(
            segment_iv(None, pl.segments[1].seq, 0),
            103u128.to_be_bytes()
        );

        // Also verify inline adblock fallback inside `parse_m3u8_timed` without pre-stripping.
        let unstripped_pl = parse_m3u8_timed(
            raw_m3u8,
            "https://cf-hls-media.sndcdn.com/playlist.m3u8",
        );
        assert_eq!(unstripped_pl.segments.len(), 2);
        assert_eq!(unstripped_pl.segments[0].seq, 101);
        assert_eq!(unstripped_pl.segments[1].seq, 103);
    }

    #[tokio::test]
    async fn fetch_hls_aes_key_and_transcoding_resolver_reject_untrusted_hosts_before_network() {
        let sc = SoundCloudClient::new(
            Some("2-111-222-SecretToken".to_string()),
            Some("cid_fixed_1234567890123456".to_string()),
        )
        .unwrap();

        let err_key = fetch_hls_aes_key(&sc, "https://evil.example.com/aes.key")
            .await
            .expect_err("untrusted AES key host must be rejected");
        assert!(err_key.contains("Untrusted HLS AES key host"));

        let err_http_key = fetch_hls_aes_key(&sc, "http://api-v2.soundcloud.com/aes.key")
            .await
            .expect_err("cleartext HTTP AES key URL must be rejected");
        assert!(err_http_key.contains("HTTPS") || err_http_key.contains("Unsupported"));

        let err_transcoding = sc
            .resolve_transcoding_media_url_inner(
                "https://evil.example.com/media/transcoding",
                None,
                true,
            )
            .await
            .expect_err("untrusted transcoding URL must be rejected before sending OAuth");
        assert!(
            err_transcoding.contains("non-api-v2 host") || err_transcoding.contains("Untrusted"),
            "got: {err_transcoding}"
        );
    }
}
