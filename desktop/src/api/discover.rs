//! [discover] SoundCloud "signature experience" endpoints:
//! - Autoplay Radio: `api-v2 /tracks/{id}/related`
//! - Home: `api-v2 /stream` feed (direct `oauth_token` sessions) and Trending / Newest charts
//!   (`/charts?kind=trending`, genre `search/tracks?sort=popular`, `/recent-tracks/{tag}`)
//! - Playlists & Albums search (`/search/playlists_without_albums` + `/search/albums`)
//! - `soundcloud.com` link resolve (`/resolve?url=`, incl. `on.soundcloud.com` short links)
//! - Waveform JSON (`wave.sndcdn.com/*.json`) for the current track's seek bar
//!
//! Pure helpers (link parsing, chart URLs, waveform downsampling, radio picking) are unit-tested.

use std::collections::HashSet;
use std::time::Duration;

use reqwest::header::LOCATION;
use reqwest::Method;
use serde::de::IgnoredAny;
use serde::Deserialize;

use crate::api::catalog::{
    map_playlists_from_dtos, map_raw_track, RawPlaylistDto, RawPublisherMetaDto, RawTrackDto,
    RawUserDto,
};
use crate::api::{SoundCloudClient, SC_API_V2};
use crate::models::{Playlist, Track};

/// Related tracks requested per Autoplay Radio refill.
pub const RADIO_FETCH_LIMIT: usize = 30;
/// Number of normalized bars kept in memory for the current track's waveform.
pub const WAVEFORM_BARS: usize = 320;
/// Page size for Home Stream / Charts.
pub const HOME_PAGE_SIZE: usize = 30;
/// Page size per source (playlists + albums) for Playlists & Albums search.
pub const PLAYLIST_SEARCH_PAGE: usize = 12;

/// Genre chips for Home charts: `(label, tag)`. Index 0 is "All music" (localized label).
pub const CHART_GENRES: [(&str, &str); 13] = [
    ("", ""),
    ("Hip-hop & Rap", "hip-hop"),
    ("Electronic", "electronic"),
    ("House", "house"),
    ("Pop", "pop"),
    ("V-Pop", "vpop"),
    ("Lo-fi", "lofi"),
    ("Dance & EDM", "edm"),
    ("Techno", "techno"),
    ("Trap", "trap"),
    ("Indie", "indie"),
    ("Rock", "rock"),
    ("Ambient", "ambient"),
];

/// First path segments on `soundcloud.com` that are app pages rather than resolvable content.
const RESERVED_ROOTS: [&str; 11] = [
    "discover",
    "search",
    "stream",
    "feed",
    "you",
    "charts",
    "upload",
    "settings",
    "messages",
    "notifications",
    "pages",
];

/// Chart flavour shown on the Home tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChartKind {
    #[default]
    Trending,
    Newest,
}

/// A pasted SoundCloud link, normalized for `/resolve`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScLink {
    /// `https://soundcloud.com/<path>` (from `soundcloud.com`, `www.` or `m.` hosts).
    Canonical(String),
    /// `https://on.soundcloud.com/<id>` share link that must be expanded via redirect first.
    Short(String),
}

/// Result of resolving a SoundCloud link.
#[derive(Debug)]
pub enum Resolved {
    Track(Box<Track>),
    Playlist(Box<Playlist>),
    User(u64),
}

