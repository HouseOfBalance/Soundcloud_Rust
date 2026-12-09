//! Pure-Rust WSOLA (Waveform-Similarity Overlap-Add) time-stretcher wrapping any `rodio::Source`.
//!
//! Changes playback tempo **without** changing pitch when "Keep pitch" is enabled
//! (`DspParams::tempo() != 1.0`). Design:
//! - 2048-frame Hann windows (≈43 ms @ 48 kHz) with 50 % overlap; for each output hop the
//!   analysis frame is chosen within ±¼ window of its ideal position by maximising the
//!   normalised cross-correlation with the natural continuation of the previous frame
//!   (coarse decimated search + fine refinement on a mono downmix → a few MFLOP/s).
//! - Glitch-free mode switches: entering starts with an unwindowed first hop that continues the
//!   passthrough signal exactly; leaving drains the buffered input from the natural continuation
//!   point, which is sample-identical to the overlap-add result at tempo 1.0.
//! - Complete bypass (zero extra work and zero heap allocations) at 1.0× and when "Keep pitch" is off.
//! - Lazy allocation: WSOLA buffers are allocated once only when `Mode::Active` is actually entered,
//!   and the 2048-point Hann window is cached process-wide via `OnceLock`.

use std::f32::consts::PI;
use std::num::NonZero;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rodio::source::SeekError;
use rodio::Source;

use crate::audio::dsp::DspParams;

const WIN_512_FRAMES: usize = 512;
const WIN_1024_FRAMES: usize = 1024;
const WIN_2048_FRAMES: usize = 2048;
const WIN_4096_FRAMES: usize = 4096;
const WIN_8192_FRAMES: usize = 8192;
/// Frames passed through between two tempo checks while bypassed.
const CHECK_FRAMES: usize = 256;
/// Tempo deviation from 1.0 below which the stretcher is bypassed.
const UNITY_EPS: f32 = 0.005;

/// Scales WSOLA Hann window length dynamically (`~43..64 ms`) from `8 kHz` Bluetooth HFP
/// up to `192 kHz` studio DACs.
fn win_frames_for_rate(rate: u32) -> usize {
    if rate < 14_000 {
        WIN_512_FRAMES
    } else if rate < 28_000 {
        WIN_1024_FRAMES
    } else if rate < 64_000 {
        WIN_2048_FRAMES
    } else if rate < 128_000 {
        WIN_4096_FRAMES
    } else {
        WIN_8192_FRAMES
    }
}

fn hann_window(n: usize) -> &'static [f32] {
    static WIN_512: OnceLock<Box<[f32]>> = OnceLock::new();
    static WIN_1024: OnceLock<Box<[f32]>> = OnceLock::new();
    static WIN_2048: OnceLock<Box<[f32]>> = OnceLock::new();
    static WIN_4096: OnceLock<Box<[f32]>> = OnceLock::new();
    static WIN_8192: OnceLock<Box<[f32]>> = OnceLock::new();
    let build = |len: usize| -> Box<[f32]> {
        (0..len)
            .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / len as f32).cos())
            .collect::<Vec<f32>>()
            .into_boxed_slice()
    };
    match n {
        WIN_512_FRAMES => WIN_512.get_or_init(|| build(WIN_512_FRAMES)),
        WIN_1024_FRAMES => WIN_1024.get_or_init(|| build(WIN_1024_FRAMES)),
        WIN_4096_FRAMES => WIN_4096.get_or_init(|| build(WIN_4096_FRAMES)),
        WIN_8192_FRAMES => WIN_8192.get_or_init(|| build(WIN_8192_FRAMES)),
        _ => WIN_2048.get_or_init(|| build(WIN_2048_FRAMES)),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Bypass,
    Active,
    Draining,
}

struct WsolaState {
    ch: usize,
    n: usize,
    hs: usize,
    delta: usize,
    window: &'static [f32],
    buf: Vec<f32>,
    cap: usize,
    compact_threshold: usize,
    buf_base: u64,
    buf_frames: usize,
    inner_done: bool,
    end_frame: u64,
    ana_pos: f64,
    prev_pos: u64,
    tail: Vec<f32>,
    out: Vec<f32>,
    out_len: usize,
    out_pos: usize,
    drain_pos: u64,
    nat_mono: Vec<f32>,
    cand_mono: Vec<f32>,
}

