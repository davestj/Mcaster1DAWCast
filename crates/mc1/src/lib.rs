// SPDX-License-Identifier: GPL-3.0-or-later
//! Our own effects. They know nothing about the program around them, so they can become plugins of their own.
//! Ids are kept in projects: they never change and never contain the name of another maker.

mod compressor;
mod equalizer;
mod limiter;

pub use compressor::reduction;
pub use equalizer::response;

/// An effect for stereo sound. It never allocates, locks or panics while processing.
pub trait Effect: Send {
    /// One value for each of its `Param`s, in their units. Cheap when nothing changed.
    fn set(&mut self, values: &[f32]);
    /// Left and right in turns.
    fn process(&mut self, sound: &mut [f32]);
    /// Forgets all sound so far.
    fn reset(&mut self);
    /// Frames by which the sound comes out later. Never changes.
    fn latency(&self) -> usize {
        0
    }
    /// The most it turned down since last asked, in decibels.
    fn reduction(&mut self) -> f32 {
        0.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Unit {
    Db,
    Hz,
    Ms,
    Ratio,
    Plain,
}

impl Unit {
    pub fn show(self, v: f32) -> String {
        match self {
            Self::Db => format!("{v:+.1} dB"),
            Self::Hz if v >= 1_000.0 => format!("{:.2} kHz", v / 1_000.0),
            Self::Hz => format!("{v:.0} Hz"),
            Self::Ms if v < 10.0 => format!("{v:.1} ms"),
            Self::Ms => format!("{v:.0} ms"),
            Self::Ratio => format!("{v:.1} : 1"),
            Self::Plain => format!("{v:.2}"),
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct Param {
    pub name: &'static str,
    pub unit: Unit,
    pub low: f32,
    pub high: f32,
    pub normal: f32,
    pub about: &'static str,
}

impl Param {
    /// Ranges over several powers are turned in equal ratios.
    fn even(&self) -> bool {
        self.low <= 0.0 || self.high / self.low < 15.0
    }

    /// The position of a knob, from 0 to 1, and back.
    pub fn place(&self, v: f32) -> f32 {
        let v = v.clamp(self.low, self.high);
        if self.even() { (v - self.low) / (self.high - self.low) } else { (v / self.low).ln() / (self.high / self.low).ln() }
    }

    pub fn value(&self, place: f32) -> f32 {
        let p = place.clamp(0.0, 1.0);
        if self.even() { self.low + p * (self.high - self.low) } else { self.low * (self.high / self.low).powf(p) }
    }
}

pub struct About {
    pub id: &'static str,
    pub name: &'static str,
    /// For places with little room.
    pub short: &'static str,
    pub about: &'static str,
    pub params: &'static [Param],
    /// Names with the values that differ from normal.
    pub presets: &'static [(&'static str, &'static [(usize, f32)])],
    pub new: fn(rate: f32) -> Box<dyn Effect>,
}

pub static ALL: [&About; 3] = [&equalizer::ABOUT, &compressor::ABOUT, &limiter::ABOUT];

pub fn find(id: &str) -> Option<&'static About> {
    ALL.into_iter().find(|a| a.id == id)
}

impl About {
    /// All values, with the normal one where there is none or nonsense.
    pub fn complete(&self, values: &[f32]) -> Vec<f32> {
        self.params.iter().enumerate().map(|(i, p)| values.get(i).filter(|v| v.is_finite()).map_or(p.normal, |v| v.clamp(p.low, p.high))).collect()
    }

    pub fn preset(&self, n: usize) -> Vec<f32> {
        let mut all = self.complete(&[]);
        for (i, v) in self.presets.get(n).map_or(&[][..], |p| p.1) {
            if let Some(there) = all.get_mut(*i) {
                *there = *v;
            }
        }
        all
    }
}

fn gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

fn db(level: f32) -> f32 {
    20.0 * level.max(1e-9).log10()
}

/// The share of the way to go in each frame, to get most of it done in so many milliseconds.
fn speed(ms: f32, rate: f32) -> f32 {
    1.0 - (-1.0 / (ms * 0.001 * rate).max(1e-3)).exp()
}
