// SPDX-License-Identifier: GPL-3.0-or-later
//! The wave editor: one clip, as large as the window, down to single samples.

use dawcast_core::{Change, Clip, Mark, Piece, RATE, SHORTEST};
use dawcast_engine::{PEAK, Sound, room};
use eframe::egui::{self, Align, Align2, FontId, Key, Layout, Pos2, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use crate::app::App;
use crate::batch::Batch;
use crate::{brand, spectrum, timeline};

const RULER: f32 = 28.0;
const EDGE: f32 = 10.0;
/// The row with the flags of marks.
const FLAGS: f32 = 20.0;

/// All frames here are counted from the beginning of the clip.
pub struct Wave {
    pub clip: u64,
    pub zoom: f32,
    pub scroll: f64,
    pub fit: bool,
    pub chosen: Option<(u64, u64)>,
    /// The side of the selection that stays while the other is dragged.
    anchor: u64,
    /// Show frequencies instead of the wave, and the ones that are selected, in hertz.
    pub spectral: bool,
    pub band: Option<(f32, f32)>,
    /// The mark that was clicked, and whether its name was changed since.
    pub mark: Option<usize>,
    renamed: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Tool { Copy, Cut, Paste, Delete, Keep, Silence, Normalize, Quieter, Louder, Reverse, FadeIn, FadeOut, Center, Zero, Mark, Measure }

impl Tool {
    const ALL: [(Self, &str, &str); 16] = [
        (Self::Cut, "Cut", "Take the selection out and keep it for Paste (Cmd+X)"),
        (Self::Copy, "Copy", "Keep the selection for Paste (Cmd+C)"),
        (Self::Paste, "Paste", "Put in what was copied, at the playhead or in place of the selection (Cmd+V)"),
        (Self::Delete, "Delete", "Take the selection out; what follows closes the gap (Delete)"),
        (Self::Keep, "Keep only", "Cut off everything outside the selection. It stays at its place in the project."),
        (Self::Silence, "Silence", "Make the selection silent, without changing its length"),
        (Self::Normalize, "Normalize", "As loud as possible: the highest peak goes to -1 dB. Without a selection, the whole clip."),
        (Self::Quieter, "-3 dB", "Quieter. Without a selection, the whole clip."),
        (Self::Louder, "+3 dB", "Louder. Without a selection, the whole clip."),
        (Self::FadeIn, "Fade in", "From silence to full volume over the selection"),
        (Self::FadeOut, "Fade out", "From full volume to silence over the selection"),
        (Self::Reverse, "Reverse", "Play it backwards. Without a selection, the whole clip."),
        (Self::Center, "Center", "Remove a constant offset (DC), which some sound cards add. Without a selection, the whole clip."),
        (Self::Zero, "To zero", "Move both ends of the selection to where the wave crosses zero, so that cuts don't click (Z)"),
        (Self::Mark, "Mark", "Set a mark at the playhead, or make the selection a region (M)"),
        (Self::Measure, "Measure", "Loudness and true peak of the selection or the whole clip, shown at the bottom"),
    ];

    /// The others work on the whole clip when nothing is selected.
    fn needs_selection(self) -> bool {
        matches!(self, Self::Copy | Self::Cut | Self::Delete | Self::Keep | Self::Silence | Self::FadeIn | Self::FadeOut | Self::Zero)
    }
}

impl Tool {
    /// What can be done to only some frequencies.
    fn takes_band(self) -> bool {
        matches!(self, Self::Silence | Self::Quieter | Self::Louder | Self::Mark)
    }
}

/// The closest frame at which both sides together cross zero, within 20 ms.
fn zero(sound: &Sound, at: u64) -> u64 {
    let mid = |i: u64| sound.frames.get(i as usize).map_or(0.0, |f| f[0] + f[1]);
    let crosses = |i: &u64| mid(*i) == 0.0 || *i > 0 && (mid(*i) > 0.0) != (mid(*i - 1) > 0.0);
    (0..u64::from(RATE) / 50).flat_map(|d| [at.saturating_sub(d), at + d]).find(|i| *i <= sound.frames.len() as u64 && crosses(i)).unwrap_or(at)
}

impl App {
    pub fn open_wave(&mut self, clip: u64) {
        if self.recorder.busy() {
            return self.say("Stop the recording first");
        }
        if self.clip(clip).is_some_and(|c| c.notes.is_some()) { return self.open_roll(clip) }
        if self.clip(clip).is_some_and(|c| c.repeat.is_some() || c.source.cents() != 0) {
            return self.say("This clip follows the tempo or has another pitch. Turn Loop off and set Pitch to 0 to edit its wave.");
        }
        if self.clip(clip).is_some() {
            self.stop();
            self.chosen = Some(clip);
            self.wave = Some(Wave { clip, zoom: 50.0, scroll: 0.0, fit: true, chosen: None, anchor: 0, spectral: false, band: None, mark: None, renamed: false });
        }
    }

    pub fn close_wave(&mut self) {
        if self.wave.is_some() {
            self.stop();
            self.wave = None;
        }
    }

    pub fn clip(&self, id: u64) -> Option<&Clip> {
        self.project.tracks.iter().flat_map(|t| &t.clips).find(|c| c.id == id)
    }

    /// The playhead inside the clip.
    fn inside(&self, c: &Clip) -> u64 {
        self.playhead().saturating_sub(c.start).min(c.length)
    }

    pub fn use_tool(&mut self, tool: Tool) {
        let Some(w) = &self.wave else { return };
        let (id, chosen) = (w.clip, w.chosen);
        let Some(c) = self.clip(id).cloned() else { return };
        if tool.needs_selection() && chosen.is_none() {
            return self.say("Drag over the wave to select something first");
        }
        let band = w.band.filter(|_| w.spectral && chosen.is_some());
        if band.is_some() && !tool.takes_band() {
            return self.say("This works on all frequencies. Drag from top to bottom, or use Silence, -3 dB and +3 dB.");
        }
        let gain = |gain: i32| match band {
            Some((low, high)) => Change::Band { low: low.round() as u32, high: high.round() as u32, gain },
            None if gain == i32::MIN => Change::Silence,
            None => Change::Gain(gain),
        };
        let (from, to) = chosen.unwrap_or((0, c.length));
        let length = to - from;
        let select = |app: &mut Self, s: Option<(u64, u64)>| if let Some(w) = &mut app.wave { w.chosen = s };
        let change = match tool {
            Tool::Copy | Tool::Cut => {
                self.clipboard = Some(Piece { source: c.source.clone(), from: c.offset + from, length });
                if tool == Tool::Copy {
                    return self.say(format!("Copied {:.3} seconds", length as f64 / f64::from(RATE)));
                }
                Change::Delete
            }
            Tool::Paste => {
                let Some(piece) = self.clipboard.clone() else { return self.say("Nothing was copied yet") };
                let before = self.project.clone();
                let mut at = self.inside(&c);
                if chosen.is_some() {
                    // First the new, then the old away: this also works when everything is selected.
                    at = from;
                }
                if !self.project.paste(id, at, &piece) {
                    return;
                }
                if chosen.is_some() && !self.project.edit(id, at + piece.length, length, Change::Delete) {
                    self.project = before;
                    return self.say("There would be too little left");
                }
                self.history.remember(before);
                select(self, Some((at, at + piece.length)));
                return self.edited("Paste");
            }
            Tool::Keep => {
                let before = self.project.clone();
                if !self.project.keep_only(id, from, length) {
                    return self.say("The selection is too short: a clip has at least 10 ms");
                }
                self.history.remember(before);
                select(self, None);
                if let Some(w) = &mut self.wave { w.fit = true }
                return self.edited("Keep only");
            }
            Tool::Zero => {
                if let Some(s) = self.sounds.get(&c.source) {
                    let [a, b] = [from, to].map(|f| zero(s, c.offset + f).saturating_sub(c.offset).min(c.length));
                    select(self, (a < b).then_some((a, b)));
                }
                return;
            }
            Tool::Normalize => {
                let Some(s) = self.sounds.get(&c.source) else { return };
                let range = s.frames.get((c.offset + from) as usize..((c.offset + to) as usize).min(s.frames.len())).unwrap_or_default();
                let Some(gain) = room(range) else { return self.say("There is only silence") };
                if gain.abs() < 2 {
                    return self.say("It is as loud as possible already");
                }
                Change::Gain(gain)
            }
            Tool::Mark => {
                let (at, length) = chosen.map_or_else(|| (self.inside(&c), 0), |_| (from, length));
                self.remember();
                let Some(c) = self.project.clip_mut(id) else { return };
                let n = c.marks.iter().filter(|m| (m.length > 0) == (length > 0)).count() + 1;
                let name = format!("{} {n}", if length > 0 { "Region" } else { "Mark" });
                c.marks.push(Mark { at: c.offset + at, length, name });
                let last = c.marks.len() - 1;
                if let Some(w) = &mut self.wave { (w.mark, w.renamed) = (Some(last), false) }
                return self.say("Type its name at the top, if you like");
            }
            Tool::Measure => {
                if let Some(s) = self.sounds.get(&c.source).cloned() {
                    self.start_measuring(s, (c.offset + from) as usize..(c.offset + to) as usize);
                }
                return;
            }
            Tool::Delete => Change::Delete,
            Tool::Silence => gain(i32::MIN),
            Tool::Quieter => gain(-3_000),
            Tool::Louder => gain(3_000),
            Tool::Reverse => Change::Reverse,
            Tool::FadeIn => Change::FadeIn,
            Tool::FadeOut => Change::FadeOut,
            Tool::Center => Change::Center,
        };
        let gone = change == Change::Delete;
        let before = self.project.clone();
        if !self.project.edit(id, from, length, change) {
            return self.say("There would be too little left: a clip has at least 10 ms");
        }
        self.history.remember(before);
        if gone {
            select(self, None);
            self.seek(c.start + from, true);
        }
        let name = Tool::ALL.iter().find(|t| t.0 == tool).map_or("", |t| t.1);
        self.edited(name);
    }

    fn edited(&mut self, what: &str) {
        self.say(format!("{what}: done. The file itself stays as it was."));
        self.after_history();
    }
}

pub fn keys(app: &mut App, ctx: &egui::Context) {
    use egui::{Event, Modifiers as M};
    let events: Vec<Tool> = ctx.input(|i| i.events.iter().filter_map(|e| match e {
        Event::Copy => Some(Tool::Copy),
        Event::Cut => Some(Tool::Cut),
        Event::Paste(_) => Some(Tool::Paste),
        _ => None,
    }).collect());
    for t in events {
        app.use_tool(t);
        // The system only tells us about Paste when there is something in its own clipboard.
        if t != Tool::Paste && let Some(p) = &app.clipboard {
            ctx.copy_text(format!("{:.3} s of {}", p.length as f64 / f64::from(RATE), p.source.name()));
        }
    }
    let pressed = |m: M, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
    let whole = app.wave.as_ref().and_then(|w| app.clip(w.clip)).map_or(0, |c| c.length);
    if pressed(M::COMMAND, Key::A) && let Some(w) = &mut app.wave { w.chosen = Some((0, whole)) }
    if pressed(M::NONE, Key::M) { app.use_tool(Tool::Mark) }
    if pressed(M::NONE, Key::Z) { app.use_tool(Tool::Zero) }
    if pressed(M::NONE, Key::F) && let Some(w) = &mut app.wave { w.fit = true }
    if pressed(M::NONE, Key::Delete) || pressed(M::NONE, Key::Backspace) { app.use_tool(Tool::Delete) }
    if pressed(M::NONE, Key::Escape) {
        match &mut app.wave {
            Some(w) if w.chosen.is_some() => (w.chosen, w.band) = (None, None),
            _ => app.close_wave(),
        }
    }
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let Some(mut w) = app.wave.take() else { return };
    // Undo may have taken the clip away.
    let Some(c) = app.clip(w.clip).cloned() else { return };
    w.chosen = w.chosen.map(|(a, b)| (a, b.min(c.length))).filter(|(a, b)| a < b);
    w.mark = w.mark.filter(|m| *m < c.marks.len());
    let (chosen, band) = (w.chosen, w.band.filter(|_| w.spectral && w.chosen.is_some()));
    let (mark, mut spectral) = (w.mark, w.spectral);
    app.wave = Some(w);
    let (mut close, mut tool, mut regions) = (false, None, false);
    egui::Frame::new().fill(brand::LIGHT).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
        ui.horizontal(|ui| {
            let b = egui::Button::new(brand::heading("Tracks", 13.5).color(brand::WHITE)).fill(brand::CORP_BLUE).min_size(vec2(74.0, 28.0));
            close = ui.add(b).on_hover_text("Back to all tracks (Escape)").clicked();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let s = |f: u64| f as f64 / f64::from(RATE);
                let text = match chosen {
                    Some((a, b)) => format!("{:.3} to {:.3} s, {:.3} s long", s(a), s(b), s(b - a)),
                    None => format!("{:.3} s", s(c.length)),
                };
                ui.label(RichText::new(text).monospace().size(13.0)).on_hover_text("The selection, or the whole clip");
                if let Some((low, high)) = band {
                    ui.label(RichText::new(format!("{low:.0} to {high:.0} Hz,")).monospace().size(13.0)).on_hover_text("The selected frequencies. Silence, -3 dB and +3 dB change only these.");
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    for (on, name, tip) in [(false, "Wave", "Show the wave"), (true, "Spectrum", "Show the frequencies over time, high ones at the top. Drag a box to select some of them.")] {
                        if ui.add(egui::Button::selectable(spectral == on, name).min_size(vec2(0.0, 28.0))).on_hover_text(tip).clicked() { spectral = on }
                    }
                    let any = c.marks.iter().any(|m| m.length > 0);
                    regions = ui.add_enabled(any, egui::Button::new("Export regions").min_size(vec2(0.0, 28.0))).on_hover_text("Make a file of each region").on_disabled_hover_text("Select something and press Mark to make a region").clicked();
                    match mark {
                        Some(m) => app.mark_name(ui, c.id, m),
                        None => { ui.add(egui::Label::new(brand::heading(&c.source.name(), 15.0)).truncate()); }
                    }
                });
            });
        });
        ui.add_space(3.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
            for (t, name, tip) in Tool::ALL {
                let on = match t { Tool::Paste => app.clipboard.is_some(), _ => chosen.is_some() || !t.needs_selection() } && (band.is_none() || t.takes_band());
                if ui.add_enabled(on, egui::Button::new(name).min_size(vec2(0.0, 28.0))).on_hover_text(brand::keys(tip)).on_disabled_hover_text(brand::keys(tip)).clicked() {
                    tool = Some(t);
                }
            }
        });
    });
    if close {
        return app.close_wave();
    }
    if let Some(w) = &mut app.wave { w.spectral = spectral }
    if regions {
        app.batch = Some(Batch::regions(c.id));
    }
    if let Some(t) = tool {
        app.use_tool(t);
    }
    area(app, ui);
}

