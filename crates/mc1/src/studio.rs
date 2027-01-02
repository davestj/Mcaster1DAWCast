// SPDX-License-Identifier: GPL-3.0-or-later
//! Whole studios: room, microphone, desk, compressor, chamber and finish, each with a few knobs.
//! Different on purpose: microphone, room, equalizer and mix knobs, which did nothing or only changed the volume, work.

use crate::kit::*;
use crate::rack::{Comp166, Voice286};
use crate::rooms::{HALL_A, LONG, PLATE, Plan, Room};
use crate::shine::Sonic;
use crate::tubes::{Modeler, Tube};
use crate::voice::{Bleed, Clicks, Lift, Match, Phone, Plosive};
use crate::{gain, speed};

/// The first echoes of a place: milliseconds and loudness.
type Place = &'static [(f32, f32)];

/// Plays a place around the sound.
struct Walls { line: Line, rate: f32 }
impl Walls {
    fn new(rate: f32) -> Self {
        Self { line: Line::new(frames(130.0, rate)), rate }
    }
    fn run(&mut self, sound: &mut [[f32; 2]], place: Place, amount: f32) {
        for f in sound {
            self.line.push(*f);
            for (n, (ms, loud)) in place.iter().enumerate() {
                let n_frames = frames(*ms, self.rate);
                // Each wall is a little nearer to one of the ears.
                let (a, b) = (self.line.back(n_frames), self.line.back(n_frames + 11 + n * 5));
                let (l, r) = if n % 2 == 0 { (a[0], b[1]) } else { (b[0], a[1]) };
                *f = [f[0] + l * loud * amount, f[1] + r * loud * amount];
            }
        }
    }
}

/// Tone of a desk: 50% is flat, higher is fuller and brighter, lower is softer and closer.
fn desk(eq: &mut [Filter; 3], amount: f32, rate: f32) {
    let x = (amount - 50.0) * 0.02;
    eq[0].bend(Shape::LowShelf, x * 6.0, 100.0, 0.707, rate);
    eq[1].bend(Shape::Peak, x * -3.0, 450.0, 0.7, rate);
    eq[2].bend(Shape::HighShelf, x * 6.0, 8_000.0, 0.707, rate);
}

struct Chain {
    rate: f32,
    /// Position, mic, close, desk, tone, press, open, room, chamber, decay, polish, mix, output.
    v: [f32; 13],
    places: &'static [Place],
    mics: &'static [usize],
    hall: bool,
    dry_mix: f32,
    walls: Walls,
    mic: Modeler,
    tube: Tube,
    tone: [Filter; 3],
    level: Level,
    comp: Squeeze,
    open: Filter,
    chamber: Room,
    polish: Sonic,
    top: Ceiling,
}

