// SPDX-License-Identifier: GPL-3.0-or-later
#![cfg_attr(windows, windows_subsystem = "windows")]

mod air;
mod app;
mod automate;
mod basic;
mod batch;
mod board;
mod effects;
mod guitar;
mod hands;
mod help;
mod keep;
mod mixer;
mod podcast;
mod publish;
mod record;
mod roll;
mod song;
mod spectrum;
#[cfg(test)]
mod tests;
mod timeline;
mod tray;
mod updates;
mod wave;

pub use front::{brand, controls, panels};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use dawcast_core::{MASTER, PluginFormat, Project};
use dawcast_engine::{Depth, Format, Sound, Sounds, Target, export, prepare};
use eframe::egui;

#[derive(Default)]
pub struct Options {
    pub files: Vec<PathBuf>,
    /// Ids of plugins for the master.
    pub plugins: Vec<String>,
    /// Basic mode, and the help.
    pub basic: bool,
    pub help: bool,
    /// Send the show to DSP Encoder 2.
    pub air: bool,
    /// Play the first sound of the soundboard when the playhead is this many seconds on.
    pub hit: Option<f32>,
    /// Open the windows of the plugins as soon as they are ready.
    pub window: bool,
    /// Turn an export down if something would be cut off.
    pub safe: bool,
    /// Begin with a new show.
    pub podcast: bool,
    /// Begins with a guitar session, plugged in.
    pub guitar: bool,
    /// Start in Publishing mode.
    pub publish: bool,
    /// Start with the first notes open.
    pub notes: bool,
    /// The icon in the tray also in a run for tests.
    pub tray: bool,
    /// Save a picture of the window and quit.
    pub shot: Option<PathBuf>,
    /// Play silently for so many seconds, then report and quit.
    pub play: Option<f32>,
    /// Record for so many seconds while playing silently, then quit.
    pub record: Option<f32>,
    /// Id or part of the name of the input.
    pub input: Option<String>,
    /// Bring back unsaved work without asking.
    pub recover: bool,
    /// Export without a window; the ending of the file decides the format.
    pub render: Option<PathBuf>,
    pub bits: Option<u32>,
    pub kbps: Option<u32>,
    pub rate: Option<u32>,
    pub lossless: bool,
    /// In LUFS.
    pub loudness: Option<f64>,
    /// Start with the export window open.
    pub ask: bool,
    /// Start in the wave editor, with the first clip.
    pub edit: bool,
    /// Start in the mixer, with the windows of our own effects open that are on these places of the project's list.
    pub mixer: bool,
    pub effects: Vec<usize>,
    /// The page of their fronts, counted from 0.
    pub page: usize,
    /// Start with the list of plugins for the master.
    pub pick: bool,
    /// Show all lines of automation.
    pub lines: bool,
    /// Show its frequencies.
    pub spectrum: bool,
    /// Selected frequencies.
    pub band: Option<(f32, f32)>,
    /// Seconds of it that are selected.
    pub select: Option<(f64, f64)>,
    pub title: Option<String>,
    pub cover: Option<PathBuf>,
    pub size: Option<[f32; 2]>,
}

/// Sound goes through it and comes out as sound.
fn works(about: &mc1::About) -> bool {
    let mut e = (about.new)(48_000.0);
    e.set(&about.complete(&[]));
    e.reset();
    let mut sound: Vec<f32> = (0..96_000).map(|i| ((i / 2) as f32 * 0.03).sin() * 0.3).collect();
    sound.chunks_mut(1_024).for_each(|s| e.process(s));
    let loud = sound[48_000..].iter().fold(0.0f32, |m, v| m.max(v.abs()));
    sound.iter().all(|v| v.is_finite()) && loud > 0.01
}

