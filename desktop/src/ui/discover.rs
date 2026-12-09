//! [discover] Glue between `MotlyApp` and the SoundCloud signature-experience features:
//! Autoplay Radio, the Home tab (Stream + Charts), Playlists & Albums search, pasted-link
//! resolve, and the current track's waveform seek bar.
//!
//! This is a child module of `ui`, so it can use `MotlyApp` internals directly; the hub
//! files (`ui/mod.rs`, `main_view.rs`, ...) only carry one-line hooks into these functions.

use std::collections::HashSet;
use std::future::Future;
use std::path::PathBuf;
use std::time::Instant;

use crossbeam_channel::Sender;

use crate::api::discover::{
    parse_soundcloud_link, pick_radio_tracks, ChartKind, DiscoverEvent, Resolved,
    PLAYLIST_SEARCH_PAGE, RADIO_FETCH_LIMIT,
};
use crate::api::external_import::{
    imp_tr, imported_playlist_ready_toast, importing_from_platform_toast, is_imported_playlist_id,
    load_imported_playlists, parse_external_music_url, remove_imported_playlist,
    save_imported_playlists_background, upsert_imported_playlist,
};
use crate::api::smart_radio::{
    effective_artist_key, filter_fresh_preserving_spacing, format_smart_mix_toast,
    publish_global_summary, select_radio_seeds, SmartRadioRequest, TasteProfile, TasteSummary,
    FAST_SKIP_THRESHOLD_SECS,
};
use crate::api::SoundCloudClient;
use crate::audio::PlaybackSnapshot;
use crate::i18n::{dtr, playing_from_link_toast, resolve_failed_toast};
use crate::library::unix_now;
use crate::models::{AppEvent, NavTab, Playlist, RepeatMode, ToastKind, Track};
use crate::ui::MotlyApp;

/// Tracks cumulative real listening duration for the currently loaded track so seeks, pauses,
/// unfocused repaints, and gapless/crossfade transitions never misclassify fast-skips vs completions.
pub struct ActiveListenSession {
    pub track: Track,
    pub listened_secs: f64,
    pub playing_since: Option<Instant>,
    pub started_in_session: bool,
    pub completed_recorded: bool,
}

impl ActiveListenSession {
    fn flush_elapsed(&mut self, speed: f32) {
        if let Some(since) = self.playing_since.take() {
            let dt = since.elapsed().as_secs_f64() * f64::from(speed.clamp(0.5, 2.0));
            if dt.is_finite() && dt > 0.0 {
                self.listened_secs += dt;
            }
        }
    }
}

/// Sub-sections of the Home tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HomeSection {
    #[default]
    Stream,
    Charts,
    Imported, // [spotify-yt-import]
}

/// All UI-thread state owned by the discover feature group (one field on `MotlyApp`).
#[derive(Default)]
pub struct DiscoverState {
    // Home
    pub home_initialized: bool,
    pub home_section: HomeSection,
    pub stream: Vec<Track>,
    pub stream_next: Option<String>,
    pub stream_loaded_for: Option<u64>,
    pub stream_busy: bool,
    pub stream_error: Option<String>,
    pub chart_kind: ChartKind,
    pub chart_genre: usize,
    pub charts: Vec<Track>,
    pub charts_next: Option<String>,
    pub charts_key: Option<(ChartKind, usize)>,
    pub charts_busy: bool,
    pub charts_error: Option<String>,

    // Search: Playlists & Albums + resolved / opened playlist detail
    pub search_playlists: Vec<Playlist>,
    pub search_playlists_has_more: bool,
    pub search_playlists_offset: usize,
    pub open_playlist: Option<Playlist>,
    pub open_playlist_busy: bool,
    pub pending_play_playlist: Option<u64>,

    // Autoplay Radio
    pub radio_busy: bool,

    // Waveform seek bar (current track only)
    pub wave_track_id: Option<u64>,
    pub wave_requested: bool,
    pub wave_bars: Vec<f32>,
    pub wave_has_track: bool,
    pub wave_pos_secs: f64,
    pub wave_dur_secs: f64,
    pub wave_drag: Option<f64>,
    pub pending_seek: Option<f64>,

    // [smart-radio] Behavioral TasteProfile & 1-click Smart Mix state
    pub taste_path: PathBuf,
    pub taste_rev: u64,
    pub taste: TasteProfile,
    pub taste_summary: TasteSummary,
    pub active_listen: Option<ActiveListenSession>,
    pub smart_mix_busy: bool,

    // [spotify-yt-import] Saved Spotify / YouTube playlists & quick-import bar state
    pub imported_path: PathBuf,
    pub imported_playlists: Vec<Playlist>,
    pub import_input: String,
    pub import_busy: bool,
    pub pending_clipboard_import: bool,
    pub open_playlist_return_home: bool,
}

