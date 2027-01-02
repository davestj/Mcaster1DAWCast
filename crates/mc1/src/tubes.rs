// SPDX-License-Identifier: GPL-3.0-or-later
//! Tubes and microphones. Different on purpose: the distortion has no digital mirror tones, and the input starts at the
//! level of a track, not of a microphone.

use crate::kit::*;
use crate::{Unit, db, gain, speed};

const LOW_CUT: &str = "Takes away rumble below this";

effect!(TUBE, "mc1.channel.tube", "MC1 Tube Mic Preamp", "Tube Preamp", Channel, "Two tubes and a transformer, from clean to crunchy", [
    knob("Input Gain", Unit::Db, 0.0, 60.0, 6.0, "How hard the sound goes into the tubes"),
    percent("Drive", 30.0, "How much the tubes distort"),
    percent("Warmth", 50.0, "Even harmonics, the warm ones"),
    knob("Presence", Unit::Db, -6.0, 6.0, 2.0, "Closer or further away, around 3.5 kHz"),
    knob("Low Cut", Unit::Hz, 20.0, 300.0, 80.0, LOW_CUT),
    percent("Transformer", 40.0, "Fuller lows and a rounder sound"),
    knob("Bias", Unit::Percent, -50.0, 50.0, 0.0, "Moves the working point of the tubes, for more even harmonics"),
    percent("Sag", 20.0, "The power supply gives way when it gets loud, like a soft compressor"),
    knob("Air", Unit::Db, 0.0, 12.0, 1.0, "Highs above 12 kHz"),
    knob("Output", Unit::Db, -60.0, 10.0, 0.0, "Level at the end"),
], [
    ("Clean Preamp", &[(0, 3.0), (1, 10.0), (2, 20.0), (5, 10.0), (7, 10.0)]),
    ("Warm Vocal", &[(0, 9.0), (1, 40.0), (2, 65.0), (3, 3.0), (5, 45.0), (6, 5.0), (7, 25.0), (8, 4.6)]),
    ("Vintage Crunch", &[(0, 15.0), (1, 75.0), (2, 80.0), (3, 1.0), (5, 70.0), (6, 10.0), (7, 50.0), (8, 2.0)]),
    ("Radio Broadcast", &[(3, 4.0), (5, 30.0), (7, 15.0), (8, 6.0)]),
    ("Acoustic Guitar", &[(0, 3.0), (1, 20.0), (2, 35.0), (5, 25.0), (8, 7.0)]),
], Tube::new);

pub struct Tube { rate: f32, v: [f32; 10], low: Filter, body: Filter, eq: [Filter; 2], tubes: [Warm; 3], sag: f32, top: Ceiling, most: f32 }
impl Tube {
    pub fn new(rate: f32) -> Self {
        Self { rate, v: [0.0; 10], low: Filter::default(), body: Filter::default(), eq: Default::default(), tubes: Default::default(), sag: 0.0, top: Ceiling::default(), most: 1.0 }
    }
}
impl Part for Tube {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
        self.low.bend(Shape::HighPass, 0.0, v[4], 0.707, self.rate);
        self.body.bend(Shape::LowShelf, v[5] * 0.03, 80.0, 0.707, self.rate);
        self.eq[0].bend(Shape::Peak, v[3], 3_500.0, 1.2, self.rate);
        self.eq[1].bend(Shape::HighShelf, v[8], 12_000.0, 0.707, self.rate);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let v = self.v;
        let (drive, lean) = (v[1] * 0.01, v[2] * 0.006 + v[6] * 0.008);
        let ([fast, slow], lets_go) = (speeds(5.0, 200.0, self.rate), speed(80.0, self.rate));
        // Louder into the tubes, and most of that taken back after them.
        let (up, out) = (gain(v[0]), gain(v[9] - v[0] * 0.5));
        for f in sound {
            let x = self.low.run(*f).map(|x| x * up);
            follow(&mut self.sag, x[0].abs().max(x[1].abs()), fast, slow);
            let give = 1.0 / (1.0 + self.sag.min(2.0) * v[7] * 0.008);
            self.most = self.most.min(give);
            let x = [0, 1].map(|s| {
                let y = self.tubes[0].run(s, x[s] * give, 0.15 + drive * 1.6, lean);
                self.tubes[1].run(s, y, 0.1 + drive * 0.6, -lean * 0.4)
            });
            let x = self.body.run(x);
            let x = [0, 1].map(|s| self.tubes[2].run(s, x[s], 0.05 + v[5] * 0.005, 0.0));
            *f = self.top.run(through(&mut self.eq, x).map(|x| x * out), 0.985, lets_go);
        }
    }
    fn clear(&mut self) {
        *self = Self { v: self.v, ..Self::new(self.rate) };
        let v = self.v;
        self.tune(&v);
    }
    fn reduction(&mut self) -> f32 {
        -db(std::mem::replace(&mut self.most, 1.0))
    }
}

