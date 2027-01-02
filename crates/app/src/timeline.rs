// SPDX-License-Identifier: GPL-3.0-or-later
//! Track headers, ruler, clips and waveforms.

use dawcast_engine::PEAK;
use eframe::egui::{self, Align2, FontId, Key, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use crate::app::App;
use crate::keep::Mode;
use crate::automate::{self, LANE, SLIM, Time, side};
use crate::{brand, controls, wave};
use dawcast_core::{Control, MASTER};

const HEADER: f32 = 232.0;
const RULER: f32 = 28.0;
const TRACK: f32 = 92.0;
/// Room before time zero, for the playhead's handle.
const BEFORE: f32 = 10.0;

/// A distance between marks of the ruler that leaves room for their times.
fn step(second: f32) -> f64 {
    [0.01, 0.05, 0.1, 0.5, 1.0, 5.0, 10.0, 30.0, 60.0, 300.0, 600.0].into_iter().find(|s| *s as f32 * second >= 76.0).unwrap_or(1800.0)
}

fn time(s: f64, step: f64) -> String {
    let minutes = (s / 60.0).floor();
    let rest = s - minutes * 60.0;
    if step < 1.0 { format!("{minutes:.0}:{rest:05.2}") } else { format!("{minutes:.0}:{rest:02.0}") }
}

/// Times on a ruler, with lines below them.
pub fn marks(painter: &egui::Painter, ruler: Rect, left: f32, zoom: f32, scroll: f64) {
    let step = step(zoom);
    let mut n = (scroll / step).floor();
    while ((n * step - scroll) * f64::from(zoom)) < f64::from(ruler.width()) {
        let at = left + ((n * step - scroll) * f64::from(zoom)) as f32;
        painter.text(pos2(at + 9.0, ruler.center().y), Align2::LEFT_CENTER, time(n * step, step), FontId::monospace(11.5), brand::ON_NAVY);
        painter.vline(at, ruler.y_range(), Stroke::new(1.0, brand::CORP_BLUE));
        painter.vline(at, ruler.bottom()..=painter.clip_rect().bottom(), Stroke::new(1.0, brand::ACCENT_BG));
        n += 1.0;
    }
}

/// Bars and beats, as many as there is room for: seconds of each line, its strength, and the bar that begins there.
fn bars(times: &dawcast_core::Times, rate: u32, zoom: f32, from: f64, to: f64) -> Vec<(f64, u8, Option<u32>)> {
    const GAP: f64 = 9.0;
    let (rate, mut all) = (f64::from(rate), Vec::new());
    for (i, s) in times.all().iter().enumerate() {
        let (begin, end) = (s.frame / rate, times.all().get(i + 1).map_or(f64::MAX, |n| n.frame / rate));
        if begin > to || end <= from { continue }
        let (beat, count) = (s.long / rate, i64::from(s.tempo.beats.max(1)));
        let wide = beat * f64::from(zoom);
        // Steps in parts of a beat, or in bars.
        let fine = [4, 2, 1].into_iter().find(|n| wide / *n as f64 >= GAP);
        let every = (0..20).map(|n| 1i64 << n).find(|n| wide * (count * *n) as f64 >= 44.0).unwrap_or(1 << 20);
        let (parts, step) = fine.map_or((1, count * every), |n| (n, 1));
        let long = beat * step as f64 / parts as f64;
        let first = ((from - begin) / long).floor().max(0.0) as i64;
        let last = ((to.min(end) - begin) / long).ceil() as i64;
        for n in first..=last {
            let time = begin + n as f64 * long;
            if time >= end - 1e-6 { break }
            let part = n * step;
            let whole = part % parts == 0;
            let begins = whole && part / parts % count == 0;
            let number = part / parts / count;
            all.push((time, if begins { 2 } else { u8::from(whole) }, (begins && number % every == 0).then_some(s.bar + number as u32 + 1)));
        }
    }
    all
}

fn bar_marks(painter: &egui::Painter, ruler: Rect, left: f32, app: &App) {
    let (zoom, scroll, rate) = (app.zoom, app.scroll, f64::from(app.project.rate));
    let times = app.project.times();
    for (time, strong, number) in bars(&times, app.project.rate, zoom, scroll, scroll + f64::from(ruler.width() / zoom)) {
        let at = left + ((time - scroll) * f64::from(zoom)) as f32;
        if let Some(n) = number {
            let new = times.all().iter().skip(1).find(|s| (s.frame / rate - time).abs() < 1e-6);
            let text = new.map_or_else(|| n.to_string(), |s| format!("{n}  {} BPM", (s.tempo.bpm * 10.0).round() / 10.0));
            painter.text(pos2(at + 5.0, ruler.center().y), Align2::LEFT_CENTER, text, FontId::monospace(11.5), if new.is_some() { brand::GOLD } else { brand::ON_NAVY });
        }
        let high = [5.0, 9.0, ruler.height()][usize::from(strong)];
        painter.vline(at, ruler.bottom() - high..=ruler.bottom(), Stroke::new(1.0, brand::CORP_BLUE));
        painter.vline(at, ruler.bottom()..=painter.clip_rect().bottom(), Stroke::new(1.0, if strong == 2 { brand::BORDER } else { brand::ACCENT_BG }));
    }
}

/// Navy around gold, so it can be seen on white as well.
pub fn playhead(p: &egui::Painter, head: f32, y: egui::Rangef, top: f32) {
    p.vline(head, y, Stroke::new(4.0, brand::NAVY));
    p.vline(head, y, Stroke::new(2.0, brand::GOLD));
    p.add(egui::Shape::convex_polygon(vec![pos2(head - 7.0, top - 12.0), pos2(head + 7.0, top - 12.0), pos2(head, top)], brand::GOLD, Stroke::NONE));
}

/// How near a clip has to come, in points, to be caught.
const SNAP: f32 = 8.0;

impl App {
    /// Where a clip that is moved ends up: at the start of the project, the playhead or another clip, if it is that near.
    fn catch(&self, clip: u64, to: u64, length: u64, near: u64) -> u64 {
        let others = self.project.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.id != clip).flat_map(|c| [c.start, c.end()]);
        let mut places: Vec<u64> = others.chain([0, self.playhead()]).collect();
        places.extend([self.beat_near(to), self.beat_near(to + length)].into_iter().flatten());
        let all = places.iter().copied().chain(places.iter().filter_map(|p| p.checked_sub(length)));
        all.filter(|p| p.abs_diff(to) <= near).min_by_key(|p| p.abs_diff(to)).unwrap_or(to)
    }
}

