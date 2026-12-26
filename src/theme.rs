//! A real dark/light theme, built on top of egui's defaults instead of using them as-is.
use eframe::egui::{self, Color32, CornerRadius, Shadow, Stroke};

/// Launcherus's accent color: a cool green, used for links, selection and the PLAY button.
const ACCENT: Color32 = Color32::from_rgb(0x3D, 0xDC, 0x84);
const ACCENT_HOVER: Color32 = Color32::from_rgb(0x55, 0xE8, 0x97);

pub fn apply(ctx: &egui::Context, light: bool) {
    let mut visuals = if light { egui::Visuals::light() } else { egui::Visuals::dark() };

    let (window_bg, panel_bg, card_bg, text) = if light {
        (Color32::from_rgb(0xF4, 0xF5, 0xF7), Color32::from_rgb(0xFF, 0xFF, 0xFF),
         Color32::from_rgb(0xFF, 0xFF, 0xFF), Color32::from_rgb(0x1A, 0x1C, 0x1E))
    } else {
        (Color32::from_rgb(0x12, 0x14, 0x16), Color32::from_rgb(0x1B, 0x1E, 0x21),
         Color32::from_rgb(0x22, 0x25, 0x29), Color32::from_rgb(0xE8, 0xEA, 0xED))
    };

    visuals.window_fill = window_bg;
    visuals.panel_fill = panel_bg;
    visuals.override_text_color = Some(text);
    visuals.selection.bg_fill = ACCENT;
    visuals.selection.stroke = Stroke::new(1.0, ACCENT);
    visuals.hyperlink_color = ACCENT;

    for widget in [
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.corner_rounding = CornerRadius::same(8);
        widget.bg_fill = card_bg;
    }
    visuals.widgets.hovered.bg_fill = if light {
        Color32::from_rgb(0xEC, 0xEE, 0xF0)
    } else {
        Color32::from_rgb(0x2A, 0x2E, 0x33)
    };
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, ACCENT_HOVER);
    visuals.widgets.active.bg_fill = ACCENT;
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, Color32::BLACK);

    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.menu_corner_radius = CornerRadius::same(8);
    visuals.window_shadow = Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(90) };
    visuals.popup_shadow = visuals.window_shadow;

    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(10.0, 10.0);
    style.spacing.button_padding = egui::vec2(14.0, 8.0);
    style.spacing.window_margin = egui::Margin::same(14);
    ctx.set_style(style);
}

/// The "card" look used for store tiles and the library's PLAY/STOP panel:
/// a rounded, slightly raised frame instead of egui's flat default group.
pub fn card(ui: &egui::Ui) -> egui::Frame {
    egui::Frame::group(ui.style())
        .corner_radius(12)
        .inner_margin(12)
        .shadow(Shadow { offset: [0, 2], blur: 8, spread: 0, color: Color32::from_black_alpha(60) })
}
