//! Apple Music-style Smart Crossfade:
//! 1. **Energy-based Intro Silence Skip & Outro Low-Energy Trim**: scans decoded audio frames off
//!    the real-time/UI threads (`spawn_blocking`) using 50 ms windowed RMS energy to skip dead
//!    leading silence (preserving a 40 ms pre-roll transient margin) and trigger transitions early
//!    when a track's tail drops into sustained silence / fade-out (`< -38 dBFS`, tracks `>= 45 s`).
//! 2. **Per-Player Real-Time Outgoing Bass-Swap (`BassSwapSource`)**: each built player owns an
//!    isolated lock-free `Arc<BassDuckControl>` (`0.0..=1.0` outgoing crossfade progress). During
//!    a crossfade ONLY the outgoing player sweeps an RBJ maximally-flat low-shelf biquad
//!    (`170 Hz`, `0 dB → -14 dB` click-free glide) while the incoming player stays at `0.0`
//!    (bit-exact bypass, 100% full punchy bass).

use std::f64::consts::{FRAC_1_SQRT_2, PI};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::num::NonZero;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use rodio::source::SeekError;
use rodio::{Decoder, Source};

use crate::audio::decode::{is_ogg_opus, open_raw_cached_source, OpusSource};
use crate::audio::dsp::DspParams;

/// Minimum track length eligible for automatic outro silence/fade trimming.
pub const MIN_TRACK_DURATION_SECS: f64 = 45.0;
/// Minimum detected outro trim required before gapless mode switches to a short smart handoff.
pub const SMART_OUTRO_MIN_TRIM_SECS: f64 = 0.35;

const RMS_WINDOW_SECS: f64 = 0.05;
const INTRO_SCAN_MAX_SECS: f64 = 5.0;
const INTRO_ONSET_DBFS: f64 = -40.0;
const INTRO_DEAD_SILENCE_DBFS: f64 = -55.0;
const INTRO_PREROLL_SECS: f64 = 0.04;
const MIN_INTRO_SKIP_SECS: f64 = 0.05;
const MIN_INTRO_TRACK_SECS: f64 = 8.0;

const OUTRO_SCAN_TAIL_SECS: f64 = 15.0;
const OUTRO_SILENCE_DBFS: f64 = -38.0;
const MAX_OUTRO_TRIM_SECS: f64 = 11.0;
const MIN_OUTRO_TRIM_SECS: f64 = 0.25;
const OUTRO_POSTROLL_SECS: f64 = 0.08;
const MIN_REMAINING_BODY_SECS: f64 = 30.0;
/// Maximum track duration & scan window allowed for byte-0 full-decode fallback (`<= 3.5 min`).
const MAX_FALLBACK_SCAN_SECS: f64 = 210.0;
/// Maximum file size allowed for byte-0 full-decode fallback (`<= 3 MiB`).
const MAX_FALLBACK_SCAN_BYTES: u64 = 3 * 1024 * 1024;
/// Final byte window decoded during raw byte-tail seeking on streamable frame formats (~20 s @ 256 kbps).
const TAIL_SLICE_BYTES: u64 = 640 * 1024;
const TAIL_READ_BUF_BYTES: usize = 32 * 1024;
const OGG_PROBE_BYTES: usize = 64 * 1024;
const FRAME_SYNC_PROBE_BYTES: usize = 16 * 1024;

const BASS_SWAP_FREQ_HZ: f64 = 170.0;
const BASS_SWAP_MAX_CUT_DB: f32 = -14.0;
const BLOCK_FRAMES: u32 = 64;
const GLIDE_ALPHA: f32 = 0.12;
const MAX_INLINE_CHANNELS: usize = 8;

type AnalysisKey = (PathBuf, u64, SystemTime, Option<u64>);
type AnalysisCache = lru::LruCache<AnalysisKey, f64>;

fn cached_analysis(
    path: &Path,
    duration: Option<f64>,
    cancelled: &dyn Fn() -> bool,
    analyze: impl FnOnce() -> f64,
) -> f64 {
    static CACHE: OnceLock<Mutex<AnalysisCache>> = OnceLock::new();
    if cancelled() {
        return 0.0;
    }
    let identity = || {
        let meta = std::fs::metadata(path).ok()?;
        Some((path.to_owned(), meta.len(), meta.modified().ok()?, duration.map(f64::to_bits)))
    };
    let Some(key) = identity() else { return analyze() };
    let cache = CACHE.get_or_init(|| Mutex::new(lru::LruCache::new(std::num::NonZeroUsize::new(128).unwrap())));
    if let Some(value) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key).copied() {
        return value;
    }
    let value = analyze();
    if !cancelled() && identity().as_ref() == Some(&key) {
        cache.lock().unwrap_or_else(|e| e.into_inner()).put(key, value);
    }
    value
}

#[inline]
fn dbfs_to_mean_square(dbfs: f64) -> f64 {
    10f64.powf(dbfs / 10.0)
}

/// Computes the effective transition end timestamp (`duration_secs - outro_trim_secs`)
/// guarded against short tracks (`< 45 s`) and over-trimming.
pub fn effective_end_secs(duration_secs: f64, outro_trim_secs: f64) -> f64 {
    if !duration_secs.is_finite() || duration_secs <= 0.0 {
        return 0.0;
    }
    if duration_secs < MIN_TRACK_DURATION_SECS
        || !outro_trim_secs.is_finite()
        || outro_trim_secs <= 0.0
    {
        return duration_secs;
    }
    let capped_trim = outro_trim_secs
        .clamp(0.0, MAX_OUTRO_TRIM_SECS)
        .min((duration_secs - MIN_REMAINING_BODY_SECS).max(0.0));
    (duration_secs - capped_trim).max(MIN_REMAINING_BODY_SECS)
}

/// Scans up to the first ~5 s of `source` in 50 ms RMS windows to find the musical onset
/// (`> -40 dBFS`), backing off by a 40 ms pre-roll margin so attacks are never clipped.
/// Immediately returns `0.0` if `is_cancelled()` fires before or during the scan.
pub fn analyze_intro_skip<S: Source>(mut source: S, is_cancelled: &dyn Fn() -> bool) -> f64 {
    if is_cancelled() {
        return 0.0;
    }
    let known_dur = source.total_duration().map(|d| d.as_secs_f64());
    if known_dur.is_some_and(|d| d > 0.0 && d < MIN_INTRO_TRACK_SECS) {
        return 0.0;
    }

    let channels = source.channels().get().max(1) as usize;
    let rate = source.sample_rate().get().max(1);
    let win_frames = ((rate as f64 * RMS_WINDOW_SECS).round() as usize).max(1);
    let win_samples = win_frames.saturating_mul(channels).max(1);
    let win_secs = win_frames as f64 / rate as f64;
    let max_windows = ((INTRO_SCAN_MAX_SECS / win_secs).round() as usize).max(1);

    let onset_ms = dbfs_to_mean_square(INTRO_ONSET_DBFS);
    let dead_ms = dbfs_to_mean_square(INTRO_DEAD_SILENCE_DBFS);

    let mut max_seen_ms = 0.0f64;
    let mut scanned_windows = 0usize;

    for w_idx in 0..max_windows {
        if is_cancelled() {
            return 0.0;
        }
        let mut sum_sq = 0.0f64;
        let mut count = 0usize;
        for _ in 0..win_samples {
            let Some(s) = source.next() else {
                break;
            };
            if s.is_finite() {
                let v = s as f64;
                sum_sq += v * v;
            }
            count += 1;
        }
        if count == 0 {
            break;
        }
        scanned_windows += 1;
        let mean_sq = sum_sq / count as f64;
        if mean_sq > max_seen_ms {
            max_seen_ms = mean_sq;
        }
        if mean_sq > onset_ms {
            if is_cancelled() {
                return 0.0;
            }
            let onset_secs = w_idx as f64 * win_secs;
            let mut skip = (onset_secs - INTRO_PREROLL_SECS).max(0.0);
            if let Some(d) = known_dur.filter(|&d| d > 0.0) {
                skip = skip.min(d * 0.4);
            }
            return if skip >= MIN_INTRO_SKIP_SECS {
                skip
            } else {
                0.0
            };
        }
        if count < win_samples {
            break;
        }
    }

    if is_cancelled() {
        return 0.0;
    }

    // If the entire 5 s scan window was pure dead silence (< -55 dBFS) and did not hit EOF,
    // skip up to the end of the scanned dead air; if quiet ambient audio was present, keep 0.0.
    if scanned_windows == max_windows && max_seen_ms <= dead_ms {
        let mut skip = (scanned_windows as f64 * win_secs - INTRO_PREROLL_SECS).max(0.0);
        if let Some(d) = known_dur.filter(|&d| d > 0.0) {
            skip = skip.min(d * 0.4);
        }
        if skip >= MIN_INTRO_SKIP_SECS {
            return skip;
        }
    }
    0.0
}

