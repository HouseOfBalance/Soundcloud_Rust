use crate::api::external_import::{
    parse_external_music_url, synthetic_imported_playlist_id, ExternalEntity, ExternalMusicLink,
    ExternalPlatform, SpotifyKind,
};
use crate::api::{read_response_bytes_capped, SoundCloudClient};
use serde_json::{json, Value};

fn row(platform: ExternalPlatform, key: &str, title: &str, artist: &str, duration: u64) -> Value {
    let provider = if platform == ExternalPlatform::Spotify { "spotify" } else { "youtube" };
    let urn = format!("catalog:{provider}:{key}");
    let namespace = if provider == "spotify" { ExternalPlatform::Spotify } else { ExternalPlatform::YouTubeMusic };
    json!({"id": synthetic_imported_playlist_id(namespace, &urn), "urn": urn,
        "title": title, "artist": artist, "duration_ms": duration})
}

async fn wiki(client: &SoundCloudClient, params: &[(&str, &str)]) -> Result<Value, String> {
    let value = lookup(client, "https://www.wikidata.org/w/api.php?format=json", params).await?;
    if value.get("error").is_some() { return Err("Catalog lookup failed".into()); }
    Ok(value)
}

// Wikidata indexes a subset of the Spotify catalog. Exact track links skip this index.
async fn spotify_search(client: &SoundCloudClient, q: &str) -> Result<Vec<Value>, String> {
    let search = format!("haswbstatement:P2207 {q}");
    let page = wiki(client, &[("action","query"), ("list","search"), ("srnamespace","0"),
        ("srprop",""), ("srlimit","12"), ("srsearch",&search)]).await?;
    let hits = page["query"]["search"].as_array().ok_or("Invalid catalog response")?;
    let ids: Vec<_> = hits.iter().filter_map(|h| h["title"].as_str()).collect();
    if ids.is_empty() { return Ok(vec![]); }
    let entities = wiki(client, &[("action","wbgetentities"), ("ids",&ids.join("|")),
        ("props","labels|descriptions|claims"), ("languages","en|vi")]).await?;
    let mut results = vec![];
    for id in ids {
        let entity = &entities["entities"][id];
        let Some(title) = entity.pointer("/labels/en/value").or_else(|| entity.pointer("/labels/vi/value")).and_then(Value::as_str) else { continue };
        if let Some(claims) = entity["claims"]["P2207"].as_array() {
            for claim in claims.iter().filter(|c| c["rank"] != "deprecated").take(3) {
                if let Some(key) = claim.pointer("/mainsnak/datavalue/value").and_then(Value::as_str)
                    .filter(|s| s.len() == 22 && s.bytes().all(|b| b.is_ascii_alphanumeric())) {
                    results.push(row(ExternalPlatform::Spotify, key, title,
                        entity.pointer("/descriptions/en/value").and_then(Value::as_str).unwrap_or("Spotify"), 0));
                }
            }
        }
    }
    Ok(results)
}

pub async fn search(client: &SoundCloudClient, source: &str, query: &str, hl: &str) -> Result<Value, String> {
    let query = query.trim();
    if query.is_empty() || query.len() > 2048 { return Err("Invalid catalog query".into()); }
    let tracks = if let Some(link) = parse_external_music_url(query) {
        let (key, entity) = match &link {
            ExternalMusicLink::Spotify { kind: SpotifyKind::Track, id } =>
                (id, client.fetch_spotify_entity(SpotifyKind::Track, id).await?),
            ExternalMusicLink::YouTubeTrack { video_id, .. } => {
                let song = ExternalMusicLink::YouTubeTrack {
                    platform: ExternalPlatform::YouTubeMusic, video_id: video_id.clone(),
                };
                (video_id, client.fetch_youtube_entity(&song).await?)
            }
            _ => return Err("Use a track link".into()),
        };
        let ExternalEntity::Track { platform, track } = entity else { return Err("Expected a track".into()) };
        vec![row(platform, key, &track.title, &track.artist, track.duration_ms.unwrap_or(0))]
    } else if source == "spotify" {
        spotify_search(client, query).await?
    } else {
        client.search_ytm_songs(query, hl).await?.into_iter().take(20)
            .map(|s| row(ExternalPlatform::YouTubeMusic, &s.video_id, &s.title, &s.artist, s.duration_ms)).collect()
    };
    Ok(json!({"tracks":tracks}))
}

