// SPDX-License-Identifier: GPL-3.0-or-later
//! Effects after classic rack units, with the knobs they had in the first Mcaster1DAWCast.
//! Different on purpose: levels are measured smoothly instead of from single samples, gates close as far as their
//! ratio says, and preamps start at the level of a track, not of a microphone, and never get over full level.

use crate::kit::*;
use crate::{Unit, db, gain, speed};

const THIRDS: [f32; 31] = [20.0, 25.0, 31.5, 40.0, 50.0, 63.0, 80.0, 100.0, 125.0, 160.0, 200.0, 250.0, 315.0, 400.0, 500.0, 630.0, 800.0, 1000.0, 1250.0, 1600.0, 2000.0, 2500.0, 3150.0, 4000.0, 5000.0, 6300.0, 8000.0, 10000.0, 12500.0, 16000.0, 20000.0];
const TWO_THIRDS: [f32; 15] = [25.0, 40.0, 63.0, 100.0, 160.0, 250.0, 400.0, 630.0, 1000.0, 1600.0, 2500.0, 4000.0, 6300.0, 10000.0, 16000.0];

effect!(GRAPHIC, "mc1.eq.graphic31", "MC1 Graphic EQ 31-Band", "Graphic EQ", Equalizer, "31 sliders, one for each third of an octave", [
    knob("20 Hz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 20 Hz"),
    knob("25 Hz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 25 Hz"),
    knob("31.5 Hz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 31.5 Hz"),
    knob("40 Hz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 40 Hz"),
    knob("50 Hz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 50 Hz"),
    knob("63 Hz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 63 Hz"),
    knob("80 Hz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 80 Hz"),
    knob("100 Hz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 100 Hz"),
    knob("125 Hz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 125 Hz"),
    knob("160 Hz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 160 Hz"),
    knob("200 Hz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 200 Hz"),
    knob("250 Hz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 250 Hz"),
    knob("315 Hz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 315 Hz"),
    knob("400 Hz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 400 Hz"),
    knob("500 Hz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 500 Hz"),
    knob("630 Hz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 630 Hz"),
    knob("800 Hz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 800 Hz"),
    knob("1 kHz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 1 kHz"),
    knob("1.25 kHz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 1.25 kHz"),
    knob("1.6 kHz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 1.6 kHz"),
    knob("2 kHz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 2 kHz"),
    knob("2.5 kHz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 2.5 kHz"),
    knob("3.15 kHz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 3.15 kHz"),
    knob("4 kHz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 4 kHz"),
    knob("5 kHz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 5 kHz"),
    knob("6.3 kHz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 6.3 kHz"),
    knob("8 kHz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 8 kHz"),
    knob("10 kHz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 10 kHz"),
    knob("12.5 kHz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 12.5 kHz"),
    knob("16 kHz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 16 kHz"),
    knob("20 kHz", Unit::Db, -12.0, 12.0, 0.0, "Louder or quieter around 20 kHz"),
], [("Flat", &[]), ("Smile", &[(3, 3.0), (4, 4.0), (5, 4.0), (6, 3.0), (15, -2.0), (16, -3.0), (17, -3.0), (18, -2.0), (25, 2.0), (26, 3.0), (27, 4.0), (28, 4.0)]), ("Speech", &[(0, -12.0), (1, -12.0), (2, -12.0), (3, -9.0), (4, -6.0), (11, -2.0), (12, -3.0), (13, -2.0), (21, 2.0), (22, 3.0), (23, 3.0), (24, 2.0)]), ("No Mud", &[(10, -1.5), (11, -3.0), (12, -3.5), (13, -2.5), (14, -1.0)])], Graphic::new);

