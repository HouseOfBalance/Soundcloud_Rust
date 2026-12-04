//! [smart-radio] Spotify-style Local Hybrid Recommendation & Smart Radio Engine.
//!
//! Pure native Rust (zero extra crates, `< 40 KB` bounded `taste.json`):
//! 1. **Implicit + Explicit Behavioral Taste Engine (`TasteProfile`)**:
//!    - Fast Skip (`< 20s` on tracks `>= 45s`): negative artist/track delta (`-1.4`), skip count
//!      and exponential cooldown window (`last_skipped_unix`).
//!    - Partial Listen (`>= 20s` and `< 70%` duration): mild positive delta (`+0.35`).
//!    - Full Completion (`>= 70%` duration or natural `AudioEnded` / `AutoAdvanced`): strong
//!      positive boost (`+1.6`) to `artist_affinity` and track `seed_score`.
//!    - Explicit Like / Unlike: `+2.5` on like (clearing skip cooldown), `-2.0` on unlike.
//!    - Smooth 21-day exponential half-life decay toward neutral (`0.0`) so evolving taste stays fresh.
//! 2. **Multi-Seed Fan-Out (`select_radio_seeds`, `SoundCloudClient::fetch_smart_radio_tracks`)**:
//!    - Selects up to 4 diverse seeds: primary anchor (`1.0`), 1–2 recent completed/liked session
//!      tracks (`0.75`), and a top-affinity track from a different artist (`0.60`).
//!    - Concurrent `/tracks/{id}/related` fan-out via `futures_util::future::join_all` with
//!      graceful partial-failure tolerance and single-seed cold-start fallback.
//! 3. **3-Pillar Hybrid Re-Ranker + 80/20 Exploration + Artist Spacing**:
//!    - Collaborative co-occurrence bonus when 2+ seeds recommend the same candidate track.
//!    - Personal artist/track/token taste bonus, skip-cooldown & recent-play filtering, and
//!      Go+ `PREVIEW 30S` deprioritization behind full playable streams.
//!    - Session duration / vibe coherence against the median of the last 3–5 completed tracks.
//!    - ~80% highest-score exploitation + ~20% high-co-occurrence unheard discovery artists
//!      (`play_count == 0`), interleaved so the same artist never plays back-to-back.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::Mutex;

use futures_util::future::join_all;
use serde::{Deserialize, Serialize};

use crate::api::SoundCloudClient;
use crate::i18n::Language;
use crate::library::history::History;
use crate::library::write_atomic;
use crate::models::Track;

/// Maximum persisted artist entries in `taste.json`.
pub const MAX_ARTIST_STATS: usize = 300;
/// Maximum persisted per-track stat entries in `taste.json`.
pub const MAX_TRACK_STATS: usize = 500;
/// Maximum persisted title/vibe keyword weights in `taste.json`.
pub const MAX_TOKEN_STATS: usize = 80;
/// Hard ceiling on serialized `taste.json` bytes (`< 40 KB`).
pub const MAX_TASTE_JSON_BYTES: usize = 39 * 1024;

/// Maximum concurrent `/tracks/{id}/related` seed requests per Smart Radio refill.
pub const MAX_RADIO_SEEDS: usize = 4;
/// Related candidates requested per seed during multi-seed fan-out.
pub const PER_SEED_FETCH_LIMIT: usize = 25;
/// Target batch size returned by Smart Radio (~15–20 tracks).
pub const DEFAULT_SMART_BATCH_SIZE: usize = 18;

/// Listening under 20 seconds on a track `>= 45s` is treated as a Fast Skip.
pub const FAST_SKIP_THRESHOLD_SECS: f64 = 20.0;
/// Short intros/interludes under 45 seconds are exempt from fast-skip penalties.
pub const FAST_SKIP_MIN_DURATION_MS: u64 = 45_000;
/// Listening to `>= 70%` of a track counts as a Full Completion even on manual advance.
pub const COMPLETION_RATIO_THRESHOLD: f64 = 0.70;

/// Smooth exponential decay half-life (21 days in seconds).
const HALF_LIFE_SECS: f64 = 21.0 * 86_400.0;
/// Base cooldown for a track after 1 fast skip (6 hours; scales up on repeated skips).
pub const SKIP_COOLDOWN_BASE_SECS: u64 = 6 * 3600;
/// Window during which recently played tracks are suppressed from radio refills (2 hours).
pub const RECENT_PLAY_WINDOW_SECS: u64 = 2 * 3600;

// Behavioral delta weights
const DELTA_FAST_SKIP_ARTIST: f32 = -1.4;
const DELTA_FAST_SKIP_TRACK: f32 = -1.8;
const DELTA_FAST_SKIP_TOKEN: f32 = -0.25;
const DELTA_PARTIAL_ARTIST: f32 = 0.35;
const DELTA_PARTIAL_TRACK: f32 = 0.35;
const DELTA_COMPLETION_ARTIST: f32 = 1.6;
const DELTA_COMPLETION_TRACK: f32 = 1.6;
const DELTA_COMPLETION_TOKEN: f32 = 0.30;
const DELTA_LIKE: f32 = 2.5;
const DELTA_UNLIKE: f32 = -2.0;

const MIN_ARTIST_AFFINITY: f32 = -8.0;
const MAX_ARTIST_AFFINITY: f32 = 12.0;
const MIN_TRACK_SCORE: f32 = -6.0;
const MAX_TRACK_SCORE: f32 = 12.0;
const MIN_TOKEN_WEIGHT: f32 = -3.0;
const MAX_TOKEN_WEIGHT: f32 = 4.5;

/// Synthetic high-bit flag for deterministic artist-name hashes when `track.artist_id` is `None`.
const SYNTHETIC_ARTIST_BIT: u64 = 1u64 << 63;

/// Common non-informative stopwords excluded when learning vibe tokens from track titles.
const TITLE_STOPWORDS: &[&str] = &[
    "the", "and", "for", "with", "from", "feat", "ft", "prod", "official", "audio", "video",
    "music", "track", "song", "original", "version", "edit", "mix", "free", "download", "out",
    "now", "new", "part", "vol", "you", "your", "this", "that", "nhac", "bai", "hat", "cua",
];

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn round2(v: f32) -> f32 {
    if !v.is_finite() {
        0.0
    } else {
        (v * 100.0).round() / 100.0
    }
}

fn decay_factor(updated_at: u64, now_unix: u64) -> f32 {
    if updated_at == 0 || now_unix <= updated_at {
        return 1.0;
    }
    let elapsed = (now_unix - updated_at) as f64;
    0.5_f64.powf(elapsed / HALF_LIFE_SECS) as f32
}

/// Computes a stable `u64` artist key: uses SoundCloud's `artist_id` when present, or a
/// deterministic FNV-1a hash of the normalized artist name (with bit 63 set) otherwise.
pub fn effective_artist_key(track: &Track) -> Option<u64> {
    if let Some(id) = track.artist_id.filter(|&id| id > 0 && (id & SYNTHETIC_ARTIST_BIT) == 0) {
        return Some(id);
    }
    let trimmed = track.artist.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("unknown artist") {
        return None;
    }
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for ch in trimmed.chars().flat_map(char::to_lowercase) {
        let mut buf = [0u8; 4];
        for &b in ch.encode_utf8(&mut buf).as_bytes() {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    Some(hash | SYNTHETIC_ARTIST_BIT)
}

/// Extracts up to 4 normalized vibe/genre tokens from a track title (e.g. `lofi`, `phonk`, `house`).
pub fn extract_vibe_tokens(title: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in title.split(|c: char| !c.is_alphanumeric()) {
        if raw.chars().count() < 3 || raw.chars().count() > 16 {
            continue;
        }
        if raw.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let low: String = raw.chars().flat_map(char::to_lowercase).collect();
        if TITLE_STOPWORDS.contains(&low.as_str()) || out.contains(&low) {
            continue;
        }
        out.push(low);
        if out.len() >= 4 {
            break;
        }
    }
    out
}

/// Classification of a single listening session on a track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListenOutcome {
    /// `< 20s` on a track `>= 45s` (manual skip/switch).
    FastSkip,
    /// `>= 20s` and `< 70%` of duration.
    PartialListen,
    /// `>= 70%` of duration or natural end-of-track (`AudioEnded` / `AutoAdvanced`).
    FullCompletion,
    /// Short track (`< 45s`) switched early — neutral (not penalized).
    NeutralShort,
}

/// Classifies how a track was listened to before advancing or switching.
pub fn classify_listen(duration_ms: u64, listened_secs: f64, ended_naturally: bool) -> ListenOutcome {
    if ended_naturally {
        return ListenOutcome::FullCompletion;
    }
    let clean_secs = if listened_secs.is_finite() {
        listened_secs.max(0.0)
    } else {
        0.0
    };
    let dur_secs = (duration_ms as f64) / 1000.0;
    if (dur_secs > 0.0 && clean_secs >= COMPLETION_RATIO_THRESHOLD * dur_secs)
        || (dur_secs <= 0.0 && clean_secs >= 150.0)
    {
        return ListenOutcome::FullCompletion;
    }
    if clean_secs >= FAST_SKIP_THRESHOLD_SECS {
        return ListenOutcome::PartialListen;
    }
    if duration_ms >= FAST_SKIP_MIN_DURATION_MS {
        ListenOutcome::FastSkip
    } else {
        ListenOutcome::NeutralShort
    }
}

/// Per-artist learned affinity and play counters.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ArtistTaste {
    #[serde(rename = "i")]
    pub artist_key: u64,
    #[serde(rename = "a")]
    pub affinity: f32,
    #[serde(rename = "p", skip_serializing_if = "is_zero_u32")]
    pub plays: u32,
    #[serde(rename = "c", skip_serializing_if = "is_zero_u32")]
    pub completions: u32,
    #[serde(rename = "s", skip_serializing_if = "is_zero_u32")]
    pub fast_skips: u32,
    #[serde(rename = "l", skip_serializing_if = "is_zero_u32")]
    pub likes: u32,
    #[serde(rename = "u", skip_serializing_if = "is_zero_u64")]
    pub updated_at: u64,
}

