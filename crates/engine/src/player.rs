// SPDX-License-Identifier: GPL-3.0-or-later

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::{Relaxed, SeqCst}};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::Result;
use dawcast_audio::{Keyboards, OutputSettings, Playback};
use dawcast_core::{Project, Stretch};

use crate::resample::Resampler;
use crate::{BLOCK, Desk, Meters, Rack, Sounds};

/// The metronome, for the ear only: it is never in a file.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Beat {
    /// Bars that are only counted before the sound begins.
    pub count: u32,
    /// Clicks go on while it plays.
    pub clicks: bool,
}

/// A click at this place in the song, counted from its first beat; before that it is negative.
fn click(s: &Stretch, rate: u32, place: i64) -> f32 {
    let (beat, place) = (s.long, place as f64 - s.frame);
    // A beat may begin a little before its frame.
    let n = ((place + 0.5) / beat).floor();
    let t = (place - n * beat).max(0.0) as f32 / rate as f32;
    if t > 0.05 { return 0.0 }
    let high = (n as i64).rem_euclid(i64::from(s.tempo.beats.max(1))) == 0;
    let hertz = if high { 1_760.0 } else { 1_174.0 };
    (t * hertz * std::f32::consts::TAU).sin() * (-t * 110.0).exp() * (t * 2_000.0).min(1.0) * if high { 0.4 } else { 0.28 }
}

/// Plays from a place until it is dropped. Mixing has a thread of its own; the device only takes finished sound.
pub struct Player {
    output: Playback,
    project: Arc<Mutex<Arc<Project>>>,
    stop: Arc<AtomicBool>,
    problem: Arc<Mutex<Option<String>>>,
    thread: Option<JoinHandle<()>>,
    from: u64,
    /// Frames of counting before it.
    count: u64,
    clicks: Arc<AtomicBool>,
    /// The first frame that isn't mixed yet.
    ahead: Arc<AtomicU64>,
    late: u64,
    rate: u32,
    meters: Arc<Meters>,
}

