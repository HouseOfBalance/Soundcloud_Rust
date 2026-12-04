//! 10-band pure-Rust RBJ biquad graphic equalizer wrapping any `rodio::Source`.
//!
//! Uses lock-free atomics (`EqParams`) so adjusting sliders in the UI takes effect
//! immediately on the audio output thread with zero mutex contention, click-free
//! gain gliding, optional auto-headroom anti-clipping, and full bypass when flat/off.

use std::f64::consts::PI;
use std::num::NonZero;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rodio::source::SeekError;
use rodio::Source;
use serde::{Deserialize, Serialize};

use crate::audio::dsp::DspParams;

/// Octave-spaced center frequencies in Hz.
pub const BANDS: [f32; 10] = [
    31.25, 62.5, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

/// Compact frequency labels for UI columns.
pub const BAND_LABELS: [&str; 10] = [
    "31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k",
];

pub const MAX_DB: f32 = 12.0;

pub type Gains = [f32; 10];

/// Built-in equalizer presets.
pub const PRESETS: [(&str, Gains); 8] = [
    ("Flat", [0.0; 10]),
    ("Bass Boost", [6.0, 5.0, 3.5, 2.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Vocal", [-2.0, -2.0, -1.0, 0.0, 2.5, 3.5, 3.0, 2.0, 0.0, -1.0]),
    ("Electronic", [5.0, 4.0, 1.0, 0.0, -2.0, 0.0, 1.5, 2.5, 4.0, 5.0]),
    ("Rock", [4.0, 3.0, 1.5, 0.0, -1.0, -0.5, 1.5, 2.5, 3.5, 4.0]),
    ("Pop", [-1.0, 1.5, 2.5, 3.0, 2.0, 0.0, -1.0, -0.5, 1.5, 1.5]),
    ("Acoustic", [3.0, 2.5, 2.0, 1.0, 1.0, 1.0, 2.0, 3.0, 2.0, 1.5]),
    ("Late Night", [4.5, 3.5, 1.5, 0.0, 0.0, 0.0, 0.0, 1.0, 2.5, 3.5]),
];

pub fn preset_name(gains: &Gains) -> Option<&'static str> {
    PRESETS
        .iter()
        .find(|(_, g)| {
            g.iter()
                .zip(gains.iter())
                .all(|(a, b)| (a - b).abs() < 0.05)
        })
        .map(|(n, _)| *n)
}

/// Maximum number of user-defined EQ presets kept in `config.json`.
pub const MAX_CUSTOM_PRESETS: usize = 24;
/// Maximum preset name length (characters).
pub const MAX_PRESET_NAME_CHARS: usize = 32;

/// A user-saved named 10-band EQ curve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CustomEqPreset {
    pub name: String,
    pub gains: Gains,
}

fn gains_match(a: &Gains, b: &Gains) -> bool {
    a.iter().zip(b.iter()).all(|(x, y)| (x - y).abs() < 0.05)
}

fn clean_gains(gains: &Gains) -> Gains {
    std::array::from_fn(|i| {
        let g = gains[i];
        if g.is_finite() {
            g.clamp(-MAX_DB, MAX_DB)
        } else {
            0.0
        }
    })
}

/// Trims, collapses whitespace and length-limits a preset name. `None` if empty.
pub fn sanitize_preset_name(raw: &str) -> Option<String> {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let name: String = collapsed.chars().take(MAX_PRESET_NAME_CHARS).collect();
    let name = name.trim().to_string();
    (!name.is_empty()).then_some(name)
}

fn find_custom_by_name(list: &[CustomEqPreset], name: &str) -> Option<usize> {
    list.iter().position(|p| p.name.eq_ignore_ascii_case(name))
}

/// Saves `gains` under `name`, overwriting an existing custom preset with the same name.
/// Returns the preset index, or `None` for an empty name / full list.
pub fn save_custom_preset(list: &mut Vec<CustomEqPreset>, name: &str, gains: &Gains) -> Option<usize> {
    let name = sanitize_preset_name(name)?;
    let gains = clean_gains(gains);
    if let Some(idx) = find_custom_by_name(list, &name) {
        list[idx].gains = gains;
        list[idx].name = name;
        return Some(idx);
    }
    if list.len() >= MAX_CUSTOM_PRESETS {
        return None;
    }
    list.push(CustomEqPreset { name, gains });
    Some(list.len() - 1)
}

/// Renames preset `idx`; rejects empty names and names already used by another custom preset.
pub fn rename_custom_preset(list: &mut [CustomEqPreset], idx: usize, new_name: &str) -> bool {
    let Some(name) = sanitize_preset_name(new_name) else {
        return false;
    };
    if idx >= list.len() {
        return false;
    }
    if find_custom_by_name(list, &name).is_some_and(|other| other != idx) {
        return false;
    }
    list[idx].name = name;
    true
}

/// Deletes preset `idx`. Returns `false` when out of range.
pub fn delete_custom_preset(list: &mut Vec<CustomEqPreset>, idx: usize) -> bool {
    if idx < list.len() {
        list.remove(idx);
        true
    } else {
        false
    }
}

/// Index of the first custom preset whose curve matches `gains`.
pub fn custom_preset_match(list: &[CustomEqPreset], gains: &Gains) -> Option<usize> {
    list.iter().position(|p| gains_match(&p.gains, gains))
}

const Q: f64 = 1.15;
const BLOCK_FRAMES: u32 = 64;
const GLIDE_ALPHA: f32 = 0.08;

#[derive(Clone, Copy, PartialEq, Debug)]
struct Coefs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

const IDENTITY: Coefs = Coefs {
    b0: 1.0,
    b1: 0.0,
    b2: 0.0,
    a1: 0.0,
    a2: 0.0,
};

fn bands_at(rate: f64) -> usize {
    BANDS.iter().filter(|f| (**f as f64) < rate * 0.45).count()
}

/// Precomputed per-band RBJ trig constants `(sin_w0, cos_w0, sinh_base)` for a fixed sample rate
/// so real-time gain glides only evaluate `10f64.powf(db / 40.0)` and basic arithmetic.
#[derive(Clone, Copy)]
struct BandTrig {
    sin_w0: f64,
    cos_w0: f64,
    sinh_base: f64,
    enabled: bool,
}

impl BandTrig {
    fn table_for_rate(rate: f64) -> [Self; 10] {
        let active_bands = bands_at(rate);
        let q_asinh = (2.0 * Q).recip().asinh();
        std::array::from_fn(|i| {
            if i >= active_bands {
                Self {
                    sin_w0: 0.0,
                    cos_w0: 1.0,
                    sinh_base: 0.0,
                    enabled: false,
                }
            } else {
                let w0 = 2.0 * PI * BANDS[i] as f64 / rate;
                let (sin_w0, cos_w0) = w0.sin_cos();
                let sinh_base = (q_asinh * w0 / sin_w0).sinh();
                Self {
                    sin_w0,
                    cos_w0,
                    sinh_base,
                    enabled: true,
                }
            }
        })
    }

    #[inline]
    fn design(&self, db: f32) -> Coefs {
        if !self.enabled || db.abs() < 0.001 {
            return IDENTITY;
        }
        let a = 10f64.powf(db as f64 / 40.0);
        let alpha = self.sin_w0 * self.sinh_base;
        let a0 = 1.0 + alpha / a;
        let neg2_cos = -2.0 * self.cos_w0;
        Coefs {
            b0: (1.0 + alpha * a) / a0,
            b1: neg2_cos / a0,
            b2: (1.0 - alpha * a) / a0,
            a1: neg2_cos / a0,
            a2: (1.0 - alpha / a) / a0,
        }
    }
}

fn trig_48k() -> &'static [BandTrig; 10] {
    static TABLE: OnceLock<[BandTrig; 10]> = OnceLock::new();
    TABLE.get_or_init(|| BandTrig::table_for_rate(48_000.0))
}

