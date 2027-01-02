// SPDX-License-Identifier: GPL-3.0-or-later
//! The piano roll: the notes of a clip. From Mcaster1MovieMate.

use dawcast_core::{Clip, Instrument, Note, SHORT};
use eframe::egui::{self, Align, Align2, CursorIcon, FontId, Key, Layout, Modifiers, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use crate::app::App;
use crate::brand;
use crate::mixer::Ask;

const KEYS: f32 = 58.0;
const RULER: f32 = 24.0;
const LOUD: f32 = 64.0;
const ROW: f32 = 15.0;
const GRIP: f32 = 6.0;
/// Lines of the grid in parts of a beat.
const STEPS: [(f64, &str); 7] = [(1.0, "1 beat"), (0.5, "1/2 beat"), (0.25, "1/4 beat"), (0.125, "1/8 beat"), (1.0 / 3.0, "1/3 beat"), (1.0 / 6.0, "1/6 beat"), (4.0, "4 beats")];

#[derive(Clone, Copy, Default, PartialEq)]
enum Drag {
    #[default]
    None,
    /// The chosen notes, held here: beat and key.
    Move(f64, f32),
    /// Their ends, from this beat on.
    Length(f64),
    /// A frame around notes, from here.
    Frame(Pos2),
    Loud,
    Seek,
}

pub struct Roll {
    pub clip: u64,
    /// Numbers of the chosen notes.
    pub chosen: Vec<usize>,
    drag: Drag,
    /// The notes as they were before a drag.
    before: Vec<Note>,
    changed: bool,
    /// The first beat in sight, and how wide a beat is; without a width everything fits.
    start: f64,
    wide: Option<f32>,
    /// The key at the top edge, once it is known.
    top: Option<f32>,
    step: usize,
    /// Of the note that was changed last; new ones get the same.
    velocity: u8,
    /// Where things are, so tests can point at them.
    pub drawn: Option<(Rect, f32, f32)>,
}

fn key_name(key: u8) -> String {
    const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    format!("{}{}", NAMES[usize::from(key) % 12], i32::from(key) / 12 - 1)
}

fn drum_name(key: u8) -> Option<&'static str> {
    Some(match key {
        36 => "Kick", 37 => "Rim", 38 => "Snare", 39 => "Clap", 41 => "Tom 1", 42 => "Hat", 43 => "Tom 2", 44 => "Pedal", 45 => "Tom 3",
        46 => "Open hat", 47 => "Tom 4", 48 => "Tom 5", 49 => "Crash", 50 => "Tom 6", 51 => "Ride",
        _ => return None,
    })
}

fn black(key: u8) -> bool {
    [1, 3, 6, 8, 10].contains(&(key % 12))
}

impl App {
    pub fn open_roll(&mut self, clip: u64) {
        if self.recorder.busy() { return self.say("Stop the recording first") }
        self.chosen = Some(clip);
        let (step, velocity) = self.roll.as_ref().map_or((2, 96), |r| (r.step, r.velocity));
        self.roll = Some(Roll { clip, chosen: Vec::new(), drag: Drag::None, before: Vec::new(), changed: false, start: 0.0, wide: None, top: None, step, velocity, drawn: None });
    }

    pub fn close_roll(&mut self) {
        if self.hands.from.is_some() { self.stop() }
        self.roll = None;
    }

    /// One step of undo.
    fn change_notes(&mut self, f: impl FnOnce(&mut Vec<Note>)) {
        let Some(id) = self.roll.as_ref().map(|r| r.clip) else { return };
        self.remember();
        if let Some(n) = self.project.clip_mut(id).and_then(|c| c.notes.as_mut()) { f(n) }
        self.changed();
    }

    /// The chosen notes, or all of them.
    fn change_each(&mut self, mut f: impl FnMut(&mut Note)) {
        let chosen = self.roll.as_ref().map(|r| r.chosen.clone()).unwrap_or_default();
        self.change_notes(|n| n.iter_mut().enumerate().filter(|(i, _)| chosen.is_empty() || chosen.contains(i)).for_each(|(_, n)| f(n)));
    }

