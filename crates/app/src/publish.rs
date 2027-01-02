// SPDX-License-Identifier: GPL-3.0-or-later
//! Publishing mode: places that files go to, what waits to be sent, and what was sent.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};

use dawcast_publish::{Arrived, Failure, Method, Parcel, Post, Secret, Server, Trust, Upload};
use eframe::egui::{self, RichText, Ui, vec2};
use serde::{Deserialize, Serialize};

use crate::app::App;
use crate::{brand, keep};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum State {
    Waiting,
    /// And the address it has now, if that is known.
    Sent(String),
    Failed(String),
}

/// A file that waits, was sent or couldn't be.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub file: PathBuf,
    /// Name of the place.
    pub to: String,
    pub post: Post,
    pub state: State,
    /// What the site already has.
    #[serde(default)]
    arrived: Arrived,
    #[serde(skip)]
    id: u64,
}

enum Word {
    Part(f32, bool),
    Sent(u64, Box<Arrived>, Result<String, Failure>),
    Greeted(Result<Vec<(u64, String)>, Failure>),
}

/// What is asked before it goes on.
enum Question {
    /// Of an SSH server that was never seen before.
    Fingerprint(String),
    Code(String),
}

struct Edit {
    /// Name of the place that is changed; none for a new one.
    old: Option<String>,
    server: Server,
    secret: String,
    /// Result of a test, and whether it is bad.
    said: Option<(String, bool)>,
    blogs: Vec<(u64, String)>,
}

pub struct Publishing {
    pub files: Vec<PathBuf>,
    pub title: String,
    pub text: String,
    live: bool,
    place: String,
    pub entries: Vec<Entry>,
    next: u64,
    edit: Option<Edit>,
    /// The entry that is on its way, and how much of it has arrived.
    sending: Option<(u64, f32, bool)>,
    greeting: bool,
    stop: Arc<AtomicBool>,
    question: Option<Question>,
    accepted: Option<String>,
    code: String,
    words: (Sender<Word>, Receiver<Word>),
    /// Passwords stay here in test runs, away from the user's keychain.
    #[cfg(test)]
    #[allow(clippy::type_complexity)]
    pub pretend: Option<fn(&Server, &Entry) -> Result<String, Failure>>,
    hidden: Vec<(String, String)>,
}

impl Default for Publishing {
    fn default() -> Self {
        let mut entries: Vec<Entry> = if cfg!(test) { Vec::new() } else { std::fs::read(list()).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default() };
        let mut next = 0;
        for e in &mut entries {
            next += 1;
            e.id = next;
            // Nothing is sent by surprise when the program starts.
            if e.state == State::Waiting { e.state = State::Failed("Not sent before the program was closed".into()) }
        }
        Self {
            files: Vec::new(), title: String::new(), text: String::new(), live: false, place: String::new(), entries, next, edit: None, sending: None, greeting: false,
            stop: Arc::default(), question: None, accepted: None, code: String::new(), words: channel(), #[cfg(test)] pretend: None, hidden: Vec::new(),
        }
    }
}

fn list() -> PathBuf {
    keep::base().join("Settings").join("published.json")
}

