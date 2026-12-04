//! [discover] Home tab (Your Stream + Charts) and the Search page's Playlists & Albums mode /
//! opened-playlist detail. Reuses the shared `track_row`, `playlist_card` and
//! `render_playlist_detail` widgets so rows behave exactly like the rest of the app.

use egui::{
    vec2, Color32, CornerRadius, CursorIcon, Id, Margin, Rect, ScrollArea, Sense, Stroke,
    StrokeKind, Ui, Vec2,
};

use crate::api::discover::{ChartKind, CHART_GENRES};
use crate::api::smart_radio::format_home_hero_subtitle;
use crate::artwork::ArtworkCache;
use crate::i18n::{dtr, tr, Language};
use crate::models::{SearchMode, Track};
use crate::ui::discover::{DiscoverState, HomeSection};
use crate::ui::icons::{paint_lucide, LUCIDE_REFRESH};
use crate::ui::main_view::MainViewAction;
use crate::ui::theme::{
    anim_bool, bold, glass, regular, semibold, with_alpha, ERROR_RED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::ui::widgets::{
    chip_toggle, empty_state, paint_liquid_glass_card, paint_spinner, pill_button, playlist_card,
    render_playlist_detail, track_row, virtual_rows_begin, virtual_rows_end,
};

/// Lucide `house` icon for the sidebar Home destination.
pub const LUCIDE_HOME: &str = "M3 9l9-7 9 7v11a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM9 22V12h6v10";
/// Lucide `radio` icon for the Home Smart Radio hero banner.
pub const LUCIDE_RADIO: &str = "M12 10a2 2 0 1 0 0 4a2 2 0 1 0 0-4zM8.46 8.46a5 5 0 0 0 0 7.07M15.54 8.46a5 5 0 0 1 0 7.07M4.93 4.93a10 10 0 0 0 0 14.14M19.07 4.93a10 10 0 0 1 0 14.14";

pub struct HomeViewProps<'a> {
    pub state: &'a mut DiscoverState,
    pub signed_in: bool,
    pub can_stream: bool,
    pub current_id: Option<u64>,
    pub is_playing: bool,
    pub compact: bool,
    pub artwork: &'a mut ArtworkCache,
    pub accent: Color32,
    pub time: f64,
    pub lang: Language,
}

pub struct SearchDiscoverProps<'a> {
    pub state: &'a DiscoverState,
    pub mode: &'a mut SearchMode,
    pub busy: bool,
    pub error: Option<&'a str>,
    pub current_id: Option<u64>,
    pub is_playing: bool,
    pub compact: bool,
    pub artwork: &'a mut ArtworkCache,
    pub accent: Color32,
    pub time: f64,
    pub lang: Language,
}

/// Shared per-row presentation settings.
struct RowStyle {
    current_id: Option<u64>,
    is_playing: bool,
    compact: bool,
    accent: Color32,
    time: f64,
    lang: Language,
}

fn centered_spinner(ui: &mut Ui, time: f64, accent: Color32) {
    ui.add_space(48.0);
    ui.vertical_centered(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
        paint_spinner(ui.painter(), r.center(), 11.0, time, accent);
    });
}

fn error_label(ui: &mut Ui, err: &str) {
    ui.label(egui::RichText::new(err).font(regular(13.0)).color(ERROR_RED));
    ui.add_space(6.0);
}

