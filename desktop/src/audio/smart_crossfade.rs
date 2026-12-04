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
use std::num::NonZero;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use rodio::source::SeekError;
use rodio::Source;

use crate::audio::decode::open_raw_cached_source;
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
const MAX_FALLBACK_SCAN_SECS: f64 = 15.0 * 60.0;

const BASS_SWAP_FREQ_HZ: f64 = 170.0;
const BASS_SWAP_MAX_CUT_DB: f32 = -14.0;
const BLOCK_FRAMES: u32 = 64;
const GLIDE_ALPHA: f32 = 0.12;
const MAX_INLINE_CHANNELS: usize = 8;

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
pub fn analyze_intro_skip<S: Source>(mut source: S) -> f64 {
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

fn collect_tail_ring<S: Source>(
    source: &mut S,
    win_samples: usize,
    tail_windows: usize,
    max_scan_windows: usize,
) -> (Vec<f64>, usize, usize) {
    let mut ring = vec![0.0f64; tail_windows];
    let mut write_idx = 0usize;
    let mut ring_count = 0usize;

    for _ in 0..max_scan_windows {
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
        // Ignore tiny sub-half-window codec padding fragments at EOF.
        if count * 2 >= win_samples {
            ring[write_idx] = sum_sq / count as f64;
            write_idx = (write_idx + 1) % tail_windows;
            if ring_count < tail_windows {
                ring_count += 1;
            }
        }
        if count < win_samples {
            break;
        }
    }
    (ring, write_idx, ring_count)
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

fn analyze_outro_trim_reopenable<S, F>(
    mut source: S,
    known_duration_secs: f64,
    mut reopen: F,
) -> f64
where
    S: Source,
    F: FnMut() -> Option<S>,
{
    let src_dur = source
        .total_duration()
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let dur = known_duration_secs.max(src_dur);
    if !dur.is_finite() || dur < MIN_TRACK_DURATION_SECS {
        return 0.0;
    }

    let channels = source.channels().get().max(1) as usize;
    let rate = source.sample_rate().get().max(1);
    let win_frames = ((rate as f64 * RMS_WINDOW_SECS).round() as usize).max(1);
    let win_samples = win_frames.saturating_mul(channels).max(1);
    let win_secs = win_frames as f64 / rate as f64;
    let tail_windows = ((OUTRO_SCAN_TAIL_SECS / win_secs).round() as usize).max(1);
    let max_scan_windows = ((MAX_FALLBACK_SCAN_SECS / win_secs).round() as usize).max(tail_windows);

    let seek_target = (dur - OUTRO_SCAN_TAIL_SECS - 1.0).max(0.0);
    if seek_target > 1.0 {
        if source.try_seek(Duration::from_secs_f64(seek_target)).is_err() {
            if let Some(reopened) = reopen() {
                source = reopened;
            }
        } else {
            let (ring, write_idx, ring_count) =
                collect_tail_ring(&mut source, win_samples, tail_windows, max_scan_windows);
            if ring_count > 0 {
                return compute_outro_trim_from_ring(&ring, write_idx, ring_count, win_secs, dur);
            }
            let Some(reopened) = reopen() else {
                return 0.0;
            };
            source = reopened;
        }
    }

    let (ring, write_idx, ring_count) =
        collect_tail_ring(&mut source, win_samples, tail_windows, max_scan_windows);
    compute_outro_trim_from_ring(&ring, write_idx, ring_count, win_secs, dur)
}

#[cfg(test)]
pub fn analyze_outro_trim<S: Source>(source: S, known_duration_secs: f64) -> f64 {
    analyze_outro_trim_reopenable(source, known_duration_secs, || None)
}

/// Analyzes leading silence on a cached audio file on disk (call from `spawn_blocking`).
pub fn analyze_file_intro_skip(path: &Path) -> f64 {
    let Ok(raw) = open_raw_cached_source(path) else {
        return 0.0;
    };
    analyze_intro_skip(raw)
}

/// Analyzes trailing low-energy/silence tail on a cached audio file on disk (call from `spawn_blocking`).
/// Falls back cleanly to streaming from 0.0 s if container seeking is unsupported or overshoots.
pub fn analyze_file_outro_trim(path: &Path, known_duration_secs: f64) -> f64 {
    let Ok(raw) = open_raw_cached_source(path) else {
        return 0.0;
    };
    analyze_outro_trim_reopenable(raw, known_duration_secs, || open_raw_cached_source(path).ok())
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
        let skip = analyze_intro_skip(track);
        let expected = 1.25 - INTRO_PREROLL_SECS; // 1.21 s
        assert!(
            (skip - expected).abs() < 0.02,
            "expected ~{expected:.3}s intro skip with 40ms pre-roll, got {skip:.3}s"
        );
        // Must never skip past the true musical onset at 1.25 s!
        assert!(skip <= 1.25 - 0.03);

        // Immediate music at 0.0 s must return 0.0 s.
        let instant = SyntheticTrack::new(48_000, 2, 60.0, vec![(0.0, 60.0, 0.3, 440.0)], true);
        assert_eq!(analyze_intro_skip(instant), 0.0);

        // Quiet intentional ambient fade-in (-46 dBFS, amp ~0.007) must NOT be treated as dead air.
        let quiet_ambient =
            SyntheticTrack::new(48_000, 2, 60.0, vec![(0.0, 60.0, 0.007, 220.0)], true);
        assert_eq!(analyze_intro_skip(quiet_ambient), 0.0);
    }

    #[test]
    fn outro_trim_detects_silent_tail_and_caps_ambient_fadeouts() {
        // 60 s track: active music 0..54.0 s, silent tail 54.0..60.0 s (6.0 s silent tail).
        let seekable = SyntheticTrack::new(48_000, 2, 60.0, vec![(0.0, 54.0, 0.25, 220.0)], true);
        let trim = analyze_outro_trim(seekable, 60.0);
        let expected = 6.0 - OUTRO_POSTROLL_SECS; // ~5.92 s
        assert!(
            (trim - expected).abs() < 0.1,
            "expected ~{expected:.2}s outro trim, got {trim:.2}s"
        );
        let eff = effective_end_secs(60.0, trim);
        assert!((eff - (60.0 - trim)).abs() < 1e-6);

        // Unseekable fallback path produces identical outro trim via the ring buffer.
        let unseekable =
            SyntheticTrack::new(48_000, 2, 60.0, vec![(0.0, 54.0, 0.25, 220.0)], false);
        let trim_unseek = analyze_outro_trim(unseekable, 60.0);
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
        let trim_dramatic = analyze_outro_trim(dramatic, 70.0);
        assert!(
            (trim_dramatic - (1.5 - OUTRO_POSTROLL_SECS)).abs() < 0.1,
            "final chord must not be cut, got trim={trim_dramatic:.2}s"
        );

        // Very long quiet fade-out (entire last 15 s < -38 dBFS on a 90 s track) is capped at MAX_OUTRO_TRIM_SECS.
        let long_fade = SyntheticTrack::new(48_000, 2, 90.0, vec![(0.0, 72.0, 0.25, 220.0)], true);
        let capped = analyze_outro_trim(long_fade, 90.0);
        assert!(
            (capped - MAX_OUTRO_TRIM_SECS).abs() < 1e-6,
            "expected cap at {MAX_OUTRO_TRIM_SECS}s, got {capped}"
        );
    }

    #[test]
    fn short_tracks_under_45s_are_never_outro_trimmed() {
        let short_track =
            SyntheticTrack::new(48_000, 2, 32.0, vec![(0.0, 20.0, 0.3, 440.0)], true);
        assert_eq!(analyze_outro_trim(short_track, 32.0), 0.0);
        assert_eq!(effective_end_secs(32.0, 8.0), 32.0);
        assert_eq!(effective_end_secs(44.9, 5.0), 44.9);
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
