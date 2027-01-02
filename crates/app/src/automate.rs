// SPDX-License-Identifier: GPL-3.0-or-later
//! Lines that faders, knobs and effects follow: drawn below the tracks, or written by moving something while it plays.

use std::collections::HashMap;

use dawcast_core::{Control, Lane, MASTER, PluginFormat, Point, Project, thin};
use eframe::egui::{self, Align, Align2, FontId, Layout, Rect, Sense, Stroke, Ui, pos2, vec2};

use crate::app::App;
use crate::brand;

pub const LANE: f32 = 78.0;
/// Of a bus or the master, which have no clips.
pub const SLIM: f32 = 30.0;

/// A hand on a control while the song plays.
struct Pass {
    control: Control,
    moves: Vec<Point>,
    still: f32,
}

#[derive(Default)]
pub struct Automation {
    /// Moves are written down while the song plays.
    pub writing: bool,
    /// What is shown below a track, a bus or the master.
    pub shown: HashMap<u64, Control>,
    /// Several at once: the dot of an equalizer moves two.
    passes: Vec<Pass>,
    /// Lines as they were before a hand moved all of them, and how far they are now.
    shifted: Vec<(Lane, f32)>,
    /// The point being dragged.
    dragged: Option<usize>,
}

/// What a line's height means.
pub struct Scale {
    pub name: String,
    pub low: f32,
    pub high: f32,
    unit: Option<&'static mc1::Param>,
}

impl Scale {
    pub fn show(&self, control: Control, v: f32) -> String {
        match (control, self.unit) {
            (Control::Volume(_) | Control::Send(..), _) => if v <= -60.0 { "off".into() } else { format!("{v:+.1} dB") },
            (Control::Pan(_), _) => side(v),
            (_, Some(p)) => p.unit.show(p.value(v)),
            (..) => format!("{:.0}%", v * 100.0),
        }
    }
}

pub fn side(pan: f32) -> String {
    match pan {
        p if p.abs() < 0.01 => "center".into(),
        p if p < 0.0 => format!("{:.0}% left", -p * 100.0),
        p => format!("{:.0}% right", p * 100.0),
    }
}

impl App {
    pub fn scale(&self, c: Control) -> Option<Scale> {
        let plain = |name: &str, low, high| Some(Scale { name: name.into(), low, high, unit: None });
        match c {
            Control::Volume(_) => plain("Volume", -60.0, 12.0),
            Control::Pan(_) => plain("Pan", -1.0, 1.0),
            Control::Send(_, b) => plain(&format!("To {}", self.project.buses.iter().find(|x| x.id == b)?.name), -60.0, 12.0),
            Control::Param(id, n) => {
                let i = self.project.inserts().find(|i| i.id == id)?;
                if let Some(a) = mc1::find(&i.plugin) {
                    let p = a.params.get(n as usize)?;
                    return Some(Scale { name: format!("{}: {}", a.short, p.name), low: 0.0, high: 1.0, unit: Some(p) });
                }
                let name = self.running(id).and_then(|r| r.parameters().iter().find(|p| p.id == n).map(|p| p.name.clone()));
                plain(&format!("{}: {}", i.name, name.unwrap_or_else(|| format!("number {n}"))), 0.0, 1.0)
            }
        }
    }

    /// Where a control stands without a line.
    pub fn still(&self, c: Control) -> f32 {
        let (p, track) = (&self.project, |id: u64| self.project.tracks.iter().find(|t| t.id == id));
        let bus = |id: u64| p.buses.iter().find(|b| b.id == id);
        match c {
            Control::Volume(MASTER) => p.master_gain,
            Control::Volume(id) => track(id).map(|t| t.gain).or_else(|| bus(id).map(|b| b.gain)).unwrap_or(0.0),
            Control::Pan(id) => track(id).map(|t| t.pan).or_else(|| bus(id).map(|b| b.pan)).unwrap_or(0.0),
            Control::Send(t, b) => track(t).and_then(|t| t.sends.iter().find(|s| s.bus == b)).map_or(-60.0, |s| s.gain),
            Control::Param(id, n) => {
                let insert = p.inserts().find(|i| i.id == id);
                let ours = insert.and_then(|i| mc1::find(&i.plugin).map(|a| (a, a.complete(&i.values()))));
                if let Some((a, values)) = ours {
                    return a.params.get(n as usize).zip(values.get(n as usize)).map_or(0.0, |(p, v)| p.place(*v));
                }
                self.running(id).and_then(|r| r.parameters().iter().find(|p| p.id == n).map(|p| p.start)).unwrap_or(0.0)
            }
        }
    }