impl Player {
    /// All plugins in the rack have to be ready. `volume` is for the ear only: meters don't see it.
    #[allow(clippy::too_many_arguments)]
    pub fn start(p: &Project, sounds: Sounds, rack: Rack, from: u64, settings: &OutputSettings, volume: f32, beat: Beat, keys: Option<(u64, Keyboards)>) -> Result<Self> {
        // Someone who plays along hears it at once.
        let quick = keys.is_some();
        let mut desk = Desk::new(p, &rack)?.with_keys(keys);
        let (late, meters) = (desk.late(), desk.meters());
        let (output, mut feed) = Playback::open(volume, settings, quick)?;
        let project = Arc::new(Mutex::new(Arc::new(p.clone())));
        let (stop, problem) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(None)));
        let (ours, halt, trouble) = (project.clone(), stop.clone(), problem.clone());
        let ahead = Arc::new(AtomicU64::new(from));
        let (rate, device, next) = (p.rate, output.rate, ahead.clone());
        let count = (p.tempo_at(from).bar(rate) * f64::from(beat.count)).round() as u64;
        let clicks = Arc::new(AtomicBool::new(beat.clicks));
        let on = clicks.clone();
        let thread = std::thread::Builder::new().name("mixing".into()).spawn(move || {
            let mut change = Resampler::new(rate, device, 2);
            let most = if quick { feed.block.clamp(32, BLOCK) } else { BLOCK };
            let room = most * (device.div_ceil(rate) as usize) + 2;
            // Counting comes before the place where it begins.
            let mut at = from as i64 - count as i64;
            while !halt.load(Relaxed) {
                if !feed.wants(room) {
                    std::thread::sleep(Duration::from_millis(2));
                    continue;
                }
                let frames = if at < from as i64 { (from as i64 - at).min(most as i64) as usize } else { most };
                next.store((at + frames as i64).max(from as i64) as u64, SeqCst);
                let p = ours.lock().unwrap_or_else(PoisonError::into_inner).clone();
                let mut block = vec![0.0; frames * 2];
                // A plugin that fails is passed by, so the music goes on.
                if at >= from as i64 && let Err(e) = desk.run(&p, &sounds, at as u64, &mut block) {
                    trouble.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert(e.to_string());
                }
                // The sound comes out later than its place says, and so do the clicks.
                let (all, times) = (on.load(Relaxed), p.times());
                let begin = times.at(from as f64);
                for (i, f) in block.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                    let place = at + i as i64 - late as i64;
                    if all || place < from as i64 && count > 0 {
                        let c = click(if place < from as i64 { begin } else { times.at(place as f64) }, rate, place);
                        f.iter_mut().for_each(|f| *f += c);
                    }
                }
                at += frames as i64;
                if let Some(c) = &mut change {
                    let mut other = Vec::with_capacity(room * 2);
                    c.process(&block, &mut other);
                    block = other;
                }
                feed.push(block);
            }
        })?;
        output.play()?;
        Ok(Self { output, project, stop, problem, thread: Some(thread), from, count, clicks, ahead, late, rate, meters })
    }

    /// Faders, mutes and moved clips, heard after what is already on its way.
    pub fn change(&self, p: &Project) {
        *self.project.lock().unwrap_or_else(PoisonError::into_inner) = Arc::new(p.clone());
    }

    /// Turns the metronome on or off while it plays.
    pub fn set_clicks(&self, on: bool) {
        self.clicks.store(on, Relaxed);
    }

    /// The beat that is being counted before the start, from 1, and how many there are.
    pub fn counting(&self, p: &Project) -> Option<(u32, u32)> {
        let played = self.output.position()?.max(0.0) * f64::from(self.rate);
        let beat = p.tempo_at(self.from).beat(self.rate);
        let all = (self.count as f64 / beat).round() as u32;
        (played < self.count as f64).then(|| ((played / beat) as u32 + 1, all))
    }

    /// The frame being heard right now.
    pub fn position(&self) -> u64 {
        let played = self.output.position().unwrap_or(0.0).max(0.0) * f64::from(self.rate);
        self.from + (played as u64).saturating_sub(self.late + self.count)
    }

    /// From here on, what is put into the project now is heard in full. That is a little after what is heard right now.
    pub fn ahead(&self) -> u64 {
        // One block to spare, as the next one may begin before the change is there.
        self.ahead.load(SeqCst) + BLOCK as u64
    }

    /// The place that is heard at a moment on the clock of recordings. Unknown until sound has started.
    pub fn place_at(&self, nanos: i64) -> Option<i64> {
        let seconds = (nanos - self.output.started()?) as f64 / 1e9;
        Some(self.from as i64 - (self.late + self.count) as i64 + (seconds * f64::from(self.rate)).round() as i64)
    }

    /// Level and peak of both sides, since last asked.
    pub fn levels(&self) -> [(f32, f32); 2] {
        self.output.levels()
    }

    /// Those of tracks, buses and our own effects. A little ahead of what is heard.
    pub fn meters(&self) -> &Meters {
        &self.meters
    }

    pub fn gaps(&self) -> u64 {
        self.output.underrun_frames()
    }

    pub fn problem(&self) -> Option<String> {
        self.problem.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

    pub fn dead(&self) -> bool {
        self.output.dead()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicks_are_on_the_beat_with_an_accent_on_one() {
        let mut p = Project::default();
        p.tempo = dawcast_core::Tempo { bpm: 90.0, beats: 3 };
        let t = p.times().all()[0];
        let sound: Vec<f32> = (-96_000..192_000).map(|n| click(&t, 48_000, n)).collect();
        let loud = |n: i64| sound[(n + 96_000) as usize..][..480].iter().fold(0.0f32, |m, v| m.max(v.abs()));
        for beat in -3i64..6 {
            let at = beat * 32_000;
            let want = if beat.rem_euclid(3) == 0 { 0.2..0.4 } else { 0.14..0.28 };
            assert!(want.contains(&loud(at)), "{beat}: {}", loud(at));
            assert!(loud(at + 16_000) == 0.0);
        }
    }
}