impl Chain {
    fn new(rate: f32, places: &'static [Place], mics: &'static [usize], hall: bool) -> Self {
        Self {
            rate, v: [0.0; 13], places, mics, hall, dry_mix: 1.0, walls: Walls::new(rate), mic: Modeler::new(rate), tube: Tube::new(rate), tone: Default::default(),
            level: Level(0.0), comp: Squeeze::new(), open: Filter::default(), chamber: Room::new(rate), polish: Sonic::new(rate), top: Ceiling::default(),
        }
    }
    fn set(&mut self, v: [f32; 13]) {
        self.v = v;
        self.dry_mix = v[11] * 0.01;
        self.mic.tune(&[self.mics[which(v[1]).min(self.mics.len() - 1)] as f32, v[2], 30.0, 0.0, 0.0, 2.0, 40.0, 10.0, 40.0, 0.0]);
        let iron = if self.hall { 60.0 } else { 40.0 };
        self.tube.tune(&[3.0 + v[3] * 0.06, v[3], 50.0, 0.5, 30.0, iron, 0.0, 15.0, 1.0, 0.0]);
        desk(&mut self.tone, v[4], self.rate);
        self.open.bend(Shape::HighShelf, v[6] * 0.06, 9_000.0, 0.6, self.rate);
        let decay = 0.4 * 20f32.powf(v[9] * 0.01);
        self.chamber.build(if self.hall {
            Plan { lines: LONG, size: 1.5, wait: 25.0, decay, lows: 1.3, damping: 0.4, sway: (1.2, 0.4), early: (0.3, 80.0), ..Plan::default() }
        } else {
            Plan { lines: if decay > 2.5 { HALL_A } else { PLATE }, size: 1.25, wait: 25.0, decay, damping: 0.4, sway: (0.8, 0.45), ..Plan::default() }
        });
        self.polish.tune(&[v[10] * 0.05, v[10] * 0.05, 0.0]);
    }
    fn play(&mut self, sound: &mut [[f32; 2]]) {
        let v = self.v;
        let mut dry = [[0.0; 2]; 64];
        let mut wet = [[0.0; 2]; 64];
        let press = v[5] * 0.01;
        let p = Press { threshold: -4.0 - press * 22.0, ratio: 1.5 + press * 6.5, knee: 4.0, attack: speed(if self.hall { 1.0 } else { 6.0 }, self.rate), release: speed(120.0, self.rate) };
        let (up, out, lets_go) = (gain(press * press * 14.0), gain(v[12]), speed(80.0, self.rate));
        let ([rise, fall], place) = (speeds(0.3, 20.0, self.rate), self.places[which(v[0]).min(self.places.len() - 1)]);
        for part in sound.chunks_mut(64) {
            let (dry, wet) = (&mut dry[..part.len()], &mut wet[..part.len()]);
            dry.copy_from_slice(part);
            self.walls.run(part, place, v[7] * 0.02);
            self.mic.run(part, &[]);
            self.tube.run(part, &[]);
            for f in part.iter_mut() {
                let x = through(&mut self.tone, *f);
                let g = self.comp.run(self.level.peak(x, rise, fall), &p) * up;
                *f = self.open.run(x.map(|x| x * g));
            }
            wet.copy_from_slice(part);
            self.chamber.run(wet);
            for (f, w) in part.iter_mut().zip(wet) { *f = [0, 1].map(|s| f[s] + w[s] * v[8] * 0.01) }
            self.polish.run(part, &[]);
            for (f, d) in part.iter_mut().zip(dry) { *f = self.top.run(mix(*d, *f, self.dry_mix).map(|x| x * out), 0.985, lets_go) }
        }
    }
    fn wipe(&mut self) {
        self.walls.line.clear();
        self.mic.clear();
        self.tube.clear();
        self.tone.iter_mut().for_each(Filter::clear);
        self.open.clear();
        self.chamber.clear();
        self.polish.clear();
        (self.level, self.comp, self.top) = (Level(0.0), Squeeze::new(), Ceiling::default());
    }
}

const MIC: &str = "Which microphone";
const CLOSE: &str = "Higher is closer to the microphone, with more bass";
const DESK: &str = "How hard the desk is driven";
const TONE: &str = "50% is flat, higher is fuller and brighter, lower is softer";
const ROOM: &str = "How much of the recording room is heard";
const SEND: &str = "Loudness of the echo chamber";
const LONGER: &str = "How long the chamber sounds";
const POLISH: &str = "Fuller lows and clearer highs at the end";
const SQUEEZE: &str = "Brings quiet and loud closer";

/// A studio of the Tidemark family.
struct Tidemark(Chain);
impl Part for Tidemark {
    fn tune(&mut self, v: &[f32]) {
        self.0.set([v[0], v[1], v[2], v[3], v[4], v[5], 0.0, v[6], v[7], v[8], v[9], v[10], v[11]]);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        self.0.play(sound);
    }
    fn clear(&mut self) {
        self.0.wipe();
    }
    fn reduction(&mut self) -> f32 {
        self.0.comp.down()
    }
}

