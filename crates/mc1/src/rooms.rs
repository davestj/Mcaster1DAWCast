// SPDX-License-Identifier: GPL-3.0-or-later
//! Reverbs with the knobs of the classic ones. Different on purpose: eight delays feed each other, where the first
//! version had separate ones, so the tail is dense and not metallic, and it fades in the time the knob says.

use std::f32::consts::TAU;

use crate::kit::*;
use crate::{Unit, speed};

/// One side of a delay.
struct Echo { held: Vec<f32>, at: usize }
impl Echo {
    fn new(ms: f32, rate: f32) -> Self {
        Self { held: vec![0.0; (frames(ms, rate) + 8).next_power_of_two()], at: 0 }
    }
    fn push(&mut self, x: f32) {
        self.at = (self.at + 1) & (self.held.len() - 1);
        self.held[self.at] = x;
    }
    /// 1 is the last one pushed.
    fn back(&self, n: usize) -> f32 {
        self.held[(self.at + 1).wrapping_sub(n.min(self.held.len())) & (self.held.len() - 1)]
    }
    fn between(&self, n: f32) -> f32 {
        let (whole, part) = (n as usize, n.fract());
        let (a, b) = (self.back(whole), self.back(whole + 1));
        a + (b - a) * part
    }
    /// Spreads sound out in time without changing its color.
    fn smear(&mut self, x: f32, n: usize, g: f32) -> f32 {
        let old = self.back(n);
        let new = x + g * old;
        self.push(new);
        old - g * new
    }
}

const LINES: usize = 8;
const SMEARS: usize = 6;

/// What a room is like.
#[derive(Clone, Copy)]
pub struct Plan {
    /// Its delays in milliseconds at size 1, and those that spread the sound before them.
    pub lines: [f32; LINES],
    pub smears: [f32; SMEARS],
    pub size: f32,
    pub wait: f32,
    /// Seconds until 60 dB less, and how much longer lows and how much shorter highs last.
    pub decay: f32,
    pub lows: f32,
    pub highs: f32,
    /// 0 to 1.
    pub damping: f32,
    pub diffusion: f32,
    pub cut: f32,
    /// Milliseconds and hertz.
    pub sway: (f32, f32),
    /// First echoes: how loud, and over how many milliseconds.
    pub early: (f32, f32),
    pub late: f32,
    pub spread: f32,
}

pub const HALL_A: [f32; 8] = [29.7, 33.5, 41.1, 47.6, 53.7, 59.4, 67.3, 73.9];
pub const HALL_B: [f32; 8] = [33.1, 39.7, 45.3, 53.1, 61.5, 71.2, 79.7, 88.3];
pub const PLATE: [f32; 8] = [14.3, 17.9, 22.3, 25.1, 31.7, 35.9, 42.5, 47.1];
pub const ROOM: [f32; 8] = [11.3, 13.9, 16.4, 19.9, 23.7, 27.1, 31.3, 36.5];
pub const LONG: [f32; 8] = [47.3, 53.9, 61.7, 71.5, 79.3, 89.1, 97.7, 109.3];
const DENSE: [f32; 8] = [30.1, 35.7, 41.3, 47.9, 53.1, 59.9, 64.7, 71.3];
const SHORT_SMEARS: [f32; 6] = [1.7, 3.1, 5.0, 7.3, 9.3, 12.7];
const LONG_SMEARS: [f32; 6] = [4.7, 6.1, 9.3, 12.5, 18.3, 23.9];

impl Default for Plan {
    fn default() -> Self {
        Self { lines: HALL_A, smears: SHORT_SMEARS, size: 1.0, wait: 20.0, decay: 2.0, lows: 1.0, highs: 0.6, damping: 0.4, diffusion: 0.7, cut: 80.0, sway: (0.5, 0.45), early: (0.0, 60.0), late: 1.0, spread: 1.0 }
    }
}

/// Where the first echoes are, as shares of their time, for both sides.
const EARLY: [[f32; 8]; 2] = [[0.07, 0.19, 0.31, 0.43, 0.55, 0.67, 0.79, 0.91], [0.11, 0.23, 0.37, 0.49, 0.61, 0.73, 0.85, 0.97]];