struct TailRing {
    ring: Vec<f64>,
    write_idx: usize,
    ring_count: usize,
    eof_reached: bool,
    cancelled: bool,
}

fn collect_tail_ring<S: Source>(
    source: &mut S,
    win_samples: usize,
    tail_windows: usize,
    max_scan_windows: usize,
    is_cancelled: &dyn Fn() -> bool,
) -> TailRing {
    let mut ring = vec![0.0f64; tail_windows];
    let mut write_idx = 0usize;
    let mut ring_count = 0usize;
    let mut eof_reached = false;

    for _ in 0..max_scan_windows {
        if is_cancelled() {
            return TailRing {
                ring,
                write_idx,
                ring_count: 0,
                eof_reached: false,
                cancelled: true,
            };
        }
        let win_res = catch_unwind(AssertUnwindSafe(|| {
            let mut sum_sq = 0.0f64;
            let mut count = 0usize;
            let mut hit_eof = false;
            for _ in 0..win_samples {
                let Some(s) = source.next() else {
                    hit_eof = true;
                    break;
                };
                if s.is_finite() {
                    let v = s as f64;
                    sum_sq += v * v;
                }
                count += 1;
            }
            (sum_sq, count, hit_eof)
        }));
        let (sum_sq, count, hit_eof) = match win_res {
            Ok(v) => v,
            Err(_) => {
                eof_reached = true;
                break;
            }
        };
        if hit_eof {
            eof_reached = true;
        }
        if count == 0 {
            eof_reached = true;
            break;
        }
        // Ignore tiny sub-half-window codec padding fragments at EOF.
        if count * 2 >= win_samples {
            ring[write_idx] = sum_sq / count as f64;
            write_idx = (write_idx + 1) % tail_windows;
            if ring_count < tail_windows {
                ring_count += 1;
            }
        }
        if eof_reached {
            break;
        }
    }

    if !eof_reached {
        if is_cancelled() {
            return TailRing {
                ring,
                write_idx,
                ring_count: 0,
                eof_reached: false,
                cancelled: true,
            };
        }
        // Distinguish an exact `max_scan_windows` track length (or tiny trailing codec padding
        // `< win_samples / 2`) from a truncated mid-song cap hit on a long mix.
        let pad_limit = win_samples / 2;
        let hit_eof = catch_unwind(AssertUnwindSafe(|| {
            let mut extra = 0usize;
            loop {
                if source.next().is_none() {
                    return true;
                }
                extra += 1;
                if extra >= pad_limit {
                    return false;
                }
            }
        }))
        .unwrap_or(true);
        if hit_eof {
            eof_reached = true;
        }
    }

    if is_cancelled() {
        return TailRing {
            ring,
            write_idx,
            ring_count: 0,
            eof_reached: false,
            cancelled: true,
        };
    }

    TailRing {
        ring,
        write_idx,
        ring_count,
        eof_reached,
        cancelled: false,
    }
}

fn compute_outro_trim_from_ring(
    ring: &[f64],
    write_idx: usize,
    ring_count: usize,
    win_secs: f64,
    dur: f64,
) -> f64 {
    if ring_count == 0 || ring.is_empty() {
        return 0.0;
    }
    let tail_windows = ring.len();
    let silence_ms = dbfs_to_mean_square(OUTRO_SILENCE_DBFS);
    let mut silent_windows = 0usize;

    for k in 0..ring_count {
        let idx = (write_idx + tail_windows - 1 - k) % tail_windows;
        if ring[idx] >= silence_ms {
            break;
        }
        silent_windows += 1;
    }

    let raw_tail_secs = silent_windows as f64 * win_secs;
    if raw_tail_secs < MIN_OUTRO_TRIM_SECS {
        return 0.0;
    }
    let trimmed = (raw_tail_secs - OUTRO_POSTROLL_SECS).max(0.0);
    trimmed
        .min(MAX_OUTRO_TRIM_SECS)
        .min((dur - MIN_REMAINING_BODY_SECS).max(0.0))
}

enum TailScanResult {
    Cancelled,
    Empty,
    CapHitBeforeEof,
    Trim(f64),
}

fn scan_source_tail<S: Source>(
    source: &mut S,
    dur: f64,
    is_cancelled: &dyn Fn() -> bool,
) -> TailScanResult {
    let channels = source.channels().get().max(1) as usize;
    let rate = source.sample_rate().get().max(1);
    let win_frames = ((rate as f64 * RMS_WINDOW_SECS).round() as usize).max(1);
    let win_samples = win_frames.saturating_mul(channels).max(1);
    let win_secs = win_frames as f64 / rate as f64;
    let tail_windows = ((OUTRO_SCAN_TAIL_SECS / win_secs).round() as usize).max(1);
    let max_scan_windows = ((MAX_FALLBACK_SCAN_SECS / win_secs).round() as usize).max(tail_windows);

    let outcome = collect_tail_ring(
        source,
        win_samples,
        tail_windows,
        max_scan_windows,
        is_cancelled,
    );
    if outcome.cancelled {
        return TailScanResult::Cancelled;
    }
    if outcome.ring_count == 0 {
        return TailScanResult::Empty;
    }
    // NEVER treat a mid-song scan cap point as the track's outro!
    if !outcome.eof_reached {
        return TailScanResult::CapHitBeforeEof;
    }
    TailScanResult::Trim(compute_outro_trim_from_ring(
        &outcome.ring,
        outcome.write_idx,
        outcome.ring_count,
        win_secs,
        dur,
    ))
}

/// Returns `true` when `head` begins with an ISO BMFF `ftyp` or `moov` box.
#[inline]
fn is_iso_bmff(head: &[u8]) -> bool {
    head.len() >= 8 && (&head[4..8] == b"ftyp" || &head[4..8] == b"moov")
}

/// Virtual `Read + Seek` view presenting an optional header `prefix` (e.g. Ogg BOS/setup pages)
/// followed directly by the final `tail_len` bytes of `file` starting at `tail_start`.
struct TailWindowReader {
    prefix: Vec<u8>,
    file: File,
    tail_start: u64,
    tail_len: u64,
    pos: u64,
    file_pos: u64,
}

impl TailWindowReader {
    fn new(mut file: File, prefix: Vec<u8>, tail_start: u64, tail_len: u64) -> std::io::Result<Self> {
        file.seek(SeekFrom::Start(tail_start))?;
        Ok(Self {
            prefix,
            file,
            tail_start,
            tail_len,
            pos: 0,
            file_pos: tail_start,
        })
    }

    #[inline]
    fn total_len(&self) -> u64 {
        (self.prefix.len() as u64).saturating_add(self.tail_len)
    }
}

impl Read for TailWindowReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let prefix_len = self.prefix.len() as u64;
        if self.pos < prefix_len {
            let off = self.pos as usize;
            let avail = (self.prefix.len() - off).min(buf.len());
            buf[..avail].copy_from_slice(&self.prefix[off..off + avail]);
            self.pos += avail as u64;
            return Ok(avail);
        }
        let rel = self.pos - prefix_len;
        if rel >= self.tail_len {
            return Ok(0);
        }
        let want_file_pos = self.tail_start + rel;
        if self.file_pos != want_file_pos {
            self.file.seek(SeekFrom::Start(want_file_pos))?;
            self.file_pos = want_file_pos;
        }
        let rem = (self.tail_len - rel).min(buf.len() as u64) as usize;
        let n = self.file.read(&mut buf[..rem])?;
        self.pos += n as u64;
        self.file_pos += n as u64;
        Ok(n)
    }
}

