// SPDX-License-Identifier: GPL-3.0-or-later
//! The soundboard: nine buttons for jingles and effects. While a show plays or is recorded, they put their sound on a track
//! of its own, so it is in the episode and can be moved later. Otherwise they only let it be heard.

use std::path::PathBuf;

use dawcast_core::{Pad, Project, Role};
use dawcast_engine::{OutputSettings, Player, Rack, Sounds};
use eframe::egui::{self, Key, Ui, vec2};

use crate::app::{App, FILES};
use crate::brand;
use crate::keep::Mode;

pub const PADS: usize = 9;
const KEYS: [Key; PADS] = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];

#[derive(Default)]
pub struct Board {
    /// One that is heard alone, while nothing else plays.
    alone: Option<(Player, PathBuf, u64)>,
    /// Files that are read for a button and not for a track.
    pub reads: Vec<PathBuf>,
    /// The buttons take sounds off the board instead of playing them.
    removing: bool,
}

impl Board {
    pub fn hush(&mut self) {
        self.alone = None;
    }

    pub fn rest(&mut self) {
        if self.alone.as_ref().is_some_and(|(p, _, length)| p.position() >= *length || p.dead()) { self.alone = None }
    }

    pub fn sounds(&self) -> bool {
        self.alone.is_some()
    }
}

impl App {
    /// Reads the sounds of all buttons that aren't there yet.
    pub fn load_pads(&mut self) {
        for p in self.project.pads.clone() {
            if !self.sounds.contains_key(&p.file.as_path().into()) && !self.board.reads.contains(&p.file) {
                self.board.reads.push(p.file.clone());
                self.load(p.file);
            }
        }
    }

    pub fn add_pads(&mut self, files: Vec<PathBuf>) {
        let free = PADS - self.project.pads.len().min(PADS);
        let new: Vec<PathBuf> = files.into_iter().filter(|f| self.project.pads.iter().all(|p| p.file != *f)).collect();
        if new.is_empty() { return }
        if new.len() > free { self.say(format!("The soundboard has room for {PADS} sounds")) }
        self.remember();
        for file in new.into_iter().take(free) {
            let name = file.file_stem().map_or_else(|| "Sound".into(), |n| n.to_string_lossy().into_owned());
            self.project.pads.push(Pad { name, file });
        }
        self.project.board();
        self.load_pads();
        self.after_history();
        self.keep_pads();
    }

    /// The next show begins with the same sounds.
    fn keep_pads(&mut self) {
        self.recorder.settings.pads.clone_from(&self.project.pads);
        if let Err(e) = self.recorder.settings.save() { self.complain(format!("The settings can't be saved: {e}")) }
    }

    /// The same button again fades its sound out.
    pub fn hit(&mut self, n: usize) {
        let Some(pad) = self.project.pads.get(n).cloned() else { return };
        let Some(length) = self.sounds.get(&pad.file.as_path().into()).map(|s| s.frames.len() as u64) else {
            return self.complain(format!("{} can't be played: its file is missing", pad.name));
        };
        if let Some(at) = self.ahead() {
            self.remember();
            self.project.hit(&pad.file, length, at);
            return self.changed();
        }
        if self.recorder.busy() { return }
        let again = self.board.alone.take().is_some_and(|a| a.1 == pad.file);
        if again || cfg!(test) { return }
        let mut p = Project::default();
        p.add_file(&pad.file, length, 0);
        let sounds: Sounds = self.sounds.iter().filter(|(s, _)| s.file == pad.file).map(|(k, v)| (k.clone(), v.clone())).collect();
        let output = OutputSettings { device: self.recorder.settings.output.clone(), ..Default::default() };
        match Player::start(&p, sounds, Rack::new(), 0, &output, 1.0, dawcast_engine::Beat::default(), None) {
            Ok(player) => self.board.alone = Some((player, pad.file, length)),
            Err(e) => self.complain(format!("It can't play: {e:#}")),
        }
    }

