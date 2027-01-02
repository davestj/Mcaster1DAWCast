// SPDX-License-Identifier: GPL-3.0-or-later
//! What a microphone hears in front of a speaker.
//!
//! The cone is taken as many small sources, each as far from the microphone as it really is. So the place and the
//! distance of the microphone change the sound by themselves. How a paper cone bends, and the microphones' own
//! colour, are typical figures.

use std::f64::consts::{PI, TAU};

const SOUND: f64 = 345.0;
const AIR: f64 = 1.18;
/// Metres: the coil, and how deep a 12-inch cone is.
const COIL: f64 = 0.021;
const DEEP: f64 = 0.055;
/// How fast a bend travels out along the cone, and how much it is smeared for each metre, in seconds.
const BEND: f64 = 600.0;
const SMEAR: f64 = 7.0e-4;
/// The share of the moving weight that is the coil, its tube and the dust cap.
const HUB: f64 = 0.35;
/// The smear of the coil and dust cap themselves: the top of the speaker's range.
const TOP: f64 = 25e-6;
/// Steps a second while the pieces are added up, at least.
const FINE: f64 = 350_000.0;
/// Seconds of answer that are kept.
const LONG: f64 = 0.03;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Moving coil, heart-shaped pattern, with a lift around 6 kHz: the usual one in front of a guitar amp.
    Dynamic,
    /// A ribbon: hears front and back alike and nothing from the sides, and is soft at the top.
    Ribbon,
    /// Even, heart-shaped.
    Condenser,
    /// A moving coil with a large membrane, for the lowest notes: strong below, a dip in the middle.
    Deep,
    /// A condenser with a large membrane and a tube: full below, silky on top.
    Tube,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mic {
    pub kind: Kind,
    /// Metres from the front of the speaker.
    pub away: f64,
    /// Metres from the middle of the cone. The edge is at 0.125.
    pub aside: f64,
    /// Turned towards the middle, in degrees.
    pub angle: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cabinet {
    /// One 12-inch, open at the back.
    Open1,
    /// Two, open at the back.
    Open2,
    /// Four, closed.
    Closed4,
    /// For bass: one 15-inch, and four 10-inch, closed.
    Bass15,
    Bass10s,
}

impl Cabinet {
    /// Middles of the speakers, from the one with the microphone. All get the same signal.
    fn speakers(self) -> &'static [(f64, f64)] {
        match self {
            Self::Open1 | Self::Bass15 => &[(0.0, 0.0)],
            Self::Bass10s => &[(0.0, 0.0), (-0.28, 0.0), (0.0, -0.28), (-0.28, -0.28)],
            Self::Open2 => &[(0.0, 0.0), (-0.33, 0.0)],
            Self::Closed4 => &[(0.0, 0.0), (-0.33, 0.0), (0.0, -0.33), (-0.33, -0.33)],
        }
    }

    /// Closed air behind each speaker, in cubic metres.
    pub fn air(self) -> Option<f64> {
        match self {
            Self::Open1 | Self::Open2 => None,
            Self::Closed4 => Some(0.040),
            Self::Bass15 => Some(0.110),
            Self::Bass10s => Some(0.030),
        }
    }

    pub fn count(self) -> usize {
        self.speakers().len()
    }
}

/// How each kind weighs pressure and the movement of the air, and its own colour.
impl Kind {
    fn pressure(self) -> f64 {
        match self {
            Self::Ribbon => 0.0,
            _ => 0.5,
        }
    }

    /// Hertz where the low end falls away for a distant sound.
    fn low(self) -> f64 {
        match self {
            Self::Dynamic => 120.0,
            Self::Ribbon => 35.0,
            Self::Condenser => 25.0,
            Self::Deep => 35.0,
            Self::Tube => 25.0,
        }
    }
}

/// A peak or dip in a range of notes, by the usual cookbook formula.
fn colour(x: &mut [f64], rate: f64, hz: f64, q: f64, db: f64) {
    let a = 10f64.powf(db / 40.0);
    let (sin, cos) = (TAU * hz / rate).sin_cos();
    let alpha = sin / (2.0 * q);
    let d = 1.0 + alpha / a;
    let b = [(1.0 + alpha * a) / d, -2.0 * cos / d, (1.0 - alpha * a) / d];
    let a = [-2.0 * cos / d, (1.0 - alpha / a) / d];
    let mut s = [0.0; 2];
    for v in x {
        let y = b[0] * *v + s[0];
        s = [b[1] * *v - a[0] * y + s[1], b[2] * *v - a[1] * y];
        *v = y;
    }
}