impl WsolaState {
    fn new(ch: usize, n: usize) -> Self {
        let hs = n / 2;
        let delta = n / 4;
        let cap = 4 * n + 4 * delta;
        let compact_threshold = 2 * n;
        Self {
            ch,
            n,
            hs,
            delta,
            window: hann_window(n),
            buf: vec![0.0; cap * ch],
            cap,
            compact_threshold,
            buf_base: 0,
            buf_frames: 0,
            inner_done: false,
            end_frame: 0,
            ana_pos: 0.0,
            prev_pos: 0,
            tail: vec![0.0; hs * ch],
            out: vec![0.0; hs * ch],
            out_len: 0,
            out_pos: 0,
            drain_pos: 0,
            nat_mono: vec![0.0; hs],
            cand_mono: vec![0.0; 2 * delta + hs + 1],
        }
    }

    fn reset(&mut self) {
        self.buf_base = 0;
        self.buf_frames = 0;
        self.out_len = 0;
        self.out_pos = 0;
        self.inner_done = false;
        self.end_frame = 0;
    }

    #[inline]
    fn sample(&self, frame: u64, c: usize) -> f32 {
        if frame < self.buf_base {
            return 0.0;
        }
        let off = (frame - self.buf_base) as usize;
        if off >= self.buf_frames {
            return 0.0;
        }
        self.buf[off * self.ch + c]
    }

    #[inline]
    fn mono(&self, frame: u64) -> f32 {
        (0..self.ch).map(|c| self.sample(frame, c)).sum()
    }

    /// Pulls input frames until absolute frame `target_end` is buffered (bounded by capacity).
    /// Past the end of the inner source, zero frames are appended.
    fn fill_to<S: Source>(&mut self, inner: &mut S, target_end: u64) {
        while self.buf_base + (self.buf_frames as u64) < target_end && self.buf_frames < self.cap {
            let off = self.buf_frames * self.ch;
            if self.inner_done {
                self.buf[off..off + self.ch].fill(0.0);
            } else {
                for c in 0..self.ch {
                    match inner.next() {
                        Some(v) => self.buf[off + c] = if v.is_finite() { v } else { 0.0 },
                        None => {
                            self.inner_done = true;
                            self.end_frame =
                                self.buf_base + self.buf_frames as u64 + u64::from(c > 0);
                            self.buf[off + c..off + self.ch].fill(0.0);
                            break;
                        }
                    }
                }
            }
            self.buf_frames += 1;
        }
    }

    fn compact(&mut self, keep_from: u64) {
        if keep_from <= self.buf_base {
            return;
        }
        let drop = ((keep_from - self.buf_base) as usize).min(self.buf_frames);
        if drop == 0 {
            return;
        }
        self.buf
            .copy_within(drop * self.ch..self.buf_frames * self.ch, 0);
        self.buf_frames -= drop;
        self.buf_base += drop as u64;
    }

    /// Starts stretching from the next input frame; the first hop is emitted unwindowed so it
    /// continues the passthrough signal without a dip.
    fn enter_active<S: Source>(&mut self, inner: &mut S, tempo: f32) {
        self.buf_base = 0;
        self.buf_frames = 0;
        self.inner_done = false;
        self.end_frame = 0;
        self.fill_to(inner, self.n as u64);
        let (hs, ch) = (self.hs, self.ch);
        for f in 0..hs {
            for c in 0..ch {
                self.out[f * ch + c] = self.sample(f as u64, c);
                self.tail[f * ch + c] = self.window[hs + f] * self.sample((hs + f) as u64, c);
            }
        }
        self.prev_pos = 0;
        self.ana_pos = f64::from(tempo) * hs as f64;
        self.out_len = hs * ch;
        self.out_pos = 0;
    }

    fn score(&self, off: usize, step: usize) -> f32 {
        let mut num = 0.0f32;
        let mut energy = 1e-9f32;
        let mut i = 0;
        while i < self.hs {
            let a = self.cand_mono[off + i];
            num += a * self.nat_mono[i];
            energy += a * a;
            i += step;
        }
        num / energy.sqrt()
    }

