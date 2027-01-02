// SPDX-License-Identifier: GPL-3.0-or-later
//! Windows of our own effects.

use dawcast_core::{Control, PluginFormat};
use eframe::egui::{self, Align2, FontId, Painter, Rect, Sense, Stroke, Ui, pos2, vec2};
use mc1::{About, Unit};

use crate::app::App;
use crate::mixer::{Ask, MOMENTS};
use crate::{brand, controls};

const BANDS: usize = 10;

impl App {
    pub fn effect_windows(&mut self, ctx: &egui::Context) {
        for (n, id) in self.mixer.effects.clone().into_iter().enumerate() {
            let found = self.project.inserts().find(|i| i.id == id && i.format == PluginFormat::Mc1).cloned();
            let Some((insert, about)) = found.and_then(|i| mc1::find(&i.plugin).map(|a| (i, a))) else {
                self.mixer.effects.retain(|e| *e != id);
                continue;
            };
            let on = self.project.tracks.iter().find(|t| t.inserts.iter().any(|i| i.id == id)).map(|t| &t.name)
                .or_else(|| self.project.buses.iter().find(|b| b.inserts.iter().any(|i| i.id == id)).map(|b| &b.name));
            let title = format!("{} on {}", about.name, on.map_or("the master", String::as_str));
            let set = about.complete(&insert.values());
            // Where a line or a hand has them right now.
            let led: Vec<bool> = (0..set.len()).map(|n| self.moves(Control::Param(id, n as u32)) || self.writes()).collect();
            let old: Vec<f32> = set.iter().enumerate().map(|(n, v)| if led[n] { about.params[n].value(self.now(Control::Param(id, n as u32))) } else { *v }).collect();
            let (mut values, mut open, mut begins, mut bypass) = (old.clone(), true, false, false);
            let past: Vec<f32> = self.mixer.past.get(&id).into_iter().flatten().copied().collect();
            let band = &mut self.mixer.band;
            let place = pos2(60.0 + n as f32 * 30.0, 96.0 + n as f32 * 30.0);
            egui::Window::new(title).id(egui::Id::unique(("effect", id))).open(&mut open).collapsible(false).resizable(false).default_pos(place).show(ctx, |ui| {
                ui.set_width(660.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(about.about).color(brand::MUTED));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        bypass = ui.button(if insert.bypass { "Turn on" } else { "Bypass" }).on_hover_text("Hear the sound with or without this effect").clicked();
                        let is = (0..about.presets.len()).find(|n| about.preset(*n) == old).map_or("Your own", |n| about.presets[n].0);
                        let r = egui::ComboBox::from_id_salt("preset").width(150.0).selected_text(is).show_ui(ui, |ui| {
                            for (n, p) in about.presets.iter().enumerate() {
                                if ui.selectable_label(p.0 == is, p.0).clicked() {
                                    (values, begins) = (about.preset(n), true);
                                }
                            }
                        });
                        brand::name(ui, &r.response, "Preset");
                        r.response.on_hover_text("Settings to start from");
                    });
                });
                ui.add_space(4.0);
                begins |= match about.id {
                    "mc1.eq.parametric10" => equalizer(ui, about, &mut values, band),
                    "mc1.dynamics.compressor" => {
                        ui.horizontal(|ui| {
                            curve(ui, &values);
                            history(ui, &past, 448.0);
                        });
                        knobs(ui, about, 0..about.params.len(), &mut values, 58.0)
                    }
                    _ => {
                        history(ui, &past, 660.0);
                        knobs(ui, about, 0..about.params.len(), &mut values, 84.0)
                    }
                };
            });
            if begins { self.remember() }
            if values != old {
                let (mut set, p) = (set, about.params);
                for n in (0..set.len()).filter(|n| values[*n] != old[*n]) {
                    if led[n] { self.steer(Control::Param(id, n as u32), p[n].place(old[n]), p[n].place(values[n])) } else { set[n] = values[n] }
                }
                self.project.inserts_mut().filter(|i| i.id == id).for_each(|i| i.set_values(&set));
                self.changed();
            }
            if bypass { self.carry_out(Ask::Bypass(id)) }
            if !open { self.mixer.effects.retain(|e| *e != id) }
        }
    }
}

