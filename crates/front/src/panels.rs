// SPDX-License-Identifier: GPL-3.0-or-later
//! The fronts of our own effects: which plate, knobs and display each has, and the displays. Pictures are measured on the
//! effect itself, so they show what it does.

use std::sync::Arc;

use egui::{self, Align2, Color32, FontId, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui, pos2, vec2};
use mc1::{About, Kind, Unit};

use crate::brand::{self, Plate};
use crate::controls::{self, Style};

/// Moments that the history of an effect shows.
pub const MOMENTS: usize = 240;
/// What an effect starts with, if none of its presets is that.
const NORMAL: &str = "As it starts";
const BANDS: usize = 10;

pub const WIDTH: f32 = 660.0;

/// Points that the front of this effect needs across.
pub fn width(about: &About) -> f32 {
    if about.kind == Kind::Guitar { crate::smith::WIDTH } else { WIDTH }
}
const HIGH: f32 = 160.0;
const NOTES: [&str; 12] = ["C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"];

/// The display at the top.
#[derive(Clone, Copy, PartialEq)]
pub enum Hero {
    /// How loud each frequency comes out.
    Answer,
    /// The same above a slider for each band, in one or two rows.
    Slides(usize),
    /// Threshold, ratio and knee of a compressor, as numbers of its knobs; the knee as decibels for its highest value.
    Press([usize; 3], f32),
    History,
    /// Number of the knob with the decay.
    Room(usize),
    /// Places to stand in, for the first knob.
    Floor,
    Keys,
    Notes,
    Echoes,
    Offset,
    Wave,
}

#[derive(Clone, Copy)]
pub struct Look {
    pub plate: Plate,
    pub style: Style,
    pub hero: Hero,
    /// How many tubes there are, and the knob that heats them.
    pub tubes: (usize, usize),
}

pub fn look(about: &About) -> Look {
    use Hero::*;
    let (plate, style, hero, tubes) = match about.id.trim_start_matches("mc1.") {
        "eq.graphic31" => (brand::SEA, Style::Chrome, Slides(1), (0, 0)),
        "eq.dual15" => (brand::SEA, Style::Chrome, Slides(2), (0, 0)),
        "eq.530" => (brand::BLACK, Style::Rubber, Answer, (0, 0)),
        "dynamics.agc" => (brand::SEA, Style::Rubber, History, (0, 0)),
        "dynamics.166xs" => (brand::BLACK, Style::Rubber, Press([0, 1, 5], 10.0), (0, 0)),
        "dynamics.266xs" => (brand::BLACK, Style::Rubber, Press([0, 1, 4], 10.0), (0, 0)),
        "dynamics.560a" => (brand::BLACK, Style::Chrome, Press([0, 1, 4], 10.0), (0, 0)),
        "dynamics.520" => (brand::DEEP_BLUE, Style::Rubber, History, (0, 0)),
        "channel.286s" => (brand::BLACK, Style::Rubber, Press([2, 3, 99], 6.0), (0, 0)),
        "channel.676" => (brand::SILVER, Style::Rubber, Answer, (1, 1)),
        "channel.580" => (brand::BLACK, Style::Chrome, Answer, (0, 0)),
        "channel.console" => (brand::STEEL, Style::Pointer, Answer, (0, 0)),
        "enhancer.510" => (brand::PURPLE, Style::Rubber, Wave, (0, 0)),
        "enhancer.bass3" => (brand::GRAPHITE, Style::Bakelite, Wave, (0, 0)),
        "channel.tube" => (brand::BROWN, Style::Pointer, Answer, (2, 1)),
        "channel.castertube" => (brand::MIDNIGHT, Style::Chrome, Answer, (2, 1)),
        "channel.mic" => (brand::STEEL, Style::Chrome, Answer, (0, 0)),
        "channel.vocal_producer" => (brand::GRAPHITE, Style::Ring, Notes, (0, 0)),
        "analyzer.key_finder" => (brand::GRAPHITE, Style::Ring, Keys, (0, 0)),
        "reverb.96" | "reverb.480" | "reverb.vault" => (brand::AMBER, Style::Ring, Room(1), (0, 0)),
        "reverb.224" | "reverb.70" => (brand::AMBER, Style::Ring, Room(2), (0, 0)),
        "delay.mpx1" => (brand::AMBER, Style::Ring, Echoes, (0, 0)),
        "podcast.vodcast_lipsync" => (brand::AMBER, Style::Ring, Offset, (0, 0)),
        "podcast.phone_line" | "podcast.voice_lift" => (brand::AMBER, Style::Ring, Answer, (0, 0)),
        "dynamics.l82" => (brand::GRAPHITE, Style::Bakelite, History, (0, 0)),
        _ => match about.kind {
            Kind::Guitar => (brand::GRAPHITE, Style::Chrome, History, (0, 0)),
            Kind::Studio => (brand::AMBER, Style::Ring, Floor, (0, 0)),
            Kind::Enhancer => (brand::GRAPHITE, Style::Bakelite, Answer, (0, 0)),
            Kind::Equalizer => (brand::OURS, Style::Chrome, Answer, (0, 0)),
            _ if about.id.contains("podcast") => (brand::AMBER, Style::Ring, History, (0, 0)),
            _ => (brand::OURS, Style::Chrome, History, (0, 0)),
        },
    };
    Look { plate, style, hero, tubes }
}

/// What is known from the running sound.
pub struct Live<'a> {
    pub past: &'a [f32],
    pub seen: [f32; 16],
    pub id: u64,
}

