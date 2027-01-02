// SPDX-License-Identifier: GPL-3.0-or-later
//! Clips that hold notes instead of a file. Such a clip is a loop: its pattern follows the tempo and can repeat.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{Clip, Insert, PluginFormat, Project, Times, Track};

/// Times are in beats from the beginning of the pattern.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub at: f64,
    pub length: f64,
    /// 60 is middle C.
    pub key: u8,
    /// From 1 to 127.
    pub velocity: u8,
}

/// The built-in instruments.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Instrument {
    #[default]
    ElectricPiano,
    Organ,
    Bass,
    Lead,
    Pad,
    Bells,
    Drums,
}

impl Instrument {
    pub const ALL: [Self; 7] = [Self::ElectricPiano, Self::Organ, Self::Bass, Self::Lead, Self::Pad, Self::Bells, Self::Drums];

    pub fn name(self) -> &'static str {
        match self {
            Self::ElectricPiano => "Electric piano",
            Self::Organ => "Organ",
            Self::Bass => "Bass",
            Self::Lead => "Lead",
            Self::Pad => "Pad",
            Self::Bells => "Bells",
            Self::Drums => "Drums",
        }
    }
}

/// A note as it is played, in frames of the song.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sounding {
    pub from: f64,
    pub to: f64,
    pub key: u8,
    pub velocity: u8,
}

/// Seconds in which the last notes may fade away.
const RING: u64 = 2;
/// The shortest note, in beats.
pub const SHORT: f64 = 1.0 / 64.0;

impl Clip {
    /// The beat of the song where the first round of a pattern began, which may be before the clip and even the song.
    fn zero(&self, times: &Times) -> f64 {
        let start = self.start as f64;
        times.beat(start) - self.offset as f64 / times.at(start).long
    }

    /// The notes that sound between two frames, in order. A note whose beginning is cut off isn't played.
    pub fn sounding(&self, times: &Times, from: f64, to: f64) -> Vec<Sounding> {
        let (Some(notes), Some(beats)) = (&self.notes, self.repeat.map(f64::from)) else { return Vec::new() };
        let (start, end) = (self.start as f64, self.end() as f64);
        if from >= end || to <= start || notes.is_empty() { return Vec::new() }
        let (zero, longest) = (self.zero(times), notes.iter().fold(0.0, |m: f64, n| m.max(n.length)));
        let first = ((times.beat(from.max(start)) - zero - longest) / beats).floor().max(0.0) as u64;
        let last = ((times.beat(to.min(end)) - zero) / beats).ceil().max(0.0) as u64;
        let mut all = Vec::new();
        for round in first..=last {
            for n in notes.iter().filter(|n| n.at < beats - 1e-9) {
                let at = zero + round as f64 * beats + n.at;
                let on = times.frame(at);
                if on < start - 1.0 || on >= end - 0.5 { continue }
                let s = Sounding { from: on.max(start), to: times.frame(at + n.length).min(end), key: n.key, velocity: n.velocity };
                if s.from < to && s.to > from { all.push(s) }
            }
        }
        all.sort_by(|a, b| a.from.total_cmp(&b.from).then(a.key.cmp(&b.key)));
        all
    }

    /// Where in its pattern a clip is at a frame of the song, in beats.
    pub fn beat_in(&self, times: &Times, frame: f64) -> f64 {
        (times.beat(frame) - self.zero(times)).rem_euclid(f64::from(self.repeat.unwrap_or(1).max(1)))
    }

    /// The frame of a beat of the pattern, in the round that is playing at `near`.
    pub fn frame_of(&self, times: &Times, beat: f64, near: f64) -> f64 {
        let (zero, beats) = (self.zero(times), f64::from(self.repeat.unwrap_or(1).max(1)));
        let round = ((times.beat(near.clamp(self.start as f64, self.end() as f64 - 1.0)) - zero) / beats).floor();
        times.frame(zero + round * beats + beat)
    }
}

impl Track {
    /// All of its notes between two frames.
    pub fn sounding(&self, times: &Times, from: f64, to: f64) -> Vec<Sounding> {
        self.clips.iter().flat_map(|c| c.sounding(times, from, to)).collect()
    }
}

impl Project {
    /// A track for notes.
    pub fn add_instrument(&mut self, instrument: Instrument) -> u64 {
        let id = self.id();
        let name = (1..).map(|n| if n == 1 { instrument.name().into() } else { format!("{} {n}", instrument.name()) }).find(|n: &String| self.tracks.iter().all(|t| t.name != *n)).unwrap_or_default();
        self.tracks.push(Track { instrument: Some(instrument), ..Track::new(id, name) });
        id
    }

    /// Plays the notes of a track with a plugin. `None` takes the built-in instrument again.
    pub fn set_player(&mut self, track: u64, plugin: Option<(PluginFormat, &str, &str)>) -> Option<u64> {
        let id = plugin.map(|_| self.id());
        let t = self.tracks.iter_mut().find(|t| t.id == track && t.instrument.is_some())?;
        t.player = plugin.zip(id).map(|((format, plugin, name), id)| Insert { id, format, plugin: plugin.into(), name: name.into(), bypass: false, key: None, instrument: true, state: String::new() });
        self.tidy();
        id
    }