fn options() -> Result<Options> {
    let (mut o, mut args) = (Options::default(), std::env::args().skip(1));
    while let Some(a) = args.next() {
        let mut next = || args.next().with_context(|| format!("{a} needs a value"));
        match a.as_str() {
            "--plugin" => o.plugins.push(next()?),
            "--shot" => o.shot = Some(next()?.into()),
            "--play" => o.play = Some(next()?.parse()?),
            "--render" => o.render = Some(next()?.into()),
            "--record" => o.record = Some(next()?.parse()?),
            "--input" => o.input = Some(next()?),
            "--recover" => o.recover = true,
            "--bits" => o.bits = Some(next()?.parse()?),
            "--kbps" => o.kbps = Some(next()?.parse()?),
            "--rate" => o.rate = Some(next()?.parse()?),
            "--loudness" => o.loudness = Some(next()?.parse()?),
            "--version" => {
                println!("Mcaster1DAWCast {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            "--effects" => {
                // For packages: are all of our effects in this program, and do they run here?
                let silent: Vec<&str> = mc1::all().filter(|a| !works(a)).map(|a| a.id).collect();
                mc1::all().for_each(|a| println!("{}", a.name));
                println!("{} MC1 effects, {} of them don't work {silent:?}", mc1::all().count(), silent.len());
                std::process::exit(i32::from(!silent.is_empty()));
            }
            "--folder" => {
                println!("{}", keep::base().display());
                std::process::exit(0);
            }
            "--plugins" => {
                dawcast_host::list(None).iter().filter(|f| !f.instrument).for_each(|f| println!("{} | {} | {}", f.kind, f.maker, f.name));
                std::process::exit(0);
            }
            "--lossless" => o.lossless = true,
            "--ask" => o.ask = true,
            "--edit" => o.edit = true,
            "--mixer" => o.mixer = true,
            "--pick" => o.pick = true,
            "--tray" => o.tray = true,
            "--podcast" => o.podcast = true,
            "--publish" => o.publish = true,
            "--notes" => o.notes = true,
            "--guitar" => o.guitar = true,
            "--safe" => o.safe = true,
            "--window" => o.window = true,
            "--air" => o.air = true,
            "--basic" => o.basic = true,
            "--help-window" => o.help = true,
            "--hit" => o.hit = Some(next()?.parse()?),
            "--lines" => o.lines = true,
            "--effect" => o.effects.push(next()?.parse()?),
            "--page" => o.page = next()?.parse()?,
            "--spectrum" => (o.edit, o.spectrum) = (true, true),
            "--band" => {
                let text = next()?;
                let (a, b) = text.split_once('-').context("--band wants FROM-TO in hertz")?;
                o.band = Some((a.parse()?, b.parse()?));
            }
            "--select" => {
                let text = next()?;
                let (a, b) = text.split_once('-').context("--select wants FROM-TO in seconds")?;
                (o.edit, o.select) = (true, Some((a.parse()?, b.parse()?)));
            }
            "--title" => o.title = Some(next()?),
            "--cover" => o.cover = Some(next()?.into()),
            "--size" => {
                let text = next()?;
                let (w, h) = text.split_once('x').context("--size wants WIDTHxHEIGHT")?;
                o.size = Some([w.parse()?, h.parse()?]);
            }
            _ if a.starts_with("--") => bail!("there is no option {a}"),
            _ => o.files.push(a.into()),
        }
    }
    Ok(o)
}

/// A project from the files and plugins of the command line.
fn gather(o: &Options) -> Result<(Project, Sounds)> {
    let (mut p, mut sounds) = (Project::default(), Sounds::new());
    let project = |f: &Path| f.extension().is_some_and(|e| e == "dawcast");
    if let Some(f) = o.files.iter().find(|f| project(f)) {
        p = Project::load(f)?;
    }
    for f in o.files.iter().filter(|f| !project(f) && !dawcast_engine::is_midi(f)) {
        let f = std::path::absolute(f)?;
        let s = Arc::new(Sound::load(&f, p.rate)?);
        p.add_file(&f, s.frames.len() as u64, 0);
        sounds.insert(f.as_path().into(), s);
    }
    for f in p.files().into_iter().chain(p.pads.iter().map(|b| b.file.clone())) {
        let key = f.as_path().into();
        if !sounds.contains_key(&key) {
            sounds.insert(key, Arc::new(Sound::load(&f, p.rate)?));
        }
    }
    prepare(&p, &mut sounds);
    if !o.plugins.is_empty() {
        let ours = o.plugins.iter().all(|id| mc1::find(id).is_some());
        let all = if ours { Vec::new() } else { dawcast_host::list(None) };
        for id in &o.plugins {
            if let Some(a) = mc1::find(id) {
                p.add_plugin(MASTER, PluginFormat::Mc1, a.id, a.name);
                continue;
            }
            let f = all.iter().find(|f| f.id == *id).with_context(|| format!("the plugin {id} isn't installed"))?;
            p.add_plugin(MASTER, f.format, &f.id, &f.name);
        }
    }
    if let Some(t) = &o.title {
        p.tags.title.clone_from(t);
    }
    if o.cover.is_some() {
        p.tags.cover.clone_from(&o.cover);
    }
    Ok((p, sounds))
}

fn target(o: &Options, file: &Path) -> Result<Target> {
    let ending = file.extension().and_then(|e| e.to_str()).unwrap_or_default().to_lowercase();
    let fits = |f: &&Format| f.ending() == ending && (ending != "m4a" || (**f == Format::M4a) != o.lossless);
    let mut t = Target::new(*Format::ALL.iter().find(fits).with_context(|| format!("there is no format for .{ending}"))?);
    t.depth = match o.bits { Some(16) => Depth::Int16, Some(32) => Depth::Float32, None | Some(24) => Depth::Int24, Some(n) => bail!("there are no {n} bits") };
    t.kbps = o.kbps.unwrap_or(t.kbps);
    t.rate = o.rate.unwrap_or(t.rate);
    (t.loudness, t.safe) = (o.loudness, o.safe);
    Ok(t)
}

fn main() -> Result<()> {
    dawcast_host::host_if_asked();
    mc1::smith::files::set_base(keep::base());
    let o = options()?;
    let (project, sounds) = gather(&o)?;
    if let Some(out) = &o.render {
        let to = target(&o, out)?;
        let made = export(&project, &sounds, out, &to, |_| true)?;
        let mut l = made.loudness.map_or_else(String::new, |l| format!(", {:.1} LUFS", l.after));
        if made.down > 0.0 { l += &format!(", turned down {:.1} dB", made.down) }
        if made.cut > 0.0 && to.cuts() { l += &format!(", too loud: {:.1}% is cut off, by up to {:.1} dB", made.cut * 100.0, made.peak) }
        println!("{}: {:.2} s{l}", out.display(), project.finish() as f64 / f64::from(project.rate));
        return Ok(());
    }
    // The Dock wants a margin around the icon, other systems don't.
    let icon: &[u8] = if cfg!(target_os = "macos") { include_bytes!("../../../assets/icon/icon-1024.png") } else { include_bytes!("../../../assets/icon/icon-256.png") };
    let icon = eframe::icon_data::from_png_bytes(icon)?;
    let native = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_icon(icon).with_inner_size(o.size.unwrap_or([1280.0, 760.0])).with_min_inner_size([1040.0, 560.0]).with_active(o.shot.is_none() && o.play.is_none() && o.record.is_none()),
        ..Default::default()
    };
    let run = eframe::run_native(
        "Mcaster1DAWCast",
        native,
        Box::new(move |cc| {
            brand::apply(&cc.egui_ctx);
            controls::install(cc.wgpu_render_state.as_ref().ok_or("there is no graphics processor")?);
            let band = o.band;
            let (edit, select, play, spectral) = (o.edit, o.select, o.play.is_some(), o.spectrum);
            let ours: Vec<u64> = project.inserts().map(|i| i.id).collect();
            let lines = if o.lines { project.automation.iter().map(|l| l.control).collect() } else { Vec::new() };
            let page = o.page;
            let (mixer, effects) = (o.mixer, o.effects.iter().filter_map(|n| ours.get(*n).copied()).collect());
            let pick = o.pick.then_some(MASTER);
            let podcast = o.podcast;
            let scripted = o.play.is_some() || o.shot.is_some() || o.record.is_some();
            let wanted = !scripted || o.tray;
            let mut app = app::App::new(o, project, sounds);
            if wanted {
                // Not every desktop has a place for it, and the program works without.
                if !scripted && !app.recorder.settings.no_updates { app.updates.ask() }
                app.tray = tray::Tray::new(&cc.egui_ctx).map_err(|e| eprintln!("no icon in the tray: {e}")).ok();
                if scripted {
                    println!("icon in the tray: {}", app.tray.is_some());
                }
            }
            (app.mixer.open, app.mixer.effects, app.mixer.band) = (mixer, effects, page);
            app.mixer.picking = pick;
            if podcast { app.begin_show() }
            lines.into_iter().for_each(|c| app.show_line(c));
            if edit {
                app.edit_chosen();
                if let Some(w) = &mut app.wave { (w.spectral, w.band) = (spectral, band) }
                if let (Some(w), Some((a, b))) = (&mut app.wave, select) {
                    let [a, b] = [a, b].map(|s| (s * f64::from(dawcast_core::RATE)) as u64);
                    w.chosen = Some((a, b));
                }
                if play { app.toggle() }
            }
            Ok(Box::new(app))
        }),
    );
    // Some drivers hold on to their device otherwise.
    dawcast_engine::asio::close();
    run.map_err(|e| anyhow::anyhow!("{e}"))
}
