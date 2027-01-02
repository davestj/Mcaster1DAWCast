// SPDX-License-Identifier: GPL-3.0-or-later
//! The one theme, from mediacast.one/press.php. Colors come from here and nowhere else.
//! Gold, green, cyan and Mcaster Blue are too faint for text on white: there they are only shapes.

use std::sync::Arc;

use egui::{self, Color32, CornerRadius, FontData, FontFamily, RichText, Stroke};
use crate::controls::Style;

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

/// The front of an effect, after the devices and windows they come from. `ink` is for text, `accent` for lights as well as text.
#[derive(Clone, Copy)]
pub struct Plate {
    pub face: Color32,
    pub ink: Color32,
    pub accent: Color32,
}

const fn rgb(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}
const fn plate(face: u32, ink: u32, accent: u32) -> Plate {
    Plate { face: rgb(face), ink: rgb(ink), accent: rgb(accent) }
}

pub const OURS: Plate = plate(0x102a4d, 0xe2e8f0, 0xffc42e);
pub const BLACK: Plate = plate(0x1b1b1e, 0xececec, 0xffcc00);
pub const SILVER: Plate = plate(0xa9b0ba, 0x10161f, 0x0d3a73);
pub const DEEP_BLUE: Plate = plate(0x12203c, 0xdfe8f4, 0x00ccff);
pub const PURPLE: Plate = plate(0x21183a, 0xe8e2f6, 0xb48cff);
pub const SEA: Plate = plate(0x17203a, 0xdde8f4, 0x00d4aa);
pub const BROWN: Plate = plate(0x33241b, 0xf0e2cd, 0xe0ac55);
pub const MIDNIGHT: Plate = plate(0x141d3a, 0xdde5f5, 0x6ab5e9);
pub const STEEL: Plate = plate(0x1a2431, 0xd6e2ee, 0xe2bf4c);
pub const AMBER: Plate = plate(0x12203a, 0xd6e4f0, 0xffb020);
pub const GRAPHITE: Plate = plate(0x202022, 0xe8e8e8, 0x2fd0ff);
#[cfg(test)]
const PLATES: [Plate; 11] = [OURS, BLACK, SILVER, DEEP_BLUE, PURPLE, SEA, BROWN, MIDNIGHT, STEEL, AMBER, GRAPHITE];

/// An amp of GuitarSmith: what it is covered with, the cloth before its speakers, and its panel with knobs.
pub struct Amp {
    pub cover: Color32,
    pub cloth: Color32,
    pub plate: Plate,
    pub style: Style,
}
const fn amp(cover: u32, cloth: u32, plate: Plate, style: Style) -> Amp {
    Amp { cover: rgb(cover), cloth: rgb(cloth), plate, style }
}
/// In the order of `mc1::smith::AMPS`.
pub const AMPS: [Amp; 6] = [
    amp(0x26272b, 0xb9bfc6, plate(0x17202b, 0xe8eef5, 0x7fd0ff), Style::Bakelite),
    amp(0xc9a262, 0x5c3a24, plate(0xc2c6cb, 0x14110d, 0x5f2a0c), Style::Pointer),
    amp(0x1f1f22, 0x77705f, plate(0xd6b25c, 0x17120a, 0x4a2506), Style::Rubber),
    amp(0x34516f, 0xa9b6c4, plate(0xaab4c0, 0x0f161f, 0x0d3a73), Style::Chrome),
    amp(0x2a2a2d, 0x9a9da2, plate(0x1d1d20, 0xf0f0f0, 0xff9d5c), Style::Bakelite),
    amp(0x1b2026, 0x3b424b, plate(0x12203c, 0xe2eaf4, 0xffc42e), Style::Ring),
];
/// The pedals, in the order of `mc1::smith::pedals::ALL`.
pub const PEDAL: [Color32; 15] = [
    rgb(0x303236), rgb(0xe9edf2), rgb(0x3c4450), rgb(0x1d6fb8), rgb(0xf1f1ee), rgb(0x2f9e5b), rgb(0xe8731c), rgb(0xb5322e), rgb(0x232427), rgb(0x6ec3e6), rgb(0xf0a63a), rgb(0x1f8a86), rgb(0xd9dde3), rgb(0x8a6fc0), rgb(0x7c4a2b),
];
/// A room of GuitarSmith. `kind` is its floor: 0 plain, 1 wood, 2 tiles, 3 carpet.
pub struct Air {
    pub wall: Color32,
    pub bricks: f32,
    pub floor: Color32,
    pub kind: f32,
}
const fn air(wall: u32, bricks: f32, floor: u32, kind: f32) -> Air {
    Air { wall: rgb(wall), bricks, floor: rgb(floor), kind }
}
/// In the order of `mc1::smith::room::NAMES`.
pub const ROOMS: [Air; 10] = [
    air(0xd5dae0, 0.0, 0xd5dae0, 0.0), air(0x9fb6cc, 0.0, 0x8b8377, 3.0), air(0xd9cdb8, 0.0, 0x9a6a41, 1.0), air(0xcfd6c9, 0.0, 0xa9a69b, 2.0), air(0xe2ddca, 0.0, 0xb39a75, 2.0),
    air(0x4b3a34, 0.0, 0x7a4f2e, 1.0), air(0x8b929b, 0.0, 0x565b63, 3.0), air(0x9c5f48, 1.0, 0xa8794d, 1.0), air(0xcfc3ad, 0.0, 0x8a5a35, 1.0), air(0xc9c6bf, 0.0, 0x8e8c87, 0.0),
];

/// Black or white, whichever can be read better on it.
pub fn ink_on(c: Color32) -> Color32 {
    let [r, g, b, _] = c.to_normalized_gamma_f32();
    if 0.2126 * r.powf(2.2) + 0.7152 * g.powf(2.2) + 0.0722 * b.powf(2.2) > 0.18 { rgb(0x0b0d10) } else { WHITE }
}
/// The window of a needle, and its needle.
pub const PAPER: Color32 = rgb(0xf3e6c4);
pub const NEEDLE: Color32 = rgb(0x1c1410);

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
    fn effects_can_be_read() {
        for p in PLATES.into_iter().chain(AMPS.iter().map(|a| a.plate)) {
            for (text, least) in [(p.ink, 7.0), (p.accent, 4.5)] {
                let (a, b) = (light(text).max(light(p.face)), light(text).min(light(p.face)));
                assert!((a + 0.05) / (b + 0.05) >= least, "{text:?} on {:?}: {}", p.face, (a + 0.05) / (b + 0.05));
            }
        }
    }

    #[test]
    fn names_on_pedals_can_be_read() {
        for c in PEDAL {
            let (a, b) = (light(ink_on(c)).max(light(c)), light(ink_on(c)).min(light(c)));
            assert!((a + 0.05) / (b + 0.05) >= 4.5, "{c:?}: {}", (a + 0.05) / (b + 0.05));
        }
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
