// SPDX-License-Identifier: GPL-3.0-or-later
//! An amp that was captured with Neural Amp Modeler, in the place of one that is worked out from its circuit.

use std::f64::consts::PI;

use nam_rs::{Model, NamModel};

use super::amp::rig::{Cab, Choice, Past, REACH, Rig, dot};
use super::amp::{circuit::{Circuit, Solver}, speaker::Speaker};
use super::files::Sort;
use crate::kit::{Filter, Shape, through_one};
use crate::{gain, smith::Problem};

/// Places between two samples that the change of rates knows.
const FINE: usize = 256;
/// As loud as our own amps.
const LOUD: f32 = -20.0;

/// The last files that were read, as turning a knob needs the same ones again.
#[derive(Default)]
pub struct Shelf {
    /// With its level for a firm strum, in decibels.
    amp: Option<(u32, NamModel, f32)>,
    cabinet: Option<(u32, Vec<f32>)>,
}

impl Shelf {
    fn amp(&mut self, number: u32) -> Result<(&NamModel, f32), Problem> {
        if self.amp.as_ref().is_none_or(|a| a.0 != number) {
            let file = Sort::Amps.find(number).ok_or(Problem::Missing)?;
            let file = NamModel::from_file(file).map_err(|_| Problem::Broken)?;
            let level = strum(&file)?;
            self.amp = Some((number, file, level));
        }
        self.amp.as_ref().map(|a| (&a.1, a.2)).ok_or(Problem::Missing)
    }

    /// For one rate only, as a shelf belongs to one rig.
    pub fn cabinet(&mut self, number: u32, rate: f64) -> Result<&[f32], Problem> {
        if self.cabinet.as_ref().is_none_or(|a| a.0 != number) {
            let file = Sort::Cabinets.find(number).ok_or(Problem::Missing)?;
            self.cabinet = Some((number, super::files::answer(&file, rate).ok_or(Problem::Broken)?));
        }
        self.cabinet.as_ref().map(|a| &a.1[..]).ok_or(Problem::Missing)
    }
}

/// What the highest sample of a capture was in volts, from the level of a full sine.
fn top(file: &NamModel) -> f32 {
    0.774_6 * 10f32.powf(file.input_level_dbu().unwrap_or(12.0) / 20.0) * std::f32::consts::SQRT_2
}

/// How loud a capture answers to the strum our own amps were measured with, as what files say about that is often
/// missing or was measured with another sound.
fn strum(file: &NamModel) -> Result<f32, Problem> {
    let mut model = Model::from_nam(file).map_err(|_| Problem::Broken)?;
    let (rate, top) = (file.expected_sample_rate() as f32, top(file));
    if !(8_000.0..=400_000.0).contains(&rate) { return Err(Problem::Broken) }
    let mut sound: Vec<f32> = (0..(rate * 0.5) as usize).map(|i| {
        let t = i as f32 / rate;
        (1..20).map(|n| {
            let n = n as f32;
            (std::f32::consts::TAU * 110.0 * n * t).sin() * (n * 0.9).sin() / n * (-t * (0.7 + 0.35 * n)).exp()
        }).sum::<f32>() * 0.25 / top
    }).collect();
    model.process_buffer(&mut sound);
    let middle = sound.iter().sum::<f32>() / sound.len() as f32;
    let power = sound.iter().map(|v| (v - middle).powi(2)).sum::<f32>() / sound.len() as f32;
    if power.is_finite() && power > 1e-12 { Ok(10.0 * power.log10()) } else { Err(Problem::Broken) }
}

/// Values between samples: a set of weights for each of many places.
struct Between {
    sets: Vec<Vec<f32>>,
}

impl Between {
    /// `reach` samples to both sides, and nothing above `cut`, as a share of the rate.
    fn new(reach: usize, cut: f64) -> Self {
        Self {
            sets: (0..=FINE).map(|p| {
                let mut set: Vec<f64> = (0..2 * reach).map(|i| {
                    let x = i as f64 - (reach - 1) as f64 - p as f64 / FINE as f64;
                    let y = 2.0 * PI * cut * x;
                    let sinc = if y == 0.0 { 1.0 } else { y.sin() / y };
                    sinc * (x / reach as f64 * PI / 2.0).cos().powi(2)
                }).collect();
                let all: f64 = set.iter().sum();
                set.iter_mut().for_each(|v| *v /= all);
                set.into_iter().map(|v| v as f32).collect()
            }).collect(),
        }
    }

    /// `around` has as many samples as a set; the place is between its two in the middle, from 0 to 1.
    fn get(&self, around: &[f32], place: f64) -> f32 {
        let at = place.clamp(0.0, 1.0) * FINE as f64;
        let n = (at as usize).min(FINE - 1);
        let (a, b) = (dot!(around, &self.sets[n], f32, 8), dot!(around, &self.sets[n + 1], f32, 8));
        a + (b - a) * (at - n as f64) as f32
    }
}

/// Runs the capture at the rate it was made at.
struct Clock {
    /// Samples of the capture for each of ours.
    ratio: f64,
    down: Between,
    up: Between,
    given: Past<f32>,
    made: Past<f32>,
    reach: usize,
    /// Our time, and the capture's next moment, both in our samples and counted from the last of the capture.
    next: f64,
}

