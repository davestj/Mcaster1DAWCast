// SPDX-License-Identifier: GPL-3.0-or-later
//! The panel for guitar sessions: plugging in, tuning, hearing the amp, and recording to a click.

use std::time::{Duration, Instant};

use dawcast_core::{PluginFormat, Role, Tempo};
use dawcast_engine::{asio, Beat, Link, OutputSettings, Through};
use eframe::egui::{self, Align2, FontId, RichText, Sense, Stroke, Ui, pos2, vec2};
use mc1::smith;

use crate::app::App;
use crate::brand;
use crate::keep::Mode;
use crate::panels;

/// How loud firm strumming should be in front of the amp, as a share of full level: about what pickups give in volts.
const FIRM: f32 = 0.35;
/// Seconds of strumming that are listened to.
const STRUM: u64 = 5;
const SMITH: &str = "mc1.guitar.smith";
/// Blocks that can be asked for. Smaller ones are faster, if the device keeps up.
const BLOCKS: [u32; 5] = [32, 64, 128, 256, 512];
pub const USUAL: u32 = 64;

/// What the running sound was made for. If that changes, it begins anew.
#[derive(Clone, PartialEq)]
struct Setup {
    track: u64,
    device: String,
    rate: u32,
    inputs: Vec<usize>,
    effects: Vec<(u64, String)>,
    output: Option<String>,
    buffer: u32,
}

#[derive(Default)]
pub struct Session {
    track: Option<u64>,
    through: Option<(Setup, Through)>,
    peak: f32,
    /// While strumming is listened to: until when, and the highest level so far.
    matching: Option<(Instant, f32)>,
    taps: Vec<Instant>,
}

impl App {
    /// The guitar or bass that is played and recorded.
    pub fn guitar(&self) -> Option<&dawcast_core::Track> {
        let all = || self.project.tracks.iter().filter(|t| t.role.is_some_and(Role::strings));
        all().find(|t| Some(t.id) == self.session.track).or_else(|| all().next())
    }

    /// A track for a guitar or a bass, with an amp on it. One step of undo.
    pub fn add_guitar(&mut self, bass: bool) {
        self.recorder.settings.mode = Mode::Guitar;
        self.keep_settings();
        self.remember();
        let word = if bass { "Bass" } else { "Guitar" };
        let free = |n: &usize| { let name = if *n == 1 { word.into() } else { format!("{word} {n}") }; self.project.tracks.iter().all(|t| t.name != name) };
        let n = (1..).find(free).unwrap_or(1);
        let name = if n == 1 { word.into() } else { format!("{word} {n}") };
        let id = self.project.add_track(&name, if bass { Role::Bass } else { Role::Guitar });
        let input = self.recorder.settings.channels.first().copied().unwrap_or(0);
        self.project.tracks.iter_mut().filter(|t| t.id == id).for_each(|t| t.inputs = vec![input]);
        let preset = smith::ABOUT.presets.iter().position(|p| p.0 == if bass { "Round bass" } else { "Clean and open" }).unwrap_or(0);
        self.add_links(id, &[(SMITH, preset, &[])], None);
        self.session.track = Some(id);
        self.after_history();
        self.say(format!("{name} is ready. Plug it in, then press Plug in on the right."));
    }

    fn smith(&self) -> Option<&dawcast_core::Insert> {
        self.guitar()?.inserts.iter().find(|i| i.format == PluginFormat::Mc1 && i.plugin == SMITH)
    }

    fn set_smith(&mut self, values: &[f32]) {
        let Some(id) = self.smith().map(|i| i.id) else { return };
        self.project.inserts_mut().filter(|i| i.id == id).for_each(|i| i.set_values(values));
        self.changed();
    }

    /// A captured amp that was dropped on the window: into its folder, and onto the guitar if there is one.
    pub fn add_capture(&mut self, file: &std::path::Path) {
        let name = file.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let number = match smith::files::Sort::Amps.take(file) {
            Ok(n) => n,
            Err(e) => return self.complain(format!("{name} can't be copied: {e}")),
        };
        let Some(values) = self.smith().map(|i| smith::ABOUT.complete(&i.values())).filter(|_| self.recorder.settings.mode == Mode::Guitar) else {
            return self.say(format!("{name} is in the list of captured amps in GuitarSmith"));
        };
        self.remember();
        let mut values = values;
        values[smith::at::CAPTURE] = number as f32;
        self.set_smith(&values);
        self.say(format!("You play through {name}"));
    }

