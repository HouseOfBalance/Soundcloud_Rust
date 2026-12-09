//! Shared cross-platform `AppConfig`, theme enums, OAuth gateway allowlist, token normalization,
//! and writable directory probing compiled into both `motly-scl` (Windows Desktop) and `motly_core`
//! (Android JNI).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::i18n::Language;

pub const DEFAULT_CACHE_LIMIT_MB: u64 = 250;
pub const MIN_CACHE_LIMIT_MB: u64 = 50;
pub const MAX_CACHE_LIMIT_MB: u64 = 10_000;
pub const MAX_CROSSFADE_SECS: f32 = 8.0;
pub const MAX_CUSTOM_PRESETS: usize = 24;
const MAX_PRESET_NAME_CHARS: usize = 32;

const fn default_volume() -> f32 {
    if cfg!(target_os = "android") {
        0.85
    } else {
        0.75
    }
}

fn default_true() -> bool {
    true
}

fn default_one() -> f32 {
    1.0
}

fn default_frameless() -> bool {
    cfg!(target_os = "windows")
}

/// Window / mobile backdrop rendering mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BackdropStyle {
    /// Animated GPU Kawarp blurred album-art shader (matches ytm-rs).
    #[default]
    Kawarp,
    /// Static blurred album-art shader (near-zero idle GPU/CPU cost).
    StaticCover,
    /// Soft multi-point radial ambient color glow.
    AmbientGlow,
    /// Minimal solid deep charcoal background.
    SolidDark,
}

#[allow(dead_code)]
impl BackdropStyle {
    pub const ALL: [Self; 4] = [
        Self::Kawarp,
        Self::StaticCover,
        Self::AmbientGlow,
        Self::SolidDark,
    ];

    pub fn label(self, lang: Language) -> &'static str {
        match (lang, self) {
            (Language::English, Self::Kawarp) => "Animated Cover Blur",
            (Language::English, Self::StaticCover) => "Static Cover Blur",
            (Language::English, Self::AmbientGlow) => "Ambient Color Glow",
            (Language::English, Self::SolidDark) => "Solid Dark",
            (Language::Vietnamese, Self::Kawarp) => "Nền chuyển động ảnh bìa",
            (Language::Vietnamese, Self::StaticCover) => "Nền ảnh bìa mờ tĩnh",
            (Language::Vietnamese, Self::AmbientGlow) => "Ánh sáng màu tỏa nhẹ",
            (Language::Vietnamese, Self::SolidDark) => "Nền tối đơn giản",
        }
    }
}

/// Accent color preference for controls, progress bar, and highlights.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AccentMode {
    /// Automatically extracts a vivid accent hue from the active track's cover art.
    #[default]
    Dynamic,
    SoundCloudOrange,
    Crimson,
    Violet,
    Emerald,
    Sky,
}

#[allow(dead_code)]
impl AccentMode {
    pub const ALL: [Self; 6] = [
        Self::Dynamic,
        Self::SoundCloudOrange,
        Self::Crimson,
        Self::Violet,
        Self::Emerald,
        Self::Sky,
    ];

    pub fn label(self, lang: Language) -> &'static str {
        match (lang, self) {
            (Language::English, Self::Dynamic) => "Dynamic (Cover)",
            (Language::English, Self::SoundCloudOrange) => "SoundCloud Orange",
            (Language::English, Self::Crimson) => "Crimson",
            (Language::English, Self::Violet) => "Violet",
            (Language::English, Self::Emerald) => "Emerald",
            (Language::English, Self::Sky) => "Sky Blue",
            (Language::Vietnamese, Self::Dynamic) => "Tự động (Ảnh bìa)",
            (Language::Vietnamese, Self::SoundCloudOrange) => "Cam SoundCloud",
            (Language::Vietnamese, Self::Crimson) => "Đỏ thẫm",
            (Language::Vietnamese, Self::Violet) => "Tím",
            (Language::Vietnamese, Self::Emerald) => "Xanh ngọc",
            (Language::Vietnamese, Self::Sky) => "Xanh da trời",
        }
    }

    pub fn fixed_rgb(self) -> Option<[u8; 3]> {
        match self {
            Self::Dynamic => None,
            Self::SoundCloudOrange => Some([255, 85, 0]),
            Self::Crimson => Some([239, 68, 92]),
            Self::Violet => Some([168, 85, 247]),
            Self::Emerald => Some([52, 211, 153]),
            Self::Sky => Some([56, 189, 248]),
        }
    }
}

