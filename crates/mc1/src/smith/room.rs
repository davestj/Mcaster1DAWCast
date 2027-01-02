// SPDX-License-Identifier: GPL-3.0-or-later
//! The room around the amp: first echoes from where its walls are, and a tail as long as such rooms have.

use crate::{gain, speed};

const SOUND: f32 = 345.0;

pub struct Room {
    pub name: &'static str,
    /// Metres: wide, long and high.
    pub size: [f32; 3],
    /// Seconds until it is silent, for lows and for highs. Typical figures.
    pub long: [f32; 2],
}

const fn room(name: &'static str, size: [f32; 3], long: [f32; 2]) -> Room {
    Room { name, size, long }
}

pub const ALL: [Room; 9] = [
    room("Bedroom", [3.5, 4.2, 2.5], [0.38, 0.25]),
    room("Living room", [5.0, 7.0, 2.6], [0.55, 0.40]),
    room("Hallway", [1.8, 16.0, 2.8], [1.5, 1.0]),
    room("Classroom", [8.0, 10.0, 3.2], [0.95, 0.65]),
    room("Auditorium", [22.0, 35.0, 11.0], [2.3, 1.3]),
    room("Small studio", [4.0, 5.2, 3.0], [0.24, 0.18]),
    room("Large live room", [9.0, 13.0, 6.0], [0.95, 0.75]),
    room("Tidemark Tower", [12.0, 18.0, 7.5], [1.4, 1.1]),
    room("Echo chamber", [5.0, 7.0, 3.4], [3.6, 1.8]),
];

pub const NAMES: [&str; 10] = {
    let mut n = ["No room"; 10];
    let mut i = 0;
    while i < 9 { n[i + 1] = ALL[i].name; i += 1; }
    n
};

const ECHOES: usize = 24;
const LINES: usize = 8;

#[derive(Clone, Copy, Default)]
struct Echo {
    late: usize,
    level: [f32; 2],
    /// How much of the highs is left after the walls.
    clear: f32,
}

pub struct Space {
    rate: f32,
    now: (usize, f32),
    /// Changes are made while it is quiet for a moment.
    wanted: (usize, f32),
    open: f32,
    past: Vec<f32>,
    at: usize,
    echoes: [Echo; ECHOES],
    dull: [f32; ECHOES],
    lines: [Vec<f32>; LINES],
    spots: [usize; LINES],
    lengths: [usize; LINES],
    low: [f32; LINES],
    keep: [[f32; 2]; LINES],
    tail: f32,
}

impl Space {
    pub fn new(rate: f32) -> Self {
        let most = (0.16 * rate) as usize;
        Self {
            rate, now: (0, 0.0), wanted: (0, 2.0), open: 0.0, past: vec![0.0; most], at: 0, echoes: [Echo::default(); ECHOES], dull: [0.0; ECHOES],
            lines: std::array::from_fn(|_| vec![0.0; (0.13 * rate) as usize]), spots: [0; LINES], lengths: [1; LINES], low: [0.0; LINES], keep: [[0.0; 2]; LINES], tail: 0.0,
        }
    }

    /// `which` is one of `NAMES`; `away` is where the player stands, in metres from the amp.
    pub fn set(&mut self, which: usize, away: f32) {
        self.wanted = (which.min(ALL.len()), away);
    }

    pub fn clear(&mut self) {
        self.past.fill(0.0);
        self.lines.iter_mut().for_each(|l| l.fill(0.0));
        (self.dull, self.low, self.open) = ([0.0; ECHOES], [0.0; LINES], 0.0);
        self.build();
    }

