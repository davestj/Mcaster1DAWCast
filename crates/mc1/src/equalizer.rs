// SPDX-License-Identifier: GPL-3.0-or-later
//! Ten bands, after `fx_parametric_eq.h` of the first Mcaster1DAWCast. Each can also be moved and made wider now;
//! where they start, it sounds the same as then. Formulas from the Audio EQ Cookbook by Robert Bristow-Johnson.

use crate::{About, Effect, Kind, Param, Unit};

pub const BANDS: usize = 10;

const fn level(name: &'static str) -> Param {
    Param { name, unit: Unit::Db, low: -24.0, high: 24.0, normal: 0.0, about: "Louder or quieter around this frequency" }
}
const fn place(name: &'static str, normal: f32) -> Param {
    Param { name, unit: Unit::Hz, low: 20.0, high: 20_000.0, normal, about: "The frequency in the middle of the band" }
}
const fn width(name: &'static str) -> Param {
    Param { name, unit: Unit::Plain, low: 0.2, high: 10.0, normal: 1.0, about: "Higher is narrower" }
}

/// First all levels, then all frequencies, then all widths.
pub static ABOUT: About = About {
    id: "mc1.eq.parametric10",
    name: "MC1 10-Band Parametric EQ",
    short: "Equalizer",
    kind: Kind::Equalizer,
    keyed: None,
    about: "Ten bands to shape the sound, from rumble to air",
    params: &[
        level("Band 1"), level("Band 2"), level("Band 3"), level("Band 4"), level("Band 5"),
        level("Band 6"), level("Band 7"), level("Band 8"), level("Band 9"), level("Band 10"),
        place("Frequency 1", 80.0), place("Frequency 2", 150.0), place("Frequency 3", 400.0), place("Frequency 4", 800.0), place("Frequency 5", 1_500.0),
        place("Frequency 6", 3_000.0), place("Frequency 7", 5_000.0), place("Frequency 8", 8_000.0), place("Frequency 9", 12_000.0), place("Frequency 10", 16_000.0),
        width("Width 1"), width("Width 2"), width("Width 3"), width("Width 4"), width("Width 5"),
        width("Width 6"), width("Width 7"), width("Width 8"), width("Width 9"), width("Width 10"),
    ],
    presets: &[
        ("Flat", &[]),
        ("Broadcast Voice", &[(0, -3.0), (1, -1.0), (4, 1.0), (5, 3.0), (6, 2.0), (7, 1.0), (9, -1.0)]),
        ("Warm Music", &[(0, 3.0), (1, 2.0), (2, 1.0), (6, -1.0), (7, -2.0), (8, -3.0), (9, -3.0)]),
    ],
    new: |rate| Box::new(Equalizer::new(rate)),
};

/// b0, b1, b2, a1, a2.
type Curve = [f64; 5];

fn curve(band: usize, db: f32, hertz: f32, q: f32, rate: f32) -> Curve {
    let a = 10f64.powf(f64::from(db) / 40.0);
    let w = std::f64::consts::TAU * f64::from(hertz.min(rate * 0.49)) / f64::from(rate);
    let (sin, cos) = w.sin_cos();
    let alpha = sin / (2.0 * f64::from(q));
    let side = 2.0 * a.sqrt() * alpha;
    let (up, down) = (a + 1.0, a - 1.0);
    let [b0, b1, b2, a0, a1, a2] = if band == 0 {
        [a * (up - down * cos + side), 2.0 * a * (down - up * cos), a * (up - down * cos - side), up + down * cos + side, -2.0 * (down + up * cos), up + down * cos - side]
    } else if band == BANDS - 1 {
        [a * (up + down * cos + side), -2.0 * a * (down + up * cos), a * (up + down * cos - side), up - down * cos + side, 2.0 * (down - up * cos), up - down * cos - side]
    } else {
        [1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a]
    };
    [b0 / a0, b1 / a0, b2 / a0, a1 / a0, a2 / a0]
}

/// How much louder a frequency gets, in decibels, for the picture of it.
pub fn response(values: &[f32], hertz: f32, rate: f32) -> f32 {
    let w = std::f64::consts::TAU * f64::from(hertz) / f64::from(rate);
    let ((s1, c1), (s2, c2)) = (w.sin_cos(), (2.0 * w).sin_cos());
    (0..BANDS).filter(|b| values.get(b + 2 * BANDS).is_some() && values[*b] != 0.0).map(|b| {
        let [b0, b1, b2, a1, a2] = curve(b, values[b], values[b + BANDS], values[b + 2 * BANDS], rate);
        let size = |x: f64, y: f64, z: f64| (x + y * c1 + z * c2).powi(2) + (y * s1 + z * s2).powi(2);
        (10.0 * (size(b0, b1, b2) / size(1.0, a1, a2)).log10()) as f32
    }).sum()
}

struct Equalizer {
    rate: f32,
    wanted: [f32; BANDS * 3],
    now: [f32; BANDS * 3],
    curves: [Curve; BANDS],
    /// What each band remembers of both sides.
    past: [[[f64; 2]; 2]; BANDS],
    fresh: bool,
}

/// Frames between two small steps towards new settings, so that turning a knob doesn't crackle.
const STEP: usize = 32;

impl Equalizer {
    fn new(rate: f32) -> Self {
        let mut normal = [0.0; BANDS * 3];
        normal.iter_mut().zip(ABOUT.params).for_each(|(n, p)| *n = p.normal);
        let mut e = Self { rate, wanted: normal, now: normal, curves: [[0.0; 5]; BANDS], past: [[[0.0; 2]; 2]; BANDS], fresh: true };
        (0..BANDS).for_each(|b| e.bend(b));
        e
    }

    fn bend(&mut self, b: usize) {
        self.curves[b] = curve(b, self.now[b], self.now[b + BANDS], self.now[b + 2 * BANDS], self.rate);
    }

    fn approach(&mut self) {
        for b in 0..BANDS {
            let parts = [b, b + BANDS, b + 2 * BANDS];
            if parts.iter().all(|i| self.now[*i] == self.wanted[*i]) {
                continue;
            }
            for i in parts {
                let rest = self.wanted[i] - self.now[i];
                // Close enough: also keeps it from creeping forever.
                self.now[i] = if self.fresh || rest.abs() <= 0.001 * self.wanted[i].abs().max(1.0) { self.wanted[i] } else { self.now[i] + rest * 0.15 };
            }
            self.bend(b);
        }
        self.fresh = false;
    }
}

impl Effect for Equalizer {
    fn set(&mut self, values: &[f32]) {
        if values.len() == self.wanted.len() {
            self.wanted.copy_from_slice(values);
        }
    }

    fn process(&mut self, sound: &mut [f32]) {
        for part in sound.chunks_mut(STEP * 2) {
            self.approach();
            for b in 0..BANDS {
                // At 0 dB a band changes nothing, but has to end what it still remembers.
                let past = &mut self.past[b];
                if self.now[b] == 0.0 && past.iter().flatten().all(|p| p.abs() < 1e-12) {
                    *past = [[0.0; 2]; 2];
                    continue;
                }
                let [b0, b1, b2, a1, a2] = self.curves[b];
                for f in part.as_chunks_mut::<2>().0 {
                    for (s, p) in f.iter_mut().zip(past.iter_mut()) {
                        let x = f64::from(*s);
                        let y = b0 * x + p[0];
                        p[0] = b1 * x - a1 * y + p[1];
                        p[1] = b2 * x - a2 * y;
                        *s = y as f32;
                    }
                }
            }
        }
    }

    fn reset(&mut self) {
        self.past = Default::default();
        self.fresh = true;
    }
}
