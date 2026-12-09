use std::collections::{HashMap, HashSet};
use std::fs::{self, File, Metadata};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::api::stream::StreamSink;
use crate::models::StreamQuality;

const MIN_AUDIO_SIZE: u64 = 8192;
const AUDIO_SNIFF_LEN: usize = 16;
const WRITE_BUF_CAPACITY: usize = 128 * 1024;
const PLAYBACK_START_FLUSH_THRESHOLD: u64 = 72 * 1024;
const FLUSH_THRESHOLD_BYTES: usize = 16 * 1024;
const STALE_TEMP_FILE_MAX_AGE: Duration = Duration::from_secs(120);
/// Generous read timeout used only during background `spawn_blocking` codec header probing.
pub const PROBE_READ_STALL_LIMIT: Duration = Duration::from_secs(25);
/// Steady-state read timeout on CPAL's real-time audio callback so transient Wi-Fi jitter never
/// returns a false `Ok(0)` EOF, while dead streams unblock WASAPI / Bluetooth HFP in `<= 8s`.
pub const STEADY_READ_STALL_LIMIT: Duration = Duration::from_secs(8);
const DEFAULT_READ_STALL_MS: u64 = 8_000;

const STATE_RUNNING: u8 = 0;
const STATE_DONE: u8 = 1;
const STATE_FAILED: u8 = 2;
const STATE_ABORTED: u8 = 3;

static WAITING_READERS: AtomicUsize = AtomicUsize::new(0);
static STREAM_RETRIES: AtomicU64 = AtomicU64::new(0);
static BUFFER_WAITS: AtomicU64 = AtomicU64::new(0);
static BUFFER_WAIT_MS: AtomicU64 = AtomicU64::new(0);
static LAST_STARTUP_MS: AtomicU64 = AtomicU64::new(0);

#[derive(serde::Serialize)]
pub struct StreamDiagnostics {
    pub hls_retries: u64,
    pub buffer_waits: u64,
    pub buffer_wait_ms: u64,
    pub last_startup_ms: u64,
}

pub fn stream_diagnostics() -> StreamDiagnostics {
    StreamDiagnostics {
        hls_retries: STREAM_RETRIES.load(Ordering::Relaxed),
        buffer_waits: BUFFER_WAITS.load(Ordering::Relaxed),
        buffer_wait_ms: BUFFER_WAIT_MS.load(Ordering::Relaxed),
        last_startup_ms: LAST_STARTUP_MS.load(Ordering::Relaxed),
    }
}

pub fn record_stream_retry() {
    STREAM_RETRIES.fetch_add(1, Ordering::Relaxed);
}

pub fn record_stream_startup(elapsed: Duration) {
    LAST_STARTUP_MS.store(elapsed.as_millis() as u64, Ordering::Relaxed);
}

struct BufferWait(Instant);

impl Drop for BufferWait {
    fn drop(&mut self) {
        let ms = self.0.elapsed().as_millis() as u64;
        if ms >= 50 {
            BUFFER_WAITS.fetch_add(1, Ordering::Relaxed);
            BUFFER_WAIT_MS.fetch_add(ms, Ordering::Relaxed);
        }
    }
}

/// True while one or more streaming readers are awaiting network bytes.
pub fn is_stream_waiting() -> bool {
    WAITING_READERS.load(Ordering::Acquire) > 0
}

struct WaitingGuard;

impl WaitingGuard {
    fn enter() -> Self {
        WAITING_READERS.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for WaitingGuard {
    fn drop(&mut self) {
        WAITING_READERS.fetch_sub(1, Ordering::SeqCst);
    }
}

pub fn is_valid_audio(prefix: &[u8], total_size: u64) -> bool {
    total_size >= MIN_AUDIO_SIZE
        && (prefix.starts_with(b"ID3")
            || (prefix.len() >= 2 && prefix[0] == 0xff && prefix[1] & 0xe0 == 0xe0)
            || prefix.get(4..8) == Some(b"ftyp")
            || prefix.starts_with(b"OggS")
            || prefix.starts_with(b"RIFF")
            || prefix.starts_with(b"fLaC")
            || prefix.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]))
}

pub fn track_filename(track_id: u64) -> String {
    format!("track_{track_id}.audio")
}

/// Directory holding user-pinned offline tracks. It is a sibling of the LRU audio cache
/// (`.../cache/offline` next to `.../cache/audio`) so `enforce_limit` / `clear` never touch it.
pub fn pinned_dir_for(cache_dir: &Path) -> PathBuf {
    match cache_dir.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join("offline"),
        _ => cache_dir.join("offline"),
    }
}

/// Sidecar file name storing the stream quality label of a cached / pinned track.
pub fn quality_filename(track_id: u64) -> String {
    format!("track_{track_id}.q")
}

pub fn quality_label(quality: StreamQuality) -> &'static str {
    match quality {
        StreamQuality::Hq256 => "hq256",
        StreamQuality::Hq160 => "hq160",
        StreamQuality::SqMp3 => "mp3",
        StreamQuality::SqOpus => "opus",
        StreamQuality::Standard => "sq",
        StreamQuality::Preview => "preview",
    }
}

/// Parses a quality sidecar label (unknown labels map to `Standard`, like the cache always did).
pub fn parse_quality_label(label: &str) -> StreamQuality {
    match label.trim() {
        "hq256" => StreamQuality::Hq256,
        "hq160" => StreamQuality::Hq160,
        "mp3" => StreamQuality::SqMp3,
        "opus" => StreamQuality::SqOpus,
        _ => StreamQuality::Standard,
    }
}

fn is_audio_file(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()) == Some("audio")
}

fn is_temp_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.ends_with(".part") || n.ends_with(".tmp"))
}

fn parse_track_id(path: &Path) -> Option<u64> {
    let stem = path.file_stem()?.to_str()?;
    stem.strip_prefix("track_")?.parse::<u64>().ok()
}