fn area(app: &mut App, ui: &mut Ui) {
    let Some(mut w) = app.wave.take() else { return };
    let Some(c) = app.clip(w.clip).cloned() else { return };
    let area = ui.available_rect_before_wrap();
    let rate = f64::from(RATE);
    let wide = f64::from(area.width() - 2.0 * EDGE);
    // A sample is never wider than 20 points, and the whole clip never narrower than half the window.
    let (least, most) = ((wide * rate / c.length as f64) as f32, (20.0 * rate) as f32);
    if std::mem::take(&mut w.fit) {
        (w.zoom, w.scroll) = (least, 0.0);
    }
    let mut moved = false;
    if let Some(p) = ui.input(|i| i.pointer.hover_pos()).filter(|p| area.contains(*p)) {
        let (zoom, scroll) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta()));
        moved = zoom != 1.0 || scroll.x != 0.0;
        let at = w.scroll + f64::from((p.x - area.left() - EDGE) / w.zoom);
        w.zoom = (w.zoom * zoom).clamp(least.min(most) * 0.5, most);
        w.scroll = at - f64::from((p.x + scroll.x - area.left() - EDGE) / w.zoom);
    }
    if (c.start..=c.end()).contains(&app.playhead()) {
        let seconds = wide / f64::from(w.zoom);
        let head = ((app.playhead() - c.start) as f64 / rate - w.scroll) / seconds;
        if let Some(by) = app.turn_page(ui, moved, head, seconds) { w.scroll += by }
    }
    w.scroll = w.scroll.clamp(0.0, (c.length as f64 / rate - wide / f64::from(w.zoom)).max(0.0));
    let (left, zoom, scroll) = (area.left() + EDGE, f64::from(w.zoom), w.scroll);
    let x = |frame: u64| left + ((frame as f64 / rate - scroll) * zoom) as f32;
    let frame = |x: f32| (((scroll + f64::from(x - left) / zoom).max(0.0) * rate).round() as u64).min(c.length);

    let ruler = Rect::from_min_size(area.min, vec2(area.width(), RULER));
    let flags = Rect::from_min_size(ruler.left_bottom(), vec2(area.width(), FLAGS));
    let waves = Rect::from_min_max(pos2(area.left(), flags.bottom()), area.max);
    let painter = ui.painter().with_clip_rect(area);
    painter.rect_filled(ruler, 0.0, brand::NAVY);
    timeline::marks(&painter, ruler, left, w.zoom, scroll);

    let r = ui.interact(ruler, ui.scope_id().with("wave ruler"), Sense::click_and_drag()).on_hover_text("Click or drag to move the playhead");
    if let Some(p) = r.interact_pointer_pos().filter(|_| r.clicked() || r.dragged() || r.drag_stopped()) {
        app.seek(c.start + frame(p.x), !r.dragged() || r.drag_stopped());
    }
    let r = ui.interact(waves, ui.scope_id().with("wave"), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::Text);
    brand::name(ui, &r, "Sound wave");
    let held = |at: f32| w.chosen.and_then(|(a, b)| if (x(a) - at).abs() < 7.0 { Some(b) } else if (x(b) - at).abs() < 7.0 { Some(a) } else { None });
    if r.hovered() && ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| held(p.x).is_some()) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if r.drag_started() && let Some(p) = ui.input(|i| i.pointer.press_origin()) {
        w.anchor = held(p.x).unwrap_or(frame(p.x));
        w.mark = None;
        if held(p.x).is_none() { w.band = None }
    }
    if let Some(p) = r.interact_pointer_pos() {
        if r.dragged() {
            let to = frame(p.x);
            w.chosen = (to != w.anchor).then_some((to.min(w.anchor), to.max(w.anchor)));
            // A flat drag selects all frequencies, and so does one along an edge.
            if let Some(from) = ui.input(|i| i.pointer.press_origin()).filter(|f| w.spectral && frame(f.x).abs_diff(w.anchor) as f64 <= 2.0 * rate / zoom) {
                let at = |y: f32| spectrum::hertz((waves.bottom() - y) / waves.height());
                w.band = ((p.y - from.y).abs() > 12.0).then(|| (at(p.y.max(from.y)), at(p.y.min(from.y))));
            }
            // Beyond the edge it goes on by itself.
            let over = (p.x - area.right()).max(0.0) + (p.x - area.left()).min(0.0);
            if over != 0.0 {
                w.scroll = (w.scroll + f64::from(over) * 0.15 / zoom).max(0.0);
                ui.ctx().request_repaint();
            }
        } else if r.double_clicked() {
            (w.chosen, w.band) = (Some((0, c.length)), None);
        } else if r.clicked() {
            (w.band, w.mark) = (None, None);
            let (to, from) = (frame(p.x), app.playhead().saturating_sub(c.start).min(c.length));
            if ui.input(|i| i.modifiers.shift) && to != from {
                w.chosen = Some((to.min(from), to.max(from)));
            } else {
                w.chosen = None;
                app.seek(c.start + to, true);
            }
        }
    }

    if let Some((a, b)) = w.chosen {
        let marked = Rect::from_x_y_ranges(x(a)..=x(b), waves.y_range());
        if !w.spectral {
            painter.rect_filled(marked, 0.0, ui.visuals().selection.bg_fill);
        }
    }
    let half = waves.height() / 2.0;
    if w.spectral {
        match app.sounds.get(&c.source) {
            Some(s) => app.spectrum.draw(&painter, waves, &c.source, &s.clone(), c.offset as f64 + (scroll - f64::from(EDGE) / zoom) * rate, rate / zoom),
            None => { painter.text(waves.center(), Align2::CENTER_CENTER, "The file is missing", FontId::proportional(14.0), brand::RED); }
        }
        // Other parts of the file aren't in this clip.
        for outside in [waves.left()..=x(0), x(c.length)..=waves.right()] {
            if outside.start() < outside.end() {
                painter.rect_filled(Rect::from_x_y_ranges(outside, waves.y_range()), 0.0, brand::BORDER);
            }
        }
        for (f, name) in [(100.0, "100 Hz"), (1_000.0, "1 kHz"), (5_000.0, "5 kHz"), (10_000.0, "10 kHz")] {
            let y = waves.bottom() - spectrum::height(f) * waves.height();
            painter.hline(waves.left()..=waves.left() + 8.0, y, Stroke::new(1.5, brand::NAVY));
            let text = painter.layout_no_wrap(name.into(), FontId::proportional(11.5), brand::TEXT);
            let at = pos2(waves.left() + 11.0, y - text.size().y / 2.0);
            painter.rect_filled(Rect::from_min_size(at, text.size()).expand2(vec2(3.0, 1.0)), 3.0, brand::WHITE);
            painter.galley(at, text, brand::TEXT);
        }
        if let Some((a, b)) = w.chosen {
            let (low, high) = w.band.map_or((0.0, 1.0), |(l, h)| (spectrum::height(l), spectrum::height(h)));
            let y = |h: f32| waves.bottom() - h * waves.height();
            let chosen = Rect::from_min_max(pos2(x(a), y(high)), pos2(x(b), y(low)));
            painter.rect_filled(chosen, 0.0, brand::GOLD.gamma_multiply(0.3));
            painter.rect_stroke(chosen, 0.0, Stroke::new(1.5, brand::NAVY), egui::StrokeKind::Inside);
        }
    }
    for side in 0..if w.spectral { 0 } else { 2 } {
        let lane = Rect::from_min_size(waves.min + vec2(0.0, half * side as f32), vec2(waves.width(), half));
        // Half the height is -6 dB.
        for (part, line) in [(0.0, brand::BORDER), (0.5, brand::ACCENT_BG), (-0.5, brand::ACCENT_BG)] {
            painter.hline(lane.x_range(), lane.center().y - part * (half * 0.5 - 8.0), Stroke::new(1.0, line));
        }
        match app.sounds.get(&c.source) {
            Some(s) => {
                let clip = Rect::from_x_y_ranges(x(0)..=x(c.length), lane.y_range());
                draw(&painter.with_clip_rect(clip.intersect(lane)), s, side, c.offset as f64 + scroll * rate, rate / zoom, left, lane);
            }
            None => { painter.text(lane.center(), Align2::CENTER_CENTER, "The file is missing", FontId::proportional(14.0), brand::RED); }
        }
        painter.text(lane.left_top() + vec2(6.0, 4.0), Align2::LEFT_TOP, ["Left", "Right"][side], FontId::proportional(11.5), brand::MUTED);
    }
    if !w.spectral {
        painter.hline(waves.x_range(), waves.center().y, Stroke::new(1.0, brand::BORDER));
    }
    if let Some((a, b)) = w.chosen.filter(|_| !w.spectral) {
        for at in [x(a), x(b)] {
            painter.vline(at, waves.y_range(), Stroke::new(1.5, brand::CORP_BLUE));
        }
    }
    flag_row(app, ui, &mut w, &c, flags, waves, &x);
    let now = app.playhead();
    if (c.start..=c.end()).contains(&now) {
        timeline::playhead(&painter, x(now - c.start), area.y_range(), ruler.bottom());
    }
    app.wave = Some(w);
}

