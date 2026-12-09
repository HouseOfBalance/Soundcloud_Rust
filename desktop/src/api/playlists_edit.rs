//! Playlist editing for signed-in users: create, rename, delete, add / remove tracks and
//! like / unlike other people's playlists.
//!
//! Direct `oauth_token` sign-in talks to SoundCloud api-v2 with the same client_id refresh
//! logic as `api_request_json`. One-click OAuth session sign-in goes through the session
//! gateway, which mirrors the official SoundCloud API (same dual path as `set_track_liked`).

use std::time::Duration;

use reqwest::header::AUTHORIZATION;
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::api::catalog::{map_playlists_from_dtos, RawPlaylistDto};
use crate::api::{append_client_id, SoundCloudClient, SC_API_V2};
use crate::models::Playlist;

const SIGN_IN_REQUIRED: &str = "Sign in to manage playlists";

#[derive(Debug, Deserialize)]
struct IdOnlyDto {
    id: u64,
}

#[derive(Debug, Deserialize)]
struct PlaylistIdsDto {
    track_count: Option<usize>,
    #[serde(default)]
    tracks: Vec<IdOnlyDto>,
}

fn ensure_editable_sc_playlist_id(playlist_id: u64) -> Result<(), String> {
    if crate::api::ytmusic::is_synthetic_playlist_id(playlist_id) {
        return Err("External catalog playlists cannot be modified on SoundCloud".to_string());
    }
    Ok(())
}

/// Converts a SoundCloud pagination `next_href` URL (`https://api.soundcloud.com/playlists/...`
/// or relative `/playlists/...`) into a safe gateway-relative `/playlists/...` path+query.
pub(crate) fn session_next_rel_path(next_href: &str) -> Option<String> {
    let trimmed = next_href.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("/playlists/") {
        return Some(trimmed.to_string());
    }
    let parsed = url::Url::parse(trimmed).ok()?;
    if parsed.scheme() != "https" {
        return None;
    }
    let host = parsed.host_str()?;
    let allowed_host = host.eq_ignore_ascii_case("api.soundcloud.com")
        || host.eq_ignore_ascii_case("api-v2.soundcloud.com")
        || crate::config::normalize_oauth_api_host(&format!("https://{host}")).is_some();
    if !allowed_host || !parsed.path().starts_with("/playlists/") {
        return None;
    }
    let mut rel = parsed.path().to_string();
    if let Some(q) = parsed.query() {
        rel.push('?');
        rel.push_str(q);
    }
    Some(rel)
}

fn playlist_urn_path(playlist_id: u64) -> String {
    format!("/playlists/soundcloud%3Aplaylists%3A{playlist_id}")
}

fn parse_optional_json(text: &str) -> Value {
    if text.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(text).unwrap_or(Value::Null)
    }
}

fn http_error_detail(status: StatusCode, body: &str) -> String {
    let snippet: String = body.trim().chars().take(160).collect();
    if snippet.is_empty() {
        format!("HTTP {status}")
    } else {
        format!("HTTP {status}: {snippet}")
    }
}

/// Parses a SoundCloud track id from a number, a numeric string or a `soundcloud:tracks:N` urn.
fn id_from_value(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.rsplit(':').next().and_then(|tail| tail.parse().ok()),
        _ => None,
    }
}

/// Extracts ordered track ids from the various playlist / track-list response shapes
/// (`{tracks:[...]}`, `{collection:[...]}`, bare arrays, wrapped `{track:{...}}` items).
pub fn extract_track_ids(v: &Value) -> Vec<u64> {
    let items: &[Value] = match v {
        Value::Array(a) => a.as_slice(),
        Value::Object(o) => o
            .get("tracks")
            .or_else(|| o.get("collection"))
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]),
        _ => &[],
    };
    items
        .iter()
        .filter_map(|item| {
            let obj = item.get("track").unwrap_or(item);
            obj.get("id")
                .and_then(id_from_value)
                .or_else(|| obj.get("urn").and_then(id_from_value))
                .or_else(|| id_from_value(obj))
        })
        .collect()
}

/// Appends `add` to `ids` (skipping ids already present); returns how many were appended.
pub fn merge_track_ids(ids: &mut Vec<u64>, add: &[u64]) -> usize {
    let mut appended = 0;
    for &id in add {
        if !ids.contains(&id) {
            ids.push(id);
            appended += 1;
        }
    }
    appended
}

fn session_tracks_body(ids: &[u64]) -> Value {
    let tracks: Vec<Value> = ids
        .iter()
        .map(|id| json!({ "id": id, "urn": format!("soundcloud:tracks:{id}") }))
        .collect();
    Value::Array(tracks)
}

