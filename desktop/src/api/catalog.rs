use std::collections::{HashMap, HashSet};

use reqwest::Method;
use serde::Deserialize;
use unicode_normalization::UnicodeNormalization;

use crate::api::{SoundCloudClient, SC_API_V2};
use crate::models::{Playlist, Track};

/// Normalizes text to Unicode NFC so Vietnamese combining diacritics render
/// cleanly on precomposed glyphs in `egui` without drifting off base letters.
pub fn normalize_nfc(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_ascii() || unicode_normalization::is_nfc(trimmed) {
        return trimmed.to_string();
    }
    trimmed.nfc().collect()
}

#[derive(Debug, Deserialize)]
pub(crate) struct RawUserDto {
    pub id: Option<u64>,
    pub urn: Option<String>,
    pub username: Option<String>,
    pub avatar_url: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct RawPublisherMetaDto {
    pub artist: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct RawTrackDto {
    pub id: u64,
    pub urn: Option<String>,
    pub title: Option<String>,
    pub duration: Option<u64>,
    pub full_duration: Option<u64>,
    pub artwork_url: Option<String>,
    pub permalink_url: Option<String>,
    pub track_authorization: Option<String>,
    pub policy: Option<String>,
    pub monetization_model: Option<String>,
    pub access: Option<String>,
    #[serde(default)]
    pub user_favorite: bool,
    pub publisher_metadata: Option<RawPublisherMetaDto>,
    pub user: Option<RawUserDto>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct SearchTrackItemDto {
    pub id: u64,
    pub urn: Option<String>,
    pub title: Option<String>,
    pub duration: Option<u64>,
    pub full_duration: Option<u64>,
    pub artwork_url: Option<String>,
    pub permalink_url: Option<String>,
    pub track_authorization: Option<String>,
    pub policy: Option<String>,
    pub monetization_model: Option<String>,
    pub access: Option<String>,
    #[serde(default)]
    pub user_favorite: bool,
    pub publisher_metadata: Option<RawPublisherMetaDto>,
    pub user: Option<RawUserDto>,
    #[serde(default)]
    pub promoted_by: Option<serde::de::IgnoredAny>,
    #[serde(default)]
    pub kind: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SearchTracksResponse {
    #[serde(default)]
    collection: Vec<SearchTrackItemDto>,
    next_href: Option<String>,
}

#[derive(Debug, Deserialize)]
struct LikeItemDto {
    track: Option<RawTrackDto>,
}

#[derive(Debug, Deserialize)]
struct TrackLikesResponse {
    #[serde(default)]
    collection: Vec<LikeItemDto>,
    next_href: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum PagedTrackEntryDto {
    Wrapped { track: RawTrackDto },
    Direct(RawTrackDto),
}

impl PagedTrackEntryDto {
    fn into_raw(self) -> RawTrackDto {
        match self {
            Self::Wrapped { track } | Self::Direct(track) => track,
        }
    }
}

#[derive(Debug, Deserialize)]
struct PagedTrackPageResponse {
    #[serde(default)]
    collection: Vec<PagedTrackEntryDto>,
    #[serde(default)]
    page: usize,
    #[serde(default)]
    has_more: bool,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum PagedPlaylistEntryDto {
    Wrapped { playlist: RawPlaylistDto },
    Direct(RawPlaylistDto),
}

impl PagedPlaylistEntryDto {
    fn into_raw(self) -> RawPlaylistDto {
        match self {
            Self::Wrapped { playlist } | Self::Direct(playlist) => playlist,
        }
    }
}

#[derive(Debug, Deserialize)]
struct PagedPlaylistPageResponse {
    #[serde(default)]
    collection: Vec<PagedPlaylistEntryDto>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct RawPlaylistDto {
    pub id: u64,
    pub title: Option<String>,
    pub artwork_url: Option<String>,
    pub track_count: Option<usize>,
    pub user: Option<RawUserDto>,
    #[serde(default)]
    pub tracks: Vec<RawTrackDto>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct PlaylistsResponse {
    #[serde(default)]
    pub collection: Vec<RawPlaylistDto>,
}

/// Rewrites SoundCloud artwork URLs to `-t200x200.jpg` so thumbnails stay tiny (~10 KB).
pub fn compact_artwork_url(url: Option<&str>) -> Option<String> {
    let raw = url?.trim();
    if raw.is_empty() {
        return None;
    }
    for size in [
        "-original.",
        "-t500x500.",
        "-crop.",
        "-large.",
        "-t300x300.",
    ] {
        if let Some(pos) = raw.find(size) {
            let mut out = String::with_capacity(raw.len() + 8);
            out.push_str(&raw[..pos]);
            out.push_str("-t200x200.");
            out.push_str(&raw[pos + size.len()..]);
            return Some(out);
        }
    }
    Some(raw.to_string())
}

pub(crate) fn map_raw_track(raw: RawTrackDto, force_liked: bool) -> Option<Track> {
    map_raw_track_inner(raw, force_liked, true)
}

fn map_raw_track_inner(
    raw: RawTrackDto,
    force_liked: bool,
    check_adblock: bool,
) -> Option<Track> {
    let title = normalize_nfc(raw.title.as_deref()?);
    if title.is_empty() {
        return None;
    }

    let publisher_artist = raw
        .publisher_metadata
        .as_ref()
        .and_then(|p| p.artist.as_deref())
        .map(normalize_nfc)
        .filter(|s| !s.is_empty());

    let uploader = raw
        .user
        .as_ref()
        .and_then(|u| u.username.as_deref())
        .map(normalize_nfc)
        .filter(|s| !s.is_empty());

    let artist = publisher_artist
        .or(uploader)
        .unwrap_or_else(|| "Unknown Artist".to_string());

    let artist_id = raw.user.as_ref().and_then(|u| u.id).or_else(|| {
        raw.user
            .as_ref()
            .and_then(|u| u.urn.as_deref())
            .and_then(|urn| urn.rsplit(':').next())
            .and_then(|s| s.parse::<u64>().ok())
    });
    let artist_urn = raw
        .user
        .as_ref()
        .and_then(|u| u.urn.clone())
        .or_else(|| artist_id.map(|id| format!("soundcloud:users:{id}")));
    let artist_avatar_url = compact_artwork_url(raw.user.as_ref().and_then(|u| u.avatar_url.as_deref()));

    let avatar = raw.user.as_ref().and_then(|u| u.avatar_url.as_deref());
    let artwork_url = compact_artwork_url(raw.artwork_url.as_deref().or(avatar));

    let duration_ms = raw
        .full_duration
        .filter(|&d| d > 0)
        .or(raw.duration)
        .unwrap_or(0);

    if check_adblock
        && !force_liked
        && crate::api::adblock::is_enabled()
        && crate::api::adblock::is_promoted_or_spam_track(crate::api::adblock::TrackAdCheck {
            title: &title,
            artist: &artist,
            permalink_url: raw.permalink_url.as_deref(),
            urn: raw.urn.as_deref(),
            kind: None,
            duration_ms,
            has_promoted_by: false,
            is_search_result: false,
        })
    {
        return None;
    }

    let raw_snip_mismatch = raw
        .duration
        .is_some_and(|d| (1..=32_000).contains(&d))
        && raw.full_duration.unwrap_or(0) >= 45_000;
    let is_go_plus = matches!(raw.policy.as_deref(), Some("SNIP"))
        || matches!(
            raw.monetization_model.as_deref(),
            Some("SUB_HIGH_TIER" | "SUB_MID_TIER")
        )
        || matches!(raw.access.as_deref(), Some("preview" | "blocked"))
        || raw_snip_mismatch;

    Some(Track {
        id: raw.id,
        urn: raw
            .urn
            .unwrap_or_else(|| format!("soundcloud:tracks:{}", raw.id)),
        title,
        artist,
        artist_id,
        artist_urn,
        artist_avatar_url,
        duration_ms,
        artwork_url,
        permalink_url: raw.permalink_url,
        track_authorization: raw.track_authorization,
        is_go_plus,
        liked: force_liked || raw.user_favorite,
    })
}

fn tokenize_search_words(text: &str) -> Vec<String> {
    normalize_nfc(text)
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

#[inline]
fn tokens_have_any(tokens: &[String], words: &[&str]) -> bool {
    tokens.iter().any(|t| words.contains(&t.as_str()))
}

#[inline]
fn tokens_have_phrase2(tokens: &[String], first: &str, second: &str) -> bool {
    tokens.windows(2).any(|w| w[0] == first && w[1] == second)
}

/// Returns `true` when the user's search query explicitly asks for a derivative / edit
/// (`cover`, `remix`, `karaoke`, `beat`, `live`, `lofi`, `slowed`, `nightcore`, etc.).
pub(crate) fn query_requests_derivative(query: &str) -> bool {
    let q = tokenize_search_words(query);
    tokens_have_any(
        &q,
        &[
            "cover",
            "covers",
            "remix",
            "remixes",
            "karaoke",
            "beat",
            "beats",
            "live",
            "lofi",
            "slowed",
            "nightcore",
            "instrumental",
            "reverb",
            "mashup",
            "bootleg",
            "acoustic",
        ],
    ) || tokens_have_phrase2(&q, "lo", "fi")
        || tokens_have_phrase2(&q, "nhạc", "sống")
        || tokens_have_phrase2(&q, "nhac", "song")
        || tokens_have_phrase2(&q, "sped", "up")
        || tokens_have_phrase2(&q, "nhạc", "nền")
        || tokens_have_phrase2(&q, "nhac", "nen")
}

fn derivative_upload_penalty(title_tokens: &[String], uploader_tokens: &[String]) -> i32 {
    const HEAVY_WORDS: &[&str] = &[
        "cover",
        "covers",
        "karaoke",
        "beat",
        "beats",
        "instrumental",
        "remake",
        "parody",
    ];
    const EDIT_WORDS: &[&str] = &[
        "slowed",
        "nightcore",
        "lofi",
        "reverb",
        "mashup",
        "bootleg",
        "8d",
        "fanmade",
    ];

    let has_heavy_phrase = |toks: &[String]| {
        tokens_have_phrase2(toks, "nhạc", "sống")
            || tokens_have_phrase2(toks, "nhac", "song")
            || tokens_have_phrase2(toks, "nhạc", "nền")
            || tokens_have_phrase2(toks, "nhac", "nen")
            || tokens_have_phrase2(toks, "backing", "track")
            || tokens_have_phrase2(toks, "type", "beat")
            || tokens_have_phrase2(toks, "ai", "cover")
    };

    let mut penalty = 0i32;
    if tokens_have_any(title_tokens, HEAVY_WORDS)
        || tokens_have_any(uploader_tokens, &["karaoke", "covers"])
        || has_heavy_phrase(title_tokens)
        || has_heavy_phrase(uploader_tokens)
    {
        penalty -= 520;
    } else if tokens_have_any(title_tokens, EDIT_WORDS)
        || tokens_have_phrase2(title_tokens, "lo", "fi")
        || tokens_have_phrase2(title_tokens, "sped", "up")
        || tokens_have_phrase2(title_tokens, "bass", "boosted")
    {
        penalty -= 300;
    } else if tokens_have_any(title_tokens, &["remix", "live"]) {
        penalty -= 180;
    }

    if tokens_have_any(title_tokens, &["preview", "snippet", "teaser"])
        || tokens_have_phrase2(title_tokens, "30s", "preview")
    {
        penalty -= 400;
    }
    penalty
}

struct SearchCandidateMeta {
    orig_idx: usize,
    has_publisher_artist: bool,
    is_preview_only: bool,
    uploader_tokens: Vec<String>,
}

fn score_search_candidate(
    track: &Track,
    meta: &SearchCandidateMeta,
    query_tokens: &[String],
    allow_derivatives: bool,
) -> i32 {
    let title_tokens = tokenize_search_words(&track.title);
    let artist_tokens = tokenize_search_words(&track.artist);

    let mut score = -(meta.orig_idx as i32 * 3);

    if meta.has_publisher_artist {
        score += 350;
    }

    if meta.is_preview_only || track.is_go_plus {
        score -= if allow_derivatives { 260 } else { 460 };
    } else if (45_000..=900_000).contains(&track.duration_ms) {
        score += 150;
    }

    let deriv_pen = if allow_derivatives {
        0
    } else {
        derivative_upload_penalty(&title_tokens, &meta.uploader_tokens)
    };
    score += deriv_pen;

    if !query_tokens.is_empty() {
        let mut matched = 0usize;
        let mut title_hit = false;
        for qt in query_tokens {
            let in_title = title_tokens.iter().any(|t| t == qt);
            let in_artist = artist_tokens.iter().any(|t| t == qt);
            if in_title || in_artist {
                matched += 1;
            }
            if in_title {
                title_hit = true;
            }
        }
        score += ((matched * 220) / query_tokens.len()) as i32;
        if title_hit && deriv_pen == 0 && !meta.is_preview_only {
            score += 90;
        }
    }

    score
}

/// Filters SoundCloud search items (dropping promoted/ad/spam stubs and optionally 30s Go+ previews)
/// and re-ranks official full-duration uploads above covers, karaoke, nhạc sống, beats, and 30s previews.
pub(crate) fn process_search_tracks_page(
    query: &str,
    collection: Vec<SearchTrackItemDto>,
) -> Vec<Track> {
    let adblock_on = crate::api::adblock::is_enabled();
    let hide_previews = crate::api::adblock::hide_previews_enabled();
    let query_tokens = tokenize_search_words(query);
    let allow_derivatives = query_requests_derivative(query);

    let mut scored: Vec<(i32, usize, Track)> = Vec::with_capacity(collection.len());

    for (orig_idx, item) in collection.into_iter().enumerate() {
        let Some(raw_title) = item.title.as_deref() else {
            continue;
        };
        let trimmed_title = raw_title.trim();
        if trimmed_title.is_empty() {
            continue;
        }

        let pub_artist_str = item
            .publisher_metadata
            .as_ref()
            .and_then(|p| p.artist.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let has_publisher_artist = pub_artist_str.is_some();

        let uploader_raw = item
            .user
            .as_ref()
            .and_then(|u| u.username.as_deref())
            .map(str::trim)
            .unwrap_or("");
        let effective_artist = pub_artist_str.unwrap_or(uploader_raw);
        let duration_ms = item
            .full_duration
            .filter(|&d| d > 0)
            .or(item.duration)
            .unwrap_or(0);

        if adblock_on
            && crate::api::adblock::is_promoted_or_spam_track(crate::api::adblock::TrackAdCheck {
                title: trimmed_title,
                artist: effective_artist,
                permalink_url: item.permalink_url.as_deref(),
                urn: item.urn.as_deref(),
                kind: item.kind.as_deref(),
                duration_ms,
                has_promoted_by: item.promoted_by.is_some(),
                is_search_result: true,
            })
        {
            continue;
        }

        let access_is_playable = item.access.as_deref() == Some("playable");
        let is_preview_flag = matches!(item.access.as_deref(), Some("preview" | "blocked"))
            || matches!(item.policy.as_deref(), Some("SNIP"));
        let raw_dur = item.duration.unwrap_or(0);
        let raw_full_dur = item.full_duration.unwrap_or(0);
        let uploader_tokens = tokenize_search_words(uploader_raw);

        let raw = RawTrackDto {
            id: item.id,
            urn: item.urn,
            title: item.title,
            duration: item.duration,
            full_duration: item.full_duration,
            artwork_url: item.artwork_url,
            permalink_url: item.permalink_url,
            track_authorization: item.track_authorization,
            policy: item.policy,
            monetization_model: item.monetization_model,
            access: item.access,
            user_favorite: item.user_favorite,
            publisher_metadata: item.publisher_metadata,
            user: item.user,
        };

        let Some(track) = map_raw_track_inner(raw, false, false) else {
            continue;
        };

        let is_preview_only = is_preview_flag
            || (track.is_go_plus && !access_is_playable)
            || ((25_000..=31_000).contains(&raw_dur)
                && raw_full_dur >= 45_000
                && !access_is_playable);

        if hide_previews && is_preview_only {
            continue;
        }

        let meta = SearchCandidateMeta {
            orig_idx,
            has_publisher_artist,
            is_preview_only,
            uploader_tokens,
        };
        let score = score_search_candidate(&track, &meta, &query_tokens, allow_derivatives);
        scored.push((score, orig_idx, track));
    }

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, track)| track).collect()
}

pub(crate) fn map_playlists_from_dtos(items: Vec<(RawPlaylistDto, bool)>) -> Vec<Playlist> {
    let mut seen = HashSet::new();
    let mut playlists = Vec::new();
    for (raw, is_album) in items {
        if !seen.insert(raw.id) {
            continue;
        }
        let creator_id = raw.user.as_ref().and_then(|u| u.id);
        let creator = raw
            .user
            .as_ref()
            .and_then(|u| u.username.as_deref())
            .map(normalize_nfc)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Unknown".to_string());
        let first_art = raw
            .tracks
            .first()
            .and_then(|t| t.artwork_url.as_deref())
            .or_else(|| raw.user.as_ref().and_then(|u| u.avatar_url.as_deref()));
        let artwork_url = compact_artwork_url(raw.artwork_url.as_deref().or(first_art));
        let track_count = raw.track_count.unwrap_or(raw.tracks.len());
        let tracks: Vec<Track> = raw
            .tracks
            .into_iter()
            .filter_map(|t| map_raw_track(t, false))
            .collect();

        let pl_title = raw
            .title
            .as_deref()
            .map(normalize_nfc)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Untitled Playlist".to_string());

        playlists.push(Playlist {
            id: raw.id,
            title: pl_title,
            creator,
            creator_id,
            is_album,
            artwork_url,
            track_count,
            tracks,
        });
    }
    playlists
}

impl SoundCloudClient {
    fn needs_hydration(track: &Track) -> bool {
        track.duration_ms == 0
            || (track.is_go_plus && track.duration_ms <= 30_500)
            || (29_500..=30_500).contains(&track.duration_ms)
    }

    fn apply_hydrated_track(target: &mut Track, hydrated: &Track) {
        if hydrated.duration_ms > target.duration_ms {
            target.duration_ms = hydrated.duration_ms;
        }
        if !hydrated.artist.is_empty() && hydrated.artist != "Unknown Artist" {
            target.artist = hydrated.artist.clone();
        }
        if target.artist_id.is_none() {
            target.artist_id = hydrated.artist_id;
            target.artist_urn = hydrated.artist_urn.clone();
        }
        if target.artwork_url.is_none() {
            target.artwork_url = hydrated.artwork_url.clone();
        }
        if target.permalink_url.is_none() {
            target.permalink_url = hydrated.permalink_url.clone();
        }
        if target.track_authorization.is_none() {
            target.track_authorization = hydrated.track_authorization.clone();
        }
        target.is_go_plus |= hydrated.is_go_plus;
    }

    /// Enriches unhydrated OAuth catalog entries (which often report a 30s preview duration
    /// without `full_duration` or `publisher_metadata`) via SoundCloud `api-v2/tracks?ids=`.
    pub(crate) async fn hydrate_stub_or_preview_tracks(&self, tracks: &mut [Track]) {
        let mut seen = HashSet::new();
        let ids: Vec<u64> = tracks
            .iter()
            .filter(|t| Self::needs_hydration(t) && seen.insert(t.id))
            .map(|t| t.id)
            .collect();
        if ids.is_empty() {
            return;
        }

        let mut hydrated_map: HashMap<u64, Track> = HashMap::with_capacity(ids.len());
        for chunk in ids.chunks(50) {
            let ids_csv = chunk
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let batch_url =
                format!("{SC_API_V2}/tracks?ids={ids_csv}&access=playable,preview,blocked");
            if let Ok(items) = self
                .api_request_json::<Vec<RawTrackDto>>(Method::GET, &batch_url)
                .await
            {
                for raw in items {
                    let id = raw.id;
                    if let Some(track) = map_raw_track(raw, false) {
                        hydrated_map.insert(id, track);
                    }
                }
            }
        }

        for t in tracks.iter_mut() {
            if let Some(h) = hydrated_map.get(&t.id) {
                Self::apply_hydrated_track(t, h);
            }
        }
    }

    pub async fn search_tracks_with_access(
        &self,
        query: &str,
        limit: usize,
        offset: usize,
        playable_only: bool,
    ) -> Result<(Vec<Track>, bool), String> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok((Vec::new(), false));
        }
        let encoded_q = crate::api::url_encode(trimmed);
        let access = if playable_only {
            "playable"
        } else {
            "playable,preview,blocked"
        };
        let url = format!(
            "{SC_API_V2}/search/tracks?q={encoded_q}&limit={limit}&offset={offset}&access={access}&linked_partitioning=1"
        );
        let resp: SearchTracksResponse = self.api_request_json(Method::GET, &url).await?;
        let has_more = resp.next_href.is_some();
        let tracks = process_search_tracks_page(trimmed, resp.collection);
        Ok((tracks, has_more))
    }

    pub async fn search_tracks(
        &self,
        query: &str,
        limit: usize,
        offset: usize,
    ) -> Result<(Vec<Track>, bool), String> {
        self.search_tracks_with_access(query, limit, offset, false)
            .await
    }

    pub async fn fetch_likes(
        &self,
        user_id: u64,
        next_href: Option<&str>,
    ) -> Result<(Vec<Track>, Option<String>), String> {
        if !self.has_direct_token().await && self.current_session_id().await.is_some() {
            let page = next_href
                .and_then(|h| h.strip_prefix("scnative_page:"))
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            let path = format!("/me/likes/tracks?limit=50&page={page}");
            let resp: PagedTrackPageResponse =
                self.scnative_request_json(Method::GET, &path, None).await?;
            let mut tracks: Vec<Track> = resp
                .collection
                .into_iter()
                .filter_map(|item| map_raw_track(item.into_raw(), true))
                .collect();
            self.hydrate_stub_or_preview_tracks(&mut tracks).await;
            let next = resp
                .has_more
                .then(|| format!("scnative_page:{}", resp.page + 1));
            return Ok((tracks, next));
        }

        let url = match next_href {
            Some(next) if !next.is_empty() => next.to_string(),
            _ => format!(
                "{SC_API_V2}/users/{user_id}/track_likes?limit=50&access=playable,preview,blocked&linked_partitioning=1"
            ),
        };
        let resp: TrackLikesResponse = self.api_request_json(Method::GET, &url).await?;
        let tracks = resp
            .collection
            .into_iter()
            .filter_map(|item| item.track.and_then(|t| map_raw_track(t, true)))
            .collect();
        Ok((tracks, resp.next_href))
    }

    pub async fn set_track_liked(
        &self,
        user_id: u64,
        track_id: u64,
        liked: bool,
    ) -> Result<(), String> {
        let res = if self.has_direct_token().await {
            let url = format!("{SC_API_V2}/users/{user_id}/track_likes/{track_id}");
            let method = if liked { Method::PUT } else { Method::DELETE };
            self.api_send_empty(method, &url).await
        } else if self.current_session_id().await.is_some() {
            let path = format!("/likes/tracks/soundcloud%3Atracks%3A{track_id}");
            let method = if liked { Method::POST } else { Method::DELETE };
            self.scnative_send_empty(method, &path).await
        } else {
            return Err("Sign in to like tracks".to_string());
        };
        if res.is_ok() {
            crate::api::ytmusic::unified_track_cache_set_liked(track_id, liked);
        }
        res
    }

    pub async fn fetch_playlists(&self, user_id: u64) -> Result<Vec<Playlist>, String> {
        if !self.has_direct_token().await && self.current_session_id().await.is_some() {
            let (own, liked) = tokio::join!(
                self.scnative_request_json::<PagedPlaylistPageResponse>(
                    Method::GET,
                    "/me/playlists?limit=50&page=0",
                    None,
                ),
                self.scnative_request_json::<PagedPlaylistPageResponse>(
                    Method::GET,
                    "/me/likes/playlists?limit=50&page=0",
                    None,
                ),
            );
            let mut items = Vec::new();
            if let Ok(r) = own {
                items.extend(r.collection.into_iter().map(|p| (p.into_raw(), false)));
            }
            if let Ok(r) = liked {
                items.extend(r.collection.into_iter().map(|p| (p.into_raw(), false)));
            }
            if !items.is_empty() {
                let mut pls = map_playlists_from_dtos(items);
                for pl in &mut pls {
                    if !pl.tracks.is_empty() && pl.tracks.len() <= 50 {
                        self.hydrate_stub_or_preview_tracks(&mut pl.tracks).await;
                    }
                }
                return Ok(pls);
            }
        }

        let url = format!(
            "{SC_API_V2}/users/{user_id}/playlists/liked_and_owned?limit=50&linked_partitioning=1"
        );
        let resp = match self
            .api_request_json::<PlaylistsResponse>(Method::GET, &url)
            .await
        {
            Ok(r) => r,
            Err(_) => {
                let fallback = format!(
                    "{SC_API_V2}/users/{user_id}/playlists_without_albums?limit=50&linked_partitioning=1"
                );
                self.api_request_json(Method::GET, &fallback).await?
            }
        };

        Ok(map_playlists_from_dtos(
            resp.collection.into_iter().map(|p| (p, false)).collect(),
        ))
    }

    /// Loads a playlist and batch-hydrates SoundCloud stub tracks (`/tracks?ids=...`)
    /// because api-v2 only includes full metadata for the first ~5 tracks.
    pub async fn fetch_playlist_tracks(&self, playlist_id: u64) -> Result<Vec<Track>, String> {
        if crate::api::ytmusic::is_ytm_playlist_id(playlist_id) {
            return self.fetch_ytm_playlist_tracks_by_id(playlist_id, "en").await;
        }
        if crate::api::external_import::is_imported_playlist_id(playlist_id) {
            return Err("Imported playlist tracks are stored locally".to_string());
        }
        let url = format!("{SC_API_V2}/playlists/{playlist_id}?representation=full&access=playable,preview,blocked");
        let raw: RawPlaylistDto = match self.api_request_json(Method::GET, &url).await {
            Ok(dto) => dto,
            Err(api_err) => {
                if !self.has_direct_token().await && self.current_session_id().await.is_some() {
                    let mut out = Vec::new();
                    let mut seen = HashSet::new();
                    let mut next_path = Some(format!(
                        "/playlists/soundcloud%3Aplaylists%3A{playlist_id}/tracks?limit=200&linked_partitioning=true"
                    ));
                    let mut pages = 0usize;
                    while let Some(path) = next_path.take() {
                        if pages >= 10 {
                            break;
                        }
                        pages += 1;
                        let page: serde_json::Value =
                            self.scnative_request_json(Method::GET, &path, None).await?;
                        if let Some(items) = page.get("collection").and_then(serde_json::Value::as_array) {
                            for item in items {
                                if let Ok(raw_t) = serde_json::from_value::<RawTrackDto>(item.clone()) {
                                    if let Some(t) = map_raw_track(raw_t, false) {
                                        if seen.insert(t.id) {
                                            out.push(t);
                                        }
                                    }
                                }
                            }
                        }
                        next_path = page
                            .get("next_href")
                            .and_then(serde_json::Value::as_str)
                            .and_then(crate::api::playlists_edit::session_next_rel_path);
                    }
                    return Ok(out);
                }
                return Err(api_err);
            }
        };

        let ordered_ids: Vec<u64> = raw.tracks.iter().map(|t| t.id).collect();
        let mut by_id: HashMap<u64, Track> = HashMap::with_capacity(ordered_ids.len());
        let mut missing_ids = Vec::new();

        for entry in raw.tracks {
            let id = entry.id;
            if let Some(track) = map_raw_track(entry, false) {
                by_id.insert(id, track);
            } else {
                missing_ids.push(id);
            }
        }

        for chunk in missing_ids.chunks(50) {
            let ids_csv = chunk
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let batch_url = format!("{SC_API_V2}/tracks?ids={ids_csv}&access=playable,preview,blocked");
            if let Ok(hydrated) = self
                .api_request_json::<Vec<RawTrackDto>>(Method::GET, &batch_url)
                .await
            {
                for item in hydrated {
                    let id = item.id;
                    if let Some(track) = map_raw_track(item, false) {
                        by_id.insert(id, track);
                    }
                }
            }
        }

        let tracks = ordered_ids
            .into_iter()
            .filter_map(|id| by_id.remove(&id))
            .collect();
        Ok(tracks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_artwork_url_rewrites_large_variants_to_200px() {
        assert_eq!(
            compact_artwork_url(Some(
                "https://i1.sndcdn.com/artworks-0001-t500x500.jpg"
            ))
            .as_deref(),
            Some("https://i1.sndcdn.com/artworks-0001-t200x200.jpg")
        );
        assert_eq!(
            compact_artwork_url(Some("https://i1.sndcdn.com/avatars-0001-large.png")).as_deref(),
            Some("https://i1.sndcdn.com/avatars-0001-t200x200.png")
        );
        assert_eq!(compact_artwork_url(Some("")), None);
    }

    #[test]
    fn normalize_nfc_composes_vietnamese_diacritics() {
        let nfd = "  Gỡ choa\u{0301}ng ca\u{0301} đâ\u{0300}u - NGHE\u{0300}O THÌ  ";
        assert_eq!(normalize_nfc(nfd), "Gỡ choáng cá đầu - NGHÈO THÌ");
    }

    #[test]
    fn paged_oauth_dtos_deserialize_direct_and_wrapped_entries() {
        let tracks_json = r#"{
            "collection": [
                {"id": 1, "title": "Direct Track"},
                {"created_at": "2026-01-01", "track": {"id": 2, "title": "Wrapped Track"}}
            ],
            "page": 0,
            "has_more": true
        }"#;
        let parsed_tracks: PagedTrackPageResponse =
            serde_json::from_str(tracks_json).expect("paged tracks");
        assert_eq!(parsed_tracks.collection.len(), 2);
        let mut items = parsed_tracks.collection.into_iter();
        assert_eq!(items.next().unwrap().into_raw().id, 1);
        assert_eq!(items.next().unwrap().into_raw().id, 2);

        let pls_json = r#"{
            "collection": [
                {"id": 10, "title": "Direct Playlist"},
                {"created_at": "2026-01-01", "playlist": {"id": 20, "title": "Wrapped Playlist"}}
            ]
        }"#;
        let parsed_pls: PagedPlaylistPageResponse =
            serde_json::from_str(pls_json).expect("paged playlists");
        assert_eq!(parsed_pls.collection.len(), 2);
    }

    #[test]
    fn oauth_preview_and_blocked_access_flags_mark_track_as_go_plus() {
        let preview_dto: RawTrackDto = serde_json::from_str(
            r#"{"id": 91, "title": "Go+ Song", "duration": 30000, "access": "preview"}"#,
        )
        .expect("preview track");
        let blocked_dto: RawTrackDto = serde_json::from_str(
            r#"{"id": 92, "title": "Blocked Song", "duration": 30000, "access": "blocked"}"#,
        )
        .expect("blocked track");

        assert!(map_raw_track(preview_dto, false).unwrap().is_go_plus);
        assert!(map_raw_track(blocked_dto, false).unwrap().is_go_plus);
    }

    #[test]
    fn official_search_ranker_lifts_official_upload_above_covers_karaoke_nhac_song_beats_and_previews() {
        crate::api::adblock::apply_config(true, false);

        let page_json = r#"{
            "collection": [
                {
                    "id": 101,
                    "title": "Nơi Này Có Anh (Cover Acoustic)",
                    "duration": 240000,
                    "access": "playable",
                    "user": {"id": 1, "username": "Acoustic Cover Channel"}
                },
                {
                    "id": 102,
                    "title": "Nơi Này Có Anh - Karaoke Beat Chuẩn",
                    "duration": 260000,
                    "access": "playable",
                    "user": {"id": 2, "username": "Karaoke Việt"}
                },
                {
                    "id": 103,
                    "title": "Liên Khúc Nhạc Sống Nơi Này Có Anh",
                    "duration": 250000,
                    "access": "playable",
                    "user": {"id": 3, "username": "Nhạc Sống Thôn Quê"}
                },
                {
                    "id": 104,
                    "title": "Nơi Này Có Anh",
                    "duration": 30000,
                    "full_duration": 260000,
                    "access": "preview",
                    "policy": "SNIP",
                    "publisher_metadata": {"artist": "Sơn Tùng M-TP"},
                    "user": {"id": 4, "username": "Sơn Tùng M-TP"}
                },
                {
                    "id": 105,
                    "title": "Nơi Này Có Anh",
                    "duration": 260000,
                    "full_duration": 260000,
                    "access": "playable",
                    "policy": "ALLOW",
                    "publisher_metadata": {"artist": "Sơn Tùng M-TP"},
                    "user": {"id": 5, "username": "Sơn Tùng M-TP Official"}
                }
            ]
        }"#;

        let resp: SearchTracksResponse = serde_json::from_str(page_json).expect("search json");
        let ranked = process_search_tracks_page("Nơi Này Có Anh Sơn Tùng M-TP", resp.collection);

        assert_eq!(ranked.len(), 5);
        assert_eq!(
            ranked[0].id, 105,
            "full-duration official artist upload must rank #1"
        );
    }

    #[test]
    fn search_ranker_respects_explicit_cover_remix_karaoke_lofi_nightcore_queries() {
        crate::api::adblock::apply_config(true, false);

        for q in [
            "Nơi Này Có Anh cover",
            "Blinding Lights remix",
            "Cắt Đôi Nỗi Sầu karaoke",
            "chill beat",
            "acoustic live",
            "rain lofi",
            "after dark slowed",
            "angel with a shotgun nightcore",
        ] {
            assert!(
                query_requests_derivative(q),
                "query '{q}' must allow derivative results"
            );
        }

        // Words containing substrings like "live" in "Oliver" or "beat" in "Beatles" or "cover" in "Undercover" must NOT trigger derivative mode.
        for clean_q in ["Oliver Tree", "The Beatles", "Stayin Alive", "Undercover"] {
            assert!(
                !query_requests_derivative(clean_q),
                "clean query '{clean_q}' must not falsely trigger derivative mode"
            );
        }

        let cover_page: SearchTracksResponse = serde_json::from_str(
            r#"{
                "collection": [
                    {"id": 201, "title": "Nơi Này Có Anh (Cover)", "duration": 230000, "access": "playable", "user": {"username": "Indie Singer"}},
                    {"id": 202, "title": "Unrelated Track", "duration": 200000, "access": "playable", "user": {"username": "Other"}}
                ]
            }"#,
        )
        .expect("cover search json");
        let ranked = process_search_tracks_page("Nơi Này Có Anh cover", cover_page.collection);
        assert_eq!(ranked[0].id, 201);
    }

    #[test]
    fn search_tracks_drops_promoted_ads_spam_and_hides_previews_when_toggled() {
        crate::api::adblock::apply_config(true, true);
        let before = crate::api::adblock::blocked_ads_count();

        let page_json = r#"{
            "collection": [
                {
                    "id": 301,
                    "title": "Sponsored Summer Hit",
                    "duration": 195000,
                    "access": "playable",
                    "promoted_by": {"id": 999, "username": "Brand"}
                },
                {
                    "id": 302,
                    "title": "[AD] SoundCloud Go+ Promo",
                    "duration": 30000,
                    "access": "playable"
                },
                {
                    "id": 303,
                    "title": "Short Jingle Bumper",
                    "duration": 12000,
                    "access": "playable"
                },
                {
                    "id": 304,
                    "title": "Locked 30s Go+ Snippet",
                    "duration": 30000,
                    "full_duration": 215000,
                    "access": "preview",
                    "policy": "SNIP"
                },
                {
                    "id": 305,
                    "title": "Real Full Song",
                    "duration": 215000,
                    "access": "playable",
                    "publisher_metadata": {"artist": "Real Artist"}
                }
            ]
        }"#;

        let resp: SearchTracksResponse = serde_json::from_str(page_json).expect("search json");
        let tracks = process_search_tracks_page("Real Full Song", resp.collection);

        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].id, 305);
        assert!(crate::api::adblock::blocked_ads_count() >= before + 3);

        // Reset thread-local test flags back to defaults.
        crate::api::adblock::apply_config(true, false);
    }
}