/// Flags of marks, and bars of regions. A click goes there or selects it.
fn flag_row(app: &mut App, ui: &mut Ui, w: &mut Wave, c: &Clip, row: Rect, waves: Rect, x: &impl Fn(u64) -> f32) {
    let painter = ui.painter().with_clip_rect(Rect::from_min_max(row.min, waves.max));
    painter.rect_filled(row, 0.0, brand::ACCENT_BG);
    for (i, m) in c.marks.iter().enumerate() {
        let (from, to) = (m.at.max(c.offset) - c.offset, (m.at + m.length).saturating_sub(c.offset).min(c.length));
        if m.at + m.length < c.offset || m.at > c.offset + c.length {
            continue;
        }
        let text = painter.layout_no_wrap(m.name.clone(), FontId::proportional(11.5), brand::TEXT);
        let wide = if m.length > 0 { (x(to) - x(from)).max(10.0) } else { text.size().x + 12.0 };
        let flag = Rect::from_min_size(pos2(x(from), row.top() + 2.0), vec2(wide, FLAGS - 4.0));
        let seen = flag.intersect(row);
        if !seen.is_positive() {
            continue;
        }
        let tip = if m.length > 0 { "A region. Click to select it, and to rename or remove it at the top." } else { "A mark. Click to go there, and to rename or remove it at the top." };
        let r = ui.interact(seen, ui.scope_id().with(("mark", i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip);
        brand::name(ui, &r, &format!("{} {}", if m.length > 0 { "Region:" } else { "Mark:" }, m.name));
        if r.clicked() {
            (w.mark, w.renamed, w.band) = (Some(i), false, None);
            w.chosen = (m.length > 0).then_some((from, to));
            app.seek(c.start + from, true);
        }
        painter.rect_filled(flag, 3.0, if m.length > 0 { brand::CYAN.gamma_multiply(0.45) } else { brand::GOLD });
        if w.mark == Some(i) {
            painter.rect_stroke(flag, 3.0, Stroke::new(1.5, brand::NAVY), egui::StrokeKind::Inside);
        }
        painter.with_clip_rect(seen.intersect(painter.clip_rect())).galley(flag.min + vec2(6.0, 1.0), text, brand::TEXT);
        for at in if m.length > 0 { vec![x(from), x(to)] } else { vec![x(from)] } {
            painter.vline(at, waves.y_range(), Stroke::new(1.0, brand::NAVY));
        }
    }
}

impl App {
    /// The name of a mark, to be typed, and a way to get rid of it.
    fn mark_name(&mut self, ui: &mut Ui, clip: u64, mark: usize) {
        let before = self.project.clone();
        let Some(m) = self.project.clip_mut(clip).and_then(|c| c.marks.get_mut(mark)) else { return };
        let r = ui.add(egui::TextEdit::singleline(&mut m.name).desired_width(170.0)).on_hover_text("Name of the mark. A region becomes a file with this name.");
        brand::name(ui, &r, "Name of the mark");
        let Some(w) = &mut self.wave else { return };
        if r.changed() && !std::mem::replace(&mut w.renamed, true) {
            self.history.remember(before);
        } else if r.lost_focus() {
            w.renamed = false;
        }
        if ui.add(egui::Button::new("Remove").min_size(vec2(0.0, 28.0))).on_hover_text("Remove this mark. The sound stays.").clicked() {
            w.mark = None;
            self.remember();
            if let Some(c) = self.project.clip_mut(clip) {
                c.marks.remove(mark);
            }
        }
    }
}

/// One side of a sound. `first` is the frame at the left edge, `each` the frames in a point.
fn draw(painter: &egui::Painter, sound: &Sound, side: usize, first: f64, each: f64, left: f32, lane: Rect) {
    let (middle, height) = (lane.center().y, lane.height() * 0.5 - 8.0);
    let y = |v: f32| middle - v.clamp(-1.0, 1.0) * height;
    let seen = painter.clip_rect();
    let pixel = 1.0 / painter.pixels_per_point();
    let at = |x: f32| (first + f64::from(x - left) * each).max(0.0);
    let all = sound.frames.len();
    if each * f64::from(pixel) < 2.0 {
        let (from, to) = (at(seen.left()) as usize, (at(seen.right()).ceil() as usize + 1).min(all));
        let points: Vec<Pos2> = (from..to.max(from)).map(|i| pos2(left + ((i as f64 - first) / each) as f32, y(sound.frames[i][side]))).collect();
        if each < 0.2 {
            points.iter().for_each(|p| { painter.circle_filled(*p, 3.0, brand::CORP_BLUE); });
        }
        painter.add(egui::Shape::line(points, Stroke::new(1.5, brand::BLUE)));
        return;
    }
    let mut x = seen.left();
    while x < seen.right() {
        let (a, b) = (at(x) as usize, at(x + pixel) as usize);
        let span = |all: [f32; 2], s: [f32; 2]| [all[0].min(s[0]), all[1].max(s[1])];
        let none = [f32::MAX, f32::MIN];
        let [low, high] = if b - a > PEAK {
            sound.peaks.get(a / PEAK..(b / PEAK + 1).min(sound.peaks.len())).unwrap_or_default().iter().fold(none, |all, p| span(all, p[side]))
        } else {
            sound.frames.get(a..(b + 1).min(all)).unwrap_or_default().iter().fold(none, |all, f| span(all, [f[side]; 2]))
        };
        if low <= high {
            painter.vline(x, y(high)..=y(low) + pixel, Stroke::new(pixel, if high > 1.0 || low < -1.0 { brand::RED } else { brand::BLUE }));
        }
        x += pixel;
    }
}

/// Too short to be played or kept.
pub fn playable(w: &Wave, c: &Clip) -> (u64, u64) {
    let (a, b) = w.chosen.filter(|(a, b)| b - a >= SHORTEST).unwrap_or((0, c.length));
    (c.start + a, c.start + b.min(c.length))
}
