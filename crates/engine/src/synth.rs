// SPDX-License-Identifier: GPL-3.0-or-later
//! The built-in instruments, from Mcaster1MovieMate.
//!
//! What a note sounds like depends only on how long ago it was struck, so playing can begin anywhere and an export is
//! the same as what was heard.

use std::f32::consts::TAU;
use std::sync::OnceLock;

use dawcast_core::{Instrument, Sounding};

const TABLE: usize = 4096;
/// Nothing is made above this, in Hz: nobody hears it, and it could fold back into what is heard.
const TOP: f64 = 16_000.0;

/// A sine, with a whole turn from 0 to 1.
fn sine(phase: f64) -> f32 {
    static SINE: OnceLock<Vec<f32>> = OnceLock::new();
    let table = SINE.get_or_init(|| (0..=TABLE).map(|i| (i as f32 / TABLE as f32 * TAU).sin()).collect());
    let at = (phase - phase.floor()) * TABLE as f64;
    let i = (at as usize).min(TABLE - 1);
    table[i] + (table[i + 1] - table[i]) * (at - i as f64) as f32
}

/// The same noise every time, whatever the sampling rate.
fn noise(age: f64, seed: u32) -> f32 {
    let mut x = ((age * 44_100.0) as u32).wrapping_mul(0x9E37_79B9) ^ seed.wrapping_mul(0x85EB_CA6B);
    x = (x ^ (x >> 15)).wrapping_mul(0x2C1B_3C6D);
    x = (x ^ (x >> 12)).wrapping_mul(0x297A_2D39);
    (x ^ (x >> 15)) as f32 / u32::MAX as f32 * 2.0 - 1.0
}

/// Noise without its low part.
fn hiss(age: f64, seed: u32) -> f32 {
    (noise(age, seed) - noise(age - 1.0 / 44_100.0, seed)) * 0.5
}

/// Seconds: to full volume, to about a third on the way to the volume held, and the same after letting go.
struct Envelope {
    attack: f32,
    decay: f32,
    hold: f32,
    release: f32,
}

fn envelope(i: Instrument) -> Envelope {
    let (attack, decay, hold, release) = match i {
        Instrument::ElectricPiano => (0.002, 1.4, 0.0, 0.09),
        Instrument::Organ => (0.006, 1.0, 1.0, 0.025),
        Instrument::Bass => (0.003, 0.5, 0.45, 0.04),
        Instrument::Lead => (0.008, 0.4, 0.7, 0.07),
        Instrument::Pad => (0.35, 1.0, 0.9, 0.35),
        Instrument::Bells => (0.001, 1.1, 0.0, 0.5),
        Instrument::Drums => (0.0005, 1.0, 1.0, 0.0),
    };
    Envelope { attack, decay, hold, release }
}

/// After so many times `release`, a note is inaudible.
const GONE: f32 = 7.0;
/// Longest drum sound, in seconds. Drums ring out, however short their note.
const RING: f64 = 1.6;

/// Seconds that notes can be heard after they end.
pub fn tail(i: Instrument) -> f64 {
    if i == Instrument::Drums { RING } else { f64::from(envelope(i).release * GONE) }
}