impl Seek for TailWindowReader {
    fn seek(&mut self, style: SeekFrom) -> std::io::Result<u64> {
        let total = self.total_len();
        let next: i128 = match style {
            SeekFrom::Start(off) => off as i128,
            SeekFrom::Current(delta) => self.pos as i128 + delta as i128,
            SeekFrom::End(delta) => total as i128 + delta as i128,
        };
        if next < 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "negative seek in TailWindowReader",
            ));
        }
        self.pos = (next as u64).min(total);
        Ok(self.pos)
    }
}

enum TailSliceSource {
    Opus(Box<OpusSource<BufReader<TailWindowReader>>>),
    Standard(Box<Decoder<BufReader<TailWindowReader>>>),
}

impl Iterator for TailSliceSource {
    type Item = f32;

    #[inline]
    fn next(&mut self) -> Option<f32> {
        match self {
            Self::Opus(s) => s.next(),
            Self::Standard(s) => s.next(),
        }
    }
}

impl Source for TailSliceSource {
    fn current_span_len(&self) -> Option<usize> {
        match self {
            Self::Opus(s) => s.current_span_len(),
            Self::Standard(s) => s.current_span_len(),
        }
    }

    fn channels(&self) -> NonZero<u16> {
        match self {
            Self::Opus(s) => s.channels(),
            Self::Standard(s) => s.channels(),
        }
    }

    fn sample_rate(&self) -> NonZero<u32> {
        match self {
            Self::Opus(s) => s.sample_rate(),
            Self::Standard(s) => s.sample_rate(),
        }
    }

    fn total_duration(&self) -> Option<Duration> {
        match self {
            Self::Opus(s) => s.total_duration(),
            Self::Standard(s) => s.total_duration(),
        }
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        match self {
            Self::Opus(s) => s.try_seek(pos),
            Self::Standard(s) => s.try_seek(pos),
        }
    }
}

/// Extracts initial Ogg BOS & codec setup header pages (`granule_pos == 0`, allowing intermediate
/// `u64::MAX` continued header pages for multi-page Vorbis codebooks) from the start of an Ogg file.
fn extract_ogg_header_prefix(buf: &[u8]) -> Option<Vec<u8>> {
    let mut pos = 0usize;
    let mut end_headers = 0usize;
    while pos + 27 <= buf.len() && &buf[pos..pos + 4] == b"OggS" {
        let gp = u64::from_le_bytes(buf[pos + 6..pos + 14].try_into().ok()?);
        let nsegs = buf[pos + 26] as usize;
        let table_end = pos + 27 + nsegs;
        if table_end > buf.len() {
            break;
        }
        let body_len: usize = buf[pos + 27..table_end].iter().map(|&b| b as usize).sum();
        let page_end = table_end + body_len;
        if page_end > buf.len() {
            break;
        }
        if gp == 0 {
            end_headers = page_end;
            pos = page_end;
        } else if gp == u64::MAX {
            pos = page_end;
        } else {
            break;
        }
    }
    (end_headers > 0).then(|| buf[..end_headers].to_vec())
}

/// Locates the first clean non-continued `OggS` page boundary inside `buf`.
fn find_ogg_page_sync(buf: &[u8], abs_start: u64, file_len: u64) -> Option<usize> {
    if buf.len() < 27 {
        return None;
    }
    for i in 0..=buf.len() - 27 {
        if &buf[i..i + 4] != b"OggS" || buf[i + 4] != 0 {
            continue;
        }
        let hdr_type = buf[i + 5];
        if (hdr_type & 0xF8) != 0 || (hdr_type & 0x01) != 0 {
            continue;
        }
        let nsegs = buf[i + 26] as usize;
        let table_end = i + 27 + nsegs;
        if table_end > buf.len() {
            continue;
        }
        let body_len: usize = buf[i + 27..table_end].iter().map(|&b| b as usize).sum();
        let page_end = table_end + body_len;
        let next_is_ogg = page_end + 4 <= buf.len() && &buf[page_end..page_end + 4] == b"OggS";
        let reaches_eof = abs_start + page_end as u64 == file_len;
        if next_is_ogg || reaches_eof {
            return Some(i);
        }
    }
    (0..=buf.len() - 6).find(|&i| &buf[i..i + 5] == b"OggS\x00" && (buf[i + 5] & 0xF9) == 0)
}

#[inline]
fn adts_frame_len(b: &[u8]) -> Option<usize> {
    if b.len() < 7 || b[0] != 0xFF || (b[1] & 0xF6) != 0xF0 {
        return None;
    }
    let sf_idx = (b[2] >> 2) & 0x0F;
    if sf_idx >= 13 {
        return None;
    }
    let len = ((b[3] as usize & 0x03) << 11) | ((b[4] as usize) << 3) | ((b[5] as usize) >> 5);
    (7..=8192).contains(&len).then_some(len)
}

#[inline]
fn mpeg_frame_len(b: &[u8]) -> Option<usize> {
    const MPEG1_L1: [usize; 16] = [
        0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448, 0,
    ];
    const MPEG1_L2: [usize; 16] = [
        0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 0,
    ];
    const MPEG1_L3: [usize; 16] = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0,
    ];
    const MPEG2_L1: [usize; 16] = [
        0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256, 0,
    ];
    const MPEG2_L23: [usize; 16] = [
        0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 0,
    ];

    if b.len() < 4 || b[0] != 0xFF || (b[1] & 0xE0) != 0xE0 {
        return None;
    }
    let version_id = (b[1] >> 3) & 0x03;
    let layer_id = (b[1] >> 1) & 0x03;
    if version_id == 0x01 || layer_id == 0x00 {
        return None;
    }
    let br_idx = ((b[2] >> 4) & 0x0F) as usize;
    let sr_idx = ((b[2] >> 2) & 0x03) as usize;
    if br_idx == 0 || br_idx == 15 || sr_idx == 3 {
        return None;
    }
    let padding = ((b[2] >> 1) & 0x01) as usize;
    let sample_rate: usize = match version_id {
        0x03 => [44_100, 48_000, 32_000][sr_idx],
        0x02 => [22_050, 24_000, 16_000][sr_idx],
        _ => [11_025, 12_000, 8_000][sr_idx],
    };

    let bitrate_kbps = match (version_id, layer_id) {
        (0x03, 0x03) => MPEG1_L1[br_idx],
        (0x03, 0x02) => MPEG1_L2[br_idx],
        (0x03, 0x01) => MPEG1_L3[br_idx],
        (_, 0x03) => MPEG2_L1[br_idx],
        _ => MPEG2_L23[br_idx],
    };
    if bitrate_kbps == 0 {
        return None;
    }
    let len = if layer_id == 0x03 {
        ((12_000 * bitrate_kbps) / sample_rate + padding) * 4
    } else if layer_id == 0x01 && version_id != 0x03 {
        (72_000 * bitrate_kbps) / sample_rate + padding
    } else {
        (144_000 * bitrate_kbps) / sample_rate + padding
    };
    (len >= 24).then_some(len)
}

/// Finds a two-frame-verified ADTS AAC or MPEG audio sync offset inside `buf`
/// (falling back to single syncword or `0` so Symphonia's probe can resync).
fn find_stream_frame_sync(buf: &[u8]) -> usize {
    if buf.len() < 8 {
        return 0;
    }
    for i in 0..buf.len() - 7 {
        if buf[i] != 0xFF {
            continue;
        }
        if adts_frame_len(&buf[i..]).is_some_and(|flen| {
            i + flen + 2 <= buf.len()
                && buf[i + flen] == 0xFF
                && (buf[i + flen + 1] & 0xF6) == (buf[i + 1] & 0xF6)
        }) {
            return i;
        }
        if mpeg_frame_len(&buf[i..]).is_some_and(|flen| {
            i + flen + 2 <= buf.len()
                && buf[i + flen] == 0xFF
                && (buf[i + flen + 1] & 0xFE) == (buf[i + 1] & 0xFE)
        }) {
            return i;
        }
    }
    (0..buf.len() - 3)
        .find(|&i| buf[i] == 0xFF && (buf[i + 1] & 0xE0) == 0xE0 && (buf[i + 2] >> 4) != 0x0F)
        .unwrap_or(0)
}