/// The front of an effect with everything on it. True if a change begins.
pub fn front(ui: &mut Ui, about: &About, values: &mut [f32], live: &Live<'_>, inside: impl FnOnce(&mut Ui, &Look, &mut [f32]) -> Option<bool>) -> bool {
    let look = look(about);
    let behind = ui.painter().add(Shape::Noop);
    let r = egui::Frame::new().inner_margin(egui::Margin { left: 14, right: 14, top: 8, bottom: 22 }).show(ui, |ui| {
        ui.set_width(width(about));
        ui.visuals_mut().override_text_color = Some(look.plate.ink);
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            ui.label(brand::heading(about.short, 17.0));
            ui.label(egui::RichText::new(about.kind.name().to_uppercase()).size(10.5).color(look.plate.accent));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(16.0);
                ui.label(brand::heading("MC1", 13.0).color(look.plate.accent));
            });
        });
        ui.add_space(4.0);
        if let Some(begins) = inside(ui, &look, values) { return begins }
        let mut begins = hero(ui, &look, about, values, live);
        let knobs: Vec<usize> = match look.hero {
            Hero::Slides(_) => Vec::new(),
            Hero::Floor => (1..about.params.len()).collect(),
            _ => (0..about.params.len()).collect(),
        };
        begins |= grid(ui, &look, about, &knobs, values);
        begins
    });
    let plate = controls::plate(ui.ctx(), r.response.rect, look.plate.face);
    ui.painter().set(behind, plate);
    r.inner
}

/// Knobs, switches and lists, in one or two rows.
fn grid(ui: &mut Ui, look: &Look, about: &About, which: &[usize], values: &mut [f32]) -> bool {
    let mut begins = false;
    if which.is_empty() { return false }
    let in_row = if which.len() <= 8 { which.len() } else { which.len().div_ceil(2) };
    let size = if which.len() <= 5 { 72.0 } else if which.len() <= 8 { 60.0 } else { 50.0 };
    for row in which.chunks(in_row) {
        begins |= controls_in_row(ui, look, about, row, values, size, WIDTH / in_row as f32);
    }
    begins
}

pub fn controls_in_row(ui: &mut Ui, look: &Look, about: &About, row: &[usize], values: &mut [f32], size: f32, each: f32) -> bool {
    let mut begins = false;
    ui.add_space(5.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for i in row {
            ui.allocate_ui(vec2(each, size + 38.0), |ui| {
                ui.set_width(each);
                ui.vertical_centered(|ui| begins |= control(ui, look, about, *i, values, size, about.params[*i].name));
            });
        }
    });
    begins
}

pub fn control(ui: &mut Ui, look: &Look, about: &About, i: usize, values: &mut [f32], size: f32, name: &str) -> bool {
    let (p, old) = (&about.params[i], values[i]);
    let shown = p.unit.show(old);
    let mut below = true;
    let begins = match p.unit {
        Unit::Choice(of) if of.len() == 2 => {
            ui.add_space(size * 0.1);
            if controls::switch(ui, old > 0.5, size * 0.8, name, &format!("{name}: {shown}\n{}", p.about)) { values[i] = 1.0 - old.round() }
            ui.add_space(size * 0.1);
            values[i] != old
        }
        Unit::Choice(of) => {
            ui.add_space(size * 0.5 - 13.0);
            let room = ui.available_width() - 8.0;
            let r = ui.scope(|ui| {
                ui.visuals_mut().override_text_color = None;
                egui::ComboBox::from_id_salt(("choice", i)).width(room).truncate().selected_text(egui::RichText::new(&shown).size(11.0)).show_ui(ui, |ui| {
                    for (n, text) in of.iter().enumerate() {
                        if ui.selectable_label(n as f32 == old.round(), *text).clicked() { values[i] = n as f32 }
                    }
                }).response
            }).inner;
            brand::name(ui, &r, name);
            r.on_hover_text(format!("{name}: {shown}\n{}", p.about));
            ui.add_space(size * 0.5 - 13.0);
            below = false;
            values[i] != old
        }
        _ => {
            let mut at = p.place(old);
            let t = controls::styled_knob(ui, &mut at, 0.0..=1.0, p.place(p.normal), size, (if look.plate.face == brand::SILVER.face { brand::GOLD } else { look.plate.accent }, look.style), name, &format!("{shown}\n{}", p.about));
            if t.changed { values[i] = if (at - p.place(p.normal)).abs() < 1e-5 { p.normal } else { p.value(at) } }
            t.begins
        }
    };
    ui.add(egui::Label::new(egui::RichText::new(name).size(10.5)).truncate());
    if below { ui.add(egui::Label::new(egui::RichText::new(shown).monospace().size(10.5).color(look.plate.accent)).truncate()); }
    begins
}

/// A picture that is only made again when a value changed.
fn kept<T: Send + Sync + 'static>(ui: &Ui, id: u64, what: &str, values: &[f32], make: impl FnOnce() -> T) -> Arc<T> {
    let key = egui::Id::unique(("picture", what, id));
    if let Some(old) = ui.data(|d| d.get_temp::<Arc<(Vec<f32>, Arc<T>)>>(key)).filter(|o| o.0 == values) { return old.1.clone() }
    let new = Arc::new(make());
    ui.data_mut(|d| d.insert_temp(key, Arc::new((values.to_vec(), new.clone()))));
    new
}

pub fn screen(ui: &mut Ui, size: egui::Vec2, tip: &str) -> (Rect, Painter) {
    let (rect, r) = ui.allocate_exact_size(size, Sense::hover());
    r.on_hover_text(tip);
    (rect, glass(ui, rect))
}

