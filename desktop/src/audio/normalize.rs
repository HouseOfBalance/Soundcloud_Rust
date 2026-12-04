//! Lightweight real-time loudness leveller + peak limiter ("Normalize volume").
//!
//! Tracks a smoothed short-term mean-square level (≈2.5 s window) and slowly steers a gain
//! toward a fixed target level (slow attack when turning down, even slower release when
//! turning up, frozen during silence so quiet intros/outros are never pumped up). A fast
//! instant-attack peak limiter after the gain guarantees the output never exceeds
//! `LIMIT_THRESHOLD`, so normalization can never introduce clipping.
//!
//! Real-time safe: plain `f32` state, no allocation, no locking. When disabled the gain glides
//! back to unity and the processor switches to a bit-exact bypass.

/// Target RMS level (≈ -16 dBFS, roughly in line with streaming-service loudness targets).
pub const TARGET_RMS: f32 = 0.16;
/// Strongest attenuation the leveller will apply (-12 dB).
pub const MIN_GAIN: f32 = 0.25;
/// Strongest boost the leveller will apply (≈ +10 dB).
pub const MAX_GAIN: f32 = 3.2;
/// Peak ceiling enforced by the limiter (-0.5 dBFS).
pub const LIMIT_THRESHOLD: f32 = 0.944;

/// Mean-square gate (-50 dBFS): below this the loudness estimate is frozen.
const GATE_MS: f32 = 1.0e-5;
const RMS_TAU_S: f32 = 2.5;
const ATTACK_TAU_S: f32 = 1.2;
const RELEASE_TAU_S: f32 = 4.0;
const BYPASS_GLIDE_TAU_S: f32 = 0.35;
const LIMITER_RELEASE_S: f32 = 0.18;
const BLOCK_FRAMES: u32 = 64;

pub struct Leveller {
    gain: f32,
    ms_env: f32,
    limiter: f32,
    lim_release: f32,
    block_sumsq: f32,
    block_count: u32,
    block_samples: u32,
    rms_coef: f32,
    att_coef: f32,
    rel_coef: f32,
    glide_coef: f32,
    active: bool,
}

fn block_coef(block_secs: f32, tau: f32) -> f32 {
    1.0 - (-block_secs / tau.max(1e-3)).exp()
}

impl Leveller {
    /// Creates a leveller for `rate`/`channels`, starting from `initial_gain`
    /// (typically the gain the previous track ended with, so loudness doesn't jump).
    pub fn new(rate: u32, channels: u16, initial_gain: f32) -> Self {
        let rate_f = rate.max(8_000) as f32;
        let ch = channels.max(1) as u32;
        let block_secs = BLOCK_FRAMES as f32 / rate_f;
        let g = if initial_gain.is_finite() {
            initial_gain.clamp(MIN_GAIN, MAX_GAIN)
        } else {
            1.0
        };
        let env_rms = TARGET_RMS / g;
        Self {
            gain: g,
            ms_env: env_rms * env_rms,
            limiter: 1.0,
            lim_release: 1.0 - (-1.0 / (LIMITER_RELEASE_S * rate_f * ch as f32)).exp(),
            block_sumsq: 0.0,
            block_count: 0,
            block_samples: BLOCK_FRAMES * ch,
            rms_coef: block_coef(block_secs, RMS_TAU_S),
            att_coef: block_coef(block_secs, ATTACK_TAU_S),
            rel_coef: block_coef(block_secs, RELEASE_TAU_S),
            glide_coef: block_coef(block_secs, BYPASS_GLIDE_TAU_S),
            active: false,
        }
    }

    /// Current leveller gain (linear).
    pub fn gain(&self) -> f32 {
        self.gain
    }

    /// `true` while the leveller or limiter is still affecting the signal.
    pub fn is_active(&self) -> bool {
        self.active
    }

    fn update_block(&mut self, enabled: bool) {
        let ms = if self.block_count > 0 {
            self.block_sumsq / self.block_count as f32
        } else {
            0.0
        };
        self.block_sumsq = 0.0;
        self.block_count = 0;

        if enabled {
            self.active = true;
            if ms.is_finite() && ms > GATE_MS {
                self.ms_env += (ms - self.ms_env) * self.rms_coef;
            }
            let target = (TARGET_RMS / self.ms_env.max(1e-9).sqrt()).clamp(MIN_GAIN, MAX_GAIN);
            let coef = if target < self.gain {
                self.att_coef
            } else {
                self.rel_coef
            };
            self.gain += (target - self.gain) * coef;
            self.gain = self.gain.clamp(MIN_GAIN, MAX_GAIN);
        } else {
            self.gain += (1.0 - self.gain) * self.glide_coef;
            if (self.gain - 1.0).abs() < 1e-3 && self.limiter > 0.9995 {
                self.gain = 1.0;
                self.limiter = 1.0;
                self.active = false;
            }
        }
    }

