// SPDX-License-Identifier: GPL-3.0-or-later
//! Recording over what is playing, and the choice of devices.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

use dawcast_engine::{Devices, Event, Input, InputFormat, InputSettings, Part, Take, watch_devices};
use eframe::egui::{self, RichText, Ui, vec2};

use crate::app::App;
use crate::keep::{Mode, Settings, new_take, new_takes};
use crate::brand;

#[derive(Default)]
enum State {
    #[default]
    Off,
    /// Record was pressed; device or plugins aren't ready yet.
    Waiting,
    /// The files, and the track of each.
    Running { takes: Vec<(PathBuf, Option<u64>)>, from: u64 },
    Finishing { from: u64 },
}

pub struct Recorder {
    pub settings: Settings,
    pub input: Option<Input>,
    pub format: Option<InputFormat>,
    state: State,
    /// Where the first moment of the shared clock would be in the project.
    zero: Option<i64>,
    /// The files of the last recording, and the track of each.
    parts: Vec<(PathBuf, Option<u64>)>,
    /// Where finished takes go.
    pub takes: HashMap<PathBuf, Goes>,
    /// The next finished take is the first of a recording, so undo goes back to before it.
    pub fresh: bool,
    watch: Receiver<anyhow::Result<Devices>>,
    devices: Devices,
    level: f32,
}

/// Where a finished take belongs.
#[derive(Debug, Clone, Copy)]
pub struct Goes {
    /// Where its first frame would be.
    pub first: i64,
    /// The first one that is shown.
    pub from: u64,
    /// The track, or a new one.
    pub track: Option<u64>,
}

impl Recorder {
    pub fn new(settings: Settings) -> Self {
        Self { settings, input: None, format: None, state: State::Off, zero: None, parts: Vec::new(), takes: HashMap::new(), fresh: false, watch: watch_devices(), devices: Devices::default(), level: 0.0 }
    }

    pub fn busy(&self) -> bool {
        !matches!(self.state, State::Off)
    }

    pub fn from(&self) -> Option<u64> {
        if let State::Running { from, .. } = self.state { Some(from) } else { None }
    }

    pub fn running(&self) -> Vec<(PathBuf, u64, Option<u64>)> {
        if let State::Running { takes, from } = &self.state { takes.iter().map(|(p, t)| (p.clone(), *from, *t)).collect() } else { Vec::new() }
    }

    /// Whether it is recorded right now on this track.
    pub fn records_on(&self, track: u64) -> bool {
        matches!(&self.state, State::Running { takes, .. } if takes.iter().any(|t| t.1 == Some(track)))
    }

    /// How many inputs the chosen device has, as far as is known.
    pub fn inputs(&self) -> usize {
        let chosen = self.devices.all.iter().filter(|d| d.input.is_some()).find(|d| self.settings.input.as_ref().is_none_or(|i| *i == d.id));
        let open = self.format.as_ref().map(|f| usize::from(f.inputs));
        open.or_else(|| chosen.and_then(|d| d.input.as_ref()).filter(|_| self.settings.input.is_some()).map(|i| usize::from(i.channels))).unwrap_or(2)
    }

    /// Loudest sample of some inputs since it was last asked for, while the input is on.
    pub fn peak(&self, inputs: &[usize]) -> Option<f32> {
        let i = self.input.as_ref()?;
        Some(inputs.iter().map(|c| i.peak(*c)).fold(0.0, f32::max))
    }

    /// Whether a device with an ASIO driver is installed.
    pub fn direct(&self) -> bool {
        self.devices.all.iter().any(|d| dawcast_engine::asio::is(Some(&d.id)))
    }

    pub fn arm(&mut self) {
        if self.input.is_none() {
            let channels = if self.settings.channels.is_empty() { vec![0, 1] } else { self.settings.channels.clone() };
            let buffer = (self.settings.mode == Mode::Guitar).then(|| self.settings.guitar_buffer.unwrap_or(crate::guitar::USUAL));
            self.input = Some(Input::open(InputSettings { device: self.settings.input.clone(), channels, buffer, ..Default::default() }));
        }
    }
}

impl App {
    pub fn recording_from(&self) -> Option<u64> {
        self.recorder.from().or(self.hands.from)
    }

    /// Starts a recording at the playhead, or ends it.
    pub fn record(&mut self) {
        if self.taking() {
            return self.stop();
        }
        if self.roll.is_some() { return self.record_keys() }
        if self.recorder.settings.mode == Mode::Podcaster && self.project.tracks.iter().any(|t| t.talks()) && !self.project.tracks.iter().any(|t| t.talks() && !t.inputs.is_empty()) {
            return self.complain("Nobody has a microphone yet. Choose one beside a name on the right.");
        }
        self.stop();
        self.wave = None;
        if self.recorder.settings.mode == Mode::Guitar && self.guitar().is_none() { self.add_guitar(false) }
        self.recorder.arm();
        self.recorder.state = State::Waiting;
    }