    /// Moves notes by semitones, if all of them stay on the keyboard.
    fn transpose(&mut self, by: i16) {
        let Some(r) = &self.roll else { return };
        let Some(notes) = self.clip(r.clip).and_then(|c| c.notes.as_ref()) else { return };
        let fits = notes.iter().enumerate().filter(|(i, _)| r.chosen.is_empty() || r.chosen.contains(i)).all(|(_, n)| (0..=127).contains(&(i16::from(n.key) + by)));
        if fits { self.change_each(|n| n.key = (i16::from(n.key) + by) as u8) }
    }

    fn delete_notes(&mut self) {
        let gone = self.roll.as_mut().map(|r| std::mem::take(&mut r.chosen)).unwrap_or_default();
        if gone.is_empty() { return }
        self.change_notes(|n| { let mut i = 0; n.retain(|_| (!gone.contains(&i), i += 1).0); });
    }

    fn copy_notes(&mut self, ctx: &egui::Context) {
        let Some(r) = &self.roll else { return };
        let Some(notes) = self.clip(r.clip).and_then(|c| c.notes.as_ref()) else { return };
        let all: Vec<Note> = r.chosen.iter().filter_map(|i| notes.get(*i)).copied().collect();
        if all.is_empty() { return }
        ctx.copy_text(format!("{} notes", all.len()));
        self.copied = all;
    }

    /// From the playhead on, or from the beginning of the pattern.
    fn paste_notes(&mut self) {
        let Some((c, step)) = self.roll.as_ref().and_then(|r| Some((self.clip(r.clip)?.clone(), STEPS[r.step].0))).filter(|_| !self.copied.is_empty()) else { return };
        let (at, times) = (self.playhead(), self.project.times());
        let place = if (c.start..c.end()).contains(&at) { c.beat_in(&times, at as f64) } else { 0.0 };
        let first = self.copied.iter().map(|n| n.at).fold(f64::MAX, f64::min);
        // Notes keep their places between the lines.
        let by = ((place - first) / step).round() * step;
        let beats = f64::from(c.repeat.unwrap_or(1));
        let new: Vec<Note> = self.copied.iter().map(|n| Note { at: n.at + by, ..*n }).filter(|n| (0.0..beats).contains(&n.at)).collect();
        if new.is_empty() { return self.say("There is no room for these notes here") }
        let count = c.notes.as_ref().map_or(0, Vec::len);
        if let Some(r) = &mut self.roll { r.chosen = (count..count + new.len()).collect() }
        self.change_notes(|n| n.extend(new));
    }
}

/// Keys that work while notes are open. True if the others don't.
pub fn keys(app: &mut App, ctx: &egui::Context) {
    use Modifiers as M;
    let pressed = |m: M, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
    if pressed(M::NONE, Key::Delete) || pressed(M::NONE, Key::Backspace) { app.delete_notes() }
    if pressed(M::COMMAND, Key::A) && let Some(r) = &app.roll {
        let n = app.clip(r.clip).and_then(|c| c.notes.as_ref()).map_or(0, Vec::len);
        if let Some(r) = &mut app.roll { r.chosen = (0..n).collect() }
    }
    for (k, by) in [(Key::ArrowUp, 1), (Key::ArrowDown, -1)] {
        if pressed(M::SHIFT, k) { app.transpose(by * 12) }
        if pressed(M::NONE, k) { app.transpose(by) }
    }
    let (copy, cut, paste) = ctx.input(|i| (i.events.contains(&egui::Event::Copy), i.events.contains(&egui::Event::Cut), i.events.iter().any(|e| matches!(e, egui::Event::Paste(_)))));
    if copy || cut { app.copy_notes(ctx) }
    if cut { app.delete_notes() }
    if paste { app.paste_notes() }
    if pressed(M::NONE, Key::Escape) { app.close_roll() }
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let found = app.roll.as_ref().and_then(|r| {
        let t = app.project.tracks.iter().find(|t| t.clips.iter().any(|c| c.id == r.clip && c.notes.is_some()))?;
        Some((t.id, app.clip(r.clip)?.clone()))
    });
    let Some((track, clip)) = found else { return app.close_roll() };
    // Undo can take notes away.
    let count = clip.notes.as_ref().map_or(0, Vec::len);
    if let Some(r) = &mut app.roll { r.chosen.retain(|i| *i < count) }
    egui::Frame::new().fill(brand::LIGHT).inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| tools(app, ui, track, &clip));
    if app.roll.is_some() { grid(app, ui, track) }
}

