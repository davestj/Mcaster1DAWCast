// SPDX-License-Identifier: GPL-3.0-or-later
//! Enhancers after the sonic maximizers. Lows come a little later than highs, which makes sound clearer.
//! Different on purpose: all-pass filters delay the lows, so no bands cancel each other where they meet,
//! and the loudness maximizer really makes things louder.

use crate::kit::*;
use crate::{Unit, gain, speed};

/// Splits into lows, mids and highs, which together are exactly what went in.
#[derive(Default)]
struct Split([Filter; 4]);

impl Split {
    fn bend(&mut self, low: f32, high: f32, rate: f32) {
        for (i, f) in self.0.iter_mut().enumerate() { f.bend(Shape::LowPass, 0.0, if i < 2 { low } else { high }, 0.707, rate) }
    }
    fn run(&mut self, f: [f32; 2]) -> [[f32; 2]; 3] {
        let low = through(&mut self.0[..2], f);
        let rest = [f[0] - low[0], f[1] - low[1]];
        let mid = through(&mut self.0[2..], rest);
        [low, mid, [rest[0] - mid[0], rest[1] - mid[1]]]
    }
    fn clear(&mut self) {
        self.0.iter_mut().for_each(Filter::clear);
    }
}

fn sum(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> [f32; 2] {
    [a[0] + b[0] + c[0], a[1] + b[1] + c[1]]
}

const CONTOUR: crate::Param = knob("Lo Contour", Unit::Plain, 0.0, 10.0, 5.0, "Fuller lows");
const PROCESS: crate::Param = knob("Process", Unit::Plain, 0.0, 10.0, 5.0, "Clearer highs");

effect!(SONIC, "mc1.enhancer.sonic", "MC1 Sonic Enhancer (BBE 882i)", "Sonic Enhancer", Enhancer, "Fuller lows and clearer highs with two knobs", [
    CONTOUR, PROCESS, knob("Output Gain", Unit::Db, -12.0, 6.0, 0.0, "Level at the end"),
], [("Moderate", &[]), ("Heavy Enhancement", &[(0, 8.0), (1, 8.0)]), ("Subtle Warmth", &[(0, 4.0), (1, 2.0)])], Sonic::new);

/// The part all of them share: lows come later, then fuller lows and clearer highs, and the highs are warmed.
struct Clear { rate: f32, late: [Filter; 2], shelves: [Filter; 2], high: [Filter; 2], warm: Warm }
impl Clear {
    fn new(rate: f32) -> Self {
        Self { rate, late: Default::default(), shelves: Default::default(), high: Default::default(), warm: Warm::default() }
    }
    fn bend(&mut self, contour: f32, process: f32, low: f32, high: f32) {
        for (f, hertz) in self.late.iter_mut().zip([low * 1.5, high]) { f.bend(Shape::AllPass, 0.0, hertz, 0.6, self.rate) }
        self.shelves[0].bend(Shape::LowShelf, contour * 1.2, 80.0, 0.707, self.rate);
        self.shelves[1].bend(Shape::HighShelf, process * 1.2, 3_000.0, 0.707, self.rate);
        self.high.iter_mut().for_each(|f| f.bend(Shape::HighPass, 0.0, high, 0.707, self.rate));
    }
    /// The sound as it was, equally late, and the new one.
    fn run(&mut self, f: [f32; 2], drive: f32, lean: f32) -> [[f32; 2]; 2] {
        let dry = through(&mut self.late, f);
        let x = through(&mut self.shelves, dry);
        let high = through(&mut self.high, x);
        [dry, [0, 1].map(|s| x[s] + self.warm.adds(s, high[s], drive, lean))]
    }
    fn clear(&mut self) {
        self.late.iter_mut().chain(&mut self.shelves).chain(&mut self.high).for_each(Filter::clear);
        self.warm.clear();
    }
}

pub struct Sonic { out: f32, clear: Clear }
impl Sonic {
    pub fn new(rate: f32) -> Self {
        Self { out: 1.0, clear: Clear::new(rate) }
    }
}
impl Part for Sonic {
    fn tune(&mut self, v: &[f32]) {
        self.clear.bend(v[0], v[1], 150.0, 1_200.0);
        self.out = gain(v[2]);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        for f in sound { *f = self.clear.run(*f, 0.5, 0.0)[1].map(|x| x * self.out) }
    }
    fn clear(&mut self) {
        self.clear.clear();
    }
}

effect!(D82, "mc1.enhancer.d82", "MC1 BBE D82 Sonic Maximizer", "D82", Enhancer, "Sonic enhancer with drive, width and movable bands", [
    CONTOUR, PROCESS,
    knob("Drive", Unit::Plain, 0.0, 10.0, 3.0, "Warm distortion in the highs"),
    percent("Stereo Width", 50.0, "50% is as it was, 0% is mono"),
    knob("Lo X-Over", Unit::Hz, 80.0, 250.0, 121.0, "Where the lows end"),
    knob("Hi X-Over", Unit::Hz, 800.0, 2_500.0, 1_497.0, "Where the highs begin"),
    blend(), output(),
], [
    ("Default", &[]),
    ("Bright Presence", &[(0, 3.0), (1, 7.0), (2, 4.0)]),
    ("Warm Bass", &[(0, 7.5), (1, 3.0), (2, 2.5)]),
    ("Subtle Enhancement", &[(0, 3.5), (1, 3.5), (2, 1.5), (6, 70.0)]),
], |rate| Maximizer { v: [0.0; 8], clear: Clear::new(rate) });

struct Maximizer { v: [f32; 8], clear: Clear }
impl Part for Maximizer {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
        self.clear.bend(v[0], v[1], v[4], v[5]);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let (v, out) = (self.v, gain(self.v[7]));
        for f in sound {
            let [dry, wet] = self.clear.run(*f, 0.3 + v[2] * 0.4, v[2] * 0.03);
            let (m, s) = ((wet[0] + wet[1]) * 0.5, (wet[0] - wet[1]) * v[3] * 0.01);
            *f = mix(dry, [m + s, m - s], v[6] * 0.01).map(|x| x * out);
        }
    }
    fn clear(&mut self) {
        self.clear.clear();
    }
}