/// Background results routed to the UI thread through `AppEvent::Discover`.
#[derive(Debug)]
pub enum DiscoverEvent {
    RadioLoaded {
        seed_id: u64,
        tracks: Vec<Track>,
    },
    RadioFailed {
        seed_id: u64,
    },
    StreamPage {
        tracks: Vec<Track>,
        next_href: Option<String>,
        append: bool,
    },
    StreamFailed(String),
    ChartsPage {
        kind: ChartKind,
        genre: usize,
        tracks: Vec<Track>,
        next_href: Option<String>,
        append: bool,
    },
    ChartsFailed {
        kind: ChartKind,
        genre: usize,
        error: String,
    },
    PlaylistSearchResults {
        playlists: Vec<Playlist>,
        has_more: bool,
        append: bool,
    },
    PlaylistSearchFailed(String),
    PlaylistTracksLoaded {
        playlist_id: u64,
        tracks: Vec<Track>,
    },
    PlaylistTracksFailed {
        playlist_id: u64,
        error: String,
    },
    Resolved(Resolved),
    ResolveFailed(String),
    WaveformLoaded {
        track_id: u64,
        bars: Vec<f32>,
    },
    WaveformUnavailable {
        track_id: u64,
    },
    // [smart-radio]
    SmartRadioLoaded {
        seed_id: u64,
        tracks: Vec<Track>,
    },
    SmartMixLoaded {
        tracks: Vec<Track>,
    },
    SmartMixFailed(String),
}

const fn default_true() -> bool {
    true
}

fn deserialize_is_track_kind<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct KindVisitor;
    impl<'de> serde::de::Visitor<'de> for KindVisitor {
        type Value = bool;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("an optional SoundCloud resource kind string")
        }

        fn visit_none<E: serde::de::Error>(self) -> Result<bool, E> {
            Ok(true)
        }

        fn visit_unit<E: serde::de::Error>(self) -> Result<bool, E> {
            Ok(true)
        }

        fn visit_some<D2: serde::Deserializer<'de>>(self, d: D2) -> Result<bool, D2::Error> {
            d.deserialize_str(self)
        }

        fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<bool, E> {
            Ok(v == "track")
        }
    }
    deserializer.deserialize_option(KindVisitor)
}

#[derive(Debug, Deserialize)]
struct StreamItemDto {
    track: Option<RawTrackDto>,
    #[serde(default, rename = "playlist")]
    _playlist: Option<IgnoredAny>,
    #[serde(default, rename = "user")]
    _user: Option<IgnoredAny>,
}

#[derive(Debug, Deserialize)]
struct StreamPageDto {
    #[serde(default)]
    collection: Vec<StreamItemDto>,
    next_href: Option<String>,
}

/// Zero-DOM single-pass item DTO supporting both direct track objects
/// (`/tracks/{id}/related`, `/search/tracks`, `/recent-tracks`) and `{ "track": {...} }`
/// wrappers (`/charts`), while skipping non-track objects (`playlist`, `score`, etc.) via
/// `IgnoredAny` without allocating `serde_json::Value` trees.
#[derive(Debug, Deserialize)]
struct TrackOrWrappedDto {
    track: Option<RawTrackDto>,
    #[serde(default, rename = "playlist")]
    _playlist: Option<IgnoredAny>,
    #[serde(
        default = "default_true",
        rename = "kind",
        deserialize_with = "deserialize_is_track_kind"
    )]
    is_track_kind: bool,
    id: Option<u64>,
    urn: Option<String>,
    title: Option<String>,
    duration: Option<u64>,
    full_duration: Option<u64>,
    artwork_url: Option<String>,
    permalink_url: Option<String>,
    track_authorization: Option<String>,
    policy: Option<String>,
    monetization_model: Option<String>,
    access: Option<String>,
    #[serde(default)]
    user_favorite: bool,
    publisher_metadata: Option<RawPublisherMetaDto>,
    user: Option<RawUserDto>,
}

impl TrackOrWrappedDto {
    fn into_track(self) -> Option<Track> {
        if let Some(raw) = self.track {
            return map_raw_track(raw, false);
        }
        if !self.is_track_kind {
            return None;
        }
        let raw = RawTrackDto {
            id: self.id?,
            urn: self.urn,
            title: self.title,
            duration: self.duration,
            full_duration: self.full_duration,
            artwork_url: self.artwork_url,
            permalink_url: self.permalink_url,
            track_authorization: self.track_authorization,
            policy: self.policy,
            monetization_model: self.monetization_model,
            access: self.access,
            user_favorite: self.user_favorite,
            publisher_metadata: self.publisher_metadata,
            user: self.user,
        };
        map_raw_track(raw, false)
    }
}

