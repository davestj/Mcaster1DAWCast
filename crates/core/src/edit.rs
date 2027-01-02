// SPDX-License-Identifier: GPL-3.0-or-later
//! What the wave editor does to a sound: a list of changes over a file that itself stays as it is.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Project, SHORTEST};

/// A file with everything that was done to it, in order. Clips with the same one share their sound.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Source {
    pub file: PathBuf,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edits: Vec<Edit>,
}

/// A change to some frames, counted in the sound as the changes before it left it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Edit {
    pub at: u64,
    pub length: u64,
    pub change: Change,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Change {
    Delete,
    Silence,
    /// In thousandths of a decibel.
    Gain(i32),
    Reverse,
    FadeIn,
    FadeOut,
    /// Only what lies between two frequencies, in hertz; `gain` as above, and `i32::MIN` takes it away.
    Band { low: u32, high: u32, gain: i32 },
    /// Takes away a constant offset, separately on each side.
    Center,
    /// The whole sound, `length` frames of it, becomes `frames` long and so many cents higher. What is `round` is a loop, which goes
    /// on with its beginning. Always the last of the list.
    Fit { frames: u64, cents: i32, round: bool },
    /// Puts `length` frames of another sound, from its frame `from` on, before `at`.
    Insert { origin: Origin, from: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Origin {
    /// The same sound as it was after so many changes. Without this, lists would double with every copy.
    Own(usize),
    Other(Source),
}

impl From<&Path> for Source {
    fn from(file: &Path) -> Self {
        Self { file: file.into(), edits: Vec::new() }
    }
}

impl Source {
    /// All files it is made of.
    pub fn files(&self, all: &mut BTreeSet<PathBuf>) {
        if !self.file.as_os_str().is_empty() { all.insert(self.file.clone()); }
        for e in &self.edits {
            if let Change::Insert { origin: Origin::Other(s), .. } = &e.change {
                s.files(all);
            }
        }
    }

    pub fn name(&self) -> String {
        self.file.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned())
    }
}

/// A place in a sound, or a region when it has a length. Counted like `Clip::offset`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub at: u64,
    pub length: u64,
    pub name: String,
}

/// Frames that come in before `at` move marks on.
fn open(marks: &mut [Mark], at: u64, length: u64) {
    for m in marks {
        if m.at >= at {
            m.at += length;
        } else if m.at + m.length > at {
            m.length += length;
        }
    }
}

/// Marks inside of what is deleted go with it.
pub(crate) fn close(marks: &mut Vec<Mark>, at: u64, length: u64) {
    let end = at + length;
    let moved = |p: u64| if p <= at { p } else { p.max(end) - length };
    marks.retain_mut(|m| {
        let (from, to) = (moved(m.at), moved(m.at + m.length));
        let keep = if m.length == 0 { m.at < at || m.at >= end } else { from < to };
        (m.at, m.length) = (from, to - from);
        keep
    });
}

/// Copied sound.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    pub source: Source,
    pub from: u64,
    pub length: u64,
}

impl Project {
    pub fn files(&self) -> BTreeSet<PathBuf> {
        let mut all = BTreeSet::new();
        self.tracks.iter().flat_map(|t| &t.clips).for_each(|c| c.source.files(&mut all));
        all
    }

    /// Changes frames of a clip, counted from its beginning. False if there is nothing to change, or too little would be left.
    pub fn edit(&mut self, clip: u64, at: u64, length: u64, change: Change) -> bool {
        let Some(c) = self.clip_mut(clip) else { return false };
        let at = at.min(c.length);
        let length = length.min(c.length - at);
        let gone = if change == Change::Delete { length } else { 0 };
        if length == 0 || matches!(change, Change::Insert { .. }) || gone > 0 && c.length - gone < SHORTEST {
            return false;
        }
        c.source.edits.push(Edit { at: c.offset + at, length, change });
        if gone > 0 {
            close(&mut c.marks, c.offset + at, gone);
        }
        c.length -= gone;
        c.fit_fades();
        true
    }

    /// Puts a piece into a clip. What follows on the track moves on if it would be covered.
    pub fn paste(&mut self, clip: u64, at: u64, piece: &Piece) -> bool {
        let Some(t) = self.tracks.iter_mut().find(|t| t.clips.iter().any(|c| c.id == clip)) else { return false };
        let Some(c) = t.clips.iter_mut().find(|c| c.id == clip).filter(|_| piece.length > 0) else { return false };
        let (old, own) = (c.end(), &piece.source);
        let same = c.source.file == own.file && c.source.edits.starts_with(&own.edits);
        let origin = if same { Origin::Own(own.edits.len()) } else { Origin::Other(own.clone()) };
        c.source.edits.push(Edit { at: c.offset + at.min(c.length), length: piece.length, change: Change::Insert { origin, from: piece.from } });
        open(&mut c.marks, c.offset + at.min(c.length), piece.length);
        c.length += piece.length;
        let new = c.end();
        let next = t.clips.iter().filter(|c| c.id != clip && c.start >= old).map(|c| c.start).min();
        if let Some(n) = next.filter(|n| *n < new) {
            t.clips.iter_mut().filter(|c| c.id != clip && c.start >= old).for_each(|c| c.start += new - n);
        }
        true
    }

