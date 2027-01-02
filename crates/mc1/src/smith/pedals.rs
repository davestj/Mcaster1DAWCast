// SPDX-License-Identifier: GPL-3.0-or-later
//! Pedals, one side of the sound each, in volts as they come from a guitar.

use std::f32::consts::{PI, TAU};

use crate::kit::{Filter, Shape};
use crate::{db, gain, speed};

pub struct Pedal {
    pub name: &'static str,
    /// What its three knobs do. Empty where it has fewer.
    pub knobs: [&'static str; 3],
    pub about: &'static str,
}

const fn pedal(name: &'static str, knobs: [&'static str; 3], about: &'static str) -> Pedal {
    Pedal { name, knobs, about }
}

pub const ALL: [Pedal; 15] = [
    pedal("Empty", ["", "", ""], "Nothing here"),
    pedal("Tuner", ["", "", ""], "Shows the note and keeps quiet while it is on"),
    pedal("Gate", ["Opens", "Closes", "Range"], "Silence between the notes"),
    pedal("Compressor", ["Sustain", "Attack", "Level"], "Notes stay longer and equally loud"),
    pedal("Boost", ["Boost", "Tight", "Bright"], "Drives the amp harder"),
    pedal("Overdrive", ["Drive", "Tone", "Level"], "Soft and singing, and the playing still shows"),
    pedal("Distortion", ["Drive", "Tone", "Level"], "Hard and even, for riffs"),
    pedal("Fuzz", ["Fuzz", "Tone", "Level"], "Thick and wild, as in the sixties"),
    pedal("Wah", ["Place", "Follows", "Sharp"], "A filter that talks. It can follow how hard you play"),
    pedal("Chorus", ["Rate", "Depth", "Mix"], "As if two guitars played"),
    pedal("Phaser", ["Rate", "Depth", "Feedback"], "A slow swirl"),
    pedal("Tremolo", ["Rate", "Depth", "Shape"], "The volume goes up and down"),
    pedal("Delay", ["Time", "Repeats", "Mix"], "Echoes that get darker"),
    pedal("Reverb", ["Length", "Tone", "Mix"], "A spring tank"),
    pedal("Octave", ["Below", "Above", "Dry"], "One octave lower and higher, for single notes"),
];

pub const NAMES: [&str; 15] = {
    let mut n = [""; 15];
    let mut i = 0;
    while i < 15 { n[i] = ALL[i].name; i += 1; }
    n
};

/// A bend in the sound whose overtones don't fold back: the mean of it between two frames.
#[derive(Default, Clone, Copy)]
struct Bend {
    last: f64,
}

impl Bend {
    fn run(&mut self, x: f64, f: fn(f64) -> f64, sum: fn(f64) -> f64) -> f64 {
        let way = x - self.last;
        let y = if way.abs() < 1e-5 { f(0.5 * (x + self.last)) } else { (sum(x) - sum(self.last)) / way };
        self.last = x;
        y
    }
    fn soft(&mut self, x: f64) -> f64 {
        self.run(x, f64::tanh, |x| x.abs() + (-2.0 * x.abs()).exp().ln_1p() - std::f64::consts::LN_2)
    }
    fn hard(&mut self, x: f64) -> f64 {
        self.run(x, |x| x.clamp(-1.0, 1.0), |x| if x.abs() < 1.0 { 0.5 * x * x } else { x.abs() - 0.5 })
    }
}

/// A delay of up to a second and a bit, read between its frames.
struct Tape {
    all: Vec<f32>,
    at: usize,
}

impl Tape {
    fn new(frames: usize) -> Self {
        Self { all: vec![0.0; frames.max(4)], at: 0 }
    }
    fn push(&mut self, x: f32) {
        self.at = (self.at + 1) % self.all.len();
        self.all[self.at] = x;
    }
    /// `back` of 0 is the last one.
    fn get(&self, back: f32) -> f32 {
        let (n, back) = (self.all.len(), back.clamp(0.0, self.all.len() as f32 - 2.0));
        let (whole, part) = (back as usize, back.fract());
        let (a, b) = (self.all[(self.at + n - whole) % n], self.all[(self.at + n - whole - 1) % n]);
        a + (b - a) * part
    }
}

