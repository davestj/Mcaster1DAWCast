// SPDX-License-Identifier: GPL-3.0-or-later
//! The last one on a master: louder, but never over the ceiling, not even between the samples. After `Limiter.cpp` of the
//! first Mcaster1DAWCast, which let go too early and could go over. This one looks ahead and stays down until the peak is out.

use crate::{About, Effect, Kind, Param, Unit, db, gain, speed};

pub static ABOUT: About = About {
    id: "mc1.dynamics.limiter",
    name: "MC1 Brickwall Limiter",
    short: "Limiter",
    kind: Kind::Dynamics,
    keyed: None,
    about: "Makes the whole mix louder and keeps every peak below the ceiling",
    params: &[
        Param { name: "Drive", unit: Unit::Db, low: 0.0, high: 24.0, normal: 0.0, about: "Louder before the ceiling. Two to six decibels are usual." },
        Param { name: "Ceiling", unit: Unit::Db, low: -12.0, high: 0.0, normal: -1.0, about: "The highest true peak. -1 dB is right for streaming and MP3." },
        Param { name: "Release", unit: Unit::Ms, low: 5.0, high: 1_000.0, normal: 50.0, about: "How fast it lets go. Longer is smoother, shorter is louder." },
        Param { name: "Lookahead", unit: Unit::Ms, low: 1.0, high: 10.0, normal: 5.0, about: "How early it begins to turn down before a peak" },
    ],
    presets: &[
        ("Safety", &[]),
        ("Podcast", &[(0, 4.0), (1, -1.5), (2, 120.0)]),
        ("Loud Master", &[(0, 6.0), (2, 80.0)]),
    ],
    new: |rate| Box::new(Limiter::new(rate)),
};

/// Frames of sound needed for the values between two samples.
const TAPS: usize = 32;
/// Places looked at between two samples.
const POINTS: usize = 7;

/// Curves that give the sound at 1/8, 2/8 and so on between the middle two of `TAPS` frames.
fn between() -> [[f32; TAPS]; POINTS] {
    std::array::from_fn(|n| {
        let part = (n + 1) as f32 / (POINTS + 1) as f32;
        let mut all: [f32; TAPS] = std::array::from_fn(|i| {
            let x = (i as f32 - (TAPS / 2 - 1) as f32 - part) * std::f32::consts::PI;
            let window = (x / TAPS as f32).cos().powi(2);
            x.sin() / x * window
        });
        let sum: f32 = all.iter().sum();
        all.iter_mut().for_each(|a| *a /= sum);
        all
    })
}

struct Limiter {
    rate: f32,
    v: [f32; 4],
    drive: f32,
    curves: [[f32; TAPS]; POINTS],
    /// The last frames, twice in a row, so that `TAPS` of them always lie side by side.
    recent: [[f32; TAPS * 2]; 2],
    /// Sound waiting to come out.
    late: Vec<[f32; 2]>,
    /// Gains needed for the frames that come, as a queue whose first is the lowest: gain and frame.
    low: Vec<(f32, u64)>,
    head: usize,
    count: usize,
    /// Those after the release, and the sum of the newest `width` of them, in steps that add up exactly.
    steps: Vec<u32>,
    sum: u64,
    width: usize,
    at: u64,
    hold: f32,
    most: f32,
}

const FINE: f32 = 16_777_216.0;

impl Limiter {
    fn new(rate: f32) -> Self {
        let longest = (rate * 0.01).ceil() as usize;
        Self {
            rate,
            v: [0.0, -1.0, 50.0, 5.0],
            drive: 1.0,
            curves: between(),
            recent: [[0.0; TAPS * 2]; 2],
            late: vec![[0.0; 2]; longest + TAPS / 2],
            low: vec![(1.0, 0); longest + 3],
            head: 0,
            count: 0,
            steps: vec![FINE as u32; longest],
            sum: longest as u64 * FINE as u64,
            width: longest,
            at: 0,
            hold: 1.0,
            most: 0.0,
        }
    }

