//! "Pin for offline": downloads whole tracks into a dedicated pinned directory (sibling of
//! the LRU audio cache, never evicted) with a `manifest.json` holding track metadata.
//!
//! Playback needs no special path: `AudioCache::resolve_valid_cached` checks the pinned
//! directory first, so pinned tracks play from local disk without touching the network.
//! Downloads reuse `SoundCloudClient::stream_track_from_offset` (the same transcoding
//! resolution, HLS decryption and Opus handling as streaming), or copy an already
//! complete LRU cache file when one exists.

use std::collections::{HashSet, VecDeque};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use serde::{Deserialize, Serialize};

use crate::api::stream::StreamSink;
use crate::api::SoundCloudClient;
use crate::audio::cache::{
    is_valid_cached_file, quality_filename, quality_label, track_filename,
};
use crate::library::{write_atomic, LibraryEvent};
use crate::models::Track;

pub const MANIFEST_FILE: &str = "manifest.json";
const PART_SUFFIX: &str = ".pin.part";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PinnedEntry {
    pub track: Track,
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub quality: String,
    #[serde(default)]
    pub pinned_at: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OfflineManifest {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub entries: Vec<PinnedEntry>,
}

impl OfflineManifest {
    /// Inserts (newest first) or replaces the entry for the same track id.
    pub fn upsert(&mut self, entry: PinnedEntry) {
        self.entries.retain(|e| e.track.id != entry.track.id);
        self.entries.insert(0, entry);
    }

    pub fn remove(&mut self, track_id: u64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.track.id != track_id);
        before != self.entries.len()
    }

    pub fn total_bytes(&self) -> u64 {
        self.entries.iter().map(|e| e.bytes).sum()
    }

    pub fn to_json(&self) -> Result<Vec<u8>, String> {
        serde_json::to_vec(self).map_err(|e| format!("Serialize manifest failed: {e}"))
    }

    pub fn load(dir: &Path) -> Self {
        std::fs::read(dir.join(MANIFEST_FILE))
            .ok()
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .unwrap_or_default()
    }
}

/// Drops manifest entries whose audio file vanished, refreshes sizes, and returns the
/// paths of stray files (orphaned downloads / interrupted parts) that should be deleted.
pub fn reconcile(manifest: &mut OfflineManifest, dir: &Path) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    manifest.entries.retain(|e| seen.insert(e.track.id));
    manifest.entries.retain_mut(|e| {
        match std::fs::metadata(dir.join(track_filename(e.track.id))) {
            Ok(meta) if meta.is_file() && meta.len() > 0 => {
                e.bytes = meta.len();
                true
            }
            _ => false,
        }
    });
    let keep: HashSet<String> = manifest
        .entries
        .iter()
        .flat_map(|e| [track_filename(e.track.id), quality_filename(e.track.id)])
        .collect();
    let mut stray = Vec::new();
    if let Ok(read) = std::fs::read_dir(dir) {
        for entry in read.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let ours = name.starts_with("track_")
                && (name.ends_with(".audio") || name.ends_with(".q") || name.ends_with(PART_SUFFIX));
            if ours && !keep.contains(&name) {
                stray.push(entry.path());
            }
        }
    }
    stray
}

/// Live state of a pin request as shown on track rows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PinState {
    NotPinned,
    Queued,
    /// Download fraction in `0.0..=1.0`, or negative when the total size is unknown (HLS).
    Downloading(f32),
    Pinned,
}

/// Byte counters for the in-flight download, readable without the store lock held long.
#[derive(Debug)]
pub struct PinProgress {
    pub track_id: u64,
    written: AtomicU64,
    total: AtomicU64,
    cancel: AtomicBool,
}

impl PinProgress {
    fn new(track_id: u64) -> Self {
        Self {
            track_id,
            written: AtomicU64::new(0),
            total: AtomicU64::new(0),
            cancel: AtomicBool::new(false),
        }
    }

    pub fn fraction(&self) -> f32 {
        let total = self.total.load(Ordering::Acquire);
        if total == 0 {
            return -1.0;
        }
        (self.written.load(Ordering::Acquire) as f64 / total as f64).clamp(0.0, 1.0) as f32
    }
}

#[derive(Default)]
struct Store {
    dir: PathBuf,
    manifest: OfflineManifest,
    index: HashSet<u64>,
    queue: VecDeque<Track>,
    active: Option<Arc<PinProgress>>,
    running: bool,
    revision: u64,
    batch_ok: usize,
    batch_failed: usize,
}

