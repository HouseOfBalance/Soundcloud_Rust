//! Persistent Android configuration (`config.json`), token normalization, OAuth gateway
//! host allowlisting, and writable storage path resolution backed by Android `filesDir` & `cacheDir`.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock};

use serde::{Deserialize, Serialize};

use crate::i18n::Language;

const DEFAULT_VOLUME: f32 = 0.85;
const DEFAULT_CACHE_LIMIT_MB: u64 = 250;
pub const MAX_CROSSFADE_SECS: f32 = 8.0;
pub const MAX_CUSTOM_PRESETS: usize = 24;

static ANDROID_PATHS: OnceLock<RwLock<(PathBuf, PathBuf)>> = OnceLock::new();
static WRITE_PROBE_SEQ: AtomicU64 = AtomicU64::new(0);

fn android_paths_store() -> &'static RwLock<(PathBuf, PathBuf)> {
    ANDROID_PATHS.get_or_init(|| {
        let tmp = std::env::temp_dir().join("MotlySCL");
        RwLock::new((tmp.join("files"), tmp.join("cache")))
    })
}

/// Registers Android's `context.filesDir` and `context.cacheDir` passed into `nativeInit`.
pub fn register_android_paths(files_dir: PathBuf, cache_dir: PathBuf) {
    let _ = fs::create_dir_all(&files_dir);
    let _ = fs::create_dir_all(&cache_dir);
    let mut guard = android_paths_store()
        .write()
        .unwrap_or_else(|e| e.into_inner());
    *guard = (files_dir, cache_dir);
}

/// Window / mobile backdrop rendering style (compatible with desktop `config.json`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BackdropStyle {
    #[default]
    Kawarp,
    StaticCover,
    AmbientGlow,
    SolidDark,
}

/// Accent color preference (compatible with desktop `config.json`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AccentMode {
    #[default]
    Dynamic,
    SoundCloudOrange,
    Crimson,
    Violet,
    Emerald,
    Sky,
}

fn default_true() -> bool {
    true
}

fn default_one() -> f32 {
    1.0
}

/// Persistent application settings stored in `config.json` inside Android `filesDir`.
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
    pub frameless_titlebar: bool,

    // System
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
            volume: DEFAULT_VOLUME,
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
            frameless_titlebar: false,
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

/// Validates and canonicalizes a persisted OAuth gateway host against our strict allowlist
/// so `x-session-id` credentials can never be steered to an untrusted third-party host.
pub fn normalize_oauth_api_host(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/').to_ascii_lowercase();
    match trimmed.as_str() {
        "https://motlysuana.org" => Some("https://motlysuana.org".to_string()),
        "https://api.scdinternal.site" => Some("https://api.scdinternal.site".to_string()),
        "https://api.scnative.space" => Some("https://api.scnative.space".to_string()),
        _ => None,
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

/// Normalizes a pasted SoundCloud `oauth_token` by trimming whitespace and
/// stripping an optional `OAuth` or `Bearer` scheme prefix.
pub fn normalize_oauth_token(raw: &str) -> Option<String> {
    let mut cleaned = raw.trim().trim_matches('"').trim_matches('\'').trim();
    if cleaned.starts_with("dpapi:v1:") {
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
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned.to_string())
    }
}

/// Verifies that `dir` can be created and written to on the active Android filesystem.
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

/// Selects a writable audio cache directory: `preferred` if writable, else `proj_cache_root/audio`,
/// else `temp_root/MotlySCL/audio`.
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

/// Resolves `(config_json_path, audio_cache_dir)` backed by the Android `filesDir` and `cacheDir`
/// registered during `nativeInit`.
pub fn resolve_app_paths() -> (PathBuf, PathBuf) {
    let (files_dir, cache_dir) = android_paths_store()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let temp_root = std::env::temp_dir();
    let cfg_dir = if probe_dir_writable(&files_dir) {
        files_dir
    } else {
        let fallback_cfg = temp_root.join("MotlySCL").join("files");
        let _ = fs::create_dir_all(&fallback_cfg);
        fallback_cfg
    };
    let preferred_audio = cache_dir.join("audio");
    let resolved_audio =
        resolve_writable_cache_dir_with(&preferred_audio, Some(&cache_dir), &temp_root);
    (cfg_dir.join("config.json"), resolved_audio)
}

fn sanitize_preset_name(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl AppConfig {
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
                || trimmed.starts_with("dpapi:v1:")
            {
                None
            } else {
                Some(trimmed.to_string())
            }
        });
        self.oauth_api_host = self
            .oauth_api_host
            .as_deref()
            .and_then(normalize_oauth_api_host);
        self.volume = if self.volume.is_finite() {
            self.volume.clamp(0.0, 1.0)
        } else {
            DEFAULT_VOLUME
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
        self.audio_cache_limit_mb = self.audio_cache_limit_mb.clamp(50, 4096);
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
            let clean_name = sanitize_preset_name(&preset.name);
            if clean_name.is_empty() {
                continue;
            }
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

    pub fn load_from(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            let cfg = Self::default();
            crate::api::adblock::apply_config(cfg.adblock_enabled, cfg.hide_preview_tracks);
            return cfg;
        };
        let mut cfg: Self = serde_json::from_str(&raw).unwrap_or_default();
        cfg.sanitize();
        cfg
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        let mut persisted = self.clone();
        persisted.sanitize();
        let json = serde_json::to_vec_pretty(&persisted)
            .map_err(|e| format!("Failed to serialize config: {e}"))?;
        crate::library::write_atomic(path, &json)
    }

    pub fn save_to_background(&self, path: PathBuf) {
        if path.as_os_str().is_empty() {
            return;
        }
        let mut persisted = self.clone();
        persisted.sanitize();
        crate::library::enqueue_write_deferred(path, move || {
            serde_json::to_vec_pretty(&persisted).ok()
        });
    }
}

#[cfg(test)]
pub(crate) static ANDROID_PATH_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smart_token_and_host_allowlist_work_on_android_config() {
        assert_eq!(
            extract_smart_token("cookie: oauth_token=2-12345-67890-AbCdEfGhIj;").as_deref(),
            Some("2-12345-67890-AbCdEfGhIj")
        );
        assert_eq!(
            normalize_oauth_api_host("https://motlysuana.org/").as_deref(),
            Some("https://motlysuana.org")
        );
        assert_eq!(normalize_oauth_api_host("https://evil.example.com"), None);
    }

    #[test]
    fn android_paths_and_config_roundtrip_atomically() {
        let _guard = ANDROID_PATH_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("motly_android_cfg_{}", std::process::id()));
        let files = tmp.join("files");
        let cache = tmp.join("cache");
        register_android_paths(files.clone(), cache.clone());

        let (cfg_path, audio_dir) = resolve_app_paths();
        assert_eq!(cfg_path, files.join("config.json"));
        assert_eq!(audio_dir, cache.join("audio"));

        let cfg = AppConfig {
            oauth_session_id: Some("sid_android_1".to_string()),
            oauth_api_host: Some("https://motlysuana.org".to_string()),
            language: Language::Vietnamese,
            crossfade_secs: 99.0,
            ..AppConfig::default()
        };
        cfg.save_to(&cfg_path).expect("save_to");
        let loaded = AppConfig::load_from(&cfg_path);
        assert_eq!(loaded.oauth_session_id.as_deref(), Some("sid_android_1"));
        assert_eq!(loaded.language, Language::Vietnamese);
        assert!((loaded.crossfade_secs - MAX_CROSSFADE_SECS).abs() < 1e-5);

        let _ = fs::remove_dir_all(&tmp);
    }
}