effect!(CASTER, "mc1.channel.castertube", "MC1 CasterTube Vocal", "CasterTube", Channel, "Tube channel made for voices, from bass to soprano", [
    knob("Input Gain", Unit::Db, 0.0, 60.0, 6.0, "How hard the voice goes into the tube"),
    percent("Tube Drive", 35.0, "How much the tube distorts"),
    percent("Tube Character", 50.0, "Modern to the left, vintage to the right"),
    percent("Sustain", 40.0, "A soft compressor that holds words longer"),
    choice("Vocal Range", &["Bass", "Baritone", "Tenor", "Alto", "Soprano"], 2.0, "Moves all the filters to this voice"),
    percent("Depth", 30.0, "Chest and weight"),
    percent("Warmth", 50.0, "Body"),
    percent("Presence", 40.0, "Clear words"),
    percent("Silk", 30.0, "Smooths harsh highs"),
    percent("De-Ess", 25.0, "Softens S sounds"),
    knob("Air", Unit::Db, 0.0, 8.0, 2.0, "Highs above 14 kHz"),
    knob("Low Cut", Unit::Hz, 40.0, 300.0, 80.0, LOW_CUT),
    percent("Transformer", 35.0, "Fuller lows and a rounder sound"),
    knob("Output", Unit::Db, -60.0, 10.0, 0.0, "Level at the end"),
], [
    ("Clean Voice", &[(0, 3.0), (1, 15.0), (2, 20.0), (3, 20.0), (5, 15.0), (6, 30.0), (7, 30.0), (8, 20.0)]),
    ("Warm Baritone", &[(1, 40.0), (2, 60.0), (3, 50.0), (4, 1.0), (5, 55.0), (6, 70.0), (7, 35.0), (8, 40.0), (9, 30.0), (10, 3.0), (12, 45.0)]),
    ("Bright Soprano", &[(0, 3.0), (1, 25.0), (2, 30.0), (3, 45.0), (4, 4.0), (5, 20.0), (6, 35.0), (7, 60.0), (8, 50.0), (9, 45.0), (10, 4.0)]),
    ("Podcast Host", &[(1, 30.0), (2, 45.0), (3, 60.0), (5, 40.0), (6, 55.0), (7, 50.0), (8, 35.0), (9, 35.0), (10, 3.0), (11, 77.0)]),
    ("Vintage Radio", &[(0, 12.0), (1, 55.0), (2, 85.0), (3, 70.0), (5, 60.0), (6, 75.0), (7, 30.0), (8, 60.0), (9, 20.0), (11, 114.0), (12, 60.0)]),
    ("Streaming Live", &[(0, 5.0), (1, 25.0), (2, 35.0), (3, 55.0), (5, 35.0), (6, 45.0), (7, 55.0), (9, 40.0), (10, 3.0), (11, 96.0), (12, 30.0)]),
], |rate| Caster { rate, v: [0.0; 14], eq: Default::default(), silk: Filter::default(), hiss: Hiss::default(), tubes: Default::default(), level: Level(0.0), comp: Squeeze::new(), top: Ceiling::default() });