/// Adds these notes to the sound, which begins at frame `at` of the song.
pub fn play(i: Instrument, notes: &[Sounding], at: u64, rate: u32, out: &mut [f32]) {
    let (env, tail, rate) = (envelope(i), tail(i), f64::from(rate));
    for s in notes {
        let (from, to) = (s.from / rate, s.to / rate);
        let pitch = 440.0 * 2f64.powf((f64::from(s.key) - 69.0) / 12.0);
        let strong = 0.24 * (f32::from(s.velocity) / 127.0).powf(1.6);
        let over = if i == Instrument::Drums { from + tail } else { to + tail };
        let first = (s.from.ceil() as i64 - at as i64).max(0) as usize;
        let held = (to - from) as f32;
        for (n, o) in out.as_chunks_mut::<2>().0.iter_mut().enumerate().skip(first) {
            let age = (at + n as u64) as f64 / rate - from;
            if age + from >= over { break }
            let a = age as f32;
            let [l, r] = if i == Instrument::Drums {
                [drum(s.key, age) * strong * 0.95 * (a / env.attack).min(1.0); 2]
            } else {
                let mut level = strong * (a / env.attack).min(1.0) * (env.hold + (1.0 - env.hold) * (-a / env.decay).exp());
                if a > held { level *= (-(a - held) / env.release).exp() }
                tone(i, pitch, age, f32::from(s.velocity) / 127.0).map(|v| v * level)
            };
            (o[0], o[1]) = (o[0] + l, o[1] + r);
        }
    }
}

/// The first `most` overtones of a saw, each weaker by `soft` than the one before. 
fn saw(pitch: f64, age: f64, most: u32, soft: f32) -> f32 {
    let phase = pitch * age;
    // Each overtone's sine follows from the two before it.
    let (mut before, mut now, twice) = (0.0, sine(phase), 2.0 * sine(phase + 0.25));
    let (mut sum, mut level) = (0.0, 1.0);
    for n in 1..=most.min((TOP / pitch) as u32) {
        sum += now * level / n as f32;
        level *= soft;
        (before, now) = (now, twice * now - before);
    }
    sum
}

fn tone(i: Instrument, pitch: f64, age: f64, velocity: f32) -> [f32; 2] {
    let (phase, a) = (pitch * age, age as f32);
    let one = match i {
        Instrument::ElectricPiano => {
            // High notes get no overtones that wouldn't fit.
            let depth = (1.0 - pitch / 5000.0).max(0.0) as f32;
            let body = sine(phase + (0.22 * velocity * depth * (-a / 0.5).exp() * sine(phase)) as f64);
            let tine = if pitch * 14.0 < TOP { 0.12 * velocity * (-a / 0.06).exp() * sine(phase * 14.0) } else { 0.0 };
            body + tine
        }
        Instrument::Organ => {
            let bars = [(0.5, 0.5), (1.0, 0.7), (1.5, 0.35), (2.0, 0.4), (3.0, 0.25), (4.0, 0.2), (6.0, 0.08), (8.0, 0.1)];
            bars.iter().filter(|b| pitch * b.0 < TOP).map(|b| sine(phase * b.0) * b.1).sum::<f32>() * 0.55
        }
        Instrument::Bass => saw(pitch, age, 12, 0.55 + 0.4 * (-a / 0.12).exp() * velocity) * 0.9 + sine(phase) * 0.4,
        Instrument::Lead => {
            let sway = 0.0016 * sine(age * 5.3) as f64 * (age / 0.5).min(1.0);
            (saw(pitch, age + sway / pitch.max(200.0) * 40.0, 14, 0.93) + saw(pitch * 1.004, age, 14, 0.93)) * 0.42
        }
        Instrument::Pad => {
            let middle = saw(pitch, age, 7, 0.6);
            return [saw(pitch * 0.997, age, 7, 0.6), saw(pitch * 1.003, age, 7, 0.6)].map(|side| (middle + side) * 0.4);
        }
        Instrument::Bells => {
            let parts = [(1.0, 1.0, 1.0f32), (2.76, 0.5, 0.45), (5.4, 0.25, 0.2), (8.93, 0.12, 0.1)];
            parts.iter().filter(|p| pitch * p.0 < TOP).map(|p| sine(phase * p.0) * p.1 * (-a / p.2).exp()).sum()
        }
        Instrument::Drums => 0.0,
    };
    [one; 2]
}

