pub mod auth;
pub mod catalog;
pub mod hls_crypto;
pub mod oauth_login;
pub mod oauth_stream;
pub mod stream;
pub mod users;
pub mod discover; // [discover]
// [library] Playlist create / rename / delete / add-remove tracks / like.
pub mod playlists_edit;
pub mod lyrics; // [audio]
pub mod smart_radio; // [smart-radio]
pub mod ytmusic; // [ytm-search]
pub mod adblock; // [native-adblock]

use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE, ORIGIN, REFERER, USER_AGENT};
use reqwest::{Client, Method, StatusCode};
use serde::de::DeserializeOwned;
use tokio::sync::{Mutex, RwLock};

use crate::config::{normalize_oauth_api_host, normalize_oauth_token};

pub const SC_BASE_URL: &str = "https://soundcloud.com";
pub const SC_API_V2: &str = "https://api-v2.soundcloud.com";
pub const MOTLY_AUTH_API_HOST: &str = "https://motlysuana.org";
pub const FALLBACK_OAUTH_API_HOSTS: &[&str] = &[
    "https://api.scdinternal.site",
    "https://api.scnative.space",
];
pub const SC_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

const CLIENT_ID_MIN_REFRESH: Duration = Duration::from_secs(30);

/// Resolves the strict OAuth API host list for an active session so credentials from
/// any gateway (`motlysuana.org`, `api.scnative.space`, `api.scdinternal.site`) are
/// strictly pinned to the host that issued them and never sent to another third-party host.
pub fn resolve_session_hosts(pinned_host: Option<&str>) -> &'static [&'static str] {
    match pinned_host.and_then(normalize_oauth_api_host).as_deref() {
        Some(MOTLY_AUTH_API_HOST) => &[MOTLY_AUTH_API_HOST],
        Some("https://api.scnative.space") => &["https://api.scnative.space"],
        Some("https://api.scdinternal.site") => &["https://api.scdinternal.site"],
        None | Some(_) => FALLBACK_OAUTH_API_HOSTS,
    }
}

/// Direct SoundCloud API v2 client supporting both `oauth_token` (direct api-v2 non-DRM HQ)
/// and one-click `oauth_session_id` (OAuth Allow flow via `motlysuana.org` or backup hosts).
#[derive(Clone)]
pub struct SoundCloudClient {
    pub(crate) http: Client,
    pub(crate) media_http: Client,
    pub(crate) no_redirect_http: Client,
    pub(crate) oauth_token: Arc<RwLock<Option<String>>>,
    pub(crate) oauth_session_id: Arc<RwLock<Option<String>>>,
    pub(crate) oauth_api_host: Arc<RwLock<Option<String>>>,
    pub(crate) client_id: Arc<RwLock<Option<String>>>,
    pub(crate) user_id: Arc<RwLock<Option<u64>>>,
    pub(crate) refresh_gate: Arc<Mutex<Option<Instant>>>,
}

impl SoundCloudClient {
    pub fn new(oauth_token: Option<String>, client_id: Option<String>) -> Result<Self, String> {
        let mut default_headers = HeaderMap::new();
        default_headers.insert(USER_AGENT, HeaderValue::from_static(SC_USER_AGENT));
        default_headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/json, text/javascript, */*; q=0.01"),
        );
        default_headers.insert(ORIGIN, HeaderValue::from_static(SC_BASE_URL));
        default_headers.insert(REFERER, HeaderValue::from_static("https://soundcloud.com/"));

        let http = Client::builder()
            .default_headers(default_headers)
            .redirect(reqwest::redirect::Policy::limited(10))
            .tcp_nodelay(true)
            .pool_max_idle_per_host(4)
            .connect_timeout(Duration::from_secs(6))
            .read_timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| format!("Failed to build HTTP client: {e}"))?;

        let mut media_headers = HeaderMap::new();
        media_headers.insert(USER_AGENT, HeaderValue::from_static(SC_USER_AGENT));
        media_headers.insert(ACCEPT, HeaderValue::from_static("*/*"));

        let media_http = Client::builder()
            .default_headers(media_headers.clone())
            .redirect(reqwest::redirect::Policy::limited(10))
            .tcp_nodelay(true)
            .pool_max_idle_per_host(8)
            .connect_timeout(Duration::from_secs(6))
            .read_timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| format!("Failed to build media HTTP client: {e}"))?;

