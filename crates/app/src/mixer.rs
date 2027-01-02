// SPDX-License-Identifier: GPL-3.0-or-later
//! The mixer: a strip for every track and bus. The master has its own place at the right of the window.

use std::collections::{HashMap, VecDeque};

use dawcast_core::{Control, Insert, MASTER, PluginFormat};
use dawcast_host::{Found, Status};
use eframe::egui::{self, Align, Layout, Rect, Sense, Stroke, Ui, pos2, vec2};

use crate::app::App;
use crate::automate::side;
use crate::{brand, controls};

const WIDTH: f32 = 148.0;
const FADER: f32 = 190.0;
/// Moments of an effect's work that are shown.
pub const MOMENTS: usize = crate::panels::MOMENTS;

#[derive(Default)]
pub struct Mixer {
    /// Shown instead of the tracks.
    pub open: bool,
    levels: HashMap<u64, [f32; 2]>,
    /// Our own effects whose windows are open, and how much they turned down lately.
    pub effects: Vec<u64>,
    pub past: HashMap<u64, VecDeque<f32>>,
    /// The band chosen in an equalizer.
    pub band: usize,
    /// The strip that is to get another plugin.
    pub picking: Option<u64>,
    /// It is to get an instrument instead.
    pub players: bool,
    search: String,
    /// Only plugins of this maker, for this purpose and in this format.
    maker: Option<String>,
    kind: Option<&'static str>,
    format: Option<PluginFormat>,
    /// The strip whose name is being typed.
    renaming: Option<u64>,
}

/// What was asked for in a list of plugins.
pub enum Ask {
    Open(u64),
    Bypass(u64),
    Raise(u64),
    Remove(u64),
}

impl App {
    /// Once in every picture.
    pub fn watch_meters(&mut self) {
        let strips = self.project.tracks.iter().map(|t| t.id).chain(self.project.buses.iter().map(|b| b.id));
        for id in strips.collect::<Vec<_>>() {
            let now = self.strip_meters().map_or([0.0; 2], |m| m.take(id));
            let level = self.mixer.levels.entry(id).or_default();
            level.iter_mut().zip(now).for_each(|(l, n)| *l = n.max(*l * 0.88));
        }
        let plays = self.plays();
        let now: Vec<(u64, f32)> = self.mixer.effects.iter().map(|id| (*id, self.strip_meters().map_or(0.0, |m| m.take(*id)[0]))).collect();
        for (id, v) in now.into_iter().filter(|_| plays) {
            let past = self.mixer.past.entry(id).or_default();
            past.push_back(v);
            if past.len() > MOMENTS { past.pop_front(); }
        }
    }

    pub fn status(&self, i: &Insert) -> Status {
        if i.format == PluginFormat::Mc1 {
            return if mc1::find(&i.plugin).is_some() { Status::Ready } else { Status::Failed("this version doesn't have it".into()) };
        }
        self.running(i.id).map_or(Status::Loading, |r| r.status())
    }

    pub fn carry_out(&mut self, ask: Ask) {
        match ask {
            Ask::Open(id) => match self.running(id) {
                Some(r) => r.show(),
                None => {
                    self.mixer.effects.retain(|e| *e != id);
                    self.mixer.effects.push(id);
                }
            },
            Ask::Bypass(id) => {
                self.keep_settings();
                self.remember();
                self.project.inserts_mut().filter(|i| i.id == id).for_each(|i| i.bypass = !i.bypass);
                self.changed();
            }
            Ask::Raise(id) => {
                self.keep_settings();
                self.remember();
                self.project.raise_plugin(id);
                self.changed();
            }
            Ask::Remove(id) => {
                self.keep_settings();
                self.remember();
                self.project.remove_plugin(id);
                self.after_history();
            }
        }
    }

    /// Our own effects, then everything installed.
    pub fn available(&self) -> Vec<Found> {
        let ours = mc1::all().map(|a| Found { format: PluginFormat::Mc1, id: a.id.into(), maker: "Mcaster1".into(), name: a.name.into(), instrument: false, kind: a.kind.name() });
        // They may also be installed for other programs; once is enough here.
        let twice = |f: &Found| f.maker == "Mcaster1" && mc1::all().any(|a| a.name == f.name);
        ours.chain(self.plugins().iter().filter(|f| !twice(f)).cloned()).collect()
    }

