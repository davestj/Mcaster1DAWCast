// SPDX-License-Identifier: GPL-3.0-or-later
//! The panel for those who only want to record, cut, clean up and export.

use dawcast_core::Track;
use dawcast_engine::{Format, Target};
use eframe::egui::{self, RichText, Ui, vec2};

use crate::app::{App, FILES};
use crate::brand;
use crate::podcast::Link;

/// Noise and room go first, then thumps and clicks, and in the end the voice is evened out.
const CLEAN: [Link; 4] = [("mc1.podcast.remote_restore", 3, &[]), ("mc1.podcast.plosive", 0, &[]), ("mc1.podcast.mouth_click", 2, &[]), ("mc1.channel.286s", 2, &[])];
/// Seconds of a fade that is added with one click.
const FADE: u64 = 2;

/// What a file is for: name, loudness and format.
const USES: [(&str, Option<f64>, Format, &str); 4] = [
    ("Podcast", Some(-16.0), Format::Mp3, "MP3 at -16 LUFS, as podcast apps want it"),
    ("Streaming", Some(-14.0), Format::Wav, "WAV at -14 LUFS, for Spotify, YouTube and distributors"),
    ("Send it", Some(-16.0), Format::M4a, "A small M4A file for a message or a phone"),
    ("Keep it", None, Format::Flac, "FLAC, without loss and as loud as it is"),
];

fn is_clean(t: &Track) -> bool {
    CLEAN.iter().all(|l| t.inserts.iter().any(|i| i.plugin == l.0))
}

impl App {
    /// The track of the chosen clip, or the only one.
    fn chosen_track(&self) -> Option<&Track> {
        let of = |id| self.project.tracks.iter().find(|t| t.clips.iter().any(|c| c.id == id));
        self.chosen.and_then(of).or_else(|| Some(&self.project.tracks).filter(|t| t.len() == 1)?.first())
    }

    /// Adds the effects that make a voice clean, or takes them away again.
    pub fn clean_up(&mut self) {
        let Some(t) = self.chosen_track() else { return self.say("Click a clip first") };
        let (id, name, clean) = (t.id, t.name.clone(), is_clean(t));
        let old: Vec<u64> = t.inserts.iter().filter(|i| CLEAN.iter().any(|l| l.0 == i.plugin)).map(|i| i.id).collect();
        self.keep_settings();
        self.remember();
        old.into_iter().for_each(|i| self.project.remove_plugin(i));
        if !clean { self.add_links(id, &CLEAN, None) }
        self.after_history();
        self.say(if clean { format!("{name} sounds as it was recorded again") } else { format!("{name} is cleaned up. Press the button again to compare.") });
    }

    fn fade(&mut self, begin: bool) {
        let Some(id) = self.chosen.filter(|c| self.clip(*c).is_some()) else { return self.say("Click a clip first") };
        self.remember();
        let frames = FADE * u64::from(self.project.rate);
        if let Some(c) = self.project.clip_mut(id) {
            if begin { c.set_fade_in(if c.fade_in > 0 { 0 } else { frames }) } else { c.set_fade_out(if c.fade_out > 0 { 0 } else { frames }) }
        }
        self.changed();
    }
}

fn title(ui: &mut Ui, text: &str) {
    ui.add_space(8.0);
    ui.label(brand::heading(text, 14.0));
}

pub fn panel(app: &mut App, ui: &mut Ui) {
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        let wide = ui.available_width();
        let large = |ui: &mut Ui, on: bool, text: &str, tip: &str| ui.add_enabled_ui(on, |ui| ui.add_sized([wide, 38.0], egui::Button::new(brand::heading(text, 14.0)))).inner.on_hover_text(tip).clicked();
        let busy = app.recorder.busy();
        ui.label(brand::heading("Get sound", 14.0));
        let b = egui::Button::new(brand::heading(if busy { "Stop recording" } else { "Record now" }, 15.0).color(brand::WHITE)).fill(brand::RED);
        if ui.add_sized([wide, 42.0], b).on_hover_text("Records your microphone on a new track, or stops (R). Choose the microphone at the top.").clicked() { app.record() }
        if large(ui, !busy, "Use a sound file", "Put a file on a new track: WAV, MP3, M4A, FLAC, AIFF, Ogg and Opus") && let Some(f) = rfd::FileDialog::new().add_filter("Sound", &FILES).pick_files() { app.add_files(f) }

        title(ui, "Cut it");
        let clip = app.chosen.and_then(|c| app.clip(c)).cloned();
        let half = (wide - 6.0) / 2.0;
        let small = |ui: &mut Ui, on: bool, mark: bool, text: &str, tip: &str| {
            let b = egui::Button::new(RichText::new(text).color(brand::TEXT)).min_size(vec2(half, 34.0));
            ui.add_enabled(on, if mark { b.fill(brand::GOLD) } else { b }).on_hover_text(tip).on_disabled_hover_text("Click a clip first").clicked()
        };
        let any = app.project.length() > 0 && !busy;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if small(ui, any, false, "Split here", "Cut the clip in two at the playhead (S)") { app.split() }
            if small(ui, clip.is_some() && !busy, false, "Delete clip", "Take the chosen clip away. The file stays, and Undo brings it back.") { app.remove() }
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let on = clip.is_some() && !busy;
            if small(ui, on, clip.as_ref().is_some_and(|c| c.fade_in > 0), "Fade in", "Begin silently, over two seconds. Press again to undo it.") { app.fade(true) }
            if small(ui, on, clip.as_ref().is_some_and(|c| c.fade_out > 0), "Fade out", "End silently, over two seconds. Press again to undo it.") { app.fade(false) }
        });

        title(ui, "Make it sound good");
        let clean = app.chosen_track().is_some_and(is_clean);
        let b = egui::Button::new(brand::heading(if clean { "Cleaned up" } else { "Clean up this voice" }, 14.0));
        let ready = app.chosen_track().is_some() && !busy;
        let r = ui.add_enabled_ui(ready, |ui| ui.add_sized([wide, 38.0], if clean { b.fill(brand::GOLD) } else { b })).inner;
        brand::name(ui, &r, "Clean up this voice");
        if r.on_hover_text("Less noise, room, thumps and clicks, and an even level. Press again to hear it without.").on_disabled_hover_text("Click the clip with the voice first").clicked() { app.clean_up() }

        title(ui, "Make a file for");
        for (row, two) in USES.chunks(2).enumerate() {
            ui.push_id(row, |ui| ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for (name, loudness, format, tip) in two {
                    let b = egui::Button::new(brand::heading(name, 13.5).color(brand::NAVY)).fill(brand::GOLD).min_size(vec2(half, 36.0));
                    if ui.add_enabled(app.can_export() && !busy, b).on_hover_text(*tip).on_disabled_hover_text("There is nothing to export yet").clicked() {
                        app.target = Target { loudness: *loudness, safe: true, ..Target::new(*format) };
                        app.ask_for_export();
                    }
                }
            }));
        }
        let hidden = app.project.inserts().count() - app.chosen_track().filter(|_| clean).map_or(0, |t| t.inserts.iter().filter(|i| CLEAN.iter().any(|l| l.0 == i.plugin)).count());
        if hidden > 0 {
            ui.add_space(6.0);
            ui.label(RichText::new(format!("{hidden} more effect{} in this project. You find them in Pro.", if hidden == 1 { " is" } else { "s are" })).color(brand::MUTED).size(11.5));
        }
    });
}