/// Discover-specific UI intents (common ones reuse `MainViewAction` fields).
#[derive(Default)]
pub struct DiscoverAction {
    pub refresh_stream: bool,
    pub load_more_stream: bool,
    pub reload_charts: bool,
    pub load_more_charts: bool,
    pub open_playlist: Option<Playlist>,
    pub play_playlist: Option<Playlist>,
    pub close_playlist: bool,
    pub start_smart_mix: bool, // [smart-radio]
    // [spotify-yt-import]
    pub submit_import_url: Option<String>,
    pub open_home_imports: bool,
    pub toggle_save_imported: Option<Playlist>,
    pub notify_clipboard_invalid: bool,
}

fn set_liked(list: &mut [Track], track_id: u64, liked: bool) {
    for t in list.iter_mut().filter(|t| t.id == track_id) {
        t.liked = liked;
    }
}

fn extend_unique(target: &mut Vec<Track>, more: Vec<Track>) {
    let mut seen: HashSet<u64> = target.iter().map(|t| t.id).collect();
    target.extend(more.into_iter().filter(|t| seen.insert(t.id)));
}

/// Runs a Playlists & Albums search page (spawned from `MotlyApp::trigger_search`).
pub(super) async fn run_playlist_search(
    client: &SoundCloudClient,
    query: &str,
    offset: usize,
    append: bool,
    tx: &Sender<AppEvent>,
) {
    let ev = match client.search_playlists_and_albums(query, offset).await {
        Ok((playlists, has_more)) => DiscoverEvent::PlaylistSearchResults {
            playlists,
            has_more,
            append,
        },
        Err(e) => DiscoverEvent::PlaylistSearchFailed(e),
    };
    let _ = tx.send(AppEvent::Discover(ev));
}

impl MotlyApp {
    fn discover_spawn<F>(&self, fut: F)
    where
        F: Future<Output = DiscoverEvent> + Send + 'static,
    {
        let tx = self.event_tx.clone();
        let wake = self.wake_ui_closure();
        self.rt.spawn(async move {
            let ev = fut.await;
            let _ = tx.send(AppEvent::Discover(ev));
            wake();
        });
    }

    fn discover_can_stream(&self) -> bool {
        self.user.is_some() && self.config.oauth_token.is_some()
    }

    /// [smart-radio] Loads `taste.json` next to `config.json` on startup and syncs tray state.
    pub(super) fn discover_init(&mut self) {
        self.discover.taste_path = self.cfg_path.with_file_name("taste.json");
        self.discover.taste = TasteProfile::load(&self.discover.taste_path);
        self.discover.taste_rev = 1;
        // [spotify-yt-import]
        self.discover.imported_path = self.cfg_path.with_file_name("imported_playlists.json");
        self.discover.imported_playlists = load_imported_playlists(&self.discover.imported_path);
        let summary = self.discover.taste.summary(unix_now());
        self.discover.taste_summary = summary;
        publish_global_summary(summary);
        if let Some(restored) = self.current_track().cloned() {
            self.discover.active_listen = Some(ActiveListenSession {
                track: restored,
                listened_secs: 0.0,
                playing_since: None,
                started_in_session: false,
                completed_recorded: false,
            });
        }
        self.discover_sync_headless();
    }

    /// [smart-radio] Mirrors Smart Radio toggle, learned `TasteProfile`, and recent history into tray state.
    pub(super) fn discover_sync_headless(&self) {
        let recent = self
            .library
            .history
            .entries
            .iter()
            .take(24)
            .map(|e| &e.track);
        self.headless.sync_smart_radio(
            self.config.smart_radio,
            self.discover.taste_rev,
            &self.discover.taste,
            recent,
        );
    }

    pub(super) fn discover_save_taste(&mut self) {
        let now = unix_now();
        self.discover
            .taste
            .save_background(&self.discover.taste_path, now);
        self.discover.taste_rev = self.discover.taste_rev.wrapping_add(1).max(1);
        let summary = self.discover.taste.summary(now);
        self.discover.taste_summary = summary;
        publish_global_summary(summary);
        self.discover_sync_headless();
    }

    /// [smart-radio] Resets the persisted `TasteProfile` from Settings -> Account & General.
    pub(super) fn discover_reset_taste(&mut self, ctx: &egui::Context) {
        self.discover.taste.clear();
        self.discover_save_taste();
        let msg = dtr(self.config.language).toast_taste_reset;
        self.show_toast(ctx, ToastKind::Success, msg);
    }

    /// [smart-radio] Records natural full completion (`AppEvent::AudioEnded` / gapless `AutoAdvanced`)
    /// before `play_next(true)` switches `queue_index`.
    pub(super) fn discover_on_audio_ended(&mut self) {
        let speed = self.config.playback_speed;
        let now = unix_now();
        let completed_track = if let Some(ref mut sess) = self.discover.active_listen {
            sess.flush_elapsed(speed);
            if sess.completed_recorded {
                None
            } else {
                sess.completed_recorded = true;
                Some((sess.track.clone(), sess.listened_secs))
            }
        } else {
            self.current_track()
                .cloned()
                .map(|t| {
                    let dur_s = t.duration_ms as f64 / 1000.0;
                    (t, dur_s)
                })
        };
        if let Some((track, secs)) = completed_track {
            self.discover.taste.record_listen(&track, secs, true, now);
            self.discover_save_taste();
        }
    }

