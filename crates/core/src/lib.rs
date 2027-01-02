// SPDX-License-Identifier: GPL-3.0-or-later
//! The project: tracks, clips, plugins, and undo. No sound, no window.

mod edit;
mod host;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
pub use edit::*;
pub use host::*;
use serde::{Deserialize, Serialize};

/// Rate of every project for now. All positions are frames at this rate, so edits are exact.
pub const RATE: u32 = 48_000;

/// Part of a sound file on the timeline. The file itself is never changed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: u64,
    /// The file, and what the wave editor did to it.
    #[serde(flatten)]
    pub source: Source,
    /// First frame of the sound that is heard.
    pub offset: u64,
    pub length: u64,
    pub start: u64,
    /// Frames until it is at full volume, and frames in which it goes silent.
    #[serde(default)]
    pub fade_in: u64,
    #[serde(default)]
    pub fade_out: u64,
    /// Places in the sound, which move along when it is edited.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<Mark>,
}

/// A clip can't be made shorter than this.
pub const SHORTEST: u64 = 480;

impl Clip {
    /// How loud a frame is, counted from the start of the clip. Two clips that fade over each other stay equally loud.
    pub fn volume(&self, at: u64) -> f32 {
        let part = |done: u64, all: u64| if done >= all { 1.0 } else { (done as f32 / all as f32 * std::f32::consts::FRAC_PI_2).sin() };
        part(at, self.fade_in) * part(self.length.saturating_sub(at), self.fade_out)
    }

    pub(crate) fn fit_fades(&mut self) {
        self.fade_in = self.fade_in.min(self.length);
        self.fade_out = self.fade_out.min(self.length - self.fade_in);
    }

    pub fn set_fade_in(&mut self, frames: u64) {
        self.fade_in = frames.min(self.length - self.fade_out);
    }

    pub fn set_fade_out(&mut self, frames: u64) {
        self.fade_out = frames.min(self.length - self.fade_in);
    }

    /// Moves the beginning. The sound stays where it is, and comes back when the clip gets longer again.
    pub fn trim_start(&mut self, to: u64) {
        let first = self.start.saturating_sub(self.offset);
        let to = to.clamp(first, (self.end().saturating_sub(SHORTEST)).max(first));
        self.length = self.end() - to;
        self.offset = self.offset + to - self.start;
        self.start = to;
        self.fit_fades();
    }

    /// Moves the end, at most to that of the file, which has `all` frames.
    pub fn trim_end(&mut self, to: u64, all: u64) {
        let most = all.saturating_sub(self.offset).max(1);
        self.length = to.saturating_sub(self.start).clamp(SHORTEST.min(most), most);
        self.fit_fades();
    }

    pub fn end(&self) -> u64 {
        self.start + self.length
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: u64,
    pub name: String,
    /// In decibels.
    pub gain: f32,
    /// From -1, left, to 1.
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
    pub clips: Vec<Clip>,
}

/// What players show. Goes into every exported file that has a place for it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tags {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub year: String,
    pub genre: String,
    pub comment: String,
    /// A JPEG or PNG file.
    pub cover: Option<PathBuf>,
}

/// A plugin the sound passes through.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Insert {
    pub id: u64,
    pub format: PluginFormat,
    /// Audio Unit code, or path of a VST3.
    pub plugin: String,
    pub name: String,
    pub bypass: bool,
    /// All its settings, in base 64; empty for the ones it starts with.
    pub state: String,
}

impl Insert {
    pub fn settings(&self) -> Vec<u8> {
        BASE64.decode(&self.state).unwrap_or_default()
    }

    pub fn keep(&mut self, settings: &[u8]) {
        self.state = BASE64.encode(settings);
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub version: u32,
    pub rate: u32,
    next: u64,
    pub tracks: Vec<Track>,
    /// In decibels.
    pub master_gain: f32,
    pub master: Vec<Insert>,
    #[serde(default)]
    pub tags: Tags,
}

impl Default for Project {
    fn default() -> Self {
        Self { version: 1, rate: RATE, next: 1, tracks: Vec::new(), master_gain: 0.0, master: Vec::new(), tags: Tags::default() }
    }
}

impl Project {
    fn id(&mut self) -> u64 {
        self.next += 1;
        self.next - 1
    }

