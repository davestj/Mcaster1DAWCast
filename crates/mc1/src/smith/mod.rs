// SPDX-License-Identifier: GPL-3.0-or-later
//! MC1 - GuitarSmith: pedals, an amp worked out from its circuit, a cabinet, two microphones and a room.

pub mod amp;
pub mod capture;
pub mod files;
pub mod pedals;
pub mod room;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::thread::Thread;

use amp::{head::{Knobs, Model}, mic::{Cabinet, Kind as Sort, Mic}, rig::{Choice, Rig}};

use capture::{Captured, Shelf};

use crate::{About, Effect, Kind, Param, Unit, gain, pitch::Listener, speed};

pub const AMPS: [&str; 6] = ["Silverline", "Tweed Lane", "Crown Lead", "Crystal 260", "Foundry Bass", "Anvil Bass"];
pub const CABINETS: [&str; 5] = ["1x12 open", "2x12 open", "4x12 closed", "Bass 1x15", "Bass 4x10"];
pub const MICS: [&str; 5] = ["Dynamic", "Ribbon", "Condenser", "Large dynamic", "Tube condenser"];
/// Places for pedals: the first go into the amp, the last ones come after the microphones.
pub const PLACES: usize = 8;
pub const BEFORE: usize = 6;
/// Where the values of the pedals begin, and how many each place has: which pedal, on, and three knobs.
pub const PEDALS: usize = 22;
pub const EACH: usize = 5;
/// Brings all amps to about the same volume with their knobs in the middle, in decibels. Measured in `tests/smith.rs`.
const EVEN: [f32; AMPS.len()] = [-57.8, -70.0, -75.4, -62.1, -55.0, -56.5];
/// The next amp is asked for after this many frames at the soonest.
const OFTEN: usize = 1_024;

pub mod at {
    pub const LEVEL: usize = 0;
    pub const AMP: usize = 1;
    pub const GAIN: usize = 2;
    pub const MASTER: usize = 6;
    pub const CABINET: usize = 7;
    pub const MIC_A: usize = 8;
    pub const MIC_B: usize = 12;
    pub const BLEND: usize = 16;
    pub const ROOM: usize = 17;
    pub const AWAY: usize = 18;
    pub const ROOM_LEVEL: usize = 19;
    pub const OUTPUT: usize = 20;
    pub const AMP_ON: usize = 21;
    pub const CAPTURE: usize = 62;
    pub const CAPTURE_IS: usize = 63;
    pub const CABINET_FILE: usize = 64;
}

const fn knob(name: &'static str, unit: Unit, low: f32, high: f32, normal: f32, about: &'static str) -> Param {
    Param { name, unit, low, high, normal, about }
}
const fn ten(name: &'static str, normal: f32, about: &'static str) -> Param {
    knob(name, Unit::Plain, 0.0, 10.0, normal, about)
}

/// Pedals come before them, as values are only ever added at the end.
const FILES: usize = 3;