fn headroom_phi_48k() -> &'static [f64; 81] {
    static PHIS: OnceLock<[f64; 81]> = OnceLock::new();
    PHIS.get_or_init(|| {
        let rate: f64 = 48_000.0;
        std::array::from_fn(|k| {
            let f = 20.0 * (rate * 0.45 / 20.0).powf(k as f64 / 80.0);
            phi(f, rate)
        })
    })
}

/// Robert Bristow-Johnson peaking EQ biquad filter.
#[cfg(test)]
fn design(i: usize, db: f32, rate: f64) -> Coefs {
    if i >= bands_at(rate) || db.abs() < 0.001 {
        return IDENTITY;
    }
    let a = 10f64.powf(db as f64 / 40.0);
    let w0 = 2.0 * PI * BANDS[i] as f64 / rate;
    let (sin, cos) = w0.sin_cos();
    let alpha = sin * ((2.0 * Q).recip().asinh() * w0 / sin).sinh();
    let a0 = 1.0 + alpha / a;
    Coefs {
        b0: (1.0 + alpha * a) / a0,
        b1: -2.0 * cos / a0,
        b2: (1.0 - alpha * a) / a0,
        a1: -2.0 * cos / a0,
        a2: (1.0 - alpha / a) / a0,
    }
}

fn phi(f: f64, rate: f64) -> f64 {
    let s = (PI * f / rate).sin();
    4.0 * s * s
}

