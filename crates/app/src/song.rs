// SPDX-License-Identifier: GPL-3.0-or-later
//! Tempo, bars and loops, in the panel for music.

use dawcast_core::{Instrument, Tempo, TempoChange};
use dawcast_engine::guess_beats;
use eframe::egui::{self, RichText, Ui, vec2};

use crate::app::App;
use crate::{brand, guitar};

/// What a loop can be as long as with one click, in beats.
const USUAL: [u32; 6] = [1, 2, 4, 8, 16, 32];

impl App {
    /// Frames of the chosen clip's sound as it is now, if its file is there.
    fn chosen_sound(&mut self) -> Option<(u64, u64)> {
        let clip = self.chosen.and_then(|c| self.clip(c)).map(|c| (c.id, self.sounds.get(&c.source).map(|s| s.frames.len() as u64)));
        match clip {
            Some((id, Some(all))) => Some((id, all)),
            Some(_) => { self.say("The file of this clip is missing"); None }
            None => { self.say("Click a clip first"); None }
        }
    }

    /// With `None` the clip is an ordinary one again.
    pub fn loop_chosen(&mut self, beats: Option<u32>) {
        if self.recorder.busy() { return }
        let Some((id, all)) = self.chosen_sound() else { return };
        self.remember();
        if self.project.set_loop(id, all, beats) { self.after_history() }
    }

    pub fn toggle_loop(&mut self) {
        let Some(c) = self.chosen.and_then(|c| self.clip(c)) else { return self.say("Click a clip first") };
        if c.notes.is_some() { return self.say("Notes always follow the tempo. Drag the end of the clip to repeat them.") }
        if c.repeat.is_some() {
            self.loop_chosen(None);
            return self.say("An ordinary clip again, at its own tempo");
        }
        let beats = guess_beats(&c.source.name(), c.length as f64 / f64::from(self.project.rate), self.project.tempo_at(c.start).bpm);
        self.loop_chosen(Some(beats));
        self.say(format!("A loop of {beats} beats, which follows the tempo. Drag its end to repeat it."));
    }

    pub fn repeat_chosen(&mut self) {
        let Some(c) = self.chosen.filter(|c| self.clip(*c).is_some()) else { return self.say("Click a clip first") };
        self.remember();
        self.chosen = self.project.repeat_clip(c);
        self.changed();
    }

    pub fn toggle_bars(&mut self) {
        let s = &mut self.recorder.settings;
        s.bars = !s.bars;
        if let Err(e) = s.save() { self.complain(format!("The settings can't be saved: {e}")) }
    }
}

/// Where the tempo changes, and a button for one more.
fn changes(app: &mut App, ui: &mut Ui, half: f32) {
    let busy = app.recorder.busy();
    let (first, old) = (app.project.tempo, app.project.tempos.clone());
    let (mut new, mut gone, mut begins) = (old.clone(), None, false);
    for (n, c) in new.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            let mut bar = c.bar + 1;
            let r = ui.add_enabled(!busy, egui::DragValue::new(&mut bar).range(2..=9_999).speed(0.1).prefix("Bar ")).on_hover_text("The bar where this tempo begins");
            brand::name(ui, &r, &format!("Bar of tempo {}", n + 2));
            begins |= r.drag_started() || r.gained_focus();
            // Changes keep their order.
            let (low, high) = (n.checked_sub(1).map_or(1, |p| old[p].bar + 1), old.get(n + 1).map_or(u32::MAX, |x| x.bar - 1));
            c.bar = (bar - 1).clamp(low, high.max(low));
            let r = ui.add_enabled(!busy, egui::DragValue::new(&mut c.tempo.bpm).range(Tempo::RANGE).speed(0.5).max_decimals(1).suffix(" BPM")).on_hover_text("Beats in a minute from this bar on");
            brand::name(ui, &r, &format!("Tempo {}", n + 2));
            begins |= r.drag_started() || r.gained_focus();
            ui.add_enabled_ui(!busy, |ui| {
                let beats = c.tempo.beats;
                let l = egui::ComboBox::from_id_salt(("beats", n)).width(44.0).selected_text(format!("{beats}/4")).show_ui(ui, |ui| for b in 2..=7 { ui.selectable_value(&mut c.tempo.beats, b, format!("{b}/4")); });
                brand::name(ui, &l.response, &format!("Beats in a bar {}", n + 2));
                begins |= c.tempo.beats != beats;
            });
            let r = ui.add_enabled(!busy, egui::Button::new("x").min_size(vec2(22.0, 22.0))).on_hover_text("The tempo before goes on instead");
            brand::name(ui, &r, &format!("Remove tempo {}", n + 2));
            if r.clicked() { gone = Some(n) }
        });
    }
    let (bar, _) = app.project.times().bar(app.playhead() as f64);
    let there = bar == 0 || old.iter().any(|c| c.bar == bar);
    let b = egui::Button::new("Change tempo here");
    let r = ui.add_enabled_ui(!busy && !there, |ui| ui.add_sized([half * 2.0 + 4.0, 26.0], b)).inner;
    if r.on_hover_text("Another tempo from the bar at the playhead on").on_disabled_hover_text("Move the playhead to a later bar first").clicked() {
        new.push(TempoChange { bar, tempo: app.project.tempo_at(app.playhead()) });
        begins = true;
    }
    if let Some(n) = gone {
        new.remove(n);
        begins = true;
    }
    if begins { app.remember() }
    if new != old { app.set_tempos(first, new) }
}