effect!(TIDEMARK_A, "mc1.studio.tidemark_a", "MC1 Tidemark Studios A", "Tidemark A", Studio, "A big live room with its desk and echo chamber", [
    choice("Position", &["Drum Riser", "Vocal Booth", "Live Floor F", "Live Floor R", "Iso Booth"], 2.0, "Where in the room it is recorded"),
    choice("Mic", &["U47", "C12", "SM57", "Ribbon 121"], 0.0, MIC),
    percent("Proximity", 55.0, CLOSE), percent("Console", 45.0, DESK), percent("EQ", 50.0, TONE), percent("Comp", 50.0, SQUEEZE),
    percent("Room", 50.0, ROOM), percent("Chamber", 30.0, SEND), percent("Decay", 55.0, LONGER), percent("Polish", 40.0, POLISH), blend(), output(),
], [
    ("Default", &[]),
    ("Vocal Session", &[(0, 1.0), (2, 70.0), (3, 55.0), (5, 60.0), (7, 40.0), (8, 50.0), (9, 45.0)]),
    ("Drum Room", &[(0, 0.0), (1, 2.0), (2, 40.0), (3, 60.0), (5, 70.0), (6, 75.0), (7, 20.0)]),
], |rate| Tidemark(Chain::new(rate, &[
    &[(12.0, 0.18), (22.0, 0.13), (38.0, 0.09), (55.0, 0.06)], &[(4.0, 0.12), (8.0, 0.06)], &[(8.0, 0.16), (14.0, 0.11), (25.0, 0.07), (40.0, 0.045)],
    &[(14.0, 0.20), (24.0, 0.14), (40.0, 0.10), (58.0, 0.07)], &[(3.0, 0.08)],
], &[1, 2, 12, 10], false)));

effect!(TIDEMARK_B, "mc1.studio.tidemark_b", "MC1 Tidemark Studios B", "Tidemark B", Studio, "The smaller, drier room next door, for voices and single instruments", [
    choice("Position", &["Vocal Close", "Vocal Back", "Instrument"], 0.0, "Where in the room it is recorded"),
    choice("Mic", &["U47", "C12", "SM57", "Ribbon 121"], 0.0, MIC),
    percent("Proximity", 65.0, CLOSE), percent("Console", 40.0, DESK), percent("EQ", 50.0, TONE), percent("Comp", 55.0, SQUEEZE),
    percent("Room", 40.0, ROOM), percent("Chamber", 25.0, SEND), percent("Decay", 40.0, LONGER), percent("Polish", 40.0, POLISH), blend(), output(),
], [
    ("Default", &[]),
    ("Intimate Vocal", &[(2, 75.0), (3, 50.0), (6, 30.0), (7, 20.0), (9, 35.0)]),
    ("Acoustic Guitar", &[(0, 2.0), (1, 2.0), (2, 55.0), (3, 35.0), (5, 40.0), (6, 50.0), (7, 35.0), (8, 50.0)]),
], |rate| Tidemark(Chain::new(rate, &[&[(3.0, 0.10), (7.0, 0.05)], &[(5.0, 0.13), (10.0, 0.08), (18.0, 0.04)], &[(6.0, 0.14), (12.0, 0.09), (22.0, 0.05)]], &[1, 2, 12, 10], false)));

