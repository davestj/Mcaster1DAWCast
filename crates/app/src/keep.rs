// SPDX-License-Identifier: GPL-3.0-or-later
//! What outlives the program: settings, and the project for the case of a crash.

use std::fs::File;
use std::io::{Seek, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use dawcast_core::Project;
use serde::{Deserialize, Serialize};

fn home() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map_or_else(std::env::temp_dir, PathBuf::from)
}

/// Tests set `DAWCAST_HOME`, so they never touch what belongs to the user.
fn folder() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("dawcast-test-{}", std::process::id()));
    }
    std::env::var_os("DAWCAST_HOME").map_or_else(|| home().join(".mcaster1/Mcaster1DAWCast2"), PathBuf::from)
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Ids of the devices; empty for the system's choice.
    pub input: Option<String>,
    /// Inputs of the device that are recorded, counted from 0.
    pub channels: Vec<usize>,
    pub output: Option<String>,
}

impl Settings {
    pub fn load() -> Self {
        std::fs::read(folder().join("settings.json")).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self) -> Result<()> {
        std::fs::create_dir_all(folder())?;
        Ok(std::fs::write(folder().join("settings.json"), serde_json::to_vec_pretty(self)?)?)
    }
}

/// Where a new recording goes: beside the project, or into the music folder before it is saved.
pub fn new_take(project: Option<&Path>) -> PathBuf {
    let folder = match (std::env::var_os("DAWCAST_HOME"), project) {
        (_, Some(p)) => p.with_extension("").with_added_extension("audio"),
        (Some(h), None) => PathBuf::from(h).join("recordings"),
        (None, None) => home().join("Music/Mcaster1DAWCast"),
    };
    (1..).map(|n| folder.join(format!("Recording {n}.wav"))).find(|f| !f.exists()).unwrap_or_default()
}

/// An unsaved project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rescue {
    pub project: Project,
    pub file: Option<PathBuf>,
    /// The recording that was running, and where it began.
    pub take: Option<(PathBuf, u64)>,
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
    for f in std::fs::read_dir(folder()).ok()?.flatten() {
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