    /// Leaves only these frames of a clip, where they are. Its edges can bring the rest back.
    pub fn keep_only(&mut self, clip: u64, at: u64, length: u64) -> bool {
        let Some(c) = self.clip_mut(clip).filter(|c| length >= SHORTEST && at + length <= c.length) else { return false };
        (c.offset, c.start, c.length) = (c.offset + at, c.start + at, length);
        c.fit_fades();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one() -> (Project, u64) {
        let mut p = Project::default();
        let clip = p.add_file(Path::new("a.wav"), 10_000, 100);
        (p, clip)
    }

    #[test]
    fn deleting_shortens_and_counts_from_the_clip() {
        let (mut p, clip) = one();
        p.clip_mut(clip).unwrap().trim_start(1_100);
        assert!(p.edit(clip, 500, 2_000, Change::Delete));
        let c = p.clip_mut(clip).unwrap().clone();
        assert_eq!((c.start, c.offset, c.length), (1_100, 1_000, 7_000));
        assert_eq!(c.source.edits, [Edit { at: 1_500, length: 2_000, change: Change::Delete }]);
        assert!(!p.edit(clip, 0, 7_000, Change::Delete), "a clip can't become empty");
        assert!(!p.edit(clip, 7_000, 5, Change::Reverse), "nothing is behind the end");
    }

    #[test]
    fn pasting_moves_what_it_would_cover() {
        let (mut p, clip) = one();
        p.split(clip, 5_100);
        let piece = Piece { source: Path::new("a.wav").into(), from: 0, length: 1_000 };
        assert!(p.paste(clip, 200, &piece));
        let c = &p.tracks[0].clips;
        assert_eq!((c[0].end(), c[1].start, c[1].length), (6_100, 6_100, 5_000));
        assert!(c[1].source.edits.is_empty(), "the other half stays as it was");
    }

    #[test]
    fn marks_move_with_the_sound() {
        let (mut p, clip) = one();
        let mark = |at, length| Mark { at, length, name: String::new() };
        p.clip_mut(clip).unwrap().marks = vec![mark(100, 0), mark(2_000, 0), mark(1_500, 1_000), mark(1_900, 200), mark(5_000, 300)];
        p.edit(clip, 1_800, 400, Change::Delete);
        let now = |p: &Project| p.tracks[0].clips[0].marks.iter().map(|m| (m.at, m.length)).collect::<Vec<_>>();
        assert_eq!(now(&p), [(100, 0), (1_500, 600), (4_600, 300)]);
        p.paste(clip, 1_600, &Piece { source: Path::new("b.wav").into(), from: 0, length: 50 });
        assert_eq!(now(&p), [(100, 0), (1_500, 650), (4_650, 300)]);
    }

    #[test]
    fn copies_of_copies_stay_small() {
        let (mut p, clip) = one();
        for _ in 0..40 {
            let source = p.clip_mut(clip).unwrap().source.clone();
            assert!(p.paste(clip, 0, &Piece { source, from: 0, length: 10 }));
        }
        assert!(serde_json::to_string(&p).unwrap().len() < 8_000);
        let other = Piece { source: Path::new("b.wav").into(), from: 0, length: 10 };
        p.paste(clip, 0, &other);
        assert_eq!(p.files().len(), 2);
    }

    #[test]
    fn edited_projects_ask_older_programs_to_stay_away() {
        let (mut p, clip) = one();
        let file = std::env::temp_dir().join(format!("dawcast-edit-{}.dawcast", std::process::id()));
        let written = |p: &Project| {
            p.save(&file).unwrap();
            let text = std::fs::read_to_string(&file).unwrap();
            assert_eq!(Project::load(&file).unwrap(), *p);
            serde_json::from_str::<serde_json::Value>(&text).unwrap()
        };
        let plain = written(&p);
        assert_eq!((&plain["version"], &plain["tracks"][0]["clips"][0]["file"]), (&1.into(), &"a.wav".into()), "as 2.0.4 wrote it");
        p.edit(clip, 0, 100, Change::Gain(-1_500));
        assert_eq!(written(&p)["version"], 2);
        std::fs::remove_file(&file).unwrap();
    }
}