    /// Keeps the live sound as the project and the settings say, in every frame.
    pub fn run_session(&mut self) {
        // New settings in the driver's own window: everything opens again with them.
        if asio::changed() && self.recorder.settings.mode == Mode::Guitar && !self.recorder.busy() {
            self.session.through = None;
            (self.recorder.input, self.recorder.format) = (None, None);
            self.recorder.arm();
            self.say("The sound device has new settings");
        }
        let clicks = self.beat(false).clicks;
        if let Some(p) = &self.player { p.set_clicks(clicks) }
        let wanted = self.guitar().filter(|t| self.recorder.settings.mode == Mode::Guitar && !t.inputs.is_empty()).and_then(|t| {
            let format = self.recorder.format.as_ref().filter(|_| self.recorder.input.is_some())?;
            if t.inputs.iter().any(|i| *i >= usize::from(format.inputs)) { return None }
            let links: Vec<Link> = t.inserts.iter().filter(|i| i.format == PluginFormat::Mc1).map(|i| Link { id: i.id, plugin: i.plugin.clone(), values: i.values(), bypass: i.bypass }).collect();
            let setup = Setup {
                track: t.id, device: format.id.clone(), rate: format.rate, inputs: t.inputs.clone(), effects: links.iter().map(|l| (l.id, l.plugin.clone())).collect(),
                output: self.recorder.settings.output.clone(), buffer: self.recorder.settings.guitar_buffer.unwrap_or(USUAL),
            };
            let volume = if self.recorder.settings.hear_guitar && self.options.record.is_none() && self.options.play.is_none() { dawcast_core::gain(t.gain) } else { 0.0 };
            Some((setup, links, volume))
        });
        let Some((setup, links, volume)) = wanted else {
            self.session.through = None;
            return;
        };
        if self.session.through.as_ref().is_none_or(|t| t.0 != setup) {
            // The old one has to let go of the device first.
            self.session.through = None;
            let (Some(input), Some(format)) = (&self.recorder.input, &self.recorder.format) else { return };
            let output = OutputSettings { device: setup.output.clone(), buffer: Some(setup.buffer) };
            let through = Through::start(input, format, setup.inputs.clone(), links.clone(), &output, volume);
            self.session.through = Some((setup, through));
        }
        let mut trouble = None;
        if let Some((_, t)) = &mut self.session.through {
            t.change(&links);
            t.volume(volume);
            trouble = t.problem();
            // One input is heard in the middle, and so is quieter there than in the interface.
            let peak = t.peak() * std::f32::consts::SQRT_2;
            self.session.peak = peak.max(self.session.peak * 0.9);
            if let Some((_, most)) = &mut self.session.matching { *most = most.max(peak) }
        }
        if let Some(e) = trouble {
            self.recorder.settings.hear_guitar = false;
            self.session.through = None;
            self.recorder.input = None;
            self.recorder.format = None;
            self.complain(format!("The guitar can't be heard: {e}"));
        }
        if let Some((until, most)) = self.session.matching && Instant::now() >= until {
            self.session.matching = None;
            self.matched(most);
        }
    }

    /// Strumming reached this level: from now on the amp gets what it would from the guitar itself.
    fn matched(&mut self, most: f32) {
        if most < 0.003 { return self.complain("No guitar was heard. Check the cable, the input, and the gain of your interface.") }
        if most > 0.985 { return self.complain("Your interface is too loud: turn its gain down and try again") }
        let Some(values) = self.smith().map(|i| smith::ABOUT.complete(&i.values())) else { return };
        self.remember();
        let mut values = values;
        values[smith::at::LEVEL] = (20.0 * (FIRM * std::f32::consts::SQRT_2 / most).log10()).clamp(-24.0, 24.0);
        self.set_smith(&values);
        self.say(format!("Matched: Guitar Level is {:+.1} dB", values[smith::at::LEVEL]));
    }

    /// For test runs: milliseconds from string to ear, and how often there was nothing to play.
    pub fn guitar_delay(&self) -> Option<(f32, u64)> {
        let t = &self.session.through.as_ref()?.1;
        Some((t.delay()?, t.gaps()))
    }

    /// What one of our effects shows: the live sound if the guitar goes through it, otherwise what plays.
    pub fn effect_sees(&self, id: u64) -> [f32; 16] {
        let live = self.session.through.as_ref().and_then(|t| t.1.sees(id));
        live.or_else(|| self.strip_meters().map(|m| m.seen(id))).unwrap_or([0.0; 16])
    }

