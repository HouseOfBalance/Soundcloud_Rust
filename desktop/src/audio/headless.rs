//! Zero-CPU background playback controller for when the window is hidden to System Tray.
//!
//! On Windows, `eframe 0.33` / `winit` must not receive `request_repaint()` while the HWND
//! is hidden (`SW_HIDE`), because Windows drops `WM_PAINT` on hidden windows and leaves
//! `eframe` trapped in `ControlFlow::Poll` (spinning 1 CPU core at 100%).
//!
//! Instead, whenever the window is hidden, `AudioEnded`, global media keys, and tray menu
//! commands route to this sleeping thread (`bg_rx.recv()` = 0.0% CPU idle), which drives
//! `AudioEngine` + `MediaController` directly and marks state dirty for instant UI sync
//! when the window is restored.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use crossbeam_channel::{Receiver, Sender};

use crate::api::SoundCloudClient;
use crate::audio::engine::{AudioEngine, PlayTrackRequest};
use crate::audio::media_keys::{MediaAction, MediaController};
use crate::models::{AppEvent, RepeatMode, Track};
use crate::api::discover::{pick_radio_tracks, RADIO_FETCH_LIMIT}; // [discover]

#[derive(Debug, Clone)]
pub enum BgAction {
    AudioEnded,
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    SeekTo(f64),
    SeekRelative(f64),
}

impl From<MediaAction> for BgAction {
    fn from(a: MediaAction) -> Self {
        match a {
            MediaAction::Play => Self::Play,
            MediaAction::Pause => Self::Pause,
            MediaAction::Toggle => Self::Toggle,
            MediaAction::Next => Self::Next,
            MediaAction::Previous => Self::Previous,
            MediaAction::SeekTo(s) => Self::SeekTo(s),
            MediaAction::SeekRelative(d) => Self::SeekRelative(d),
        }
    }
}

#[derive(Debug, Clone)]
pub struct HeadlessSnapshot {
    pub queue_index: Option<usize>,
    pub active_load_gen: u64,
    pub is_buffering: bool,
    /// [discover] Autoplay Radio tracks appended while hidden (UI appends them to its queue).
    pub radio_appended: Vec<Track>,
}

#[derive(Default)]
struct SharedInner {
    queue: Vec<Track>,
    queue_index: Option<usize>,
    repeat: RepeatMode,
    prefer_hq: bool,
    cache_limit_mb: u64,
    active_load_gen: u64,
    is_buffering: bool,
    dirty: bool,
    // [discover]
    autoplay_radio: bool,
    radio_appended: Vec<Track>,
}

#[derive(Clone)]
pub struct HeadlessController {
    inner: Arc<Mutex<SharedInner>>,
    pub tx: Sender<BgAction>,
}

impl HeadlessController {
    pub fn spawn(
        rt: tokio::runtime::Handle,
        client: SoundCloudClient,
        audio: AudioEngine,
        media: MediaController,
        event_tx: Sender<AppEvent>,
        window_hidden: Arc<AtomicBool>,
        wake_ui: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let (tx, rx): (Sender<BgAction>, Receiver<BgAction>) = crossbeam_channel::unbounded();
        let inner = Arc::new(Mutex::new(SharedInner::default()));
        let state = inner.clone();

        let _ = std::thread::Builder::new()
            .name("bg-playback".into())
            .spawn(move || {
                while let Ok(action) = rx.recv() {
                    handle_bg_action(
                        action,
                        &state,
                        &rt,
                        &client,
                        &audio,
                        &media,
                        &event_tx,
                        &window_hidden,
                        &wake_ui,
                    );
                }
            });

        Self { inner, tx }
    }