/// A dark window with a frame, and something to draw on it.
fn glass(ui: &Ui, rect: Rect) -> Painter {
    let p = ui.painter_at(rect);
    p.rect(rect, 6.0, brand::SCREEN, Stroke::new(1.5, Color32::BLACK), egui::StrokeKind::Inside);
    p
}

fn faint(c: Color32, much: f32) -> Color32 {
    c.gamma_multiply(much)
}
fn small() -> FontId {
    FontId::monospace(10.0)
}

fn hero(ui: &mut Ui, look: &Look, about: &About, values: &mut [f32], live: &Live<'_>) -> bool {
    let accent = if look.plate.face == brand::SILVER.face { brand::CYAN } else { look.plate.accent };
    let mut begins = false;
    match look.hero {
        Hero::Answer => {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let (n, heat) = look.tubes;
                answer(ui, about, values, live.id, accent, vec2(WIDTH - n as f32 * 78.0, HIGH));
                for _ in 0..n {
                    let (rect, r) = ui.allocate_exact_size(vec2(70.0, HIGH), Sense::hover());
                    r.on_hover_text(format!("Glows with {}", about.params[heat].name));
                    controls::tube(ui, rect, 0.25 + 0.75 * about.params[heat].place(values[heat]));
                }
            });
        }
        Hero::Slides(rows) => begins = slides(ui, look, about, values, live.id, rows),
        Hero::Press([threshold, ratio, knee], most) => {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let soft = about.params.get(knee).map_or(most, |p| p.place(values[knee]) * most);
                press(ui, values[threshold], values[ratio], soft, accent);
                history(ui, live.past, WIDTH - 160.0 - 200.0 - 16.0, accent);
                needle(ui, live.past.last().copied().unwrap_or(0.0));
            });
        }
        Hero::History => history(ui, live.past, WIDTH, accent),
        Hero::Room(decay) => room(ui, about, values, live.id, accent, &about.params[decay].unit.show(values[decay])),
        Hero::Floor => {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                begins = floor(ui, about, values, accent);
                answer(ui, about, values, live.id, accent, vec2(WIDTH - 348.0, HIGH));
            });
        }
        Hero::Keys => keys(ui, &live.seen, accent),
        Hero::Notes => notes(ui, &live.seen, accent),
        Hero::Echoes => echoes(ui, values, accent),
        Hero::Offset => offset(ui, values, accent),
        Hero::Wave => wave(ui, about, values, live.id, accent),
    }
    begins
}

/// How loud each frequency comes out.
fn answer(ui: &mut Ui, about: &About, values: &[f32], id: u64, accent: Color32, size: egui::Vec2) {
    const POINTS: usize = 140;
    let hertz = |i: usize| 20.0 * 1_000f32.powf(i as f32 / (POINTS - 1) as f32);
    let all = kept(ui, id, "answer", values, || mc1::answer(about, values, &(0..POINTS).map(hertz).collect::<Vec<_>>()));
    // The many echoes of a studio make a jagged line; what the ear hears is the mean.
    let all: Vec<[f32; 2]> = if about.kind != Kind::Studio { all.to_vec() } else {
        (0..all.len()).map(|i| { let near = &all[i.saturating_sub(5)..(i + 6).min(all.len())]; [0, 1].map(|s| near.iter().map(|v| v[s]).sum::<f32>() / near.len() as f32) }).collect()
    };
    let (rect, p) = screen(ui, size, "How loud each frequency comes out, measured on this effect with a quiet sound");
    let inner = rect.shrink2(vec2(14.0, 10.0));
    let x = |h: f32| inner.left() + (h / 20.0).ln() / 1_000f32.ln() * inner.width();
    let y = |db: f32| inner.center().y - (db / 24.0).clamp(-1.2, 1.2) * inner.height() * 0.5;
    let line = Stroke::new(1.0, faint(brand::ON_NAVY, 0.16));
    for (h, text) in [(50.0, "50"), (200.0, "200"), (1_000.0, "1k"), (5_000.0, "5k")] {
        p.vline(x(h), inner.y_range(), line);
        p.text(pos2(x(h) + 3.0, rect.bottom() - 3.0), Align2::LEFT_BOTTOM, text, small(), brand::ON_NAVY);
    }
    for db in [-12.0, 0.0, 12.0] {
        p.hline(inner.x_range(), y(db), line);
        p.text(pos2(rect.left() + 4.0, y(db) - 1.0), Align2::LEFT_BOTTOM, format!("{db:+.0}"), small(), brand::ON_NAVY);
    }
    let sides: &[(usize, Color32)] = if all.iter().any(|v| (v[0] - v[1]).abs() > 0.1) { &[(1, brand::BLUE), (0, accent)] } else { &[(0, accent)] };
    for (side, color) in sides {
        let points: Vec<Pos2> = all.iter().enumerate().map(|(i, v)| pos2(x(hertz(i)), y(v[*side]))).collect();
        for w in points.windows(2) {
            p.add(Shape::convex_polygon(vec![w[0], w[1], pos2(w[1].x, y(0.0)), pos2(w[0].x, y(0.0))], faint(*color, 0.18), Stroke::NONE));
        }
        p.add(Shape::line(points.clone(), Stroke::new(5.0, faint(*color, 0.25))));
        p.add(Shape::line(points, Stroke::new(2.0, *color)));
    }
    if let [_, _] = sides {
        p.text(rect.right_top() + vec2(-8.0, 6.0), Align2::RIGHT_TOP, "left", small(), accent);
        p.text(rect.right_top() + vec2(-8.0, 19.0), Align2::RIGHT_TOP, "right", small(), brand::BLUE);
    }
}

