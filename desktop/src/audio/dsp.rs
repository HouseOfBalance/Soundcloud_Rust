//! Shared lock-free DSP parameters and the final per-track output stage.
//!
//! `DspParams` is shared (via `EqParams::dsp()`) by every player build path so the UI can
//! flip "Keep pitch", "Normalize volume", gapless/crossfade settings and the sleep-timer
//! master fade without touching the audio thread through locks.
//!
//! `OutputStage` is the last `rodio::Source` wrapper of every track chain:
//! `decoder → PanicSafe → TimeStretch → EQ → OutputStage(leveller + limiter + master fade)`.

use std::f32::consts::FRAC_PI_2;
use std::num::NonZero;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use rodio::source::SeekError;
use rodio::Source;

use crate::audio::normalize::Leveller;
use crate::config::AppConfig;

/// Longest supported crossfade, in seconds.
pub const MAX_CROSSFADE_SECS: f32 = 8.0;
const BLOCK_FRAMES: u32 = 64;
const NORM_SHARE_EVERY_BLOCKS: u32 = 64;

/// Equal-power fade curve: maps linear progress `t ∈ [0, 1]` to a gain so that
/// `crossfade_gain(t)² + crossfade_gain(1 - t)² == 1` (constant perceived loudness).
pub fn crossfade_gain(t: f32) -> f32 {
    if !t.is_finite() || t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    (t * FRAC_PI_2).sin()
}

/// Lock-free DSP chain parameters shared between the UI thread, the engine and the audio thread.
pub struct DspParams {
    speed_bits: AtomicU32,
    keep_pitch: AtomicBool,
    normalize: AtomicBool,
    master_target_bits: AtomicU32,
    master_ramp_ms: AtomicU32,
    master_version: AtomicU32,
    norm_gain_bits: AtomicU32,
    gapless: AtomicBool,
    crossfade_ms: AtomicU32,
    smart_crossfade: AtomicBool,
}

impl Default for DspParams {
    fn default() -> Self {
        Self {
            speed_bits: AtomicU32::new(1.0f32.to_bits()),
            keep_pitch: AtomicBool::new(false),
            normalize: AtomicBool::new(false),
            master_target_bits: AtomicU32::new(1.0f32.to_bits()),
            master_ramp_ms: AtomicU32::new(0),
            master_version: AtomicU32::new(0),
            norm_gain_bits: AtomicU32::new(1.0f32.to_bits()),
            gapless: AtomicBool::new(true),
            crossfade_ms: AtomicU32::new(0),
            smart_crossfade: AtomicBool::new(true),
        }
    }
}

impl DspParams {
    /// Applies the persisted DSP / transition preferences (speed itself is owned by the engine).
    pub fn apply_config(&self, cfg: &AppConfig) {
        self.set_keep_pitch(cfg.keep_pitch);
        self.set_normalize(cfg.normalize_volume);
        self.set_transition(cfg.gapless, cfg.crossfade_secs);
        self.set_smart_crossfade(cfg.smart_crossfade);
    }

    pub fn set_speed(&self, speed: f32) {
        let s = if speed.is_finite() {
            speed.clamp(0.5, 2.0)
        } else {
            1.0
        };
        self.speed_bits.store(s.to_bits(), Ordering::Relaxed);
    }

    pub fn speed(&self) -> f32 {
        f32::from_bits(self.speed_bits.load(Ordering::Relaxed))
    }

    pub fn set_keep_pitch(&self, on: bool) {
        self.keep_pitch.store(on, Ordering::Relaxed);
    }

    pub fn keep_pitch(&self) -> bool {
        self.keep_pitch.load(Ordering::Relaxed)
    }

    /// Tempo the time-stretcher must apply (1.0 = bypass).
    pub fn tempo(&self) -> f32 {
        if self.keep_pitch() {
            self.speed()
        } else {
            1.0
        }
    }

    /// Resample factor to hand to `rodio::Player::set_speed` for a user `speed`:
    /// 1.0 while the pitch-preserving time-stretcher handles tempo.
    pub fn player_speed(&self, speed: f32) -> f32 {
        if self.keep_pitch() {
            1.0
        } else if speed.is_finite() {
            speed.clamp(0.5, 2.0)
        } else {
            1.0
        }
    }

    pub fn set_normalize(&self, on: bool) {
        self.normalize.store(on, Ordering::Relaxed);
    }

    pub fn normalize(&self) -> bool {
        self.normalize.load(Ordering::Relaxed)
    }

