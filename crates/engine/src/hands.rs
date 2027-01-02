// SPDX-License-Identifier: GPL-3.0-or-later
//! Hearing what is played on a keyboard, with an output of its own that keeps very little ready.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::Result;
use dawcast_audio::{Keyboards, OutputSettings, Playback, Struck};
use dawcast_core::{Instrument, Moment, RATE, Sounding, Strike};
use dawcast_host::Remote;

use crate::resample::Resampler;
use crate::synth;

/// What the keys play.
pub enum Voice {
    Own(Instrument),
    /// Nobody else may use it meanwhile.
    Plugin(Arc<Remote>),
}

/// The notes of a built-in instrument while nobody knows yet when they end.
struct Live {
    instrument: Instrument,
    notes: Vec<Sounding>,
    at: u64,
    rate: u32,
}

impl Live {
    fn run(&mut self, keys: &[Struck], out: &mut [f32]) {
        let now = self.at as f64;
        for k in keys.iter().filter(|k| k.key < 128) {
            self.notes.iter_mut().filter(|n| n.key == k.key && n.to > now).for_each(|n| n.to = now);
            if k.velocity > 0 { self.notes.push(Sounding { from: now, to: f64::INFINITY, key: k.key, velocity: k.velocity }) }
        }
        out.fill(0.0);
        synth::play(self.instrument, &self.notes, self.at, self.rate, out);
        self.at += out.len() as u64 / 2;
        let (end, tail) = (self.at as f64, synth::tail(self.instrument) * f64::from(self.rate));
        self.notes.retain(|n| if self.instrument == Instrument::Drums { n.from + tail > end } else { n.to + tail > end });
    }
}

pub(crate) fn strikes(keys: &[Struck]) -> Vec<Strike> {
    keys.iter().map(|k| Strike { frame: 0, key: k.key, velocity: k.velocity }).collect()
}

/// Runs until dropped.
pub struct Hands {
    output: Playback,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Hands {
    pub fn start(keys: Keyboards, voice: Voice, settings: &OutputSettings, volume: f32) -> Result<Self> {
        if let Voice::Plugin(r) = &voice { r.prepare(f64::from(RATE))?; }
        let (output, mut feed) = Playback::open(volume, settings, true)?;
        let stop = Arc::new(AtomicBool::new(false));
        let (halt, device) = (stop.clone(), output.rate);
        let thread = std::thread::Builder::new().name("keys".into()).spawn(move || {
            dawcast_audio::hurry();
            let frames = feed.block.clamp(32, dawcast_host::MAX_BLOCK);
            let mut live = match &voice { Voice::Own(i) => Some(Live { instrument: *i, notes: Vec::new(), at: 0, rate: device }), Voice::Plugin(_) => None };
            let mut change = Resampler::new(RATE, device, 2);
            let room = if live.is_some() { frames } else { frames * device.div_ceil(RATE) as usize + 2 };
            while !halt.load(Relaxed) {
                if !feed.wants(room) {
                    std::thread::sleep(Duration::from_millis(1));
                    continue;
                }
                let struck = keys.take();
                let mut block = vec![0.0; frames * 2];
                match (&mut live, &voice) {
                    (Some(l), _) => l.run(&struck, &mut block),
                    (None, Voice::Plugin(r)) => {
                        if !r.play(&mut block, Moment::default(), &strikes(&struck)) { block.fill(0.0) }
                        if let Some(c) = &mut change {
                            let mut other = Vec::with_capacity(room * 2);
                            c.process(&block, &mut other);
                            block = other;
                        }
                    }
                    _ => {}
                }
                feed.push(block);
            }
        })?;
        output.play()?;
        Ok(Self { output, stop, thread: Some(thread) })
    }

    pub fn set_volume(&self, volume: f32) {
        self.output.set_gain(volume);
    }

    /// Level and peak of both sides, since last asked.
    pub fn levels(&self) -> [(f32, f32); 2] {
        self.output.levels()
    }

    /// From mixing to the ear, in milliseconds.
    pub fn delay(&self) -> f64 {
        self.output.delay_ms()
    }
}

impl Drop for Hands {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(t) = self.thread.take() { let _ = t.join(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_heard_while_they_are_down() {
        let key = |velocity| Struck { at: 0, key: 60, velocity, track: None };
        let mut l = Live { instrument: Instrument::Organ, notes: Vec::new(), at: 0, rate: 48_000 };
        let mut loud = |keys: &[Struck]| { let mut b = vec![0.0; 9_600]; l.run(keys, &mut b); b[4_800..].iter().fold(0.0f32, |m, v| m.max(v.abs())) };
        assert_eq!(loud(&[]), 0.0);
        assert!(loud(&[key(100)]) > 0.05 && loud(&[]) > 0.05);
        loud(&[key(0)]);
        assert!((0..5).map(|_| loud(&[])).last() == Some(0.0));
        assert!(l.notes.is_empty());
    }
}
