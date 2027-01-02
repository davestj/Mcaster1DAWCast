// SPDX-License-Identifier: GPL-3.0-or-later

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dawcast_core::{Control, History, MASTER, Piece, PluginFormat, Project};
use dawcast_engine::{Format as FileFormat, Made, Meters, OutputSettings, Player, Rack, Sound, Sounds, Steps, Target, Job, batch, check, export, launch, measure, prepare};
use dawcast_host::{Found, Remote, Status};
use eframe::egui::{self, Align, Layout, Panel, RichText, Ui, vec2};

use crate::automate::Automation;
use crate::batch::Batch;
use crate::board::Board;
use crate::controls::{self, Kind};
use crate::keep::{self, Keeper, Mode, Rescue, Settings};
use crate::record::Goes;
use crate::record::Recorder;
use crate::air::Air;
use crate::{basic, guitar};
use crate::help::{self, Help};
use crate::spectrum::Spectrum;
use crate::updates::{self, Updates};
use crate::wave::{self, Wave};
use crate::mixer::{self, Mixer};
use crate::{Options, brand, podcast, timeline};

const LANDR: &str = "aufx:Mstr:LNDR";
pub const FILES: [&str; 11] = ["wav", "aif", "aiff", "flac", "mp3", "m4a", "aac", "ogg", "oga", "opus", "mp4"];

enum News {
    Loaded(PathBuf, anyhow::Result<Sound>),
    Plugins(Vec<Found>),
    Exporting(f32),
    Measured(String),
    /// Loudness and true peak of the whole mix.
    Checked(anyhow::Result<(Option<f64>, f64)>),
    Exported(PathBuf, Box<Target>, anyhow::Result<Made>),
    /// Files that were made, and what went wrong with the others.
    Batch(usize, Vec<String>),
}

pub struct App {
    pub options: Options,
    pub project: Project,
    /// What is on disk, to know whether there is something to save.
    saved: Project,
    file: Option<PathBuf>,
    pub sounds: Sounds,
    pub history: History,
    pub chosen: Option<u64>,
    /// Where a dragged clip would be, before rounding and the left end.
    pub grabbed: f64,
    /// Points for a second, and the second at the left.
    pub zoom: f32,
    pub scroll: f64,
    pub fit: bool,
    /// The clip that is open in the wave editor.
    pub wave: Option<Wave>,
    /// The notes that are open in the piano roll.
    pub roll: Option<crate::roll::Roll>,
    pub copied: Vec<dawcast_core::Note>,
    pub hands: crate::hands::Hands,
    pub publishing: crate::publish::Publishing,
    /// No sound device for keys, in tests.
    #[cfg(test)]
    pub pretend_keys: bool,
    pub clipboard: Option<Piece>,
    pub spectrum: Spectrum,
    pub batch: Option<Batch>,
    place: u64,
    pub player: Option<Player>,
    /// Where playing ends in the wave editor.
    until: u64,
    /// Play as soon as the plugins are ready.
    waiting: bool,
    /// Keep the playhead in sight. Off while someone looks at another place.
    pub follow: bool,
    pub board: Board,
    /// An export that is distorted, until it is decided what to do about it.
    pub loud: Option<(PathBuf, Target, Made)>,
    pub updates: Updates,
    /// The guide, while it is open.
    pub help: Option<Help>,
    /// The live show.
    pub air: Option<Air>,
    /// Asks whether to end it.
    pub ending: bool,
    /// Where playing began.
    pub began: u64,
    /// The window about this version is open.
    about: bool,
    rack: Rack,
    /// Everything installed, once it is known.
    plugins: Option<Vec<Found>>,
    pub mixer: Mixer,
    pub automation: Automation,
    /// As if it played, for tests without a sound device.
    #[cfg(test)]
    pub pretend: bool,
    news: (std::sync::mpsc::Sender<News>, Receiver<News>),
    loading: usize,
    exporting: Option<f32>,
    /// What the next export makes, and whether its window is open.
    pub target: Target,
    asking: bool,
    /// The project before the tags were typed.
    untagged: Option<Project>,
    stop: Arc<AtomicBool>,
    /// What just happened, and whether it is a problem.
    message: (String, bool),
    levels: [(f32, f32); 2],
    pub clipped: bool,
    closing: bool,
    begun: Instant,
    gaps: u64,
    pub recorder: Recorder,
    /// Keeps unsaved work; runs of tests have none unless they ask for it.
    keeper: Option<Keeper>,
    kept: Instant,
    /// Unsaved work of a run that crashed.
    rescue: Option<(PathBuf, Rescue)>,
    /// The window was to be closed with unsaved work; what the user said.
    leaving: bool,
    leave: bool,
    /// The recording of a test has begun.
    recorded: bool,
    /// Something is typed for a show: the first change is a step of undo, the next ones belong to it.
    pub typing: Option<egui::Id>,
    /// The guitar that is played right now.
    pub session: guitar::Session,
    pub tray: Option<crate::tray::Tray>,
}

impl App {
    pub fn new(options: Options, project: Project, sounds: Sounds) -> Self {
        // Before anything looks for captured amps.
        mc1::smith::files::set_base(keep::base());
        let news = channel();
        let to = news.0.clone();
        if !cfg!(test) {
            std::thread::spawn(move || to.send(News::Plugins(dawcast_host::list(None))));
        }
        let test = options.play.is_some() || options.shot.is_some() || options.record.is_some();
        // Tests of the window begin with normal settings, whatever other tests save.
        let mut settings = if cfg!(test) { Settings::default() } else { Settings::load() };
        if options.input.is_some() {
            settings.input.clone_from(&options.input);
        }
        let own = !test || std::env::var_os("DAWCAST_HOME").is_some();
        let rescue = if own { keep::left_behind() } else { None };
        let keeper = if own { Keeper::new().map_err(|e| eprintln!("{e:#}")).ok() } else { None };
        let file = options.files.iter().find(|f| f.extension().is_some_and(|e| e == "dawcast")).cloned();
        let mut hands = crate::hands::Hands::default();
        // Runs for tests leave other programs their keyboards.
        if !test && !cfg!(test) { hands.keys.watch(&[]) }
        Self {
            until: 0,
            waiting: options.play.is_some(),
            follow: true,
            board: Board::default(),
            loud: None,
            updates: Updates::default(),
            help: None,
            air: None,
            ending: false,
            began: 0,
            about: false,
            asking: options.ask,
            options,
            saved: project.clone(),
            project,
            file,
            sounds,
            history: History::default(),
            chosen: None,
            grabbed: 0.0,
            zoom: 50.0,
            scroll: 0.0,
            fit: true,
            wave: None,
            roll: None,
            copied: Vec::new(),
            hands,
            publishing: crate::publish::Publishing::default(),
            #[cfg(test)]
            pretend_keys: true,
            clipboard: None,
            spectrum: Spectrum::default(),
            batch: None,
            place: 0,
            player: None,
            rack: Rack::new(),
            plugins: None,
            mixer: Mixer::default(),
            automation: Automation::default(),
            #[cfg(test)]
            pretend: false,
            news,
            loading: 0,
            exporting: None,
            target: Target::new(FileFormat::Wav),
            untagged: None,
            stop: Arc::default(),
            message: ("Ready".into(), false),
            levels: Default::default(),
            clipped: false,
            closing: false,
            begun: Instant::now(),
            gaps: 0,
            recorder: Recorder::new(settings),
            keeper,
            kept: Instant::now(),
            rescue,
            leaving: false,
            leave: false,
            recorded: false,
            typing: None,
            session: guitar::Session::default(),
            tray: None,
        }
    }

