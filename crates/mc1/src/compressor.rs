// SPDX-License-Identifier: GPL-3.0-or-later
//! Gate, compressor and a limit, after `fx_compressor.h` of the first Mcaster1DAWCast. Different on purpose:
//! the knee has no step at the threshold, the gate opens and closes softly, and the limit turns down instead of cutting off.

use crate::{About, Effect, Kind, Param, Unit, db, gain, speed};

pub static ABOUT: About = About {
    id: "mc1.dynamics.compressor",
    name: "MC1 Compressor / Gate / Limiter",
    short: "Compressor",
    kind: Kind::Dynamics,
    keyed: None,
    about: "Evens out loud and quiet, and closes in pauses",
    params: &[
        Param { name: "Input Gain", unit: Unit::Db, low: -24.0, high: 24.0, normal: 0.0, about: "Level before everything else" },
        Param { name: "Threshold", unit: Unit::Db, low: -60.0, high: 0.0, normal: -18.0, about: "Above this level it turns down" },
        Param { name: "Ratio", unit: Unit::Ratio, low: 1.0, high: 20.0, normal: 4.0, about: "How much it turns down: at 4 : 1, 4 dB more come out as 1 dB more" },
        Param { name: "Attack", unit: Unit::Ms, low: 0.1, high: 100.0, normal: 10.0, about: "How fast it turns down" },
        Param { name: "Release", unit: Unit::Ms, low: 10.0, high: 1_000.0, normal: 200.0, about: "How fast it lets go" },
        Param { name: "Knee", unit: Unit::Db, low: 0.0, high: 12.0, normal: 6.0, about: "How gradually it begins around the threshold" },
        Param { name: "Makeup Gain", unit: Unit::Db, low: -12.0, high: 24.0, normal: 0.0, about: "Brings the level back up afterwards" },
        Param { name: "Gate Threshold", unit: Unit::Db, low: -80.0, high: 0.0, normal: -60.0, about: "Below this level it goes silent. All the way down it is off." },
        Param { name: "Limiter Ceiling", unit: Unit::Db, low: -6.0, high: 0.0, normal: -1.0, about: "Nothing comes out louder than this" },
    ],
    presets: &[
        ("Default", &[]),
        ("Gentle 2:1", &[(1, -30.0), (2, 2.0), (3, 20.0), (6, 2.0)]),
        ("Broadcast 4:1", &[(6, 4.0)]),
        ("Heavy Limiting", &[(1, -10.0), (2, 15.0), (3, 3.0), (4, 100.0), (5, 2.0), (6, 6.0), (8, -2.0)]),
    ],
    new: |rate| Box::new(Compressor { rate, v: [0.0; 9], level: 1.0, open: 1.0, hold: 0, limit: 1.0, most: 0.0, speeds: [0.0; 2], gains: [1.0; 3], ready: false }),
};

/// What it turns down at a level, in decibels; for the picture as well.
pub fn reduction(level: f32, threshold: f32, ratio: f32, knee: f32) -> f32 {
    let over = level - threshold;
    let share = 1.0 - 1.0 / ratio;
    if over * 2.0 >= knee { over.max(0.0) * share } else if over * 2.0 > -knee { (over + knee / 2.0).powi(2) / (2.0 * knee) * share } else { 0.0 }
}

struct Compressor {
    rate: f32,
    v: [f32; 9],
    /// How far the compressor and the gate let the sound through, and the limit.
    level: f32,
    open: f32,
    hold: u32,
    limit: f32,
    most: f32,
    speeds: [f32; 2],
    /// Input, makeup and ceiling as factors, which follow their knobs softly.
    gains: [f32; 3],
    ready: bool,
}

impl Effect for Compressor {
    fn set(&mut self, values: &[f32]) {
        if values.len() == self.v.len() && self.v != *values {
            self.v.copy_from_slice(values);
            self.speeds = [speed(self.v[3], self.rate), speed(self.v[4], self.rate)];
            if !self.ready {
                self.gains = [gain(self.v[0]), gain(self.v[6]), gain(self.v[8])];
            }
        }
    }

    fn process(&mut self, sound: &mut [f32]) {
        self.ready = true;
        let [input, threshold, ratio, _, _, knee, makeup, gate, ceiling] = self.v;
        let targets = [gain(input), gain(makeup), gain(ceiling)];
        let soft = speed(5.0, self.rate);
        let (opens, closes, lets_go) = (speed(0.5, self.rate), speed(40.0, self.rate), speed(60.0, self.rate));
        for f in sound.as_chunks_mut::<2>().0 {
            self.gains.iter_mut().zip(targets).for_each(|(g, t)| *g += (t - *g) * soft);
            let [input, makeup, ceiling] = self.gains;
            let now = db(f[0].abs().max(f[1].abs()) * input);
            // It stays open for 50 ms, so that a low note doesn't make it flutter, and closes 3 dB below.
            if gate <= -80.0 || now >= gate {
                self.hold = (self.rate * 0.05) as u32;
            } else if now >= gate - 3.0 && self.open > 0.5 {
                self.hold = self.hold.max(1);
            }
            let open = if self.hold > 0 { 1.0 } else { 0.0 };
            self.hold = self.hold.saturating_sub(1);
            self.open += (open - self.open) * if open > self.open { opens } else { closes };
            let down = reduction(now, threshold, ratio, knee);
            let target = gain(-down);
            self.level += (target - self.level) * self.speeds[usize::from(target >= self.level)];
            let all = input * self.level * self.open * makeup;
            let loudest = f[0].abs().max(f[1].abs()) * all;
            let allowed = if loudest > ceiling { ceiling / loudest } else { 1.0 };
            self.limit = if allowed < self.limit { allowed } else { self.limit + (allowed - self.limit) * lets_go };
            let all = all * self.limit.min(allowed);
            *f = [f[0] * all, f[1] * all];
            self.most = self.most.max(-db(self.level * self.limit));
        }
    }

    fn reset(&mut self) {
        (self.level, self.open, self.hold, self.limit, self.most, self.ready) = (1.0, 1.0, 0, 1.0, 0.0, false);
        self.gains = [gain(self.v[0]), gain(self.v[6]), gain(self.v[8])];
    }

    fn reduction(&mut self) -> f32 {
        std::mem::take(&mut self.most)
    }
}