impl Coefs {
    fn power(&self, phi: f64) -> f64 {
        let half = |b0: f64, b1: f64, b2: f64| {
            (b0 + b1 + b2).powi(2)
                - phi * (b0 * b1 + b1 * b2 + 4.0 * b0 * b2)
                + phi * phi * b0 * b2
        };
        half(self.b0, self.b1, self.b2) / half(1.0, self.a1, self.a2)
    }
}

/// Evaluates the combined frequency response curve in dB at frequency `f` Hz (48 kHz reference).
pub fn response_db(gains: &Gains, f: f32) -> f32 {
    let rate = 48_000.0;
    let p = phi(f.clamp(15.0, 22_000.0) as f64, rate);
    let trig = trig_48k();
    let mut prod = 1.0f64;
    for (i, &db) in gains.iter().enumerate() {
        if db.abs() > 0.001 {
            prod *= trig[i].design(db).power(p);
        }
    }
    (10.0 * prod.max(1e-12).log10()) as f32
}

/// Computes automatic pre-attenuation (dB <= 0) using a prebuilt `BandTrig` table for `rate`.
fn headroom_db_with_trig(gains: &Gains, rate: f64, trig: &[BandTrig; 10]) -> f32 {
    let coefs: [Coefs; 10] = std::array::from_fn(|i| trig[i].design(gains[i]));
    let mut peak = 0.0f64;
    if (rate - 48_000.0).abs() < 1e-6 {
        for &p in headroom_phi_48k() {
            let prod: f64 = coefs.iter().map(|c| c.power(p)).product();
            let db = 10.0 * prod.max(1e-12).log10();
            if db > peak {
                peak = db;
            }
        }
    } else {
        for k in 0..=80 {
            let f = 20.0 * (rate * 0.45 / 20.0).powf(k as f64 / 80.0);
            let p = phi(f, rate);
            let prod: f64 = coefs.iter().map(|c| c.power(p)).product();
            let db = 10.0 * prod.max(1e-12).log10();
            if db > peak {
                peak = db;
            }
        }
    }
    if peak > 0.05 {
        -(peak as f32 + 0.25)
    } else {
        0.0
    }
}

/// Computes automatic pre-attenuation (dB <= 0) so boosted bands stay below 0 dBFS.
fn headroom_db(gains: &Gains, rate: f64) -> f32 {
    let local_trig;
    let trig: &[BandTrig; 10] = if (rate - 48_000.0).abs() < 1e-6 {
        trig_48k()
    } else {
        local_trig = BandTrig::table_for_rate(rate);
        &local_trig
    };
    headroom_db_with_trig(gains, rate, trig)
}

/// Lock-free atomic EQ parameters shared between UI and audio decoding threads.
///
/// Also carries the shared [`DspParams`] (time-stretch, normalizer, transitions, sleep fade) so
/// every existing player build path receives the full DSP chain without signature changes.
pub struct EqParams {
    enabled: AtomicBool,
    no_clip: AtomicBool,
    gains: [AtomicU32; 10],
    headroom_bits: AtomicU32,
    version: AtomicU32,
    dsp: Arc<DspParams>,
}

