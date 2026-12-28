//! Neutral dark theme, in the style of photo editing tools.

use eframe::egui::{self, Color32, CornerRadius, Stroke};

pub const BACKGROUND: Color32 = Color32::from_rgb(24, 24, 26);
pub const CANVAS: Color32 = Color32::from_rgb(17, 17, 18);
pub const PANEL: Color32 = Color32::from_rgb(35, 35, 38);
pub const OUTLINE: Color32 = Color32::from_rgb(52, 52, 56);
pub const FIELD: Color32 = Color32::from_rgb(24, 24, 26);
pub const TRACK: Color32 = Color32::from_rgb(66, 66, 71);
pub const THUMB: Color32 = Color32::from_rgb(232, 232, 235);
pub const TEXT: Color32 = Color32::from_rgb(222, 222, 226);
pub const TEXT_DIM: Color32 = Color32::from_rgb(146, 146, 153);
pub const ACCENT: Color32 = Color32::from_rgb(255, 149, 56);

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        v.override_text_color = Some(TEXT);
        v.panel_fill = BACKGROUND;
        v.window_fill = PANEL;
        v.window_stroke = Stroke::new(1.0_f32, OUTLINE);
        v.selection.bg_fill = ACCENT.gamma_multiply(0.45);
        v.selection.stroke = Stroke::new(1.0_f32, TEXT);
        v.text_cursor.stroke = Stroke::new(1.5_f32, ACCENT);
        for w in [
            &mut v.widgets.noninteractive,
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
        ] {
            w.corner_radius = CornerRadius::same(5);
            w.expansion = 0.0;
        }
        // Buttons, and the splitters between the panels.
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, OUTLINE);
        v.widgets.inactive.weak_bg_fill = PANEL;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, OUTLINE);
        v.widgets.hovered.weak_bg_fill = OUTLINE;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, TEXT_DIM);
        v.widgets.hovered.fg_stroke = Stroke::new(2.0_f32, TEXT_DIM);
        v.widgets.active.weak_bg_fill = TRACK;
        v.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
        v.widgets.active.fg_stroke = Stroke::new(2.0_f32, ACCENT);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
    });
}