impl App {
    /// The line of the grid that is nearest, if it is shown.
    fn beat_near(&self, to: u64) -> Option<u64> {
        if !self.shows_bars() { return None }
        let (rate, t) = (f64::from(self.project.rate), to as f64 / f64::from(self.project.rate));
        let reach = self.project.tempo_at(to).bar(self.project.rate) / rate;
        let near = bars(&self.project.times(), self.project.rate, self.zoom, t - reach, t + reach).into_iter().map(|b| b.0).min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs()));
        // Few lines when everything is far away: then whole bars.
        near.map(|n| (n * rate).round() as u64)
    }

    pub fn shows_bars(&self) -> bool {
        self.recorder.settings.bars && matches!(self.recorder.settings.mode, Mode::Pro | Mode::Guitar)
    }
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let area = ui.available_rect_before_wrap();
    let rate = app.project.rate as f32;
    let lanes = Rect::from_min_max(area.min + vec2(HEADER, 0.0), area.max);
    if app.fit {
        app.fit = false;
        app.scroll = 0.0;
        app.zoom = (lanes.width() - BEFORE - 24.0) / (app.project.length().max(app.project.rate as u64 * 10) as f32 / rate);
    }
    let (pointer, mut moved) = (ui.input(|i| i.pointer.hover_pos()).filter(|p| lanes.contains(*p)), false);
    if let Some(p) = pointer {
        let (zoom, scroll) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta()));
        moved = zoom != 1.0 || scroll.x != 0.0;
        // The time below the pointer stays there.
        let at = app.scroll + f64::from((p.x - lanes.left() - BEFORE) / app.zoom);
        app.zoom = (app.zoom * zoom).clamp(0.5, rate * 4.0);
        app.scroll = at - f64::from((p.x + scroll.x - lanes.left() - BEFORE) / app.zoom);
    }
    app.scroll = app.scroll.max(0.0);
    let seconds = f64::from((lanes.width() - BEFORE) / app.zoom);
    let head = (app.playhead() as f64 / f64::from(rate) - app.scroll) / seconds;
    if let Some(by) = app.turn_page(ui, moved, head, seconds) { app.scroll = (app.scroll + by).max(0.0) }
    let (zoom, scroll) = (app.zoom, app.scroll);
    let left = lanes.left() + BEFORE;
    let x = |frame: u64| left + ((frame as f64 / f64::from(rate) - scroll) * f64::from(zoom)) as f32;
    let frame = |x: f32| ((scroll + f64::from((x - left) / zoom)).max(0.0) * f64::from(rate)).round() as u64;

    let ruler = Rect::from_min_size(lanes.min, vec2(lanes.width(), RULER));
    ui.painter().rect_filled(Rect::from_min_max(area.min, pos2(area.right(), ruler.bottom())), 0.0, brand::NAVY);
    let r = ui.interact(ruler, ui.scope_id().with("ruler"), Sense::click_and_drag()).on_hover_text("Click or drag to move the playhead");
    if let Some(p) = r.interact_pointer_pos().filter(|_| r.clicked() || r.drag_stopped() || r.dragged()) {
        app.seek(frame(p.x), !r.dragged() || r.drag_stopped());
    }
    if app.shows_bars() {
        bar_marks(&ui.painter().with_clip_rect(lanes), ruler, left, app);
    } else {
        marks(&ui.painter().with_clip_rect(lanes), ruler, left, zoom, scroll);
    }
    for (n, c) in app.project.chapters.clone().into_iter().enumerate() {
        let at = x(c.at);
        let flag = Rect::from_min_size(pos2(at, ruler.bottom() - 9.0), vec2(8.0, 8.0));
        if !lanes.contains_rect(flag) { continue }
        ui.painter().rect_filled(flag, 1.0, brand::CYAN);
        ui.painter().vline(at, ruler.bottom() - 11.0..=ruler.bottom(), Stroke::new(1.5, brand::WHITE));
        let r = ui.interact(flag, ui.scope_id().with(("chapter", n)), Sense::click()).on_hover_text(format!("Chapter: {}", c.title));
        brand::name(ui, &r, &format!("Flag of chapter {}", n + 1));
        if r.clicked() { app.seek(c.at, true) }
    }
    let corner = Rect::from_min_size(area.min, vec2(HEADER, RULER)).shrink2(vec2(12.0, 3.0));
    let mut top = ui.new_child(egui::UiBuilder::new().max_rect(corner));
    if app.recorder.settings.mode != Mode::Basic { app.write_button(&mut top, corner.size()) }

    let body = Rect::from_min_max(pos2(area.left(), ruler.bottom()), area.max);
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(body));
    let mut open = None;
    egui::ScrollArea::vertical().auto_shrink(false).show(&mut ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for i in 0..app.project.tracks.len() {
            if i >= app.project.tracks.len() { break }
            let (row, _) = ui.allocate_exact_size(vec2(body.width(), TRACK), Sense::hover());
            header(app, ui, i, Rect::from_min_size(row.min, vec2(HEADER, TRACK)));
            let lane = Rect::from_min_max(row.min + vec2(HEADER, 0.0), row.max);
            let painter = ui.painter().with_clip_rect(lane.intersect(ui.clip_rect()));
            ui.painter().hline(row.x_range(), row.bottom(), Stroke::new(1.0, brand::BORDER));
            let heard = app.project.heard(&app.project.tracks[i]);
            for c in app.project.tracks[i].clips.clone() {
                let rect = Rect::from_min_max(pos2(x(c.start), lane.top() + 5.0), pos2(x(c.end()), lane.bottom() - 5.0));
                let seen = rect.intersect(lane);
                if !seen.is_positive() {
                    continue;
                }
                let chosen = app.chosen == Some(c.id);
                let r = ui.interact(seen, ui.scope_id().with(c.id), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::Grab);
                let name = if c.notes.is_some() { app.project.tracks[i].name.clone() } else { c.source.name() };
                brand::name(ui, &r, &format!("Clip {name}"));
                if r.clicked() || r.drag_started() {
                    app.chosen = Some(c.id);
                }
                if r.double_clicked() {
                    open = Some(c.id);
                }
                if r.clicked() && let Some(p) = r.interact_pointer_pos() {
                    app.seek(frame(p.x), true);
                }
                // Narrow clips can only be moved: zoom in for the rest.
                let wide = rect.width() > 44.0;
                let grip = |ui: &Ui, what: &str, at: Pos2, size: egui::Vec2, cursor, tip: &str| {
                    let r = ui.interact(Rect::from_center_size(at, size).intersect(lane), ui.scope_id().with((c.id, what)), Sense::drag()).on_hover_cursor(cursor).on_hover_text(tip);
                    brand::name(ui, &r, &format!("{what} of {name}"));
                    r
                };
                let side = vec2(9.0, rect.height());
                let (ins, outs) = (x(c.start + c.fade_in).max(rect.left() + 7.0), x(c.end() - c.fade_out).min(rect.right() - 7.0));
                let top = rect.top() + 6.0;
                let grips = wide.then(|| {
                    let sideways = egui::CursorIcon::ResizeHorizontal;
                    [
                        grip(ui, "Beginning", pos2(rect.left(), rect.center().y), side, sideways, "Drag to cut off or bring back the beginning"),
                        grip(ui, "End", pos2(rect.right(), rect.center().y), side, sideways, "Drag to cut off or bring back the end"),
                        grip(ui, "Fade in", pos2(ins, top), vec2(14.0, 14.0), egui::CursorIcon::PointingHand, "Drag right to fade in"),
                        grip(ui, "Fade out", pos2(outs, top), vec2(14.0, 14.0), egui::CursorIcon::PointingHand, "Drag left to fade out"),
                    ]
                });
                let over = grips.iter().flatten().any(|g| g.hovered() || g.dragged());
                // Notes have no fades.
                for (i, g) in grips.iter().flatten().enumerate().filter(|g| g.0 < 2 || c.notes.is_none()) {
                    if g.drag_started() {
                        app.remember();
                        app.chosen = Some(c.id);
                    }
                    if let Some(p) = g.interact_pointer_pos().filter(|_| g.dragged()) {
                        let mut to = frame(p.x);
                        if i < 2 && !ui.input(|i| i.modifiers.alt) && let Some(beat) = app.beat_near(to).filter(|b| b.abs_diff(to) <= (SNAP / zoom * rate) as u64) { to = beat }
                        // A loop has no end.
                        let all = if c.notes.is_some() { Some(u64::MAX) } else { app.sounds.get(&c.source).map(|s| if c.repeat.is_some() { u64::MAX } else { s.frames.len() as u64 }) };
                        if let (Some(c), Some(all)) = (app.project.clip_mut(c.id), all) {
                            match i {
                                0 => c.trim_start(to),
                                1 => c.trim_end(to, all),
                                2 => c.set_fade_in(to.saturating_sub(c.start)),
                                _ => c.set_fade_out(c.end().saturating_sub(to)),
                            }
                        }
                        app.changed();
                    }
                }
                if r.drag_started() {
                    app.remember();
                    app.grabbed = c.start as f64;
                }
                if r.dragged() {
                    app.grabbed += f64::from(r.drag_delta().x / zoom * rate);
                    let mut to = app.grabbed.max(0.0).round() as u64;
                    if !ui.input(|i| i.modifiers.alt) { to = app.catch(c.id, to, c.length, (SNAP / zoom * rate) as u64) }
                    if let Some(c) = app.project.clip_mut(c.id) { c.start = to }
                    app.changed();
                }
                // In another tempo a loop is made anew.
                if r.drag_stopped() && !app.project.tempos.is_empty() {
                    app.project.settle_loops();
                    app.after_history();
                }
                painter.rect_filled(rect, 6.0, if chosen { brand::WHITE } else { brand::ACCENT_BG });
                outline(app, &painter, &c, rect, seen, heard);
                for m in c.marks.iter().filter(|m| c.repeat.is_none() && (c.offset..c.offset + c.length).contains(&m.at)) {
                    let at = x(c.start + m.at - c.offset);
                    painter.vline(at, rect.top() + 2.0..=rect.bottom() - 2.0, Stroke::new(1.0, brand::NAVY));
                    painter.rect_filled(Rect::from_min_size(pos2(at, rect.bottom() - 9.0), vec2(7.0, 6.0)), 1.0, if m.length > 0 { brand::CYAN } else { brand::GOLD });
                }
                // Outside the fades it is as loud as it was.
                let bend = |from: f32, to: f32, flip: bool| -> Vec<Pos2> {
                    (0..=20).map(|i| {
                        let t = i as f32 / 20.0;
                        let v = (if flip { 1.0 - t } else { t } * std::f32::consts::FRAC_PI_2).sin();
                        pos2(from + (to - from) * t, rect.bottom() - 1.0 - v * (rect.height() - 2.0))
                    }).collect()
                };
                for (fade, from, to, flip) in [(c.fade_in, rect.left(), x(c.start + c.fade_in), false), (c.fade_out, x(c.end() - c.fade_out), rect.right(), true)] {
                    if fade > 0 {
                        painter.add(egui::Shape::line(bend(from, to, flip), Stroke::new(1.8, brand::CORP_BLUE)));
                    }
                }
                let line = if chosen { Stroke::new(2.0, brand::CORP_BLUE) } else { Stroke::new(1.0, brand::BORDER) };
                painter.rect_stroke(rect, 6.0, line, StrokeKind::Inside);
                if wide && c.notes.is_none() && (chosen || r.hovered() || over) {
                    for at in [ins, outs] {
                        painter.circle(pos2(at, top), 5.0, brand::GOLD, Stroke::new(1.5, brand::NAVY));
                    }
                }
                painter.with_clip_rect(seen.shrink(4.0).intersect(painter.clip_rect())).text(seen.min + vec2(18.0, 4.0), Align2::LEFT_TOP, &name, FontId::proportional(11.5), brand::TEXT);
            }
            let (id, name) = (app.project.tracks[i].id, app.project.tracks[i].name.clone());
            if app.recorder.records_on(id) {
                recording(app, &painter, lane.shrink2(vec2(0.0, 5.0)), &x);
            } else if app.project.tracks[i].clips.is_empty() && app.project.tracks[i].instrument.is_some() {
                let b = Rect::from_min_size(pos2(lane.left() + 24.0, lane.center().y - 14.0), vec2(96.0, 28.0));
                if ui.put(b, egui::Button::new("Add notes")).on_hover_text("An empty pattern at the playhead, in the piano roll").clicked() { app.new_notes(id, app.playhead()) }
                let r = ui.put(b.translate(vec2(104.0, 0.0)), egui::Button::new("Remove track")).on_hover_text("Take this empty track out of the song");
                brand::name(ui, &r, &format!("Remove {name}"));
                if r.clicked() {
                    app.remember();
                    app.project.remove_track(id);
                    app.after_history();
                    return;
                }
            } else if app.project.tracks[i].clips.is_empty() {
                let text = match (app.project.tracks[i].talks(), app.project.tracks[i].inputs.is_empty()) {
                    (true, false) => "Press Record to begin",
                    (true, true) => "Choose a microphone on the right",
                    _ if app.project.tracks[i].role == Some(dawcast_core::Role::Sounds) => "Play sounds on the right while the show runs",
                    _ => "Add music on the right",
                };
                painter.text(pos2(lane.left() + 24.0, lane.center().y), Align2::LEFT_CENTER, text, FontId::proportional(13.0), brand::MUTED);
            }
            line(app, ui, id, &name, body.width(), &Time { x: &x, frame: &frame });
        }
        let time = Time { x: &x, frame: &frame };
        let others = app.project.buses.iter().map(|b| (b.id, b.name.clone())).chain([(MASTER, "Master".to_string())]);
        for (id, name) in others.filter(|_| !app.project.tracks.is_empty()).collect::<Vec<_>>() {
            let (row, _) = ui.allocate_exact_size(vec2(body.width(), SLIM), Sense::hover());
            let head = Rect::from_min_size(row.min, vec2(HEADER, SLIM));
            ui.painter().rect_filled(row, 0.0, brand::WHITE);
            ui.painter().vline(head.left() + 2.0, head.y_range(), Stroke::new(4.0, brand::GOLD));
            ui.painter().hline(row.x_range(), row.bottom(), Stroke::new(1.0, brand::BORDER));
            title(app, ui, id, &name, head.shrink2(vec2(12.0, 4.0)));
            line(app, ui, id, &name, body.width(), &time);
        }
        if app.recording_from().is_some() && !app.project.tracks.iter().any(|t| app.recorder.records_on(t.id)) {
            let (row, _) = ui.allocate_exact_size(vec2(body.width(), TRACK), Sense::hover());
            ui.painter().rect_filled(Rect::from_min_size(row.min, vec2(HEADER, TRACK)), 0.0, brand::WHITE);
            ui.painter().text(row.min + vec2(14.0, 12.0), Align2::LEFT_TOP, "Recording", FontId::proportional(14.0), brand::RED);
            let lane = Rect::from_min_max(row.min + vec2(HEADER, 5.0), row.max - vec2(0.0, 5.0));
            recording(app, &ui.painter().with_clip_rect(lane.intersect(ui.clip_rect())), lane, &x);
        } else if app.project.tracks.is_empty() {
            ui.add_space(80.0);
            ui.vertical_centered(|ui| {
                ui.label(brand::heading("Drop sound files here", 22.0));
                ui.label("WAV, AIFF, FLAC, MP3, M4A, Opus, Ogg or MIDI. Or press Record at the top.");
            });
        }
    });
    if let Some(c) = open {
        return app.open_wave(c);
    }
    let head = x(app.playhead());
    if lanes.x_range().contains(head) {
        let p = ui.ctx().layer_painter(ui.layer_id()).with_clip_rect(lanes);
        playhead(&p, head, area.y_range(), ruler.bottom());
    }
}