impl ArtistTaste {
    pub fn decayed_affinity(&self, now_unix: u64) -> f32 {
        if !self.affinity.is_finite() {
            return 0.0;
        }
        (self.affinity * decay_factor(self.updated_at, now_unix))
            .clamp(MIN_ARTIST_AFFINITY, MAX_ARTIST_AFFINITY)
    }

    fn apply_delta(&mut self, delta: f32, now_unix: u64) {
        let base = self.decayed_affinity(now_unix);
        self.affinity = round2((base + delta).clamp(MIN_ARTIST_AFFINITY, MAX_ARTIST_AFFINITY));
        if now_unix > 0 {
            self.updated_at = now_unix;
        }
    }

    fn salience(&self, now_unix: u64) -> f32 {
        self.decayed_affinity(now_unix).abs()
            + (self.likes as f32) * 1.5
            + (self.completions as f32) * 0.35
    }
}

/// Per-track learned seed score, completion/skip counters, and cooldown timestamps.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TrackTaste {
    #[serde(rename = "i")]
    pub track_id: u64,
    #[serde(rename = "a", skip_serializing_if = "Option::is_none")]
    pub artist_key: Option<u64>,
    #[serde(rename = "s")]
    pub seed_score: f32,
    #[serde(rename = "c", skip_serializing_if = "is_zero_u32")]
    pub completions: u32,
    #[serde(rename = "k", skip_serializing_if = "is_zero_u32")]
    pub fast_skips: u32,
    #[serde(rename = "l", skip_serializing_if = "is_false")]
    pub liked: bool,
    #[serde(rename = "p", skip_serializing_if = "is_zero_u64")]
    pub last_played_unix: u64,
    #[serde(rename = "x", skip_serializing_if = "is_zero_u64")]
    pub last_skipped_unix: u64,
}

impl TrackTaste {
    fn updated_at(&self) -> u64 {
        self.last_played_unix.max(self.last_skipped_unix)
    }

    pub fn decayed_score(&self, now_unix: u64) -> f32 {
        if !self.seed_score.is_finite() {
            return 0.0;
        }
        (self.seed_score * decay_factor(self.updated_at(), now_unix))
            .clamp(MIN_TRACK_SCORE, MAX_TRACK_SCORE)
    }

    fn apply_delta(&mut self, delta: f32, now_unix: u64) {
        let base = self.decayed_score(now_unix);
        self.seed_score = round2((base + delta).clamp(MIN_TRACK_SCORE, MAX_TRACK_SCORE));
    }

    pub fn is_on_skip_cooldown(&self, now_unix: u64) -> bool {
        if self.last_skipped_unix == 0 || self.fast_skips == 0 || self.liked {
            return false;
        }
        if now_unix < self.last_skipped_unix {
            return true;
        }
        let mult = match self.fast_skips {
            1 => 1,
            2 => 4,  // 24h
            _ => 12, // 72h
        };
        now_unix.saturating_sub(self.last_skipped_unix) < SKIP_COOLDOWN_BASE_SECS * mult
    }