/// A slider for each band, below what they do together.
fn slides(ui: &mut Ui, look: &Look, about: &About, values: &mut [f32], id: u64, rows: usize) -> bool {
    answer(ui, about, values, id, look.plate.accent, vec2(WIDTH, if rows == 1 { HIGH } else { 110.0 }));
    let (mut begins, in_row) = (false, about.params.len() / rows);
    let (left, high) = (if rows == 1 { 0.0 } else { 22.0 }, if rows == 1 { 190.0 } else { 128.0 });
    let each = (WIDTH - left) / in_row as f32;
    for row in 0..rows {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if rows > 1 {
                let (rect, _) = ui.allocate_exact_size(vec2(left, high), Sense::hover());
                ui.painter().text(rect.center(), Align2::CENTER_CENTER, ["L", "R"][row.min(1)], FontId::proportional(18.0), look.plate.accent);
            }
            for i in row * in_row..(row + 1) * in_row {
                let prm = &about.params[i];
                ui.allocate_ui(vec2(each, high + 16.0), |ui| {
                    ui.set_width(each);
                    ui.vertical_centered(|ui| {
                        let shown = format!("{}\n{}", prm.unit.show(values[i]), prm.about);
                        let t = controls::slide(ui, &mut values[i], prm.low..=prm.high, prm.normal, vec2((each - 1.0).min(30.0), high), (&[12, 6, 0, -6, -12], faint(look.plate.ink, 0.35), look.plate.accent), prm.name, &shown);
                        begins |= t.begins;
                        let (rect, _) = ui.allocate_exact_size(vec2(each, 12.0), Sense::hover());
                        let text = prm.name.trim_start_matches("L ").trim_start_matches("R ").replace(" Hz", "").replace(" kHz", "k");
                        ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(if rows == 1 { 8.5 } else { 10.0 }), look.plate.ink);
                    });
                });
            }
        });
    }
    begins
}

/// What comes out of a compressor for what goes in.
fn press(ui: &mut Ui, threshold: f32, ratio: f32, knee: f32, accent: Color32) {
    let (rect, p) = screen(ui, vec2(200.0, HIGH), "What comes out, upwards, for what goes in, to the right");
    let at = |i: f32, o: f32| pos2(rect.left() + (i + 60.0) / 60.0 * rect.width(), rect.bottom() - (o + 60.0) / 60.0 * rect.height());
    let line = Stroke::new(1.0, faint(brand::ON_NAVY, 0.22));
    p.line_segment([at(-60.0, -60.0), at(0.0, 0.0)], line);
    p.vline(at(threshold, 0.0).x, rect.y_range(), line);
    let points: Vec<_> = (0..=120).map(|i| { let v = i as f32 * 0.5 - 60.0; at(v, v - mc1::reduction(v, threshold, ratio, knee.max(0.01))) }).collect();
    p.add(Shape::line(points.clone(), Stroke::new(5.0, faint(accent, 0.25))));
    p.add(Shape::line(points, Stroke::new(2.0, accent)));
}

/// How much it turned down lately.
pub fn history(ui: &mut Ui, past: &[f32], width: f32, accent: Color32) {
    let (rect, p) = screen(ui, vec2(width, HIGH), "How much it turned down in the last seconds");
    let y = |db: f32| rect.top() + 6.0 + (db / 24.0).clamp(0.0, 1.0) * (rect.height() - 12.0);
    for db in [6.0, 12.0, 18.0] {
        p.hline(rect.x_range(), y(db), Stroke::new(1.0, faint(brand::ON_NAVY, 0.16)));
        p.text(pos2(rect.left() + 4.0, y(db)), Align2::LEFT_BOTTOM, format!("-{db:.0}"), small(), brand::ON_NAVY);
    }
    let each = rect.width() / MOMENTS as f32;
    for (i, v) in past.iter().enumerate() {
        let x = rect.right() - (past.len() - i) as f32 * each;
        p.rect_filled(Rect::from_min_max(pos2(x, rect.top() + 4.0), pos2(x + each + 0.3, y(*v))), 0.0, faint(accent, 0.55));
    }
    let most = past.iter().rev().take(40).fold(0.0f32, |m, v| m.max(*v));
    p.text(rect.right_bottom() - vec2(10.0, 8.0), Align2::RIGHT_BOTTOM, if most < 0.05 { "0.0 dB".into() } else { format!("-{most:.1} dB") }, FontId::monospace(20.0), accent);
}

/// A needle that shows how much is turned down.
fn needle(ui: &mut Ui, now: f32) {
    let (rect, r) = ui.allocate_exact_size(vec2(160.0, HIGH), Sense::hover());
    let down = ui.ctx().animate_value_with_time(r.id.with("needle"), now.clamp(0.0, 20.0), 0.12);
    r.on_hover_text("How much it turns down right now, in decibels");
    let p = ui.painter_at(rect);
    p.rect(rect, 6.0, Color32::BLACK, Stroke::new(1.5, Color32::BLACK), egui::StrokeKind::Inside);
    let face = rect.shrink(6.0);
    p.rect_filled(face, 4.0, brand::PAPER);
    let foot = pos2(face.center().x, face.bottom() + 12.0);
    let long = face.height() - 6.0;
    // At rest it stands at the right, as on the devices.
    let way = |db: f32| { let a = 0.50 - db / 20.0 * 1.0; vec2(a.sin(), -a.cos()) };
    for db in [0.0, 3.0, 5.0, 7.0, 10.0, 15.0, 20.0] {
        let w = way(db);
        p.line_segment([foot + w * (long - 14.0), foot + w * (long - 6.0)], Stroke::new(1.5, brand::NEEDLE));
        p.text(foot + w * (long + 2.0), Align2::CENTER_CENTER, format!("{db:.0}"), FontId::proportional(9.5), brand::NEEDLE);
    }
    p.text(face.center() + vec2(0.0, 22.0), Align2::CENTER_CENTER, "GR dB", FontId::proportional(11.0), brand::NEEDLE);
    let w = way(down);
    p.line_segment([foot + vec2(2.0, 3.0), foot + w * (long - 8.0) + vec2(2.0, 3.0)], Stroke::new(2.0, faint(brand::NEEDLE, 0.25)));
    p.line_segment([foot, foot + w * (long - 8.0)], Stroke::new(1.8, brand::NEEDLE));
    p.circle_filled(pos2(foot.x, face.bottom()), 9.0, brand::NEEDLE);
    // Light on the glass.
    p.add(Shape::convex_polygon(vec![face.left_top(), face.left_top() + vec2(64.0, 0.0), face.left_bottom() + vec2(16.0, 0.0), face.left_bottom()], faint(brand::WHITE, 0.16), Stroke::NONE));
}

