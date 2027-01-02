// SPDX-License-Identifier: GPL-3.0-or-later
//! Complete amps, from the values printed on well-known circuits.
//!
//! Only the output stage's phase splitter is simplified: it is taken as ideal.

use super::circuit::{Circuit, GROUND, Node, Solver};
use super::speaker::Speaker;
use super::tube::{Pentode, T6L6GC, T12AX7, TEL34};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    /// Two gain stages and scooped tone controls, as in the American amps of the 1960s.
    AmericanClean,
    /// Tone controls driven by a cathode follower, as in the American amps of the late 1950s.
    Tweed,
    /// Three gain stages and a master volume, as in the British amps of the 1980s.
    British,
    /// Transistors: operational amplifiers, with diodes that clip.
    SolidState,
    /// Tubes for bass: deep, and round when it is pushed.
    BassTube,
    /// Transistors for bass, clean until far up.
    BassSolid,
}

/// Every control goes from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Knobs {
    pub gain: f64,
    pub bass: f64,
    pub middle: f64,
    pub treble: f64,
    pub master: f64,
}

impl Default for Knobs {
    fn default() -> Self {
        Self {
            gain: 0.4,
            bass: 0.5,
            middle: 0.5,
            treble: 0.5,
            master: 0.5,
        }
    }
}

/// A volume control for the ear: 15% of its resistance at the middle.
fn audio(turn: f64) -> f64 {
    let base = (0.85f64 / 0.15).powi(2);
    (base.powf(turn.clamp(0.0, 1.0)) - 1.0) / (base - 1.0)
}

/// The parts of a tone control. All four circuits are listed by D. Yeh, "Digital Implementation of Musical
/// Distortion Circuits by Analysis and Simulation" (Stanford, 2009), except the tweed's slope resistor, which
/// is 56k on the maker's drawing.
struct Stack {
    treble: f64,
    bass: f64,
    middle: f64,
    slope: f64,
    c: [f64; 3],
}

const CLEAN: Stack = Stack {
    treble: 250e3,
    bass: 250e3,
    middle: 10e3,
    slope: 100e3,
    c: [250e-12, 100e-9, 47e-9],
};
const TWEED: Stack = Stack {
    treble: 250e3,
    bass: 1e6,
    middle: 25e3,
    slope: 56e3,
    c: [250e-12, 20e-9, 20e-9],
};
const BRITISH: Stack = Stack {
    treble: 220e3,
    bass: 1e6,
    middle: 22e3,
    slope: 33e3,
    c: [470e-12, 22e-9, 22e-9],
};

/// Of the same kind, with typical values for bass.
const BASS: Stack = Stack { treble: 250e3, bass: 1e6, middle: 25e3, slope: 56e3, c: [1000e-12, 100e-9, 47e-9] };

impl Stack {
    /// Gives the treble control's wiper.
    fn connect(&self, c: &mut Circuit, from: Node, k: &Knobs) -> Node {
        let (top, out, low, slope, mid, tap) =
            (c.node(), c.node(), c.node(), c.node(), c.node(), c.node());
        let t = k.treble.clamp(0.0, 1.0);
        let m = k.middle.clamp(0.0, 1.0);
        c.capacitor(from, top, self.c[0]);
        c.resistor(top, out, (1.0 - t) * self.treble);
        c.resistor(out, low, t * self.treble);
        c.resistor(from, slope, self.slope);
        c.capacitor(slope, low, self.c[1]);
        c.resistor(low, mid, audio(k.bass) * self.bass);
        c.resistor(mid, tap, (1.0 - m) * self.middle);
        c.resistor(tap, GROUND, m * self.middle);
        c.capacitor(slope, tap, self.c[2]);
        out
    }
}

/// A gain stage of one 12AX7. Gives its plate.
fn stage(c: &mut Circuit, supply: Node, grid: Node, plate: f64, cathode: f64, bypass: f64) -> Node {
    let (p, k) = (c.node(), c.node());
    c.resistor(supply, p, plate);
    c.resistor(k, GROUND, cathode);
    if bypass > 0.0 {
        c.capacitor(k, GROUND, bypass);
    }
    c.triode(T12AX7, p, grid, k);
    // Between plate and grid, and more by the stage's own gain.
    c.capacitor(p, grid, 2.4e-12);
    p
}