fn modified_ns(meta: &Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

// Rejects legacy v2.2.0/v2.3.0 fMP4 cache files that still retain per-segment styp/sidx boxes.
fn has_poisoned_fmp4_segment_index(file: &mut File, file_len: u64, head: &[u8]) -> bool {
    if head.get(4..8) != Some(b"ftyp") {
        return false;
    }
    let mut pos = 0u64;
    for _ in 0..8 {
        if pos.saturating_add(8) > file_len {
            break;
        }
        let mut hdr = [0u8; 16];
        let avail = if let Some(rest) = usize::try_from(pos).ok().and_then(|p| head.get(p..)) {
            let copy_len = rest.len().min(16);
            hdr[..copy_len].copy_from_slice(&rest[..copy_len]);
            copy_len
        } else {
            if file.seek(SeekFrom::Start(pos)).is_err() {
                return false;
            }
            file.read(&mut hdr).unwrap_or(0)
        };
        if avail < 8 {
            break;
        }
        let raw_size = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
        let typ = [hdr[4], hdr[5], hdr[6], hdr[7]];
        if matches!(&typ, b"styp" | b"sidx") {
            return true;
        }
        if matches!(&typ, b"moof" | b"mdat") {
            return false;
        }
        let box_len = match raw_size {
            0 => return false,
            1 => {
                let full_hdr = if avail >= 16 {
                    hdr
                } else {
                    if file.seek(SeekFrom::Start(pos)).is_err() {
                        return false;
                    }
                    let mut b16 = [0u8; 16];
                    if file.read_exact(&mut b16).is_err() {
                        return false;
                    }
                    b16
                };
                let large = u64::from_be_bytes([
                    full_hdr[8],
                    full_hdr[9],
                    full_hdr[10],
                    full_hdr[11],
                    full_hdr[12],
                    full_hdr[13],
                    full_hdr[14],
                    full_hdr[15],
                ]);
                if large < 16 {
                    return false;
                }
                large
            }
            n if n >= 8 => u64::from(n),
            _ => return false,
        };
        let Some(next_pos) = pos.checked_add(box_len) else {
            return false;
        };
        if next_pos > file_len {
            return false;
        }
        pos = next_pos;
    }
    false
}

pub fn is_valid_cached_file(path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let Ok(meta) = file.metadata() else {
        return false;
    };
    if !meta.is_file() || meta.len() < MIN_AUDIO_SIZE {
        return false;
    }
    let mut sniff = [0u8; 2048];
    let n = file.read(&mut sniff).unwrap_or(0);
    is_valid_audio(&sniff[..n.min(AUDIO_SNIFF_LEN)], meta.len())
        && !has_poisoned_fmp4_segment_index(&mut file, meta.len(), &sniff[..n])
}

struct SinkWriterState {
    writer: Option<BufWriter<File>>,
    attached_reader: bool,
    extractor_readers: usize,
    unflushed_bytes: usize,
    total_flushed: u64,
    sniff: Vec<u8>,
}

/// Shared state for an in-flight streaming download so playback can start immediately
/// from the `.part` file as bytes arrive.
pub struct LiveDownload {
    pub part_path: PathBuf,
    written: AtomicU64,
    total: AtomicU64,
    state: AtomicU8,
    start_offset_ms: AtomicU64,
    resolved_duration_ms: AtomicU64,
    read_timeout_ms: AtomicU64,
    complete_from_zero: AtomicBool,
    is_preview: AtomicBool,
    sink_writer: Mutex<Option<Weak<Mutex<SinkWriterState>>>>,
    lock: Mutex<()>,
    cv: Condvar,
    cancel: tokio::sync::Notify,
    #[cfg(test)]
    notify_count: AtomicUsize,
}

impl LiveDownload {
    pub fn written(&self) -> u64 {
        self.written.load(Ordering::Acquire)
    }

    pub fn set_read_timeout(&self, max_wait: Duration) {
        let ms = u64::try_from(max_wait.as_millis())
            .unwrap_or(u64::MAX)
            .max(50);
        self.read_timeout_ms.store(ms, Ordering::Release);
    }

    pub fn read_timeout(&self) -> Duration {
        Duration::from_millis(self.read_timeout_ms.load(Ordering::Acquire))
    }

    pub fn total(&self) -> u64 {
        self.total.load(Ordering::Acquire)
    }

    pub fn start_offset_secs(&self) -> f64 {
        self.start_offset_ms.load(Ordering::Acquire) as f64 / 1000.0
    }

    pub fn set_resolved_duration(&self, secs: f64) {
        if secs.is_finite() && secs > 0.0 {
            let ms = (secs * 1000.0).round() as u64;
            self.resolved_duration_ms.fetch_max(ms, Ordering::AcqRel);
        }
    }

    pub fn resolved_duration_secs(&self) -> Option<f64> {
        let ms = self.resolved_duration_ms.load(Ordering::Acquire);
        (ms > 0).then_some(ms as f64 / 1000.0)
    }

    pub fn is_preview(&self) -> bool {
        self.is_preview.load(Ordering::Acquire)
    }

    /// Switches this live download into 30-second preview mode, replacing any prior full-track duration hint.
    pub fn set_preview_mode(&self, preview_secs: f64) {
        self.is_preview.store(true, Ordering::Release);
        let secs = if preview_secs.is_finite() && preview_secs > 1.0 {
            preview_secs
        } else {
            30.0
        };
        let ms = (secs * 1000.0).round() as u64;
        self.resolved_duration_ms.store(ms, Ordering::Release);
    }

    pub fn set_stream_origin(&self, start_secs: f64, complete_from_zero: bool) {
        let ms = if start_secs.is_finite() && start_secs > 0.0 {
            (start_secs * 1000.0).round() as u64
        } else {
            0
        };
        self.start_offset_ms.store(ms, Ordering::Release);
        self.complete_from_zero
            .store(complete_from_zero, Ordering::Release);
    }

    pub fn is_running(&self) -> bool {
        self.state.load(Ordering::Acquire) == STATE_RUNNING
    }

    pub fn is_aborted(&self) -> bool {
        self.state.load(Ordering::Acquire) == STATE_ABORTED
    }

    pub fn has_playable_data(&self) -> bool {
        matches!(self.state.load(Ordering::Acquire), STATE_RUNNING | STATE_DONE)
    }

    pub async fn cancelled(&self) {
        let notified = self.cancel.notified();
        if !self.is_aborted() {
            notified.await;
        }
    }

    /// Aborts the download immediately so any waiting `GrowingReader` wakes up in 0 ms.
    pub fn abort(&self) {
        self.state.store(STATE_ABORTED, Ordering::SeqCst);
        self.cancel.notify_waiters();
        self.wake();
    }

    pub fn set_total(&self, total: u64) {
        self.total.store(total, Ordering::Release);
    }

    pub fn add_written(&self, n: u64) {
        if n == 0 {
            return;
        }
        self.written.fetch_add(n, Ordering::SeqCst);
        if WAITING_READERS.load(Ordering::SeqCst) > 0 {
            self.wake();
        }
    }

    pub fn reset(&self) {
        self.written.store(0, Ordering::SeqCst);
        if WAITING_READERS.load(Ordering::SeqCst) > 0 {
            self.wake();
        }
    }

    pub fn mark_finished(&self, ok: bool) {
        if ok && self.is_running() {
            let _ = self.flush_pending();
        }
        let _ = self.state.compare_exchange(
            STATE_RUNNING,
            if ok { STATE_DONE } else { STATE_FAILED },
            Ordering::SeqCst,
            Ordering::Acquire,
        );
        self.wake();
    }

    fn attach_writer(&self, writer: Weak<Mutex<SinkWriterState>>) {
        *self.sink_writer.lock().unwrap_or_else(|e| e.into_inner()) = Some(writer);
    }

    fn flush_pending(&self) -> io::Result<()> {
        let weak = self
            .sink_writer
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let Some(arc) = weak.and_then(|w| w.upgrade()) else {
            return Ok(());
        };
        let delta = {
            let mut guard = arc.lock().unwrap_or_else(|e| e.into_inner());
            if guard.unflushed_bytes == 0 {
                return Ok(());
            }
            if let Some(w) = guard.writer.as_mut() {
                w.flush()?;
                let d = guard.unflushed_bytes as u64;
                guard.unflushed_bytes = 0;
                guard.total_flushed += d;
                d
            } else {
                0
            }
        };
        if delta > 0 {
            self.add_written(delta);
        }
        Ok(())
    }

    fn wake(&self) {
        #[cfg(test)]
        self.notify_count.fetch_add(1, Ordering::Relaxed);
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.cv.notify_all();
    }

    #[cfg(test)]
    fn notify_count(&self) -> usize {
        self.notify_count.load(Ordering::Relaxed)
    }
}

pub struct LiveGuard {
    track_id: u64,
    pub live: Arc<LiveDownload>,
    completed: bool,
}

impl LiveGuard {
    pub fn complete(mut self) {
        self.completed = true;
    }
}

impl Drop for LiveGuard {
    fn drop(&mut self) {
        self.live.mark_finished(self.completed);
        let mut map = live_registry().lock().unwrap_or_else(|e| e.into_inner());
        if map
            .get(&self.track_id)
            .is_some_and(|l| Arc::ptr_eq(l, &self.live))
        {
            map.remove(&self.track_id);
        }
    }
}

fn live_registry() -> &'static Mutex<HashMap<u64, Arc<LiveDownload>>> {
    static MAP: OnceLock<Mutex<HashMap<u64, Arc<LiveDownload>>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn active_live_parts() -> HashSet<PathBuf> {
    live_registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .map(|l| l.part_path.clone())
        .collect()
}

pub fn get_live(track_id: u64) -> Option<Arc<LiveDownload>> {
    live_registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&track_id)
        .cloned()
}

pub fn register_live(track_id: u64, part_path: PathBuf) -> LiveGuard {
    let live = Arc::new(LiveDownload {
        part_path,
        written: AtomicU64::new(0),
        total: AtomicU64::new(0),
        state: AtomicU8::new(STATE_RUNNING),
        start_offset_ms: AtomicU64::new(0),
        resolved_duration_ms: AtomicU64::new(0),
        read_timeout_ms: AtomicU64::new(DEFAULT_READ_STALL_MS),
        complete_from_zero: AtomicBool::new(true),
        is_preview: AtomicBool::new(false),
        sink_writer: Mutex::new(None),
        lock: Mutex::new(()),
        cv: Condvar::new(),
        cancel: tokio::sync::Notify::new(),
        #[cfg(test)]
        notify_count: AtomicUsize::new(0),
    });
    live_registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(track_id, live.clone());
    LiveGuard {
        track_id,
        live,
        completed: false,
    }
}