const PARAMS: [Param; PEDALS + PLACES * EACH + FILES] = {
    const OFF_ON: Unit = Unit::Choice(&["Off", "On"]);
    const NAMES: [[&str; EACH]; PLACES] = [
        ["Pedal 1", "Pedal 1 On", "Pedal 1 A", "Pedal 1 B", "Pedal 1 C"], ["Pedal 2", "Pedal 2 On", "Pedal 2 A", "Pedal 2 B", "Pedal 2 C"],
        ["Pedal 3", "Pedal 3 On", "Pedal 3 A", "Pedal 3 B", "Pedal 3 C"], ["Pedal 4", "Pedal 4 On", "Pedal 4 A", "Pedal 4 B", "Pedal 4 C"],
        ["Pedal 5", "Pedal 5 On", "Pedal 5 A", "Pedal 5 B", "Pedal 5 C"], ["Pedal 6", "Pedal 6 On", "Pedal 6 A", "Pedal 6 B", "Pedal 6 C"],
        ["After 1", "After 1 On", "After 1 A", "After 1 B", "After 1 C"], ["After 2", "After 2 On", "After 2 A", "After 2 B", "After 2 C"],
    ];
    let mut all = [ten("", 5.0, ""); PEDALS + PLACES * EACH + FILES];
    all[0] = knob("Guitar Level", Unit::Db, -24.0, 24.0, 0.0, "Matches your interface: firm strumming should reach the middle of the meter");
    all[1] = knob("Amp", Unit::Choice(&AMPS), 0.0, 5.0, 0.0, "Which amp is played");
    all[2] = ten("Gain", 5.0, "How hard the first tubes are driven");
    all[3] = ten("Bass", 5.0, "Lows");
    all[4] = ten("Middle", 5.0, "Mids");
    all[5] = ten("Treble", 5.0, "Highs");
    all[6] = ten("Master", 5.0, "How hard the power stage works");
    all[7] = knob("Cabinet", Unit::Choice(&CABINETS), 0.0, 4.0, 1.0, "Speakers the amp plays through");
    all[8] = knob("Mic A", Unit::Choice(&MICS), 0.0, 4.0, 0.0, "Kind of the first microphone");
    all[9] = knob("A Distance", Unit::Plain, 1.0, 100.0, 3.0, "Centimetres from the speaker");
    all[10] = knob("A Aside", Unit::Percent, 0.0, 100.0, 25.0, "From the middle of the cone, which is bright, to its edge, which is dark");
    all[11] = knob("A Angle", Unit::Plain, 0.0, 60.0, 0.0, "Degrees it is turned towards the middle");
    all[12] = knob("Mic B", Unit::Choice(&MICS), 0.0, 4.0, 1.0, "Kind of the second microphone");
    all[13] = knob("B Distance", Unit::Plain, 1.0, 100.0, 15.0, "Centimetres from the speaker");
    all[14] = knob("B Aside", Unit::Percent, 0.0, 100.0, 50.0, "From the middle of the cone, which is bright, to its edge, which is dark");
    all[15] = knob("B Angle", Unit::Plain, 0.0, 60.0, 0.0, "Degrees it is turned towards the middle");
    all[16] = knob("Mic Blend", Unit::Percent, 0.0, 100.0, 0.0, "Only microphone A at 0, only B at 100");
    all[17] = knob("Room", Unit::Choice(&room::NAMES), 0.0, 9.0, 6.0, "Where the amp stands");
    all[18] = knob("Your Place", Unit::Plain, 1.0, 20.0, 3.0, "Metres between you and the amp");
    all[19] = knob("Room Level", Unit::Percent, 0.0, 100.0, 25.0, "How much of the room is heard beside the microphones");
    all[20] = knob("Output", Unit::Db, -24.0, 24.0, 0.0, "Volume at the end");
    all[21] = knob("Amp On", OFF_ON, 0.0, 1.0, 1.0, "Without the amp, its cabinet and the microphones, the pedals are heard directly");
    let mut p = 0;
    while p < PLACES {
        let n = PEDALS + p * EACH;
        all[n] = knob(NAMES[p][0], Unit::Choice(&pedals::NAMES), 0.0, 14.0, 0.0, "Which pedal stands here");
        all[n + 1] = knob(NAMES[p][1], OFF_ON, 0.0, 1.0, 1.0, "The foot switch");
        all[n + 2] = ten(NAMES[p][2], 5.0, "First knob of this pedal");
        all[n + 3] = ten(NAMES[p][3], 5.0, "Second knob of this pedal");
        all[n + 4] = ten(NAMES[p][4], 5.0, "Third knob of this pedal");
        p += 1;
    }
    all[at::CAPTURE] = knob("Captured Amp", Unit::File, 0.0, files::MOST, 0.0, "An amp from a file of Neural Amp Modeler (.nam), instead of ours");
    all[at::CAPTURE_IS] = knob("Capture Is", Unit::Choice(&["As its file says", "Amp only", "With cabinet"]), 0.0, 2.0, 0.0, "An amp only goes through our cabinet and microphones; one with its cabinet doesn't");
    all[at::CABINET_FILE] = knob("Cabinet File", Unit::File, 0.0, files::MOST, 0.0, "A cabinet with its microphone from a WAV file (IR), instead of ours");
    all
};