#[derive(Debug, Deserialize)]
struct TrackCollectionPageDto {
    #[serde(default)]
    collection: Vec<TrackOrWrappedDto>,
    next_href: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PlaylistSearchPage {
    #[serde(default)]
    collection: Vec<RawPlaylistDto>,
    next_href: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WaveformUrlDto {
    waveform_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WaveformJson {
    #[serde(default)]
    samples: Vec<f32>,
}

fn stream_items_to_tracks(items: Vec<StreamItemDto>) -> Vec<Track> {
    let mut seen = HashSet::with_capacity(items.len());
    items
        .into_iter()
        .filter_map(|item| item.track.and_then(|raw| map_raw_track(raw, false)))
        .filter(|t| seen.insert(t.id))
        .collect()
}

fn entries_to_tracks(entries: Vec<TrackOrWrappedDto>) -> Vec<Track> {
    let hide_previews = crate::api::adblock::hide_previews_enabled();
    let mut seen = HashSet::with_capacity(entries.len());
    let mut full = Vec::with_capacity(entries.len());
    let mut stubs = Vec::new();
    for t in entries
        .into_iter()
        .filter_map(TrackOrWrappedDto::into_track)
        .filter(|t| seen.insert(t.id))
    {
        if t.is_go_plus || (t.duration_ms > 0 && t.duration_ms <= 32_000) {
            if !hide_previews {
                stubs.push(t);
            }
        } else {
            full.push(t);
        }
    }
    full.extend(stubs);
    full
}

fn interleave_playlists(playlists: Vec<RawPlaylistDto>, albums: Vec<RawPlaylistDto>) -> Vec<Playlist> {
    let mut items = Vec::with_capacity(playlists.len() + albums.len());
    let mut a = playlists.into_iter();
    let mut b = albums.into_iter();
    loop {
        let (x, y) = (a.next(), b.next());
        if x.is_none() && y.is_none() {
            break;
        }
        if let Some(p) = x {
            items.push((p, false));
        }
        if let Some(p) = y {
            items.push((p, true));
        }
    }
    map_playlists_from_dtos(items)
}

/// Builds the first-page URL for a Home chart selection.
pub fn chart_url(kind: ChartKind, genre: usize) -> String {
    let tag = CHART_GENRES.get(genre).map(|g| g.1).unwrap_or("");
    let limit = HOME_PAGE_SIZE;
    match kind {
        ChartKind::Trending if tag.is_empty() => format!(
            "{SC_API_V2}/charts?kind=trending&genre=soundcloud%3Agenres%3Aall-music&limit={limit}&linked_partitioning=1"
        ),
        ChartKind::Trending => {
            let enc = urlencoding::encode(tag);
            format!(
                "{SC_API_V2}/search/tracks?q=*&filter.genre_or_tag={enc}&sort=popular&limit={limit}&access=playable&linked_partitioning=1"
            )
        }
        ChartKind::Newest => {
            let path_tag = if tag.is_empty() { "all" } else { tag };
            format!("{SC_API_V2}/recent-tracks/{path_tag}?limit={limit}&linked_partitioning=1")
        }
    }
}

/// Detects a pasted SoundCloud URL (`soundcloud.com`, `www.`, `m.`, `on.soundcloud.com`)
/// and normalizes it, dropping tracking query strings and fragments.
pub fn parse_soundcloud_link(input: &str) -> Option<ScLink> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.contains(char::is_whitespace) {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let with_scheme = if lower.starts_with("https://") || lower.starts_with("http://") {
        trimmed.to_string()
    } else if ["soundcloud.com/", "www.soundcloud.com/", "m.soundcloud.com/", "on.soundcloud.com/"]
        .iter()
        .any(|p| lower.starts_with(p))
    {
        format!("https://{trimmed}")
    } else {
        return None;
    };

    let parsed = url::Url::parse(&with_scheme).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let segments: Vec<&str> = parsed.path_segments()?.filter(|s| !s.is_empty()).collect();
    let first = segments.first()?.to_ascii_lowercase();
    let path = segments.join("/");
    match host.as_str() {
        "on.soundcloud.com" => Some(ScLink::Short(format!("https://on.soundcloud.com/{path}"))),
        "soundcloud.com" | "www.soundcloud.com" | "m.soundcloud.com" => {
            if RESERVED_ROOTS.contains(&first.as_str()) {
                return None;
            }
            Some(ScLink::Canonical(format!("https://soundcloud.com/{path}")))
        }
        _ => None,
    }
}

/// [spotify-yt-import] True when `input` is any resolvable SoundCloud, Spotify, YouTube,
/// or YouTube Music URL / URI.
pub fn is_resolvable_music_url(input: &str) -> bool {
    parse_soundcloud_link(input).is_some()
        || crate::api::external_import::is_external_music_url(input)
}

/// Maps an api-v2 `/resolve` payload to a playable track, a playlist/album, or a user id.
pub fn resolved_from_value(v: serde_json::Value) -> Option<Resolved> {
    let kind = v
        .get("kind")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string();
    match kind.as_str() {
        "track" => {
            let raw: RawTrackDto = serde_json::from_value(v).ok()?;
            map_raw_track(raw, false).map(|t| Resolved::Track(Box::new(t)))
        }
        "playlist" => {
            let is_album = v
                .get("is_album")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false)
                || matches!(
                    v.get("set_type").and_then(serde_json::Value::as_str),
                    Some("album" | "ep" | "single" | "compilation")
                );
            let raw: RawPlaylistDto = serde_json::from_value(v).ok()?;
            map_playlists_from_dtos(vec![(raw, is_album)])
                .into_iter()
                .next()
                .map(|p| Resolved::Playlist(Box::new(p)))
        }
        "user" => v
            .get("id")
            .and_then(serde_json::Value::as_u64)
            .filter(|&id| id > 0)
            .map(Resolved::User),
        _ => None,
    }
}

/// Rewrites a SoundCloud `waveform_url` (`.png` or `.json`) to its JSON variant.
/// Only `https://*.sndcdn.com` hosts are accepted.
pub fn waveform_json_url(raw: &str) -> Option<String> {
    let parsed = url::Url::parse(raw.trim()).ok()?;
    if parsed.scheme() != "https" {
        return None;
    }
    let host = parsed.host_str()?.to_ascii_lowercase();
    if host != "sndcdn.com" && !host.ends_with(".sndcdn.com") {
        return None;
    }
    let path = parsed.path();
    let json_path = if let Some(stem) = path.strip_suffix(".png") {
        format!("{stem}.json")
    } else if path.ends_with(".json") {
        path.to_string()
    } else {
        return None;
    };
    Some(format!("https://{host}{json_path}"))
}

/// Averages raw waveform samples into `bars` buckets normalized to `0.0..=1.0`
/// (loudest bucket = 1.0).
pub fn downsample_waveform(samples: &[f32], bars: usize) -> Vec<f32> {
    if samples.is_empty() || bars == 0 {
        return Vec::new();
    }
    let bars = bars.min(samples.len());
    let n = samples.len();
    let mut out = Vec::with_capacity(bars);
    for i in 0..bars {
        let start = i * n / bars;
        let end = ((i + 1) * n / bars).clamp(start + 1, n);
        let slice = &samples[start..end];
        let mean = slice.iter().map(|v| v.max(0.0)).sum::<f32>() / slice.len() as f32;
        out.push(mean);
    }
    let peak = out.iter().copied().fold(0.0_f32, f32::max);
    if peak > 0.0 {
        for v in &mut out {
            *v = (*v / peak).clamp(0.0, 1.0);
        }
    }
    out
}

/// Parses `wave.sndcdn.com` JSON (`{"width":1800,"height":140,"samples":[...]}`) into bars.
pub fn parse_waveform_bars(body: &[u8], bars: usize) -> Option<Vec<f32>> {
    let wf: WaveformJson = serde_json::from_slice(body).ok()?;
    let out = downsample_waveform(&wf.samples, bars);
    if out.iter().any(|v| *v > 0.0) {
        Some(out)
    } else {
        None
    }
}

/// Filters related-track candidates for Autoplay Radio: drops tracks already queued and
/// duplicates, and prefers fully playable tracks over Go+ previews when any are available.
pub fn pick_radio_tracks(candidates: Vec<Track>, existing_ids: &HashSet<u64>) -> Vec<Track> {
    let mut seen = HashSet::new();
    let fresh: Vec<Track> = candidates
        .into_iter()
        .filter(|t| !existing_ids.contains(&t.id) && seen.insert(t.id))
        .collect();
    if fresh.iter().any(|t| !t.is_go_plus) {
        fresh.into_iter().filter(|t| !t.is_go_plus).collect()
    } else {
        fresh
    }
}

impl SoundCloudClient {
    /// Related tracks for Autoplay Radio (fully playable only).
    pub async fn fetch_related_tracks(&self, track_id: u64, limit: usize) -> Result<Vec<Track>, String> {
        let url = format!(
            "{SC_API_V2}/tracks/{track_id}/related?limit={limit}&access=playable&linked_partitioning=1"
        );
        let page: TrackCollectionPageDto = self.api_request_json(Method::GET, &url).await?;
        Ok(entries_to_tracks(page.collection))
    }

    /// New uploads & reposts from followed artists (`/stream`, direct `oauth_token` only).
    pub async fn fetch_stream_page(
        &self,
        next_href: Option<&str>,
    ) -> Result<(Vec<Track>, Option<String>), String> {
        if !self.has_direct_token().await {
            return Err("Stream requires a direct SoundCloud token".to_string());
        }
        let url = match next_href.filter(|n| !n.is_empty()) {
            Some(next) => next.to_string(),
            None => {
                let limit = HOME_PAGE_SIZE;
                format!("{SC_API_V2}/stream?limit={limit}&offset=0&linked_partitioning=1&promoted_playlist=false")
            }
        };
        let page: StreamPageDto = self.api_request_json(Method::GET, &url).await?;
        Ok((stream_items_to_tracks(page.collection), page.next_href))
    }

    /// Trending / Newest tracks for the Home charts (optionally by genre).
    pub async fn fetch_chart_page(
        &self,
        kind: ChartKind,
        genre: usize,
        next_href: Option<&str>,
    ) -> Result<(Vec<Track>, Option<String>), String> {
        let url = match next_href.filter(|n| !n.is_empty()) {
            Some(next) => next.to_string(),
            None => chart_url(kind, genre),
        };
        let page: TrackCollectionPageDto = self.api_request_json(Method::GET, &url).await?;
        Ok((entries_to_tracks(page.collection), page.next_href))
    }

    /// Playlists & Albums search, interleaving both result sets.
    pub async fn search_playlists_and_albums(
        &self,
        query: &str,
        offset: usize,
    ) -> Result<(Vec<Playlist>, bool), String> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok((Vec::new(), false));
        }
        let enc = urlencoding::encode(trimmed);
        let limit = PLAYLIST_SEARCH_PAGE;
        let pl_url = format!(
            "{SC_API_V2}/search/playlists_without_albums?q={enc}&limit={limit}&offset={offset}&linked_partitioning=1"
        );
        let al_url = format!(
            "{SC_API_V2}/search/albums?q={enc}&limit={limit}&offset={offset}&linked_partitioning=1"
        );
        let (pl_res, al_res) = tokio::join!(
            self.api_request_json::<PlaylistSearchPage>(Method::GET, &pl_url),
            self.api_request_json::<PlaylistSearchPage>(Method::GET, &al_url),
        );
        if let (Err(e), Err(_)) = (&pl_res, &al_res) {
            return Err(e.clone());
        }
        let (pls, pl_more) = pl_res
            .map(|p| (p.collection, p.next_href.is_some()))
            .unwrap_or_default();
        let (albums, al_more) = al_res
            .map(|p| (p.collection, p.next_href.is_some()))
            .unwrap_or_default();
        Ok((interleave_playlists(pls, albums), pl_more || al_more))
    }