const UNAVAILABLE: &str = "No verified full ad-free recording";

async fn lookup(client: &SoundCloudClient, endpoint: &str, params: &[(&str, &str)]) -> Result<Value, String> {
    let res = client.media_http.get(endpoint).query(params)
        .header("User-Agent", "MotlySCL/2.3 (https://github.com/HouseOfBalance/Soundcloud_Rust)")
        .timeout(std::time::Duration::from_secs(10)).send().await.map_err(|e| e.to_string())?;
    if res.status().as_u16() == 404 { return Err(UNAVAILABLE.into()); }
    let bytes = read_response_bytes_capped(res.error_for_status().map_err(|e| e.to_string())?, 512 * 1024).await?;
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

fn commons_file(relation: &Value) -> Option<String> {
    if !matches!(relation["type"].as_str()?, "download for free" | "free streaming") { return None; }
    let url = reqwest::Url::parse(relation.pointer("/url/resource")?.as_str()?).ok()?;
    if url.host_str() != Some("commons.wikimedia.org") || url.scheme() != "https" { return None; }
    let file = urlencoding::decode(url.path().strip_prefix("/wiki/File:")?).ok()?;
    Some(format!("File:{file}"))
}

fn recording_key(title: &str, artist: &str) -> (String, Vec<String>) {
    let title = title.to_lowercase().replace("(ft. ", "(feat. ");
    let (name, guests) = title.split_once(" (feat. ").unwrap_or((&title, ""));
    let mut credits: Vec<_> = artist.split(',').chain(guests.trim_end_matches(')').split(','))
        .map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect();
    credits.sort_unstable();
    credits.dedup();
    (name.trim().to_owned(), credits)
}

fn public_recording(item: &Value, key: &(String, Vec<String>), expected_ms: u64) -> Option<Value> {
    if item["is_streamable"] != true || item["is_stream_gated"] != false
        || item["is_available"] != true || !item.pointer("/access/stream")?.as_bool()?
        || !item.pointer("/user/is_verified")?.as_bool()? { return None; }
    let candidate = recording_key(item["title"].as_str()?, item.pointer("/user/name")?.as_str()?);
    let duration_ms = item["duration"].as_u64()?.checked_mul(1000)?;
    let id = item["id"].as_str()?;
    if candidate != *key || expected_ms == 0 || duration_ms.abs_diff(expected_ms) > 2000
        || id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric()) { return None; }
    Some(json!({"source":"Audius", "duration_ms":duration_ms,
        "url":format!("https://api.audius.co/v1/tracks/{id}/stream?app_name=MotlySCL")}))
}