fn name_of(f: &Path) -> String {
    f.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn told(f: &Failure) -> String {
    match f {
        Failure::UnknownHost { .. } => "The server isn't confirmed yet".into(),
        Failure::NeedsCode => "A login code is needed".into(),
        Failure::Other(e) => format!("{e:#}"),
    }
}

impl Publishing {
    fn own_keys() -> bool {
        cfg!(test) || std::env::var_os("DAWCAST_HOME").is_some()
    }

    fn secret(&self, s: &Server) -> Option<Secret> {
        if Self::own_keys() { return self.hidden.iter().find(|h| h.0 == s.name).map(|h| Secret(h.1.clone())) }
        s.saved_secret()
    }

    fn keep_secret(&mut self, s: &Server, secret: &str) -> anyhow::Result<()> {
        if Self::own_keys() {
            self.hidden.retain(|h| h.0 != s.name);
            self.hidden.push((s.name.clone(), secret.into()));
            return Ok(());
        }
        s.save_secret(&Secret(secret.into()))
    }

    fn trust(&self) -> Trust {
        Trust { known_hosts: keep::base().join("Settings").join("known_hosts"), accepted: self.accepted.clone() }
    }

    fn save(&self) {
        if cfg!(test) { return }
        // The newest two hundred are enough to look back.
        let some = &self.entries[self.entries.len().saturating_sub(200)..];
        if let Ok(t) = serde_json::to_vec_pretty(some) {
            let _ = std::fs::create_dir_all(keep::base().join("Settings")).and_then(|()| std::fs::write(list(), t));
        }
    }

    /// Also whether something is asked about it.
    pub fn busy(&self) -> bool {
        self.sending.is_some() || self.entries.iter().any(|e| e.state == State::Waiting)
    }

    /// An exported file is what one wants to publish.
    pub fn offer(&mut self, file: &Path, title: &str, text: String) {
        self.files = vec![file.to_owned()];
        self.title = if title.trim().is_empty() { file.file_stem().unwrap_or_default().to_string_lossy().into_owned() } else { title.trim().into() };
        self.text = text;
    }
}

impl App {
    fn places(&self) -> &[Server] {
        &self.recorder.settings.places
    }

    fn keep_places(&mut self) {
        if let Err(e) = self.recorder.settings.save() { self.complain(format!("The settings can't be saved: {e}")) }
    }

    /// Puts the chosen files into the queue.
    pub fn publish(&mut self) {
        let p = &mut self.publishing;
        let place = p.place.clone();
        let many = p.files.len() > 1;
        let cover = self.project.tags.cover.clone().filter(|c| c.exists());
        for file in std::mem::take(&mut p.files) {
            let title = if many || p.title.trim().is_empty() { file.file_stem().unwrap_or_default().to_string_lossy().into_owned() } else { p.title.trim().to_owned() };
            p.next += 1;
            let post = Post { title, text: p.text.clone(), cover: cover.clone(), live: p.live };
            p.entries.push(Entry { file, to: place.clone(), post, state: State::Waiting, arrived: Arrived::default(), id: p.next });
        }
        // Being public is chosen every time anew.
        (p.live, p.title, p.text) = (false, String::new(), String::new());
        p.save();
    }

    /// In every frame: takes what the upload says, and begins the next.
    pub fn run_publishing(&mut self) {
        while let Ok(w) = self.publishing.words.1.try_recv() {
            match w {
                Word::Part(part, lost) => if let Some(s) = &mut self.publishing.sending { (s.1, s.2) = (part, lost) },
                Word::Greeted(r) => self.greeted(r),
                Word::Sent(id, arrived, r) => self.sent(id, *arrived, r),
            }
        }
        let p = &self.publishing;
        if p.sending.is_some() || p.greeting || p.question.is_some() || p.edit.is_some() { return }
        let Some(e) = p.entries.iter().find(|e| e.state == State::Waiting).cloned() else { return };
        let Some(server) = self.places().iter().find(|s| s.name == e.to).cloned() else { return self.sent(e.id, e.arrived, Err(Failure::Other(anyhow::anyhow!("There is no place called {} any more", e.to)))) };
        let Some(secret) = p.secret(&server).or_else(|| server.key.is_some().then(Secret::default)) else {
            return self.sent(e.id, e.arrived, Err(Failure::Other(anyhow::anyhow!("The password isn't known. Press Change and enter it"))));
        };
        let p = &mut self.publishing;
        p.sending = Some((e.id, 0.0, false));
        p.stop = Arc::default();
        let (to, stop, trust, code) = (p.words.0.clone(), p.stop.clone(), p.trust(), std::mem::take(&mut p.code));
        #[cfg(test)]
        if let Some(f) = p.pretend {
            let _ = to.send(Word::Sent(e.id, Box::default(), if trust.accepted.is_none() && server.method.ssh() { Err(Failure::UnknownHost { fingerprint: "SHA256:test".into() }) } else { f(&server, &e) }));
            return;
        }
        std::thread::spawn(move || {
            let mut arrived = e.arrived;
            let parcel = Parcel { file: Upload::new(&e.file), post: &e.post, code: &code };
            let r = dawcast_publish::send(&server, &secret, &trust, &parcel, &mut arrived, &mut |part, lost| to.send(Word::Part(part, lost)).is_ok() && !stop.load(Relaxed));
            // It is there; now whether others can get it.
            let r = r.map(|link| {
                let size = std::fs::metadata(&e.file).map_or(0, |m| m.len());
                if server.method.posts() || link.is_empty() { return link }
                match dawcast_publish::check_public(&link, size, server.authority.as_deref()) { Ok(()) => link, Err(why) => format!("{link}\n{why:#}") }
            });
            to.send(Word::Sent(e.id, Box::new(arrived), r))
        });
    }

    fn sent(&mut self, id: u64, arrived: Arrived, r: Result<String, Failure>) {
        let p = &mut self.publishing;
        let stopped = p.stop.load(Relaxed);
        (p.sending, p.accepted) = (None, None);
        let Some(e) = p.entries.iter_mut().find(|e| e.id == id) else { return };
        e.arrived = arrived;
        let name = name_of(&e.file);
        match r {
            Err(Failure::UnknownHost { fingerprint }) => p.question = Some(Question::Fingerprint(fingerprint)),
            Err(Failure::NeedsCode) => p.question = Some(Question::Code(String::new())),
            Err(f) => {
                e.state = State::Failed(if stopped { "Stopped".into() } else { told(&f) });
                p.save();
                if stopped { self.say(format!("{name} wasn't sent")) } else { self.complain(format!("{name} couldn't be sent: {}", told(&f))) }
            }
            Ok(link) => {
                let text = if !e.post.live && self.recorder.settings.places.iter().any(|s| s.name == e.to && s.method.posts()) { format!("{name} is a draft on {}", e.to) } else { format!("{name} is on {}", e.to) };
                e.state = State::Sent(link);
                p.save();
                self.say(text);
            }
        }
    }

    fn greet(&mut self) {
        let p = &mut self.publishing;
        let Some(e) = &mut p.edit else { return };
        e.said = Some(("Asking the server".into(), false));
        let server = e.server.clone();
        let typed = Secret(e.secret.clone());
        let secret = if typed.0.is_empty() { p.secret(&server).unwrap_or_default() } else { typed };
        let p = &mut self.publishing;
        p.greeting = true;
        let (to, trust, code) = (p.words.0.clone(), p.trust(), std::mem::take(&mut p.code));
        std::thread::spawn(move || to.send(Word::Greeted(dawcast_publish::greet(&server, &secret, &trust, &code))));
    }

    fn greeted(&mut self, r: Result<Vec<(u64, String)>, Failure>) {
        let p = &mut self.publishing;
        (p.greeting, p.accepted) = (false, None);
        let Some(e) = &mut p.edit else { return };
        match r {
            Err(Failure::UnknownHost { fingerprint }) => p.question = Some(Question::Fingerprint(fingerprint)),
            Err(Failure::NeedsCode) => p.question = Some(Question::Code(String::new())),
            Err(f) => e.said = Some((told(&f), true)),
            Ok(blogs) => (e.blogs, e.said) = (blogs, Some(("It works: the server lets you in".into(), false))),
        }
    }

    fn save_place(&mut self) {
        let Some(mut e) = self.publishing.edit.take() else { return };
        e.server.name = e.server.name.trim().into();
        for t in [&mut e.server.address, &mut e.server.user, &mut e.server.public_url, &mut e.server.folder] { *t = t.trim().into() }
        let taken = self.places().iter().any(|s| s.name == e.server.name && e.old.as_ref() != Some(&s.name));
        let wrong = if e.server.name.is_empty() { Some("Give the place a name".into()) } else if taken { Some("Another place has this name".into()) } else { e.server.check().err().map(|e| format!("{e:#}")) };
        let wrong = wrong.or_else(|| (e.old.is_none() && e.secret.is_empty() && e.server.key.is_none()).then(|| "Enter the password".into()));
        // With another address the old password no longer belongs to it, so it is kept under both.
        let before = e.old.as_ref().and_then(|n| self.places().iter().find(|s| s.name == *n)).cloned();
        let secret = if e.secret.is_empty() { before.as_ref().filter(|b| b.address == e.server.address).and_then(|b| self.publishing.secret(b)).map(|s| s.0) } else { Some(e.secret.clone()) };
        let wrong = wrong.or_else(|| secret.and_then(|s| self.publishing.keep_secret(&e.server, &s).err()).map(|e| format!("{e:#}")));
        if let Some(w) = wrong {
            e.said = Some((w, true));
            self.publishing.edit = Some(e);
            return;
        }
        self.publishing.place.clone_from(&e.server.name);
        let old = e.old.as_ref().and_then(|n| self.places().iter().position(|s| s.name == *n));
        let places = &mut self.recorder.settings.places;
        match old {
            Some(n) => {
                for w in self.publishing.entries.iter_mut().filter(|w| Some(&w.to) == e.old.as_ref()) { w.to.clone_from(&e.server.name) }
                places[n] = e.server;
            }
            None => places.push(e.server),
        }
        self.keep_places();
    }
}

fn title(ui: &mut Ui, text: &str) {
    ui.add_space(8.0);
    ui.label(brand::heading(text, 14.0));
}

/// Something happens to an entry of the list.
enum Do {
    Again,
    Forget,
}

pub fn panel(app: &mut App, ui: &mut Ui) {
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        let wide = ui.available_width() - 4.0;
        let half = (wide - 6.0) / 2.0;
        ui.label(brand::heading("Publish to", 14.0));
        let places = app.places().to_vec();
        if !places.iter().any(|s| s.name == app.publishing.place) { app.publishing.place = places.first().map_or_else(String::new, |s| s.name.clone()) }
        if !places.is_empty() {
            let l = egui::ComboBox::from_id_salt("place").width(wide - 8.0).truncate().selected_text(&app.publishing.place).show_ui(ui, |ui| {
                for s in &places { ui.selectable_value(&mut app.publishing.place, s.name.clone(), format!("{} ({})", s.name, s.method.label())); }
            });
            brand::name(ui, &l.response, "Place");
            l.response.on_hover_text("Where the files go");
        } else {
            ui.label(RichText::new("Add your server, WordPress site or blog first.").color(brand::MUTED));
        }
        ui.horizontal(|ui| {
            if ui.add(egui::Button::new("Add a place").min_size(vec2(half, 28.0))).on_hover_text("A server with SFTP, SCP or HTTPS, a WordPress site, or the Mcaster1 blog").clicked() {
                app.publishing.edit = Some(Edit { old: None, server: Server::default(), secret: String::new(), said: None, blogs: Vec::new() });
            }
            let now = places.iter().find(|s| s.name == app.publishing.place);
            if ui.add_enabled(now.is_some() && !app.publishing.busy(), egui::Button::new("Change").min_size(vec2(half, 28.0))).on_hover_text("Address, login and password of this place, or remove it").on_disabled_hover_text("Nothing to change, or something is being sent").clicked() && let Some(s) = now {
                app.publishing.edit = Some(Edit { old: Some(s.name.clone()), server: s.clone(), secret: String::new(), said: None, blogs: Vec::new() });
            }
        });

        title(ui, "What");
        let p = &mut app.publishing;
        let text = match p.files.as_slice() { [] => "Nothing chosen. Export your mix, or choose a file.".into(), [one] => name_of(one), all => format!("{} files", all.len()) };
        ui.add(egui::Label::new(RichText::new(text).color(if p.files.is_empty() { brand::MUTED } else { brand::TEXT })).wrap());
        let (ready, mut export) = (app.can_export() && !app.taking(), false);
        ui.horizontal(|ui| {
            if ui.add_enabled(ready, egui::Button::new("Export the mix").min_size(vec2(half, 28.0))).on_hover_text("Make a finished file of the project. It is chosen here afterwards.").on_disabled_hover_text("There is nothing to export yet").clicked() { export = true }
            if ui.add(egui::Button::new("Choose files").min_size(vec2(half, 28.0))).on_hover_text("One or more finished files on this computer").clicked()
                && let Some(f) = rfd::FileDialog::new().pick_files() && let Some(first) = f.first().cloned() {
                app.publishing.offer(&first, "", String::new());
                app.publishing.files = f;
            }
        });
        if export { app.ask_for_export() }
        let post = places.iter().any(|s| s.name == app.publishing.place && s.method.posts());
        let p = &mut app.publishing;
        if post {
            if p.files.len() < 2 {
                let r = ui.add(egui::TextEdit::singleline(&mut p.title).hint_text("Title of the post").desired_width(wide - 10.0)).on_hover_text("Title of the post");
                brand::name(ui, &r, "Title of the post");
            }
            let r = ui.add(egui::TextEdit::multiline(&mut p.text).hint_text("Text below the player").desired_rows(4).desired_width(wide - 10.0)).on_hover_text("Plain text. An empty line begins a new paragraph. The cover of the project goes along.");
            brand::name(ui, &r, "Text of the post");
            ui.horizontal(|ui| {
                for (live, name, tip) in [(false, "Draft", "Only you see it, until you publish it on the site"), (true, "Public", "Everyone sees it at once")] {
                    let on = p.live == live;
                    let b = egui::Button::new(brand::heading(name, 13.0).color(if on { brand::NAVY } else { brand::TEXT })).fill(if on { brand::GOLD } else { brand::ACCENT_BG });
                    if ui.add(b.min_size(vec2(half, 28.0))).on_hover_text(tip).clicked() { p.live = live }
                }
            });
        }
        let ready = !p.files.is_empty() && places.iter().any(|s| s.name == p.place);
        let text = if !post { "Send" } else if p.live { "Publish now" } else { "Send as a draft" };
        let b = egui::Button::new(brand::heading(text, 14.5).color(brand::WHITE)).fill(brand::CORP_BLUE);
        let r = ui.add_enabled_ui(ready, |ui| ui.add_sized([wide, 36.0], b)).inner;
        brand::name(ui, &r, "Send");
        if r.on_hover_text("Goes on in the background. More files can wait behind it.").on_disabled_hover_text("Choose a place and a file first").clicked() { app.publish() }

        title(ui, "Sent and waiting");
        if app.publishing.entries.is_empty() { ui.label(RichText::new("Nothing yet.").color(brand::MUTED)); }
        let (now, mut change) = (app.publishing.sending, None);
        for e in app.publishing.entries.iter().rev().take(30) {
            let (id, name) = (e.id, name_of(&e.file));
            ui.push_id(id, |ui| egui::Frame::new().fill(brand::WHITE).corner_radius(4.0).inner_margin(6.0).show(ui, |ui| {
                ui.set_width(wide - 14.0);
                ui.add(egui::Label::new(brand::heading(&name, 12.5)).truncate());
                let link = |ui: &mut Ui, n: &str, tip: &str| { let r = ui.small_button(n).on_hover_text(tip); brand::name(ui, &r, &format!("{n} {name}")); r.clicked() };
                match (&e.state, now) {
                    (State::Waiting, Some((n, part, lost))) if n == id => {
                        ui.horizontal(|ui| {
                            ui.add(egui::ProgressBar::new(part).desired_width(wide - 78.0).text(if lost { "Connecting again".into() } else { format!("{:.0}%", part * 100.0) }));
                            if link(ui, "Stop", "Don't send it") { app.publishing.stop.store(true, Relaxed) }
                        });
                    }
                    (State::Waiting, _) => {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("Waits for {}", e.to)).color(brand::MUTED));
                            if link(ui, "Remove", "Don't send it") { change = Some((id, Do::Forget)) }
                        });
                    }
                    (State::Sent(l), _) => {
                        let (address, why) = l.split_once('\n').unwrap_or((l, ""));
                        ui.label(RichText::new(format!("On {}", e.to)).color(brand::MUTED));
                        if !why.is_empty() { ui.add(egui::Label::new(RichText::new(format!("Sent, but listeners don't get it: {why}")).color(brand::RED)).wrap()); }
                        ui.horizontal(|ui| {
                            if !address.is_empty() {
                                if link(ui, "Open", address) { ui.ctx().open_url(egui::OpenUrl::new_tab(address)) }
                                if link(ui, "Copy link", address) { ui.ctx().copy_text(address.into()) }
                            }
                            if link(ui, "Remove", "Only from this list. The file stays on the server.") { change = Some((id, Do::Forget)) }
                        });
                    }
                    (State::Failed(why), _) => {
                        ui.add(egui::Label::new(RichText::new(why).color(brand::RED)).wrap());
                        ui.horizontal(|ui| {
                            if link(ui, "Try again", "Send it once more. What already arrived isn't sent twice.") { change = Some((id, Do::Again)) }
                            if link(ui, "Remove", "Only from this list") { change = Some((id, Do::Forget)) }
                        });
                    }
                }
            }));
        }
        if let Some((id, what)) = change {
            let p = &mut app.publishing;
            match what {
                Do::Again => p.entries.iter_mut().filter(|e| e.id == id).for_each(|e| e.state = State::Waiting),
                Do::Forget => p.entries.retain(|e| e.id != id),
            }
            p.save();
        }
    });
}