pub struct Room {
    rate: f32,
    plan: Plan,
    cut: Filter,
    wait: Line,
    smears: [[Echo; 2]; SMEARS],
    lines: [Echo; LINES],
    /// What is left of each after one round, in the lows, mids and highs.
    left: [[f32; 3]; LINES],
    soft: [[f32; 2]; LINES],
    sway: [f32; LINES],
    turn: f32,
    loud: f32,
}

impl Room {
    pub fn new(rate: f32) -> Self {
        Self {
            rate, plan: Plan::default(), cut: Filter::default(), wait: Line::new(frames(480.0, rate)),
            smears: [0; SMEARS].map(|_| [0; 2].map(|_| Echo::new(32.0, rate))),
            lines: [0; LINES].map(|_| Echo::new(300.0, rate)),
            left: [[0.0; 3]; LINES], soft: [[0.0; 2]; LINES], sway: [0.0; LINES], turn: 0.0, loud: 1.0,
        }
    }

    pub fn build(&mut self, plan: Plan) {
        self.plan = plan;
        self.cut.bend(Shape::HighPass, 0.0, plan.cut, 0.707, self.rate);
        let mut kept = 0.0;
        for (left, ms) in self.left.iter_mut().zip(plan.lines) {
            let round = ms * plan.size * 0.001;
            let after = |seconds: f32| 10f32.powf(-3.0 * round / seconds.max(0.05)).min(0.9995);
            *left = [after(plan.decay * plan.lows), after(plan.decay), after(plan.decay * plan.highs)];
            kept += left[1] * left[1] / LINES as f32;
        }
        // A long room is not louder than a short one.
        self.loud = (1.0 - kept).max(1e-4).sqrt();
    }

    /// Only the room, without the sound itself.
    pub fn run(&mut self, sound: &mut [[f32; 2]]) {
        let (p, rate) = (self.plan, self.rate);
        let deep = 1.0 - (-TAU * 250.0 / rate).exp();
        let bright = 1.0 - (-TAU * (9_000.0 * 0.09f32.powf(p.damping)) / rate).exp();
        let g = 0.3 + p.diffusion * 0.4;
        let smears = p.smears.map(|ms| frames(ms, rate).max(4));
        let sway = frames(1.0, rate) as f32 * p.sway.0;
        let step = TAU * p.sway.1 / rate * sound.len() as f32;
        self.turn = (self.turn + step) % (TAU * 1_000.0);
        // Where each delay sways to until the end of this part.
        let to: [f32; LINES] = std::array::from_fn(|n| ((self.turn * (1.0 + n as f32 * 0.073) + n as f32 * 0.79).sin() + 1.0) * 0.5 * sway);
        let ms = rate * 0.001;
        let lengths = p.lines.map(|l| (l * p.size * ms).min(rate * 0.28));
        let wait = frames(p.wait, rate);
        let taps = EARLY.map(|side| side.map(|t| frames(p.wait + 5.0 + p.early.1 * t, rate)));
        let share = 1.0 / sound.len().max(1) as f32;
        for f in sound {
            self.wait.push(self.cut.run(*f));
            let mut early = [0.0; 2];
            if p.early.0 > 0.0 {
                for (s, e) in early.iter_mut().enumerate() {
                    for (t, n) in taps[s].into_iter().enumerate() {
                        let sign = if t % 3 == 1 { -1.0 } else { 1.0 };
                        *e += self.wait.back(n)[s] * sign * (-0.2 * t as f32).exp() * 0.5;
                    }
                }
            }
            let mut x = self.wait.back(wait);
            for (n, pair) in self.smears.iter_mut().enumerate() {
                for s in 0..2 { x[s] = pair[s].smear(x[s], smears[n] + s * 7, g) }
            }
            let mut all = [0.0; LINES];
            for n in 0..LINES {
                self.sway[n] += (to[n] - self.sway[n]) * share;
                let y = if sway > 0.5 { self.lines[n].between(lengths[n] + self.sway[n]) } else { self.lines[n].back(lengths[n] as usize) };
                let soft = &mut self.soft[n];
                soft[0] += (y - soft[0]) * deep;
                soft[1] += (y - soft[1]) * bright;
                let [low, mid, high] = self.left[n];
                all[n] = low * soft[0] + mid * (soft[1] - soft[0]) + high * (y - soft[1]);
            }
            let together = all.iter().sum::<f32>() * 2.0 / LINES as f32;
            let mut out = [0.0; 2];
            for n in 0..LINES {
                self.lines[n].push(all[n] - together + x[n % 2] * if n % 4 < 2 { 0.5 } else { -0.5 });
                out[n % 2] += all[n] * if (n / 2) % 2 == 0 { 1.0 } else { -1.0 };
            }
            let out = [0, 1].map(|s| out[s] * self.loud * p.late + early[s] * p.early.0);
            let (m, d) = ((out[0] + out[1]) * 0.5, (out[0] - out[1]) * 0.5 * p.spread);
            *f = [m + d, m - d];
        }
    }

