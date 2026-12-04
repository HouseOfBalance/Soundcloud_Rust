//! Playback session persistence (`session.json` next to `config.json`): queue, playing index,
//! current track, position and shuffle/repeat. Kept separate from `config.json` so it can be
//! saved frequently without churning user settings.

use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::models::{RepeatMode, Track};

pub const SESSION_VERSION: u32 = 1;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionState {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub queue: Vec<Track>,
    #[serde(default)]
    pub queue_index: Option<usize>,
    #[serde(default)]
    pub track_id: Option<u64>,
    #[serde(default)]
    pub position_secs: f64,
    #[serde(default)]
    pub shuffle: bool,
    #[serde(default)]
    pub repeat: u8,
}

/// Validated session ready to be applied to the UI.
#[derive(Debug, Clone)]
pub struct RestoredSession {
    pub queue: Vec<Track>,
    pub queue_index: Option<usize>,
    pub resume: Option<(u64, f64)>,
    pub shuffle: bool,
    pub repeat: RepeatMode,
}

pub fn repeat_to_u8(r: RepeatMode) -> u8 {
    match r {
        RepeatMode::Off => 0,
        RepeatMode::All => 1,
        RepeatMode::One => 2,
    }
}

pub fn repeat_from_u8(v: u8) -> RepeatMode {
    match v {
        1 => RepeatMode::All,
        2 => RepeatMode::One,
        _ => RepeatMode::Off,
    }
}

fn strip_queue_auth(queue: &[Track]) -> Vec<Track> {
    queue
        .iter()
        .map(|t| {
            let mut t = t.clone();
            t.track_authorization = None;
            t
        })
        .collect()
}

/// Clones `queue` once into an `Arc` with ephemeral stream authorization tokens stripped.
/// Callers cache this `Arc` while the queue's tracks are unchanged so periodic 15s saves
/// only bump an atomic reference count (`O(1)`, zero `String` allocations on the UI thread).
pub fn snapshot_queue(queue: &[Track]) -> Arc<Vec<Track>> {
    Arc::new(strip_queue_auth(queue))
}

/// Lightweight `O(1)`-clonable session snapshot backed by a shared `Arc<Vec<Track>>`
/// for off-thread JSON serialization on `motly-persist`.
#[derive(Debug, Clone)]
pub struct SessionSnapshot {
    pub queue: Arc<Vec<Track>>,
    pub queue_index: Option<usize>,
    pub track_id: Option<u64>,
    pub position_secs: f64,
    pub shuffle: bool,
    pub repeat: u8,
}

#[derive(Serialize)]
struct SessionWire<'a> {
    version: u32,
    queue: &'a [Track],
    queue_index: Option<usize>,
    track_id: Option<u64>,
    position_secs: f64,
    shuffle: bool,
    repeat: u8,
}

impl SessionSnapshot {
    pub fn from_arc(
        queue: Arc<Vec<Track>>,
        queue_index: Option<usize>,
        position_secs: f64,
        shuffle: bool,
        repeat: RepeatMode,
    ) -> Self {
        let queue_index = queue_index.filter(|&i| i < queue.len());
        let track_id = queue_index.map(|i| queue[i].id);
        Self {
            queue,
            queue_index,
            track_id,
            position_secs: if position_secs.is_finite() {
                position_secs.max(0.0)
            } else {
                0.0
            },
            shuffle,
            repeat: repeat_to_u8(repeat),
        }
    }

    pub fn to_json(&self) -> Result<Vec<u8>, String> {
        let wire = SessionWire {
            version: SESSION_VERSION,
            queue: &self.queue,
            queue_index: self.queue_index,
            track_id: self.track_id,
            position_secs: self.position_secs,
            shuffle: self.shuffle,
            repeat: self.repeat,
        };
        serde_json::to_vec(&wire).map_err(|e| format!("Serialize session failed: {e}"))
    }
}

impl SessionState {
    /// Snapshots the live queue. Stream authorization tokens are stripped (they expire).
    #[allow(dead_code)]
    pub fn capture(
        queue: &[Track],
        queue_index: Option<usize>,
        position_secs: f64,
        shuffle: bool,
        repeat: RepeatMode,
    ) -> Self {
        let queue = strip_queue_auth(queue);
        let queue_index = queue_index.filter(|&i| i < queue.len());
        let track_id = queue_index.map(|i| queue[i].id);
        Self {
            version: SESSION_VERSION,
            queue,
            queue_index,
            track_id,
            position_secs: if position_secs.is_finite() {
                position_secs.max(0.0)
            } else {
                0.0
            },
            shuffle,
            repeat: repeat_to_u8(repeat),
        }
    }

    #[allow(dead_code)]
    pub fn to_json(&self) -> Result<Vec<u8>, String> {
        serde_json::to_vec(self).map_err(|e| format!("Serialize session failed: {e}"))
    }

    pub fn from_json(raw: &[u8]) -> Option<Self> {
        serde_json::from_slice(raw).ok()
    }

    pub fn load(path: &Path) -> Option<Self> {
        Self::from_json(&std::fs::read(path).ok()?)
    }