    /// The window to choose a plugin from.
    pub fn picker(&mut self, ctx: &egui::Context) {
        let Some(strip) = self.mixer.picking else { return };
        let place = if strip == MASTER { "the master".into() } else {
            let bus = self.project.buses.iter().find(|b| b.id == strip).map(|b| b.name.clone());
            match bus.or_else(|| self.project.tracks.iter().find(|t| t.id == strip).map(|t| t.name.clone())) {
                Some(n) => n,
                None => return self.mixer.picking = None,
            }
        };
        let players = self.mixer.players;
        let all = if players { self.hands.installed.clone() } else { self.available() };
        let words = if players { "instruments" } else { "effects" };
        let (mut open, mut add) = (true, None);
        egui::Window::new(if players { format!("Choose an instrument for {place}") } else { format!("Add an effect to {place}") }).id(egui::Id::unique("picker")).open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.set_width(560.0);
            let m = &mut self.mixer;
            let r = ui.add(egui::TextEdit::singleline(&mut m.search).hint_text("Search by name, maker or type").desired_width(f32::INFINITY));
            brand::name(ui, &r, "Search plugins");
            let q = m.search.to_lowercase();
            let said = |f: &Found| q.split_whitespace().all(|w| format!("{} {} {}", f.name, f.maker, f.kind).to_lowercase().contains(w));
            let of = |f: &Found, maker: bool, kind: bool, format: bool| said(f) && (!maker || m.maker.as_ref().is_none_or(|x| *x == f.maker)) && (!kind || m.kind.is_none_or(|x| x == f.kind)) && (!format || m.format.is_none_or(|x| x == f.format));
            let fits: Vec<&Found> = all.iter().filter(|f| of(f, true, true, true)).collect();
            // Each list shows what the other two leave, so no choice is empty.
            let count = |names: &mut dyn Iterator<Item = String>| { let mut all = std::collections::BTreeMap::new(); names.for_each(|n| *all.entry(n).or_insert(0) += 1); all };
            let makers = count(&mut all.iter().filter(|f| of(f, false, true, true)).map(|f| f.maker.clone()));
            let kinds = count(&mut all.iter().filter(|f| of(f, true, false, true)).map(|f| f.kind.into()));
            let formats = count(&mut all.iter().filter(|f| of(f, true, true, false)).map(|f| format_name(f.format).into()));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if let Some(n) = filter(ui, "Maker", "All makers", m.maker.as_deref(), &makers, 190.0) { m.maker = n }
                if let Some(n) = filter(ui, "Type", "All types", m.kind, &kinds, 130.0) { m.kind = n.and_then(|n| all.iter().find(|f| f.kind == n)).map(|f| f.kind) }
                if let Some(n) = filter(ui, "Format", "All formats", m.format.map(format_name), &formats, 100.0) { m.format = n.and_then(|n| all.iter().find(|f| format_name(f.format) == n)).map(|f| f.format) }
                let set = m.maker.is_some() || m.kind.is_some() || m.format.is_some() || !m.search.is_empty();
                if ui.add_enabled(set, egui::Button::new("Show all")).on_hover_text("Forget the search and the three choices").clicked() {
                    (m.maker, m.kind, m.format) = (None, None, None);
                    m.search.clear();
                }
            });
            ui.add_space(4.0);
            egui::ScrollArea::vertical().auto_shrink(false).max_height(330.0).show_rows(ui, 26.0, fits.len(), |ui, seen| {
                for f in &fits[seen] {
                    let ours = f.format == PluginFormat::Mc1;
                    let tip = mc1::find(&f.id).map_or_else(|| format!("{} by {}, {}", f.name, f.maker, format_name(f.format)), |a| a.about.into());
                    let name = if ours { brand::heading(&f.name, 13.0).color(brand::CORP_BLUE) } else { egui::RichText::new(&f.name) };
                    let more = egui::RichText::new(if ours { f.kind.into() } else { format!("{}  {}", f.kind, format_name(f.format)) }).color(brand::MUTED).size(11.0);
                    let b = egui::Button::new(name).right_text(more).truncate();
                    let r = ui.add_sized([ui.available_width(), 26.0], b).on_hover_text(tip);
                    brand::name(ui, &r, &f.name);
                    if r.clicked() { add = Some((*f).clone()) }
                }
            });
            if fits.is_empty() && !self.searching() { ui.label("Nothing fits all of these. Show all brings them back."); }
            if self.searching() {
                ui.horizontal(|ui| { ui.spinner(); ui.label("Looking for more on this computer"); });
            } else {
                ui.label(egui::RichText::new(if fits.len() == all.len() { format!("{} {words}", all.len()) } else { format!("{} of {} {words}", fits.len(), all.len()) }).color(brand::MUTED));
            }
        });
        if !open { self.mixer.picking = None }
        if let Some(f) = add.as_ref().filter(|_| players) {
            self.mixer.picking = None;
            self.choose_player(strip, Some(f));
        } else if let Some(f) = add {
            self.add_plugin(strip, &f);
        }
    }
}