effect!(DUAL, "mc1.eq.dual15", "MC1 Dual 15-Band EQ", "Dual EQ", Equalizer, "15 sliders for the left side and 15 for the right", [
    knob("L 25 Hz", Unit::Db, -12.0, 12.0, 0.0, "The left side around 25 Hz"),
    knob("L 40 Hz", Unit::Db, -12.0, 12.0, 0.0, "The left side around 40 Hz"),
    knob("L 63 Hz", Unit::Db, -12.0, 12.0, 0.0, "The left side around 63 Hz"),
    knob("L 100 Hz", Unit::Db, -12.0, 12.0, 0.0, "The left side around 100 Hz"),
    knob("L 160 Hz", Unit::Db, -12.0, 12.0, 0.0, "The left side around 160 Hz"),
    knob("L 250 Hz", Unit::Db, -12.0, 12.0, 0.0, "The left side around 250 Hz"),
    knob("L 400 Hz", Unit::Db, -12.0, 12.0, 0.0, "The left side around 400 Hz"),
    knob("L 630 Hz", Unit::Db, -12.0, 12.0, 0.0, "The left side around 630 Hz"),
    knob("L 1 kHz", Unit::Db, -12.0, 12.0, 0.0, "The left side around 1 kHz"),
    knob("L 1.6 kHz", Unit::Db, -12.0, 12.0, 0.0, "The left side around 1.6 kHz"),
    knob("L 2.5 kHz", Unit::Db, -12.0, 12.0, 0.0, "The left side around 2.5 kHz"),
    knob("L 4 kHz", Unit::Db, -12.0, 12.0, 0.0, "The left side around 4 kHz"),
    knob("L 6.3 kHz", Unit::Db, -12.0, 12.0, 0.0, "The left side around 6.3 kHz"),
    knob("L 10 kHz", Unit::Db, -12.0, 12.0, 0.0, "The left side around 10 kHz"),
    knob("L 16 kHz", Unit::Db, -12.0, 12.0, 0.0, "The left side around 16 kHz"),
    knob("R 25 Hz", Unit::Db, -12.0, 12.0, 0.0, "The right side around 25 Hz"),
    knob("R 40 Hz", Unit::Db, -12.0, 12.0, 0.0, "The right side around 40 Hz"),
    knob("R 63 Hz", Unit::Db, -12.0, 12.0, 0.0, "The right side around 63 Hz"),
    knob("R 100 Hz", Unit::Db, -12.0, 12.0, 0.0, "The right side around 100 Hz"),
    knob("R 160 Hz", Unit::Db, -12.0, 12.0, 0.0, "The right side around 160 Hz"),
    knob("R 250 Hz", Unit::Db, -12.0, 12.0, 0.0, "The right side around 250 Hz"),
    knob("R 400 Hz", Unit::Db, -12.0, 12.0, 0.0, "The right side around 400 Hz"),
    knob("R 630 Hz", Unit::Db, -12.0, 12.0, 0.0, "The right side around 630 Hz"),
    knob("R 1 kHz", Unit::Db, -12.0, 12.0, 0.0, "The right side around 1 kHz"),
    knob("R 1.6 kHz", Unit::Db, -12.0, 12.0, 0.0, "The right side around 1.6 kHz"),
    knob("R 2.5 kHz", Unit::Db, -12.0, 12.0, 0.0, "The right side around 2.5 kHz"),
    knob("R 4 kHz", Unit::Db, -12.0, 12.0, 0.0, "The right side around 4 kHz"),
    knob("R 6.3 kHz", Unit::Db, -12.0, 12.0, 0.0, "The right side around 6.3 kHz"),
    knob("R 10 kHz", Unit::Db, -12.0, 12.0, 0.0, "The right side around 10 kHz"),
    knob("R 16 kHz", Unit::Db, -12.0, 12.0, 0.0, "The right side around 16 kHz"),
], [("Flat", &[]), ("Mic L / Music R", &[(0, -3.0), (1, -3.0), (2, -2.0), (3, -1.0), (8, 1.0), (9, 2.0), (10, 3.0), (11, 2.0), (12, 1.0), (15, 2.0), (16, 2.0), (17, 1.0), (18, 1.0)])], Dual::new);

struct Graphic { rate: f32, v: [f32; 31], bands: [Filter; 31] }
impl Graphic {
    fn new(rate: f32) -> Self {
        Self { rate, v: [0.0; 31], bands: [Filter::default(); 31] }
    }
}
impl Part for Graphic {
    fn tune(&mut self, v: &[f32]) {
        for (n, (old, new)) in self.v.iter_mut().zip(v).enumerate() {
            if *old != *new {
                *old = *new;
                // Also the ends: at 20 Hz and 20 kHz the slider does all it says.
                self.bands[n].bend(Shape::Peak, *new, THIRDS[n], 4.3, self.rate);
            }
        }
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        for (b, v) in self.bands.iter_mut().zip(self.v) {
            if v == 0.0 { b.clear(); continue }
            for f in sound.iter_mut() { *f = b.run(*f) }
        }
    }
    fn clear(&mut self) {
        self.bands.iter_mut().for_each(Filter::clear);
    }
}

struct Dual { rate: f32, v: [f32; 30], bands: [Filter; 30] }
impl Dual {
    fn new(rate: f32) -> Self {
        Self { rate, v: [0.0; 30], bands: [Filter::default(); 30] }
    }
}
impl Part for Dual {
    fn tune(&mut self, v: &[f32]) {
        for (n, (old, new)) in self.v.iter_mut().zip(v).enumerate() {
            if *old != *new {
                *old = *new;
                self.bands[n].bend(Shape::Peak, *new, TWO_THIRDS[n % 15], 2.0, self.rate);
            }
        }
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        for (n, (b, v)) in self.bands.iter_mut().zip(self.v).enumerate() {
            if v == 0.0 { b.clear(); continue }
            for f in sound.iter_mut() { f[n / 15] = b.one(n / 15, f[n / 15]) }
        }
    }
    fn clear(&mut self) {
        self.bands.iter_mut().for_each(Filter::clear);
    }
}