effect!(GRANITE, "mc1.studio.granite_a", "MC1 Granite Hall Studios A", "Granite Hall A", Studio, "A huge hall for drums and loud guitars", [
    choice("Position", &["Drum Riser", "Gtr Amp L", "Gtr Amp R", "Vocal Booth", "Bass DI Room"], 0.0, "Where in the hall it is recorded"),
    choice("Mic", &["U67", "U47 fet", "SM57", "AKG D12", "Coles 4038", "RCA 44"], 0.0, MIC),
    percent("Proximity", 45.0, CLOSE), percent("Console", 50.0, DESK), percent("EQ", 50.0, TONE),
    percent("1176", 55.0, "Fast compressor that makes drums punch"),
    percent("Dolby A", 30.0, "Opens the highs, like a tape played without its noise reduction"),
    percent("Room Tone", 65.0, ROOM), percent("Chamber", 35.0, SEND), percent("Decay", 65.0, LONGER), percent("Polish", 40.0, POLISH), blend(), output(),
], [
    ("Default", &[]),
    ("Rock Drums", &[(1, 2.0), (2, 35.0), (3, 65.0), (5, 75.0), (6, 40.0), (7, 80.0), (8, 30.0)]),
    ("Guitar Wall", &[(0, 1.0), (1, 2.0), (2, 50.0), (3, 55.0), (5, 60.0), (6, 25.0), (7, 55.0), (8, 40.0), (9, 70.0)]),
], |rate| Granite(Chain::new(rate, &[
    &[(18.0, 0.25), (32.0, 0.18), (52.0, 0.13), (75.0, 0.09), (98.0, 0.06)], &[(11.0, 0.22), (22.0, 0.15), (38.0, 0.10), (60.0, 0.07)],
    &[(13.0, 0.22), (24.0, 0.15), (40.0, 0.10), (62.0, 0.07)], &[(5.0, 0.12), (10.0, 0.07)], &[(14.0, 0.20), (25.0, 0.14), (45.0, 0.09)],
], &[3, 15, 12, 16, 17, 18], true)));

struct Granite(Chain);
impl Part for Granite {
    fn tune(&mut self, v: &[f32]) {
        let mut all = [0.0; 13];
        all.copy_from_slice(v);
        self.0.set(all);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        self.0.play(sound);
    }
    fn clear(&mut self) {
        self.0.wipe();
    }
    fn reduction(&mut self) -> f32 {
        self.0.comp.down()
    }
}

const BOOTHS: [Place; 3] = [&[(3.0, 0.05), (6.0, 0.025)], &[(4.0, 0.10), (8.0, 0.07), (12.0, 0.04), (18.0, 0.025)], &[(5.0, 0.15), (9.0, 0.10), (13.0, 0.07), (18.0, 0.05), (22.0, 0.035), (26.0, 0.022)]];

effect!(SIGNAL_HILL, "mc1.studio.signal_hill_a", "MC1 Signal Hill Broadcasting A", "Signal Hill A", Studio, "A whole broadcast studio for one voice, ready for a podcast", [
    choice("Booth", &["Tight Booth", "Treated Room", "Interview Lounge"], 0.0, "Where you speak"),
    choice("Mic", &["SM7B", "RE20", "MKH 416", "U87"], 0.0, MIC),
    percent("Voice Lift", 55.0, "Brings a quiet voice up"),
    percent("Plosive", 55.0, "Takes the thump out of P and B sounds"),
    percent("Click Remove", 45.0, "Takes away ticks of the mouth"),
    percent("Compression", 55.0, SQUEEZE),
    percent("De-Esser", 50.0, "Softens S sounds"),
    percent("Enhancer", 40.0, POLISH),
    percent("Bleed Gate", 50.0, "Turns the room down between words"),
    percent("Phone Line", 0.0, "Makes it sound like a caller"),
    choice("LUFS Target", &["-16 (Spotify)", "-19 (Apple)", "-23 (Broadcast)"], 0.0, "How loud it is at the end"),
    percent("Warmth", 30.0, "Warmth of a tube"),
    blend(), output(),
], [
    ("Default", &[]),
    ("Podcast Pro", &[(2, 65.0), (3, 60.0), (4, 55.0), (5, 65.0), (6, 55.0), (7, 50.0), (11, 40.0)]),
    ("Interview Casual", &[(0, 2.0), (2, 45.0), (3, 40.0), (4, 35.0), (5, 40.0), (7, 30.0), (11, 20.0)]),
], |rate: f32| {
    let mut hill = Hill {
        rate, v: [0.0; 14], walls: Walls::new(rate), lift: Lift::new(rate), plosive: Plosive::new(rate), clicks: Clicks::new(rate), mic: Modeler::new(rate), strip: Voice286::new(rate),
        bleed: Bleed::new(rate), polish: Sonic::new(rate), phone: Phone::new(rate), loud: Match::new(rate), even: Comp166::new(rate), dry: Line::new(0), late: 0, top: Ceiling::default(),
    };
    hill.late = hill.plosive.latency() + hill.clicks.latency() + hill.bleed.latency();
    hill.dry = Line::new(hill.late);
    hill
});

