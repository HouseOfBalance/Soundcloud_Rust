//! Library, queue and offline features: session restore, listening history, playlist
//! editing glue types, queue reordering math and pinned offline downloads.
//!
//! UI widgets push [`LibraryUiAction`]s into a UI-thread-local queue that `MotlyApp` drains
//! once per frame, so shared widgets never need extra props or return-struct fields.

pub mod history;
pub mod offline;
pub mod queue_ops;
pub mod session;
pub mod strings;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Instant;

use crate::models::{Playlist, Track};

/// Cached `(queue_tracks_sig, stripped_tracks_arc)` reused across periodic session saves.
pub type CachedSessionQueue = (u64, Arc<Vec<Track>>);

type DeferredWriteFn = Box<dyn FnOnce() -> Option<Vec<u8>> + Send + 'static>;

/// Requests emitted by library widgets (context menus, History page, dialogs, toolbars).
#[derive(Debug)]
pub enum LibraryUiAction {
    PlayNext(Vec<Track>),
    Enqueue(Vec<Track>),
    PlayList { tracks: Vec<Track>, start: usize },
    PlayShuffled(Vec<Track>),
    QueueMove { from: usize, to: usize },
    QueuePlayNext(usize),
    AddToPlaylist(Vec<Track>),
    RemoveFromPlaylist { playlist_id: u64, track_id: u64 },
    NewPlaylist,
    RenamePlaylist(u64),
    DeletePlaylist(u64),
    SetPlaylistLiked { playlist: Box<Playlist>, liked: bool },
    Pin(Vec<Track>),
    PinPlaylist { playlist_id: u64, tracks: Vec<Track>, track_count: usize },
    Unpin(u64),
    UnpinAll,
    ClearHistory,
    RemoveFromHistory(u64),
    ToggleLike { track_id: u64, liked: bool },
    RadioFeedback { track: Box<Track>, more: bool },
    OpenArtist(u64),
    OpenOffline,
}

/// Asynchronous library results delivered through `AppEvent::Library`.
#[derive(Debug)]
pub enum LibraryEvent {
    PinFailed { title: String, error: String },
    PinBatchDone { ok: usize, failed: usize },
    PinTracksFetched(Vec<Track>),
    PlaylistCreated { playlist: Box<Playlist>, added: usize },
    PlaylistRenamed { playlist_id: u64, title: String },
    PlaylistDeleted { playlist_id: u64 },
    PlaylistTracksAdded { playlist_id: u64, tracks: Vec<Track>, track_count: usize },
    PlaylistTrackRemoved { playlist_id: u64, track_id: u64, track_count: usize },
    PlaylistLikeChanged { playlist: Box<Playlist>, liked: bool },
    OperationFailed { error: String, session_mode: bool },
}

/// Modal dialog currently shown by the library layer.
#[derive(Debug, Default)]
pub enum LibraryDialog {
    #[default]
    Closed,
    AddToPlaylist {
        tracks: Vec<Track>,
        new_title: String,
        private: bool,
    },
    CreatePlaylist {
        title: String,
        private: bool,
    },
    RenamePlaylist {
        playlist_id: u64,
        title: String,
    },
    ConfirmDelete {
        playlist_id: u64,
        title: String,
    },
}

impl LibraryDialog {
    pub fn is_open(&self) -> bool {
        !matches!(self, Self::Closed)
    }
}

/// Per-frame context shared with stateless widgets (track rows, playlist toolbars).
#[derive(Debug)]
pub struct UiContext {
    pub user_id: Option<u64>,
    pub user_name: String,
    pub liked_playlists: Vec<u64>,
    /// `(playlist_id, owned_by_me)` while a playlist's track list is being rendered.
    pub row_playlist: Option<(u64, bool)>,
    pub history_rows: bool,
    pub offline_rows: bool,
    pub history_count: usize,
}