effect!(AGC, "mc1.dynamics.agc", "MC1 AGC Leveler", "AGC", Dynamics, "Rides the volume by itself, so quiet and loud parts come closer", [
    knob("Target", Unit::Db, -20.0, -6.0, -14.0, "The level to reach"),
    knob("Max Gain", Unit::Db, 0.0, 30.0, 20.0, "The most it turns up"),
    knob("Max Reduction", Unit::Db, -30.0, 0.0, -20.0, "The most it turns down"),
    knob("Attack", Unit::Ms, 1.0, 500.0, 50.0, "How fast it turns down"),
    knob("Release", Unit::Ms, 50.0, 5_000.0, 500.0, "How fast it turns up"),
    knob("Gate Threshold", Unit::Db, -80.0, -20.0, -50.0, "Below this it waits, so noise stays quiet"),
    knob("RMS Window", Unit::Ms, 10.0, 500.0, 100.0, "How long it listens to measure the level"),
], [
    ("Broadcast Music", &[]),
    ("Broadcast Voice", &[(0, -12.0), (1, 15.0), (2, -15.0), (3, 30.0), (4, 350.0), (5, -45.0), (6, 60.0)]),
    ("Gentle Leveling", &[(1, 10.0), (2, -10.0), (3, 100.0), (4, 1_000.0), (6, 200.0)]),
], |rate| Agc { rate, v: [0.0; 7], level: Level(0.0), now: 0.0, top: Ceiling::default(), most: 0.0 });

struct Agc { rate: f32, v: [f32; 7], level: Level, now: f32, top: Ceiling, most: f32 }
impl Part for Agc {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let [target, up, down, attack, release, gate, window] = self.v;
        let (c, [fast, slow], lets_go) = (speed(window * 0.5, self.rate), speeds(attack, release, self.rate), speed(80.0, self.rate));
        for f in sound {
            let loud = db(self.level.rms((f[0] * f[0] + f[1] * f[1]).sqrt() * 0.707, c));
            if loud > gate {
                let to = (target - loud).clamp(down, up);
                self.now += (to - self.now) * if to < self.now { fast } else { slow };
            }
            let g = gain(self.now);
            *f = self.top.run(f.map(|x| x * g), 0.985, lets_go);
            self.most = self.most.max(-self.now);
        }
    }
    fn clear(&mut self) {
        (self.level, self.now, self.top, self.most) = (Level(0.0), 0.0, Ceiling::default(), 0.0);
    }
    fn reduction(&mut self) -> f32 {
        std::mem::take(&mut self.most)
    }
}

effect!(V286, "mc1.channel.286s", "MC1 DBX 286S Voice Processor", "286S", Channel, "Gate, compressor, de-esser and enhancer for one voice", [
    knob("Gate Threshold", Unit::Db, -80.0, 0.0, -40.0, "Quieter than this is turned down"),
    knob("Gate Ratio", Unit::Ratio, 1.0, 10.0, 4.0, "How strongly"),
    knob("Comp Threshold", Unit::Db, -60.0, 0.0, -20.0, "Louder than this is turned down"),
    knob("Comp Ratio", Unit::Ratio, 1.0, 20.0, 4.0, "How strongly"),
    knob("Comp Attack", Unit::Ms, 0.1, 100.0, 5.0, "How fast it turns down"),
    knob("Comp Release", Unit::Ms, 10.0, 1_000.0, 150.0, "How fast it lets go"),
    knob("De-Ess Frequency", Unit::Hz, 2_000.0, 12_000.0, 6_000.0, "Where the S sounds are"),
    knob("De-Ess Threshold", Unit::Db, -60.0, 0.0, -20.0, "S sounds louder than this are softened"),
    knob("LF Enhance", Unit::Db, 0.0, 12.0, 3.0, "Fuller lows"),
    knob("HF Detail", Unit::Db, 0.0, 12.0, 3.0, "Clearer highs"),
], [
    ("Voice Default", &[]),
    ("Heavy Processing", &[(0, -30.0), (1, 6.0), (2, -30.0), (3, 8.0), (4, 3.0), (5, 100.0), (6, 7_000.0), (7, -30.0), (8, 6.0), (9, 7.0)]),
    ("Light Touch", &[(0, -50.0), (1, 3.0), (3, 2.0), (4, 10.0), (5, 200.0), (7, -25.0), (8, 2.0), (9, 2.0)]),
], Voice286::new);

pub struct Voice286 { rate: f32, v: [f32; 10], level: Level, gate: Expand, comp: Squeeze, hiss: Hiss, eq: [Filter; 2] }
impl Voice286 {
    pub fn new(rate: f32) -> Self {
        Self { rate, v: [0.0; 10], level: Level(0.0), gate: Expand::new(), comp: Squeeze::new(), hiss: Hiss::default(), eq: Default::default() }
    }
}
impl Part for Voice286 {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
        self.hiss.bend(v[6], 1.2, self.rate);
        self.eq[0].bend(Shape::LowShelf, v[8], 120.0, 0.707, self.rate);
        self.eq[1].bend(Shape::HighShelf, v[9], 4_000.0, 0.707, self.rate);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let v = self.v;
        let p = Press { threshold: v[2], ratio: v[3], knee: 3.0, attack: speed(v[4], self.rate), release: speed(v[5], self.rate) };
        let ([up, down], [opens, closes]) = (speeds(0.3, 15.0, self.rate), speeds(1.0, 80.0, self.rate));
        // Part of what the compressor takes is given back, or strong settings would only be quiet.
        let back = gain(v[2] * -0.4 * (1.0 - 1.0 / v[3]));
        for f in sound {
            let loud = self.level.peak(*f, up, down);
            let g = self.gate.run(loud, v[0], v[1], frames(40.0, self.rate), opens, closes) * self.comp.run(loud, &p) * back;
            let (x, _) = self.hiss.run(f.map(|x| x * g), v[7], 12.0, self.rate);
            *f = through(&mut self.eq, x);
        }
    }
    fn clear(&mut self) {
        *self = Self { v: self.v, eq: self.eq, ..Self::new(self.rate) };
        self.eq.iter_mut().for_each(Filter::clear);
        self.hiss.bend(self.v[6], 1.2, self.rate);
    }
    fn reduction(&mut self) -> f32 {
        self.comp.down()
    }
}

