//! Floating rounded Liquid Glass sidebar (`CornerRadius::same(20)`) with animated
//! icon-rail collapse, smooth sliding active-tab glass pill, Lucide icons, and playlists.

use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Id, Margin, Rect, ScrollArea, Sense,
    Stroke, StrokeKind, Ui, Vec2,
};

use crate::artwork::ArtworkCache;
use crate::i18n::{tracks_count, tr, Language};
use crate::models::{NavTab, Playlist};
use crate::ui::icons::{
    paint_brand_mark, paint_heart, paint_lucide, LUCIDE_MENU, LUCIDE_PLAYLISTS, LUCIDE_QUEUE,
    LUCIDE_SEARCH, LUCIDE_SETTINGS,
};
use crate::ui::theme::{
    anim_bool, bold, ease_in_out, ease_out_cubic, glass, lerp_color, regular, semibold, with_alpha,
    TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::ui::widgets::{paint_artwork, paint_liquid_glass_panel, text_elided};

pub const SIDEBAR_FULL_W: f32 = 248.0;
pub const SIDEBAR_RAIL_W: f32 = 82.0;

pub struct SidebarProps<'a> {
    pub active_tab: &'a mut NavTab,
    pub now_playing_open: bool,
    pub collapsed: &'a mut bool,
    pub artwork: &'a mut ArtworkCache,
    pub playlists: &'a [Playlist],
    pub selected_playlist_id: Option<u64>,
    pub likes_count: usize,
    pub queue_count: usize,
    pub accent: Color32,
    pub dominant_tint: Color32,
    pub opacity_mul: f32,
    pub frameless: bool,
    pub lang: Language,
}

#[derive(Default)]
pub struct SidebarAction {
    pub tab_clicked: Option<NavTab>,
    pub open_playlist: Option<u64>,
    pub collapsed_changed: bool,
}

