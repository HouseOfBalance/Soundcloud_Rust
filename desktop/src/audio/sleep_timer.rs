//! Sleep timer: 15 / 30 / 45 / 60 minutes or "end of current track", with a gentle master
//! fade-out before pausing.
//!
//! Pure state machine driven by the engine's existing watcher thread (no extra thread, no
//! polling of its own), so it keeps working while the window is hidden to the System Tray.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Length of the fade-out before the timer pauses playback.
pub const SLEEP_FADE_SECS: f64 = 8.0;
/// "End of track" mode pauses this many seconds before the end so the queue does not advance.
pub const END_OF_TRACK_MARGIN_SECS: f64 = 0.45;
/// Quick choices offered in the UI (minutes).
pub const SLEEP_PRESETS_MIN: [u32; 4] = [15, 30, 45, 60];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SleepMode {
    Minutes(u32),
    EndOfTrack,
}

/// Snapshot for the UI.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SleepStatus {
    pub mode: SleepMode,
    /// Seconds until playback pauses (`None` in end-of-track mode without a known duration).
    pub remaining_secs: Option<f64>,
}

/// Side effect requested from the engine for this tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SleepAction {
    None,
    /// Start ramping the master gain to silence over the given seconds.
    StartFade(f64),
    /// Pause playback now (the timer has disarmed itself).
    Pause,
}

#[derive(Debug, Clone, Copy)]
struct Armed {
    mode: SleepMode,
    deadline: Option<Instant>,
    fading: bool,
}

#[derive(Debug, Default)]
pub struct SleepTimer {
    armed: Option<Armed>,
    armed_flag: Arc<AtomicBool>,
}

