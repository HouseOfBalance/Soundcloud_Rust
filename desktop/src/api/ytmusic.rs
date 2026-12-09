//! [ytm-search] Pure-Rust YouTube Music InnerTube Search & Official SoundCloud Stream Resolver.
//!
//! Queries YouTube Music's public `WEB_REMIX` InnerTube endpoints (`youtubei/v1/search` and
//! `youtubei/v1/browse`) reusing `SoundCloudClient`'s shared `reqwest::Client` (zero extra TLS
//! stores, zero WebView, zero new crates), then resolves canonical songs to playable SoundCloud
//! `Track`s with bounded concurrency (`<= 4` in-flight requests), a 256-entry LRU cache, and a
//! sharp anti-cover / anti-karaoke / anti-preview official scorer.

use std::collections::HashSet;
use std::future::Future;
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::future::join_all;
use reqwest::header::{HeaderValue, ACCEPT, CONTENT_TYPE, ORIGIN, REFERER, USER_AGENT};
use reqwest::Method;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::Semaphore;
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

use crate::api::catalog::{
    compact_artwork_url, map_raw_track, normalize_nfc, RawPublisherMetaDto, RawTrackDto, RawUserDto,
};
use crate::api::{
    read_response_bytes_capped, SoundCloudClient, MAX_INNERTUBE_JSON_BYTES, SC_API_V2,
    SC_USER_AGENT,
};
use crate::models::{Playlist, Track};

pub const YTM_ORIGIN: &str = "https://music.youtube.com";
pub const YTM_REFERER: &str = "https://music.youtube.com/";
pub const YTM_SEARCH_URL: &str = "https://music.youtube.com/youtubei/v1/search?prettyPrint=false";
pub const YTM_BROWSE_URL: &str = "https://music.youtube.com/youtubei/v1/browse?prettyPrint=false";
pub const YTM_CLIENT_NAME: &str = "WEB_REMIX";
pub const YTM_CLIENT_VERSION: &str = "1.20250310.01.00";

/// InnerTube `WEB_REMIX` search filter `params` for Official Songs.
pub const YTM_SONGS_PARAMS: &str = "EgWKAQIIAWoKEAkQBRAKEAMQBA%3D%3D";
/// InnerTube `WEB_REMIX` search filter `params` for Community & Featured Playlists.
pub const YTM_PLAYLISTS_PARAMS: &str = "EgeKAQQoAEABagoQAxAEEAoQCRAF";

/// Maximum concurrent SoundCloud `/search/tracks` queries across Search, Import & Smart Radio.
pub const MAX_RESOLVE_CONCURRENCY: usize = 4;
/// Bounded unified global LRU cache capacity for resolved SoundCloud `Track`s.
pub const CANONICAL_CACHE_CAPACITY: usize = 320;
/// Bounded LRU capacity for clicked YT Music search playlist browseId metadata.
const YTM_PLAYLIST_REGISTRY_CAPACITY: usize = 64;
/// Tightened InnerTube HTTP timeout (`5s`) so degraded 3G connections fail fast.
pub const INNERTUBE_REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// Cooldown duration (`45s`) when `music.youtube.com` fails to connect or times out.
pub const YTM_CIRCUIT_BREAKER_COOLDOWN_SECS: u64 = 45;
/// Shared lock-free UNIX timestamp until which `music.youtube.com` InnerTube calls fast-fail.
pub static YTM_BACKOFF_UNTIL_UNIX: AtomicU64 = AtomicU64::new(0);
/// Sentinel derivative mask indicating generic derivative-allowed mode without a specific bit.
pub const DERIVATIVE_MASK_ANY: u16 = u16::MAX;
/// Heavy InnerTube JSON keys skipped via `serde::de::IgnoredAny` during streaming deserialization.
#[cfg_attr(not(test), allow(dead_code))]
pub const INNERTUBE_NOISE_KEYS: &[&str] = &[
    "frameworkUpdates",
    "responseContext",
    "menu",
    "loggingDirectives",
    "trackingParams",
    "clickTrackingParams",
    "engagementPanels",
    "topbar",
    "adPlacements",
];
/// Default number of canonical YouTube Music songs resolved per search page.
pub const DEFAULT_YTM_RESOLVE_LIMIT: usize = 15;
/// Maximum tracks resolved when opening a YouTube Music playlist or album.
pub const DEFAULT_YTM_PLAYLIST_TRACK_LIMIT: usize = 20;
/// Top-byte tag (`0x54`) identifying synthetic `u64` playlist IDs backed by YouTube Music `browseId`s.
/// Kept strictly `< i64::MAX` (`0x54 << 56`, matching `0x51..=0x53` imported tags) so Android JSON & signed `Long` preserve all 64 bits.
pub const YTM_PLAYLIST_TAG: u64 = 0x54;
pub const YTM_PLAYLIST_ID_BIT: u64 = YTM_PLAYLIST_TAG << 56;

/// Minimum score required to accept a SoundCloud candidate for a `CanonicalSong`.
const MIN_ACCEPT_CANDIDATE_SCORE: i32 = 15;
/// High-confidence score threshold above which primary-artist search skips broad title fallback.
const HIGH_CONFIDENCE_OFFICIAL_SCORE: i32 = 85;

/// Clean canonical song metadata parsed from YouTube Music InnerTube.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanonicalSong {
    pub video_id: String,
    pub title: String,
    pub artist: String,
    pub duration_ms: u64,
    pub artwork_url: Option<String>,
}

/// Enriched SoundCloud search candidate preserving verified/publisher signals alongside `Track`.
#[derive(Debug, Clone)]
pub struct ScCandidate {
    pub track: Track,
    pub uploader: String,
    pub uploader_permalink: String,
    pub publisher_artist: Option<String>,
    pub uploader_verified: bool,
    pub had_track_artwork: bool,
    pub playback_count: u64,
}

#[derive(Debug, Clone)]
struct YtmPlaylistEntry {
    browse_id: String,
    creator: String,
    artwork_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct YtmScUserDto {
    id: Option<u64>,
    urn: Option<String>,
    username: Option<String>,
    permalink: Option<String>,
    avatar_url: Option<String>,
    #[serde(default)]
    verified: bool,
}

#[derive(Debug, Deserialize)]
struct YtmScTrackDto {
    id: u64,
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
    #[serde(default)]
    playback_count: Option<u64>,
    publisher_metadata: Option<RawPublisherMetaDto>,
    user: Option<YtmScUserDto>,
}

#[derive(Debug, Deserialize)]
struct YtmScSearchPageDto {
    #[serde(default)]
    collection: Vec<YtmScTrackDto>,
}

impl YtmScTrackDto {
    fn into_candidate(self) -> Option<ScCandidate> {
        let had_track_artwork = self
            .artwork_url
            .as_deref()
            .is_some_and(|u| !u.trim().is_empty() && !u.contains("default_avatar"));
        let publisher_artist = self
            .publisher_metadata
            .as_ref()
            .and_then(|p| p.artist.as_deref())
            .map(normalize_nfc)
            .filter(|s| !s.is_empty());
        let uploader = self
            .user
            .as_ref()
            .and_then(|u| u.username.as_deref())
            .map(normalize_nfc)
            .unwrap_or_default();
        let uploader_permalink = self
            .user
            .as_ref()
            .and_then(|u| u.permalink.as_deref())
            .unwrap_or_default()
            .to_string();
        let uploader_verified = self.user.as_ref().is_some_and(|u| u.verified);
        let playback_count = self.playback_count.unwrap_or(0);

        let raw = RawTrackDto {
            id: self.id,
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
            user: self.user.map(|u| RawUserDto {
                id: u.id,
                urn: u.urn,
                username: u.username,
                avatar_url: u.avatar_url,
            }),
        };
        let track = map_raw_track(raw, false)?;
        Some(ScCandidate {
            track,
            uploader,
            uploader_permalink,
            publisher_artist,
            uploader_verified,
            had_track_artwork,
            playback_count,
        })
    }
}

struct UnifiedTrackCache {
    tracks: lru::LruCache<String, Track>,
    by_video_id: lru::LruCache<String, String>,
}

static UNIFIED_TRACK_CACHE: OnceLock<Mutex<UnifiedTrackCache>> = OnceLock::new();
static GLOBAL_RESOLVE_SEMAPHORE: OnceLock<Semaphore> = OnceLock::new();
static YTM_PLAYLIST_REGISTRY: OnceLock<Mutex<lru::LruCache<u64, YtmPlaylistEntry>>> =
    OnceLock::new();
static REMAINING_SONGS_CACHE: OnceLock<Mutex<(String, Vec<CanonicalSong>)>> = OnceLock::new();

fn unified_cache() -> &'static Mutex<UnifiedTrackCache> {
    UNIFIED_TRACK_CACHE.get_or_init(|| {
        let cap = NonZeroUsize::new(CANONICAL_CACHE_CAPACITY).expect("non-zero capacity");
        Mutex::new(UnifiedTrackCache {
            tracks: lru::LruCache::new(cap),
            by_video_id: lru::LruCache::new(cap),
        })
    })
}

/// Shared process-wide semaphore capping concurrent SoundCloud resolver queries across
/// YT Music Search, External Link Import, and Smart Radio Automix at `<= 4`.
pub fn global_resolve_semaphore() -> &'static Semaphore {
    GLOBAL_RESOLVE_SEMAPHORE.get_or_init(|| Semaphore::new(MAX_RESOLVE_CONCURRENCY))
}

#[inline]
pub(crate) fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[inline]
pub fn is_ytm_in_backoff_at(now_unix: u64) -> bool {
    YTM_BACKOFF_UNTIL_UNIX.load(Ordering::Acquire) > now_unix
}

#[inline]
pub fn is_ytm_in_backoff() -> bool {
    is_ytm_in_backoff_at(current_unix_secs())
}

#[inline]
pub fn trip_ytm_backoff_at(now_unix: u64) {
    let until = now_unix.saturating_add(YTM_CIRCUIT_BREAKER_COOLDOWN_SECS);
    YTM_BACKOFF_UNTIL_UNIX.fetch_max(until, Ordering::AcqRel);
}

#[inline]
pub fn trip_ytm_backoff() {
    trip_ytm_backoff_at(current_unix_secs());
}

#[inline]
#[cfg_attr(not(test), allow(dead_code))]
pub fn clear_ytm_backoff() {
    YTM_BACKOFF_UNTIL_UNIX.store(0, Ordering::Release);
}

#[inline]
pub fn is_innertube_noise_key(key: &str) -> bool {
    matches!(
        key,
        "frameworkUpdates"
            | "responseContext"
            | "menu"
            | "loggingDirectives"
            | "trackingParams"
            | "clickTrackingParams"
            | "engagementPanels"
            | "topbar"
            | "adPlacements"
    )
}

enum SlimMapKey {
    Skip,
    Keep(String),
}

impl<'de> Deserialize<'de> for SlimMapKey {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct KeyVisitor;
        impl<'de> serde::de::Visitor<'de> for KeyVisitor {
            type Value = SlimMapKey;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a JSON object key")
            }

            fn visit_borrowed_str<E: serde::de::Error>(self, v: &'de str) -> Result<Self::Value, E> {
                if is_innertube_noise_key(v) {
                    Ok(SlimMapKey::Skip)
                } else {
                    Ok(SlimMapKey::Keep(v.to_owned()))
                }
            }

            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                if is_innertube_noise_key(v) {
                    Ok(SlimMapKey::Skip)
                } else {
                    Ok(SlimMapKey::Keep(v.to_owned()))
                }
            }

            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> {
                if is_innertube_noise_key(&v) {
                    Ok(SlimMapKey::Skip)
                } else {
                    Ok(SlimMapKey::Keep(v))
                }
            }
        }
        deserializer.deserialize_str(KeyVisitor)
    }
}

/// Streaming `DeserializeSeed` for InnerTube JSON payloads that discards multi-megabyte noise
/// subtrees (`frameworkUpdates`, `menu`, `trackingParams`, etc.) via `serde::de::IgnoredAny`.
#[derive(Clone, Copy)]
pub struct SlimJsonSeed;

impl<'de> serde::de::DeserializeSeed<'de> for SlimJsonSeed {
    type Value = Value;

    fn deserialize<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct SlimVisitor;

        impl<'de> serde::de::Visitor<'de> for SlimVisitor {
            type Value = Value;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any valid JSON value")
            }

            fn visit_bool<E>(self, v: bool) -> Result<Self::Value, E> {
                Ok(Value::Bool(v))
            }

            fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
                Ok(Value::Number(v.into()))
            }

            fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
                Ok(Value::Number(v.into()))
            }

            fn visit_f64<E>(self, v: f64) -> Result<Self::Value, E> {
                Ok(serde_json::Number::from_f64(v)
                    .map(Value::Number)
                    .unwrap_or(Value::Null))
            }

            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(Value::String(v.to_owned()))
            }

            fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
                Ok(Value::String(v))
            }

            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(Value::Null)
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(Value::Null)
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: serde::de::SeqAccess<'de>,
            {
                let mut vec = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(64));
                while let Some(elem) = seq.next_element_seed(SlimJsonSeed)? {
                    vec.push(elem);
                }
                Ok(Value::Array(vec))
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                let mut values = serde_json::Map::new();
                while let Some(key) = map.next_key::<SlimMapKey>()? {
                    match key {
                        SlimMapKey::Skip => {
                            map.next_value::<serde::de::IgnoredAny>()?;
                        }
                        SlimMapKey::Keep(k) => {
                            let val = map.next_value_seed(SlimJsonSeed)?;
                            values.insert(k, val);
                        }
                    }
                }
                Ok(Value::Object(values))
            }
        }

        deserializer.deserialize_any(SlimVisitor)
    }
}