struct Caster { rate: f32, v: [f32; 14], eq: [Filter; 8], silk: Filter, hiss: Hiss, tubes: [Warm; 4], level: Level, comp: Squeeze, top: Ceiling }
impl Part for Caster {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
        let (warm, clear, deep, sharp) = [(200.0, 2_500.0, 120.0, 5_000.0), (250.0, 3_000.0, 150.0, 5_500.0), (300.0, 3_500.0, 180.0, 6_000.0), (400.0, 4_000.0, 220.0, 7_000.0), (500.0, 4_500.0, 280.0, 8_000.0)][which(v[4]).min(4)];
        let (e, r) = (&mut self.eq, self.rate);
        e[0].bend(Shape::HighPass, 0.0, v[11], 0.707, r);
        e[1].bend(Shape::Peak, v[6] * 0.04, warm, 0.8, r);
        e[2].bend(Shape::Peak, v[7] * 0.05, clear, 1.2, r);
        e[3].bend(Shape::HighShelf, v[2] * -0.03, 8_000.0, 0.707, r);
        e[4].bend(Shape::LowShelf, v[5] * 0.05, deep, 0.707, r);
        e[5].bend(Shape::HighShelf, v[10], 14_000.0, 0.707, r);
        e[6].bend(Shape::LowShelf, v[12] * 0.03, 80.0, 0.707, r);
        self.silk.bend(Shape::LowPass, 0.0, 4_000.0, 0.5, r);
        self.hiss.bend(sharp, 1.2, r);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let v = self.v;
        let (drive, old, hold, silk) = (v[1] * 0.01, v[2] * 0.01, v[3] * 0.01, v[8] * 0.01);
        let p = Press { threshold: -6.0 - hold * 20.0, ratio: 2.0 + hold * 2.0, knee: 6.0, attack: speed(20.0, self.rate), release: speed(300.0, self.rate) };
        let (c, lets_go, up, out) = (speed(15.0, self.rate), speed(80.0, self.rate), gain(v[0]), gain(v[13] - v[0] * 0.5 + hold * 4.0));
        for f in sound {
            let x = self.eq[0].run(*f);
            let g = if hold > 0.001 { self.comp.run(self.level.rms(x[0].abs().max(x[1].abs()), c), &p) } else { 1.0 };
            let (x, _) = self.hiss.run(x.map(|x| x * g), -18.0 - v[9] * 0.2, v[9] * 0.15, self.rate);
            let x = through(&mut self.eq[1..3], x);
            let x = [0, 1].map(|s| {
                let y = self.tubes[0].run(s, x[s] * up, 0.15 + drive * (1.0 + old), old * 0.5);
                self.tubes[1].run(s, y, 0.1 + drive * 0.5, old * -0.2)
            });
            let x = through(&mut self.eq[3..5], x);
            let soft = self.silk.run(x);
            let x = [0, 1].map(|s| soft[s] + self.tubes[2].run(s, x[s] - soft[s], 0.1 + silk * 3.0, 0.0) * (1.0 - silk * 0.2));
            let x = through(&mut self.eq[5..7], x);
            let x = [0, 1].map(|s| self.tubes[3].run(s, x[s], 0.05 + v[12] * 0.005, 0.0) * out);
            *f = self.top.run(x, 0.985, lets_go);
        }
    }
    fn clear(&mut self) {
        self.eq.iter_mut().for_each(Filter::clear);
        self.silk.clear();
        self.hiss.clear();
        (self.tubes, self.level, self.comp, self.top) = (Default::default(), Level(0.0), Squeeze::new(), Ceiling::default());
    }
    fn reduction(&mut self) -> f32 {
        self.comp.down()
    }
}

