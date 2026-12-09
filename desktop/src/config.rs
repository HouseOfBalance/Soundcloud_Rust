use std::fs;
use std::path::{Path, PathBuf};

use directories::ProjectDirs;

pub use crate::config_shared::{
    backup_corrupt_config_if_nonempty, extract_smart_token, is_dpapi_envelope,
    normalize_oauth_api_host, normalize_oauth_token, probe_dir_writable,
    resolve_writable_cache_dir_with, AccentMode, AppConfig, BackdropStyle, ALLOWED_OAUTH_HOSTS,
    DEFAULT_CACHE_LIMIT_MB, MAX_CACHE_LIMIT_MB, MAX_CROSSFADE_SECS, MAX_CUSTOM_PRESETS,
    MIN_CACHE_LIMIT_MB,
};

fn clear_readonly_if_needed(path: &Path) {
    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        if perms.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = fs::set_permissions(path, perms);
        }
    }
}

fn resolve_app_paths_with(
    exe_dir: Option<&Path>,
    proj_dirs: Option<(&Path, &Path)>,
    temp_root: &Path,
) -> (PathBuf, PathBuf) {
    let proj_cfg_root = proj_dirs.map(|(cfg, _)| cfg);
    let proj_cache_root = proj_dirs.map(|(_, cache)| cache);

    if let Some(dir) = exe_dir {
        let portable_cfg = dir.join("config.json");
        if portable_cfg.exists() {
            let portable_cache = dir.join("cache").join("audio");
            let cache_dir =
                resolve_writable_cache_dir_with(&portable_cache, proj_cache_root, temp_root);
            let cfg_path = if probe_dir_writable(dir) {
                portable_cfg
            } else {
                let writable_cfg_dir = proj_cfg_root
                    .filter(|p| probe_dir_writable(p))
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| {
                        let t = temp_root.join("MotlySCL");
                        let _ = fs::create_dir_all(&t);
                        t
                    });
                let target_cfg = writable_cfg_dir.join("config.json");
                if !target_cfg.exists() && fs::copy(&portable_cfg, &target_cfg).is_ok() {
                    clear_readonly_if_needed(&target_cfg);
                }
                target_cfg
            };
            return (cfg_path, cache_dir);
        }
    }

    if let Some((cfg_root, cache_root)) = proj_dirs {
        let cfg_path = if probe_dir_writable(cfg_root) {
            cfg_root.join("config.json")
        } else {
            let t = temp_root.join("MotlySCL");
            let _ = fs::create_dir_all(&t);
            t.join("config.json")
        };
        let proj_cache = cache_root.join("audio");
        let cache_dir = resolve_writable_cache_dir_with(&proj_cache, None, temp_root);
        return (cfg_path, cache_dir);
    }

    let fallback_root = temp_root.join("MotlySCL");
    let _ = fs::create_dir_all(fallback_root.join("audio"));
    (PathBuf::from("config.json"), fallback_root.join("audio"))
}

/// Resolves the config file path and audio cache directory.
/// Supports portable mode when `config.json` already exists beside the executable,
/// falling back to `ProjectDirs` or `%TEMP%\MotlySCL\audio` when the candidate directory is read-only.
pub fn resolve_app_paths() -> (PathBuf, PathBuf) {
    let exe_path = std::env::current_exe().ok();
    let exe_dir = exe_path.as_deref().and_then(Path::parent);
    let proj = ProjectDirs::from("com", "MotlySCL", "MotlySCL");
    let proj_refs = proj.as_ref().map(|p| (p.config_dir(), p.cache_dir()));
    let temp_root = std::env::temp_dir();
    resolve_app_paths_with(exe_dir, proj_refs, &temp_root)
}

fn unprotect_optional_secret<F>(
    raw: Option<String>,
    normalize: F,
    needs_migration: &mut bool,
) -> Option<String>
where
    F: FnOnce(&str) -> Option<String>,
{
    let raw = raw?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if crate::platform::secrets::is_protected_secret(trimmed) {
        let is_v1 = crate::platform::secrets::is_legacy_v1_secret(trimmed);
        let Ok(plain) = crate::platform::secrets::unprotect_secret(trimmed) else {
            return None;
        };
        let norm = normalize(&plain)?;
        if is_v1 && cfg!(target_os = "windows") {
            *needs_migration = true;
        }
        Some(norm)
    } else {
        let normalized = normalize(trimmed)?;
        if cfg!(target_os = "windows") {
            *needs_migration = true;
        }
        Some(normalized)
    }
}

fn protect_optional_secret_best_effort(val: &mut Option<String>) {
    if let Some(plain) = val.as_deref() {
        if !plain.is_empty() {
            match crate::platform::secrets::protect_secret(plain) {
                Ok(protected) => *val = Some(protected),
                Err(_) => *val = None,
            }
        }
    }
}