/// Persistent application settings stored in `config.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub oauth_token: Option<String>,
    #[serde(default)]
    pub oauth_session_id: Option<String>,
    #[serde(default)]
    pub oauth_api_host: Option<String>,
    pub client_id: Option<String>,
    pub volume: f32,
    pub prefer_hq: bool,
    pub audio_cache_limit_mb: u64,

    // Audio & Equalizer
    pub output_device: Option<String>,
    #[serde(default = "default_one")]
    pub playback_speed: f32,
    pub eq_enabled: bool,
    pub eq_gains: [f32; 10],
    #[serde(default = "default_true")]
    pub eq_no_clip: bool,

    // Appearance & Language
    #[serde(default)]
    pub language: Language,
    pub backdrop_style: BackdropStyle,
    #[serde(default = "default_one")]
    pub bg_brightness: f32,
    pub accent_mode: AccentMode,
    pub compact_rows: bool,
    #[serde(default = "default_frameless")]
    pub frameless_titlebar: bool,

    // Window & System
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
    pub sidebar_collapsed: bool,

    // Playback, DSP & Smart Radio
    #[serde(default = "default_true")]
    pub autoplay_radio: bool,
    #[serde(default)]
    pub keep_pitch: bool,
    #[serde(default)]
    pub normalize_volume: bool,
    #[serde(default = "default_true")]
    pub gapless: bool,
    #[serde(default)]
    pub crossfade_secs: f32,
    #[serde(default)]
    pub eq_custom_presets: Vec<crate::audio::eq::CustomEqPreset>,
    #[serde(default = "default_true")]
    pub smart_crossfade: bool,
    #[serde(default = "default_true")]
    pub smart_radio: bool,
    #[serde(default)]
    pub low_spec: bool,
    #[serde(default)]
    pub search_source: crate::models::SearchSource,
    #[serde(default = "default_true")]
    pub adblock_enabled: bool,
    #[serde(default)]
    pub hide_preview_tracks: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            oauth_token: None,
            oauth_session_id: None,
            oauth_api_host: None,
            client_id: None,
            volume: default_volume(),
            prefer_hq: true,
            audio_cache_limit_mb: DEFAULT_CACHE_LIMIT_MB,
            output_device: None,
            playback_speed: 1.0,
            eq_enabled: false,
            eq_gains: [0.0; 10],
            eq_no_clip: true,
            language: Language::default(),
            backdrop_style: BackdropStyle::Kawarp,
            bg_brightness: 1.0,
            accent_mode: AccentMode::Dynamic,
            compact_rows: false,
            frameless_titlebar: default_frameless(),
            close_to_tray: true,
            sidebar_collapsed: false,
            autoplay_radio: true,
            keep_pitch: false,
            normalize_volume: false,
            gapless: true,
            crossfade_secs: 0.0,
            eq_custom_presets: Vec::new(),
            smart_crossfade: true,
            smart_radio: true,
            low_spec: false,
            search_source: crate::models::SearchSource::default(),
            adblock_enabled: true,
            hide_preview_tracks: false,
        }
    }
}

pub const ALLOWED_OAUTH_HOSTS: [&str; 3] = [
    "https://motlysuana.org",
    "https://api.scdinternal.site",
    "https://api.scnative.space",
];

