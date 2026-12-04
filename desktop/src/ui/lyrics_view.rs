//! Interactive synced LRC & plain lyrics pane rendered inside the Now Playing right stage.
//!
//! Features:
//! - Live active-line highlight with subtle Liquid Glass accent glow
//! - Automatic smooth scroll-to-center whenever the active lyric line advances
//! - Click any timestamped lyric line to seek directly to that verse
//! - Graceful plain-lyrics, instrumental, loading, and retry states

use egui::{
    pos2, Color32, CornerRadius, CursorIcon, Id, Margin, Rect, ScrollArea, Sense, Shape, Stroke,
    StrokeKind, Ui, Vec2,
};

use crate::api::lyrics::{active_lyric_index, LyricLine, LyricsPayload};
use crate::i18n::{tr, Language};
use crate::ui::theme::{
    anim_bool, bold, ease_out_cubic, format_duration_secs, glass, lerp_color, regular, semibold,
    with_alpha, ERROR_RED, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::ui::widgets::{paint_spinner, pill_button};

/// UI state for the currently playing track's lyrics.
#[derive(Debug, Clone, Default)]
pub enum LyricsViewState {
    #[default]
    Idle,
    Loading {
        track_id: u64,
    },
    Loaded {
        track_id: u64,
        payload: LyricsPayload,
    },
    Failed {
        track_id: u64,
        error: String,
    },
}

impl LyricsViewState {
    pub fn track_id(&self) -> Option<u64> {
        match self {
            Self::Idle => None,
            Self::Loading { track_id }
            | Self::Loaded { track_id, .. }
            | Self::Failed { track_id, .. } => Some(*track_id),
        }
    }

    pub fn badge_kind(&self, lang: Language) -> Option<&'static str> {
        let s = tr(lang);
        match self {
            Self::Loaded {
                payload: LyricsPayload::Synced(_),
                ..
            } => Some(s.lyrics_synced_badge),
            Self::Loaded {
                payload: LyricsPayload::Plain(_),
                ..
            } => Some(s.lyrics_plain_badge),
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct LyricsViewAction {
    pub seek_secs: Option<f64>,
    pub retry: bool,
}

pub fn render_lyrics_pane(
    ui: &mut Ui,
    track_id: u64,
    state: &LyricsViewState,
    position_secs: f64,
    accent: Color32,
    time: f64,
    lang: Language,
) -> LyricsViewAction {
    let mut action = LyricsViewAction::default();
    let s = tr(lang);

    match state {
        LyricsViewState::Idle | LyricsViewState::Loading { .. } => {
            ui.add_space(72.0);
            ui.vertical_centered(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
                paint_spinner(ui.painter(), r.center(), 12.0, time, accent);
                ui.add_space(12.0);
                ui.label(
                    egui::RichText::new(s.lyrics_loading)
                        .font(regular(13.5))
                        .color(TEXT_SECONDARY),
                );
            });
        }
        LyricsViewState::Failed { error, .. } => {
            ui.add_space(64.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    egui::RichText::new(s.lyrics_empty_title)
                        .font(semibold(16.0))
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(error)
                        .font(regular(12.5))
                        .color(ERROR_RED),
                );
                ui.add_space(14.0);
                if pill_button(ui, s.retry_btn, false, accent).clicked() {
                    action.retry = true;
                }
            });
        }
        LyricsViewState::Loaded { payload, .. } => match payload {
            LyricsPayload::NotFound => {
                ui.add_space(72.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        egui::RichText::new(s.lyrics_empty_title)
                            .font(semibold(16.0))
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(s.lyrics_empty_sub)
                                .font(regular(13.0))
                                .color(TEXT_SECONDARY),
                        )
                        .wrap(),
                    );
                });
            }
            LyricsPayload::Instrumental => {
                ui.add_space(84.0);
                ui.vertical_centered(|ui| {
                    ui.label(egui::RichText::new("♪").font(bold(28.0)).color(accent));
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(s.lyrics_instrumental)
                            .font(semibold(15.5))
                            .color(TEXT_PRIMARY),
                    );
                });
            }
            LyricsPayload::Plain(lines) => {
                ScrollArea::vertical()
                    .id_salt(("motly_lyrics_plain", track_id))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add_space(8.0);
                        for line in lines {
                            if line.is_empty() {
                                ui.add_space(12.0);
                            } else {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(line)
                                            .font(regular(15.0))
                                            .color(TEXT_PRIMARY),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(4.0);
                            }
                        }
                        ui.add_space(24.0);
                    });
            }
            LyricsPayload::Synced(lines) => {
                render_synced_lines(
                    ui,
                    track_id,
                    lines,
                    position_secs,
                    accent,
                    s.lyrics_seek_tip,
                    &mut action,
                );
            }
        },
    }

    action
}