/// The window for a place, and questions while something is sent.
pub fn windows(app: &mut App, ctx: &egui::Context) {
    questions(app, ctx);
    let asked = app.publishing.question.is_some();
    let greeting = app.publishing.greeting;
    let Some(e) = &mut app.publishing.edit else { return };
    let (mut open, mut test, mut save, mut gone) = (true, false, false, false);
    egui::Window::new(if e.old.is_some() { "Change this place" } else { "Add a place" }).id(egui::Id::unique("place window")).open(&mut open).collapsible(false).resizable(false).enabled(!asked)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        ui.set_width(430.0);
        egui::Grid::new("place").num_columns(2).spacing([14.0, 9.0]).show(ui, |ui| {
            let s = &mut e.server;
            let row = |ui: &mut Ui, name: &str, text: &mut String, hint: &str, tip: &str| {
                ui.label(brand::heading(name, 13.0));
                let r = ui.add(egui::TextEdit::singleline(text).hint_text(hint).desired_width(280.0)).on_hover_text(tip);
                brand::name(ui, &r, name);
                ui.end_row();
            };
            row(ui, "Name", &mut s.name, "My podcast", "What you call this place");
            ui.label(brand::heading("Kind", 13.0));
            let l = egui::ComboBox::from_id_salt("kind").width(280.0).selected_text(s.method.label()).show_ui(ui, |ui| for m in Method::ALL { ui.selectable_value(&mut s.method, m, m.label()); });
            brand::name(ui, &l.response, "Kind");
            l.response.on_hover_text("How files get there. All of them are encrypted.");
            ui.end_row();
            let (hint, tip) = match s.method {
                Method::Sftp | Method::Scp => ("example.com", "Name of the server"),
                Method::Https => ("https://example.com/files", "The folder that takes files by PUT"),
                Method::WordPress => ("https://example.com", "The first page of the site"),
                Method::Blog => ("https://blog-adm.davestj.com", "The address where you sign in to write"),
            };
            row(ui, "Address", &mut s.address, hint, tip);
            row(ui, "User", &mut s.user, "", if s.method == Method::Https { "Leave it empty if the server wants a token" } else { "Your name on this server" });
            let (word, tip) = match s.method {
                Method::WordPress => ("Application password", "Made in WordPress under Users, Profile, Application Passwords. Not the one you sign in with."),
                Method::Https if s.user.is_empty() => ("Token", "Sent as a bearer token"),
                _ if s.key.is_some() => ("Passphrase", "Of the key file, if it has one"),
                _ => ("Password", "Kept in the keychain of this computer, never in a file"),
            };
            ui.label(brand::heading(word, 13.0));
            let r = ui.add(egui::TextEdit::singleline(&mut e.secret).password(true).hint_text(if e.old.is_some() { "as it was" } else { "" }).desired_width(280.0)).on_hover_text(tip);
            brand::name(ui, &r, "Password");
            ui.end_row();
            if s.method.ssh() {
                ui.label(brand::heading("Key file", 13.0));
                ui.horizontal(|ui| {
                    if ui.button("Choose").on_hover_text("A private SSH key, instead of a password").clicked() && let Some(f) = rfd::FileDialog::new().pick_file() { s.key = Some(f) }
                    match &s.key {
                        Some(k) => {
                            let name = name_of(k);
                            if ui.button("Remove").on_hover_text("Use a password").clicked() { s.key = None }
                            ui.add(egui::Label::new(name).truncate());
                        }
                        None => { ui.label(RichText::new("none").color(brand::MUTED)); }
                    }
                });
                ui.end_row();
                ui.label(brand::heading("Port", 13.0));
                if s.port == 0 { s.port = 22 }
                let r = ui.add(egui::DragValue::new(&mut s.port).range(1..=65_535)).on_hover_text("22 on most servers");
                brand::name(ui, &r, "Port");
                ui.end_row();
                row(ui, "Folder", &mut s.folder, "/var/www/example.com/html/files", "The folder on the server. It has to exist.");
            }
            if !s.method.posts() { row(ui, "Public address", &mut s.public_url, "https://example.com/files", "Where others find this folder. May be empty. If it is there, every file is checked from outside.") }
            if s.method == Method::Blog && e.blogs.len() > 1 {
                ui.label(brand::heading("Blog", 13.0));
                let name = e.blogs.iter().find(|b| b.0 == s.blog).map_or("The main one", |b| b.1.as_str()).to_owned();
                let l = egui::ComboBox::from_id_salt("blog").width(280.0).selected_text(name).show_ui(ui, |ui| for (id, name) in &e.blogs { ui.selectable_value(&mut s.blog, *id, name); });
                brand::name(ui, &l.response, "Blog");
                l.response.on_hover_text("Which of your blogs");
                ui.end_row();
            }
        });
        ui.add_space(8.0);
        if let Some((text, bad)) = &e.said { ui.add(egui::Label::new(RichText::new(text).color(if *bad { brand::RED } else { brand::TEXT })).wrap()); }
        ui.horizontal(|ui| {
            test = ui.add_enabled(!greeting, egui::Button::new("Test").min_size(vec2(90.0, 32.0))).on_hover_text("Sign in, without sending anything").clicked();
            save = ui.add_enabled(!greeting, egui::Button::new(brand::heading("Save place", 13.5).color(brand::NAVY)).fill(brand::GOLD).min_size(vec2(130.0, 32.0))).on_hover_text("The password goes into the keychain of this computer").clicked();
            if e.old.is_some() { gone = ui.add_enabled(!greeting, egui::Button::new("Remove place").min_size(vec2(110.0, 32.0))).on_hover_text("Forget this place and its password. Nothing changes on the server.").clicked() }
        });
    });
    if gone {
        let old = e.old.clone().unwrap_or_default();
        if let Some(s) = app.places().iter().find(|s| s.name == old) && !Publishing::own_keys() { s.forget_secret() }
        app.recorder.settings.places.retain(|s| s.name != old);
        app.publishing.edit = None;
        return app.keep_places();
    }
    if test {
        if let Err(why) = e.server.check() { e.said = Some((format!("{why:#}"), true)) } else { app.greet() }
    } else if save {
        app.save_place();
    } else if !open && !asked {
        (app.publishing.edit, app.publishing.greeting) = (None, false);
    }
}