/// Blocking `Read + Seek` reader over a `.part` file while a background task is writing to it.
pub struct GrowingReader {
    file: File,
    pos: u64,
    cursor_pos: u64,
    live: Arc<LiveDownload>,
    prefix_writer: Option<Weak<Mutex<SinkWriterState>>>,
    #[cfg(test)]
    seek_syscalls: usize,
}

impl GrowingReader {
    /// Opens the same validated, reset-protected prefix as the desktop decoder.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))] // Android JNI entry point
    pub fn open_playable_prefix(live: Arc<LiveDownload>) -> Option<Self> {
        let writer = live.sink_writer.lock().ok()?.as_ref()?.upgrade()?;
        let mut state = writer.lock().ok()?;
        if state.writer.is_none() || !live.is_running() || live.is_preview()
            || state.total_flushed < PLAYBACK_START_FLUSH_THRESHOLD
            || !is_valid_audio(&state.sniff, state.total_flushed)
        {
            return None;
        }
        let mut reader = Self::open(live).ok()?;
        state.extractor_readers += 1;
        reader.prefix_writer = Some(Arc::downgrade(&writer));
        Some(reader)
    }

    /// Offset-based native extractors can request the size before the HLS length is known.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub fn stream_size(&self) -> Option<u64> {
        if self.live.is_running() {
            Some(self.live.total()).filter(|n| *n > 0)
        } else {
            self.live.has_playable_data().then(|| self.live.written())
        }
    }

    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub fn read_at(&mut self, position: u64, bytes: &mut [u8]) -> io::Result<usize> {
        if position != self.pos {
            self.seek(SeekFrom::Start(position))?;
        }
        self.read(bytes)
    }

    pub fn open(live: Arc<LiveDownload>) -> io::Result<Self> {
        let file = File::open(&live.part_path)?;
        Ok(Self {
            file,
            pos: 0,
            cursor_pos: 0,
            live,
            prefix_writer: None,
            #[cfg(test)]
            seek_syscalls: 0,
        })
    }

    #[cfg(test)]
    fn seek_count(&self) -> usize {
        self.seek_syscalls
    }

    fn wait_for(&self, want: u64) -> io::Result<u64> {
        let started = Instant::now();
        let mut buffer_wait = None;
        loop {
            let have = self.live.written();
            let state = self.live.state.load(Ordering::Acquire);
            if state == STATE_ABORTED {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "stream aborted",
                ));
            }
            if have >= want {
                return Ok(have);
            }
            match state {
                STATE_DONE => return Ok(have),
                STATE_FAILED => {
                    return Err(io::Error::other("stream download failed"));
                }
                _ => {}
            }
            // Slow path only: before blocking on Condvar, flush any <16 KB tail sitting in BufWriter.
            let _ = self.live.flush_pending();
            let have = self.live.written();
            if have >= want {
                return Ok(have);
            }
            let stall_limit = self.live.read_timeout();
            if started.elapsed() >= stall_limit {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "stream stalled"));
            }
            let _waiting = WaitingGuard::enter();
            let guard = self.live.lock.lock().unwrap_or_else(|e| e.into_inner());
            let have = self.live.written();
            let state = self.live.state.load(Ordering::Acquire);
            if state == STATE_ABORTED {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "stream aborted",
                ));
            }
            if have >= want || state == STATE_DONE {
                return Ok(have);
            }
            if state == STATE_FAILED {
                return Err(io::Error::other("stream download failed"));
            }
            if stall_limit == STEADY_READ_STALL_LIMIT {
                buffer_wait.get_or_insert_with(|| BufferWait(Instant::now()));
            }
            let wait_slice = stall_limit
                .saturating_sub(started.elapsed())
                .min(Duration::from_millis(80))
                .max(Duration::from_millis(5));
            let _ = self
                .live
                .cv
                .wait_timeout(guard, wait_slice)
                .unwrap_or_else(|e| e.into_inner());
        }
    }
}

impl Drop for GrowingReader {
    fn drop(&mut self) {
        if let Some(writer) = self.prefix_writer.take().and_then(|w| w.upgrade()) {
            let mut state = writer.lock().unwrap_or_else(|e| e.into_inner());
            state.extractor_readers -= 1;
        }
    }
}

impl Read for GrowingReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let have = self.wait_for(self.pos + 1)?;
        if have <= self.pos {
            return Ok(0);
        }
        let max_read = (have - self.pos).min(buf.len() as u64) as usize;
        if self.cursor_pos != self.pos {
            self.file.seek(SeekFrom::Start(self.pos))?;
            self.cursor_pos = self.pos;
            #[cfg(test)]
            {
                self.seek_syscalls += 1;
            }
        }
        let n = match self.file.read(&mut buf[..max_read]) {
            Ok(n) => n,
            Err(e) => {
                self.cursor_pos = u64::MAX;
                return Err(e);
            }
        };
        self.pos += n as u64;
        self.cursor_pos += n as u64;
        Ok(n)
    }
}

impl Seek for GrowingReader {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        if self.live.is_aborted() {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "stream aborted"));
        }
        let target = match to {
            SeekFrom::Start(p) => p as i64,
            SeekFrom::Current(delta) => self.pos as i64 + delta,
            SeekFrom::End(delta) => {
                // Never block up to 25s waiting for u64::MAX on an unknown-length HLS stream.
                let total = self.live.total();
                let known = if total > 0 {
                    total
                } else if !self.live.is_running() {
                    self.live.written()
                } else {
                    return Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        "live stream length unknown",
                    ));
                };
                known as i64 + delta
            }
        };
        if target < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "seek before start of stream",
            ));
        }
        let target_u64 = target as u64;
        if self.live.is_running() && target_u64 > self.live.written().saturating_add(64 * 1024) {
            let _ = self.live.flush_pending();
            if self.live.is_running() && target_u64 > self.live.written().saturating_add(64 * 1024)
            {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "seek target beyond buffered prefix",
                ));
            }
        }
        self.pos = target_u64;
        Ok(self.pos)
    }
}

/// Streams HTTP audio chunks into a buffered writer on disk, flushing eagerly every 16 KB,
/// upon crossing the 72 KB playback start threshold, or immediately when a reader is waiting.
pub struct DiskStreamSink {
    part_path: PathBuf,
    writer: Arc<Mutex<SinkWriterState>>,
    live: Arc<LiveDownload>,
    written_bytes: AtomicU64,
}