fn tools(app: &mut App, ui: &mut Ui, track: u64, clip: &Clip) {
    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
    let Some(t) = app.project.tracks.iter().find(|t| t.id == track).cloned() else { return };
    let size = |w: f32| vec2(w, 28.0);
    let button = |ui: &mut Ui, text: &str, tip: &str| ui.add(egui::Button::new(text).min_size(size(0.0))).on_hover_text(tip).clicked();
    ui.horizontal(|ui| {
        if ui.add(egui::Button::new(brand::heading("Back to tracks", 13.0).color(brand::WHITE)).fill(brand::CORP_BLUE).min_size(size(118.0))).on_hover_text("Close the notes (Escape)").clicked() { app.close_roll() }
        let now = t.instrument.unwrap_or_default();
        let list = egui::ComboBox::from_id_salt("instrument").width(150.0).truncate().selected_text(t.player.as_ref().map_or(now.name(), |p| p.name.as_str())).show_ui(ui, |ui| {
            for i in Instrument::ALL {
                if ui.selectable_label(t.player.is_none() && i == now, i.name()).clicked() {
                    app.choose_player(track, None);
                    app.project.tracks.iter_mut().filter(|t| t.id == track).for_each(|t| t.instrument = Some(i));
                    app.changed();
                }
            }
            ui.separator();
            if ui.selectable_label(t.player.is_some(), "A plugin...").on_hover_text("Any instrument that is installed on this computer").clicked() {
                (app.mixer.picking, app.mixer.players) = (Some(track), true);
            }
        });
        brand::name(ui, &list.response, "Instrument");
        list.response.on_hover_text("What plays these notes: a built-in instrument, or a plugin");
        if let Some(p) = &t.player {
            let ready = app.status(p) == dawcast_host::Status::Ready;
            if ui.add_enabled(ready, egui::Button::new("Open instrument").min_size(size(0.0))).on_hover_text("Show the window of the plugin").on_disabled_hover_text("It isn't ready").clicked() { app.carry_out(Ask::Open(p.id)) }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if button(ui, "Remove track", "Take this track and all its notes out of the song") {
                app.remember();
                app.project.remove_track(track);
                app.after_history();
                app.close_roll();
            }
            if button(ui, "Save MIDI", "All notes of the song as a MIDI file, for other programs") { app.save_midi() }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(egui::Label::new(brand::heading(&t.name, 15.0)).truncate()));
        });
    });
    ui.horizontal(|ui| {
        let mut beats = clip.repeat.unwrap_or(4);
        let unit = if beats == 1 { " beat" } else { " beats" };
        let r = ui.add_sized(size(104.0), egui::DragValue::new(&mut beats).range(1..=512).speed(0.05).suffix(unit));
        brand::name(ui, &r, "Pattern length");
        let r = r.on_hover_text("How long the pattern is before it repeats. Drag the end of the clip on its track to repeat it.");
        if r.drag_started() || r.gained_focus() { app.remember() }
        if r.changed() {
            app.project.set_pattern(clip.id, beats);
            app.changed();
        }
        let mut step = app.roll.as_ref().map_or(2, |r| r.step);
        let list = egui::ComboBox::from_id_salt("step").width(92.0).selected_text(STEPS[step].1).show_ui(ui, |ui| STEPS.iter().enumerate().for_each(|(n, s)| { ui.selectable_value(&mut step, n, s.1); }));
        brand::name(ui, &list.response, "Note grid");
        list.response.on_hover_text("Notes are caught by these lines. Hold Alt to move freely.");
        if let Some(r) = &mut app.roll { r.step = step }
        if button(ui, "To the grid", "Move the chosen notes, or all of them, to the nearest lines") {
            let (step, last) = (STEPS[step].0, f64::from(beats));
            app.change_each(|n| {
                n.at = (n.at / step).round() * step;
                // The line at the end is the first one of the next round.
                if n.at >= last - 1e-9 { n.at = 0.0 }
            });
        }
        if button(ui, "Octave down", "Move the chosen notes, or all of them, down by an octave (Shift+Down)") { app.transpose(-12) }
        if button(ui, "Octave up", "Move the chosen notes, or all of them, up by an octave (Shift+Up)") { app.transpose(12) }
        let on = app.hands.from.is_some();
        let b = egui::Button::new(brand::heading(if on { "Stop" } else { "Record keys" }, 13.0).color(brand::WHITE)).fill(brand::RED).min_size(size(98.0));
        if ui.add(b).on_hover_text("Record a MIDI keyboard into these notes, from the playhead on, after a bar of counting (R)").clicked() { app.record() }
        let names = app.hands.keys.names();
        let text = if names.is_empty() { "No keyboard".into() } else { names.join(", ") };
        ui.add(egui::Label::new(egui::RichText::new(text).color(brand::MUTED)).truncate()).on_hover_text("MIDI keyboards that are connected. They play this instrument.");
    });
}