/// True if a change begins.
fn knobs(ui: &mut Ui, about: &About, which: std::ops::Range<usize>, values: &mut [f32], size: f32) -> bool {
    let (mut begins, count) = (false, which.len());
    ui.add_space(6.0);
    let each = ui.available_width() / count as f32;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for i in which {
            ui.allocate_ui(vec2(each, size + 42.0), |ui| {
                ui.set_width(each);
                ui.vertical_centered(|ui| begins |= knob(ui, about, i, values, size, about.params[i].name));
            });
        }
    });
    begins
}

fn knob(ui: &mut Ui, about: &About, i: usize, values: &mut [f32], size: f32, name: &str) -> bool {
    let p = &about.params[i];
    let mut at = p.place(values[i]);
    let shown = p.unit.show(values[i]);
    let color = match p.unit { Unit::Db => brand::GOLD, Unit::Hz | Unit::Plain => brand::CYAN, _ => brand::BLUE };
    let t = controls::knob(ui, &mut at, 0.0..=1.0, p.place(p.normal), size, color, name, &format!("{shown}\n{}", p.about));
    if t.changed {
        values[i] = if (at - p.place(p.normal)).abs() < 1e-5 { p.normal } else { p.value(at) };
    }
    ui.add(egui::Label::new(egui::RichText::new(name).size(11.0)).truncate());
    ui.label(egui::RichText::new(shown).monospace().size(11.0));
    t.begins
}

const HIGHEST: f32 = 24.0;

/// Drag the dots, or turn the knobs below.
fn equalizer(ui: &mut Ui, about: &About, values: &mut [f32], chosen: &mut usize) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(660.0, 210.0), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 8.0, brand::SCREEN);
    let inner = rect.shrink2(vec2(14.0, 12.0));
    let x = |hertz: f32| inner.left() + (hertz / 20.0).ln() / 1_000f32.ln() * inner.width();
    let y = |db: f32| inner.center().y - db / HIGHEST * inner.height() * 0.5;
    let line = Stroke::new(1.0, brand::CORP_BLUE.gamma_multiply(0.45));
    for (hertz, text) in [(50.0, "50"), (100.0, "100"), (200.0, "200"), (500.0, "500"), (1_000.0, "1k"), (2_000.0, "2k"), (5_000.0, "5k"), (10_000.0, "10k")] {
        p.vline(x(hertz), inner.y_range(), line);
        p.text(pos2(x(hertz) + 3.0, rect.bottom() - 3.0), Align2::LEFT_BOTTOM, text, FontId::monospace(10.0), brand::ON_NAVY);
    }
    for db in [-12.0, 0.0, 12.0] {
        p.hline(inner.x_range(), y(db), line);
        p.text(pos2(rect.left() + 3.0, y(db) - 1.0), Align2::LEFT_BOTTOM, format!("{db:+.0}"), FontId::monospace(10.0), brand::ON_NAVY);
    }
    let points: Vec<_> = (0..=330).map(|i| {
        let hertz = 20.0 * 1_000f32.powf(i as f32 / 330.0);
        pos2(x(hertz), y(mc1::response(values, hertz, dawcast_core::RATE as f32).clamp(-30.0, 30.0)))
    }).collect();
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        p.add(egui::Shape::convex_polygon(vec![a, b, pos2(b.x, y(0.0)), pos2(a.x, y(0.0))], brand::BLUE.gamma_multiply(0.25), Stroke::NONE));
    }
    p.add(egui::Shape::line(points, Stroke::new(2.5, brand::BLUE)));
    let mut begins = false;
    for b in 0..BANDS {
        let at = pos2(x(values[b + BANDS]), y(values[b]));
        let r = ui.interact(Rect::from_center_size(at, vec2(18.0, 18.0)), ui.scope_id().with(("dot", b)), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::Grab);
        brand::name(ui, &r, &format!("Dot {}", b + 1));
        if r.clicked() || r.drag_started() { *chosen = b }
        begins |= r.drag_started();
        if r.double_clicked() && values[b] != 0.0 { (values[b], begins) = (0.0, true) }
        if let Some(to) = r.interact_pointer_pos().filter(|_| r.dragged()) {
            let hertz = 20.0 * 1_000f32.powf((to.x - inner.left()) / inner.width());
            values[b + BANDS] = about.params[b + BANDS].value(about.params[b + BANDS].place(hertz));
            values[b] = ((inner.center().y - to.y) / inner.height() * 2.0 * HIGHEST).clamp(-HIGHEST, HIGHEST);
        }
        let on = *chosen == b;
        p.circle(at, if on { 8.0 } else { 6.0 }, if on { brand::GOLD } else { brand::WHITE }, Stroke::new(1.5, brand::NAVY));
        p.text(at, Align2::CENTER_CENTER, b + 1, FontId::proportional(9.0), brand::NAVY);
        r.on_hover_text("Drag to change level and frequency. Double click for 0 dB.");
    }
    let turned = values.to_vec();
    begins |= knobs(ui, about, 0..BANDS, values, 46.0);
    if let Some(b) = (0..BANDS).find(|b| turned[*b] != values[*b]) { *chosen = b }
    ui.separator();
    let b = *chosen;
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.label(brand::heading(&format!("Band {}", b + 1), 15.0));
        let kind = match b { 0 => "changes everything below", 9 => "changes everything above", _ => "changes what is around it" };
        ui.label(egui::RichText::new(kind).color(brand::MUTED));
        for (i, name) in [(b + BANDS, "Frequency"), (b + 2 * BANDS, "Width")] {
            ui.allocate_ui(vec2(96.0, 88.0), |ui| ui.vertical_centered(|ui| begins |= knob(ui, about, i, values, 46.0, name)));
        }
    });
    begins
}