fn format_name(f: PluginFormat) -> &'static str {
    match f { PluginFormat::Au => "AU", PluginFormat::Vst3 => "VST3", PluginFormat::Mc1 => "Built in" }
}

/// A list of names with how many there are of each. `Some` if something else was chosen; that is `None` for all.
fn filter(ui: &mut Ui, name: &str, every: &str, now: Option<&str>, all: &std::collections::BTreeMap<String, usize>, width: f32) -> Option<Option<String>> {
    let mut new = None;
    let r = egui::ComboBox::from_id_salt(name).width(width).truncate().selected_text(now.unwrap_or(every)).height(300.0).show_ui(ui, |ui| {
        if ui.selectable_label(now.is_none(), every).clicked() { new = Some(None) }
        for (n, count) in all {
            if ui.selectable_label(now == Some(n), format!("{n}  ({count})")).clicked() { new = Some(Some(n.clone())) }
        }
    });
    brand::name(ui, &r.response, name);
    r.response.on_hover_text(format!("Show only one {}", name.to_lowercase()));
    new
}

/// The plugins of a strip, one below the other.
pub fn chain(app: &App, ui: &mut Ui, inserts: &[Insert]) -> Option<Ask> {
    let mut ask = None;
    for (n, i) in inserts.iter().enumerate() {
        let status = app.status(i);
        let color = match &status {
            Status::Failed(_) => brand::RED,
            Status::Ready if !i.bypass => brand::CORP_BLUE,
            _ => brand::MUTED,
        };
        let state = match &status {
            Status::Loading => "Loading".into(),
            Status::Failed(e) => format!("Failed: {e}"),
            Status::Ready if i.bypass => "Bypassed. Click to open.".into(),
            Status::Ready => "Click to open".into(),
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            let mut text = brand::heading(mc1::find(&i.plugin).map_or(i.name.as_str(), |a| a.short), 11.5).color(color);
            if i.bypass { text = text.strikethrough() }
            let b = egui::Button::new(text).truncate().min_size(vec2(0.0, 24.0));
            let r = ui.add_enabled_ui(status == Status::Ready, |ui| ui.add_sized([ui.available_width() - 27.0, 24.0], b)).inner;
            let r = r.on_hover_text(format!("{}\n{state}", i.name)).on_disabled_hover_text(format!("{}\n{state}", i.name));
            if r.clicked() { ask = Some(Ask::Open(i.id)) }
            let m = ui.menu_button("...", |ui| {
                if ui.button(if i.bypass { "Turn on" } else { "Bypass" }).on_hover_text("Hear the sound with or without this effect").clicked() { ask = Some(Ask::Bypass(i.id)) }
                if ui.add_enabled(n > 0, egui::Button::new("Move up")).on_hover_text("The sound goes through it earlier").clicked() { ask = Some(Ask::Raise(i.id)) }
                if ui.button("Remove").on_hover_text("Take this effect away").clicked() { ask = Some(Ask::Remove(i.id)) }
            });
            brand::name(ui, &m.response, &format!("More about {}", i.name));
            m.response.on_hover_text("Bypass, move up or remove");
        });
    }
    ask
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let area = ui.available_rect_before_wrap();
    ui.painter().rect_filled(area, 0.0, brand::ACCENT_BG);
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(area.shrink(8.0)));
    let before = app.project.clone();
    let (mut begins, mut changed, mut anew) = (false, false, false);
    egui::ScrollArea::horizontal().auto_shrink(false).show(&mut ui, |ui| {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            let height = ui.available_height() - 4.0;
            let tracks = app.project.tracks.len();
            for n in 0..tracks + app.project.buses.len() {
                strip(app, ui, n, height, &mut begins, &mut changed, &mut anew);
            }
            if ui.add_sized([96.0, 34.0], egui::Button::new(brand::heading("Add bus", 13.0))).on_hover_text("Mix several tracks together, with effects and a fader in common").clicked() {
                app.project.add_bus();
                (begins, anew) = (true, true);
            }
            app.write_button(ui, vec2(110.0, 34.0));
        });
    });
    if begins { app.history.remember(before) }
    if anew { app.after_history() } else if changed { app.changed() }
}