fn questions(app: &mut App, ctx: &egui::Context) {
    let mut answer = None;
    let Some(q) = &mut app.publishing.question else { return };
    let title = match q { Question::Fingerprint(_) => "Is this your server?", Question::Code(_) => "Login code" };
    egui::Window::new(title).id(egui::Id::unique("publishing question")).collapsible(false).resizable(false).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        ui.set_width(400.0);
        match q {
            Question::Fingerprint(print) => {
                ui.label("This computer has never connected to this server. Its key has this fingerprint:");
                ui.add(egui::Label::new(RichText::new(print.as_str()).monospace()).wrap());
                ui.label("Compare it with what your host tells you. Nothing was sent yet.");
            }
            Question::Code(code) => {
                ui.label("Enter the six digits that your authenticator app shows for the blog.");
                let r = ui.add(egui::TextEdit::singleline(code).desired_width(120.0));
                brand::name(ui, &r, "Login code");
            }
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let (yes, tip) = match q { Question::Fingerprint(_) => ("Yes, it's mine", "Remember this server and go on"), Question::Code(_) => ("Sign in", "Go on with this code") };
            if ui.add(egui::Button::new(brand::heading(yes, 13.5).color(brand::NAVY)).fill(brand::GOLD).min_size(vec2(130.0, 32.0))).on_hover_text(tip).clicked() { answer = Some(true) }
            if ui.add(egui::Button::new("Don't connect").min_size(vec2(110.0, 32.0))).on_hover_text("Nothing is sent").clicked() { answer = Some(false) }
        });
    });
    let Some(yes) = answer else { return };
    let p = &mut app.publishing;
    match p.question.take() {
        Some(Question::Fingerprint(f)) if yes => p.accepted = Some(f),
        Some(Question::Code(c)) if yes => p.code = c,
        _ => {
            if let Some(e) = &mut p.edit { e.said = Some(("Not tested".into(), false)) } else {
                p.entries.iter_mut().filter(|e| e.state == State::Waiting).for_each(|e| e.state = State::Failed("Not sent".into()));
                p.save();
            }
            return;
        }
    }
    // What waits goes on by itself.
    if p.edit.is_some() { app.greet() }
}