fn grid(app: &mut App, ui: &mut Ui, track: u64) {
    let (all, response) = ui.allocate_exact_size(ui.available_size().max(vec2(160.0, 160.0)), Sense::click_and_drag());
    brand::name(ui, &response, "Notes of the clip");
    let grid = Rect::from_min_max(all.min + vec2(KEYS, RULER), all.max - vec2(0.0, LOUD));
    let loud = Rect::from_min_max(pos2(grid.left(), grid.bottom() + 3.0), all.max);
    let Some(mut r) = app.roll.take() else { return };
    let Some(clip) = app.clip(r.clip).cloned() else { return };
    let drums = app.project.tracks.iter().any(|t| t.id == track && t.instrument == Some(Instrument::Drums) && t.player.is_none());
    let beats = f64::from(clip.repeat.unwrap_or(1));
    let times = app.project.times();
    let (rows, fit) = (grid.height() / ROW, grid.width() / beats as f32);
    if r.top.is_none() {
        let keys = || clip.notes.iter().flatten().map(|n| f32::from(n.key));
        let (low, high) = (keys().fold(128.0, f32::min), keys().fold(0.0, f32::max) + 1.0);
        r.top = Some(if low < high { ((low + high + rows) / 2.0).round() } else if drums { 35.0 + rows } else { 60.0 + rows / 2.0 });
        // A few bars are enough to begin with.
        if beats > 32.0 { r.wide = Some(grid.width() / 16.0) }
    }
    // Looking around.
    let mut moved = false;
    if let Some(p) = response.hover_pos() {
        let (zoom, scroll) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta()));
        let wide = r.wide.unwrap_or(fit);
        moved = zoom != 1.0 || scroll.x != 0.0;
        if zoom != 1.0 {
            let under = r.start + f64::from((p.x - grid.left()) / wide);
            let new = (wide * zoom).clamp(fit, fit.max(700.0));
            r.wide = Some(new);
            r.start = under - f64::from((p.x - grid.left()) / new);
        }
        r.start -= f64::from(scroll.x / wide);
        r.top = r.top.map(|t| t + scroll.y / ROW);
    }
    r.wide = r.wide.filter(|w| *w > fit);
    let wide = r.wide.unwrap_or(fit);
    let now = app.playhead();
    let head = (clip.start..clip.end()).contains(&now).then(|| clip.beat_in(&times, now as f64));
    if let Some(h) = head.filter(|_| app.plays()) {
        let seen = f64::from(grid.width() / wide);
        if let Some(by) = app.turn_page(ui, moved, (h - r.start) / seen, seen) { r.start += by }
    }
    r.start = r.start.clamp(0.0, (beats - f64::from(grid.width() / wide)).max(0.0));
    let top = r.top.unwrap_or(84.0).clamp(rows.min(128.0), 128.0);
    (r.top, r.drawn) = (Some(top), Some((grid, wide, top)));
    let start = r.start;
    let view = View { grid, loud, wide, top, start };
    app.roll = Some(r);
    hand(app, ui, &response, &clip, &view);
    let Some(clip) = app.clip(clip.id).cloned() else { return };
    let Some(r) = &app.roll else { return };
    let notes = clip.notes.as_deref().unwrap_or_default();

    let x = |b: f64| view.x(b);
    let paint = ui.painter_at(all);
    paint.rect_filled(all, 0.0, brand::WHITE);
    let (over, side) = (paint.with_clip_rect(grid), paint.with_clip_rect(Rect::from_x_y_ranges(all.left()..=grid.left(), grid.y_range())));
    for k in ((top - rows).floor().max(0.0) as u8)..=(top.ceil().min(127.0) as u8) {
        let row = Rect::from_min_size(pos2(grid.left(), view.y(f32::from(k))), vec2(grid.width(), ROW));
        if black(k) { over.rect_filled(row, 0.0, brand::ACCENT_BG); }
        let head = Rect::from_x_y_ranges(all.left()..=grid.left() - 2.0, row.y_range());
        side.rect_filled(head, 0.0, if black(k) { brand::NAVY } else { brand::WHITE });
        side.hline(head.x_range(), head.bottom(), Stroke::new(0.5, brand::BORDER));
        let words = if drums { drum_name(k).map(str::to_owned) } else { (k % 12 == 0).then(|| key_name(k)) };
        if let Some(w) = words { side.text(pos2(head.right() - 4.0, head.center().y), Align2::RIGHT_CENTER, w, FontId::proportional(11.0), if black(k) { brand::WHITE } else { brand::TEXT }); }
        if k % 12 == 0 { over.hline(row.x_range(), row.bottom(), Stroke::new(1.0, brand::BORDER)); }
    }
    paint.rect_filled(Rect::from_min_max(all.min, pos2(all.right(), grid.top())), 0.0, brand::NAVY);
    let ruler = paint.with_clip_rect(Rect::from_min_max(pos2(grid.left(), all.top()), all.max));
    let (bar, step) = (f64::from(times.at(clip.start as f64).tempo.beats.max(1)), STEPS[r.step].0);
    let end = (start + f64::from(grid.width() / wide)).min(beats);
    for (gap, color) in [(step, brand::ACCENT_BG), (1.0, brand::BORDER), (bar, brand::MUTED)] {
        if gap as f32 * wide < 5.0 { continue }
        for n in (start / gap).floor() as i64..=(end / gap + 1e-6).floor() as i64 {
            let at = n as f64 * gap;
            over.vline(x(at), grid.y_range(), Stroke::new(1.0, color));
            if gap == bar && at < beats - 1e-6 { ruler.text(pos2(x(at) + 5.0, all.top() + RULER / 2.0), Align2::LEFT_CENTER, n + 1, FontId::monospace(11.5), brand::ON_NAVY); }
        }
    }
    let low = paint.with_clip_rect(loud);
    low.rect_filled(loud, 0.0, brand::ACCENT_BG);
    paint.text(pos2(grid.left() - 6.0, loud.center().y), Align2::RIGHT_CENTER, "Loudness", FontId::proportional(11.0), brand::MUTED);
    for chosen in [false, true] {
        for (_, n) in notes.iter().enumerate().filter(|(i, _)| r.chosen.contains(i) == chosen) {
            // Beyond the end of the pattern a note isn't played.
            let heard = if n.at < beats - 1e-9 { 1.0 } else { 0.25 };
            let color = if chosen { brand::GOLD } else { brand::BLUE.gamma_multiply(0.45 + 0.55 * f32::from(n.velocity) / 127.0) }.gamma_multiply(heard);
            let place = view.place(n).shrink2(vec2(0.0, 0.5));
            over.rect(place, 2.0, color, Stroke::new(1.0, brand::NAVY), StrokeKind::Inside);
            if place.width() > 30.0 && !drums { over.text(place.left_center() + vec2(4.0, 0.0), Align2::LEFT_CENTER, key_name(n.key), FontId::proportional(10.5), brand::NAVY); }
            let (at, high) = (x(n.at) + 2.0, view.high(n.velocity));
            let color = if chosen { brand::GOLD } else { brand::BLUE };
            low.vline(at, high..=loud.bottom(), Stroke::new(2.5, color));
            low.circle(pos2(at, high), 3.5, color, Stroke::new(1.0, brand::NAVY));
        }
    }
    if notes.is_empty() { over.text(grid.center(), Align2::CENTER_CENTER, "Double-click to add a note, or press Record keys and play", FontId::proportional(15.0), brand::MUTED); }
    if let (Drag::Frame(from), Some(p)) = (r.drag, response.interact_pointer_pos()) {
        over.rect(Rect::from_two_pos(from, p), 0.0, brand::GOLD.gamma_multiply(0.2), Stroke::new(1.0, brand::GOLD), StrokeKind::Inside);
    }
    if let Some(h) = head.map(x).filter(|h| grid.x_range().contains(*h)) { crate::timeline::playhead(&ruler, h, all.y_range(), grid.top()) }
}