    /// Ramps the global master gain (sleep-timer fade) to `target` over `ramp_secs`.
    pub fn fade_master(&self, target: f32, ramp_secs: f64) {
        let t = if target.is_finite() {
            target.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let ms = if ramp_secs.is_finite() {
            (ramp_secs.max(0.0) * 1000.0).min(600_000.0) as u32
        } else {
            0
        };
        self.master_target_bits.store(t.to_bits(), Ordering::Relaxed);
        self.master_ramp_ms.store(ms, Ordering::Relaxed);
        self.master_version.fetch_add(1, Ordering::Release);
    }

    fn master_snapshot(&self) -> (u32, f32, u32) {
        let ver = self.master_version.load(Ordering::Acquire);
        let target = f32::from_bits(self.master_target_bits.load(Ordering::Relaxed));
        let ramp = self.master_ramp_ms.load(Ordering::Relaxed);
        (ver, target, ramp)
    }

    fn norm_gain(&self) -> f32 {
        f32::from_bits(self.norm_gain_bits.load(Ordering::Relaxed))
    }

    fn set_norm_gain(&self, g: f32) {
        if g.is_finite() {
            self.norm_gain_bits.store(g.to_bits(), Ordering::Relaxed);
        }
    }

    pub fn set_transition(&self, gapless: bool, crossfade_secs: f32) {
        let secs = if crossfade_secs.is_finite() {
            crossfade_secs.clamp(0.0, MAX_CROSSFADE_SECS)
        } else {
            0.0
        };
        self.gapless.store(gapless, Ordering::Relaxed);
        self.crossfade_ms
            .store((secs * 1000.0).round() as u32, Ordering::Relaxed);
    }

    /// Whether next-track pre-buffering (gapless / crossfade transitions) is enabled.
    pub fn gapless(&self) -> bool {
        self.gapless.load(Ordering::Relaxed)
    }

    /// Configured crossfade length in seconds (0 = sample-accurate gapless).
    pub fn crossfade_secs(&self) -> f64 {
        self.crossfade_ms.load(Ordering::Relaxed) as f64 / 1000.0
    }

    pub fn set_smart_crossfade(&self, on: bool) {
        self.smart_crossfade.store(on, Ordering::Relaxed);
    }

    /// Whether Apple-style Smart Crossfade (auto intro/outro silence trim + outgoing bass swap) is enabled.
    pub fn smart_crossfade(&self) -> bool {
        self.smart_crossfade.load(Ordering::Relaxed)
    }
}

/// Linear progress ramp for the master fade, mapped through `crossfade_gain`.
struct MasterRamp {
    seen_ver: u32,
    pos: f32,
    target: f32,
    step: f32,
}

/// Final `rodio::Source` stage: loudness leveller + limiter and the global master fade.
pub struct OutputStage<S: Source> {
    inner: S,
    params: Arc<DspParams>,
    channels: usize,
    ch_idx: usize,
    rate: u32,
    frame: u32,
    blocks: u32,
    leveller: Leveller,
    normalize_on: bool,
    master: MasterRamp,
    master_gain: f32,
    master_gain_step: f32,
    master_gain_end: f32,
}

impl<S: Source> OutputStage<S> {
    pub fn new(inner: S, params: Arc<DspParams>) -> Self {
        let channels = inner.channels().get().max(1);
        let rate = inner.sample_rate().get().max(1);
        let leveller = Leveller::new(rate, channels, params.norm_gain());
        let (ver, target, _) = params.master_snapshot();
        let normalize_on = params.normalize();
        let init_gain = crossfade_gain(target);
        Self {
            inner,
            params,
            channels: channels as usize,
            ch_idx: 0,
            rate,
            frame: 0,
            blocks: 0,
            leveller,
            normalize_on,
            master: MasterRamp {
                seen_ver: ver,
                pos: target,
                target,
                step: 0.0,
            },
            master_gain: init_gain,
            master_gain_step: 0.0,
            master_gain_end: init_gain,
        }
    }

    fn update_block(&mut self) {
        self.normalize_on = self.params.normalize();
        self.master_gain = self.master_gain_end;
        let (ver, target, ramp_ms) = self.params.master_snapshot();
        if ver != self.master.seen_ver {
            self.master.seen_ver = ver;
            self.master.target = target;
            let frames = (ramp_ms as f32 / 1000.0 * self.rate as f32).max(1.0);
            self.master.step = ((target - self.master.pos).abs() / frames).max(1e-7);
        }
        if self.master.pos != self.master.target {
            let dist = (self.master.target - self.master.pos).abs();
            let span_frames = (dist / self.master.step)
                .round()
                .clamp(1.0, BLOCK_FRAMES as f32);
            let delta = self.master.step * span_frames;
            if self.master.pos < self.master.target {
                self.master.pos = (self.master.pos + delta).min(self.master.target);
            } else {
                self.master.pos = (self.master.pos - delta).max(self.master.target);
            }
            let end_gain = crossfade_gain(self.master.pos);
            self.master_gain_end = end_gain;
            self.master_gain_step = (end_gain - self.master_gain) / span_frames;
            if self.master_gain_step == 0.0 {
                self.master_gain = end_gain;
            }
        } else {
            self.master_gain_step = 0.0;
        }
        self.blocks = self.blocks.wrapping_add(1);
        if self.normalize_on && self.blocks.is_multiple_of(NORM_SHARE_EVERY_BLOCKS) {
            self.params.set_norm_gain(self.leveller.gain());
        }
    }

    #[inline]
    fn advance_master(&mut self) {
        if self.master_gain_step != 0.0 {
            let next = self.master_gain + self.master_gain_step;
            self.master_gain = if self.master_gain_step > 0.0 {
                next.min(self.master_gain_end)
            } else {
                next.max(self.master_gain_end)
            };
        }
    }
}

impl<S: Source> Iterator for OutputStage<S> {
    type Item = f32;

