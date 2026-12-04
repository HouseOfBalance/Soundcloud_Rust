//! Pure decision logic + shared types for gapless / crossfade transitions.
//!
//! The engine (`audio/engine.rs`) owns the side effects; this module keeps the timing rules
//! and the queue-advance rules testable:
//! - `PREFETCH_LEAD_SECS` (+ crossfade length) before the end of the current track the next
//!   queue entry is resolved and fully downloaded into the audio cache (or picked straight
//!   from the cache).
//! - Crossfade 0 → the next track is appended onto the *same* `rodio::Player` queue
//!   `APPEND_LEAD_SECS` before the end, which rodio plays back-to-back sample-accurately.
//! - Crossfade N s → a second player fades in (equal-power) while the old one fades out.
//! - If anything is late (format mismatch, unknown duration…), the prepared track is swapped in
//!   the moment the old player runs dry — still without any network round trip.

use std::path::PathBuf;
use std::sync::Arc;

use crate::audio::cache::LiveDownload;
use crate::models::{RepeatMode, StreamQuality};

/// How long before the end of a track the next one is pre-resolved / pre-buffered.
pub const PREFETCH_LEAD_SECS: f64 = 15.0;
/// How long before the end the next source is appended for sample-accurate gapless playback.
pub const APPEND_LEAD_SECS: f64 = 2.5;
/// Crossfade used when the next track's format differs from the current one (no same-queue append).
pub const FORMAT_SWITCH_FADE_SECS: f64 = 0.35;
/// Watcher cadence close to a transition.
pub const NEAR_END_TICK_MS: u64 = 100;
/// Watcher cadence while a crossfade volume ramp is running.
pub const CROSSFADE_TICK_MS: u64 = 40;
/// How long an engine-side auto-advance stays claimable by the UI's `play_track` call.
pub const AUTO_ADVANCE_TTL_SECS: u64 = 20;

/// The upcoming queue entry as seen by the queue owner (UI / headless controller).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NextTrackHint {
    pub track_id: u64,
    pub duration_ms: u64,
    pub prefer_hq: bool,
    pub cache_limit_mb: u64,
}

/// Callback answering "what plays after the current track?" (reads the headless queue mirror).
pub type NextProvider = Arc<dyn Fn() -> Option<NextTrackHint> + Send + Sync>;

/// Mirrors the `AudioEnded` queue-advance rules of the UI and the headless tray controller.
pub fn next_queue_index(len: usize, current: Option<usize>, repeat: RepeatMode) -> Option<usize> {
    if len == 0 {
        return None;
    }
    if repeat == RepeatMode::One {
        return current.filter(|&i| i < len);
    }
    match current {
        Some(i) if i + 1 < len => Some(i + 1),
        _ if repeat == RepeatMode::All => Some(0),
        _ => None,
    }
}

/// A next track that is fully available on disk.
#[derive(Debug, Clone)]
pub struct PreparedNext {
    pub hint: NextTrackHint,
    pub path: PathBuf,
    pub quality: StreamQuality,
}

/// Pre-buffering state for the track after `for_track`.
#[derive(Default)]
pub enum NextState {
    #[default]
    Idle,
    Fetching {
        for_track: u64,
        next_id: u64,
        abort: Arc<LiveDownload>,
    },
    Ready {
        for_track: u64,
        next: PreparedNext,
    },
    Appended {
        for_track: u64,
        next: PreparedNext,
        decoded_secs: Option<f64>,
    },
    Failed {
        for_track: u64,
        next_id: u64,
    },
}

impl NextState {
    pub fn for_track(&self) -> Option<u64> {
        match self {
            Self::Idle => None,
            Self::Fetching { for_track, .. }
            | Self::Ready { for_track, .. }
            | Self::Appended { for_track, .. }
            | Self::Failed { for_track, .. } => Some(*for_track),
        }
    }

    pub fn next_id(&self) -> Option<u64> {
        match self {
            Self::Idle => None,
            Self::Fetching { next_id, .. } | Self::Failed { next_id, .. } => Some(*next_id),
            Self::Ready { next, .. } | Self::Appended { next, .. } => Some(next.hint.track_id),
        }
    }
}