struct Hill {
    rate: f32, v: [f32; 14], walls: Walls, lift: Lift, plosive: Plosive, clicks: Clicks, mic: Modeler, strip: Voice286, bleed: Bleed, polish: Sonic, phone: Phone, loud: Match, even: Comp166,
    dry: Line, late: usize, top: Ceiling,
}
impl Part for Hill {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
        self.lift.tune(&[v[2] * 0.15, if v[11] > 0.5 { 1.0 } else { 0.0 }, v[11], 50.0, 0.0]);
        self.plosive.tune(&[-20.0 - v[3] * 0.3, 6.0 + v[3] * 0.12, 3.4, 138.0, 90.0, 100.0]);
        self.clicks.tune(&[v[4], 21.0, 15.0, 3.8, 5_000.0, 100.0]);
        self.mic.tune(&[[4.0, 5.0, 13.0, 14.0][which(v[1]).min(3)], 20.0, 20.0, 0.0, 0.0, 2.0, 60.0, 0.0, 30.0, 0.0]);
        self.strip.tune(&[-70.0, 1.0, -6.0 - v[5] * 0.3, 1.0 + v[5] * 0.06, 8.0, 150.0, 6_500.0, -10.0 - v[6] * 0.3, 1.0, 1.5]);
        self.bleed.tune(&[-48.0, v[8] * 0.3, 4.0, 200.0, 120.0, 4.0, 100.0]);
        self.polish.tune(&[v[7] * 0.04, v[7] * 0.05, 0.0]);
        self.phone.tune(&[2.0, 40.0, 0.0, 10.0, 50.0, v[9]]);
        self.even.tune(&[-14.0, 2.0, 20.0, 250.0, 0.0, 5.0, -60.0, 1.0, 1.0, 50.0]);
        self.loud.tune(&[[-16.0, -19.0, -23.0][which(v[10]).min(2)], 14.0, 50.0, -1.0, 100.0]);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], key: &[[f32; 2]]) {
        let (v, mut dry, lets_go) = (self.v, [[0.0; 2]; 64], speed(80.0, self.rate));
        for part in sound.chunks_mut(64) {
            for (d, f) in dry.iter_mut().zip(part.iter()) {
                self.dry.push(*f);
                *d = self.dry.back(self.late);
            }
            self.walls.run(part, BOOTHS[which(v[0]).min(2)], 1.0);
            self.lift.run(part, key);
            self.plosive.run(part, key);
            self.clicks.run(part, key);
            self.mic.run(part, key);
            self.bleed.run(part, &[]);
            self.strip.run(part, key);
            self.polish.run(part, key);
            if v[9] > 0.5 { self.phone.run(part, key) }
            self.even.run(part, key);
            self.loud.run(part, key);
            for (f, d) in part.iter_mut().zip(&dry) { *f = self.top.run(mix(*d, *f, v[12] * 0.01).map(|x| x * gain(v[13])), 0.985, lets_go) }
        }
    }
    fn clear(&mut self) {
        self.walls.line.clear();
        self.dry.clear();
        let parts: [&mut dyn Part; 10] = [&mut self.lift, &mut self.plosive, &mut self.clicks, &mut self.mic, &mut self.strip, &mut self.bleed, &mut self.polish, &mut self.phone, &mut self.loud, &mut self.even];
        parts.into_iter().for_each(Part::clear);
        self.top = Ceiling::default();
    }
    fn latency(&self) -> usize {
        self.late
    }
    fn reduction(&mut self) -> f32 {
        self.strip.reduction()
    }
}
