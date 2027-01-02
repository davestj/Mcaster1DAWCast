// SPDX-License-Identifier: GPL-3.0-or-later
//! The panel for podcasts: who talks into which microphone, music, chapters, notes and loudness.

use std::path::PathBuf;

use dawcast_core::{PluginFormat, Role};
use dawcast_engine::{Format, Target};
use eframe::egui::{self, RichText, Ui, vec2};

use crate::app::{App, FILES};
use crate::brand;
use crate::keep::Mode;
use crate::record::Goes;

/// What podcasts are made for, in LUFS.
const WANTED: f64 = -16.0;

/// An effect, the preset to begin with, and values that differ from it.
pub type Link = (&'static str, usize, &'static [(usize, f32)]);

/// Thumps and clicks go first, then the voice is evened out, and in the end everyone is equally loud.
const VOICE: [Link; 4] = [("mc1.podcast.plosive", 0, &[]), ("mc1.podcast.mouth_click", 2, &[]), ("mc1.channel.286s", 2, &[]), ("mc1.podcast.loudness_match", 1, &[(0, -18.0)])];
/// For guests who talk over the internet.
const REMOTE: [Link; 3] = [("mc1.podcast.remote_restore", 3, &[]), ("mc1.channel.286s", 2, &[]), ("mc1.podcast.loudness_match", 1, &[(0, -18.0)])];
const MUSIC: [Link; 1] = [("mc1.podcast.stinger", 0, &[])];
const MASTER: [Link; 1] = [("mc1.dynamics.limiter", 0, &[(1, -1.5)])];

/// What a measured loudness means for a podcast.
pub fn advice(loudness: f64, peak: f64) -> &'static str {
    if peak > -0.1 {
        "Peaks are too high: turn the master down."
    } else if (loudness - WANTED).abs() <= 1.0 {
        "That's right for podcasts."
    } else {
        "Export brings it to -16."
    }
}