    /// Resolves a pasted SoundCloud link to a track, playlist/album or user.
    pub async fn resolve_link(&self, link: &ScLink) -> Result<Resolved, String> {
        let target = match link {
            ScLink::Canonical(url) => url.clone(),
            ScLink::Short(url) => self.expand_short_link(url).await?,
        };
        let enc = urlencoding::encode(&target);
        let api = format!("{SC_API_V2}/resolve?url={enc}");
        let value: serde_json::Value = self.api_request_json(Method::GET, &api).await?;
        resolved_from_value(value).ok_or_else(|| "Unsupported SoundCloud link".to_string())
    }

    /// [spotify-yt-import] Resolves any pasted SoundCloud, Spotify, YouTube, or YouTube Music URL.
    #[allow(dead_code)]
    pub async fn resolve_any_music_url(&self, input: &str) -> Result<Resolved, String> {
        if let Some(sc_link) = parse_soundcloud_link(input) {
            return self.resolve_link(&sc_link).await;
        }
        if let Some(ext_link) = crate::api::external_import::parse_external_music_url(input) {
            return self.resolve_external_music_link(&ext_link).await;
        }
        Err("Unsupported music link".to_string())
    }

    /// Follows `on.soundcloud.com` share-link redirects (without downloading pages).
    async fn expand_short_link(&self, short: &str) -> Result<String, String> {
        let mut current = short.to_string();
        for _ in 0..4 {
            let resp = self
                .no_redirect_http
                .get(&current)
                .timeout(Duration::from_secs(8))
                .send()
                .await
                .map_err(|e| format!("Network error: {e}"))?;
            if !resp.status().is_redirection() {
                break;
            }
            let Some(location) = resp.headers().get(LOCATION).and_then(|h| h.to_str().ok()) else {
                break;
            };
            let next = url::Url::parse(&current)
                .and_then(|base| base.join(location))
                .map_err(|e| format!("Invalid redirect: {e}"))?;
            current = next.to_string();
            if let Some(ScLink::Canonical(canonical)) = parse_soundcloud_link(&current) {
                return Ok(canonical);
            }
        }
        Err("Could not expand the SoundCloud short link".to_string())
    }

