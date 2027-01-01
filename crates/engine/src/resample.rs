// SPDX-License-Identifier: GPL-3.0-or-later

use std::f64::consts::PI;

/// Taps for each output sample when the rate goes up. Together with `BETA` this
/// keeps everything up to 20 kHz (at 44.1 kHz) and puts aliases below -100 dB.
const TAPS: usize = 144;
const BETA: f64 = 10.06;
/// Middle of the slope, as a part of the lower rate.
const CUTOFF: f64 = 0.4768;

/// Changes the sample rate by an exact fraction, so it never drifts.
pub struct Resampler {
    channels: usize,
    /// Output samples for each `down` input samples.
    up: usize,
    down: usize,
    taps: usize,
    /// `up` filters of `taps` values.
    filters: Vec<f32>,
    /// Input that is still needed, interleaved.
    input: Vec<f32>,
    phase: usize,
}

impl Resampler {
    /// `None` if there is nothing to do, or the rates make no sense.
    pub fn new(from: u32, to: u32, channels: usize) -> Option<Self> {
        if from == to || from == 0 || to == 0 || channels == 0 {
            return None;
        }
        let divisor = gcd(from, to);
        let (up, down) = ((to / divisor) as usize, (from / divisor) as usize);
        let lower = f64::from(to.min(from)) / f64::from(from);
        // Going down, the filter gets longer in the same measure.
        let taps = (TAPS as f64 / lower).ceil() as usize / 2 * 2;
        let half = (taps / 2) as f64;
        let cutoff = CUTOFF * lower;
        let mut filters = Vec::with_capacity(up * taps);
        for phase in 0..up {
            let center = half - 1.0 + phase as f64 / up as f64;
            let filter: Vec<f64> = (0..taps)
                .map(|i| {
                    let x = i as f64 - center;
                    let sinc = if x == 0.0 {
                        2.0 * cutoff
                    } else {
                        (2.0 * PI * cutoff * x).sin() / (PI * x)
                    };
                    let edge = (1.0 - (x / half).powi(2)).max(0.0);
                    sinc * bessel(BETA * edge.sqrt())
                })
                .collect();
            // The same loudness for each filter, or there would be a whistle.
            let sum: f64 = filter.iter().sum();
            filters.extend(filter.iter().map(|v| (v / sum) as f32));
        }
        Some(Self {
            channels,
            up,
            down,
            taps,
            filters,
            // Sound starts in the middle of the first filter: no delay.
            input: vec![0.0; (taps / 2 - 1) * channels],
            phase: 0,
        })
    }

    pub fn process(&mut self, sound: &[f32], out: &mut Vec<f32>) {
        self.input.extend(sound);
        let frames = self.input.len() / self.channels;
        let mut at = 0;
        while at + self.taps <= frames {
            let filter = &self.filters[self.phase * self.taps..][..self.taps];
            for c in 0..self.channels {
                let samples = self.input[at * self.channels + c..]
                    .iter()
                    .step_by(self.channels);
                out.push(filter.iter().zip(samples).map(|(f, s)| f * s).sum());
            }
            self.phase += self.down;
            at += self.phase / self.up;
            self.phase %= self.up;
        }
        // A step is much shorter than a filter, so `at` is inside the input.
        self.input.drain(..at * self.channels);
    }
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

fn bessel(x: f64) -> f64 {
    let mut term = 1.0;
    let mut sum = 1.0;
    for k in 1..40 {
        term *= (x / 2.0 / f64::from(k)).powi(2);
        sum += term;
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, hz: f64, seconds: f64) -> Vec<f32> {
        (0..(f64::from(rate) * seconds) as u32)
            .flat_map(|i| {
                let s = (f64::from(i) / f64::from(rate) * hz * 2.0 * PI).sin() * 0.5;
                [s as f32, -s as f32]
            })
            .collect()
    }

    fn convert(from: u32, to: u32, sound: &[f32], piece: usize) -> Vec<f32> {
        let mut resampler = Resampler::new(from, to, 2).unwrap_or_else(|| panic!("{from} to {to}"));
        let mut out = Vec::new();
        for part in sound.chunks(piece * 2) {
            resampler.process(part, &mut out);
        }
        out
    }

    /// In dB, against what the tone would be at the new rate.
    fn noise(from: u32, to: u32, hz: f64) -> f64 {
        let out = convert(from, to, &tone(from, hz, 0.5), 480);
        let want = tone(to, hz, 0.5);
        let part = 4000..16_000;
        let error: f64 = part
            .clone()
            .map(|i| f64::from(out[i] - want[i]).powi(2))
            .sum();
        let power: f64 = part.map(|i| f64::from(want[i]).powi(2)).sum();
        10.0 * (error / power).log10()
    }

    #[test]
    fn tones_stay_clean() {
        for (from, to) in [
            (44_100, 48_000),
            (48_000, 44_100),
            (96_000, 44_100),
            (22_050, 48_000),
            (48_000, 32_000),
        ] {
            let top = f64::from(from.min(to)) * 0.45;
            for hz in [50.0, 997.0, 5000.0, top] {
                let noise = noise(from, to, hz);
                assert!(noise < -95.0, "{from} to {to}, {hz} Hz: {noise:.0} dB");
            }
        }
    }

    #[test]
    fn what_does_not_fit_disappears() {
        let out = convert(48_000, 32_000, &tone(48_000, 20_000.0, 0.5), 480);
        let loudest = out[2000..20_000].iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(loudest < 0.5e-4, "{loudest}");
    }

    #[test]
    fn length_and_pieces() {
        let sound = tone(44_100, 440.0, 10.0);
        let whole = convert(44_100, 48_000, &sound, 1_000_000);
        assert!(
            (whole.len() as i64 / 2 - 480_000).abs() < 100,
            "{}",
            whole.len()
        );
        for piece in [1, 7, 512] {
            assert!(convert(44_100, 48_000, &sound, piece) == whole);
        }
    }
}
