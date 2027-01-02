// SPDX-License-Identifier: GPL-3.0-or-later
//! Sound by its frequencies: a picture of it, and changes to only some of them.

use std::f32::consts::TAU;
use std::ops::Range;

use dawcast_core::RATE;
use realfft::RealFftPlanner;

/// Frames looked at together: about 85 ms, which tells frequencies 12 Hz apart from each other.
const SIZE: usize = 4096;
const HOP: usize = SIZE / 4;
/// What the picture shows, in hertz, in equal steps for each octave.
pub const LOWEST: f32 = 40.0;
pub const HIGHEST: f32 = 24_000.0;

fn window() -> Vec<f32> {
    (0..SIZE).map(|i| 0.5 - 0.5 * (i as f32 / SIZE as f32 * TAU).cos()).collect()
}

/// Makes the frequencies of `band` louder or quieter inside of `range`. Nothing outside of it changes.
pub fn change_band(frames: &mut [[f32; 2]], range: Range<usize>, band: Range<f32>, by: f32) {
    if range.is_empty() {
        return;
    }
    let mut plan = RealFftPlanner::<f32>::new();
    let (there, back) = (plan.plan_fft_forward(SIZE), plan.plan_fft_inverse(SIZE));
    let (mut bins, mut part, window) = (there.make_output_vec(), vec![0.0; SIZE], window());
    let width = RATE as f32 / SIZE as f32;
    // Soft sides of two bins, so that it doesn't ring.
    let share: Vec<f32> = (0..bins.len()).map(|i| {
        let f = i as f32 * width;
        let inside = (f - band.start).min(band.end - f) / (2.0 * width);
        (inside + 1.0).clamp(0.0, 1.0)
    }).collect();
    // Overlapping squares of the window add up to 1.5.
    let scale = (by - 1.0) / (SIZE as f32 * 1.5);
    let all = range.len();
    let soft = (RATE as usize / 200).min(all / 2).max(1);
    for side in 0..2 {
        let mut change = vec![0.0f32; all];
        // Begins early and ends late enough for every frame to be in four blocks.
        let mut at = range.start as i64 - SIZE as i64 + HOP as i64;
        while at < range.end as i64 {
            for (i, p) in part.iter_mut().enumerate() {
                let frame = usize::try_from(at + i as i64).ok().and_then(|f| frames.get(f));
                *p = frame.map_or(0.0, |f| f[side]) * window[i];
            }
            if there.process(&mut part, &mut bins).is_ok() {
                bins.iter_mut().zip(&share).for_each(|(b, s)| *b *= *s);
                // The first and last have to be real numbers.
                let last = bins.len() - 1;
                (bins[0].im, bins[last].im) = (0.0, 0.0);
                if back.process(&mut bins, &mut part).is_ok() {
                    for (i, p) in part.iter().enumerate() {
                        let to = at + i as i64 - range.start as i64;
                        if let Some(c) = usize::try_from(to).ok().and_then(|t| change.get_mut(t)) {
                            *c += p * window[i] * scale;
                        }
                    }
                }
            }
            at += HOP as i64;
        }
        for (i, c) in change.iter().enumerate() {
            let edge = ((i + 1).min(all - i) as f32 / soft as f32).min(1.0);
            frames[range.start + i][side] += c * edge;
        }
    }
}

/// How loud each frequency is over time: rows from the highest to the lowest, `width` * `height` values from 0, silent, to 255.
/// `first` is the frame at the left edge and `each` the number of frames in a column.
pub fn picture(frames: &[[f32; 2]], first: f64, each: f64, width: usize, height: usize) -> Vec<u8> {
    let mut out = vec![0; width * height];
    if width == 0 || height == 0 {
        return out;
    }
    let there = RealFftPlanner::<f32>::new().plan_fft_forward(SIZE);
    let window = window();
    // The bins of a row, as fractions: between them where a row is narrower than a bin.
    let bin = |row: f32| LOWEST * (HIGHEST / LOWEST).powf(1.0 - row / height as f32) * SIZE as f32 / RATE as f32;
    let rows: Vec<(f32, f32)> = (0..height).map(|r| (bin(r as f32 + 1.0), bin(r as f32))).collect();
    // A column that stands for a long time is looked at in several places.
    let looks = ((each / HOP as f64).ceil() as usize).clamp(1, 4);
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get().div_ceil(2));
    let columns: Vec<usize> = (0..width).collect();
    let column = |x: usize, part: &mut [f32], bins: &mut [realfft::num_complex::Complex<f32>]| -> Vec<u8> {
        let mut loud = vec![0.0f32; bins.len()];
        for look in 0..looks {
            let middle = first + (x as f64 + (look as f64 + 0.5) / looks as f64) * each;
            let from = middle as i64 - SIZE as i64 / 2;
            for side in 0..2 {
                for (i, p) in part.iter_mut().enumerate() {
                    *p = usize::try_from(from + i as i64).ok().and_then(|f| frames.get(f)).map_or(0.0, |f| f[side]) * window[i];
                }
                if there.process(part, bins).is_ok() {
                    loud.iter_mut().zip(&*bins).for_each(|(l, b)| *l = l.max(b.norm_sqr()));
                }
            }
        }
        rows.iter().map(|(low, high)| {
            let last = loud.len() - 1;
            let power = if high - low < 1.0 {
                let (i, rest) = (low.floor(), low.fract());
                let i = (i as usize).min(last);
                loud[i] * (1.0 - rest) + loud[(i + 1).min(last)] * rest
            } else {
                loud[(*low as usize).min(last)..=(*high as usize).min(last)].iter().fold(0.0, |m: f32, l| m.max(*l))
            };
            // A full sine is at 0 dB; -96 dB and less is silent.
            let db = 10.0 * (power.max(1e-20) * (4.0 / SIZE as f32).powi(2)).log10();
            ((db + 96.0) / 96.0 * 255.0).clamp(0.0, 255.0) as u8
        }).collect()
    };
    let done: Vec<(usize, Vec<u8>)> = std::thread::scope(|s| {
        let all: Vec<_> = columns.chunks(width.div_ceil(workers)).map(|c| s.spawn(|| {
            let (mut part, mut bins) = (vec![0.0; SIZE], there.make_output_vec());
            c.iter().map(|x| (*x, column(*x, &mut part, &mut bins))).collect::<Vec<_>>()
        })).collect();
        all.into_iter().filter_map(|t| t.join().ok()).flatten().collect()
    });
    for (x, c) in done {
        c.into_iter().enumerate().for_each(|(y, v)| out[y * width + x] = v);
    }
    out
}