/// Parses an InnerTube JSON byte slice (`<= 2.5 MB`) into a slim [`serde_json::Value`],
/// skipping heavy tracking/menu/frameworkUpdates subtrees with zero DOM allocations.
pub fn parse_slim_innertube_slice(bytes: &[u8]) -> Result<Value, String> {
    if bytes.len() > MAX_INNERTUBE_JSON_BYTES {
        return Err(format!(
            "InnerTube JSON exceeds {MAX_INNERTUBE_JSON_BYTES}-byte limit ({} bytes)",
            bytes.len()
        ));
    }
    let mut de = serde_json::Deserializer::from_slice(bytes);
    let val = serde::de::DeserializeSeed::deserialize(SlimJsonSeed, &mut de)
        .map_err(|e| format!("InnerTube JSON parse error: {e}"))?;
    de.end()
        .map_err(|e| format!("InnerTube JSON trailing error: {e}"))?;
    Ok(val)
}

fn playlist_registry() -> &'static Mutex<lru::LruCache<u64, YtmPlaylistEntry>> {
    YTM_PLAYLIST_REGISTRY.get_or_init(|| {
        Mutex::new(lru::LruCache::new(
            NonZeroUsize::new(YTM_PLAYLIST_REGISTRY_CAPACITY).expect("non-zero capacity"),
        ))
    })
}

fn remaining_songs_store() -> &'static Mutex<(String, Vec<CanonicalSong>)> {
    REMAINING_SONGS_CACHE.get_or_init(|| Mutex::new((String::new(), Vec::new())))
}

fn format_derivative_mode(mask: u16) -> String {
    match mask {
        0 => "o".to_string(),
        DERIVATIVE_MASK_ANY => "d".to_string(),
        m => format!("d{m:02x}"),
    }
}

/// Extracts the normalized ASCII-folded primary artist for unified cross-module cache keys.
pub fn canonical_primary_artist(artist: &str) -> String {
    let first = crate::api::smart_radio::extract_artist_collaborators(artist)
        .into_iter()
        .next()
        .unwrap_or_default();
    if matches!(
        first.as_str(),
        "spotify" | "youtube" | "youtube music" | "unknown" | "unknown artist" | "various artists"
    ) {
        String::new()
    } else {
        first
    }
}

/// Computes the canonical `(derivative_mode, folded_title_sig, primary_artist)` cache key shared
/// across YT Music Search, Spotify/YouTube Link Import, and Smart Radio Automix.
pub fn unified_canonical_cache_key(title: &str, artist: &str, derivative_mask: u16) -> String {
    let mode = format_derivative_mode(derivative_mask);
    let sig = crate::api::smart_radio::canonical_song_signature(title, artist);
    let mut folded_sig = fold_search_text(&sig);
    if folded_sig.is_empty() {
        folded_sig = fold_search_text(title);
    }
    let primary_artist = canonical_primary_artist(artist);
    format!("{mode}:{folded_sig}|{primary_artist}")
}

fn video_alias_key(source_id: &str, derivative_mask: u16) -> Option<String> {
    let trimmed = source_id.trim();
    if trimmed.is_empty() {
        None
    } else {
        let mode = format_derivative_mode(derivative_mask);
        Some(format!("vid:{trimmed}:{mode}"))
    }
}

/// Looks up a resolved SoundCloud [`Track`] in the shared 320-entry cache, checking the secondary
/// `vid:{video_id}:{mode}` alias first and then the canonical `(mode, folded_title_sig, primary_artist)` key.
pub fn unified_track_cache_get(
    source_id: Option<&str>,
    title: &str,
    artist: &str,
    derivative_mask: u16,
) -> Option<Track> {
    let vid_key = source_id.and_then(|id| video_alias_key(id, derivative_mask));
    let mut guard = unified_cache().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(ref vk) = vid_key {
        if let Some(canon_key) = guard.by_video_id.get(vk).cloned() {
            if let Some(track) = guard.tracks.get(&canon_key).cloned() {
                return Some(track);
            }
        }
    }
    if title.trim().is_empty() {
        return vid_key.and_then(|vk| guard.tracks.get(&vk).cloned());
    }
    let canon_key = unified_canonical_cache_key(title, artist, derivative_mask);
    let hit = guard.tracks.get(&canon_key).cloned();
    if let (Some(_), Some(vk)) = (&hit, vid_key) {
        guard.by_video_id.put(vk, canon_key);
    }
    hit
}

/// Inserts a resolved SoundCloud [`Track`] into the shared 320-entry cache under its canonical
/// `(mode, folded_title_sig, primary_artist)` key and optional secondary `vid:{video_id}:{mode}` alias.
pub fn unified_track_cache_put(
    source_id: Option<&str>,
    title: &str,
    artist: &str,
    derivative_mask: u16,
    track: Track,
) {
    let vid_key = source_id.and_then(|id| video_alias_key(id, derivative_mask));
    let canon_key = if title.trim().is_empty() {
        vid_key
            .clone()
            .unwrap_or_else(|| unified_canonical_cache_key(title, artist, derivative_mask))
    } else {
        unified_canonical_cache_key(title, artist, derivative_mask)
    };
    let mut guard = unified_cache().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(vk) = vid_key {
        guard.by_video_id.put(vk, canon_key.clone());
    }
    guard.tracks.put(canon_key, track);
}

/// Computes the global LRU cache key for a `(CanonicalSong, query_intent_mask)` pair so explicit
/// `"cover"` / `"remix"` queries never collide with clean official-track cache entries.
#[cfg_attr(not(test), allow(dead_code))]
pub fn canonical_cache_key(song: &CanonicalSong, user_query: &str) -> String {
    let mask = requested_derivative_mask(user_query) | requested_derivative_mask(&song.title);
    unified_canonical_cache_key(&song.title, &song.artist, mask)
}

pub fn canonical_cache_get(song: &CanonicalSong, user_query: &str) -> Option<Track> {
    let mask = requested_derivative_mask(user_query) | requested_derivative_mask(&song.title);
    let vid = (!song.video_id.trim().is_empty()).then_some(song.video_id.trim());
    unified_track_cache_get(vid, &song.title, &song.artist, mask)
}

pub fn canonical_cache_put(song: &CanonicalSong, user_query: &str, track: Track) {
    let mask = requested_derivative_mask(user_query) | requested_derivative_mask(&song.title);
    let vid = (!song.video_id.trim().is_empty()).then_some(song.video_id.trim());
    unified_track_cache_put(vid, &song.title, &song.artist, mask, track);
}

/// Synchronizes `liked` state across all cached `Track` entries in `UNIFIED_TRACK_CACHE`.
pub fn unified_track_cache_set_liked(track_id: u64, liked: bool) {
    let mut guard = unified_cache().lock().unwrap_or_else(|e| e.into_inner());
    for (_, track) in guard.tracks.iter_mut() {
        if track.id == track_id {
            track.liked = liked;
        }
    }
}

/// Clears `UNIFIED_TRACK_CACHE` when auth credentials change so stale `liked` flags or
/// signed-out `track_authorization` tokens are never served across sessions.
pub fn unified_track_cache_clear() {
    let mut guard = unified_cache().lock().unwrap_or_else(|e| e.into_inner());
    guard.tracks.clear();
    guard.by_video_id.clear();
}

/// Deterministic FNV-1a synthetic `u64` playlist ID (`0x54 << 56 | 56-bit hash`, `< i64::MAX`)
/// for a YouTube Music `browseId`.
pub fn ytm_playlist_id(browse_id: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in browse_id.trim().as_bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    YTM_PLAYLIST_ID_BIT | (hash & 0x00FF_FFFF_FFFF_FFFF)
}

#[inline]
pub const fn is_ytm_playlist_id(playlist_id: u64) -> bool {
    (playlist_id >> 56) == YTM_PLAYLIST_TAG
}

#[inline]
pub fn is_synthetic_playlist_id(playlist_id: u64) -> bool {
    is_ytm_playlist_id(playlist_id)
        || crate::api::external_import::is_imported_playlist_id(playlist_id)
}

fn register_ytm_playlist(
    browse_id: &str,
    creator: &str,
    artwork_url: Option<String>,
) -> u64 {
    let normalized = normalize_browse_id(browse_id);
    let id = ytm_playlist_id(&normalized);
    if let Ok(mut reg) = playlist_registry().lock() {
        reg.put(
            id,
            YtmPlaylistEntry {
                browse_id: normalized,
                creator: creator.to_string(),
                artwork_url,
            },
        );
    }
    id
}

fn lookup_ytm_playlist(playlist_id: u64) -> Option<YtmPlaylistEntry> {
    playlist_registry()
        .lock()
        .ok()
        .and_then(|mut reg| reg.get(&playlist_id).cloned())
}

pub fn normalize_browse_id(raw: &str) -> String {
    let trimmed = raw.trim();
    if (trimmed.starts_with("PL") || trimmed.starts_with("RDCLAK") || trimmed.starts_with("OLAK5uy_"))
        && !trimmed.starts_with("VL")
    {
        format!("VL{trimmed}")
    } else {
        trimmed.to_string()
    }
}

// ── Text Folding, Derivative Detection & Candidate Scoring ────────────────────