    /// Fetches the current track's waveform (`waveform_url` -> JSON) as normalized bars.
    pub async fn fetch_waveform_bars(&self, track_id: u64) -> Result<Vec<f32>, String> {
        let url = format!("{SC_API_V2}/tracks/{track_id}");
        let dto: WaveformUrlDto = self.api_request_json(Method::GET, &url).await?;
        let wave_url = dto
            .waveform_url
            .as_deref()
            .and_then(waveform_json_url)
            .ok_or_else(|| "No waveform".to_string())?;
        let resp = self
            .media_http
            .get(&wave_url)
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .map_err(|e| format!("Network error: {e}"))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(format!("HTTP {status}"));
        }
        let body = resp
            .bytes()
            .await
            .map_err(|e| format!("Network error: {e}"))?;
        parse_waveform_bars(&body, WAVEFORM_BARS).ok_or_else(|| "Invalid waveform".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: u64, go_plus: bool) -> Track {
        let policy = if go_plus { "SNIP" } else { "ALLOW" };
        let raw: RawTrackDto = serde_json::from_value(serde_json::json!({
            "id": id,
            "title": format!("T{id}"),
            "duration": 180_000,
            "policy": policy,
        }))
        .expect("raw track");
        map_raw_track(raw, false).expect("track")
    }