/// A coupling capacitor into a control. Gives its wiper.
fn volume(c: &mut Circuit, from: Node, farads: f64, ohms: f64, turn: f64) -> Node {
    let (top, wiper) = (c.node(), c.node());
    c.capacitor(from, top, farads);
    let share = audio(turn);
    c.resistor(top, wiper, (1.0 - share) * ohms);
    c.resistor(wiper, GROUND, share * ohms);
    wiper
}

/// A tube that follows its grid, and can drive the tone controls. Gives its cathode.
fn follower(c: &mut Circuit, supply: Node, grid: Node) -> Node {
    let k = c.node();
    c.resistor(k, GROUND, 100e3);
    c.triode(T12AX7, supply, grid, k);
    k
}

struct Power {
    tube: Pentode,
    /// Volts, and its resistance and store.
    supply: (f64, f64, f64),
    /// Of the grids, in volts below the cathodes.
    bias: f64,
    /// Of the whole primary for the 8-ohm speaker.
    load: f64,
    /// Volts at one grid for each volt in, and the share of the output taken back.
    drive: f64,
    feedback: f64,
}

#[derive(Clone)]
pub struct Head {
    preamp: Solver,
    power: Solver,
    inputs: Vec<f64>,
    volts: Vec<f64>,
    /// Between the two, in volts out for each in.
    between: f64,
    speed: f64,
    last: f64,
    rate: f64,
    /// Volts at the speaker for each at the power stage's end.
    share: f64,
    /// Volts at the speaker now.
    pub load: f64,
}