    pub fn length(&self) -> u64 {
        self.tracks.iter().flat_map(|t| &t.clips).map(Clip::end).max().unwrap_or(0)
    }

    /// A new track with this file on it. `length` is in frames of the project.
    pub fn add_file(&mut self, file: &Path, length: u64, start: u64) -> u64 {
        let (track, clip) = (self.id(), self.id());
        let name = file.file_stem().map_or_else(|| "Track".into(), |n| n.to_string_lossy().into_owned());
        let clips = vec![Clip { id: clip, source: file.into(), offset: 0, length, start, fade_in: 0, fade_out: 0, marks: Vec::new() }];
        self.tracks.push(Track { id: track, name, gain: 0.0, pan: 0.0, mute: false, solo: false, clips });
        clip
    }

    pub fn add_plugin(&mut self, format: PluginFormat, plugin: &str, name: &str) -> u64 {
        let id = self.id();
        self.master.push(Insert { id, format, plugin: plugin.into(), name: name.into(), bypass: false, state: String::new() });
        id
    }

    pub fn clip_mut(&mut self, id: u64) -> Option<&mut Clip> {
        self.tracks.iter_mut().flat_map(|t| &mut t.clips).find(|c| c.id == id)
    }

    /// Cuts a clip in two. False if the place isn't inside it.
    pub fn split(&mut self, clip: u64, at: u64) -> bool {
        let id = self.next;
        for t in &mut self.tracks {
            let Some(i) = t.clips.iter().position(|c| c.id == clip && c.start < at && at < c.end()) else { continue };
            let left = &mut t.clips[i];
            let cut = at - left.start;
            let right = Clip { id, offset: left.offset + cut, length: left.length - cut, start: at, source: left.source.clone(), fade_in: 0, fade_out: left.fade_out, marks: left.marks.clone() };
            left.length = cut;
            left.fade_out = 0;
            left.fit_fades();
            t.clips.insert(i + 1, right);
            t.clips[i + 1].fit_fades();
            self.next += 1;
            return true;
        }
        false
    }

    /// Takes a clip away, and its track if nothing is left on it.
    pub fn remove_clip(&mut self, clip: u64) {
        for t in &mut self.tracks {
            t.clips.retain(|c| c.id != clip);
        }
        self.tracks.retain(|t| !t.clips.is_empty());
    }

    /// Whether a track is heard, with all solo buttons considered.
    pub fn heard(&self, track: &Track) -> bool {
        !track.mute && (track.solo || !self.tracks.iter().any(|t| t.solo))
    }

    /// Written beside the file first, so a crash can't leave half a project.
    pub fn save(&self, file: &Path) -> Result<()> {
        let part = file.with_extension("dawcast-part");
        // Programs before 2.0.5 don't know about edits, and would play something else.
        let edited = self.tracks.iter().flat_map(|t| &t.clips).any(|c| !c.source.edits.is_empty());
        let p = Self { version: if edited { 2 } else { 1 }, ..self.clone() };
        std::fs::write(&part, serde_json::to_vec_pretty(&p)?).with_context(|| format!("{} can't be written", file.display()))?;
        std::fs::rename(&part, file)?;
        Ok(())
    }

    pub fn load(file: &Path) -> Result<Self> {
        let text = std::fs::read(file).with_context(|| format!("{} can't be read", file.display()))?;
        let mut p: Self = serde_json::from_slice(&text).context("this isn't a project of Mcaster1DAWCast 2")?;
        ensure!((1..=2).contains(&p.version) && p.rate == RATE, "this project needs a newer version");
        p.version = 1;
        Ok(p)
    }
}

/// Undo and redo, as whole projects: they are small, since sound stays in its files.
#[derive(Default)]
pub struct History {
    undo: Vec<Project>,
    redo: Vec<Project>,
}

impl History {
    /// To be called with the project as it was before a change.
    pub fn remember(&mut self, before: Project) {
        self.undo.push(before);
        self.redo.clear();
    }

    pub fn undo(&mut self, now: &mut Project) -> bool {
        Self::step(&mut self.undo, &mut self.redo, now)
    }

    pub fn redo(&mut self, now: &mut Project) -> bool {
        Self::step(&mut self.redo, &mut self.undo, now)
    }

    pub fn can(&self) -> (bool, bool) {
        (!self.undo.is_empty(), !self.redo.is_empty())
    }