impl DiskStreamSink {
    pub fn create(part_path: PathBuf, live: Arc<LiveDownload>) -> Result<Self, String> {
        if let Some(parent) = part_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create cache dir: {e}"))?;
        }
        let file = File::create(&part_path)
            .map_err(|e| format!("Failed to create part file: {e}"))?;
        let writer = Arc::new(Mutex::new(SinkWriterState {
            writer: Some(BufWriter::with_capacity(WRITE_BUF_CAPACITY, file)),
            attached_reader: false,
            extractor_readers: 0,
            unflushed_bytes: 0,
            total_flushed: 0,
            sniff: Vec::with_capacity(AUDIO_SNIFF_LEN),
        }));
        live.attach_writer(Arc::downgrade(&writer));
        Ok(Self {
            part_path,
            writer,
            live,
            written_bytes: AtomicU64::new(0),
        })
    }

    pub fn open_prefix(&self, minimum_bytes: u64, allow_preview: bool) -> Option<GrowingReader> {
        let mut writer = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        if writer.writer.is_none()
            || writer.total_flushed < minimum_bytes
            || (!allow_preview && self.live.is_preview())
            || !self.live.is_running()
        {
            return None;
        }
        let reader = GrowingReader::open(self.live.clone()).ok()?;
        writer.attached_reader = true;
        Some(reader)
    }

    pub fn release_prefix(&self) {
        self.writer.lock().unwrap_or_else(|e| e.into_inner()).attached_reader = false;
    }

    pub fn finalize_to(&self, final_path: &Path) -> Result<(), String> {
        let flushed_delta = {
            let mut guard = self.writer.lock().unwrap_or_else(|e| e.into_inner());
            let mut delta = 0u64;
            if let Some(mut w) = guard.writer.take() {
                w.flush()
                    .map_err(|e| format!("Flush before finalize failed: {e}"))?;
                delta = guard.unflushed_bytes as u64;
                guard.unflushed_bytes = 0;
                guard.total_flushed += delta;
            }
            delta
        };
        if flushed_delta > 0 {
            self.live.add_written(flushed_delta);
        }
        if self.live.is_aborted() {
            let _ = fs::remove_file(&self.part_path);
            return Err("Stream aborted before finalize".to_string());
        }
        let size = self.written_bytes.load(Ordering::Acquire);
        let valid = {
            let guard = self.writer.lock().unwrap_or_else(|e| e.into_inner());
            is_valid_audio(&guard.sniff, size)
        };
        if !valid {
            let _ = fs::remove_file(&self.part_path);
            return Err("Downloaded payload is not valid audio".to_string());
        }

        let cache_state = final_path.parent().and_then(lookup_cache_state);
        let track_id = parse_track_id(final_path);

        if is_valid_cached_file(final_path) {
            let _ = fs::remove_file(&self.part_path);
            if let (Some(st), Some(id)) = (&cache_state, track_id) {
                st.touch_last_used(id);
            }
            return Ok(());
        }

        let prev_audio_size = if is_audio_file(final_path) {
            fs::metadata(final_path)
                .ok()
                .filter(|m| m.is_file())
                .map(|m| m.len())
        } else {
            None
        };

        if fs::rename(&self.part_path, final_path).is_err() {
            // On Windows an open reader can prevent moving the original file. Stage
            // the copy so a cache hit never observes the destination mid-copy.
            let staging = self.part_path.with_extension("commit.part");
            let commit = fs::copy(&self.part_path, &staging).and_then(|_| {
                if self.live.is_aborted() {
                    return Err(io::Error::new(io::ErrorKind::Interrupted, "Stream aborted"));
                }
                fs::rename(&staging, final_path)
            });
            if let Err(err) = commit {
                let _ = fs::remove_file(&staging);
                return Err(format!("Failed to commit cached track: {err}"));
            }
            let _ = fs::remove_file(&self.part_path);
        }
        if let Some(st) = cache_state {
            if is_audio_file(final_path) {
                st.record_committed(track_id, size, prev_audio_size);
            } else if let Some(id) = track_id {
                st.touch_last_used(id);
            }
        }
        Ok(())
    }
}

impl StreamSink for DiskStreamSink {
    fn on_start(&self, total_bytes: u64) {
        self.live.set_total(total_bytes);
    }

    fn on_stream_origin(&self, start_secs: f64, complete_from_zero: bool) {
        self.live.set_stream_origin(start_secs, complete_from_zero);
    }

    fn on_resolved_duration(&self, duration_secs: f64) {
        self.live.set_resolved_duration(duration_secs);
    }

    fn on_preview_mode(&self, duration_secs: f64) {
        self.live.set_preview_mode(duration_secs);
    }

    fn on_reset(&self) -> Result<(), String> {
        let mut guard = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        if guard.attached_reader || guard.extractor_readers != 0 || self.live.is_aborted() {
            return Err("Cannot replace audio during playback or after cancellation".to_string());
        }
        if let Some(writer) = guard.writer.take() {
            // Discard unflushed bytes from the rejected rendition before truncation.
            drop(writer.into_parts());
        }
        let file = File::create(&self.part_path).map_err(|e| format!("Reset stream failed: {e}"))?;
        guard.writer = Some(BufWriter::with_capacity(WRITE_BUF_CAPACITY, file));
        guard.unflushed_bytes = 0;
        guard.total_flushed = 0;
        guard.sniff.clear();
        self.written_bytes.store(0, Ordering::Release);
        self.live.reset();
        Ok(())
    }

    fn on_chunk(&self, bytes: &[u8]) -> Result<(), String> {
        if self.live.is_aborted() {
            return Err("Stream aborted".to_string());
        }
        if bytes.is_empty() {
            return Ok(());
        }
        let flushed_delta = {
            let mut guard = self.writer.lock().unwrap_or_else(|e| e.into_inner());
            let state = &mut *guard;
            if state.sniff.len() < AUDIO_SNIFF_LEN {
                let take = (AUDIO_SNIFF_LEN - state.sniff.len()).min(bytes.len());
                state.sniff.extend_from_slice(&bytes[..take]);
            }
            let writer = state
                .writer
                .as_mut()
                .ok_or_else(|| "Stream writer already closed".to_string())?;
            writer
                .write_all(bytes)
                .map_err(|e| format!("Disk cache write failed: {e}"))?;
            state.unflushed_bytes += bytes.len();

            let total_with_buf = state
                .total_flushed
                .saturating_add(state.unflushed_bytes as u64);
            let crossed_playback_threshold = state.total_flushed < PLAYBACK_START_FLUSH_THRESHOLD
                && total_with_buf >= PLAYBACK_START_FLUSH_THRESHOLD;
            let should_flush = state.unflushed_bytes >= FLUSH_THRESHOLD_BYTES
                || crossed_playback_threshold
                || is_stream_waiting();

            if should_flush {
                writer
                    .flush()
                    .map_err(|e| format!("Disk cache flush failed: {e}"))?;
                let delta = state.unflushed_bytes as u64;
                state.unflushed_bytes = 0;
                state.total_flushed += delta;
                delta
            } else {
                0
            }
        };
        self.written_bytes
            .fetch_add(bytes.len() as u64, Ordering::AcqRel);
        if flushed_delta > 0 {
            self.live.add_written(flushed_delta);
        }
        Ok(())
    }
}

fn atomic_saturating_sub_u64(atom: &AtomicU64, sub: u64) {
    let mut cur = atom.load(Ordering::Relaxed);
    loop {
        let next = cur.saturating_sub(sub);
        match atom.compare_exchange_weak(cur, next, Ordering::AcqRel, Ordering::Relaxed) {
            Ok(_) => break,
            Err(actual) => cur = actual,
        }
    }
}

fn atomic_saturating_sub_usize(atom: &AtomicUsize, sub: usize) {
    let mut cur = atom.load(Ordering::Relaxed);
    loop {
        let next = cur.saturating_sub(sub);
        match atom.compare_exchange_weak(cur, next, Ordering::AcqRel, Ordering::Relaxed) {
            Ok(_) => break,
            Err(actual) => cur = actual,
        }
    }
}

struct CacheState {
    dir: PathBuf,
    total_bytes: AtomicU64,
    track_count: AtomicUsize,
    initialized: AtomicBool,
    seeding: AtomicBool,
    last_used: Mutex<HashMap<u64, u64>>,
    clock_ns: AtomicU64,
}

impl CacheState {
    fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            total_bytes: AtomicU64::new(0),
            track_count: AtomicUsize::new(0),
            initialized: AtomicBool::new(false),
            seeding: AtomicBool::new(false),
            last_used: Mutex::new(HashMap::new()),
            clock_ns: AtomicU64::new(0),
        }
    }

    fn next_stamp_ns(&self) -> u64 {
        let wall_ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
            .unwrap_or(0);
        let mut prev = self.clock_ns.load(Ordering::Relaxed);
        loop {
            let next = wall_ns.max(prev).saturating_add(1);
            match self.clock_ns.compare_exchange_weak(
                prev,
                next,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => return next,
                Err(actual) => prev = actual,
            }
        }
    }

    fn touch_last_used(&self, track_id: u64) {
        let stamp = self.next_stamp_ns();
        self.last_used
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(track_id, stamp);
    }

    fn remove_last_used(&self, track_id: u64) {
        self.last_used
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&track_id);
    }

    fn set_stats(&self, bytes: u64, count: usize) {
        self.total_bytes.store(bytes, Ordering::Release);
        self.track_count.store(count, Ordering::Release);
        self.initialized.store(true, Ordering::Release);
    }

    fn record_committed(&self, track_id: Option<u64>, size: u64, prev_audio_size: Option<u64>) {
        if let Some(id) = track_id {
            self.touch_last_used(id);
        }
        if self.initialized.load(Ordering::Acquire) {
            match prev_audio_size {
                Some(old) => {
                    if size >= old {
                        self.total_bytes.fetch_add(size - old, Ordering::AcqRel);
                    } else {
                        atomic_saturating_sub_u64(&self.total_bytes, old - size);
                    }
                }
                None => {
                    self.total_bytes.fetch_add(size, Ordering::AcqRel);
                    self.track_count.fetch_add(1, Ordering::AcqRel);
                }
            }
        }
    }

    fn sub_file(&self, size: u64) {
        if self.initialized.load(Ordering::Acquire) {
            atomic_saturating_sub_u64(&self.total_bytes, size);
            atomic_saturating_sub_usize(&self.track_count, 1);
        }
    }

    fn seed_from_disk(&self, sweep_temps: bool) {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            self.set_stats(0, 0);
            return;
        };
        let active_parts = if sweep_temps {
            active_live_parts()
        } else {
            HashSet::new()
        };
        let mut total_bytes = 0u64;
        let mut count = 0usize;
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            if is_audio_file(&path) {
                total_bytes = total_bytes.saturating_add(meta.len());
                count += 1;
            } else if sweep_temps && is_temp_file(&path) && !active_parts.contains(&path) {
                let _ = fs::remove_file(&path);
            }
        }
        self.set_stats(total_bytes, count);
    }
}

