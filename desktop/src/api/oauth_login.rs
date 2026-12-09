//! One-click browser SoundCloud OAuth ("Allow") flow and local Firefox-family cookie import.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::Sender as CbSender;
use reqwest::{Client, Method};
use serde::Deserialize;

use crate::api::auth::map_scnative_me;
use crate::api::{FALLBACK_OAUTH_API_HOSTS, MOTLY_AUTH_API_HOST};
use crate::models::{AppEvent, User};

const OAUTH_POLL_INTERVAL_MS: u64 = 800;
const OAUTH_TIMEOUT_SECS: u64 = 180;
const PRIMARY_WITH_FALLBACK_HOSTS: &[&str] = &[
    MOTLY_AUTH_API_HOST,
    "https://api.scdinternal.site",
    "https://api.scnative.space",
];

/// Controls whether browser OAuth starts with `motlysuana.org` (+ auto-fallback)
/// or skips straight to legacy backup OAuth servers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OAuthLoginMode {
    PrimaryWithFallback,
    FallbackOnly,
}

pub fn login_candidate_hosts(mode: OAuthLoginMode) -> &'static [&'static str] {
    match mode {
        OAuthLoginMode::PrimaryWithFallback => PRIMARY_WITH_FALLBACK_HOSTS,
        OAuthLoginMode::FallbackOnly => FALLBACK_OAUTH_API_HOSTS,
    }
}

/// Validates that a remote OAuth login endpoint returned an authentic HTTPS SoundCloud
/// authorize URL before passing it to `webbrowser::open` (`ShellExecuteW`) or the UI.
pub fn validate_oauth_authorize_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err("Invalid OAuth authorize URL".to_string());
    }
    let parsed =
        url::Url::parse(trimmed).map_err(|e| format!("Invalid OAuth authorize URL: {e}"))?;
    if parsed.scheme() != "https" {
        return Err("OAuth authorize URL must use HTTPS".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("OAuth authorize URL must not include credentials".to_string());
    }
    if parsed.port().is_some() {
        return Err("OAuth authorize URL must not specify a custom port".to_string());
    }
    let allowed_host = parsed.host_str().is_some_and(|h| {
        matches!(
            h.to_ascii_lowercase().as_str(),
            "soundcloud.com" | "secure.soundcloud.com" | "www.soundcloud.com"
        )
    });
    if !allowed_host {
        return Err("Disallowed OAuth authorize URL host".to_string());
    }
    Ok(parsed.to_string())
}

#[derive(Debug, Deserialize)]
struct StartLoginResponse {
    url: String,
    #[serde(alias = "loginRequestId", alias = "login_request_id")]
    login_request_id: String,
}

#[derive(Debug, Deserialize)]
struct LoginStatusResponse {
    status: String,
    #[serde(alias = "session_id", alias = "sessionId")]
    session_id: Option<String>,
    error: Option<String>,
}