pub fn render_sidebar(ctx: &egui::Context, props: SidebarProps<'_>) -> SidebarAction {
    let mut action = SidebarAction::default();
    let s = tr(props.lang);
    let t = ease_in_out(anim_bool(
        ctx,
        Id::new("motly_sidebar_collapse"),
        *props.collapsed,
        0.24,
    ));
    let width = egui::lerp(SIDEBAR_FULL_W..=SIDEBAR_RAIL_W, t);
    let is_rail = *props.collapsed;
    let panel_alpha = props.opacity_mul.clamp(0.0, 1.0);
    let label_alpha = (((1.0 - t) * 1.6 - 0.6).clamp(0.0, 1.0)) * panel_alpha;

    // Outer transparent margin creates a true floating island over the moving cover backdrop.
    let frame = egui::Frame::NONE
        .fill(Color32::TRANSPARENT)
        .inner_margin(Margin {
            left: 10,
            right: 5,
            top: 10,
            bottom: 6,
        });

    egui::SidePanel::left("motly_sidebar")
        .exact_width(width)
        .resizable(false)
        .frame(frame)
        .show_separator_line(false)
        .show(ctx, |ui| {
            let glass_rect = ui.max_rect();
            let base_a = (124.0 * panel_alpha).round() as u8;
            paint_liquid_glass_panel(
                ui.painter(),
                glass_rect,
                20,
                base_a,
                props.dominant_tint,
                panel_alpha > 0.25,
            );

            let inner = glass_rect.shrink2(vec2(10.0, 12.0));
            let mut body = ui.new_child(egui::UiBuilder::new().max_rect(inner));
            body.set_clip_rect(glass_rect.shrink(1.5));

            // Top drag zone inside sidebar for frameless window dragging
            crate::ui::titlebar::drag_area(
                &body,
                Rect::from_min_size(
                    glass_rect.min,
                    vec2(glass_rect.width(), crate::ui::titlebar::TITLEBAR_HEIGHT),
                ),
                "sidebar",
                props.frameless,
            );

            // ── Header: Collapse Button + MotlySCL Brand ─────────────────────
            let head_h = 34.0;
            let (head_rect, _) =
                body.allocate_exact_size(vec2(body.available_width(), head_h), Sense::hover());
            let menu_center = pos2(head_rect.left() + 24.0, head_rect.center().y);
            let menu_rect = Rect::from_center_size(menu_center, vec2(36.0, 32.0));
            let menu_resp = body
                .interact(menu_rect, body.id().with("menu_toggle"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(if is_rail {
                    s.sidebar_expand
                } else {
                    s.sidebar_collapse
                });
            let mh = ease_out_cubic(anim_bool(ctx, menu_resp.id.with("h"), menu_resp.hovered(), 0.14));
            if mh > 0.01 {
                body.painter()
                    .circle_filled(menu_center, 16.0, glass(0.10 * mh * panel_alpha));
            }
            paint_lucide(
                ctx,
                body.painter(),
                LUCIDE_MENU,
                menu_center,
                18.0,
                with_alpha(lerp_color(TEXT_SECONDARY, TEXT_PRIMARY, mh), panel_alpha),
            );
            if menu_resp.clicked() {
                *props.collapsed = !*props.collapsed;
                action.collapsed_changed = true;
            }

            if label_alpha > 0.02 {
                let logo_c = pos2(head_rect.left() + 58.0, head_rect.center().y);
                paint_brand_mark(
                    body.painter(),
                    logo_c,
                    11.0,
                    with_alpha(props.accent, label_alpha),
                );
                body.painter().text(
                    pos2(logo_c.x + 19.0, head_rect.center().y),
                    Align2::LEFT_CENTER,
                    "MotlySCL",
                    bold(16.5),
                    with_alpha(TEXT_PRIMARY, label_alpha),
                );
            }

            body.add_space(14.0);

            // [discover] Home destination on top (self-drawn pill, so the sliding indicator
            // indices of the rows below stay unchanged).
            let home_selected = !props.now_playing_open && *props.active_tab == NavTab::Home;
            if render_nav_row(
                &mut body,
                NavTab::Home,
                crate::i18n::dtr(props.lang).nav_home,
                None,
                home_selected,
                true,
                is_rail,
                label_alpha,
                panel_alpha,
                props.accent,
            ) {
                *props.active_tab = NavTab::Home;
                action.tab_clicked = Some(NavTab::Home);
            }

            // ── Animated Sliding Active Indicator & Primary Navigation ───────
            let ls = crate::library::strings::lib_tr(props.lang);
            let (signed_in, history_count) =
                crate::library::with_ui_ctx(|c| (c.user_id.is_some(), c.history_count));
            let nav_items = [
                (NavTab::Search, s.nav_search, None),
                (
                    NavTab::Likes,
                    s.nav_likes,
                    (props.likes_count > 0).then_some(props.likes_count),
                ),
                (
                    NavTab::Playlists,
                    s.nav_playlists,
                    (!props.playlists.is_empty()).then_some(props.playlists.len()),
                ),
                (
                    NavTab::Queue,
                    s.nav_queue,
                    (props.queue_count > 0).then_some(props.queue_count),
                ),
                // [library]
                (
                    NavTab::History,
                    ls.nav_history,
                    (history_count > 0).then_some(history_count),
                ),
            ];

            // Pre-paint the sliding active glass pill before text so text stays crisp on top.
            let nav_start_y = body.cursor().top();
            let row_h = 40.0;
            let row_stride = row_h + body.spacing().item_spacing.y;
            let active_top_idx = match *props.active_tab {
                NavTab::Search => Some(0usize),
                NavTab::Likes => Some(1),
                NavTab::Playlists if props.selected_playlist_id.is_none() => Some(2),
                NavTab::Queue => Some(3),
                // [library]
                NavTab::History => Some(4),
                _ => None,
            };
            if !props.now_playing_open {
                if let Some(idx) = active_top_idx {
                    let target_y = nav_start_y + idx as f32 * row_stride;
                    let pill_y = ctx.animate_value_with_time(
                        Id::new("motly_sidebar_nav_slide_y"),
                        target_y,
                        0.22,
                    );
                    let pill_rect = Rect::from_min_size(
                        pos2(body.min_rect().left(), pill_y),
                        vec2(body.available_width(), row_h),
                    );
                    body.painter().rect_filled(
                        pill_rect,
                        CornerRadius::same(12),
                        with_alpha(Color32::WHITE, 0.11 * panel_alpha),
                    );
                    body.painter().rect_stroke(
                        pill_rect,
                        CornerRadius::same(12),
                        Stroke::new(1.0_f32, glass(0.16 * panel_alpha)),
                        StrokeKind::Inside,
                    );
                    let bar = Rect::from_center_size(
                        pos2(pill_rect.left() + 3.0, pill_rect.center().y),
                        vec2(3.0, 18.0),
                    );
                    body.painter().rect_filled(
                        bar,
                        CornerRadius::same(2),
                        with_alpha(props.accent, panel_alpha),
                    );
                }
            }

            for (tab, label, badge) in nav_items {
                let selected = !props.now_playing_open
                    && *props.active_tab == tab
                    && !(tab == NavTab::Playlists && props.selected_playlist_id.is_some());
                if render_nav_row(
                    &mut body,
                    tab,
                    label,
                    badge,
                    selected,
                    false,
                    is_rail,
                    label_alpha,
                    panel_alpha,
                    props.accent,
                ) {
                    *props.active_tab = tab;
                    action.tab_clicked = Some(tab);
                }
            }

            body.add_space(10.0);
            let (div, _) = body.allocate_exact_size(vec2(body.available_width(), 1.0), Sense::hover());
            body.painter()
                .rect_filled(div.shrink2(vec2(6.0, 0.0)), 0.0, glass(0.08 * panel_alpha));
            body.add_space(8.0);

            let bottom_reserve = 56.0;
            let list_h = (body.available_height() - bottom_reserve).max(0.0);

            body.allocate_ui(vec2(body.available_width(), list_h), |ui| {
                if label_alpha > 0.02 && (!props.playlists.is_empty() || signed_in) {
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new(s.sidebar_playlists_header)
                                .font(semibold(10.5))
                                .color(with_alpha(TEXT_MUTED, label_alpha)),
                        );
                        // [library] Quick "+" create playlist button in sidebar header.
                        if signed_in {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let (pr, presp) =
                                        ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
                                    let presp = presp
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(ls.new_playlist);
                                    if presp.hovered() {
                                        ui.painter().circle_filled(
                                            pr.center(),
                                            10.5,
                                            glass(0.11 * panel_alpha),
                                        );
                                    }
                                    paint_lucide(
                                        ctx,
                                        ui.painter(),
                                        crate::ui::icons::LUCIDE_PLUS,
                                        pr.center(),
                                        12.5,
                                        with_alpha(
                                            if presp.hovered() {
                                                TEXT_PRIMARY
                                            } else {
                                                TEXT_MUTED
                                            },
                                            label_alpha,
                                        ),
                                    );
                                    if presp.clicked() {
                                        crate::library::push_ui_action(
                                            crate::library::LibraryUiAction::NewPlaylist,
                                        );
                                    }
                                },
                            );
                        }
                    });
                    ui.add_space(4.0);
                }

                ScrollArea::vertical()
                    .id_salt("motly_sidebar_playlists")
                    .auto_shrink([false, false])
                    .min_scrolled_height(0.0)
                    .scroll_bar_visibility(if is_rail {
                        egui::scroll_area::ScrollBarVisibility::AlwaysHidden
                    } else {
                        egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded
                    })
                    .show(ui, |ui| {
                        for pl in props.playlists {
                            let selected = !props.now_playing_open
                                && *props.active_tab == NavTab::Playlists
                                && props.selected_playlist_id == Some(pl.id);
                            let (rect, mut resp) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 44.0),
                                Sense::click(),
                            );
                            if !ui.is_rect_visible(rect) {
                                continue;
                            }
                            resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                            if is_rail {
                                resp = resp.on_hover_text(&pl.title);
                            }
                            let h = ease_out_cubic(anim_bool(
                                ctx,
                                resp.id.with("h"),
                                resp.hovered(),
                                0.14,
                            ));
                            if selected {
                                ui.painter().rect_filled(
                                    rect,
                                    CornerRadius::same(11),
                                    with_alpha(props.accent, 0.18 * panel_alpha),
                                );
                                ui.painter().rect_stroke(
                                    rect,
                                    CornerRadius::same(11),
                                    Stroke::new(1.0_f32, with_alpha(props.accent, 0.34 * panel_alpha)),
                                    StrokeKind::Inside,
                                );
                            } else if h > 0.01 {
                                ui.painter().rect_filled(
                                    rect,
                                    CornerRadius::same(11),
                                    glass(0.07 * h * panel_alpha),
                                );
                            }

                            let thumb = Rect::from_center_size(
                                pos2(rect.left() + 24.0, rect.center().y),
                                Vec2::splat(32.0),
                            );
                            paint_artwork(ui, props.artwork, pl.artwork_url.as_deref(), thumb, 8.0);

                            if label_alpha > 0.02 {
                                let tx = thumb.right() + 10.0;
                                let tw = (rect.right() - tx - 6.0).max(20.0);
                                text_elided(
                                    ui,
                                    pos2(tx, rect.center().y - 15.0),
                                    &pl.title,
                                    semibold(12.5),
                                    with_alpha(
                                        if selected { props.accent } else { TEXT_PRIMARY },
                                        label_alpha,
                                    ),
                                    tw,
                                );
                                text_elided(
                                    ui,
                                    pos2(tx, rect.center().y + 2.0),
                                    &tracks_count(props.lang, pl.track_count),
                                    regular(11.0),
                                    with_alpha(TEXT_MUTED, label_alpha),
                                    tw,
                                );
                            }

                            // [library]
                            resp.context_menu(|ui| {
                                crate::ui::playlist_picker::playlist_context_menu(
                                    ui, pl, props.lang,
                                );
                            });
                            if resp.clicked() {
                                action.open_playlist = Some(pl.id);
                            }
                        }
                    });
            });

            // ── Bottom Pinned Settings Row ───────────────────────────────────
            body.add_space(4.0);
            let (div2, _) = body.allocate_exact_size(vec2(body.available_width(), 1.0), Sense::hover());
            body.painter()
                .rect_filled(div2.shrink2(vec2(6.0, 0.0)), 0.0, glass(0.08 * panel_alpha));
            body.add_space(6.0);

            let settings_selected = !props.now_playing_open && *props.active_tab == NavTab::Settings;
            if render_nav_row(
                &mut body,
                NavTab::Settings,
                s.nav_settings,
                None,
                settings_selected,
                true,
                is_rail,
                label_alpha,
                panel_alpha,
                props.accent,
            ) {
                *props.active_tab = NavTab::Settings;
                action.tab_clicked = Some(NavTab::Settings);
            }
        });

    action
}