    /// [smart-radio] Flushes behavioral listen/skip telemetry for the outgoing track right before
    /// `play_queue_at(index)` starts a new track.
    pub(super) fn discover_before_play_index(&mut self, next_index: usize) {
        let Some(next_track) = self.queue.get(next_index).cloned() else {
            return;
        };
        let speed = self.config.playback_speed;
        if let Some(mut prev) = self.discover.active_listen.take() {
            prev.flush_elapsed(speed);
            if !prev.completed_recorded && prev.started_in_session {
                let now = unix_now();
                self.discover
                    .taste
                    .record_listen(&prev.track, prev.listened_secs, false, now);
                self.discover_save_taste();
            }
        }
        self.discover.active_listen = Some(ActiveListenSession {
            track: next_track,
            listened_secs: 0.0,
            playing_since: None,
            started_in_session: true,
            completed_recorded: false,
        });
    }

    fn discover_update_listen_tracker(&mut self, snap: &PlaybackSnapshot) {
        if self.drain_tray_listen_signals() {
            self.discover.active_listen = self.current_track().cloned().map(|t| ActiveListenSession {
                track: t,
                listened_secs: 0.0,
                playing_since: (snap.has_track && snap.is_playing && !self.is_buffering)
                    .then(Instant::now),
                started_in_session: snap.is_playing || self.is_buffering,
                completed_recorded: false,
            });
            return;
        }

        let speed = self.config.playback_speed;
        let actively_playing = snap.has_track && snap.is_playing && !self.is_buffering;
        let cur_id = self.current_track().map(|t| t.id);

        if self.discover.active_listen.as_ref().map(|s| s.track.id) == cur_id {
            if let Some(ref mut sess) = self.discover.active_listen {
                sess.flush_elapsed(speed);
                if actively_playing {
                    sess.started_in_session = true;
                    sess.playing_since = Some(Instant::now());
                }
            }
            return;
        }

        let cur_track = self.current_track().cloned();
        match (self.discover.active_listen.take(), cur_track) {
            (Some(mut sess), Some(cur)) if sess.track.id == cur.id => {
                sess.flush_elapsed(speed);
                if actively_playing {
                    sess.started_in_session = true;
                    sess.playing_since = Some(Instant::now());
                }
                self.discover.active_listen = Some(sess);
            }
            (Some(mut prev), next_opt) => {
                prev.flush_elapsed(speed);
                let should_record = !prev.completed_recorded
                    && prev.started_in_session
                    && (next_opt.is_some() || prev.listened_secs >= FAST_SKIP_THRESHOLD_SECS);
                if should_record {
                    let now = unix_now();
                    self.discover
                        .taste
                        .record_listen(&prev.track, prev.listened_secs, false, now);
                    self.discover_save_taste();
                }
                self.discover.active_listen = next_opt.map(|t| ActiveListenSession {
                    track: t,
                    listened_secs: 0.0,
                    playing_since: actively_playing.then(Instant::now),
                    started_in_session: actively_playing || self.is_buffering,
                    completed_recorded: false,
                });
            }
            (None, Some(cur)) => {
                self.discover.active_listen = Some(ActiveListenSession {
                    track: cur,
                    listened_secs: 0.0,
                    playing_since: actively_playing.then(Instant::now),
                    started_in_session: actively_playing || self.is_buffering,
                    completed_recorded: false,
                });
            }
            (None, None) => {}
        }
    }

    /// Per-frame hook (before the main stage renders): mirrors playback for the waveform bar
    /// and lazily fetches the current track's waveform while Now Playing is visible.
    pub(super) fn discover_pre_frame(&mut self, snap: &PlaybackSnapshot) {
        crate::audio::headless::set_headless_playing_global(snap.is_playing || self.is_buffering);
        self.discover_update_listen_tracker(snap); // [smart-radio]
        self.discover.wave_has_track = snap.has_track;
        self.discover.wave_pos_secs = snap.position_secs;
        self.discover.wave_dur_secs = snap.duration_secs;

        let cur = self
            .queue_index
            .and_then(|i| self.queue.get(i))
            .map(|t| t.id);
        if self.discover.wave_track_id != cur {
            self.discover.wave_track_id = cur;
            self.discover.wave_bars = Vec::new();
            self.discover.wave_requested = false;
            self.discover.wave_drag = None;
        }
        if self.now_playing_open && !self.discover.wave_requested {
            if let Some(track_id) = cur {
                self.discover.wave_requested = true;
                let client = self.client.clone();
                self.discover_spawn(async move {
                    match client.fetch_waveform_bars(track_id).await {
                        Ok(bars) => DiscoverEvent::WaveformLoaded { track_id, bars },
                        Err(_) => DiscoverEvent::WaveformUnavailable { track_id },
                    }
                });
            }
        }
    }