    pub fn clear(&mut self) {
        let plan = self.plan;
        self.cut.clear();
        self.wait.clear();
        self.smears.iter_mut().flatten().chain(&mut self.lines).for_each(|e| {
            e.held.fill(0.0);
            e.at = 0;
        });
        (self.soft, self.sway, self.turn) = ([[0.0; 2]; LINES], [0.0; LINES], 0.0);
        self.build(plan);
    }
}

/// A plan from the knobs, and something that is done to the room every few frames.
struct Reverb<const N: usize> {
    room: Room,
    v: [f32; N],
    plan: fn(&[f32; N]) -> Plan,
    /// Which program, how it is shaped, hertz, for those that change with the sound.
    shape: fn(&[f32; N]) -> (Shaped, f32, f32),
    mix: usize,
    level: f32,
    gate: f32,
    turn: f32,
}

#[derive(Clone, Copy, PartialEq)]
enum Shaped { No, Inverse, Gated, Tremolo }

impl<const N: usize> Reverb<N> {
    fn new(rate: f32, mix: usize, plan: fn(&[f32; N]) -> Plan, shape: fn(&[f32; N]) -> (Shaped, f32, f32)) -> Self {
        Self { room: Room::new(rate), v: [0.0; N], plan, shape, mix, level: 0.0, gate: 0.0, turn: 0.0 }
    }
}

impl<const N: usize> Part for Reverb<N> {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
        self.room.build((self.plan)(&self.v));
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let mut wet = [[0.0; 2]; 64];
        let (rate, share, (shape, amount, hertz)) = (self.room.rate, self.v[self.mix] * 0.01, (self.shape)(&self.v));
        let (up, down) = (speed(5.0, rate), speed(40.0 + amount * 400.0, rate));
        let soft = speed(4.0, rate);
        for part in sound.chunks_mut(64) {
            let wet = &mut wet[..part.len()];
            wet.copy_from_slice(part);
            self.room.run(wet);
            for (f, w) in part.iter_mut().zip(wet) {
                if shape != Shaped::No {
                    follow(&mut self.level, f[0].abs().max(f[1].abs()), up, down);
                    let to = match shape {
                        // Grows while the sound itself fades.
                        Shaped::Inverse => 1.0 - (self.level * 4.0).min(1.0) * 0.9,
                        Shaped::Gated => if self.level > 0.01 + 0.04 * (1.0 - amount) { 1.0 } else { 0.0 },
                        _ => {
                            self.turn = (self.turn + TAU * hertz / rate) % TAU;
                            1.0 - amount * (0.5 - 0.5 * self.turn.cos())
                        }
                    };
                    self.gate += (to - self.gate) * soft;
                    *w = w.map(|x| x * self.gate);
                }
                *f = mix(*f, *w, share);
            }
        }
    }
    fn clear(&mut self) {
        self.room.clear();
        (self.level, self.gate, self.turn) = (0.0, 0.0, 0.0);
    }
}

fn plain<const N: usize>(_: &[f32; N]) -> (Shaped, f32, f32) {
    (Shaped::No, 0.0, 0.0)
}