/// The echoes of a room going away into the distance, and how fast they fade.
fn room(ui: &mut Ui, about: &About, values: &[f32], id: u64, accent: Color32, decay: &str) {
    const PARTS: usize = 160;
    let all = kept(ui, id, "tail", values, || mc1::tail(about, values, PARTS));
    let (rect, p) = screen(ui, vec2(WIDTH, HIGH), "How the room sounds on after a click, measured on this effect");
    let (left, right) = rect.split_left_right_at_fraction(0.46);
    let p_left = p.with_clip_rect(left.shrink(2.0));
    let end = all.iter().rposition(|v| *v > -60.0).unwrap_or(1).clamp(10, PARTS);
    let size = vec2(left.width() * 0.56, left.height() * 0.66);
    let walls = |far: f32| { let s = 1.0 / (0.55 + far * 0.45); Rect::from_center_size(left.center() + vec2(0.0, 6.0 / (1.0 + far)), size * s) };
    for corner in [Rect::left_top, Rect::right_top, Rect::left_bottom, Rect::right_bottom] {
        p_left.line_segment([corner(&walls(0.0)), corner(&walls(22.0))], Stroke::new(1.0, faint(accent, 0.22)));
    }
    for n in (0..26).rev() {
        let level = all.get(n * end / 26).copied().unwrap_or(-90.0);
        let bright = ((level + 60.0) / 60.0).clamp(0.0, 1.0);
        let w = walls(n as f32 * 0.85);
        p_left.rect(w, 3.0, faint(accent, bright * 0.045), Stroke::new(0.8 + bright * 1.6, faint(accent, 0.06 + bright * 0.85)), egui::StrokeKind::Middle);
    }
    let inner = right.shrink2(vec2(16.0, 12.0));
    let y = |db: f32| inner.top() + (-db / 60.0).clamp(0.0, 1.0) * (inner.height() - 12.0);
    for db in [-20.0, -40.0, -60.0] {
        p.hline(inner.x_range(), y(db), Stroke::new(1.0, faint(brand::ON_NAVY, 0.16)));
        p.text(pos2(inner.left() - 12.0, y(db) - 1.0), Align2::LEFT_BOTTOM, format!("{db:.0}"), small(), brand::ON_NAVY);
    }
    let x = |n: usize| inner.left() + 14.0 + n as f32 / end as f32 * (inner.width() - 14.0);
    for n in 0..end.min(all.len()) {
        p.rect_filled(Rect::from_min_max(pos2(x(n), y(all[n])), pos2(x(n + 1) - 0.6, y(-60.0))), 0.0, faint(accent, 0.65));
    }
    p.text(pos2(inner.right(), rect.bottom() - 3.0), Align2::RIGHT_BOTTOM, format!("{:.1} s", end as f32 * 0.05), small(), brand::ON_NAVY);
    p.text(inner.right_top(), Align2::RIGHT_TOP, decay, FontId::monospace(20.0), accent);
}