    /// Emits one synthesis hop. Returns `false` when this was the final (flush) block.
    fn produce_block<S: Source>(&mut self, inner: &mut S, tempo: f32) -> bool {
        let (hs, n, delta, ch) = (self.hs as u64, self.n as u64, self.delta as u64, self.ch);
        let ideal = self.ana_pos.max(0.0).round() as u64;
        let nat = self.prev_pos + hs;

        if self.inner_done && ideal >= self.end_frame && nat >= self.end_frame {
            self.out[..self.hs * ch].copy_from_slice(&self.tail);
            self.out_len = self.hs * ch;
            self.out_pos = 0;
            return false;
        }

        let needed_end = (ideal + delta + n).max(nat + hs);
        if needed_end.saturating_sub(self.buf_base) as usize > self.cap {
            self.compact(ideal.saturating_sub(delta).min(nat));
        }
        self.fill_to(inner, needed_end);

        let lo = ideal.saturating_sub(delta).max(self.buf_base);
        let hi = (ideal + delta).max(lo);
        let range = (hi - lo) as usize;
        let mut i = 0usize;
        while i < self.hs {
            self.nat_mono[i] = self.mono(nat + i as u64);
            i += 1;
        }
        let span = (range + self.hs).min(self.cand_mono.len());
        let mut j = 0usize;
        while j < span {
            self.cand_mono[j] = self.mono(lo + j as u64);
            j += 1;
        }
        let range = range.min(span - self.hs);

        // Scale decimated search strides with window length so CPU cost stays O(1) per hop
        // across 8 kHz..192 kHz while keeping ~0.08 ms correlation time resolution.
        let scale = (self.n / WIN_512_FRAMES).max(1);
        let coarse_hop = scale;
        let coarse_step = scale * 2;
        let fine_rad = coarse_hop.max(2) - 1;
        let fine_step = (scale / 2).max(1);

        // Coarse decimated search, ties keep the ideal (tempo-exact) position.
        let mut best_off = ((ideal.max(lo) - lo) as usize).min(range);
        let mut best = self.score(best_off, coarse_step);
        let mut off = 0usize;
        while off <= range {
            let s = self.score(off, coarse_step);
            if s > best {
                best = s;
                best_off = off;
            }
            off += coarse_hop;
        }
        // Fine refinement around the coarse winner.
        let r_lo = best_off.saturating_sub(fine_rad);
        let r_hi = (best_off + fine_rad).min(range);
        let mut fine_best = self.score(best_off, fine_step);
        for cand in r_lo..=r_hi {
            let s = self.score(cand, fine_step);
            if s > fine_best {
                fine_best = s;
                best_off = cand;
            }
        }

        let p = lo + best_off as u64;
        let mut f = 0usize;
        while f < self.hs {
            let w_in = self.window[f];
            let w_out = self.window[self.hs + f];
            for c in 0..ch {
                let idx = f * ch + c;
                self.out[idx] = self.tail[idx] + w_in * self.sample(p + f as u64, c);
                self.tail[idx] = w_out * self.sample(p + hs + f as u64, c);
            }
            f += 1;
        }
        self.prev_pos = p;
        self.ana_pos += f64::from(tempo) * hs as f64;
        self.out_len = self.hs * ch;
        self.out_pos = 0;

        let next_ideal = self.ana_pos.max(0.0).round() as u64;
        let keep_from = next_ideal.saturating_sub(delta).min(p + hs);
        if keep_from.saturating_sub(self.buf_base) as usize >= self.compact_threshold {
            self.compact(keep_from);
        }
        true
    }

    /// Copies up to one hop of buffered input (from the natural continuation point) after leaving
    /// active mode. Returns `false` once the buffer is exhausted.
    fn drain_block(&mut self) -> bool {
        let mut buf_end = self.buf_base + self.buf_frames as u64;
        if self.inner_done {
            buf_end = buf_end.min(self.end_frame);
        }
        if self.drain_pos >= buf_end {
            return false;
        }
        let frames = ((buf_end - self.drain_pos) as usize).min(self.hs);
        for f in 0..frames {
            for c in 0..self.ch {
                self.out[f * self.ch + c] = self.sample(self.drain_pos + f as u64, c);
            }
        }
        self.drain_pos += frames as u64;
        self.out_len = frames * self.ch;
        self.out_pos = 0;
        true
    }
}