effect!(C166, "mc1.dynamics.166xs", "MC1 DBX 166xs Comp/Gate", "166xs", Dynamics, "Compressor with a soft OverEasy bend, and a gate with hold", [
    knob("Comp Threshold", Unit::Db, -40.0, 20.0, -10.0, "Louder than this is turned down"),
    knob("Comp Ratio", Unit::Ratio, 1.0, 20.0, 4.0, "How strongly"),
    knob("Comp Attack", Unit::Ms, 1.0, 200.0, 15.0, "How fast it turns down"),
    knob("Comp Release", Unit::Ms, 50.0, 1_200.0, 200.0, "How fast it lets go"),
    knob("Comp Output Gain", Unit::Db, -20.0, 20.0, 0.0, "Level at the end"),
    knob("OverEasy", Unit::Plain, 0.0, 10.0, 5.0, "How softly it begins around the threshold"),
    knob("Gate Threshold", Unit::Db, -60.0, 0.0, -40.0, "Quieter than this is turned down"),
    knob("Gate Ratio", Unit::Ratio, 1.0, 10.0, 4.0, "How strongly"),
    knob("Gate Attack", Unit::Ms, 0.1, 25.0, 1.0, "How fast the gate opens"),
    knob("Gate Hold", Unit::Ms, 5.0, 2_000.0, 50.0, "How long the gate stays open"),
], [
    ("Gentle Comp", &[(1, 2.0), (2, 21.0), (5, 7.0)]),
    ("Broadcast Comp/Gate", &[(4, 3.0), (6, -30.0), (9, 100.0)]),
    ("Heavy OverEasy", &[(0, -20.0), (1, 9.0), (2, 5.0), (3, 150.0), (4, 5.0), (5, 10.0), (6, -30.0), (7, 6.0)]),
], Comp166::new);

pub struct Comp166 { rate: f32, v: [f32; 10], level: Level, gate: Expand, comp: Squeeze }
impl Comp166 {
    pub fn new(rate: f32) -> Self {
        Self { rate, v: [0.0; 10], level: Level(0.0), gate: Expand::new(), comp: Squeeze::new() }
    }
}
impl Part for Comp166 {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let v = self.v;
        let p = Press { threshold: v[0], ratio: v[1], knee: v[5] * 2.0, attack: speed(v[2], self.rate), release: speed(v[3], self.rate) };
        let ([up, down], [opens, closes]) = (speeds(0.3, 15.0, self.rate), speeds(v[8], (v[9] * 2.0).clamp(20.0, 400.0), self.rate));
        let (hold, out) = (frames(v[9], self.rate), gain(v[4]));
        for f in sound {
            let loud = self.level.peak(*f, up, down);
            let g = self.gate.run(loud, v[6], v[7], hold, opens, closes) * self.comp.run(loud, &p) * out;
            *f = f.map(|x| x * g);
        }
    }
    fn clear(&mut self) {
        *self = Self { v: self.v, ..Self::new(self.rate) };
    }
    fn reduction(&mut self) -> f32 {
        self.comp.down()
    }
}

effect!(P676, "mc1.channel.676", "MC1 dbx 676 Tube Mic Preamp", "676", Channel, "Tube preamp with an equalizer and a soft compressor", [
    knob("Input Gain", Unit::Db, 0.0, 60.0, 6.0, "How much louder it goes into the tube"),
    knob("Drive", Unit::Plain, 0.0, 10.0, 3.0, "How hard the tube works"),
    knob("HPF Freq", Unit::Hz, 40.0, 200.0, 40.0, "Takes away rumble below this"),
    knob("Lo Gain", Unit::Db, -12.0, 12.0, 0.0, "Lows below 80 Hz"),
    knob("Mid Freq", Unit::Hz, 200.0, 5_000.0, 2_120.0, "Where Mid Gain works"),
    knob("Mid Gain", Unit::Db, -12.0, 12.0, 0.0, "Mids"),
    knob("Hi Gain", Unit::Db, -12.0, 12.0, 0.0, "Highs above 8 kHz"),
    knob("Comp Threshold", Unit::Db, -40.0, 0.0, -10.0, "Louder than this is turned down"),
    knob("Comp Ratio", Unit::Ratio, 1.0, 10.0, 3.0, "How strongly"),
    percent("Tube Mix", 60.0, "How much of the tube"),
    blend(),
    output(),
], [
    ("Default", &[]),
    ("Warm Vocal", &[(0, 9.0), (1, 5.0), (2, 100.0), (3, 1.2), (4, 2_600.0), (5, 1.9), (6, 1.0), (7, -14.0), (8, 4.0), (9, 75.0)]),
    ("Clean Instrument", &[(0, 3.0), (1, 1.5), (7, -8.0), (8, 2.0), (9, 25.0)]),
], |rate| Tube676 { rate, v: [0.0; 12], warm: Warm::default(), eq: Default::default(), level: Level(0.0), comp: Squeeze::new(), top: Ceiling::default() });