/// Folds Vietnamese & Latin diacritics (`Đ/đ -> d`, `Thuý/Thúy -> thuy`), lowercases, and
/// collapses punctuation into single-spaced alphanumeric words.
pub fn fold_search_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.nfd() {
        if is_combining_mark(ch) {
            continue;
        }
        let mapped = match ch {
            'đ' | 'Đ' => 'd',
            c if c.is_alphanumeric() => c.to_lowercase().next().unwrap_or(c),
            _ => ' ',
        };
        if mapped == ' ' {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(mapped);
            prev_space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn significant_tokens(folded: &str) -> Vec<&str> {
    folded
        .split_whitespace()
        .filter(|t| {
            !matches!(
                *t,
                "feat" | "ft" | "va" | "and" | "x" | "with" | "prod" | "the" | "official" | "topic"
            )
        })
        .collect()
}

const MASK_COVER: u16 = 1 << 0;
const MASK_REMIX: u16 = 1 << 1;
const MASK_KARAOKE: u16 = 1 << 2;
const MASK_LIVE: u16 = 1 << 3;
const MASK_SPEED: u16 = 1 << 4;
const MASK_LOFI: u16 = 1 << 5;
const MASK_MASHUP: u16 = 1 << 6;
const MASK_RINGTONE: u16 = 1 << 7;
const MASK_INSTRUMENT: u16 = 1 << 8;
const MASK_NO_VOCAL: u16 = MASK_KARAOKE | MASK_INSTRUMENT;

const DERIVATIVE_RULES: &[(u16, &[&str])] = &[
    (MASK_COVER, &["cover", "acoustic"]),
    (
        MASK_REMIX,
        &["remix", "vinahouse", "vina house", "bootleg", "club mix"],
    ),
    (
        MASK_KARAOKE,
        &[
            "karaoke",
            "beat",
            "beat chuan",
            "instrumental",
            "backing track",
            "off vocal",
            "no vocal",
            "no vocals",
            "vocal off",
            "minus one",
            "accompaniment",
            "inst",
            "nhac nen",
            "nhac khong loi",
            "khong loi",
            "tach loi",
            "nhac dem",
        ],
    ),
    (
        MASK_INSTRUMENT,
        &[
            "guitar",
            "guitar dem",
            "guitar cover",
            "guitar solo",
            "fingerstyle",
            "piano",
            "piano ver",
            "piano version",
            "piano cover",
            "piano solo",
            "sao truc",
            "flute",
            "kalimba",
            "music box",
            "violin",
            "cello",
            "saxophone",
            "harmonica",
            "dan tranh",
            "guzheng",
            "organ",
        ],
    ),
    (MASK_LIVE, &["live", "nhac song", "keo keo", "fancam"]),
    (
        MASK_SPEED,
        &[
            "slowed",
            "reverb",
            "sped up",
            "speed up",
            "nightcore",
            "8d",
        ],
    ),
    (MASK_LOFI, &["lofi", "lo fi"]),
    (
        MASK_MASHUP,
        &["mashup", "megamix", "nonstop", "lien khuc"],
    ),
    (MASK_RINGTONE, &["nhac chuong", "ringtone"]),
];

/// Zero-allocation whole-word / whole-phrase scan on space-folded text.
/// Safe for ASCII and multi-byte UTF-8 because `' '` (`0x20`) never occurs inside UTF-8 codepoints.
#[inline]
pub(crate) fn contains_whole_phrase(folded_haystack: &str, phrase: &str) -> bool {
    let phrase = phrase.trim_matches(' ');
    if phrase.is_empty() || folded_haystack.len() < phrase.len() {
        return false;
    }
    let hay_bytes = folded_haystack.as_bytes();
    let needle_len = phrase.len();
    let mut offset = 0usize;
    while offset + needle_len <= hay_bytes.len() {
        let Some(rel) = folded_haystack[offset..].find(phrase) else {
            return false;
        };
        let start = offset + rel;
        let end = start + needle_len;
        let left_ok = start == 0 || hay_bytes[start - 1] == b' ';
        let right_ok = end == hay_bytes.len() || hay_bytes[end] == b' ';
        if left_ok && right_ok {
            return true;
        }
        match hay_bytes[start..].iter().position(|&b| b == b' ') {
            Some(sp) => offset = start + sp + 1,
            None => return false,
        }
    }
    false
}

#[inline]
fn derivative_mask_from_folded(folded: &str) -> u16 {
    if folded.is_empty() {
        return 0;
    }
    let mut mask = 0u16;
    for &(bit, phrases) in DERIVATIVE_RULES {
        if phrases.iter().any(|p| contains_whole_phrase(folded, p)) {
            mask |= bit;
        }
    }
    mask
}

/// Returns a bitmask of derivative categories (`cover`, `remix`, `karaoke`, `live`, `slowed`,
/// `sped up`, `nightcore`, `lofi`, `8d`, `beat`, `instrumental`, `nhạc sống`, `mashup`, etc.)
/// present as whole words/phrases in `text`.
pub fn requested_derivative_mask(text: &str) -> u16 {
    let folded = fold_search_text(text);
    derivative_mask_from_folded(&folded)
}

/// Strips bracketed promo/derivative tags (`(Cover)`, `[Remix]`, etc.) and folds text.
fn strip_brackets_folded(raw_title: &str) -> String {
    let mut trimmed = String::with_capacity(raw_title.len());
    let mut depth = 0usize;
    for ch in raw_title.chars() {
        match ch {
            '(' | '[' | '{' | '【' => depth += 1,
            ')' | ']' | '}' | '】' => depth = depth.saturating_sub(1),
            _ if depth == 0 => trimmed.push(ch),
            _ => {}
        }
    }
    let base = trimmed.split(['|', '/']).next().unwrap_or(&trimmed);
    fold_search_text(base)
}

/// Extracts the core song title from `track` (handling `"Artist - Title"` vs `"Title - Artist"`).
fn extract_seed_song_phrase(track: &Track) -> String {
    let mut no_brackets = String::with_capacity(track.title.len());
    let mut depth = 0usize;
    for ch in track.title.chars() {
        match ch {
            '(' | '[' | '{' | '【' => depth += 1,
            ')' | ']' | '}' | '】' => depth = depth.saturating_sub(1),
            _ if depth == 0 => no_brackets.push(ch),
            _ => {}
        }
    }
    let base = no_brackets.split(['|', '/']).next().unwrap_or(&no_brackets);
    let artist_folded = fold_search_text(&track.artist);
    for sep in [" - ", " – ", " — "] {
        if let Some((lhs, rhs)) = base.split_once(sep) {
            let lhs_f = fold_search_text(lhs);
            let rhs_f = fold_search_text(rhs);
            if !lhs_f.is_empty() && !rhs_f.is_empty() {
                if !artist_folded.is_empty()
                    && (lhs_f.contains(&artist_folded) || artist_folded.contains(&lhs_f))
                {
                    return rhs_f;
                }
                return lhs_f;
            }
        }
    }
    fold_search_text(base)
}

/// Returns `true` when `candidate` appears to be another upload/cover/remix of the exact same
/// song as `seed` (used to keep single-track search Up Next diverse!).
pub fn is_same_song_variant(seed: &Track, candidate: &Track) -> bool {
    if seed.id == candidate.id {
        return true;
    }
    let seed_core = extract_seed_song_phrase(seed);
    let cand_stripped = strip_brackets_folded(&candidate.title);
    if seed_core.is_empty() || cand_stripped.is_empty() {
        return false;
    }
    let word_count = seed_core.split_whitespace().count();
    if word_count < 2 && seed_core.len() < 8 {
        return cand_stripped == seed_core;
    }
    contains_whole_phrase(&cand_stripped, &seed_core)
}

struct PreparedCanonicalTarget {
    user_requested_mask: u16,
    allowed_mask: u16,
    want_title_folded: String,
    want_artist_folded: String,
    compact_want: String,
}

impl PreparedCanonicalTarget {
    fn new(canonical: &CanonicalSong, user_query: &str) -> Self {
        let user_requested_mask = requested_derivative_mask(user_query);
        let want_title_folded = fold_search_text(&canonical.title);
        let mut allowed_mask =
            user_requested_mask | derivative_mask_from_folded(&want_title_folded);
        // Solo-instrument uploads are commonly titled "Piano Cover" / "Guitar Cover".
        if (allowed_mask & MASK_INSTRUMENT) != 0 {
            allowed_mask |= MASK_COVER;
        }
        let want_artist_folded = fold_search_text(&canonical.artist);
        let compact_want: String = significant_tokens(&want_artist_folded).concat();
        Self {
            user_requested_mask,
            allowed_mask,
            want_title_folded,
            want_artist_folded,
            compact_want,
        }
    }
}

fn score_soundcloud_candidate_prepared(
    target: &PreparedCanonicalTarget,
    want_title_tokens: &[&str],
    want_artist_tokens: &[&str],
    canonical_duration_ms: u64,
    cand: &ScCandidate,
    any_full_track_available: bool,
) -> (i32, bool) {
    let cand_title_folded = fold_search_text(&cand.track.title);
    let cand_artist_folded = fold_search_text(&cand.track.artist);
    let cand_uploader_folded = fold_search_text(&cand.uploader);

    let cand_mask = derivative_mask_from_folded(&cand_title_folded)
        | derivative_mask_from_folded(&cand_artist_folded)
        | derivative_mask_from_folded(&cand_uploader_folded);
    let unrequested_mask = cand_mask & !target.allowed_mask;
    let has_unrequested_derivative = unrequested_mask != 0;

    let mut score = 0i32;

    // 1. Heavy Cover / Karaoke / No-Vocal Penalty when unrequested:
    // Unrequested karaoke/instrumental/piano/off-vocal uploads must never masquerade as vocal songs.
    if (unrequested_mask & MASK_NO_VOCAL) != 0 {
        score -= 220;
    } else if has_unrequested_derivative {
        score -= 75;
        if (unrequested_mask & MASK_RINGTONE) != 0 && unrequested_mask.count_ones() >= 2 {
            score -= 15;
        }
    } else if target.user_requested_mask != 0 && (cand_mask & target.user_requested_mask) != 0 {
        // Explicit "cover" / "remix" / "lofi" query bonus when candidate matches requested style
        score += 18;
    }

    // 2. Duration Proximity Bonus / Go+ 29s Stub & DJ-Mix Penalty:
    // Never award full-duration proximity points to a 29-30s Go+ `SNIP` stub whose `duration_ms`
    // came from `full_duration`.
    let cand_ms = cand.track.duration_ms;
    let is_stub = cand_ms <= 32_000 || cand.track.is_go_plus;
    if is_stub && (canonical_duration_ms == 0 || canonical_duration_ms > 40_000) {
        score -= if any_full_track_available { 150 } else { 45 };
    }

    if !is_stub && canonical_duration_ms > 0 && cand_ms > 0 {
        if (cand_ms as f64) > (canonical_duration_ms as f64) * 2.2 {
            score -= 80;
        } else if cand_ms * 2 < canonical_duration_ms {
            score -= 45;
        } else {
            let diff_ms = cand_ms.abs_diff(canonical_duration_ms);
            if diff_ms <= 4_000 {
                score += 45;
            } else if diff_ms <= 12_000 {
                score += 25;
            } else if diff_ms <= 25_000 {
                score += 10;
            } else if diff_ms > 110_000 {
                score -= 35;
            } else if diff_ms > 60_000 {
                score -= 10;
            }
        }
    }

    // 3. Title Normalized Match Bonus (+40 pts)
    if !want_title_tokens.is_empty() {
        let matched = want_title_tokens
            .iter()
            .filter(|&&tok| contains_whole_phrase(&cand_title_folded, tok))
            .count();
        let ratio = matched as f32 / want_title_tokens.len() as f32;
        if matched == want_title_tokens.len() {
            score += 40;
            if cand_title_folded == target.want_title_folded {
                score += 6;
            }
        } else if ratio >= 0.75 {
            score += 26;
        } else if ratio >= 0.50 {
            score += 8;
        } else {
            score -= 60;
        }
    }

    // 4. Artist Normalized Match Bonus (+40 pts) + Verified / Publisher Metadata Boost
    if !want_artist_tokens.is_empty() {
        let pub_folded = cand.publisher_artist.as_deref().map(fold_search_text);
        let matched_artist = want_artist_tokens
            .iter()
            .filter(|&&tok| {
                contains_whole_phrase(&cand_artist_folded, tok)
                    || contains_whole_phrase(&cand_uploader_folded, tok)
                    || pub_folded
                        .as_deref()
                        .is_some_and(|pf| contains_whole_phrase(pf, tok))
                    || contains_whole_phrase(&cand_title_folded, tok)
            })
            .count();

        // Also match compacted SoundCloud handles like `doanthuytrang` or `sontungmtp`
        let handle_match = if target.compact_want.len() >= 5 {
            let compact_uploader: String = cand_uploader_folded
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            if compact_uploader.contains(&target.compact_want) {
                true
            } else {
                let compact_permalink: String = fold_search_text(&cand.uploader_permalink)
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect();
                compact_permalink.contains(&target.compact_want)
            }
        } else {
            false
        };

        if matched_artist == want_artist_tokens.len() || handle_match {
            score += 40;
        } else if matched_artist > 0 {
            let frac = matched_artist as f32 / want_artist_tokens.len() as f32;
            score += ((frac * 36.0).round() as i32).max(16);
        } else {
            score -= 15;
        }

        // Publisher metadata or verified SoundCloud artist profile match
        if let Some(ref pf) = pub_folded {
            if want_artist_tokens
                .iter()
                .any(|&tok| contains_whole_phrase(pf, tok))
            {
                score += 15;
            }
        }
        if cand.uploader_verified && (matched_artist > 0 || handle_match) {
            score += 12;
        }
    }

    // Slight tie-breaker for established official uploads vs 0-play reuploads
    if cand.playback_count >= 500_000 {
        score += 12;
    } else if cand.playback_count >= 100_000 {
        score += 8;
    } else if cand.playback_count >= 10_000 {
        score += 3;
    }

    (score, has_unrequested_derivative)
}

/// Scores a SoundCloud candidate against a YouTube Music [`CanonicalSong`] and `user_query`.
///
/// Returns `(score, has_unrequested_derivative)`.
#[cfg_attr(not(test), allow(dead_code))]
pub fn score_soundcloud_candidate(
    canonical: &CanonicalSong,
    cand: &ScCandidate,
    user_query: &str,
    any_full_track_available: bool,
) -> (i32, bool) {
    let prepared = PreparedCanonicalTarget::new(canonical, user_query);
    let want_title_tokens = significant_tokens(&prepared.want_title_folded);
    let want_artist_tokens = significant_tokens(&prepared.want_artist_folded);
    score_soundcloud_candidate_prepared(
        &prepared,
        &want_title_tokens,
        &want_artist_tokens,
        canonical.duration_ms,
        cand,
        any_full_track_available,
    )
}

/// Selects the highest-scoring SoundCloud candidate for `canonical` and rewrites display
/// metadata (`title`, `artist`, missing `artwork_url`) to YouTube Music's clean canonical values
/// when it is a clean match, preserving SoundCloud's playable stream fields.
pub fn pick_best_soundcloud_match(
    canonical: &CanonicalSong,
    candidates: &[ScCandidate],
    user_query: &str,
) -> Option<(Track, i32)> {
    if candidates.is_empty() {
        return None;
    }
    let prepared = PreparedCanonicalTarget::new(canonical, user_query);
    let any_full_track = candidates.iter().any(|c| {
        if c.track.is_go_plus || c.track.duration_ms <= 32_000 {
            return false;
        }
        let cmask = derivative_mask_from_folded(&fold_search_text(&c.track.title))
            | derivative_mask_from_folded(&fold_search_text(&c.track.artist))
            | derivative_mask_from_folded(&fold_search_text(&c.uploader));
        (cmask & !prepared.allowed_mask & MASK_NO_VOCAL) == 0
    });
    let want_title_tokens = significant_tokens(&prepared.want_title_folded);
    let want_artist_tokens = significant_tokens(&prepared.want_artist_folded);

    let mut best: Option<(i32, bool, &ScCandidate)> = None;
    for cand in candidates {
        let (score, has_unrequested_deriv) = score_soundcloud_candidate_prepared(
            &prepared,
            &want_title_tokens,
            &want_artist_tokens,
            canonical.duration_ms,
            cand,
            any_full_track,
        );
        if best.as_ref().is_none_or(|(b, _, _)| score > *b) {
            best = Some((score, has_unrequested_deriv, cand));
        }
    }

    let (best_score, has_unrequested_deriv, winner_ref) = best?;
    if best_score < MIN_ACCEPT_CANDIDATE_SCORE {
        return None;
    }

    let mut winner_track = winner_ref.track.clone();

    // Rewrite display title & artist to YouTube Music's clean canonical strings when clean official match
    if !has_unrequested_deriv && prepared.user_requested_mask == 0 {
        let clean_title = normalize_nfc(&canonical.title);
        if !clean_title.is_empty() {
            winner_track.title = clean_title;
        }
        let clean_artist = normalize_nfc(&canonical.artist);
        if !clean_artist.is_empty() {
            winner_track.artist = clean_artist;
        }
    }
    if (!winner_ref.had_track_artwork || winner_track.artwork_url.is_none())
        && canonical.artwork_url.is_some()
    {
        winner_track.artwork_url = canonical.artwork_url.clone();
    }

    Some((winner_track, best_score))
}

/// Picks a clean, full-length (`> 40s`), non-Go+, non-derivative vocal mirror candidate on SoundCloud
/// to transparently upgrade a 29-30s `SNIP` Go+ track at playback time.
pub(crate) fn pick_best_clean_vocal_mirror(
    canonical: &CanonicalSong,
    candidates: &[ScCandidate],
    exclude_track_id: u64,
) -> Option<Track> {
    let prepared = PreparedCanonicalTarget::new(canonical, "");
    let want_title_tokens = significant_tokens(&prepared.want_title_folded);
    let want_artist_tokens = significant_tokens(&prepared.want_artist_folded);

    let mut best: Option<(i32, &ScCandidate)> = None;
    for cand in candidates {
        if cand.track.id == exclude_track_id
            || cand.track.is_go_plus
            || cand.track.duration_ms <= 40_000
        {
            continue;
        }
        let (score, has_unrequested_deriv) = score_soundcloud_candidate_prepared(
            &prepared,
            &want_title_tokens,
            &want_artist_tokens,
            canonical.duration_ms,
            cand,
            true,
        );
        if has_unrequested_deriv || score < 35 {
            continue;
        }
        if best.as_ref().is_none_or(|(b, _)| score > *b) {
            best = Some((score, cand));
        }
    }
    best.map(|(_, c)| c.track.clone())
}

/// Re-ranks raw SoundCloud search results using the same anti-cover / anti-karaoke / anti-stub
/// official scorer when `music.youtube.com` is unreachable.
pub fn rerank_soundcloud_tracks_official(tracks: Vec<Track>, user_query: &str) -> Vec<Track> {
    if tracks.len() <= 1 {
        return tracks;
    }
    let any_full = tracks
        .iter()
        .any(|t| !t.is_go_plus && t.duration_ms > 32_000);
    let mut allowed_mask = requested_derivative_mask(user_query);
    if (allowed_mask & MASK_INSTRUMENT) != 0 {
        allowed_mask |= MASK_COVER;
    }
    let want_folded = fold_search_text(user_query);
    let want_tokens = significant_tokens(&want_folded);

    let mut scored: Vec<(i32, usize, Track)> = tracks
        .into_iter()
        .enumerate()
        .map(|(idx, t)| {
            let mut s = 0i32;
            // Preserve slight original relevance gradient for ties
            s += (30usize.saturating_sub(idx)) as i32;

            let title_folded = fold_search_text(&t.title);
            let artist_folded = fold_search_text(&t.artist);
            let mask = derivative_mask_from_folded(&title_folded)
                | derivative_mask_from_folded(&artist_folded);
            let unreq = mask & !allowed_mask;
            if (unreq & MASK_NO_VOCAL) != 0 {
                s -= 200;
            } else if unreq != 0 {
                s -= 75;
            } else if allowed_mask != 0 && (mask & allowed_mask) != 0 {
                s += 18;
            }

            if (t.is_go_plus || t.duration_ms <= 32_000) && any_full {
                s -= 140;
            } else if !t.is_go_plus && (120_000..=420_000).contains(&t.duration_ms) {
                s += 15;
            } else if t.duration_ms > 720_000 {
                s -= 45;
            }

            if !want_tokens.is_empty() {
                let matched = want_tokens
                    .iter()
                    .filter(|&&tok| {
                        contains_whole_phrase(&title_folded, tok)
                            || contains_whole_phrase(&artist_folded, tok)
                    })
                    .count();
                s += ((matched * 40) / want_tokens.len()) as i32;
            }
            (s, idx, t)
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, t)| t).collect()
}

// ── Bounded-Concurrency + Unified LRU Canonical Stream Resolver ───────────────

/// Resolves up to `limit` [`CanonicalSong`] items concurrently (at most `MAX_RESOLVE_CONCURRENCY`
/// = `4` in-flight calls via the process-wide [`global_resolve_semaphore`]), serving repeat songs
/// from the shared 320-entry LRU cache with `0` network calls and deduplicating track IDs.
pub async fn resolve_canonical_songs_with_fetcher<F, Fut>(
    songs: &[CanonicalSong],
    user_query: &str,
    limit: usize,
    fetcher: F,
) -> Vec<Track>
where
    F: Fn(CanonicalSong) -> Fut + Sync,
    Fut: Future<Output = Option<Track>> + Send,
{
    let slice = &songs[..songs.len().min(limit)];
    if slice.is_empty() {
        return Vec::new();
    }

    let sem = global_resolve_semaphore();
    let fetcher_ref = &fetcher;
    let futs = slice.iter().map(|song| {
        let song_cloned = song.clone();
        async move {
            if let Some(cached) = canonical_cache_get(&song_cloned, user_query) {
                return Some(cached);
            }
            let _permit = sem.acquire().await.ok()?;
            // Re-check cache after acquiring semaphore in case a sibling resolved the same song
            if let Some(cached) = canonical_cache_get(&song_cloned, user_query) {
                return Some(cached);
            }
            let resolved = fetcher_ref(song_cloned.clone()).await?;
            canonical_cache_put(&song_cloned, user_query, resolved.clone());
            Some(resolved)
        }
    });

    let resolved_all = join_all(futs).await;
    let mut seen_ids = HashSet::with_capacity(resolved_all.len());
    resolved_all
        .into_iter()
        .flatten()
        .filter(|t| seen_ids.insert(t.id))
        .collect()
}

// ── InnerTube Thumbnail & JSON Response Parsers ───────────────────────────────

/// Upgrades YouTube Music `googleusercontent.com` thumbnails (`=w60-h60` / `=w120-h120`) to crisp
/// `=w226-h226` thumbnails (~12 KB) without pulling multi-megabyte `=s1200` originals.
pub fn upgrade_ytm_thumbnail_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if !trimmed.contains("googleusercontent.com/") {
        return compact_artwork_url(Some(trimmed));
    }

    let slash = trimmed.rfind('/').unwrap_or(0);
    let tail = &trimmed[slash..];
    if let Some(eq_rel) = tail.rfind('=') {
        let eq_pos = slash + eq_rel;
        let param = &trimmed[eq_pos + 1..];
        // Handle `=w60-h60-l90-rj`, `=w120-h120-s-l90-rj`, etc.
        if let Some(after_w) = param.strip_prefix('w') {
            let w_digits = after_w.chars().take_while(char::is_ascii_digit).count();
            if w_digits > 0 {
                let rest_w = &after_w[w_digits..];
                if let Some(after_h) = rest_w.strip_prefix("-h") {
                    let h_digits = after_h.chars().take_while(char::is_ascii_digit).count();
                    if h_digits > 0 {
                        let suffix = &after_h[h_digits..];
                        return Some(format!("{}w226-h226{}", &trimmed[..=eq_pos], suffix));
                    }
                }
            }
        }
        // Handle `=s60` / `=s120` / `=s576` / `=s1200` collage thumbnails
        if let Some(after_s) = param.strip_prefix('s') {
            let s_digits = after_s.chars().take_while(char::is_ascii_digit).count();
            if s_digits > 0 {
                let suffix = &after_s[s_digits..];
                return Some(format!("{}s226{}", &trimmed[..=eq_pos], suffix));
            }
        }
    }
    Some(trimmed.to_string())
}

fn extract_best_thumbnail(thumbnails: Option<&Value>) -> Option<String> {
    let arr = thumbnails?.as_array()?;
    let mut best_url: Option<(&str, u64)> = None;
    for item in arr {
        let Some(url) = item.get("url").and_then(Value::as_str) else {
            continue;
        };
        let w = item.get("width").and_then(Value::as_u64).unwrap_or(0);
        // Prefer thumbnails around 220..=360px before rewriting, else compact fallback
        let rank = if (220..=360).contains(&w) {
            20_000 + w
        } else if (160..220).contains(&w) {
            12_000 + w
        } else if (361..=720).contains(&w) {
            18_000 - w
        } else {
            w.min(9_000)
        };
        if best_url.is_none_or(|(_, b)| rank >= b) {
            best_url = Some((url, rank));
        }
    }
    best_url.and_then(|(u, _)| upgrade_ytm_thumbnail_url(u))
}

/// Parses `"M:SS"` or `"H:MM:SS"` duration strings into milliseconds.
pub fn parse_ytm_duration_ms(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.contains(':') {
        return None;
    }
    let parts: Vec<&str> = trimmed.split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    let mut total_secs = 0u64;
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() || !part.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        if i > 0 && part.len() != 2 {
            return None;
        }
        let val: u64 = part.parse().ok()?;
        if i > 0 && val >= 60 {
            return None;
        }
        total_secs = total_secs.checked_mul(60)?.checked_add(val)?;
    }
    (total_secs > 0).then_some(total_secs * 1000)
}