    /// Clicks while it plays, and bars that are counted before a recording.
    pub fn beat(&self, records: bool) -> Beat {
        let s = &self.recorder.settings;
        let music = matches!(s.mode, Mode::Guitar | Mode::Pro);
        Beat { count: if records && (s.mode == Mode::Guitar || self.hands.from.is_some()) { s.count_in.unwrap_or(1) } else { 0 }, clicks: s.metronome && (music || self.hands.from.is_some()) }
    }

    fn set_tempo(&mut self, tempo: Tempo) {
        self.set_tempos(tempo, self.project.tempos.clone());
    }

    /// Loops and notes come along, and what plays goes on at the same beat.
    pub fn set_tempos(&mut self, first: Tempo, changes: Vec<dawcast_core::TempoChange>) {
        let beat = self.project.times().beat(self.playhead() as f64);
        self.project.set_tempos(first, changes);
        if !self.project.tracks.iter().flat_map(|t| &t.clips).any(|c| c.repeat.is_some()) { return self.changed() }
        self.after_history();
        self.seek(self.project.times().frame(beat).round() as u64, true);
    }

    /// The speed of the last taps.
    fn tap(&mut self) {
        let now = Instant::now();
        let taps = &mut self.session.taps;
        if taps.last().is_some_and(|t| now - *t > Duration::from_secs(2)) { taps.clear() }
        taps.push(now);
        if taps.len() > 8 { taps.remove(0); }
        let (first, n) = (taps[0], taps.len() - 1);
        if n < 1 { return self.say("Tap on") }
        let bpm = (60.0 * n as f64 / (now - first).as_secs_f64()).round().clamp(*Tempo::RANGE.start(), *Tempo::RANGE.end());
        if n == 1 { self.remember() }
        self.set_tempo(Tempo { bpm, ..self.project.tempo });
    }
}

fn title(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(brand::heading(text, 14.0));
}

pub fn panel(app: &mut App, ui: &mut Ui) {
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 5.0;
        if app.guitar().is_some() { session(app, ui) } else { begin(app, ui) }
    });
}

fn begin(app: &mut App, ui: &mut Ui) {
    ui.label(brand::heading("Guitar session", 18.0));
    ui.label("Plug your guitar or bass into an audio interface, choose an amp, tune, and record to a click. The clean guitar is recorded, so you can change the amp later.");
    ui.add_space(6.0);
    for (bass, name) in [(false, "New guitar session"), (true, "New bass session")] {
        let b = egui::Button::new(brand::heading(name, 14.0).color(brand::NAVY)).fill(brand::GOLD);
        if ui.add_sized([ui.available_width(), 34.0], b).on_hover_text("Adds a track with GuitarSmith to this project. What is there stays.").clicked() { app.add_guitar(bass) }
    }
}