    #[test]
    fn parse_soundcloud_link_normalizes_hosts_and_strips_tracking() {
        assert_eq!(
            parse_soundcloud_link("https://soundcloud.com/artist/track"),
            Some(ScLink::Canonical("https://soundcloud.com/artist/track".into()))
        );
        assert_eq!(
            parse_soundcloud_link(
                "  https://m.soundcloud.com/artist/sets/mix?si=abc&utm_source=clipboard#t=1:00 "
            ),
            Some(ScLink::Canonical("https://soundcloud.com/artist/sets/mix".into()))
        );
        assert_eq!(
            parse_soundcloud_link("soundcloud.com/some-artist/"),
            Some(ScLink::Canonical("https://soundcloud.com/some-artist".into()))
        );
        assert_eq!(
            parse_soundcloud_link("HTTPS://WWW.SoundCloud.com/Artist/Track"),
            Some(ScLink::Canonical("https://soundcloud.com/Artist/Track".into()))
        );
        assert_eq!(
            parse_soundcloud_link("https://on.soundcloud.com/AbC123xyz"),
            Some(ScLink::Short("https://on.soundcloud.com/AbC123xyz".into()))
        );
    }

    #[test]
    fn parse_soundcloud_link_rejects_plain_queries_and_app_pages() {
        assert_eq!(parse_soundcloud_link("lofi beats"), None);
        assert_eq!(parse_soundcloud_link("soundcloud"), None);
        assert_eq!(parse_soundcloud_link("https://youtube.com/watch?v=1"), None);
        assert_eq!(parse_soundcloud_link("https://soundcloud.com/"), None);
        assert_eq!(parse_soundcloud_link("https://soundcloud.com/discover"), None);
        assert_eq!(parse_soundcloud_link("https://soundcloud.com/search?q=x"), None);
        assert_eq!(parse_soundcloud_link("https://evilsoundcloud.com/a/b"), None);
    }

