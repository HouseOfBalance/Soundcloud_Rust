use std::sync::{Arc, OnceLock};

use egui::{
    Color32, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily, FontId, Stroke,
    Visuals,
};

use crate::config::AccentMode;

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(
        ((r as u16 * a as u16 + 127) / 255) as u8,
        ((g as u16 * a as u16 + 127) / 255) as u8,
        ((b as u16 * a as u16 + 127) / 255) as u8,
        a,
    )
}

// ── Liquid Glass Smoked Translucent Palette (soundcloud_mod inspired) ─────────
pub const BG_BASE: Color32 = Color32::from_rgb(8, 9, 13);
pub const GLASS_MODAL: Color32 = rgba(18, 19, 26, 238);
pub const GLASS_INPUT: Color32 = rgba(255, 255, 255, 16);

pub const ACCENT: Color32 = Color32::from_rgb(255, 85, 0);
pub const TEXT_PRIMARY: Color32 = rgba(247, 248, 252, 248);
pub const TEXT_SECONDARY: Color32 = rgba(210, 214, 226, 186);
pub const TEXT_MUTED: Color32 = rgba(184, 190, 208, 128);

pub const GREEN_GO: Color32 = Color32::from_rgb(52, 211, 153);
pub const AMBER_PREVIEW: Color32 = Color32::from_rgb(251, 191, 36);
pub const ERROR_RED: Color32 = Color32::from_rgb(248, 113, 113);

pub const RADIUS_PANEL: CornerRadius = CornerRadius::same(20);
pub const RADIUS_CARD: CornerRadius = CornerRadius::same(14);
pub const RADIUS_ROW: CornerRadius = CornerRadius::same(11);

pub fn glass(alpha: f32) -> Color32 {
    Color32::from_white_alpha((alpha.clamp(0.0, 1.0) * 255.0).round() as u8)
}

pub fn shade(alpha: f32) -> Color32 {
    Color32::from_black_alpha((alpha.clamp(0.0, 1.0) * 255.0).round() as u8)
}

pub fn with_alpha(c: Color32, alpha: f32) -> Color32 {
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

pub fn resolve_accent(mode: AccentMode, extracted: Option<Color32>) -> Color32 {
    match mode.fixed_rgb() {
        Some([r, g, b]) => Color32::from_rgb(r, g, b),
        None => extracted.unwrap_or(ACCENT),
    }
}

/// Smoothly interpolates colors and guarantees exact convergence (prevents u8 fixed-point stalls).
pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let step = |x: u8, y: u8| -> u8 {
        let diff = y as i16 - x as i16;
        if diff.abs() <= 1 {
            return y;
        }
        let next = (x as f32 + diff as f32 * t).round() as i16;
        if next == x as i16 {
            (x as i16 + diff.signum()).clamp(0, 255) as u8
        } else {
            next.clamp(0, 255) as u8
        }
    };
    Color32::from_rgba_unmultiplied(
        step(a.r(), b.r()),
        step(a.g(), b.g()),
        step(a.b(), b.b()),
        step(a.a(), b.a()),
    )
}

pub fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

pub fn anim_bool(ctx: &egui::Context, id: egui::Id, on: bool, secs: f32) -> f32 {
    ctx.animate_bool_with_time(id, on, secs)
}

/// Interactive spring scale factor (gentle lift on hover, tactile squeeze on press).
pub fn spring_scale(ctx: &egui::Context, id: egui::Id, hovered: bool, pressed: bool) -> f32 {
    let h = ease_out_cubic(anim_bool(ctx, id.with("sp_h"), hovered, 0.14));
    let p = ease_out_cubic(anim_bool(ctx, id.with("sp_p"), pressed, 0.08));
    1.0 + 0.06 * h - 0.11 * p
}

static SEMIBOLD_FAMILY: OnceLock<FontFamily> = OnceLock::new();
static BOLD_FAMILY: OnceLock<FontFamily> = OnceLock::new();

fn semibold_family() -> FontFamily {
    SEMIBOLD_FAMILY
        .get_or_init(|| FontFamily::Name(Arc::from("semibold")))
        .clone()
}

fn bold_family() -> FontFamily {
    BOLD_FAMILY
        .get_or_init(|| FontFamily::Name(Arc::from("bold")))
        .clone()
}

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, semibold_family())
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, bold_family())
}