/// Adds a soft-edged pulse with this area at a time in seconds.
fn pulse(to: &mut [f64], fine: f64, at: f64, wide: f64, area: f64) {
    let (middle, wide) = (at * fine, wide * fine);
    let from = (middle - 4.0 * wide).ceil().max(0.0) as usize;
    let last = ((middle + 4.0 * wide) as usize).min(to.len() - 1);
    let height = area / (wide * TAU.sqrt());
    for (i, v) in to.iter_mut().enumerate().take(last + 1).skip(from) {
        *v += height * (-0.5 * ((i as f64 - middle) / wide).powi(2)).exp();
    }
}

/// The microphone's output, as pressure in pascals for a source ahead of it, after a cone of this area (in square
/// metres) is given an acceleration of 1 m/s² for one step of `rate`.
pub fn answer(cabinet: Cabinet, area: f64, mic: &Mic, nearest: f64, rate: f64) -> Vec<f32> {
    let times = (FINE / rate).ceil().max(1.0) as usize;
    let fine = rate * times as f64;
    let size = (LONG * fine) as usize;
    // Straight from the source, and what gathers because near waves are curved.
    let (mut heard, mut near) = (vec![0.0; size], vec![0.0; size]);
    let edge = (area / PI).sqrt();
    let place = [mic.aside, 0.0, mic.away.max(0.005)];
    let (sin, cos) = mic.angle.to_radians().sin_cos();
    // Towards the speaker, and towards its middle.
    let facing = [-sin, 0.0, -cos];
    let share = mic.kind.pressure();
    // The first sound arrives at once at the nearest microphone, and later at the others.
    let first = nearest.clamp(0.005, place[2]) / SOUND - 6.0 * TOP;
    let mut add = |from: [f64; 3], late: f64, wide: f64, gives: f64| {
        let way = [0, 1, 2].map(|n| from[n] - place[n]);
        let far = way.iter().map(|x| x * x).sum::<f64>().sqrt();
        let ahead = way.iter().zip(&facing).map(|(a, b)| a * b).sum::<f64>() / far;
        let level = AIR * gives / (TAU * far);
        let at = late + far / SOUND - first;
        if at < LONG {
            pulse(
                &mut heard,
                fine,
                at,
                wide,
                level * (share + (1.0 - share) * ahead),
            );
            let bent = level * (1.0 - share) * ahead * SOUND / far;
            pulse(&mut near, fine, at, wide, bent / fine);
        }
    };
    const RINGS: usize = 24;
    const ROUND: usize = 32;
    for (n, (x, y)) in cabinet.speakers().iter().enumerate() {
        // The others are far enough away for fewer pieces.
        let (rings, round) = if n == 0 { (RINGS, ROUND) } else { (12, 16) };
        for r in 0..rings {
            let (a, b) = (
                edge * r as f64 / rings as f64,
                edge * (r + 1) as f64 / rings as f64,
            );
            let middle = 0.5 * (a + b);
            // The dust cap sits in the bottom of the cone and moves with the coil.
            let deep = DEEP * (1.0 - middle.max(COIL) / edge) / (1.0 - COIL / edge);
            let along = along(edge, middle);
            let wide = TOP.hypot(SMEAR * along);
            let gives = PI * (b * b - a * a) / round as f64;
            for k in 0..round {
                let (s, c) = (TAU * (k as f64 + 0.5) / round as f64).sin_cos();
                add(
                    [x + middle * c, y + middle * s, -deep],
                    along / BEND,
                    wide,
                    gives,
                );
            }
        }
        if cabinet.air().is_none() {
            // Behind, it pushes when the front pulls. That comes round the sides of the box, which highs do not.
            for side in [-1.0, 1.0] {
                add(
                    [x + side * 0.28, *y, -0.10],
                    0.30 / SOUND,
                    2.0e-4,
                    -0.5 * area,
                );
            }
        }
    }
    // The curved part gathers over time, down to where the microphone itself stops.
    let keep = (-TAU * 20.0 / fine).exp();
    let mut sum = 0.0;
    for (h, n) in heard.iter_mut().zip(&near) {
        sum = sum * keep + n;
        *h += sum;
    }
    let mut x = after(&heard, &lighter(edge, fine));
    // The microphone's own filters come before the thinning, so that they are the same on every device.
    // The low end, one gentle slope.
    let keep = (-TAU * mic.kind.low() / fine).exp();
    let (mut last, mut y) = (0.0, 0.0);
    for v in &mut x {
        y = keep * (y + *v - last);
        last = *v;
        *v = y;
    }
    match mic.kind {
        Kind::Dynamic => {
            colour(&mut x, fine, 6000.0, 1.0, 6.0);
            colour(&mut x, fine, 15_000.0, 0.8, -8.0);
        }
        Kind::Ribbon => colour(&mut x, fine, 14_000.0, 0.6, -8.0),
        Kind::Condenser => colour(&mut x, fine, 9000.0, 1.0, 2.5),
        Kind::Deep => {
            colour(&mut x, fine, 60.0, 0.9, 5.0);
            colour(&mut x, fine, 450.0, 0.7, -8.0);
            colour(&mut x, fine, 4000.0, 1.2, 5.0);
            colour(&mut x, fine, 14_000.0, 0.7, -12.0);
        }
        Kind::Tube => {
            colour(&mut x, fine, 130.0, 0.6, 3.5);
            colour(&mut x, fine, 2500.0, 0.8, -2.5);
            colour(&mut x, fine, 10_500.0, 0.8, 5.5);
        }
    }
    let mut x = thin(&x, times);
    // Ends softly.
    let count = x.len();
    let fade = count / 5;
    for (i, v) in x.iter_mut().rev().take(fade).enumerate() {
        *v *= 0.5 - 0.5 * (PI * i as f64 / fade as f64).cos();
    }
    x.iter().map(|v| *v as f32).collect()
}