/// The number of the first value of a place for a pedal.
const fn p(place: usize) -> usize {
    PEDALS + place * EACH
}

pub const ABOUT: About = About {
    id: "mc1.guitar.smith", name: "MC1 - GuitarSmith", short: "GuitarSmith", kind: Kind::Guitar,
    about: "A whole guitar rig: pedals, tube amps, cabinets, two microphones and the room around them",
    keyed: None, params: &PARAMS,
    presets: &[
        ("Clean and open", &[(2, 3.0), (5, 6.0), (16, 30.0)]),
        ("Studio clean with chorus", &[(2, 2.5), (20, 9.0), (8, 2.0), (9, 10.0), (p(0), 3.0), (p(0) + 2, 4.0), (p(6), 9.0), (p(6) + 2, 3.0), (p(7), 13.0), (p(7) + 4, 3.0)]),
        ("Edge of breakup", &[(1, 1.0), (2, 5.5), (7, 0.0), (16, 40.0), (17, 7.0)]),
        ("Blues lead", &[(1, 1.0), (2, 6.5), (4, 6.0), (p(0), 5.0), (p(0) + 2, 4.0), (p(0) + 4, 6.0), (p(6), 12.0), (p(6) + 2, 7.0), (p(6) + 3, 2.5), (p(6) + 4, 2.5)]),
        ("Classic rock", &[(1, 2.0), (2, 6.0), (6, 6.0), (7, 2.0), (16, 25.0), (17, 7.0)]),
        ("Tight metal", &[(1, 2.0), (2, 8.0), (3, 6.0), (4, 3.5), (5, 6.5), (7, 2.0), (17, 6.0), (19, 12.0), (p(0), 2.0), (p(0) + 2, 4.5), (p(1), 4.0), (p(1) + 2, 4.0), (p(1) + 3, 6.0)]),
        ("Sixties fuzz", &[(1, 0.0), (2, 4.0), (p(0), 7.0), (p(0) + 2, 6.0), (17, 9.0), (19, 20.0)]),
        ("Surf", &[(2, 3.5), (5, 7.0), (p(6), 11.0), (p(6) + 2, 5.0), (p(6) + 3, 4.0), (p(6) + 4, 0.0), (p(7), 13.0), (p(7) + 4, 6.5)]),
        ("Slow swirl", &[(1, 2.0), (2, 4.0), (7, 2.0), (p(0), 10.0), (p(0) + 2, 2.5), (p(6), 12.0), (p(6) + 4, 3.5), (17, 8.0), (19, 35.0)]),
        ("Auto wah funk", &[(2, 3.0), (20, 12.0), (p(0), 3.0), (p(1), 8.0), (p(1) + 2, 1.5), (p(1) + 3, 7.0), (17, 6.0)]),
        ("Big hall ballad", &[(1, 1.0), (2, 4.0), (17, 5.0), (18, 8.0), (19, 50.0), (p(6), 12.0), (p(6) + 2, 7.5), (p(6) + 4, 3.0)]),
        ("Round bass", &[(1, 4.0), (2, 4.0), (7, 3.0), (8, 3.0), (9, 8.0), (19, 8.0), (p(0), 3.0)]),
        ("Driven bass", &[(1, 4.0), (2, 8.0), (7, 4.0), (8, 3.0), (16, 40.0), (19, 10.0), (p(0), 3.0), (p(0) + 2, 6.0)]),
        ("Modern slap bass", &[(1, 5.0), (2, 4.0), (3, 6.5), (4, 3.0), (5, 7.0), (7, 4.0), (8, 2.0), (9, 12.0), (19, 8.0), (p(0), 3.0)]),
    ],
    new: |rate| Box::new(Smith::new(rate)),
};

