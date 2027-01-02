// SPDX-License-Identifier: GPL-3.0-or-later
//! Live shows: the mix with the microphones goes to Mcaster1 DSP Encoder 2 on this computer, which sends it to listeners.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use dawcast_core::Project;
use dawcast_engine::{Live, Plays};
use eframe::egui::{self, RichText, Ui, vec2};
use player_link::Link;

use crate::app::App;
use crate::brand;

/// A show that goes out, until it is dropped.
pub struct Air {
    live: Live,
    link: Link,
    since: Instant,
    title: Arc<Mutex<String>>,
    /// What the mix knows, to see what has changed.
    told: Project,
    files: usize,
    listens: bool,
    level: f32,
}

/// What listeners read.
fn told_title(p: &Project) -> String {
    let parts = [p.tags.artist.trim(), p.tags.title.trim()];
    let text = parts.iter().filter(|t| !t.is_empty()).copied().collect::<Vec<_>>().join(" - ");
    if text.is_empty() { "Live".into() } else { text }
}

impl App {
    pub fn on_air(&self) -> bool {
        self.air.is_some()
    }

    /// What goes out. Old sound on a track that is recorded right now would be heard together with the new one.
    fn for_air(&self) -> Project {
        let mut p = self.project.clone();
        p.tracks.iter_mut().filter(|t| self.recorder.records_on(t.id)).for_each(|t| t.clips.clear());
        p
    }

    pub fn go_on_air(&mut self) {
        if self.on_air() { return }
        let title = Arc::new(Mutex::new(told_title(&self.project)));
        let t = title.clone();
        let tell: player_link::Title = Box::new(move || Some(t.lock().unwrap_or_else(PoisonError::into_inner).clone()));
        // Tests have an encoder of their own.
        let (link, mut tap) = if cfg!(test) { Link::connect_to(&crate::keep::base(), "Mcaster1DAWCast", Some(tell)) } else { Link::new("Mcaster1DAWCast", Some(tell)) };
        let told = self.for_air();
        let rate = told.rate;
        match Live::start(&told, &self.sounds, move |s| tap.push(rate, s.as_chunks::<2>().0.iter().copied())) {
            Ok(live) => self.air = Some(Air { live, link, since: Instant::now(), title, told, files: self.sounds.len(), listens: false, level: 0.0 }),
            Err(e) => return self.complain(format!("It can't go on air: {e:#}")),
        }
        let talks = self.project.tracks.iter().any(|t| t.talks() && !t.inputs.is_empty());
        if talks {
            if !self.recorder.settings.no_air_record && !self.recorder.busy() { self.record() } else { self.recorder.arm() }
        }
        match if cfg!(test) { Ok(()) } else { player_link::open_program() } {
            Ok(()) => self.say("On air as soon as DSP Encoder 2 is connected to your server"),
            Err(e) => self.complain(format!("DSP Encoder 2 can't be started: {e}")),
        }
    }

    /// A recording goes on.
    pub fn off_air(&mut self) {
        self.air = None;
        self.ending = false;
        self.say("You are off air");
    }

    /// Keeps the mix in step with the tracks, the project and the microphones.
    pub fn run_air(&mut self) {
        if !self.on_air() { return }
        let plays = self.place_at(0).map(|zero| Plays { zero, from: self.began });
        let p = self.for_air();
        let Some(a) = &mut self.air else { return };
        a.live.follow(plays);
        if p != a.told || self.sounds.len() != a.files {
            a.live.change(&p, &self.sounds);
            (a.told, a.files) = (p, self.sounds.len());
            *a.title.lock().unwrap_or_else(PoisonError::into_inner) = told_title(&a.told);
        }
        let input = self.recorder.input.as_ref().zip(self.recorder.format.as_ref());
        if input.is_some() != a.listens {
            a.listens = input.is_some();
            a.live.listen(input);
        }
        a.level = (a.level * 0.85).max(a.live.peak());
        if let Some(e) = a.live.problem() { self.complain(e) }
    }
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let wide = [ui.available_width(), 32.0];
    let Some(a) = &app.air else {
        let b = egui::Button::new(brand::heading("Go on air", 14.0).color(brand::NAVY)).fill(brand::GOLD);
        if ui.add_sized(wide, b).on_hover_text("Sends your show live through Mcaster1 DSP Encoder 2, which opens if it isn't running. Listeners hear the voices with their effects, the music and the soundboard.").clicked() { app.go_on_air() }
        let mut also = !app.recorder.settings.no_air_record;
        if ui.checkbox(&mut also, "Record it too").on_hover_text("Every voice is kept in a file of its own, for the episode afterwards").changed() {
            app.recorder.settings.no_air_record = !also;
            if let Err(e) = app.recorder.settings.save() { app.complain(format!("The settings can't be saved: {e}")) }
        }
        return;
    };
    let s = a.since.elapsed().as_secs();
    let (time, there, level) = (format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60), a.link.connected(), a.level);
    let text = if there { format!("ON AIR  {time}") } else { "Waiting for the encoder".into() };
    let b = if there { egui::Button::new(brand::heading(&text, 14.0).color(brand::WHITE)).fill(brand::RED) } else { egui::Button::new(brand::heading(&text, 13.0)) };
    let r = ui.add_sized(wide, b).on_hover_text("End the live show. You are asked first.");
    brand::name(ui, &r, "End the live show");
    let (rect, m) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), egui::Sense::hover());
    let part = ((20.0 * level.max(1e-5).log10() + 60.0) / 60.0).clamp(0.0, 1.0);
    ui.painter().rect_filled(rect, 3.0, brand::SCREEN);
    ui.painter().rect_filled(egui::Rect::from_min_size(rect.min, vec2(rect.width() * part, rect.height())), 3.0, if level > 0.5 { brand::GOLD } else { brand::GREEN });
    m.on_hover_text("What is sent to the encoder");
    let tip = if there { "The encoder gets your show. Its window tells whether your server takes it." } else { "In DSP Encoder 2, choose \"A player with our plugin\" as the input." };
    ui.label(RichText::new(tip).size(11.5).color(brand::MUTED));
    if r.clicked() { app.ending = true }
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
}