/// How a microphone sounds: six bends, where it gets louder close up, and where its body rings.
pub struct Mic {
    /// Hertz, decibels, width. The first is a low shelf, the last a high shelf.
    bends: [(f32, f32, f32); 6],
    close: (f32, f32, f32),
    ring: (f32, f32),
}

const fn mic(_name: &'static str, bends: [(f32, f32, f32); 6], close: (f32, f32, f32), ring: (f32, f32)) -> Mic {
    Mic { bends, close, ring }
}

/// The first twelve are in the list of the Mic Modeler; the studios use the others too.
pub static MICS: [Mic; 19] = [
    mic("Bock 167", [(80.0, 2.0, 0.7), (200.0, 1.0, 1.0), (3_000.0, 3.0, 1.2), (5_000.0, 1.5, 1.0), (10_000.0, 1.0, 0.8), (14_000.0, -1.0, 0.7)], (100.0, 0.8, 0.3), (5_000.0, 2.0)),
    mic("U47 Tube", [(60.0, 3.0, 0.6), (240.0, 1.5, 0.9), (2_800.0, 4.0, 1.5), (5_000.0, 2.0, 1.0), (8_000.0, -0.5, 0.8), (12_000.0, -2.0, 0.7)], (120.0, 0.7, 0.35), (4_500.0, 1.8)),
    mic("C12 Tube", [(40.0, 1.0, 0.7), (300.0, 0.5, 0.8), (3_500.0, 3.5, 1.3), (8_000.0, 3.0, 1.0), (12_000.0, 2.5, 0.8), (16_000.0, 1.0, 0.7)], (100.0, 0.9, 0.25), (6_000.0, 2.5)),
    mic("U67 Tube", [(50.0, 2.5, 0.6), (250.0, 1.0, 0.8), (2_000.0, 2.0, 1.0), (4_000.0, 1.0, 0.9), (8_000.0, -1.0, 0.7), (12_000.0, -1.5, 0.7)], (110.0, 0.7, 0.3), (4_000.0, 1.5)),
    mic("DN-7 (SM7B)", [(80.0, -1.0, 0.7), (200.0, 0.5, 0.8), (2_500.0, 1.5, 1.0), (5_000.0, 2.0, 1.2), (8_000.0, -1.0, 0.9), (12_000.0, -3.0, 0.7)], (150.0, 0.6, 0.2), (6_000.0, 1.5)),
    mic("DN-20 (RE20)", [(60.0, 1.0, 0.6), (150.0, -0.5, 0.8), (2_000.0, 1.0, 0.9), (4_000.0, 2.5, 1.0), (8_000.0, 1.0, 0.8), (12_000.0, -2.0, 0.7)], (120.0, 0.5, 0.1), (5_500.0, 1.2)),
    mic("DN-88 (RE320)", [(60.0, 0.5, 0.7), (200.0, 1.0, 0.8), (1_500.0, 0.5, 0.8), (3_500.0, 2.0, 1.0), (7_000.0, 1.5, 0.9), (10_000.0, -1.5, 0.7)], (130.0, 0.6, 0.2), (5_000.0, 1.3)),
    mic("DN-441 (MD441)", [(50.0, 0.5, 0.7), (300.0, -0.5, 0.7), (2_000.0, 1.5, 1.0), (5_000.0, 2.5, 1.3), (8_000.0, 1.0, 0.8), (12_000.0, -1.0, 0.7)], (140.0, 0.7, 0.15), (6_500.0, 2.0)),
    mic("RB-77DX (RCA 77)", [(80.0, 3.0, 0.6), (200.0, 2.0, 0.7), (1_500.0, 1.0, 0.8), (3_000.0, -0.5, 0.8), (6_000.0, -2.0, 0.7), (10_000.0, -5.0, 0.6)], (100.0, 0.5, 0.4), (3_000.0, 1.0)),
    mic("RB-160 (Coles 4038)", [(60.0, 2.0, 0.7), (300.0, 2.5, 0.8), (1_200.0, 1.5, 0.9), (3_500.0, 0.5, 0.8), (6_000.0, -1.5, 0.7), (10_000.0, -4.0, 0.6)], (90.0, 0.6, 0.35), (2_800.0, 1.2)),
    mic("Royer 121", [(40.0, 1.5, 0.7), (200.0, 0.5, 0.7), (2_000.0, 1.0, 0.9), (4_000.0, 0.5, 0.8), (8_000.0, -1.0, 0.7), (12_000.0, -3.0, 0.6)], (100.0, 0.7, 0.25), (4_000.0, 1.5)),
    mic("DN-421 (MD421)", [(60.0, 1.5, 0.7), (250.0, 0.5, 0.7), (1_800.0, 1.0, 0.9), (4_000.0, 2.0, 1.1), (6_000.0, 1.5, 0.9), (10_000.0, -2.0, 0.7)], (130.0, 0.6, 0.2), (5_500.0, 1.5)),
    mic("SM57", [(90.0, -3.0, 0.7), (200.0, 1.0, 0.9), (600.0, -1.0, 0.8), (3_000.0, 1.5, 0.9), (5_800.0, 4.5, 1.3), (11_000.0, -4.0, 0.7)], (150.0, 0.7, 0.3), (5_800.0, 2.0)),
    mic("MKH 416", [(70.0, -2.0, 0.7), (200.0, 0.5, 0.8), (1_500.0, -0.5, 0.8), (4_000.0, 1.5, 1.0), (8_000.0, 3.5, 1.0), (15_000.0, 1.0, 0.7)], (160.0, 0.7, 0.3), (7_000.0, 1.5)),
    mic("U87", [(50.0, 0.5, 0.7), (200.0, 0.5, 0.8), (1_000.0, -0.5, 0.7), (4_500.0, 1.0, 0.9), (9_000.0, 2.5, 0.9), (15_000.0, -1.0, 0.7)], (110.0, 0.7, 0.3), (6_000.0, 1.5)),
    mic("U47 fet", [(60.0, 2.0, 0.6), (250.0, 1.0, 0.8), (800.0, -1.0, 0.8), (3_500.0, 2.0, 1.1), (6_000.0, 1.0, 0.9), (12_000.0, -2.5, 0.7)], (110.0, 0.8, 0.35), (4_000.0, 1.6)),
    mic("AKG D12", [(80.0, 4.0, 0.7), (300.0, -3.0, 0.8), (1_000.0, -1.0, 0.8), (2_500.0, 3.0, 1.2), (5_000.0, 1.0, 1.0), (9_000.0, -6.0, 0.7)], (90.0, 0.8, 0.4), (2_500.0, 1.5)),
    mic("Coles 4038", [(60.0, 2.0, 0.7), (300.0, 2.5, 0.8), (1_200.0, 1.5, 0.9), (3_500.0, 0.5, 0.8), (6_000.0, -1.5, 0.7), (10_000.0, -4.0, 0.6)], (90.0, 0.6, 0.35), (2_800.0, 1.2)),
    mic("RCA 44", [(70.0, 4.0, 0.6), (250.0, 1.5, 0.7), (1_500.0, 0.5, 0.8), (4_000.0, -1.0, 0.8), (7_000.0, -2.5, 0.7), (11_000.0, -5.0, 0.6)], (100.0, 0.5, 0.4), (3_000.0, 1.0)),
];