/// Amp, cabinet and microphones as the values say.
fn choice(v: &[f32]) -> Choice {
    let mic = |n: usize| Mic {
        kind: [Sort::Dynamic, Sort::Ribbon, Sort::Condenser, Sort::Deep, Sort::Tube][(v[n] as usize).min(4)],
        away: f64::from(v[n + 1]) * 0.01,
        aside: f64::from(v[n + 2]) * 0.001_25,
        angle: f64::from(v[n + 3]),
    };
    let turn = |n: usize| f64::from(v[n]) * 0.1;
    Choice {
        model: [Model::AmericanClean, Model::Tweed, Model::British, Model::SolidState, Model::BassTube, Model::BassSolid][(v[at::AMP] as usize).min(5)],
        knobs: Knobs { gain: turn(2), bass: turn(3), middle: turn(4), treble: turn(5), master: turn(6) },
        cabinet: [Cabinet::Open1, Cabinet::Open2, Cabinet::Closed4, Cabinet::Bass15, Cabinet::Bass10s][(v[at::CABINET] as usize).min(4)],
        mics: [mic(at::MIC_A), mic(at::MIC_B)],
        capture: v[at::CAPTURE].round() as u32,
        cabinet_file: v[at::CABINET_FILE].round() as u32,
        has_cabinet: [None, Some(false), Some(true)][(v[at::CAPTURE_IS].round() as usize).min(2)],
    }
}

/// Why a file isn't heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    Missing = 1,
    /// It can't be read, or is of a kind that isn't known.
    Broken = 2,
}

enum Amp {
    Circuit(Rig),
    Capture(Captured),
}

/// An amp and what brings it to the same volume as the others.
struct Loud {
    amp: Amp,
    even: f32,
    /// What is wrong with the amp and the cabinet from files; ours are heard instead.
    wrong: [Option<Problem>; 2],
}

impl Loud {
    fn new(c: &Choice, rate: f32, shelf: &mut Shelf) -> Box<Self> {
        let (mut c, rate, mut wrong) = (*c, f64::from(rate), [None; 2]);
        if c.cabinet_file > 0 && let Err(p) = shelf.cabinet(c.cabinet_file, rate) { (c.cabinet_file, wrong[1]) = (0, Some(p)) }
        if c.capture > 0 {
            match Captured::new(&c, rate, shelf) {
                Ok(a) => return Box::new(Self { amp: Amp::Capture(a), even: 1.0, wrong }),
                Err(p) => wrong[0] = Some(p),
            }
        }
        let file = if c.cabinet_file > 0 { shelf.cabinet(c.cabinet_file, rate).ok() } else { None };
        Box::new(Self { amp: Amp::Circuit(Rig::new(&c, rate, file)), even: gain(EVEN[c.model as usize]), wrong })
    }
    fn next(&mut self, x: f32) -> [f32; 3] {
        match &mut self.amp { Amp::Circuit(a) => a.next(x), Amp::Capture(a) => a.next(x) }.map(|h| h * self.even)
    }
}

enum Ask {
    Make(Choice),
    /// An amp that is no longer played, to be thrown away where that may take time.
    Old(Box<Loud>),
}

/// Makes amps beside the sound, because that takes longer than a block.
struct Workshop {
    ask: rtrb::Producer<Ask>,
    new: rtrb::Consumer<Box<Loud>>,
    thread: Thread,
    ends: Arc<AtomicBool>,
}