struct View {
    grid: Rect,
    loud: Rect,
    wide: f32,
    top: f32,
    start: f64,
}

impl View {
    fn x(&self, beat: f64) -> f32 {
        self.grid.left() + ((beat - self.start) * f64::from(self.wide)) as f32
    }

    fn y(&self, key: f32) -> f32 {
        self.grid.top() + (self.top - key - 1.0) * ROW
    }

    fn high(&self, velocity: u8) -> f32 {
        self.loud.bottom() - (self.loud.height() - 8.0) * f32::from(velocity) / 127.0
    }

    fn beat(&self, p: Pos2) -> f64 {
        self.start + f64::from((p.x - self.grid.left()) / self.wide)
    }

    fn key(&self, p: Pos2) -> f32 {
        self.top - (p.y - self.grid.top()) / ROW
    }

    fn place(&self, n: &Note) -> Rect {
        let (a, y) = (self.x(n.at), self.y(f32::from(n.key)));
        Rect::from_min_max(pos2(a, y), pos2(self.x(n.at + n.length).max(a + 3.0), y + ROW))
    }
}

/// Everything the pointer does.
fn hand(app: &mut App, ui: &Ui, response: &egui::Response, clip: &Clip, v: &View) {
    let Some(mut r) = app.roll.take() else { return };
    let after = work(app, ui, response, clip, v, &mut r);
    app.roll = Some(r);
    match after {
        Some(Do::Notes(new)) => {
            if let Some(c) = app.project.clip_mut(clip.id) { c.notes = Some(new) }
            app.changed();
        }
        Some(Do::Seek(to, done)) => app.seek(to, done),
        None => {}
    }
}