impl Default for EqParams {
    fn default() -> Self {
        Self {
            enabled: AtomicBool::new(false),
            no_clip: AtomicBool::new(true),
            gains: std::array::from_fn(|_| AtomicU32::new(0.0f32.to_bits())),
            headroom_bits: AtomicU32::new(0.0f32.to_bits()),
            version: AtomicU32::new(0),
            dsp: Arc::new(DspParams::default()),
        }
    }
}

impl EqParams {
    /// Shared DSP chain parameters (keep-pitch tempo, normalizer, transitions, master fade).
    pub fn dsp(&self) -> &Arc<DspParams> {
        &self.dsp
    }

    pub fn set(&self, enabled: bool, gains: &Gains, no_clip: bool) {
        let cleaned = clean_gains(gains);
        let pre = if enabled && no_clip {
            headroom_db(&cleaned, 48_000.0)
        } else {
            0.0
        };
        self.enabled.store(enabled, Ordering::Relaxed);
        self.no_clip.store(no_clip, Ordering::Relaxed);
        for (slot, &g) in self.gains.iter().zip(cleaned.iter()) {
            slot.store(g.to_bits(), Ordering::Relaxed);
        }
        self.headroom_bits.store(pre.to_bits(), Ordering::Relaxed);
        self.version.fetch_add(1, Ordering::Release);
    }

    pub fn is_active(&self) -> bool {
        if !self.enabled.load(Ordering::Relaxed) {
            return false;
        }
        self.gains
            .iter()
            .any(|g| f32::from_bits(g.load(Ordering::Relaxed)).abs() > 0.05)
    }

    #[cfg(test)]
    fn read_snapshot(&self) -> (u32, Gains, f32) {
        self.read_snapshot_for_rate(48_000.0, trig_48k())
    }

    fn read_snapshot_for_rate(&self, rate: f64, band_trig: &[BandTrig; 10]) -> (u32, Gains, f32) {
        let ver = self.version.load(Ordering::Acquire);
        let on = self.enabled.load(Ordering::Relaxed);
        let no_clip = self.no_clip.load(Ordering::Relaxed);
        let gains = if on {
            std::array::from_fn(|i| {
                if band_trig[i].enabled {
                    f32::from_bits(self.gains[i].load(Ordering::Relaxed))
                } else {
                    0.0
                }
            })
        } else {
            [0.0; 10]
        };
        let pre = if on && no_clip {
            if (rate - 48_000.0).abs() < 100.0 {
                f32::from_bits(self.headroom_bits.load(Ordering::Relaxed))
            } else {
                headroom_db_with_trig(&gains, rate, band_trig)
            }
        } else {
            0.0
        };
        (ver, gains, pre)
    }
}

struct EqFilter {
    params: Arc<EqParams>,
    rate: f64,
    band_trig: [BandTrig; 10],
    seen_ver: u32,
    target_gains: Gains,
    cur_gains: Gains,
    target_pre: f32,
    cur_pre: f32,
    pre_linear: f64,
    coefs: [Coefs; 10],
    channels: usize,
    stereo_state: [[[f64; 2]; 10]; 2],
    extra_state: Vec<[[f64; 2]; 10]>,
    frame: u32,
    active: bool,
}

impl EqFilter {
    fn new(params: Arc<EqParams>, rate: u32, channels: u16) -> Self {
        let rate_f = rate.max(8_000) as f64;
        let band_trig = if (rate_f - 48_000.0).abs() < 1e-6 {
            *trig_48k()
        } else {
            BandTrig::table_for_rate(rate_f)
        };
        let (ver, gains, pre) = params.read_snapshot_for_rate(rate_f, &band_trig);
        let coefs = std::array::from_fn(|i| band_trig[i].design(gains[i]));
        let active = gains.iter().any(|g| g.abs() > 0.001) || pre.abs() > 0.001;
        let ch = channels.max(1) as usize;
        let extra_state = if ch > 2 {
            vec![[[0.0; 2]; 10]; ch - 2]
        } else {
            Vec::new()
        };
        Self {
            params,
            rate: rate_f,
            band_trig,
            seen_ver: ver,
            target_gains: gains,
            cur_gains: gains,
            target_pre: pre,
            cur_pre: pre,
            pre_linear: 10f64.powf(pre as f64 / 20.0),
            coefs,
            channels: ch,
            stereo_state: [[[0.0; 2]; 10]; 2],
            extra_state,
            frame: 0,
            active,
        }
    }