    /// A pattern of so many beats on a track for notes.
    pub fn add_notes(&mut self, track: u64, start: u64, beats: u32, notes: Vec<Note>) -> Option<u64> {
        let (id, times, beats) = (self.id(), self.times(), beats.clamp(1, 4_096));
        let t = self.tracks.iter_mut().find(|t| t.id == track && t.instrument.is_some())?;
        let end = times.frame(times.beat(start as f64) + f64::from(beats)).round() as u64;
        t.clips.push(Clip { id, source: Path::new("").into(), offset: 0, length: end.saturating_sub(start).max(1), start, fade_in: 0, fade_out: 0, marks: Vec::new(), repeat: Some(beats), notes: Some(notes) });
        Some(id)
    }

    /// How long a pattern is before it repeats. A clip that played it just once still does.
    pub fn set_pattern(&mut self, clip: u64, beats: u32) {
        let times = self.times();
        let Some(c) = self.clip_mut(clip).filter(|c| c.notes.is_some()) else { return };
        let (beats, from) = (beats.clamp(1, 4_096), times.beat(c.start as f64));
        let once = |beats: u32| (times.frame(from + f64::from(beats)).round() as u64).saturating_sub(c.start).max(1);
        if c.offset == 0 && c.length.abs_diff(once(c.repeat.unwrap_or(1))) < 3 { c.length = once(beats) }
        c.repeat = Some(beats);
    }

    /// Notes that were played along. Inside a clip they join its pattern, in whatever round they were played; elsewhere
    /// they get a clip of whole bars. Gives the clips, and which of their notes are new.
    pub fn record_notes(&mut self, track: u64, played: &[Sounding]) -> Vec<(u64, Vec<usize>)> {
        let times = self.times();
        let Some(t) = self.tracks.iter().position(|t| t.id == track && t.instrument.is_some()) else { return Vec::new() };
        let mut played = played.to_vec();
        played.sort_by(|a, b| a.from.total_cmp(&b.from));
        let mut found: Vec<(u64, Vec<usize>)> = Vec::new();
        // What is between two clips, with the ends of that room.
        let mut rest: Vec<(u64, u64, Vec<Sounding>)> = Vec::new();
        for s in played {
            // A key struck a little early belongs to what begins then.
            let early = times.at(s.from).long / 4.0;
            let clips = &mut self.tracks[t].clips;
            let covers = |c: &Clip, at: f64| (c.start as f64) <= at && at < c.end() as f64;
            let next = clips.iter().map(|c| c.start).filter(|b| *b as f64 > s.from).min();
            let at = next.map(|n| n as f64).filter(|n| n - s.from < early && !clips.iter().any(|c| covers(c, s.from))).unwrap_or(s.from);
            let before = clips.iter().map(Clip::end).filter(|e| *e as f64 <= at).max().unwrap_or(0);
            if let Some(c) = clips.iter_mut().find(|c| covers(c, at) && c.notes.is_some()) {
                let length = (times.beat(s.to) - times.beat(s.from)).clamp(SHORT, f64::from(c.repeat.unwrap_or(1)));
                let note = Note { at: c.beat_in(&times, at), length, key: s.key, velocity: s.velocity };
                let (id, notes) = (c.id, c.notes.get_or_insert_default());
                notes.push(note);
                let n = notes.len() - 1;
                match found.iter_mut().find(|f| f.0 == id) {
                    Some(f) => f.1.push(n),
                    None => found.push((id, vec![n])),
                }
                continue;
            }
            match rest.iter_mut().find(|r| r.0 == before) {
                Some(r) => r.2.push(s),
                None => rest.push((before, next.unwrap_or(u64::MAX), vec![s])),
            }
        }
        for (before, after, played) in rest {
            let early = times.at(played[0].from).long / 4.0;
            let start = times.bar(played[0].from + early).1.max(times.beat(before as f64));
            let last = played.iter().map(|s| times.beat(s.to)).fold(0.0, f64::max) - 0.25;
            let bar = f64::from(times.at(times.frame(start)).tempo.beats.max(1));
            let beats = (((last - start) / bar).ceil().max(1.0) * bar) as u32;
            let notes: Vec<Note> = played.iter().map(|s| Note { at: (times.beat(s.from) - start).max(0.0), length: (times.beat(s.to) - times.beat(s.from)).max(SHORT), key: s.key, velocity: s.velocity }).collect();
            let all = (0..notes.len()).collect();
            let from = times.frame(start).round() as u64;
            if let Some(id) = self.add_notes(track, from, beats, notes) {
                if let Some(c) = self.clip_mut(id) { c.length = c.length.min(after.saturating_sub(from).max(1)) }
                found.push((id, all));
            }
        }
        found
    }