/// What is being recorded, from where it began.
fn recording(app: &App, painter: &egui::Painter, lane: Rect, x: &dyn Fn(u64) -> f32) {
    let Some(from) = app.recording_from() else { return };
    let block = Rect::from_min_max(pos2(x(from), lane.top()), pos2(x(app.playhead()), lane.bottom()));
    painter.rect(block, 6.0, brand::ACCENT_BG, Stroke::new(2.0, brand::RED), StrokeKind::Inside);
}

/// A loop is drawn as often as it is heard, with a notch where it begins again.
fn outline(app: &App, painter: &egui::Painter, c: &dawcast_core::Clip, rect: Rect, seen: Rect, heard: bool) {
    if c.notes.is_some() { crate::roll::small(painter, app, c, rect, seen, heard) }
    let Some(round) = c.round(&app.project.tempo_at(c.start), app.project.rate) else { return once(app, painter, c, rect, seen, heard) };
    let point = f64::from(app.zoom) / f64::from(app.project.rate);
    let wide = (round * point) as f32;
    let zero = rect.left() - (c.offset as f64 * point) as f32;
    // Too small to tell the repetitions apart.
    if wide < 3.0 {
        if c.notes.is_some() { return }
        painter.rect_filled(seen.shrink2(vec2(0.0, 16.0)), 0.0, if heard { brand::BLUE } else { brand::BORDER });
        return;
    }
    let mut n = ((seen.left() - zero) / wide).floor().max(0.0);
    while zero + n * wide < seen.right() {
        let all = Rect::from_min_max(pos2(zero + n * wide, rect.top()), pos2(zero + (n + 1.0) * wide, rect.bottom()));
        let part = all.intersect(seen);
        let one = dawcast_core::Clip { offset: 0, length: round.ceil() as u64, ..c.clone() };
        if part.is_positive() && c.notes.is_none() { once(app, painter, &one, all, part, heard) }
        if all.left() > rect.left() + 2.0 && all.left() < seen.right() - 2.0 {
            for (y, by) in [(rect.top(), 5.0), (rect.bottom(), -5.0)] {
                painter.add(egui::Shape::convex_polygon(vec![pos2(all.left() - 4.0, y), pos2(all.left() + 4.0, y), pos2(all.left(), y + by)], brand::CORP_BLUE, Stroke::NONE));
            }
        }
        n += 1.0;
    }
}

