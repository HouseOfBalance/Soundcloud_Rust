//! Immersive `ytm-rs`-style full-stage Now Playing overlay:
//! hides the search bar, sits directly over the full-strength Kawarp blurred cover
//! backdrop with large shadowed album art + metadata on the left and a sleek
//! scrollable Up Next queue panel on the right.

use egui::{pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Id, Rect, Sense, Ui, Vec2};

use crate::artwork::ArtworkCache;
use crate::audio::{SleepMode, SleepStatus, SLEEP_PRESETS_MIN};
use crate::i18n::{
    sleep_countdown_short, sleep_preset_min_label, sleep_status_banner, tr,
    view_artist_profile_tip, Language,
};
use crate::models::{NowPlayingPane, StreamQuality, Track};
use crate::ui::icons::{
    paint_heart, paint_lucide, LUCIDE_CHEVRON_DOWN, LUCIDE_COPY, LUCIDE_SHUFFLE, LUCIDE_TIMER,
    LUCIDE_TRASH,
};
use crate::ui::lyrics_view::{render_lyrics_pane, LyricsViewState};
use crate::ui::theme::{
    anim_bool, bold, ease_out_cubic, glass, lerp_color, regular, semibold, with_alpha,
    AMBER_PREVIEW, GREEN_GO, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::ui::titlebar::{drag_area, right_controls_width, TITLEBAR_HEIGHT};
use crate::ui::widgets::{
    chip_toggle, paint_artwork_hero, paint_liquid_glass_card, quality_pill, soft_shadow,
};

pub struct NowPlayingProps<'a> {
    pub artwork: &'a mut ArtworkCache,
    pub current_track: Option<&'a Track>,
    pub current_quality: Option<StreamQuality>,
    pub is_playing: bool,
    pub queue: &'a [Track],
    pub queue_index: Option<usize>,
    pub compact_rows: bool,
    pub accent: Color32,
    pub time: f64,
    pub slide_t: f32,
    pub frameless: bool,
    pub lang: Language,
    /// [discover] Waveform seek bar state for the current track.
    pub discover: &'a mut crate::ui::discover::DiscoverState,
    // [audio]
    pub pane: &'a mut NowPlayingPane,
    pub lyrics: &'a LyricsViewState,
    pub position_secs: f64,
    pub sleep_status: Option<SleepStatus>,
}

#[derive(Default)]
pub struct NowPlayingAction {
    pub close: bool,
    pub toggle_like: Option<(u64, bool)>,
    pub copy_link: Option<String>,
    pub play_queue_index: Option<usize>,
    pub remove_queue_index: Option<usize>,
    pub shuffle_queue: bool,
    pub clear_queue: bool,
    pub open_artist: Option<u64>,
    // [audio]
    pub seek_secs: Option<f64>,
    pub retry_lyrics: bool,
    pub set_sleep_timer: Option<Option<SleepMode>>,
}

/// Shared Sleep Timer popover menu (`15m`, `30m`, `45m`, `60m`, `End of track`, `Cancel`).
pub fn render_sleep_popup(
    toggle_resp: &egui::Response,
    sleep_status: Option<SleepStatus>,
    lang: Language,
) -> Option<Option<SleepMode>> {
    let mut chosen = None;
    let s = tr(lang);
    egui::Popup::from_toggle_button_response(toggle_resp)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
        .show(|ui| {
            ui.set_min_width(172.0);
            ui.label(
                egui::RichText::new(s.sleep_timer_title)
                    .font(semibold(12.5))
                    .color(TEXT_PRIMARY),
            );
            if let Some(st) = sleep_status {
                let banner = sleep_status_banner(
                    lang,
                    st.remaining_secs,
                    st.mode == SleepMode::EndOfTrack,
                );
                ui.label(
                    egui::RichText::new(banner)
                        .font(regular(11.0))
                        .color(GREEN_GO),
                );
            }
            ui.add_space(4.0);
            for mins in SLEEP_PRESETS_MIN {
                let active = sleep_status.is_some_and(|st| st.mode == SleepMode::Minutes(mins));
                let lbl = sleep_preset_min_label(lang, mins);
                if ui.selectable_label(active, lbl).clicked() {
                    chosen = Some(Some(SleepMode::Minutes(mins)));
                }
            }
            let eot_active = sleep_status.is_some_and(|st| st.mode == SleepMode::EndOfTrack);
            if ui
                .selectable_label(eot_active, s.sleep_end_of_track)
                .clicked()
            {
                chosen = Some(Some(SleepMode::EndOfTrack));
            }
            if sleep_status.is_some() {
                ui.separator();
                if ui.selectable_label(false, s.sleep_cancel).clicked() {
                    chosen = Some(None);
                }
            }
        });
    chosen
}