    /// The end, with the time that the last notes need to fade away.
    pub fn finish(&self) -> u64 {
        let length = self.length();
        let notes = self.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.notes.as_ref().is_some_and(|n| !n.is_empty()));
        notes.map(|c| c.end() + RING * u64::from(self.rate)).max().unwrap_or(0).max(length)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Tempo, TempoChange};

    fn song() -> (Project, u64, u64) {
        let mut p = Project::default();
        let t = p.add_instrument(Instrument::ElectricPiano);
        let note = |at, key| Note { at, length: 1.0, key, velocity: 100 };
        let id = p.add_notes(t, 0, 4, vec![note(3.0, 64), note(0.0, 60)]).unwrap();
        (p, t, id)
    }

    fn heard(p: &Project) -> String {
        let all: Vec<_> = p.tracks[0].sounding(&p.times(), 0.0, f64::MAX).iter().map(|s| format!("{}:{:.2}-{:.2}", s.key, s.from / 48_000.0, s.to / 48_000.0)).collect();
        all.join(" ")
    }

    #[test]
    fn notes_repeat_and_follow_the_tempo() {
        let (mut p, _, id) = song();
        assert_eq!(heard(&p), "60:0.00-0.50 64:1.50-2.00");
        p.clip_mut(id).unwrap().trim_end(182_400, u64::MAX);
        assert_eq!(heard(&p), "60:0.00-0.50 64:1.50-2.00 60:2.00-2.50 64:3.50-3.80");
        p.set_tempo(Tempo { bpm: 60.0, beats: 4 });
        assert_eq!(heard(&p), "60:0.00-1.00 64:3.00-4.00 60:4.00-5.00 64:7.00-7.60");
        assert!(p.split(id, 168_000));
        assert_eq!(heard(&p), "60:0.00-1.00 64:3.00-3.50 60:4.00-5.00 64:7.00-7.60", "a note that is cut isn't struck again");
        // A part of it is the same as that part of everything.
        let (t, times) = (&p.tracks[0], p.times());
        assert_eq!(t.sounding(&times, 200_000.0, 200_100.0), t.sounding(&times, 0.0, f64::MAX)[2..3]);
        p.tempos = vec![TempoChange { bar: 1, tempo: Tempo { bpm: 120.0, beats: 4 } }];
        assert_eq!(heard(&p), "60:0.00-1.00 64:3.00-3.50 60:4.00-4.50 64:5.50-6.00 60:6.00-6.50 64:7.50-7.60", "faster from the second bar on");
    }

    #[test]
    fn played_notes_join_patterns_or_get_new_clips() {
        let (mut p, t, id) = song();
        p.clip_mut(id).unwrap().trim_end(192_000, u64::MAX);
        let play = |from: f64, to: f64, key| Sounding { from: from * 48_000.0, to: to * 48_000.0, key, velocity: 80 };
        // In the second round; just before a bar after the clip; far away, over two bars.
        let new = p.record_notes(t, &[play(9.0, 10.4, 72), play(2.5, 3.0, 67), play(5.98, 6.5, 71), play(6.75, 7.0, 74)]);
        assert_eq!((new.len(), &new[0]), (2, &(id, vec![2])));
        let n = p.clip_mut(id).unwrap().notes.as_ref().unwrap()[2];
        assert!((n.at - 1.0).abs() < 1e-6 && (n.length - 1.0).abs() < 1e-6, "{n:?}");
        let c = p.clip_mut(new[1].0).unwrap().clone();
        assert_eq!((c.start, c.end(), c.notes.unwrap().len()), (288_000, 576_000, 3));
        // Just ahead of a clip: its first beat. Between two clips: no longer than there is room.
        let new = p.record_notes(t, &[play(5.95, 6.2, 60), play(4.5, 5.0, 61)]);
        let first = p.clip_mut(new.iter().find(|n| n.0 == c.id).unwrap().0).unwrap().notes.clone().unwrap();
        assert_eq!(first[3].at, 0.0);
        let c = p.clip_mut(new.iter().find(|n| n.0 != c.id).unwrap().0).unwrap();
        assert_eq!((c.start, c.end()), (192_000, 288_000));
    }

    #[test]
    fn tracks_for_notes_are_kept_and_patterns_change() {
        let (mut p, t, id) = song();
        p.set_pattern(id, 8);
        assert_eq!(p.length(), 192_000);
        assert_eq!(p.finish(), 288_000);
        let player = p.set_player(t, Some((PluginFormat::Au, "aumu:dls :appl", "DLS"))).unwrap();
        assert!(p.inserts().any(|i| i.id == player && i.instrument));
        let file = std::env::temp_dir().join(format!("dawcast-notes-{}.dawcast", std::process::id()));
        p.save(&file).unwrap();
        let again = Project::load(&file).unwrap();
        std::fs::remove_file(file).unwrap();
        assert_eq!(again.tracks, p.tracks);
        p.remove_plugin(player);
        assert!(p.tracks[0].player.is_none());
        p.remove_clip(id);
        assert_eq!((p.tracks.len(), p.finish()), (1, 0));
        p.remove_track(t);
        assert!(p.tracks.is_empty());
    }
}