    /// Part of `stop`: the file is completed, then it appears as a track.
    pub fn end_take(&mut self) {
        let r = &mut self.recorder;
        r.state = match std::mem::take(&mut r.state) {
            State::Running { from, .. } => {
                if let Some(i) = &r.input {
                    i.stop();
                }
                State::Finishing { from }
            }
            State::Finishing { from } => State::Finishing { from },
            _ => State::Off,
        };
    }

    pub fn run_recorder(&mut self, ready: bool) {
        while let Ok(d) = self.recorder.watch.try_recv() {
            match d {
                Ok(d) => self.recorder.devices = d,
                Err(e) => self.complain(format!("{e:#}")),
            }
        }
        while let Some(e) = self.recorder.input.as_ref().and_then(Input::poll) {
            match e {
                Event::Ready(f) => self.recorder.format = Some(f),
                Event::Finished(takes) => {
                    let from = match self.recorder.state { State::Running { from, .. } | State::Finishing { from } => from, _ => 0 };
                    let tracks = self.recorder.parts.clone();
                    self.stop();
                    self.recorder.state = State::Off;
                    self.recorder.fresh = true;
                    for t in takes {
                        let track = tracks.iter().find(|p| p.0 == t.path).and_then(|p| p.1);
                        self.place(t, from, track);
                    }
                }
                Event::Failed(e) => {
                    self.stop();
                    (self.recorder.input, self.recorder.format, self.recorder.state) = (None, None, State::Off);
                    self.complain(format!("It can't record: {e}"));
                }
            }
        }
        if let Some(i) = &self.recorder.input {
            self.recorder.level = i.levels().iter().fold(self.recorder.level * 0.85, |m, l| m.max(l.1));
        }
        if matches!(self.recorder.state, State::Waiting) && self.recorder.format.is_some() && ready {
            let from = self.playhead();
            match self.parts() {
                Ok(parts) => {
                    let takes: Vec<_> = parts.iter().map(|(p, t)| (p.path.clone(), *t)).collect();
                    self.recorder.parts.clone_from(&takes);
                    if let Some(i) = &self.recorder.input {
                        i.start(parts.into_iter().map(|p| p.0).collect(), None);
                    }
                    self.recorder.zero = None;
                    self.recorder.state = State::Running { takes, from };
                    self.start_player();
                }
                Err(e) => {
                    self.recorder.state = State::Off;
                    self.complain(e);
                }
            }
        }
        // The clock of the output settles in the first moments.
        if let State::Running { from, .. } = self.recorder.state
            && self.playhead() < from + 2 * u64::from(self.project.rate)
            && let Some(z) = self.place_at(0)
        {
            self.recorder.zero = Some(z);
        }
    }

    /// What is recorded where: in a show everyone with a microphone on a track of their own, in a session the guitar, otherwise one new track.
    fn parts(&self) -> Result<Vec<(Part, Option<u64>)>, String> {
        let talks: Vec<_> = match self.recorder.settings.mode {
            Mode::Podcaster => self.project.tracks.iter().filter(|t| t.talks() && !t.inputs.is_empty()).collect(),
            Mode::Guitar => self.guitar().into_iter().filter(|t| !t.inputs.is_empty()).collect(),
            _ => Vec::new(),
        };
        if talks.is_empty() {
            return Ok(vec![(Part { path: new_take(self.project_file()), channels: Vec::new() }, None)]);
        }
        if let Some(f) = &self.recorder.format
            && let Some((t, c)) = talks.iter().find_map(|t| Some((t, t.inputs.iter().find(|c| **c >= usize::from(f.inputs))?)))
        {
            return Err(format!("{} can't be recorded: {} has no input {}. Choose another one on the right.", t.name, f.device, c + 1));
        }
        let names: Vec<String> = talks.iter().map(|t| t.name.clone()).collect();
        let files = new_takes(self.project_file(), &names);
        Ok(talks.iter().zip(files).map(|(t, path)| (Part { path, channels: t.inputs.clone() }, Some(t.id))).collect())
    }

    fn place(&mut self, t: Take, from: u64, track: Option<u64>) {
        if t.frames == 0 {
            return self.complain("Nothing was recorded");
        }
        let first = self.recorder.zero.map_or(from as i64, |z| z + (t.started as f64 / 1e9 * f64::from(self.project.rate)).round() as i64);
        if first + t.frames as i64 <= from as i64 {
            return self.say("Stopped before the count was over, so nothing was recorded");
        }
        self.recorder.takes.insert(t.path.clone(), Goes { first, from, track });
        if t.digital_silence {
            self.complain("Only silence was recorded. Check the input, and System Settings, Privacy & Security, Microphone.");
        } else if t.lost_frames > 0 {
            self.complain(format!("{} frames were lost because the disk was too slow", t.lost_frames));
        } else {
            self.say(format!("Recorded {:.1} seconds: {}", t.seconds(), t.path.display()));
        }
        println!("take {} frames {} lost {} xruns {} silence {} first {first} from {from}", t.path.display(), t.frames, t.lost_frames, t.xruns, t.digital_silence);
        self.load(t.path);
    }