    /// Per-frame hook (after the main stage renders): applies discover intents, waveform
    /// seeks, and lazily loads Home data when the tab is visible.
    pub(super) fn discover_handle_action(&mut self, act: DiscoverAction) {
        if let Some(secs) = self.discover.pending_seek.take() {
            let playing = self.audio.snapshot().is_playing;
            self.seek_to(secs, playing);
        }
        if act.refresh_stream {
            self.discover_load_stream(false);
        }
        if act.load_more_stream {
            self.discover_load_stream(true);
        }
        if act.reload_charts {
            self.discover.charts_key = None;
            self.discover_load_charts(false);
        }
        if act.load_more_charts {
            self.discover_load_charts(true);
        }
        if act.close_playlist {
            let back_home = self.discover.open_playlist_return_home;
            self.discover.open_playlist_return_home = false;
            self.discover.open_playlist = None;
            self.discover.open_playlist_busy = false;
            if back_home {
                self.active_tab = NavTab::Home;
            }
        }
        if let Some(pl) = act.open_playlist {
            self.discover_open_playlist(pl);
        }
        if let Some(pl) = act.play_playlist {
            self.discover_play_playlist(pl);
        }
        if act.start_smart_mix {
            self.discover_start_smart_mix();
        }
        // [spotify-yt-import]
        if act.open_home_imports {
            self.active_tab = NavTab::Home;
            self.profile_view_open = false;
            self.now_playing_open = false;
            self.discover.home_section = HomeSection::Imported;
        }
        if let Some(raw_url) = act.submit_import_url {
            let trimmed = raw_url.trim().to_string();
            if !trimmed.is_empty() && !self.discover_intercept_search(&trimmed, false) {
                let ctx = self.egui_ctx.clone();
                let msg = imp_tr(self.config.language).toast_clipboard_not_link;
                self.show_toast(&ctx, ToastKind::Info, msg);
            }
        }
        if let Some(pl) = act.toggle_save_imported {
            let ctx = self.egui_ctx.clone();
            let lang = self.config.language;
            if self.discover.imported_playlists.iter().any(|p| p.id == pl.id) {
                remove_imported_playlist(&mut self.discover.imported_playlists, pl.id);
                save_imported_playlists_background(
                    &self.discover.imported_path,
                    &self.discover.imported_playlists,
                );
                self.show_toast(&ctx, ToastKind::Info, imp_tr(lang).toast_playlist_removed);
            } else {
                upsert_imported_playlist(&mut self.discover.imported_playlists, pl);
                save_imported_playlists_background(
                    &self.discover.imported_path,
                    &self.discover.imported_playlists,
                );
                self.show_toast(&ctx, ToastKind::Success, imp_tr(lang).toast_playlist_saved);
            }
        }
        if act.notify_clipboard_invalid {
            let ctx = self.egui_ctx.clone();
            let msg = imp_tr(self.config.language).toast_clipboard_not_link;
            self.show_toast(&ctx, ToastKind::Info, msg);
        }
        if self.active_tab == NavTab::Home && !self.profile_view_open && !self.now_playing_open {
            self.discover_ensure_home_loaded();
        }
    }

    fn discover_ensure_home_loaded(&mut self) {
        let can_stream = self.discover_can_stream();
        if !self.discover.home_initialized {
            self.discover.home_initialized = true;
            self.discover.home_section = if can_stream {
                HomeSection::Stream
            } else {
                HomeSection::Charts
            };
        }
        match self.discover.home_section {
            HomeSection::Stream => {
                let uid = self.user.as_ref().map(|u| u.id);
                if can_stream && self.discover.stream_loaded_for != uid && !self.discover.stream_busy
                {
                    self.discover_load_stream(false);
                }
            }
            HomeSection::Charts => {
                let key = (self.discover.chart_kind, self.discover.chart_genre);
                if self.discover.charts_key != Some(key) && !self.discover.charts_busy {
                    self.discover_load_charts(false);
                }
            }
            HomeSection::Imported => {}
        }
    }

    fn discover_load_stream(&mut self, append: bool) {
        if self.discover.stream_busy || !self.discover_can_stream() {
            return;
        }
        let next = if append {
            let Some(n) = self.discover.stream_next.clone() else {
                return;
            };
            Some(n)
        } else {
            None
        };
        self.discover.stream_busy = true;
        self.discover.stream_error = None;
        let client = self.client.clone();
        self.discover_spawn(async move {
            match client.fetch_stream_page(next.as_deref()).await {
                Ok((tracks, next_href)) => DiscoverEvent::StreamPage {
                    tracks,
                    next_href,
                    append,
                },
                Err(e) => DiscoverEvent::StreamFailed(e),
            }
        });
    }