        crate::api::lyrics::register_shared_http_client(media_http.clone());

        let no_redirect_http = Client::builder()
            .default_headers(media_headers)
            .redirect(reqwest::redirect::Policy::none())
            .tcp_nodelay(true)
            .connect_timeout(Duration::from_secs(6))
            .read_timeout(Duration::from_secs(12))
            .build()
            .map_err(|e| format!("Failed to build no-redirect HTTP client: {e}"))?;

        let clean_token = oauth_token.as_deref().and_then(normalize_oauth_token);
        let clean_cid = client_id
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty());

        Ok(Self {
            http,
            media_http,
            no_redirect_http,
            oauth_token: Arc::new(RwLock::new(clean_token)),
            oauth_session_id: Arc::new(RwLock::new(None)),
            oauth_api_host: Arc::new(RwLock::new(None)),
            client_id: Arc::new(RwLock::new(clean_cid)),
            user_id: Arc::new(RwLock::new(None)),
            refresh_gate: Arc::new(Mutex::new(None)),
        })
    }

    pub fn http_client(&self) -> Client {
        self.http.clone()
    }

    pub async fn set_oauth_token(&self, token: Option<String>) {
        let clean = token.as_deref().and_then(normalize_oauth_token);
        *self.oauth_token.write().await = clean;
        crate::api::ytmusic::unified_track_cache_clear();
        if self.oauth_token.read().await.is_none() && self.oauth_session_id.read().await.is_none() {
            *self.user_id.write().await = None;
        }
    }

    pub async fn set_oauth_session_id(&self, session_id: Option<String>) {
        let clean = session_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s != "undefined" && s != "null");
        *self.oauth_session_id.write().await = clean;
        crate::api::ytmusic::unified_track_cache_clear();
        if self.oauth_token.read().await.is_none() && self.oauth_session_id.read().await.is_none() {
            *self.user_id.write().await = None;
        }
    }

    pub async fn set_oauth_api_host(&self, host: Option<String>) {
        let clean = host.as_deref().and_then(normalize_oauth_api_host);
        *self.oauth_api_host.write().await = clean;
    }

    pub(crate) async fn active_oauth_hosts(&self) -> &'static [&'static str] {
        let guard = self.oauth_api_host.read().await;
        resolve_session_hosts(guard.as_deref())
    }

    /// Best-effort server-side session revocation (`POST /auth/logout` on `motly-auth-api`).
    pub async fn logout_remote_session(
        _http: Client,
        session_id: String,
        pinned_host: Option<String>,
    ) {
        let Ok(no_redir) = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(6))
            .read_timeout(Duration::from_secs(6))
            .build()
        else {
            return;
        };
        for &host in resolve_session_hosts(pinned_host.as_deref()) {
            let url = format!("{host}/auth/logout");
            match no_redir
                .post(&url)
                .header("x-session-id", &session_id)
                .timeout(Duration::from_secs(6))
                .send()
                .await
            {
                Ok(resp)
                    if resp.status().is_success()
                        || resp.status() == StatusCode::UNAUTHORIZED
                        || resp.status() == StatusCode::NOT_FOUND =>
                {
                    break;
                }
                _ => {}
            }
        }
    }

    pub async fn set_user_id(&self, id: Option<u64>) {
        *self.user_id.write().await = id;
    }

    pub async fn current_client_id(&self) -> Option<String> {
        self.client_id.read().await.clone()
    }

    pub async fn current_session_id(&self) -> Option<String> {
        self.oauth_session_id.read().await.clone()
    }

    pub async fn has_direct_token(&self) -> bool {
        self.oauth_token.read().await.is_some()
    }


    pub(crate) async fn oauth_token_value(&self) -> Option<String> {
        self.oauth_token.read().await.clone()
    }

    pub(crate) async fn get_or_fetch_client_id(&self) -> Result<String, String> {
        if let Some(cid) = self.client_id.read().await.clone() {
            return Ok(cid);
        }
        self.coalesced_refresh_client_id(None).await
    }

    pub(crate) async fn coalesced_refresh_client_id(
        &self,
        failed_id: Option<&str>,
    ) -> Result<String, String> {
        let mut gate = self.refresh_gate.lock().await;
        if let Some(last) = *gate {
            if let Some(cached) = self.client_id.read().await.clone() {
                if last.elapsed() < CLIENT_ID_MIN_REFRESH
                    || failed_id.is_some_and(|f| f != cached)
                {
                    return Ok(cached);
                }
            }
        }
        let cid = auth::scrape_client_id(&self.http).await?;
        *self.client_id.write().await = Some(cid.clone());
        *gate = Some(Instant::now());
        Ok(cid)
    }

    /// Sends an authenticated SoundCloud API request and automatically refreshes
    /// `client_id` once if SoundCloud rejects a stale `client_id` with 401/403.
    pub(crate) async fn api_request_json<T: DeserializeOwned>(
        &self,
        method: Method,
        url_without_cid: &str,
    ) -> Result<T, String> {
        let cid = self.get_or_fetch_client_id().await?;
        match self
            .send_json_with_cid::<T>(method.clone(), url_without_cid, &cid)
            .await
        {
            Ok(val) => Ok(val),
            Err((Some(StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN), first_err)) => {
                // Only retry if scraping yields a different client_id; otherwise the OAuth token itself is rejected.
                let new_cid = match self.coalesced_refresh_client_id(Some(&cid)).await {
                    Ok(id) if id != cid => id,
                    _ => return Err(first_err),
                };
                self.send_json_with_cid::<T>(method, url_without_cid, &new_cid)
                    .await
                    .map_err(|(_, e)| e)
            }
            Err((_, err)) => Err(err),
        }
    }

    pub(crate) async fn api_send_empty(
        &self,
        method: Method,
        url_without_cid: &str,
    ) -> Result<(), String> {
        let cid = self.get_or_fetch_client_id().await?;
        match self
            .send_empty_with_cid(method.clone(), url_without_cid, &cid)
            .await
        {
            Ok(()) => Ok(()),
            Err((Some(StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN), first_err)) => {
                let new_cid = match self.coalesced_refresh_client_id(Some(&cid)).await {
                    Ok(id) if id != cid => id,
                    _ => return Err(first_err),
                };
                self.send_empty_with_cid(method, url_without_cid, &new_cid)
                    .await
                    .map_err(|(_, e)| e)
            }
            Err((_, err)) => Err(err),
        }
    }

    async fn send_json_with_cid<T: DeserializeOwned>(
        &self,
        method: Method,
        url: &str,
        cid: &str,
    ) -> Result<T, (Option<StatusCode>, String)> {
        ensure_trusted_sc_api_v2_url(url).map_err(|e| (None, e))?;
        let full_url = append_client_id(url, cid);
        let mut req = self.http.request(method, &full_url);
        if let Some(tok) = self.oauth_token.read().await.as_deref() {
            req = req.header(AUTHORIZATION, format!("OAuth {tok}"));
        }

        let resp = req
            .send()
            .await
            .map_err(|e| (None, format!("Network error: {e}")))?;
        let status = resp.status();
        if !status.is_success() {
            let body_bytes = read_response_bytes_capped(resp, 4096)
                .await
                .unwrap_or_default();
            let body = String::from_utf8_lossy(&body_bytes);
            let detail = if body.trim().is_empty() {
                format!("HTTP {status}")
            } else {
                let snippet: String = body.trim().chars().take(160).collect();
                format!("HTTP {status}: {snippet}")
            };
            return Err((Some(status), detail));
        }
        resp.json::<T>()
            .await
            .map_err(|e| (Some(status), format!("JSON decode error: {e}")))
    }

    async fn send_empty_with_cid(
        &self,
        method: Method,
        url: &str,
        cid: &str,
    ) -> Result<(), (Option<StatusCode>, String)> {
        ensure_trusted_sc_api_v2_url(url).map_err(|e| (None, e))?;
        let full_url = append_client_id(url, cid);
        let mut req = self.http.request(method, &full_url);
        if let Some(tok) = self.oauth_token.read().await.as_deref() {
            req = req.header(AUTHORIZATION, format!("OAuth {tok}"));
        }

        let resp = req
            .send()
            .await
            .map_err(|e| (None, format!("Network error: {e}")))?;
        let status = resp.status();
        if !status.is_success() {
            return Err((Some(status), format!("HTTP {status}")));
        }
        Ok(())
    }

    pub(crate) async fn scnative_request_json<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Result<T, String> {
        let sid = self
            .current_session_id()
            .await
            .ok_or_else(|| "Missing OAuth session".to_string())?;
        let mut last_err = "OAuth API unreachable".to_string();

        for &host in self.active_oauth_hosts().await {
            let url = format!("{host}{path}");
            let mut req = self
                .no_redirect_http
                .request(method.clone(), &url)
                .header("x-session-id", &sid)
                .timeout(Duration::from_secs(12));
            if let Some(ref b) = body {
                req = req
                    .header(CONTENT_TYPE, "application/json")
                    .json(b);
            }
            match req.send().await {
                Ok(resp) if resp.status().is_success() => {
                    return resp
                        .json::<T>()
                        .await
                        .map_err(|e| format!("JSON decode error: {e}"));
                }
                Ok(resp) => {
                    let st = resp.status();
                    last_err = format!("HTTP {st}");
                    if st == StatusCode::UNAUTHORIZED || st == StatusCode::NOT_FOUND {
                        return Err(last_err);
                    }
                }
                Err(e) => {
                    last_err = format!("Network error: {e}");
                }
            }
            if method != Method::GET {
                break;
            }
        }
        Err(last_err)
    }

    pub(crate) async fn scnative_send_empty(
        &self,
        method: Method,
        path: &str,
    ) -> Result<(), String> {
        let sid = self
            .current_session_id()
            .await
            .ok_or_else(|| "Missing OAuth session".to_string())?;
        let mut last_err = "OAuth API unreachable".to_string();

        for &host in self.active_oauth_hosts().await {
            let url = format!("{host}{path}");
            match self
                .no_redirect_http
                .request(method.clone(), &url)
                .header("x-session-id", &sid)
                .timeout(Duration::from_secs(10))
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => return Ok(()),
                Ok(resp) => {
                    let st = resp.status();
                    last_err = format!("HTTP {st}");
                    if st == StatusCode::UNAUTHORIZED {
                        return Err(last_err);
                    }
                }
                Err(e) => last_err = format!("Network error: {e}"),
            }
            if method != Method::GET {
                break;
            }
        }
        Err(last_err)
    }
}

