//! Recently played history: newest first, deduplicated by track id, capped and persisted
//! to `history.json` next to `config.json`.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::models::Track;

/// Maximum number of remembered tracks.
pub const HISTORY_CAP: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub track: Track,
    #[serde(default)]
    pub played_at: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct History {
    #[serde(default)]
    pub entries: Vec<HistoryEntry>,
}

impl History {
    /// Loads history from disk, tolerating a missing or corrupt file.
    pub fn load(path: &Path) -> Self {
        let Ok(raw) = std::fs::read(path) else {
            return Self::default();
        };
        let mut h: Self = serde_json::from_slice(&raw).unwrap_or_default();
        h.normalize();
        h
    }

    /// Drops duplicate ids (keeping the newest) and enforces the cap.
    fn normalize(&mut self) {
        let mut seen = std::collections::HashSet::new();
        self.entries.retain(|e| seen.insert(e.track.id));
        self.entries.truncate(HISTORY_CAP);
    }

    /// Moves `track` to the top (deduplicated) and trims the list to [`HISTORY_CAP`].
    pub fn record(&mut self, track: &Track, now: u64) {
        let mut entry = HistoryEntry {
            track: track.clone(),
            played_at: now,
        };
        // Never persist short-lived stream authorization tokens.
        entry.track.track_authorization = None;
        self.entries.retain(|e| e.track.id != track.id);
        self.entries.insert(0, entry);
        self.entries.truncate(HISTORY_CAP);
    }

    pub fn remove(&mut self, track_id: u64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.track.id != track_id);
        before != self.entries.len()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn tracks(&self) -> Vec<Track> {
        self.entries.iter().map(|e| e.track.clone()).collect()
    }

    /// Keeps the liked flag of remembered tracks in sync with like toggles elsewhere.
    /// Returns `true` only when at least one remembered entry actually changed its `liked` flag.
    pub fn apply_like(&mut self, track_id: u64, liked: bool) -> bool {
        let mut changed = false;
        for e in &mut self.entries {
            if e.track.id == track_id && e.track.liked != liked {
                e.track.liked = liked;
                changed = true;
            }
        }
        changed
    }

    pub fn to_json(&self) -> Result<Vec<u8>, String> {
        serde_json::to_vec(self).map_err(|e| format!("Serialize history failed: {e}"))
    }
}

#[cfg(test)]
pub(crate) fn test_track(id: u64) -> Track {
    Track {
        id,
        urn: format!("soundcloud:tracks:{id}"),
        title: format!("Track {id}"),
        artist: "Artist".into(),
        artist_id: Some(1),
        artist_urn: None,
        artist_avatar_url: None,
        duration_ms: 180_000,
        artwork_url: None,
        permalink_url: None,
        track_authorization: Some("secret".into()),
        is_go_plus: false,
        liked: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_dedupes_moves_to_top_and_strips_auth() {
        let mut h = History::default();
        h.record(&test_track(1), 10);
        h.record(&test_track(2), 20);
        h.record(&test_track(1), 30);
        let ids: Vec<u64> = h.entries.iter().map(|e| e.track.id).collect();
        assert_eq!(ids, [1, 2]);
        assert_eq!(h.entries[0].played_at, 30);
        assert!(h.entries.iter().all(|e| e.track.track_authorization.is_none()));
    }

    #[test]
    fn record_caps_history_length_keeping_newest() {
        let mut h = History::default();
        for id in 0..(HISTORY_CAP as u64 + 25) {
            h.record(&test_track(id), id);
        }
        assert_eq!(h.entries.len(), HISTORY_CAP);
        assert_eq!(h.entries[0].track.id, HISTORY_CAP as u64 + 24);
        assert_eq!(h.entries.last().unwrap().track.id, 25);
    }

    #[test]
    fn json_roundtrip_and_load_normalizes_duplicates() {
        let mut h = History::default();
        h.record(&test_track(3), 1);
        h.record(&test_track(4), 2);
        h.entries.push(h.entries[0].clone());
        let dir = std::env::temp_dir().join(format!("motly_hist_{}", std::process::id()));
        let path = dir.join("history.json");
        crate::library::write_atomic(&path, &h.to_json().unwrap()).unwrap();
        let loaded = History::load(&path);
        let ids: Vec<u64> = loaded.entries.iter().map(|e| e.track.id).collect();
        assert_eq!(ids, [4, 3]);
        assert_eq!(History::load(&dir.join("missing.json")).entries.len(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_clear_and_like_sync() {
        let mut h = History::default();
        h.record(&test_track(1), 1);
        h.record(&test_track(2), 2);
        assert!(
            !h.apply_like(999, true),
            "apply_like must return false when track_id is absent from history"
        );
        assert!(
            !h.apply_like(1, false),
            "apply_like must return false when liked flag is already false"
        );
        assert!(h.apply_like(1, true));
        assert!(
            !h.apply_like(1, true),
            "apply_like must return false when liked flag is already true"
        );
        assert!(h.entries[1].track.liked);
        assert!(h.remove(2));
        assert!(!h.remove(2));
        assert_eq!(h.tracks().len(), 1);
        h.clear();
        assert!(h.entries.is_empty());
    }
}