/// [smart-radio] Sleek Liquid Glass "Smart Radio For You" hero card on the Home tab.
fn render_smart_radio_hero(
    ui: &mut Ui,
    state: &DiscoverState,
    accent: Color32,
    time: f64,
    lang: Language,
    action: &mut MainViewAction,
) {
    let d = dtr(lang);
    let subtitle = format_home_hero_subtitle(lang, state.taste_summary);
    let busy = state.smart_mix_busy;

    egui::Frame::NONE
        .fill(Color32::TRANSPARENT)
        .inner_margin(Margin::symmetric(16, 12))
        .show(ui, |ui| {
            let card_rect = ui.max_rect().expand2(vec2(16.0, 12.0));
            let hovered = ui.rect_contains_pointer(card_rect);
            let hover_t = anim_bool(ui.ctx(), Id::new("motly_smart_radio_hero"), hovered, 0.18);
            paint_liquid_glass_card(ui.painter(), card_rect, 16, hover_t, Some(accent));
            ui.set_width(ui.available_width());

            ui.horizontal(|ui| {
                let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(38.0), Sense::hover());
                ui.painter().rect_filled(
                    icon_rect,
                    CornerRadius::same(11),
                    with_alpha(accent, 0.18 + 0.06 * hover_t),
                );
                ui.painter().rect_stroke(
                    icon_rect,
                    CornerRadius::same(11),
                    Stroke::new(1.0_f32, with_alpha(accent, 0.36)),
                    StrokeKind::Inside,
                );
                paint_lucide(
                    ui.ctx(),
                    ui.painter(),
                    LUCIDE_RADIO,
                    icon_rect.center(),
                    19.0,
                    accent,
                );

                ui.add_space(4.0);
                let text_max_w = (ui.available_width() - 186.0).max(150.0);
                ui.vertical(|ui| {
                    ui.set_max_width(text_max_w);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.label(
                            egui::RichText::new(d.smart_hero_title)
                                .font(bold(15.0))
                                .color(TEXT_PRIMARY),
                        );
                        egui::Frame::NONE
                            .fill(with_alpha(accent, 0.16))
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(6, 2))
                            .show(ui, |ui| {
                                ui.label(
                                    egui::RichText::new(d.smart_hero_badge)
                                        .font(semibold(10.0))
                                        .color(accent),
                                );
                            });
                    });
                    ui.add_space(2.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(subtitle)
                                .font(regular(12.0))
                                .color(TEXT_SECONDARY),
                        )
                        .wrap(),
                    );
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let btn_label = if busy {
                        d.building_smart_mix_btn
                    } else {
                        d.start_smart_mix_btn
                    };
                    if pill_button(ui, btn_label, !busy, accent).clicked() && !busy {
                        action.discover.start_smart_mix = true;
                    }
                    if busy {
                        let (sr, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                        paint_spinner(ui.painter(), sr.center(), 7.0, time, accent);
                    }
                });
            });
        });
}

/// Virtualized playable track list with an optional "Load More" footer.
/// Returns `true` when "Load More" was clicked.
#[allow(clippy::too_many_arguments)]
fn track_list(
    ui: &mut Ui,
    salt: &'static str,
    tracks: &[Track],
    has_more: bool,
    busy: bool,
    empty: (&str, &str),
    style: &RowStyle,
    artwork: &mut ArtworkCache,
    action: &mut MainViewAction,
) -> bool {
    if tracks.is_empty() {
        if busy {
            centered_spinner(ui, style.time, style.accent);
        } else {
            empty_state(ui, empty.0, empty.1);
        }
        return false;
    }
    let s = tr(style.lang);
    let mut load_more = false;
    ScrollArea::vertical()
        .id_salt(("motly_home_list", salt))
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            let rows = virtual_rows_begin(ui, viewport, tracks.len(), style.compact);
            for (i, t) in tracks.iter().enumerate().skip(rows.start).take(rows.len()) {
                let r = track_row(
                    ui,
                    (salt, i, t.id),
                    i,
                    t,
                    style.current_id == Some(t.id),
                    style.is_playing,
                    false,
                    style.compact,
                    artwork,
                    style.accent,
                    style.time,
                    style.lang,
                );
                if r.play {
                    action.play_track_in_list = Some((i, tracks.to_vec()));
                }
                if r.toggle_like {
                    action.toggle_like = Some((t.id, !t.liked));
                }
                if r.enqueue {
                    action.enqueue_track = Some(t.clone());
                }
                if let Some(aid) = r.open_artist {
                    action.open_artist = Some(aid);
                }
            }
            virtual_rows_end(ui, tracks.len(), &rows, style.compact);
            if has_more {
                ui.add_space(12.0);
                ui.vertical_centered(|ui| {
                    if pill_button(ui, if busy { s.loading } else { s.load_more }, false, style.accent)
                        .clicked()
                        && !busy
                    {
                        load_more = true;
                    }
                });
            }
            ui.add_space(20.0);
        });
    load_more
}