pub(crate) fn append_client_id(url: &str, client_id: &str) -> String {
    if url.contains("client_id=") {
        return url.to_string();
    }
    let sep = if url.contains('?') { '&' } else { '?' };
    format!("{url}{sep}client_id={client_id}")
}

/// Ensures an authenticated SoundCloud `api-v2` request only targets `https://api-v2.soundcloud.com`
/// so a poisoned `next_href` or `transcoding.url` can never exfiltrate `oauth_token`.
pub(crate) fn ensure_trusted_sc_api_v2_url(raw: &str) -> Result<(), String> {
    let parsed = url::Url::parse(raw).map_err(|e| format!("Invalid API URL: {e}"))?;
    #[cfg(test)]
    if parsed.scheme() == "http"
        && matches!(parsed.host_str(), Some("127.0.0.1" | "localhost"))
    {
        return Ok(());
    }
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Untrusted API URL scheme or userinfo".to_string());
    }
    if !parsed
        .host_str()
        .is_some_and(|h| h.eq_ignore_ascii_case("api-v2.soundcloud.com"))
    {
        return Err("Refusing to send SoundCloud credentials to non-api-v2 host".to_string());
    }
    Ok(())
}

/// Ensures an external media/HLS URL uses HTTPS and never targets loopback, RFC1918 LAN,
/// link-local, or unspecified IP addresses (client-side SSRF & cleartext HTTP guard).
pub(crate) fn ensure_safe_external_media_url(raw: &str) -> Result<url::Url, String> {
    let parsed = url::Url::parse(raw).map_err(|e| format!("Invalid media URL: {e}"))?;
    #[cfg(test)]
    if parsed.scheme() == "http"
        && matches!(parsed.host_str(), Some("127.0.0.1" | "localhost"))
    {
        return Ok(parsed);
    }
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Media URL must use HTTPS without userinfo".to_string());
    }
    let Some(host) = parsed.host() else {
        return Err("Media URL missing host".to_string());
    };
    match host {
        url::Host::Domain(d) => {
            let low = d.trim_end_matches('.').to_ascii_lowercase();
            if low.is_empty()
                || low == "localhost"
                || low.ends_with(".localhost")
                || low.ends_with(".local")
                || low.ends_with(".internal")
            {
                return Err("Disallowed local media domain".to_string());
            }
        }
        url::Host::Ipv4(ip) => {
            if ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || ip.is_broadcast()
                || ip.is_unspecified()
                || ip.is_multicast()
                || ip.octets()[0] == 0
                || (ip.octets()[0] == 100 && (ip.octets()[1] & 0b1100_0000) == 64)
            {
                return Err("Disallowed non-public IPv4 media host".to_string());
            }
        }
        url::Host::Ipv6(ip) => {
            let seg0 = ip.segments()[0];
            let is_ula = (seg0 & 0xfe00) == 0xfc00;
            let is_link_local = (seg0 & 0xffc0) == 0xfe80;
            if ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_multicast()
                || is_ula
                || is_link_local
                || ip.to_ipv4_mapped().is_some_and(|v4| {
                    v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4.is_unspecified()
                })
            {
                return Err("Disallowed non-public IPv6 media host".to_string());
            }
        }
    }
    Ok(parsed)
}

