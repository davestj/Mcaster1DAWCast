// SPDX-License-Identifier: GPL-3.0-or-later
//! Pictures for the windows. They are measured on the effect itself, so they always show what it does.

use crate::{About, db};

/// What comes out for a quiet click, without what comes out for silence, such as noise.
fn click(about: &About, values: &[f32], rate: f32, frames: usize, loud: f32) -> Vec<f32> {
    let run = |first: f32| {
        let mut e = (about.new)(rate);
        e.set(&about.complete(values));
        e.reset();
        let mut sound = vec![0.0; (frames + e.latency()) * 2];
        sound[..2].fill(first);
        sound.chunks_mut(1_024).for_each(|s| e.process(s));
        sound.split_off(e.latency() * 2)
    };
    let (with, without) = (run(loud), run(0.0));
    with.iter().zip(without).map(|(a, b)| (a - b) / loud).collect()
}

/// How much louder these frequencies get on the left and on the right, in decibels.
pub fn answer(about: &About, values: &[f32], hertz: &[f32]) -> Vec<[f32; 2]> {
    const RATE: f32 = 48_000.0;
    let sound = click(about, values, RATE, 4_096, 0.02);
    hertz.iter().map(|h| {
        let (sin, cos) = (std::f64::consts::TAU * f64::from(h / RATE)).sin_cos();
        let (mut re, mut im, mut sum) = (1.0f64, 0.0f64, [0.0f64; 4]);
        for f in sound.as_chunks::<2>().0 {
            for s in 0..2 {
                sum[s * 2] += f64::from(f[s]) * re;
                sum[s * 2 + 1] += f64::from(f[s]) * im;
            }
            (re, im) = (re * cos - im * sin, re * sin + im * cos);
        }
        [0, 1].map(|s| db((sum[s * 2].powi(2) + sum[s * 2 + 1].powi(2)).sqrt() as f32))
    }).collect()
}

/// How a room sounds on: the level of each twentieth of a second after a click, in decibels below the loudest of them.
pub fn tail(about: &About, values: &[f32], parts: usize) -> Vec<f32> {
    // Half the rate is enough for a picture.
    let sound = click(about, values, 24_000.0, parts * 1_200, 0.5);
    let levels: Vec<f32> = sound.chunks(2_400).skip(1).map(|c| c.iter().map(|x| x * x).sum::<f32>().sqrt()).collect();
    let most = levels.iter().fold(1e-9f32, |m, v| m.max(*v));
    levels.iter().map(|v| db(v / most)).collect()
}

/// What becomes of a deep tone: what goes in and what comes out, after it has settled.
pub fn wave(about: &About, values: &[f32], hertz: f32) -> Vec<[f32; 2]> {
    const RATE: f32 = 12_000.0;
    let mut e = (about.new)(RATE);
    e.set(&about.complete(values));
    e.reset();
    let x = |i: usize| (i as f32 * hertz / RATE * std::f32::consts::TAU).sin() * 0.4;
    let mut sound: Vec<f32> = (0..9_600).flat_map(|i| [x(i); 2]).collect();
    sound.chunks_mut(1_024).for_each(|s| e.process(s));
    (8_640..9_600 - e.latency()).map(|i| [x(i), sound[(i + e.latency()) * 2]]).collect()
}