pub fn apply_theme(ctx: &egui::Context) {
    load_system_fonts(ctx);

    let mut style = (*ctx.style()).clone();
    let mut visuals = Visuals::dark();

    visuals.dark_mode = true;
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.weak_text_color = Some(TEXT_SECONDARY);

    visuals.panel_fill = Color32::TRANSPARENT;
    visuals.window_fill = GLASS_MODAL;
    visuals.faint_bg_color = glass(0.04);
    visuals.extreme_bg_color = GLASS_INPUT;
    visuals.text_edit_bg_color = Some(Color32::TRANSPARENT);
    visuals.code_bg_color = glass(0.08);

    visuals.window_corner_radius = RADIUS_PANEL;
    visuals.menu_corner_radius = RADIUS_CARD;
    visuals.window_stroke = Stroke::new(1.0_f32, glass(0.10));
    visuals.interact_cursor = Some(CursorIcon::PointingHand);

    visuals.selection.bg_fill = with_alpha(ACCENT, 0.28);
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.hyperlink_color = ACCENT;
    visuals.warn_fg_color = ACCENT;
    visuals.error_fg_color = ERROR_RED;

    visuals.widgets.noninteractive.bg_fill = glass(0.05);
    visuals.widgets.noninteractive.weak_bg_fill = glass(0.04);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, glass(0.07));
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.noninteractive.corner_radius = RADIUS_ROW;

    visuals.widgets.inactive.bg_fill = glass(0.07);
    visuals.widgets.inactive.weak_bg_fill = glass(0.06);
    visuals.widgets.inactive.bg_stroke = Stroke::NONE;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = RADIUS_ROW;

    visuals.widgets.hovered.bg_fill = glass(0.12);
    visuals.widgets.hovered.weak_bg_fill = glass(0.11);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, glass(0.16));
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.hovered.corner_radius = RADIUS_ROW;
    visuals.widgets.hovered.expansion = 0.0;

    visuals.widgets.active.bg_fill = ACCENT;
    visuals.widgets.active.weak_bg_fill = ACCENT;
    visuals.widgets.active.bg_stroke = Stroke::NONE;
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.active.corner_radius = RADIUS_ROW;
    visuals.widgets.active.expansion = 0.0;

    visuals.widgets.open.bg_fill = glass(0.12);
    visuals.widgets.open.weak_bg_fill = glass(0.12);
    visuals.widgets.open.corner_radius = RADIUS_ROW;

    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(10.0, 8.0);
    style.spacing.button_padding = egui::vec2(14.0, 8.0);
    style.spacing.window_margin = egui::Margin::same(16);
    style.spacing.scroll.bar_width = 5.0;
    style.spacing.scroll.floating = true;
    style.spacing.scroll.floating_allocated_width = 0.0;

    ctx.set_style(style);
}

fn try_insert_font(defs: &mut FontDefinitions, key: &str, paths: &[&str]) -> bool {
    for path in paths {
        if let Ok(bytes) = std::fs::read(path) {
            defs.font_data
                .insert(key.to_string(), FontData::from_owned(bytes).into());
            return true;
        }
    }
    false
}

fn load_system_fonts(ctx: &egui::Context) {
    let mut defs = FontDefinitions::default();

    let has_reg = try_insert_font(
        &mut defs,
        "ui_regular",
        &[
            r"C:\Windows\Fonts\segoeui.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/opentype/noto/NotoSans-Regular.ttc",
            "/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        ],
    );
    let has_semi = try_insert_font(
        &mut defs,
        "ui_semibold",
        &[
            r"C:\Windows\Fonts\seguisb.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Medium.ttf",
            "/usr/share/fonts/truetype/ubuntu/Ubuntu-M.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        ],
    );

    if has_reg {
        // Drop unused built-in egui TTF buffers (~4-15 MB saved across font_data & glyph atlases!)
        // while keeping system Regular + Semibold loaded (plus Bold if available).
        defs.font_data.retain(|k, _| k == "ui_regular" || k == "ui_semibold");
        let has_bold = try_insert_font(
            &mut defs,
            "ui_bold",
            &[
                r"C:\Windows\Fonts\segoeuib.ttf",
                "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
                "/usr/share/fonts/truetype/ubuntu/Ubuntu-B.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
            ],
        );

        let reg_chain = vec!["ui_regular".to_string()];
        let mut semi_chain = Vec::new();
        if has_semi {
            semi_chain.push("ui_semibold".to_string());
        }
        semi_chain.push("ui_regular".to_string());

        let mut bold_chain = Vec::new();
        if has_bold {
            bold_chain.push("ui_bold".to_string());
        } else if has_semi {
            bold_chain.push("ui_semibold".to_string());
        }
        bold_chain.push("ui_regular".to_string());

        defs.families.insert(FontFamily::Proportional, reg_chain.clone());
        defs.families.insert(FontFamily::Monospace, reg_chain);
        defs.families.insert(semibold_family(), semi_chain);
        defs.families.insert(bold_family(), bold_chain);
    } else {
        let default_prop = defs
            .families
            .get(&FontFamily::Proportional)
            .cloned()
            .unwrap_or_default();
        defs.families
            .insert(semibold_family(), default_prop.clone());
        defs.families.insert(bold_family(), default_prop);
    }

    ctx.set_fonts(defs);
}

pub fn format_duration_ms(ms: u64) -> String {
    format_duration_secs(ms as f64 / 1000.0)
}

pub fn format_duration_secs(secs: f64) -> String {
    if !secs.is_finite() || secs <= 0.0 {
        return "0:00".to_string();
    }
    let total = secs.round() as u64;
    let hours = total / 3600;
    let mins = (total % 3600) / 60;
    let rem_secs = total % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{rem_secs:02}")
    } else {
        format!("{mins}:{rem_secs:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lerp_color_converges_to_exact_target() {
        let mut cur = Color32::from_rgb(255, 85, 0);
        let target = Color32::from_rgb(40, 190, 255);
        for _ in 0..300 {
            cur = lerp_color(cur, target, 0.10);
            if cur == target {
                break;
            }
        }
        assert_eq!(cur, target, "lerp_color must never stall before reaching target");
    }

    #[test]
    fn semibold_and_bold_reuse_cached_arc_str() {
        let s1 = semibold(13.0);
        let s2 = semibold(18.0);
        match (&s1.family, &s2.family) {
            (FontFamily::Name(a), FontFamily::Name(b)) => {
                assert!(Arc::ptr_eq(a, b), "semibold() must reuse the cached Arc<str>");
                assert_eq!(&**a, "semibold");
            }
            _ => panic!("expected FontFamily::Name for semibold"),
        }

        let b1 = bold(14.0);
        let b2 = bold(22.0);
        match (&b1.family, &b2.family) {
            (FontFamily::Name(a), FontFamily::Name(b)) => {
                assert!(Arc::ptr_eq(a, b), "bold() must reuse the cached Arc<str>");
                assert_eq!(&**a, "bold");
            }
            _ => panic!("expected FontFamily::Name for bold"),
        }
    }
}