struct Tube676 { rate: f32, v: [f32; 12], warm: Warm, eq: [Filter; 4], level: Level, comp: Squeeze, top: Ceiling }
impl Part for Tube676 {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
        self.eq[0].bend(Shape::HighPass, 0.0, v[2], 0.707, self.rate);
        self.eq[1].bend(Shape::LowShelf, v[3], 80.0, 0.707, self.rate);
        self.eq[2].bend(Shape::Peak, v[5], v[4], 1.5, self.rate);
        self.eq[3].bend(Shape::HighShelf, v[6], 8_000.0, 0.707, self.rate);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let v = self.v;
        let p = Press { threshold: v[7], ratio: v[8], knee: 6.0, attack: speed(5.0, self.rate), release: speed(100.0, self.rate) };
        let (up, out, c, lets_go) = (gain(v[0]), gain(v[11]), speed(10.0, self.rate), speed(80.0, self.rate));
        for f in sound {
            let x = f.map(|x| x * up);
            let tube = [0, 1].map(|s| self.warm.run(s, x[s], 0.2 + v[1] * 0.25, 0.1 + v[1] * 0.04));
            let x = through(&mut self.eq, mix(x, tube, v[9] * 0.01));
            let g = self.comp.run(self.level.rms(x[0].abs().max(x[1].abs()), c), &p) * out;
            *f = self.top.run(mix(*f, x.map(|x| x * g), v[10] * 0.01), 0.985, lets_go);
        }
    }
    fn clear(&mut self) {
        self.warm.clear();
        self.eq.iter_mut().for_each(Filter::clear);
        (self.level, self.comp, self.top) = (Level(0.0), Squeeze::new(), Ceiling::default());
    }
    fn reduction(&mut self) -> f32 {
        self.comp.down()
    }
}

effect!(P580, "mc1.channel.580", "MC1 dbx 580 Mic Preamp", "580", Channel, "Clean preamp with pad, phase and low cut", [
    knob("Input Gain", Unit::Db, 0.0, 60.0, 6.0, "How much louder"),
    choice("Pad", &["Off", "-20 dB"], 0.0, "20 dB quieter at the input"),
    choice("Phase", &["Normal", "Inverted"], 0.0, "Turns the wave around, for a second microphone that cancels the first"),
    choice("Phantom", &["Off", "+48V"], 0.0, "Only a lamp, as in the first version: a program can't feed a microphone"),
    knob("HPF Freq", Unit::Hz, 40.0, 400.0, 40.0, "Takes away lows below this. Off at 40 Hz."),
    output(),
], [("Default", &[]), ("Quiet Mic", &[(0, 24.0), (4, 80.0)]), ("Hot Signal", &[(0, 12.0), (1, 1.0)])],
|rate| Pre580 { rate, v: [0.0; 6], warm: Warm::default(), low: Filter::default(), top: Ceiling::default() });

struct Pre580 { rate: f32, v: [f32; 6], warm: Warm, low: Filter, top: Ceiling }
impl Part for Pre580 {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
        self.low.bend(Shape::HighPass, 0.0, v[4], 0.707, self.rate);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let v = self.v;
        let up = gain(v[0]) * if on(v[1]) { 0.1 } else { 1.0 } * if on(v[2]) { -1.0 } else { 1.0 };
        let (out, lets_go) = (gain(v[5]), speed(80.0, self.rate));
        for f in sound {
            let mut x = [0, 1].map(|s| self.warm.run(s, f[s] * up, 0.35, 0.0));
            if v[4] > 40.5 { x = self.low.run(x) }
            *f = self.top.run(x.map(|x| x * out), 0.985, lets_go);
        }
    }
    fn clear(&mut self) {
        self.warm.clear();
        self.low.clear();
        self.top = Ceiling::default();
    }
}

effect!(C266, "mc1.dynamics.266xs", "MC1 dbx 266xs Compressor/Gate", "266xs", Dynamics, "Simple compressor and gate for anything", [
    knob("Threshold", Unit::Db, -40.0, 0.0, -10.0, "Louder than this is turned down"),
    knob("Ratio", Unit::Ratio, 1.0, 12.0, 3.75, "How strongly"),
    knob("Attack", Unit::Ms, 1.0, 100.0, 10.9, "How fast it turns down"),
    knob("Release", Unit::Ms, 50.0, 500.0, 185.0, "How fast it lets go"),
    choice("Knee", &["Hard", "Auto"], 1.0, "Auto begins softly around the threshold"),
    knob("Gate Threshold", Unit::Db, -80.0, -20.0, -80.0, "Quieter than this is turned down"),
    knob("Gate Ratio", Unit::Ratio, 1.0, 100.0, 50.5, "How strongly"),
    output(),
    blend(),
], [
    ("Default", &[]),
    ("Gentle Comp", &[(0, -16.0), (1, 2.1), (2, 20.8), (3, 230.0)]),
    ("Hard Squeeze", &[(0, -24.0), (1, 7.6), (2, 6.0), (3, 140.0), (4, 0.0), (5, -50.0), (7, 1.5)]),
], |rate| Comp266 { rate, v: [0.0; 9], level: Level(0.0), gate: Expand::new(), comp: Squeeze::new() });