/// Pure-Rust RFC 3986 percent-encoder (`A-Z a-z 0-9 - _ . ~` unreserved; spaces -> `%20`).
pub fn url_encode(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len() + input.len() / 4);
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0F) as usize] as char);
        }
    }
    out
}

/// Pure-Rust RFC 3986 percent-decoder validating UTF-8 output.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn url_decode(input: &str) -> Result<String, std::string::FromUtf8Error> {
    #[inline]
    fn hex_val(b: u8) -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    }
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out)
}

/// Hard byte ceiling (`2.5 MB`) for YouTube / YT Music InnerTube JSON responses.
pub const MAX_INNERTUBE_JSON_BYTES: usize = (5 * 1024 * 1024) / 2;
/// Hard byte ceiling (`1 MB`) for Spotify embed HTML responses.
pub const MAX_SPOTIFY_EMBED_HTML_BYTES: usize = 1024 * 1024;
/// Hard byte ceiling (`96 KB`) when streaming `<head>` metadata on Spotify single-track fallback.
pub const MAX_SPOTIFY_HEAD_HTML_BYTES: usize = 96 * 1024;

#[inline]
pub(crate) fn find_ascii_case_insensitive(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|w| w.eq_ignore_ascii_case(needle))
}

/// Streams an HTTP response body into a bounded `Vec<u8>`, aborting immediately if `Content-Length`
/// or streamed chunks exceed `max_bytes`.
pub async fn read_response_bytes_capped(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    if let Some(len) = resp.content_length().filter(|&len| len > max_bytes as u64) {
        return Err(format!(
            "Response body exceeds {max_bytes} bytes ({len} bytes)"
        ));
    }
    let init_cap = resp
        .content_length()
        .map(|l| (l as usize).min(max_bytes))
        .unwrap_or(16 * 1024)
        .min(256 * 1024);
    let mut buf = Vec::with_capacity(init_cap);
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("Body read error: {e}"))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(format!("Response body exceeded {max_bytes}-byte cap"));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