/// Runs the one-click SoundCloud browser OAuth flow:
/// fetches an authorize URL (trying `motlysuana.org` first unless `FallbackOnly`),
/// opens the user's browser so they can click "Allow", and polls for completion before `/me`.
pub async fn run_browser_oauth_flow(
    http: Client,
    mode: OAuthLoginMode,
    cancel: Arc<AtomicBool>,
    flow_gen: u64,
    event_tx: CbSender<AppEvent>,
    wake: Arc<dyn Fn() + Send + Sync>,
) {
    let mut started: Option<(&'static str, StartLoginResponse)> = None;
    let mut last_err = "Could not reach OAuth login endpoint".to_string();

    for &host in login_candidate_hosts(mode) {
        if cancel.load(Ordering::Acquire) {
            return;
        }
        let endpoint = format!("{host}/auth/login");
        match http.get(&endpoint).timeout(Duration::from_secs(8)).send().await {
            Ok(resp) if resp.status().is_success() => match resp.json::<StartLoginResponse>().await {
                Ok(mut parsed) => match validate_oauth_authorize_url(&parsed.url) {
                    Ok(valid_url) => {
                        parsed.url = valid_url;
                        started = Some((host, parsed));
                        break;
                    }
                    Err(e) => {
                        last_err = format!("Login endpoint returned disallowed URL: {e}");
                    }
                },
                Err(e) => {
                    last_err = format!("Login endpoint JSON decode error: {e}");
                }
            },
            Ok(resp) => {
                last_err = format!("Login endpoint returned HTTP {}", resp.status());
            }
            Err(e) => {
                last_err = format!("Login request failed: {e}");
            }
        }
    }

    let Some((active_host, login)) = started else {
        let _ = event_tx.send(AppEvent::AuthFailed(last_err));
        wake();
        return;
    };

    #[cfg(not(target_os = "android"))]
    {
        let _ = webbrowser::open(&login.url);
    }
    let _ = event_tx.send(AppEvent::OAuthLoginUrlReady {
        auth_url: login.url,
        api_host: active_host.to_string(),
        flow_gen,
    });
    wake();

    let status_url = format!(
        "{active_host}/auth/login/status?id={}",
        crate::api::url_encode(&login.login_request_id)
    );
    let deadline = Instant::now() + Duration::from_secs(OAUTH_TIMEOUT_SECS);

    loop {
        if cancel.load(Ordering::Acquire) {
            return;
        }
        if Instant::now() >= deadline {
            let _ = event_tx.send(AppEvent::AuthFailed(
                "Browser sign-in timed out after 3 minutes".to_string(),
            ));
            wake();
            return;
        }

        tokio::time::sleep(Duration::from_millis(OAUTH_POLL_INTERVAL_MS)).await;
        if cancel.load(Ordering::Acquire) {
            return;
        }

        let Ok(resp) = http.get(&status_url).timeout(Duration::from_secs(8)).send().await else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(st) = resp.json::<LoginStatusResponse>().await else {
            continue;
        };

        match st.status.as_str() {
            "completed" => {
                let Some(session_id) = st.session_id.filter(|s| !s.is_empty()) else {
                    let _ = event_tx.send(AppEvent::AuthFailed(
                        "OAuth completed without a session ID".to_string(),
                    ));
                    wake();
                    return;
                };
                match fetch_scnative_me(&http, active_host, &session_id).await {
                    Ok(user) => {
                        let _ = event_tx.send(AppEvent::OAuthSessionCompleted {
                            session_id,
                            api_host: active_host.to_string(),
                            user,
                            flow_gen,
                        });
                        wake();
                        return;
                    }
                    Err(e) => {
                        let _ = event_tx.send(AppEvent::AuthFailed(format!(
                            "Failed to load profile after sign-in: {e}"
                        )));
                        wake();
                        return;
                    }
                }
            }
            "failed" | "expired" => {
                let msg = st
                    .error
                    .unwrap_or_else(|| format!("Browser sign-in {}", st.status));
                let _ = event_tx.send(AppEvent::AuthFailed(msg));
                wake();
                return;
            }
            _ => {}
        }
    }
}

pub(crate) async fn fetch_scnative_me(
    _http: &Client,
    host: &str,
    session_id: &str,
) -> Result<User, String> {
    let no_redir = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(6))
        .read_timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| format!("Failed to build OAuth client: {e}"))?;
    let url = format!("{host}/me");
    let resp = no_redir
        .request(Method::GET, &url)
        .header("x-session-id", session_id)
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| format!("Network error: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }
    let val: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("JSON decode error: {e}"))?;
    map_scnative_me(&val)
}

const TOKEN_SCAN_WINDOW: usize = 220;
const COOKIE_CHUNK_BYTES: usize = 64 * 1024;
static COOKIE_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn scan_cookie_file(candidate_path: &Path) -> std::io::Result<Option<String>> {
    let seq = COOKIE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = std::env::temp_dir().join(format!(
        "motly_sc_cookies_{}_{seq}.tmp",
        std::process::id()
    ));
    let _guard = TempFileGuard(tmp.clone());
    let read_path = if fs::copy(candidate_path, &tmp).is_ok() {
        tmp.as_path()
    } else {
        candidate_path
    };
    let file = fs::File::open(read_path)?;
    scan_reader_for_oauth_token(file)
}

/// Scans local Firefox / LibreWolf / Zen / Floorp / Waterfox profile directories
/// (via a unique read-only temp copy streamed in 64 KiB chunks) for an active SoundCloud
/// `oauth_token` (`2-...`) cookie without locking the running browser or stalling the UI thread.
///
/// Returns `Err(String::new())` when no SoundCloud cookie is present (so the UI shows its
/// localized hint), or a non-empty `Err` when all candidate files failed with OS I/O errors.
pub fn import_firefox_oauth_token() -> Result<String, String> {
    let mut roots = Vec::<PathBuf>::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let base = PathBuf::from(appdata);
        roots.push(base.join("Mozilla").join("Firefox").join("Profiles"));
        roots.push(base.join("zen").join("Profiles"));
        roots.push(base.join("librewolf").join("Profiles"));
        roots.push(base.join("Floorp").join("Profiles"));
        roots.push(base.join("Waterfox").join("Profiles"));
    }
    if let Some(home) = std::env::var_os("HOME") {
        let base = PathBuf::from(home);
        roots.push(base.join(".mozilla").join("firefox"));
        roots.push(base.join(".zen"));
        roots.push(base.join(".librewolf"));
    }

    let mut db_files = Vec::new();
    for root in roots {
        if let Ok(entries) = fs::read_dir(&root) {
            for entry in entries.flatten() {
                let db = entry.path().join("cookies.sqlite");
                if db.is_file() {
                    let modified = db
                        .metadata()
                        .and_then(|m| m.modified())
                        .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                    db_files.push((modified, db));
                }
            }
        }
    }

    // Prefer the most recently modified browser profile first.
    db_files.sort_by_key(|a| std::cmp::Reverse(a.0));

    let mut attempted_any = false;
    let mut readable_any = false;
    let mut last_err: Option<String> = None;

    for (_, db_path) in db_files {
        for candidate_path in [db_path.with_file_name("cookies.sqlite-wal"), db_path] {
            if !candidate_path.is_file() {
                continue;
            }
            attempted_any = true;
            match scan_cookie_file(&candidate_path) {
                Ok(Some(tok)) => return Ok(tok),
                Ok(None) => {
                    readable_any = true;
                }
                Err(e) => {
                    last_err = Some(format!("Cookie file read error: {e}"));
                }
            }
        }
    }

    if attempted_any && !readable_any {
        return Err(last_err.unwrap_or_default());
    }
    Err(String::new())
}