pub struct Unit {
    rate: f32,
    kind: usize,
    knobs: [f32; 3],
    /// How much of it is heard, which changes slowly enough not to click.
    wet: f32,
    bends: [Bend; 2],
    filters: [Filter; 4],
    tape: Tape,
    springs: [Tape; 4],
    low: [f32; 6],
    level: f32,
    phase: f32,
    time: f32,
    flip: f32,
    above: bool,
    count: usize,
}

impl Unit {
    pub fn new(rate: f32) -> Self {
        let ms = |ms: f32| Tape::new((ms * rate / 1_000.0) as usize);
        Self {
            rate, kind: 0, knobs: [0.5; 3], wet: 0.0, bends: Default::default(), filters: Default::default(), tape: ms(1_100.0),
            springs: [ms(37.3), ms(43.7), ms(53.1), ms(61.9)], low: [0.0; 6], level: 0.0, phase: 0.0, time: 0.4, flip: 1.0, above: false, count: 0,
        }
    }

    pub fn clear(&mut self) {
        self.bends = Default::default();
        self.filters.iter_mut().for_each(Filter::clear);
        self.tape.all.fill(0.0);
        self.springs.iter_mut().for_each(|s| s.all.fill(0.0));
        (self.low, self.level, self.phase, self.flip, self.above) = ([0.0; 6], 0.0, 0.0, 1.0, false);
        self.time = 0.04 * 25f32.powf(self.knobs[0]);
        // At the beginning it is on or off at once.
        (self.count, self.wet) = (0, f32::NAN);
    }

    /// `knobs` go from 0 to 1.
    pub fn set(&mut self, kind: usize, knobs: [f32; 3]) {
        if kind != self.kind {
            (self.kind, self.knobs) = (kind.min(ALL.len() - 1), knobs);
            // Cleared bit by bit would be heard, and all at once takes no longer than a few frames of sound.
            self.clear();
            self.wet = 0.0;
        } else if knobs == self.knobs {
            return;
        }
        self.knobs = knobs;
        let ([_, b, c], rate, f) = (knobs, self.rate, &mut self.filters);
        match self.kind {
            4 => {
                f[0].bend(Shape::HighPass, 0.0, 20.0 + b * b * 380.0, 0.7, rate);
                f[1].bend(Shape::HighShelf, c * 10.0 - 2.0, 2_200.0, 0.7, rate);
            }
            5 => {
                f[0].bend(Shape::HighPass, 0.0, 720.0, 0.5, rate);
                f[1].bend(Shape::LowPass, 0.0, 700.0 * 9f32.powf(b), 0.6, rate);
            }
            6 => {
                f[0].bend(Shape::HighPass, 0.0, 90.0, 0.7, rate);
                f[1].bend(Shape::LowPass, 0.0, 1_200.0 * 7f32.powf(b), 0.7, rate);
                f[2].bend(Shape::LowShelf, (0.5 - b) * 8.0, 300.0, 0.7, rate);
            }
            7 => {
                f[0].bend(Shape::HighPass, 0.0, 40.0, 0.7, rate);
                f[1].bend(Shape::LowPass, 0.0, 900.0 * 8f32.powf(b), 0.7, rate);
                f[2].bend(Shape::Peak, -5.0, 800.0, 0.8, rate);
                f[3].bend(Shape::HighPass, 0.0, 25.0, 0.7, rate);
            }
            13 => {
                f[0].bend(Shape::HighPass, 0.0, 180.0, 0.7, rate);
                f[1].bend(Shape::LowPass, 0.0, 1_400.0 * 4f32.powf(b), 0.7, rate);
            }
            14 => {
                f[0].bend(Shape::LowPass, 0.0, 180.0, 0.8, rate);
                f[1].bend(Shape::LowPass, 0.0, 320.0, 0.7, rate);
                f[2].bend(Shape::HighPass, 0.0, 160.0, 0.7, rate);
            }
            _ => {}
        }
    }

