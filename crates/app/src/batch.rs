// SPDX-License-Identifier: GPL-3.0-or-later
//! The window for many files, or all regions of a clip, at once.

use std::path::PathBuf;

use dawcast_engine::{Job, Steps};
use eframe::egui::{self, RichText, vec2};

use crate::app::{App, FILES, format_rows};
use crate::brand;

#[derive(Default)]
pub struct Batch {
    pub files: Vec<PathBuf>,
    /// The regions of this clip instead of files.
    pub clip: Option<u64>,
    center: bool,
    trim: bool,
    normalize: bool,
    master: bool,
    pub folder: Option<PathBuf>,
}

impl Batch {
    pub fn regions(clip: u64) -> Self {
        Self { clip: Some(clip), ..Default::default() }
    }
}

impl App {
    /// All regions of a clip, as far as they are inside of it.
    pub fn regions(&self, clip: u64) -> Vec<Job> {
        let Some(c) = self.clip(clip) else { return Vec::new() };
        let inside = |m: &&dawcast_core::Mark| m.length > 0 && m.at < c.offset + c.length && m.at + m.length > c.offset;
        c.marks.iter().filter(inside).map(|m| {
            let (from, to) = (m.at.max(c.offset), (m.at + m.length).min(c.offset + c.length));
            let part = dawcast_core::Clip { offset: from, length: to - from, fade_in: 0, fade_out: 0, marks: Vec::new(), ..c.clone() };
            Job::Part(Box::new(part), m.name.clone())
        }).collect()
    }

    pub fn batch_window(&mut self, ctx: &egui::Context) {
        let Some(mut b) = self.batch.take() else { return };
        let (mut open, mut go) = (true, false);
        let title = if b.clip.is_some() { "Export regions" } else { "Many files" };
        let count = b.clip.map_or(b.files.len(), |c| self.regions(c).len());
        egui::Window::new(title).open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.set_width(430.0);
            egui::Grid::new("batch").num_columns(2).spacing([14.0, 9.0]).show(ui, |ui| {
                ui.label(brand::heading(if b.clip.is_some() { "Regions" } else { "Files" }, 13.0));
                ui.horizontal(|ui| {
                    if b.clip.is_none() && ui.button("Choose files").on_hover_text("All sound files that get the same treatment. They stay as they are.").clicked()
                        && let Some(f) = rfd::FileDialog::new().add_filter("Sound", &FILES).pick_files() {
                        b.files = f;
                    }
                    ui.label(match count { 0 => "none yet".into(), 1 => "1 file to make".into(), n => format!("{n} files to make") });
                });
                ui.end_row();
                ui.label(brand::heading("Folder", 13.0));
                ui.horizontal(|ui| {
                    if ui.button("Choose folder").on_hover_text("Where the new files go. Nothing in it is replaced.").clicked() && let Some(f) = rfd::FileDialog::new().pick_folder() {
                        b.folder = Some(f);
                    }
                    let name = b.folder.as_ref().map_or("none yet".into(), |f| f.file_name().unwrap_or(f.as_os_str()).to_string_lossy().into_owned());
                    ui.add(egui::Label::new(name).truncate());
                });
                ui.end_row();
                ui.label(brand::heading("First", 13.0));
                ui.vertical(|ui| {
                    ui.checkbox(&mut b.center, "Center").on_hover_text("Remove a constant offset (DC), which some sound cards add");
                    ui.checkbox(&mut b.trim, "Cut silence off both ends").on_hover_text("Everything below -60 dB, but 20 ms stay");
                    ui.checkbox(&mut b.normalize, "Normalize").on_hover_text("The highest peak goes to -1 dB");
                    ui.add_enabled(!self.project.master.is_empty(), egui::Checkbox::new(&mut b.master, "Through the mastering plugins")).on_hover_text("Through the plugins on the master, with their settings").on_disabled_hover_text("There are no plugins on the master");
                });
                ui.end_row();
                format_rows(ui, &mut self.target);
            });
            ui.add_space(4.0);
            ui.label(RichText::new("The title of each file is its name. Artist, album and the like come from the project.").color(brand::MUTED));
            ui.add_space(8.0);
            let gold = egui::Button::new(brand::heading("Make files", 14.0).color(brand::NAVY)).fill(brand::GOLD).min_size(vec2(ui.available_width(), 34.0));
            let ready = count > 0 && b.folder.is_some() && !self.exports();
            go = ui.add_enabled(ready, gold).on_hover_text("Start. You can go on working.").on_disabled_hover_text("Choose the files and a folder first").clicked();
        });
        if go && let Some(folder) = b.folder.clone() {
            self.keep_settings();
            let master = if b.master { self.project.master.clone() } else { Vec::new() };
            let steps = Steps { center: b.center, trim: b.trim, normalize: b.normalize, master, tags: self.project.tags.clone() };
            let jobs = b.clip.map_or_else(|| b.files.iter().cloned().map(Job::File).collect(), |c| self.regions(c));
            self.start_batch(jobs, steps, folder);
        } else if open {
            self.batch = Some(b);
        }
    }
}