fn clock(frame: u64, rate: u32) -> String {
    let s = frame / u64::from(rate);
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

impl App {
    pub fn add_links(&mut self, strip: u64, links: &[Link], key: Option<u64>) {
        for (id, preset, own) in links {
            let Some(about) = mc1::find(id) else { continue };
            let mut values = about.preset(*preset);
            own.iter().for_each(|(n, v)| values[*n] = *v);
            let new = self.project.add_plugin(strip, PluginFormat::Mc1, id, about.name);
            self.project.inserts_mut().filter(|i| Some(i.id) == new).for_each(|i| {
                i.set_values(&values);
                i.key = key.filter(|_| about.keyed.is_some());
            });
        }
    }

    /// The bus everyone who talks goes to.
    fn voices(&self) -> Option<u64> {
        self.project.tracks.iter().filter(|t| t.talks()).find_map(|t| t.output)
    }

    fn add_voice(&mut self, name: &str, role: Role, inputs: Vec<usize>, bus: u64, links: &[Link]) {
        let id = self.project.add_track(name, role);
        if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == id) { (t.output, t.inputs) = (Some(bus), inputs) }
        self.add_links(id, links, None);
    }

    /// Tracks for host, guest and music, with their effects, beside what is already there. One step of undo.
    pub fn begin_show(&mut self) {
        self.recorder.settings.mode = Mode::Podcaster;
        if self.project.tracks.iter().any(|t| t.role.is_some()) { return }
        self.keep_settings();
        self.remember();
        let bus = self.project.add_bus();
        self.project.buses.iter_mut().filter(|b| b.id == bus).for_each(|b| b.name = "Voices".into());
        self.add_voice("Host", Role::Host, vec![0], bus, &VOICE);
        let second = if self.recorder.inputs() > 1 { vec![1] } else { Vec::new() };
        self.add_voice("Guest", Role::Guest, second, bus, &VOICE);
        let music = self.project.add_track("Music", Role::Music);
        self.add_links(music, &MUSIC, Some(bus));
        if self.project.pads.is_empty() && !self.recorder.settings.pads.is_empty() {
            self.project.pads.clone_from(&self.recorder.settings.pads);
            self.project.board();
            self.load_pads();
        }
        if self.project.master.is_empty() { self.add_links(dawcast_core::MASTER, &MASTER, None) }
        self.target = Target { loudness: Some(WANTED), ..Target::new(Format::Mp3) };
        self.after_history();
        self.say("Your show is ready. Choose microphones on the right, then press Record.");
    }

    fn add_guest(&mut self, remote: bool) {
        let Some(bus) = self.voices() else { return };
        self.remember();
        let names = |n: &usize| self.project.tracks.iter().all(|t| t.name != format!("Guest {n}"));
        let n = (2..).find(names).unwrap_or(2);
        let used: Vec<usize> = self.project.tracks.iter().flat_map(|t| t.inputs.clone()).collect();
        let free = (0..self.recorder.inputs()).find(|i| !used.contains(i));
        self.add_voice(&format!("Guest {n}"), Role::Guest, free.into_iter().collect(), bus, if remote { &REMOTE } else { &VOICE });
        self.after_history();
    }

    /// Onto the track for music, at the playhead.
    pub fn add_music(&mut self, file: PathBuf) {
        let Some(track) = self.project.tracks.iter().find(|t| t.role == Some(Role::Music)).map(|t| t.id) else { return };
        let at = self.playhead();
        if let Some(s) = self.sounds.get(&file.as_path().into()).filter(|_| self.project.files().contains(&file)) {
            // The same music again, such as at the end.
            let length = s.frames.len() as u64;
            self.remember();
            self.chosen = self.project.add_take(track, &file, length, 0, at);
            return self.after_history();
        }
        self.recorder.fresh = true;
        self.recorder.takes.insert(file.clone(), Goes { first: at as i64, from: at, track: Some(track) });
        self.load(file);
    }

    pub fn chapter_here(&mut self) {
        if self.recorder.settings.mode != Mode::Podcaster { return }
        let (at, before) = (self.playhead(), self.project.clone());
        if self.project.add_chapter(at, "") {
            self.history.remember(before);
        } else {
            self.say("There is a chapter here already");
        }
    }

    pub fn modes(&mut self, ui: &mut Ui) {
        let mut mode = self.recorder.settings.mode;
        let all = [(Mode::Basic, "Basic", "Record, cut, clean up and export, with large buttons"), (Mode::Pro, "Pro", "Music and mastering: the master and its plugins"), (Mode::Guitar, "Guitar", "Play guitar or bass through an amp: tuner, click and recording"),
            (Mode::Podcaster, "Podcaster", "Shows with host, guests and music: microphones, chapters, notes and loudness"), (Mode::Publishing, "Publishing", "Send finished files to your server, WordPress or blog")];
        for row in all.chunks(3) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                let wide = (ui.available_width() - 3.0 * (row.len() - 1) as f32) / row.len() as f32;
                for (m, name, tip) in row {
                    let on = mode == *m;
                    let b = egui::Button::new(brand::heading(name, 12.0).color(if on { brand::NAVY } else { brand::TEXT })).fill(if on { brand::GOLD } else { brand::ACCENT_BG });
                    let r = ui.add_sized([wide, 24.0], b).on_hover_text(*tip);
                    brand::name(ui, &r, &format!("{name} mode"));
                    if r.clicked() { mode = *m }
                }
            });
        }
        ui.add_space(8.0);
        if mode != self.recorder.settings.mode {
            self.recorder.settings.mode = mode;
            if mode == Mode::Basic {
                self.mixer.open = false;
                self.automation.shown.clear();
                self.automation.writing = false;
            }
            if let Err(e) = self.recorder.settings.save() { self.complain(format!("The settings can't be saved: {e}")) }
        }
    }

    /// Takes over what was typed. All of it until the field is left is one step of undo.
    fn typed(&mut self, r: &egui::Response, change: impl FnOnce(&mut dawcast_core::Project)) {
        if r.changed() {
            if self.typing != Some(r.id) {
                self.remember();
                self.typing = Some(r.id);
            }
            change(&mut self.project);
        }
        if r.lost_focus() && self.typing == Some(r.id) { self.typing = None }
    }
}

fn title(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(brand::heading(text, 14.0));
}