enum Do {
    Notes(Vec<Note>),
    Seek(u64, bool),
}

fn work(app: &mut App, ui: &Ui, response: &egui::Response, clip: &Clip, v: &View, r: &mut Roll) -> Option<Do> {
    let notes = clip.notes.as_deref().unwrap_or_default();
    let (step, last) = (STEPS[r.step].0, f64::from(clip.repeat.unwrap_or(1)));
    let (free, more) = ui.input(|i| (i.modifiers.alt, i.modifiers.shift || i.modifiers.command));
    let line = |b: f64| if free { b } else { (b / step).round() * step };
    // The last one drawn is on top.
    let note_at = |p: Pos2| (0..notes.len()).rev().find(|i| v.grid.contains(p) && v.place(&notes[*i]).expand2(vec2(1.0, 0.0)).contains(p));
    let at_end = |i: usize, p: Pos2| { let n = v.place(&notes[i]); p.x > n.right() - GRIP.min(n.width() / 3.0) };
    if let Some(p) = response.hover_pos() && let Some(i) = note_at(p) {
        ui.ctx().set_cursor_icon(if at_end(i, p) { CursorIcon::ResizeHorizontal } else { CursorIcon::Grab });
    }
    let Some(p) = response.interact_pointer_pos() else {
        if !ui.input(|i| i.pointer.any_down()) { r.drag = Drag::None }
        return None;
    };
    // The keys at the side can be played, also by sliding over them.
    let side = |p: Pos2| p.x < v.grid.left() && v.grid.y_range().contains(p.y);
    if response.is_pointer_button_down_on() {
        if ui.input(|i| i.pointer.press_origin()).is_some_and(side) {
            if side(p) { app.try_key(v.key(p).clamp(0.0, 127.0) as u8, r.velocity) }
            return None;
        }
        if ui.input(|i| i.pointer.any_pressed()) && let Some(i) = note_at(p) { app.try_key(notes[i].key, notes[i].velocity) }
    }
    if side(p) { return None }
    if response.double_clicked() && v.grid.contains(p) {
        let mut new = notes.to_vec();
        match note_at(p) {
            Some(i) => {
                new.remove(i);
                r.chosen.clear();
            }
            None => {
                let at = if free { v.beat(p) } else { (v.beat(p) / step + 1e-6).floor() * step };
                if at >= last - 1e-9 { return None }
                let n = Note { at, length: step.min(last), key: v.key(p).clamp(0.0, 127.0) as u8, velocity: r.velocity };
                app.try_key(n.key, n.velocity);
                r.chosen = vec![new.len()];
                new.push(n);
            }
        }
        app.remember();
        return Some(Do::Notes(new));
    }
    let times = app.project.times();
    let seek = |p: Pos2, done: bool| Do::Seek(clip.frame_of(&times, v.beat(p).clamp(0.0, last - 1e-6), app.playhead() as f64).clamp(clip.start as f64, clip.end() as f64).round() as u64, done);
    if response.clicked() {
        if p.y < v.grid.top() { return Some(seek(p, true)) }
        match note_at(p) {
            Some(i) if more => match r.chosen.iter().position(|c| *c == i) {
                Some(at) => { r.chosen.remove(at); }
                None => r.chosen.push(i),
            },
            Some(i) => (r.chosen, r.velocity) = (vec![i], notes[i].velocity),
            None => r.chosen.clear(),
        }
    }
    if response.drag_started() {
        let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(p);
        (r.before, r.changed) = (notes.to_vec(), false);
        r.drag = if origin.y < v.grid.top() {
            Drag::Seek
        } else if v.loud.contains(origin) {
            let near = |i: &usize| (v.x(notes[*i].at) + 2.0 - origin.x).abs();
            // Of a chord, the chosen notes come first.
            let hit = (0..notes.len()).filter(|i| near(i) < 8.0).min_by(|a, b| r.chosen.contains(b).cmp(&r.chosen.contains(a)).then(near(a).total_cmp(&near(b))));
            if let Some(i) = hit && !r.chosen.contains(&i) { r.chosen = vec![i] }
            if hit.is_some() { Drag::Loud } else { Drag::None }
        } else if let Some(i) = note_at(origin) {
            if !r.chosen.contains(&i) { r.chosen = vec![i] }
            // The note that is held leads the others.
            r.chosen.sort_by_key(|c| *c != i);
            if at_end(i, origin) { Drag::Length(v.beat(origin)) } else { Drag::Move(v.beat(origin), v.key(origin)) }
        } else if v.grid.contains(origin) {
            Drag::Frame(origin)
        } else {
            Drag::None
        };
    }
    if r.drag == Drag::Seek && (response.dragged() || response.drag_stopped()) { return Some(seek(p, response.drag_stopped())) }
    if !response.dragged() { return None }
    let mut new = r.before.clone();
    let first = r.chosen.first().and_then(|i| r.before.get(*i)).copied();
    let held = || r.chosen.iter().filter_map(|i| r.before.get(*i));
    match r.drag {
        Drag::Frame(from) => {
            let frame = Rect::from_two_pos(from, p);
            r.chosen = (0..notes.len()).filter(|i| v.place(&notes[*i]).intersects(frame)).collect();
            return None;
        }
        Drag::Move(b, k) => {
            let (first, moved) = (first?, v.beat(p) - b);
            // A small wobble leaves the time alone.
            let by = if moved.abs() * f64::from(v.wide) < 4.0 { 0.0 } else { line(first.at + moved) - first.at };
            let (low, high) = held().fold((f64::MAX, f64::MIN), |(a, b), n| (a.min(n.at), b.max(n.at)));
            let by = by.max(-low).min((last - SHORT - high).max(-low));
            let keys = (v.key(p).floor() - k.floor()) as i32;
            let (low, high) = held().fold((127, 0), |(a, b), n| (a.min(i32::from(n.key)), b.max(i32::from(n.key))));
            let keys = keys.clamp(-low, 127 - high);
            for i in &r.chosen { if let Some(n) = new.get_mut(*i) { (n.at, n.key) = (n.at + by, (i32::from(n.key) + keys) as u8) } }
            if keys != 0 { app.try_key((i32::from(first.key) + keys) as u8, first.velocity) }
        }
        Drag::Length(b) => {
            let first = first?;
            let end = first.at + first.length;
            let by = line(end + v.beat(p) - b).max(first.at + if free { SHORT } else { step }) - end;
            for i in &r.chosen { if let Some(n) = new.get_mut(*i) { n.length = (n.length + by).max(SHORT) } }
        }
        Drag::Loud => {
            let to = egui::remap_clamp(p.y, v.loud.bottom()..=v.loud.top() + 8.0, 1.0..=127.0);
            let top = held().map(|n| n.velocity).max()?;
            // The loudest follows the pointer; the others keep their share.
            for i in &r.chosen { if let Some(n) = new.get_mut(*i) { n.velocity = (f32::from(n.velocity) * to / f32::from(top)).round().clamp(1.0, 127.0) as u8 } }
            r.velocity = to.round() as u8;
        }
        Drag::None | Drag::Seek => return None,
    }
    if new == notes { return None }
    if !std::mem::replace(&mut r.changed, true) { app.remember() }
    Some(Do::Notes(new))
}