/// Validates and canonicalizes a persisted OAuth gateway host against our strict allowlist
/// so `x-session-id` credentials can never be steered to an untrusted third-party host.
pub fn normalize_oauth_api_host(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/').to_ascii_lowercase();
    ALLOWED_OAUTH_HOSTS
        .iter()
        .find(|&&allowed| allowed == trimmed)
        .map(|&allowed| allowed.to_string())
}

#[inline]
pub fn is_dpapi_envelope(raw: &str) -> bool {
    raw.starts_with("dpapi:v1:") || raw.starts_with("dpapi:v2:")
}

/// Normalizes a pasted SoundCloud `oauth_token` by trimming whitespace and
/// stripping an optional `OAuth` or `Bearer` scheme prefix.
pub fn normalize_oauth_token(raw: &str) -> Option<String> {
    let mut cleaned = raw.trim().trim_matches('"').trim_matches('\'').trim();
    if is_dpapi_envelope(cleaned) {
        return None;
    }
    for prefix in ["OAuth", "oauth", "Bearer", "bearer"] {
        if let Some(rest) = cleaned.strip_prefix(prefix) {
            if rest.is_empty() || rest.starts_with(char::is_whitespace) {
                cleaned = rest.trim();
                break;
            }
        }
    }
    let cleaned = cleaned.trim_matches('"').trim_matches('\'').trim();
    if cleaned.is_empty() || is_dpapi_envelope(cleaned) {
        None
    } else {
        Some(cleaned.to_string())
    }
}

/// Smart extractor that pulls a SoundCloud `oauth_token` out of raw tokens,
/// `OAuth ...` / `Bearer ...` headers, `document.cookie`, JSON payloads, or DevTools cURL text.
pub fn extract_smart_token(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let bytes = trimmed.as_bytes();
    for (idx, _) in trimmed.match_indices("2-") {
        if idx > 0 {
            let prev = bytes[idx - 1];
            if prev.is_ascii_alphanumeric() || prev == b'-' || prev == b'_' {
                continue;
            }
        }
        let cand: String = trimmed[idx..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            .collect();
        let parts: Vec<&str> = cand.split('-').collect();
        if parts.len() >= 4
            && parts[0] == "2"
            && parts[1].chars().all(|c| c.is_ascii_digit())
            && parts[2].chars().all(|c| c.is_ascii_digit())
            && parts[3].len() >= 6
        {
            return Some(cand);
        }
    }

    for key in ["oauth_token=", "oauth_token\":", "access_token\":"] {
        if let Some(pos) = trimmed.find(key) {
            let rest = trimmed[pos + key.len()..]
                .trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ':' | '='));
            let val: String = rest
                .chars()
                .take_while(|c| !c.is_whitespace() && !matches!(c, ';' | '"' | '\'' | ',' | '}'))
                .collect();
            if let Some(tok) = normalize_oauth_token(&val) {
                return Some(tok);
            }
        }
    }

    normalize_oauth_token(trimmed)
}

fn sanitize_preset_name(raw: &str) -> Option<String> {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let name: String = collapsed.chars().take(MAX_PRESET_NAME_CHARS).collect();
    let name = name.trim().to_string();
    (!name.is_empty()).then_some(name)
}