fn render_synced_lines(
    ui: &mut Ui,
    track_id: u64,
    lines: &[LyricLine],
    position_secs: f64,
    accent: Color32,
    seek_tip: &str,
    action: &mut LyricsViewAction,
) {
    let active_idx = active_lyric_index(lines, position_secs);
    let scroll_track_key = Id::new("motly_lyrics_last_active");
    let should_autoscroll = ui.ctx().data_mut(|d| {
        let prev = d.get_temp::<(u64, Option<usize>)>(scroll_track_key);
        let cur = (track_id, active_idx);
        if prev != Some(cur) {
            d.insert_temp(scroll_track_key, cur);
            active_idx.is_some()
        } else {
            false
        }
    });

    ScrollArea::vertical()
        .id_salt(("motly_lyrics_synced", track_id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(12.0);
            let row_w = (ui.available_width() - 6.0).max(140.0);

            for (idx, line) in lines.iter().enumerate() {
                let is_active = active_idx == Some(idx);
                let is_past = active_idx.is_some_and(|a| idx < a);
                let row_id = Id::new(("motly_lyric_line", track_id, idx));

                let font = if is_active {
                    bold(17.5)
                } else {
                    semibold(15.0)
                };
                let base_fg = if is_active {
                    Color32::WHITE
                } else if is_past {
                    TEXT_MUTED
                } else {
                    TEXT_SECONDARY
                };

                let bg_slot = ui.painter().add(Shape::Noop);
                let frame_resp = egui::Frame::NONE
                    .inner_margin(Margin {
                        left: 14,
                        right: 12,
                        top: 8,
                        bottom: 8,
                    })
                    .show(ui, |ui| {
                        ui.set_min_width(row_w - 26.0);
                        ui.set_max_width(row_w - 26.0);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&line.text).font(font).color(base_fg),
                            )
                            .selectable(false)
                            .wrap(),
                        )
                    });

                let rect = frame_resp.response.rect;
                let click_resp = ui
                    .interact(rect, row_id, Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(format!(
                        "{}  ·  {}",
                        format_duration_secs(line.time_secs),
                        seek_tip
                    ));

                let h = ease_out_cubic(anim_bool(
                    ui.ctx(),
                    row_id.with("h"),
                    click_resp.hovered(),
                    0.12,
                ));
                let a = ease_out_cubic(anim_bool(ui.ctx(), row_id.with("a"), is_active, 0.20));

                if a > 0.01 || h > 0.01 {
                    let fill = lerp_color(
                        glass(0.06 * h),
                        with_alpha(accent, 0.16 + 0.05 * h),
                        a,
                    );
                    let border = lerp_color(glass(0.10 * h), with_alpha(accent, 0.42), a);
                    let mut shapes = vec![
                        Shape::rect_filled(rect, CornerRadius::same(11), fill),
                        Shape::rect_stroke(
                            rect,
                            CornerRadius::same(11),
                            Stroke::new(1.0_f32, border),
                            StrokeKind::Inside,
                        ),
                    ];
                    if a > 0.02 {
                        let bar = Rect::from_min_max(
                            pos2(rect.left() + 4.0, rect.top() + 7.0),
                            pos2(rect.left() + 7.0, rect.bottom() - 7.0),
                        );
                        shapes.push(Shape::rect_filled(
                            bar,
                            CornerRadius::same(2),
                            with_alpha(accent, a),
                        ));
                    }
                    ui.painter().set(bg_slot, Shape::Vec(shapes));
                }

                if click_resp.clicked() {
                    action.seek_secs = Some(line.time_secs);
                }
                if is_active && should_autoscroll {
                    click_resp.scroll_to_me(Some(egui::Align::Center));
                }
                ui.add_space(2.0);
            }
            ui.add_space(36.0);
        });
}