    /// Both devices, and the level of the input.
    pub fn devices(&mut self, ui: &mut Ui) {
        // Another device would be a hole in a live show.
        let busy = self.recorder.busy() || self.on_air();
        let r = &mut self.recorder;
        let before = r.settings.clone();
        let name = |id: &Option<String>, all: &Devices| match id {
            None => "System default".into(),
            Some(id) => all.all.iter().find(|d| d.id == *id).map_or_else(|| "Not connected".into(), |d| d.name.clone()),
        };
        let word = |ui: &mut Ui, text: &str| { ui.add_sized([24.0, 24.0], egui::Label::new(RichText::new(text).color(brand::ON_NAVY).size(12.0))); };
        // Gives way to the buttons beside it in a narrow window.
        let wide = (190.0 - (1400.0 - ui.ctx().content_rect().width())).clamp(90.0, 190.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 5.0);
            ui.add_space(5.0);
            ui.horizontal(|ui| {
                word(ui, "In");
                let list: Vec<String> = r.settings.channels.iter().map(|c| (c + 1).to_string()).collect();
                let text = if list.is_empty() { name(&r.settings.input, &r.devices) } else { format!("{}: {}", name(&r.settings.input, &r.devices), list.join("+")) };
                ui.add_enabled_ui(!busy, |ui| {
                    let c = egui::ComboBox::from_id_salt("input").width(wide).truncate().selected_text(text).show_ui(ui, |ui| {
                        let mut pick = |ui: &mut Ui, text: String, input: Option<String>, channels: Vec<usize>| {
                            let on = r.settings.input == input && r.settings.channels == channels;
                            if ui.selectable_label(on, text).clicked() {
                                (r.settings.input, r.settings.channels) = (input, channels);
                            }
                        };
                        pick(ui, "System default".into(), None, Vec::new());
                        for d in &r.devices.all {
                            let n = d.input.as_ref().map_or(0, |i| usize::from(i.channels)).min(16);
                            for c in (0..n.saturating_sub(1)).step_by(2) {
                                pick(ui, format!("{}: {}+{}", d.name, c + 1, c + 2), Some(d.id.clone()), vec![c, c + 1]);
                            }
                            for c in 0..n {
                                pick(ui, format!("{}: {}", d.name, c + 1), Some(d.id.clone()), vec![c]);
                            }
                        }
                    });
                    brand::name(ui, &c.response, "Input");
                    c.response.on_hover_text("The microphone or line that Record uses");
                });
                let on = r.input.is_some();
                let b = egui::Button::new(if on { "On" } else { "Test" }).min_size(vec2(38.0, 0.0));
                if ui.add_enabled(!busy, b).on_hover_text("Turn the input on or off, to see its level before recording").clicked() {
                    if on { (r.input, r.format, r.level) = (None, None, 0.0) } else { r.arm() }
                }
            });
            ui.horizontal(|ui| {
                word(ui, "Out");
                ui.add_enabled_ui(!busy, |ui| {
                    let c = egui::ComboBox::from_id_salt("output").width(wide).truncate().selected_text(name(&r.settings.output, &r.devices)).show_ui(ui, |ui| {
                        ui.selectable_value(&mut r.settings.output, None, "System default");
                        for d in r.devices.all.iter().filter(|d| d.output.is_some()) {
                            ui.selectable_value(&mut r.settings.output, Some(d.id.clone()), &d.name);
                        }
                    });
                    brand::name(ui, &c.response, "Output");
                    c.response.on_hover_text("Where you hear the project");
                });
                let (rect, m) = ui.allocate_exact_size(vec2(38.0, 10.0), egui::Sense::hover());
                let part = ((20.0 * r.level.max(1e-5).log10() + 60.0) / 60.0).clamp(0.0, 1.0);
                ui.painter().rect_filled(rect, 3.0, brand::SCREEN);
                let full = egui::Rect::from_min_size(rect.min, vec2(rect.width() * part, rect.height()));
                ui.painter().rect_filled(full, 3.0, if r.level > 0.98 { brand::RED } else if r.level > 0.5 { brand::GOLD } else { brand::GREEN });
                m.on_hover_text("Level of the input. Speak: it should reach green, never red.");
            });
        });
        if r.settings != before {
            if (&r.settings.input, &r.settings.channels) != (&before.input, &before.channels) {
                let on = r.input.is_some();
                (r.input, r.format, r.level) = (None, None, 0.0);
                if on {
                    r.arm();
                }
            }
            let (output, saved) = (r.settings.output != before.output, r.settings.save());
            if let Err(e) = saved {
                self.complain(format!("The settings can't be saved: {e}"));
            }
            if output && self.plays() {
                self.seek(self.playhead(), true);
            }
        }
    }
}