const WAIT: &str = "Time before the room answers";
const CUT: &str = "No lows below this in the room";
const MIX: crate::Param = percent("Mix", 30.0, "How much of the room, and how much of the sound as it was");
const DIFFUSION: &str = "Lower lets you hear single echoes, higher is smooth";
const DAMPING: &str = "Higher is darker, like a room with curtains";

effect!(R224, "mc1.reverb.224", "MC1 Lexicon 224 Digital Reverb", "224 Reverb", Reverb, "The big digital reverb of the late seventies: halls, a plate and a room", [
    choice("Program", &["Hall A", "Hall B", "Plate", "Room"], 0.0, "Which room"),
    knob("Pre Delay", Unit::Ms, 0.0, 250.0, 20.0, WAIT),
    knob("Decay", Unit::Seconds, 0.4, 70.0, 4.1, "How long the room sounds"),
    knob("Size", Unit::Plain, 0.5, 2.0, 1.25, "How big the room is"),
    percent("Diffusion", 70.0, DIFFUSION),
    percent("HF Damping", 45.0, DAMPING),
    knob("LF Cut", Unit::Hz, 20.0, 400.0, 77.0, CUT),
    knob("Bass Mult", Unit::Plain, 0.5, 2.0, 1.25, "How much longer the lows sound"),
    knob("Treble Decay", Unit::Plain, 0.2, 1.0, 0.64, "How much shorter the highs sound"),
    knob("Mod Depth", Unit::Ms, 0.0, 3.0, 1.0, "Moves the echoes a little, for a silky tail"),
    MIX,
], [
    ("Default", &[]),
    ("Small Room", &[(0, 3.0), (1, 5.0), (2, 0.87), (3, 0.88), (4, 50.0), (5, 60.0), (10, 25.0)]),
    ("Large Hall", &[(1, 30.0), (2, 11.5), (3, 1.7), (4, 75.0), (5, 35.0), (7, 1.4), (10, 35.0)]),
    ("Plate", &[(0, 2.0), (1, 10.0), (2, 3.2), (4, 80.0), (5, 30.0), (9, 1.3)]),
], |rate| Reverb::<11>::new(rate, 10, |v| Plan {
    lines: [HALL_A, HALL_B, PLATE, ROOM][which(v[0]).min(3)], wait: v[1], decay: v[2], size: v[3], diffusion: v[4] * 0.01, damping: v[5] * 0.01,
    cut: v[6], lows: v[7], highs: v[8], sway: (v[9], 0.45), ..Plan::default()
}, plain));

effect!(R70, "mc1.reverb.70", "MC1 Lexicon PCM 70 Multi-FX", "70 Multi-FX", Reverb, "Plate and chamber, and reverbs that grow, stop, shimmer or pulse", [
    choice("Algorithm", &["Plate", "Chamber", "Inverse", "Gated", "Chorus+Plate", "Tremolo+Reverb"], 0.0, "Which kind of reverb"),
    knob("Size", Unit::Plain, 0.5, 2.0, 1.25, "How big the room is"),
    knob("Decay", Unit::Seconds, 0.2, 30.0, 1.9, "How long the room sounds"),
    knob("Pre Delay", Unit::Ms, 0.0, 200.0, 10.0, WAIT),
    percent("Diffusion", 70.0, DIFFUSION),
    percent("Shape", 50.0, "How long Inverse and Gated react, and how deep Tremolo is"),
    percent("Spread", 60.0, "How wide the room is"),
    percent("HF Cut", 40.0, DAMPING),
    knob("LF Cut", Unit::Hz, 20.0, 400.0, 77.0, CUT),
    knob("Mod Rate", Unit::Plain, 0.05, 3.0, 1.23, "How often Chorus and Tremolo move in a second"),
    percent("Mod Depth", 30.0, "How much the echoes move"),
    MIX,
], [
    ("Default", &[]),
    ("Small Room", &[(0, 1.0), (1, 0.95), (2, 0.54), (3, 4.0), (6, 40.0), (11, 25.0)]),
    ("Large Hall", &[(1, 1.55), (2, 4.0), (3, 30.0), (4, 80.0), (6, 80.0), (7, 50.0), (11, 35.0)]),
    ("Plate", &[(4, 75.0), (5, 40.0), (7, 35.0)]),
    ("Gated Drums", &[(0, 3.0), (1, 0.9), (2, 2.5), (3, 0.0), (5, 20.0), (11, 45.0)]),
], |rate| Reverb::<12>::new(rate, 11, |v| {
    let way = which(v[0]);
    let deep = if way == 4 { 4.0 } else { 0.8 };
    Plan { lines: if way == 1 { ROOM } else { DENSE }, smears: LONG_SMEARS, size: v[1], decay: v[2], wait: v[3], diffusion: v[4] * 0.01, spread: 0.4 + v[6] * 0.01, damping: v[7] * 0.01, cut: v[8], sway: (v[10] * 0.01 * deep, if way == 4 { v[9] } else { v[9] * 0.4 }), highs: 0.6, ..Plan::default() }
}, |v| (match which(v[0]) { 2 => Shaped::Inverse, 3 => Shaped::Gated, 5 => Shaped::Tremolo, _ => Shaped::No }, v[5] * 0.01, v[9])));

