// SPDX-License-Identifier: GPL-3.0-or-later
//! What the tests of effects share.
#![allow(dead_code)]

use mc1::About;

pub const RATE: f32 = 48_000.0;

pub fn run(about: &About, values: &[f32], sound: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let mut e = (about.new)(RATE);
    e.set(values);
    e.reset();
    let mut out = sound.as_flattened().to_vec();
    // Uneven blocks, as at the ends of a project.
    for part in out.chunks_mut(2 * 317) {
        e.set(values);
        e.process(part);
    }
    out.as_chunks::<2>().0.to_vec()
}

pub fn tone(hertz: f32, level: f32, frames: usize) -> Vec<[f32; 2]> {
    (0..frames).map(|i| [(i as f64 * f64::from(hertz) / f64::from(RATE) * std::f64::consts::TAU).sin() as f32 * level; 2]).collect()
}

pub fn noise(frames: usize, level: f32) -> Vec<[f32; 2]> {
    let mut x = 7u32;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        (x as f32 / u32::MAX as f32 * 2.0 - 1.0) * level
    };
    (0..frames).map(|_| [next(), next()]).collect()
}

pub fn rms(s: &[[f32; 2]]) -> f32 {
    10.0 * (s.iter().flatten().map(|v| f64::from(*v).powi(2)).sum::<f64>() / (s.len() * 2) as f64).max(1e-20).log10() as f32
}

pub fn top(s: &[[f32; 2]]) -> f32 {
    s.iter().flatten().fold(0.0, |m, v| m.max(v.abs()))
}

/// Highest point, also at eight places between the samples.
pub fn true_peak(s: &[[f32; 2]]) -> f32 {
    let mut most = top(s);
    for part in s.windows(64) {
        if part[28..36].iter().flatten().all(|v| v.abs() < most * 0.6) { continue }
        for n in 1..8 {
            for side in 0..2 {
                let v: f32 = part.iter().enumerate().map(|(i, f)| {
                    let x = (i as f32 - 31.0 - n as f32 / 8.0) * std::f32::consts::PI;
                    f[side] * x.sin() / x * (x / 64.0).cos().powi(2)
                }).sum();
                most = most.max(v.abs());
            }
        }
    }
    most
}