    #[test]
    fn resolved_from_value_maps_tracks_playlists_albums_and_users() {
        let t = serde_json::json!({"kind": "track", "id": 7, "title": "Song", "duration": 1000});
        assert!(matches!(resolved_from_value(t), Some(Resolved::Track(tr)) if tr.id == 7));

        let a = serde_json::json!({"kind": "playlist", "id": 9, "title": "LP", "is_album": true, "track_count": 3});
        match resolved_from_value(a) {
            Some(Resolved::Playlist(pl)) => {
                assert_eq!(pl.id, 9);
                assert!(pl.is_album);
                assert_eq!(pl.track_count, 3);
            }
            other => panic!("expected playlist, got {other:?}"),
        }

        let u = serde_json::json!({"kind": "user", "id": 42, "username": "dj"});
        assert!(matches!(resolved_from_value(u), Some(Resolved::User(42))));
        assert!(resolved_from_value(serde_json::json!({"kind": "system-playlist"})).is_none());
    }

    #[test]
    fn waveform_url_is_rewritten_to_json_on_sndcdn_only() {
        assert_eq!(
            waveform_json_url("https://wave.sndcdn.com/abc_m.png").as_deref(),
            Some("https://wave.sndcdn.com/abc_m.json")
        );
        assert_eq!(
            waveform_json_url("https://wave.sndcdn.com/abc_m.json").as_deref(),
            Some("https://wave.sndcdn.com/abc_m.json")
        );
        assert_eq!(waveform_json_url("http://wave.sndcdn.com/abc_m.png"), None);
        assert_eq!(waveform_json_url("https://evil.example.com/abc_m.json"), None);
        assert_eq!(waveform_json_url("https://wave.sndcdn.com/abc_m.svg"), None);
    }