pub fn panel(app: &mut App, ui: &mut Ui) {
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 5.0;
        if app.project.tracks.iter().any(|t| t.role.is_some()) { show(app, ui) } else { begin(app, ui) }
    });
}

fn begin(app: &mut App, ui: &mut Ui) {
    ui.label(brand::heading("Your podcast", 18.0));
    ui.label("Host, guest and music each get a track, with effects that fit. Music goes down while somebody talks.");
    ui.add_space(6.0);
    let b = egui::Button::new(brand::heading("New show", 14.0).color(brand::NAVY)).fill(brand::GOLD);
    if ui.add_sized([ui.available_width(), 34.0], b).on_hover_text("Adds the tracks to this project. What is there stays.").clicked() { app.begin_show() }
}

fn show(app: &mut App, ui: &mut Ui) {
    let rate = app.project.rate;
    let busy = app.recorder.busy();
    ui.label(brand::heading("Who talks", 14.0));
    let inputs = app.recorder.inputs().min(16);
    for t in app.project.tracks.iter().filter(|t| t.talks()).cloned().collect::<Vec<_>>() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            let mut name = t.name.clone();
            let r = ui.add(egui::TextEdit::singleline(&mut name).desired_width(82.0)).on_hover_text("The name of the track and of its recordings");
            brand::name(ui, &r, &format!("Name of {}", t.name));
            app.typed(&r, |p| p.tracks.iter_mut().filter(|x| x.id == t.id).for_each(|x| x.name.clone_from(&name)));
            let text = |i: &[usize]| if i.is_empty() { "No mic".into() } else { format!("Mic {}", i.iter().map(|c| (c + 1).to_string()).collect::<Vec<_>>().join("+")) };
            let mut now = t.inputs.clone();
            ui.add_enabled_ui(!busy, |ui| {
                let c = egui::ComboBox::from_id_salt(("mic", t.id)).width(74.0).selected_text(text(&now)).show_ui(ui, |ui| {
                    for i in [Vec::new()].into_iter().chain((0..inputs).map(|c| vec![c])) {
                        let name = text(&i);
                        ui.selectable_value(&mut now, i, name);
                    }
                });
                brand::name(ui, &c.response, &format!("Microphone of {}", t.name));
                c.response.on_hover_text("Which input of the device at the top is recorded on this track");
            });
            if now != t.inputs {
                app.remember();
                app.project.tracks.iter_mut().filter(|x| x.id == t.id).for_each(|x| x.inputs.clone_from(&now));
            }
            let (rect, m) = ui.allocate_exact_size(vec2(26.0, 10.0), egui::Sense::hover());
            let id = ui.scope_id().with(("level", t.id));
            let level = app.recorder.peak(&t.inputs).map_or(0.0, |p| p.max(ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(0.0) * 0.85));
            ui.data_mut(|d| d.insert_temp(id, level));
            let part = ((20.0 * level.max(1e-5).log10() + 60.0) / 60.0).clamp(0.0, 1.0);
            ui.painter().rect_filled(rect, 3.0, brand::SCREEN);
            ui.painter().rect_filled(egui::Rect::from_min_size(rect.min, vec2(rect.width() * part, rect.height())), 3.0, if level > 0.98 { brand::RED } else if level > 0.5 { brand::GOLD } else { brand::GREEN });
            m.on_hover_text("Level of this microphone while the input is on. Press Test at the top, then speak.");
            if t.role == Some(Role::Guest) {
                let r = ui.add_enabled(!busy, egui::Button::new("x").min_size(vec2(20.0, 20.0))).on_hover_text("Take this guest and the recordings on the track out of the show. The files stay.");
                brand::name(ui, &r, &format!("Remove {}", t.name));
                if r.clicked() {
                    app.keep_settings();
                    app.remember();
                    app.project.remove_track(t.id);
                    app.after_history();
                }
            }
        });
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let wide = (ui.available_width() - 4.0) / 2.0;
        for (remote, name, tip) in [(false, "Add guest", "A guest beside you, with a microphone of their own"), (true, "Remote guest", "A guest from a call: less room, noise and hum")] {
            if ui.add_enabled(!busy && app.project.tracks.iter().any(|t| t.talks()), egui::Button::new(name).min_size(vec2(wide, 26.0))).on_hover_text(tip).clicked() { app.add_guest(remote) }
        }
    });
    let music = app.project.tracks.iter().any(|t| t.role == Some(Role::Music));
    let wide = [ui.available_width(), 26.0];
    if ui.add_enabled_ui(music && !busy, |ui| ui.add_sized(wide, egui::Button::new("Add music here"))).inner.on_hover_text("Put a music file on the music track, at the playhead. It goes down while somebody talks.").clicked()
        && let Some(f) = rfd::FileDialog::new().add_filter("Sound", &FILES).pick_file()
    {
        app.add_music(f);
    }

    title(ui, "Live");
    crate::air::show(app, ui);

    crate::board::show(app, ui);

    title(ui, "Chapters");
    let (mut gone, mut to) = (None, None);
    for (n, c) in app.project.chapters.clone().into_iter().enumerate() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            let b = egui::Button::new(RichText::new(clock(c.at, rate)).monospace().size(11.5)).min_size(vec2(54.0, 20.0));
            let r = ui.add(b).on_hover_text("Go there");
            brand::name(ui, &r, &format!("Go to chapter {}", n + 1));
            if r.clicked() { to = Some(c.at) }
            let mut text = c.title.clone();
            let r = ui.add(egui::TextEdit::singleline(&mut text).hint_text(format!("Chapter {}", n + 1)).desired_width(136.0)).on_hover_text("What this part is about");
            brand::name(ui, &r, &format!("Title of chapter {}", n + 1));
            app.typed(&r, |p| p.chapters[n].title = text);
            let r = ui.add(egui::Button::new("x").min_size(vec2(20.0, 20.0))).on_hover_text("Remove this chapter; the sound stays");
            brand::name(ui, &r, &format!("Remove chapter {}", n + 1));
            if r.clicked() { gone = Some(n) }
        });
    }
    if let Some(n) = gone {
        app.remember();
        app.project.chapters.remove(n);
    }
    if let Some(at) = to { app.seek(at, true) }
    if ui.add_sized([ui.available_width(), 26.0], egui::Button::new("Add chapter here")).on_hover_text("Begins at the playhead (C). Players show chapters of MP3, M4A, Opus, Vorbis and FLAC files.").clicked() { app.chapter_here() }

    title(ui, "Show notes");
    let mut notes = app.project.notes.clone();
    let r = ui.add(egui::TextEdit::multiline(&mut notes).desired_rows(3).desired_width(f32::INFINITY).hint_text("What this episode is about")).on_hover_text("Kept in the project, and in the file as its description");
    brand::name(ui, &r, "Notes for listeners");
    app.typed(&r, |p| p.notes = notes);
    if ui.add_sized([ui.available_width(), 26.0], egui::Button::new("Copy notes and chapters")).on_hover_text("As text with times, for your website, YouTube or a podcast host").clicked() {
        ui.ctx().copy_text(app.project.told_notes());
        app.say("Notes and chapters are copied");
    }

    title(ui, "Finish");
    let ready = app.can_export() && !busy;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let wide = (ui.available_width() - 4.0) / 2.0;
        if ui.add_enabled(ready, egui::Button::new("Check loudness").min_size(vec2(wide, 30.0))).on_hover_text("Measures the whole mix, with all effects").clicked() { app.check_loudness() }
        let gold = egui::Button::new(brand::heading("Export episode", 12.5).color(brand::NAVY)).fill(brand::GOLD).min_size(vec2(wide, 30.0));
        if ui.add_enabled(ready, gold).on_hover_text("At -16 LUFS, with title, cover, notes and chapters").clicked() {
            app.target.loudness = Some(WANTED);
            app.ask_for_export();
        }
    });
    let text = if app.mixer.open && app.wave.is_none() { "Show tracks" } else { "Show mixer" };
    if ui.add_sized([ui.available_width(), 26.0], egui::Button::new(text)).on_hover_text("Change between the tracks and the mixer, where every effect can be opened (X)").clicked() { app.show_mixer() }
}
