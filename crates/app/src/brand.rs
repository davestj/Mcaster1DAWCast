// SPDX-License-Identifier: GPL-3.0-or-later
//! The one theme, from mediacast.one/press.php. Colors come from here and nowhere else.
//! Gold, green, cyan and Mcaster Blue are too faint for text on white: there they are only shapes.

use std::sync::Arc;

use eframe::egui::{self, Color32, CornerRadius, FontData, FontFamily, RichText, Stroke};

pub const CORP_BLUE: Color32 = Color32::from_rgb(0x15, 0x65, 0xc0);
pub const GOLD: Color32 = Color32::from_rgb(0xff, 0xc4, 0x2e);
pub const NAVY: Color32 = Color32::from_rgb(0x0d, 0x23, 0x42);
pub const BLUE: Color32 = Color32::from_rgb(0x0e, 0xa5, 0xe9);
pub const CYAN: Color32 = Color32::from_rgb(0x06, 0xb6, 0xd4);
pub const GREEN: Color32 = Color32::from_rgb(0x22, 0xc5, 0x5e);
/// Clipping and errors only. Dark enough for text on white.
pub const RED: Color32 = Color32::from_rgb(0xdc, 0x26, 0x26);

/// What the keys are called on this system.
pub fn keys(tip: &str) -> String {
    if cfg!(target_os = "macos") { tip.into() } else { tip.replace("Cmd", "Ctrl") }
}

/// Size of everything: text, controls and forms. Cmd+plus and Cmd+minus change it while running.
pub const SCALE: f32 = 0.82;

pub const TEXT: Color32 = NAVY;
pub const MUTED: Color32 = Color32::from_rgb(0x4b, 0x55, 0x63);
pub const ON_NAVY: Color32 = Color32::from_rgb(0xe2, 0xe8, 0xf0);
/// Behind meters.
pub const SCREEN: Color32 = Color32::from_rgb(0x06, 0x12, 0x24);
pub const WHITE: Color32 = Color32::WHITE;
pub const LIGHT: Color32 = Color32::from_rgb(0xf8, 0xfa, 0xfc);
pub const ACCENT_BG: Color32 = Color32::from_rgb(0xf1, 0xf5, 0xf9);
pub const BORDER: Color32 = Color32::from_rgb(0xcb, 0xd5, 0xe1);

pub fn heading(text: &str, size: f32) -> RichText {
    RichText::new(text).size(size).variation(b"wght", 800.0)
}

pub fn apply(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let system: [(&str, FontFamily, &[&str]); 2] = [
        ("ui", FontFamily::Proportional, &["/System/Library/Fonts/SFNS.ttf", "C:\\Windows\\Fonts\\SegUIVar.ttf", "/usr/share/fonts/truetype/roboto/Roboto-Regular.ttf"]),
        ("mono", FontFamily::Monospace, &["/System/Library/Fonts/SFNSMono.ttf", "C:\\Windows\\Fonts\\consola.ttf", "/usr/share/fonts/truetype/ubuntu/UbuntuMono-R.ttf"]),
    ];
    for (name, family, paths) in system {
        if let Some(bytes) = paths.iter().find_map(|p| std::fs::read(p).ok()) {
            fonts.font_data.insert(name.into(), Arc::new(FontData::from_owned(bytes)));
            fonts.families.entry(family).or_default().insert(0, name.into());
        }
    }
    ctx.set_fonts(fonts);
    ctx.set_zoom_factor(SCALE);
    ctx.set_theme(egui::Theme::Light);
    let mut v = egui::Visuals::light();
    v.panel_fill = LIGHT;
    v.window_fill = WHITE;
    v.extreme_bg_color = WHITE;
    v.override_text_color = Some(TEXT);
    v.selection.bg_fill = Color32::from_rgb(0xd0, 0xe0, 0xf2);
    v.selection.stroke = Stroke::new(1.0, CORP_BLUE);
    v.hyperlink_color = CORP_BLUE;
    for (w, fill, line) in [
        (&mut v.widgets.noninteractive, LIGHT, BORDER),
        (&mut v.widgets.inactive, ACCENT_BG, BORDER),
        (&mut v.widgets.hovered, WHITE, CORP_BLUE),
        (&mut v.widgets.active, BORDER, CORP_BLUE),
        (&mut v.widgets.open, WHITE, CORP_BLUE),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(1.0, line);
        w.corner_radius = CornerRadius::same(6);
    }
    ctx.set_visuals_of(egui::Theme::Light, v);
}

/// Name a control for screen readers when nothing written on it does.
pub fn name(ui: &egui::Ui, response: &egui::Response, name: &str) {
    ui.ctx().accesskit_node_builder(response.id, |n| n.set_label(name));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light(c: Color32) -> f32 {
        let part = |v: u8| {
            let v = f32::from(v) / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * part(c.r()) + 0.7152 * part(c.g()) + 0.0722 * part(c.b())
    }

    #[test]
    fn all_text_can_be_read() {
        for (text, back) in [
            (TEXT, WHITE), (TEXT, LIGHT), (TEXT, ACCENT_BG), (TEXT, GOLD), (MUTED, LIGHT), (CORP_BLUE, WHITE), (RED, WHITE),
            (WHITE, CORP_BLUE), (GOLD, NAVY), (ON_NAVY, NAVY), (GREEN, NAVY), (CYAN, NAVY), (BLUE, NAVY),
        ] {
            let (a, b) = (light(text).max(light(back)), light(text).min(light(back)));
            let contrast = (a + 0.05) / (b + 0.05);
            assert!(contrast >= 4.5, "{text:?} on {back:?}: {contrast}");
        }
    }
}