    fn build(&mut self) {
        self.now = self.wanted;
        let Some(r) = self.now.0.checked_sub(1).and_then(|n| ALL.get(n)) else { return };
        let (rate, [w, l, h]) = (self.rate, r.size);
        let surface = 2.0 * (w * l + w * h + l * h);
        let volume = w * l * h;
        // What the walls take, from how long the room sounds.
        let takes = |t: f32| (0.161 * volume / t / surface).min(0.95);
        let [low, high] = r.long.map(takes);
        let back = (1.0 - low).sqrt();
        let clear = ((1.0 - high) / (1.0 - low)).sqrt().min(1.0);
        // The amp stands before one of the short walls, a little to the side; the player in front of it.
        let amp = [w * 0.42, l.min(4.0) * 0.18, 0.45];
        let you = [(w * 0.55).min(amp[0] + 1.0), (amp[1] + self.now.1).min(l - 0.4), h.min(1.5)];
        let mut all = [(f32::MAX, [0.0f32; 2], 0i32); 125];
        let mut n = 0;
        for x in -2i32..=2 {
            for y in -2i32..=2 {
                for z in -2i32..=2 {
                    let bounces = x.abs() + y.abs() + z.abs();
                    // The image of the amp behind so many walls.
                    let image = |k: i32, side: f32, a: f32| if k.rem_euclid(2) == 0 { k as f32 * side + a } else { k as f32 * side + side - a };
                    let d = [image(x, w, amp[0]) - you[0], image(y, l, amp[1]) - you[1], image(z, h, amp[2]) - you[2]];
                    let far = d.iter().map(|v| v * v).sum::<f32>().sqrt().max(0.5);
                    let aside = (d[0] / far).clamp(-1.0, 1.0);
                    all[n] = (far, [(0.5 - 0.4 * aside).sqrt(), (0.5 + 0.4 * aside).sqrt()], bounces);
                    n += 1;
                }
            }
        }
        all.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let first = all[0].0;
        for (e, (far, sides, bounces)) in self.echoes.iter_mut().zip(all) {
            let late = ((far - first) / SOUND * rate) as usize;
            let level = back.powi(bounces) / far;
            let fits = late < self.past.len();
            *e = Echo { late: late.min(self.past.len() - 1), level: sides.map(|s| if fits { s * level } else { 0.0 }), clear: clear.powi(bounces) };
        }
        // The tail. Its loudness follows from how much the room swallows, compared with the sound at one metre.
        let mean = 4.0 * volume / surface / SOUND;
        let spread = [0.61, 0.73, 0.83, 0.97, 1.09, 1.23, 1.39, 1.53];
        let mut left = 0.0;
        for n in 0..LINES {
            let long = ((mean * spread[n] * 1.3).clamp(0.004, 0.125) * rate) as usize | 1;
            self.lengths[n] = long.min(self.lines[n].len());
            self.keep[n] = r.long.map(|t| gain(-60.0 * long as f32 / rate / t));
            left += self.keep[n][0] * self.keep[n][0] / LINES as f32;
        }
        self.tail = (16.0 * std::f32::consts::PI / (0.161 * volume / r.long[0]) * (1.0 - left)).sqrt() * 0.5;
    }

    /// The sound one metre before the amp in, and what both ears hear.
    pub fn run(&mut self, x: f32) -> [f32; 2] {
        let same = self.now == self.wanted;
        let step = 60.0 / self.rate;
        self.open = if same { (self.open + step).min(1.0) } else { self.open - step };
        if self.open <= 0.0 {
            self.open = 0.0;
            self.build();
        }
        let n = self.past.len();
        self.at = (self.at + 1) % n;
        self.past[self.at] = x;
        if self.now.0 == 0 { return [0.0; 2] }
        let mut out = [0.0; 2];
        let by = speed(0.06, self.rate);
        for (e, d) in self.echoes.iter().zip(&mut self.dull) {
            let y = self.past[(self.at + n - e.late) % n];
            *d += (y - *d) * by;
            let y = *d + (y - *d) * e.clear;
            out[0] += y * e.level[0];
            out[1] += y * e.level[1];
        }
        let mut all: [f32; LINES] = std::array::from_fn(|i| self.lines[i][self.spots[i]]);
        let mean = all.iter().sum::<f32>() * (2.0 / LINES as f32);
        let by = speed(0.08, self.rate);
        // It begins after the first echoes.
        let late = (self.echoes[6].late).min(n - 1);
        let send = self.past[(self.at + n - late) % n] * self.tail;
        for (i, y) in all.iter_mut().enumerate() {
            if i % 2 == 0 { out[0] += *y } else { out[1] += *y }
            let y = &(*y - mean);
            self.low[i] += (*y - self.low[i]) * by;
            let [low, high] = self.keep[i];
            let kept = self.low[i] * low + (*y - self.low[i]) * high;
            self.lines[i][self.spots[i]] = kept + if i < 4 { send } else { -send };
            self.spots[i] = (self.spots[i] + 1) % self.lengths[i];
        }
        out.map(|v| v * self.open)
    }
}