impl Head {
    /// `rate` is steps a second: high enough that what clipping adds does not fold back into the sound.
    pub fn new(model: Model, knobs: &Knobs, speaker: &Speaker, rate: f64) -> Self {
        let mut c = Circuit::default();
        let input = c.node();
        c.input(input, 0.0);
        // The input's grid stopper.
        let grid = c.node();
        c.resistor(input, grid, 34e3);
        let mut supplies = Vec::new();
        let (out, power, between) = match model {
            Model::AmericanClean => {
                let b = c.node();
                supplies.push((b, 270.0));
                let p = stage(&mut c, b, grid, 100e3, 1500.0, 25e-6);
                let tone = CLEAN.connect(&mut c, p, knobs);
                let g = c.node();
                let share = audio(knobs.gain);
                c.resistor(tone, g, (1.0 - share) * 1e6);
                c.resistor(g, GROUND, share * 1e6);
                let p = stage(&mut c, b, g, 100e3, 1500.0, 25e-6);
                let out = volume(&mut c, p, 22e-9, 1e6, knobs.master);
                let power = Power {
                    tube: T6L6GC,
                    supply: (430.0, 120.0, 40e-6),
                    bias: 42.0,
                    load: 4000.0,
                    drive: 6.0,
                    feedback: 0.05,
                };
                (out, Some(power), 1.0)
            }
            Model::Tweed => {
                let b = c.node();
                supplies.push((b, 300.0));
                let p = stage(&mut c, b, grid, 100e3, 820.0, 250e-6);
                let g = volume(&mut c, p, 20e-9, 1e6, knobs.gain);
                let p = stage(&mut c, b, g, 100e3, 820.0, 0.0);
                let k = follower(&mut c, b, p);
                let tone = TWEED.connect(&mut c, k, knobs);
                let out = c.node();
                let share = audio(knobs.master);
                c.resistor(tone, out, (1.0 - share) * 1e6);
                c.resistor(out, GROUND, share * 1e6);
                let power = Power {
                    tube: T6L6GC,
                    supply: (430.0, 180.0, 40e-6),
                    bias: 42.0,
                    load: 4000.0,
                    drive: 14.0,
                    feedback: 0.03,
                };
                (out, Some(power), 1.0)
            }
            Model::British => {
                let b = c.node();
                supplies.push((b, 300.0));
                let p = stage(&mut c, b, grid, 100e3, 2700.0, 0.68e-6);
                let g = volume(&mut c, p, 22e-9, 1e6, knobs.gain);
                let p = stage(&mut c, b, g, 100e3, 10e3, 0.0);
                let (a, g) = (c.node(), c.node());
                c.capacitor(p, a, 22e-9);
                c.resistor(a, g, 470e3);
                c.capacitor(a, g, 470e-12);
                c.resistor(g, GROUND, 470e3);
                let p = stage(&mut c, b, g, 100e3, 820.0, 0.0);
                let k = follower(&mut c, b, p);
                let tone = BRITISH.connect(&mut c, k, knobs);
                let out = c.node();
                let share = audio(knobs.master);
                c.resistor(tone, out, (1.0 - share) * 1e6);
                c.resistor(out, GROUND, share * 1e6);
                let power = Power {
                    tube: TEL34,
                    supply: (440.0, 100.0, 50e-6),
                    bias: 38.0,
                    load: 3400.0,
                    drive: 14.0,
                    feedback: 0.03,
                };
                (out, Some(power), 1.0)
            }
            Model::BassTube => {
                let b = c.node();
                supplies.push((b, 300.0));
                let p = stage(&mut c, b, grid, 100e3, 1500.0, 25e-6);
                let g = volume(&mut c, p, 47e-9, 1e6, knobs.gain);
                let p = stage(&mut c, b, g, 100e3, 1500.0, 0.0);
                let k = follower(&mut c, b, p);
                let tone = BASS.connect(&mut c, k, knobs);
                let out = c.node();
                let share = audio(knobs.master);
                c.resistor(tone, out, (1.0 - share) * 1e6);
                c.resistor(out, GROUND, share * 1e6);
                let power = Power { tube: TEL34, supply: (480.0, 50.0, 200e-6), bias: 42.0, load: 3400.0, drive: 14.0, feedback: 0.08 };
                (out, Some(power), 1.0)
            }
            Model::BassSolid => {
                let (m, first) = (c.node(), c.node());
                c.amplifier(grid, m, first);
                c.resistor(first, m, 2e3 + audio(knobs.gain) * 48e3);
                c.resistor(m, GROUND, 1000.0);
                // What the supply allows, reached softly.
                let soft = c.node();
                c.resistor(first, soft, 2200.0);
                c.diodes(soft, GROUND, 2.52e-9, 0.18);
                let buffer = c.node();
                c.amplifier(soft, buffer, buffer);
                let tone = BASS.connect(&mut c, buffer, knobs);
                let out = c.node();
                let share = audio(knobs.master);
                c.resistor(tone, out, (1.0 - share) * 1e6);
                c.resistor(out, GROUND, share * 1e6);
                (out, None, 40.0)
            }
            Model::SolidState => {
                // A gain of 11, then up to 200 with diodes across the output, as in a clipper.
                let (m, first) = (c.node(), c.node());
                c.amplifier(grid, m, first);
                c.resistor(first, m, 10e3);
                c.resistor(m, GROUND, 1000.0);
                let (at, minus, second, clip) = (c.node(), c.node(), c.node(), c.node());
                c.capacitor(first, at, 100e-9);
                c.resistor(at, minus, 10e3);
                c.resistor(second, minus, 1000.0 + audio(knobs.gain) * 220e3);
                c.amplifier(GROUND, minus, second);
                c.resistor(second, clip, 2200.0);
                c.capacitor(clip, GROUND, 10e-9);
                c.diodes(clip, GROUND, 2.52e-9, 0.0453);
                // Followed by a buffer.
                let buffer = c.node();
                c.amplifier(clip, buffer, buffer);
                let tone = CLEAN.connect(&mut c, buffer, knobs);
                let out = c.node();
                let share = audio(knobs.master);
                c.resistor(tone, out, (1.0 - share) * 1e6);
                c.resistor(out, GROUND, share * 1e6);
                (out, None, 260.0)
            }
        };
        for (node, volts) in &supplies {
            c.input(*node, *volts);
        }
        let mut inputs = vec![0.0];
        inputs.extend(supplies.iter().map(|s| s.1));
        let preamp = c.solver(rate, &[out]);
        let share = power.as_ref().map_or(1.0, |p| (8.0 / p.load).sqrt());
        let (power, volts, speed) = match power {
            Some(p) => p.build(speaker, rate),
            None => {
                // A transistor output stage holds its voltage whatever the speaker does.
                let mut c = Circuit::default();
                let i = c.node();
                c.input(i, 0.0);
                let cone = speaker.connect(&mut c, i, 1.0);
                (c.solver(rate, &[cone]), vec![0.0], speaker.speed(1.0))
            }
        };
        Self {
            preamp,
            power,
            inputs,
            volts,
            between,
            speed,
            last: 0.0,
            rate,
            share,
            load: 0.0,
        }
    }

