// SPDX-License-Identifier: GPL-3.0-or-later
//! Amp, speakers and microphones together.

use std::f64::consts::TAU;

use super::head::{Head, Knobs, Model};
use super::mic::{self, Cabinet, Kind, Mic};
use super::speaker::{ALNICO, ALNICO_LARGE, BASS10, BASS15, Speaker};

/// The amp takes at least this many steps a second.
const FAST: f64 = 176_000.0;
/// Samples each side that changing the rate looks at.
pub const REACH: usize = 16;
/// Where the room hears the amp from, in metres.
const AIR: f64 = 1.0;

/// Everything that decides how a rig sounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Choice {
    pub model: Model,
    pub knobs: Knobs,
    pub cabinet: Cabinet,
    pub mics: [Mic; 2],
    /// Numbers of files, or 0: an amp instead of `model`, and a cabinet instead of `cabinet`.
    pub capture: u32,
    pub cabinet_file: u32,
    /// Whether the captured amp has its cabinet in it, if the user knows better than the file.
    pub has_cabinet: Option<bool>,
}

impl Choice {
    pub fn speaker(&self) -> Speaker {
        let one = match (self.cabinet, self.model) {
            (Cabinet::Bass15, _) => BASS15,
            (Cabinet::Bass10s, _) => BASS10,
            (_, Model::Tweed) => ALNICO,
            _ => ALNICO_LARGE,
        };
        self.cabinet.air().map_or(one, |air| one.in_box(air))
    }
}

/// The last values, always in one piece, oldest first.
#[derive(Clone)]
pub struct Past<T> {
    all: Vec<T>,
    long: usize,
    at: usize,
}

impl<T: Copy + Default> Past<T> {
    pub fn new(long: usize) -> Self {
        Self {
            all: vec![T::default(); 2 * long],
            long,
            at: 0,
        }
    }

    pub fn push(&mut self, x: T) {
        self.all[self.at] = x;
        self.all[self.at + self.long] = x;
        self.at = (self.at + 1) % self.long;
    }

    pub fn get(&self) -> &[T] {
        &self.all[self.at..self.at + self.long]
    }
}

/// Adds in lanes, which a processor does several at a time.
macro_rules! dot {
    ($a:expr, $b:expr, $t:ty, $lanes:literal) => {{
        let (a, b): (&[$t], &[$t]) = ($a, $b);
        let mut sums = [0.0; $lanes];
        let (x, y) = (a.chunks_exact($lanes), b.chunks_exact($lanes));
        let rest = x.remainder().iter().zip(y.remainder());
        let rest: $t = rest.map(|(p, q)| p * q).sum();
        for (p, q) in x.zip(y) {
            for i in 0..$lanes {
                sums[i] += p[i] * q[i];
            }
        }
        rest + sums.iter().sum::<$t>()
    }};
}

pub(crate) use dot;

/// Makes microphones at any distance equally loud, so moving one changes the sound and not the volume.
fn even(answer: &mut [f32], rate: f64) {
    const NOTES: usize = 24;
    let power: f64 = (0..NOTES).map(|n| {
        let w = TAU * 70.0 * 60f64.powf(n as f64 / (NOTES - 1) as f64) / rate;
        let (re, im) = answer.iter().enumerate().fold((0.0, 0.0), |(re, im), (i, a)| {
            let (sin, cos) = (w * i as f64).sin_cos();
            (re + f64::from(*a) * cos, im + f64::from(*a) * sin)
        });
        re * re + im * im
    }).sum::<f64>() / NOTES as f64;
    let by = (1.0 / power.max(1e-20).sqrt()) as f32;
    answer.iter_mut().for_each(|a| *a *= by);
}

/// The cabinet with its microphones.
pub struct Cab {
    /// Of both microphones and of the air before the cabinet, last first.
    answers: [Vec<f32>; 3],
    heard: Past<f32>,
    level: f32,
}