pub fn render_now_playing(ui: &mut Ui, props: NowPlayingProps<'_>) -> NowPlayingAction {
    let mut action = NowPlayingAction::default();
    let s = tr(props.lang);
    let slide_offset = (1.0 - props.slide_t.clamp(0.0, 1.0)) * 30.0;
    let area = ui.max_rect().translate(vec2(0.0, slide_offset));

    // Top drag strip for frameless window
    drag_area(
        ui,
        Rect::from_min_size(ui.max_rect().min, vec2(area.width(), TITLEBAR_HEIGHT)),
        "now_playing",
        props.frameless,
    );

    // ── Header Bar (Close Chevron + Track Context) ───────────────────────────
    let top_pad = 12.0;
    let right_reserve = right_controls_width(props.frameless) + 12.0;
    let header_rect = Rect::from_min_size(
        pos2(area.left() + 20.0, area.top() + top_pad),
        vec2((area.width() - 20.0 - right_reserve).max(160.0), 36.0),
    );
    let close_rect = Rect::from_min_size(header_rect.min, Vec2::splat(34.0));
    let close_resp = ui
        .interact(close_rect, Id::new("motly_np_close"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(s.close_now_playing_esc_tip);
    let ch = anim_bool(ui.ctx(), close_resp.id.with("h"), close_resp.hovered(), 0.14);
    ui.painter()
        .circle_filled(close_rect.center(), 17.0, glass(0.08 + 0.08 * ch));
    paint_lucide(
        ui.ctx(),
        ui.painter(),
        LUCIDE_CHEVRON_DOWN,
        close_rect.center(),
        18.0,
        lerp_color(TEXT_SECONDARY, Color32::WHITE, ch),
    );
    if close_resp.clicked() {
        action.close = true;
    }
    ui.painter().text(
        pos2(close_rect.right() + 12.0, close_rect.center().y),
        Align2::LEFT_CENTER,
        s.now_playing_upper,
        semibold(11.5),
        TEXT_MUTED,
    );

    let Some(track) = props.current_track else {
        ui.add_space(120.0);
        ui.vertical_centered(|ui| {
            ui.label(
                egui::RichText::new(s.nothing_playing)
                    .font(semibold(18.0))
                    .color(TEXT_PRIMARY),
            );
        });
        return action;
    };

    // ── Two-Column Immersive Stage ───────────────────────────────────────────
    let content = Rect::from_min_max(
        pos2(area.left() + 36.0, header_rect.bottom() + 20.0),
        pos2(area.right() - 36.0, area.bottom() - 20.0),
    );
    // [discover] Reserve a full-width SoundCloud-style waveform seek band under both columns.
    let (content, wave_rect) = crate::ui::waveform::split_now_playing_stage(content);
    let wide = content.width() >= 760.0;
    let left_w = if wide {
        (content.width() * 0.48).clamp(300.0, 460.0)
    } else {
        content.width()
    };

    let left_rect = Rect::from_min_size(content.min, vec2(left_w, content.height()));
    let mut left_ui = ui.new_child(egui::UiBuilder::new().max_rect(left_rect));
    left_ui.vertical_centered(|ui| {
        let base_art = (left_rect.width() - 40.0)
            .min(left_rect.height() - 165.0)
            .clamp(190.0, 356.0);
        // Subtle pause/play artwork scale breathing (soundcloud_mod .np-cover.is-paused)
        let play_scale_t = ease_out_cubic(anim_bool(
            ui.ctx(),
            Id::new("motly_np_art_breathe"),
            props.is_playing,
            0.30,
        ));
        let art_side = base_art * (0.95 + 0.05 * play_scale_t);
        let top_gap = ((left_rect.height() - art_side - 140.0) * 0.35).max(8.0);
        ui.add_space(top_gap);

        let (art_rect, _) = ui.allocate_exact_size(Vec2::splat(art_side), Sense::hover());
        soft_shadow(ui.painter(), art_rect, 20.0, 34.0, 0.56);
        paint_artwork_hero(ui, props.artwork, track.artwork_url.as_deref(), art_rect, 20.0);

        ui.add_space(22.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(&track.title)
                    .font(bold(21.0))
                    .color(TEXT_PRIMARY),
            )
            .wrap(),
        );
        ui.add_space(4.0);
        if let Some(aid) = track.artist_id.filter(|&id| id > 0) {
            let resp = ui
                .add(
                    egui::Label::new(
                        egui::RichText::new(&track.artist)
                            .font(regular(14.5))
                            .color(TEXT_SECONDARY),
                    )
                    .sense(Sense::click()),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(view_artist_profile_tip(props.lang, &track.artist));
            if resp.hovered() {
                ui.painter().line_segment(
                    [
                        pos2(resp.rect.left(), resp.rect.bottom() - 1.0),
                        pos2(resp.rect.right(), resp.rect.bottom() - 1.0),
                    ],
                    egui::Stroke::new(1.0_f32, with_alpha(props.accent, 0.8)),
                );
            }
            if resp.clicked() {
                action.open_artist = Some(aid);
            }
        } else {
            ui.label(
                egui::RichText::new(&track.artist)
                    .font(regular(14.5))
                    .color(TEXT_SECONDARY),
            );
        }

        ui.add_space(14.0);
        ui.horizontal(|ui| {
            let group_w = 180.0;
            let pad = ((ui.available_width() - group_w) * 0.5).max(0.0);
            ui.add_space(pad);

            // Quality / Preview / Go+ pill
            if let Some(q) = props.current_quality {
                let pill_w = if q.is_preview() { 92.0 } else { 66.0 };
                let (qr, qresp) = ui.allocate_exact_size(vec2(pill_w, 26.0), Sense::hover());
                quality_pill(ui.painter(), pos2(qr.left(), qr.center().y), q, props.accent);
                if q.is_preview() {
                    qresp.on_hover_text(s.preview_badge_tip);
                }
            } else if track.is_go_plus {
                let (qr, _) = ui.allocate_exact_size(vec2(48.0, 26.0), Sense::hover());
                ui.painter()
                    .rect_filled(qr, CornerRadius::same(6), with_alpha(GREEN_GO, 0.16));
                ui.painter().text(
                    qr.center(),
                    Align2::CENTER_CENTER,
                    "GO+",
                    bold(10.0),
                    GREEN_GO,
                );
            }

            // Like action button
            let (lr, lresp) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
            let lresp = lresp
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(if track.liked {
                    s.unlike_track_tip
                } else {
                    s.like_track_tip
                });
            let lh = anim_bool(ui.ctx(), lresp.id.with("h"), lresp.hovered(), 0.14);
            ui.painter()
                .circle_filled(lr.center(), 17.0, glass(0.08 + 0.08 * lh));
            paint_heart(
                ui.ctx(),
                ui.painter(),
                lr.center(),
                16.0,
                track.liked,
                if track.liked {
                    props.accent
                } else {
                    lerp_color(TEXT_SECONDARY, Color32::WHITE, lh)
                },
            );
            if lresp.clicked() {
                action.toggle_like = Some((track.id, !track.liked));
            }

            // Copy link button
            if let Some(ref url) = track.permalink_url {
                let (cr, cresp) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
                let cresp = cresp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(s.copy_sc_link_tip);
                let ch = anim_bool(ui.ctx(), cresp.id.with("h"), cresp.hovered(), 0.14);
                ui.painter()
                    .circle_filled(cr.center(), 17.0, glass(0.08 + 0.08 * ch));
                paint_lucide(
                    ui.ctx(),
                    ui.painter(),
                    LUCIDE_COPY,
                    cr.center(),
                    15.5,
                    lerp_color(TEXT_SECONDARY, Color32::WHITE, ch),
                );
                if cresp.clicked() {
                    action.copy_link = Some(url.clone());
                }
            }

            // [audio] Sleep Timer button / live countdown pill
            let sleep_w = if props.sleep_status.is_some() {
                72.0
            } else {
                34.0
            };
            let (slr, slresp) = ui.allocate_exact_size(vec2(sleep_w, 34.0), Sense::click());
            let sl_tip = if let Some(st) = props.sleep_status {
                sleep_status_banner(
                    props.lang,
                    st.remaining_secs,
                    st.mode == SleepMode::EndOfTrack,
                )
            } else {
                s.sleep_timer_title.to_string()
            };
            let slresp = slresp
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(sl_tip);
            let slh = anim_bool(ui.ctx(), slresp.id.with("h"), slresp.hovered(), 0.14);
            if let Some(st) = props.sleep_status {
                ui.painter().rect_filled(
                    slr,
                    CornerRadius::same(17),
                    with_alpha(props.accent, 0.22 + 0.08 * slh),
                );
                paint_lucide(
                    ui.ctx(),
                    ui.painter(),
                    LUCIDE_TIMER,
                    pos2(slr.left() + 14.0, slr.center().y),
                    13.5,
                    props.accent,
                );
                let cd = sleep_countdown_short(
                    props.lang,
                    st.remaining_secs,
                    st.mode == SleepMode::EndOfTrack,
                );
                ui.painter().text(
                    pos2(slr.left() + 26.0, slr.center().y),
                    Align2::LEFT_CENTER,
                    cd,
                    semibold(11.5),
                    TEXT_PRIMARY,
                );
            } else {
                ui.painter()
                    .circle_filled(slr.center(), 17.0, glass(0.08 + 0.08 * slh));
                paint_lucide(
                    ui.ctx(),
                    ui.painter(),
                    LUCIDE_TIMER,
                    slr.center(),
                    15.5,
                    lerp_color(TEXT_SECONDARY, Color32::WHITE, slh),
                );
            }
            if let Some(choice) = render_sleep_popup(&slresp, props.sleep_status, props.lang) {
                action.set_sleep_timer = Some(choice);
            }
        });

        if props.current_quality.is_some_and(StreamQuality::is_preview) {
            ui.add_space(10.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(s.preview_now_playing_note)
                        .font(semibold(11.5))
                        .color(AMBER_PREVIEW),
                )
                .wrap(),
            );
        }
    });

    // ── Right Column: Up Next Liquid Glass Panel ─────────────────────────────
    if wide {
        let right_rect = Rect::from_min_max(
            pos2(left_rect.right() + 28.0, content.top()),
            content.max,
        );
        paint_liquid_glass_card(ui.painter(), right_rect, 18, 0.25, None);

        let inner = right_rect.shrink2(vec2(16.0, 14.0));
        let mut rui = ui.new_child(egui::UiBuilder::new().max_rect(inner));
        rui.horizontal(|ui| {
            // [audio] `Up Next | Lyrics` right-column switcher
            let up_next_lbl = format!("{}  ·  {}", s.up_next, props.queue.len());
            if chip_toggle(
                ui,
                &up_next_lbl,
                *props.pane == NowPlayingPane::UpNext,
                props.accent,
            )
            .clicked()
            {
                *props.pane = NowPlayingPane::UpNext;
            }
            if chip_toggle(
                ui,
                s.lyrics_tab,
                *props.pane == NowPlayingPane::Lyrics,
                props.accent,
            )
            .clicked()
            {
                *props.pane = NowPlayingPane::Lyrics;
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if *props.pane == NowPlayingPane::Lyrics {
                    if let Some(badge) = props.lyrics.badge_kind(props.lang) {
                        ui.label(
                            egui::RichText::new(badge)
                                .font(bold(10.0))
                                .color(props.accent),
                        );
                    }
                    return;
                }
                let (tr_r, tresp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                let tresp = tresp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(s.clear_queue_tip);
                let th = anim_bool(ui.ctx(), tresp.id.with("h"), tresp.hovered(), 0.12);
                if th > 0.01 {
                    ui.painter().circle_filled(tr_r.center(), 14.0, glass(0.10 * th));
                }
                paint_lucide(
                    ui.ctx(),
                    ui.painter(),
                    LUCIDE_TRASH,
                    tr_r.center(),
                    14.5,
                    lerp_color(TEXT_SECONDARY, Color32::WHITE, th),
                );
                if tresp.clicked() {
                    action.clear_queue = true;
                }

                ui.add_space(4.0);
                let (sr, sresp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                let sresp = sresp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(s.shuffle_upcoming_tip);
                let sh = anim_bool(ui.ctx(), sresp.id.with("h"), sresp.hovered(), 0.12);
                if sh > 0.01 {
                    ui.painter().circle_filled(sr.center(), 14.0, glass(0.10 * sh));
                }
                paint_lucide(
                    ui.ctx(),
                    ui.painter(),
                    LUCIDE_SHUFFLE,
                    sr.center(),
                    14.5,
                    lerp_color(TEXT_SECONDARY, Color32::WHITE, sh),
                );
                if sresp.clicked() {
                    action.shuffle_queue = true;
                }
                // [library] Add current track to playlist / download for offline.
                crate::ui::playlist_picker::now_playing_header_buttons(
                    ui,
                    Some(track),
                    props.accent,
                    props.lang,
                );
            });
        });

        if *props.pane == NowPlayingPane::Lyrics {
            rui.add_space(8.0);
            let l_act = render_lyrics_pane(
                &mut rui,
                track.id,
                props.lyrics,
                props.position_secs,
                props.accent,
                props.time,
                props.lang,
            );
            if let Some(secs) = l_act.seek_secs {
                action.seek_secs = Some(secs);
            }
            if l_act.retry {
                action.retry_lyrics = true;
            }
        } else {
            // [library] Drag-and-drop reorderable Up Next list.
            if props.queue.len() > 1 {
                rui.add_space(2.0);
                rui.label(
                    egui::RichText::new(crate::library::strings::lib_tr(props.lang).queue_drag_hint)
                        .font(regular(11.0))
                        .color(TEXT_MUTED),
                );
            }
            rui.add_space(6.0);
            let q_act = crate::ui::playlist_picker::render_reorderable_queue_list(
                &mut rui,
                "motly_np_queue",
                props.queue,
                props.queue_index,
                props.is_playing,
                props.compact_rows,
                props.artwork,
                props.accent,
                props.time,
                props.lang,
            );
            action.play_queue_index = q_act.play_index;
            action.toggle_like = q_act.toggle_like;
            action.remove_queue_index = q_act.remove_index;
            if let Some(aid) = q_act.open_artist {
                action.open_artist = Some(aid);
            }
        }
    }

    // [discover] Waveform seek bar (click / drag to seek; flat fallback without waveform).
    crate::ui::waveform::render_waveform_seek(ui, wave_rect, props.discover, props.accent);

    action
}
