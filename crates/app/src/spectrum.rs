// SPDX-License-Identifier: GPL-3.0-or-later
//! The picture of frequencies behind the wave editor, made in a thread of its own.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use dawcast_core::Source;
use dawcast_engine::{HIGHEST, LOWEST, Sound, picture};
use eframe::egui::{self, Color32, ColorImage, Painter, Rect, TextureHandle, TextureOptions, pos2};

use crate::brand;

#[derive(Clone, PartialEq)]
struct View {
    source: Source,
    /// Frame at the left edge, and frames in a point.
    first: f64,
    each: f64,
    size: [usize; 2],
}

#[derive(Default)]
pub struct Spectrum {
    shown: Option<(View, TextureHandle)>,
    coming: Option<(View, Receiver<ColorImage>)>,
}

/// Louder is darker.
fn color(level: u8) -> Color32 {
    let steps = [brand::WHITE, brand::ACCENT_BG, brand::BLUE, brand::CORP_BLUE, brand::NAVY];
    let at = f32::from(level) / 255.0 * (steps.len() - 1) as f32;
    let i = (at as usize).min(steps.len() - 2);
    steps[i].lerp_to_gamma(steps[i + 1], at - i as f32)
}

/// Where a frequency is, from 0 at the bottom to 1.
pub fn height(hertz: f32) -> f32 {
    ((hertz / LOWEST).ln() / (HIGHEST / LOWEST).ln()).clamp(0.0, 1.0)
}

pub fn hertz(height: f32) -> f32 {
    LOWEST * (HIGHEST / LOWEST).powf(height.clamp(0.0, 1.0))
}

impl Spectrum {
    pub fn draw(&mut self, painter: &Painter, rect: Rect, source: &Source, sound: &Arc<Sound>, first: f64, each: f64) {
        let wanted = View { source: source.clone(), first, each, size: [rect.width() as usize, rect.height() as usize] };
        if let Some(image) = self.coming.as_ref().and_then(|(_, r)| r.try_recv().ok()) && let Some((view, _)) = self.coming.take() {
            self.shown = Some((view, painter.ctx().load_texture("spectrum", image, TextureOptions::LINEAR)));
        }
        if self.coming.is_none() && self.shown.as_ref().is_none_or(|s| s.0 != wanted) {
            let (to, from) = channel();
            let (v, sound, ctx) = (wanted.clone(), sound.clone(), painter.ctx().clone());
            std::thread::spawn(move || {
                let all = picture(&sound.frames, v.first, v.each, v.size[0], v.size[1]);
                let _ = to.send(ColorImage::new(v.size, all.into_iter().map(color).collect()));
                ctx.request_repaint();
            });
            self.coming = Some((wanted, from));
        }
        // Until the new one is there, the last one is moved and stretched to its place.
        if let Some((v, t)) = self.shown.as_ref().filter(|s| s.0.source == *source) {
            let x = |frame: f64| rect.left() + ((frame - first) / each) as f32;
            let place = Rect::from_x_y_ranges(x(v.first)..=x(v.first + v.each * v.size[0] as f64), rect.y_range());
            painter.with_clip_rect(rect.intersect(painter.clip_rect())).image(t.id(), place, Rect::from_min_max(egui::Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
        }
    }

    #[cfg(test)]
    pub fn ready(&self) -> bool {
        self.shown.is_some() && self.coming.is_none()
    }
}