impl Workshop {
    fn open(rate: f32) -> Option<Self> {
        let (ask, mut asked) = rtrb::RingBuffer::new(8);
        let (mut gives, new) = rtrb::RingBuffer::new(2);
        let ends = Arc::new(AtomicBool::new(false));
        let end = ends.clone();
        let t = std::thread::Builder::new().name("GuitarSmith".into()).spawn(move || {
            let mut shelf = Shelf::default();
            while !end.load(Relaxed) {
                let mut wanted = None;
                while let Ok(a) = asked.pop() {
                    match a {
                        Ask::Make(c) => wanted = Some(c),
                        Ask::Old(rig) => drop(rig),
                    }
                }
                match wanted {
                    Some(c) => { let _ = gives.push(Loud::new(&c, rate, &mut shelf)); }
                    None => std::thread::park(),
                }
            }
        }).ok()?;
        Some(Self { ask, new, thread: t.thread().clone(), ends })
    }
}

impl Drop for Workshop {
    fn drop(&mut self) {
        self.ends.store(true, Relaxed);
        self.thread.unpark();
    }
}

struct Smith {
    rate: f32,
    v: Vec<f32>,
    rig: Option<Box<Loud>>,
    /// The one before, which still sounds while the new one comes in.
    old: Option<Box<Loud>>,
    fade: f32,
    made: Option<Choice>,
    since: usize,
    shop: Option<Workshop>,
    exact: bool,
    shelf: Shelf,
    units: [pedals::Unit; PLACES],
    space: room::Space,
    tuner: Listener,
    tunes: bool,
    /// What goes round the amp, as late as it is.
    dry: [f32; Rig::late()],
    spot: usize,
    /// Level in, blend of the microphones, room, level out, and how much of the amp; these glide.
    now: [f32; 5],
    to: [f32; 5],
    glide: f32,
    loud: [f32; 2],
}

impl Smith {
    fn new(rate: f32) -> Self {
        let v: Vec<f32> = PARAMS.iter().map(|p| p.normal).collect();
        let mut s = Self {
            rate, rig: None, old: None, fade: 1.0, made: None, since: 0, shop: Workshop::open(rate), exact: false, shelf: Shelf::default(),
            units: std::array::from_fn(|_| pedals::Unit::new(rate)), space: room::Space::new(rate), tuner: Listener::new(rate, 30.0), tunes: false,
            dry: [0.0; Rig::late()], spot: 0, now: [0.0; 5], to: [0.0; 5], glide: speed(15.0, rate), loud: [0.0; 2], v: Vec::new(),
        };
        s.set(&v);
        s
    }

    /// Gets a new amp when the values ask for one.
    fn change(&mut self) {
        if let Some(shop) = &mut self.shop && self.old.is_none() && let Ok(rig) = shop.new.pop() {
            self.old = self.rig.replace(rig);
            self.fade = 0.0;
        }
        let wanted = choice(&self.v);
        if self.made == Some(wanted) || self.since < OFTEN { return }
        if self.exact || self.shop.is_none() {
            if self.old.is_some() { return }
            self.old = self.rig.replace(Loud::new(&wanted, self.rate, &mut self.shelf));
            self.fade = 0.0;
        } else if let Some(shop) = &mut self.shop {
            if shop.ask.push(Ask::Make(wanted)).is_err() { return }
            shop.thread.unpark();
        }
        (self.made, self.since) = (Some(wanted), 0);
    }

