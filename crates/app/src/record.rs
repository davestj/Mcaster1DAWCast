// SPDX-License-Identifier: GPL-3.0-or-later
//! Recording over what is playing, and the choice of devices.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

use dawcast_engine::{Devices, Event, Input, InputFormat, InputSettings, Part, Take, watch_devices};
use eframe::egui::{self, RichText, Ui, vec2};

use crate::app::App;
use crate::keep::{Settings, new_take};
use crate::brand;

#[derive(Default)]
enum State {
    #[default]
    Off,
    /// Record was pressed; device or plugins aren't ready yet.
    Waiting,
    Running { path: PathBuf, from: u64 },
    Finishing { from: u64 },
}

pub struct Recorder {
    pub settings: Settings,
    input: Option<Input>,
    format: Option<InputFormat>,
    state: State,
    /// Where the first moment of the shared clock would be in the project.
    zero: Option<i64>,
    /// Where finished takes go: their first frame, and the first one that is shown.
    pub takes: HashMap<PathBuf, (i64, u64)>,
    watch: Receiver<anyhow::Result<Devices>>,
    devices: Devices,
    level: f32,
}

impl Recorder {
    pub fn new(settings: Settings) -> Self {
        Self { settings, input: None, format: None, state: State::Off, zero: None, takes: HashMap::new(), watch: watch_devices(), devices: Devices::default(), level: 0.0 }
    }

    pub fn busy(&self) -> bool {
        !matches!(self.state, State::Off)
    }

    pub fn from(&self) -> Option<u64> {
        if let State::Running { from, .. } = self.state { Some(from) } else { None }
    }

    pub fn running(&self) -> Option<(PathBuf, u64)> {
        if let State::Running { path, from } = &self.state { Some((path.clone(), *from)) } else { None }
    }

    fn arm(&mut self) {
        if self.input.is_none() {
            let channels = if self.settings.channels.is_empty() { vec![0, 1] } else { self.settings.channels.clone() };
            self.input = Some(Input::open(InputSettings { device: self.settings.input.clone(), channels, ..Default::default() }));
        }
    }
}

impl App {
    pub fn recording_from(&self) -> Option<u64> {
        self.recorder.from()
    }

    /// Starts a recording at the playhead, or ends it.
    pub fn record(&mut self) {
        if self.recorder.busy() {
            return self.stop();
        }
        self.stop();
        self.wave = None;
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
                    self.stop();
                    self.recorder.state = State::Off;
                    takes.into_iter().for_each(|t| self.place(t, from));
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
            let (path, from) = (new_take(self.project_file()), self.playhead());
            if let Some(i) = &self.recorder.input {
                i.start(vec![Part { path: path.clone(), channels: Vec::new() }], None);
            }
            self.recorder.zero = None;
            self.recorder.state = State::Running { path, from };
            self.start_player();
        }
        // The clock of the output settles in the first moments.
        if let State::Running { from, .. } = self.recorder.state
            && self.playhead() < from + 2 * u64::from(self.project.rate)
            && let Some(z) = self.place_at(0)
        {
            self.recorder.zero = Some(z);
        }
    }

    fn place(&mut self, t: Take, from: u64) {
        if t.frames == 0 {
            return self.complain("Nothing was recorded");
        }
        let first = self.recorder.zero.map_or(from as i64, |z| z + (t.started as f64 / 1e9 * f64::from(self.project.rate)).round() as i64);
        self.recorder.takes.insert(t.path.clone(), (first, from));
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
        let busy = self.recorder.busy();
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