pub struct TimeStretchSource<S: Source> {
    inner: S,
    params: Arc<DspParams>,
    ch: usize,
    n: usize,
    hs: usize,
    mode: Mode,
    pass_samples: usize,
    finished: bool,
    wsola: Option<Box<WsolaState>>,
}

impl<S: Source> TimeStretchSource<S> {
    pub fn new(inner: S, params: Arc<DspParams>) -> Self {
        let ch = inner.channels().get().max(1) as usize;
        let rate = inner.sample_rate().get();
        let n = win_frames_for_rate(rate);
        let hs = n / 2;
        // Pre-allocate off the real-time audio callback when pitch-locked speed != 1.0 is already active.
        let wsola = ((params.tempo() - 1.0).abs() > UNITY_EPS)
            .then(|| Box::new(WsolaState::new(ch, n)));
        Self {
            inner,
            params,
            ch,
            n,
            hs,
            mode: Mode::Bypass,
            pass_samples: 0,
            finished: false,
            wsola,
        }
    }

    #[cfg(test)]
    fn win_frames(&self) -> usize {
        self.n
    }

    #[cfg(test)]
    fn is_wsola_allocated(&self) -> bool {
        self.wsola.is_some()
    }

    /// Checks `DspParams` and lazily initializes `WsolaState` only upon transitioning into
    /// `Mode::Active` (`keep_pitch == true` and `|speed - 1.0| > UNITY_EPS`).
    fn update_mode(&mut self) {
        let tempo = self.params.tempo();
        match self.mode {
            Mode::Bypass => {
                if (tempo - 1.0).abs() > UNITY_EPS {
                    let (ch, n) = (self.ch, self.n);
                    let ws = self
                        .wsola
                        .get_or_insert_with(|| Box::new(WsolaState::new(ch, n)));
                    ws.enter_active(&mut self.inner, tempo.clamp(0.5, 2.0));
                    self.mode = Mode::Active;
                }
            }
            Mode::Active => {
                if (tempo - 1.0).abs() <= UNITY_EPS {
                    self.mode = Mode::Draining;
                    if let Some(ws) = self.wsola.as_deref_mut() {
                        ws.drain_pos = ws.prev_pos + self.hs as u64;
                    }
                }
            }
            Mode::Draining => {}
        }
    }

    fn reset_state(&mut self) {
        self.mode = Mode::Bypass;
        self.pass_samples = 0;
        self.finished = false;
        if let Some(ws) = self.wsola.as_deref_mut() {
            ws.reset();
        }
    }

    fn next_slow(&mut self) -> Option<f32> {
        loop {
            if let Some(ws) = self.wsola.as_deref_mut() {
                if ws.out_pos < ws.out_len {
                    let v = ws.out[ws.out_pos];
                    ws.out_pos += 1;
                    return Some(v);
                }
            }
            if self.finished {
                return None;
            }
            match self.mode {
                Mode::Bypass => {
                    self.update_mode();
                    if self.mode == Mode::Bypass {
                        return match self.inner.next() {
                            Some(v) => {
                                self.pass_samples += 1;
                                if self.pass_samples >= CHECK_FRAMES * self.ch {
                                    self.pass_samples = 0;
                                }
                                Some(v)
                            }
                            None => {
                                self.finished = true;
                                None
                            }
                        };
                    }
                }
                Mode::Active => {
                    self.update_mode();
                    if self.mode != Mode::Active {
                        continue;
                    }
                    let tempo = self.params.tempo().clamp(0.5, 2.0);
                    let ws = self
                        .wsola
                        .as_deref_mut()
                        .expect("WsolaState initialized in Active mode");
                    if !ws.produce_block(&mut self.inner, tempo) {
                        self.finished = true;
                    }
                }
                Mode::Draining => {
                    let ws = self
                        .wsola
                        .as_deref_mut()
                        .expect("WsolaState initialized in Draining mode");
                    if !ws.drain_block() {
                        let inner_done = ws.inner_done;
                        ws.reset();
                        self.mode = Mode::Bypass;
                        self.pass_samples = 0;
                        if inner_done {
                            self.finished = true;
                        }
                    }
                }
            }
        }
    }
}

impl<S: Source> Iterator for TimeStretchSource<S> {
    type Item = f32;

