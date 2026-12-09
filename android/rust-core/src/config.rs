//! Persistent Android configuration (`config.json`) backed by Android `filesDir` & `cacheDir`,
//! sharing `AppConfig`, theme enums, and token/host validators from `config_shared.rs`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

pub use crate::config_shared::{
    backup_corrupt_config_if_nonempty, extract_smart_token, is_dpapi_envelope,
    normalize_oauth_api_host, normalize_oauth_token, probe_dir_writable,
    resolve_writable_cache_dir_with, AccentMode, AppConfig, BackdropStyle, ALLOWED_OAUTH_HOSTS,
    DEFAULT_CACHE_LIMIT_MB, MAX_CACHE_LIMIT_MB, MAX_CROSSFADE_SECS, MAX_CUSTOM_PRESETS,
    MIN_CACHE_LIMIT_MB,
};

static ANDROID_PATHS: OnceLock<RwLock<(PathBuf, PathBuf)>> = OnceLock::new();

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

impl AppConfig {
    pub fn load_from(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            let mut cfg = Self::default();
            cfg.sanitize();
            return cfg;
        };
        let mut cfg: Self = match serde_json::from_str(&raw) {
            Ok(parsed) => parsed,
            Err(_) => {
                backup_corrupt_config_if_nonempty(path, &raw);
                Self::default()
            }
        };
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
    use crate::i18n::Language;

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
            audio_cache_limit_mb: 50_000,
            ..AppConfig::default()
        };
        cfg.save_to(&cfg_path).expect("save_to");
        let loaded = AppConfig::load_from(&cfg_path);
        assert_eq!(loaded.oauth_session_id.as_deref(), Some("sid_android_1"));
        assert_eq!(loaded.language, Language::Vietnamese);
        assert!((loaded.crossfade_secs - MAX_CROSSFADE_SECS).abs() < 1e-5);
        assert_eq!(loaded.audio_cache_limit_mb, MAX_CACHE_LIMIT_MB);

        let _ = fs::remove_dir_all(&tmp);
    }
}