/// Builds a `Playlist` from a create response, falling back to a minimal local entry.
fn playlist_from_response(v: Value, title: &str, track_count: usize) -> Option<Playlist> {
    let fallback_id = v
        .get("id")
        .and_then(id_from_value)
        .or_else(|| v.get("urn").and_then(id_from_value));
    if let Ok(raw) = serde_json::from_value::<RawPlaylistDto>(v) {
        if let Some(mut pl) = map_playlists_from_dtos(vec![(raw, false)]).pop() {
            pl.track_count = pl.track_count.max(track_count);
            return Some(pl);
        }
    }
    Some(Playlist {
        id: fallback_id?,
        title: title.to_string(),
        creator: String::new(),
        creator_id: None,
        is_album: false,
        artwork_url: None,
        track_count,
        tracks: Vec::new(),
    })
}

impl SoundCloudClient {
    /// `Ok(true)` for direct token mode, `Ok(false)` for OAuth session mode.
    async fn playlist_edit_mode(&self) -> Result<bool, String> {
        if self.has_direct_token().await {
            Ok(true)
        } else if self.current_session_id().await.is_some() {
            Ok(false)
        } else {
            Err(SIGN_IN_REQUIRED.to_string())
        }
    }

    async fn v2_body_with_cid(
        &self,
        method: Method,
        url: &str,
        body: &Value,
        cid: &str,
    ) -> Result<Value, (Option<StatusCode>, String)> {
        crate::api::ensure_trusted_sc_api_v2_url(url).map_err(|e| (None, e))?;
        let full_url = append_client_id(url, cid);
        let mut req = self.http.request(method, &full_url).json(body);
        if let Some(tok) = self.oauth_token.read().await.as_deref() {
            req = req.header(AUTHORIZATION, format!("OAuth {tok}"));
        }
        let resp = req
            .send()
            .await
            .map_err(|e| (None, format!("Network error: {e}")))?;
        let status = resp.status();
        let bytes = crate::api::read_response_bytes_capped(resp, 64 * 1024)
            .await
            .unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes);
        if !status.is_success() {
            return Err((Some(status), http_error_detail(status, &text)));
        }
        Ok(parse_optional_json(&text))
    }

    /// api-v2 request with a JSON body, refreshing a stale `client_id` once on 401/403.
    async fn v2_send_body(&self, method: Method, url: &str, body: &Value) -> Result<Value, String> {
        let cid = self.get_or_fetch_client_id().await?;
        match self.v2_body_with_cid(method.clone(), url, body, &cid).await {
            Ok(v) => Ok(v),
            Err((Some(StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN), first_err)) => {
                let new_cid = match self.coalesced_refresh_client_id(Some(&cid)).await {
                    Ok(id) if id != cid => id,
                    _ => return Err(first_err),
                };
                self.v2_body_with_cid(method, url, body, &new_cid)
                    .await
                    .map_err(|(_, e)| e)
            }
            Err((_, err)) => Err(err),
        }
    }

    /// OAuth session gateway request tolerating empty / non-JSON success bodies.
    async fn session_send(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value, String> {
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
                .timeout(Duration::from_secs(15));
            if let Some(b) = body {
                req = req.json(b);
            }
            match req.send().await {
                Ok(resp) => {
                    let status = resp.status();
                    let bytes = crate::api::read_response_bytes_capped(resp, 512 * 1024)
                        .await
                        .unwrap_or_default();
                    let text = String::from_utf8_lossy(&bytes);
                    if status.is_success() {
                        return Ok(parse_optional_json(&text));
                    }
                    last_err = http_error_detail(status, &text);
                    if matches!(
                        status,
                        StatusCode::UNAUTHORIZED
                            | StatusCode::FORBIDDEN
                            | StatusCode::NOT_FOUND
                            | StatusCode::METHOD_NOT_ALLOWED
                    ) {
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

    pub async fn create_playlist(
        &self,
        title: &str,
        track_ids: &[u64],
        private: bool,
    ) -> Result<Playlist, String> {
        let sharing = if private { "private" } else { "public" };
        let resp = if self.playlist_edit_mode().await? {
            let body = json!({ "playlist": { "title": title, "sharing": sharing, "tracks": track_ids } });
            self.v2_send_body(Method::POST, &format!("{SC_API_V2}/playlists"), &body)
                .await?
        } else {
            let body = json!({
                "playlist": { "title": title, "sharing": sharing, "tracks": session_tracks_body(track_ids) }
            });
            self.session_send(Method::POST, "/playlists", Some(&body)).await?
        };
        playlist_from_response(resp, title, track_ids.len())
            .ok_or_else(|| "Playlist created, but the response was not understood — refresh playlists".to_string())
    }

    pub async fn rename_playlist(&self, playlist_id: u64, title: &str) -> Result<(), String> {
        ensure_editable_sc_playlist_id(playlist_id)?;
        let body = json!({ "playlist": { "title": title } });
        if self.playlist_edit_mode().await? {
            let url = format!("{SC_API_V2}/playlists/{playlist_id}");
            self.v2_send_body(Method::PUT, &url, &body).await.map(|_| ())
        } else {
            self.session_send(Method::PUT, &playlist_urn_path(playlist_id), Some(&body))
                .await
                .map(|_| ())
        }
    }

    pub async fn delete_playlist(&self, playlist_id: u64) -> Result<(), String> {
        ensure_editable_sc_playlist_id(playlist_id)?;
        if self.playlist_edit_mode().await? {
            let url = format!("{SC_API_V2}/playlists/{playlist_id}");
            self.api_send_empty(Method::DELETE, &url).await
        } else {
            self.session_send(Method::DELETE, &playlist_urn_path(playlist_id), None)
                .await
                .map(|_| ())
        }
    }

    /// Fresh ordered track ids of a playlist (never trusts unauthenticated or unpaginated partial lists).
    pub async fn playlist_track_ids(&self, playlist_id: u64) -> Result<Vec<u64>, String> {
        ensure_editable_sc_playlist_id(playlist_id)?;
        let direct = self.playlist_edit_mode().await?;
        if direct {
            let url = format!("{SC_API_V2}/playlists/{playlist_id}?representation=full");
            let dto: PlaylistIdsDto = self.api_request_json(Method::GET, &url).await?;
            if dto.track_count.is_some_and(|tc| tc > dto.tracks.len()) {
                return Err(
                    "Refusing to overwrite playlist: SoundCloud returned an incomplete track list"
                        .to_string(),
                );
            }
            return Ok(dto.tracks.into_iter().map(|t| t.id).collect());
        }

        // OAuth session mode: always read through the authenticated gateway (never unauthenticated
        // api-v2, which silently hides private tracks inside public playlists!) and paginate all pages.
        let base = playlist_urn_path(playlist_id);
        let mut all_ids = Vec::new();
        let mut next_path = Some(format!("{base}/tracks?limit=200&linked_partitioning=true"));
        let mut pages = 0usize;
        let mut last_err = String::new();
        while let Some(path) = next_path.take() {
            if pages >= 50 {
                return Err("Refusing to overwrite playlist exceeding 10,000 tracks".to_string());
            }
            pages += 1;
            match self.session_send(Method::GET, &path, None).await {
                Ok(v) => {
                    let page_ids = extract_track_ids(&v);
                    all_ids.extend(page_ids);
                    if let Some(nh) = v.get("next_href").and_then(Value::as_str) {
                        next_path = Some(session_next_rel_path(nh).ok_or_else(|| {
                            "Refusing to overwrite playlist: invalid pagination cursor".to_string()
                        })?);
                    } else if pages > 1
                        || !all_ids.is_empty()
                        || v.get("collection").is_some()
                        || v.get("tracks").is_some()
                    {
                        return Ok(all_ids);
                    }
                }
                Err(e) => {
                    last_err = e;
                    break;
                }
            }
        }

        if pages <= 1 && all_ids.is_empty() {
            if let Ok(v) = self.session_send(Method::GET, &base, None).await {
                let ids = extract_track_ids(&v);
                let expected = v.get("track_count").and_then(Value::as_u64).unwrap_or(0) as usize;
                if expected > ids.len() {
                    return Err(
                        "Refusing to overwrite playlist: incomplete track count from session gateway"
                            .to_string(),
                    );
                }
                if !ids.is_empty() || v.get("tracks").is_some() {
                    return Ok(ids);
                }
            }
        }

        Err(if last_err.is_empty() {
            "Could not read the playlist's tracks".to_string()
        } else {
            last_err
        })
    }

    /// Replaces the full ordered track list of a playlist.
    pub async fn set_playlist_track_ids(&self, playlist_id: u64, ids: &[u64]) -> Result<(), String> {
        ensure_editable_sc_playlist_id(playlist_id)?;
        if self.playlist_edit_mode().await? {
            let url = format!("{SC_API_V2}/playlists/{playlist_id}");
            let body = json!({ "playlist": { "tracks": ids } });
            self.v2_send_body(Method::PUT, &url, &body).await.map(|_| ())
        } else {
            let body = json!({ "playlist": { "tracks": session_tracks_body(ids) } });
            self.session_send(Method::PUT, &playlist_urn_path(playlist_id), Some(&body))
                .await
                .map(|_| ())
        }
    }

    /// Appends tracks (deduplicated). Returns `(appended, new_track_count)`.
    pub async fn add_tracks_to_playlist(
        &self,
        playlist_id: u64,
        add: &[u64],
    ) -> Result<(usize, usize), String> {
        ensure_editable_sc_playlist_id(playlist_id)?;
        let mut ids = self.playlist_track_ids(playlist_id).await?;
        let appended = merge_track_ids(&mut ids, add);
        if appended > 0 {
            self.set_playlist_track_ids(playlist_id, &ids).await?;
        }
        Ok((appended, ids.len()))
    }

    /// Removes every occurrence of `track_id`. Returns the new track count.
    pub async fn remove_track_from_playlist(
        &self,
        playlist_id: u64,
        track_id: u64,
    ) -> Result<usize, String> {
        ensure_editable_sc_playlist_id(playlist_id)?;
        let mut ids = self.playlist_track_ids(playlist_id).await?;
        let before = ids.len();
        ids.retain(|&id| id != track_id);
        if ids.len() != before {
            self.set_playlist_track_ids(playlist_id, &ids).await?;
        }
        Ok(ids.len())
    }

    pub async fn set_playlist_liked(
        &self,
        user_id: u64,
        playlist_id: u64,
        liked: bool,
    ) -> Result<(), String> {
        ensure_editable_sc_playlist_id(playlist_id)?;
        if self.playlist_edit_mode().await? {
            let url = format!("{SC_API_V2}/users/{user_id}/playlist_likes/{playlist_id}");
            let method = if liked { Method::PUT } else { Method::DELETE };
            self.api_send_empty(method, &url).await
        } else {
            let path = format!("/likes/playlists/soundcloud%3Aplaylists%3A{playlist_id}");
            let method = if liked { Method::POST } else { Method::DELETE };
            self.session_send(method, &path, None).await.map(|_| ())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_track_ids_handles_all_response_shapes() {
        let v2 = json!({ "id": 5, "tracks": [{ "id": 1, "title": "a" }, { "id": 2, "kind": "track" }] });
        assert_eq!(extract_track_ids(&v2), [1, 2]);
        let paged = json!({ "collection": [{ "track": { "urn": "soundcloud:tracks:7" } }, { "id": "8" }] });
        assert_eq!(extract_track_ids(&paged), [7, 8]);
        let bare = json!([{ "urn": "soundcloud:tracks:9" }, 10, { "nope": true }]);
        assert_eq!(extract_track_ids(&bare), [9, 10]);
        assert!(extract_track_ids(&Value::Null).is_empty());
    }

    #[test]
    fn merge_track_ids_appends_only_new_ids_in_order() {
        let mut ids = vec![3, 1];
        assert_eq!(merge_track_ids(&mut ids, &[1, 4, 4, 5]), 2);
        assert_eq!(ids, [3, 1, 4, 5]);
        assert_eq!(merge_track_ids(&mut ids, &[3]), 0);
    }

    #[test]
    fn create_response_maps_full_and_minimal_payloads() {
        let full = json!({
            "id": 42, "title": "Road Trip", "track_count": 2,
            "user": { "id": 9, "username": "me" }, "tracks": []
        });
        let pl = playlist_from_response(full, "ignored", 2).unwrap();
        assert_eq!((pl.id, pl.title.as_str(), pl.creator_id, pl.track_count), (42, "Road Trip", Some(9), 2));

        let minimal = json!({ "urn": "soundcloud:playlists:77" });
        let pl = playlist_from_response(minimal, "Mine", 1).unwrap();
        assert_eq!((pl.id, pl.title.as_str(), pl.track_count), (77, "Mine", 1));
        assert!(playlist_from_response(Value::Null, "x", 0).is_none());
        assert_eq!(playlist_urn_path(3), "/playlists/soundcloud%3Aplaylists%3A3");
        assert_eq!(session_tracks_body(&[5])[0]["urn"], "soundcloud:tracks:5");
    }

    #[test]
    fn synthetic_playlist_guard_and_session_next_rel_path_reject_untrusted_inputs() {
        let ytm_id = crate::api::ytmusic::ytm_playlist_id("PL_synth_99");
        assert!(ensure_editable_sc_playlist_id(ytm_id).is_err());
        assert!(ensure_editable_sc_playlist_id(12_345_678).is_ok());

        assert_eq!(
            session_next_rel_path(
                "https://api.soundcloud.com/playlists/soundcloud%3Aplaylists%3A9/tracks?cursor=abc&limit=200"
            )
            .as_deref(),
            Some("/playlists/soundcloud%3Aplaylists%3A9/tracks?cursor=abc&limit=200")
        );
        assert_eq!(
            session_next_rel_path("/playlists/soundcloud%3Aplaylists%3A9/tracks?page=2").as_deref(),
            Some("/playlists/soundcloud%3Aplaylists%3A9/tracks?page=2")
        );
        assert_eq!(
            session_next_rel_path("https://evil.example.com/playlists/1/tracks"),
            None
        );
        assert_eq!(
            session_next_rel_path("http://api.soundcloud.com/playlists/1/tracks"),
            None
        );
        assert_eq!(
            session_next_rel_path("https://api.soundcloud.com/users/1/tracks"),
            None
        );
    }
}
