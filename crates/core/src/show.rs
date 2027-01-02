// SPDX-License-Identifier: GPL-3.0-or-later
//! What a podcast needs besides its sound: who is on which track, chapters and notes.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{Clip, Project, SHORTEST, Track};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    Host,
    Guest,
    Music,
}

impl Role {
    pub fn talks(self) -> bool {
        self != Self::Music
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chapter {
    pub at: u64,
    pub title: String,
}

impl Track {
    pub fn new(id: u64, name: String) -> Self {
        Self { id, name, gain: 0.0, pan: 0.0, mute: false, solo: false, clips: Vec::new(), inserts: Vec::new(), sends: Vec::new(), output: None, role: None, inputs: Vec::new() }
    }

    pub fn talks(&self) -> bool {
        self.role.is_some_and(Role::talks)
    }
}

impl Project {
    /// An empty track, below the others.
    pub fn add_track(&mut self, name: &str, role: Role) -> u64 {
        let id = self.id();
        self.tracks.push(Track { role: Some(role), ..Track::new(id, name.into()) });
        id
    }

    /// With everything on it. Effects that listened to it listen to nothing.
    pub fn remove_track(&mut self, id: u64) {
        self.tracks.retain(|t| t.id != id);
        self.inserts_mut().filter(|i| i.key == Some(id)).for_each(|i| i.key = None);
        self.tidy();
    }

    /// `hidden` frames at the beginning of the file are there but not heard. What was at this place on the track is cut
    /// away. `None` if there is no such track.
    pub fn add_take(&mut self, track: u64, file: &Path, length: u64, hidden: u64, start: u64) -> Option<u64> {
        let n = self.tracks.iter().position(|t| t.id == track)?;
        let hidden = hidden.min(length.saturating_sub(1));
        let mut clip = self.new_clip(file, length - hidden, start);
        clip.offset = hidden;
        let (id, from, to) = (clip.id, clip.start, clip.end());
        let mut kept = Vec::new();
        for c in std::mem::take(&mut self.tracks[n].clips) {
            if c.end() <= from || c.start >= to {
                kept.push(c);
                continue;
            }
            if c.start + SHORTEST <= from {
                let mut left = Clip { length: from - c.start, fade_out: 0, ..c.clone() };
                left.fit_fades();
                kept.push(left);
            }
            if c.end() >= to + SHORTEST {
                let mut right = Clip { id: self.id(), offset: c.offset + to - c.start, start: to, length: c.end() - to, fade_in: 0, ..c };
                right.fit_fades();
                kept.push(right);
            }
        }
        kept.push(clip);
        kept.sort_by_key(|c| c.start);
        self.tracks[n].clips = kept;
        Some(id)
    }

    /// A second one at the same place isn't made.
    pub fn add_chapter(&mut self, at: u64, title: &str) -> bool {
        let n = self.chapters.partition_point(|c| c.at < at);
        if self.chapters.get(n).is_some_and(|c| c.at == at) {
            return false;
        }
        self.chapters.insert(n, Chapter { at, title: title.into() });
        true
    }

    /// As players want them: from the very beginning, each with a title, and none behind the end.
    pub fn told_chapters(&self) -> Vec<Chapter> {
        let length = self.length();
        let mut all: Vec<Chapter> = self.chapters.iter().filter(|c| c.at < length).cloned().collect();
        if all.first().is_some_and(|c| c.at > 0) {
            all.insert(0, Chapter { at: 0, title: "Start".into() });
        }
        for (n, c) in all.iter_mut().enumerate() {
            c.title = c.title.trim().replace('\0', "");
            if c.title.is_empty() { c.title = format!("Chapter {}", n + 1) }
        }
        all
    }

    /// The notes with a line for each chapter, as podcast hosts and video sites understand them.
    pub fn told_notes(&self) -> String {
        let list: Vec<String> = self.told_chapters().iter().map(|c| {
            let s = c.at / u64::from(self.rate);
            let time = if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) };
            format!("{time} {}", c.title)
        }).collect();
        [self.notes.trim().to_string(), list.join("\n")].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_take_replaces_what_was_there() {
        let mut p = Project::default();
        let host = p.add_track("Host", Role::Host);
        let first = p.add_take(host, Path::new("a.wav"), 100_000, 0, 0).unwrap();
        let second = p.add_take(host, Path::new("b.wav"), 21_000, 1_000, 40_000).unwrap();
        let c = &p.tracks[0].clips;
        assert_eq!(c.iter().map(|c| (c.start, c.end(), c.offset)).collect::<Vec<_>>(), [(0, 40_000, 0), (40_000, 60_000, 1_000), (60_000, 100_000, 60_000)]);
        assert!(c[0].id == first && c[1].id == second && c[2].id != first);
        assert_eq!(p.add_take(99, Path::new("c.wav"), 10, 0, 0), None);
        p.add_take(host, Path::new("c.wav"), 200_000, 0, 0);
        assert_eq!(p.tracks[0].clips.len(), 1, "covered clips are gone");
    }

    #[test]
    fn tracks_of_a_show_stay_when_empty() {
        let mut p = Project::default();
        let host = p.add_track("Host", Role::Host);
        let c = p.add_take(host, Path::new("a.wav"), 1_000, 0, 0).unwrap();
        let other = p.add_file(Path::new("b.wav"), 1_000, 0);
        p.remove_clip(c);
        p.remove_clip(other);
        assert_eq!(p.tracks.len(), 1);
        p.remove_track(host);
        assert!(p.tracks.is_empty());
    }

    #[test]
    fn chapters_are_told_from_the_beginning() {
        let mut p = Project { notes: " About us ".into(), ..Default::default() };
        p.add_file(Path::new("a.wav"), 48_000 * 4_000, 0);
        assert!(p.add_chapter(48_000 * 3_725, "The end") && p.add_chapter(48_000 * 65, " ") && !p.add_chapter(48_000 * 65, "Twice"));
        p.add_chapter(48_000 * 5_000, "Behind the end");
        assert_eq!(p.told_notes(), "About us\n\n0:00 Start\n1:05 Chapter 2\n1:02:05 The end");
    }

    #[test]
    fn a_show_is_saved_and_loaded() {
        let mut p = Project::default();
        let host = p.add_track("Host", Role::Host);
        p.tracks[0].inputs = vec![1];
        p.add_take(host, Path::new("a.wav"), 1_000, 0, 0);
        p.add_chapter(5, "One");
        p.notes = "Notes".into();
        let file = std::env::temp_dir().join(format!("dawcast-show-{}.dawcast", std::process::id()));
        p.save(&file).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        let back = Project::load(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        assert_eq!(back, p);
        assert!(text.contains("\"version\": 5"), "older programs have to refuse it");
    }
}