/// The notes of a clip on its track, small.
pub fn small(painter: &egui::Painter, app: &App, c: &Clip, rect: Rect, seen: Rect, heard: bool) {
    let notes = c.notes.as_deref().unwrap_or_default();
    let (Some(low), Some(high)) = (notes.iter().map(|n| n.key).min(), notes.iter().map(|n| n.key).max()) else {
        painter.text(seen.center(), Align2::CENTER_CENTER, "Double-click to add notes", FontId::proportional(11.5), brand::MUTED);
        return;
    };
    let inner = rect.shrink2(vec2(0.0, 6.0)).with_min_y(rect.top() + 20.0);
    // A single note is no thicker than one of an octave.
    let one = inner.height() / f32::from((high - low + 1).max(12));
    let middle = (f32::from(high) + f32::from(low) + 1.0) / 2.0;
    let point = f64::from(app.zoom) / f64::from(app.project.rate);
    let x = |f: f64| rect.left() + ((f - c.start as f64) * point) as f32;
    let frame = |x: f32| c.start as f64 + f64::from(x - rect.left()) / point;
    for s in c.sounding(&app.project.times(), frame(seen.left()), frame(seen.right())) {
        let y = inner.center().y + (middle - f32::from(s.key) - 1.0) * one;
        let r = Rect::from_min_max(pos2(x(s.from), y), pos2((x(s.to) - 1.0).max(x(s.from) + 1.5), y + one.max(1.5)));
        painter.rect_filled(r, 0.0, if heard { brand::CORP_BLUE.gamma_multiply(0.45 + 0.55 * f32::from(s.velocity) / 127.0) } else { brand::BORDER });
    }
}