impl SleepTimer {
    /// Shared lock-free flag reflecting whether the sleep timer is currently armed.
    pub fn armed_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.armed_flag)
    }

    pub fn arm(&mut self, mode: SleepMode, now: Instant) {
        let deadline = match mode {
            SleepMode::Minutes(m) => Some(now + Duration::from_secs(u64::from(m.clamp(1, 24 * 60)) * 60)),
            SleepMode::EndOfTrack => None,
        };
        self.armed = Some(Armed {
            mode,
            deadline,
            fading: false,
        });
        self.armed_flag.store(true, Ordering::Release);
    }

    /// Disarms the timer. Returns `true` if a fade-out was in progress (gain must be restored).
    pub fn cancel(&mut self) -> bool {
        let was_fading = self.armed.take().is_some_and(|a| a.fading);
        self.armed_flag.store(false, Ordering::Release);
        was_fading
    }

    #[allow(dead_code)]
    pub fn is_armed(&self) -> bool {
        self.armed_flag.load(Ordering::Acquire)
    }

    pub fn end_of_track_armed(&self) -> bool {
        self.armed.is_some_and(|a| a.mode == SleepMode::EndOfTrack)
    }

    pub fn status(&self, now: Instant, track_remaining: Option<f64>) -> Option<SleepStatus> {
        if !self.armed_flag.load(Ordering::Acquire) {
            return None;
        }
        let a = self.armed?;
        let remaining_secs = match a.mode {
            SleepMode::Minutes(_) => a
                .deadline
                .map(|d| d.saturating_duration_since(now).as_secs_f64()),
            SleepMode::EndOfTrack => track_remaining.map(|r| (r - END_OF_TRACK_MARGIN_SECS).max(0.0)),
        };
        Some(SleepStatus {
            mode: a.mode,
            remaining_secs,
        })
    }

    /// Advances the timer. `track_remaining` = seconds left in the playing track (if known).
    pub fn tick(&mut self, now: Instant, track_remaining: Option<f64>) -> SleepAction {
        if !self.armed_flag.load(Ordering::Acquire) {
            return SleepAction::None;
        }
        let Some(mut a) = self.armed else {
            self.armed_flag.store(false, Ordering::Release);
            return SleepAction::None;
        };
        let left = match a.mode {
            SleepMode::Minutes(_) => a
                .deadline
                .map(|d| d.saturating_duration_since(now).as_secs_f64())
                .unwrap_or(0.0),
            SleepMode::EndOfTrack => match track_remaining {
                Some(r) if r.is_finite() => r - END_OF_TRACK_MARGIN_SECS,
                _ => return SleepAction::None,
            },
        };
        if left <= 0.0 {
            self.armed = None;
            self.armed_flag.store(false, Ordering::Release);
            return SleepAction::Pause;
        }
        if left <= SLEEP_FADE_SECS && !a.fading {
            a.fading = true;
            self.armed = Some(a);
            return SleepAction::StartFade(left);
        }
        SleepAction::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minutes_timer_fades_then_pauses_once() {
        let t0 = Instant::now();
        let mut st = SleepTimer::default();
        st.arm(SleepMode::Minutes(15), t0);
        assert!(st.is_armed());
        assert_eq!(st.tick(t0 + Duration::from_secs(60), None), SleepAction::None);
        let rem = st.status(t0 + Duration::from_secs(60), None).unwrap().remaining_secs.unwrap();
        assert!((rem - 840.0).abs() < 0.01);

        match st.tick(t0 + Duration::from_secs(15 * 60 - 5), None) {
            SleepAction::StartFade(secs) => assert!((secs - 5.0).abs() < 0.01),
            other => panic!("expected fade, got {other:?}"),
        }
        // Fade only starts once.
        assert_eq!(st.tick(t0 + Duration::from_secs(15 * 60 - 3), None), SleepAction::None);
        assert_eq!(st.tick(t0 + Duration::from_secs(15 * 60 + 1), None), SleepAction::Pause);
        assert!(!st.is_armed());
        assert_eq!(st.tick(t0 + Duration::from_secs(16 * 60), None), SleepAction::None);
    }

    #[test]
    fn end_of_track_tracks_remaining_time() {
        let now = Instant::now();
        let mut st = SleepTimer::default();
        st.arm(SleepMode::EndOfTrack, now);
        assert!(st.end_of_track_armed());
        assert_eq!(st.tick(now, None), SleepAction::None);
        assert_eq!(st.tick(now, Some(60.0)), SleepAction::None);
        assert!(matches!(st.tick(now, Some(6.0)), SleepAction::StartFade(_)));
        assert_eq!(st.tick(now, Some(0.3)), SleepAction::Pause);
        assert!(!st.end_of_track_armed());
    }

    #[test]
    fn cancel_reports_fade_in_progress() {
        let now = Instant::now();
        let mut st = SleepTimer::default();
        st.arm(SleepMode::Minutes(30), now);
        assert!(!st.cancel());
        st.arm(SleepMode::EndOfTrack, now);
        let _ = st.tick(now, Some(4.0));
        assert!(st.cancel());
        assert!(st.status(now, Some(4.0)).is_none());
    }

    #[test]
    fn disarmed_atomic_flag_tracks_arm_cancel_and_fire() {
        let now = Instant::now();
        let mut st = SleepTimer::default();
        let flag = st.armed_flag();

        assert!(!flag.load(Ordering::Acquire));
        assert!(st.status(now, Some(100.0)).is_none());
        assert_eq!(st.tick(now, Some(100.0)), SleepAction::None);

        st.arm(SleepMode::Minutes(15), now);
        assert!(flag.load(Ordering::Acquire));
        assert!(st.status(now, None).is_some());

        assert!(!st.cancel());
        assert!(!flag.load(Ordering::Acquire));
        assert!(st.status(now, None).is_none());

        st.arm(SleepMode::EndOfTrack, now);
        assert!(flag.load(Ordering::Acquire));
        assert!(matches!(st.tick(now, Some(5.0)), SleepAction::StartFade(_)));
        assert!(flag.load(Ordering::Acquire));
        assert_eq!(
            st.tick(now, Some(END_OF_TRACK_MARGIN_SECS)),
            SleepAction::Pause
        );
        assert!(!flag.load(Ordering::Acquire));
        assert!(st.status(now, Some(END_OF_TRACK_MARGIN_SECS)).is_none());
    }
}