#[derive(Default)]
struct RunSegment {
    text: String,
    has_artist_link: bool,
    has_album_link: bool,
}

fn split_runs_into_segments(runs: &[Value]) -> Vec<RunSegment> {
    let mut segments: Vec<RunSegment> = Vec::new();
    let mut cur = RunSegment::default();

    for run in runs {
        let Some(txt) = run.get("text").and_then(Value::as_str) else {
            continue;
        };
        if txt.trim() == "•" || txt.trim() == "·" {
            let clean = normalize_nfc(&cur.text);
            if !clean.is_empty() {
                cur.text = clean;
                segments.push(cur);
            }
            cur = RunSegment::default();
            continue;
        }

        let page_type = run
            .pointer(
                "/navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType",
            )
            .and_then(Value::as_str)
            .unwrap_or_default();
        if matches!(
            page_type,
            "MUSIC_PAGE_TYPE_ARTIST" | "MUSIC_PAGE_TYPE_USER_CHANNEL"
        ) {
            cur.has_artist_link = true;
        } else if page_type == "MUSIC_PAGE_TYPE_ALBUM" {
            cur.has_album_link = true;
        }

        // Normalize Vietnamese InnerTube artist joiner `" và "` into `" & "`
        if txt == " và " {
            cur.text.push_str(" & ");
        } else {
            cur.text.push_str(txt);
        }
    }

    let clean = normalize_nfc(&cur.text);
    if !clean.is_empty() {
        cur.text = clean;
        segments.push(cur);
    }
    segments
}

fn is_media_type_label(seg: &str) -> bool {
    let folded = fold_search_text(seg);
    matches!(
        folded.as_str(),
        "song"
            | "bai hat"
            | "video"
            | "album"
            | "ep"
            | "single"
            | "dia don"
            | "playlist"
            | "danh sach phat"
            | "community playlist"
            | "featured playlist"
            | "podcast"
            | "episode"
    )
}

fn is_views_or_plays_segment(seg: &str) -> bool {
    let folded = fold_search_text(seg);
    let has_digit = folded.chars().any(|c| c.is_ascii_digit());
    has_digit
        && (folded.contains("plays")
            || folded.contains("views")
            || folded.contains("luot phat")
            || folded.contains("luot xem")
            || folded.contains("subscribers")
            || folded.contains("nguoi dang ky"))
}

fn parse_track_count_segment(seg: &str) -> Option<usize> {
    let folded = fold_search_text(seg);
    if !(folded.contains("song")
        || folded.contains("track")
        || folded.contains("bai hat")
        || folded.contains("bai"))
    {
        return None;
    }
    let digits: String = folded.chars().filter(char::is_ascii_digit).collect();
    digits.parse::<usize>().ok().filter(|&n| n > 0 && n < 5000)
}

fn clean_artist_label(raw: &str) -> String {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_suffix(" - Topic")
        .or_else(|| trimmed.strip_suffix(" - Chủ đề"))
        .unwrap_or(trimmed);
    normalize_nfc(stripped)
}

fn parse_responsive_song_renderer(
    renderer: &Value,
    fallback_artist: Option<&str>,
    fallback_artwork: Option<&str>,
) -> Option<CanonicalSong> {
    if renderer
        .get("musicItemRendererDisplayPolicy")
        .and_then(Value::as_str)
        == Some("MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT")
    {
        return None;
    }

    let video_id = renderer
        .pointer("/playlistItemData/videoId")
        .and_then(Value::as_str)
        .or_else(|| {
            renderer
                .pointer("/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint/videoId")
                .and_then(Value::as_str)
        })
        .or_else(|| {
            renderer
                .pointer("/flexColumns/0/musicResponsiveListItemFlexColumnRenderer/text/runs/0/navigationEndpoint/watchEndpoint/videoId")
                .and_then(Value::as_str)
        })?
        .trim();
    if video_id.is_empty() {
        return None;
    }

    let flex_cols = renderer.get("flexColumns").and_then(Value::as_array)?;
    let title_runs = flex_cols
        .first()
        .and_then(|c| {
            c.pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs")
                .and_then(Value::as_array)
        })?;
    let raw_title: String = title_runs
        .iter()
        .filter_map(|r| r.get("text").and_then(Value::as_str))
        .collect();
    let title = normalize_nfc(&raw_title);
    if title.is_empty() {
        return None;
    }

    // Duration from fixedColumns first (used on playlist/album browse pages), else flexColumns
    let mut duration_ms = renderer
        .get("fixedColumns")
        .and_then(Value::as_array)
        .and_then(|cols| {
            cols.iter().find_map(|c| {
                let runs = c
                    .pointer("/musicResponsiveListItemFixedColumnRenderer/text/runs")
                    .and_then(Value::as_array)?;
                let txt: String = runs
                    .iter()
                    .filter_map(|r| r.get("text").and_then(Value::as_str))
                    .collect();
                parse_ytm_duration_ms(&txt)
            })
        })
        .unwrap_or(0);

    let mut artist = String::new();
    if let Some(meta_runs) = flex_cols.get(1).and_then(|c| {
        c.pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs")
            .and_then(Value::as_array)
    }) {
        let segments = split_runs_into_segments(meta_runs);
        if duration_ms == 0 {
            if let Some(ms) = segments
                .iter()
                .rev()
                .find_map(|seg| parse_ytm_duration_ms(&seg.text))
            {
                duration_ms = ms;
            }
        }
        if let Some(art_seg) = segments.iter().find(|seg| seg.has_artist_link) {
            artist = clean_artist_label(&art_seg.text);
        } else if let Some(plain_seg) = segments.iter().find(|seg| {
            !seg.has_album_link
                && parse_ytm_duration_ms(&seg.text).is_none()
                && !is_media_type_label(&seg.text)
                && !is_views_or_plays_segment(&seg.text)
        }) {
            artist = clean_artist_label(&plain_seg.text);
        }
    }

    if artist.is_empty() {
        if let Some(fb) = fallback_artist {
            artist = clean_artist_label(fb);
        }
    }

    let artwork_url = extract_best_thumbnail(
        renderer.pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails"),
    )
    .or_else(|| fallback_artwork.and_then(upgrade_ytm_thumbnail_url));

    Some(CanonicalSong {
        video_id: video_id.to_string(),
        title,
        artist,
        duration_ms,
        artwork_url,
    })
}