    /// Mirrors UI queue/settings into shared state so headless tray playback stays in sync.
    #[allow(clippy::too_many_arguments)]
    pub fn sync_from_ui(
        &self,
        queue: &[Track],
        queue_index: Option<usize>,
        repeat: RepeatMode,
        prefer_hq: bool,
        cache_limit_mb: u64,
        active_load_gen: u64,
        is_buffering: bool,
    ) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.queue.clear();
        g.queue.extend_from_slice(queue);
        g.queue_index = queue_index;
        g.repeat = repeat;
        g.prefer_hq = prefer_hq;
        g.cache_limit_mb = cache_limit_mb;
        g.active_load_gen = active_load_gen;
        g.is_buffering = is_buffering;
        g.dirty = false;
    }

    /// Pulls any track changes performed while hidden in System Tray back into the UI.
    pub fn take_ui_sync(&self) -> Option<HeadlessSnapshot> {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if !g.dirty {
            return None;
        }
        g.dirty = false;
        Some(HeadlessSnapshot {
            queue_index: g.queue_index,
            active_load_gen: g.active_load_gen,
            is_buffering: g.is_buffering,
            radio_appended: std::mem::take(&mut g.radio_appended), // [discover]
        })
    }

    /// [discover] Mirrors the Autoplay Radio setting for tray (hidden-window) playback.
    pub fn set_autoplay_radio(&self, on: bool) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.autoplay_radio = on;
    }

    // [audio]
    /// Builds a lock-light callback reading the mirrored queue so `AudioEngine` can pre-buffer
    /// and gaplessly / crossfade-advance to the next track both in foreground and System Tray.
    pub fn next_provider(&self) -> crate::audio::gapless::NextProvider {
        let inner = self.inner.clone();
        Arc::new(move || {
            let g = inner.lock().unwrap_or_else(|e| e.into_inner());
            let idx = crate::audio::gapless::next_queue_index(g.queue.len(), g.queue_index, g.repeat)?;
            let track = g.queue.get(idx)?;
            Some(crate::audio::gapless::NextTrackHint {
                track_id: track.id,
                duration_ms: track.duration_ms,
                prefer_hq: g.prefer_hq,
                cache_limit_mb: g.cache_limit_mb,
            })
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_bg_action(
    action: BgAction,
    state: &Arc<Mutex<SharedInner>>,
    _rt: &tokio::runtime::Handle,
    client: &SoundCloudClient,
    audio: &AudioEngine,
    media: &MediaController,
    _event_tx: &Sender<AppEvent>,
    _window_hidden: &Arc<AtomicBool>,
    _wake_ui: &Arc<dyn Fn() + Send + Sync>,
) {
    match action {
        BgAction::Play => {
            audio.play();
            let snap = audio.snapshot();
            media.set_playback(true, snap.position_secs);
        }
        BgAction::Pause => {
            audio.pause();
            let snap = audio.snapshot();
            media.set_playback(false, snap.position_secs);
        }
        BgAction::Toggle => {
            let snap = audio.snapshot();
            if snap.has_track {
                let now_playing = audio.toggle_pause();
                media.set_playback(now_playing, snap.position_secs);
            } else {
                play_index_locked(state, 0, client, audio, media);
            }
        }
        BgAction::SeekTo(secs) => {
            audio.seek_async(client.clone(), secs);
            let snap = audio.snapshot();
            media.set_playback(snap.is_playing, secs);
        }
        BgAction::SeekRelative(delta) => {
            let snap = audio.snapshot();
            let target = (snap.position_secs + delta).max(0.0);
            audio.seek_async(client.clone(), target);
            media.set_playback(snap.is_playing, target);
        }
        BgAction::Next => {
            let next_idx = {
                let g = state.lock().unwrap_or_else(|e| e.into_inner());
                if g.queue.is_empty() {
                    None
                } else {
                    match g.queue_index {
                        Some(i) if i + 1 < g.queue.len() => Some(i + 1),
                        _ => Some(0),
                    }
                }
            };
            if let Some(idx) = next_idx {
                play_index_locked(state, idx, client, audio, media);
            }
        }
        BgAction::AudioEnded => {
            let next_idx = {
                let g = state.lock().unwrap_or_else(|e| e.into_inner());
                if g.queue.is_empty() {
                    None
                } else if g.repeat == RepeatMode::One {
                    g.queue_index
                } else {
                    match g.queue_index {
                        Some(i) if i + 1 < g.queue.len() => Some(i + 1),
                        _ if g.repeat == RepeatMode::All => Some(0),
                        _ => None,
                    }
                }
            };
            if let Some(idx) = next_idx {
                play_index_locked(state, idx, client, audio, media);
            }
            // [discover] Autoplay Radio when the queue ends while hidden to tray.
            if next_idx.is_none() {
                autoplay_radio_locked(state, _rt, client, audio, media);
            }
        }
        BgAction::Previous => {
            let snap = audio.snapshot();
            if snap.position_secs > 3.0 {
                audio.seek_async(client.clone(), 0.0);
                media.set_playback(snap.is_playing, 0.0);
                return;
            }
            let prev_idx = {
                let g = state.lock().unwrap_or_else(|e| e.into_inner());
                if g.queue.is_empty() {
                    None
                } else {
                    match g.queue_index {
                        Some(i) if i > 0 => Some(i - 1),
                        _ => Some(g.queue.len() - 1),
                    }
                }
            };
            if let Some(idx) = prev_idx {
                play_index_locked(state, idx, client, audio, media);
            }
        }
    }
}

fn play_index_locked(
    state: &Arc<Mutex<SharedInner>>,
    idx: usize,
    client: &SoundCloudClient,
    audio: &AudioEngine,
    media: &MediaController,
) {
    let (track, prefer_hq, cache_limit_mb) = {
        let mut g = state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(track) = g.queue.get(idx).cloned() else {
            return;
        };
        g.queue_index = Some(idx);
        g.is_buffering = true;
        g.dirty = true;
        (track, g.prefer_hq, g.cache_limit_mb)
    };

    media.set_metadata(&track.title, &track.artist, track.duration_ms as f64 / 1000.0);
    media.set_playback(true, 0.0);

    let gen = audio.play_track(
        client.clone(),
        PlayTrackRequest {
            track_id: track.id,
            duration_hint_ms: track.duration_ms,
            prefer_hq,
            cache_limit_mb,
        },
    );

    let mut g = state.lock().unwrap_or_else(|e| e.into_inner());
    g.active_load_gen = gen;
}

/// [discover] Autoplay Radio for tray playback: fetches related tracks for the last played
/// track (this thread is a plain std thread, so blocking on the runtime handle is safe),
/// appends them to the shared queue, records them for the UI, and continues playback.
fn autoplay_radio_locked(
    state: &Arc<Mutex<SharedInner>>,
    rt: &tokio::runtime::Handle,
    client: &SoundCloudClient,
    audio: &AudioEngine,
    media: &MediaController,
) {
    let (seed_id, existing) = {
        let g = state.lock().unwrap_or_else(|e| e.into_inner());
        if !g.autoplay_radio || g.repeat != RepeatMode::Off {
            return;
        }
        let Some(seed) = g.queue_index.and_then(|i| g.queue.get(i)) else {
            return;
        };
        let existing: std::collections::HashSet<u64> = g.queue.iter().map(|t| t.id).collect();
        (seed.id, existing)
    };
    let Ok(candidates) = rt.block_on(client.fetch_related_tracks(seed_id, RADIO_FETCH_LIMIT)) else {
        return;
    };
    let picked = pick_radio_tracks(candidates, &existing);
    if picked.is_empty() {
        return;
    }
    let start = {
        let mut g = state.lock().unwrap_or_else(|e| e.into_inner());
        // Bail out if the queue moved on while the request was in flight.
        if g.queue_index.and_then(|i| g.queue.get(i)).map(|t| t.id) != Some(seed_id) {
            return;
        }
        let start = g.queue.len();
        g.queue.extend(picked.iter().cloned());
        g.radio_appended.extend(picked);
        start
    };
    play_index_locked(state, start, client, audio, media);
}
