// SPDX-License-Identifier: GPL-3.0-or-later
//! From beats to frames and back, over all tempos of a song.

use serde::{Deserialize, Serialize};

use crate::{Project, Tempo};

/// Another tempo or another kind of bar from here on.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TempoChange {
    /// Counted from 0, so never the first one.
    pub bar: u32,
    pub tempo: Tempo,
}

/// A part of the song with one tempo.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stretch {
    pub bar: u32,
    /// Beats and frames before it.
    pub beat: f64,
    pub frame: f64,
    pub tempo: Tempo,
    /// Frames of a beat.
    pub long: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Times(Vec<Stretch>);

impl Times {
    pub fn all(&self) -> &[Stretch] {
        &self.0
    }

    fn last(&self, before: impl Fn(&Stretch) -> bool) -> &Stretch {
        let n = self.0.partition_point(before);
        &self.0[n.saturating_sub(1)]
    }

    /// What holds at a frame. A change holds from its first frame on, also when that was rounded down.
    pub fn at(&self, frame: f64) -> &Stretch {
        self.last(|s| s.frame <= frame + 0.5)
    }

    pub fn beat(&self, frame: f64) -> f64 {
        let s = self.at(frame);
        s.beat + (frame - s.frame) / s.long
    }

    pub fn frame(&self, beat: f64) -> f64 {
        let s = self.last(|s| s.beat <= beat + 1e-9);
        s.frame + (beat - s.beat) * s.long
    }

    /// The bar a frame is in, from 0, and the beat where that begins.
    pub fn bar(&self, frame: f64) -> (u32, f64) {
        let s = self.at(frame);
        let beats = f64::from(s.tempo.beats.max(1));
        let n = (((frame + 0.5 - s.frame) / s.long) / beats).floor().max(0.0);
        (s.bar + n as u32, s.beat + n * beats)
    }

    /// The beat where a bar begins.
    pub fn bar_start(&self, bar: u32) -> f64 {
        let s = self.last(|s| s.bar <= bar);
        s.beat + f64::from(bar.saturating_sub(s.bar)) * f64::from(s.tempo.beats.max(1))
    }
}

impl Project {
    pub fn times(&self) -> Times {
        let stretch = |bar, beat, frame, tempo: Tempo| Stretch { bar, beat, frame, tempo, long: tempo.beat(self.rate) };
        let mut all = vec![stretch(0, 0.0, 0.0, self.tempo)];
        for c in &self.tempos {
            let l = all[all.len() - 1];
            if c.bar <= l.bar { continue }
            let beats = f64::from(c.bar - l.bar) * f64::from(l.tempo.beats.max(1));
            all.push(stretch(c.bar, l.beat + beats, l.frame + beats * l.long, c.tempo));
        }
        Times(all)
    }

    /// The tempo at a place in the song.
    pub fn tempo_at(&self, frame: u64) -> Tempo {
        if self.tempos.is_empty() { self.tempo } else { self.times().at(frame as f64).tempo }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beats_and_frames_agree_across_changes() {
        let mut p = Project { tempo: Tempo { bpm: 120.0, beats: 4 }, ..Default::default() };
        p.tempos = vec![TempoChange { bar: 2, tempo: Tempo { bpm: 60.0, beats: 3 } }, TempoChange { bar: 4, tempo: Tempo { bpm: 90.7, beats: 4 } }];
        let t = p.times();
        // Two bars of two seconds, then two of three.
        assert_eq!(t.all().iter().map(|s| (s.beat, s.frame)).collect::<Vec<_>>(), [(0.0, 0.0), (8.0, 192_000.0), (14.0, 480_000.0)]);
        assert_eq!((t.frame(9.0), t.beat(240_000.0)), (240_000.0, 9.0));
        for n in 0..400 {
            let b = f64::from(n) * 0.37;
            assert!((t.beat(t.frame(b)) - b).abs() < 1e-9);
        }
        assert_eq!([0.0, 191_999.0, 192_000.0, 335_999.0, 336_000.0, 480_000.0].map(|f| t.bar(f)), [(0, 0.0), (1, 4.0), (2, 8.0), (2, 8.0), (3, 11.0), (4, 14.0)]);
        assert_eq!([1, 2, 3, 4, 5].map(|b| t.bar_start(b)), [4.0, 8.0, 11.0, 14.0, 18.0]);
        assert_eq!(p.tempo_at(200_000).beats, 3);
    }
}
