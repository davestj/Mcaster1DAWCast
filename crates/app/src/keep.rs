// SPDX-License-Identifier: GPL-3.0-or-later
//! What outlives the program: settings, and the project for the case of a crash.

use std::fs::File;
use std::io::{Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{Context, Result};
use dawcast_core::{Pad, Project};
use serde::{Deserialize, Serialize};

const NAME: &str = "Mcaster1DAWCaster";

fn home() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map_or_else(std::env::temp_dir, PathBuf::from)
}

/// Something can be written there. Folders that are missing are made.
fn open_to_us(folder: &Path) -> bool {
    let probe = folder.join(format!("write-test-{}", std::process::id()));
    let fine = std::fs::create_dir_all(folder).is_ok() && std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(probe);
    fine
}

/// The first of these folders we may write to, or else the last.
fn first_open(places: Vec<PathBuf>) -> PathBuf {
    let last = places.last().cloned().unwrap_or_default();
    places.into_iter().find(|p| open_to_us(p)).unwrap_or(last)
}

/// Everything of ours: recordings, projects and settings. On Windows the installer makes one below Program Files that all
/// users may write to; without it, and on other systems, it is in the user's own folder.
/// Tests set `DAWCAST_HOME`, so they never touch what belongs to the user.
pub fn base() -> PathBuf {
    static PLACE: OnceLock<PathBuf> = OnceLock::new();
    PLACE.get_or_init(|| {
        if cfg!(test) {
            return std::env::temp_dir().join(format!("dawcast-test-{}", std::process::id()));
        }
        if let Some(h) = std::env::var_os("DAWCAST_HOME") {
            return h.into();
        }
        let shared = std::env::var_os("ProgramW6432").or_else(|| std::env::var_os("ProgramFiles")).filter(|_| cfg!(windows));
        first_open(shared.map(|p| PathBuf::from(p).join("Mcaster1").join(NAME)).into_iter().chain([home().join(NAME)]).collect())
    }).clone()
}

fn folder() -> PathBuf {
    base().join("Settings")
}

/// Where projects are saved unless the user goes elsewhere.
pub fn projects() -> PathBuf {
    let folder = base().join("Projects");
    let _ = std::fs::create_dir_all(&folder);
    folder
}

/// Where versions before 2.0.10 kept settings and unsaved work.
fn old_folder() -> Option<PathBuf> {
    (!cfg!(test) && std::env::var_os("DAWCAST_HOME").is_none()).then(|| home().join(".mcaster1/Mcaster1DAWCast2"))
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Ids of the devices; empty for the system's choice.
    pub input: Option<String>,
    /// Inputs of the device that are recorded, counted from 0.
    pub channels: Vec<usize>,
    pub output: Option<String>,
    pub mode: Mode,
    /// Don't ask for a newer version at the start.
    pub no_updates: bool,
    /// Live shows aren't recorded.
    pub no_air_record: bool,
    /// The guitar is heard through its amp while it is played.
    pub hear_guitar: bool,
    pub metronome: bool,
    /// The timeline shows bars and beats, and clips are caught by them.
    pub bars: bool,
    /// Bars that are counted before a guitar is recorded; 1 if never chosen.
    pub count_in: Option<u32>,
    /// Frames that the output takes at a time while a guitar is heard.
    pub guitar_buffer: Option<u32>,
    /// The soundboard a new show begins with.
    pub pads: Vec<Pad>,
    /// Where files are published. Passwords are in the system's keychain.
    pub places: Vec<dawcast_publish::Server>,
}

/// What the panel on the right is for. Never changes the project.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    Pro,
    Podcaster,
    Basic,
    Guitar,
    Publishing,
}

impl Settings {
    pub fn load() -> Self {
        if let Ok(text) = std::fs::read_to_string(folder().join("settings.toml")) {
            return toml::from_str(&text).unwrap_or_default();
        }
        old_folder().and_then(|f| std::fs::read(f.join("settings.json")).ok()).and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self) -> Result<()> {
        std::fs::create_dir_all(folder())?;
        Ok(std::fs::write(folder().join("settings.toml"), toml::to_string_pretty(self)?)?)
    }
}

/// Where a new recording goes: with the others, in a folder for each project that has a name.
pub fn new_take(project: Option<&Path>) -> PathBuf {
    new_takes(project, &["Recording".into()]).pop().unwrap_or_default()
}

/// Files for everyone who is recorded at once, all with the same number.
pub fn new_takes(project: Option<&Path>, names: &[String]) -> Vec<PathBuf> {
    let all = base().join("Recordings");
    let folder = project.and_then(Path::file_stem).map_or(all.clone(), |name| all.join(name));
    let mut clean: Vec<String> = Vec::new();
    for name in names {
        // What no system allows in the name of a file, and what would hide it.
        let name: String = name.chars().map(|c| if c.is_control() || r#"/\:*?"<>|"#.contains(c) { '-' } else { c }).collect();
        let name = name.trim().trim_start_matches('.').to_string();
        let name = if name.is_empty() { "Recording".into() } else { name };
        let same = |n: &String| clean.iter().any(|c| c.to_lowercase() == n.to_lowercase());
        let free = if same(&name) { (2..).map(|n| format!("{name} ({n})")).find(|n| !same(n)).unwrap_or_default() } else { name };
        clean.push(free);
    }
    (1..).map(|n| clean.iter().map(|c| folder.join(format!("{c} {n}.wav"))).collect::<Vec<_>>()).find(|all| all.iter().all(|f| !f.exists())).unwrap_or_default()
}

/// An unsaved project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rescue {
    pub project: Project,
    pub file: Option<PathBuf>,
    /// The recording that was running, and where it began.
    /// As versions before 2.0.12 wrote it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub take: Option<(PathBuf, u64)>,
    /// The files of a recording, where it began, and the track of each.
    #[serde(default)]
    pub takes: Vec<(PathBuf, u64, Option<u64>)>,
}