    fn wave(&mut self, hertz: f32) -> f32 {
        self.phase = (self.phase + hertz / self.rate).fract();
        (self.phase * TAU).sin()
    }

    /// Follows the level: `up` and `down` in milliseconds.
    fn follow(&mut self, x: f32, up: f32, down: f32) -> f32 {
        let by = speed(if x.abs() > self.level { up } else { down }, self.rate);
        self.level += (x.abs() - self.level) * by;
        self.level
    }

    pub fn run(&mut self, x: f32, on: bool) -> f32 {
        let to = if on && self.kind != 0 { 1.0 } else { 0.0 };
        if self.wet.is_nan() { self.wet = to }
        if self.wet != to { self.wet = if to > self.wet { (self.wet + 120.0 / self.rate).min(to) } else { (self.wet - 120.0 / self.rate).max(to) } }
        if self.wet == 0.0 { return x }
        let y = self.sound(x);
        x + (y - x) * self.wet
    }

    fn sound(&mut self, x: f32) -> f32 {
        let ([a, b, c], rate) = (self.knobs, self.rate);
        match self.kind {
            1 => 0.0,
            2 => {
                let level = self.follow(x, 0.5, 20.0);
                // A little lower to close than to open, or it would flutter.
                let opens = gain(-75.0 + a * 50.0);
                self.above = level > if self.above { opens * 0.6 } else { opens };
                let to = if self.above { 1.0 } else { gain(-10.0 - c * 70.0) };
                let by = speed(if to > self.low[0] { 1.0 } else { 15.0 + b * b * 600.0 }, rate);
                self.low[0] += (to - self.low[0]) * by;
                x * self.low[0]
            }
            3 => {
                let level = db(self.follow(x, 1.0 + b * 40.0, 180.0).max(1e-5));
                let over = (level + 20.0 + a * 25.0).max(0.0);
                x * gain(a * 18.0 - over * 0.8 + (c - 0.5) * 24.0)
            }
            4 => {
                let x = self.filters[0].one(0, x);
                self.filters[1].one(0, x) * gain(a * 24.0)
            }
            5 => {
                // Only what is above the low end is driven, and the clean sound stays underneath.
                let high = f64::from(self.filters[0].one(0, x));
                let y = self.bends[0].soft(high * 10f64.powf(0.6 + f64::from(a) * 1.9)) * 0.45;
                let y = self.filters[1].one(0, y as f32 + x);
                y * gain((c - 0.5) * 24.0)
            }
            6 => {
                let high = f64::from(self.filters[0].one(0, x));
                let y = self.bends[0].soft(high * 4.0);
                let y = self.bends[1].hard(y * 10f64.powf(0.3 + f64::from(a) * 1.8)) as f32;
                let y = self.filters[1].one(0, y);
                self.filters[2].one(0, y) * 0.35 * gain((c - 0.5) * 24.0)
            }
            7 => {
                // Starved: more clips on one side, and quiet notes break off.
                let drive = 10f64.powf(1.0 + f64::from(a) * 1.8);
                let x = f64::from(self.filters[0].one(0, x)) * drive;
                let y = self.bends[0].soft(x + 0.35) - 0.35f64.tanh();
                let y = self.bends[1].hard(y * 3.0 + 0.1) - 0.1;
                let y = self.filters[1].one(0, y as f32);
                let y = self.filters[2].one(0, y);
                self.filters[3].one(0, y) * 0.35 * gain((c - 0.5) * 24.0)
            }
            8 => {
                let level = self.follow(x, 8.0, 150.0);
                let place = (a + b * (level * 6.0).min(1.0)).clamp(0.0, 1.0);
                self.low[2] += (place - self.low[2]) * speed(8.0, rate);
                // A filter with two states may be moved in every frame.
                let (w, q) = ((PI * 380.0 * 6f32.powf(self.low[2]) / rate).tan(), 2.0 + c * 7.0);
                let (k, d) = (1.0 / q, 1.0 / (1.0 + w * (w + 1.0 / q)));
                let high = (x - (k + w) * self.low[0] - self.low[1]) * d;
                let band = w * high + self.low[0];
                let low = w * band + self.low[1];
                (self.low[0], self.low[1]) = (w * high + band, w * band + low);
                band * 1.6 + low * 0.25
            }
            9 => {
                let w = self.wave(0.1 * 60f32.powf(a));
                self.tape.push(x);
                let wet = self.tape.get((7.0 + w * 4.5 * b) * rate / 1_000.0);
                x * (1.0 - c * 0.5) + wet * c * 0.9
            }
            10 => {
                let w = self.wave(0.05 * 120f32.powf(a)) * 0.5 + 0.5;
                let t = (PI * 200.0 * 16f32.powf(w * b + (1.0 - b) * 0.5) / rate).tan();
                let g = (t - 1.0) / (t + 1.0);
                let mut y = x + self.low[5] * c * 0.85;
                for s in &mut self.low[..4] {
                    let out = g * y + *s;
                    *s = y - g * out;
                    y = out;
                }
                self.low[5] = y;
                0.5 * (x + y) * 1.2
            }
            11 => {
                let w = self.wave(1.0 * 12f32.powf(a));
                // From round to a switch.
                let w = (w * (1.0 + c * c * 20.0)).tanh() / (1.0 + c * c * 20.0).tanh();
                x * (1.0 - b * (0.5 + 0.5 * w))
            }
            12 => {
                // The motor takes its time, so turning the knob bends the echoes as tape does.
                self.time += (0.04 * 25f32.powf(a) - self.time) * speed(120.0, rate);
                let back = self.tape.get(self.time * rate);
                self.low[0] += (back - self.low[0]) * speed(0.05, rate);
                self.low[1] += (self.low[0] - self.low[1]) * speed(2.0, rate);
                let worn = (self.low[0] - self.low[1]).tanh();
                self.tape.push(x + worn * b * 0.95);
                x + worn * c
            }
            13 => {
                let send = self.filters[0].one(0, x) * 0.35;
                let out: [f32; 4] = std::array::from_fn(|n| self.springs[n].get(f32::MAX));
                let half = out.iter().sum::<f32>() * 0.5;
                let long = 0.4 + a * 3.6;
                for (n, (s, o)) in self.springs.iter_mut().zip(out).enumerate() {
                    let keep = gain(-60.0 * s.all.len() as f32 / rate / long);
                    // A spring carries highs later than lows, which makes it drip.
                    let y = (o - half) * keep + if n % 2 == 0 { send } else { -send };
                    let l = &mut self.low[n];
                    let drip = -0.55 * y + *l;
                    *l = y + 0.55 * drip;
                    s.push(drip);
                }
                x + self.filters[1].one(0, out[0] - out[1] + out[2] - out[3]) * c * 1.6
            }
            14 => {
                let low = self.filters[0].one(0, x);
                // Every second time it comes up, the lower note turns round.
                self.count += 1;
                let level = self.follow(low, 2.0, 60.0);
                if !self.above && low > level * 0.35 && self.count > (rate / 900.0) as usize { (self.above, self.flip, self.count) = (true, -self.flip, 0) }
                if low < -level * 0.35 { self.above = false }
                let below = self.filters[1].one(0, low * self.flip);
                let above = self.filters[2].one(0, x.abs());
                below * a * 2.5 + above * b * 2.0 + x * c
            }
            _ => x,
        }
    }
}