impl AppConfig {
    /// Clamps numeric settings, normalizes OAuth host & custom EQ presets, and updates adblock atomics.
    pub fn sanitize_non_secret_fields(&mut self) {
        self.oauth_api_host = self
            .oauth_api_host
            .as_deref()
            .and_then(normalize_oauth_api_host);
        self.volume = if self.volume.is_finite() {
            self.volume.clamp(0.0, 1.0)
        } else {
            default_volume()
        };
        self.playback_speed = if self.playback_speed.is_finite() {
            self.playback_speed.clamp(0.5, 2.0)
        } else {
            1.0
        };
        self.bg_brightness = if self.bg_brightness.is_finite() {
            self.bg_brightness.clamp(0.4, 1.6)
        } else {
            1.0
        };
        self.audio_cache_limit_mb = self
            .audio_cache_limit_mb
            .clamp(MIN_CACHE_LIMIT_MB, MAX_CACHE_LIMIT_MB);
        for g in &mut self.eq_gains {
            *g = if g.is_finite() {
                g.clamp(-12.0, 12.0)
            } else {
                0.0
            };
        }
        self.crossfade_secs = if self.crossfade_secs.is_finite() {
            self.crossfade_secs.clamp(0.0, MAX_CROSSFADE_SECS)
        } else {
            0.0
        };
        let mut clean_presets: Vec<crate::audio::eq::CustomEqPreset> =
            Vec::with_capacity(self.eq_custom_presets.len().min(MAX_CUSTOM_PRESETS));
        for mut preset in std::mem::take(&mut self.eq_custom_presets) {
            let Some(clean_name) = sanitize_preset_name(&preset.name) else {
                continue;
            };
            for g in &mut preset.gains {
                *g = if g.is_finite() {
                    g.clamp(-12.0, 12.0)
                } else {
                    0.0
                };
            }
            preset.name = clean_name;
            if let Some(existing) = clean_presets
                .iter_mut()
                .find(|p| p.name.eq_ignore_ascii_case(&preset.name))
            {
                *existing = preset;
            } else if clean_presets.len() < MAX_CUSTOM_PRESETS {
                clean_presets.push(preset);
            }
        }
        self.eq_custom_presets = clean_presets;
        crate::api::adblock::apply_config(self.adblock_enabled, self.hide_preview_tracks);
    }

    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub fn sanitize(&mut self) {
        self.oauth_token = self
            .oauth_token
            .as_deref()
            .and_then(normalize_oauth_token);
        self.oauth_session_id = self.oauth_session_id.take().and_then(|s| {
            let trimmed = s.trim();
            if trimmed.is_empty()
                || trimmed == "undefined"
                || trimmed == "null"
                || is_dpapi_envelope(trimmed)
            {
                None
            } else {
                Some(trimmed.to_string())
            }
        });
        self.sanitize_non_secret_fields();
    }
}

/// Backs up a non-empty unparseable `config.json` to `config.json.corrupt` before falling back
/// to defaults so accidental corruption never silently destroys user configuration without recovery.
pub fn backup_corrupt_config_if_nonempty(path: &Path, raw: &str) {
    if !raw.trim().is_empty() {
        let backup = path.with_extension("json.corrupt");
        let _ = fs::copy(path, backup);
    }
}

static WRITE_PROBE_SEQ: AtomicU64 = AtomicU64::new(0);

/// Verifies that `dir` can be created and actually written to (catching read-only `Program Files`,
/// write-protected USB sticks, and locked shares where directory metadata bits lie).
pub fn probe_dir_writable(dir: &Path) -> bool {
    if dir.as_os_str().is_empty() {
        return false;
    }
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let seq = WRITE_PROBE_SEQ.fetch_add(1, Ordering::Relaxed);
    let probe = dir.join(format!(
        ".motly_write_probe_{}_{}.tmp",
        std::process::id(),
        seq
    ));
    let ok = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .and_then(|mut f| {
            f.write_all(b"ok")?;
            f.flush()
        })
        .is_ok();
    let _ = fs::remove_file(&probe);
    ok
}

/// Selects a writable audio cache directory: `preferred` if writable, else `proj_cache_root/audio`
/// if writable, else `%TEMP%/MotlySCL/audio`.
pub fn resolve_writable_cache_dir_with(
    preferred: &Path,
    proj_cache_root: Option<&Path>,
    temp_root: &Path,
) -> PathBuf {
    if probe_dir_writable(preferred) {
        return preferred.to_path_buf();
    }
    if let Some(root) = proj_cache_root {
        let cand = root.join("audio");
        if cand != preferred && probe_dir_writable(&cand) {
            return cand;
        }
    }
    let fallback = temp_root.join("MotlySCL").join("audio");
    let _ = fs::create_dir_all(&fallback);
    fallback
}