/// Streams at most `max_bytes` of an HTML response and stops immediately once `</head>` is seen.
pub async fn read_html_head_bounded(mut resp: reqwest::Response, max_bytes: usize) -> String {
    let mut buf = Vec::with_capacity(16 * 1024);
    while let Ok(Some(chunk)) = resp.chunk().await {
        let rem = max_bytes.saturating_sub(buf.len());
        if rem == 0 {
            break;
        }
        let take = chunk.len().min(rem);
        let search_from = buf.len().saturating_sub(7);
        buf.extend_from_slice(&chunk[..take]);
        if let Some(end_rel) = find_ascii_case_insensitive(&buf[search_from..], b"</head>") {
            buf.truncate(search_from + end_rel + 7);
            break;
        }
        if buf.len() >= max_bytes {
            break;
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

#[cfg(test)]
#[allow(clippy::items_after_test_module)]
mod tests {
    use super::*;

    #[test]
    fn append_client_id_preserves_existing_query_and_avoids_duplication() {
        assert_eq!(
            append_client_id("https://api-v2.soundcloud.com/me", "abc"),
            "https://api-v2.soundcloud.com/me?client_id=abc"
        );
        assert_eq!(
            append_client_id("https://api-v2.soundcloud.com/search/tracks?q=lofi", "abc"),
            "https://api-v2.soundcloud.com/search/tracks?q=lofi&client_id=abc"
        );
        assert_eq!(
            append_client_id("https://api-v2.soundcloud.com/me?client_id=xyz", "abc"),
            "https://api-v2.soundcloud.com/me?client_id=xyz"
        );
    }

    #[test]
    fn resolve_session_hosts_pins_every_configured_gateway_strictly() {
        assert_eq!(
            resolve_session_hosts(Some("https://motlysuana.org")),
            &["https://motlysuana.org"]
        );
        assert_eq!(
            resolve_session_hosts(Some("https://api.scnative.space")),
            &["https://api.scnative.space"]
        );
        assert_eq!(
            resolve_session_hosts(Some("https://api.scdinternal.site")),
            &["https://api.scdinternal.site"]
        );
        assert_eq!(resolve_session_hosts(None), FALLBACK_OAUTH_API_HOSTS);
        assert_eq!(
            resolve_session_hosts(Some("https://untrusted.example.com")),
            FALLBACK_OAUTH_API_HOSTS
        );
    }

    #[test]
    fn url_encode_and_ssrf_guards_enforce_rfc3986_and_public_https() {
        let vn = "Sơn Tùng M-TP | Lạc Trôi (100%)";
        let enc = url_encode(vn);
        assert_eq!(
            enc,
            "S%C6%A1n%20T%C3%B9ng%20M-TP%20%7C%20L%E1%BA%A1c%20Tr%C3%B4i%20%28100%25%29"
        );
        assert_eq!(url_decode(&enc).unwrap(), vn);

        assert!(ensure_trusted_sc_api_v2_url("https://api-v2.soundcloud.com/tracks/1").is_ok());
        assert!(ensure_trusted_sc_api_v2_url("https://evil-soundcloud.com/tracks/1").is_err());
        assert!(ensure_trusted_sc_api_v2_url("http://api-v2.soundcloud.com/tracks/1").is_err());

        assert!(
            ensure_safe_external_media_url("https://cf-hls-media.sndcdn.com/media/1.m3u8").is_ok()
        );
        assert!(ensure_safe_external_media_url("https://192.168.1.1/a.mp3").is_err());
        assert!(ensure_safe_external_media_url("https://10.0.0.5/a.mp3").is_err());
        assert!(
            ensure_safe_external_media_url("https://169.254.169.254/latest/meta-data").is_err()
        );
        assert!(
            ensure_safe_external_media_url("http://cf-hls-media.sndcdn.com/media/1.m3u8").is_err()
        );
    }
}

pub mod external_import; // [spotify-yt-import]
