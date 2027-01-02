// SPDX-License-Identifier: GPL-3.0-or-later
//! Clips that follow the tempo and repeat, and sound at another pitch.

use crate::{Change, Clip, Edit, Mark, Project, Source, Tempo, edit::close};

/// Places of loops are kept to this part of a beat, so that changing the tempo back and forth moves nothing.
const PARTS: f64 = 3_840.0;
/// The most a pitch can be moved, in cents.
pub const FAR: i32 = 2_400;

impl Source {
    fn fit(&self) -> Option<(u64, u64, i32)> {
        match self.edits.last() {
            Some(Edit { length, change: Change::Fit { frames, cents, .. }, .. }) => Some((*length, *frames, *cents)),
            _ => None,
        }
    }

    /// How far its pitch was moved, in cents.
    pub fn cents(&self) -> i32 {
        self.fit().map_or(0, |f| f.2)
    }

    /// Of a sound that had `length` frames before.
    fn set_fit(&mut self, length: u64, frames: u64, cents: i32, round: bool) {
        if self.fit().is_some() { self.edits.pop(); }
        if frames != length || cents != 0 { self.edits.push(Edit { at: 0, length, change: Change::Fit { frames, cents, round } }) }
    }
}

impl Clip {
    /// Frames of one repetition, which seldom are a whole number.
    pub fn round(&self, tempo: &Tempo, rate: u32) -> Option<f64> {
        self.repeat.map(|b| f64::from(b.max(1)) * tempo.beat(rate))
    }

    /// Cuts off what isn't heard for good, as a loop begins with its first frame.
    fn cut(&mut self, all: u64) {
        let end = self.offset + self.length;
        for (at, length) in [(end, all.saturating_sub(end)), (0, self.offset)] {
            if length == 0 { continue }
            self.source.edits.push(Edit { at, length, change: Change::Delete });
            close(&mut self.marks, at, length);
        }
        self.offset = 0;
    }

    fn scale_marks(&mut self, by: f64) {
        let to = |v: u64| (v as f64 * by).round() as u64;
        self.marks.iter_mut().for_each(|m| *m = Mark { at: to(m.at), length: to(m.length), name: std::mem::take(&mut m.name) });
    }
}

impl Project {
    /// Makes a clip a loop of so many beats, or an ordinary clip again. `all` are the frames of its sound as it is now.
    pub fn set_loop(&mut self, clip: u64, all: u64, beats: Option<u32>) -> bool {
        let (tempo, rate) = (self.tempo, self.rate);
        let Some(c) = self.clip_mut(clip) else { return false };
        let cents = c.source.cents();
        let was = c.repeat;
        // Undone first, so that cutting counts in the sound itself.
        let length = if was.is_some() {
            c.source.fit().map_or(all, |f| f.0)
        } else {
            let plain = c.source.fit().map_or(all, |f| f.0);
            c.source.set_fit(plain, plain, 0, false);
            c.cut(plain);
            c.length
        };
        if length == 0 { return false }
        c.repeat = beats.map(|b| b.clamp(1, 1_024));
        let now = c.round(&tempo, rate);
        let frames = now.map_or(length, |r| r.round().max(1.0) as u64);
        let before = c.source.fit().map_or(length, |f| f.1);
        c.source.set_fit(length, frames, cents, now.is_some());
        c.scale_marks(frames as f64 / before as f64);
        // A loop keeps its place on the track; what begins or ends to be one is heard once.
        if was.is_none() || now.is_none() { (c.offset, c.length) = (0, frames) }
        c.fit_fades();
        true
    }

    /// Moves the pitch of a clip by so many cents; its length stays.
    pub fn set_pitch(&mut self, clip: u64, all: u64, cents: i32) -> bool {
        let Some(c) = self.clip_mut(clip) else { return false };
        let (length, frames, _) = c.source.fit().unwrap_or((all, all, 0));
        c.source.set_fit(length, frames, cents.clamp(-FAR, FAR), c.repeat.is_some());
        true
    }