thread_local! {
    static UI_ACTIONS: RefCell<Vec<LibraryUiAction>> = const { RefCell::new(Vec::new()) };
    static UI_CTX: RefCell<UiContext> = const {
        RefCell::new(UiContext {
            user_id: None,
            user_name: String::new(),
            liked_playlists: Vec::new(),
            row_playlist: None,
            history_rows: false,
            offline_rows: false,
            history_count: 0,
        })
    };
}

/// Queues a widget request for `MotlyApp` to handle at the end of the frame.
pub fn push_ui_action(action: LibraryUiAction) {
    UI_ACTIONS.with(|q| q.borrow_mut().push(action));
}

/// Drains all pending widget requests.
pub fn take_ui_actions() -> Vec<LibraryUiAction> {
    UI_ACTIONS.with(|q| std::mem::take(&mut *q.borrow_mut()))
}

/// Read access to the shared widget context.
pub fn with_ui_ctx<R>(f: impl FnOnce(&UiContext) -> R) -> R {
    UI_CTX.with(|c| f(&c.borrow()))
}

/// Mutable access to the shared widget context (UI thread only).
pub fn with_ui_ctx_mut<R>(f: impl FnOnce(&mut UiContext) -> R) -> R {
    UI_CTX.with(|c| f(&mut c.borrow_mut()))
}

/// Marks which playlist's rows are being drawn so track context menus can offer removal.
pub fn set_row_playlist(value: Option<(u64, bool)>) {
    with_ui_ctx_mut(|c| c.row_playlist = value);
}

/// True when the signed-in user owns `pl` (by creator id, or by name when the id is unknown).
pub fn playlist_is_owned(pl: &Playlist) -> bool {
    with_ui_ctx(|c| is_owned_by(pl, c.user_id, &c.user_name))
}

/// Ownership rule shared by the UI context and the app glue.
pub fn is_owned_by(pl: &Playlist, user_id: Option<u64>, user_name: &str) -> bool {
    if crate::api::ytmusic::is_synthetic_playlist_id(pl.id) {
        return false;
    }
    match (user_id, pl.creator_id) {
        (Some(uid), Some(cid)) => uid == cid,
        (Some(_), None) => !user_name.is_empty() && pl.creator == user_name,
        _ => false,
    }
}

/// UI-thread state owned by `MotlyApp` for history, session persistence and dialogs.
#[derive(Debug, Default)]
pub struct LibraryState {
    pub session_path: PathBuf,
    pub history_path: PathBuf,
    pub history: history::History,
    pub dialog: LibraryDialog,
    pub offline_entries: Vec<offline::PinnedEntry>,
    pub offline_total_bytes: u64,
    pub offline_rev: u64,
    pub last_recorded_id: Option<u64>,
    pub last_track_id: Option<u64>,
    pub last_pos_secs: f64,
    pub last_saved_pos: f64,
    pub last_playing: bool,
    pub last_queue_sig: u64,
    pub cached_queue: Option<CachedSessionQueue>,
    pub session_dirty_since: Option<Instant>,
    pub seek_target_pos: Option<(f64, Instant)>,
    pub last_periodic_at: f64,
    pub pending_resume: Option<(u64, f64)>,
    pub exit_saved: bool,
    pub history_offline_tab: bool,
}

impl LibraryState {
    /// Resolves `session.json` / `history.json` next to `config.json` and loads history.
    pub fn init_paths(&mut self, cfg_path: &Path) {
        self.session_path = cfg_path.with_file_name("session.json");
        self.history_path = cfg_path.with_file_name("history.json");
        self.history = history::History::load(&self.history_path);
    }
}

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
const PERSIST_WORKER_STACK_BYTES: usize = 256 * 1024;

enum PersistJob {
    Deferred(DeferredWriteFn),
}

impl PersistJob {
    fn resolve(self) -> Option<Vec<u8>> {
        match self {
            Self::Deferred(build) => build(),
        }
    }
}

#[derive(Default)]
struct PersistQueue {
    pending: HashMap<PathBuf, PersistJob>,
    in_flight: usize,
    worker_started: bool,
}

struct PersistHub {
    mu: Mutex<PersistQueue>,
    work_cv: Condvar,
    idle_cv: Condvar,
}