effect!(R96, "mc1.reverb.96", "MC1 Lexicon PCM 96 Stereo Reverb", "96 Reverb", Reverb, "Modern stereo reverb with separate first echoes and tail", [
    choice("Algorithm", &["Concert Hall", "Random Hall", "Random Ambience"], 0.0, "Which kind of room"),
    knob("RT Mid", Unit::Seconds, 0.4, 30.0, 2.8, "How long the room sounds"),
    knob("Size", Unit::Plain, 0.5, 2.0, 1.33, "How big the room is"),
    knob("Pre Delay", Unit::Ms, 0.0, 200.0, 10.0, WAIT),
    percent("ER Level", 40.0, "Loudness of the first echoes"),
    knob("ER Time", Unit::Ms, 0.0, 200.0, 60.0, "Over what time the first echoes come"),
    percent("Late Level", 55.0, "Loudness of the tail"),
    percent("Diffusion", 70.0, DIFFUSION),
    percent("Shape", 50.0, "How much the echoes of the random rooms move"),
    percent("HF Damping", 45.0, DAMPING),
    knob("LF Cut", Unit::Hz, 20.0, 400.0, 77.0, CUT),
    percent("Width", 75.0, "How wide the room is"),
    percent("Mix", 32.0, "How much of the room, and how much of the sound as it was"),
], [
    ("Default", &[]),
    ("Small Room", &[(0, 2.0), (1, 0.76), (2, 0.95), (4, 60.0), (5, 40.0), (6, 30.0), (12, 25.0)]),
    ("Large Hall", &[(1, 5.3), (2, 1.62), (3, 20.0), (4, 30.0), (6, 65.0), (7, 80.0), (11, 85.0), (12, 35.0)]),
    ("Plate", &[(1, 2.25), (2, 1.17), (3, 6.0), (4, 15.0), (6, 60.0), (7, 85.0), (9, 25.0), (12, 30.0)]),
], |rate| Reverb::<13>::new(rate, 12, |v| {
    let way = which(v[0]);
    Plan { lines: [HALL_B, LONG, ROOM][way.min(2)], decay: if way == 2 { v[1] * 0.3 } else { v[1] }, size: v[2], wait: v[3], early: (v[4] * 0.015, v[5] * v[2]), late: v[6] * 0.015, diffusion: v[7] * 0.01, sway: if way == 0 { (0.0, 0.5) } else { (v[8] * 0.03, 0.55) }, damping: v[9] * 0.01, cut: v[10], spread: 0.4 + v[11] * 0.008, ..Plan::default() }
}, plain));