fn cache_registry() -> &'static Mutex<HashMap<PathBuf, Weak<CacheState>>> {
    static REGISTRY: OnceLock<Mutex<HashMap<PathBuf, Weak<CacheState>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lookup_cache_state(dir: &Path) -> Option<Arc<CacheState>> {
    cache_registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(dir)
        .and_then(Weak::upgrade)
}

fn spawn_seed(state: &Arc<CacheState>) {
    if state
        .seeding
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let st = Arc::clone(state);
    let task = move || {
        if !st.initialized.load(Ordering::Acquire) {
            st.seed_from_disk(false);
        }
        st.seeding.store(false, Ordering::Release);
    };
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn_blocking(task);
    } else {
        let _ = std::thread::Builder::new()
            .name("audio-cache-seed".into())
            .spawn(task);
    }
}

#[derive(Clone)]
pub struct AudioCache {
    pub dir: PathBuf,
    /// Pinned offline tracks (never LRU-evicted); checked before the LRU cache on playback.
    pub pinned_dir: PathBuf,
    inner: Arc<CacheState>,
}

impl AudioCache {
    pub fn new(dir: PathBuf) -> Self {
        let proj = directories::ProjectDirs::from("com", "MotlySCL", "MotlySCL");
        let temp_root = std::env::temp_dir();
        let dir = crate::config::resolve_writable_cache_dir_with(
            &dir,
            proj.as_ref().map(|p| p.cache_dir()),
            &temp_root,
        );
        let pinned_dir = pinned_dir_for(&dir);
        let inner = {
            let mut reg = cache_registry().lock().unwrap_or_else(|e| e.into_inner());
            reg.retain(|_, v| v.strong_count() > 0);
            if let Some(existing) = reg.get(&dir).and_then(Weak::upgrade) {
                existing
            } else {
                let state = Arc::new(CacheState::new(dir.clone()));
                reg.insert(dir.clone(), Arc::downgrade(&state));
                state
            }
        };
        let cache = Self {
            dir,
            pinned_dir,
            inner,
        };
        cache.sweep_temp_files();
        cache
    }

    /// Path of a pinned offline copy of `track_id` (may not exist).
    pub fn pinned_track_path(&self, track_id: u64) -> PathBuf {
        self.pinned_dir.join(track_filename(track_id))
    }

    pub fn track_path(&self, track_id: u64) -> PathBuf {
        self.dir.join(track_filename(track_id))
    }

    pub fn part_path(&self, track_id: u64, generation: u64) -> PathBuf {
        self.dir.join(format!("track_{track_id}.{generation}.part"))
    }

    pub fn seek_part_path(&self, track_id: u64, generation: u64) -> PathBuf {
        self.dir
            .join(format!("track_{track_id}.seek.{generation}.part"))
    }

    pub fn quality_path(&self, track_id: u64) -> PathBuf {
        self.dir.join(quality_filename(track_id))
    }

    pub fn write_quality(&self, track_id: u64, quality: StreamQuality) {
        let _ = fs::write(self.quality_path(track_id), quality_label(quality));
    }

    pub fn read_quality(&self, track_id: u64) -> StreamQuality {
        // A pinned offline copy wins over the LRU cache, so report its quality first.
        let pinned_q = self.pinned_dir.join(quality_filename(track_id));
        let raw = if self.pinned_track_path(track_id).exists() {
            fs::read_to_string(&pinned_q)
                .or_else(|_| fs::read_to_string(self.quality_path(track_id)))
                .ok()
        } else {
            fs::read_to_string(self.quality_path(track_id)).ok()
        };
        raw.as_deref()
            .map(parse_quality_label)
            .unwrap_or(StreamQuality::Standard)
    }

    pub fn resolve_valid_cached(&self, track_id: u64) -> Option<PathBuf> {
        // Pinned offline downloads play straight from disk without any network access.
        let pinned = self.pinned_track_path(track_id);
        if is_valid_cached_file(&pinned) {
            return Some(pinned);
        }
        if fs::metadata(&pinned).is_ok_and(|m| m.is_file()) {
            self.purge_corrupt_file(&pinned, track_id);
        }
        let path = self.track_path(track_id);
        if is_valid_cached_file(&path) {
            self.inner.touch_last_used(track_id);
            return Some(path);
        }
        if fs::metadata(&path).is_ok_and(|m| m.is_file()) {
            self.purge_corrupt_file(&path, track_id);
        }
        None
    }

    /// Removes a corrupt or poisoned cached/pinned audio file along with its `.q` sidecar,
    /// unpins it from the offline manifest if pinned, and synchronizes `CacheState` stats.
    pub fn purge_corrupt_file(&self, path: &Path, track_id: u64) {
        let is_pinned = path.starts_with(&self.pinned_dir);
        let dead_size = if !is_pinned && is_audio_file(path) {
            fs::metadata(path).ok().filter(|m| m.is_file()).map(|m| m.len())
        } else {
            None
        };
        let removed = fs::remove_file(path).is_ok();
        let _ = fs::remove_file(path.with_extension("q"));
        if is_pinned {
            let _ = fs::remove_file(self.pinned_dir.join(quality_filename(track_id)));
            let _ = crate::library::offline::unpin(track_id);
        } else {
            let _ = fs::remove_file(self.quality_path(track_id));
            if removed {
                if let Some(sz) = dead_size {
                    self.inner.sub_file(sz);
                }
                self.inner.remove_last_used(track_id);
            } else if path.exists() {
                self.inner.seed_from_disk(false);
            }
        }
    }

    pub fn sweep_temp_files(&self) {
        self.inner.seed_from_disk(true);
    }

    /// Enforces a strict disk LRU ceiling in megabytes, never deleting the protected track.
    pub fn enforce_limit(&self, limit_mb: u64, protected_track_id: Option<u64>) {
        match protected_track_id {
            Some(id) => self.enforce_limit_preserving(limit_mb, &[id]),
            None => self.enforce_limit_preserving(limit_mb, &[]),
        }
    }

    /// Enforces a strict disk LRU ceiling in megabytes while protecting all `protected_ids`
    /// and sweeping stale temporary files (`> 120s` old and not in `active_live_parts()`).
    pub fn enforce_limit_preserving(&self, limit_mb: u64, protected_ids: &[u64]) {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
        };
        let active_parts = active_live_parts();
        let now_sys = SystemTime::now();
        let limit_bytes = limit_mb.saturating_mul(1024 * 1024);

        let last_used_map = self
            .inner
            .last_used
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();