/// Belongs to this run as long as it is locked. The system lets go of the lock after a crash as well.
pub struct Keeper {
    file: File,
    path: PathBuf,
    last: Option<Rescue>,
}

impl Keeper {
    pub fn new() -> Result<Self> {
        std::fs::create_dir_all(folder())?;
        let path = folder().join(format!("unsaved-{}.json", std::process::id()));
        let file = File::create(&path).with_context(|| format!("{} can't be written", path.display()))?;
        file.try_lock().context("the file for unsaved work is in use")?;
        Ok(Self { file, path, last: None })
    }

    /// `None` when everything is saved.
    pub fn keep(&mut self, now: Option<Rescue>) -> Result<()> {
        if now == self.last {
            return Ok(());
        }
        let text = now.as_ref().map(serde_json::to_vec).transpose()?.unwrap_or_default();
        self.file.rewind()?;
        self.file.write_all(&text)?;
        self.file.set_len(text.len() as u64)?;
        self.file.sync_data()?;
        self.last = now;
        Ok(())
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// What a crashed run left behind, with its file.
pub fn left_behind() -> Option<(PathBuf, Rescue)> {
    let all = [Some(folder()), old_folder()].into_iter().flatten().filter_map(|f| std::fs::read_dir(f).ok());
    for f in all.flatten().flatten() {
        let (path, name) = (f.path(), f.file_name().to_string_lossy().into_owned());
        if !name.starts_with("unsaved-") || File::open(&path).is_ok_and(|f| f.try_lock().is_err()) {
            continue;
        }
        match std::fs::read(&path).ok().and_then(|t| serde_json::from_slice(&t).ok()) {
            Some(rescue) => return Some((path, rescue)),
            // It had nothing unsaved.
            None if f.metadata().is_ok_and(|m| m.len() == 0) => { let _ = std::fs::remove_file(path); }
            None => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_come_back_as_toml() {
        let s = Settings { input: Some("Mic \"one\"".into()), channels: vec![0, 3], output: None, mode: Mode::Podcaster, no_updates: true, no_air_record: true, hear_guitar: true, metronome: true, bars: true, count_in: Some(2), guitar_buffer: Some(64), pads: vec![Pad { name: "Ding".into(), file: "/a/ding.wav".into() }], places: vec![dawcast_publish::Server { name: "My site".into(), address: "https://example.com".into(), ..Default::default() }] };
        s.save().unwrap();
        assert!(std::fs::read_to_string(base().join("Settings/settings.toml")).unwrap().contains("channels"));
        assert_eq!(Settings::load(), s);
    }

    #[test]
    fn recordings_go_to_their_folder_and_replace_nothing() {
        let first = new_take(Some(Path::new("/elsewhere/My Show.dawcast")));
        assert_eq!(first, base().join("Recordings/My Show/Recording 1.wav"));
        std::fs::create_dir_all(first.parent().unwrap()).unwrap();
        std::fs::write(&first, b"").unwrap();
        assert_eq!(new_take(Some(Path::new("/elsewhere/My Show.dawcast"))), base().join("Recordings/My Show/Recording 2.wav"));
        assert!(new_take(None).starts_with(base().join("Recordings")));
    }

    #[test]
    fn everyone_gets_a_file_with_the_same_number() {
        let names = ["Host".into(), "A/B: \"x\"".into(), "host".into(), "..".into()];
        let show = Some(Path::new("/elsewhere/Talk.dawcast"));
        let names_of = |all: Vec<PathBuf>| all.iter().map(|f| f.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();
        let first = new_takes(show, &names);
        std::fs::create_dir_all(first[1].parent().unwrap()).unwrap();
        std::fs::write(&first[1], b"").unwrap();
        assert_eq!(names_of(first), ["Host 1.wav", "A-B- -x- 1.wav", "host (2) 1.wav", "Recording 1.wav"]);
        assert_eq!(names_of(new_takes(show, &names))[0], "Host 2.wav");
    }

    #[test]
    fn a_closed_folder_is_passed_by() {
        let (file, open) = (base().join("only-a-file"), base().join("open"));
        std::fs::create_dir_all(base()).unwrap();
        std::fs::write(&file, b"").unwrap();
        // Nothing can be made below a file, as below a folder without permission.
        assert_eq!(first_open(vec![file.join("Mcaster1"), open.clone()]), open);
        assert_eq!(std::fs::read_dir(&open).unwrap().count(), 0, "the test leaves nothing");
    }
}