    #[inline]
    fn next(&mut self) -> Option<f32> {
        if self.mode == Mode::Bypass {
            if self.finished {
                return None;
            }
            if self.pass_samples == 0 {
                self.update_mode();
                if self.mode != Mode::Bypass {
                    return self.next_slow();
                }
            }
            match self.inner.next() {
                Some(v) => {
                    self.pass_samples += 1;
                    if self.pass_samples >= CHECK_FRAMES * self.ch {
                        self.pass_samples = 0;
                    }
                    Some(v)
                }
                None => {
                    self.finished = true;
                    None
                }
            }
        } else {
            self.next_slow()
        }
    }
}

impl<S: Source> Source for TimeStretchSource<S> {
    fn current_span_len(&self) -> Option<usize> {
        let has_pending = self
            .wsola
            .as_deref()
            .is_some_and(|ws| ws.out_pos < ws.out_len);
        if self.finished && !has_pending {
            return Some(0);
        }
        match self.mode {
            Mode::Bypass => self.inner.current_span_len(),
            Mode::Active | Mode::Draining => Some(self.hs * self.ch),
        }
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
            self.reset_state();
        }
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct VecSource {
        data: Vec<f32>,
        pos: usize,
        channels: u16,
    }

    impl Iterator for VecSource {
        type Item = f32;
        fn next(&mut self) -> Option<f32> {
            let v = self.data.get(self.pos).copied();
            self.pos += 1;
            v
        }
    }

    impl Source for VecSource {
        fn current_span_len(&self) -> Option<usize> {
            None
        }
        fn channels(&self) -> NonZero<u16> {
            NonZero::new(self.channels).unwrap()
        }
        fn sample_rate(&self) -> NonZero<u32> {
            NonZero::new(48_000).unwrap()
        }
        fn total_duration(&self) -> Option<Duration> {
            None
        }
    }

    fn sine(freq: f32, secs: f32, channels: u16) -> Vec<f32> {
        let frames = (48_000.0 * secs) as usize;
        let mut v = Vec::with_capacity(frames * channels as usize);
        for k in 0..frames {
            let s = (2.0 * PI * freq * k as f32 / 48_000.0).sin() * 0.5;
            for _ in 0..channels {
                v.push(s);
            }
        }
        v
    }

    fn params(speed: f32, keep_pitch: bool) -> Arc<DspParams> {
        let p = Arc::new(DspParams::default());
        p.set_speed(speed);
        p.set_keep_pitch(keep_pitch);
        p
    }

    fn stretch(data: Vec<f32>, channels: u16, p: Arc<DspParams>) -> Vec<f32> {
        TimeStretchSource::new(
            VecSource {
                data,
                pos: 0,
                channels,
            },
            p,
        )
        .collect()
    }

    #[test]
    fn unity_tempo_and_pitch_mode_off_are_bit_exact_bypass() {
        let input = sine(440.0, 0.5, 2);
        assert_eq!(stretch(input.clone(), 2, params(1.0, true)), input);
        assert_eq!(stretch(input.clone(), 2, params(1.5, false)), input);
    }

    #[test]
    fn double_tempo_halves_output_length() {
        let input = sine(330.0, 2.0, 2);
        let in_frames = input.len() / 2;
        let out = stretch(input, 2, params(2.0, true));
        assert_eq!(out.len() % 2, 0, "output must stay frame aligned");
        let out_frames = out.len() / 2;
        let expected = in_frames / 2;
        assert!(
            out_frames.abs_diff(expected) <= 4096,
            "expected ~{expected} frames, got {out_frames}"
        );
    }