effect!(H82, "mc1.enhancer.h82", "MC1 BBE H82 Harmonic Maximizer", "H82", Enhancer, "Adds harmonics to highs and lows, so they are heard on small speakers", [
    CONTOUR, PROCESS,
    percent("Harmonics", 50.0, "Even ones, which sound warm, to the left; odd ones, which sound bright, to the right"),
    percent("Lo Restore", 30.0, "Harmonics of the bass"),
    blend(), output(),
], [
    ("Default", &[]),
    ("Warm Harmonics", &[(0, 6.5), (1, 5.5), (2, 20.0), (3, 40.0)]),
    ("Bright Excite", &[(0, 3.0), (1, 7.0), (2, 80.0), (3, 15.0)]),
    ("Sub Restore", &[(1, 3.0), (2, 30.0), (3, 80.0)]),
], |rate| Harmonic { rate, v: [0.0; 6], eq: Default::default(), warm: Default::default() });

struct Harmonic { rate: f32, v: [f32; 6], eq: [Filter; 9], warm: [Warm; 2] }
impl Part for Harmonic {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
        let (e, amount) = (&mut self.eq, v[1] * 0.1);
        e[0].bend(Shape::LowShelf, v[0] * 1.2, 80.0, 0.707, self.rate);
        e[1].bend(Shape::Peak, amount * 2.0, 1_000.0, 0.6, self.rate);
        e[2].bend(Shape::HighShelf, amount * 3.5, 3_000.0, 0.707, self.rate);
        // The bass, what is made of it, and the highs.
        e[3].bend(Shape::LowPass, 0.0, 150.0, 0.707, self.rate);
        e[4].bend(Shape::LowPass, 0.0, 250.0, 0.707, self.rate);
        e[5].bend(Shape::HighPass, 0.0, 30.0, 0.707, self.rate);
        e[6..].iter_mut().for_each(|f| f.bend(Shape::HighPass, 0.0, 1_200.0, 0.707, self.rate));
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let (v, out) = (self.v, gain(self.v[5]));
        let (amount, odd) = (v[1] * 0.1, v[2] * 0.01);
        for f in sound {
            let low = self.eq[3].run(*f);
            let more = through(&mut self.eq[4..6], low.map(f32::abs));
            let high = through(&mut self.eq[6..8], *f);
            // Only what a bent curve adds to the highs, which is harmonics.
            let even = [0, 1].map(|s| self.warm[0].adds(s, high[s], 1.5, 0.9));
            let strong = [0, 1].map(|s| self.warm[1].adds(s, high[s], 4.0, 0.0));
            let new = self.eq[8].run([0, 1].map(|s| even[s] * (1.0 - odd) * 2.0 - strong[s] * odd));
            let x = through(&mut self.eq[..3], *f);
            *f = mix(*f, [0, 1].map(|s| x[s] + more[s] * v[3] * 0.01 + new[s] * amount), v[4] * 0.01).map(|x| x * out);
        }
    }
    fn clear(&mut self) {
        self.eq.iter_mut().for_each(Filter::clear);
        self.warm = Default::default();
    }
}