pub fn panel(app: &mut App, ui: &mut Ui) {
    let busy = app.recorder.busy();
    let half = (ui.available_width() - 4.0) / 2.0;
    ui.spacing_mut().item_spacing = vec2(4.0, 5.0);
    ui.add_space(4.0);
    ui.separator();
    ui.label(brand::heading("Song", 14.0));
    guitar::tempo_row(app, ui);
    let toggle = |ui: &mut Ui, on: bool, text: &str, tip: &str| {
        let b = egui::Button::new(RichText::new(text).color(if on { brand::NAVY } else { brand::TEXT })).min_size(vec2(half, 26.0));
        ui.add(if on { b.fill(brand::GOLD) } else { b }).on_hover_text(tip).clicked()
    };
    ui.horizontal(|ui| {
        if toggle(ui, app.recorder.settings.bars, "Bars and beats", "Shows bars and beats instead of minutes, and clips are caught by them (B). Hold Alt to move freely.") { app.toggle_bars() }
        if toggle(ui, app.recorder.settings.metronome, "Metronome", "Clicks while it plays. They are never in a recording or an exported file.") {
            let s = &mut app.recorder.settings;
            s.metronome = !s.metronome;
            if let Err(e) = s.save() { app.complain(format!("The settings can't be saved: {e}")) }
        }
    });

    changes(app, ui, half);
    ui.add_enabled_ui(!busy, |ui| {
        let b = egui::ComboBox::from_id_salt("add instrument").width(ui.available_width() - 8.0).selected_text("Add an instrument").show_ui(ui, |ui| {
            for i in Instrument::ALL { if ui.selectable_label(false, i.name()).clicked() { app.add_instrument(i) } }
        });
        brand::name(ui, &b.response, "Add an instrument");
        b.response.on_hover_text("A new track for notes, with a first pattern at the playhead. You can choose a plugin afterwards.");
    });

    ui.add_space(4.0);
    ui.label(brand::heading("Chosen clip", 14.0));
    let Some(c) = app.chosen.and_then(|c| app.clip(c)).cloned() else {
        ui.label(RichText::new("Click a clip to loop it or to change its pitch.").color(brand::MUTED));
        return;
    };
    if c.notes.is_some() {
        ui.horizontal(|ui| {
            if ui.add_enabled(!busy, egui::Button::new("Open notes").min_size(vec2(half, 26.0))).on_hover_text("Edit the notes in the piano roll (double-click the clip)").clicked() { app.open_roll(c.id) }
            if ui.add_enabled(!busy, egui::Button::new("Once more").min_size(vec2(half, 26.0))).on_hover_text("The same clip again, right behind this one (D)").clicked() { app.repeat_chosen() }
        });
        return;
    }
    ui.add_enabled_ui(!busy, |ui| {
        ui.horizontal(|ui| {
            if toggle(ui, c.repeat.is_some(), "Loop", "The clip follows the tempo, and its end can be dragged to repeat it (L)") { app.toggle_loop() }
            ui.add_enabled_ui(c.repeat.is_some(), |ui| {
                let now = c.repeat.unwrap_or(4);
                let mut beats = now;
                let text = |n: u32| if n == 1 { "1 beat".into() } else { format!("{n} beats") };
                let list = egui::ComboBox::from_id_salt("loop beats").width(half - 8.0).selected_text(text(now)).show_ui(ui, |ui| {
                    for n in USUAL.into_iter().chain([3, 6, 12, 24]) { ui.selectable_value(&mut beats, n, text(n)); }
                });
                brand::name(ui, &list.response, "Beats of the loop");
                list.response.on_hover_text("How many beats the sound has. If it plays at half or double speed, choose the next number.");
                if beats != now { app.loop_chosen(Some(beats)) }
            });
        });
        ui.horizontal(|ui| {
            let old = c.source.cents();
            let id = egui::Id::unique(("pitch", c.id));
            let mut pitch = ui.data(|d| d.get_temp(id)).unwrap_or(f64::from(old) / 100.0);
            let r = ui.add_sized([half, 26.0], egui::DragValue::new(&mut pitch).range(-24.0..=24.0).speed(0.05).max_decimals(2).prefix("Pitch ").suffix(" st"));
            brand::name(ui, &r, "Pitch of the clip");
            let r = r.on_hover_text("Semitones up or down; the length stays. Drag, or click to type.");
            // Made when the hand lets go, as the whole sound is made anew.
            if r.changed() { ui.data_mut(|d| { d.insert_temp(id, pitch); }) }
            let wanted = ui.data(|d| d.get_temp::<f64>(id));
            if let Some(p) = wanted.filter(|_| !r.dragged() && !r.has_focus()) {
                ui.data_mut(|d| d.remove::<f64>(id));
                let cents = (p * 100.0).round() as i32;
                if cents != old && let Some((clip, all)) = app.chosen_sound() {
                    app.remember();
                    if app.project.set_pitch(clip, all, cents) { app.after_history() }
                }
            }
            if ui.add(egui::Button::new("Once more").min_size(vec2(half, 26.0))).on_hover_text("The same clip again, right behind this one (D)").clicked() { app.repeat_chosen() }
        });
    });
}