/// A room seen from above its edge, with the places one can stand in. They can be clicked.
fn floor(ui: &mut Ui, about: &About, values: &mut [f32], accent: Color32) -> bool {
    let Unit::Choice(places) = about.params[0].unit else { return false };
    let (rect, p) = screen(ui, vec2(340.0, HIGH), about.params[0].about);
    let (top, bottom) = (rect.top() + 46.0, rect.bottom() - 10.0);
    // Across from -1 to 1, and from the back, 0, to the front, 1.
    let at = |x: f32, z: f32| pos2(rect.center().x + x * (82.0 + 72.0 * z), top + (bottom - top) * z.powf(1.3));
    let line = Stroke::new(1.0, faint(accent, 0.20));
    let wall = |x: f32| [at(x, 0.0), at(x, 0.0) - vec2(0.0, 36.0)];
    p.add(Shape::convex_polygon(vec![at(-1.0, 0.0), at(1.0, 0.0), at(1.0, 1.0), at(-1.0, 1.0)], faint(accent, 0.07), line));
    p.rect(Rect::from_min_max(wall(-1.0)[1], at(1.0, 0.0)), 0.0, faint(brand::BLUE, 0.08), line, egui::StrokeKind::Middle);
    for n in 1..8 { let x = n as f32 / 4.0 - 1.0; p.line_segment([at(x, 0.0), at(x, 1.0)], line); }
    for n in 1..5 { let z = n as f32 / 5.0; p.line_segment([at(-1.0, z), at(1.0, z)], line); }
    // Panels on the wall behind.
    for n in 0..6 {
        let x = at(-0.9 + n as f32 * 0.31, 0.0).x;
        p.rect_filled(Rect::from_min_max(pos2(x, top - 31.0), pos2(x + 19.0, top - 5.0)), 2.0, faint(accent, 0.12 + 0.05 * (n % 2) as f32));
    }
    let (old, count) = (values[0].round() as usize, places.len());
    for (n, name) in places.iter().enumerate() {
        let side = if count == 1 { 0.0 } else { (n as f32 / (count - 1) as f32 * 2.0 - 1.0) * 0.74 };
        let spot = at(side, if n % 2 == 0 { 0.38 } else { 0.80 });
        let r = ui.interact(Rect::from_center_size(spot - vec2(0.0, 8.0), vec2(40.0, 34.0)), ui.scope_id().with(("spot", n)), Sense::click());
        brand::name(ui, &r, name);
        let here = n == old;
        let color = if here { accent } else if r.hovered() { brand::WHITE } else { faint(brand::ON_NAVY, 0.55) };
        for s in [1.0, 0.6] { p.add(Shape::ellipse_stroke(spot, vec2(15.0, 6.0) * s, Stroke::new(1.5, color))); }
        if here { p.add(Shape::ellipse_filled(spot, vec2(22.0, 9.0), faint(accent, 0.25))); }
        // A microphone on its stand.
        p.line_segment([spot, spot - vec2(0.0, 15.0)], Stroke::new(1.5, color));
        p.rect_filled(Rect::from_center_size(spot - vec2(0.0, 20.0), vec2(6.0, 11.0)), 3.0, color);
        if r.on_hover_text(format!("Stand here: {name}")).clicked() { values[0] = n as f32 }
    }
    p.text(rect.right_top() + vec2(-8.0, 4.0), Align2::RIGHT_TOP, places.get(old).copied().unwrap_or_default(), FontId::proportional(12.0), accent);
    values[0].round() as usize != old
}

/// Which notes sound, and the key they make.
fn keys(ui: &mut Ui, seen: &[f32; 16], accent: Color32) {
    let (rect, p) = screen(ui, vec2(WIDTH, 190.0), "How strong each note is, and the key that fits them best");
    let most = seen[..12].iter().fold(1e-6f32, |m, v| m.max(*v));
    let heard = seen[13] > 0.0;
    let board = Rect::from_min_size(rect.min + vec2(14.0, 14.0), vec2(420.0, 162.0));
    piano(&p, board, 7, |note| if heard { (seen[note % 12] / most).powi(2) } else { 0.0 }, accent);
    let place = pos2((board.right() + rect.right()) * 0.5, rect.center().y);
    if !heard || seen[12] < 0.0 {
        p.text(place, Align2::CENTER_CENTER, "Press Play to\nfind the key", FontId::proportional(16.0), brand::ON_NAVY);
        return;
    }
    let key = seen[12] as usize;
    p.text(place - vec2(0.0, 30.0), Align2::CENTER_CENTER, NOTES[key % 12], FontId::proportional(52.0), accent);
    p.text(place + vec2(0.0, 18.0), Align2::CENTER_CENTER, if key < 12 { "major" } else { "minor" }, FontId::proportional(20.0), accent);
    p.text(place + vec2(0.0, 48.0), Align2::CENTER_CENTER, format!("{:.0}% sure", seen[13].clamp(0.0, 1.0) * 100.0), FontId::monospace(12.0), brand::ON_NAVY);
}

/// Keys from a C, lit as strongly as `lit` says.
fn piano(p: &Painter, rect: Rect, whites: usize, lit: impl Fn(usize) -> f32, accent: Color32) {
    const WHITE: [usize; 7] = [0, 2, 4, 5, 7, 9, 11];
    let wide = rect.width() / whites as f32;
    let mix = |from: Color32, by: f32| from.lerp_to_gamma(accent, by.clamp(0.0, 1.0));
    for n in 0..whites {
        let note = n / 7 * 12 + WHITE[n % 7];
        let key = Rect::from_min_size(rect.min + vec2(n as f32 * wide, 0.0), vec2(wide - 2.0, rect.height()));
        p.rect_filled(key, 3.0, mix(brand::BORDER, lit(note)));
        p.rect_filled(Rect::from_min_max(key.min, key.max - vec2(0.0, 7.0)), 3.0, mix(brand::LIGHT, lit(note)));
        if wide > 24.0 { p.text(key.center_bottom() - vec2(0.0, 12.0), Align2::CENTER_BOTTOM, NOTES[note % 12], FontId::proportional(11.0), brand::NAVY); }
    }
    for n in (0..whites).filter(|n| !matches!(n % 7, 2 | 6)) {
        let note = n / 7 * 12 + WHITE[n % 7] + 1;
        let key = Rect::from_min_size(rect.min + vec2((n as f32 + 0.68) * wide, 0.0), vec2(wide * 0.62, rect.height() * 0.60));
        p.rect_filled(key, 2.0, Color32::BLACK);
        p.rect_filled(Rect::from_min_max(key.min + vec2(1.5, 0.0), key.max - vec2(1.5, 6.0)), 2.0, mix(brand::NAVY, lit(note)));
    }
}