/// How long the way from the coil out along the cone is.
fn along(edge: f64, middle: f64) -> f64 {
    let out = (middle - COIL).max(0.0);
    out * (1.0 + (DEEP / (edge - COIL)).powi(2)).sqrt()
}

/// The higher the note, the less of the cone keeps up with the coil. What is left is lighter and moves more, which
/// is what gives guitar speakers their bite. The answer of the coil, against a cone that moves as one.
fn lighter(edge: f64, fine: f64) -> Vec<f64> {
    let size = (0.003 * fine) as usize;
    let mut weight = vec![0.0; size];
    weight[0] = HUB;
    const RINGS: usize = 48;
    let whole = edge * edge - COIL * COIL;
    for r in 0..RINGS {
        let at = |r: usize| COIL + (edge - COIL) * r as f64 / RINGS as f64;
        let (a, b) = (at(r), at(r + 1));
        let way = along(edge, 0.5 * (a + b));
        let mut ring = vec![0.0; size];
        pulse(&mut ring, fine, way / BEND, SMEAR * way + 1e-6, 1.0);
        let sum: f64 = ring.iter().sum();
        let share = (1.0 - HUB) * (b * b - a * a) / whole / sum;
        weight
            .iter_mut()
            .zip(&ring)
            .for_each(|(w, v)| *w += share * v);
    }
    // Force is weight times acceleration, at every moment, so the acceleration follows step by step.
    let mut out = vec![0.0; size];
    for n in 0..size {
        let past: f64 = (1..=n).map(|k| weight[k] * out[n - k]).sum();
        out[n] = (if n == 0 { 1.0 } else { 0.0 } - past) / weight[0];
    }
    out
}

fn after(x: &[f64], filter: &[f64]) -> Vec<f64> {
    let mut out = vec![0.0; x.len()];
    for (n, v) in x.iter().enumerate().filter(|(_, v)| **v != 0.0) {
        out[n..]
            .iter_mut()
            .zip(filter)
            .for_each(|(o, f)| *o += v * f);
    }
    out
}