fn persist_hub() -> &'static PersistHub {
    static HUB: OnceLock<PersistHub> = OnceLock::new();
    HUB.get_or_init(|| PersistHub {
        mu: Mutex::new(PersistQueue::default()),
        work_cv: Condvar::new(),
        idle_cv: Condvar::new(),
    })
}

fn execute_persist_job(path: &Path, job: PersistJob) {
    if let Ok(Some(bytes)) =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job.resolve()))
    {
        let _ = write_atomic(path, &bytes);
    }
}

fn persist_worker_loop(hub: &'static PersistHub) {
    let mut guard = hub.mu.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        while guard.pending.is_empty() {
            guard = hub.work_cv.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
        let Some(path) = guard.pending.keys().next().cloned() else {
            continue;
        };
        let Some(job) = guard.pending.remove(&path) else {
            continue;
        };
        guard.in_flight += 1;
        drop(guard);

        execute_persist_job(&path, job);

        guard = hub.mu.lock().unwrap_or_else(|e| e.into_inner());
        guard.in_flight = guard.in_flight.saturating_sub(1);
        if guard.pending.is_empty() && guard.in_flight == 0 {
            hub.idle_cv.notify_all();
        }
    }
}

fn enqueue_persist_job(path: PathBuf, job: PersistJob) {
    if path.as_os_str().is_empty() {
        return;
    }
    let hub = persist_hub();
    let mut guard = hub.mu.lock().unwrap_or_else(|e| e.into_inner());
    guard.pending.insert(path, job);
    if !guard.worker_started {
        let spawned = std::thread::Builder::new()
            .name("motly-persist".to_string())
            .stack_size(PERSIST_WORKER_STACK_BYTES)
            .spawn(move || persist_worker_loop(hub))
            .is_ok();
        if spawned {
            guard.worker_started = true;
        } else {
            let fallback: Vec<(PathBuf, PersistJob)> = guard.pending.drain().collect();
            drop(guard);
            for (p, j) in fallback {
                execute_persist_job(&p, j);
            }
            return;
        }
    }
    hub.work_cv.notify_one();
}

/// Enqueues a deferred builder closure so heavy serialization (or DPAPI encryption) and atomic
/// disk I/O both run off the UI thread on `motly-persist`, coalesced by target `path`.
pub fn enqueue_write_deferred(
    path: PathBuf,
    build: impl FnOnce() -> Option<Vec<u8>> + Send + 'static,
) {
    enqueue_persist_job(path, PersistJob::Deferred(Box::new(build)));
}

/// Blocks until all queued and in-flight background writes (including offline manifest I/O)
/// have been committed to disk. Call on application exit (and in unit tests).
pub fn flush_pending_writes() {
    offline::flush_pending_io();
    let hub = persist_hub();
    let mut guard = hub.mu.lock().unwrap_or_else(|e| e.into_inner());
    if !guard.worker_started {
        let batch: Vec<(PathBuf, PersistJob)> = guard.pending.drain().collect();
        drop(guard);
        for (path, job) in batch {
            execute_persist_job(&path, job);
        }
        return;
    }
    if !guard.pending.is_empty() {
        hub.work_cv.notify_one();
    }
    while !guard.pending.is_empty() || guard.in_flight > 0 {
        guard = hub.idle_cv.wait(guard).unwrap_or_else(|e| e.into_inner());
    }
}

fn clear_readonly_if_needed(path: &Path) {
    if let Ok(meta) = std::fs::metadata(path) {
        let mut perms = meta.permissions();
        if perms.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = std::fs::set_permissions(path, perms);
        }
    }
}

/// Atomically writes `bytes` to `path` (unique `.tmp` + rename) so crashes never corrupt it.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("Create dir failed: {e}"))?;
        }
    }
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("tmp.{}.{seq}", std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|e| format!("Write failed: {e}"))?;
    if std::fs::rename(&tmp, path).is_err() {
        clear_readonly_if_needed(path);
        let _ = std::fs::remove_file(path);
        if let Err(e) = std::fs::rename(&tmp, path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("Commit failed: {e}"));
        }
    }
    Ok(())
}