    fn update_block(&mut self) {
        let ver = self.params.version.load(Ordering::Acquire);
        if ver != self.seen_ver {
            let (new_ver, gains, pre) =
                self.params.read_snapshot_for_rate(self.rate, &self.band_trig);
            self.seen_ver = new_ver;
            self.target_gains = gains;
            self.target_pre = pre;
            self.active = true;
        }

        if !self.active {
            return;
        }

        let mut moving = false;
        for i in 0..10 {
            let diff = self.target_gains[i] - self.cur_gains[i];
            if diff.abs() > 0.01 {
                self.cur_gains[i] += diff * GLIDE_ALPHA;
                self.coefs[i] = self.band_trig[i].design(self.cur_gains[i]);
                moving = true;
            } else if self.cur_gains[i] != self.target_gains[i] {
                self.cur_gains[i] = self.target_gains[i];
                self.coefs[i] = self.band_trig[i].design(self.cur_gains[i]);
            }
        }

        let pre_diff = self.target_pre - self.cur_pre;
        if pre_diff.abs() > 0.01 {
            self.cur_pre += pre_diff * GLIDE_ALPHA;
            self.pre_linear = 10f64.powf(self.cur_pre as f64 / 20.0);
            moving = true;
        } else if self.cur_pre != self.target_pre {
            self.cur_pre = self.target_pre;
            self.pre_linear = 10f64.powf(self.cur_pre as f64 / 20.0);
        }

        // Flush denormals and check if flat filters have rung out so we can bypass completely.
        let mut ringing = false;
        let inline_ch = self.channels.min(2);
        for d in self.stereo_state[..inline_ch]
            .iter_mut()
            .chain(self.extra_state.iter_mut())
            .flatten()
            .flatten()
        {
            if d.abs() < 1e-20 {
                *d = 0.0;
            }
            if d.abs() > 1e-9 {
                ringing = true;
            }
        }

        if !moving
            && !ringing
            && self.cur_pre == 0.0
            && self.cur_gains.iter().all(|g| *g == 0.0)
        {
            self.active = false;
            self.pre_linear = 1.0;
            self.reset_state();
        }
    }

    #[inline]
    fn process(&mut self, sample: f32, channel: usize) -> f32 {
        if !sample.is_finite() {
            if channel < 2 {
                if channel < self.channels {
                    self.stereo_state[channel] = [[0.0; 2]; 10];
                }
            } else if let Some(state) = self.extra_state.get_mut(channel - 2) {
                *state = [[0.0; 2]; 10];
            }
            return 0.0;
        }
        if channel == 0 {
            if self.frame.is_multiple_of(BLOCK_FRAMES) {
                self.update_block();
            }
            self.frame = self.frame.wrapping_add(1);
        }
        if !self.active {
            return sample;
        }
        let state: &mut [[f64; 2]; 10] = if channel < 2 {
            if channel >= self.channels {
                return sample;
            }
            &mut self.stereo_state[channel]
        } else {
            let Some(s) = self.extra_state.get_mut(channel - 2) else {
                return sample;
            };
            s
        };
        let mut x = sample as f64 * self.pre_linear;
        for ((c, d), &g) in self.coefs.iter().zip(state.iter_mut()).zip(&self.cur_gains) {
            if g == 0.0 && d[0] == 0.0 && d[1] == 0.0 {
                continue;
            }
            let y = c.b0 * x + d[0];
            d[0] = c.b1 * x - c.a1 * y + d[1];
            d[1] = c.b2 * x - c.a2 * y;
            x = y;
        }
        let y = x as f32;
        if !y.is_finite() {
            *state = [[0.0; 2]; 10];
            return 0.0;
        }
        y
    }

    fn reset_state(&mut self) {
        self.stereo_state = [[[0.0; 2]; 10]; 2];
        self.extra_state.fill([[0.0; 2]; 10]);
    }
}

/// `rodio::Source` wrapper applying the lock-free 10-band graphic equalizer per channel.
pub struct EqSource<S: Source> {
    inner: S,
    eq: EqFilter,
    channels: usize,
    ch_idx: usize,
}