fn session(app: &mut App, ui: &mut Ui) {
    let Some(t) = app.guitar().cloned() else { return };
    let busy = app.recorder.busy();
    let wide = ui.available_width();
    let half = (wide - 4.0) / 2.0;
    let before = app.recorder.settings.clone();
    ui.spacing_mut().item_spacing.x = 4.0;

    ui.label(brand::heading("You play", 14.0));
    ui.add_enabled_ui(!busy, |ui| {
        let all: Vec<(u64, String)> = app.project.tracks.iter().filter(|t| t.role.is_some_and(Role::strings)).map(|t| (t.id, t.name.clone())).collect();
        ui.horizontal(|ui| {
            let mut now = t.id;
            let c = egui::ComboBox::from_id_salt("player").width(half - 8.0).truncate().selected_text(&t.name).show_ui(ui, |ui| for (id, name) in &all { ui.selectable_value(&mut now, *id, name); });
            brand::name(ui, &c.response, "Instrument");
            c.response.on_hover_text("The track that you play on and record");
            app.session.track = Some(now);
            let text = |i: &[usize]| i.first().map_or("No input".into(), |c| format!("Input {}", c + 1));
            let mut inputs = t.inputs.clone();
            let c = egui::ComboBox::from_id_salt("plug").width(half - 8.0).truncate().selected_text(text(&inputs)).show_ui(ui, |ui| {
                for i in (0..app.recorder.inputs().min(16)).map(|c| vec![c]) {
                    let name = text(&i);
                    ui.selectable_value(&mut inputs, i, name);
                }
            });
            brand::name(ui, &c.response, "Plugged into");
            c.response.on_hover_text("Where the cable goes into your interface. Choose the interface beside In, at the top.");
            if inputs != t.inputs {
                app.remember();
                app.project.tracks.iter_mut().filter(|x| x.id == t.id).for_each(|x| x.inputs.clone_from(&inputs));
            }
        });
        ui.horizontal(|ui| {
            for (bass, name) in [(false, "Add guitar"), (true, "Add bass")] {
                if ui.add(egui::Button::new(name).min_size(vec2(half, 26.0))).on_hover_text("Another track with an amp of its own").clicked() { app.add_guitar(bass) }
            }
        });
    });
    let on = app.recorder.input.is_some();
    ui.horizontal(|ui| {
        let b = egui::Button::new(brand::heading(if on { "Plugged in" } else { "Plug in" }, 13.0).color(brand::NAVY)).min_size(vec2(half, 30.0));
        let r = ui.add_enabled(!busy, b.fill(if on { brand::GREEN } else { brand::GOLD })).on_hover_text("Turns the input on, for the tuner, the level and the amp. Press again to turn it off.");
        brand::name(ui, &r, "Plug in");
        if r.clicked() {
            if on { (app.recorder.input, app.recorder.format) = (None, None) } else { app.recorder.arm() }
        }
        let hear = app.recorder.settings.hear_guitar;
        let b = egui::Button::new(brand::heading(if hear { "You hear it" } else { "Hear the amp" }, 13.0).color(if hear { brand::NAVY } else { brand::TEXT })).min_size(vec2(half, 30.0));
        let r = ui.add(if hear { b.fill(brand::GOLD) } else { b }).on_hover_text("Plays your guitar through the amp while you play. With a microphone instead of a cable, use headphones, or it howls.");
        brand::name(ui, &r, "Hear the amp");
        if r.clicked() { app.recorder.settings.hear_guitar = !hear }
    });
    tuner(app, ui, t.role == Some(Role::Bass));
    level(app, ui, half);

    title(ui, "Amp");
    if let Some(i) = app.smith().cloned() {
        let old = smith::ABOUT.complete(&i.values());
        let mut values = old.clone();
        ui.horizontal(|ui| {
            ui.set_max_width(wide);
            panels::presets(ui, &smith::ABOUT, &mut values);
            if ui.add(egui::Button::new("Open amp").min_size(vec2(ui.available_width(), 24.0))).on_hover_text("The amp, its microphones and the pedals, in 3D").clicked() && !app.mixer.effects.contains(&i.id) { app.mixer.effects.push(i.id) }
        });
        if values != old {
            // What belongs to the guitar and the interface stays as it was matched.
            values[smith::at::LEVEL] = old[smith::at::LEVEL];
            app.remember();
            app.set_smith(&values);
        }
    } else if ui.add_sized([wide, 26.0], egui::Button::new("Add GuitarSmith")).on_hover_text("Puts the amp back on this track").clicked() {
        app.keep_settings();
        app.remember();
        app.add_links(t.id, &[(SMITH, 0, &[])], None);
        app.after_history();
    }

    title(ui, "Click");
    tempo_row(app, ui);
    ui.horizontal(|ui| {
        let s = &mut app.recorder.settings;
        let b = egui::Button::new(RichText::new("Metronome").color(if s.metronome { brand::NAVY } else { brand::TEXT })).min_size(vec2(half, 26.0));
        if ui.add(if s.metronome { b.fill(brand::GOLD) } else { b }).on_hover_text("Clicks while it plays. They are never in a recording or an exported file.").clicked() { s.metronome = !s.metronome }
        let mut count = s.count_in.unwrap_or(1);
        let text = |n: u32| match n { 0 => "No count-in".into(), 1 => "Count 1 bar".into(), n => format!("Count {n} bars") };
        let c = egui::ComboBox::from_id_salt("count").width(half - 8.0).truncate().selected_text(text(count)).show_ui(ui, |ui| for n in [0, 1, 2, 4] { ui.selectable_value(&mut count, n, text(n)); });
        brand::name(ui, &c.response, "Count-in");
        c.response.on_hover_text("Clicks before a recording begins");
        if Some(count) != s.count_in && count != s.count_in.unwrap_or(1) { s.count_in = Some(count) }
    });

    ui.add_space(4.0);
    let counting = app.counting();
    let text = match counting { Some((n, _)) => format!("{n}"), None if busy => "Stop recording".into(), None => "Record guitar".into() };
    let b = egui::Button::new(brand::heading(&text, 15.0).color(brand::WHITE)).fill(brand::RED);
    let r = ui.add_sized([wide, 38.0], b).on_hover_text("Records the clean guitar at the playhead (R). You hear it through the amp, and can change the amp later.");
    brand::name(ui, &r, "Record guitar");
    if r.clicked() { app.record() }

    title(ui, "Delay");
    delay(app, ui, half);
    if app.recorder.settings != before && let Err(e) = app.recorder.settings.save() { app.complain(format!("The settings can't be saved: {e}")) }
}