    pub fn say(&mut self, text: impl Into<String>) {
        self.message = (text.into(), false);
    }

    pub fn complain(&mut self, text: impl Into<String>) {
        self.message = (text.into(), true);
    }

    pub fn remember(&mut self) {
        self.history.remember(self.project.clone());
    }

    /// In the wave editor only its clip is heard.
    fn heard(&self) -> Project {
        let mut p = self.project.clone();
        if let Some(w) = &self.wave {
            p.tracks.iter_mut().for_each(|t| {
                t.clips.retain(|c| c.id == w.clip);
                (t.mute, t.solo) = (false, false);
            });
        }
        // A guitar that is played anew doesn't play along with its old self.
        if let Some(from) = self.recorder.from() {
            let new = self.guitar().map(|t| t.id).filter(|id| self.recorder.records_on(*id));
            p.tracks.iter_mut().filter(|t| Some(t.id) == new).for_each(|t| t.clips.retain(|c| c.end() <= from));
        }
        self.under_hand(&mut p);
        p
    }

    /// What Play goes through: the selection, the clip in the wave editor, or everything.
    fn stretch(&self) -> (u64, u64) {
        let clip = self.wave.as_ref().and_then(|w| Some(wave::playable(w, self.clip(w.clip)?)));
        clip.unwrap_or((0, self.project.finish()))
    }

    pub fn edit_chosen(&mut self) {
        let at = self.playhead();
        let under = || self.project.tracks.iter().flat_map(|t| &t.clips).find(|c| c.start <= at && at < c.end()).map(|c| c.id);
        match self.chosen.filter(|c| self.clip(*c).is_some()).or_else(under) {
            Some(c) => self.open_wave(c),
            None => self.say("Click a clip first"),
        }
    }

    /// To be called after every change, so that it is heard.
    pub fn changed(&mut self) {
        if let Some(p) = &self.player {
            p.change(&self.heard());
        }
    }

    pub fn playhead(&self) -> u64 {
        self.player.as_ref().map_or(self.place, Player::position)
    }

    pub fn seek(&mut self, to: u64, done: bool) {
        if self.taking() {
            return;
        }
        let plays = self.player.is_some();
        if plays && !done {
            return;
        }
        self.player = None;
        self.place = to;
        self.follow = true;
        self.waiting |= plays;
    }

    pub fn toggle(&mut self) {
        if self.player.is_some() || self.waiting || self.taking() {
            self.stop();
        } else if self.project.length() > 0 {
            let (from, to) = self.stretch();
            if !(from..to).contains(&self.place) {
                self.place = from;
            }
            // Nobody wants to wait through the silence before the first clip.
            if self.wave.is_none() {
                self.place = self.place.max(self.project.tracks.iter().flat_map(|t| &t.clips).map(|c| c.start).min().unwrap_or(0));
            }
            self.follow = true;
            self.waiting = true;
        }
    }

    /// How far to scroll, in seconds, so that the playhead is in sight. It turns pages, as notes are read.
    /// `head` is where it is in the view, from 0 to 1.
    pub fn turn_page(&mut self, ui: &Ui, moved: bool, head: f64, seconds: f64) -> Option<f64> {
        if moved {
            self.follow = false;
        } else if (0.0..=1.0).contains(&head) {
            self.follow = true;
        } else if self.follow && !ui.input(|i| i.pointer.any_down()) {
            return Some((head - 0.05) * seconds);
        }
        None
    }

    pub fn plays(&self) -> bool {
        #[cfg(test)]
        if self.pretend { return true }
        self.player.is_some()
    }

    /// The beat that is counted before a recording, and how many there are.
    pub fn counting(&self) -> Option<(u32, u32)> {
        self.player.as_ref()?.counting(&self.project)
    }

    /// Where something new is heard in full, if the tracks are playing.
    pub fn ahead(&self) -> Option<u64> {
        #[cfg(test)]
        if self.pretend { return Some(self.place) }
        self.player.as_ref().filter(|_| self.wave.is_none()).map(Player::ahead)
    }