    fn set_still(&mut self, c: Control, v: f32) {
        let p = &mut self.project;
        match c {
            Control::Volume(MASTER) => p.master_gain = v,
            Control::Volume(id) => {
                p.tracks.iter_mut().filter(|t| t.id == id).for_each(|t| t.gain = v);
                p.buses.iter_mut().filter(|b| b.id == id).for_each(|b| b.gain = v);
            }
            Control::Pan(id) => {
                p.tracks.iter_mut().filter(|t| t.id == id).for_each(|t| t.pan = v);
                p.buses.iter_mut().filter(|b| b.id == id).for_each(|b| b.pan = v);
            }
            Control::Send(t, bus) => if let Some(t) = p.tracks.iter_mut().find(|x| x.id == t) {
                // A send with a line stays, also where it is off.
                match t.sends.iter().position(|s| s.bus == bus) {
                    Some(i) if v <= -60.0 => { t.sends.remove(i); }
                    Some(i) => t.sends[i].gain = v,
                    None => t.sends.push(dawcast_core::Send { bus, gain: v }),
                }
            },
            Control::Param(id, n) => if let Some(i) = p.inserts_mut().find(|i| i.id == id) && let Some(a) = mc1::find(&i.plugin) {
                let mut values = a.complete(&i.values());
                if let (Some(x), Some(p)) = (values.get_mut(n as usize), a.params.get(n as usize)) { *x = p.value(v) }
                i.set_values(&values);
            },
        }
    }

    /// Where a control stands now, with its line and the hand on it.
    pub fn now(&self, c: Control) -> f32 {
        if let Some(p) = self.automation.passes.iter().find(|p| p.control == c) {
            return p.moves.last().map_or(p.still, |m| m.value);
        }
        self.project.lane(c).map_or_else(|| self.still(c), |l| l.value(self.playhead()))
    }

    pub fn moves(&self, c: Control) -> bool {
        self.project.lane(c).is_some()
    }

    pub fn writes(&self) -> bool {
        self.automation.writing && self.plays()
    }

    /// A hand moved a control from one place to another. It is written down, or moves the whole line, or just stays.
    pub fn steer(&mut self, c: Control, from: f32, to: f32) {
        if self.writes() {
            let (at, still) = (self.playhead(), self.still(c));
            let passes = &mut self.automation.passes;
            match passes.iter_mut().find(|p| p.control == c) {
                Some(p) => p.moves.push(Point { at: at.max(p.moves.last().map_or(0, |m| m.at)), value: to }),
                None => passes.push(Pass { control: c, moves: vec![Point { at, value: from }, Point { at, value: to }], still }),
            }
        } else if let Some(now) = self.project.lane(c).cloned() {
            let Some(s) = self.scale(c) else { return };
            let shifted = &mut self.automation.shifted;
            let n = shifted.iter().position(|(l, _)| l.control == c).unwrap_or_else(|| {
                shifted.push((now, 0.0));
                shifted.len() - 1
            });
            shifted[n].1 += to - from;
            let (old, by) = &shifted[n];
            if let Some(l) = self.project.lane_mut(c) {
                l.points.iter_mut().zip(&old.points).for_each(|(p, o)| p.value = (o.value + by).clamp(s.low, s.high));
            }
        } else {
            self.set_still(c, to);
        }
        self.changed();
    }

    /// The hand is gone: what it did becomes part of the lines.
    fn let_go(&mut self) {
        for pass in std::mem::take(&mut self.automation.passes) { self.write_down(pass) }
    }