/// Drums where other programs and keyboards expect them.
fn drum(key: u8, age: f64) -> f32 {
    let a = age as f32;
    let fall = |t: f32| (-a / t).exp();
    // A tone that drops from `high` above its pitch, with the turns it has made by now.
    let drop = |pitch: f64, high: f64, t: f64| sine(pitch * age + high * t * (1.0 - (-age / t).exp()));
    match key {
        ..=36 => drop(48.0, 190.0, 0.035) * fall(0.18) * 1.5 + hiss(age, 1) * fall(0.004) * 0.6,
        38 | 40 => drop(185.0, 90.0, 0.02) * fall(0.08) * 0.7 + noise(age, 2) * fall(0.075) * 0.6,
        37 => (sine(1700.0 * age) + hiss(age, 3)) * fall(0.012) * 0.7,
        39 => {
            // A few hands, not quite together.
            let bursts: f32 = [0.0, 0.011, 0.023].iter().filter(|b| age >= **b).map(|b| (-(a - *b as f32) / 0.006).exp()).sum();
            hiss(age, 4) * (bursts * 0.7 + fall(0.09) * 0.6)
        }
        42 | 44 => hiss(age, 5) * fall(if key == 42 { 0.025 } else { 0.04 }) * 0.9,
        46 => hiss(age, 5) * fall(0.17) * 0.8,
        49 | 52 | 55 | 57 => hiss(age, 6) * fall(0.42) * 0.9,
        51 | 53 | 59 => (hiss(age, 7) * 0.45 + sine(5200.0 * age) * 0.1 + sine(7430.0 * age) * 0.07) * fall(0.32),
        41 | 43 | 45 | 47 | 48 | 50 => {
            let pitch = 78.0 + (key - 41) as f64 * 11.0;
            drop(pitch, pitch * 0.9, 0.04) * fall(0.2) * 1.1
        }
        _ => sine(420.0 * 2f64.powf((key as f64 - 60.0) / 24.0) * age) * fall(0.05) * 0.8,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_instrument_plays_in_time_and_in_tune() {
        // An A at half a second, for half a second.
        let note = [Sounding { from: 24_000.0, to: 48_000.0, key: 69, velocity: 127 }];
        for i in Instrument::ALL {
            let name = i.name();
            let mut out = vec![0.0; 192_000];
            play(i, &note, 0, 48_000, &mut out);
            let peak = |a: usize, b: usize| out[a * 2..b * 2].iter().fold(0f32, |m, s| m.max(s.abs()));
            assert_eq!(peak(0, 24_000), 0.0, "{name} waits");
            assert!((0.05..0.6).contains(&peak(24_000, 48_000)), "{name}: {}", peak(24_000, 48_000));
            // The same when it begins somewhere in the middle, in blocks of any size.
            let mut part = vec![0.0; 120_000];
            part.chunks_mut(666).enumerate().for_each(|(n, b)| play(i, &note, 30_001 + n as u64 * 333, 48_000, b));
            assert!(part == out[60_002..180_002], "{name}");
            if i == Instrument::Drums { continue }
            let gone = 48_000 + (tail(i) * 48_000.0) as usize + 1;
            assert!(gone >= 96_000 || peak(gone, 96_000) == 0.0, "{name} ends");
            let jump = |a: usize, b: usize| out[a * 2..b * 2].windows(4).step_by(2).map(|w| (w[2] - w[0]).abs()).fold(0f32, f32::max);
            assert!(jump(47_900, 48_100) <= jump(30_000, 47_900) * 1.2, "{name} clicks");
            let at = |hz: f64| {
                let (mut re, mut im) = (0.0, 0.0);
                for (n, f) in out[54_000..92_400].as_chunks::<2>().0.iter().enumerate() {
                    let (s, c) = (std::f64::consts::TAU * hz * n as f64 / 48_000.0).sin_cos();
                    (re, im) = (re + f64::from(f[0]) * c, im + f64::from(f[0]) * s);
                }
                re.hypot(im)
            };
            assert!([415.3, 430.0, 450.0, 466.2].iter().all(|hz| at(*hz) < at(440.0) * 0.5), "{name} is out of tune");
        }
    }
}