    fn step(from: &mut Vec<Project>, to: &mut Vec<Project>, now: &mut Project) -> bool {
        let Some(p) = from.pop() else { return false };
        to.push(std::mem::replace(now, p));
        true
    }
}

pub fn gain(decibels: f32) -> f32 {
    if decibels <= -60.0 { 0.0 } else { 10f32.powf(decibels / 20.0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_keeps_every_frame() {
        let mut p = Project::default();
        let clip = p.add_file(Path::new("a.wav"), 1000, 50);
        assert!(!p.split(clip, 50) && !p.split(clip, 1050));
        assert!(p.split(clip, 333));
        let c = &p.tracks[0].clips;
        assert_eq!((c[0].start, c[0].length, c[0].offset), (50, 283, 0));
        assert_eq!((c[1].start, c[1].length, c[1].offset), (333, 717, 283));
        assert_ne!(c[0].id, c[1].id);
        assert_eq!(p.length(), 1050);
    }

    #[test]
    fn trimming_keeps_the_sound_in_place() {
        let mut c = Clip { id: 1, source: Path::new("a").into(), offset: 100, length: 5_000, start: 1_000, fade_in: 0, fade_out: 0, marks: Vec::new() };
        c.trim_start(2_000);
        assert_eq!((c.start, c.offset, c.length), (2_000, 1_100, 4_000));
        c.trim_start(0);
        assert_eq!((c.start, c.offset, c.length), (900, 0, 5_100), "no further than the file begins");
        c.trim_end(99_999, 6_000);
        assert_eq!(c.length, 6_000, "no further than the file ends");
        c.set_fade_in(4_000);
        c.set_fade_out(4_000);
        assert_eq!((c.fade_in, c.fade_out), (4_000, 2_000));
        c.trim_start(u64::MAX);
        assert_eq!(c.length, SHORTEST);
        assert!(c.fade_in + c.fade_out <= c.length);
        assert_eq!(c.volume(0), 0.0);
    }

    #[test]
    fn crossing_fades_stay_equally_loud() {
        let clip = |fade_in, fade_out| Clip { id: 1, source: Path::new("a").into(), offset: 0, length: 1_000, start: 0, fade_in, fade_out, marks: Vec::new() };
        let (a, b) = (clip(0, 1_000), clip(1_000, 0));
        for at in [0, 100, 500, 999] {
            let power = a.volume(at).powi(2) + b.volume(at).powi(2);
            assert!((power - 1.0).abs() < 1e-5, "{at}: {power}");
        }
        assert_eq!(clip(0, 0).volume(0), 1.0);
    }

    #[test]
    fn undo_and_redo_bring_everything_back() {
        let (mut p, mut h) = (Project::default(), History::default());
        h.remember(p.clone());
        let clip = p.add_file(Path::new("a.wav"), 1000, 0);
        let one = p.clone();
        h.remember(p.clone());
        p.split(clip, 500);
        let two = p.clone();
        assert!(h.undo(&mut p) && p == one);
        assert!(h.undo(&mut p) && p == Project::default() && !h.undo(&mut p));
        assert!(h.redo(&mut p) && h.redo(&mut p) && p == two);
    }

    #[test]
    fn saves_and_loads_with_plugin_settings() {
        let mut p = Project::default();
        p.add_file(Path::new("a.wav"), 1000, 0);
        p.add_plugin(PluginFormat::Au, "aufx:Mstr:LNDR", "LANDR Mastering Pro");
        p.master[0].keep(&[0, 255, 7]);
        let file = std::env::temp_dir().join(format!("dawcast-{}.dawcast", std::process::id()));
        p.save(&file).unwrap();
        let q = Project::load(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        assert_eq!(p, q);
        assert_eq!(q.master[0].settings(), [0, 255, 7]);
    }

    #[test]
    fn solo_silences_the_others() {
        let mut p = Project::default();
        p.add_file(Path::new("a.wav"), 10, 0);
        p.add_file(Path::new("b.wav"), 10, 0);
        p.tracks[1].solo = true;
        assert!(!p.heard(&p.tracks[0]) && p.heard(&p.tracks[1]));
        p.tracks[1].mute = true;
        assert!(!p.heard(&p.tracks[1]));
    }
}