    fn write_down(&mut self, mut pass: Pass) {
        let Some(last) = pass.moves.last().copied() else { return };
        pass.moves.push(Point { at: self.playhead().max(last.at), value: last.value });
        // Where several are at one place, the last one counts.
        let mut moves: Vec<Point> = Vec::new();
        for m in pass.moves {
            if moves.last().is_some_and(|l| l.at == m.at) { moves.pop(); }
            moves.push(m);
        }
        let near = self.scale(pass.control).map_or(0.0, |s| (s.high - s.low) / 400.0);
        open_send(&mut self.project, pass.control);
        self.project.write_moves(pass.control, &thin(&moves, near), pass.still);
        self.changed();
    }

    /// Once in every picture.
    pub fn watch_hands(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.pointer.any_down()) {
            self.let_go();
            self.automation.shifted.clear();
            self.automation.dragged = None;
        }
    }

    /// What is heard while a hand is on something: that, instead of its line.
    pub fn under_hand(&self, p: &mut Project) {
        for pass in &self.automation.passes {
            let Some(last) = pass.moves.last() else { continue };
            p.clear_lane(pass.control);
            p.put_point(pass.control, 0, last.value);
            open_send(p, pass.control);
        }
    }

    pub fn write_button(&mut self, ui: &mut Ui, size: egui::Vec2) {
        let on = self.automation.writing;
        let text = brand::heading(if on { "Writing moves" } else { "Write moves" }, 12.0).color(if on { brand::WHITE } else { brand::TEXT });
        let b = egui::Button::new(text).fill(if on { brand::RED } else { brand::ACCENT_BG });
        let tip = "While this is on and the song plays, every fader and knob you move is written down and moves by itself from then on (W)";
        if ui.add_sized(size, b).on_hover_text(tip).clicked() { self.automation.writing = !on }
    }

    /// Opens or closes the line below a strip.
    pub fn lane_button(&mut self, ui: &mut Ui, strip: u64, name: &str) {
        let open = self.automation.shown.contains_key(&strip);
        let any = self.project.automation.iter().any(|l| self.belongs(l.control, strip));
        let text = brand::heading("A", 11.5).color(if open { brand::WHITE } else if any { brand::CORP_BLUE } else { brand::TEXT });
        let b = egui::Button::new(text).fill(if open { brand::CORP_BLUE } else { brand::ACCENT_BG });
        let r = ui.add_sized([26.0, 21.0], b).on_hover_text("Automation: a line that a fader, a knob or an effect follows along the song");
        brand::name(ui, &r, &format!("Automation of {name}"));
        if r.clicked() {
            if open { self.automation.shown.remove(&strip); } else {
                let first = self.project.automation.iter().map(|l| l.control).find(|c| self.belongs(*c, strip));
                self.automation.shown.insert(strip, first.unwrap_or(Control::Volume(strip)));
            }
        }
    }

    /// Opens the line of a control below its strip.
    pub fn show_line(&mut self, c: Control) {
        let p = &self.project;
        let all = p.tracks.iter().map(|t| t.id).chain(p.buses.iter().map(|b| b.id)).chain([MASTER]);
        if let Some(s) = all.into_iter().find(|s| self.belongs(c, *s)) { self.automation.shown.insert(s, c); }
    }

    fn belongs(&self, c: Control, strip: u64) -> bool {
        match c {
            Control::Volume(s) | Control::Pan(s) | Control::Send(s, _) => s == strip,
            Control::Param(id, _) => self.project.chain(strip).is_some_and(|c| c.iter().any(|i| i.id == id)),
        }
    }

    /// Everything of a strip that can move.
    fn choose(&self, ui: &mut Ui, strip: u64) -> Option<Control> {
        let mut to = None;
        let mut entry = |ui: &mut Ui, c: Control, name: &str| {
            let text = if self.moves(c) { brand::heading(name, 12.5).color(brand::CORP_BLUE) } else { egui::RichText::new(name) };
            if ui.button(text).clicked() {
                to = Some(c);
                ui.close();
            }
        };
        entry(ui, Control::Volume(strip), "Volume");
        if strip != MASTER { entry(ui, Control::Pan(strip), "Pan") }
        if self.project.tracks.iter().any(|t| t.id == strip) {
            for b in &self.project.buses { entry(ui, Control::Send(strip, b.id), &format!("To {}", b.name)) }
        }
        for i in self.project.chain(strip).into_iter().flatten() {
            let all: Vec<(u32, String)> = match (mc1::find(&i.plugin), self.running(i.id)) {
                (Some(a), _) => a.params.iter().enumerate().map(|(n, p)| (n as u32, p.name.into())).collect(),
                (None, Some(r)) => r.parameters().iter().map(|p| (p.id, p.name.clone())).collect(),
                _ => Vec::new(),
            };
            let name = mc1::find(&i.plugin).map_or(i.name.as_str(), |a| a.short);
            ui.menu_button(name, |ui| {
                if all.is_empty() { ui.label("It has nothing that can move"); }
                egui::ScrollArea::vertical().max_height(330.0).show(ui, |ui| {
                    all.iter().for_each(|(n, name)| entry(ui, Control::Param(i.id, *n), name));
                });
            });
        }
        to
    }
}