effect!(MODELER, "mc1.channel.mic", "MC1 Mic Modeler", "Mic Modeler", Channel, "Gives a recording the sound of twelve famous microphones", [
    choice("Mic Model", &["Bock 167", "U47 Tube", "C12 Tube", "U67 Tube", "DN-7 (SM7B)", "DN-20 (RE20)", "DN-88 (RE320)", "DN-441 (MD441)", "RB-77DX (RCA 77)", "RB-160 (Coles 4038)", "Royer 121", "DN-421 (MD421)"], 4.0, "Which microphone"),
    percent("Proximity", 30.0, "Higher is closer to the mouth, with more bass"),
    percent("Axis", 50.0, "Higher is more from the side, with less highs"),
    knob("Input Gain", Unit::Db, 0.0, 40.0, 0.0, "How much louder"),
    switch("Fat Switch", false, "More below 200 Hz"),
    choice("HF Contour", &["Cut -1.5dB@5k", "Cut -3dB@10k", "Flat", "Boost +2dB@10k"], 2.0, "Changes the highs"),
    knob("Low Cut", Unit::Hz, 20.0, 400.0, 80.0, LOW_CUT),
    percent("Tube/Ribbon Color", 0.0, "Warm distortion"),
    percent("Body Resonance", 50.0, "How much the body of the microphone rings"),
    knob("Output", Unit::Db, -20.0, 10.0, 0.0, "Level at the end"),
], [
    ("SM7B Broadcast", &[(1, 20.0), (8, 40.0)]),
    ("Bock 167 Tube", &[(0, 0.0), (7, 35.0)]),
    ("U47 Vocal", &[(0, 1.0), (1, 35.0), (7, 40.0), (8, 55.0)]),
    ("C12 Bright", &[(0, 2.0), (1, 25.0), (5, 3.0), (7, 30.0), (8, 60.0)]),
    ("RE20 Podcast", &[(0, 5.0), (1, 10.0), (8, 45.0)]),
    ("RCA 77 Vintage", &[(0, 8.0), (1, 40.0), (8, 35.0)]),
    ("Coles 4038 Rock", &[(0, 9.0), (1, 35.0)]),
    ("MD421 Instrument", &[(0, 11.0), (1, 20.0), (8, 55.0)]),
], Modeler::new);