fn once(app: &App, painter: &egui::Painter, c: &dawcast_core::Clip, rect: Rect, seen: Rect, heard: bool) {
    let Some(sound) = app.sounds.get(&c.source) else {
        painter.text(seen.center(), Align2::CENTER_CENTER, "The file is missing", FontId::proportional(12.0), brand::RED);
        return;
    };
    let color = if heard { brand::BLUE } else { brand::BORDER };
    let (middle, height) = (rect.center().y + 7.0, rect.height() * 0.5 - 10.0);
    let per_point = f64::from(app.project.rate) / f64::from(app.zoom);
    let pixel = 1.0 / painter.ctx().pixels_per_point();
    let at = |x: f32| c.offset as f64 + f64::from(x - rect.left()) * per_point;
    if per_point * f64::from(pixel) < 2.0 {
        // Close enough to see single samples.
        let (from, to) = (at(seen.left()).max(0.0) as usize, (at(seen.right()).ceil() as usize + 1).min((c.offset + c.length) as usize));
        let points: Vec<Pos2> = sound.frames.get(from..to.min(sound.frames.len())).unwrap_or_default().iter().enumerate().map(|(i, f)| {
            let x = rect.left() + (((from + i) as f64 - c.offset as f64) / per_point) as f32;
            pos2(x, middle - (f[0] + f[1]) * 0.5 * height)
        }).collect();
        if per_point < 0.2 {
            points.iter().for_each(|p| { painter.circle_filled(*p, 2.5, brand::CORP_BLUE); });
        }
        painter.add(egui::Shape::line(points, Stroke::new(1.5, color)));
        return;
    }
    let mut x = seen.left();
    while x < seen.right() {
        let (a, b) = (at(x).max(0.0) as usize, at(x + pixel).max(0.0) as usize);
        let span = |all: [f32; 2], s: &[f32; 2]| [all[0].min(s[0]), all[1].max(s[1])];
        let [low, high] = if b - a > PEAK {
            sound.peaks.get(a / PEAK..(b / PEAK + 1).min(sound.peaks.len())).unwrap_or_default().iter().flatten().fold([0.0; 2], span)
        } else {
            sound.frames.get(a..(b + 1).min(sound.frames.len())).unwrap_or_default().iter().fold([0.0; 2], |all, f| span(all, &[f[0].min(f[1]), f[0].max(f[1])]))
        };
        painter.vline(x, middle - high.min(1.0) * height..=middle - low.max(-1.0) * height + pixel, Stroke::new(pixel, color));
        x += pixel;
    }
}