pub async fn audio(client: &SoundCloudClient, req: &Value) -> Result<Value, String> {
    let urn = req["urn"].as_str().unwrap_or("");
    let (source, id) = urn.strip_prefix("catalog:").and_then(|s| s.split_once(':')).ok_or("Invalid catalog ID")?;
    let url = match source {
        "spotify" if id.len() == 22 && id.bytes().all(|b| b.is_ascii_alphanumeric()) =>
            format!("https://open.spotify.com/track/{id}"),
        "youtube" if id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') =>
            format!("https://www.youtube.com/watch?v={id}"),
        _ => return Err("Invalid catalog ID".into()),
    };
    let mut track = req.clone();
    if req["duration_ms"].as_u64().unwrap_or(0) == 0 {
        if let Ok(result) = search(client, source, &url, "en").await {
            track = result["tracks"][0].clone();
        }
    }
    if let (Some(title), Some(artist), Some(ms)) = (track["title"].as_str(), track["artist"].as_str(), track["duration_ms"].as_u64().filter(|ms| *ms > 0)) {
        let key = recording_key(title, artist);
        let query = format!("{} {}",key.0, artist.split(',').next().unwrap_or(artist));
        if let Ok(page) = lookup(client, "https://api.audius.co/v1/tracks/search",
            &[("query",&query),("limit","12"),("app_name","MotlySCL")]).await {
            let mut matches = page["data"].as_array().into_iter().flatten().filter_map(|t| public_recording(t, &key, ms));
            if let Some(recording) = matches.next() {
                if matches.next().is_none() { return Ok(recording); }
            }
        }
    }
    let linked = lookup(client,"https://musicbrainz.org/ws/2/url/", &[("fmt","json"),("resource",&url),("inc","recording-rels")]).await?;
    let mut recordings = linked["relations"].as_array().ok_or(UNAVAILABLE)?.iter()
        .filter_map(|r| r.pointer("/recording/id").and_then(Value::as_str));
    let mbid = recordings.next().ok_or(UNAVAILABLE)?;
    if recordings.any(|other| other != mbid) || mbid.len() != 36 || !mbid.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        return Err(UNAVAILABLE.into());
    }
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    let recording = lookup(client,&format!("https://musicbrainz.org/ws/2/recording/{mbid}"), &[("fmt","json"),("inc","url-rels")]).await?;
    let duration = recording["length"].as_u64().filter(|&ms| ms > 0).ok_or(UNAVAILABLE)?;
    let file = recording["relations"].as_array().ok_or(UNAVAILABLE)?.iter().find_map(commons_file).ok_or(UNAVAILABLE)?;
    let info = lookup(client,"https://commons.wikimedia.org/w/api.php", &[("format","json"),("formatversion","2"),
        ("action","query"),("titles",&file),("prop","imageinfo"),("iiprop","url|mime|extmetadata"),
        ("iiextmetadatafilter","LicenseShortName")]).await?;
    let item = info.pointer("/query/pages/0/imageinfo/0").ok_or(UNAVAILABLE)?;
    let license = item.pointer("/extmetadata/LicenseShortName/value").and_then(Value::as_str);
    if !matches!(license, Some("CC0" | "Public domain")) || !item["mime"].as_str().is_some_and(|s| s.starts_with("audio/") || s == "application/ogg") {
        return Err(UNAVAILABLE.into());
    }
    let media = item["url"].as_str().and_then(|s| reqwest::Url::parse(s).ok())
        .filter(|u| u.scheme() == "https" && u.host_str() == Some("upload.wikimedia.org")).ok_or(UNAVAILABLE)?;
    Ok(json!({"url":media.as_str(),"source":"Wikimedia Commons","duration_ms":duration}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    #[ignore = "requires the live YouTube Music and Audius catalogs"]
    async fn public_catalog_playback_smoke() {
        let client = SoundCloudClient::new(None, None).unwrap();
        let found = search(&client, "youtube", "RAC Emerson Leif Next To You", "en").await.unwrap();
        let song = found["tracks"].as_array().unwrap().iter()
            .find(|t| t["urn"] == "catalog:youtube:7m7egZYV__Q").expect("canonical search result");
        let media = audio(&client, song).await.unwrap();
        assert_eq!(media["source"], "Audius");
        assert!(media["duration_ms"].as_u64().unwrap().abs_diff(200_000) < 3000);
        let response = client.media_http.get(media["url"].as_str().unwrap())
            .header("Range", "bytes=-128").send().await.unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::PARTIAL_CONTENT);
        assert!(response.headers()["content-type"].to_str().unwrap().starts_with("audio/"));
        assert_eq!(read_response_bytes_capped(response, 128).await.unwrap().len(), 128);
    }
    #[test]
    fn verified_artist_full_audio_only() {
        let mut item = json!({"title":"Next To You (ft. Emerson Leif)","user":{"name":"RAC","is_verified":true},
            "id":"n1zqQ","duration":200,"is_available":true,"is_streamable":true,"is_stream_gated":false,"access":{"stream":true}});
        let key = recording_key("Next To You", "RAC, Emerson Leif");
        assert!(public_recording(&item,&key,199500).is_some());
        assert!(public_recording(&item,&recording_key("Next To You (Live)", "RAC, Emerson Leif"),199500).is_none());
        item["duration"] = json!(29);
        assert!(public_recording(&item,&key,199500).is_none());
        item["duration"] = json!(200);
        item["is_stream_gated"] = json!(true);
        assert!(public_recording(&item,&key,199500).is_none());
    }
    #[test]
    fn only_accepts_recording_audio_links_on_commons() {
        let rel = |kind, url| json!({"type":kind, "url":{"resource":url}});
        assert_eq!(commons_file(&rel("download for free","https://commons.wikimedia.org/wiki/File:Full%20track.ogg")).as_deref(), Some("File:Full track.ogg"));
        assert!(commons_file(&rel("official homepage","https://commons.wikimedia.org/wiki/File:T.ogg")).is_none());
        assert!(commons_file(&rel("free streaming","https://commons.wikimedia.org.example/wiki/File:T.ogg")).is_none());
    }
}