        let mut total = 0u64;
        let mut count = 0usize;
        let mut candidates: Vec<(PathBuf, Option<u64>, u64, u64)> = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            if is_temp_file(&path) {
                if !active_parts.contains(&path) {
                    let is_stale = meta
                        .modified()
                        .ok()
                        .and_then(|m| now_sys.duration_since(m).ok())
                        .is_some_and(|age| age > STALE_TEMP_FILE_MAX_AGE);
                    if is_stale {
                        let _ = fs::remove_file(&path);
                    }
                }
                continue;
            }
            if !is_audio_file(&path) {
                continue;
            }
            let size = meta.len();
            total = total.saturating_add(size);
            count += 1;
            let tid = parse_track_id(&path);
            if tid.is_some_and(|id| protected_ids.contains(&id)) {
                continue;
            }
            let stamp = tid
                .and_then(|id| last_used_map.get(&id).copied())
                .unwrap_or_else(|| modified_ns(&meta));
            candidates.push((path, tid, size, stamp));
        }

        if limit_mb > 0 && total > limit_bytes {
            candidates.sort_by_key(|item| item.3);
            for (path, tid, size, _) in candidates {
                if total <= limit_bytes {
                    break;
                }
                if fs::remove_file(&path).is_ok() {
                    total = total.saturating_sub(size);
                    count = count.saturating_sub(1);
                    if let Some(id) = tid {
                        self.inner.remove_last_used(id);
                    }
                    let sidecar = path.with_extension("q");
                    let _ = fs::remove_file(sidecar);
                }
            }
        }
        self.inner.set_stats(total, count);
    }

    /// Returns `(total_bytes, cached_track_count)` in `O(1)` via lock-free atomics.
    pub fn stats(&self) -> (u64, usize) {
        if !self.inner.initialized.load(Ordering::Acquire) {
            spawn_seed(&self.inner);
        }
        (
            self.inner.total_bytes.load(Ordering::Acquire),
            self.inner.track_count.load(Ordering::Acquire),
        )
    }

    /// Removes all cached audio files except an optional currently playing track.
    pub fn clear(&self, protected_track_id: Option<u64>) -> Result<usize, String> {
        let protected_name = protected_track_id.map(track_filename);
        let active_parts = active_live_parts();
        let entries = fs::read_dir(&self.dir)
            .map_err(|e| format!("Failed to read cache directory: {e}"))?;
        let mut removed = 0usize;
        let mut kept_bytes = 0u64;
        let mut kept_count = 0usize;
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if protected_name.as_deref() == Some(name.as_str()) {
                if is_audio_file(&path) {
                    kept_bytes = kept_bytes.saturating_add(meta.len());
                    kept_count += 1;
                }
                continue;
            }
            if is_audio_file(&path) {
                if fs::remove_file(&path).is_ok() {
                    removed += 1;
                    if let Some(id) = parse_track_id(&path) {
                        self.inner.remove_last_used(id);
                    }
                    let _ = fs::remove_file(path.with_extension("q"));
                } else {
                    kept_bytes = kept_bytes.saturating_add(meta.len());
                    kept_count += 1;
                }
            } else if is_temp_file(&path) && !active_parts.contains(&path) {
                let _ = fs::remove_file(&path);
            }
        }
        self.inner.set_stats(kept_bytes, kept_count);
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static TEST_SEQ: AtomicU64 = AtomicU64::new(0);
    // Serialize GrowingReader tests because `WAITING_READERS` is process-wide global state.
    static WAITING_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn temp_dir(label: &str) -> PathBuf {
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "motly_audio_cache_{label}_{}_{}",
            std::process::id(),
            seq
        ));
        let _ = fs::create_dir_all(&p);
        p
    }

    #[test]
    fn extractor_reads_valid_prefix_and_seeks_after_atomic_rename() {
        let dir = temp_dir("extractor");
        let path = dir.join("track.part");
        let guard = register_live(799_995, path.clone());
        let sink = DiskStreamSink::create(path, guard.live.clone()).unwrap();
        let mut content = vec![1; PLAYBACK_START_FLUSH_THRESHOLD as usize];
        content[..3].copy_from_slice(b"ID3");
        assert!(GrowingReader::open_playable_prefix(guard.live.clone()).is_none());
        sink.on_chunk(&content).unwrap();
        let mut reader = GrowingReader::open_playable_prefix(guard.live.clone()).unwrap();
        assert_eq!(reader.stream_size(), None);
        let mut bytes = [0; 3];
        assert_eq!(reader.read_at(14, &mut bytes).unwrap(), 3);
        assert_eq!(reader.read_at(0, &mut bytes).unwrap(), 3);
        assert_eq!(&bytes, b"ID3");
        assert!(sink.on_reset().is_err());
        sink.finalize_to(&dir.join("track.audio")).unwrap();
        guard.complete();
        assert_eq!(reader.stream_size(), Some(content.len() as u64));
        assert_eq!(reader.read_at(content.len() as u64, &mut bytes).unwrap(), 0);
        drop((reader, sink));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn prepared_prefix_keeps_partial_audio_readable_and_prevents_replacement() {
        let dir = temp_dir("prefix");
        let path = dir.join("next.part");
        let guard = register_live(799_991, path.clone());
        let sink = DiskStreamSink::create(path.clone(), guard.live.clone()).unwrap();
        let initial = vec![42; 16 * 1024];
        assert!(sink.open_prefix(initial.len() as u64, false).is_none());
        sink.on_chunk(&initial).unwrap();
        let mut reader = sink.open_prefix(initial.len() as u64, false).unwrap();
        assert!(sink.on_reset().is_err());
        assert!(guard.live.is_running());
        let mut bytes = vec![0; initial.len()];
        reader.read_exact(&mut bytes).unwrap();
        assert_eq!(bytes, initial);
        guard.live.abort();
        assert!(sink.on_chunk(b"more audio").is_err());
        drop((reader, sink, guard));
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn growing_reader_streams_concurrent_writes_and_seeks() {
        let _guard = WAITING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = temp_dir("growing");
        let part = dir.join("stream.part");
        let guard = register_live(42, part.clone());
        let sink = DiskStreamSink::create(part, guard.live.clone()).unwrap();

        let mut payload = vec![0u8; 16_384];
        payload[..4].copy_from_slice(b"OggS");
        for (i, b) in payload[4..].iter_mut().enumerate() {
            *b = (i % 251) as u8;
        }

        let half = payload.len() / 2;
        sink.on_start(payload.len() as u64);
        sink.on_chunk(&payload[..half]).unwrap();

        let mut reader = GrowingReader::open(guard.live.clone()).unwrap();
        let mut head = vec![0u8; 4];
        reader.read_exact(&mut head).unwrap();
        assert_eq!(&head, b"OggS");

        // Write remaining bytes from another thread while reader reads to EOF.
        let rest = payload[half..].to_vec();
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            sink.on_chunk(&rest).unwrap();
            guard.complete();
        });

        let mut tail = Vec::new();
        reader.read_to_end(&mut tail).unwrap();
        handle.join().unwrap();

        assert_eq!(tail.len(), payload.len() - 4);
        assert_eq!(&tail[..], &payload[4..]);
        assert_eq!(
            reader.seek_count(),
            0,
            "sequential reads across chunks must not issue OS seek syscalls"
        );

        // Verify seek back to start works cleanly and triggers exactly one OS seek.
        reader.seek(SeekFrom::Start(0)).unwrap();
        reader.read_exact(&mut head).unwrap();
        assert_eq!(&head, b"OggS");
        assert_eq!(reader.seek_count(), 1);

        // No-op position query must not trigger an OS seek on next read.
        assert_eq!(reader.stream_position().unwrap(), 4);
        let mut next4 = [0u8; 4];
        reader.read_exact(&mut next4).unwrap();
        assert_eq!(&next4, &payload[4..8]);
        assert_eq!(reader.seek_count(), 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn disk_stream_sink_batches_flushes_and_skips_idle_condvar_wakeups() {
        let _guard = WAITING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = temp_dir("batched_flush");
        let cache = AudioCache::new(dir.clone());
        let part = cache.part_path(777, 1);
        let final_path = cache.track_path(777);
        let guard = register_live(777, part.clone());
        let sink = DiskStreamSink::create(part.clone(), guard.live.clone()).unwrap();

        let mut chunk_8k = vec![0x55u8; 8 * 1024];
        chunk_8k[..4].copy_from_slice(b"ID3\x04");
        let fill = vec![0x55u8; 32 * 1024];

        // First 8 KB (< 16 KB flush threshold): stays in BufWriter, 0 disk writes.
        sink.on_chunk(&chunk_8k).unwrap();
        assert_eq!(guard.live.written(), 0);
        assert_eq!(fs::metadata(&part).unwrap().len(), 0);

        // Second 8 KB reaches 16 KB -> flushes immediately!
        sink.on_chunk(&fill[..8 * 1024]).unwrap();
        assert_eq!(guard.live.written(), 16 * 1024);
        assert_eq!(fs::metadata(&part).unwrap().len(), 16 * 1024);

        // Advance total_flushed to 64 KB (3 * 16 KB).
        for _ in 0..3 {
            sink.on_chunk(&fill[..16 * 1024]).unwrap();
        }
        assert_eq!(guard.live.written(), 64 * 1024);

        // Next 8 KB (< 16 KB unflushed) crosses the 72 KB playback start threshold -> flushes eagerly!
        sink.on_chunk(&fill[..8 * 1024]).unwrap();
        assert_eq!(guard.live.written(), 72 * 1024);
        assert_eq!(fs::metadata(&part).unwrap().len(), 72 * 1024);

        // Past 72 KB with no waiting readers: 12 KB (< 16 KB) stays buffered in BufWriter.
        sink.on_chunk(&fill[..12 * 1024]).unwrap();
        assert_eq!(guard.live.written(), 72 * 1024);
        assert_eq!(fs::metadata(&part).unwrap().len(), 72 * 1024);

        // Another 4 KB reaches 16 KB unflushed -> flushes full 16 KB batch!
        sink.on_chunk(&fill[..4 * 1024]).unwrap();
        assert_eq!(guard.live.written(), 88 * 1024);
        assert_eq!(fs::metadata(&part).unwrap().len(), 88 * 1024);

        // Tail 12 KB stays buffered until finalize_to / finish, and ZERO Condvar wakeups occurred!
        sink.on_chunk(&fill[..12 * 1024]).unwrap();
        assert_eq!(guard.live.written(), 88 * 1024);
        assert_eq!(
            guard.live.notify_count(),
            0,
            "idle downloads with 0 waiting readers must never lock+notify Condvar per chunk"
        );

        let live_ref = guard.live.clone();
        guard.complete();
        assert_eq!(live_ref.written(), 100 * 1024);
        assert_eq!(live_ref.notify_count(), 1, "mark_finished notifies once");

        sink.finalize_to(&final_path).unwrap();
        assert_eq!(cache.stats(), (100 * 1024, 1));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn enforces_lru_limit_preserving_protected_track() {
        let dir = temp_dir("lru");
        let cache = AudioCache::new(dir.clone());

        let mut blob = vec![0u8; 700 * 1024];
        blob[..4].copy_from_slice(b"ID3\x04");

        let p_evict = cache.track_path(101);
        let p_keep = cache.track_path(202);
        fs::write(&p_evict, &blob).unwrap();
        fs::write(&p_keep, &blob).unwrap();
        cache.write_quality(101, StreamQuality::SqMp3);
        cache.write_quality(202, StreamQuality::Hq256);

        cache.enforce_limit(1, Some(202));

        assert!(p_keep.exists(), "protected track must not be evicted");
        assert_eq!(cache.read_quality(202), StreamQuality::Hq256);
        assert!(!p_evict.exists(), "unprotected older track must be evicted");
        assert!(
            !cache.quality_path(101).exists(),
            "evicted track quality sidecar must be removed"
        );
        assert_eq!(cache.stats(), (700 * 1024, 1));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn in_memory_lru_touch_works_on_readonly_files_and_stats_stay_o1() {
        let dir = temp_dir("readonly_lru");
        let mut blob = vec![0u8; 700 * 1024];
        blob[..4].copy_from_slice(b"ID3\x04");

        // Pre-populate one track before constructing AudioCache to verify initial sweep seeding.
        fs::write(dir.join(track_filename(101)), &blob).unwrap();
        fs::write(dir.join("stale.part"), b"leftover").unwrap();

        let cache = AudioCache::new(dir.clone());
        assert!(!dir.join("stale.part").exists());
        assert_eq!(cache.stats(), (700 * 1024, 1));

        // Commit second track via DiskStreamSink::finalize_to -> stats update in O(1).
        let p_101 = cache.track_path(101);
        let p_202 = cache.track_path(202);
        let part_202 = cache.part_path(202, 1);
        let guard = register_live(202, part_202.clone());
        let sink = DiskStreamSink::create(part_202, guard.live.clone()).unwrap();
        sink.on_chunk(&blob).unwrap();
        guard.complete();
        sink.finalize_to(&p_202).unwrap();
        assert_eq!(cache.stats(), (1_400 * 1024, 2));

        // Make track 101 read-only on disk, then play/resolve it: must succeed with 0 write opens
        // and promote 101 ahead of 202 in the in-memory LRU map!
        let orig_perms = fs::metadata(&p_101).unwrap().permissions();
        let mut perms_ro = orig_perms.clone();
        perms_ro.set_readonly(true);
        fs::set_permissions(&p_101, perms_ro).unwrap();

        assert_eq!(cache.resolve_valid_cached(101), Some(p_101.clone()));

        fs::set_permissions(&p_101, orig_perms).unwrap();

        cache.enforce_limit(1, None);
        assert!(p_101.exists(), "recently resolved track 101 must survive LRU");
        assert!(!p_202.exists(), "older track 202 must be evicted");
        assert_eq!(cache.stats(), (700 * 1024, 1));

        // Clear with protected track keeps accurate stats, then full clear drops to (0, 0).
        assert_eq!(cache.clear(Some(101)).unwrap(), 0);
        assert_eq!(cache.stats(), (700 * 1024, 1));
        assert_eq!(cache.clear(None).unwrap(), 1);
        assert_eq!(cache.stats(), (0, 0));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn growing_reader_seek_beyond_buffered_fails_fast_without_blocking() {
        let _guard = WAITING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = temp_dir("fastfail");
        let part = dir.join("live.part");
        let guard = register_live(99, part.clone());
        let sink = DiskStreamSink::create(part, guard.live.clone()).unwrap();
        sink.on_chunk(b"ftypiso5").unwrap();

        let mut reader = GrowingReader::open(guard.live.clone()).unwrap();
        let t0 = Instant::now();
        // Both SeekFrom::End with unknown total and seeking far ahead must fail immediately (<50ms).
        let end_err = reader.seek(SeekFrom::End(-8)).unwrap_err();
        assert_eq!(end_err.kind(), io::ErrorKind::Unsupported);
        let far_err = reader.seek(SeekFrom::Start(5 * 1024 * 1024)).unwrap_err();
        assert_eq!(far_err.kind(), io::ErrorKind::WouldBlock);
        assert!(t0.elapsed() < Duration::from_millis(100));

        drop(guard);
        assert!(!is_stream_waiting(), "RAII waiting guard must clear on exit");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn live_download_abort_wakes_reader_immediately() {
        let _guard = WAITING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = temp_dir("abort");
        let part = dir.join("abort.part");
        let guard = register_live(100, part.clone());
        let _sink = DiskStreamSink::create(part, guard.live.clone()).unwrap();

        let live_bg = guard.live.clone();
        let handle = std::thread::spawn(move || {
            let mut reader = GrowingReader::open(live_bg).unwrap();
            let mut buf = [0u8; 16];
            reader.read(&mut buf)
        });

        std::thread::sleep(Duration::from_millis(25));
        let t0 = Instant::now();
        guard.live.abort();
        let res = handle.join().unwrap();
        assert!(res.is_err());
        assert_eq!(res.unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert!(t0.elapsed() < Duration::from_millis(150));

        drop(guard);
        assert!(!is_stream_waiting(), "RAII waiting guard must clear on exit");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pinned_tracks_win_playback_and_survive_lru_and_clear() {
        let root = temp_dir("pinned");
        let cache = AudioCache::new(root.join("audio"));
        assert_eq!(cache.pinned_dir, root.join("offline"));
        fs::create_dir_all(&cache.pinned_dir).unwrap();

        let mut blob = vec![0u8; 700 * 1024];
        blob[..4].copy_from_slice(b"ID3\x04");
        let pinned = cache.pinned_track_path(7);
        fs::write(&pinned, &blob).unwrap();
        fs::write(
            cache.pinned_dir.join(quality_filename(7)),
            quality_label(StreamQuality::Hq160),
        )
        .unwrap();
        fs::write(cache.track_path(7), &blob).unwrap();
        cache.write_quality(7, StreamQuality::SqMp3);
        fs::write(cache.track_path(8), &blob).unwrap();

        assert_eq!(cache.resolve_valid_cached(7), Some(pinned.clone()));
        assert_eq!(cache.read_quality(7), StreamQuality::Hq160);

        cache.enforce_limit(1, None);
        let _ = cache.clear(None);
        assert!(pinned.exists(), "pinned file must survive LRU eviction and clear");
        assert_eq!(cache.stats(), (0, 0));
        assert_eq!(cache.resolve_valid_cached(7), Some(pinned));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn quality_labels_roundtrip_and_pinned_dir_is_cache_sibling() {
        for q in [
            StreamQuality::Hq256,
            StreamQuality::Hq160,
            StreamQuality::SqMp3,
            StreamQuality::SqOpus,
            StreamQuality::Standard,
        ] {
            assert_eq!(parse_quality_label(quality_label(q)), q);
        }
        assert_eq!(parse_quality_label("preview"), StreamQuality::Standard);
        assert_eq!(
            pinned_dir_for(Path::new("/x/cache/audio")),
            PathBuf::from("/x/cache/offline")
        );
    }

    #[test]
    fn growing_reader_steady_timeout_survives_jitter_and_caps_dead_stream() {
        let _guard = WAITING_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = temp_dir("stall_cap");
        let part = dir.join("jitter.part");
        let guard = register_live(5050, part.clone());
        assert_eq!(guard.live.read_timeout(), STEADY_READ_STALL_LIMIT);

        let sink = DiskStreamSink::create(part, guard.live.clone()).unwrap();
        let mut init_chunk = vec![0u8; 16 * 1024];
        init_chunk[..4].copy_from_slice(b"OggS");
        sink.on_chunk(&init_chunk).unwrap();

        let mut reader = GrowingReader::open(guard.live.clone()).unwrap();
        let mut head = vec![0u8; 16 * 1024];
        reader.read_exact(&mut head).unwrap();
        assert_eq!(&head[..4], b"OggS");

        // 1. Transient Wi-Fi jitter (~45ms) well below timeout must NOT return Ok(0) prematurely,
        // and `on_chunk` flushes sub-16KB chunks eagerly when a reader is actively waiting!
        guard.live.set_read_timeout(Duration::from_millis(500));
        let writer_sink = Arc::new(sink);
        let bg_sink = writer_sink.clone();
        let writer_thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(45));
            bg_sink.on_chunk(b"DATA1234").unwrap();
        });
        let mut mid = [0u8; 8];
        let n = reader.read(&mut mid).unwrap();
        writer_thread.join().unwrap();
        assert_eq!(n, 8);
        assert_eq!(&mid, b"DATA1234");

        // 2. Dead connection exceeding read_timeout unblocks promptly with TimedOut (never 25s).
        guard.live.set_read_timeout(Duration::from_millis(90));
        let t0 = Instant::now();
        let mut next_buf = [0u8; 8];
        let err = reader.read(&mut next_buf).unwrap_err();
        let elapsed = t0.elapsed();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(
            elapsed >= Duration::from_millis(80) && elapsed < Duration::from_secs(2),
            "expected prompt ~90ms timeout, got {elapsed:?}"
        );
        assert!(!is_stream_waiting());

        drop(guard);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn audio_cache_new_falls_back_when_candidate_dir_is_readonly() {
        let root = temp_dir("ro_fallback");
        let blocker = root.join("readonly_parent");
        fs::write(&blocker, b"file_blocks_subdir").unwrap();
        let unwritable = blocker.join("audio");

        let cache = AudioCache::new(unwritable.clone());
        assert_ne!(cache.dir, unwritable);
        assert!(crate::config::probe_dir_writable(&cache.dir));

        let tid = 999_999_881u64;
        let part = cache.part_path(tid, 1);
        let final_path = cache.track_path(tid);
        let guard = register_live(tid, part.clone());
        let sink = DiskStreamSink::create(part, guard.live.clone()).expect("fallback dir writable");
        let mut blob = vec![0u8; 12 * 1024];
        blob[..4].copy_from_slice(b"ID3\x04");
        sink.on_chunk(&blob).unwrap();
        guard.complete();
        sink.finalize_to(&final_path).unwrap();
        assert!(final_path.exists());

        let _ = fs::remove_file(&final_path);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_and_purges_legacy_fmp4_cache_with_styp_sidx_while_keeping_clean_fmp4() {
        let root = temp_dir("fmp4_sidx_purge");
        let cache = AudioCache::new(root.join("audio"));
        fs::create_dir_all(&cache.pinned_dir).unwrap();

        let mk_box = |typ: &[u8; 4], body_len: usize| -> Vec<u8> {
            let total = (8 + body_len) as u32;
            let mut b = Vec::with_capacity(total as usize);
            b.extend_from_slice(&total.to_be_bytes());
            b.extend_from_slice(typ);
            b.resize(total as usize, 0);
            b
        };

        let mut poisoned = Vec::new();
        poisoned.extend_from_slice(&mk_box(b"ftyp", 20));
        poisoned.extend_from_slice(&mk_box(b"moov", 256));
        poisoned.extend_from_slice(&mk_box(b"styp", 16));
        poisoned.extend_from_slice(&mk_box(b"sidx", 44));
        poisoned.extend_from_slice(&mk_box(b"moof", 128));
        poisoned.extend_from_slice(&mk_box(b"mdat", 12 * 1024));

        let bad_lru = cache.track_path(777);
        let bad_pin = cache.pinned_track_path(888);
        fs::write(&bad_lru, &poisoned).unwrap();
        cache.write_quality(777, StreamQuality::Hq160);
        fs::write(&bad_pin, &poisoned).unwrap();

        assert!(!is_valid_cached_file(&bad_lru));
        assert_eq!(cache.resolve_valid_cached(777), None);
        assert!(!bad_lru.exists(), "poisoned LRU fMP4 cache must be deleted");
        assert_eq!(cache.resolve_valid_cached(888), None);
        assert!(!bad_pin.exists(), "poisoned pinned fMP4 cache must be deleted");

        let mut clean = Vec::new();
        clean.extend_from_slice(&mk_box(b"ftyp", 20));
        clean.extend_from_slice(&mk_box(b"moov", 256));
        clean.extend_from_slice(&mk_box(b"moof", 128));
        clean.extend_from_slice(&mk_box(b"mdat", 12 * 1024));

        let good_lru = cache.track_path(999);
        fs::write(&good_lru, &clean).unwrap();
        assert!(is_valid_cached_file(&good_lru));
        assert_eq!(cache.resolve_valid_cached(999), Some(good_lru));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn enforce_limit_preserving_protects_active_and_prefetched_tracks_and_purges_corrupt() {
        let dir = temp_dir("lru_multi_protect");
        let cache = AudioCache::new(dir.clone());

        let mut blob = vec![0u8; 700 * 1024];
        blob[..4].copy_from_slice(b"ID3\x04");

        let p_old = cache.track_path(10);
        let p_cur = cache.track_path(20);
        let p_next = cache.track_path(30);
        fs::write(&p_old, &blob).unwrap();
        fs::write(&p_cur, &blob).unwrap();
        fs::write(&p_next, &blob).unwrap();
        cache.write_quality(20, StreamQuality::Hq256);
        cache.write_quality(30, StreamQuality::Hq256);

        // Even with a 1 MB ceiling, both active (20) and prefetched (30) survive while 10 is evicted.
        cache.enforce_limit_preserving(1, &[20, 30]);
        assert!(!p_old.exists());
        assert!(p_cur.exists());
        assert!(p_next.exists());
        assert_eq!(cache.stats(), (1_400 * 1024, 2));

        // Purging corrupt file updates O(1) CacheState counters and deletes `.q` sidecar.
        cache.purge_corrupt_file(&p_next, 30);
        assert!(!p_next.exists());
        assert!(!cache.quality_path(30).exists());
        assert_eq!(cache.stats(), (700 * 1024, 1));

        let _ = fs::remove_dir_all(&dir);
    }
}