    #[test]
    fn half_tempo_doubles_output_length() {
        let input = sine(330.0, 1.0, 1);
        let in_frames = input.len();
        let out = stretch(input, 1, params(0.5, true));
        let expected = in_frames * 2;
        assert!(
            out.len().abs_diff(expected) <= 4096,
            "expected ~{expected} frames, got {}",
            out.len()
        );
        assert!(out.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
    }

    #[test]
    fn stretched_audio_keeps_its_pitch() {
        let input = sine(440.0, 2.0, 1);
        let out = stretch(input, 1, params(1.5, true));
        // Skip edges, count zero crossings over the steady middle part.
        let mid = &out[4096..out.len() - 4096];
        let crossings = mid
            .windows(2)
            .filter(|w| (w[0] <= 0.0) != (w[1] <= 0.0))
            .count();
        let secs = mid.len() as f32 / 48_000.0;
        let freq = crossings as f32 / 2.0 / secs;
        assert!((freq - 440.0).abs() < 25.0, "pitch drifted to {freq} Hz");
    }

    #[test]
    fn switching_back_to_unity_drains_without_losing_audio() {
        let p = params(1.25, true);
        let input: Vec<f32> = (0..48_000).map(|k| (k as f32 * 0.01).sin() * 0.3).collect();
        let mut src = TimeStretchSource::new(
            VecSource {
                data: input,
                pos: 0,
                channels: 1,
            },
            p.clone(),
        );
        let first: Vec<f32> = src.by_ref().take(8_000).collect();
        assert_eq!(first.len(), 8_000);
        p.set_speed(1.0);
        let rest: Vec<f32> = src.collect();
        let total = first.len() + rest.len();
        // 8 000 output frames at 1.25x consumed ~10 000 input frames.
        assert!(total > 44_000 && total < 48_500, "unexpected total {total}");
    }

    #[test]
    fn bypass_mode_is_zero_alloc_across_playback_and_seek() {
        struct SeekableVecSource {
            data: Vec<f32>,
            pos: usize,
            channels: u16,
        }
        impl Iterator for SeekableVecSource {
            type Item = f32;
            fn next(&mut self) -> Option<f32> {
                let v = self.data.get(self.pos).copied();
                if v.is_some() {
                    self.pos += 1;
                }
                v
            }
        }
        impl Source for SeekableVecSource {
            fn current_span_len(&self) -> Option<usize> {
                None
            }
            fn channels(&self) -> NonZero<u16> {
                NonZero::new(self.channels).unwrap()
            }
            fn sample_rate(&self) -> NonZero<u32> {
                NonZero::new(48_000).unwrap()
            }
            fn total_duration(&self) -> Option<Duration> {
                None
            }
            fn try_seek(&mut self, _pos: Duration) -> Result<(), SeekError> {
                self.pos = 0;
                Ok(())
            }
        }

        let input = sine(440.0, 0.5, 2);
        // Speed 1.5x with keep_pitch == false stays in Mode::Bypass with zero WSOLA allocations.
        let mut src = TimeStretchSource::new(
            SeekableVecSource {
                data: input.clone(),
                pos: 0,
                channels: 2,
            },
            params(1.5, false),
        );
        assert!(!src.is_wsola_allocated());
        let first_half: Vec<f32> = src.by_ref().take(4_096).collect();
        assert_eq!(first_half.as_slice(), &input[..4_096]);
        assert!(!src.is_wsola_allocated());

        src.try_seek(Duration::ZERO).expect("seek must succeed");
        assert!(!src.is_wsola_allocated());
        let full: Vec<f32> = src.by_ref().collect();
        assert_eq!(full, input);
        assert!(!src.is_wsola_allocated());
    }

    #[test]
    fn lazy_activation_when_keep_pitch_flips_true_and_deferred_compaction() {
        let p = params(1.5, false);
        // 3 seconds stereo (~288k samples) exercises multiple >=4096-frame compactions.
        let input = sine(440.0, 3.0, 2);
        let mut src = TimeStretchSource::new(
            VecSource {
                data: input.clone(),
                pos: 0,
                channels: 2,
            },
            p.clone(),
        );
        assert!(!src.is_wsola_allocated());

        // Consume 4,096 stereo samples in bypass mode: bit-exact & still zero-alloc.
        let bypassed: Vec<f32> = src.by_ref().take(4_096).collect();
        assert_eq!(bypassed.as_slice(), &input[..4_096]);
        assert!(!src.is_wsola_allocated());

        // Flip keep_pitch on mid-stream -> lazily allocates WsolaState and stretches remaining ~2.96s at 1.5x.
        p.set_keep_pitch(true);
        let stretched: Vec<f32> = src.by_ref().collect();
        assert!(src.is_wsola_allocated());
        assert_eq!(stretched.len() % 2, 0, "must stay stereo frame-aligned");
        assert!(stretched.iter().all(|s| s.is_finite() && s.abs() <= 1.0));

        let remaining_in_frames = (input.len() - 4_096) / 2;
        let expected_out_frames = (remaining_in_frames as f64 / 1.5) as usize;
        let actual_out_frames = stretched.len() / 2;
        assert!(
            actual_out_frames.abs_diff(expected_out_frames) <= 4_096,
            "expected ~{expected_out_frames} stretched frames, got {actual_out_frames}"
        );
    }

    #[test]
    fn wsola_scales_window_across_8k_to_192k_with_glitch_free_pitch_locked_output() {
        struct RateVecSource {
            data: Vec<f32>,
            pos: usize,
            channels: u16,
            rate: u32,
        }
        impl Iterator for RateVecSource {
            type Item = f32;
            fn next(&mut self) -> Option<f32> {
                let v = self.data.get(self.pos).copied();
                if v.is_some() {
                    self.pos += 1;
                }
                v
            }
        }
        impl Source for RateVecSource {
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
                None
            }
        }

        // Verify all 5 sample-rate window tiers explicitly.
        assert_eq!(win_frames_for_rate(8_000), 512);
        assert_eq!(win_frames_for_rate(11_025), 512);
        assert_eq!(win_frames_for_rate(16_000), 1024);
        assert_eq!(win_frames_for_rate(22_050), 1024);
        assert_eq!(win_frames_for_rate(32_000), 2048);
        assert_eq!(win_frames_for_rate(44_100), 2048);
        assert_eq!(win_frames_for_rate(48_000), 2048);
        assert_eq!(win_frames_for_rate(88_200), 4096);
        assert_eq!(win_frames_for_rate(96_000), 4096);
        assert_eq!(win_frames_for_rate(176_400), 8192);
        assert_eq!(win_frames_for_rate(192_000), 8192);

        for (rate, channels, expected_win) in [
            (8_000u32, 1u16, 512usize),
            (16_000, 1, 1024),
            (44_100, 2, 2048),
            (96_000, 2, 4096),
            (192_000, 2, 8192),
        ] {
            let secs = 1.0f32;
            let freq = 440.0f32;
            let in_frames = (rate as f32 * secs) as usize;
            let mut input = Vec::with_capacity(in_frames * channels as usize);
            for k in 0..in_frames {
                let s = (2.0 * PI * freq * k as f32 / rate as f32).sin() * 0.5;
                for _ in 0..channels {
                    input.push(s);
                }
            }

            let src = TimeStretchSource::new(
                RateVecSource {
                    data: input,
                    pos: 0,
                    channels,
                    rate,
                },
                params(1.5, true),
            );
            assert_eq!(src.win_frames(), expected_win, "wrong window at {rate} Hz");
            let out: Vec<f32> = src.collect();

            let ch = channels as usize;
            assert_eq!(out.len() % ch, 0, "must stay frame-aligned at {rate} Hz");
            let out_frames = out.len() / ch;
            let expected_out = (in_frames as f64 / 1.5) as usize;
            assert!(
                out_frames.abs_diff(expected_out) <= expected_win * 2,
                "rate={rate}: expected ~{expected_out} frames, got {out_frames}"
            );
            assert!(
                out.iter().all(|s| s.is_finite() && s.abs() <= 1.0),
                "non-finite or clipped sample at {rate} Hz"
            );

            // Check steady-state middle segment for pitch preservation AND click-free continuity.
            let trim = expected_win.min(out_frames / 4);
            let mono_mid: Vec<f32> = (trim..out_frames - trim)
                .map(|f| out[f * ch])
                .collect();
            let crossings = mono_mid
                .windows(2)
                .filter(|w| (w[0] <= 0.0) != (w[1] <= 0.0))
                .count();
            let mid_secs = mono_mid.len() as f32 / rate as f32;
            let measured_hz = crossings as f32 / 2.0 / mid_secs;
            assert!(
                (measured_hz - freq).abs() < 30.0,
                "rate={rate}: pitch drifted to {measured_hz} Hz"
            );

            // Ideal per-frame step of 0.5 * sin(2*pi*440*t) is `pi * 440 / rate`.
            // Any overlap-add phase glitch or window discontinuity spikes well above 3.5x ideal step.
            let ideal_step = PI * freq / rate as f32;
            let max_step = mono_mid
                .windows(2)
                .map(|w| (w[1] - w[0]).abs())
                .fold(0.0f32, f32::max);
            assert!(
                max_step <= (ideal_step * 3.5).max(0.02),
                "rate={rate}: glitch detected (max_step={max_step}, ideal_step={ideal_step})"
            );
        }
    }
}