/// Streams binary SQLite / WAL cookie data in 64 KiB chunks with a 219-byte carry window
/// so 10–50 MB `cookies.sqlite` files never allocate multi-megabyte buffers on the heap.
pub fn scan_reader_for_oauth_token<R: Read>(mut reader: R) -> std::io::Result<Option<String>> {
    let mut buf = vec![0u8; COOKIE_CHUNK_BYTES];
    let mut filled = 0usize;
    let mut best: Option<String> = None;

    loop {
        let n = reader.read(&mut buf[filled..])?;
        if n == 0 {
            if let Some(tok) = scan_bytes_for_oauth_token(&buf[..filled]) {
                best = Some(tok);
            }
            break;
        }
        filled += n;
        if filled >= TOKEN_SCAN_WINDOW {
            let safe_starts_end = filled - TOKEN_SCAN_WINDOW + 1;
            if let Some(tok) = scan_bytes_for_oauth_token_up_to(&buf[..filled], safe_starts_end) {
                best = Some(tok);
            }
            buf.copy_within(safe_starts_end..filled, 0);
            filled -= safe_starts_end;
        }
    }

    Ok(best)
}

fn scan_bytes_for_oauth_token_up_to(raw: &[u8], max_needle_start: usize) -> Option<String> {
    let needle = b"oauth_token";
    if raw.len() < needle.len() || max_needle_start == 0 {
        return None;
    }
    let mut search_from = 0usize;
    let mut best: Option<String> = None;

    while search_from < max_needle_start {
        let Some(rel) = raw[search_from..].windows(needle.len()).position(|w| w == needle) else {
            break;
        };
        let pos = search_from + rel;
        if pos >= max_needle_start {
            break;
        }
        let win_end = (pos + TOKEN_SCAN_WINDOW).min(raw.len());
        let win = &raw[pos..win_end];
        let text = String::from_utf8_lossy(win);
        if let Some(tok) = crate::config::extract_smart_token(&text) {
            if tok.starts_with("2-") {
                best = Some(tok);
            }
        }
        search_from = pos + needle.len();
    }

    best
}