effect!(L82, "mc1.dynamics.l82", "MC1 BBE L82 Loudness Maximizer", "L82", Dynamics, "Makes a mix louder in three bands and never goes over the ceiling", [
    knob("Sensitivity", Unit::Plain, 0.0, 10.0, 4.0, "How much louder"),
    knob("Lo Thresh", Unit::Db, -24.0, 0.0, -12.0, "Lower presses the lows more"),
    knob("Mid Thresh", Unit::Db, -24.0, 0.0, -12.0, "Lower presses the mids more"),
    knob("Hi Thresh", Unit::Db, -24.0, 0.0, -12.0, "Lower presses the highs more"),
    knob("Release", Unit::Ms, 50.0, 500.0, 185.0, "How fast it lets go"),
    knob("Ceiling", Unit::Db, -6.0, 0.0, -0.3, "Nothing comes out louder than this"),
    blend(), output(),
], [
    ("Default", &[]),
    ("Broadcast Loud", &[(0, 7.5), (1, -9.6), (2, -10.8), (5, -1.0)]),
    ("Gentle Squeeze", &[(1, -13.2), (2, -14.4), (3, -14.4), (4, 298.0), (5, -2.0), (6, 80.0)]),
    ("Slam", &[(0, 9.0), (1, -6.0), (2, -7.2), (3, -8.4), (4, 118.0), (5, 0.0)]),
], |rate| Loud { rate, v: [0.0; 8], split: Split::default(), bands: [0; 3].map(|_| Ahead::new(rate)), last: Ahead::new(rate), dry: Line::new(frames(5.0, rate) * 2), most: 1.0 });

