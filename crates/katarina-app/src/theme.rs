//! 색과 스타일. 어두운 회색 작업 화면에 장밋빛 재생 헤드.

use eframe::egui::{self, Color32};

pub const WINDOW: Color32 = Color32::from_rgb(0x1c, 0x1d, 0x20);
pub const PANEL: Color32 = Color32::from_rgb(0x25, 0x26, 0x2a);
pub const PREVIEW_BACKDROP: Color32 = Color32::from_rgb(0x0e, 0x0e, 0x10);
pub const TRACK: Color32 = Color32::from_rgb(0x17, 0x18, 0x1a);
pub const RULER_TICK: Color32 = Color32::from_rgb(0x5c, 0x5f, 0x68);
pub const TEXT: Color32 = Color32::from_rgb(0xe8, 0xe8, 0xea);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0xa3, 0xa6, 0xae);
pub const CLIP: Color32 = Color32::from_rgb(0x3b, 0x47, 0x5a);
pub const CLIP_BORDER: Color32 = Color32::from_rgb(0x55, 0x63, 0x7a);
pub const CLIP_SELECTED: Color32 = Color32::from_rgb(0x5d, 0x74, 0x9c);
pub const CLIP_SELECTED_BORDER: Color32 = Color32::from_rgb(0xff, 0xff, 0xff);
/// 재생 헤드와 강조색.
pub const ROSE: Color32 = Color32::from_rgb(0xf4, 0x4f, 0x7a);
pub const WARNING: Color32 = Color32::from_rgb(0xf0, 0xc0, 0x6a);
pub const ERROR: Color32 = Color32::from_rgb(0xff, 0x8a, 0x8a);
pub const SUCCESS: Color32 = Color32::from_rgb(0x8f, 0xd6, 0xa4);

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        let visuals = &mut style.visuals;
        *visuals = egui::Visuals::dark();
        visuals.panel_fill = PANEL;
        visuals.window_fill = PANEL;
        visuals.extreme_bg_color = TRACK;
        visuals.override_text_color = Some(TEXT);
        visuals.selection.bg_fill = ROSE.gamma_multiply(0.55);
        visuals.selection.stroke.color = ROSE;
        visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(0x38, 0x3a, 0x41);
        visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x47, 0x4a, 0x53);
        visuals.widgets.active.weak_bg_fill = Color32::from_rgb(0x55, 0x58, 0x63);
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
    });
}