    fn discover_load_charts(&mut self, append: bool) {
        if self.discover.charts_busy {
            return;
        }
        let next = if append {
            let Some(n) = self.discover.charts_next.clone() else {
                return;
            };
            Some(n)
        } else {
            None
        };
        let (kind, genre) = (self.discover.chart_kind, self.discover.chart_genre);
        self.discover.charts_busy = true;
        self.discover.charts_error = None;
        let client = self.client.clone();
        self.discover_spawn(async move {
            match client.fetch_chart_page(kind, genre, next.as_deref()).await {
                Ok((tracks, next_href)) => DiscoverEvent::ChartsPage {
                    kind,
                    genre,
                    tracks,
                    next_href,
                    append,
                },
                Err(error) => DiscoverEvent::ChartsFailed { kind, genre, error },
            }
        });
    }

    fn discover_open_playlist(&mut self, pl: Playlist) {
        let pid = pl.id;
        let needs_tracks = !is_imported_playlist_id(pid)
            && (pl.tracks.is_empty() || pl.tracks.len() < pl.track_count);
        self.discover.open_playlist_return_home = self.active_tab == NavTab::Home;
        self.active_tab = NavTab::Search;
        self.profile_view_open = false;
        self.now_playing_open = false;
        self.discover.open_playlist = Some(pl);
        self.discover.open_playlist_busy = false;
        if needs_tracks {
            self.discover.open_playlist_busy = true;
            self.discover_fetch_playlist_tracks(pid);
        }
    }

    fn discover_play_playlist(&mut self, pl: Playlist) {
        if !pl.tracks.is_empty() && (is_imported_playlist_id(pl.id) || pl.tracks.len() >= pl.track_count) {
            self.queue = pl.tracks;
            self.play_queue_at(0);
            if self.shuffle {
                self.shuffle_upcoming_queue();
            }
        } else {
            self.discover.pending_play_playlist = Some(pl.id);
            self.discover_fetch_playlist_tracks(pl.id);
        }
    }

    fn discover_fetch_playlist_tracks(&mut self, playlist_id: u64) {
        let client = self.client.clone();
        let hl = match self.config.language {
            crate::i18n::Language::Vietnamese => "vi",
            crate::i18n::Language::English => "en",
        };
        self.discover_spawn(async move {
            let res = if crate::api::ytmusic::is_ytm_playlist_id(playlist_id) {
                client.fetch_ytm_playlist_tracks_by_id(playlist_id, hl).await
            } else {
                client.fetch_playlist_tracks(playlist_id).await
            };
            match res {
                Ok(tracks) => DiscoverEvent::PlaylistTracksLoaded {
                    playlist_id,
                    tracks,
                },
                Err(error) => DiscoverEvent::PlaylistTracksFailed { playlist_id, error },
            }
        });
    }

    /// Hook at the top of `trigger_search`: resolves pasted SoundCloud, Spotify, YouTube, or
    /// YouTube Music links instead of running a text search. Returns `true` when handled here.
    pub(super) fn discover_intercept_search(&mut self, query: &str, append: bool) -> bool {
        if append {
            return false;
        }
        if let Some(link) = parse_soundcloud_link(query) {
            self.search_busy = true;
            self.discover.import_busy = true;
            self.search_error = None;
            let client = self.client.clone();
            self.discover_spawn(async move {
                match client.resolve_link(&link).await {
                    Ok(resolved) => DiscoverEvent::Resolved(resolved),
                    Err(e) => DiscoverEvent::ResolveFailed(e),
                }
            });
            return true;
        }
        if let Some(ext_link) = parse_external_music_url(query) {
            if self.discover.import_busy {
                return true;
            }
            self.search_busy = true;
            self.discover.import_busy = true;
            self.search_error = None;
            let ctx = self.egui_ctx.clone();
            let toast_msg = importing_from_platform_toast(
                self.config.language,
                ext_link.platform(),
                ext_link.is_collection(),
            );
            self.show_toast(&ctx, ToastKind::Info, toast_msg);
            let client = self.client.clone();
            self.discover_spawn(async move {
                match client.resolve_external_music_link(&ext_link).await {
                    Ok(resolved) => DiscoverEvent::Resolved(resolved),
                    Err(e) => DiscoverEvent::ResolveFailed(e),
                }
            });
            return true;
        }
        self.discover.open_playlist = None;
        self.discover.open_playlist_busy = false;
        false
    }