    /// One step: volts from the guitar in, and the cone's acceleration out, in metres a second squared.
    pub fn next(&mut self, volts: f64) -> f64 {
        self.inputs[0] = volts;
        let mut v = self.between * self.preamp.next(&self.inputs)[0];
        if self.volts.len() == 1 {
            // The supply's limits.
            v = v.clamp(-32.0, 32.0);
        }
        self.volts[0] = v;
        let out = self.power.next(&self.volts);
        self.load = out.get(1).copied().unwrap_or(v) * self.share;
        let speed = out[0] * self.speed;
        let made = (speed - self.last) * self.rate;
        self.last = speed;
        made
    }

    /// Steps so far that had no exact answer.
    pub fn stuck(&self) -> usize {
        self.preamp.stuck + self.power.stuck
    }
}

impl Power {
    fn build(&self, speaker: &Speaker, rate: f64) -> (Solver, Vec<f64>, f64) {
        let mut c = Circuit::default();
        let ratio = self.load / 8.0;
        let (input, bias, raw) = (c.node(), c.node(), c.node());
        c.input(input, 0.0);
        c.input(bias, -self.bias);
        c.input(raw, self.supply.0);
        // The supply gives way under load, and recovers.
        let supply = c.node();
        c.resistor(raw, supply, self.supply.1);
        c.capacitor(supply, GROUND, self.supply.2);
        // The splitter: both halves of the signal, less what comes back from the speaker.
        let load = c.node();
        let (sum, one, turned, two) = (c.node(), c.node(), c.node(), c.node());
        c.amplifier(GROUND, sum, one);
        c.resistor(input, sum, 100e3);
        c.resistor(one, sum, 100e3 * self.drive);
        c.resistor(load, sum, 100e3 / (self.feedback / ratio.sqrt() * 8.0));
        c.amplifier(GROUND, turned, two);
        c.resistor(one, turned, 100e3);
        c.resistor(two, turned, 100e3);
        let grids = [one, two].map(|from| {
            let (behind, grid) = (c.node(), c.node());
            c.resistor(from, behind, 40e3);
            c.capacitor(behind, grid, 100e-9);
            c.resistor(grid, bias, 220e3);
            grid
        });
        c.push_pull(self.tube, 0.98, load, [grids[1], grids[0]], supply);
        // The transformer's own inductance, a typical figure, and its losses.
        c.coil(load, GROUND, 25.0);
        c.resistor(load, GROUND, 100e3);
        let cone = speaker.connect(&mut c, load, ratio);
        let volts = vec![0.0, -self.bias, self.supply.0];
        (
            c.solver(rate, &[cone, load, supply]),
            volts,
            speaker.speed(ratio),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::speaker::ALNICO_LARGE;
    use super::*;
    use std::f64::consts::TAU;

    const RATE: f64 = 192_000.0;

    pub const ALL: [Model; 4] = [
        Model::AmericanClean,
        Model::Tweed,
        Model::British,
        Model::SolidState,
    ];

    /// Sizes of the first overtones, from the fundamental up.
    fn overtones(x: &[f64], hz: f64) -> Vec<f64> {
        (1..8)
            .map(|n| {
                let (mut a, mut b) = (0.0, 0.0);
                for (i, v) in x.iter().enumerate() {
                    let w = TAU * hz * n as f64 * i as f64 / RATE;
                    a += v * w.sin();
                    b += v * w.cos();
                }
                2.0 * f64::hypot(a, b) / x.len() as f64
            })
            .collect()
    }

    fn play(model: Model, knobs: &Knobs, volts: f64, hz: f64) -> (Vec<f64>, usize) {
        let mut h = Head::new(model, knobs, &ALNICO_LARGE, RATE);
        let whole = (RATE * 40.0 / hz) as usize;
        let x: Vec<f64> = (0..3 * whole)
            .map(|i| h.next(volts * (TAU * hz * i as f64 / RATE).sin()))
            .collect();
        (overtones(&x[2 * whole..], hz), h.stuck())
    }

    #[test]
    fn they_are_clean_when_low_and_distort_when_high() {
        for m in ALL {
            let mut before = 0.0;
            for (gain, volts) in [(0.2, 0.01), (0.5, 0.1), (1.0, 0.3)] {
                let k = Knobs {
                    gain,
                    ..Default::default()
                };
                let (o, stuck) = play(m, &k, volts, 200.0);
                let bent = o[1..].iter().map(|x| x * x).sum::<f64>().sqrt() / o[0];
                println!(
                    "{m:?} gain {gain}, {volts} V: {:.1} m/s2, {:.2} % distortion",
                    o[0],
                    100.0 * bent
                );
                assert!(stuck == 0 && o[0].is_finite());
                assert!(bent > before);
                if gain == 0.2 {
                    assert!(bent < 0.05);
                }
                before = bent;
            }
        }
    }

    /// Volts at the speaker, as watts into 8 ohms, against what such amps are sold as.
    #[test]
    fn output_stages_give_the_power_they_are_known_for() {
        for (m, tube, watts) in [
            ("two 6L6GC", T6L6GC, 30.0..60.0),
            ("two EL34", TEL34, 35.0..70.0),
        ] {
            let bias = if tube == TEL34 { 38.0 } else { 42.0 };
            let p = Power {
                tube,
                supply: (430.0, 120.0, 40e-6),
                bias,
                load: if tube == TEL34 { 3400.0 } else { 4000.0 },
                drive: 6.0,
                feedback: 0.0001,
            };
            // A plain 8-ohm load, as on a test bench.
            let bench = Speaker {
                re: 8.0,
                le: 1e-7,
                bl: 1e-3,
                ..ALNICO_LARGE
            };
            let (mut s, mut volts, _) = p.build(&bench, RATE);
            let idle = s.next(&volts).to_vec();
            let count = RATE as usize / 2;
            let mut sum = 0.0;
            for i in 0..count {
                volts[0] = bias / 6.0 * (TAU * 1000.0 * i as f64 / RATE).sin();
                let v = s.next(&volts)[1];
                if i >= count / 2 {
                    sum += v * v;
                }
            }
            let made = sum / (count / 2) as f64 / p.load;
            let current = (430.0 - idle[2]) / 120.0 / 2.0;
            println!("{m}: {made:.0} W, {:.0} mA in each at rest", current * 1e3);
            assert!(watts.contains(&made) && s.stuck == 0);
            assert!((0.015..0.055).contains(&current));
        }
    }

    #[test]
    #[ignore = "measures speed: use --release"]
    fn how_fast() {
        for m in ALL {
            let mut h = Head::new(
                m,
                &Knobs {
                    gain: 0.8,
                    ..Default::default()
                },
                &ALNICO_LARGE,
                RATE,
            );
            let clock = std::time::Instant::now();
            for i in 0..RATE as usize {
                h.next(0.2 * (TAU * 110.0 * i as f64 / RATE).sin());
            }
            println!(
                "{m:?}: {:.2} s for a second, {:.1} and {:.1} tries a step, {} stuck",
                clock.elapsed().as_secs_f64(),
                h.preamp.tries as f64 / RATE,
                h.power.tries as f64 / RATE,
                h.stuck()
            );
        }
    }
}