/// The name of a strip and the button for its line.
fn title(app: &mut App, ui: &mut Ui, id: u64, name: &str, rect: Rect) {
    let mut ui = ui.new_child(egui::UiBuilder::new().id_salt(("title", id)).max_rect(rect).layout(egui::Layout::right_to_left(egui::Align::Center)));
    if app.recorder.settings.mode != Mode::Basic { app.lane_button(&mut ui, id, name) }
    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.add(egui::Label::new(brand::heading(name, 13.5)).truncate()));
}

fn line(app: &mut App, ui: &mut Ui, id: u64, name: &str, width: f32, time: &Time) {
    if app.automation.shown.contains_key(&id) {
        let (row, _) = ui.allocate_exact_size(vec2(width, LANE), Sense::hover());
        automate::lane(app, ui, id, name, row, HEADER, time);
        ui.painter().hline(row.x_range(), row.bottom(), Stroke::new(1.0, brand::BORDER));
    }
}

fn header(app: &mut App, ui: &mut Ui, i: usize, rect: Rect) {
    ui.painter().rect_filled(rect, 0.0, brand::WHITE);
    ui.painter().vline(rect.left() + 2.0, rect.y_range(), Stroke::new(4.0, brand::CORP_BLUE));
    let mut ui = ui.new_child(egui::UiBuilder::new().id_salt(app.project.tracks[i].id).max_rect(rect.shrink2(vec2(12.0, 8.0))));
    let before = app.project.clone();
    let (mut changed, mut begins, mut turned) = (false, false, [false; 2]);
    let (id, name) = (app.project.tracks[i].id, app.project.tracks[i].name.clone());
    let top = Rect::from_min_size(ui.max_rect().min, vec2(ui.max_rect().width(), 21.0));
    title(app, &mut ui, id, &name, top);
    ui.add_space(24.0);
    let controls = [Control::Volume(id), Control::Pan(id)];
    let old = controls.map(|c| app.now(c));
    let [mut gain, mut pan] = old;
    let t = &mut app.project.tracks[i];
    ui.horizontal(|ui| {
        for (on, letter, color, name, tip) in [
            (&mut t.mute, "M", brand::CORP_BLUE, "Mute", "Mute: silence this track"),
            (&mut t.solo, "S", brand::GOLD, "Solo", "Solo: hear only the tracks with this on"),
        ] {
            let text = brand::heading(letter, 13.0).color(match (*on, letter) { (true, "M") => brand::WHITE, _ => brand::TEXT });
            let fill = if *on { color } else { brand::ACCENT_BG };
            let r = ui.add_sized([30.0, 30.0], egui::Button::new(text).fill(fill)).on_hover_text(tip);
            brand::name(ui, &r, &format!("{name} {}", t.name));
            if r.clicked() {
                *on = !*on;
                (changed, begins) = (true, true);
            }
        }
        ui.add_space(6.0);
        let shown = format!("{gain:+.1} dB");
        let v = controls::knob(ui, &mut gain, -60.0..=12.0, 0.0, 46.0, brand::BLUE, "Volume", &shown);
        ui.label(egui::RichText::new(if gain <= -60.0 { "off".into() } else { format!("{gain:+.1}") }).monospace().size(11.0));
        let shown = side(pan);
        let p = controls::knob(ui, &mut pan, -1.0..=1.0, 0.0, 46.0, brand::CYAN, "Pan", &shown);
        turned = [v.changed, p.changed];
        begins |= v.begins || p.begins;
    });
    if begins {
        app.history.remember(before);
    }
    for (n, to) in [gain, pan].into_iter().enumerate().filter(|n| turned[n.0]) {
        app.steer(controls[n], old[n], to);
    }
    if changed {
        app.changed();
    }
}