/// The note that is sung and the one it becomes.
fn notes(ui: &mut Ui, seen: &[f32; 16], accent: Color32) {
    let (rect, p) = screen(ui, vec2(WIDTH, 130.0), "The note that is sung, and the one it becomes");
    let board = Rect::from_min_size(rect.min + vec2(12.0, 12.0), vec2(470.0, 106.0));
    // Four octaves from the C below the lowest voices.
    const FIRST: i32 = 36;
    let (sung, now) = (seen[0], seen[1]);
    let to = if sung > 0.0 { now.round() as i32 - FIRST } else { -1 };
    piano(&p, board, 28, |n| f32::from(n as i32 == to), accent);
    let middle = (board.right() + rect.right()) * 0.5;
    if sung <= 0.0 {
        p.text(pos2(middle, rect.center().y), Align2::CENTER_CENTER, "No voice yet", FontId::proportional(15.0), brand::ON_NAVY);
        return;
    }
    let near = now.round() as i32;
    p.text(pos2(middle, rect.top() + 36.0), Align2::CENTER_CENTER, format!("{}{}", NOTES[near.rem_euclid(12) as usize], near / 12 - 1), FontId::proportional(36.0), accent);
    // How far it is off, before and after.
    let bar = Rect::from_center_size(pos2(middle, rect.top() + 78.0), vec2(140.0, 6.0));
    p.rect_filled(bar, 3.0, faint(brand::ON_NAVY, 0.25));
    p.vline(middle, bar.expand(6.0).y_range(), Stroke::new(1.0, brand::ON_NAVY));
    for (v, color) in [(sung, brand::ON_NAVY), (now, accent)] {
        p.circle_filled(pos2(middle + (v - near as f32).clamp(-1.0, 1.0) * 70.0, bar.center().y), 5.0, color);
    }
    p.text(pos2(middle, rect.top() + 104.0), Align2::CENTER_CENTER, format!("sung {:+.0}, now {:+.0} cents", (sung - near as f32) * 100.0, (now - near as f32) * 100.0), small(), brand::ON_NAVY);
}

/// When the voices and echoes of the delay come, how loud and how high.
fn echoes(ui: &mut Ui, v: &[f32], accent: Color32) {
    let (rect, p) = screen(ui, vec2(WIDTH, HIGH), "When each voice and echo comes, and how loud it is");
    let inner = rect.shrink2(vec2(18.0, 14.0));
    let x = |ms: f32| inner.left() + ms / 3_000.0 * inner.width();
    let base = inner.bottom() - 10.0;
    for n in 0..=6 {
        let ms = n as f32 * 500.0;
        p.vline(x(ms), inner.y_range(), Stroke::new(1.0, faint(brand::ON_NAVY, 0.14)));
        p.text(pos2(x(ms), rect.bottom() - 3.0), Align2::CENTER_BOTTOM, format!("{:.1} s", ms / 1_000.0), small(), brand::ON_NAVY);
    }
    let bar = |ms: f32, loud: f32, color: Color32| {
        if ms <= 3_000.0 && loud > 0.01 {
            let top = base - loud.sqrt() * (inner.height() - 30.0);
            p.rect_filled(Rect::from_min_max(pos2(x(ms) - 3.0, top), pos2(x(ms) + 3.0, base)), 2.0, faint(color, 0.35 + 0.65 * loud.min(1.0)));
        }
    };
    bar(0.0, 1.0, brand::ON_NAVY);
    let mut wave = vec![(0.0f32, 1.0f32)];
    for _ in 0..3 {
        // Every echo goes in again and comes back at the time of each tap.
        wave = wave.iter().flat_map(|(ms, loud)| [4, 5, 6, 7].map(|t| (ms + v[t], loud * 0.4))).collect();
        wave.iter().for_each(|(ms, loud)| bar(*ms, *loud, accent));
        wave.iter_mut().for_each(|w| w.1 *= v[8] * 0.01);
    }
    for (n, name) in ["1", "2"].iter().enumerate() {
        let at = pos2(x(v[n + 2]) + 14.0 + n as f32 * 22.0, inner.center().y - v[n] / 12.0 * inner.height() * 0.32 - 4.0);
        p.circle(at, 9.0, brand::BLUE, Stroke::new(1.5, brand::WHITE));
        p.text(at, Align2::CENTER_CENTER, *name, FontId::proportional(11.0), brand::NAVY);
    }
    p.text(inner.right_top(), Align2::RIGHT_TOP, format!("1: {:+.1} st   2: {:+.1} st", v[0], v[1]), FontId::monospace(12.0), accent);
}

/// Picture and sound below each other.
fn offset(ui: &mut Ui, v: &[f32], accent: Color32) {
    let (rect, p) = screen(ui, vec2(WIDTH, HIGH), "Where the sound is, compared with the picture");
    let middle = rect.center().x;
    let moves = v[0].round() > 0.5;
    let ms = if moves { v[2] } else { v[1] };
    p.text(pos2(rect.left() + 10.0, rect.top() + 42.0), Align2::LEFT_CENTER, "Picture", FontId::proportional(12.0), brand::ON_NAVY);
    p.text(pos2(rect.left() + 10.0, rect.top() + 94.0), Align2::LEFT_CENTER, "Sound", FontId::proportional(12.0), accent);
    let clipped = p.with_clip_rect(Rect::from_min_max(pos2(rect.left() + 64.0, rect.top()), rect.max));
    for n in -6..=6 {
        let x = middle + n as f32 * 44.0;
        clipped.rect(Rect::from_min_size(pos2(x - 20.0, rect.top() + 24.0), vec2(40.0, 34.0)), 3.0, faint(brand::ON_NAVY, 0.16), Stroke::new(1.0, faint(brand::ON_NAVY, 0.45)), egui::StrokeKind::Inside);
    }
    let shift = |x: f32| (if moves { ms * ((x - middle) / 300.0 + 1.0) * 2.0 } else { ms * 0.5 }).clamp(-260.0, 260.0);
    let tall = |x: f32| 3.0 + 17.0 * ((x * 0.071).sin() * (x * 0.023).cos()).abs();
    for n in -150..150 {
        let x = n as f32 * 4.0;
        clipped.vline(middle + x + shift(middle + x), rect.top() + 94.0 - tall(x)..=rect.top() + 94.0 + tall(x), Stroke::new(2.0, faint(accent, 0.8)));
    }
    clipped.vline(middle, rect.top() + 12.0..=rect.top() + 120.0, Stroke::new(1.5, brand::WHITE));
    let text = if moves { format!("{ms:+.1} ms every minute") } else { format!("{ms:+.1} ms") };
    p.text(pos2(middle, rect.bottom() - 8.0), Align2::CENTER_BOTTOM, text, FontId::monospace(17.0), accent);
}