    /// How much of its sound is over, from 0 to 1, while it is heard.
    fn part(&self, pad: &Pad) -> Option<f32> {
        if let Some((p, _, length)) = self.board.alone.as_ref().filter(|a| a.1 == pad.file) {
            return Some(p.position() as f32 / *length as f32);
        }
        let now = self.playhead();
        let clips = self.project.tracks.iter().filter(|t| self.plays() && t.role == Some(Role::Sounds)).flat_map(|t| &t.clips);
        clips.filter(|c| c.source.file == pad.file && c.start <= now && now < c.end()).map(|c| (now - c.start) as f32 / c.length as f32).next_back()
    }
}

pub fn keys(app: &mut App, ctx: &egui::Context) {
    if app.recorder.settings.mode != Mode::Podcaster { return }
    for (n, k) in KEYS.into_iter().enumerate() {
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k)) { app.hit(n) }
    }
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let busy = app.recorder.busy();
    let pads = app.project.pads.clone();
    if pads.is_empty() { app.board.removing = false }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(brand::heading("Soundboard", 14.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (text, name) = if app.board.removing { ("Done", "Done removing") } else { ("Remove", "Remove sounds") };
            let r = ui.add_enabled(!busy && !pads.is_empty(), egui::Button::new(text).min_size(vec2(58.0, 22.0))).on_hover_text("Choose sounds to take off the board");
            brand::name(ui, &r, name);
            if r.clicked() { app.board.removing = !app.board.removing }
            let r = ui.add_enabled(!busy && pads.len() < PADS, egui::Button::new("Add").min_size(vec2(48.0, 22.0)));
            brand::name(ui, &r, "Add sounds");
            if r.on_hover_text("Jingles, applause and other files for the keys 1 to 9. The next show has them as well.").clicked()
                && let Some(f) = rfd::FileDialog::new().add_filter("Sound", &FILES).pick_files()
            {
                app.add_pads(f);
            }
        });
    });
    if pads.is_empty() { ui.label(egui::RichText::new("Add jingles and effects, and play them with the keys 1 to 9.").size(12.0).color(brand::MUTED)); }
    let wide = (ui.available_width() - 8.0) / 3.0;
    let (mut hit, mut gone) = (None, None);
    for (row, some) in pads.chunks(3).enumerate() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (i, p) in some.iter().enumerate() {
                let n = row * 3 + i;
                let part = app.part(p);
                let removing = app.board.removing;
                let (fill, text) = if removing { (brand::WHITE, brand::RED) } else if part.is_some() { (brand::GOLD, brand::NAVY) } else { (brand::CORP_BLUE, brand::WHITE) };
                let label = if removing { format!("x {}", p.name) } else { format!("{} {}", n + 1, p.name) };
                let b = egui::Button::new(egui::RichText::new(label).size(12.0).color(text)).fill(fill).truncate().corner_radius(7.0);
                let tip = if removing { format!("Take {} off the soundboard. The file stays.", p.name) } else { format!("{}\nPlay it (key {}), or fade it out while it plays. During a show it goes on the track Soundboard.", p.name, n + 1) };
                let r = ui.add_sized([wide, 36.0], b).on_hover_text(tip);
                brand::name(ui, &r, &if removing { format!("Remove sound {}", p.name) } else { format!("Play sound {}", p.name) });
                if let Some(part) = part {
                    let bar = egui::Rect::from_min_size(r.rect.left_bottom() + vec2(6.0, -6.0), vec2((r.rect.width() - 12.0) * part.clamp(0.0, 1.0), 2.5));
                    ui.painter().rect_filled(bar, 1.0, brand::NAVY);
                }
                if r.clicked() { *if removing { &mut gone } else { &mut hit } = Some(n) }
            }
        });
    }
    if let Some(n) = hit { app.hit(n) }
    if let Some(n) = gone {
        app.remember();
        app.project.pads.remove(n);
        app.keep_pads();
    }
}