struct Comp266 { rate: f32, v: [f32; 9], level: Level, gate: Expand, comp: Squeeze }
impl Part for Comp266 {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let v = self.v;
        let p = Press { threshold: v[0], ratio: v[1], knee: if on(v[4]) { 6.0 } else { 0.0 }, attack: speed(v[2], self.rate), release: speed(v[3], self.rate) };
        let ([up, down], [opens, closes], out) = (speeds(0.5, 15.0, self.rate), speeds(0.5, 50.0, self.rate), gain(v[7]));
        for f in sound {
            let loud = self.level.peak(*f, up, down);
            let g = self.gate.run(loud, v[5], v[6], frames(20.0, self.rate), opens, closes) * self.comp.run(loud, &p) * out;
            *f = mix(*f, f.map(|x| x * g), v[8] * 0.01);
        }
    }
    fn clear(&mut self) {
        (self.level, self.gate, self.comp) = (Level(0.0), Expand::new(), Squeeze::new());
    }
    fn reduction(&mut self) -> f32 {
        self.comp.down()
    }
}

effect!(C560, "mc1.dynamics.560a", "MC1 dbx 560A Compressor/Limiter", "560A", Dynamics, "Compressor that measures loudness, for mixes and drums", [
    knob("Threshold", Unit::Db, -40.0, 0.0, -10.0, "Louder than this is turned down"),
    knob("Ratio", Unit::Ratio, 1.0, 20.0, 3.85, "How strongly"),
    knob("Attack", Unit::Ms, 1.0, 100.0, 10.9, "How fast it turns down"),
    knob("Release", Unit::Ms, 50.0, 500.0, 185.0, "How fast it lets go"),
    percent("Knee", 100.0, "How softly it begins around the threshold"),
    knob("SC HPF", Unit::Hz, 80.0, 300.0, 80.0, "Bass below this doesn't trigger it. Off at 80 Hz."),
    switch("Auto Release", false, "Lets go fast after short peaks and slowly after long ones"),
    output(),
    blend(),
], [
    ("Default", &[]),
    ("Mastering Glue", &[(0, -18.0), (1, 2.9), (2, 30.7), (3, 275.0), (4, 80.0), (5, 146.0), (6, 1.0)]),
    ("Drum Bus", &[(0, -24.0), (1, 7.7), (2, 6.0), (3, 162.0), (4, 40.0), (5, 190.0), (7, 1.5)]),
], |rate| Comp560 { rate, v: [0.0; 9], low: Filter::default(), level: Level(0.0), comp: Squeeze::new() });

struct Comp560 { rate: f32, v: [f32; 9], low: Filter, level: Level, comp: Squeeze }
impl Part for Comp560 {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
        self.low.bend(Shape::HighPass, 0.0, v[5], 0.707, self.rate);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let v = self.v;
        let mut p = Press { threshold: v[0], ratio: v[1], knee: v[4] * 0.05, attack: speed(v[2], self.rate), release: speed(v[3], self.rate) };
        let (c, out, [fast, slow]) = (speed(10.0, self.rate), gain(v[7]), speeds(50.0, 500.0, self.rate));
        for f in sound {
            let mut x = (f[0] + f[1]) * 0.5;
            if v[5] > 80.5 { x = self.low.one(0, x) }
            let loud = self.level.rms(x, c);
            if on(v[6]) {
                let share = ((1.0 - self.comp.now) * 2.0).min(1.0);
                p.release = fast * share + slow * (1.0 - share);
            }
            let g = self.comp.run(loud, &p) * out;
            *f = mix(*f, f.map(|x| x * g), v[8] * 0.01);
        }
    }
    fn clear(&mut self) {
        self.low.clear();
        (self.level, self.comp) = (Level(0.0), Squeeze::new());
    }
    fn reduction(&mut self) -> f32 {
        self.comp.down()
    }
}

// The first version cut a hole at its frequency even while nobody said an S.
effect!(D520, "mc1.dynamics.520", "MC1 dbx 520 De-Esser", "520", Dynamics, "Softens sharp S sounds", [
    knob("Frequency", Unit::Hz, 1_000.0, 12_000.0, 5_950.0, "Where the S sounds are"),
    knob("Range", Unit::Db, 0.0, 24.0, 12.0, "The most it turns down"),
    knob("Threshold", Unit::Db, -40.0, 0.0, -16.0, "S sounds louder than this are softened"),
    knob("Width", Unit::Plain, 0.5, 8.0, 2.75, "Higher is narrower"),
    switch("Listen", false, "Lets you hear only what it listens to"),
    blend(),
    output(),
], [
    ("Default", &[]),
    ("Vocal De-Ess", &[(0, 6_500.0), (2, -18.0), (3, 3.5)]),
    ("Bright Tame", &[(0, 8_700.0), (1, 8.4), (2, -22.0), (3, 2.4)]),
], |rate| DeEss { rate, v: [0.0; 7], hiss: Hiss::default() });