    /// Hook in `play_next`: when the queue ended (Repeat Off), fetch related tracks for the
    /// last played track (multi-seed Smart Radio when enabled) and keep playing.
    pub(super) fn discover_start_radio(&mut self) {
        if !self.config.autoplay_radio || self.repeat != RepeatMode::Off || self.discover.radio_busy
        {
            return;
        }
        let Some(seed_track) = self.current_track().cloned() else {
            return;
        };
        let seed_id = seed_track.id;
        self.discover.radio_busy = true;
        let client = self.client.clone();

        if self.config.smart_radio {
            let req = SmartRadioRequest::from_app_state(
                Some(&seed_track),
                &self.queue,
                &self.library.history,
                &self.likes_tracks,
                &self.discover.charts,
                &self.discover.taste,
                unix_now(),
            );
            self.discover_spawn(async move {
                match client.fetch_smart_radio_tracks(&req).await {
                    Ok(tracks) => DiscoverEvent::SmartRadioLoaded { seed_id, tracks },
                    Err(_) => DiscoverEvent::RadioFailed { seed_id },
                }
            });
        } else {
            self.discover_spawn(async move {
                match client.fetch_related_tracks(seed_id, RADIO_FETCH_LIMIT).await {
                    Ok(tracks) => DiscoverEvent::RadioLoaded { seed_id, tracks },
                    Err(_) => DiscoverEvent::RadioFailed { seed_id },
                }
            });
        }
    }

    /// [smart-radio] Launches a fresh 1-click Smart Mix queue from Home using top learned
    /// favorite artists/tracks, recent history, likes, or trending fallback seeds.
    fn discover_start_smart_mix(&mut self) {
        if self.discover.smart_mix_busy {
            return;
        }
        self.discover.smart_mix_busy = true;

        let mut seen: HashSet<u64> = HashSet::new();
        let mut fallback_pool: Vec<Track> = Vec::with_capacity(32);
        for t in self
            .current_track()
            .into_iter()
            .chain(self.discover.stream.iter())
            .chain(self.discover.charts.iter())
            .chain(self.search_results.iter())
        {
            if seen.insert(t.id) {
                fallback_pool.push(t.clone());
                if fallback_pool.len() >= 48 {
                    break;
                }
            }
        }

        let mut req = SmartRadioRequest::from_app_state(
            None,
            &[],
            &self.library.history,
            &self.likes_tracks,
            &fallback_pool,
            &self.discover.taste,
            unix_now(),
        );
        let client = self.client.clone();
        self.discover_spawn(async move {
            if req.seeds.is_empty() {
                match client.fetch_chart_page(ChartKind::Trending, 0, None).await {
                    Ok((chart_tracks, _)) => {
                        req.seeds = select_radio_seeds(
                            None,
                            &[],
                            &[],
                            &chart_tracks,
                            &req.taste,
                            req.now_unix,
                        );
                    }
                    Err(e) => return DiscoverEvent::SmartMixFailed(e),
                }
            }
            match client.fetch_smart_radio_tracks(&req).await {
                Ok(tracks) => DiscoverEvent::SmartMixLoaded { tracks },
                Err(e) => DiscoverEvent::SmartMixFailed(e),
            }
        });
    }

    /// Hook at the end of `apply_like_state`: keeps hearts in discover lists in sync and
    /// records explicit like/unlike boosts (`+2.5` / `-2.0`) in `TasteProfile`.
    pub(super) fn discover_apply_like_state(&mut self, track_id: u64, liked: bool) {
        set_liked(&mut self.discover.stream, track_id, liked);
        set_liked(&mut self.discover.charts, track_id, liked);
        for pl in self
            .discover
            .search_playlists
            .iter_mut()
            .chain(self.discover.imported_playlists.iter_mut())
            .chain(self.discover.open_playlist.iter_mut())
        {
            set_liked(&mut pl.tracks, track_id, liked);
        }

        // [smart-radio] Locate track metadata so artist & token affinities update alongside track_id.
        let found = self
            .queue
            .iter()
            .chain(self.likes_tracks.iter())
            .chain(self.search_results.iter())
            .chain(self.discover.stream.iter())
            .chain(self.discover.charts.iter())
            .chain(self.library.history.entries.iter().map(|e| &e.track))
            .find(|t| t.id == track_id)
            .cloned();
        self.discover
            .taste
            .record_like(found.as_ref(), track_id, liked, unix_now());
        self.discover_save_taste();
    }