impl Store {
    fn rebuild_index(&mut self) {
        self.index = self.manifest.entries.iter().map(|e| e.track.id).collect();
        self.revision += 1;
    }
}

fn store() -> MutexGuard<'static, Store> {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    STORE
        .get_or_init(|| Mutex::new(Store::default()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Loads the manifest from `dir`, drops missing files and deletes stray leftovers.
pub fn init(dir: PathBuf) {
    let mut manifest = OfflineManifest::load(&dir);
    let stray = reconcile(&mut manifest, &dir);
    for path in stray {
        let _ = std::fs::remove_file(path);
    }
    let mut st = store();
    st.dir = dir;
    st.manifest = manifest;
    st.rebuild_index();
}

pub fn dir() -> PathBuf {
    store().dir.clone()
}

pub fn pin_state(track_id: u64) -> PinState {
    let st = store();
    if st.index.contains(&track_id) {
        return PinState::Pinned;
    }
    if let Some(p) = st.active.as_ref().filter(|p| p.track_id == track_id) {
        return PinState::Downloading(p.fraction());
    }
    if st.queue.iter().any(|t| t.id == track_id) {
        return PinState::Queued;
    }
    PinState::NotPinned
}

pub fn is_pinned(track_id: u64) -> bool {
    store().index.contains(&track_id)
}

/// `(downloads_running, waiting_in_queue)`.
pub fn activity() -> (bool, usize) {
    let st = store();
    (st.running, st.queue.len())
}

pub fn revision() -> u64 {
    store().revision
}

/// `(entries newest first, total bytes)` snapshot for list views.
pub fn snapshot() -> (Vec<PinnedEntry>, u64) {
    let st = store();
    (st.manifest.entries.clone(), st.manifest.total_bytes())
}

/// `(pinned track count, total bytes)`.
pub fn stats() -> (usize, u64) {
    let st = store();
    (st.manifest.entries.len(), st.manifest.total_bytes())
}

/// Queues tracks for download. Returns `(newly_queued, start_worker)`; when `start_worker`
/// is true the caller must spawn [`run_worker`].
pub fn enqueue(tracks: Vec<Track>) -> (usize, bool) {
    let mut st = store();
    let mut added = 0;
    for t in tracks {
        let busy = st.active.as_ref().is_some_and(|p| p.track_id == t.id);
        if st.index.contains(&t.id) || busy || st.queue.iter().any(|q| q.id == t.id) {
            continue;
        }
        st.queue.push_back(t);
        added += 1;
    }
    if added > 0 {
        st.revision += 1;
    }
    let start = added > 0 && !st.running;
    if start {
        st.running = true;
        st.batch_ok = 0;
        st.batch_failed = 0;
    }
    (added, start)
}

fn save_manifest_bytes() -> Option<(PathBuf, Vec<u8>)> {
    let st = store();
    let bytes = st.manifest.to_json().ok()?;
    Some((st.dir.join(MANIFEST_FILE), bytes))
}

fn remove_files(dir: &Path, track_id: u64) {
    let _ = std::fs::remove_file(dir.join(track_filename(track_id)));
    let _ = std::fs::remove_file(dir.join(quality_filename(track_id)));
}

/// Removes a pinned track (or cancels its pending / running download).
pub fn unpin(track_id: u64) -> bool {
    let dir = {
        let mut st = store();
        st.queue.retain(|t| t.id != track_id);
        if let Some(p) = st.active.as_ref().filter(|p| p.track_id == track_id) {
            p.cancel.store(true, Ordering::Release);
        }
        let removed = st.manifest.remove(track_id);
        st.rebuild_index();
        if !removed {
            return false;
        }
        st.dir.clone()
    };
    // If the file is open for playback the delete fails; `init` sweeps it on next launch.
    remove_files(&dir, track_id);
    if let Some((path, bytes)) = save_manifest_bytes() {
        let _ = write_atomic(&path, &bytes);
    }
    true
}

/// Removes every pinned track and clears the download queue. Returns the removed count.
pub fn unpin_all() -> usize {
    let (dir, ids) = {
        let mut st = store();
        st.queue.clear();
        if let Some(p) = st.active.as_ref() {
            p.cancel.store(true, Ordering::Release);
        }
        let ids: Vec<u64> = st.manifest.entries.iter().map(|e| e.track.id).collect();
        st.manifest.entries.clear();
        st.rebuild_index();
        (st.dir.clone(), ids)
    };
    for id in &ids {
        remove_files(&dir, *id);
    }
    if let Some((path, bytes)) = save_manifest_bytes() {
        let _ = write_atomic(&path, &bytes);
    }
    ids.len()
}

/// Syncs `liked` state on a pinned offline track if present.
pub fn apply_like(track_id: u64, liked: bool) {
    let changed = {
        let mut st = store();
        let mut hit = false;
        for e in &mut st.manifest.entries {
            if e.track.id == track_id && e.track.liked != liked {
                e.track.liked = liked;
                hit = true;
            }
        }
        if hit {
            st.revision += 1;
        }
        hit
    };
    if changed {
        if let Some((path, bytes)) = save_manifest_bytes() {
            let _ = write_atomic(&path, &bytes);
        }
    }
}

/// Streams download bytes straight to a `.pin.part` file (no whole-track RAM buffers).
struct PinSink {
    path: PathBuf,
    writer: Mutex<Option<BufWriter<File>>>,
    progress: Arc<PinProgress>,
    preview: AtomicBool,
}

impl PinSink {
    fn create(path: PathBuf, progress: Arc<PinProgress>) -> Result<Self, String> {
        let file = File::create(&path).map_err(|e| format!("Create download file failed: {e}"))?;
        Ok(Self {
            path,
            writer: Mutex::new(Some(BufWriter::with_capacity(64 * 1024, file))),
            progress,
            preview: AtomicBool::new(false),
        })
    }

    fn finish(&self) -> Result<(), String> {
        let mut guard = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(mut w) = guard.take() {
            w.flush().map_err(|e| format!("Flush download failed: {e}"))?;
        }
        Ok(())
    }
}

impl StreamSink for PinSink {
    fn on_start(&self, total_bytes: u64) {
        self.progress.total.store(total_bytes, Ordering::Release);
    }

    fn on_preview_mode(&self, _duration_secs: f64) {
        self.preview.store(true, Ordering::Release);
    }

    fn on_reset(&self) {
        let mut guard = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(file) = File::create(&self.path) {
            *guard = Some(BufWriter::with_capacity(64 * 1024, file));
        }
        self.progress.written.store(0, Ordering::Release);
    }

    fn on_chunk(&self, bytes: &[u8]) -> Result<(), String> {
        if self.progress.cancel.load(Ordering::Acquire) {
            return Err("Download cancelled".to_string());
        }
        let mut guard = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        let writer = guard
            .as_mut()
            .ok_or_else(|| "Download writer closed".to_string())?;
        writer
            .write_all(bytes)
            .map_err(|e| format!("Disk write failed: {e}"))?;
        self.progress
            .written
            .fetch_add(bytes.len() as u64, Ordering::AcqRel);
        Ok(())
    }
}

fn commit_part(part: &Path, final_path: &Path) -> Result<u64, String> {
    if !is_valid_cached_file(part) {
        let _ = std::fs::remove_file(part);
        return Err("Downloaded payload is not valid audio".to_string());
    }
    if std::fs::rename(part, final_path).is_err() {
        std::fs::copy(part, final_path).map_err(|e| format!("Save download failed: {e}"))?;
        let _ = std::fs::remove_file(part);
    }
    std::fs::metadata(final_path)
        .map(|m| m.len())
        .map_err(|e| format!("Stat download failed: {e}"))
}

fn make_entry(track: &Track, bytes: u64, quality: &str) -> PinnedEntry {
    let mut track = track.clone();
    track.track_authorization = None;
    PinnedEntry {
        track,
        bytes,
        quality: quality.to_string(),
        pinned_at: crate::library::unix_now(),
    }
}

async fn download_one(
    client: &SoundCloudClient,
    cache_dir: &Path,
    pinned_dir: &Path,
    track: &Track,
    prefer_hq: bool,
    progress: Arc<PinProgress>,
) -> Result<PinnedEntry, String> {
    std::fs::create_dir_all(pinned_dir).map_err(|e| format!("Create offline folder failed: {e}"))?;
    let id = track.id;
    let final_path = pinned_dir.join(track_filename(id));
    let q_path = pinned_dir.join(quality_filename(id));
    let part = pinned_dir.join(format!("track_{id}{PART_SUFFIX}"));

    // 1. Already on disk (e.g. manifest lost): adopt it.
    if is_valid_cached_file(&final_path) {
        let bytes = std::fs::metadata(&final_path).map(|m| m.len()).unwrap_or(0);
        let label = std::fs::read_to_string(&q_path).unwrap_or_default();
        return Ok(make_entry(track, bytes, label.trim()));
    }

    // 2. Reuse a complete, non-preview LRU cache file (already decrypted / playable).
    let cached = cache_dir.join(track_filename(id));
    let cached_label = std::fs::read_to_string(cache_dir.join(quality_filename(id))).unwrap_or_default();
    if cached_label.trim() != "preview" && is_valid_cached_file(&cached) {
        let copied = tokio::fs::copy(&cached, &part).await;
        if copied.is_ok() {
            if let Ok(bytes) = commit_part(&part, &final_path) {
                let label = cached_label.trim().to_string();
                let _ = std::fs::write(&q_path, &label);
                return Ok(make_entry(track, bytes, &label));
            }
        }
        let _ = std::fs::remove_file(&part);
    }

    // 3. Full download through the regular streaming resolver.
    let sink = PinSink::create(part.clone(), progress)?;
    let duration_secs = track.duration_ms as f64 / 1000.0;
    let res = client
        .stream_track_from_offset(id, prefer_hq, 0.0, duration_secs, &sink)
        .await;
    let flushed = sink.finish();
    let outcome = match res {
        Ok(o) => o,
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
    };
    if let Err(e) = flushed {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    if outcome.quality.is_preview() || sink.preview.load(Ordering::Acquire) {
        let _ = std::fs::remove_file(&part);
        return Err("preview".to_string());
    }
    if !outcome.is_complete_from_zero {
        let _ = std::fs::remove_file(&part);
        return Err("Incomplete download".to_string());
    }
    let bytes = commit_part(&part, &final_path)?;
    let label = quality_label(outcome.quality);
    let _ = std::fs::write(&q_path, label);
    Ok(make_entry(track, bytes, label))
}

/// Sequential download worker. Spawn it when [`enqueue`] reports `start_worker`.
pub async fn run_worker(
    client: SoundCloudClient,
    cache_dir: PathBuf,
    prefer_hq: bool,
    notify: Arc<dyn Fn(LibraryEvent) + Send + Sync>,
) {
    loop {
        let next = {
            let mut st = store();
            let popped = st.queue.pop_front();
            match popped {
                Some(track) => {
                    let progress = Arc::new(PinProgress::new(track.id));
                    st.active = Some(progress.clone());
                    st.revision += 1;
                    let dir = st.dir.clone();
                    Some((track, progress, dir))
                }
                None => {
                    st.running = false;
                    st.active = None;
                    st.revision += 1;
                    let (ok, failed) = (st.batch_ok, st.batch_failed);
                    drop(st);
                    notify(LibraryEvent::PinBatchDone { ok, failed });
                    None
                }
            }
        };
        let Some((track, progress, pinned_dir)) = next else {
            return;
        };

        let cancelled = || progress.cancel.load(Ordering::Acquire);
        let res = download_one(&client, &cache_dir, &pinned_dir, &track, prefer_hq, progress.clone()).await;
        let res = match res {
            Ok(entry) if cancelled() => {
                remove_files(&pinned_dir, entry.track.id);
                Err("Download cancelled".to_string())
            }
            other => other,
        };

        let mut failure = None;
        {
            let mut st = store();
            st.active = None;
            match res {
                Ok(entry) => {
                    st.manifest.upsert(entry);
                    st.batch_ok += 1;
                }
                Err(e) => {
                    if !cancelled() {
                        st.batch_failed += 1;
                        failure = Some(e);
                    }
                }
            }
            st.rebuild_index();
        }
        if let Some((path, bytes)) = save_manifest_bytes() {
            let _ = tokio::task::spawn_blocking(move || write_atomic(&path, &bytes)).await;
        }
        if let Some(error) = failure {
            notify(LibraryEvent::PinFailed {
                title: track.title.clone(),
                error,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::history::test_track;

    fn temp_dir(label: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("motly_offline_{label}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn audio_blob() -> Vec<u8> {
        let mut blob = vec![0u8; 16 * 1024];
        blob[..4].copy_from_slice(b"OggS");
        blob
    }

    #[test]
    fn manifest_upsert_remove_and_json_roundtrip() {
        let mut m = OfflineManifest::default();
        m.upsert(make_entry(&test_track(1), 100, "hq256"));
        m.upsert(make_entry(&test_track(2), 50, "mp3"));
        m.upsert(make_entry(&test_track(1), 120, "hq160"));
        assert_eq!(m.entries.len(), 2);
        assert_eq!(m.entries[0].track.id, 1);
        assert_eq!(m.entries[0].quality, "hq160");
        assert!(m.entries[0].track.track_authorization.is_none());
        assert_eq!(m.total_bytes(), 170);

        let dir = temp_dir("roundtrip");
        write_atomic(&dir.join(MANIFEST_FILE), &m.to_json().unwrap()).unwrap();
        let back = OfflineManifest::load(&dir);
        assert_eq!(back.entries.len(), 2);
        assert_eq!(back.entries[1].track.title, "Track 2");
        assert!(m.remove(2));
        assert!(!m.remove(2));
        assert_eq!(OfflineManifest::load(&dir.join("nope")).entries.len(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reconcile_drops_missing_files_and_reports_strays() {
        let dir = temp_dir("reconcile");
        std::fs::write(dir.join(track_filename(1)), audio_blob()).unwrap();
        std::fs::write(dir.join(quality_filename(1)), "mp3").unwrap();
        std::fs::write(dir.join(track_filename(9)), audio_blob()).unwrap();
        std::fs::write(dir.join(format!("track_5{PART_SUFFIX}")), b"x").unwrap();
        std::fs::write(dir.join("notes.txt"), b"keep").unwrap();

        let mut m = OfflineManifest::default();
        m.upsert(make_entry(&test_track(1), 0, "mp3"));
        m.upsert(make_entry(&test_track(2), 0, "mp3"));
        let mut stray = reconcile(&mut m, &dir);
        stray.sort();

        assert_eq!(m.entries.len(), 1);
        assert_eq!(m.entries[0].bytes, 16 * 1024);
        let names: Vec<String> = stray
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, [format!("track_5{PART_SUFFIX}"), track_filename(9)]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pin_sink_writes_resets_and_commits_valid_audio() {
        let dir = temp_dir("sink");
        let part = dir.join(format!("track_3{PART_SUFFIX}"));
        let progress = Arc::new(PinProgress::new(3));
        let sink = PinSink::create(part.clone(), progress.clone()).unwrap();
        sink.on_start(32 * 1024);
        sink.on_chunk(b"garbage").unwrap();
        sink.on_reset();
        let blob = audio_blob();
        sink.on_chunk(&blob).unwrap();
        assert!((progress.fraction() - 0.5).abs() < 1e-6);
        sink.finish().unwrap();

        let final_path = dir.join(track_filename(3));
        assert_eq!(commit_part(&part, &final_path).unwrap(), blob.len() as u64);
        assert!(!part.exists());

        progress.cancel.store(true, Ordering::Release);
        let sink2 = PinSink::create(dir.join("other.part"), progress).unwrap();
        assert!(sink2.on_chunk(b"more").is_err());

        std::fs::write(&part, b"tiny").unwrap();
        assert!(commit_part(&part, &dir.join("bad.audio")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn store_init_enqueue_like_and_unpin_lifecycle() {
        let dir = temp_dir("store");
        let blob = audio_blob();
        std::fs::write(dir.join(track_filename(11)), &blob).unwrap();
        std::fs::write(dir.join(quality_filename(11)), "hq256").unwrap();
        let mut m = OfflineManifest::default();
        m.upsert(make_entry(&test_track(11), blob.len() as u64, "hq256"));
        write_atomic(&dir.join(MANIFEST_FILE), &m.to_json().unwrap()).unwrap();

        init(dir.clone());
        assert_eq!(super::dir(), dir);
        assert!(is_pinned(11));
        assert_eq!(pin_state(11), PinState::Pinned);
        assert_eq!(stats(), (1, blob.len() as u64));

        apply_like(11, true);
        let (snap, total) = snapshot();
        assert!(snap[0].track.liked);
        assert!(snap[0].pinned_at > 0 || snap[0].bytes == total);

        // Already-pinned track 11 is skipped; track 12 is queued once.
        let (added, start) = enqueue(vec![test_track(11), test_track(12), test_track(12)]);
        assert_eq!(added, 1);
        assert!(start);
        assert_eq!(pin_state(12), PinState::Queued);
        assert_eq!(activity(), (true, 1));

        // Reset running flag since we don't spawn the async worker in this unit test.
        store().running = false;
        assert!(unpin(11));
        assert!(!is_pinned(11));
        assert_eq!(unpin_all(), 0);
        assert_eq!(pin_state(12), PinState::NotPinned);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