    /// Loops stay on their beats; everything else stays where it is.
    pub fn set_tempo(&mut self, to: Tempo) {
        let to = Tempo { bpm: if to.bpm.is_finite() { to.bpm.clamp(*Tempo::RANGE.start(), *Tempo::RANGE.end()) } else { 120.0 }, beats: to.beats.clamp(1, 32) };
        let (old, new) = (self.tempo.beat(self.rate), to.beat(self.rate));
        self.tempo = to;
        if old == new { return }
        let rate = self.rate;
        let place = |v: u64| ((v as f64 / old * PARTS).round() / PARTS * new).round() as u64;
        for c in self.tracks.iter_mut().flat_map(|t| &mut t.clips).filter(|c| c.repeat.is_some()) {
            let end = place(c.end());
            (c.start, c.offset, c.fade_in, c.fade_out) = (place(c.start), place(c.offset), place(c.fade_in), place(c.fade_out));
            c.length = end.saturating_sub(c.start).max(1);
            c.fit_fades();
            let frames = c.round(&to, rate).unwrap_or_default().round().max(1.0) as u64;
            // A sound that fitted by chance has no entry yet.
            let (length, before, cents) = c.source.fit().unwrap_or(((f64::from(c.repeat.unwrap_or(1)) * old).round() as u64, (f64::from(c.repeat.unwrap_or(1)) * old).round() as u64, 0));
            c.source.set_fit(length, frames, cents, true);
            c.scale_marks(frames as f64 / before.max(1) as f64);
        }
    }

    /// The same clip once more, right behind itself.
    pub fn repeat_clip(&mut self, clip: u64) -> Option<u64> {
        let id = self.next;
        let t = self.tracks.iter_mut().find(|t| t.clips.iter().any(|c| c.id == clip))?;
        let n = t.clips.iter().position(|c| c.id == clip)?;
        let c = Clip { id, start: t.clips[n].end(), ..t.clips[n].clone() };
        t.clips.insert(n + 1, c);
        self.next += 1;
        Some(id)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn song() -> (Project, u64) {
        let mut p = Project::default();
        // Two bars at 100 beats a minute.
        let clip = p.add_file(Path::new("beat.wav"), 230_400, 0);
        (p, clip)
    }

    #[test]
    fn loops_follow_the_tempo_and_come_back_to_where_they_were() {
        let (mut p, clip) = song();
        assert!(p.set_loop(clip, 230_400, Some(8)));
        let c = p.clip_mut(clip).unwrap();
        assert_eq!((c.length, c.source.fit()), (192_000, Some((230_400, 192_000, 0))));
        // Two and a half times, from the second bar on.
        (c.start, c.length) = (96_000, 480_000);
        let before = p.clone();
        for bpm in [93.7, 171.3, 60.0, 127.0] { p.set_tempo(Tempo { bpm, beats: 4 }) }
        let beat = p.tempo.beat(48_000);
        let c = &p.tracks[0].clips[0];
        assert!((c.start as f64 - 4.0 * beat).abs() < 1.0 && (c.length as f64 - 20.0 * beat).abs() < 1.5);
        p.set_tempo(Tempo::default());
        assert_eq!(p, before);
        // At its own tempo nothing has to be changed.
        p.set_tempo(Tempo { bpm: 100.0, beats: 4 });
        assert!(p.tracks[0].clips[0].source.edits.is_empty());
        p.set_tempo(Tempo::default());
        assert_eq!(p, before);
    }

    #[test]
    fn a_part_becomes_a_loop_and_an_ordinary_clip_again() {
        let (mut p, clip) = song();
        let c = p.clip_mut(clip).unwrap();
        (c.offset, c.start, c.length) = (28_800, 1_000, 115_200);
        c.marks = vec![Mark { at: 57_600, length: 0, name: "x".into() }];
        p.set_pitch(clip, 230_400, -300);
        assert!(p.set_loop(clip, 230_400, Some(4)));
        let c = p.clip_mut(clip).unwrap();
        assert_eq!((c.offset, c.start, c.length, c.source.cents()), (0, 1_000, 96_000, -300));
        assert_eq!(c.marks[0].at, 24_000);
        assert!(p.set_loop(clip, 96_000, None));
        let c = p.clip_mut(clip).unwrap();
        assert_eq!((c.length, c.repeat, c.marks[0].at), (115_200, None, 28_800));
        assert_eq!(c.source.edits.last().unwrap().change, Change::Fit { frames: 115_200, cents: -300, round: false });
        let again = p.repeat_clip(clip).unwrap();
        assert_eq!(p.clip_mut(again).unwrap().start, 116_200);
    }
}