#[allow(clippy::too_many_arguments)]
fn render_nav_row(
    ui: &mut Ui,
    tab: NavTab,
    label: &str,
    badge: Option<usize>,
    selected: bool,
    draw_self_pill: bool,
    is_rail: bool,
    label_alpha: f32,
    panel_alpha: f32,
    accent: Color32,
) -> bool {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    if is_rail {
        resp = resp.on_hover_text(label);
    }

    let h = ease_out_cubic(anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.14));
    let s = ease_out_cubic(anim_bool(ui.ctx(), resp.id.with("s"), selected, 0.18));

    if draw_self_pill && s > 0.01 {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(12),
            glass((0.08 * h + 0.11 * s) * panel_alpha),
        );
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(12),
            Stroke::new(1.0_f32, glass(0.16 * s * panel_alpha)),
            StrokeKind::Inside,
        );
        let bar = Rect::from_center_size(
            pos2(rect.left() + 3.0, rect.center().y),
            vec2(3.0, 18.0 * s),
        );
        ui.painter()
            .rect_filled(bar, CornerRadius::same(2), with_alpha(accent, s * panel_alpha));
    } else if !selected && h > 0.01 {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(12),
            glass(0.065 * h * panel_alpha),
        );
    }

    let icon_center = pos2(rect.left() + 24.0, rect.center().y);
    let icon_col = with_alpha(
        lerp_color(lerp_color(TEXT_SECONDARY, TEXT_PRIMARY, h), accent, s),
        panel_alpha,
    );

    match tab {
        NavTab::Search => {
            paint_lucide(ui.ctx(), ui.painter(), LUCIDE_SEARCH, icon_center, 18.0, icon_col)
        }
        NavTab::Likes => {
            paint_heart(ui.ctx(), ui.painter(), icon_center, 16.5, selected, icon_col)
        }
        NavTab::Playlists => paint_lucide(
            ui.ctx(),
            ui.painter(),
            LUCIDE_PLAYLISTS,
            icon_center,
            18.0,
            icon_col,
        ),
        NavTab::Queue => {
            paint_lucide(ui.ctx(), ui.painter(), LUCIDE_QUEUE, icon_center, 18.0, icon_col)
        }
        NavTab::Settings => paint_lucide(
            ui.ctx(),
            ui.painter(),
            LUCIDE_SETTINGS,
            icon_center,
            18.0,
            icon_col,
        ),
        // [discover]
        NavTab::Home => paint_lucide(
            ui.ctx(),
            ui.painter(),
            crate::ui::home_view::LUCIDE_HOME,
            icon_center,
            18.0,
            icon_col,
        ),
        // [library]
        NavTab::History => paint_lucide(
            ui.ctx(),
            ui.painter(),
            crate::ui::playlist_picker::LUCIDE_HISTORY,
            icon_center,
            18.0,
            icon_col,
        ),
    }

    if label_alpha > 0.02 {
        let fg = lerp_color(TEXT_SECONDARY, TEXT_PRIMARY, (h + s).min(1.0));
        ui.painter().text(
            pos2(rect.left() + 48.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            if selected { semibold(14.0) } else { regular(14.0) },
            with_alpha(fg, label_alpha),
        );

        if let Some(count) = badge {
            ui.painter().text(
                pos2(rect.right() - 10.0, rect.center().y),
                Align2::RIGHT_CENTER,
                count.to_string(),
                regular(11.5),
                with_alpha(TEXT_MUTED, label_alpha),
            );
        }
    }

    resp.clicked()
}
