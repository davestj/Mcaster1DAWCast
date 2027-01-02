// SPDX-License-Identifier: GPL-3.0-or-later
//! What plugins are told. From Mcaster1Mcaster1DAWCast.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PluginFormat {
    Au,
    Vst3,
    /// One of our own effects, which runs inside the program.
    Mc1,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Meter {
    pub beats: u32,
    pub unit: u32,
}

impl Meter {
    /// Length of a bar in quarter notes.
    pub fn quarters(&self) -> f64 {
        self.beats as f64 * 4.0 / self.unit as f64
    }
}

impl Default for Meter {
    fn default() -> Self {
        Self { beats: 4, unit: 4 }
    }
}

/// Where the music is when a block begins.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moment {
    pub playing: bool,
    pub time: f64,
    pub tempo: f64,
    pub meter: Meter,
    /// Quarter notes since bar 1.
    pub quarters: f64,
    /// The same, where this bar began.
    pub bar: f64,
}

impl Default for Moment {
    fn default() -> Self {
        Self { playing: false, time: 0.0, tempo: 120.0, meter: Meter::default(), quarters: 0.0, bar: 0.0 }
    }
}

impl Moment {
    /// While playing, time passes.
    pub fn later(mut self, seconds: f64) -> Self {
        if self.playing {
            self.time += seconds;
            self.quarters += seconds * self.tempo / 60.0;
            self.bar += ((self.quarters - self.bar) / self.meter.quarters() + 1e-9).floor() * self.meter.quarters();
        }
        self
    }
}

/// A key going down or up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Strike {
    /// Sample frames after the beginning of the sound it belongs to.
    pub frame: u32,
    pub key: u8,
    /// From 1 to 127, or 0 when the key is let go.
    pub velocity: u8,
}

impl Strike {
    /// The pitch wheel, as MIDI has it, in 14 bits. The upper half is in `key`, above all real keys.
    pub fn wheel(frame: u32, bend: f32) -> Self {
        let v = ((bend * 8192.0).round() as i32 + 8192).clamp(0, 16383);
        Self { frame, key: 128 | (v >> 7) as u8, velocity: (v & 127) as u8 }
    }

    /// Where the wheel is, from -1 to 1, if this isn't a key.
    pub fn bend(&self) -> Option<f32> {
        let v = ((self.key as i32 & 127) << 7) | self.velocity as i32;
        (self.key >= 128).then(|| (v - 8192) as f32 / 8192.0)
    }
}

/// Something a plugin lets others turn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Parameter {
    /// The plugin's own number for it.
    pub id: u32,
    pub name: String,
    /// Where it stood when the plugin was loaded, from 0 to 1.
    pub start: f32,
}