    /// Validates indices / ids and decides whether the position is worth resuming.
    pub fn into_restored(self) -> Option<RestoredSession> {
        if self.queue.is_empty() {
            return None;
        }
        let mut idx = self.queue_index.filter(|&i| i < self.queue.len());
        if let Some(tid) = self.track_id {
            if idx.is_none_or(|i| self.queue[i].id != tid) {
                idx = self.queue.iter().position(|t| t.id == tid).or(idx);
            }
        }
        let resume = idx.and_then(|i| {
            let t = &self.queue[i];
            let dur = t.duration_ms as f64 / 1000.0;
            let pos = self.position_secs;
            let near_end = dur > 0.0 && pos > dur - 5.0;
            (pos.is_finite() && pos >= 2.0 && !near_end).then_some((t.id, pos))
        });
        Some(RestoredSession {
            queue: self.queue,
            queue_index: idx,
            resume,
            shuffle: self.shuffle,
            repeat: repeat_from_u8(self.repeat),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::history::test_track;

    #[test]
    fn session_json_roundtrip_restores_queue_position_and_modes() {
        let queue = [test_track(1), test_track(2), test_track(3)];
        let s = SessionState::capture(&queue, Some(1), 42.5, true, RepeatMode::One);
        assert!(s.queue.iter().all(|t| t.track_authorization.is_none()));
        let raw = s.to_json().unwrap();
        let back = SessionState::from_json(&raw).unwrap();
        assert_eq!(back.version, SESSION_VERSION);
        assert_eq!(back.track_id, Some(2));
        let r = back.into_restored().unwrap();
        assert_eq!(r.queue.len(), 3);
        assert_eq!(r.queue_index, Some(1));
        assert_eq!(r.resume, Some((2, 42.5)));
        assert!(r.shuffle);
        assert_eq!(r.repeat, RepeatMode::One);
    }

    #[test]
    fn restore_repairs_index_by_track_id_and_skips_useless_positions() {
        let queue = [test_track(1), test_track(2), test_track(3)];
        let mut s = SessionState::capture(&queue, Some(2), 1.0, false, RepeatMode::Off);
        s.queue_index = Some(9);
        let r = s.clone().into_restored().unwrap();
        assert_eq!(r.queue_index, Some(2));
        assert_eq!(r.resume, None, "positions under 2s are not resumed");

        s.position_secs = 178.0; // 180s track: within the last 5 seconds
        assert_eq!(s.into_restored().unwrap().resume, None);
    }

    #[test]
    fn empty_or_garbage_sessions_restore_nothing() {
        assert!(SessionState::default().into_restored().is_none());
        assert!(SessionState::from_json(b"not json").is_none());
        let old = br#"{"queue":[],"queue_index":null}"#;
        assert!(SessionState::from_json(old).unwrap().into_restored().is_none());
        assert_eq!(repeat_from_u8(repeat_to_u8(RepeatMode::All)), RepeatMode::All);

        let dir = std::env::temp_dir().join(format!("motly_sess_{}", std::process::id()));
        let path = dir.join("session.json");
        let queue = [test_track(10), test_track(20)];
        let s = SessionState::capture(&queue, Some(0), 33.0, false, RepeatMode::All);
        crate::library::write_atomic(&path, &s.to_json().unwrap()).unwrap();
        let loaded = SessionState::load(&path).unwrap().into_restored().unwrap();
        assert_eq!(loaded.queue_index, Some(0));
        assert_eq!(loaded.resume, Some((10, 33.0)));
        assert_eq!(loaded.repeat, RepeatMode::All);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn arc_session_snapshot_reuses_allocation_and_roundtrips_via_worker() {
        let queue = [test_track(101), test_track(202), test_track(303)];
        let shared = snapshot_queue(&queue);
        assert!(shared.iter().all(|t| t.track_authorization.is_none()));

        let snap_a = SessionSnapshot::from_arc(Arc::clone(&shared), Some(0), 18.0, false, RepeatMode::Off);
        let snap_b = SessionSnapshot::from_arc(Arc::clone(&shared), Some(2), 75.5, true, RepeatMode::One);
        assert!(
            Arc::ptr_eq(&snap_a.queue, &snap_b.queue),
            "periodic position/index updates must share the exact same Arc<Vec<Track>> buffer"
        );

        let dir = std::env::temp_dir().join(format!("motly_sess_arc_{}", std::process::id()));
        let path = dir.join("session.json");
        crate::library::enqueue_write_deferred(path.clone(), move || snap_a.to_json().ok());
        crate::library::enqueue_write_deferred(path.clone(), move || snap_b.to_json().ok());
        crate::library::flush_pending_writes();

        let restored = SessionState::load(&path).unwrap().into_restored().unwrap();
        assert_eq!(restored.queue.len(), 3);
        assert_eq!(restored.queue_index, Some(2));
        assert_eq!(restored.resume, Some((303, 75.5)));
        assert!(restored.shuffle);
        assert_eq!(restored.repeat, RepeatMode::One);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