/// How places in the song and on the screen belong together.
pub struct Time<'a> {
    pub x: &'a dyn Fn(u64) -> f32,
    pub frame: &'a dyn Fn(f32) -> u64,
}

/// The line of a strip, below it.
pub fn lane(app: &mut App, ui: &mut Ui, strip: u64, name: &str, rect: Rect, header: f32, time: &Time) {
    let Some(mut control) = app.automation.shown.get(&strip).copied() else { return };
    if app.scale(control).is_none() { control = Control::Volume(strip) }
    let Some(scale) = app.scale(control) else { return };
    let (left, area) = (Rect::from_min_size(rect.min, vec2(header, rect.height())), Rect::from_min_max(rect.min + vec2(header, 0.0), rect.max));
    ui.painter().rect_filled(left, 0.0, brand::ACCENT_BG);
    ui.painter().vline(left.left() + 2.0, left.y_range(), Stroke::new(4.0, brand::CYAN));
    let before = app.project.clone();
    let mut side = ui.new_child(egui::UiBuilder::new().id_salt(("lane", strip)).max_rect(left.shrink2(vec2(12.0, 7.0))).layout(Layout::top_down(Align::Min)));
    let mut clear = false;
    side.horizontal(|ui| {
        let m = ui.add_sized([150.0, 24.0], |ui: &mut Ui| {
            let m = ui.menu_button(egui::RichText::new(&scale.name).size(12.5), |ui| app.choose(ui, strip));
            if let Some(to) = m.inner.flatten() { app.automation.shown.insert(strip, to); }
            m.response
        });
        brand::name(ui, &m, &format!("What moves on {name}"));
        m.on_hover_text("Choose what this line moves");
        let b = ui.add_enabled(app.moves(control), egui::Button::new("Clear").min_size(vec2(0.0, 22.0)));
        brand::name(ui, &b, &format!("Clear the line of {name}"));
        clear = b.on_hover_text("Take the whole line away").clicked();
    });
    let now = app.now(control);
    side.label(egui::RichText::new(scale.show(control, now)).monospace().size(12.0)).on_hover_text("Where it is at the playhead");
    if clear {
        // It stays where it is now.
        app.project.clear_lane(control);
        if let Control::Param(id, _) = control && app.project.inserts().any(|i| i.id == id && i.format != PluginFormat::Mc1) {} else { app.set_still(control, now) }
        app.history.remember(before);
        return app.changed();
    }

    let painter = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
    painter.rect_filled(area, 0.0, brand::LIGHT);
    let inner = area.shrink2(vec2(0.0, 9.0));
    let y = |v: f32| inner.bottom() - (v - scale.low) / (scale.high - scale.low) * inner.height();
    let value = |y: f32| (scale.low + (inner.bottom() - y) / inner.height() * (scale.high - scale.low)).clamp(scale.low, scale.high);
    if let Control::Volume(_) | Control::Send(..) | Control::Pan(_) = control {
        painter.hline(area.x_range(), y(0.0), Stroke::new(1.0, brand::BORDER));
    }
    let back = ui.interact(area.intersect(ui.clip_rect()), ui.scope_id().with(("line", strip)), Sense::click());
    brand::name(ui, &back, &format!("Line of {name}"));
    let mut again = false;
    if back.clicked() && let Some(p) = back.interact_pointer_pos() {
        open_send(&mut app.project, control);
        app.project.put_point(control, (time.frame)(p.x), value(p.y));
        app.history.remember(before.clone());
        again = true;
    }
    let points = app.project.lane(control).map_or_else(Vec::new, |l| l.points.clone());
    let color = brand::CORP_BLUE;
    match (points.first(), points.last()) {
        (Some(a), Some(b)) => {
            let mut all = vec![pos2(area.left(), y(a.value))];
            all.extend(points.iter().map(|p| pos2((time.x)(p.at), y(p.value))));
            all.push(pos2(area.right().max((time.x)(b.at)), y(b.value)));
            all[0].x = all[0].x.min(all[1].x);
            painter.add(egui::Shape::line(all, Stroke::new(2.0, color)));
        }
        _ => {
            let still = y(app.still(control));
            painter.add(egui::Shape::dashed_line(&[pos2(area.left(), still), pos2(area.right(), still)], Stroke::new(1.5, color.gamma_multiply(0.6)), 6.0, 5.0));
            painter.text(area.left_center() + vec2(16.0, if still > area.center().y { -14.0 } else { 14.0 }), Align2::LEFT_CENTER, "Click to set a point", FontId::proportional(11.5), brand::MUTED);
        }
    }
    let mut gone = None;
    for (i, p) in points.iter().enumerate() {
        let at = pos2((time.x)(p.at), y(p.value));
        if !area.expand(8.0).contains(at) { continue }
        let held = app.automation.dragged == Some(i);
        let r = ui.interact(Rect::from_center_size(at, vec2(15.0, 15.0)).intersect(area), ui.scope_id().with(("point", strip, i)), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::Grab);
        brand::name(ui, &r, &format!("Point {} of {name}", i + 1));
        if r.drag_started() {
            app.automation.dragged = Some(i);
            app.history.remember(before.clone());
        }
        if r.double_clicked() || r.secondary_clicked() { gone = Some(i) }
        if r.dragged() && let Some(to) = r.interact_pointer_pos() {
            // Between its neighbors, so that the order stays.
            let low = i.checked_sub(1).map_or(0, |n| points[n].at + 1);
            let high = points.get(i + 1).map_or(u64::MAX, |n| n.at - 1);
            if let Some(x) = app.project.lane_mut(control).and_then(|l| l.points.get_mut(i)) {
                *x = Point { at: (time.frame)(to.x).clamp(low, high.max(low)), value: value(to.y) };
            }
            again = true;
        }
        painter.circle(at, if r.hovered() || held { 6.0 } else { 4.5 }, if held { brand::GOLD } else { brand::WHITE }, Stroke::new(1.8, color));
        if r.hovered() || held {
            let text = scale.show(control, p.value);
            let left = at.x > area.right() - 80.0;
            painter.text(at + vec2(if left { -10.0 } else { 10.0 }, if at.y < area.center().y { 11.0 } else { -11.0 }), if left { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER }, text, FontId::monospace(11.5), brand::TEXT);
        }
        r.on_hover_text("Drag to move it. Double click to take it away.");
    }
    if let Some(i) = gone {
        app.project.remove_point(control, i);
        app.history.remember(before);
        again = true;
    }
    back.on_hover_cursor(egui::CursorIcon::Crosshair);
    if again { app.changed() }
}

/// A line can only move a send that is there.
fn open_send(p: &mut Project, c: Control) {
    if let Control::Send(t, bus) = c && let Some(t) = p.tracks.iter_mut().find(|x| x.id == t) && t.sends.iter().all(|s| s.bus != bus) {
        t.sends.push(dawcast_core::Send { bus, gain: -60.0 });
    }
}