    /// Hook in `drain_events` for `AppEvent::Discover`.
    pub(super) fn discover_handle_event(&mut self, ctx: &egui::Context, ev: DiscoverEvent) {
        let lang = self.config.language;
        match ev {
            DiscoverEvent::RadioLoaded { seed_id, tracks } => {
                self.discover.radio_busy = false;
                let still_at_end = self.current_track().map(|t| t.id) == Some(seed_id)
                    && self.queue_index.is_some_and(|i| i + 1 >= self.queue.len())
                    && !self.is_buffering
                    && !self.audio.snapshot().is_playing;
                if !still_at_end {
                    return;
                }
                let existing: HashSet<u64> = self.queue.iter().map(|t| t.id).collect();
                let picked = pick_radio_tracks(tracks, &existing);
                if picked.is_empty() {
                    self.show_toast(ctx, ToastKind::Info, dtr(lang).toast_radio_none);
                    return;
                }
                let start = self.queue.len();
                self.queue.extend(picked);
                self.play_queue_at(start);
                self.show_toast(ctx, ToastKind::Info, dtr(lang).toast_radio_continue);
            }
            DiscoverEvent::RadioFailed { seed_id } => {
                self.discover.radio_busy = false;
                if self.current_track().map(|t| t.id) == Some(seed_id) {
                    self.show_toast(ctx, ToastKind::Info, dtr(lang).toast_radio_none);
                }
            }
            DiscoverEvent::StreamPage {
                tracks,
                next_href,
                append,
            } => {
                self.discover.stream_busy = false;
                self.discover.stream_next = next_href;
                if append {
                    extend_unique(&mut self.discover.stream, tracks);
                } else {
                    self.discover.stream = tracks;
                    self.discover.stream_loaded_for = self.user.as_ref().map(|u| u.id);
                }
                self.discover.stream.shrink_to_fit();
            }
            DiscoverEvent::StreamFailed(err) => {
                self.discover.stream_busy = false;
                self.discover.stream_loaded_for = self.user.as_ref().map(|u| u.id);
                self.discover.stream_error = Some(err);
            }
            DiscoverEvent::ChartsPage {
                kind,
                genre,
                tracks,
                next_href,
                append,
            } => {
                self.discover.charts_busy = false;
                let key = (kind, genre);
                if key == (self.discover.chart_kind, self.discover.chart_genre) {
                    self.discover.charts_next = next_href;
                    if append && self.discover.charts_key == Some(key) {
                        extend_unique(&mut self.discover.charts, tracks);
                    } else {
                        self.discover.charts = tracks;
                    }
                    self.discover.charts.shrink_to_fit();
                    self.discover.charts_key = Some(key);
                }
            }
            DiscoverEvent::ChartsFailed { kind, genre, error } => {
                self.discover.charts_busy = false;
                let key = (kind, genre);
                if key == (self.discover.chart_kind, self.discover.chart_genre) {
                    self.discover.charts_key = Some(key);
                    self.discover.charts = Vec::new();
                    self.discover.charts_next = None;
                    self.discover.charts_error = Some(error);
                }
            }
            DiscoverEvent::PlaylistSearchResults {
                playlists,
                has_more,
                append,
            } => {
                self.search_busy = false;
                self.discover.search_playlists_has_more = has_more;
                if append {
                    let mut seen: HashSet<u64> =
                        self.discover.search_playlists.iter().map(|p| p.id).collect();
                    self.discover
                        .search_playlists
                        .extend(playlists.into_iter().filter(|p| seen.insert(p.id)));
                    self.discover.search_playlists_offset += PLAYLIST_SEARCH_PAGE;
                } else {
                    self.discover.search_playlists = playlists;
                    self.discover.search_playlists_offset = PLAYLIST_SEARCH_PAGE;
                }
                self.discover.search_playlists.shrink_to_fit();
            }
            DiscoverEvent::PlaylistSearchFailed(err) => {
                self.search_busy = false;
                self.search_error = Some(err.clone());
                self.show_toast(ctx, ToastKind::Error, err);
            }
            DiscoverEvent::PlaylistTracksLoaded {
                playlist_id,
                tracks,
            } => {
                if let Some(pl) = self
                    .discover
                    .open_playlist
                    .as_mut()
                    .filter(|p| p.id == playlist_id)
                {
                    pl.tracks = tracks.clone();
                    if pl.track_count < pl.tracks.len() {
                        pl.track_count = pl.tracks.len();
                    }
                    self.discover.open_playlist_busy = false;
                }
                if self.discover.pending_play_playlist == Some(playlist_id) {
                    self.discover.pending_play_playlist = None;
                    if !tracks.is_empty() {
                        self.queue = tracks;
                        self.play_queue_at(0);
                    }
                }
            }
            DiscoverEvent::PlaylistTracksFailed { playlist_id, error } => {
                if self
                    .discover
                    .open_playlist
                    .as_ref()
                    .is_some_and(|p| p.id == playlist_id)
                {
                    self.discover.open_playlist_busy = false;
                }
                if self.discover.pending_play_playlist == Some(playlist_id) {
                    self.discover.pending_play_playlist = None;
                }
                self.show_toast(ctx, ToastKind::Error, error);
            }
            DiscoverEvent::Resolved(resolved) => {
                self.search_busy = false;
                self.discover.import_busy = false;
                // The pasted link has been consumed; clearing it avoids re-resolving it when
                // the search mode changes, and shrinks any stale search buffers.
                self.search_query = String::new();
                self.discover.import_input = String::new();
                self.discover.search_playlists = Vec::new();
                self.discover.search_playlists_has_more = false;
                self.discover.search_playlists_offset = 0;
                match resolved {
                    Resolved::Track(track) => {
                        let msg = playing_from_link_toast(lang, &track.title);
                        let idx = match self.queue_index {
                            Some(i) if i < self.queue.len() => {
                                self.queue.insert(i + 1, *track);
                                i + 1
                            }
                            _ => {
                                self.queue.push(*track);
                                self.queue.len() - 1
                            }
                        };
                        self.play_queue_at(idx);
                        self.show_toast(ctx, ToastKind::Success, msg);
                    }
                    Resolved::Playlist(pl) => {
                        if is_imported_playlist_id(pl.id) {
                            let msg = imported_playlist_ready_toast(lang, &pl.title, pl.tracks.len());
                            if self.discover.imported_playlists.iter().any(|p| p.id == pl.id) {
                                upsert_imported_playlist(
                                    &mut self.discover.imported_playlists,
                                    (*pl).clone(),
                                );
                                save_imported_playlists_background(
                                    &self.discover.imported_path,
                                    &self.discover.imported_playlists,
                                );
                            }
                            self.show_toast(ctx, ToastKind::Success, msg);
                        }
                        self.discover_open_playlist(*pl);
                    }
                    Resolved::User(user_id) => self.open_profile(user_id, false),
                }
            }
            DiscoverEvent::ResolveFailed(err) => {
                self.search_busy = false;
                self.discover.import_busy = false;
                let msg = resolve_failed_toast(lang, &err);
                self.search_error = Some(msg.clone());
                self.show_toast(ctx, ToastKind::Error, msg);
            }
            DiscoverEvent::WaveformLoaded {
                track_id,
                mut bars,
            } => {
                if self.discover.wave_track_id == Some(track_id) {
                    bars.shrink_to_fit();
                    self.discover.wave_bars = bars;
                }
            }
            DiscoverEvent::WaveformUnavailable { track_id } => {
                if self.discover.wave_track_id == Some(track_id) {
                    self.discover.wave_bars = Vec::new();
                }
            }
            // [smart-radio]
            DiscoverEvent::SmartRadioLoaded { seed_id, tracks } => {
                self.discover.radio_busy = false;
                let still_at_end = self.current_track().map(|t| t.id) == Some(seed_id)
                    && self.queue_index.is_some_and(|i| i + 1 >= self.queue.len())
                    && !self.is_buffering
                    && !self.audio.snapshot().is_playing;
                if !still_at_end {
                    return;
                }
                let prev_artist = self.current_track().and_then(effective_artist_key);
                let existing: HashSet<u64> = self.queue.iter().map(|t| t.id).collect();
                let picked = filter_fresh_preserving_spacing(tracks, &existing, prev_artist);
                if picked.is_empty() {
                    self.show_toast(ctx, ToastKind::Info, dtr(lang).toast_radio_none);
                    return;
                }
                let start = self.queue.len();
                crate::api::smart_radio::record_radio_exposures(&picked);
                self.queue.extend(picked);
                self.play_queue_at(start);
                self.show_toast(ctx, ToastKind::Info, dtr(lang).toast_smart_radio_continue);
            }
            DiscoverEvent::SmartMixLoaded { tracks } => {
                self.discover.smart_mix_busy = false;
                if tracks.is_empty() {
                    self.show_toast(ctx, ToastKind::Info, dtr(lang).toast_radio_none);
                    return;
                }
                let count = tracks.len();
                crate::api::smart_radio::record_radio_exposures(&tracks);
                self.queue = tracks;
                self.shuffle = false;
                self.repeat = RepeatMode::Off;
                self.play_queue_at(0);
                self.show_toast(
                    ctx,
                    ToastKind::Success,
                    format_smart_mix_toast(lang, count),
                );
            }
            DiscoverEvent::SmartMixFailed(err) => {
                self.discover.smart_mix_busy = false;
                self.show_toast(ctx, ToastKind::Error, err);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;

    #[test]
    fn autoplay_radio_defaults_on_for_new_and_legacy_configs() {
        assert!(AppConfig::default().autoplay_radio);
        let legacy: AppConfig =
            serde_json::from_str(r#"{"volume":0.5,"prefer_hq":true}"#).expect("legacy config");
        assert!(legacy.autoplay_radio);
        let off: AppConfig =
            serde_json::from_str(r#"{"autoplay_radio":false}"#).expect("config with flag");
        assert!(!off.autoplay_radio);
    }

    #[test]
    fn discover_lists_dedupe_on_append() {
        let mk = |id: u64| -> Track {
            let raw: crate::api::catalog::RawTrackDto =
                serde_json::from_value(serde_json::json!({"id": id, "title": "x"})).expect("raw");
            crate::api::catalog::map_raw_track(raw, false).expect("track")
        };
        let mut list = vec![mk(1), mk(2)];
        extend_unique(&mut list, vec![mk(2), mk(3), mk(3)]);
        assert_eq!(list.iter().map(|t| t.id).collect::<Vec<_>>(), vec![1, 2, 3]);
        set_liked(&mut list, 3, true);
        assert!(list[2].liked && !list[0].liked);
    }
}