pub struct Captured {
    model: Model,
    clock: Option<Clock>,
    /// Without one, the sound is only as late as with one.
    late: [f32; Rig::late()],
    spot: usize,
    push: f32,
    level: f32,
    tone: [Filter; 3],
    speaker: Option<(Solver, f64, f64)>,
    rate: f64,
    cab: Option<Cab>,
}

impl Captured {
    pub fn new(c: &Choice, rate: f64, shelf: &mut Shelf) -> Result<Self, Problem> {
        let (file, loudness) = shelf.amp(c.capture)?;
        let model = Model::from_nam(file).map_err(|_| Problem::Broken)?;
        let own = file.expected_sample_rate();
        let whole = match c.has_cabinet { Some(has) => has, None => file.includes_cab().unwrap_or(false) };
        let top = top(file);
        let clock = ((own - rate).abs() > 0.5).then(|| {
            let ratio = own / rate;
            let reach = ((REACH as f64 * ratio) as usize).clamp(2, REACH);
            Clock {
                ratio, down: Between::new(REACH, 0.46 * ratio.min(1.0)), up: Between::new(reach, 0.46 * (1.0 / ratio).min(1.0)),
                given: Past::new(2 * REACH + 2), made: Past::new(((REACH + 2) as f64 * ratio) as usize + reach + 3), reach, next: 0.0,
            }
        });
        let (db, mut tone) = (|k: f64| (k as f32 * 10.0 - 5.0) * 2.4, [Filter::default(); 3]);
        tone[0].bend(Shape::LowShelf, db(c.knobs.bass), 140.0, 0.7, rate as f32);
        tone[1].bend(Shape::Peak, db(c.knobs.middle), 650.0, 0.6, rate as f32);
        tone[2].bend(Shape::HighShelf, db(c.knobs.treble), 2_400.0, 0.7, rate as f32);
        let speaker = c.speaker();
        let answer = if c.cabinet_file > 0 { Some(shelf.cabinet(c.cabinet_file, rate)?) } else { None };
        // A whole rig needs no second cabinet, unless one is asked for.
        let cab = (!whole || answer.is_some()).then(|| Cab::new(c, &speaker, rate, answer));
        let speaker = (!whole && answer.is_none()).then(|| cone(&speaker, rate));
        let mut it = Self {
            model, clock, late: [0.0; Rig::late()], spot: 0, push: gain((c.knobs.gain as f32 * 10.0 - 5.0) * 3.0) / top,
            level: gain(LOUD - loudness + (c.knobs.master as f32 * 10.0 - 5.0) * 2.0), tone, speaker, rate, cab,
        };
        (0..(rate * 0.05) as usize).for_each(|_| { it.next(0.0); });
        Ok(it)
    }

    pub fn next(&mut self, volts: f32) -> [f32; 3] {
        let x = volts * self.push;
        let y = match &mut self.clock {
            None => {
                let y = self.model.process_sample(x);
                self.spot = (self.spot + 1) % self.late.len();
                std::mem::replace(&mut self.late[self.spot], y)
            }
            Some(c) => {
                c.given.push(x);
                // `next` is how far the capture's next moment lies behind the newest sample that can be looked at.
                c.next += 1.0;
                while c.next >= 1.0 {
                    // It is between the samples REACH + 1 and REACH back, or a little later.
                    let back = c.next - 1.0;
                    let whole = back as usize;
                    let all = c.given.get();
                    let end = all.len() - whole.min(1);
                    let v = c.down.get(&all[end - 2 * REACH..end], 1.0 - (back - whole as f64));
                    c.made.push(self.model.process_sample(v));
                    c.next -= 1.0 / c.ratio;
                }
                // How long the moment that is heard now, 2 * REACH back, was before the last one of the capture.
                let back = (REACH as f64 + 2.0 - c.next - 1.0 / c.ratio) * c.ratio;
                let all = c.made.get();
                let whole = back.ceil().max(0.0) as usize;
                let end = (all.len() + c.reach - whole.max(1)).min(all.len());
                c.up.get(&all[end - 2 * c.reach..end], whole as f64 - back)
            }
        };
        let y = through_one(&mut self.tone, y) * self.level;
        let y = match &mut self.speaker {
            None => y,
            Some((cone, speed, last)) => {
                let now = cone.next(&[f64::from(y)])[0] * *speed;
                ((now - std::mem::replace(last, now)) * self.rate) as f32
            }
        };
        self.cab.as_mut().map_or([y; 3], |c| c.next(y))
    }
}

/// A speaker at an amp that holds its voltage. Gives the cone's speed, with a factor that makes its acceleration in the
/// middle as large as the voltage.
fn cone(s: &Speaker, rate: f64) -> (Solver, f64, f64) {
    let mut c = Circuit::default();
    let i = c.node();
    c.input(i, 0.0);
    let cone = s.connect(&mut c, i, 1.0);
    (c.solver(rate, &[cone]), s.speed(1.0) / s.push(), 0.0)
}