struct DeEss { rate: f32, v: [f32; 7], hiss: Hiss }
impl Part for DeEss {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
        self.hiss.bend(v[0], v[3], self.rate);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let (v, out) = (self.v, gain(self.v[6]));
        for f in sound {
            let (x, heard) = self.hiss.run(*f, v[2], v[1], self.rate);
            *f = if on(v[4]) { [heard * out; 2] } else { mix(*f, x.map(|x| x * out), v[5] * 0.01) };
        }
    }
    fn clear(&mut self) {
        self.hiss.clear();
    }
    fn reduction(&mut self) -> f32 {
        std::mem::take(&mut self.hiss.down)
    }
}

// The first version made the same tone again, not one an octave lower.
effect!(S510, "mc1.enhancer.510", "MC1 dbx 510 Subharmonic Synthesizer", "510", Enhancer, "Adds bass an octave below the bass that is there", [
    percent("Band 1 Level", 50.0, "From the deepest bass"),
    percent("Band 2 Level", 50.0, "From the bass above it"),
    percent("Synth Level", 60.0, "All new bass together"),
    knob("Crossover", Unit::Hz, 50.0, 120.0, 85.0, "Between the two bands"),
    percent("Tightness", 40.0, "Takes away what is too deep for speakers"),
    percent("Mix", 80.0, "How much of the effect, and how much of the sound as it was"),
    output(),
], [
    ("Default", &[]),
    ("Deep Sub", &[(0, 80.0), (1, 40.0), (2, 70.0), (3, 74.0), (4, 75.0), (5, 100.0)]),
    ("Gentle Bottom", &[(0, 45.0), (1, 55.0), (2, 40.0), (4, 60.0), (5, 70.0)]),
], |rate| Sub { rate, v: [0.0; 7], octaves: Default::default(), low: Filter::default() });

#[derive(Default)]
struct Octave { band: [Filter; 2], soft: [Filter; 2], was: f32, up: bool, level: f32 }
impl Octave {
    fn run(&mut self, x: f32, quick: f32) -> f32 {
        let x = through_one(&mut self.band, x);
        // Once in every whole wave, so the new one is twice as long.
        if x > 0.0 && self.was <= 0.0 { self.up = !self.up }
        self.was = x;
        self.level += (x.abs() - self.level) * quick;
        let y = if self.up { self.level } else { -self.level };
        through_one(&mut self.soft, y) * 1.5
    }
}
struct Sub { rate: f32, v: [f32; 7], octaves: [Octave; 2], low: Filter }
impl Part for Sub {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
        for (o, at) in self.octaves.iter_mut().zip([0.706, 1.06]) {
            o.band.iter_mut().for_each(|b| b.bend(Shape::BandPass, 0.0, v[3] * at, 2.0, self.rate));
            o.soft.iter_mut().for_each(|b| b.bend(Shape::LowPass, 0.0, v[3] * at * 0.62, 0.707, self.rate));
        }
        self.low.bend(Shape::HighPass, 0.0, 15.0 + v[4] * 0.15, 0.707, self.rate);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let (v, out, quick) = (self.v, gain(self.v[6]), speed(20.0, self.rate));
        for f in sound {
            let x = (f[0] + f[1]) * 0.5;
            let [a, b] = [0, 1].map(|n| self.octaves[n].run(x, quick) * v[n] * 0.01);
            let new = self.low.one(0, (a + b) * v[2] * 0.02);
            *f = mix(*f, f.map(|x| (x + new) * out), v[5] * 0.01);
        }
    }
    fn clear(&mut self) {
        self.octaves = Default::default();
        self.low.clear();
        let v = self.v;
        self.tune(&v);
    }
}

effect!(E530, "mc1.eq.530", "MC1 dbx 530 Parametric EQ", "530", Equalizer, "Four bands and a cut at each end", [
    knob("HPF", Unit::Hz, 20.0, 400.0, 20.0, "Takes away everything below. Off at 20 Hz."),
    knob("LF Freq", Unit::Hz, 40.0, 500.0, 132.0, "Where the lows begin"),
    knob("LF Gain", Unit::Db, -12.0, 12.0, 0.0, "Lows"),
    knob("LMF Freq", Unit::Hz, 200.0, 2_000.0, 740.0, "Middle of the low mids"),
    knob("LMF Gain", Unit::Db, -12.0, 12.0, 0.0, "Low mids"),
    knob("LMF Q", Unit::Plain, 0.5, 8.0, 2.75, "Higher is narrower"),
    knob("HMF Freq", Unit::Hz, 800.0, 8_000.0, 3_680.0, "Middle of the high mids"),
    knob("HMF Gain", Unit::Db, -12.0, 12.0, 0.0, "High mids"),
    knob("HMF Q", Unit::Plain, 0.5, 8.0, 2.75, "Higher is narrower"),
    knob("HF Freq", Unit::Hz, 2_000.0, 16_000.0, 7_600.0, "Where the highs begin"),
    knob("HF Gain", Unit::Db, -12.0, 12.0, 0.0, "Highs"),
    knob("LPF", Unit::Hz, 2_000.0, 20_000.0, 20_000.0, "Takes away everything above. Off at 20 kHz."),
    blend(),
    output(),
], [
    ("Default", &[]),
    ("Vocal EQ", &[(0, 104.0), (1, 178.0), (2, 1.0), (3, 920.0), (4, -1.0), (5, 3.5), (6, 3_320.0), (7, 1.9), (8, 3.1), (9, 10_400.0), (10, 1.2)]),
    ("Guitar Scoop", &[(0, 58.0), (2, 1.9), (4, -1.9), (6, 4_760.0), (7, 1.0), (8, 3.5), (9, 9_000.0), (10, 1.4)]),
], |rate| Eq530 { rate, v: [0.0; 14], eq: Default::default() });