    fn salience(&self, now_unix: u64) -> f32 {
        self.decayed_score(now_unix).abs()
            + if self.liked { 3.0 } else { 0.0 }
            + if self.is_on_skip_cooldown(now_unix) { 3.5 } else { 0.0 }
            + (self.completions as f32) * 0.4
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct TokenTaste {
    #[serde(rename = "t")]
    token: String,
    #[serde(rename = "w")]
    weight: f32,
    #[serde(rename = "u", skip_serializing_if = "is_zero_u64")]
    updated_at: u64,
}

impl TokenTaste {
    fn decayed_weight(&self, now_unix: u64) -> f32 {
        if !self.weight.is_finite() {
            return 0.0;
        }
        (self.weight * decay_factor(self.updated_at, now_unix))
            .clamp(MIN_TOKEN_WEIGHT, MAX_TOKEN_WEIGHT)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct PersistedTaste {
    #[serde(rename = "v")]
    version: u8,
    #[serde(default)]
    artists: Vec<ArtistTaste>,
    #[serde(default)]
    tracks: Vec<TrackTaste>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tokens: Vec<TokenTaste>,
}

/// Lightweight UI summary of the user's learned `TasteProfile` (zero allocations).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TasteSummary {
    pub favorite_artists: usize,
    pub total_artists: usize,
    pub completed_tracks: usize,
    pub total_fast_skips: usize,
}

static GLOBAL_SUMMARY: Mutex<TasteSummary> = Mutex::new(TasteSummary {
    favorite_artists: 0,
    total_artists: 0,
    completed_tracks: 0,
    total_fast_skips: 0,
});

/// Publishes the latest `TasteSummary` for stateless UI views (e.g. Settings).
pub fn publish_global_summary(summary: TasteSummary) {
    *GLOBAL_SUMMARY.lock().unwrap_or_else(|e| e.into_inner()) = summary;
}

/// Reads the latest `TasteSummary` without disk I/O.
pub fn global_summary() -> TasteSummary {
    *GLOBAL_SUMMARY.lock().unwrap_or_else(|e| e.into_inner())
}

/// Formats the live Taste Profile summary line for the Settings -> Playback card.
pub fn format_settings_taste_summary(lang: Language, s: TasteSummary) -> String {
    if s.total_artists == 0 && s.completed_tracks == 0 && s.total_fast_skips == 0 {
        return match lang {
            Language::English => "Taste profile: learns automatically as you listen".to_string(),
            Language::Vietnamese => "Hồ sơ gu nhạc: tự động học khi bạn nghe nhạc".to_string(),
        };
    }
    match lang {
        Language::English => format!(
            "Learned: {} favorite artists · {} completed tracks · {} fast-skips",
            s.favorite_artists, s.completed_tracks, s.total_fast_skips
        ),
        Language::Vietnamese => format!(
            "Đã học: {} nghệ sĩ yêu thích · {} bài nghe trọn · {} lần lướt nhanh",
            s.favorite_artists, s.completed_tracks, s.total_fast_skips
        ),
    }
}

/// Formats the subtitle on the Home tab's "Smart Radio For You" hero card.
pub fn format_home_hero_subtitle(lang: Language, s: TasteSummary) -> String {
    if s.favorite_artists == 0 && s.completed_tracks == 0 {
        return match lang {
            Language::English => {
                "Multi-seed mix that adapts to completions, likes & <20s skips · 80% fit, 20% discovery"
                    .to_string()
            }
            Language::Vietnamese => {
                "Đài phát đa hạt giống tự học từ bài nghe trọn, lượt thích & lướt <20s · 80% hợp gu, 20% mới"
                    .to_string()
            }
        };
    }
    match lang {
        Language::English => format!(
            "Powered by {} favorite artists & {} completed tracks · 80% your vibe, 20% fresh discovery",
            s.favorite_artists.max(1),
            s.completed_tracks
        ),
        Language::Vietnamese => format!(
            "Phối từ {} nghệ sĩ yêu thích & {} bài nghe trọn · 80% hợp gu, 20% khám phá mới",
            s.favorite_artists.max(1),
            s.completed_tracks
        ),
    }
}

/// Formats the toast shown when a 1-click Smart Mix launches.
pub fn format_smart_mix_toast(lang: Language, count: usize) -> String {
    match lang {
        Language::English => format!("Smart Radio: queued {count} personalized tracks"),
        Language::Vietnamese => format!("Đài phát Thông minh: đã lên danh sách {count} bài hợp gu"),
    }
}

/// Bounded in-memory and disk-persisted (`taste.json`) behavioral taste model.
#[derive(Debug, Clone, Default)]
pub struct TasteProfile {
    artists: HashMap<u64, ArtistTaste>,
    tracks: HashMap<u64, TrackTaste>,
    tokens: HashMap<String, TokenTaste>,
}

impl TasteProfile {
    /// Loads `taste.json` next to `config.json`, tolerating missing, partial, or corrupt files.
    pub fn load(path: &Path) -> Self {
        let Ok(raw) = std::fs::read(path) else {
            return Self::default();
        };
        Self::from_json_bytes(&raw)
    }

    /// Parses `TasteProfile` from JSON bytes (`#[serde(default)]` resilient).
    pub fn from_json_bytes(raw: &[u8]) -> Self {
        let persisted: PersistedTaste = serde_json::from_slice(raw).unwrap_or_default();
        let mut profile = Self {
            artists: HashMap::with_capacity(persisted.artists.len().min(MAX_ARTIST_STATS)),
            tracks: HashMap::with_capacity(persisted.tracks.len().min(MAX_TRACK_STATS)),
            tokens: HashMap::with_capacity(persisted.tokens.len().min(MAX_TOKEN_STATS)),
        };
        for mut a in persisted.artists {
            if a.artist_key == 0 {
                continue;
            }
            a.affinity = round2(a.affinity.clamp(MIN_ARTIST_AFFINITY, MAX_ARTIST_AFFINITY));
            profile.artists.insert(a.artist_key, a);
        }
        for mut t in persisted.tracks {
            if t.track_id == 0 {
                continue;
            }
            t.seed_score = round2(t.seed_score.clamp(MIN_TRACK_SCORE, MAX_TRACK_SCORE));
            profile.tracks.insert(t.track_id, t);
        }
        for mut tk in persisted.tokens {
            if tk.token.is_empty() || tk.token.len() > 24 {
                continue;
            }
            tk.weight = round2(tk.weight.clamp(MIN_TOKEN_WEIGHT, MAX_TOKEN_WEIGHT));
            profile.tokens.insert(tk.token.clone(), tk);
        }
        profile.prune(crate::library::unix_now());
        profile
    }

    /// Enforces artist/track/token caps so RAM stays tiny.
    pub fn prune(&mut self, now_unix: u64) {
        if self.artists.len() > MAX_ARTIST_STATS {
            let mut list: Vec<ArtistTaste> = std::mem::take(&mut self.artists).into_values().collect();
            list.sort_by(|a, b| {
                b.salience(now_unix)
                    .total_cmp(&a.salience(now_unix))
                    .then_with(|| b.updated_at.cmp(&a.updated_at))
                    .then_with(|| a.artist_key.cmp(&b.artist_key))
            });
            list.truncate(MAX_ARTIST_STATS);
            self.artists = list.into_iter().map(|a| (a.artist_key, a)).collect();
        }
        if self.tracks.len() > MAX_TRACK_STATS {
            let mut list: Vec<TrackTaste> = std::mem::take(&mut self.tracks).into_values().collect();
            list.sort_by(|a, b| {
                b.salience(now_unix)
                    .total_cmp(&a.salience(now_unix))
                    .then_with(|| b.updated_at().cmp(&a.updated_at()))
                    .then_with(|| a.track_id.cmp(&b.track_id))
            });
            list.truncate(MAX_TRACK_STATS);
            self.tracks = list.into_iter().map(|t| (t.track_id, t)).collect();
        }
        if self.tokens.len() > MAX_TOKEN_STATS {
            let mut list: Vec<TokenTaste> = std::mem::take(&mut self.tokens).into_values().collect();
            list.sort_by(|a, b| {
                b.decayed_weight(now_unix)
                    .abs()
                    .total_cmp(&a.decayed_weight(now_unix).abs())
                    .then_with(|| b.updated_at.cmp(&a.updated_at))
            });
            list.truncate(MAX_TOKEN_STATS);
            self.tokens = list.into_iter().map(|t| (t.token.clone(), t)).collect();
        }
    }

    /// Serializes `TasteProfile` into compact JSON guaranteed `< 40 KB`.
    pub fn to_json_bytes(&self, now_unix: u64) -> Result<Vec<u8>, String> {
        let mut artists: Vec<ArtistTaste> = self.artists.values().cloned().collect();
        artists.sort_by(|a, b| {
            b.salience(now_unix)
                .total_cmp(&a.salience(now_unix))
                .then_with(|| a.artist_key.cmp(&b.artist_key))
        });
        artists.truncate(MAX_ARTIST_STATS);

        let mut tracks: Vec<TrackTaste> = self.tracks.values().cloned().collect();
        tracks.sort_by(|a, b| {
            b.salience(now_unix)
                .total_cmp(&a.salience(now_unix))
                .then_with(|| a.track_id.cmp(&b.track_id))
        });
        tracks.truncate(MAX_TRACK_STATS);

        let mut tokens: Vec<TokenTaste> = self
            .tokens
            .values()
            .filter(|t| t.weight.abs() >= 0.05)
            .cloned()
            .collect();
        tokens.sort_by(|a, b| {
            b.decayed_weight(now_unix)
                .abs()
                .total_cmp(&a.decayed_weight(now_unix).abs())
                .then_with(|| a.token.cmp(&b.token))
        });
        tokens.truncate(MAX_TOKEN_STATS);

        loop {
            let payload = PersistedTaste {
                version: 1,
                artists: artists.clone(),
                tracks: tracks.clone(),
                tokens: tokens.clone(),
            };
            let bytes = serde_json::to_vec(&payload)
                .map_err(|e| format!("Serialize taste profile failed: {e}"))?;
            if bytes.len() <= MAX_TASTE_JSON_BYTES
                || (artists.len() <= 32 && tracks.len() <= 32 && tokens.is_empty())
            {
                return Ok(bytes);
            }
            if !tokens.is_empty() {
                tokens.truncate(tokens.len() / 2);
            } else if tracks.len() > 32 {
                tracks.truncate(tracks.len().saturating_sub(40).max(32));
            } else {
                artists.truncate(artists.len().saturating_sub(25).max(32));
            }
        }
    }

    /// Atomically persists `taste.json` via temp-file + rename (used by unit tests).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn save_atomic(&mut self, path: &Path, now_unix: u64) -> Result<(), String> {
        if path.as_os_str().is_empty() {
            return Ok(());
        }
        self.prune(now_unix);
        let bytes = self.to_json_bytes(now_unix)?;
        write_atomic(path, &bytes)
    }

    /// Prunes in-memory caps and enqueues off-thread JSON serialization + atomic disk write
    /// on `motly-persist` (coalesced by `path`).
    #[allow(dead_code)]
    pub fn save_background(&mut self, path: &Path, now_unix: u64) {
        if path.as_os_str().is_empty() {
            return;
        }
        self.prune(now_unix);
        let snapshot = self.clone();
        let target = path.to_path_buf();
        crate::library::enqueue_write_deferred(target, move || {
            snapshot.to_json_bytes(now_unix).ok()
        });
    }

    /// Clears all learned preferences.
    pub fn clear(&mut self) {
        self.artists.clear();
        self.tracks.clear();
        self.tokens.clear();
    }

    /// Records an implicit listening signal when a track finishes, auto-advances, or is skipped.
    pub fn record_listen(
        &mut self,
        track: &Track,
        listened_secs: f64,
        ended_naturally: bool,
        now_unix: u64,
    ) -> ListenOutcome {
        if track.id == 0 {
            return ListenOutcome::NeutralShort;
        }
        let outcome = classify_listen(track.duration_ms, listened_secs, ended_naturally);
        let artist_key = effective_artist_key(track);

        match outcome {
            ListenOutcome::FastSkip => {
                let entry = self.tracks.entry(track.id).or_insert_with(|| TrackTaste {
                    track_id: track.id,
                    artist_key,
                    liked: track.liked,
                    ..TrackTaste::default()
                });
                entry.artist_key = artist_key.or(entry.artist_key);
                entry.apply_delta(DELTA_FAST_SKIP_TRACK, now_unix);
                entry.fast_skips = entry.fast_skips.saturating_add(1);
                entry.last_skipped_unix = now_unix;

                if let Some(akey) = artist_key {
                    let art = self.artists.entry(akey).or_insert_with(|| ArtistTaste {
                        artist_key: akey,
                        ..ArtistTaste::default()
                    });
                    art.apply_delta(DELTA_FAST_SKIP_ARTIST, now_unix);
                    art.fast_skips = art.fast_skips.saturating_add(1);
                }
                self.update_tokens(&track.title, DELTA_FAST_SKIP_TOKEN, now_unix);
            }
            ListenOutcome::PartialListen => {
                let entry = self.tracks.entry(track.id).or_insert_with(|| TrackTaste {
                    track_id: track.id,
                    artist_key,
                    liked: track.liked,
                    ..TrackTaste::default()
                });
                entry.artist_key = artist_key.or(entry.artist_key);
                entry.apply_delta(DELTA_PARTIAL_TRACK, now_unix);
                entry.last_played_unix = now_unix;

                if let Some(akey) = artist_key {
                    let art = self.artists.entry(akey).or_insert_with(|| ArtistTaste {
                        artist_key: akey,
                        ..ArtistTaste::default()
                    });
                    art.apply_delta(DELTA_PARTIAL_ARTIST, now_unix);
                    art.plays = art.plays.saturating_add(1);
                }
            }
            ListenOutcome::FullCompletion => {
                let entry = self.tracks.entry(track.id).or_insert_with(|| TrackTaste {
                    track_id: track.id,
                    artist_key,
                    liked: track.liked,
                    ..TrackTaste::default()
                });
                entry.artist_key = artist_key.or(entry.artist_key);
                entry.apply_delta(DELTA_COMPLETION_TRACK, now_unix);
                entry.completions = entry.completions.saturating_add(1);
                entry.last_played_unix = now_unix;
                entry.last_skipped_unix = 0;
                if track.liked {
                    entry.liked = true;
                }

                if let Some(akey) = artist_key {
                    let art = self.artists.entry(akey).or_insert_with(|| ArtistTaste {
                        artist_key: akey,
                        ..ArtistTaste::default()
                    });
                    art.apply_delta(DELTA_COMPLETION_ARTIST, now_unix);
                    art.plays = art.plays.saturating_add(1);
                    art.completions = art.completions.saturating_add(1);
                }
                self.update_tokens(&track.title, DELTA_COMPLETION_TOKEN, now_unix);
            }
            ListenOutcome::NeutralShort => {}
        }

        self.prune(now_unix);
        outcome
    }

    /// Records an explicit Like (`+2.5`) or Unlike (`-2.0`).
    pub fn record_like(&mut self, track: Option<&Track>, track_id: u64, liked: bool, now_unix: u64) {
        if track_id == 0 {
            return;
        }
        let artist_key = track
            .and_then(effective_artist_key)
            .or_else(|| self.tracks.get(&track_id).and_then(|t| t.artist_key));
        let delta = if liked { DELTA_LIKE } else { DELTA_UNLIKE };

        let entry = self.tracks.entry(track_id).or_insert_with(|| TrackTaste {
            track_id,
            artist_key,
            ..TrackTaste::default()
        });
        entry.artist_key = artist_key.or(entry.artist_key);
        entry.apply_delta(delta, now_unix);
        entry.liked = liked;
        if liked {
            entry.last_skipped_unix = 0;
            entry.last_played_unix = entry.last_played_unix.max(now_unix);
        }

        if let Some(akey) = artist_key {
            let art = self.artists.entry(akey).or_insert_with(|| ArtistTaste {
                artist_key: akey,
                ..ArtistTaste::default()
            });
            art.apply_delta(delta, now_unix);
            if liked {
                art.likes = art.likes.saturating_add(1);
            } else {
                art.likes = art.likes.saturating_sub(1);
            }
        }

        if let Some(t) = track {
            let tok_delta = if liked { 0.45 } else { -0.35 };
            self.update_tokens(&t.title, tok_delta, now_unix);
        }

        self.prune(now_unix);
    }

    fn update_tokens(&mut self, title: &str, delta: f32, now_unix: u64) {
        for tok in extract_vibe_tokens(title) {
            let entry = self.tokens.entry(tok.clone()).or_insert_with(|| TokenTaste {
                token: tok,
                ..TokenTaste::default()
            });
            let base = entry.decayed_weight(now_unix);
            entry.weight = round2((base + delta).clamp(MIN_TOKEN_WEIGHT, MAX_TOKEN_WEIGHT));
            if now_unix > 0 {
                entry.updated_at = now_unix;
            }
        }
    }

    pub fn artist_affinity(&self, artist_key: u64, now_unix: u64) -> f32 {
        self.artists
            .get(&artist_key)
            .map(|a| a.decayed_affinity(now_unix))
            .unwrap_or(0.0)
    }

    pub fn artist_play_count_for_track(&self, track: &Track) -> u32 {
        effective_artist_key(track)
            .and_then(|k| self.artists.get(&k))
            .map(|a| a.plays + a.likes)
            .unwrap_or(0)
    }

    pub fn track_score(&self, track_id: u64, now_unix: u64) -> f32 {
        self.tracks
            .get(&track_id)
            .map(|t| t.decayed_score(now_unix))
            .unwrap_or(0.0)
    }

    pub fn track_completions(&self, track_id: u64) -> u32 {
        self.tracks.get(&track_id).map(|t| t.completions).unwrap_or(0)
    }

    pub fn is_on_skip_cooldown(&self, track_id: u64, now_unix: u64) -> bool {
        self.tracks
            .get(&track_id)
            .is_some_and(|t| t.is_on_skip_cooldown(now_unix))
    }

    pub fn was_played_recently(&self, track_id: u64, now_unix: u64, window_secs: u64) -> bool {
        self.tracks.get(&track_id).is_some_and(|t| {
            t.last_played_unix > 0
                && now_unix >= t.last_played_unix
                && now_unix - t.last_played_unix < window_secs
        })
    }

    pub fn title_token_bonus(&self, title: &str, now_unix: u64) -> f32 {
        let mut sum = 0.0f32;
        for tok in extract_vibe_tokens(title) {
            if let Some(tk) = self.tokens.get(&tok) {
                sum += tk.decayed_weight(now_unix) * 0.22;
            }
        }
        sum.clamp(-0.8, 0.9)
    }

    #[cfg(test)]
    pub fn artist_len(&self) -> usize {
        self.artists.len()
    }

    #[cfg(test)]
    pub fn track_len(&self) -> usize {
        self.tracks.len()
    }

    /// Computes summary counters for Home hero & Settings UI.
    pub fn summary(&self, now_unix: u64) -> TasteSummary {
        let favorite_artists = self
            .artists
            .values()
            .filter(|a| a.decayed_affinity(now_unix) >= 0.8 || a.completions > 0 || a.likes > 0)
            .count();
        let completed_tracks = self
            .tracks
            .values()
            .filter(|t| t.completions > 0 || t.liked)
            .count();
        let total_fast_skips: usize = self
            .tracks
            .values()
            .map(|t| t.fast_skips as usize)
            .sum();
        TasteSummary {
            favorite_artists,
            total_artists: self.artists.len(),
            completed_tracks,
            total_fast_skips,
        }
    }

    /// Top positively-scored track IDs in `TasteProfile` (optionally excluding `avoid_artist`).
    pub fn top_affinity_tracks(
        &self,
        avoid_artist: Option<u64>,
        exclude_ids: &HashSet<u64>,
        now_unix: u64,
        limit: usize,
    ) -> Vec<(u64, Option<u64>, f32)> {
        let mut scored: Vec<(u64, Option<u64>, f32)> = self
            .tracks
            .values()
            .filter(|t| {
                !exclude_ids.contains(&t.track_id)
                    && !t.is_on_skip_cooldown(now_unix)
                    && (t.liked || t.completions > 0 || t.decayed_score(now_unix) > 0.4)
                    && (avoid_artist.is_none() || t.artist_key != avoid_artist)
            })
            .map(|t| {
                let art_bonus = t
                    .artist_key
                    .map(|ak| self.artist_affinity(ak, now_unix) * 0.45)
                    .unwrap_or(0.0);
                let sc = t.decayed_score(now_unix)
                    + art_bonus
                    + if t.liked { 1.2 } else { 0.0 };
                (t.track_id, t.artist_key, sc)
            })
            .filter(|(_, _, sc)| *sc > 0.2)
            .collect();

        scored.sort_by(|a, b| b.2.total_cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
        scored.truncate(limit);
        scored
    }
}

/// Role of a seed track in multi-seed Smart Radio fan-out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeedKind {
    PrimaryAnchor,
    RecentSession,
    AffinityFavorite,
}

/// A weighted seed track passed to `/tracks/{seed_id}/related`.
#[derive(Debug, Clone)]
pub struct RadioSeed {
    pub track_id: u64,
    pub artist_key: Option<u64>,
    pub weight: f32,
    pub kind: SeedKind,
}

/// Selects up to `MAX_RADIO_SEEDS` (4) diverse seed tracks:
/// 1. Primary anchor (`weight = 1.0`) when continuing from a finished track.
/// 2. 1–2 recent completed / liked / non-skipped tracks from session history (`weight = 0.75`).
/// 3. Top-scored favorite track from `TasteProfile` or `likes` from a different artist (`weight = 0.60`).
///
/// Falls back cleanly to a single seed (or `fallback_pool` for cold-start Smart Mix) when no
/// history or learned taste exists yet.
pub fn select_radio_seeds(
    primary: Option<&Track>,
    history_tracks: &[Track],
    likes: &[Track],
    fallback_pool: &[Track],
    taste: &TasteProfile,
    now_unix: u64,
) -> Vec<RadioSeed> {
    let mut seeds: Vec<RadioSeed> = Vec::with_capacity(MAX_RADIO_SEEDS);
    let mut used_ids: HashSet<u64> = HashSet::with_capacity(8);
    let mut used_artists: HashSet<u64> = HashSet::with_capacity(8);

    let primary_artist = primary.and_then(effective_artist_key);
    if let Some(anchor) = primary.filter(|t| t.id > 0) {
        used_ids.insert(anchor.id);
        if let Some(ak) = primary_artist {
            used_artists.insert(ak);
        }
        seeds.push(RadioSeed {
            track_id: anchor.id,
            artist_key: primary_artist,
            weight: 1.0,
            kind: SeedKind::PrimaryAnchor,
        });
    } else if let Some(&(tid, akey, _)) = taste
        .top_affinity_tracks(None, &used_ids, now_unix, 1)
        .first()
    {
        // 1-Click Smart Mix without an active anchor: pick top favorite track as primary seed!
        used_ids.insert(tid);
        if let Some(ak) = akey {
            used_artists.insert(ak);
        }
        seeds.push(RadioSeed {
            track_id: tid,
            artist_key: akey,
            weight: 1.0,
            kind: SeedKind::AffinityFavorite,
        });
    }

    // Recent session / history seeds (1–2 tracks that were completed, liked, or non-skipped).
    let max_session_seeds = if primary.is_some() { 2 } else { 3 };
    let mut session_added = 0usize;
    // Pass 1: strictly completed or liked history tracks with distinct artists when possible.
    for pass in 0..2 {
        if session_added >= max_session_seeds || seeds.len() >= MAX_RADIO_SEEDS - 1 {
            break;
        }
        for t in history_tracks.iter().take(20) {
            if t.id == 0 || used_ids.contains(&t.id) {
                continue;
            }
            if taste.is_on_skip_cooldown(t.id, now_unix) || taste.track_score(t.id, now_unix) < -0.5 {
                continue;
            }
            let explicitly_positive =
                t.liked || taste.track_completions(t.id) > 0 || taste.track_score(t.id, now_unix) > 0.2;
            if pass == 0 && !explicitly_positive {
                continue;
            }
            let akey = effective_artist_key(t);
            if pass == 0 && akey.is_some_and(|ak| used_artists.contains(&ak)) {
                continue;
            }
            used_ids.insert(t.id);
            if let Some(ak) = akey {
                used_artists.insert(ak);
            }
            seeds.push(RadioSeed {
                track_id: t.id,
                artist_key: akey,
                weight: 0.75,
                kind: SeedKind::RecentSession,
            });
            session_added += 1;
            if session_added >= max_session_seeds || seeds.len() >= MAX_RADIO_SEEDS - 1 {
                break;
            }
        }
    }

    // Affinity seed: top-scored favorite from TasteProfile or Likes from a DIFFERENT artist than Seed #1.
    let anchor_artist = seeds.first().and_then(|s| s.artist_key);
    if seeds.len() < MAX_RADIO_SEEDS {
        for (tid, akey, _) in taste.top_affinity_tracks(anchor_artist, &used_ids, now_unix, 6) {
            if akey.is_some_and(|ak| used_artists.contains(&ak)) && seeds.len() >= 2 {
                continue;
            }
            used_ids.insert(tid);
            if let Some(ak) = akey {
                used_artists.insert(ak);
            }
            seeds.push(RadioSeed {
                track_id: tid,
                artist_key: akey,
                weight: if seeds.is_empty() { 1.0 } else { 0.60 },
                kind: SeedKind::AffinityFavorite,
            });
            if seeds.len() >= MAX_RADIO_SEEDS {
                break;
            }
        }
    }

    // Supplement from `likes` (preferring artists different from Seed #1).
    if seeds.len() < MAX_RADIO_SEEDS {
        for t in likes.iter().take(24) {
            if t.id == 0 || used_ids.contains(&t.id) || taste.is_on_skip_cooldown(t.id, now_unix) {
                continue;
            }
            let akey = effective_artist_key(t);
            if anchor_artist.is_some() && akey == anchor_artist {
                continue;
            }
            if akey.is_some_and(|ak| used_artists.contains(&ak)) && seeds.len() >= 2 {
                continue;
            }
            used_ids.insert(t.id);
            if let Some(ak) = akey {
                used_artists.insert(ak);
            }
            seeds.push(RadioSeed {
                track_id: t.id,
                artist_key: akey,
                weight: if seeds.is_empty() { 1.0 } else { 0.60 },
                kind: SeedKind::AffinityFavorite,
            });
            if seeds.len() >= MAX_RADIO_SEEDS {
                break;
            }
        }
    }

    // Cold-start fallback for 1-click Smart Mix when history, taste, and likes are all empty.
    if seeds.is_empty() {
        for t in fallback_pool.iter().take(12) {
            if t.id == 0 || used_ids.contains(&t.id) || t.is_go_plus {
                continue;
            }
            let akey = effective_artist_key(t);
            if akey.is_some_and(|ak| used_artists.contains(&ak)) && !seeds.is_empty() {
                continue;
            }
            used_ids.insert(t.id);
            if let Some(ak) = akey {
                used_artists.insert(ak);
            }
            seeds.push(RadioSeed {
                track_id: t.id,
                artist_key: akey,
                weight: if seeds.is_empty() { 1.0 } else { 0.75 },
                kind: SeedKind::RecentSession,
            });
            if seeds.len() >= 3 {
                break;
            }
        }
    }

    seeds.truncate(MAX_RADIO_SEEDS);
    seeds
}

/// Computes the median `duration_ms` of the last 3–5 completed / non-skipped session tracks.
pub fn compute_session_median_duration_ms(
    primary: Option<&Track>,
    history_tracks: &[Track],
    taste: &TasteProfile,
    now_unix: u64,
) -> Option<u64> {
    let mut durs: Vec<u64> = Vec::with_capacity(5);
    if let Some(p) = primary.filter(|t| t.duration_ms >= 30_000) {
        durs.push(p.duration_ms);
    }
    for t in history_tracks.iter().take(12) {
        if durs.len() >= 5 {
            break;
        }
        if t.duration_ms < 30_000 || primary.is_some_and(|p| p.id == t.id) {
            continue;
        }
        if taste.is_on_skip_cooldown(t.id, now_unix) || taste.track_score(t.id, now_unix) < -0.5 {
            continue;
        }
        durs.push(t.duration_ms);
    }
    if durs.is_empty() {
        return None;
    }
    durs.sort_unstable();
    let mid = durs.len() / 2;
    Some((durs[mid] + durs[durs.len() - 1 - mid]) / 2)
}

/// Smooth log-ratio score bonus/penalty comparing a candidate's duration to the session median.
/// Prevents abrupt 90-minute DJ set injections into 3-minute song sessions (and vice versa).
pub fn duration_coherence_delta(candidate_ms: u64, median_ms: u64) -> f32 {
    if candidate_ms == 0 || median_ms == 0 {
        return 0.0;
    }
    let c = (candidate_ms.max(15_000)) as f32;
    let m = (median_ms.max(15_000)) as f32;
    let log_diff = (c / m).ln().abs();
    if log_diff <= 0.35 {
        0.90 * (1.0 - (log_diff / 0.35) * 0.40)
    } else if log_diff <= 0.75 {
        0.54 * (1.0 - (log_diff - 0.35) / 0.40)
    } else {
        -((log_diff - 0.75) * 2.2).min(6.0)
    }
}

/// Self-contained ranking request snapshot (safe to move across async tasks or threads).
#[derive(Debug, Clone)]
pub struct SmartRadioRequest {
    pub seeds: Vec<RadioSeed>,
    pub taste: TasteProfile,
    pub existing_queue_ids: HashSet<u64>,
    pub recent_played_ids: HashSet<u64>,
    pub median_duration_ms: Option<u64>,
    pub last_artist_key: Option<u64>,
    pub batch_size: usize,
    pub now_unix: u64,
}

impl SmartRadioRequest {
    pub fn from_app_state(
        primary: Option<&Track>,
        queue: &[Track],
        history: &History,
        likes: &[Track],
        fallback_pool: &[Track],
        taste: &TasteProfile,
        now_unix: u64,
    ) -> Self {
        let hist_tracks: Vec<Track> = history.entries.iter().map(|e| e.track.clone()).collect();
        let seeds = select_radio_seeds(primary, &hist_tracks, likes, fallback_pool, taste, now_unix);
        let existing_queue_ids: HashSet<u64> = queue.iter().map(|t| t.id).collect();
        let recent_played_ids: HashSet<u64> = history
            .entries
            .iter()
            .take(18)
            .filter(|e| {
                e.played_at == 0
                    || now_unix <= e.played_at
                    || now_unix - e.played_at < RECENT_PLAY_WINDOW_SECS
            })
            .map(|e| e.track.id)
            .collect();
        let median_duration_ms =
            compute_session_median_duration_ms(primary, &hist_tracks, taste, now_unix);
        let last_artist_key = primary.and_then(effective_artist_key);
        Self {
            seeds,
            taste: taste.clone(),
            existing_queue_ids,
            recent_played_ids,
            median_duration_ms,
            last_artist_key,
            batch_size: DEFAULT_SMART_BATCH_SIZE,
            now_unix,
        }
    }
}

#[derive(Debug, Clone)]
struct CandidateAcc {
    track: Track,
    artist_key: Option<u64>,
    seed_rank_sum: f32,
    seed_mask: u8,
    seed_hits: u32,
}

#[derive(Debug, Clone)]
struct ScoredCandidate {
    track: Track,
    artist_key: Option<u64>,
    total_score: f32,
    discovery_score: f32,
    is_discovery_artist: bool,
}

/// Spotify-style 3-pillar candidate re-ranker + 80/20 exploit/explore selector + artist spacing.
pub fn rank_smart_radio_candidates(
    seed_batches: &[(RadioSeed, Vec<Track>)],
    req: &SmartRadioRequest,
) -> Vec<Track> {
    let target = req.batch_size.max(1);
    let seed_ids: HashSet<u64> = req.seeds.iter().map(|s| s.track_id).collect();

    // 1. Merge candidates across seeds and track collaborative co-occurrence.
    let mut merged: HashMap<u64, CandidateAcc> = HashMap::new();
    let mut order_ids: Vec<u64> = Vec::new();
    for (seed_idx, (seed, tracks)) in seed_batches.iter().take(8).enumerate() {
        let bit = 1u8 << seed_idx;
        let anchor_bonus = match seed.kind {
            SeedKind::PrimaryAnchor => 0.08,
            SeedKind::RecentSession => 0.03,
            SeedKind::AffinityFavorite => 0.0,
        };
        let weight = seed.weight.max(0.1);
        for (rank_idx, t) in tracks.iter().enumerate() {
            if t.id == 0 || req.existing_queue_ids.contains(&t.id) || seed_ids.contains(&t.id) {
                continue;
            }
            let pos_score = weight / (1.0 + (rank_idx as f32) * 0.08) + anchor_bonus;
            let entry = merged.entry(t.id).or_insert_with(|| {
                order_ids.push(t.id);
                CandidateAcc {
                    track: t.clone(),
                    artist_key: effective_artist_key(t),
                    seed_rank_sum: 0.0,
                    seed_mask: 0,
                    seed_hits: 0,
                }
            });
            if entry.track.is_go_plus && !t.is_go_plus {
                entry.track = t.clone();
            }
            entry.seed_rank_sum += pos_score;
            if (entry.seed_mask & bit) == 0 {
                entry.seed_mask |= bit;
                entry.seed_hits += 1;
            }
        }
    }

    if merged.is_empty() {
        return Vec::new();
    }

    // 2. Soft exclusions (recent plays, fast-skip cooldown, Go+ previews) with tiny-pool safety fallback.
    let all_accs: Vec<CandidateAcc> = order_ids
        .into_iter()
        .filter_map(|id| merged.remove(&id))
        .collect();

    let is_skip_cd = |c: &CandidateAcc| req.taste.is_on_skip_cooldown(c.track.id, req.now_unix);
    let is_recent = |c: &CandidateAcc| {
        req.recent_played_ids.contains(&c.track.id)
            || req
                .taste
                .was_played_recently(c.track.id, req.now_unix, RECENT_PLAY_WINDOW_SECS)
    };

    let strict_clean: Vec<CandidateAcc> = all_accs
        .iter()
        .filter(|c| !is_skip_cd(c) && !is_recent(c))
        .cloned()
        .collect();

    let working: Vec<CandidateAcc> = if strict_clean.len() >= 4 {
        strict_clean
    } else {
        let no_skip: Vec<CandidateAcc> = all_accs
            .iter()
            .filter(|c| !is_skip_cd(c))
            .cloned()
            .collect();
        if !no_skip.is_empty() {
            no_skip
        } else {
            all_accs
        }
    };

    // Drop Go+ 30s preview stubs whenever enough full playable candidates exist; otherwise keep
    // them heavily penalized so full playable tracks always play first.
    let playable_count = working.iter().filter(|c| !c.track.is_go_plus).count();
    let filtered: Vec<CandidateAcc> = if playable_count >= target.min(4) && playable_count > 0 {
        working.into_iter().filter(|c| !c.track.is_go_plus).collect()
    } else {
        working
    };

    // 3. Score candidates across the 3 Spotify-style pillars.
    let mut scored: Vec<ScoredCandidate> = filtered
        .into_iter()
        .map(|acc| {
            let co_occurrence_bonus = if acc.seed_hits >= 2 {
                2.6 * ((acc.seed_hits - 1) as f32)
            } else {
                0.0
            };

            let artist_aff = acc
                .artist_key
                .map(|ak| req.taste.artist_affinity(ak, req.now_unix))
                .unwrap_or(0.0);
            let artist_delta = if artist_aff >= 0.0 {
                (artist_aff * 0.65).min(3.5)
            } else {
                (artist_aff * 1.40).max(-8.0)
            };

            let trk_aff = req.taste.track_score(acc.track.id, req.now_unix);
            let track_delta = if trk_aff >= 0.0 {
                (trk_aff * 0.45).min(2.0)
            } else {
                (trk_aff * 1.25).max(-6.0)
            } + if acc.track.liked { 0.85 } else { 0.0 };

            let token_delta = req.taste.title_token_bonus(&acc.track.title, req.now_unix);
            let duration_delta = req
                .median_duration_ms
                .map(|med| duration_coherence_delta(acc.track.duration_ms, med))
                .unwrap_or(0.0);
            let preview_penalty = if acc.track.is_go_plus { -10.0 } else { 0.0 };

            let total_score = acc.seed_rank_sum
                + co_occurrence_bonus
                + artist_delta
                + track_delta
                + token_delta
                + duration_delta
                + preview_penalty;

            let play_count = req.taste.artist_play_count_for_track(&acc.track);
            let is_discovery_artist = play_count == 0
                && !acc.track.liked
                && artist_aff >= -0.01
                && !acc.track.is_go_plus;
            let discovery_score =
                co_occurrence_bonus * 1.5 + acc.seed_rank_sum + duration_delta + token_delta * 0.5;

            ScoredCandidate {
                track: acc.track,
                artist_key: acc.artist_key,
                total_score,
                discovery_score,
                is_discovery_artist,
            }
        })
        .collect();

    scored.sort_by(|a, b| {
        b.total_score
            .total_cmp(&a.total_score)
            .then_with(|| a.track.id.cmp(&b.track.id))
    });

    let batch_cap = target.min(scored.len());
    if batch_cap == 0 {
        return Vec::new();
    }

    // 4. 80% Exploitation / 20% Exploration split with per-artist diversity cap.
    let explore_quota = if batch_cap >= 5 {
        ((batch_cap as f32) * 0.20).round().max(1.0) as usize
    } else {
        0
    };
    let exploit_quota = batch_cap.saturating_sub(explore_quota);
    // Cap each artist to <= 2 tracks in a normal batch (never > ceil(batch_cap / 2)).
    let max_per_artist = if batch_cap >= 6 { 2usize } else { 1usize };

    let mut chosen_ids: HashSet<u64> = HashSet::with_capacity(batch_cap);
    let mut artist_counts: HashMap<u64, usize> = HashMap::new();
    let mut exploit_picks: Vec<ScoredCandidate> = Vec::with_capacity(exploit_quota);
    let mut explore_picks: Vec<ScoredCandidate> = Vec::with_capacity(explore_quota);

    // Reserve up to `explore_quota` best discovery candidates first? Wait: if we pick `exploit_quota`
    // top-scored non-discovery (or top-scored overall) first, wait — what if ALL candidates have
    // `play_count == 0` on cold start, OR what if discovery candidates scored lower than familiar
    // artists? Picking `exploit_quota` highest `total_score` first, then picking `explore_quota`
    // highest `discovery_score` where `is_discovery_artist == true` guarantees familiar favorites
    // get 80% AND unheard discovery artists get their dedicated 20% slot even when familiar artists
    // have higher personal-affinity boosts!
    for cand in &scored {
        if exploit_picks.len() >= exploit_quota {
            break;
        }
        if let Some(ak) = cand.artist_key {
            if artist_counts.get(&ak).copied().unwrap_or(0) >= max_per_artist {
                continue;
            }
            *artist_counts.entry(ak).or_insert(0) += 1;
        }
        chosen_ids.insert(cand.track.id);
        exploit_picks.push(cand.clone());
    }

    if explore_quota > 0 {
        let mut discovery_pool: Vec<&ScoredCandidate> = scored
            .iter()
            .filter(|c| !chosen_ids.contains(&c.track.id) && c.is_discovery_artist)
            .collect();
        discovery_pool.sort_by(|a, b| {
            b.discovery_score
                .total_cmp(&a.discovery_score)
                .then_with(|| a.track.id.cmp(&b.track.id))
        });

        for cand in discovery_pool {
            if explore_picks.len() >= explore_quota {
                break;
            }
            if let Some(ak) = cand.artist_key {
                if artist_counts.get(&ak).copied().unwrap_or(0) >= max_per_artist {
                    continue;
                }
                *artist_counts.entry(ak).or_insert(0) += 1;
            }
            chosen_ids.insert(cand.track.id);
            explore_picks.push(cand.clone());
        }
    }

    // Backfill any unfilled slots (e.g. if discovery pool was small or artist cap skipped items).
    for relax_artist_cap in [false, true] {
        if exploit_picks.len() + explore_picks.len() >= batch_cap {
            break;
        }
        for cand in &scored {
            if exploit_picks.len() + explore_picks.len() >= batch_cap {
                break;
            }
            if chosen_ids.contains(&cand.track.id) {
                continue;
            }
            if !relax_artist_cap {
                if let Some(ak) = cand.artist_key {
                    if artist_counts.get(&ak).copied().unwrap_or(0) >= max_per_artist {
                        continue;
                    }
                    *artist_counts.entry(ak).or_insert(0) += 1;
                }
            }
            chosen_ids.insert(cand.track.id);
            exploit_picks.push(cand.clone());
        }
    }

    // 5. Interleave 80/20 and enforce strict artist spacing (no back-to-back same artist!).
    interleave_and_space_artists(exploit_picks, explore_picks, req.last_artist_key)
}

fn interleave_and_space_artists(
    exploit: Vec<ScoredCandidate>,
    explore: Vec<ScoredCandidate>,
    initial_prev_artist: Option<u64>,
) -> Vec<Track> {
    let total = exploit.len() + explore.len();
    if total == 0 {
        return Vec::new();
    }

    let mut rem_counts: HashMap<u64, usize> = HashMap::new();
    for c in exploit.iter().chain(explore.iter()) {
        if let Some(ak) = c.artist_key {
            *rem_counts.entry(ak).or_insert(0) += 1;
        }
    }

    let mut exploit_q: VecDeque<ScoredCandidate> = exploit.into();
    let mut explore_q: VecDeque<ScoredCandidate> = explore.into();
    let mut out: Vec<(Track, Option<u64>)> = Vec::with_capacity(total);
    let mut prev_artist = initial_prev_artist;

    for slot in 0..total {
        let remaining_total = total - slot;
        // Pigeonhole safety invariant: if any non-clashing artist has `count * 2 > remaining_total`,
        // schedule that artist now so it can never be forced adjacent at the tail.
        let urgent_artist = rem_counts
            .iter()
            .filter(|(&ak, &cnt)| Some(ak) != prev_artist && cnt * 2 > remaining_total)
            .max_by_key(|(_, &cnt)| cnt)
            .map(|(&ak, _)| ak);

        let prefer_explore = slot % 5 == 3;
        let picked = if let Some(urgent_ak) = urgent_artist {
            pop_matching_artist(&mut exploit_q, urgent_ak)
                .or_else(|| pop_matching_artist(&mut explore_q, urgent_ak))
        } else if prefer_explore {
            pop_non_clashing(&mut explore_q, prev_artist)
                .or_else(|| pop_non_clashing(&mut exploit_q, prev_artist))
        } else {
            pop_non_clashing(&mut exploit_q, prev_artist)
                .or_else(|| pop_non_clashing(&mut explore_q, prev_artist))
        }
        .or_else(|| {
            if prefer_explore {
                explore_q.pop_front().or_else(|| exploit_q.pop_front())
            } else {
                exploit_q.pop_front().or_else(|| explore_q.pop_front())
            }
        });

        let Some(chosen) = picked else {
            break;
        };
        if let Some(ak) = chosen.artist_key {
            if let Some(c) = rem_counts.get_mut(&ak) {
                *c = c.saturating_sub(1);
            }
        }
        prev_artist = chosen.artist_key;
        out.push((chosen.track, chosen.artist_key));
    }

    // Final swap pass in case an extreme single-artist majority caused any clash that can be repaired.
    repair_adjacent_artists(&mut out, initial_prev_artist);
    out.into_iter().map(|(t, _)| t).collect()
}

fn pop_matching_artist(
    q: &mut VecDeque<ScoredCandidate>,
    target_artist: u64,
) -> Option<ScoredCandidate> {
    let idx = q.iter().position(|c| c.artist_key == Some(target_artist))?;
    q.remove(idx)
}

fn pop_non_clashing(
    q: &mut VecDeque<ScoredCandidate>,
    prev_artist: Option<u64>,
) -> Option<ScoredCandidate> {
    let idx = q.iter().position(|c| match (prev_artist, c.artist_key) {
        (Some(p), Some(ak)) => p != ak,
        _ => true,
    })?;
    q.remove(idx)
}

fn artists_clash(a: Option<u64>, b: Option<u64>) -> bool {
    matches!((a, b), (Some(x), Some(y)) if x == y)
}

fn repair_adjacent_artists(out: &mut [(Track, Option<u64>)], initial_prev: Option<u64>) {
    let n = out.len();
    for i in 0..n {
        let left_i = if i == 0 { initial_prev } else { out[i - 1].1 };
        if !artists_clash(left_i, out[i].1) {
            continue;
        }
        let cand_ak = out[i].1;
        for j in 0..n {
            if j == i || j + 1 == i || i + 1 == j {
                continue;
            }
            let target_ak = out[j].1;
            if artists_clash(left_i, target_ak) {
                continue;
            }
            if i + 1 < n && artists_clash(target_ak, out[i + 1].1) {
                continue;
            }
            let left_j = if j == 0 { initial_prev } else { out[j - 1].1 };
            if artists_clash(left_j, cand_ak) {
                continue;
            }
            if j + 1 < n && artists_clash(cand_ak, out[j + 1].1) {
                continue;
            }
            out.swap(i, j);
            break;
        }
    }
}

/// Re-applies queue deduplication while preserving non-clashing artist spacing.
pub fn filter_fresh_preserving_spacing(
    ranked: Vec<Track>,
    existing_ids: &HashSet<u64>,
    prev_artist: Option<u64>,
) -> Vec<Track> {
    let mut seen = HashSet::new();
    let mut pairs: Vec<(Track, Option<u64>)> = ranked
        .into_iter()
        .filter(|t| !existing_ids.contains(&t.id) && seen.insert(t.id))
        .map(|t| {
            let ak = effective_artist_key(&t);
            (t, ak)
        })
        .collect();
    repair_adjacent_artists(&mut pairs, prev_artist);
    pairs.into_iter().map(|(t, _)| t).collect()
}

impl SoundCloudClient {
    /// Concurrent multi-seed `/tracks/{seed_id}/related` fan-out + Spotify-style hybrid re-ranker.
    ///
    /// Gracefully succeeds even if a subset of seeds fail, and falls back to single-seed `/related`
    /// when only 1 seed is available.
    pub async fn fetch_smart_radio_tracks(&self, req: &SmartRadioRequest) -> Result<Vec<Track>, String> {
        if req.seeds.is_empty() {
            return Err("No seed tracks available for Smart Radio".to_string());
        }
        let seeds: Vec<RadioSeed> = req.seeds.iter().take(MAX_RADIO_SEEDS).cloned().collect();
        let futs = seeds.iter().map(|s| async move {
            let res = self
                .fetch_related_tracks(s.track_id, PER_SEED_FETCH_LIMIT)
                .await;
            (s.clone(), res)
        });

        let outcomes = join_all(futs).await;
        let mut ok_batches: Vec<(RadioSeed, Vec<Track>)> = Vec::with_capacity(outcomes.len());
        let mut last_err: Option<String> = None;

        for (seed, res) in outcomes {
            match res {
                Ok(tracks) => ok_batches.push((seed, tracks)),
                Err(e) => last_err = Some(e),
            }
        }

        if ok_batches.is_empty() {
            return Err(last_err.unwrap_or_else(|| "Smart Radio fetch failed".to_string()));
        }

        Ok(rank_smart_radio_candidates(&ok_batches, req))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_track(id: u64, artist_id: u64, duration_ms: u64, go_plus: bool, title: &str) -> Track {
        Track {
            id,
            urn: format!("soundcloud:tracks:{id}"),
            title: title.to_string(),
            artist: format!("Artist {artist_id}"),
            artist_id: Some(artist_id),
            artist_urn: Some(format!("soundcloud:users:{artist_id}")),
            artist_avatar_url: None,
            duration_ms,
            artwork_url: None,
            permalink_url: None,
            track_authorization: None,
            is_go_plus: go_plus,
            liked: false,
        }
    }

    #[test]
    fn fast_skip_penalizes_short_listen_vs_partial_full_and_explicit_like() {
        let mut taste = TasteProfile::default();
        let now = 1_700_000_000u64;

        // 1) Fast skip (< 20s on a 3-min track >= 45s) -> negative delta + skip cooldown
        let skipped = mk_track(10, 100, 180_000, false, "Noisy Dubstep Track");
        let out = taste.record_listen(&skipped, 8.5, false, now);
        assert_eq!(out, ListenOutcome::FastSkip);
        assert!(taste.is_on_skip_cooldown(10, now + 60));
        assert!(!taste.is_on_skip_cooldown(10, now + SKIP_COOLDOWN_BASE_SECS + 10));
        assert!(taste.artist_affinity(100, now) < -1.0);
        assert!(taste.track_score(10, now) < -1.5);

        // Short interlude (< 45s) skipped early is NOT penalized
        let interlude = mk_track(11, 101, 30_000, false, "Intro Skit");
        assert_eq!(
            taste.record_listen(&interlude, 5.0, false, now),
            ListenOutcome::NeutralShort
        );
        assert_eq!(taste.artist_affinity(101, now), 0.0);

        // 2) Partial listen (45s of 180s = 25%) -> mild positive (+0.35)
        let partial = mk_track(12, 102, 180_000, false, "Chill Lofi Beat");
        assert_eq!(
            taste.record_listen(&partial, 45.0, false, now),
            ListenOutcome::PartialListen
        );
        assert!((taste.artist_affinity(102, now) - 0.35).abs() < 0.02);

        // 3) Full completion (>= 70% OR ended_naturally) -> strong boost (+1.6)
        let completed = mk_track(13, 103, 200_000, false, "Midnight House Groove");
        assert_eq!(
            taste.record_listen(&completed, 150.0, false, now),
            ListenOutcome::FullCompletion
        );
        assert!((taste.artist_affinity(103, now) - 1.60).abs() < 0.02);
        assert_eq!(taste.track_completions(13), 1);

        // Natural AudioEnded / gapless AutoAdvanced (even if position was reset to 0) -> FullCompletion
        let gapless_done = mk_track(14, 104, 210_000, false, "Deep Ambient");
        assert_eq!(
            taste.record_listen(&gapless_done, 0.0, true, now),
            ListenOutcome::FullCompletion
        );
        assert!((taste.artist_affinity(104, now) - 1.60).abs() < 0.02);

        // 4) Explicit Like (+2.5, clears skip cooldown) and Unlike (-2.0)
        taste.record_like(Some(&skipped), 10, true, now + 10);
        assert!(!taste.is_on_skip_cooldown(10, now + 20));
        let liked_aff = taste.artist_affinity(100, now + 10);
        assert!(liked_aff > 1.0);
        taste.record_like(Some(&skipped), 10, false, now + 20);
        assert!(taste.artist_affinity(100, now + 20) < liked_aff);
    }

    #[test]
    fn time_decay_smoothly_fades_positive_and_negative_signals_toward_neutral() {
        let mut taste = TasteProfile::default();
        let t0 = 1_700_000_000u64;
        let loved = mk_track(1, 50, 180_000, false, "Loved Song");
        let hated = mk_track(2, 60, 180_000, false, "Skipped Song");
        taste.record_listen(&loved, 180.0, true, t0);
        taste.record_listen(&hated, 4.0, false, t0);

        let half_life_later = t0 + (HALF_LIFE_SECS as u64);
        assert!((taste.artist_affinity(50, half_life_later) - 0.80).abs() < 0.05);
        assert!((taste.artist_affinity(60, half_life_later) - (-0.70)).abs() < 0.05);

        let months_later = t0 + (HALF_LIFE_SECS as u64) * 5;
        assert!(taste.artist_affinity(50, months_later).abs() < 0.10);
        assert!(taste.artist_affinity(60, months_later).abs() < 0.10);
    }

    #[test]
    fn multi_seed_selection_picks_up_to_4_diverse_non_skipped_seeds_and_cold_starts() {
        let now = 1_700_000_000u64;
        let mut taste = TasteProfile::default();
        let anchor = mk_track(1, 10, 180_000, false, "Anchor");

        // Cold-start single seed fallback when history and taste are empty
        let single = select_radio_seeds(Some(&anchor), &[], &[], &[], &taste, now);
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].track_id, 1);
        assert!((single[0].weight - 1.0).abs() < 1e-5);

        // Populate history: track 2 was fast-skipped (must NOT be chosen!), tracks 3 & 4 completed
        let hist_skipped = mk_track(2, 20, 180_000, false, "Bad");
        let hist_ok_a = mk_track(3, 30, 190_000, false, "Session Good A");
        let hist_ok_b = mk_track(4, 40, 200_000, false, "Session Good B");
        let fav_same_artist = mk_track(5, 10, 185_000, false, "Anchor Same Artist");
        let fav_diff_artist = mk_track(6, 60, 195_000, false, "Top Favorite Diff Artist");

        taste.record_listen(&hist_skipped, 3.0, false, now);
        taste.record_listen(&hist_ok_a, 190.0, true, now);
        taste.record_listen(&hist_ok_b, 200.0, true, now);
        taste.record_like(Some(&fav_same_artist), 5, true, now);
        taste.record_like(Some(&fav_diff_artist), 6, true, now);
        taste.record_listen(&fav_diff_artist, 195.0, true, now);

        let history = vec![
            anchor.clone(),
            hist_skipped,
            hist_ok_a,
            hist_ok_b,
        ];
        let seeds = select_radio_seeds(Some(&anchor), &history, &[], &[], &taste, now);
        let ids: Vec<u64> = seeds.iter().map(|s| s.track_id).collect();
        assert_eq!(ids.len(), 4);
        assert_eq!(ids[0], 1);
        assert!(!ids.contains(&2), "fast-skipped track must never become a seed");
        assert!(ids.contains(&3) && ids.contains(&4));
        assert!(ids.contains(&6), "affinity seed must come from a different artist than seed #1");
    }

    #[test]
    fn co_occurrence_bonus_and_skip_cooldown_and_duration_coherence_rank_correctly() {
        let now = 1_700_000_000u64;
        let mut taste = TasteProfile::default();

        // Candidate 99 was fast-skipped -> on cooldown
        let cd_track = mk_track(99, 900, 190_000, false, "Skipped Candidate");
        taste.record_listen(&cd_track, 4.0, false, now - 60);

        let s1 = RadioSeed {
            track_id: 1,
            artist_key: Some(10),
            weight: 1.0,
            kind: SeedKind::PrimaryAnchor,
        };
        let s2 = RadioSeed {
            track_id: 2,
            artist_key: Some(20),
            weight: 0.75,
            kind: SeedKind::RecentSession,
        };
        let s3 = RadioSeed {
            track_id: 3,
            artist_key: Some(30),
            weight: 0.60,
            kind: SeedKind::AffinityFavorite,
        };

        // Track 500 appears in ALL 3 seeds (co-occurrence!).
        // Track 501 appears only at rank #0 of seed 1.
        // Track 502 is a 90-minute DJ set (5_400_000 ms) during a 3.2-min session.
        // Track 503 is a Go+ 30s preview stub.
        // Track 504 is already in the queue.
        let co_track = mk_track(500, 50, 195_000, false, "Shared Vibe Gem");
        let single_top = mk_track(501, 51, 195_000, false, "Single Seed First");
        let dj_set_90m = mk_track(502, 52, 5_400_000, false, "90 Min Festival Mix");
        let go_plus_stub = mk_track(503, 53, 195_000, true, "Locked Go+ Stub");
        let already_queued = mk_track(504, 54, 195_000, false, "Queued Song");

        let batches = vec![
            (
                s1.clone(),
                vec![
                    already_queued,
                    cd_track,
                    go_plus_stub,
                    single_top,
                    dj_set_90m.clone(),
                    co_track.clone(),
                ],
            ),
            (s2.clone(), vec![dj_set_90m, co_track.clone()]),
            (s3.clone(), vec![co_track]),
        ];

        let req = SmartRadioRequest {
            seeds: vec![s1, s2, s3],
            taste,
            existing_queue_ids: [504u64].into_iter().collect(),
            recent_played_ids: HashSet::new(),
            median_duration_ms: Some(192_000), // ~3m12s session
            last_artist_key: Some(10),
            batch_size: 10,
            now_unix: now,
        };

        let ranked = rank_smart_radio_candidates(&batches, &req);
        let ids: Vec<u64> = ranked.iter().map(|t| t.id).collect();
        assert!(!ids.contains(&504), "queued track must be excluded");
        assert!(!ids.contains(&99), "fast-skipped cooldown track must be excluded");
        assert_eq!(ids[0], 500, "3-seed co-occurring track must rank #1");
        // 3.2-min track 501 must rank ahead of the 90-minute DJ set 502!
        let pos_501 = ids.iter().position(|&id| id == 501).unwrap();
        let pos_502 = ids.iter().position(|&id| id == 502).unwrap();
        assert!(pos_501 < pos_502, "90m DJ set must rank behind session-coherent 3m track");
    }

    #[test]
    fn artist_spacing_eliminates_back_to_back_same_artist_and_honors_80_20_discovery() {
        let now = 1_700_000_000u64;
        let mut taste = TasteProfile::default();

        // Familiar loved artists: 10..18 (play_count > 0, positive affinity)
        for aid in 10..=18u64 {
            let t = mk_track(aid * 100, aid, 190_000, false, "Loved Familiar");
            taste.record_listen(&t, 190.0, true, now - 10_000);
            taste.record_like(Some(&t), aid * 100, true, now - 10_000);
        }

        let s1 = RadioSeed {
            track_id: 1,
            artist_key: Some(10), // Seed #1 is by artist 10!
            weight: 1.0,
            kind: SeedKind::PrimaryAnchor,
        };
        let s2 = RadioSeed {
            track_id: 2,
            artist_key: Some(11),
            weight: 0.75,
            kind: SeedKind::RecentSession,
        };

        let mut b1 = Vec::new();
        let mut b2 = Vec::new();
        // Add multiple tracks per familiar artist (including artist 10!)
        for aid in 10..=18u64 {
            b1.push(mk_track(1000 + aid * 2, aid, 190_000, false, "Familiar A"));
            b1.push(mk_track(1001 + aid * 2, aid, 195_000, false, "Familiar B"));
        }
        // Add unheard discovery artists 200..=205 (`play_count == 0`) co-occurring in both seeds!
        for did in 200..=205u64 {
            let disc = mk_track(5000 + did, did, 192_000, false, "Fresh Discovery");
            b1.push(disc.clone());
            b2.push(disc);
        }

        let req = SmartRadioRequest {
            seeds: vec![s1.clone(), s2.clone()],
            taste: taste.clone(),
            existing_queue_ids: HashSet::new(),
            recent_played_ids: HashSet::new(),
            median_duration_ms: Some(192_000),
            last_artist_key: Some(10),
            batch_size: 18,
            now_unix: now,
        };

        let batch = rank_smart_radio_candidates(&[(s1, b1), (s2, b2)], &req);
        assert_eq!(batch.len(), 18);

        // 1) First track must NOT be by artist 10 (the seed artist that just finished)
        assert_ne!(batch[0].artist_id, Some(10));

        // 2) No two back-to-back tracks share the same artist!
        for pair in batch.windows(2) {
            assert_ne!(
                pair[0].artist_id, pair[1].artist_id,
                "adjacent tracks must never share the same artist"
            );
        }

        // 3) Verify ~80% familiar / ~20% unheard discovery mix (3..=5 discovery tracks out of 18)
        let discovery_cnt = batch
            .iter()
            .filter(|t| taste.artist_play_count_for_track(t) == 0)
            .count();
        assert!(
            (3..=6).contains(&discovery_cnt),
            "expected ~20% discovery artists in 18-track batch, got {discovery_cnt}"
        );
    }

    #[test]
    fn taste_profile_json_roundtrip_enforces_caps_and_40kb_budget() {
        let now = 1_700_000_000u64;
        let mut taste = TasteProfile::default();

        // Insert 420 artists and 680 tracks (above 300 / 500 caps)
        for i in 1..=680u64 {
            let aid = (i % 420) + 1;
            let t = mk_track(
                900_000_000 + i,
                100_000_000 + aid,
                185_000,
                false,
                "Atmospheric Synthwave Night",
            );
            taste.record_listen(&t, 185.0, true, now + i);
        }
        // Star favorite track must survive pruning
        let fav = mk_track(777_777, 888_888, 200_000, false, "All Time Favorite");
        taste.record_like(Some(&fav), 777_777, true, now + 1_000);
        taste.record_listen(&fav, 200.0, true, now + 1_000);

        let dir = std::env::temp_dir().join(format!("motly_taste_{}", std::process::id()));
        let path = dir.join("taste.json");
        taste.save_atomic(&path, now + 1_000).expect("save_atomic");

        let raw = std::fs::read(&path).expect("read taste.json");
        assert!(
            raw.len() < 40 * 1024,
            "taste.json must stay strictly < 40 KB, got {} bytes",
            raw.len()
        );

        let loaded = TasteProfile::load(&path);
        assert!(loaded.artist_len() <= MAX_ARTIST_STATS);
        assert!(loaded.track_len() <= MAX_TRACK_STATS);
        assert!(loaded.artist_affinity(888_888, now + 1_000) > 3.0);
        assert!(loaded.track_score(777_777, now + 1_000) > 3.0);

        // Corrupt JSON gracefully recovers to empty default
        assert_eq!(TasteProfile::from_json_bytes(b"{corrupt").artist_len(), 0);
        assert_eq!(TasteProfile::from_json_bytes(b"{}").track_len(), 0);

        // Background coalesced persistence roundtrips cleanly after flush
        let bg_path = dir.join("taste_bg.json");
        taste.save_background(&bg_path, now + 1_000);
        crate::library::flush_pending_writes();
        let bg_loaded = TasteProfile::load(&bg_path);
        assert!(bg_loaded.artist_affinity(888_888, now + 1_000) > 3.0);
        assert!(bg_loaded.track_score(777_777, now + 1_000) > 3.0);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