impl AppConfig {
    /// Loads `(AppConfig, explicit_low_spec)` with a single `config.json` disk read.
    pub fn load_with_low_spec_presence(path: &Path) -> (Self, bool) {
        let Ok(raw) = fs::read_to_string(path) else {
            let mut cfg = Self::default();
            cfg.sanitize_non_secret_fields();
            return (cfg, false);
        };
        let explicit_low_spec = serde_json::from_str::<serde_json::Value>(&raw)
            .ok()
            .and_then(|val| val.get("low_spec").and_then(|v| v.as_bool()))
            .is_some();
        let mut cfg: Self = match serde_json::from_str(&raw) {
            Ok(parsed) => parsed,
            Err(_) => {
                backup_corrupt_config_if_nonempty(path, &raw);
                Self::default()
            }
        };
        let mut needs_dpapi_migration = false;
        cfg.oauth_token = unprotect_optional_secret(
            cfg.oauth_token.take(),
            normalize_oauth_token,
            &mut needs_dpapi_migration,
        );
        cfg.oauth_session_id = unprotect_optional_secret(
            cfg.oauth_session_id.take(),
            |s| {
                let s = s.trim();
                if s.is_empty() || s == "undefined" || s == "null" || is_dpapi_envelope(s) {
                    None
                } else {
                    Some(s.to_string())
                }
            },
            &mut needs_dpapi_migration,
        );
        cfg.sanitize_non_secret_fields();
        if needs_dpapi_migration {
            let _ = cfg.save_to(path);
        }
        (cfg, explicit_low_spec)
    }

    pub fn load_from(path: &Path) -> Self {
        Self::load_with_low_spec_presence(path).0
    }

    /// Writes configuration atomically via `library::write_atomic` (handling read-only targets).
    /// Sensitive credentials are protected via Windows DPAPI v2; if DPAPI fails in a locked profile,
    /// non-secret user settings still persist cleanly instead of dropping the save.
    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        let mut persisted = self.clone();
        persisted.sanitize_non_secret_fields();
        protect_optional_secret_best_effort(&mut persisted.oauth_token);
        protect_optional_secret_best_effort(&mut persisted.oauth_session_id);