/// Scans binary SQLite cookie records for a valid SoundCloud `oauth_token` string near `oauth_token`.
pub fn scan_bytes_for_oauth_token(raw: &[u8]) -> Option<String> {
    scan_bytes_for_oauth_token_up_to(raw, raw.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_sqlite_like_payload_for_soundcloud_oauth_token() {
        let mut fake_sqlite = b"random header noise ".to_vec();
        fake_sqlite.extend_from_slice(b"oauth_token\x02\x002-298612-102030-ValidToken9999\x00soundcloud.com");
        assert_eq!(
            scan_bytes_for_oauth_token(&fake_sqlite).as_deref(),
            Some("2-298612-102030-ValidToken9999")
        );
    }

    #[test]
    fn streaming_reader_matches_token_straddling_64k_chunk_boundaries() {
        let record = b"oauth_token\x02\x002-555777-888999-BoundaryTokenAbcd1234\x00soundcloud.com";
        for offset in [
            COOKIE_CHUNK_BYTES - 5,
            COOKIE_CHUNK_BYTES - 11,
            COOKIE_CHUNK_BYTES - 25,
            COOKIE_CHUNK_BYTES - 219,
            COOKIE_CHUNK_BYTES - 220,
        ] {
            let mut blob = vec![b'x'; offset];
            blob.extend_from_slice(record);
            blob.resize(blob.len() + 512, b'z');
            let from_reader = scan_reader_for_oauth_token(std::io::Cursor::new(&blob))
                .expect("cursor read");
            assert_eq!(
                from_reader.as_deref(),
                Some("2-555777-888999-BoundaryTokenAbcd1234"),
                "failed at boundary offset {offset}"
            );
            assert_eq!(from_reader, scan_bytes_for_oauth_token(&blob));
        }

        // Also verify temp-copy file scan cleans up its temp file and extracts the latest WAL token.
        let tmp_src = std::env::temp_dir().join(format!("motly_test_src_{}.sqlite", std::process::id()));
        let mut payload = vec![0u8; 1024];
        payload.extend_from_slice(b"oauth_token\x002-111111-222222-OlderToken0000001\x00");
        payload.resize(payload.len() + COOKIE_CHUNK_BYTES, 0u8);
        payload.extend_from_slice(b"oauth_token\x002-111111-222222-NewestWalToken999\x00");
        fs::write(&tmp_src, &payload).expect("write test sqlite");
        let got = scan_cookie_file(&tmp_src).expect("scan_cookie_file");
        let _ = fs::remove_file(&tmp_src);
        assert_eq!(got.as_deref(), Some("2-111111-222222-NewestWalToken999"));
    }

    #[test]
    fn oauth_dtos_parse_both_motly_snake_case_and_legacy_camel_case() {
        let start: StartLoginResponse = serde_json::from_str(
            r#"{"url":"https://secure.soundcloud.com/authorize?state=s1","loginRequestId":"s1"}"#,
        )
        .expect("StartLoginResponse camelCase");
        assert_eq!(start.login_request_id, "s1");

        let start_snake: StartLoginResponse = serde_json::from_str(
            r#"{"url":"https://secure.soundcloud.com/authorize?state=s2","login_request_id":"s2"}"#,
        )
        .expect("StartLoginResponse snake_case");
        assert_eq!(start_snake.login_request_id, "s2");

        let motly_status: LoginStatusResponse = serde_json::from_str(
            r#"{"status":"completed","session_id":"motly_sid_123"}"#,
        )
        .expect("motly-auth-api snake_case session_id");
        assert_eq!(motly_status.status, "completed");
        assert_eq!(motly_status.session_id.as_deref(), Some("motly_sid_123"));

        let legacy_status: LoginStatusResponse = serde_json::from_str(
            r#"{"status":"completed","sessionId":"legacy_sid_456"}"#,
        )
        .expect("legacy camelCase sessionId");
        assert_eq!(legacy_status.session_id.as_deref(), Some("legacy_sid_456"));
    }

    #[test]
    fn login_candidate_hosts_prioritizes_motly_primary_and_supports_manual_fallback() {
        let primary = login_candidate_hosts(OAuthLoginMode::PrimaryWithFallback);
        assert_eq!(primary[0], MOTLY_AUTH_API_HOST);
        assert!(primary.len() >= 3);

        let fallback = login_candidate_hosts(OAuthLoginMode::FallbackOnly);
        assert_eq!(fallback, FALLBACK_OAUTH_API_HOSTS);
        assert!(!fallback.contains(&MOTLY_AUTH_API_HOST));
    }

    #[test]
    fn validate_oauth_authorize_url_allows_soundcloud_https_and_rejects_unsafe_urls() {
        assert_eq!(
            validate_oauth_authorize_url(
                "https://secure.soundcloud.com/authorize?client_id=abc&state=s1"
            )
            .as_deref(),
            Ok("https://secure.soundcloud.com/authorize?client_id=abc&state=s1")
        );
        assert_eq!(
            validate_oauth_authorize_url("  https://SOUNDCLOUD.COM/connect?client_id=abc  ")
                .as_deref(),
            Ok("https://soundcloud.com/connect?client_id=abc")
        );
        assert_eq!(
            validate_oauth_authorize_url("https://www.soundcloud.com/connect?state=xyz")
                .as_deref(),
            Ok("https://www.soundcloud.com/connect?state=xyz")
        );

        for disallowed in [
            "",
            "   ",
            r"\\attacker.example\share\payload.exe",
            "file:///C:/Windows/System32/calc.exe",
            "file://attacker.example/share/payload.exe",
            "ms-msdt:/id PCWDiagnostic",
            "javascript:alert(1)",
            "http://secure.soundcloud.com/authorize?state=s1",
            "https://secure.soundcloud.com@attacker.example/authorize",
            "https://user@secure.soundcloud.com/authorize",
            "https://:pass@secure.soundcloud.com/authorize",
            "https://secure.soundcloud.com:8443/authorize",
            "https://soundcloud.com.attacker.example/authorize",
            "https://evil-soundcloud.com/authorize",
            "https://sub.soundcloud.com/authorize",
            "https://api.scdinternal.site/authorize",
            "https://secure.soundcloud.com/authorize?state=a\r\nb",
        ] {
            assert!(
                validate_oauth_authorize_url(disallowed).is_err(),
                "expected Err for {disallowed:?}"
            );
        }
    }
}