fn screen(ui: &mut Ui, size: egui::Vec2, tip: &str) -> (Rect, Painter) {
    let (rect, r) = ui.allocate_exact_size(size, Sense::hover());
    r.on_hover_text(tip);
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 8.0, brand::SCREEN);
    (rect, p)
}

/// What comes out of a compressor for what goes in.
fn curve(ui: &mut Ui, v: &[f32]) {
    let (rect, p) = screen(ui, vec2(204.0, 160.0), "What comes out, upwards, for what goes in, to the right");
    let at = |i: f32, o: f32| pos2(rect.left() + (i + 60.0) / 60.0 * rect.width(), rect.bottom() - (o + 60.0) / 60.0 * rect.height());
    let line = Stroke::new(1.0, brand::CORP_BLUE.gamma_multiply(0.6));
    p.line_segment([at(-60.0, -60.0), at(0.0, 0.0)], line);
    p.vline(at(v[1] - v[0], 0.0).x, rect.y_range(), line);
    let points: Vec<_> = (0..=120).map(|i| {
        let into = i as f32 * 0.5 - 60.0;
        let level = into + v[0];
        let out = if v[7] > -80.0 && level < v[7] { -90.0 } else { (level - mc1::reduction(level, v[1], v[2], v[5]) + v[6]).min(v[8]) };
        at(into, out)
    }).collect();
    p.add(egui::Shape::line(points, Stroke::new(2.5, brand::GOLD)));
}

/// How much it turned down lately.
fn history(ui: &mut Ui, past: &[f32], width: f32) {
    let (rect, p) = screen(ui, vec2(width, 160.0), "How much it turned down in the last seconds");
    let y = |db: f32| rect.top() + 6.0 + (db / 24.0).min(1.0) * (rect.height() - 12.0);
    for db in [6.0, 12.0, 18.0] {
        p.hline(rect.x_range(), y(db), Stroke::new(1.0, brand::CORP_BLUE.gamma_multiply(0.45)));
        p.text(pos2(rect.left() + 4.0, y(db)), Align2::LEFT_BOTTOM, format!("-{db:.0}"), FontId::monospace(10.0), brand::ON_NAVY);
    }
    let each = rect.width() / MOMENTS as f32;
    for (i, v) in past.iter().enumerate() {
        let x = rect.right() - (past.len() - i) as f32 * each;
        p.rect_filled(Rect::from_min_max(pos2(x, rect.top() + 4.0), pos2(x + each + 0.3, y(*v))), 0.0, brand::CYAN.gamma_multiply(0.8));
    }
    let most = past.iter().rev().take(40).fold(0.0f32, |m, v| m.max(*v));
    p.text(rect.right_bottom() - vec2(10.0, 8.0), Align2::RIGHT_BOTTOM, format!("{:.1} dB", -most), FontId::monospace(20.0), brand::GOLD);
}
