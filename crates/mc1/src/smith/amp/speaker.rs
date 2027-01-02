// SPDX-License-Identifier: GPL-3.0-or-later
//! Guitar speakers, from their makers' data sheets.

use super::circuit::{Circuit, GROUND, Node};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Speaker {
    /// Resistance of the coil, in ohms, and its inductance, in henries.
    pub re: f64,
    pub le: f64,
    /// Resonance in free air, in hertz, and how lightly the suspension damps it.
    pub fs: f64,
    pub qms: f64,
    /// Moving mass, in kilograms.
    pub mms: f64,
    /// Newtons for each amp.
    pub bl: f64,
    /// Area of the cone, in square metres.
    pub sd: f64,
}

/// A 25-watt alnico 12-inch of the 1950s: Jensen's P12R, 8 ohms.
pub const ALNICO: Speaker = Speaker {
    re: 6.05,
    le: 0.5e-3,
    fs: 80.0,
    qms: 13.07,
    mms: 25.2e-3,
    bl: 5.53,
    sd: 490.9e-4,
};

/// A 50-watt alnico 12-inch with a larger magnet: Jensen's P12N, 8 ohms.
pub const ALNICO_LARGE: Speaker = Speaker {
    re: 6.03,
    le: 0.87e-3,
    fs: 90.0,
    qms: 4.36,
    mms: 30.9e-3,
    bl: 10.62,
    sd: 490.9e-4,
};

/// A 15-inch and a 10-inch for bass. Typical figures of such speakers, not of one maker.
pub const BASS15: Speaker = Speaker { re: 5.5, le: 1.0e-3, fs: 38.0, qms: 6.0, mms: 85.0e-3, bl: 14.5, sd: 856.0e-4 };
pub const BASS10: Speaker = Speaker { re: 5.7, le: 0.6e-3, fs: 52.0, qms: 5.0, mms: 30.0e-3, bl: 11.5, sd: 346.0e-4 };

impl Speaker {
    /// Stiffness of the suspension, in newtons for each metre.
    fn stiffness(&self) -> f64 {
        self.mms * (std::f64::consts::TAU * self.fs).powi(2)
    }

    /// With this much closed air behind it, in cubic metres, which acts as a second spring.
    pub fn in_box(self, volume: f64) -> Self {
        let air = 1.18 * 345.0f64.powi(2) * self.sd * self.sd / volume;
        let stiffer = (1.0 + air / self.stiffness()).sqrt();
        Self {
            fs: self.fs * stiffer,
            // The same losses against a stiffer spring.
            qms: self.qms * stiffer,
            ..self
        }
    }

    /// Adds the speaker between a node and ground, seen through a transformer that multiplies impedance by
    /// `ratio`. Gives the node whose voltage follows the cone's speed: see [`Speaker::speed`].
    pub fn connect(&self, c: &mut Circuit, from: Node, ratio: f64) -> Node {
        let (inside, cone) = (c.node(), c.node());
        let bl2 = self.bl * self.bl;
        c.resistor(from, inside, ratio * self.re);
        c.coil(inside, cone, ratio * self.le);
        // Mass acts as a capacitor, the suspension as a coil and its losses as a resistor.
        c.capacitor(cone, GROUND, self.mms / bl2 / ratio);
        c.coil(cone, GROUND, ratio * bl2 / self.stiffness());
        let w = std::f64::consts::TAU * self.fs;
        c.resistor(cone, GROUND, ratio * bl2 * self.qms / (w * self.mms));
        cone
    }

    /// Acceleration for each volt, between its resonance and where the coil's inductance counts.
    pub fn push(&self) -> f64 {
        self.bl / (self.re * self.mms)
    }

    /// Metres a second for each volt at the node from `connect`.
    pub fn speed(&self, ratio: f64) -> f64 {
        1.0 / (self.bl * ratio.sqrt())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    /// Loudness at 1 W must agree with the usual formula for it, and be near what the data sheet prints. (The P12R's
    /// 1.56 % does not agree with its own other figures, which make 1.07 %.)
    #[test]
    fn they_are_as_loud_as_their_data_sheets_say() {
        const RATE: f64 = 192_000.0;
        for (s, sheet) in [(ALNICO, 93.7), (ALNICO_LARGE, 97.5)] {
            let mut c = Circuit::default();
            let i = c.node();
            c.input(i, 0.0);
            let cone = s.connect(&mut c, i, 1.0);
            let mut run = c.solver(RATE, &[cone]);
            // Above resonance and below where the coil's inductance counts.
            let (hz, mut last, mut top) = (400.0, 0.0, 0.0f64);
            // 1 W into the coil's resistance, as in the definition of the reference efficiency.
            let volts = (2.0 * s.re).sqrt();
            for n in 0..RATE as usize {
                let v = run.next(&[volts * (TAU * hz * n as f64 / RATE).sin()])[0] * s.speed(1.0);
                if n > RATE as usize / 2 {
                    top = top.max((v - last) * RATE);
                }
                last = v;
            }
            // A small piston in a wall sends out this much power.
            let pressure = 1.18 * s.sd * top / TAU / 2f64.sqrt();
            let watts = TAU * pressure * pressure / (1.18 * 345.0);
            let level = 20.0 * (pressure / 20e-6).log10();
            println!("{:.2} % and {level:.1} dB at 1 m", 100.0 * watts);
            let force = s.bl * s.sd / s.mms;
            let formula = 1.18 * force * force / (TAU * 345.0 * s.re);
            assert!((watts / formula - 1.0).abs() < 0.12);
            assert!((level - sheet).abs() < 2.0);
        }
    }

    #[test]
    fn a_closed_box_raises_the_resonance() {
        let s = ALNICO.in_box(0.045);
        // Vas is 54 litres, so the box is a little stiffer than the suspension.
        assert!(
            (s.fs / 80.0 - (1.0f64 + 54.0 / 45.0).sqrt()).abs() < 0.03,
            "{}",
            s.fs
        );
        assert!((s.fs / s.qms - ALNICO.fs / ALNICO.qms).abs() < 1e-9);
    }
}