struct Eq530 { rate: f32, v: [f32; 14], eq: [Filter; 6] }
impl Part for Eq530 {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
        let e = &mut self.eq;
        e[0].bend(Shape::HighPass, 0.0, v[0], 0.707, self.rate);
        e[1].bend(Shape::LowShelf, v[2], v[1], 0.707, self.rate);
        e[2].bend(Shape::Peak, v[4], v[3], v[5], self.rate);
        e[3].bend(Shape::Peak, v[7], v[6], v[8], self.rate);
        e[4].bend(Shape::HighShelf, v[10], v[9], 0.707, self.rate);
        e[5].bend(Shape::LowPass, 0.0, v[11], 0.707, self.rate);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let (v, out) = (self.v, gain(self.v[13]));
        for f in sound {
            let mut x = *f;
            if v[0] > 22.0 { x = self.eq[0].run(x) }
            x = through(&mut self.eq[1..5], x);
            if v[11] < 19_800.0 { x = self.eq[5].run(x) }
            *f = mix(*f, x.map(|x| x * out), v[12] * 0.01);
        }
    }
    fn clear(&mut self) {
        self.eq.iter_mut().for_each(Filter::clear);
    }
}

effect!(CONSOLE, "mc1.channel.console", "MC1 Mackie Xenyx Preamp", "Xenyx", Channel, "Channel of a small mixing desk: preamp, one-knob compressor and equalizer", [
    knob("Input Gain", Unit::Db, 0.0, 60.0, 0.0, "How much louder"),
    switch("HPF Enable", false, "Turns the low cut on"),
    knob("HPF Frequency", Unit::Hz, 75.0, 300.0, 100.0, "Where the low cut works"),
    percent("Comp Amount", 0.0, "One knob for the whole compressor"),
    knob("EQ Low", Unit::Db, -15.0, 15.0, 0.0, "Lows below 80 Hz"),
    knob("EQ Mid", Unit::Db, -15.0, 15.0, 0.0, "Mids"),
    knob("EQ Mid Freq", Unit::Hz, 100.0, 8_000.0, 2_500.0, "Where EQ Mid works"),
    knob("EQ High", Unit::Db, -15.0, 15.0, 0.0, "Highs above 12 kHz"),
    knob("Output Level", Unit::Db, -60.0, 10.0, 0.0, "Level at the end"),
], [
    ("Clean Preamp", &[(1, 1.0)]),
    ("Warm Vocal", &[(0, 5.0), (1, 1.0), (2, 150.0), (3, 30.0), (4, 3.0), (5, 2.5), (6, 3_400.0), (7, 2.0)]),
    ("Podcast Setup", &[(0, 8.0), (1, 1.0), (2, 125.0), (3, 45.0), (4, -1.0), (5, 1.0), (6, 3_000.0), (7, 1.5)]),
], |rate| Console { rate, v: [0.0; 9], eq: Default::default(), level: Level(0.0), comp: Squeeze::new(), top: Ceiling::default() });

struct Console { rate: f32, v: [f32; 9], eq: [Filter; 4], level: Level, comp: Squeeze, top: Ceiling }
impl Part for Console {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
        self.eq[0].bend(Shape::HighPass, 0.0, v[2], 0.707, self.rate);
        self.eq[1].bend(Shape::LowShelf, v[4], 80.0, 0.707, self.rate);
        self.eq[2].bend(Shape::Peak, v[5], v[6], 1.5, self.rate);
        self.eq[3].bend(Shape::HighShelf, v[7], 12_000.0, 0.707, self.rate);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let (v, amount) = (self.v, self.v[3] * 0.01);
        let p = Press { threshold: amount * -30.0, ratio: 1.0 + amount * 7.0, knee: 3.0, attack: speed(10.0, self.rate), release: speed(150.0, self.rate) };
        let (up, out) = (gain(v[0]), gain(v[8] + amount * 15.0 * (1.0 - 1.0 / p.ratio)));
        let ([rise, fall], lets_go) = (speeds(0.3, 15.0, self.rate), speed(80.0, self.rate));
        for f in sound {
            let mut x = f.map(|x| x * up);
            if on(v[1]) { x = self.eq[0].run(x) }
            let loud = self.level.peak(x, rise, fall);
            let g = self.comp.run(loud, &p) * out;
            x = through(&mut self.eq[1..], x.map(|x| x * g));
            *f = self.top.run(x, 0.985, lets_go);
        }
    }
    fn clear(&mut self) {
        self.eq.iter_mut().for_each(Filter::clear);
        (self.level, self.comp, self.top) = (Level(0.0), Squeeze::new(), Ceiling::default());
    }
    fn reduction(&mut self) -> f32 {
        self.comp.down()
    }
}