/// Current UNIX time in seconds.
pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pl(creator_id: Option<u64>, creator: &str) -> Playlist {
        Playlist {
            id: 1,
            title: "P".into(),
            creator: creator.into(),
            creator_id,
            is_album: false,
            artwork_url: None,
            track_count: 0,
            tracks: Vec::new(),
        }
    }

    #[test]
    fn ownership_prefers_ids_and_falls_back_to_username() {
        assert!(is_owned_by(&pl(Some(7), "x"), Some(7), "me"));
        assert!(!is_owned_by(&pl(Some(8), "me"), Some(7), "me"));
        assert!(is_owned_by(&pl(None, "me"), Some(7), "me"));
        assert!(!is_owned_by(&pl(None, ""), Some(7), ""));
        assert!(!is_owned_by(&pl(Some(7), "me"), None, "me"));
        let mut ytm_pl = pl(Some(7), "me");
        ytm_pl.id = crate::api::ytmusic::ytm_playlist_id("PL_synth_test");
        assert!(!is_owned_by(&ytm_pl, Some(7), "me"));
    }

    #[test]
    fn ui_action_queue_drains_in_order() {
        push_ui_action(LibraryUiAction::ClearHistory);
        push_ui_action(LibraryUiAction::Unpin(5));
        let drained = take_ui_actions();
        assert_eq!(drained.len(), 2);
        assert!(matches!(drained[0], LibraryUiAction::ClearHistory));
        assert!(matches!(drained[1], LibraryUiAction::Unpin(5)));
        assert!(take_ui_actions().is_empty());
    }

    #[test]
    fn write_atomic_replaces_existing_and_readonly_file() {
        let dir = std::env::temp_dir().join(format!("motly_lib_atomic_{}", std::process::id()));
        let path = dir.join("state.json");
        write_atomic(&path, b"one").unwrap();
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&path, perms).unwrap();
        write_atomic(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");

        let mut st = LibraryState::default();
        st.init_paths(&dir.join("config.json"));
        assert_eq!(st.session_path, dir.join("session.json"));
        assert_eq!(st.history_path, dir.join("history.json"));
        assert!(!st.dialog.is_open());
        st.dialog = LibraryDialog::CreatePlaylist {
            title: "Mix".into(),
            private: true,
        };
        assert!(st.dialog.is_open());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn coalescing_worker_merges_ten_rapid_enqueues_and_flushes_cleanly() {
        use std::sync::atomic::AtomicUsize;
        use std::sync::mpsc;
        use std::time::Duration;

        let dir = std::env::temp_dir().join(format!(
            "motly_lib_coalesce_{}_{}",
            std::process::id(),
            TMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let gate_path = dir.join("gate.json");
        let deferred_path = dir.join("session.json");

        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();

        // Hold `motly-persist` briefly on a gate job so the 10 rapid enqueues below
        // deterministically land while the worker is occupied.
        enqueue_write_deferred(gate_path.clone(), move || {
            let _ = entered_tx.send(());
            let _ = release_rx.recv_timeout(Duration::from_secs(5));
            Some(b"gate-ok".to_vec())
        });
        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("motly-persist worker must start");

        let build_runs = Arc::new(AtomicUsize::new(0));
        for i in 0..10 {
            let runs = Arc::clone(&build_runs);
            enqueue_write_deferred(deferred_path.clone(), move || {
                runs.fetch_add(1, Ordering::SeqCst);
                Some(format!("deferred-{i}").into_bytes())
            });
        }

        let _ = release_tx.send(());
        flush_pending_writes();

        assert_eq!(
            build_runs.load(Ordering::SeqCst),
            1,
            "10 rapid deferred writes to the same path must coalesce into 1 build+write"
        );
        assert_eq!(std::fs::read(&deferred_path).unwrap(), b"deferred-9");
        assert_eq!(std::fs::read(&gate_path).unwrap(), b"gate-ok");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