effect!(R480, "mc1.reverb.480", "MC1 Lexicon 480L Random Hall", "480 Reverb", Reverb, "The famous hall of big productions, and its ambience", [
    choice("Algorithm", &["Random Hall", "Random Ambience"], 0.0, "Ambience has only the first echoes"),
    knob("RT Mid", Unit::Seconds, 0.4, 70.0, 5.3, "How long the room sounds"),
    knob("Size", Unit::Plain, 0.5, 2.5, 1.8, "How big the room is"),
    percent("Shape", 50.0, "Takes lows out of the room"),
    percent("Spread", 70.0, "How wide the room is"),
    knob("Pre Delay", Unit::Ms, 0.0, 250.0, 15.0, WAIT),
    knob("ER Time", Unit::Ms, 0.0, 200.0, 60.0, "Over what time the first echoes come"),
    percent("Diffusion", 75.0, DIFFUSION),
    percent("HF Cut", 40.0, DAMPING),
    percent("Bass Boost", 50.0, "How much longer the lows sound"),
    knob("Mod Rate", Unit::Plain, 0.05, 2.0, 0.83, "How often the echoes move in a second"),
    percent("Mod Depth", 40.0, "How much the echoes move"),
    percent("Tail Density", 30.0, "How quickly the tail begins after the first echoes"),
    MIX,
], [
    ("Default", &[]),
    ("Small Room", &[(0, 1.0), (1, 1.12), (2, 1.1), (4, 40.0), (5, 5.0), (6, 30.0), (13, 25.0)]),
    ("Large Hall", &[(1, 11.5), (2, 2.1), (3, 60.0), (4, 85.0), (5, 25.0), (7, 80.0), (9, 60.0), (12, 40.0), (13, 35.0)]),
    ("Plate", &[(1, 3.2), (2, 1.5), (3, 35.0), (5, 7.5), (7, 85.0), (8, 25.0), (12, 50.0)]),
], |rate| Reverb::<14>::new(rate, 13, |v| {
    let hall = which(v[0]) == 0;
    Plan { lines: LONG, smears: LONG_SMEARS, decay: v[1], size: v[2] * (1.0 - v[12] * 0.004), cut: 20.0 + v[3] * 1.6, spread: 0.4 + v[4] * 0.01, wait: v[5], early: (if hall { 0.35 } else { 0.9 }, v[6] * v[2]), diffusion: v[7] * 0.01, damping: v[8] * 0.01, lows: 0.8 + v[9] * 0.01, sway: (v[11] * 0.03, v[10] * 0.5), late: if hall { 0.9 } else { 0.0 }, ..Plan::default() }
}, plain));

effect!(VAULT, "mc1.reverb.vault", "MC1 Tidemark Vault Chambers", "Vault Chambers", Reverb, "Three echo chambers below a studio", [
    choice("Chamber", &["A: Long Bright", "B: Short Dark", "C: Medium"], 0.0, "Which chamber"),
    knob("Decay", Unit::Seconds, 0.5, 6.0, 3.5, "How long the chamber sounds"),
    knob("Pre Delay", Unit::Ms, 0.0, 200.0, 20.0, WAIT),
    percent("Size", 55.0, "How big the chamber is"),
    percent("Damping", 40.0, DAMPING),
    knob("Low Cut", Unit::Hz, 20.0, 400.0, 77.0, CUT),
    percent("Mix", 35.0, "How much of the chamber, and how much of the sound as it was"),
    output(),
], [
    ("Default", &[]),
    ("Vocal Chamber", &[(1, 3.8), (2, 16.0), (3, 60.0), (4, 30.0)]),
    ("Drum Plate", &[(0, 1.0), (1, 2.15), (2, 8.0), (3, 40.0), (4, 65.0), (6, 25.0)]),
], |rate| Vault(Reverb::new(rate, 6, |v| {
    let (lines, long, dark, lows, highs) = [(HALL_A, 1.0, 0.6, 1.1, 0.8), (PLATE, 0.55, 1.0, 1.4, 0.4), (HALL_B, 0.8, 0.7, 1.25, 0.6)][which(v[0]).min(2)];
    Plan { lines, decay: v[1] * long, wait: v[2], size: 0.5 + v[3] * 0.015, damping: v[4] * 0.01 * dark, cut: v[5], lows, highs, diffusion: 0.75, sway: (0.9, 0.45), ..Plan::default() }
}, plain)));

struct Vault(Reverb<8>);
impl Part for Vault {
    fn tune(&mut self, v: &[f32]) {
        self.0.tune(v);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], key: &[[f32; 2]]) {
        self.0.run(sound, key);
        let out = crate::gain(self.0.v[7]);
        for f in sound { *f = f.map(|x| x * out) }
    }
    fn clear(&mut self) {
        self.0.clear();
    }
}