        let json = serde_json::to_vec_pretty(&persisted)
            .map_err(|e| format!("Failed to serialize config: {e}"))?;
        crate::library::write_atomic(path, &json)
    }

    /// Enqueues an off-thread coalesced `config.json` save on `motly-persist`.
    pub fn save_to_background(&self, path: PathBuf) {
        if path.as_os_str().is_empty() {
            return;
        }
        let mut persisted = self.clone();
        persisted.sanitize_non_secret_fields();
        crate::library::enqueue_write_deferred(path, move || {
            protect_optional_secret_best_effort(&mut persisted.oauth_token);
            protect_optional_secret_best_effort(&mut persisted.oauth_session_id);
            serde_json::to_vec_pretty(&persisted).ok()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Language;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn normalize_oauth_token_handles_prefixes_quotes_and_whitespace() {
        assert_eq!(normalize_oauth_token("   "), None);
        assert_eq!(normalize_oauth_token("OAuth  "), None);
        assert_eq!(normalize_oauth_token("dpapi:v2:abc"), None);
        assert_eq!(
            normalize_oauth_token("  OAuth 2-12345-67890-abcdef  "),
            Some("2-12345-67890-abcdef".to_string())
        );
        assert_eq!(
            normalize_oauth_token("Bearer \"2-999-abc\""),
            Some("2-999-abc".to_string())
        );
        assert_eq!(
            normalize_oauth_token("2-raw-token"),
            Some("2-raw-token".to_string())
        );
    }

    #[test]
    fn extract_smart_token_parses_cookies_curl_and_json() {
        assert_eq!(
            extract_smart_token("sc_session=abc; oauth_token=2-298612-123456-AbCdEfGh; theme=dark")
                .as_deref(),
            Some("2-298612-123456-AbCdEfGh")
        );
        assert_eq!(
            extract_smart_token(
                r#"curl -H "Authorization: OAuth 2-111-222-Xyz12345" https://api-v2.soundcloud.com"#
            )
            .as_deref(),
            Some("2-111-222-Xyz12345")
        );
        assert_eq!(
            extract_smart_token(r#"{"oauth_token": "2-999-888-TokEn999"}"#).as_deref(),
            Some("2-999-888-TokEn999")
        );
    }

    #[test]
    fn config_roundtrip_save_and_load_atomic_clamps_cache_and_backs_up_corrupt() {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("motly_cfg_{}_{}", std::process::id(), seq));
        let path = dir.join("config.json");

        let cfg = AppConfig {
            oauth_token: Some("2-test-token".to_string()),
            client_id: Some("cid123".to_string()),
            volume: 0.42,
            prefer_hq: true,
            audio_cache_limit_mb: 99_999,
            playback_speed: 1.25,
            eq_enabled: true,
            eq_gains: [4.0, 3.0, 1.0, 0.0, -1.0, 0.0, 1.0, 2.0, 3.0, 4.0],
            backdrop_style: BackdropStyle::StaticCover,
            accent_mode: AccentMode::Violet,
            close_to_tray: false,
            ..AppConfig::default()
        };
        cfg.save_to(&path).expect("save_to must succeed");

        let (loaded, explicit_low) = AppConfig::load_with_low_spec_presence(&path);
        assert!(explicit_low);
        assert_eq!(loaded.oauth_token.as_deref(), Some("2-test-token"));
        assert_eq!(loaded.client_id.as_deref(), Some("cid123"));
        assert_eq!(loaded.audio_cache_limit_mb, MAX_CACHE_LIMIT_MB);
        assert!((loaded.volume - 0.42).abs() < 1e-5);
        assert!((loaded.playback_speed - 1.25).abs() < 1e-5);
        assert!(loaded.eq_enabled);
        assert_eq!(loaded.eq_gains[0], 4.0);
        assert_eq!(loaded.backdrop_style, BackdropStyle::StaticCover);
        assert_eq!(loaded.accent_mode, AccentMode::Violet);
        assert!(!loaded.close_to_tray);

        // Corrupt non-empty JSON creates `.json.corrupt` backup before falling back to defaults.
        fs::write(&path, b"{broken json").unwrap();
        let fallback = AppConfig::load_from(&path);
        assert_eq!(fallback.audio_cache_limit_mb, DEFAULT_CACHE_LIMIT_MB);
        assert!(dir.join("config.json.corrupt").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_v1_config_deserializes_with_safe_defaults() {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("motly_cfg_old_{}_{}", std::process::id(), seq));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        fs::write(
            &path,
            r#"{"oauth_token":"2-legacy","volume":0.8,"prefer_hq":true,"audio_cache_limit_mb":10}"#,
        )
        .unwrap();

        let (loaded, explicit_low) = AppConfig::load_with_low_spec_presence(&path);
        assert!(!explicit_low);
        assert_eq!(loaded.oauth_token.as_deref(), Some("2-legacy"));
        assert_eq!(loaded.audio_cache_limit_mb, MIN_CACHE_LIMIT_MB);
        assert_eq!(loaded.playback_speed, 1.0);
        assert!(loaded.close_to_tray);
        assert!(loaded.eq_no_clip);
        assert_eq!(loaded.backdrop_style, BackdropStyle::Kawarp);
        assert_eq!(loaded.language, Language::English);
        assert_eq!(loaded.oauth_api_host, None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalize_oauth_api_host_allows_only_known_gateways() {
        assert_eq!(
            normalize_oauth_api_host("  https://motlysuana.org/  ").as_deref(),
            Some("https://motlysuana.org")
        );
        assert_eq!(
            normalize_oauth_api_host("HTTPS://API.SCDINTERNAL.SITE/").as_deref(),
            Some("https://api.scdinternal.site")
        );
        assert_eq!(
            normalize_oauth_api_host("https://api.scnative.space").as_deref(),
            Some("https://api.scnative.space")
        );
        assert_eq!(normalize_oauth_api_host("http://motlysuana.org"), None);
        assert_eq!(normalize_oauth_api_host("https://evil.example.com"), None);
    }

    #[test]
    fn config_persists_language_and_oauth_api_host_atomically() {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("motly_cfg_i18n_{}_{}", std::process::id(), seq));
        let path = dir.join("config.json");

        let cfg = AppConfig {
            oauth_session_id: Some("sid_motly_1".to_string()),
            oauth_api_host: Some("https://motlysuana.org".to_string()),
            language: Language::Vietnamese,
            ..AppConfig::default()
        };
        cfg.save_to(&path).expect("save_to must succeed");

        let loaded = AppConfig::load_from(&path);
        assert_eq!(loaded.oauth_session_id.as_deref(), Some("sid_motly_1"));
        assert_eq!(
            loaded.oauth_api_host.as_deref(),
            Some("https://motlysuana.org")
        );
        assert_eq!(loaded.language, Language::Vietnamese);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_v16_plaintext_and_corrupted_dpapi_tokens_load_gracefully() {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("motly_cfg_dpapi_{}_{}", std::process::id(), seq));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");

        fs::write(
            &path,
            r#"{"oauth_token":"OAuth 2-v16-plain","oauth_session_id":"sid_v16","enable_drm_fallback":true}"#,
        )
        .unwrap();
        let loaded = AppConfig::load_from(&path);
        assert_eq!(loaded.oauth_token.as_deref(), Some("2-v16-plain"));
        assert_eq!(loaded.oauth_session_id.as_deref(), Some("sid_v16"));

        fs::write(
            &path,
            r#"{"oauth_token":"dpapi:v2:!!!","oauth_session_id":"dpapi:v1:bad"}"#,
        )
        .unwrap();
        let recovered = AppConfig::load_from(&path);
        assert_eq!(recovered.oauth_token, None);
        assert_eq!(recovered.oauth_session_id, None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn audio_dsp_and_custom_presets_roundtrip_and_clamp() {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("motly_cfg_audio_{}_{}", std::process::id(), seq));
        let path = dir.join("config.json");

        let cfg = AppConfig {
            keep_pitch: true,
            normalize_volume: true,
            gapless: false,
            crossfade_secs: 99.0,
            eq_custom_presets: vec![crate::audio::eq::CustomEqPreset {
                name: "  Bass  Room ".to_string(),
                gains: [6.0, 4.0, 2.0, 0.0, -1.0, 0.0, 1.0, 2.0, 3.0, 40.0],
            }],
            ..AppConfig::default()
        };
        cfg.save_to(&path).expect("save_to must succeed");

        let loaded = AppConfig::load_from(&path);
        assert!(loaded.keep_pitch);
        assert!(loaded.normalize_volume);
        assert!(!loaded.gapless);
        assert!((loaded.crossfade_secs - crate::audio::dsp::MAX_CROSSFADE_SECS).abs() < 1e-5);
        assert_eq!(loaded.eq_custom_presets.len(), 1);
        assert_eq!(loaded.eq_custom_presets[0].name, "Bass Room");
        assert_eq!(loaded.eq_custom_presets[0].gains[9], 12.0);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_to_background_coalesces_and_protects_secrets_off_thread() {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("motly_cfg_bg_{}_{}", std::process::id(), seq));
        let path = dir.join("config.json");

        for step in 1..=5 {
            let cfg = AppConfig {
                oauth_token: Some("2-bg-token-secret".to_string()),
                oauth_session_id: Some("sid_bg_secret".to_string()),
                volume: (step as f32) * 0.15,
                ..AppConfig::default()
            };
            cfg.save_to_background(path.clone());
        }
        crate::library::flush_pending_writes();

        let loaded = AppConfig::load_from(&path);
        assert_eq!(loaded.oauth_token.as_deref(), Some("2-bg-token-secret"));
        assert_eq!(loaded.oauth_session_id.as_deref(), Some("sid_bg_secret"));
        assert!((loaded.volume - 0.75).abs() < 1e-5);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_app_paths_and_probe_dir_writable_fallback_on_readonly_dirs() {
        assert!(!probe_dir_writable(Path::new("")));

        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "motly_cfg_ro_paths_{}_{}",
            std::process::id(),
            seq
        ));
        let writable_exe = root.join("portable_rw");
        let blocked_exe = root.join("portable_blocked");
        let proj_cfg = root.join("appdata_cfg");
        let proj_cache = root.join("appdata_cache");
        let temp_fb = root.join("temp_fb");
        fs::create_dir_all(&writable_exe).unwrap();
        fs::create_dir_all(&blocked_exe).unwrap();

        fs::write(writable_exe.join("config.json"), r#"{"volume":0.55}"#).unwrap();
        let (cfg1, cache1) = resolve_app_paths_with(
            Some(&writable_exe),
            Some((&proj_cfg, &proj_cache)),
            &temp_fb,
        );
        assert_eq!(cfg1, writable_exe.join("config.json"));
        assert_eq!(cache1, writable_exe.join("cache").join("audio"));
        assert!(probe_dir_writable(&cache1));

        fs::write(blocked_exe.join("config.json"), r#"{"volume":0.33}"#).unwrap();
        fs::write(blocked_exe.join("cache"), b"readonly_blocker").unwrap();
        assert!(!probe_dir_writable(&blocked_exe.join("cache").join("audio")));

        let (_, cache2) = resolve_app_paths_with(
            Some(&blocked_exe),
            Some((&proj_cfg, &proj_cache)),
            &temp_fb,
        );
        assert_eq!(cache2, proj_cache.join("audio"));
        assert!(probe_dir_writable(&cache2));

        let blocked_proj_cache = root.join("proj_cache_file_blocker");
        fs::write(&blocked_proj_cache, b"readonly_proj_cache").unwrap();
        let (_, cache3) = resolve_app_paths_with(
            Some(&blocked_exe),
            Some((&proj_cfg, &blocked_proj_cache)),
            &temp_fb,
        );
        assert_eq!(cache3, temp_fb.join("MotlySCL").join("audio"));
        assert!(probe_dir_writable(&cache3));

        let _ = fs::remove_dir_all(&root);
    }
}