    fn part(&mut self, sound: &mut [f32]) {
        self.change();
        self.loud = self.loud.map(|l| l * 0.97);
        let power = self.to[4] > 0.0 || self.now[4] > 1e-4;
        for f in sound.as_chunks_mut::<2>().0 {
            for (n, to) in self.now.iter_mut().zip(self.to) { *n += (to - *n) * self.glide }
            let [level, blend, air, out, amp] = self.now;
            let x = (f[0] + f[1]) * 0.5 * level;
            self.loud[0] = self.loud[0].max(x.abs());
            if self.tunes { self.tuner.hear(x) }
            let mut x = x;
            for (n, u) in self.units[..BEFORE].iter_mut().enumerate() { x = u.run(x, self.v[PEDALS + n * EACH + 1] > 0.5) }
            let straight = std::mem::replace(&mut self.dry[self.spot], x);
            self.spot = (self.spot + 1) % self.dry.len();
            let mut heard = [0.0; 3];
            if power && let Some(rig) = &mut self.rig {
                heard = rig.next(x);
                if let Some(old) = &mut self.old {
                    let was = old.next(x);
                    self.fade = (self.fade + 80.0 / self.rate).min(1.0);
                    for (h, w) in heard.iter_mut().zip(was) { *h = w + (*h - w) * self.fade }
                }
            }
            let mics = heard[0] * (1.0 - blend) + heard[1] * blend;
            let mut y = straight + (mics - straight) * amp;
            for (n, u) in self.units[BEFORE..].iter_mut().enumerate() { y = u.run(y, self.v[PEDALS + (BEFORE + n) * EACH + 1] > 0.5) }
            let around = self.space.run(straight + (heard[2] - straight) * amp);
            for (f, a) in f.iter_mut().zip(around) {
                *f = (y + a * air) * out;
                self.loud[1] = self.loud[1].max(f.abs());
            }
        }
        self.since = self.since.saturating_add(sound.len() / 2);
        if self.fade >= 1.0 && let Some(old) = self.old.take() && let Some(shop) = &mut self.shop && !self.exact {
            // With no place left it waits for the next time.
            if let Err(rtrb::PushError::Full(Ask::Old(old))) = shop.ask.push(Ask::Old(old)) { self.old = Some(old) } else { shop.thread.unpark() }
        }
    }
}

impl Effect for Smith {
    fn set(&mut self, values: &[f32]) {
        if self.v == values { return }
        self.v.clear();
        self.v.extend_from_slice(values);
        let v = &self.v;
        self.to = [gain(v[at::LEVEL]), v[at::BLEND] * 0.01, (v[at::ROOM_LEVEL] * 0.01).powi(2) * 2.0, gain(v[at::OUTPUT]), v[at::AMP_ON].round()];
        self.space.set(v[at::ROOM] as usize, v[at::AWAY]);
        self.tunes = false;
        for (n, u) in self.units.iter_mut().enumerate() {
            let s = &v[PEDALS + n * EACH..][..EACH];
            u.set(s[0] as usize, [s[2] * 0.1, s[3] * 0.1, s[4] * 0.1]);
            self.tunes |= s[0] as usize == 1 && s[1] > 0.5;
        }
    }

    fn process(&mut self, sound: &mut [f32]) {
        sound.chunks_mut(512).for_each(|s| self.part(s));
    }

    fn exact(&mut self) {
        self.exact = true;
    }

    /// Takes as long as making an amp does.
    fn reset(&mut self) {
        let wanted = choice(&self.v);
        // What the workshop still makes is not for now.
        self.shop = Workshop::open(self.rate);
        self.rig = Some(Loud::new(&wanted, self.rate, &mut self.shelf));
        (self.old, self.fade, self.made, self.since) = (None, 1.0, Some(wanted), OFTEN);
        self.units.iter_mut().for_each(pedals::Unit::clear);
        self.space.clear();
        self.tuner.clear();
        (self.dry, self.spot, self.now, self.loud) = ([0.0; Rig::late()], 0, self.to, [0.0; 2]);
    }

    fn latency(&self) -> usize {
        Rig::late()
    }

    /// The note in hertz while a tuner is on, the highest level in and out, and what is wrong with amp and cabinet files.
    fn sees(&self) -> [f32; 16] {
        let mut s = [0.0; 16];
        (s[0], s[1], s[2]) = (if self.tunes { self.tuner.hertz } else { 0.0 }, self.loud[0], self.loud[1]);
        if let Some(r) = &self.rig { for (s, w) in s[3..].iter_mut().zip(r.wrong) { *s = w.map_or(0.0, |w| w as u8 as f32) } }
        s
    }
}
