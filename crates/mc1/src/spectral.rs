// SPDX-License-Identifier: GPL-3.0-or-later
//! Sound as a row of spectra, changed and put together again.

use std::f32::consts::PI;
use std::sync::Arc;

use realfft::{ComplexToReal, RealFftPlanner, RealToComplex, num_complex::Complex32};

pub const SIZE: usize = 1_024;
const HOP: usize = SIZE / 4;
pub const BINS: usize = SIZE / 2 + 1;

pub struct Spectral {
    there: Arc<dyn RealToComplex<f32>>,
    back: Arc<dyn ComplexToReal<f32>>,
    window: Vec<f32>,
    /// Both sides: what came in, and what is being put together.
    into: [Vec<f32>; 2],
    out: [Vec<f32>; 2],
    at: usize,
    time: Vec<f32>,
    bins: [Vec<Complex32>; 2],
    scratch: Vec<Complex32>,
}

impl Spectral {
    pub fn new() -> Self {
        let mut planner = RealFftPlanner::new();
        let (there, back) = (planner.plan_fft_forward(SIZE), planner.plan_fft_inverse(SIZE));
        let scratch = vec![Complex32::default(); there.get_scratch_len().max(back.get_scratch_len())];
        let zeros = || [vec![0.0; SIZE], vec![0.0; SIZE]];
        Self {
            there, back, scratch,
            window: (0..SIZE).map(|i| (PI * (i as f32 + 0.5) / SIZE as f32).sin()).collect(),
            into: zeros(), out: zeros(), at: 0,
            time: vec![0.0; SIZE],
            bins: [vec![Complex32::default(); BINS], vec![Complex32::default(); BINS]],
        }
    }

    pub const fn latency() -> usize {
        SIZE
    }

    pub fn clear(&mut self) {
        self.into.iter_mut().chain(&mut self.out).for_each(|b| b.fill(0.0));
        self.at = 0;
    }

    /// `change` gets the spectrum of both sides every 256 frames.
    pub fn run(&mut self, f: [f32; 2], mut change: impl FnMut(&mut [Vec<Complex32>; 2])) -> [f32; 2] {
        let n = self.at % SIZE;
        let given = [0, 1].map(|s| {
            self.into[s][n] = f[s];
            std::mem::take(&mut self.out[s][n])
        });
        self.at = (self.at + 1) % SIZE;
        if self.at.is_multiple_of(HOP) {
            for s in 0..2 {
                for i in 0..SIZE { self.time[i] = self.into[s][(self.at + i) % SIZE] * self.window[i] }
                let _ = self.there.process_with_scratch(&mut self.time, &mut self.bins[s], &mut self.scratch);
            }
            change(&mut self.bins);
            for s in 0..2 {
                self.bins[s][0].im = 0.0;
                self.bins[s][BINS - 1].im = 0.0;
                let _ = self.back.process_with_scratch(&mut self.bins[s], &mut self.time, &mut self.scratch);
                // Squared sine windows, four on top of each other, are 2.
                for i in 0..SIZE { self.out[s][(self.at + i) % SIZE] += self.time[i] * self.window[i] / (2.0 * SIZE as f32) }
            }
        }
        given
    }
}