impl<S: Source> EqSource<S> {
    pub fn new(inner: S, params: Arc<EqParams>) -> Self {
        let channels = inner.channels().get();
        let rate = inner.sample_rate().get();
        let eq = EqFilter::new(params, rate, channels);
        Self {
            inner,
            eq,
            channels: channels.max(1) as usize,
            ch_idx: 0,
        }
    }
}

impl<S: Source> Iterator for EqSource<S> {
    type Item = f32;

    #[inline]
    fn next(&mut self) -> Option<f32> {
        let s = self.inner.next()?;
        let ch = self.ch_idx;
        self.ch_idx += 1;
        if self.ch_idx >= self.channels {
            self.ch_idx = 0;
        }
        Some(self.eq.process(s, ch))
    }
}

impl<S: Source> Source for EqSource<S> {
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
            self.eq.reset_state();
        }
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_gain_db(eq: &mut EqFilter, freq_hz: f64, rate: f64) -> f64 {
        let n = rate as usize;
        let mut peak = 0.0f64;
        for k in 0..n {
            let s = (2.0 * PI * freq_hz * k as f64 / rate).sin() as f32 * 0.25;
            let y = eq.process(s, 0) as f64;
            if k > n / 2 {
                peak = peak.max(y.abs());
            }
        }
        20.0 * (peak / 0.25).log10()
    }

    #[test]
    fn flat_or_disabled_bypasses_bit_exact() {
        let params = Arc::new(EqParams::default());
        let mut eq = EqFilter::new(params.clone(), 48_000, 2);
        assert!(!eq.active);
        assert_eq!(eq.process(0.375, 0), 0.375);
        assert_eq!(eq.process(-0.125, 1), -0.125);
    }

    #[test]
    fn peaking_band_boosts_center_frequency_and_leaves_distant_band_flat() {
        let params = Arc::new(EqParams::default());
        let mut gains = [0.0; 10];
        gains[5] = 6.0; // 1 kHz
        params.set(true, &gains, false);
        let mut eq = EqFilter::new(params, 48_000, 1);

        let at_1k = sine_gain_db(&mut eq, 1000.0, 48_000.0);
        let at_62 = sine_gain_db(&mut eq, 62.5, 48_000.0);
        assert!((at_1k - 6.0).abs() < 0.35, "expected ~+6 dB at 1kHz, got {at_1k}");
        assert!(at_62.abs() < 0.35, "expected ~0 dB at 62.5Hz, got {at_62}");
    }

    #[test]
    fn auto_headroom_prevents_clipping_on_bass_boost() {
        let params = Arc::new(EqParams::default());
        params.set(true, &PRESETS[1].1, true);
        let mut eq = EqFilter::new(params, 48_000, 1);
        let mut peak = 0.0f32;
        for k in 0..48_000 {
            let s = (2.0 * PI * 31.25 * k as f64 / 48_000.0).sin() as f32;
            let y = eq.process(s, 0).abs();
            if k > 8_000 {
                peak = peak.max(y);
            }
        }
        assert!(peak <= 1.0, "auto-headroom must prevent clipping, peak={peak}");
    }

    #[test]
    fn nan_sample_resets_filter_state_cleanly() {
        let params = Arc::new(EqParams::default());
        params.set(true, &PRESETS[1].1, true);
        let mut eq = EqFilter::new(params, 48_000, 2);
        assert_eq!(eq.process(f32::NAN, 0), 0.0);
        assert!((0..512).all(|k| eq.process((k as f32 * 0.05).sin(), 0).is_finite()));

        // Disabled EQ must also sanitize NaN/Inf before samples reach rodio MixerSource.
        let flat_params = Arc::new(EqParams::default());
        let mut bypassed = EqFilter::new(flat_params, 48_000, 2);
        assert_eq!(bypassed.process(f32::NAN, 0), 0.0);
        assert_eq!(bypassed.process(f32::INFINITY, 1), 0.0);
    }

    #[test]
    fn custom_presets_save_overwrite_rename_delete_and_match() {
        let mut list = Vec::new();
        let curve = [3.0, 2.0, 1.0, 0.0, -1.0, 0.0, 1.0, 2.0, 3.0, 99.0];
        assert_eq!(save_custom_preset(&mut list, "   ", &curve), None);
        let idx = save_custom_preset(&mut list, "  My   Night  Mix ", &curve).unwrap();
        assert_eq!(idx, 0);
        assert_eq!(list[0].name, "My Night Mix");
        assert_eq!(list[0].gains[9], MAX_DB, "gains must be clamped");

        // Same name (case-insensitive) overwrites instead of duplicating.
        let flat = [0.0; 10];
        assert_eq!(save_custom_preset(&mut list, "my night mix", &flat), Some(0));
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].gains, flat);

        assert_eq!(save_custom_preset(&mut list, "Gym", &PRESETS[1].1), Some(1));
        assert_eq!(custom_preset_match(&list, &PRESETS[1].1), Some(1));
        assert!(!rename_custom_preset(&mut list, 1, "MY NIGHT MIX"), "duplicate rejected");
        assert!(!rename_custom_preset(&mut list, 1, "  "));
        assert!(!rename_custom_preset(&mut list, 7, "Out of range"));
        assert!(rename_custom_preset(&mut list, 1, "Workout"));
        assert_eq!(list[1].name, "Workout");

        let long = "x".repeat(80);
        assert_eq!(sanitize_preset_name(&long).unwrap().chars().count(), MAX_PRESET_NAME_CHARS);

        assert!(delete_custom_preset(&mut list, 0));
        assert!(!delete_custom_preset(&mut list, 5));
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "Workout");

        for i in 0..MAX_CUSTOM_PRESETS + 3 {
            let _ = save_custom_preset(&mut list, &format!("P{i}"), &flat);
        }
        assert_eq!(list.len(), MAX_CUSTOM_PRESETS);
    }

    #[test]
    fn custom_preset_serde_roundtrip() {
        let p = CustomEqPreset {
            name: "Bassy".to_string(),
            gains: PRESETS[1].1,
        };
        let json = serde_json::to_string(std::slice::from_ref(&p)).unwrap();
        let back: Vec<CustomEqPreset> = serde_json::from_str(&json).unwrap();
        assert_eq!(back, [p]);
    }

    #[test]
    fn precomputed_eq_params_headroom_and_band_trig_match_reference() {
        fn reference_headroom_db(gains: &Gains, rate: f64) -> f32 {
            let coefs: [Coefs; 10] = std::array::from_fn(|i| design(i, gains[i], rate));
            let mut peak = 0.0f64;
            for k in 0..=80 {
                let f = 20.0 * (rate * 0.45 / 20.0).powf(k as f64 / 80.0);
                let p = phi(f, rate);
                let prod: f64 = coefs.iter().map(|c| c.power(p)).product();
                let db = 10.0 * prod.max(1e-12).log10();
                if db > peak {
                    peak = db;
                }
            }
            if peak > 0.05 {
                -(peak as f32 + 0.25)
            } else {
                0.0
            }
        }

        let params = Arc::new(EqParams::default());
        for (_, curve) in &PRESETS {
            let cleaned = clean_gains(curve);
            let expected = reference_headroom_db(&cleaned, 48_000.0);
            params.set(true, curve, true);
            let (_, snap_gains, snap_pre) = params.read_snapshot();
            assert_eq!(snap_gains, cleaned);
            assert!(
                (snap_pre - expected).abs() < 1e-6,
                "precomputed headroom {snap_pre} != reference {expected}"
            );

            params.set(true, curve, false);
            let (_, _, no_clip_off_pre) = params.read_snapshot();
            assert_eq!(no_clip_off_pre, 0.0);

            params.set(false, curve, true);
            let (_, disabled_gains, disabled_pre) = params.read_snapshot();
            assert_eq!(disabled_gains, [0.0; 10]);
            assert_eq!(disabled_pre, 0.0);
        }

        // Verify BandTrig::design matches full RBJ design() across sample rates and gains.
        for rate in [16_000.0, 44_100.0, 48_000.0, 96_000.0] {
            let table = BandTrig::table_for_rate(rate);
            for (i, trig) in table.iter().enumerate() {
                for db in [-12.0f32, -3.5, 0.0, 4.25, 12.0] {
                    let fast = trig.design(db);
                    let reference = design(i, db, rate);
                    assert!((fast.b0 - reference.b0).abs() < 1e-12);
                    assert!((fast.b1 - reference.b1).abs() < 1e-12);
                    assert!((fast.b2 - reference.b2).abs() < 1e-12);
                    assert!((fast.a1 - reference.a1).abs() < 1e-12);
                    assert!((fast.a2 - reference.a2).abs() < 1e-12);
                }
            }
        }

        // Verify inline stereo state allocates zero heap Vec capacity for mono/stereo, and falls back for >2ch.
        params.set(true, &PRESETS[1].1, true);
        let mono_eq = EqFilter::new(params.clone(), 48_000, 1);
        let stereo_eq = EqFilter::new(params.clone(), 48_000, 2);
        let mut surround_eq = EqFilter::new(params, 48_000, 4);
        assert_eq!(mono_eq.extra_state.capacity(), 0);
        assert_eq!(stereo_eq.extra_state.capacity(), 0);
        assert_eq!(surround_eq.extra_state.len(), 2);
        for ch in 0..4 {
            assert!(surround_eq.process(0.25, ch).is_finite());
        }
    }

    #[test]
    fn eq_filter_headroom_at_8khz_ignores_nyquist_bands_and_scales_across_sample_rates() {
        // Boost ONLY 4 kHz, 8 kHz, and 16 kHz (+9 dB each) with auto-headroom enabled:
        // at 8 kHz (0.45 * 8000 = 3600 Hz), all 3 bands are inactive and must NOT attenuate!
        let params = Arc::new(EqParams::default());
        let treble_only = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 9.0, 9.0, 9.0];
        params.set(true, &treble_only, true);

        let mut eq_8k = EqFilter::new(params.clone(), 8_000, 1);
        let eq_48k = EqFilter::new(params.clone(), 48_000, 1);
        assert_eq!(
            eq_8k.target_pre, 0.0,
            "8 kHz filter must ignore boosted 4k..16k bands above 3600 Hz"
        );
        assert!(!eq_8k.active, "8 kHz filter with only >3.6kHz boosts must bypass");
        assert!(
            eq_48k.target_pre < -8.0,
            "48 kHz filter must attenuate boosted 4k..16k stack, got {}",
            eq_48k.target_pre
        );
        let gain_1k_at_8k = sine_gain_db(&mut eq_8k, 1000.0, 8_000.0);
        assert!(
            gain_1k_at_8k.abs() < 0.01,
            "8 kHz 1 kHz tone must stay at 0 dB, got {gain_1k_at_8k}"
        );

        // Live version update at 8 kHz, 44.1 kHz, 96 kHz, and 192 kHz computes exact rate headroom.
        let mixed_curve = [0.0, 0.0, 0.0, 0.0, 0.0, 4.0, 0.0, 12.0, 12.0, 12.0];
        params.set(true, &mixed_curve, true);
        // Trigger a block boundary on eq_8k so update_block picks up the new version.
        for _ in 0..BLOCK_FRAMES {
            let _ = eq_8k.process(0.1, 0);
        }
        let expected_8k = headroom_db(&[0.0, 0.0, 0.0, 0.0, 0.0, 4.0, 0.0, 0.0, 0.0, 0.0], 8_000.0);
        assert!(
            (eq_8k.target_pre - expected_8k).abs() < 1e-5,
            "8 kHz live update headroom {} != expected {expected_8k}",
            eq_8k.target_pre
        );
        assert!(
            eq_8k.target_pre > -5.0,
            "8 kHz headroom must reflect only +4 dB @ 1kHz, not +12 dB treble"
        );

        for rate in [16_000u32, 44_100, 96_000, 192_000] {
            let eq_r = EqFilter::new(params.clone(), rate, 2);
            let trig = BandTrig::table_for_rate(rate as f64);
            let active_gains: Gains = std::array::from_fn(|i| {
                if trig[i].enabled {
                    mixed_curve[i]
                } else {
                    0.0
                }
            });
            let expected = headroom_db(&active_gains, rate as f64);
            assert!(
                (eq_r.target_pre - expected).abs() < 1e-5,
                "rate={rate}: target_pre {} != expected {expected}",
                eq_r.target_pre
            );
        }
    }
}