    /// The highest point at and after the middle frame, also between the samples.
    fn peak(&self) -> f32 {
        let from = (self.at % TAPS as u64) as usize + 1;
        self.recent.iter().map(|side| {
            let part = &side[from..from + TAPS];
            let between = self.curves.iter().map(|c| c.iter().zip(part).map(|(a, b)| a * b).sum::<f32>().abs()).fold(0.0, f32::max);
            between.max(part[TAPS / 2 - 1].abs()).max(part[TAPS / 2].abs())
        }).fold(0.0, f32::max)
    }
}

impl Effect for Limiter {
    fn set(&mut self, values: &[f32]) {
        if values.len() == self.v.len() {
            self.v.copy_from_slice(values);
        }
    }

    fn process(&mut self, sound: &mut [f32]) {
        let [drive, ceiling, release, ahead] = self.v;
        // A hair lower, because between our points it can be a little higher still.
        let (drive, ceiling) = (gain(drive), gain(ceiling - 0.05));
        let (soft, lets_go) = (speed(5.0, self.rate), speed(release, self.rate));
        let longest = self.steps.len();
        let ahead = ((ahead * 0.001 * self.rate) as usize).clamp(1, longest);
        // The average goes over the newest `ahead` gains; the lowest is kept for the whole time the sound waits.
        let window = longest as u64 + 1;
        for f in sound.as_chunks_mut::<2>().0 {
            self.drive += (drive - self.drive) * soft;
            let slot = (self.at % TAPS as u64) as usize;
            for (side, s) in self.recent.iter_mut().zip(f.iter_mut()) {
                *s = if s.is_finite() { *s * self.drive } else { 0.0 };
                (side[slot], side[slot + TAPS]) = (*s, *s);
            }
            let peak = self.peak();
            let needed = if peak > ceiling { ceiling / peak } else { 1.0 };
            let size = self.low.len();
            while self.count > 0 && self.low[(self.head + self.count - 1) % size].0 >= needed {
                self.count -= 1;
            }
            self.low[(self.head + self.count) % size] = (needed, self.at);
            self.count += 1;
            while self.low[self.head].1 + window < self.at {
                self.head = (self.head + 1) % size;
                self.count -= 1;
            }
            let lowest = self.low[self.head].0;
            self.hold = if lowest < self.hold { lowest } else { self.hold + (lowest - self.hold) * lets_go };
            // The average of gains that are all low enough is low enough, and has no corners.
            let place = (self.at % longest as u64) as usize;
            let step = (self.hold * FINE) as u32;
            if self.width == ahead {
                self.sum = self.sum + u64::from(step) - u64::from(self.steps[(place + longest - ahead) % longest]);
                self.steps[place] = step;
            } else {
                self.steps[place] = step;
                self.width = ahead;
                self.sum = (0..ahead).map(|i| u64::from(self.steps[(place + longest - i) % longest])).sum();
            }
            let smooth = (self.sum as f64 / (f64::from(FINE) * ahead as f64)) as f32;
            let wait = self.late.len();
            let out = (self.at % wait as u64) as usize;
            let old = std::mem::replace(&mut self.late[out], *f);
            *f = [old[0] * smooth, old[1] * smooth];
            self.most = self.most.max(-db(smooth));
            self.at += 1;
        }
    }

    fn reset(&mut self) {
        let (v, rate) = (self.v, self.rate);
        self.recent = [[0.0; TAPS * 2]; 2];
        self.late.fill([0.0; 2]);
        self.steps.fill(FINE as u32);
        (self.sum, self.head, self.count, self.at) = (self.width as u64 * FINE as u64, 0, 0, 0);
        (self.hold, self.most, self.drive, self.v, self.rate) = (1.0, 0.0, gain(v[0]), v, rate);
    }

    fn latency(&self) -> usize {
        self.late.len()
    }

    fn reduction(&mut self) -> f32 {
        std::mem::take(&mut self.most)
    }
}