/// Tempo, beats in a bar, and a button to tap along with.
pub fn tempo_row(app: &mut App, ui: &mut Ui) {
    let busy = app.recorder.busy();
    let tempo = app.project.tempo;
    let mut new = tempo;
    ui.horizontal(|ui| {
        let r = ui.add_sized([72.0, 26.0], egui::DragValue::new(&mut new.bpm).range(Tempo::RANGE).speed(0.5).max_decimals(1).suffix(" BPM")).on_hover_text("Beats in a minute. Drag, or click to type.");
        brand::name(ui, &r, "Tempo");
        if (r.drag_started() || r.gained_focus()) && !busy { app.remember() }
        ui.add_enabled_ui(!busy, |ui| {
            let c = egui::ComboBox::from_id_salt("beats").width(44.0).selected_text(format!("{}/4", new.beats)).show_ui(ui, |ui| for n in 2..=7 { ui.selectable_value(&mut new.beats, n, format!("{n}/4")); });
            brand::name(ui, &c.response, "Beats in a bar");
            c.response.on_hover_text("Beats in a bar. The first one clicks higher.");
        });
        if ui.add_enabled(!busy, egui::Button::new("Tap").min_size(vec2(ui.available_width(), 26.0))).on_hover_text("Tap along with the song to find its tempo").clicked() {
            app.tap();
            new = app.project.tempo;
        }
    });
    if new != app.project.tempo && !busy { app.set_tempo(new) }
}

/// Strings in standard tuning, from the lowest, in hertz.
const GUITAR: [(&str, f32); 6] = [("E", 82.41), ("A", 110.0), ("D", 146.83), ("G", 196.0), ("B", 246.94), ("E", 329.63)];
const BASS: [(&str, f32); 4] = [("E", 41.2), ("A", 55.0), ("D", 73.42), ("G", 98.0)];

fn tuner(app: &App, ui: &mut Ui, bass: bool) {
    const NOTES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 74.0), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 6.0, brand::SCREEN);
    let hertz = app.session.through.as_ref().map_or(0.0, |t| t.1.hertz());
    let strings: &[(&str, f32)] = if bass { &BASS } else { &GUITAR };
    let near = strings.iter().position(|s| (12.0 * (hertz / s.1).log2()).abs() < 2.5);
    for (n, (name, _)) in strings.iter().enumerate() {
        let c = pos2(rect.left() + rect.width() * (n as f32 + 0.5) / strings.len() as f32, rect.bottom() - 11.0);
        p.text(c, Align2::CENTER_CENTER, *name, FontId::proportional(12.0), if near == Some(n) { brand::GOLD } else { brand::ON_NAVY });
    }
    if hertz > 20.0 {
        let note = 69.0 + 12.0 * (hertz / 440.0).log2();
        let cents = (note - note.round()) * 100.0;
        let color = if cents.abs() < 3.0 { brand::GREEN } else { brand::GOLD };
        p.text(pos2(rect.left() + 28.0, rect.top() + 26.0), Align2::CENTER_CENTER, NOTES[note.round().rem_euclid(12.0) as usize], FontId::proportional(28.0), color);
        let (left, right, y) = (rect.left() + 64.0, rect.right() - 12.0, rect.top() + 20.0);
        p.hline(left..=right, y, Stroke::new(1.0, brand::ON_NAVY));
        for k in -2i32..=2 { p.vline(left + (right - left) * (k + 2) as f32 / 4.0, y - 5.0..=y + 5.0, Stroke::new(if k == 0 { 2.0 } else { 1.0 }, brand::ON_NAVY)); }
        p.circle_filled(pos2(left + (right - left) * (cents / 100.0 + 0.5), y), 6.0, color);
        let word = if cents.abs() < 3.0 { "In tune" } else if cents < 0.0 { "Too low, tighten it" } else { "Too high, loosen it" };
        p.text(pos2((left + right) * 0.5, y + 19.0), Align2::CENTER_CENTER, word, FontId::proportional(11.5), brand::ON_NAVY);
    } else {
        let word = if app.session.through.is_some() { "Play a string" } else { "Tuner: plug in first" };
        p.text(pos2(rect.center().x, rect.top() + 26.0), Align2::CENTER_CENTER, word, FontId::proportional(13.0), brand::ON_NAVY);
    }
    brand::name(ui, &r, "Tuner");
    r.on_hover_text("Play one string at a time. Green means in tune.");
}