/// Seeks directly to the final ~640 KB of a streamable frame file (ADTS AAC, MP3, Ogg) so
/// outro analysis completes in `< 25 ms` even when container `try_seek` is unsupported.
fn open_tail_slice_source(path: &Path, byte_len: u64, head: &[u8]) -> Option<TailSliceSource> {
    if is_iso_bmff(head) || byte_len <= TAIL_SLICE_BYTES {
        return None;
    }
    let mut file = File::open(path).ok()?;
    let raw_start = byte_len.saturating_sub(TAIL_SLICE_BYTES);

    if head.starts_with(b"OggS") {
        let hdr_cap = (byte_len as usize).min(OGG_PROBE_BYTES);
        let mut hdr_buf = vec![0u8; hdr_cap];
        let hdr_n = read_up_to(&mut file, &mut hdr_buf).ok()?;
        let prefix = extract_ogg_header_prefix(&hdr_buf[..hdr_n])?;

        file.seek(SeekFrom::Start(raw_start)).ok()?;
        let probe_cap = ((byte_len - raw_start) as usize).min(OGG_PROBE_BYTES + 1024);
        let mut probe_buf = vec![0u8; probe_cap];
        let probe_n = read_up_to(&mut file, &mut probe_buf).ok()?;
        let sync_off = find_ogg_page_sync(&probe_buf[..probe_n], raw_start, byte_len)?;

        let tail_start = raw_start + sync_off as u64;
        let tail_len = byte_len.saturating_sub(tail_start);
        if tail_len == 0 {
            return None;
        }
        let reader = TailWindowReader::new(file, prefix, tail_start, tail_len).ok()?;
        let total_len = reader.total_len();
        let buffered = BufReader::with_capacity(TAIL_READ_BUF_BYTES, reader);

        if is_ogg_opus(head) {
            let source = catch_unwind(AssertUnwindSafe(|| {
                let s = OpusSource::from_reader(buffered).ok()?;
                let _ = (s.channels(), s.sample_rate());
                Some(s)
            }))
            .ok()??;
            Some(TailSliceSource::Opus(Box::new(source)))
        } else {
            let builder = Decoder::builder()
                .with_data(buffered)
                .with_seekable(false)
                .with_byte_len(total_len);
            let source = catch_unwind(AssertUnwindSafe(|| {
                let s = builder.build().ok()?;
                let _ = (s.channels(), s.sample_rate());
                Some(s)
            }))
            .ok()??;
            Some(TailSliceSource::Standard(Box::new(source)))
        }
    } else {
        file.seek(SeekFrom::Start(raw_start)).ok()?;
        let probe_cap = ((byte_len - raw_start) as usize).min(FRAME_SYNC_PROBE_BYTES);
        let mut probe_buf = vec![0u8; probe_cap];
        let probe_n = read_up_to(&mut file, &mut probe_buf).ok()?;
        let sync_off = find_stream_frame_sync(&probe_buf[..probe_n]);

        let tail_start = raw_start + sync_off as u64;
        let tail_len = byte_len.saturating_sub(tail_start);
        if tail_len == 0 {
            return None;
        }
        let reader = TailWindowReader::new(file, Vec::new(), tail_start, tail_len).ok()?;
        let buffered = BufReader::with_capacity(TAIL_READ_BUF_BYTES, reader);
        let builder = Decoder::builder()
            .with_data(buffered)
            .with_seekable(false)
            .with_byte_len(tail_len);
        let source = catch_unwind(AssertUnwindSafe(|| {
            let s = builder.build().ok()?;
            let _ = (s.channels(), s.sample_rate());
            Some(s)
        }))
        .ok()??;
        Some(TailSliceSource::Standard(Box::new(source)))
    }
}