    pub fn project_file(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    pub fn place_at(&self, nanos: i64) -> Option<i64> {
        self.player.as_ref()?.place_at(nanos)
    }

    /// Sound or notes are being recorded.
    pub fn taking(&self) -> bool {
        self.recorder.busy() || self.hands.from.is_some()
    }

    pub fn play_when_ready(&mut self) {
        self.waiting = true;
    }

    pub fn start_player(&mut self) {
        self.board.hush();
        self.free_plugin();
        self.began = self.place;
        let rack = self.rack.iter().filter(|(_, r)| r.status() == Status::Ready).map(|(i, r)| (*i, r.clone())).collect();
        let output = OutputSettings { device: self.recorder.settings.output.clone(), ..Default::default() };
        let (to, end) = (self.stretch().1, self.heard().finish());
        // Started behind the selection, it goes on to the end.
        self.until = if self.place < to { to } else { end };
        let silent = self.options.play.is_some() || self.options.record.is_some();
        match Player::start(&self.heard(), self.sounds.clone(), rack, self.place, &output, if silent { 0.0 } else { 1.0 }, self.beat(self.taking()), self.keys_for_player()) {
            Ok(p) => (self.player, self.clipped) = (Some(p), false),
            Err(e) => self.complain(format!("It can't play: {e:#}")),
        }
    }

    pub fn stop(&mut self) {
        self.board.hush();
        self.end_take();
        self.end_keys();
        self.place = self.playhead();
        self.gaps += self.player.as_ref().map_or(0, Player::gaps);
        self.player = None;
        self.waiting = false;
    }

    pub fn undo(&mut self) {
        if self.taking() {
            return;
        }
        self.keep_settings();
        if self.history.undo(&mut self.project) {
            self.after_history();
        }
    }

    pub fn redo(&mut self) {
        if self.taking() {
            return;
        }
        if self.history.redo(&mut self.project) {
            self.after_history();
        }
    }

    pub fn after_history(&mut self) {
        prepare(&self.project, &mut self.sounds);
        // Other plugins or an end elsewhere need a new start.
        if self.player.is_some() {
            self.seek(self.playhead(), true);
        }
    }

    pub fn split(&mut self) {
        if self.wave.is_some() {
            return self.say("Go back to the tracks to split a clip");
        }
        let at = self.playhead();
        let inside = |c: &&dawcast_core::Clip| c.start < at && at < c.end();
        let all = || self.project.tracks.iter().flat_map(|t| &t.clips).filter(inside);
        let clips: Vec<u64> = match all().find(|c| Some(c.id) == self.chosen) {
            Some(c) => vec![c.id],
            None => all().map(|c| c.id).collect(),
        };
        if clips.is_empty() {
            return self.say("Move the playhead into a clip to split it");
        }
        self.remember();
        clips.iter().for_each(|c| { self.project.split(*c, at); });
        self.changed();
    }

    pub fn remove(&mut self) {
        if let Some(c) = self.chosen.take() {
            self.remember();
            self.project.remove_clip(c);
            self.changed();
        }
    }

    pub fn load(&mut self, file: PathBuf) {
        self.loading += 1;
        let (to, rate) = (self.news.0.clone(), self.project.rate);
        std::thread::spawn(move || {
            let sound = Sound::load(&file, rate);
            to.send(News::Loaded(file, sound))
        });
    }

    pub fn add_files(&mut self, files: Vec<PathBuf>) {
        for f in files {
            if f.extension().is_some_and(|e| e == "dawcast") {
                self.open(&f);
            } else if dawcast_engine::is_midi(&f) {
                self.add_midi(&f);
            } else if mc1::smith::files::Sort::Amps.fits(&f) {
                self.add_capture(&f);
            } else {
                self.load(f);
            }
        }
    }

    fn open(&mut self, file: &Path) {
        if self.project != self.saved {
            return self.complain("Save this project first, then open the other one");
        }
        match Project::load(file) {
            Ok(p) => {
                self.stop();
                self.rack.clear();
                (self.history, self.place, self.fit) = (History::default(), 0, true);
                (self.saved, self.project, self.file) = (p.clone(), p, Some(file.to_owned()));
                (self.wave, self.roll) = (None, None);
                self.load_missing();
            }
            Err(e) => self.complain(format!("{e:#}")),
        }
    }

    fn load_missing(&mut self) {
        let files: Vec<_> = self.project.files().into_iter().filter(|f| !self.sounds.contains_key(&f.as_path().into())).collect();
        files.into_iter().for_each(|f| self.load(f));
        self.load_pads();
    }

    /// The settings the plugins have right now, put into the project.
    pub fn keep_settings(&mut self) {
        for i in self.project.inserts_mut() {
            if let Some(s) = self.rack.get(&i.id).filter(|r| r.status() == Status::Ready).and_then(|r| r.state().ok()) {
                i.keep(&s);
            }
        }
    }

    pub fn save(&mut self) {
        self.keep_settings();
        let chosen = self.file.clone().or_else(|| rfd::FileDialog::new().set_directory(keep::projects()).add_filter("Mcaster1DAWCast project", &["dawcast"]).set_file_name("Untitled.dawcast").save_file());
        let Some(file) = chosen else { return };
        match self.project.save(&file) {
            Ok(()) => {
                self.saved = self.project.clone();
                self.say(format!("Saved {}", file.display()));
                self.file = Some(file);
            }
            Err(e) => self.complain(format!("{e:#}")),
        }
    }

    /// The loudness of the whole mix, without making a file.
    pub fn check_loudness(&mut self) {
        self.keep_settings();
        self.exporting = Some(0.0);
        self.stop = Arc::default();
        let (to, p, sounds, stop) = (self.news.0.clone(), self.project.clone(), self.sounds.clone(), self.stop.clone());
        std::thread::spawn(move || {
            let done = check(&p, &sounds, |part| to.send(News::Exporting(part)).is_ok() && !stop.load(Relaxed));
            to.send(News::Checked(done))
        });
    }

    pub fn ask_for_export(&mut self) {
        self.asking = true;
    }

    pub fn can_export(&self) -> bool {
        self.exporting.is_none() && self.loading == 0 && self.project.length() > 0
    }

    fn export(&mut self) {
        self.keep_settings();
        let f = self.target.format;
        let title = Some(self.project.tags.title.replace(['/', ':'], "-")).filter(|t| !t.trim().is_empty());
        let name = title.or_else(|| Some(self.file.as_ref()?.file_stem()?.to_string_lossy().into_owned())).unwrap_or_else(|| "Mix".into());
        let Some(file) = rfd::FileDialog::new().add_filter(f.name(), &[f.ending()]).set_file_name(format!("{name}.{}", f.ending())).save_file() else { return };
        if self.sounds.contains_key(&file.as_path().into()) {
            return self.complain("This file is used in the project. Choose another name.");
        }
        self.asking = false;
        self.start_export(file, self.target.clone());
    }

    pub fn start_export(&mut self, file: PathBuf, target: Target) {
        self.exporting = Some(0.0);
        self.stop = Arc::default();
        let (to, p, sounds, stop) = (self.news.0.clone(), self.project.clone(), self.sounds.clone(), self.stop.clone());
        std::thread::spawn(move || {
            let done = export(&p, &sounds, &file, &target, |part| to.send(News::Exporting(part)).is_ok() && !stop.load(Relaxed));
            to.send(News::Exported(file, Box::new(target), done))
        });
    }

    pub fn exports(&self) -> bool {
        self.exporting.is_some()
    }

    /// Loudness of some frames of a sound, shown in the line at the bottom when it is known.
    pub fn start_measuring(&mut self, sound: Arc<Sound>, frames: std::ops::Range<usize>) {
        self.say("Measuring");
        let to = self.news.0.clone();
        std::thread::spawn(move || {
            let text = match measure(sound.frames.get(frames).unwrap_or_default()) {
                Ok((Some(l), peak)) => format!("{l:.1} LUFS, true peak {peak:.1} dB"),
                Ok((None, peak)) => format!("Too quiet or too short for its loudness, true peak {peak:.1} dB"),
                Err(e) => format!("It can't be measured: {e}"),
            };
            to.send(News::Measured(text))
        });
    }

    pub fn start_batch(&mut self, jobs: Vec<Job>, steps: Steps, folder: PathBuf) {
        self.exporting = Some(0.0);
        self.stop = Arc::default();
        let (to, sounds, target, stop) = (self.news.0.clone(), self.sounds.clone(), self.target.clone(), self.stop.clone());
        std::thread::spawn(move || {
            let all = batch(&jobs, &sounds, &steps, &target, &folder, |part| to.send(News::Exporting(part)).is_ok() && !stop.load(Relaxed));
            let bad = all.iter().filter_map(|(name, r)| r.as_ref().err().map(|e| format!("{name}: {e:#}"))).collect();
            to.send(News::Batch(all.iter().filter(|a| a.1.is_ok()).count(), bad))
        });
    }

    /// This version, and whether there is a newer one.
    fn show_about(&mut self, ctx: &egui::Context) {
        let mut open = true;
        egui::Window::new("About this version").open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.label(brand::heading(&format!("Mcaster1DAWCast {}", updates::VERSION), 16.0));
            ui.add_space(6.0);
            match &self.updates.found {
                _ if self.updates.is_asking() => { ui.label("Asking mcaster1.com"); }
                None => { ui.label("Not checked for a newer version yet."); }
                Some(Err(e)) => { ui.colored_label(brand::RED, e); }
                Some(Ok(r)) if r.order.is_gt() => {
                    ui.label(brand::heading(&format!("{} is here", r.version), 14.0));
                    egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| ui.label(&r.notes));
                    ui.add_space(6.0);
                    let b = egui::Button::new(brand::heading("Get it", 14.0).color(brand::NAVY)).fill(brand::GOLD).min_size(vec2(ui.available_width(), 32.0));
                    if ui.add(b).on_hover_text("Opens the page with the installers in your browser. Save your project and quit before you install.").clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(updates::PAGE));
                    }
                }
                Some(Ok(_)) => { ui.label("This is the newest version."); }
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(!self.updates.is_asking(), egui::Button::new("Check now")).on_hover_text("Asks mcaster1.com for the newest version").clicked() { self.updates.ask() }
                let mut look = !self.recorder.settings.no_updates;
                if ui.checkbox(&mut look, "Check at every start").on_hover_text("Nothing about you or your work is sent, and nothing is installed by itself").changed() {
                    self.recorder.settings.no_updates = !look;
                    if let Err(e) = self.recorder.settings.save() { self.complain(format!("The settings can't be saved: {e}")) }
                }
            });
        });
        self.about = open;
    }

    /// The window with everything about the file to come.
    fn ask(&mut self, ctx: &egui::Context) {
        let (mut open, mut go, mut many) = (true, false, false);
        egui::Window::new("Export").open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.set_width(430.0);
            let before = self.project.clone();
            let t = &mut self.target;
            egui::Grid::new("format").num_columns(2).spacing([14.0, 9.0]).show(ui, |ui| {
                format_rows(ui, t);
                if !t.format.has_tags() {
                    return;
                }
                let line = |ui: &mut Ui, name: &str| { ui.label(brand::heading(name, 13.0)); };
                let tags = &mut self.project.tags;
                for (name, text) in [("Title", &mut tags.title), ("Artist", &mut tags.artist), ("Album or show", &mut tags.album), ("Year", &mut tags.year), ("Genre", &mut tags.genre), ("Comment", &mut tags.comment)] {
                    line(ui, name);
                    let r = ui.add(egui::TextEdit::singleline(text).desired_width(290.0)).on_hover_text("Shown by players; kept in the project");
                    brand::name(ui, &r, name);
                    ui.end_row();
                }
                line(ui, "Cover");
                ui.horizontal(|ui| {
                    if ui.button("Choose").on_hover_text("A square JPEG or PNG picture").clicked() && let Some(f) = rfd::FileDialog::new().add_filter("Picture", &["jpg", "jpeg", "png"]).pick_file() {
                        tags.cover = Some(f);
                    }
                    match &tags.cover {
                        Some(f) => {
                            let name = f.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                            if ui.button("Remove").on_hover_text("Export without a cover").clicked() {
                                tags.cover = None;
                            }
                            ui.add(egui::Label::new(name).truncate());
                        }
                        None => { ui.label(RichText::new("none").color(brand::MUTED)); }
                    }
                });
                ui.end_row();
            });
            if self.project.tags != before.tags {
                self.untagged.get_or_insert(before);
            }
            ui.add_space(10.0);
            let b = egui::Button::new(brand::heading("Export", 14.0).color(brand::NAVY)).fill(brand::GOLD);
            go = ui.add_enabled(self.project.length() > 0, b.min_size(vec2(ui.available_width(), 34.0))).on_hover_text("Choose where to save it, then make the file").on_disabled_hover_text("There is nothing in the project yet").clicked();
            ui.add_space(4.0);
            many = ui.add_sized([ui.available_width(), 28.0], egui::Button::new("Many files at once")).on_hover_text("Convert, normalize or master a whole list of files").clicked();
        });
        self.asking = open && !many;
        if many {
            self.batch = Some(Batch::default());
        }
        if go {
            self.export();
        }
        // Everything typed while the window was open is one step of undo.
        if !self.asking && let Some(p) = self.untagged.take() {
            self.history.remember(p);
        }
    }

    pub fn add_plugin(&mut self, strip: u64, f: &Found) {
        self.keep_settings();
        self.remember();
        let id = self.project.add_plugin(strip, f.format, &f.id, &f.name);
        self.after_history();
        self.mixer.picking = None;
        if f.format == PluginFormat::Mc1 { self.mixer.effects.extend(id) }
    }

    pub fn strip_meters(&self) -> Option<&Meters> {
        self.player.as_ref().map(Player::meters)
    }

    pub fn running(&self, id: u64) -> Option<&Arc<Remote>> {
        self.rack.get(&id)
    }

    /// Those installed on this computer, and whether they are still being looked for.
    pub fn plugins(&self) -> &[Found] {
        self.plugins.as_deref().unwrap_or_default()
    }

    pub fn searching(&self) -> bool {
        self.plugins.is_none()
    }

    pub fn show_mixer(&mut self) {
        if self.wave.is_some() { self.close_wave() }
        self.close_roll();
        self.mixer.open = !self.mixer.open;
    }

    fn update(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_owned()).collect());
        self.add_files(dropped);
        while let Ok(n) = self.news.1.try_recv() {
            match n {
                News::Loaded(file, Ok(s)) => {
                    self.loading -= 1;
                    let length = s.frames.len() as u64;
                    self.sounds.insert(file.as_path().into(), Arc::new(s));
                    let pad = self.board.reads.iter().position(|f| *f == file).map(|n| self.board.reads.remove(n)).is_some();
                    if !pad && !self.project.files().contains(&file) { self.put(&file, length) }
                    self.after_history();
                }
                News::Loaded(_, Err(e)) => {
                    self.loading -= 1;
                    self.complain(format!("{e:#}"));
                }
                News::Plugins(all) => {
                    let (players, effects) = all.into_iter().partition(|f| f.instrument);
                    (self.hands.installed, self.plugins) = (players, Some(effects));
                }
                News::Batch(made, bad) => {
                    self.exporting = None;
                    let made = if made == 1 { "1 file was made".into() } else { format!("{made} files were made") };
                    match bad.first() {
                        _ if self.stop.load(Relaxed) => self.say(format!("Stopped. {made}.")),
                        Some(b) => self.complain(format!("{made}, {} failed. {b}", bad.len())),
                        None => self.say(format!("{made}.")),
                    }
                }
                News::Measured(text) => self.say(text),
                News::Checked(done) => {
                    self.exporting = None;
                    match done {
                        _ if self.stop.load(Relaxed) => self.say("Stopped"),
                        Ok((Some(l), peak)) => self.say(format!("Your show has {l:.1} LUFS and peaks at {peak:.1} dB. {}", podcast::advice(l, peak))),
                        Ok((None, _)) => self.complain("It is too quiet or too short to measure its loudness"),
                        Err(e) => self.complain(format!("It can't be measured: {e:#}")),
                    }
                }
                News::Exporting(part) => self.exporting = Some(part),
                News::Exported(file, target, done) => {
                    self.exporting = None;
                    match done {
                        Ok(m) => {
                            let how = match m.loudness {
                                Some(l) if l.limited => format!(" at {:.1} LUFS, as loud as it gets without distortion", l.after),
                                Some(l) => format!(" at {:.1} LUFS", l.after),
                                None if m.down > 0.0 => format!(", {:.1} dB quieter, so nothing is cut off", m.down),
                                None => String::new(),
                            };
                            if m.cut > 0.0 && target.cuts() {
                                self.complain(format!("{} is distorted: the mix is too loud", file.display()));
                                self.loud = Some((file, *target, m));
                            } else {
                                self.publishing.offer(&file, &self.project.tags.title, self.project.told_notes());
                                self.say(format!("Exported {}{how}", file.display()));
                            }
                        }
                        Err(_) if self.stop.load(Relaxed) => self.say("The export was stopped"),
                        Err(e) => self.complain(format!("The export failed: {e:#}")),
                    }
                }
            }
        }
        let others: Vec<_> = self.project.inserts().filter(|i| i.format != PluginFormat::Mc1).cloned().collect();
        for i in &others {
            if !self.rack.contains_key(&i.id) {
                match launch(i, false) {
                    Ok(r) => { self.rack.insert(i.id, r); }
                    Err(e) => return self.complain(format!("{e:#}")),
                }
            }
        }
        let ids: Vec<u64> = others.iter().map(|i| i.id).collect();
        if self.player.is_none() {
            self.rack.retain(|id, _| ids.contains(id));
        }
        let state = |id: &u64| self.rack.get(id).map(|r| r.status());
        let ready = self.loading == 0 && !ids.iter().any(|i| state(i) == Some(Status::Loading));
        if ready && std::mem::take(&mut self.options.window) { self.rack.values().for_each(|r| r.show()) }
        self.run_recorder(ready);
        self.run_session();
        self.run_hands();
        self.run_publishing();
        self.run_air();
        if self.waiting && ready {
            self.waiting = false;
            self.start_player();
        }
        if let Some(p) = &self.player {
            self.levels = p.levels();
            self.clipped |= self.levels.iter().any(|l| l.1 > 1.0);
            let (problem, dead, ended) = (p.problem(), p.dead(), p.position() >= if self.wave.is_some() { self.until } else { self.project.finish() } && !self.taking());
            if let Some(t) = problem {
                self.complain(t);
            }
            if dead {
                self.stop();
                self.complain("The sound output was closed or doesn't answer. Press Play to try again");
            } else if ended {
                self.stop();
                self.place = self.stretch().0;
                self.follow = true;
            }
            ctx.request_repaint();
        } else {
            self.levels.iter_mut().for_each(|l| *l = (l.0 * 0.8, l.1 * 0.8));
            ctx.request_repaint_after(Duration::from_millis(if self.waiting || self.loading > 0 || self.recorder.busy() || self.levels[0].0 > 0.001 { 30 } else { 250 }));
        }
        self.board.rest();
        self.updates.arrived();
        if self.board.sounds() { ctx.request_repaint() }
        self.watch_hands(ctx);
        self.watch_meters();
        self.keep_work();
        if ctx.input(|i| i.viewport().close_requested()) && !self.leave && self.on_air() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.ending = true;
        } else if ctx.input(|i| i.viewport().close_requested()) && !self.leave && self.keeper.is_some() && self.project != self.saved {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.leaving = true;
        }
        let state = crate::tray::State::of(self.player.is_some(), self.recording_from().is_some());
        if let Some(t) = &mut self.tray {
            t.tell(state);
        }
        self.scripted(ctx);
    }

    /// A file that was read comes into the project: a take where it was recorded, music on its track, others on a new one.
    pub fn put(&mut self, file: &Path, length: u64) {
        let goes = self.recorder.takes.remove(file);
        // All takes of one recording are one step of undo.
        if goes.is_none() || std::mem::take(&mut self.recorder.fresh) { self.remember() }
        self.wave = None;
        let Some(Goes { first, from, track }) = goes else {
            let clip = self.project.add_file(file, length, 0);
            self.chosen = Some(clip);
            self.fit = true;
            if let Some(beats) = dawcast_engine::loop_beats(file) && self.project.set_loop(clip, length, Some(beats)) {
                self.say(format!("This is a loop of {beats} beats: it follows the tempo. Drag its end to repeat it."));
            }
            return;
        };
        // What was heard before the recording's place is there, but cut off.
        let hidden = (from as i64 - first).clamp(0, length as i64 - 1) as u64;
        let start = first.max(from as i64) as u64;
        let there = track.and_then(|t| self.project.add_take(t, file, length, hidden, start));
        self.chosen = Some(there.unwrap_or_else(|| {
            let id = self.project.add_file(file, length, 0);
            if let Some(c) = self.project.clip_mut(id) { (c.offset, c.length, c.start) = (hidden, length - hidden, start) }
            id
        }));
    }

    /// Every few seconds, so a crash costs next to nothing.
    fn keep_work(&mut self) {
        if self.kept.elapsed() < Duration::from_secs(3) || self.rescue.is_some() {
            return;
        }
        self.kept = Instant::now();
        // What was done in the window of a plugin is work as well.
        for i in self.project.inserts_mut() {
            if let Some(s) = self.rack.get(&i.id).and_then(|r| r.edited()) { i.keep(&s) }
        }
        let takes = self.recorder.running();
        let now = (self.project != self.saved || !takes.is_empty()).then(|| Rescue { project: self.project.clone(), file: self.file.clone(), take: None, takes });
        if let Some(Err(e)) = self.keeper.as_mut().map(|k| k.keep(now)) {
            self.complain(format!("Unsaved work can't be kept safe: {e:#}"));
            self.keeper = None;
        }
    }

    fn recover(&mut self, r: Rescue) {
        self.stop();
        self.rack.clear();
        (self.history, self.place, self.fit) = (History::default(), 0, true);
        (self.project, self.file) = (r.project, r.file);
        self.recorder.fresh = true;
        for (file, from, track) in r.take.map(|(f, from)| (f, from, None)).into_iter().chain(r.takes).filter(|t| t.0.exists()) {
            self.recorder.takes.insert(file.clone(), Goes { first: from as i64, from, track });
            self.load(file);
        }
        self.load_missing();
        self.say("Your unsaved work is back. Save it to keep it.");
    }

    /// Questions that have to be answered first.
    fn questions(&mut self, ctx: &egui::Context) {
        let ask = |title: &str, text: &str, answers: &[(&str, &str)]| {
            let mut answer = None;
            egui::Modal::new(egui::Id::unique(title)).show(ctx, |ui| {
                ui.set_width(400.0);
                ui.label(brand::heading(title, 17.0));
                ui.add_space(4.0);
                ui.label(text);
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    for (i, (name, tip)) in answers.iter().enumerate() {
                        let b = egui::Button::new(brand::heading(name, 13.5)).min_size(vec2(90.0, 32.0));
                        if ui.add(if i == 0 { b.fill(brand::GOLD) } else { b }).on_hover_text(*tip).clicked() {
                            answer = Some(i);
                        }
                    }
                });
            });
            answer
        };
        if let Some((path, r)) = self.rescue.clone() {
            let answer = if self.options.recover { Some(0) } else { ask(
                "Recover your work?",
                &format!("Mcaster1DAWCast ended without saving. {}{} can be brought back.", match r.project.tracks.len() { 1 => "1 track".into(), n => format!("{n} tracks") }, if r.take.is_some() || !r.takes.is_empty() { " and a recording" } else { "" }),
                &[("Recover", "Open the project as it was"), ("Discard", "Forget the unsaved changes. Recordings stay on the disk.")],
            ) };
            if let Some(a) = answer {
                self.rescue = None;
                let mut safe = true;
                if a == 0 {
                    // Ours has to be written before the old one goes.
                    safe = self.keeper.as_mut().is_some_and(|k| k.keep(Some(r.clone())).is_ok());
                    self.recover(r);
                    self.kept = Instant::now();
                }
                if safe {
                    let _ = std::fs::remove_file(path);
                }
            }
        } else if self.ending && self.on_air() {
            match ask("End the live show?", "Listeners stop hearing you. A recording goes on until you stop it.", &[("Stay on air", "Go on with the show"), ("End it", "Nothing more is sent to the encoder")]) {
                Some(0) => self.ending = false,
                Some(_) => self.off_air(),
                None => {}
            }
        } else if let Some((file, target, m)) = self.loud.clone() {
            let share = if m.cut < 0.001 { "Some moments are".into() } else { format!("{:.1}% of it is", m.cut * 100.0) };
            let text = format!("{share} over the limit, by up to {:.1} dB. In the file this is cut off, which sounds distorted.\n\nThe file can be made again, turned down as a whole so that everything fits. Or close this and turn down what is too loud: often a plugin behind the one that masters.", m.peak);
            match ask("Your mix is too loud", &text, &[("Turn it down", "Make the same file again, quieter and without distortion"), ("Keep it", "Leave the file as it is")]) {
                Some(0) => {
                    self.loud = None;
                    self.start_export(file, Target { safe: true, ..target });
                }
                Some(_) => self.loud = None,
                None => {}
            }
        } else if self.leaving {
            let answers = [("Save", "Save the project, then close"), ("Don't save", "Close and lose the changes"), ("Cancel", "Keep working")];
            match ask("Save your changes?", "What isn't saved is lost, also what you did in the windows of plugins.", &answers) {
                Some(0) => {
                    self.save();
                    self.leaving = false;
                    self.leave = self.project == self.saved;
                }
                Some(1) => self.leave = true,
                Some(_) => self.leaving = false,
                None => {}
            }
            if self.leave {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    /// Runs for tests: play, take a picture, report, quit.
    fn scripted(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.options.guitar) {
            if self.guitar().is_none() { self.add_guitar(false) }
            self.recorder.settings.mode = Mode::Guitar;
            self.recorder.arm();
        }
        if std::mem::take(&mut self.options.notes) && let Some(c) = self.project.tracks.iter().flat_map(|t| &t.clips).find(|c| c.notes.is_some()).map(|c| c.id) { self.open_roll(c) }
        if std::mem::take(&mut self.options.publish) { self.recorder.settings.mode = Mode::Publishing }
        if std::mem::take(&mut self.options.basic) { self.recorder.settings.mode = Mode::Basic }
        if std::mem::take(&mut self.options.help) { self.help = Some(Help::default()) }
        if std::mem::take(&mut self.options.air) {
            self.recorder.settings.no_air_record = true;
            self.go_on_air();
        }
        if let Some(seconds) = self.options.record && self.begun.elapsed().as_secs_f32() < 60.0 {
            if !self.recorded {
                if !self.recorder.busy() && self.loading == 0 {
                    self.recorded = true;
                    self.record();
                }
                return;
            }
            if self.recording_from().is_some() && self.options.hit.is_some_and(|h| self.playhead() as f32 >= h * self.project.rate as f32) {
                self.options.hit = None;
                self.hit(0);
            }
            if self.recording_from().is_some_and(|f| (self.playhead() - f) as f32 >= seconds * self.project.rate as f32) {
                self.stop();
            }
            if self.recorder.busy() || self.loading > 0 || !self.recorder.takes.is_empty() {
                return;
            }
        } else if let Some(seconds) = self.options.play && self.begun.elapsed().as_secs_f32() < 60.0 {
            let played = self.playhead() as f32 / self.project.rate as f32;
            if self.options.hit.is_some_and(|h| played >= h) {
                self.options.hit = None;
                self.hit(0);
            }
            if played < seconds && (self.player.is_some() || self.waiting) {
                return;
            }
        } else if self.options.shot.is_none() || self.begun.elapsed() < Duration::from_secs(3) {
            return;
        }
        if self.closing {
            return;
        }
        (self.closing, self.leave) = (true, true);
        let gaps = self.gaps + self.player.as_ref().map_or(0, Player::gaps);
        if let Some((ms, gaps)) = self.guitar_delay() { println!("guitar: {ms:.1} ms from string to ear, {gaps} gaps") }
        println!("at {:.2} s, missing frames {gaps}, levels {:?}, {}", self.playhead() as f64 / f64::from(self.project.rate), self.levels, self.message.0);
        let Some(file) = self.options.shot.clone() else { return ctx.send_viewport_cmd(egui::ViewportCommand::Close) };
        let (c, once) = (ctx.clone(), Mutex::new(()));
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |p: Arc<egui::ColorImage>| {
            let _once = once.lock();
            let [w, h] = p.resolution();
            let bytes: Vec<u8> = p.pixels().iter().flat_map(|p| p.to_array()).collect();
            if let Err(e) = image::save_buffer(&file, &bytes, w as u32, h as u32, image::ExtendedColorType::Rgba8) {
                eprintln!("{e}");
            }
            c.send_viewport_cmd(egui::ViewportCommand::Close);
        })));
        ctx.request_repaint();
    }

    fn top(&mut self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = if ui.ctx().content_rect().width() < 1390.0 { 4.0 } else { 8.0 };
            if controls::button(ui, Kind::Start, 46.0, brand::BLUE, false, "Go to start", "Go to the start (Home)").clicked() {
                self.seek(0, true);
            }
            let plays = self.player.is_some() || self.waiting;
            if controls::button(ui, Kind::Play, 60.0, brand::GREEN, plays, "Play", "Play or stop (Space)").clicked() {
                self.toggle();
            }
            if controls::button(ui, Kind::Stop, 46.0, brand::GOLD, false, "Stop", "Stop here").clicked() {
                self.stop();
            }
            if controls::button(ui, Kind::Record, 46.0, brand::RED, self.recorder.busy(), "Record", "Record at the playhead while everything else plays, or stop (R)").clicked() {
                self.record();
            }
            ui.add_space(6.0);
            let t = self.playhead() as f64 / f64::from(self.project.rate);
            let text = format!("{:02}:{:02}:{:06.3}", t as u64 / 3600, t as u64 / 60 % 60, t % 60.0);
            ui.label(RichText::new(text).monospace().size(25.0).color(brand::GOLD)).on_hover_text("Where the playhead is: hours, minutes, seconds");
            ui.add_space(6.0);
            self.meters(ui);
            self.devices(ui);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let gold = egui::Button::new(brand::heading("Export", 14.0).color(brand::NAVY)).fill(brand::GOLD).min_size(vec2(74.0, 32.0));
                let ready = self.exporting.is_none() && self.loading == 0;
                if ui.add_enabled(ready, gold).on_hover_text("Save the finished mix, with all plugins, as WAV, MP3, M4A, FLAC and more").clicked() {
                    self.asking = true;
                }
                let button = |ui: &mut Ui, text: &str, on: bool, tip: &str| {
                    ui.add_enabled(on, egui::Button::new(text).min_size(vec2(0.0, 32.0))).on_hover_text(tip).clicked()
                };
                let (undo, redo) = self.history.can();
                if button(ui, "Redo", redo, &brand::keys("Do it again (Shift+Cmd+Z)")) { self.redo() }
                if button(ui, "Undo", undo, &brand::keys("Take the last change back (Cmd+Z)")) { self.undo() }
                if button(ui, "Edit", self.project.length() > 0 && self.wave.is_none(), "Open the chosen clip in the wave editor (E, or double click it)") { self.edit_chosen() }
                if button(ui, "Split", self.project.length() > 0 && self.wave.is_none(), "Cut the clip at the playhead (S)") { self.split() }
                if button(ui, "Save", true, &brand::keys("Save the project (Cmd+S)")) { self.save() }
                if button(ui, "Open", true, "Open a project") && let Some(f) = rfd::FileDialog::new().set_directory(keep::projects()).add_filter("Mcaster1DAWCast project", &["dawcast"]).pick_file() {
                    self.open(&f);
                }
                if button(ui, "Add files", true, "Put sound or MIDI files on new tracks") && let Some(f) = rfd::FileDialog::new().add_filter("Sound and MIDI", &[&FILES[..], &["mid", "midi"]].concat()).pick_files() {
                    self.add_files(f);
                }
            });
        });
    }

    fn meters(&self, ui: &mut Ui) {
        let (rect, r) = ui.allocate_exact_size(vec2(120.0, 34.0), egui::Sense::hover());
        // From -48 dB to +3.
        let place = |level: f32| ((20.0 * level.max(1e-5).log10() + 48.0) / 51.0).clamp(0.0, 1.0);
        for (i, (level, peak)) in self.levels.iter().enumerate() {
            let row = egui::Rect::from_min_size(rect.min + vec2(0.0, i as f32 * 18.0), vec2(rect.width(), 14.0));
            ui.painter().rect_filled(row, 3.0, brand::SCREEN);
            let parts = 30;
            for n in 0..parts {
                let at = n as f32 / parts as f32;
                let color = if at > place(1.0) - 0.01 { brand::RED } else if at > place(0.5) { brand::GOLD } else { brand::GREEN };
                let on = at < place(*level) || (place(*peak) - at).abs() < 0.5 / parts as f32 && *peak > 0.005;
                let x = row.left() + 2.0 + at * (row.width() - 4.0);
                let bar = egui::Rect::from_min_size(egui::pos2(x, row.top() + 2.5), vec2(2.8, 9.0));
                ui.painter().rect_filled(bar, 1.0, if on { color } else { color.gamma_multiply(0.18) });
            }
        }
        r.on_hover_text("Level of the left and right side");
        // Always has its place, so that nothing moves when it appears.
        ui.add_visible(self.clipped, egui::Label::new(brand::heading("CLIP", 12.0).color(brand::GOLD))).on_hover_text("It was too loud and is distorted. Turn the master down, then play again.");
    }

    fn master(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(brand::heading("Master", 18.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let text = if self.mixer.open && self.wave.is_none() && self.roll.is_none() { "Show tracks" } else { "Show mixer" };
                let b = egui::Button::new(brand::heading(text, 13.0).color(brand::WHITE)).fill(brand::CORP_BLUE).min_size(vec2(104.0, 28.0));
                if ui.add(b).on_hover_text("Change between the tracks and the mixer, with effects and buses for every track (X)").clicked() { self.show_mixer() }
            });
        });
        ui.horizontal(|ui| {
            let before = self.project.clone();
            let old = self.now(Control::Volume(MASTER));
            let mut gain = old;
            let shown = if gain <= -60.0 { "off".into() } else { format!("{gain:+.1} dB") };
            let t = controls::knob(ui, &mut gain, -60.0..=12.0, 0.0, 84.0, brand::GOLD, "Master volume", &shown);
            if t.begins { self.history.remember(before) }
            if t.changed { self.steer(Control::Volume(MASTER), old, gain) }
            ui.vertical(|ui| {
                ui.add_space(20.0);
                ui.label(RichText::new(shown).monospace().size(18.0));
                ui.label(RichText::new("After the plugins").color(brand::MUTED));
            });
        });
        ui.separator();
        ui.label(brand::heading("Mastering plugins", 14.0));
        let inserts = self.project.master.clone();
        if let Some(a) = mixer::chain(self, ui, &inserts) { self.carry_out(a) }
        let all = self.available();
        let there = |id: &str| self.project.master.iter().any(|i| i.plugin == id);
        if let Some(f) = all.iter().find(|f| f.id == LANDR && !there(LANDR)) {
            let b = egui::Button::new(brand::heading("Add LANDR Mastering Pro", 13.5).color(brand::WHITE)).fill(brand::CORP_BLUE);
            if ui.add_sized([ui.available_width(), 34.0], b).on_hover_text("Put LANDR on the master, then play the loudest part of the song").clicked() {
                self.add_plugin(MASTER, &f.clone());
            }
        }
        if ui.add_sized([ui.available_width(), 30.0], egui::Button::new("Add a plugin")).on_hover_text("Choose one of our own effects, or any Audio Unit or VST3 on this computer").clicked() {
            (self.mixer.picking, self.mixer.players) = (Some(MASTER), false);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.show(ui);
    }
}