    #[inline]
    fn next(&mut self) -> Option<f32> {
        let s = self.inner.next()?;
        if self.ch_idx == 0 {
            if self.frame.is_multiple_of(BLOCK_FRAMES) {
                self.update_block();
            }
            self.frame = self.frame.wrapping_add(1);
            self.advance_master();
        }
        self.ch_idx += 1;
        if self.ch_idx >= self.channels {
            self.ch_idx = 0;
        }

        if !self.normalize_on && !self.leveller.is_active() && self.master_gain == 1.0 {
            return Some(s);
        }
        let mut y = self.leveller.process(s, self.normalize_on);
        if self.master_gain != 1.0 {
            y *= self.master_gain;
        }
        Some(y)
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl<S: Source> Source for OutputStage<S> {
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
        }
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct ConstSource {
        left: usize,
        value: f32,
    }

    impl Iterator for ConstSource {
        type Item = f32;
        fn next(&mut self) -> Option<f32> {
            if self.left == 0 {
                return None;
            }
            self.left -= 1;
            Some(self.value)
        }
    }

    impl Source for ConstSource {
        fn current_span_len(&self) -> Option<usize> {
            None
        }
        fn channels(&self) -> NonZero<u16> {
            NonZero::new(2).unwrap()
        }
        fn sample_rate(&self) -> NonZero<u32> {
            NonZero::new(48_000).unwrap()
        }
        fn total_duration(&self) -> Option<Duration> {
            None
        }
    }

    #[test]
    fn crossfade_curve_is_equal_power_and_bounded() {
        assert_eq!(crossfade_gain(0.0), 0.0);
        assert!((crossfade_gain(1.0) - 1.0).abs() < 1e-6);
        assert_eq!(crossfade_gain(-3.0), 0.0);
        assert!((crossfade_gain(7.0) - 1.0).abs() < 1e-6);
        assert_eq!(crossfade_gain(f32::NAN), 0.0);
        for k in 0..=100 {
            let t = k as f32 / 100.0;
            let a = crossfade_gain(t);
            let b = crossfade_gain(1.0 - t);
            assert!((0.0..=1.0).contains(&a));
            assert!((a * a + b * b - 1.0).abs() < 1e-5, "not equal-power at t={t}");
        }
        assert!(crossfade_gain(0.25) < crossfade_gain(0.5));
    }

    #[test]
    fn output_stage_is_transparent_when_everything_is_off() {
        let params = Arc::new(DspParams::default());
        let mut stage = OutputStage::new(ConstSource { left: 4096, value: 0.42 }, params);
        assert!(stage.all(|s| s == 0.42));
    }

    #[test]
    fn master_fade_ramps_down_to_silence() {
        let params = Arc::new(DspParams::default());
        let stage = OutputStage::new(
            ConstSource {
                left: 48_000 * 2,
                value: 0.5,
            },
            params.clone(),
        );
        params.fade_master(0.0, 0.25);
        let out: Vec<f32> = stage.collect();
        assert!(out[0] > 0.45);
        let tail = &out[out.len() - 200..];
        assert!(tail.iter().all(|s| s.abs() < 1e-6), "fade did not reach silence");
        // Monotonic non-increasing magnitude during the fade.
        assert!(out.windows(2).all(|w| w[1] <= w[0] + 1e-6));
    }

    #[test]
    fn transition_and_speed_params_are_clamped() {
        let p = DspParams::default();
        p.set_transition(true, 99.0);
        assert!((p.crossfade_secs() - MAX_CROSSFADE_SECS as f64).abs() < 1e-6);
        p.set_transition(false, -1.0);
        assert_eq!(p.crossfade_secs(), 0.0);
        assert!(!p.gapless());
        p.set_speed(3.0);
        assert_eq!(p.speed(), 2.0);
        assert_eq!(p.tempo(), 1.0);
        assert_eq!(p.player_speed(1.5), 1.5);
        p.set_keep_pitch(true);
        assert_eq!(p.tempo(), 2.0);
        assert_eq!(p.player_speed(1.5), 1.0);
        assert!(p.smart_crossfade());
        p.set_smart_crossfade(false);
        assert!(!p.smart_crossfade());
    }

    #[test]
    fn block_interpolated_master_fade_matches_equal_power_curve() {
        let params = Arc::new(DspParams::default());
        let n_frames = 12_000usize; // 0.25s @ 48 kHz
        let stage = OutputStage::new(
            ConstSource {
                left: n_frames * 2,
                value: 1.0,
            },
            params.clone(),
        );
        params.fade_master(0.0, 0.25);
        let out: Vec<f32> = stage.collect();
        for (frame, pair) in out.chunks_exact(2).enumerate() {
            let t = 1.0 - ((frame + 1) as f32 / n_frames as f32).min(1.0);
            let exact = crossfade_gain(t);
            let approx = pair[0];
            assert!(
                (approx - exact).abs() < 5e-5,
                "frame {frame}: approx {approx} vs exact {exact}"
            );
            assert_eq!(pair[0], pair[1]);
        }
    }
}