/// A deep tone going in and what comes out.
fn wave(ui: &mut Ui, about: &About, values: &[f32], id: u64, accent: Color32) {
    let all = kept(ui, id, "wave", values, || mc1::wave(about, values, 60.0));
    let (rect, p) = screen(ui, vec2(WIDTH, HIGH), "A tone of 60 Hz going in, and what comes out with what was added, measured on this effect");
    let inner = rect.shrink2(vec2(8.0, 14.0));
    p.hline(inner.x_range(), inner.center().y, Stroke::new(1.0, faint(brand::ON_NAVY, 0.2)));
    let count = all.len().max(2);
    for (n, color, wide) in [(0, faint(brand::ON_NAVY, 0.55), 1.3), (1, accent, 2.4)] {
        let points: Vec<Pos2> = all.iter().enumerate().map(|(i, f)| pos2(inner.left() + i as f32 / (count - 1) as f32 * inner.width(), inner.center().y - (f[n] * 1.1).clamp(-1.0, 1.0) * inner.height() * 0.5)).collect();
        p.add(Shape::line(points, Stroke::new(wide, color)));
    }
    p.text(rect.left_top() + vec2(8.0, 5.0), Align2::LEFT_TOP, "in", small(), brand::ON_NAVY);
    p.text(rect.left_top() + vec2(28.0, 5.0), Align2::LEFT_TOP, "out", small(), accent);
}


/// The list of presets. True if one was chosen.
pub fn presets(ui: &mut Ui, about: &About, values: &mut Vec<f32>) -> bool {
    let normal = about.complete(&[]);
    let is = (0..about.presets.len()).find(|n| about.preset(*n) == *values).map_or(if *values == normal { NORMAL } else { "Your own" }, |n| about.presets[n].0);
    let mut begins = false;
    let r = egui::ComboBox::from_id_salt("preset").width(150.0).selected_text(is).show_ui(ui, |ui| {
        if (0..about.presets.len()).all(|n| about.preset(n) != normal) && ui.selectable_label(is == NORMAL, NORMAL).clicked() {
            (*values, begins) = (normal.clone(), true);
        }
        for (n, p) in about.presets.iter().enumerate() {
            if ui.selectable_label(p.0 == is, p.0).clicked() {
                (*values, begins) = (about.preset(n), true);
            }
        }
    });
    brand::name(ui, &r.response, "Preset");
    r.response.on_hover_text("Settings to start from");
    begins
}

/// The whole front of any effect. `band` is the one chosen in the equalizer. True if a change begins.
pub fn effect(ui: &mut Ui, about: &About, values: &mut [f32], live: &Live<'_>, band: &mut usize) -> bool {
    front(ui, about, values, live, |ui, look, values| match about.id {
        "mc1.eq.parametric10" => Some(equalizer(ui, look, about, values, band)),
        "mc1.guitar.smith" => Some(crate::smith::front(ui, look, about, values, live, band)),
        "mc1.dynamics.compressor" => {
            ui.horizontal(|ui| {
                curve(ui, values, look.plate.accent);
                history(ui, live.past, WIDTH - 200.0 - 8.0, look.plate.accent);
            });
            Some(controls_in_row(ui, look, about, &[0, 1, 2, 3, 4, 5, 6, 7, 8], values, 56.0, WIDTH / 9.0))
        }
        _ => None,
    })
}

const HIGHEST: f32 = 24.0;

/// Drag the dots, or turn the knobs below.
fn equalizer(ui: &mut Ui, look: &Look, about: &About, values: &mut [f32], chosen: &mut usize) -> bool {
    let (rect, p) = screen(ui, vec2(WIDTH, 200.0), "What the ten bands do together");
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
        pos2(x(hertz), y(mc1::response(values, hertz, 48_000.0).clamp(-30.0, 30.0)))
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
    begins |= controls_in_row(ui, look, about, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9], values, 46.0, WIDTH / 10.0);
    if let Some(b) = (0..BANDS).find(|b| turned[*b] != values[*b]) { *chosen = b }
    let b = *chosen;
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.label(brand::heading(&format!("Band {}", b + 1), 15.0));
        let kind = match b { 0 => "changes everything below", 9 => "changes everything above", _ => "changes what is around it" };
        ui.label(egui::RichText::new(kind).color(look.plate.ink));
        for (i, name) in [(b + BANDS, "Frequency"), (b + 2 * BANDS, "Width")] {
            ui.allocate_ui(vec2(96.0, 88.0), |ui| ui.vertical_centered(|ui| begins |= control(ui, look, about, i, values, 46.0, name)));
        }
    });
    begins
}

/// What comes out of a compressor for what goes in.
fn curve(ui: &mut Ui, v: &[f32], accent: egui::Color32) {
    let (rect, p) = screen(ui, vec2(200.0, 160.0), "What comes out, upwards, for what goes in, to the right");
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
    p.add(egui::Shape::line(points, Stroke::new(2.5, accent)));
}