impl App {
    pub fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.update(&ctx);
        timeline::keys(self, &ctx);
        let frame = |fill, x, y| egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(x, y));
        Panel::top("transport").exact_size(76.0).frame(frame(brand::NAVY, 14, 6)).show(ui, |ui| self.top(ui));
        Panel::bottom("status").exact_size(28.0).frame(frame(brand::ACCENT_BG, 12, 4)).show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                if let Some(part) = self.exporting {
                    ui.add(egui::ProgressBar::new(part).desired_width(220.0).text("Exporting"));
                    if ui.button("Stop").on_hover_text("Stop the export; nothing is left behind").clicked() {
                        self.stop.store(true, Relaxed);
                    }
                } else if self.loading > 0 {
                    ui.spinner();
                    ui.label("Reading files");
                } else {
                    ui.colored_label(if self.message.1 { brand::RED } else { brand::TEXT }, &self.message.0);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let new = self.updates.news().map(|r| r.version.clone());
                    let text = match &new {
                        Some(v) => brand::heading(&format!("New: {v}"), 13.0).color(brand::NAVY),
                        None => RichText::new(updates::VERSION),
                    };
                    let b = egui::Button::new(text).min_size(vec2(0.0, 20.0));
                    let r = ui.add(if new.is_some() { b.fill(brand::GOLD) } else { b.frame(false) }).on_hover_text("About this version, and whether there is a newer one");
                    brand::name(ui, &r, "Version");
                    if r.clicked() { self.about = true }
                    if ui.add(egui::Button::new("Help").min_size(vec2(44.0, 20.0))).on_hover_text("How everything works, and all keys (F1)").clicked() { self.help = if self.help.is_some() { None } else { Some(Help::default()) } }
                    ui.label(format!("{} Hz", self.project.rate));
                });
            });
        });
        Panel::right("master").exact_size(272.0).frame(frame(brand::LIGHT, 14, 12)).show(ui, |ui| {
            self.modes(ui);
            match self.recorder.settings.mode {
                Mode::Basic => basic::panel(self, ui),
                Mode::Podcaster => podcast::panel(self, ui),
                Mode::Guitar => guitar::panel(self, ui),
                Mode::Publishing => crate::publish::panel(self, ui),
                Mode::Pro => { egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| { self.master(ui); crate::song::panel(self, ui) }); }
            }
        });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(brand::WHITE)).show(ui, |ui| {
            if self.wave.is_some() { wave::show(self, ui) } else if self.roll.is_some() { crate::roll::show(self, ui) } else if self.mixer.open { mixer::show(self, ui) } else { timeline::show(self, ui) }
        });
        help::show(self, &ctx);
        if self.about { self.show_about(&ctx) }
        if self.asking {
            self.ask(&ctx);
        }
        self.effect_windows(&ctx);
        self.picker(&ctx);
        self.batch_window(&ctx);
        self.questions(&ctx);
        crate::publish::windows(self, &ctx);
    }
}