/// Turns down before a peak arrives.
struct Ahead { line: Line, late: usize, now: f32, hold: usize, to: f32, top: Ceiling }
impl Ahead {
    fn new(rate: f32) -> Self {
        let late = frames(5.0, rate);
        Self { line: Line::new(late), late, now: 1.0, hold: 0, to: 1.0, top: Ceiling::default() }
    }
    fn run(&mut self, f: [f32; 2], level: f32, attack: f32, release: f32) -> [f32; 2] {
        let loudest = f[0].abs().max(f[1].abs());
        let need = if loudest > level { level / loudest } else { 1.0 };
        if need <= self.to { (self.to, self.hold) = (need, self.late) }
        else if self.hold > 0 { self.hold -= 1 } else { self.to += (need - self.to) * release }
        self.now += (self.to - self.now) * attack;
        self.line.push(f);
        let x = self.line.back(self.late).map(|x| x * self.now);
        self.top.run(x, level, release)
    }
    fn clear(&mut self) {
        self.line.clear();
        (self.now, self.hold, self.to, self.top) = (1.0, 0, 1.0, Ceiling::default());
    }
}
struct Loud { rate: f32, v: [f32; 8], split: Split, bands: [Ahead; 3], last: Ahead, dry: Line, most: f32 }
impl Part for Loud {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
        self.split.bend(200.0, 2_500.0, self.rate);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let (v, late) = (self.v, self.latency());
        let level = [1, 2, 3].map(|n| v[n] - v[0] * 2.4);
        // What is pressed is made up for, most of it.
        let (levels, up) = (level.map(gain), level.map(|l| gain(-0.7 * l)));
        let (attack, release, top, out) = (speed(1.0, self.rate), speed(v[4], self.rate), gain(v[5]), gain(v[7].min(0.0)));
        for f in sound {
            self.dry.push(*f);
            let parts = self.split.run(*f);
            let [a, b, c] = [0, 1, 2].map(|n| self.bands[n].run(parts[n], levels[n], attack, release).map(|x| x * up[n]));
            let wet = mix(self.dry.back(late / 2), sum(a, b, c), v[6] * 0.01).map(|x| x * gain(v[7].max(0.0)));
            *f = self.last.run(wet, top, attack, release).map(|x| x * out);
            self.most = self.bands.iter().fold(self.most, |m, b| m.min(b.now));
        }
    }
    fn clear(&mut self) {
        self.split.clear();
        self.bands.iter_mut().for_each(Ahead::clear);
        self.last.clear();
        self.dry.clear();
        self.most = 1.0;
    }
    fn latency(&self) -> usize {
        self.last.late * 2
    }
    fn reduction(&mut self) -> f32 {
        -crate::db(std::mem::replace(&mut self.most, 1.0))
    }
}

effect!(BASS, "mc1.enhancer.bass3", "MC1 BBE Mach 3 Bass", "Mach 3 Bass", Enhancer, "Stronger bass that small speakers can play too", [
    knob("Frequency", Unit::Hz, 40.0, 200.0, 100.0, "The bass it works on"),
    knob("Bass Boost", Unit::Db, 0.0, 12.0, 6.0, "How much louder"),
    knob("Drive", Unit::Plain, 0.0, 10.0, 5.0, "Harmonics, which small speakers can play"),
    percent("Tightness", 40.0, "Keeps the harmonics free of rumble"),
    percent("Mix", 80.0, "How much of the effect, and how much of the sound as it was"),
    output(),
], [
    ("Default", &[]),
    ("Deep Sub", &[(0, 64.0), (1, 9.0), (3, 70.0), (4, 100.0)]),
    ("Punch", &[(0, 120.0), (1, 6.6), (2, 6.5), (3, 85.0), (4, 100.0)]),
    ("Rumble", &[(0, 80.0), (1, 10.2), (2, 4.0), (3, 30.0), (4, 100.0)]),
], |rate| Bass { rate, v: [0.0; 6], eq: Default::default() });

struct Bass { rate: f32, v: [f32; 6], eq: [Filter; 6] }
impl Part for Bass {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
        let e = &mut self.eq;
        e[0].bend(Shape::BandPass, 0.0, v[0], 1.0, self.rate);
        for i in [1, 2] { e[i].bend(Shape::HighPass, 0.0, 40.0 + v[3] * 1.2, 0.707, self.rate) }
        for i in [3, 4] { e[i].bend(Shape::LowPass, 0.0, 600.0, 0.707, self.rate) }
        e[5].bend(Shape::LowShelf, v[1], v[0], 0.707, self.rate);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let (v, out) = (self.v, gain(self.v[5]));
        for f in sound {
            let bass = self.eq[0].run(*f).map(f32::abs);
            let more = through(&mut self.eq[1..5], bass);
            let x = [0, 1].map(|s| f[s] + more[s] * (v[2] * 0.35));
            *f = mix(*f, self.eq[5].run(x), v[4] * 0.01).map(|x| x * out);
        }
    }
    fn clear(&mut self) {
        self.eq.iter_mut().for_each(Filter::clear);
    }
}