fn collect_shelf_items<'a>(root: &'a Value, out: &mut Vec<&'a Value>) {
    match root {
        Value::Object(map) => {
            if map.contains_key("musicResponsiveListItemRenderer")
                || map.contains_key("musicTwoRowItemRenderer")
            {
                out.push(root);
                return;
            }
            for v in map.values() {
                collect_shelf_items(v, out);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                collect_shelf_items(v, out);
            }
        }
        _ => {}
    }
}

/// Parses an InnerTube `youtubei/v1/search` JSON payload into deduplicated [`CanonicalSong`]s.
pub fn parse_ytm_search_songs(payload: &Value) -> Vec<CanonicalSong> {
    let mut nodes = Vec::new();
    if let Some(contents) = payload.get("contents") {
        collect_shelf_items(contents, &mut nodes);
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for node in nodes {
        let Some(renderer) = node.get("musicResponsiveListItemRenderer") else {
            continue;
        };
        if let Some(song) = parse_responsive_song_renderer(renderer, None, None) {
            if seen.insert(song.video_id.clone()) {
                out.push(song);
            }
        }
    }
    out
}

fn parse_playlist_item_node(node: &Value) -> Option<(Playlist, String)> {
    if let Some(r) = node.get("musicResponsiveListItemRenderer") {
        let browse_id = r
            .pointer("/navigationEndpoint/browseEndpoint/browseId")
            .and_then(Value::as_str)?
            .trim();
        if !(browse_id.starts_with("VL")
            || browse_id.starts_with("PL")
            || browse_id.starts_with("MPREb_")
            || browse_id.starts_with("RDCLAK"))
        {
            return None;
        }
        let page_type = r
            .pointer(
                "/navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType",
            )
            .and_then(Value::as_str)
            .unwrap_or_default();
        let is_album = browse_id.starts_with("MPREb_") || page_type == "MUSIC_PAGE_TYPE_ALBUM";

        let flex_cols = r.get("flexColumns").and_then(Value::as_array)?;
        let title_runs = flex_cols
            .first()
            .and_then(|c| {
                c.pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs")
                    .and_then(Value::as_array)
            })?;
        let raw_title: String = title_runs
            .iter()
            .filter_map(|x| x.get("text").and_then(Value::as_str))
            .collect();
        let title = normalize_nfc(&raw_title);
        if title.is_empty() {
            return None;
        }

        let mut creator = String::new();
        let mut track_count = 0usize;
        if let Some(meta_runs) = flex_cols.get(1).and_then(|c| {
            c.pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs")
                .and_then(Value::as_array)
        }) {
            let segs = split_runs_into_segments(meta_runs);
            for seg in &segs {
                if track_count == 0 {
                    if let Some(n) = parse_track_count_segment(&seg.text) {
                        track_count = n;
                        continue;
                    }
                }
                if creator.is_empty()
                    && !is_media_type_label(&seg.text)
                    && !is_views_or_plays_segment(&seg.text)
                {
                    creator = clean_artist_label(&seg.text);
                }
            }
        }
        if creator.is_empty() {
            creator = "YouTube Music".to_string();
        }
        let artwork_url = extract_best_thumbnail(
            r.pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails"),
        );
        let norm_bid = normalize_browse_id(browse_id);
        let id = register_ytm_playlist(&norm_bid, &creator, artwork_url.clone());

        return Some((
            Playlist {
                id,
                title,
                creator,
                creator_id: None,
                is_album,
                artwork_url,
                track_count,
                tracks: Vec::new(),
            },
            norm_bid,
        ));
    }

    if let Some(r) = node.get("musicTwoRowItemRenderer") {
        let browse_id = r
            .pointer("/navigationEndpoint/browseEndpoint/browseId")
            .and_then(Value::as_str)?
            .trim();
        if !(browse_id.starts_with("VL")
            || browse_id.starts_with("PL")
            || browse_id.starts_with("MPREb_")
            || browse_id.starts_with("RDCLAK"))
        {
            return None;
        }
        let is_album = browse_id.starts_with("MPREb_");
        let title_runs = r.pointer("/title/runs").and_then(Value::as_array)?;
        let raw_title: String = title_runs
            .iter()
            .filter_map(|x| x.get("text").and_then(Value::as_str))
            .collect();
        let title = normalize_nfc(&raw_title);
        if title.is_empty() {
            return None;
        }
        let mut creator = String::new();
        if let Some(sub_runs) = r.pointer("/subtitle/runs").and_then(Value::as_array) {
            let segs = split_runs_into_segments(sub_runs);
            if let Some(seg) = segs
                .iter()
                .find(|s| !is_media_type_label(&s.text) && !is_views_or_plays_segment(&s.text))
            {
                creator = clean_artist_label(&seg.text);
            }
        }
        if creator.is_empty() {
            creator = "YouTube Music".to_string();
        }
        let artwork_url = extract_best_thumbnail(
            r.pointer("/thumbnailRenderer/musicThumbnailRenderer/thumbnail/thumbnails"),
        );
        let norm_bid = normalize_browse_id(browse_id);
        let id = register_ytm_playlist(&norm_bid, &creator, artwork_url.clone());
        return Some((
            Playlist {
                id,
                title,
                creator,
                creator_id: None,
                is_album,
                artwork_url,
                track_count: 0,
                tracks: Vec::new(),
            },
            norm_bid,
        ));
    }

    None
}

/// Parses an InnerTube `youtubei/v1/search` JSON payload into YT Music [`Playlist`]s / Albums.
pub fn parse_ytm_search_playlists(payload: &Value) -> Vec<Playlist> {
    let mut nodes = Vec::new();
    if let Some(contents) = payload.get("contents") {
        collect_shelf_items(contents, &mut nodes);
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for node in nodes {
        if let Some((pl, bid)) = parse_playlist_item_node(node) {
            if seen.insert(bid) {
                out.push(pl);
            }
        }
    }
    out
}

fn extract_browse_header_defaults(payload: &Value) -> (Option<String>, Option<String>) {
    // 1. Modern twoColumnBrowseResultsRenderer -> musicResponsiveHeaderRenderer
    let responsive_hdr = payload.pointer(
        "/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/0/musicResponsiveHeaderRenderer",
    );
    if let Some(hdr) = responsive_hdr {
        let artist = hdr
            .pointer("/straplineTextOne/runs")
            .and_then(Value::as_array)
            .and_then(|runs| {
                let segs = split_runs_into_segments(runs);
                segs.first().map(|s| clean_artist_label(&s.text))
            })
            .filter(|s| !s.is_empty());
        let art = extract_best_thumbnail(
            hdr.pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails"),
        );
        if artist.is_some() || art.is_some() {
            return (artist, art);
        }
    }

    // 2. Classic musicDetailHeaderRenderer
    let detail_hdr = payload
        .pointer("/header/musicDetailHeaderRenderer")
        .or_else(|| {
            payload.pointer(
                "/header/musicEditablePlaylistDetailHeaderRenderer/header/musicDetailHeaderRenderer",
            )
        });
    if let Some(hdr) = detail_hdr {
        let artist = hdr
            .pointer("/subtitle/runs")
            .and_then(Value::as_array)
            .and_then(|runs| {
                let segs = split_runs_into_segments(runs);
                segs.into_iter()
                    .find(|s| !is_media_type_label(&s.text))
                    .map(|s| clean_artist_label(&s.text))
            })
            .filter(|s| !s.is_empty());
        let art = extract_best_thumbnail(
            hdr.pointer("/thumbnail/croppedSquareThumbnailRenderer/thumbnail/thumbnails"),
        );
        return (artist, art);
    }

    (None, None)
}

/// Parses an InnerTube `youtubei/v1/browse` playlist/album JSON payload into [`CanonicalSong`]s.
pub fn parse_ytm_browse_songs(
    payload: &Value,
    fallback_creator: Option<&str>,
    fallback_artwork: Option<&str>,
) -> Vec<CanonicalSong> {
    let (hdr_artist, hdr_art) = extract_browse_header_defaults(payload);
    let eff_artist = hdr_artist.as_deref().or(fallback_creator);
    let eff_art = hdr_art.as_deref().or(fallback_artwork);

    let mut nodes = Vec::new();
    if let Some(secondary) =
        payload.pointer("/contents/twoColumnBrowseResultsRenderer/secondaryContents")
    {
        collect_shelf_items(secondary, &mut nodes);
    } else if let Some(contents) = payload.get("contents") {
        collect_shelf_items(contents, &mut nodes);
    }

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for node in nodes {
        let Some(renderer) = node.get("musicResponsiveListItemRenderer") else {
            continue;
        };
        if let Some(song) = parse_responsive_song_renderer(renderer, eff_artist, eff_art) {
            if seen.insert(song.video_id.clone()) {
                out.push(song);
            }
        }
    }
    out
}

fn primary_artist_for_query(artist: &str) -> &str {
    for sep in [" & ", ", ", " ft. ", " ft ", " feat. ", " feat ", " x ", " và "] {
        if let Some((first, _)) = artist.split_once(sep) {
            let trimmed = first.trim();
            if !trimmed.is_empty() {
                return trimmed;
            }
        }
    }
    artist.trim()
}

// ── SoundCloudClient InnerTube & Official Stream Resolver Methods ─────────────

impl SoundCloudClient {
    /// Shared slim InnerTube `POST` helper (`5s` timeout, `<= 2.5 MB` response cap, `SlimJsonSeed`
    /// noise-key skipping, and `45s` `YTM_BACKOFF_UNTIL_UNIX` circuit breaker for `music.youtube.com`).
    pub(crate) async fn post_innertube_slim_json(
        &self,
        endpoint: &str,
        origin: &'static str,
        include_ytm_client_headers: bool,
        body: &Value,
    ) -> Result<Value, String> {
        let is_ytm_host = origin == YTM_ORIGIN || endpoint.starts_with(YTM_ORIGIN);
        if is_ytm_host && is_ytm_in_backoff() {
            return Err("YT Music circuit breaker active (45s offline cooldown)".to_string());
        }

        let referer = if origin == YTM_ORIGIN {
            HeaderValue::from_static(YTM_REFERER)
        } else {
            HeaderValue::from_str(&format!("{origin}/"))
                .unwrap_or_else(|_| HeaderValue::from_static("https://www.youtube.com/"))
        };

        let mut req = self
            .http
            .post(endpoint)
            .header(USER_AGENT, HeaderValue::from_static(SC_USER_AGENT))
            .header(ACCEPT, HeaderValue::from_static("application/json"))
            .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
            .header(ORIGIN, HeaderValue::from_static(origin))
            .header(REFERER, referer);

        if include_ytm_client_headers {
            req = req
                .header("X-YouTube-Client-Name", HeaderValue::from_static("67"))
                .header(
                    "X-YouTube-Client-Version",
                    HeaderValue::from_static(YTM_CLIENT_VERSION),
                );
        }

        let resp = match req
            .timeout(INNERTUBE_REQUEST_TIMEOUT)
            .json(body)
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                if is_ytm_host && (e.is_timeout() || e.is_connect()) {
                    trip_ytm_backoff();
                }
                return Err(format!("InnerTube network error: {e}"));
            }
        };

        let status = resp.status();
        if !status.is_success() {
            return Err(format!("InnerTube HTTP {status}"));
        }

        let bytes = read_response_bytes_capped(resp, MAX_INNERTUBE_JSON_BYTES).await?;
        parse_slim_innertube_slice(&bytes)
    }

    async fn post_ytm_innertube(&self, url: &str, body: &Value) -> Result<Value, String> {
        self.post_innertube_slim_json(url, YTM_ORIGIN, true, body)
            .await
    }

    fn ytm_context(hl: &str) -> Value {
        let clean_hl = if hl.eq_ignore_ascii_case("vi") {
            "vi"
        } else {
            "en"
        };
        json!({
            "client": {
                "clientName": YTM_CLIENT_NAME,
                "clientVersion": YTM_CLIENT_VERSION,
                "hl": clean_hl,
            }
        })
    }

    /// Queries YouTube Music's public InnerTube `search` endpoint for official Songs,
    /// automatically falling back to an unfiltered InnerTube search if the Songs shelf is empty.
    pub async fn search_ytm_songs(
        &self,
        query: &str,
        hl: &str,
    ) -> Result<Vec<CanonicalSong>, String> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }

        let filtered_body = json!({
            "context": Self::ytm_context(hl),
            "query": trimmed,
            "params": YTM_SONGS_PARAMS,
        });
        let filtered_val = self
            .post_ytm_innertube(YTM_SEARCH_URL, &filtered_body)
            .await?;
        let songs = parse_ytm_search_songs(&filtered_val);
        if !songs.is_empty() {
            return Ok(songs);
        }

        let unfiltered_body = json!({
            "context": Self::ytm_context(hl),
            "query": trimmed,
        });
        let unfiltered_val = self
            .post_ytm_innertube(YTM_SEARCH_URL, &unfiltered_body)
            .await?;
        Ok(parse_ytm_search_songs(&unfiltered_val))
    }

    /// Queries YouTube Music's public InnerTube `search` endpoint for Community/Featured Playlists
    /// (with unfiltered shelf fallback).
    pub async fn search_ytm_playlists(
        &self,
        query: &str,
        hl: &str,
    ) -> Result<Vec<Playlist>, String> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }

        let body = json!({
            "context": Self::ytm_context(hl),
            "query": trimmed,
            "params": YTM_PLAYLISTS_PARAMS,
        });
        let val = self.post_ytm_innertube(YTM_SEARCH_URL, &body).await?;
        let playlists = parse_ytm_search_playlists(&val);
        if !playlists.is_empty() {
            return Ok(playlists);
        }

        let fallback_body = json!({
            "context": Self::ytm_context(hl),
            "query": trimmed,
        });
        let fallback_val = self
            .post_ytm_innertube(YTM_SEARCH_URL, &fallback_body)
            .await?;
        Ok(parse_ytm_search_playlists(&fallback_val))
    }

    /// Fetches a YouTube Music playlist or album (`browseId: "VL..."` or `"MPREb_..."`) via
    /// `youtubei/v1/browse` and resolves its canonical tracks into playable SoundCloud [`Track`]s.
    pub async fn fetch_ytm_playlist_tracks(
        &self,
        browse_id: &str,
        hl: &str,
    ) -> Result<Vec<Track>, String> {
        let norm_id = normalize_browse_id(browse_id);
        if norm_id.is_empty() {
            return Err("Empty YouTube Music browseId".to_string());
        }
        let meta = lookup_ytm_playlist(ytm_playlist_id(&norm_id));
        let body = json!({
            "context": Self::ytm_context(hl),
            "browseId": norm_id,
        });
        let val = self.post_ytm_innertube(YTM_BROWSE_URL, &body).await?;
        let songs = parse_ytm_browse_songs(
            &val,
            meta.as_ref().map(|m| m.creator.as_str()),
            meta.as_ref().and_then(|m| m.artwork_url.as_deref()),
        );
        if songs.is_empty() {
            return Ok(Vec::new());
        }
        Ok(self
            .resolve_canonical_songs_to_tracks(&songs, "", DEFAULT_YTM_PLAYLIST_TRACK_LIMIT)
            .await)
    }

    /// Resolves a synthetic `u64` YouTube Music playlist ID registered during playlist search.
    pub async fn fetch_ytm_playlist_tracks_by_id(
        &self,
        playlist_id: u64,
        hl: &str,
    ) -> Result<Vec<Track>, String> {
        let entry = lookup_ytm_playlist(playlist_id)
            .ok_or_else(|| "YouTube Music playlist expired from cache — search again".to_string())?;
        self.fetch_ytm_playlist_tracks(&entry.browse_id, hl).await
    }

    pub(crate) async fn search_sc_candidates_filtered(
        &self,
        query: &str,
        limit: usize,
        playable_only: bool,
    ) -> Vec<ScCandidate> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let encoded_q = crate::api::url_encode(trimmed);
        let access = if playable_only {
            "playable"
        } else {
            "playable,preview"
        };
        let url = format!(
            "{SC_API_V2}/search/tracks?q={encoded_q}&limit={limit}&offset=0&access={access}&linked_partitioning=1"
        );
        match self
            .api_request_json::<YtmScSearchPageDto>(Method::GET, &url)
            .await
        {
            Ok(page) => page
                .collection
                .into_iter()
                .filter_map(YtmScTrackDto::into_candidate)
                .collect(),
            Err(_) => Vec::new(),
        }
    }

    /// Searches SoundCloud `access=playable` for a clean full-length vocal mirror when a Go+ `SNIP`
    /// track only offers a 29-30s preview.
    pub(crate) async fn find_full_playable_vocal_mirror(
        &self,
        exclude_track_id: u64,
        title: &str,
        artist: &str,
        full_duration_ms: u64,
    ) -> Option<Track> {
        let trimmed_title = title.trim();
        if trimmed_title.is_empty() {
            return None;
        }
        let canonical = CanonicalSong {
            video_id: String::new(),
            title: trimmed_title.to_string(),
            artist: artist.trim().to_string(),
            duration_ms: full_duration_ms,
            artwork_url: None,
        };
        let primary_artist = primary_artist_for_query(artist);
        let primary_q = if primary_artist.is_empty() {
            trimmed_title.to_string()
        } else {
            format!("{trimmed_title} {primary_artist}")
        };

        let mut pool = self
            .search_sc_candidates_filtered(&primary_q, 20, true)
            .await;
        if let Some(mirror) = pick_best_clean_vocal_mirror(&canonical, &pool, exclude_track_id) {
            return Some(mirror);
        }
        if !primary_artist.is_empty() {
            let broad = self
                .search_sc_candidates_filtered(trimmed_title, 20, true)
                .await;
            let mut seen: HashSet<u64> = pool.iter().map(|c| c.track.id).collect();
            pool.extend(broad.into_iter().filter(|c| seen.insert(c.track.id)));
            return pick_best_clean_vocal_mirror(&canonical, &pool, exclude_track_id);
        }
        None
    }

    async fn resolve_one_canonical(&self, song: CanonicalSong, user_query: &str) -> Option<Track> {
        let primary_artist = primary_artist_for_query(&song.artist);
        let primary_q = if primary_artist.is_empty() {
            song.title.clone()
        } else {
            format!("{} {}", song.title, primary_artist)
        };

        // 1. Query `access=playable` first so SoundCloud excludes 29s `SNIP` Go+ stubs server-side.
        let mut pool = self
            .search_sc_candidates_filtered(&primary_q, 20, true)
            .await;
        if let Some((best_track, score)) = pick_best_soundcloud_match(&song, &pool, user_query) {
            if !best_track.is_go_plus
                && (score >= HIGH_CONFIDENCE_OFFICIAL_SCORE || primary_artist.is_empty())
            {
                return Some(best_track);
            }
        }

        // Broad title-only playable fallback catches Vietnamese tone variants (`Thuý` vs `Thúy`)
        // and SoundCloud handle-only uploaders (`@doanthuytrang`).
        if !primary_artist.is_empty() {
            let broad = self
                .search_sc_candidates_filtered(&song.title, 20, true)
                .await;
            if !broad.is_empty() {
                let mut seen: HashSet<u64> = pool.iter().map(|c| c.track.id).collect();
                pool.extend(broad.into_iter().filter(|c| seen.insert(c.track.id)));
            }
        }
        if let Some((best_track, _)) = pick_best_soundcloud_match(&song, &pool, user_query) {
            if !best_track.is_go_plus {
                return Some(best_track);
            }
        }

        // Last resort when SoundCloud has zero full `ALLOW` uploads: include preview candidates
        // unless the user enabled `hide_previews`.
        if !crate::api::adblock::hide_previews_enabled() {
            let fallback = self
                .search_sc_candidates_filtered(&primary_q, 10, false)
                .await;
            let mut seen: HashSet<u64> = pool.iter().map(|c| c.track.id).collect();
            pool.extend(fallback.into_iter().filter(|c| seen.insert(c.track.id)));
        }
        pick_best_soundcloud_match(&song, &pool, user_query).map(|(t, _)| t)
    }

    /// Resolves up to `limit` [`CanonicalSong`]s to playable SoundCloud [`Track`]s with bounded
    /// concurrency (`<= 4` in-flight SoundCloud requests) and a 320-entry global LRU cache.
    pub async fn resolve_canonical_songs_to_tracks(
        &self,
        songs: &[CanonicalSong],
        user_query: &str,
        limit: usize,
    ) -> Vec<Track> {
        resolve_canonical_songs_with_fetcher(songs, user_query, limit, |song| {
            self.resolve_one_canonical(song, user_query)
        })
        .await
    }

    /// High-level Official YT Music track search with transparent anti-cover SoundCloud fallback
    /// if `music.youtube.com` is unreachable or returns no resolvable tracks.
    pub async fn search_ytm_official_tracks(
        &self,
        query: &str,
        limit: usize,
        offset: usize,
        hl: &str,
    ) -> Result<(Vec<Track>, bool), String> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok((Vec::new(), false));
        }

        if offset > 0 {
            let cached_rem = remaining_songs_store().lock().ok().and_then(|mut g| {
                if g.0 == trimmed && !g.1.is_empty() {
                    let take_n = g.1.len().min(limit);
                    let batch: Vec<CanonicalSong> = g.1.drain(..take_n).collect();
                    let still_rem = !g.1.is_empty();
                    Some((batch, still_rem))
                } else {
                    None
                }
            });
            if let Some((batch, still_rem)) = cached_rem {
                let tracks = self
                    .resolve_canonical_songs_to_tracks(&batch, trimmed, limit)
                    .await;
                if !tracks.is_empty() {
                    return Ok((tracks, still_rem));
                }
            }
            let (sc_tracks, has_more) = self.search_tracks(trimmed, limit.max(20), offset).await?;
            return Ok((rerank_soundcloud_tracks_official(sc_tracks, trimmed), has_more));
        }

        if let Ok(mut songs) = self.search_ytm_songs(trimmed, hl).await {
            if !songs.is_empty() {
                let take_n = songs.len().min(limit);
                let remaining = songs.split_off(take_n);
                let has_more_canonical = !remaining.is_empty();
                if let Ok(mut g) = remaining_songs_store().lock() {
                    *g = (trimmed.to_string(), remaining);
                }
                let resolved = self
                    .resolve_canonical_songs_to_tracks(&songs, trimmed, limit)
                    .await;
                if !resolved.is_empty() {
                    let has_more = has_more_canonical || resolved.len() >= 8;
                    return Ok((resolved, has_more));
                }
            }
        }

        // Graceful fallback when `music.youtube.com` is unreachable: SoundCloud search re-ranked
        // by the same anti-cover / anti-karaoke / anti-stub official scorer.
        let (sc_tracks, has_more) = self.search_tracks(trimmed, limit.max(25), 0).await?;
        Ok((rerank_soundcloud_tracks_official(sc_tracks, trimmed), has_more))
    }

    /// High-level Official YT Music playlist/album search with transparent SoundCloud fallback.
    pub async fn search_ytm_official_playlists(
        &self,
        query: &str,
        offset: usize,
        hl: &str,
    ) -> Result<(Vec<Playlist>, bool), String> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok((Vec::new(), false));
        }
        if offset == 0 {
            if let Ok(playlists) = self.search_ytm_playlists(trimmed, hl).await {
                if !playlists.is_empty() {
                    return Ok((playlists, false));
                }
            }
        }
        self.search_playlists_and_albums(trimmed, offset).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Arc;

    fn make_sc_candidate(
        id: u64,
        title: &str,
        uploader: &str,
        publisher_artist: Option<&str>,
        duration_ms: u64,
        is_go_plus: bool,
        verified: bool,
    ) -> ScCandidate {
        let track = Track {
            id,
            urn: format!("soundcloud:tracks:{id}"),
            title: title.to_string(),
            artist: publisher_artist.unwrap_or(uploader).to_string(),
            artist_id: Some(1000 + id),
            artist_urn: Some(format!("soundcloud:users:{}", 1000 + id)),
            artist_avatar_url: None,
            duration_ms,
            artwork_url: Some(format!("https://i1.sndcdn.com/artworks-{id}-t200x200.jpg")),
            permalink_url: Some(format!("https://soundcloud.com/u{id}/t{id}")),
            track_authorization: Some(format!("auth_{id}")),
            is_go_plus,
            liked: id == 1,
        };
        ScCandidate {
            track,
            uploader: uploader.to_string(),
            uploader_permalink: fold_search_text(uploader).replace(' ', ""),
            publisher_artist: publisher_artist.map(str::to_string),
            uploader_verified: verified,
            had_track_artwork: true,
            playback_count: 50_000,
        }
    }

    #[test]
    fn upgrades_googleusercontent_thumbnails_to_crisp_226px() {
        assert_eq!(
            upgrade_ytm_thumbnail_url(
                "https://lh3.googleusercontent.com/abcDEF123=w60-h60-l90-rj"
            )
            .as_deref(),
            Some("https://lh3.googleusercontent.com/abcDEF123=w226-h226-l90-rj")
        );
        assert_eq!(
            upgrade_ytm_thumbnail_url(
                "https://lh3.googleusercontent.com/abcDEF123=w120-h120-s-l90-rj"
            )
            .as_deref(),
            Some("https://lh3.googleusercontent.com/abcDEF123=w226-h226-s-l90-rj")
        );
        assert_eq!(
            upgrade_ytm_thumbnail_url(
                "https://yt3.googleusercontent.com/xyz987=w60-h60-l90-rj"
            )
            .as_deref(),
            Some("https://yt3.googleusercontent.com/xyz987=w226-h226-l90-rj")
        );
        assert_eq!(
            upgrade_ytm_thumbnail_url("https://yt3.googleusercontent.com/collage=s120").as_deref(),
            Some("https://yt3.googleusercontent.com/collage=s226")
        );
    }

    #[test]
    fn parses_innertube_search_songs_and_playlist_browse_payloads() {
        let search_json = json!({
            "contents": {
                "tabbedSearchResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [{
                                        "musicShelfRenderer": {
                                            "contents": [
                                                {
                                                    "musicResponsiveListItemRenderer": {
                                                        "thumbnail": {
                                                            "musicThumbnailRenderer": {
                                                                "thumbnail": {
                                                                    "thumbnails": [
                                                                        {
                                                                            "url": "https://lh3.googleusercontent.com/tymn_art=w60-h60-l90-rj",
                                                                            "width": 60,
                                                                            "height": 60
                                                                        },
                                                                        {
                                                                            "url": "https://lh3.googleusercontent.com/tymn_art=w120-h120-l90-rj",
                                                                            "width": 120,
                                                                            "height": 120
                                                                        }
                                                                    ]
                                                                }
                                                            }
                                                        },
                                                        "flexColumns": [
                                                            {
                                                                "musicResponsiveListItemFlexColumnRenderer": {
                                                                    "text": {
                                                                        "runs": [{ "text": "Tình Yêu Màu Nắng" }]
                                                                    }
                                                                }
                                                            },
                                                            {
                                                                "musicResponsiveListItemFlexColumnRenderer": {
                                                                    "text": {
                                                                        "runs": [
                                                                            {
                                                                                "text": "Đoàn Thuý Trang",
                                                                                "navigationEndpoint": {
                                                                                    "browseEndpoint": {
                                                                                        "browseId": "UC1",
                                                                                        "browseEndpointContextSupportedConfigs": {
                                                                                            "browseEndpointContextMusicConfig": {
                                                                                                "pageType": "MUSIC_PAGE_TYPE_ARTIST"
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                }
                                                                            },
                                                                            { "text": " và " },
                                                                            {
                                                                                "text": "BigDaddy",
                                                                                "navigationEndpoint": {
                                                                                    "browseEndpoint": {
                                                                                        "browseId": "UC2",
                                                                                        "browseEndpointContextSupportedConfigs": {
                                                                                            "browseEndpointContextMusicConfig": {
                                                                                                "pageType": "MUSIC_PAGE_TYPE_ARTIST"
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                }
                                                                            },
                                                                            { "text": " • " },
                                                                            { "text": "Tình Yêu Màu Nắng" },
                                                                            { "text": " • " },
                                                                            { "text": "5:09" }
                                                                        ]
                                                                    }
                                                                }
                                                            }
                                                        ],
                                                        "playlistItemData": { "videoId": "0pXU75B6R-g" }
                                                    }
                                                }
                                            ]
                                        }
                                    }]
                                }
                            }
                        }
                    }]
                }
            }
        });

        let songs = parse_ytm_search_songs(&search_json);
        assert_eq!(songs.len(), 1);
        assert_eq!(songs[0].video_id, "0pXU75B6R-g");
        assert_eq!(songs[0].title, "Tình Yêu Màu Nắng");
        assert_eq!(songs[0].artist, "Đoàn Thuý Trang & BigDaddy");
        assert_eq!(songs[0].duration_ms, 309_000);
        assert_eq!(
            songs[0].artwork_url.as_deref(),
            Some("https://lh3.googleusercontent.com/tymn_art=w226-h226-l90-rj")
        );

        // Album browse payload where track flexColumns[1] is empty and artist lives in header
        let browse_json = json!({
            "contents": {
                "twoColumnBrowseResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [{
                                        "musicResponsiveHeaderRenderer": {
                                            "straplineTextOne": {
                                                "runs": [{ "text": "Đoàn Thúy Trang" }]
                                            },
                                            "thumbnail": {
                                                "musicThumbnailRenderer": {
                                                    "thumbnail": {
                                                        "thumbnails": [{
                                                            "url": "https://lh3.googleusercontent.com/album=w120-h120-l90-rj",
                                                            "width": 120,
                                                            "height": 120
                                                        }]
                                                    }
                                                }
                                            }
                                        }
                                    }]
                                }
                            }
                        }
                    }],
                    "secondaryContents": {
                        "sectionListRenderer": {
                            "contents": [{
                                "musicShelfRenderer": {
                                    "contents": [{
                                        "musicResponsiveListItemRenderer": {
                                            "flexColumns": [
                                                {
                                                    "musicResponsiveListItemFlexColumnRenderer": {
                                                        "text": { "runs": [{ "text": "Tình Yêu Màu Nắng" }] }
                                                    }
                                                },
                                                {
                                                    "musicResponsiveListItemFlexColumnRenderer": { "text": {} }
                                                }
                                            ],
                                            "fixedColumns": [{
                                                "musicResponsiveListItemFixedColumnRenderer": {
                                                    "text": { "runs": [{ "text": "5:09" }] }
                                                }
                                            }],
                                            "playlistItemData": { "videoId": "0pXU75B6R-g" }
                                        }
                                    }]
                                }
                            }]
                        }
                    }
                }
            }
        });

        let album_songs = parse_ytm_browse_songs(&browse_json, None, None);
        assert_eq!(album_songs.len(), 1);
        assert_eq!(album_songs[0].artist, "Đoàn Thúy Trang");
        assert_eq!(album_songs[0].duration_ms, 309_000);
        assert_eq!(
            album_songs[0].artwork_url.as_deref(),
            Some("https://lh3.googleusercontent.com/album=w226-h226-l90-rj")
        );
    }

    #[test]
    fn official_track_beats_acoustic_cover_karaoke_beat_and_go_plus_preview() {
        let canonical = CanonicalSong {
            video_id: "0pXU75B6R-g".into(),
            title: "Tình Yêu Màu Nắng".into(),
            artist: "Đoàn Thuý Trang & BigDaddy".into(),
            duration_ms: 309_000,
            artwork_url: Some("https://lh3.googleusercontent.com/tymn=w226-h226".into()),
        };

        let cover_acoustic = make_sc_candidate(
            10,
            "Tình yêu màu nắng (Cover Acoustic)",
            "Indie Singer",
            None,
            308_000,
            false,
            false,
        );
        let karaoke_beat = make_sc_candidate(
            20,
            "Tình yêu màu nắng Karaoke Beat Chuẩn",
            "Nhạc Sống Hà Tây",
            None,
            309_000,
            false,
            false,
        );
        let preview_stub = make_sc_candidate(
            30,
            "Tình Yêu Màu Nắng",
            "Đoàn Thúy Trang",
            Some("Đoàn Thúy Trang"),
            30_000,
            true,
            true,
        );
        let official = make_sc_candidate(
            1,
            "Tình yêu màu nắng - Đoàn Thúy Trang ft. BigDaddy [MV HD]",
            "DoanThuyTrangOfficial",
            Some("Đoàn Thúy Trang"),
            310_000,
            false,
            true,
        );

        let (score_official, _) =
            score_soundcloud_candidate(&canonical, &official, "Tình yêu màu nắng", true);
        let (score_cover, cover_deriv) =
            score_soundcloud_candidate(&canonical, &cover_acoustic, "Tình yêu màu nắng", true);
        let (score_karaoke, karaoke_deriv) =
            score_soundcloud_candidate(&canonical, &karaoke_beat, "Tình yêu màu nắng", true);
        let (score_stub, _) =
            score_soundcloud_candidate(&canonical, &preview_stub, "Tình yêu màu nắng", true);

        assert!(cover_deriv && karaoke_deriv);
        assert!(score_official > score_cover + 80);
        assert!(score_official > score_karaoke + 80);
        assert!(score_official > score_stub + 60);

        let (picked, _) = pick_best_soundcloud_match(
            &canonical,
            &[cover_acoustic, karaoke_beat, preview_stub, official],
            "Tình yêu màu nắng",
        )
        .expect("must pick official track");

        // Keeps SoundCloud's playable stream identity & liked state while rewriting clean title/artist
        assert_eq!(picked.id, 1);
        assert_eq!(picked.track_authorization.as_deref(), Some("auth_1"));
        assert!(picked.liked);
        assert_eq!(picked.title, "Tình Yêu Màu Nắng");
        assert_eq!(picked.artist, "Đoàn Thuý Trang & BigDaddy");
    }

    #[test]
    fn explicit_cover_query_allows_cover_candidates_while_still_penalizing_karaoke() {
        let canonical = CanonicalSong {
            video_id: "vid_cover_test".into(),
            title: "Tình Yêu Màu Nắng".into(),
            artist: "Đoàn Thuý Trang".into(),
            duration_ms: 260_000,
            artwork_url: None,
        };
        let cover_cand = make_sc_candidate(
            11,
            "Tình yêu màu nắng (Cover Acoustic)",
            "Acoustic Girl",
            None,
            259_000,
            false,
            false,
        );
        let karaoke_cand = make_sc_candidate(
            22,
            "Tình yêu màu nắng Karaoke Beat Chuẩn",
            "Karaoke Channel",
            None,
            260_000,
            false,
            false,
        );

        let (cover_when_unasked, deriv_unasked) =
            score_soundcloud_candidate(&canonical, &cover_cand, "Tình yêu màu nắng", true);
        let (cover_when_asked, deriv_asked) =
            score_soundcloud_candidate(&canonical, &cover_cand, "Tình yêu màu nắng cover", true);
        let (karaoke_when_cover_asked, karaoke_deriv) =
            score_soundcloud_candidate(&canonical, &karaoke_cand, "Tình yêu màu nắng cover", true);

        assert!(deriv_unasked);
        assert!(!deriv_asked, "explicit 'cover' query must allow cover candidates");
        assert!(karaoke_deriv, "karaoke must still be penalized on 'cover' query");
        assert!(cover_when_asked >= cover_when_unasked + 75);
        assert!(cover_when_asked > karaoke_when_cover_asked + 75);

        // Word-boundary safety: titles like "Discovery" or "Stay Alive" or "Heartbeat" must NOT trigger cover/live/beat!
        assert_eq!(requested_derivative_mask("Daft Punk - Discovery"), 0);
        assert_eq!(requested_derivative_mask("Stay Alive Heartbeat"), 0);
    }

    #[tokio::test]
    async fn lru_cache_hits_cost_zero_fetches_and_concurrency_stays_bounded_at_4() {
        let songs: Vec<CanonicalSong> = (0..12)
            .map(|i| CanonicalSong {
                video_id: format!("unit_test_vid_{i}"),
                title: format!("Song {i}"),
                artist: "Official Artist".into(),
                duration_ms: 200_000,
                artwork_url: None,
            })
            .collect();

        let calls = Arc::new(AtomicUsize::new(0));
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));

        let first = resolve_canonical_songs_with_fetcher(
            &songs,
            "unit test official query",
            12,
            |song| {
                let calls = Arc::clone(&calls);
                let active = Arc::clone(&active);
                let peak = Arc::clone(&peak);
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    let now_active = active.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(now_active, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(12)).await;
                    active.fetch_sub(1, Ordering::SeqCst);

                    let id: u64 = song
                        .video_id
                        .rsplit('_')
                        .next()
                        .unwrap()
                        .parse::<u64>()
                        .unwrap()
                        + 5000;
                    Some(
                        make_sc_candidate(id, &song.title, &song.artist, None, 200_000, false, true)
                            .track,
                    )
                }
            },
        )
        .await;

        assert_eq!(first.len(), 12);
        assert_eq!(calls.load(Ordering::SeqCst), 12);
        assert!(
            peak.load(Ordering::SeqCst) <= MAX_RESOLVE_CONCURRENCY,
            "in-flight concurrency {} exceeded MAX_RESOLVE_CONCURRENCY {}",
            peak.load(Ordering::SeqCst),
            MAX_RESOLVE_CONCURRENCY
        );

        // Repeat resolution hits the 256-entry LRU cache with ZERO fetcher calls!
        let second = resolve_canonical_songs_with_fetcher(
            &songs,
            "unit test official query",
            12,
            |_song| {
                let calls = Arc::clone(&calls);
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    None
                }
            },
        )
        .await;

        assert_eq!(second.len(), 12);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            12,
            "repeat resolution must hit LRU cache with 0 extra network calls"
        );
    }

    #[test]
    fn parses_ytm_playlists_registers_synthetic_ids_and_normalizes_browse_ids() {
        assert_eq!(normalize_browse_id("PL12345"), "VLPL12345");
        assert_eq!(normalize_browse_id("VLPL12345"), "VLPL12345");
        assert_eq!(normalize_browse_id("MPREb_abc"), "MPREb_abc");

        let pl_json = json!({
            "contents": {
                "sectionListRenderer": {
                    "contents": [{
                        "musicShelfRenderer": {
                            "contents": [
                                {
                                    "musicResponsiveListItemRenderer": {
                                        "thumbnail": {
                                            "musicThumbnailRenderer": {
                                                "thumbnail": {
                                                    "thumbnails": [{
                                                        "url": "https://yt3.googleusercontent.com/pl_cov=s192",
                                                        "width": 192,
                                                        "height": 192
                                                    }]
                                                }
                                            }
                                        },
                                        "flexColumns": [
                                            {
                                                "musicResponsiveListItemFlexColumnRenderer": {
                                                    "text": { "runs": [{ "text": "V-Pop Hits 2026" }] }
                                                }
                                            },
                                            {
                                                "musicResponsiveListItemFlexColumnRenderer": {
                                                    "text": {
                                                        "runs": [
                                                            { "text": "Playlist" },
                                                            { "text": " • " },
                                                            { "text": "Minh Trí" },
                                                            { "text": " • " },
                                                            { "text": "42 songs" }
                                                        ]
                                                    }
                                                }
                                            }
                                        ],
                                        "navigationEndpoint": {
                                            "browseEndpoint": { "browseId": "PLvpop2026" }
                                        }
                                    }
                                },
                                {
                                    "musicTwoRowItemRenderer": {
                                        "title": { "runs": [{ "text": "Tình Yêu Màu Nắng (Single)" }] },
                                        "subtitle": {
                                            "runs": [
                                                { "text": "Album" },
                                                { "text": " • " },
                                                { "text": "Đoàn Thúy Trang" }
                                            ]
                                        },
                                        "navigationEndpoint": {
                                            "browseEndpoint": { "browseId": "MPREb_5x00C8NVMkq" }
                                        }
                                    }
                                }
                            ]
                        }
                    }]
                }
            }
        });

        let pls = parse_ytm_search_playlists(&pl_json);
        assert_eq!(pls.len(), 2);
        assert!(is_ytm_playlist_id(pls[0].id));
        assert!(!pls[0].is_album);
        assert_eq!(pls[0].title, "V-Pop Hits 2026");
        assert_eq!(pls[0].creator, "Minh Trí");
        assert_eq!(pls[0].track_count, 42);
        assert_eq!(
            lookup_ytm_playlist(pls[0].id).map(|e| e.browse_id).as_deref(),
            Some("VLPLvpop2026")
        );

        assert!(is_ytm_playlist_id(pls[1].id));
        assert!(pls[1].is_album);
        assert_eq!(pls[1].creator, "Đoàn Thúy Trang");
    }

    #[test]
    fn fallback_reranker_and_same_song_variant_filter_suppress_covers() {
        let raw_tracks = vec![
            make_sc_candidate(1, "Tình yêu màu nắng (Cover)", "Cover User", None, 305_000, false, false).track,
            make_sc_candidate(2, "Tình yêu màu nắng (Preview)", "Official", None, 30_000, true, true).track,
            make_sc_candidate(3, "Tình yêu màu nắng - Đoàn Thúy Trang", "Đoàn Thúy Trang", None, 309_000, false, true).track,
        ];
        let ranked = rerank_soundcloud_tracks_official(raw_tracks, "Tình yêu màu nắng");
        assert_eq!(ranked[0].id, 3, "official full track must rank #1 in SoundCloud fallback");

        let seed = &ranked[0];
        let cover_a = make_sc_candidate(10, "Tình yêu màu nắng (Acoustic Cover)", "User A", None, 300_000, false, false).track;
        let cover_b = make_sc_candidate(11, "Hot TikToker - Tình Yêu Màu Nắng [Slowed]", "User B", None, 330_000, false, false).track;
        let related_hit = make_sc_candidate(12, "Cơn Mưa Ngang Qua - Sơn Tùng M-TP", "Sơn Tùng M-TP", None, 245_000, false, true).track;

        assert!(is_same_song_variant(seed, &cover_a));
        assert!(is_same_song_variant(seed, &cover_b));
        assert!(!is_same_song_variant(seed, &related_hit));
    }

    #[test]
    fn slim_innertube_json_loader_skips_heavy_noise_keys_and_preserves_songs() {
        let noisy_payload = json!({
            "responseContext": {
                "visitorData": "Cgtlbi1VUw==",
                "serviceTrackingParams": [{ "service": "GFEEDBACK", "params": [1, 2, 3] }]
            },
            "frameworkUpdates": {
                "entityBatchUpdate": {
                    "mutations": (0..50).map(|i| json!({"entityKey": format!("huge_{i}"), "payload": "x".repeat(128)})).collect::<Vec<_>>()
                }
            },
            "topbar": { "musicTopbarRenderer": { "trackingParams": "TOPBAR_NOISE" } },
            "engagementPanels": [{ "engagementPanelSectionListRenderer": { "content": "heavy" } }],
            "adPlacements": [{ "adPlacementRenderer": { "config": "ads" } }],
            "trackingParams": "ROOT_TRACKING",
            "contents": {
                "sectionListRenderer": {
                    "trackingParams": "SEC_TRACKING",
                    "contents": [{
                        "musicShelfRenderer": {
                            "loggingDirectives": { "trackingParams": "SHELF_LOG" },
                            "contents": [{
                                "musicResponsiveListItemRenderer": {
                                    "trackingParams": "ITEM_TRACKING",
                                    "menu": {
                                        "menuRenderer": {
                                            "items": [{ "menuNavigationItemRenderer": { "clickTrackingParams": "MENU_CLICK" } }]
                                        }
                                    },
                                    "loggingDirectives": { "visibility": { "types": "12" } },
                                    "playlistItemData": { "videoId": "SLIM_VID_01" },
                                    "flexColumns": [
                                        {
                                            "musicResponsiveListItemFlexColumnRenderer": {
                                                "text": {
                                                    "runs": [{
                                                        "text": "Chúng Ta Của Hiện Tại",
                                                        "navigationEndpoint": {
                                                            "clickTrackingParams": "RUN_CLICK",
                                                            "watchEndpoint": { "videoId": "SLIM_VID_01" }
                                                        }
                                                    }]
                                                }
                                            }
                                        },
                                        {
                                            "musicResponsiveListItemFlexColumnRenderer": {
                                                "text": {
                                                    "runs": [
                                                        { "text": "Sơn Tùng M-TP" },
                                                        { "text": " • " },
                                                        { "text": "5:01" }
                                                    ]
                                                }
                                            }
                                        }
                                    ]
                                }
                            }]
                        }
                    }]
                }
            }
        });

        let raw_bytes = serde_json::to_vec(&noisy_payload).expect("serialize noisy innertube");
        let slim_val = parse_slim_innertube_slice(&raw_bytes).expect("parse slim innertube");

        for &noise_key in INNERTUBE_NOISE_KEYS {
            assert!(
                slim_val.get(noise_key).is_none(),
                "root noise key '{noise_key}' must be stripped"
            );
        }
        let item_renderer = slim_val
            .pointer("/contents/sectionListRenderer/contents/0/musicShelfRenderer/contents/0/musicResponsiveListItemRenderer")
            .expect("song renderer preserved");
        assert!(item_renderer.get("menu").is_none());
        assert!(item_renderer.get("loggingDirectives").is_none());
        assert!(item_renderer.get("trackingParams").is_none());
        let run_ep = item_renderer
            .pointer("/flexColumns/0/musicResponsiveListItemFlexColumnRenderer/text/runs/0/navigationEndpoint")
            .expect("navigationEndpoint preserved");
        assert!(run_ep.get("clickTrackingParams").is_none());

        let songs = parse_ytm_search_songs(&slim_val);
        assert_eq!(songs.len(), 1);
        assert_eq!(songs[0].video_id, "SLIM_VID_01");
        assert_eq!(songs[0].title, "Chúng Ta Của Hiện Tại");
        assert_eq!(songs[0].artist, "Sơn Tùng M-TP");
        assert_eq!(songs[0].duration_ms, 301_000);

        // Payloads exceeding 2.5 MB must be rejected immediately
        let oversized = vec![b' '; MAX_INNERTUBE_JSON_BYTES + 1];
        assert!(parse_slim_innertube_slice(&oversized).is_err());
    }

    #[test]
    fn unified_cache_cross_hits_between_ytm_search_smart_radio_and_external_import() {
        let canonical = CanonicalSong {
            video_id: "CROSS_VID_99".into(),
            title: "Tình Yêu Màu Nắng".into(),
            artist: "Đoàn Thuý Trang & BigDaddy".into(),
            duration_ms: 309_000,
            artwork_url: Some("https://lh3.googleusercontent.com/tymn=w226-h226".into()),
        };
        let resolved_track = make_sc_candidate(
            77_701,
            "Tình Yêu Màu Nắng",
            "Đoàn Thúy Trang",
            Some("Đoàn Thúy Trang"),
            309_000,
            false,
            true,
        )
        .track;

        canonical_cache_put(&canonical, "Tình yêu màu nắng", resolved_track);
        assert_eq!(
            canonical_cache_key(&canonical, "Tình yêu màu nắng"),
            crate::api::smart_radio::ytm_resolve_cache_key(
                "Tinh Yeu Mau Nang (Official MV)",
                "Đoàn Thúy Trang - Topic",
                false,
            )
        );

        // 1. Smart Radio Automix hits with DIFFERENT video_id & tone-placement/collaborator variant (`Thúy` vs `Thuý`)!
        let automix_alt_vid = crate::api::smart_radio::YtmAutomixTrack {
            video_id: "ALT_TOPIC_99".into(),
            title: "Tinh Yeu Mau Nang (Official MV)".into(),
            artist: "Đoàn Thúy Trang - Topic".into(),
            duration_ms: 309_000,
        };
        let cross_hit =
            crate::api::smart_radio::get_cached_automix_item(&automix_alt_vid, false)
                .expect("Smart Radio must cross-hit YTM canonical cache entry");
        assert_eq!(cross_hit.id, 77_701);

        // 2. Smart Radio Automix also hits via secondary `vid:{video_id}:{mode}` alias even if channel label differs!
        let automix_same_vid = crate::api::smart_radio::YtmAutomixTrack {
            video_id: "CROSS_VID_99".into(),
            title: "Tình Yêu Màu Nắng".into(),
            artist: "Random Channel Label".into(),
            duration_ms: 309_000,
        };
        assert_eq!(
            crate::api::smart_radio::get_cached_automix_item(&automix_same_vid, false)
                .map(|t| t.id),
            Some(77_701)
        );

        // 3. External Import (e.g. Spotify track) also hits the same canonical entry!
        assert_eq!(
            unified_track_cache_get(
                Some("spotify:track:cross99"),
                "Tình Yêu Màu Nắng",
                "Đoàn Thúy Trang, BigDaddy",
                0,
            )
            .map(|t| t.id),
            Some(77_701)
        );

        // 4. Explicit `"cover"` derivative query does NOT collide with clean official cache entry!
        assert!(canonical_cache_get(&canonical, "Tình yêu màu nắng cover").is_none());
    }

    #[tokio::test]
    async fn ytm_backoff_circuit_breaker_trips_on_connect_failure_and_fast_fails() {
        struct BackoffResetGuard;
        impl Drop for BackoffResetGuard {
            fn drop(&mut self) {
                clear_ytm_backoff();
            }
        }
        let _guard = BackoffResetGuard;
        clear_ytm_backoff();
        assert!(!is_ytm_in_backoff());

        // Bind and immediately drop a local listener to obtain a guaranteed closed loopback port.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral port");
        let closed_addr = listener.local_addr().expect("local_addr");
        drop(listener);

        let client = SoundCloudClient::new(None, None).expect("build client");
        let dead_endpoint = format!("http://{closed_addr}/youtubei/v1/search");
        let err = client
            .post_innertube_slim_json(&dead_endpoint, YTM_ORIGIN, true, &json!({"query": "x"}))
            .await
            .expect_err("closed port must fail");
        assert!(err.contains("network error"), "unexpected error: {err}");

        let now = current_unix_secs();
        let until = YTM_BACKOFF_UNTIL_UNIX.load(Ordering::Acquire);
        assert!(
            until >= now + YTM_CIRCUIT_BREAKER_COOLDOWN_SECS - 2,
            "expected ~45s backoff until >= {}, got {until}",
            now + YTM_CIRCUIT_BREAKER_COOLDOWN_SECS - 2
        );
        assert!(is_ytm_in_backoff_at(now + 10));
        assert!(!is_ytm_in_backoff_at(now + YTM_CIRCUIT_BREAKER_COOLDOWN_SECS + 5));

        // Subsequent call during cooldown must fail-fast in <50ms without touching the socket!
        let start = std::time::Instant::now();
        let fast_err = client
            .post_innertube_slim_json(&dead_endpoint, YTM_ORIGIN, true, &json!({"query": "x"}))
            .await
            .expect_err("circuit breaker must reject immediately");
        assert!(fast_err.contains("circuit breaker"), "got: {fast_err}");
        assert!(start.elapsed() < Duration::from_millis(50));
    }

    #[test]
    fn piano_and_off_vocal_never_masquerade_as_vocal_song_and_29s_snip_loses_to_full_mirror() {
        let canonical = CanonicalSong {
            video_id: "tl_jack97".into(),
            title: "Thiên Lý Ơi".into(),
            artist: "Jack - J97".into(),
            duration_ms: 220_160,
            artwork_url: Some("https://lh3.googleusercontent.com/tlo=w226-h226".into()),
        };

        let piano_ver = make_sc_candidate(
            1_755_036_435,
            "PIANO VER. | THIÊN LÝ ƠI - JACK-J97",
            "Piano Cover VN",
            None,
            248_000,
            false,
            false,
        );
        let off_vocal = make_sc_candidate(
            9991,
            "Thiên Lý Ơi (Off Vocal)",
            "Beat Chuẩn",
            None,
            220_160,
            false,
            false,
        );
        let go_plus_snip = make_sc_candidate(
            1_678_643_160,
            "Thiên Lý Ơi",
            "Jack - J97",
            Some("Jack - J97"),
            220_160,
            true,
            true,
        );
        let mut full_mv_mirror = make_sc_candidate(
            1_755_637_680,
            "THIÊN LÝ ƠI | JACK J97",
            "J97 Upload",
            None,
            308_430,
            false,
            false,
        );
        full_mv_mirror.playback_count = 861_000;

        // Unrequested piano & off-vocal tracks must be rejected outright rather than renamed to canonical!
        assert!(
            pick_best_soundcloud_match(&canonical, std::slice::from_ref(&piano_ver), "Thiên Lý Ơi")
                .is_none()
        );
        assert!(pick_best_soundcloud_match(
            &canonical,
            std::slice::from_ref(&piano_ver),
            "Thiên Lý Ơi cover"
        )
        .is_none());
        assert!(
            pick_best_soundcloud_match(&canonical, std::slice::from_ref(&off_vocal), "Thiên Lý Ơi")
                .is_none()
        );
        // Explicitly asking for piano allows the piano arrangement and keeps its title intact.
        let (piano_picked, _) = pick_best_soundcloud_match(
            &canonical,
            std::slice::from_ref(&piano_ver),
            "Thiên Lý Ơi piano",
        )
        .expect("explicit piano query must accept piano cover");
        assert!(piano_picked.title.contains("PIANO"));

        // Full vocal MV upload beats both the 29s Go+ SNIP stub and instrumental uploads.
        let (winner, _) = pick_best_soundcloud_match(
            &canonical,
            &[
                piano_ver.clone(),
                off_vocal.clone(),
                go_plus_snip.clone(),
                full_mv_mirror.clone(),
            ],
            "Thiên Lý Ơi",
        )
        .expect("must resolve full vocal mirror");
        assert_eq!(winner.id, 1_755_637_680);
        assert!(!winner.is_go_plus);

        // Stream-time clean vocal mirror upgrade selects only clean full vocal tracks.
        let mirror = pick_best_clean_vocal_mirror(
            &canonical,
            &[
                piano_ver.clone(),
                off_vocal.clone(),
                go_plus_snip.clone(),
                full_mv_mirror.clone(),
            ],
            1_678_643_160,
        )
        .expect("must pick clean vocal mirror");
        assert_eq!(mirror.id, 1_755_637_680);
        assert!(pick_best_clean_vocal_mirror(
            &canonical,
            &[piano_ver, off_vocal, go_plus_snip, full_mv_mirror],
            1_755_637_680,
        )
        .is_none());
    }
}