    #[test]
    fn waveform_json_is_parsed_and_downsampled_to_normalized_bars() {
        let body = br#"{"width":8,"height":140,"samples":[10,30,70,70,140,140,0,0]}"#;
        let bars = parse_waveform_bars(body, 4).expect("bars");
        assert_eq!(bars.len(), 4);
        assert!((bars[2] - 1.0).abs() < 1e-6);
        assert!((bars[0] - 20.0 / 140.0).abs() < 1e-6);
        assert!((bars[1] - 0.5).abs() < 1e-6);
        assert_eq!(bars[3], 0.0);

        // Fewer samples than bars keeps one bar per sample.
        assert_eq!(downsample_waveform(&[1.0, 2.0], 10).len(), 2);
        assert!(downsample_waveform(&[], 10).is_empty());
        assert!(parse_waveform_bars(br#"{"samples":[0,0,0]}"#, 3).is_none());
        assert!(parse_waveform_bars(b"not json", 3).is_none());
    }

    #[test]
    fn pick_radio_tracks_skips_queued_duplicates_and_prefers_playable() {
        let existing: HashSet<u64> = [1u64, 2].into_iter().collect();
        let picked = pick_radio_tracks(
            vec![track(1, false), track(3, false), track(3, false), track(4, true), track(5, false)],
            &existing,
        );
        let ids: Vec<u64> = picked.iter().map(|t| t.id).collect();
        assert_eq!(ids, vec![3, 5]);

        let only_previews = pick_radio_tracks(vec![track(8, true), track(9, true)], &existing);
        assert_eq!(only_previews.len(), 2);
    }

    #[test]
    fn chart_entries_accept_wrapped_and_direct_tracks() {
        let raw_json = r#"{
            "collection": [
                {
                    "kind": "chart",
                    "score": 9.0,
                    "track": {
                        "id": 1,
                        "kind": "track",
                        "title": "Wrapped",
                        "duration": 210000,
                        "media": { "transcodings": [{ "url": "https://api-v2.soundcloud.com/media/1" }] },
                        "user": { "id": 100, "username": "Artist One" }
                    }
                },
                {
                    "id": 2,
                    "title": "Direct",
                    "kind": "track",
                    "description": "Long description skipped via IgnoredAny",
                    "visuals": { "urn": "soundcloud:visuals:2", "visuals": [] }
                },
                {
                    "type": "playlist",
                    "playlist": { "id": 3, "tracks": [{ "id": 999, "title": "Nested" }] }
                },
                {
                    "kind": "playlist",
                    "id": 4,
                    "title": "Unwrapped Set"
                },
                {
                    "track": { "id": 1, "title": "Dup" }
                }
            ],
            "next_href": "https://api-v2.soundcloud.com/charts?offset=30"
        }"#;

        let chart_page: TrackCollectionPageDto =
            serde_json::from_str(raw_json).expect("chart/related DTO page");
        assert_eq!(
            chart_page.next_href.as_deref(),
            Some("https://api-v2.soundcloud.com/charts?offset=30")
        );
        let tracks = entries_to_tracks(chart_page.collection);
        assert_eq!(tracks.iter().map(|t| t.id).collect::<Vec<_>>(), vec![1, 2]);
        assert_eq!(tracks[0].artist, "Artist One");
        assert_eq!(tracks[0].duration_ms, 210_000);

        let stream_page: StreamPageDto =
            serde_json::from_str(raw_json).expect("stream DTO page");
        let stream_only = stream_items_to_tracks(stream_page.collection);
        assert_eq!(stream_only.iter().map(|t| t.id).collect::<Vec<_>>(), vec![1]);
    }

    #[test]
    fn chart_urls_cover_trending_genre_and_newest() {
        assert!(chart_url(ChartKind::Trending, 0).contains("/charts?kind=trending"));
        let genre = chart_url(ChartKind::Trending, 1);
        assert!(genre.contains("/search/tracks?") && genre.contains("filter.genre_or_tag=hip-hop"));
        assert!(chart_url(ChartKind::Newest, 0).contains("/recent-tracks/all?"));
        assert!(chart_url(ChartKind::Newest, 3).contains("/recent-tracks/house?"));
    }

    #[test]
    fn is_resolvable_music_url_recognizes_soundcloud_spotify_and_youtube() {
        assert!(is_resolvable_music_url("https://soundcloud.com/artist/track"));
        assert!(is_resolvable_music_url(
            "https://open.spotify.com/intl-vi/playlist/37i9dQZF1DXcBWIGoYBM5M?si=123"
        ));
        assert!(is_resolvable_music_url("spotify:album:4yP0hdKOZPNshxUOjY0cZj"));
        assert!(is_resolvable_music_url(
            "https://music.youtube.com/playlist?list=PLFgquLnL59alCl_2TQvOiD5Vgm1hCaGSI"
        ));
        assert!(is_resolvable_music_url("https://youtu.be/dQw4w9WgXcQ"));
        assert!(!is_resolvable_music_url("lofi chill beats"));
    }
}