/// Home tab: header + section chips, then the Stream feed or genre Charts.
pub fn render_home_tab(ui: &mut Ui, props: HomeViewProps<'_>, action: &mut MainViewAction) {
    let HomeViewProps {
        state,
        signed_in,
        can_stream,
        current_id,
        is_playing,
        compact,
        artwork,
        accent,
        time,
        lang,
    } = props;
    let s = tr(lang);
    let d = dtr(lang);
    let chart_key = (state.chart_kind, state.chart_genre);
    let charts_ready = state.charts_key == Some(chart_key);

    // ── Header: title, refresh, play / shuffle the visible list ─────────────
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(d.home_title)
                .font(bold(22.0))
                .color(TEXT_PRIMARY),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (rr, rresp) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
            let rresp = rresp
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(d.home_refresh_tip);
            ui.painter().circle_filled(
                rr.center(),
                15.0,
                glass(if rresp.hovered() { 0.14 } else { 0.06 }),
            );
            paint_lucide(ui.ctx(), ui.painter(), LUCIDE_REFRESH, rr.center(), 15.0, TEXT_PRIMARY);
            if rresp.clicked() {
                match state.home_section {
                    HomeSection::Stream => action.discover.refresh_stream = true,
                    HomeSection::Charts => action.discover.reload_charts = true,
                }
            }

            let visible: &[Track] = match state.home_section {
                HomeSection::Stream if can_stream => &state.stream,
                HomeSection::Charts if charts_ready => &state.charts,
                _ => &[],
            };
            if !visible.is_empty() {
                if pill_button(ui, s.shuffle_btn, false, accent).clicked() {
                    action.play_shuffled_list = Some(visible.to_vec());
                }
                if pill_button(ui, s.play_btn, true, accent).clicked() {
                    action.play_track_in_list = Some((0, visible.to_vec()));
                }
            }
        });
    });

    ui.add_space(10.0);
    render_smart_radio_hero(ui, state, accent, time, lang, action);
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        for (section, label) in [
            (HomeSection::Stream, d.home_stream_tab),
            (HomeSection::Charts, d.home_charts_tab),
        ] {
            if chip_toggle(ui, label, state.home_section == section, accent).clicked() {
                state.home_section = section;
            }
        }
    });

    if state.home_section == HomeSection::Charts {
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for (kind, label) in [
                (ChartKind::Trending, d.chart_kind_trending),
                (ChartKind::Newest, d.chart_kind_newest),
            ] {
                if chip_toggle(ui, label, state.chart_kind == kind, accent).clicked() {
                    state.chart_kind = kind;
                }
            }
            ui.add_space(12.0);
            for (idx, &(label, _)) in CHART_GENRES.iter().enumerate() {
                let text = if idx == 0 { d.genre_all } else { label };
                if chip_toggle(ui, text, state.chart_genre == idx, accent).clicked() {
                    state.chart_genre = idx;
                }
            }
        });
    }
    ui.add_space(12.0);

    let style = RowStyle {
        current_id,
        is_playing,
        compact,
        accent,
        time,
        lang,
    };

    match state.home_section {
        HomeSection::Stream => {
            // `can_stream` implies signed in with a direct token.
            if !can_stream {
                let (title, sub) = if signed_in {
                    (d.stream_token_title, d.stream_token_sub)
                } else {
                    (d.stream_signin_title, d.stream_signin_sub)
                };
                empty_state(ui, title, sub);
                ui.add_space(14.0);
                ui.vertical_centered(|ui| {
                    ui.horizontal(|ui| {
                        if signed_in {
                            if pill_button(ui, s.account_settings_btn, true, accent).clicked() {
                                action.open_account_settings = true;
                            }
                        } else if pill_button(ui, s.signin_with_soundcloud, true, accent).clicked() {
                            action.start_browser_oauth = true;
                        }
                        if pill_button(ui, d.browse_trending_btn, false, accent).clicked() {
                            state.home_section = HomeSection::Charts;
                        }
                    });
                });
                return;
            }
            if let Some(err) = state.stream_error.as_deref() {
                error_label(ui, err);
            }
            if track_list(
                ui,
                "home_stream",
                &state.stream,
                state.stream_next.is_some(),
                state.stream_busy,
                (d.stream_empty_title, d.stream_empty_sub),
                &style,
                artwork,
                action,
            ) {
                action.discover.load_more_stream = true;
            }
        }
        HomeSection::Charts => {
            if charts_ready {
                if let Some(err) = state.charts_error.as_deref() {
                    error_label(ui, err);
                }
            }
            let tracks: &[Track] = if charts_ready { &state.charts } else { &[] };
            if track_list(
                ui,
                "home_charts",
                tracks,
                charts_ready && state.charts_next.is_some(),
                state.charts_busy || !charts_ready,
                (d.charts_empty_title, d.charts_empty_sub),
                &style,
                artwork,
                action,
            ) {
                action.discover.load_more_charts = true;
            }
        }
    }
}