/// Everything about the kind of file, as rows of a grid with two columns.
pub fn format_rows(ui: &mut Ui, t: &mut Target) {
    let line = |ui: &mut Ui, name: &str| { ui.label(brand::heading(name, 13.0)); };
    line(ui, "Format");
    let r = egui::ComboBox::from_id_salt("format").width(230.0).selected_text(t.format.name()).show_ui(ui, |ui| {
        for f in FileFormat::ALL {
            ui.selectable_value(&mut t.format, *f, f.name()).on_hover_text(f.about());
        }
    });
    brand::name(ui, &r.response, "Format");
    r.response.on_hover_text("The kind of file");
    t.fit();
    ui.end_row();
    ui.label("");
    ui.add(egui::Label::new(RichText::new(t.format.about()).color(brand::MUTED)).wrap());
    ui.end_row();
    if t.format.depths().is_empty() {
        line(ui, "Quality");
        let r = egui::ComboBox::from_id_salt("quality").width(230.0).selected_text(format!("{} kbps", t.kbps)).show_ui(ui, |ui| {
            for k in t.format.bit_rates() {
                ui.selectable_value(&mut t.kbps, *k, format!("{k} kbps"));
            }
        });
        brand::name(ui, &r.response, "Quality");
        r.response.on_hover_text("More sounds better and makes a larger file");
    } else {
        line(ui, "Bits");
        ui.horizontal(|ui| {
            for d in t.format.depths() {
                let name = if d.bits() == 32 { "32 float".into() } else { d.bits().to_string() };
                ui.selectable_value(&mut t.depth, *d, name).on_hover_text("24 for mastering, 16 for CD");
            }
        });
    }
    ui.end_row();
    line(ui, "Sample rate");
    ui.horizontal(|ui| {
        for r in t.format.rates() {
            ui.selectable_value(&mut t.rate, *r, format!("{} kHz", f64::from(*r) / 1000.0)).on_hover_text("48 kHz is the rate of the project, 44.1 kHz the one of CDs");
        }
    });
    ui.end_row();
    line(ui, "Loudness");
    ui.horizontal(|ui| {
        for (name, l, tip) in [("As it is", None, "Leave the level of the mix alone"), ("-14", Some(-14.0), "LUFS, for music on streaming services"), ("-16", Some(-16.0), "LUFS, for podcasts"), ("-23", Some(-23.0), "LUFS, for radio and TV in Europe; -24 in America is close")] {
            ui.selectable_value(&mut t.loudness, l, name).on_hover_text(tip);
        }
    });
    ui.end_row();
}