impl Cab {
    /// With `file`, a cabinet and its microphone as somebody measured them.
    pub fn new(choice: &Choice, speaker: &Speaker, rate: f64, file: Option<&[f32]>) -> Self {
        let turn = |mut a: Vec<f32>| {
            even(&mut a, rate);
            a.reverse();
            a
        };
        let (answers, level) = if let Some(f) = file {
            let a = turn(f.to_vec());
            ([a.clone(), a.clone(), a], 1.0)
        } else {
            let nearest = choice.mics[0].away.min(choice.mics[1].away);
            let far = Mic { kind: Kind::Condenser, away: AIR, aside: 0.0, angle: 0.0 };
            let answer = |m: &Mic, nearest| turn(mic::answer(choice.cabinet, speaker.sd, m, nearest, rate));
            ([answer(&choice.mics[0], nearest), answer(&choice.mics[1], nearest), answer(&far, AIR)], 1.0 / (choice.cabinet.count() as f32).sqrt())
        };
        let most = answers.iter().map(Vec::len).max().unwrap_or(1);
        Self { heard: Past::new(most), answers, level }
    }

    pub fn next(&mut self, cone: f32) -> [f32; 3] {
        self.heard.push(cone * self.level);
        let heard = self.heard.get();
        std::array::from_fn(|n| {
            let a = &self.answers[n][..];
            dot!(&heard[heard.len() - a.len()..], a, f32, 16)
        })
    }
}

/// Never allocates or waits once it is made, so it can run where the sound is played. Making one takes longer.
pub struct Rig {
    head: Head,
    times: usize,
    /// The low pass on the way up, one set for each step between samples, and on the way down.
    up: Vec<Vec<f64>>,
    down: Vec<f64>,
    given: Past<f64>,
    made: Past<f64>,
    cab: Cab,
    /// Turns volts into what the cabinet of a file expects, if there is one.
    volts: Option<f64>,
    tiny: f64,
}

impl Rig {
    pub fn new(choice: &Choice, rate: f64, file: Option<&[f32]>) -> Self {
        let speaker = choice.speaker();
        let times = (FAST / rate).ceil().max(1.0) as usize;
        let taps = 2 * REACH * times;
        let cut = 0.45 / times as f64;
        // The same from both ends.
        let down: Vec<f64> = (0..=taps).map(|i| {
            let t = i as f64 - taps as f64 / 2.0;
            let y = TAU * cut * t;
            let sinc = if t == 0.0 { 1.0 } else { y.sin() / y };
            let w = TAU * i as f64 / taps as f64;
            2.0 * cut * sinc * (0.42 - 0.5 * w.cos() + 0.08 * (2.0 * w).cos())
        }).collect();
        let long = 2 * REACH + 1;
        let up = (0..times).map(|part| {
            let mut set: Vec<f64> = down[part..].iter().step_by(times).copied().collect();
            set.resize(long, 0.0);
            set.reverse();
            set.iter().map(|v| v * times as f64).collect()
        }).collect();
        let head = Head::new(choice.model, &choice.knobs, &speaker, rate * times as f64);
        let (cab, volts) = (Cab::new(choice, &speaker, rate, file), file.map(|_| speaker.push()));
        let mut rig = Self { head, times, up, given: Past::new(long), made: Past::new(down.len()), down, cab, volts, tiny: 1e-10 };
        // Tubes and supplies come to rest.
        (0..(rate * 0.05) as usize).for_each(|_| { rig.next(0.0); });
        rig
    }

    /// Volts from the guitar in; pascals out at both microphones and in the air, [`Rig::late`] samples later.
    pub fn next(&mut self, volts: f32) -> [f32; 3] {
        // Far below any hiss, but it keeps the numbers from becoming so small that processors slow down.
        self.tiny = -self.tiny;
        self.given.push(f64::from(volts) + self.tiny);
        for part in 0..self.times {
            let v = dot!(self.given.get(), &self.up[part], f64, 8);
            let cone = self.head.next(v);
            self.made.push(self.volts.map_or(cone, |by| self.head.load * by));
        }
        let cone = dot!(self.made.get(), &self.down, f64, 8);
        self.cab.next(cone as f32)
    }

    pub const fn late() -> usize {
        2 * REACH
    }

    pub fn stuck(&self) -> usize {
        self.head.stuck()
    }
}