/// Whether the Search page should render the discover view (Playlists & Albums mode, or an
/// opened / resolved playlist detail) instead of the stock Tracks / Users results.
pub fn search_override_active(state: &DiscoverState, mode: SearchMode) -> bool {
    mode == SearchMode::Playlists || state.open_playlist.is_some()
}

/// Search page discover view: playlist/album detail, or the Playlists & Albums result grid.
pub fn render_search_discover(ui: &mut Ui, props: SearchDiscoverProps<'_>, action: &mut MainViewAction) {
    let SearchDiscoverProps {
        state,
        mode,
        busy,
        error,
        current_id,
        is_playing,
        compact,
        artwork,
        accent,
        time,
        lang,
    } = props;
    let s = tr(lang);
    let d = dtr(lang);

    if let Some(pl) = state.open_playlist.as_ref() {
        let det = render_playlist_detail(
            ui,
            s.nav_search,
            pl,
            state.open_playlist_busy,
            current_id,
            is_playing,
            compact,
            artwork,
            accent,
            time,
            lang,
        );
        if det.back {
            action.discover.close_playlist = true;
        }
        if let Some(cid) = det.open_creator {
            action.open_artist = Some(cid);
        }
        if let Some(list) = det.play_all {
            action.play_track_in_list = Some((0, list));
        }
        if let Some(list) = det.play_shuffled {
            action.play_shuffled_list = Some(list);
        }
        if let Some(pair) = det.play_track_at {
            action.play_track_in_list = Some(pair);
        }
        if det.toggle_like.is_some() {
            action.toggle_like = det.toggle_like;
        }
        if det.enqueue_track.is_some() {
            action.enqueue_track = det.enqueue_track;
        }
        if let Some(aid) = det.open_artist {
            action.open_artist = Some(aid);
        }
        return;
    }

    ui.horizontal(|ui| {
        for (m, label) in [
            (SearchMode::Tracks, s.search_tab_tracks),
            (SearchMode::Users, s.search_tab_users),
            (SearchMode::Playlists, d.search_tab_playlists),
        ] {
            if chip_toggle(ui, label, *mode == m, accent).clicked() && *mode != m {
                *mode = m;
                action.search_mode_changed = true;
            }
        }
    });
    ui.add_space(10.0);

    if let Some(err) = error {
        error_label(ui, err);
    }

    let playlists = &state.search_playlists;
    if playlists.is_empty() {
        if busy {
            centered_spinner(ui, time, accent);
        } else {
            empty_state(ui, d.search_playlists_empty_title, d.search_playlists_empty_sub);
        }
        return;
    }

    ui.label(
        egui::RichText::new(format!("{}  ·  {}", d.search_playlists_label, playlists.len()))
            .font(bold(20.0))
            .color(TEXT_PRIMARY),
    );
    ui.add_space(10.0);

    ScrollArea::vertical()
        .id_salt("motly_search_playlists_grid")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let gap = 14.0;
            let avail = ui.available_width().max(220.0);
            let cols = ((avail + gap) / 186.0).floor().max(1.0) as usize;
            let card_w = ((avail - gap * (cols.saturating_sub(1)) as f32) / cols as f32).max(150.0);
            let card_h = card_w + 58.0;
            for chunk in playlists.chunks(cols) {
                let row_rect = Rect::from_min_size(ui.cursor().min, vec2(avail, card_h));
                if !ui.is_rect_visible(row_rect) {
                    let _ = ui.allocate_space(vec2(avail, card_h));
                    ui.add_space(10.0);
                    continue;
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for pl in chunk {
                        let c = playlist_card(ui, pl, card_w, artwork, accent, lang);
                        if c.open {
                            action.discover.open_playlist = Some(pl.clone());
                        }
                        if c.play {
                            action.discover.play_playlist = Some(pl.clone());
                        }
                    }
                });
                ui.add_space(10.0);
            }
            if state.search_playlists_has_more {
                ui.add_space(12.0);
                ui.vertical_centered(|ui| {
                    if pill_button(ui, if busy { s.loading } else { s.load_more }, false, accent)
                        .clicked()
                        && !busy
                    {
                        action.load_more_search = true;
                    }
                });
            }
            ui.add_space(20.0);
        });
}