    /// Processes one interleaved sample.
    #[inline]
    pub fn process(&mut self, x: f32, enabled: bool) -> f32 {
        if enabled {
            self.active = true;
        } else if !self.active {
            return x;
        }
        if !x.is_finite() {
            return 0.0;
        }
        self.block_sumsq += x * x;
        self.block_count += 1;
        if self.block_count >= self.block_samples {
            self.update_block(enabled);
        }
        if !self.active {
            return x;
        }

        let y = x * self.gain;
        let mag = y.abs();
        if mag * self.limiter > LIMIT_THRESHOLD {
            // Instant attack: never let a sample through above the ceiling.
            self.limiter = LIMIT_THRESHOLD / mag;
        }
        let out = y * self.limiter;
        if self.limiter < 1.0 {
            let step = ((1.0 - self.limiter) * self.lim_release).max(1e-6);
            self.limiter = (self.limiter + step).min(1.0);
        }
        out.clamp(-1.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_sine(lev: &mut Leveller, amp: f32, secs: f32, enabled: bool) -> f32 {
        let rate = 48_000.0;
        let n = (rate * secs) as usize;
        let mut peak = 0.0f32;
        for k in 0..n {
            let s = (2.0 * std::f32::consts::PI * 440.0 * k as f32 / rate).sin() * amp;
            let l = lev.process(s, enabled);
            let r = lev.process(s, enabled);
            peak = peak.max(l.abs()).max(r.abs());
        }
        peak
    }

    #[test]
    fn disabled_leveller_is_bit_exact_bypass() {
        let mut lev = Leveller::new(48_000, 2, 1.0);
        for &x in &[0.0f32, 0.5, -0.75, 1.0, -1.0, 0.123] {
            assert_eq!(lev.process(x, false), x);
        }
        assert!(!lev.is_active());
    }

    #[test]
    fn loud_input_is_turned_down_and_never_clips() {
        let mut lev = Leveller::new(48_000, 2, 1.0);
        let peak = run_sine(&mut lev, 1.0, 12.0, true);
        assert!(peak <= LIMIT_THRESHOLD + 1e-4, "limiter ceiling violated: {peak}");
        assert!(lev.gain() < 0.5, "loud sine should be attenuated, gain={}", lev.gain());
        assert!(lev.gain() >= MIN_GAIN);
    }

    #[test]
    fn quiet_input_is_boosted_within_bounds() {
        let mut lev = Leveller::new(48_000, 2, 1.0);
        let peak = run_sine(&mut lev, 0.02, 20.0, true);
        assert!(lev.gain() > 1.5, "quiet sine should be boosted, gain={}", lev.gain());
        assert!(lev.gain() <= MAX_GAIN);
        assert!(peak <= LIMIT_THRESHOLD + 1e-4);
    }

    #[test]
    fn silence_freezes_gain_instead_of_pumping_noise() {
        let mut lev = Leveller::new(48_000, 2, 1.0);
        let _ = run_sine(&mut lev, 0.0, 5.0, true);
        assert!((lev.gain() - 1.0).abs() < 1e-3, "gain drifted on silence: {}", lev.gain());
    }

    #[test]
    fn hot_transients_are_limited_instantly() {
        let mut lev = Leveller::new(48_000, 1, MAX_GAIN);
        for _ in 0..2_000 {
            let y = lev.process(0.9, true);
            assert!(y.abs() <= LIMIT_THRESHOLD + 1e-4);
        }
        assert_eq!(lev.process(f32::NAN, true), 0.0);
    }

    #[test]
    fn turning_off_glides_back_to_unity_then_bypasses() {
        let mut lev = Leveller::new(48_000, 2, 1.0);
        let _ = run_sine(&mut lev, 1.0, 6.0, true);
        assert!(lev.is_active());
        let _ = run_sine(&mut lev, 0.3, 6.0, false);
        assert!(!lev.is_active());
        assert_eq!(lev.process(0.3, false), 0.3);
    }
}