/// Keys that work wherever nothing is being typed.
pub fn keys(app: &mut App, ctx: &egui::Context) {
    use egui::Modifiers as M;
    if ctx.egui_wants_keyboard_input() {
        return;
    }
    let pressed = |m: M, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
    if pressed(M::COMMAND | M::SHIFT, Key::Z) { app.redo() }
    if pressed(M::COMMAND, Key::Z) { app.undo() }
    if pressed(M::COMMAND, Key::S) { app.save() }
    if pressed(M::NONE, Key::Space) { app.toggle() }
    if pressed(M::NONE, Key::Home) { app.seek(0, true) }
    if pressed(M::NONE, Key::R) { app.record() }
    if app.wave.is_some() {
        return wave::keys(app, ctx);
    }
    if app.roll.is_some() {
        return crate::roll::keys(app, ctx);
    }
    let all = app.recorder.settings.mode != Mode::Basic;
    if all && pressed(M::NONE, Key::X) { app.show_mixer() }
    if all && pressed(M::NONE, Key::W) { app.automation.writing = !app.automation.writing }
    if pressed(M::NONE, Key::E) { app.edit_chosen() }
    if pressed(M::NONE, Key::S) { app.split() }
    if pressed(M::NONE, Key::F) { app.fit = true }
    if all && pressed(M::NONE, Key::L) { app.toggle_loop() }
    if pressed(M::NONE, Key::D) { app.repeat_chosen() }
    if all && pressed(M::NONE, Key::B) { app.toggle_bars() }
    if pressed(M::NONE, Key::C) { app.chapter_here() }
    crate::board::keys(app, ctx);
    if pressed(M::NONE, Key::Delete) || pressed(M::NONE, Key::Backspace) { app.remove() }
}