#[allow(clippy::too_many_arguments)]
fn strip(app: &mut App, ui: &mut Ui, n: usize, height: f32, begins: &mut bool, changed: &mut bool, anew: &mut bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(WIDTH, height), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let tracks = app.project.tracks.len();
    let bus = n.checked_sub(tracks);
    let (id, mut name) = match bus {
        Some(b) => (app.project.buses[b].id, app.project.buses[b].name.clone()),
        None => (app.project.tracks[n].id, app.project.tracks[n].name.clone()),
    };
    let mark = if bus.is_some() { brand::GOLD } else { brand::CORP_BLUE };
    ui.painter().rect(rect, 8.0, brand::WHITE, Stroke::new(1.0, brand::BORDER), egui::StrokeKind::Inside);
    ui.painter().rect_filled(Rect::from_min_size(rect.min, vec2(WIDTH, 5.0)), egui::CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 }, mark);
    let mut ui = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(rect.shrink2(vec2(9.0, 11.0))).layout(Layout::top_down(Align::Min)));
    let ui = &mut ui;
    ui.spacing_mut().item_spacing.y = 5.0;

    let said = if bus.is_some() { "Name of bus" } else { "Name of track" };
    let r = ui.add(egui::TextEdit::singleline(&mut name).font(egui::FontId::proportional(13.0)).desired_width(f32::INFINITY)).on_hover_text("Type to rename");
    brand::name(ui, &r, &format!("{said} {}", n + 1));
    if r.changed() {
        *begins |= app.mixer.renaming.replace(id) != Some(id);
        match bus {
            Some(b) => app.project.buses[b].name.clone_from(&name),
            None => app.project.tracks[n].name.clone_from(&name),
        }
    }
    if r.lost_focus() { app.mixer.renaming = None }

    // What is left above the lower part, which always has its place.
    let lower = FADER + 46.0 + 20.0 + 44.0;
    let middle = (ui.available_height() - lower).max(60.0);
    let inserts = app.project.chain(id).cloned().unwrap_or_default();
    let mut ask = None;
    ui.allocate_ui_with_layout(vec2(WIDTH - 18.0, middle), Layout::top_down(Align::Min), |ui| {
        ui.set_min_height(middle);
        egui::ScrollArea::vertical().auto_shrink(false).max_height(middle).show(ui, |ui| {
            ask = chain(app, ui, &inserts);
            let r = ui.add_sized([ui.available_width(), 24.0], egui::Button::new("Add effect")).on_hover_text("An equalizer, a compressor, or any installed plugin");
            brand::name(ui, &r, &format!("Add effect to {name}"));
            if r.clicked() { (app.mixer.picking, app.mixer.players) = (Some(id), false) }
            if bus.is_some() || app.project.buses.is_empty() {
                return;
            }
            ui.add_space(4.0);
            ui.label(egui::RichText::new("Sends").color(brand::MUTED).size(11.5)).on_hover_text("A copy of this track to a bus, after its fader");
            for b in app.project.buses.clone() {
                let control = Control::Send(id, b.id);
                let old = app.now(control);
                let mut gain = old;
                ui.horizontal(|ui| {
                    let shown = if gain <= -60.0 { "off".into() } else { format!("{gain:+.1} dB") };
                    let t = controls::knob(ui, &mut gain, -60.0..=12.0, 0.0, 32.0, brand::CYAN, &format!("{name} to {}", b.name), &shown);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.add(egui::Label::new(egui::RichText::new(&b.name).size(11.0)).truncate());
                        ui.label(egui::RichText::new(&shown).monospace().size(10.5));
                    });
                    *begins |= t.begins;
                    if t.changed { app.steer(control, old, gain) }
                });
            }
        });
    });
    if let Some(a) = ask { app.carry_out(a) }

    match bus {
        None => {
            let names: Vec<(Option<u64>, String)> = [(None, "Master".into())].into_iter().chain(app.project.buses.iter().map(|b| (Some(b.id), b.name.clone()))).collect();
            let output = &mut app.project.tracks[n].output;
            let old = *output;
            let shown = names.iter().find(|x| x.0 == old).map_or("Master", |x| x.1.as_str());
            let r = egui::ComboBox::from_id_salt("output").width(WIDTH - 22.0).selected_text(format!("To {shown}")).truncate().show_ui(ui, |ui| {
                names.iter().for_each(|(id, n)| { ui.selectable_value(output, *id, n); });
            });
            brand::name(ui, &r.response, &format!("Output of {name}"));
            r.response.on_hover_text("Where this track goes");
            if *output != old { (*begins, *changed) = (true, true) }
        }
        Some(_) => {
            let r = ui.add_sized([ui.available_width(), 24.0], egui::Button::new("Remove bus")).on_hover_text("What goes to it goes to the master then");
            brand::name(ui, &r, &format!("Remove {name}"));
            if r.clicked() {
                app.project.remove_bus(id);
                (*begins, *anew) = (true, true);
                return;
            }
        }
    }

    let level = app.mixer.levels.get(&id).copied().unwrap_or_default();
    let controls = [Control::Volume(id), Control::Pan(id)];
    let (old, moves) = (controls.map(|c| app.now(c)), app.moves(controls[0]));
    let ([mut gain, mut pan], mut turned) = (old, [false; 2]);
    let (mute, mut solo) = match bus {
        Some(b) => (&mut app.project.buses[b].mute, None),
        None => { let t = &mut app.project.tracks[n]; (&mut t.mute, Some(&mut t.solo)) }
    };
    ui.horizontal(|ui| {
        let shown = side(pan);
        let t = controls::knob(ui, &mut pan, -1.0..=1.0, 0.0, 44.0, brand::CYAN, &format!("Pan of {name}"), &shown);
        *begins |= t.begins;
        turned[1] = t.changed;
        let mut letter = |ui: &mut Ui, on: &mut bool, l: &str, color, what: &str, tip: &str| {
            let text = brand::heading(l, 13.0).color(if *on && l == "M" { brand::WHITE } else { brand::TEXT });
            let r = ui.add_sized([30.0, 30.0], egui::Button::new(text).fill(if *on { color } else { brand::ACCENT_BG })).on_hover_text(tip);
            brand::name(ui, &r, &format!("{what} {name}"));
            if r.clicked() {
                *on = !*on;
                (*begins, *changed) = (true, true);
            }
        };
        letter(ui, mute, "M", brand::CORP_BLUE, "Mute", "Silence it");
        if let Some(s) = &mut solo { letter(ui, s, "S", brand::GOLD, "Solo", "Hear only the tracks with this on") }
    });
    let shown = if gain <= -60.0 { "off".into() } else { format!("{gain:+.1} dB") };
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        let t = controls::fader(ui, &mut gain, -60.0..=12.0, 0.0, vec2(52.0, FADER), &format!("Volume of {name}"), &shown);
        *begins |= t.begins;
        turned[0] = t.changed;
        ui.add_space(8.0);
        meter(ui, level);
    });
    let text = egui::RichText::new(shown).monospace().size(12.0).color(if moves { brand::CORP_BLUE } else { brand::TEXT });
    ui.vertical_centered(|ui| ui.label(text).on_hover_text(if moves { "It follows its line, which is below its track" } else { "After the effects" }));
    for (n, to) in [gain, pan].into_iter().enumerate().filter(|n| turned[n.0]) {
        app.steer(controls[n], old[n], to);
    }
}

/// From -48 dB to +3, upwards.
fn meter(ui: &mut Ui, levels: [f32; 2]) {
    let (rect, r) = ui.allocate_exact_size(vec2(30.0, FADER), Sense::hover());
    let place = |level: f32| ((20.0 * level.max(1e-5).log10() + 48.0) / 51.0).clamp(0.0, 1.0);
    ui.painter().rect_filled(rect, 3.0, brand::SCREEN);
    let parts = 38;
    for (side, level) in levels.iter().enumerate() {
        for n in 0..parts {
            let at = n as f32 / parts as f32;
            let color = if at > place(1.0) - 0.01 { brand::RED } else if at > place(0.5) { brand::GOLD } else { brand::GREEN };
            let min = pos2(rect.left() + 3.0 + side as f32 * 12.5, rect.bottom() - 4.0 - at * (rect.height() - 6.0) - 2.0);
            ui.painter().rect_filled(Rect::from_min_size(min, vec2(11.5, 3.2)), 1.0, if at < place(*level) { color } else { color.gamma_multiply(0.18) });
        }
    }
    r.on_hover_text("Level of the left and right side, after the fader");
}