/// What the watcher should do for the current track at this tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TransitionStep {
    Wait,
    Prefetch,
    AppendGapless,
    Crossfade(f64),
}

/// Pure timing rule. `ready` = next track prepared on disk, `idle` = nothing prepared or in
/// flight yet, `remaining` = seconds left in the current track.
pub fn plan_transition(
    enabled: bool,
    idle: bool,
    ready: bool,
    remaining: f64,
    crossfade_secs: f64,
) -> TransitionStep {
    if !enabled || !remaining.is_finite() || remaining < 0.0 {
        return TransitionStep::Wait;
    }
    let xf = if crossfade_secs.is_finite() {
        crossfade_secs.max(0.0)
    } else {
        0.0
    };
    if idle {
        return if remaining <= PREFETCH_LEAD_SECS + xf {
            TransitionStep::Prefetch
        } else {
            TransitionStep::Wait
        };
    }
    if !ready {
        return TransitionStep::Wait;
    }
    if xf >= 0.05 {
        if remaining <= xf {
            return TransitionStep::Crossfade(remaining.clamp(0.05, xf));
        }
    } else if remaining <= APPEND_LEAD_SECS {
        return TransitionStep::AppendGapless;
    }
    TransitionStep::Wait
}

/// Whether the watcher should tick faster because a transition point is close.
pub fn near_transition(remaining: f64, crossfade_secs: f64) -> bool {
    remaining.is_finite() && remaining <= crossfade_secs.max(APPEND_LEAD_SECS) + 1.5
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_index_follows_repeat_rules() {
        assert_eq!(next_queue_index(0, None, RepeatMode::All), None);
        assert_eq!(next_queue_index(3, Some(0), RepeatMode::Off), Some(1));
        assert_eq!(next_queue_index(3, Some(2), RepeatMode::Off), None);
        assert_eq!(next_queue_index(3, Some(2), RepeatMode::All), Some(0));
        assert_eq!(next_queue_index(3, Some(1), RepeatMode::One), Some(1));
        assert_eq!(next_queue_index(3, Some(9), RepeatMode::One), None);
        assert_eq!(next_queue_index(3, None, RepeatMode::Off), None);
        assert_eq!(next_queue_index(3, None, RepeatMode::All), Some(0));
    }

    #[test]
    fn plan_prefetches_within_lead_and_appends_for_gapless() {
        assert_eq!(plan_transition(true, true, false, 120.0, 0.0), TransitionStep::Wait);
        assert_eq!(plan_transition(true, true, false, 14.0, 0.0), TransitionStep::Prefetch);
        assert_eq!(plan_transition(true, true, false, 20.0, 6.0), TransitionStep::Prefetch);
        assert_eq!(plan_transition(true, false, false, 1.0, 0.0), TransitionStep::Wait);
        assert_eq!(plan_transition(true, false, true, 10.0, 0.0), TransitionStep::Wait);
        assert_eq!(plan_transition(true, false, true, 2.0, 0.0), TransitionStep::AppendGapless);
        assert_eq!(plan_transition(false, true, false, 3.0, 0.0), TransitionStep::Wait);
        assert_eq!(plan_transition(true, true, false, f64::NAN, 0.0), TransitionStep::Wait);
    }

    #[test]
    fn plan_starts_crossfade_with_remaining_time_cap() {
        assert_eq!(plan_transition(true, false, true, 9.0, 6.0), TransitionStep::Wait);
        assert_eq!(plan_transition(true, false, true, 6.0, 6.0), TransitionStep::Crossfade(6.0));
        assert_eq!(plan_transition(true, false, true, 3.5, 6.0), TransitionStep::Crossfade(3.5));
        assert_eq!(plan_transition(true, false, true, 0.0, 6.0), TransitionStep::Crossfade(0.05));
    }

    #[test]
    fn near_transition_window() {
        assert!(near_transition(3.0, 0.0));
        assert!(!near_transition(30.0, 0.0));
        assert!(near_transition(7.0, 6.0));
        assert!(!near_transition(f64::INFINITY, 6.0));
    }
}