/// To the usual rate. The pulses are already softer than that rate allows.
fn thin(x: &[f64], step: usize) -> Vec<f64> {
    x.iter().step_by(step).map(|v| v * step as f64).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;
    const AREA: f64 = 490.9e-4;

    fn level(x: &[f32], hz: f64) -> f64 {
        let (mut a, mut b) = (0.0, 0.0);
        for (i, v) in x.iter().enumerate() {
            let w = TAU * hz * i as f64 / RATE;
            a += *v as f64 * w.cos();
            b += *v as f64 * w.sin();
        }
        20.0 * f64::hypot(a, b).log10()
    }

    fn mic(kind: Kind, away: f64, aside: f64) -> Mic {
        Mic {
            kind,
            away,
            aside,
            angle: 0.0,
        }
    }

    #[test]
    fn far_away_it_is_a_small_piston_in_a_wall() {
        let x = answer(
            Cabinet::Closed4,
            AREA,
            &mic(Kind::Condenser, 6.0, 0.0), 0.0, RATE);
        // Four cones, each giving density times area times acceleration over 2 pi and the distance.
        let one = AIR * AREA / (TAU * 6.0);
        let expected = 20.0 * (4.0 * one).log10();
        let got = level(&x, 150.0);
        println!("{got:.2} and {expected:.2} dB");
        assert!((got - expected).abs() < 0.7);
    }

    #[test]
    fn place_and_distance_change_the_sound_as_they_do_in_a_studio() {
        // The low end and the bite, against the middle.
        let tilt = |m: Mic| {
            let x = answer(Cabinet::Closed4, AREA, &m, 0.0, RATE);
            let over = |from: usize, to: usize| {
                let all = (from..=to).map(|n| 10f64.powf(level(&x, 100.0 * n as f64) / 10.0));
                10.0 * (all.sum::<f64>() / (to - from + 1) as f64).log10()
            };
            let middle = over(5, 10);
            (over(1, 2) - middle, over(30, 60) - middle)
        };
        for kind in [Kind::Dynamic, Kind::Ribbon, Kind::Condenser] {
            for (away, aside) in [
                (0.02, 0.0),
                (0.02, 0.05),
                (0.02, 0.1),
                (0.3, 0.0),
                (1.0, 0.0),
            ] {
                let (low, high) = tilt(mic(kind, away, aside));
                println!(
                    "{kind:?} {away} m away, {aside} aside: lows {low:+.1}, bite {high:+.1} dB"
                );
            }
            // Brighter at the middle than near the edge, and fuller close up.
            assert!(tilt(mic(kind, 0.02, 0.0)).1 > tilt(mic(kind, 0.02, 0.1)).1 + 3.0);
            assert!(tilt(mic(kind, 0.02, 0.0)).0 > tilt(mic(kind, 1.0, 0.0)).0 + 3.0);
        }
    }

    #[test]
    fn a_ribbon_hears_nothing_from_its_side() {
        let front = answer(Cabinet::Closed4, AREA, &mic(Kind::Ribbon, 3.0, 0.0), 0.0, RATE);
        let side = Mic {
            angle: 90.0,
            ..mic(Kind::Ribbon, 3.0, 0.0)
        };
        let side = answer(Cabinet::Closed4, AREA, &side, 0.0, RATE);
        assert!(level(&front, 700.0) > level(&side, 700.0) + 18.0);
    }

    /// Makers give the range of such speakers as 70 Hz to 5 or 5.5 kHz, and all show a lift between 2 and 4 kHz.
    #[test]
    fn the_speaker_has_the_range_of_a_guitar_speaker() {
        // One of them: at a distance, several cancel each other out here and there.
        let x = answer(Cabinet::Open1, AREA, &mic(Kind::Condenser, 1.0, 0.0), 0.0, RATE);
        let at = |hz| level(&x, hz);
        let middle = (at(500.0) + at(700.0) + at(1000.0)) / 3.0;
        for hz in [
            80.0, 120.0, 250.0, 500.0, 1e3, 1.5e3, 2e3, 2.5e3, 3e3, 3.5e3, 4e3, 5e3, 6e3, 7e3, 8e3,
            1e4,
        ] {
            print!("{hz}: {:+.1}, ", at(hz) - middle);
        }
        println!();
        let lift = (at(2000.0) + at(2500.0) + at(3000.0) + at(3500.0)) / 4.0 - middle;
        assert!((2.0..9.0).contains(&lift), "{lift}");
        assert!(at(5000.0) > middle - 10.0 && at(8000.0) < middle - 10.0);
        assert!(at(10_000.0) < middle - 17.0);
    }

    #[test]
    fn every_device_hears_the_same() {
        let m = mic(Kind::Dynamic, 0.03, 0.03);
        let usual = answer(Cabinet::Open2, AREA, &m, 0.0, RATE);
        for rate in [44_100.0, 88_200.0, 96_000.0, 192_000.0] {
            let other = answer(Cabinet::Open2, AREA, &m, 0.0, rate);
            for hz in [100.0, 1000.0, 5000.0] {
                // `level` counts time in samples of RATE.
                let (a, b) = (level(&usual, hz), level(&other, hz * RATE / rate));
                assert!((a - b).abs() < 0.1, "{rate} Hz, {hz}: {a:.2} and {b:.2}");
            }
        }
    }
}