fn level(app: &mut App, ui: &mut Ui, half: f32) {
    ui.horizontal(|ui| {
        let left = app.session.matching.map(|m| m.0.saturating_duration_since(Instant::now()).as_secs() + 1);
        let text = left.map_or("Match my guitar".into(), |s| format!("Strum hard: {s}"));
        let ready = app.session.through.is_some() && left.is_none() && app.smith().is_some();
        let r = ui.add_enabled(ready, egui::Button::new(text).min_size(vec2(half, 24.0)))
            .on_hover_text("Strum all strings hard for five seconds. Then the amp is driven as by your guitar itself.")
            .on_disabled_hover_text("Plug in first. Then strum hard for five seconds, and the amp is driven as by your guitar itself.");
        brand::name(ui, &r, "Match my guitar");
        if r.clicked() { app.session.matching = Some((Instant::now() + Duration::from_secs(STRUM), 0.0)) }
        let (rect, r) = ui.allocate_exact_size(vec2(half, 12.0), Sense::hover());
        let peak = app.session.peak;
        let part = ((20.0 * peak.max(1e-5).log10() + 60.0) / 60.0).clamp(0.0, 1.0);
        ui.painter().rect_filled(rect, 3.0, brand::SCREEN);
        ui.painter().rect_filled(egui::Rect::from_min_size(rect.min, vec2(rect.width() * part, rect.height())), 3.0, if peak > 0.98 { brand::RED } else if peak > 0.5 { brand::GOLD } else { brand::GREEN });
        brand::name(ui, &r, "Level of the guitar");
        r.on_hover_text("The guitar as it comes in. If it turns red, turn down the gain of your interface.");
    });
}

fn delay(app: &mut App, ui: &mut Ui, half: f32) {
    let s = &app.recorder.settings;
    let there = app.recorder.direct();
    if there && (s.input != s.output || !asio::is(s.input.as_deref())) {
        ui.add(egui::Label::new(RichText::new("For the shortest delay, choose the same ASIO device beside In and Out at the top.").color(brand::MUTED).size(11.5)).wrap());
    }
    ui.horizontal(|ui| {
        let (ms, gaps) = app.session.through.as_ref().map_or((None, 0), |t| (t.1.delay(), t.1.gaps()));
        let text = ms.map_or("Not known yet".into(), |m| format!("{m:.1} ms"));
        let word = match ms { None => "", Some(m) if m < 10.0 => "like a real amp", Some(m) if m < 18.0 => "good", Some(_) => "late" };
        ui.add_sized([half, 24.0], egui::Label::new(RichText::new(format!("{text} {word}")).size(11.5)).truncate())
            .on_hover_text(format!("From the string to your ear. Under 10 ms it feels direct. Smaller blocks make it shorter.\n{gaps} gaps so far"));
        if asio::is(app.recorder.settings.output.as_deref()) {
            let b = egui::Button::new("Driver settings").min_size(vec2(half - 4.0, 24.0));
            let open = asio::running().is_some();
            if ui.add_enabled(open, b).on_hover_text("The window of your interface's driver, where the size of blocks and the sample rate are set").on_disabled_hover_text("The device isn't open yet. Press Test at the top.").clicked() { asio::open_panel() }
            return;
        }
        let name = |b: u32| format!("{b} frames");
        let old = app.recorder.settings.guitar_buffer.unwrap_or(USUAL);
        let mut now = old;
        let c = egui::ComboBox::from_id_salt("blocks").width(half - 8.0).truncate().selected_text(name(now)).show_ui(ui, |ui| for b in BLOCKS { ui.selectable_value(&mut now, b, name(b)); });
        brand::name(ui, &c.response, "Size of blocks");
        c.response.on_hover_text("Smaller blocks mean less delay. If it crackles, choose larger ones.");
        if now != old && !app.recorder.busy() {
            app.recorder.settings.guitar_buffer = Some(now);
            // The input takes blocks of this size as well.
            if app.recorder.input.is_some() {
                (app.recorder.input, app.recorder.format) = (None, None);
                app.recorder.arm();
            }
        }
    });
}