pub struct Modeler { rate: f32, v: [f32; 10], eq: [Filter; 12], warm: Warm, top: Ceiling }
impl Modeler {
    pub fn new(rate: f32) -> Self {
        Self { rate, v: [0.0; 10], eq: Default::default(), warm: Warm::default(), top: Ceiling::default() }
    }
}
impl Part for Modeler {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
        let (m, e, r) = (&MICS[which(v[0]).min(MICS.len() - 1)], &mut self.eq, self.rate);
        for (i, (hertz, db, q)) in m.bends.into_iter().enumerate() {
            let (shape, q) = match i { 0 => (Shape::LowShelf, 0.707), 5 => (Shape::HighShelf, 0.707), _ => (Shape::Peak, q) };
            e[i].bend(shape, db, hertz, q, r);
        }
        e[6].bend(Shape::Peak, v[1] * 0.24 * m.close.2 / 0.3, m.close.0, m.close.1, r);
        e[7].bend(Shape::HighShelf, v[2] * -0.08, 8_000.0, 0.707, r);
        e[8].bend(Shape::Peak, v[8] * 0.04, m.ring.0, m.ring.1, r);
        e[9].bend(Shape::LowShelf, if on(v[4]) { 3.0 } else { 0.0 }, 200.0, 0.707, r);
        let (db, hertz) = [(-1.5, 5_000.0), (-3.0, 10_000.0), (0.0, 10_000.0), (2.0, 10_000.0)][which(v[5]).min(3)];
        e[10].bend(Shape::HighShelf, db, hertz, 0.707, r);
        e[11].bend(Shape::HighPass, 0.0, v[6], 0.707, r);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let (v, color, lets_go) = (self.v, self.v[7] * 0.01, speed(80.0, self.rate));
        let (up, out) = (gain(v[3]), gain(v[9]));
        for f in sound {
            let x = through(&mut self.eq, f.map(|x| x * up));
            let warm = [0, 1].map(|s| self.warm.run(s, x[s], 0.3 + color * 2.0, color * 0.4));
            *f = self.top.run(mix(x, warm, color).map(|x| x * out), 0.985, lets_go);
        }
    }
    fn clear(&mut self) {
        self.eq.iter_mut().for_each(Filter::clear);
        self.warm.clear();
        self.top = Ceiling::default();
    }
}