fn read_up_to<R: Read>(reader: &mut R, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0usize;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

#[cfg(test)]
pub fn analyze_outro_trim<S: Source>(
    mut source: S,
    known_duration_secs: f64,
    is_cancelled: &dyn Fn() -> bool,
) -> f64 {
    if is_cancelled() {
        return 0.0;
    }
    let src_dur = source
        .total_duration()
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let dur = known_duration_secs.max(src_dur);
    if !dur.is_finite() || dur < MIN_TRACK_DURATION_SECS {
        return 0.0;
    }

    let seek_target = (dur - OUTRO_SCAN_TAIL_SECS - 1.0).max(0.0);
    if seek_target > 1.0 && source.try_seek(Duration::from_secs_f64(seek_target)).is_ok() {
        return match scan_source_tail(&mut source, dur, is_cancelled) {
            TailScanResult::Trim(t) => t,
            TailScanResult::Cancelled | TailScanResult::CapHitBeforeEof | TailScanResult::Empty => {
                0.0
            }
        };
    }

    if known_duration_secs > MAX_FALLBACK_SCAN_SECS || dur > MAX_FALLBACK_SCAN_SECS {
        return 0.0;
    }
    match scan_source_tail(&mut source, dur, is_cancelled) {
        TailScanResult::Trim(t) => t,
        TailScanResult::Cancelled | TailScanResult::CapHitBeforeEof | TailScanResult::Empty => 0.0,
    }
}

/// Analyzes leading silence on a cached audio file on disk (call from `spawn_blocking`).
pub fn analyze_file_intro_skip(path: &Path, is_cancelled: &dyn Fn() -> bool) -> f64 {
    cached_analysis(path, None, is_cancelled, || {
        open_raw_cached_source(path).map_or(0.0, |raw| analyze_intro_skip(raw, is_cancelled))
    })
}

/// Analyzes trailing low-energy/silence tail on a cached audio file on disk (call from `spawn_blocking`).
///
/// Strategy:
/// 1. Container `try_seek` to `dur - 16 s`.
/// 2. If `try_seek` fails or overshoots on a non-ISO-BMFF streamable frame file (ADTS AAC, MP3, Ogg),
///    raw byte-tail seek directly to the final ~640 KB (`< 25 ms`).
/// 3. Byte-0 full-decode fallback ONLY when `byte_len <= 3 MiB` AND `duration <= 210 s`,
///    strictly verifying actual `eof_reached` and checking `is_cancelled` every 50 ms window.
pub fn analyze_file_outro_trim(
    path: &Path,
    known_duration_secs: f64,
    is_cancelled: &dyn Fn() -> bool,
) -> f64 {
    cached_analysis(path, Some(known_duration_secs), is_cancelled, || {
        scan_file_outro(path, known_duration_secs, is_cancelled)
    })
}

fn scan_file_outro(
    path: &Path,
    known_duration_secs: f64,
    is_cancelled: &dyn Fn() -> bool,
) -> f64 {
    if is_cancelled() {
        return 0.0;
    }
    let (byte_len, head, head_len) = {
        let Ok(mut f) = File::open(path) else {
            return 0.0;
        };
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        if len == 0 {
            return 0.0;
        }
        let mut buf = [0u8; 64];
        let n = read_up_to(&mut f, &mut buf).unwrap_or(0);
        (len, buf, n)
    };
    if is_cancelled() {
        return 0.0;
    }

    let Ok(mut raw) = open_raw_cached_source(path) else {
        return 0.0;
    };
    let src_dur = raw
        .total_duration()
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let dur = known_duration_secs.max(src_dur);
    if !dur.is_finite() || dur < MIN_TRACK_DURATION_SECS {
        return 0.0;
    }

    let seek_target = (dur - OUTRO_SCAN_TAIL_SECS - 1.0).max(0.0);
    if seek_target > 1.0 && raw.try_seek(Duration::from_secs_f64(seek_target)).is_ok() {
        match scan_source_tail(&mut raw, dur, is_cancelled) {
            TailScanResult::Trim(t) => return t,
            TailScanResult::Cancelled | TailScanResult::CapHitBeforeEof => return 0.0,
            TailScanResult::Empty => {}
        }
    }
    drop(raw);

    if is_cancelled() {
        return 0.0;
    }

    if let Some(mut tail_src) = open_tail_slice_source(path, byte_len, &head[..head_len]) {
        match scan_source_tail(&mut tail_src, dur, is_cancelled) {
            TailScanResult::Trim(t) => return t,
            TailScanResult::Cancelled | TailScanResult::CapHitBeforeEof => return 0.0,
            TailScanResult::Empty => {}
        }
    }

    if is_cancelled()
        || byte_len > MAX_FALLBACK_SCAN_BYTES
        || known_duration_secs > MAX_FALLBACK_SCAN_SECS
        || dur > MAX_FALLBACK_SCAN_SECS
    {
        return 0.0;
    }

    let Ok(mut reopened) = open_raw_cached_source(path) else {
        return 0.0;
    };
    match scan_source_tail(&mut reopened, dur, is_cancelled) {
        TailScanResult::Trim(t) => t,
        TailScanResult::Cancelled | TailScanResult::CapHitBeforeEof | TailScanResult::Empty => 0.0,
    }
}

// ── Real-Time Per-Player Outgoing Bass-Swap Filter ───────────────────────────

/// Lock-free per-player handle controlling outgoing crossfade bass ducking (`0.0..=1.0`).
///
/// Every built player gets its own `Arc<BassDuckControl>` initialized to `0.0` so the
/// incoming/active track always keeps 100% full low-end punch while ONLY the outgoing
/// crossfading player sweeps its low-shelf cut (`0 dB → -14 dB`).
#[derive(Debug)]
pub struct BassDuckControl {
    progress_bits: AtomicU32,
}

impl Default for BassDuckControl {
    fn default() -> Self {
        Self {
            progress_bits: AtomicU32::new(0.0f32.to_bits()),
        }
    }
}

impl BassDuckControl {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    #[inline]
    pub fn set_progress(&self, progress: f32) {
        let clamped = if progress.is_finite() {
            progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.progress_bits
            .store(clamped.to_bits(), Ordering::Relaxed);
    }

    #[inline]
    pub fn progress(&self) -> f32 {
        let p = f32::from_bits(self.progress_bits.load(Ordering::Relaxed));
        if p.is_finite() {
            p.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    #[inline]
    pub fn reset(&self) {
        self.progress_bits
            .store(0.0f32.to_bits(), Ordering::Relaxed);
    }
}

/// Maps outgoing crossfade progress `t ∈ [0, 1]` to low-shelf attenuation in dB (`0.0..=-14.0`).
/// Uses a gentle ease-out curve `1 - (1 - t)²` so clashing sub-bass clears smoothly by midpoint.
#[inline]
fn bass_cut_db_for_progress(progress: f32) -> f32 {
    if !progress.is_finite() || progress <= 0.0 {
        return 0.0;
    }
    let t = progress.min(1.0);
    let shaped = 1.0 - (1.0 - t) * (1.0 - t);
    shaped * BASS_SWAP_MAX_CUT_DB
}

#[derive(Clone, Copy, Debug)]
struct ShelfCoefs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

const IDENTITY_COEFS: ShelfCoefs = ShelfCoefs {
    b0: 1.0,
    b1: 0.0,
    b2: 0.0,
    a1: 0.0,
    a2: 0.0,
};

/// RBJ Audio EQ Cookbook maximally-flat (`S = 1`, `Q = 1/√2`) low-shelf biquad design.
fn design_low_shelf(freq_hz: f64, db_gain: f32, sample_rate: f64) -> ShelfCoefs {
    if db_gain.abs() < 0.001 || freq_hz <= 5.0 || freq_hz >= sample_rate * 0.45 {
        return IDENTITY_COEFS;
    }
    let a = 10f64.powf(db_gain as f64 / 40.0);
    let w0 = 2.0 * PI * freq_hz / sample_rate;
    let (sin_w0, cos_w0) = w0.sin_cos();
    let alpha = sin_w0 * FRAC_1_SQRT_2;
    let beta = 2.0 * a.sqrt() * alpha;

    let ap1 = a + 1.0;
    let am1 = a - 1.0;
    let b0 = a * (ap1 - am1 * cos_w0 + beta);
    let b1 = 2.0 * a * (am1 - ap1 * cos_w0);
    let b2 = a * (ap1 - am1 * cos_w0 - beta);
    let a0 = ap1 + am1 * cos_w0 + beta;
    let a1 = -2.0 * (am1 + ap1 * cos_w0);
    let a2 = ap1 + am1 * cos_w0 - beta;

    ShelfCoefs {
        b0: b0 / a0,
        b1: b1 / a0,
        b2: b2 / a0,
        a1: a1 / a0,
        a2: a2 / a0,
    }
}

struct BassSwapFilter {
    duck: Arc<BassDuckControl>,
    dsp: Arc<DspParams>,
    rate: f64,
    channels: usize,
    cur_db: f32,
    coefs: ShelfCoefs,
    /// Inline Direct-Form II Transposed state per channel — zero heap allocation!
    state: [[f64; 2]; MAX_INLINE_CHANNELS],
    frame: u32,
    active: bool,
}

impl BassSwapFilter {
    fn new(duck: Arc<BassDuckControl>, dsp: Arc<DspParams>, rate: u32, channels: u16) -> Self {
        let rate_f = rate.max(8_000) as f64;
        let ch = (channels.max(1) as usize).min(MAX_INLINE_CHANNELS);
        let init_db = if dsp.smart_crossfade() {
            bass_cut_db_for_progress(duck.progress())
        } else {
            0.0
        };
        let coefs = design_low_shelf(BASS_SWAP_FREQ_HZ, init_db, rate_f);
        let active = init_db.abs() >= 0.001;
        Self {
            duck,
            dsp,
            rate: rate_f,
            channels: ch,
            cur_db: init_db,
            coefs,
            state: [[0.0; 2]; MAX_INLINE_CHANNELS],
            frame: 0,
            active,
        }
    }

    #[inline]
    fn update_block(&mut self) {
        let target_db = if self.dsp.smart_crossfade() {
            bass_cut_db_for_progress(self.duck.progress())
        } else {
            0.0
        };

        if !self.active && target_db == 0.0 {
            return;
        }
        self.active = true;

        let diff = target_db - self.cur_db;
        let mut moving = false;
        if diff.abs() > 0.01 {
            self.cur_db += diff * GLIDE_ALPHA;
            self.coefs = design_low_shelf(BASS_SWAP_FREQ_HZ, self.cur_db, self.rate);
            moving = true;
        } else if self.cur_db != target_db {
            self.cur_db = target_db;
            self.coefs = design_low_shelf(BASS_SWAP_FREQ_HZ, self.cur_db, self.rate);
        }

        let mut ringing = false;
        for ch_state in &mut self.state[..self.channels] {
            for d in ch_state.iter_mut() {
                if d.abs() < 1e-20 {
                    *d = 0.0;
                } else if d.abs() > 1e-9 {
                    ringing = true;
                }
            }
        }

        if !moving && !ringing && self.cur_db == 0.0 {
            self.active = false;
            self.coefs = IDENTITY_COEFS;
            self.state = [[0.0; 2]; MAX_INLINE_CHANNELS];
        }
    }

    #[inline]
    fn process(&mut self, sample: f32, channel: usize) -> f32 {
        if !sample.is_finite() {
            if channel < MAX_INLINE_CHANNELS {
                self.state[channel] = [0.0; 2];
            }
            return 0.0;
        }
        if channel == 0 {
            if self.frame.is_multiple_of(BLOCK_FRAMES) {
                self.update_block();
            }
            self.frame = self.frame.wrapping_add(1);
        }
        if !self.active || channel >= self.channels {
            return sample;
        }

        let x = sample as f64;
        let c = &self.coefs;
        let d = &mut self.state[channel];
        let y = c.b0 * x + d[0];
        d[0] = c.b1 * x - c.a1 * y + d[1];
        d[1] = c.b2 * x - c.a2 * y;

        let out = y as f32;
        if !out.is_finite() {
            *d = [0.0; 2];
            return 0.0;
        }
        out
    }

    #[inline]
    fn reset_state(&mut self) {
        self.state = [[0.0; 2]; MAX_INLINE_CHANNELS];
    }
}

/// Real-time `rodio::Source` stage applying per-player outgoing low-shelf bass ducking.
/// Completely bypassed (zero floating-point ops per sample) while `progress == 0.0` or
/// `smart_crossfade == false`.
pub struct BassSwapSource<S: Source> {
    inner: S,
    filter: BassSwapFilter,
    channels: usize,
    ch_idx: usize,
}

impl<S: Source> BassSwapSource<S> {
    pub fn new(inner: S, duck: Arc<BassDuckControl>, dsp: Arc<DspParams>) -> Self {
        let channels = inner.channels().get();
        let rate = inner.sample_rate().get();
        let filter = BassSwapFilter::new(duck, dsp, rate, channels);
        Self {
            inner,
            filter,
            channels: channels.max(1) as usize,
            ch_idx: 0,
        }
    }
}

impl<S: Source> Iterator for BassSwapSource<S> {
    type Item = f32;

    #[inline]
    fn next(&mut self) -> Option<f32> {
        let s = self.inner.next()?;
        let ch = self.ch_idx;
        self.ch_idx += 1;
        if self.ch_idx >= self.channels {
            self.ch_idx = 0;
        }
        Some(self.filter.process(s, ch))
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl<S: Source> Source for BassSwapSource<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.inner.current_span_len()
    }

    fn channels(&self) -> NonZero<u16> {
        self.inner.channels()
    }

    fn sample_rate(&self) -> NonZero<u32> {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        let res = self.inner.try_seek(pos);
        if res.is_ok() {
            self.ch_idx = 0;
            self.filter.reset_state();
        }
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Synthetic multi-segment stereo PCM `Source` with optional seek support for exact tests.
    struct SyntheticTrack {
        rate: u32,
        channels: u16,
        total_frames: usize,
        cur_frame: usize,
        cur_ch: u16,
        segments: Vec<(usize, usize, f32, f64)>, // (start_frame, end_frame, amp_linear, freq_hz)
        seekable: bool,
    }

    impl SyntheticTrack {
        fn new(
            rate: u32,
            channels: u16,
            duration_secs: f64,
            segments: Vec<(f64, f64, f32, f64)>,
            seekable: bool,
        ) -> Self {
            let total_frames = (duration_secs * rate as f64).round() as usize;
            let segs = segments
                .into_iter()
                .map(|(s, e, amp, f)| {
                    (
                        (s * rate as f64).round() as usize,
                        (e * rate as f64).round() as usize,
                        amp,
                        f,
                    )
                })
                .collect();
            Self {
                rate,
                channels,
                total_frames,
                cur_frame: 0,
                cur_ch: 0,
                segments: segs,
                seekable,
            }
        }
    }

    impl Iterator for SyntheticTrack {
        type Item = f32;

        fn next(&mut self) -> Option<f32> {
            if self.cur_frame >= self.total_frames {
                return None;
            }
            let frame = self.cur_frame;
            self.cur_ch += 1;
            if self.cur_ch >= self.channels {
                self.cur_ch = 0;
                self.cur_frame += 1;
            }
            let mut val = 0.0f32;
            for &(start, end, amp, freq) in &self.segments {
                if frame >= start && frame < end {
                    let phase = 2.0 * PI * freq * frame as f64 / self.rate as f64;
                    val += phase.sin() as f32 * amp;
                }
            }
            Some(val)
        }
    }

    impl Source for SyntheticTrack {
        fn current_span_len(&self) -> Option<usize> {
            None
        }

        fn channels(&self) -> NonZero<u16> {
            NonZero::new(self.channels).unwrap()
        }

        fn sample_rate(&self) -> NonZero<u32> {
            NonZero::new(self.rate).unwrap()
        }

        fn total_duration(&self) -> Option<Duration> {
            Some(Duration::from_secs_f64(
                self.total_frames as f64 / self.rate as f64,
            ))
        }

        fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
            if !self.seekable {
                return Err(SeekError::NotSupported {
                    underlying_source: "synthetic unseekable",
                });
            }
            let target = (pos.as_secs_f64() * self.rate as f64).round() as usize;
            self.cur_frame = target.min(self.total_frames);
            self.cur_ch = 0;
            Ok(())
        }
    }

    fn measure_steady_sine_db(
        freq_hz: f64,
        progress: f32,
        smart_enabled: bool,
    ) -> f64 {
        let rate = 48_000u32;
        let amp = 0.4f32;
        let src = SyntheticTrack::new(rate, 1, 1.0, vec![(0.0, 1.0, amp, freq_hz)], false);
        let dsp = Arc::new(DspParams::default());
        dsp.set_smart_crossfade(smart_enabled);
        let duck = BassDuckControl::new();
        duck.set_progress(progress);
        let mut stage = BassSwapSource::new(src, duck, dsp);

        let total = rate as usize;
        let mut peak = 0.0f64;
        for idx in 0..total {
            let y = stage.next().unwrap_or(0.0) as f64;
            // Measure after glide has fully converged (second half of 1 s buffer).
            if idx > total / 2 {
                peak = peak.max(y.abs());
            }
        }
        20.0 * (peak / amp as f64).log10()
    }

    #[test]
    fn intro_silence_skip_detects_onset_with_preroll_margin() {
        // 1.25 s dead silence followed by -14 dBFS (amp ~0.28) 440 Hz tone on a 60 s stereo track.
        let track = SyntheticTrack::new(
            48_000,
            2,
            60.0,
            vec![(1.25, 60.0, 0.28, 440.0)],
            true,
        );
        let skip = analyze_intro_skip(track, &|| false);
        let expected = 1.25 - INTRO_PREROLL_SECS; // 1.21 s
        assert!(
            (skip - expected).abs() < 0.02,
            "expected ~{expected:.3}s intro skip with 40ms pre-roll, got {skip:.3}s"
        );
        // Must never skip past the true musical onset at 1.25 s!
        assert!(skip <= 1.25 - 0.03);

        // Immediate music at 0.0 s must return 0.0 s.
        let instant = SyntheticTrack::new(48_000, 2, 60.0, vec![(0.0, 60.0, 0.3, 440.0)], true);
        assert_eq!(analyze_intro_skip(instant, &|| false), 0.0);

        // Quiet intentional ambient fade-in (-46 dBFS, amp ~0.007) must NOT be treated as dead air.
        let quiet_ambient =
            SyntheticTrack::new(48_000, 2, 60.0, vec![(0.0, 60.0, 0.007, 220.0)], true);
        assert_eq!(analyze_intro_skip(quiet_ambient, &|| false), 0.0);
    }

    #[test]
    fn outro_trim_detects_silent_tail_and_caps_ambient_fadeouts() {
        // 60 s track: active music 0..54.0 s, silent tail 54.0..60.0 s (6.0 s silent tail).
        let seekable = SyntheticTrack::new(48_000, 2, 60.0, vec![(0.0, 54.0, 0.25, 220.0)], true);
        let trim = analyze_outro_trim(seekable, 60.0, &|| false);
        let expected = 6.0 - OUTRO_POSTROLL_SECS; // ~5.92 s
        assert!(
            (trim - expected).abs() < 0.1,
            "expected ~{expected:.2}s outro trim, got {trim:.2}s"
        );
        let eff = effective_end_secs(60.0, trim);
        assert!((eff - (60.0 - trim)).abs() < 1e-6);

        // Unseekable fallback path on small <=210s track produces identical outro trim via the ring buffer.
        let unseekable =
            SyntheticTrack::new(48_000, 2, 60.0, vec![(0.0, 54.0, 0.25, 220.0)], false);
        let trim_unseek = analyze_outro_trim(unseekable, 60.0, &|| false);
        assert!((trim_unseek - trim).abs() < 0.06);

        // Dramatic pause at 64..66 s followed by final chord 66..68.5 s and 1.5 s tail (total 70 s):
        // backward scan must stop at 68.5 s and never chop off the final chord!
        let dramatic = SyntheticTrack::new(
            48_000,
            2,
            70.0,
            vec![(0.0, 64.0, 0.25, 220.0), (66.0, 68.5, 0.25, 330.0)],
            true,
        );
        let trim_dramatic = analyze_outro_trim(dramatic, 70.0, &|| false);
        assert!(
            (trim_dramatic - (1.5 - OUTRO_POSTROLL_SECS)).abs() < 0.1,
            "final chord must not be cut, got trim={trim_dramatic:.2}s"
        );

        // Very long quiet fade-out (entire last 15 s < -38 dBFS on a 90 s track) is capped at MAX_OUTRO_TRIM_SECS.
        let long_fade = SyntheticTrack::new(48_000, 2, 90.0, vec![(0.0, 72.0, 0.25, 220.0)], true);
        let capped = analyze_outro_trim(long_fade, 90.0, &|| false);
        assert!(
            (capped - MAX_OUTRO_TRIM_SECS).abs() < 1e-6,
            "expected cap at {MAX_OUTRO_TRIM_SECS}s, got {capped}"
        );
    }

    #[test]
    fn short_tracks_under_45s_are_never_outro_trimmed() {
        let short_track =
            SyntheticTrack::new(48_000, 2, 32.0, vec![(0.0, 20.0, 0.3, 440.0)], true);
        assert_eq!(analyze_outro_trim(short_track, 32.0, &|| false), 0.0);
        assert_eq!(effective_end_secs(32.0, 8.0), 32.0);
        assert_eq!(effective_end_secs(44.9, 5.0), 44.9);
    }

    /// Wraps a `Source` to count pulled samples and optionally hide `total_duration()` (mimicking ADTS/Opus).
    struct CountingSource<S> {
        inner: S,
        pulled_samples: Arc<std::sync::atomic::AtomicUsize>,
        hide_duration: bool,
    }

    impl<S: Source> Iterator for CountingSource<S> {
        type Item = f32;

        fn next(&mut self) -> Option<f32> {
            let v = self.inner.next()?;
            self.pulled_samples.fetch_add(1, Ordering::Relaxed);
            Some(v)
        }
    }

    impl<S: Source> Source for CountingSource<S> {
        fn current_span_len(&self) -> Option<usize> {
            self.inner.current_span_len()
        }

        fn channels(&self) -> NonZero<u16> {
            self.inner.channels()
        }

        fn sample_rate(&self) -> NonZero<u32> {
            self.inner.sample_rate()
        }

        fn total_duration(&self) -> Option<Duration> {
            if self.hide_duration {
                None
            } else {
                self.inner.total_duration()
            }
        }

        fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
            self.inner.try_seek(pos)
        }
    }

    #[test]
    fn cancellation_mid_scan_aborts_immediately_and_returns_zero() {
        use std::sync::atomic::AtomicUsize;

        // 60 s stereo track at 16 kHz (800 frames = 1600 samples per 50 ms window).
        let pulled_intro = Arc::new(AtomicUsize::new(0));
        let intro_src = CountingSource {
            inner: SyntheticTrack::new(16_000, 2, 60.0, vec![(4.0, 60.0, 0.3, 440.0)], false),
            pulled_samples: pulled_intro.clone(),
            hide_duration: false,
        };
        let checks_intro = AtomicUsize::new(0);
        let skip = analyze_intro_skip(intro_src, &|| {
            checks_intro.fetch_add(1, Ordering::Relaxed) >= 6
        });
        assert_eq!(skip, 0.0);
        // 5 windows * 1600 samples = 8000 samples (0.25 s), far below 4.0 s onset!
        assert!(
            pulled_intro.load(Ordering::Relaxed) <= 6 * 1600,
            "intro scan failed to abort early on cancellation"
        );

        // Unseekable 120 s track with 8 s silent outro: cancel after 8 windows (~0.4 s).
        let pulled_outro = Arc::new(AtomicUsize::new(0));
        let outro_src = CountingSource {
            inner: SyntheticTrack::new(16_000, 2, 120.0, vec![(0.0, 112.0, 0.3, 440.0)], false),
            pulled_samples: pulled_outro.clone(),
            hide_duration: false,
        };
        let checks_outro = AtomicUsize::new(0);
        let trim = analyze_outro_trim(outro_src, 120.0, &|| {
            checks_outro.fetch_add(1, Ordering::Relaxed) >= 9
        });
        assert_eq!(trim, 0.0);
        assert!(
            pulled_outro.load(Ordering::Relaxed) <= 9 * 1600,
            "outro scan failed to abort early on cancellation"
        );
    }

    #[test]
    fn long_60min_dj_mix_truncated_cap_hit_without_eof_returns_zero() {
        use std::sync::atomic::AtomicUsize;

        // 1) Unseekable 60-min (3600 s) DJ mix with silent breakdowns at 195..210 s and 885..900 s:
        //    must reject byte-0 fallback immediately in 0 samples and return 0.0!
        let pulled_known = Arc::new(AtomicUsize::new(0));
        let mix_known = CountingSource {
            inner: SyntheticTrack::new(
                8_000,
                1,
                3600.0,
                vec![
                    (0.0, 195.0, 0.3, 220.0),
                    (210.0, 885.0, 0.3, 220.0),
                    (900.0, 3592.0, 0.3, 220.0),
                ],
                false,
            ),
            pulled_samples: pulled_known.clone(),
            hide_duration: false,
        };
        assert_eq!(analyze_outro_trim(mix_known, 3600.0, &|| false), 0.0);
        assert_eq!(pulled_known.load(Ordering::Relaxed), 0);

        // 2) Regression for `!eof_reached` inside `collect_tail_ring`:
        //    60-min unseekable stream with unknown container duration (`None`) and under-reported
        //    metadata hint (`180 s <= 210 s`), containing dead silence right at the 210 s cap
        //    (`196..210 s`) followed by 56.5 more minutes of active DJ mix!
        //    Hits `max_scan_windows` BEFORE actual EOF (`!eof_reached`) -> MUST return 0.0!
        let pulled_cap = Arc::new(AtomicUsize::new(0));
        let mix_cap_hit = CountingSource {
            inner: SyntheticTrack::new(
                8_000,
                1,
                3600.0,
                vec![(0.0, 196.0, 0.3, 220.0), (210.0, 3600.0, 0.3, 220.0)],
                false,
            ),
            pulled_samples: pulled_cap.clone(),
            hide_duration: true,
        };
        let trim = analyze_outro_trim(mix_cap_hit, 180.0, &|| false);
        assert_eq!(
            trim, 0.0,
            "mid-mix silence at scan cap (!eof_reached) must NEVER be treated as track outro"
        );
        // Must stop right at ~210 s (`210 * 8000 = 1_680_000` + half-window probe), never decoding 60 min!
        let read = pulled_cap.load(Ordering::Relaxed);
        assert!(
            (210 * 8_000..=211 * 8_000).contains(&read),
            "expected scan to cap near 210s, read={read} samples"
        );
    }

    #[test]
    fn fast_tail_slice_scanner_decodes_large_streamable_tail_and_skips_oversized_isomp4() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "motly_opt01_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&tmp_dir).unwrap();

        // 1) Build 2,400 valid silent MPEG-1 Layer 3 frames (44.1 kHz, 128 kbps, Mono => 417 B/frame,
        //    total 1,000,800 B > TAIL_SLICE_BYTES 640 KB, ~62.69 s >= 45 s, 2,764,800 total samples).
        //    `raw_start = 1_000_800 - 655_360 = 345_440` lands mid-frame (`345_440 % 417 == 164`),
        //    exercising `find_stream_frame_sync` + `TailWindowReader` + `scan_source_tail`!
        let mp3_path = tmp_dir.join("tail_scan_test.mp3");
        let total_mp3_frames = 2_400usize;
        let mut mp3_bytes = Vec::with_capacity(total_mp3_frames * 417);
        for _ in 0..total_mp3_frames {
            mp3_bytes.extend_from_slice(&[0xFF, 0xFB, 0x90, 0xC0]);
            mp3_bytes.resize(mp3_bytes.len() + 413, 0);
        }
        std::fs::write(&mp3_path, &mp3_bytes).unwrap();

        let head = &mp3_bytes[..64];
        let pulled_tail = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let tail_src = open_tail_slice_source(&mp3_path, mp3_bytes.len() as u64, head)
            .expect("open_tail_slice_source must sync mid-stream MP3 frames");
        let mut counted_tail = CountingSource {
            inner: tail_src,
            pulled_samples: pulled_tail.clone(),
            hide_duration: false,
        };
        let tail_res = scan_source_tail(&mut counted_tail, 62.69, &|| false);
        match tail_res {
            TailScanResult::Trim(t) => assert!(
                (t - MAX_OUTRO_TRIM_SECS).abs() < 1e-6,
                "expected {MAX_OUTRO_TRIM_SECS}s trim on silent MP3 tail, got {t}"
            ),
            _ => panic!("expected TailScanResult::Trim from raw byte-tail slice"),
        }
        // Deterministically prove only the ~640 KB tail (~1,571 frames = ~1.81M samples) was decoded,
        // skipping the leading ~345 KB (~829 frames = ~955k samples)!
        let decoded_tail_samples = pulled_tail.load(Ordering::Relaxed);
        let full_track_samples = total_mp3_frames * 1_152;
        assert!(
            decoded_tail_samples > 0 && decoded_tail_samples < (full_track_samples * 72) / 100,
            "tail slice should decode only final ~640KB, got {decoded_tail_samples}/{full_track_samples} samples"
        );
        // End-to-end file API must also succeed rapidly via container seek / tail slice.
        let file_trim = analyze_file_outro_trim(&mp3_path, 62.69, &|| false);
        assert!((file_trim - MAX_OUTRO_TRIM_SECS).abs() < 1e-6);

        // 2) Verify ADTS two-frame sync skips false 0xFF 0xF1 bytes inside mid-frame payload.
        let mut adts_probe = vec![0x11, 0x22, 0xFF, 0xF1, 0x50, 0x80, 0x00, 0x1F, 0xFC, 0xAA];
        let true_off = adts_probe.len();
        // Valid 16-byte ADTS frame header (44.1 kHz, stereo, frame_len = 16 -> 0x02, 0x00) x 2:
        let frame_len = 16usize;
        let b3 = 0x80 | ((frame_len >> 11) & 0x03) as u8;
        let b4 = ((frame_len >> 3) & 0xFF) as u8;
        let b5 = (((frame_len & 0x07) << 5) | 0x1F) as u8;
        for _ in 0..2 {
            adts_probe.extend_from_slice(&[0xFF, 0xF1, 0x50, b3, b4, b5, 0xFC]);
            adts_probe.resize(adts_probe.len() + (frame_len - 7), 0x55);
        }
        assert_eq!(find_stream_frame_sync(&adts_probe), true_off);

        // 3) Oversized (>3 MiB) ISO BMFF `ftyp` file must NEVER trigger byte-0 fallback or raw tail slice.
        let mp4_path = tmp_dir.join("oversized_mix.m4a");
        let mut mp4_stub = vec![0u8; (MAX_FALLBACK_SCAN_BYTES as usize) + 4096];
        mp4_stub[0..4].copy_from_slice(&24u32.to_be_bytes());
        mp4_stub[4..8].copy_from_slice(b"ftyp");
        mp4_stub[8..16].copy_from_slice(b"iso5mp41");
        std::fs::write(&mp4_path, &mp4_stub).unwrap();
        assert!(open_tail_slice_source(&mp4_path, mp4_stub.len() as u64, &mp4_stub[..64]).is_none());
        assert_eq!(analyze_file_outro_trim(&mp4_path, 3600.0, &|| false), 0.0);

        // 4) Ogg BOS header extraction (`granule_pos == 0`) & fresh-packet `OggS` page sync.
        let make_ogg_page = |hdr_type: u8, gp: u64, payload: &[u8]| -> Vec<u8> {
            let mut p = Vec::with_capacity(28 + payload.len());
            p.extend_from_slice(b"OggS");
            p.push(0); // version
            p.push(hdr_type);
            p.extend_from_slice(&gp.to_le_bytes());
            p.extend_from_slice(&1u32.to_le_bytes()); // serial
            p.extend_from_slice(&0u32.to_le_bytes()); // seq
            p.extend_from_slice(&0u32.to_le_bytes()); // crc
            p.push(1); // 1 segment
            p.push(payload.len() as u8);
            p.extend_from_slice(payload);
            p
        };
        let bos = make_ogg_page(0x02, 0, b"OpusHead01234567890");
        let tags = make_ogg_page(0x00, 0, b"OpusTags0000");
        let audio1 = make_ogg_page(0x00, 960, &[1, 2, 3, 4]);
        let mut ogg_head = Vec::new();
        ogg_head.extend_from_slice(&bos);
        ogg_head.extend_from_slice(&tags);
        let expected_hdr_len = ogg_head.len();
        ogg_head.extend_from_slice(&audio1);
        let extracted = extract_ogg_header_prefix(&ogg_head).unwrap();
        assert_eq!(extracted.len(), expected_hdr_len);

        let mut tail_probe = vec![0xAA, 0xBB, b'O', b'g', b'g', b'S', 0x00, 0x01]; // continued / fake
        tail_probe.extend_from_slice(&make_ogg_page(0x01, 2000, &[9, 9])); // continued flag 0x01 -> skip!
        let clean_off = tail_probe.len();
        tail_probe.extend_from_slice(&make_ogg_page(0x00, 3000, &[7, 7, 7]));
        tail_probe.extend_from_slice(&make_ogg_page(0x04, 4000, &[8, 8]));
        assert_eq!(
            find_ogg_page_sync(&tail_probe, 1000, 1000 + tail_probe.len() as u64),
            Some(clean_off)
        );

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn rbj_low_shelf_attenuates_60hz_bass_while_keeping_2khz_flat() {
        let gain_60hz = measure_steady_sine_db(60.0, 1.0, true);
        let gain_2khz = measure_steady_sine_db(2_000.0, 1.0, true);
        assert!(
            gain_60hz < -11.5 && gain_60hz > -14.5,
            "expected strong ~-13..-14 dB low-shelf cut at 60 Hz, got {gain_60hz:.2} dB"
        );
        assert!(
            gain_2khz.abs() < 0.3,
            "expected flat ~0 dB passband at 2 kHz, got {gain_2khz:.2} dB"
        );

        // Midpoint crossfade (t = 0.5) should already clear substantial sub-bass (< -8 dB at 60 Hz).
        let mid_60hz = measure_steady_sine_db(60.0, 0.5, true);
        assert!(
            mid_60hz < -8.0 && mid_60hz > gain_60hz,
            "expected intermediate bass cut at t=0.5, got {mid_60hz:.2} dB"
        );
    }

    #[test]
    fn bypass_is_bit_exact_at_zero_progress_or_when_smart_disabled_and_isolates_players() {
        let dsp = Arc::new(DspParams::default());
        dsp.set_smart_crossfade(true);

        // Incoming player handle stays at 0.0 -> bit-exact sample identity.
        let incoming_duck = BassDuckControl::new();
        let src_in = SyntheticTrack::new(48_000, 2, 0.5, vec![(0.0, 0.5, 0.6, 60.0)], false);
        let expected_in: Vec<f32> = SyntheticTrack::new(
            48_000,
            2,
            0.5,
            vec![(0.0, 0.5, 0.6, 60.0)],
            false,
        )
        .collect();

        // Outgoing player shares the SAME `dsp` but has its own `outgoing_duck` at 1.0!
        let outgoing_duck = BassDuckControl::new();
        outgoing_duck.set_progress(1.0);
        let src_out = SyntheticTrack::new(48_000, 2, 0.5, vec![(0.0, 0.5, 0.6, 60.0)], false);

        let out_in: Vec<f32> = BassSwapSource::new(src_in, incoming_duck, dsp.clone()).collect();
        let out_ducked: Vec<f32> =
            BassSwapSource::new(src_out, outgoing_duck.clone(), dsp.clone()).collect();

        // Incoming player is bit-for-bit identical (100% full punchy 60 Hz bass!).
        assert_eq!(out_in, expected_in);

        // Outgoing player's 60 Hz tail is strongly attenuated.
        let tail_peak_in = out_in[out_in.len() / 2..]
            .iter()
            .fold(0.0f32, |m, s| m.max(s.abs()));
        let tail_peak_out = out_ducked[out_ducked.len() / 2..]
            .iter()
            .fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(
            tail_peak_out < tail_peak_in * 0.30,
            "outgoing 60 Hz peak ({tail_peak_out}) was not ducked vs incoming ({tail_peak_in})"
        );

        // Disabling `smart_crossfade` globally yields bit-exact bypass even if progress == 1.0.
        dsp.set_smart_crossfade(false);
        let src_disabled = SyntheticTrack::new(48_000, 2, 0.2, vec![(0.0, 0.2, 0.6, 60.0)], false);
        let expected_disabled: Vec<f32> =
            SyntheticTrack::new(48_000, 2, 0.2, vec![(0.0, 0.2, 0.6, 60.0)], false).collect();
        let out_disabled: Vec<f32> =
            BassSwapSource::new(src_disabled, outgoing_duck, dsp).collect();
        assert_eq!(out_disabled, expected_disabled);
    }

    #[test]
    fn non_finite_samples_and_progress_values_are_sanitized() {
        let dsp = Arc::new(DspParams::default());
        let duck = BassDuckControl::new();
        duck.set_progress(f32::NAN);
        assert_eq!(duck.progress(), 0.0);
        duck.set_progress(5.0);
        assert_eq!(duck.progress(), 1.0);

        let mut filter = BassSwapFilter::new(duck, dsp, 48_000, 2);
        assert_eq!(filter.process(f32::NAN, 0), 0.0);
        assert_eq!(filter.process(f32::INFINITY, 1), 0.0);
        assert!(filter.process(0.5, 0).is_finite());
    }
}
