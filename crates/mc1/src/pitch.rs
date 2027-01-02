// SPDX-License-Identifier: GPL-3.0-or-later
//! Effects that hear or change notes.

use std::sync::Arc;

use realfft::{RealFftPlanner, RealToComplex, num_complex::Complex32};

use crate::kit::*;
use crate::rooms::{PLATE, Plan, Room};
use crate::tubes::Tube;
use crate::{Unit, db, gain, speed};

/// Makes sound higher or lower without changing how fast it goes: it reads faster or slower, and jumps by whole waves.
struct Shift {
    line: Line,
    /// For comparing.
    mono: Vec<f32>,
    n: usize,
    now: f32,
    old: f32,
    fade: usize,
    fade_all: usize,
    middle: f32,
    reach: f32,
}

impl Shift {
    fn new(rate: f32) -> Self {
        let size = frames(90.0, rate).next_power_of_two();
        let middle = frames(24.0, rate) as f32;
        Self { line: Line::new(size), mono: vec![0.0; size], n: 0, now: middle, old: middle, fade: 0, fade_all: frames(6.0, rate), middle, reach: frames(13.0, rate) as f32 }
    }
    fn latency(&self) -> usize {
        self.middle as usize
    }
    /// How many frames away the sound looks most like it does here.
    fn twin(&self, back: bool) -> f32 {
        let mask = self.mono.len() - 1;
        let here = self.now as usize;
        // An octave up it reads a whole fade ahead while fading, so shorter jumps would never catch up.
        let (least, most) = (self.fade_all * 3 / 2, (self.reach * 1.6) as usize);
        let score = |j: usize| {
            let there = if back { here + j } else { here.saturating_sub(j) };
            let (mut both, mut power) = (0.0, 1e-9);
            for k in (0..self.fade_all * 2).step_by(4) {
                // Before and after the place itself, as far as there is sound.
                let (a, b) = (self.mono[self.n.wrapping_sub(here + k) & mask], self.mono[self.n.wrapping_sub(there + k) & mask]);
                both += a * b;
                power += b * b;
            }
            both * both.abs() / power
        };
        let best = |of: &mut dyn Iterator<Item = usize>| of.fold((least, f32::MIN), |m, j| { let s = score(j); if s > m.1 { (j, s) } else { m } }).0;
        let near = best(&mut (least..most).step_by(5));
        best(&mut (near.saturating_sub(4).max(least)..near + 5)) as f32
    }
    fn run(&mut self, f: [f32; 2], ratio: f32) -> [f32; 2] {
        self.line.push(f);
        self.n = (self.n + 1) & (self.mono.len() - 1);
        self.mono[self.n] = f[0] + f[1];
        let drift = 1.0 - ratio;
        self.now += drift;
        self.old += drift;
        if self.fade > 0 { self.fade -= 1 }
        else if (self.now - self.middle).abs() > self.reach {
            let back = self.now < self.middle;
            let jump = self.twin(back);
            self.old = self.now;
            self.now += if back { jump } else { -jump };
            self.fade = self.fade_all;
        }
        let new = self.line.between(self.now.max(2.0));
        if self.fade == 0 { return new }
        let t = self.fade as f32 / self.fade_all as f32;
        mix(new, self.line.between(self.old.max(2.0)), t * t * (3.0 - 2.0 * t))
    }
    fn clear(&mut self) {
        self.line.clear();
        self.mono.fill(0.0);
        (self.n, self.now, self.old, self.fade) = (0, self.middle, self.middle, 0);
    }
}

/// Hears which note is sung.
pub struct Listener {
    rate: f32,
    /// Hertz it looks down to.
    lowest: f32,
    every: usize,
    soft: [Filter; 2],
    held: Vec<f32>,
    n: usize,
    /// Hertz, or 0.
    pub hertz: f32,
}

const HEARD: usize = 1_024;
const LOOKED: usize = 512;

impl Listener {
    pub fn new(rate: f32, lowest: f32) -> Self {
        let every = (rate / 12_000.0).round().max(1.0) as usize;
        let mut soft: [Filter; 2] = Default::default();
        soft.iter_mut().for_each(|s| s.bend(Shape::LowPass, 0.0, 1_800.0, 0.707, rate));
        Self { rate: rate / every as f32, lowest, every, soft, held: vec![0.0; HEARD], n: 0, hertz: 0.0 }
    }
    pub fn hear(&mut self, x: f32) {
        let x = through_one(&mut self.soft, x);
        self.n += 1;
        if !self.n.is_multiple_of(self.every) { return }
        let n = self.n / self.every;
        self.held[n % HEARD] = x;
        if n.is_multiple_of(128) { self.hertz = self.find(n) }
    }
    fn find(&self, n: usize) -> f32 {
        let at = |i: usize| self.held[(n + 1 + i) % HEARD];
        let (short, long) = ((self.rate / 1_100.0) as usize, (self.rate / self.lowest) as usize);
        let mut same = [0.0f32; HEARD - LOOKED];
        let long = long.min(same.len() - 2);
        let here: f32 = (HEARD - LOOKED..HEARD).map(|i| at(i) * at(i)).sum();
        if here < 1e-4 { return 0.0 }
        for (lag, same) in same.iter_mut().enumerate().take(long + 2).skip(short - 1) {
            let (mut both, mut power) = (0.0, 1e-9);
            for i in HEARD - LOOKED..HEARD {
                let old = at(i - lag);
                both += at(i) * old;
                power += old * old;
            }
            *same = both / (here * power).sqrt();
        }
        let most = same[short..=long].iter().fold(0.0f32, |m, v| m.max(*v));
        if most < 0.7 { return 0.0 }
        // The first top that is nearly the highest; later ones are octaves below.
        let Some(lag) = (short..=long).find(|l| same[*l] > most * 0.93 && same[*l] >= same[l - 1] && same[*l] >= same[l + 1]) else { return 0.0 };
        let (a, b, c) = (same[lag - 1], same[lag], same[lag + 1]);
        let bend = a - 2.0 * b + c;
        let more = if bend.abs() > 1e-9 { (0.5 * (a - c) / bend).clamp(-0.5, 0.5) } else { 0.0 };
        self.rate / (lag as f32 + more)
    }
    pub fn clear(&mut self) {
        self.soft.iter_mut().for_each(Filter::clear);
        self.held.fill(0.0);
        (self.n, self.hertz) = (0, 0.0);
    }
}

const MAJOR: [bool; 12] = [true, false, true, false, true, true, false, true, false, true, false, true];
const MINOR: [bool; 12] = [true, false, true, true, false, true, false, true, true, false, true, false];

/// The nearest note of a key: 0 is every note, then C major, C minor, C# major and so on. Notes count from C, A4 is 69.
fn nearest(note: f32, key: usize) -> f32 {
    let fits = |n: i32| {
        if key == 0 { return true }
        let (root, minor) = ((key as i32 - 1) / 2, (key - 1) % 2 == 1);
        let step = (n - root).rem_euclid(12) as usize;
        if minor { MINOR[step] } else { MAJOR[step] }
    };
    let near = note.round() as i32;
    (near - 3..=near + 3).filter(|n| fits(*n)).map(|n| n as f32).min_by(|a, b| (a - note).abs().total_cmp(&(b - note).abs())).unwrap_or(note)
}

effect!(DELAY, "mc1.delay.mpx1", "MC1 Lexicon MPX 1 Pitch + Delay", "MPX 1", Delay, "Two voices at other pitches, four echoes, and both step back while you sing", [
    knob("Pitch 1", Unit::Semitones, -12.0, 12.0, 0.0, "First voice, in semitones"),
    knob("Pitch 2", Unit::Semitones, -12.0, 12.0, 1.2, "Second voice, in semitones"),
    knob("P1 Delay", Unit::Ms, 0.0, 200.0, 10.0, "How much later the first voice comes"),
    knob("P2 Delay", Unit::Ms, 0.0, 200.0, 20.0, "How much later the second voice comes"),
    knob("Tap 1", Unit::Ms, 0.0, 1_500.0, 300.0, "When the first echo comes"),
    knob("Tap 2", Unit::Ms, 0.0, 1_500.0, 600.0, "When the second echo comes"),
    knob("Tap 3", Unit::Ms, 0.0, 1_500.0, 900.0, "When the third echo comes"),
    knob("Tap 4", Unit::Ms, 0.0, 1_500.0, 1_200.0, "When the fourth echo comes"),
    knob("Feedback", Unit::Percent, 0.0, 95.0, 38.0, "How often the echoes come back"),
    knob("Duck Thresh", Unit::Db, -60.0, 0.0, -30.0, "While the sound is louder than this, the effect steps back"),
    knob("Duck Ratio", Unit::Ratio, 1.0, 20.0, 6.7, "How far it steps back. 1 is not at all."),
    percent("Mix", 30.0, "How much of the effect, and how much of the sound as it was"),
], [
    ("Default", &[]),
    ("Small Room", &[(1, 0.0), (4, 75.0), (5, 150.0), (6, 225.0), (7, 300.0), (8, 19.0), (11, 25.0)]),
    ("Large Hall", &[(0, -0.5), (1, 0.5), (4, 450.0), (5, 750.0), (6, 1_050.0), (7, 1_350.0), (8, 52.0), (11, 35.0)]),
    ("Plate", &[(0, -1.0), (1, 1.0), (2, 20.0), (3, 30.0), (4, 120.0), (5, 240.0), (8, 33.0)]),
    ("Octave Below", &[(0, -12.0), (1, -12.0), (8, 0.0), (10, 1.0)]),
], |rate| Taps { rate, v: [0.0; 12], voices: [Shift::new(rate), Shift::new(rate)], late: [Line::new(frames(200.0, rate)), Line::new(frames(200.0, rate))], echo: Line::new(frames(1_500.0, rate)), taps: [0.0; 4], level: 0.0, duck: 1.0, most: 1.0 });

struct Taps { rate: f32, v: [f32; 12], voices: [Shift; 2], late: [Line; 2], echo: Line, taps: [f32; 4], level: f32, duck: f32, most: f32 }
impl Part for Taps {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
        self.taps = [4, 5, 6, 7].map(|n| (v[n] * 0.001 * self.rate).max(1.0));
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let v = self.v;
        let (up, down, soft) = (speed(5.0, self.rate), speed(250.0, self.rate), speed(20.0, self.rate));
        let ratio = [0, 1].map(|n| 2f32.powf(v[n] / 12.0));
        let late = [2, 3].map(|n| frames(v[n], self.rate));
        for f in sound {
            let mut wet = [0.0; 2];
            for n in 0..2 {
                self.late[n].push(self.voices[n].run(*f, ratio[n]));
                let x = self.late[n].back(late[n]);
                // One a little to the left, the other a little to the right.
                let side = if n == 0 { [0.6, 0.4] } else { [0.4, 0.6] };
                wet = [wet[0] + x[0] * side[0], wet[1] + x[1] * side[1]];
            }
            let echo = self.taps.iter().fold([0.0; 2], |s, t| {
                let x = self.echo.back(*t as usize - 1);
                [s[0] + x[0] * 0.25, s[1] + x[1] * 0.25]
            });
            self.echo.push([0, 1].map(|s| f[s] + echo[s] * v[8] * 0.01));
            follow(&mut self.level, f[0].abs().max(f[1].abs()), up, down);
            let over = (db(self.level) - v[9]).max(0.0) * (1.0 - 1.0 / v[10]);
            self.duck += (gain(-over) - self.duck) * soft;
            self.most = self.most.min(self.duck);
            *f = mix(*f, [0, 1].map(|s| (wet[s] + echo[s] * 1.6) * self.duck), v[11] * 0.01);
        }
    }
    fn clear(&mut self) {
        self.voices.iter_mut().for_each(Shift::clear);
        self.late.iter_mut().for_each(Line::clear);
        self.echo.clear();
        (self.level, self.duck, self.most) = (0.0, 1.0, 1.0);
    }
    fn reduction(&mut self) -> f32 {
        -db(std::mem::replace(&mut self.most, 1.0))
    }
}

// The first version moved notes away from the right ones, and nearly silenced single tones.
effect!(PRODUCER, "mc1.channel.vocal_producer", "MC1 Vocal Producer Pro", "Vocal Producer", Channel, "A whole vocal chain: tuning, tube, compressor, equalizer, echo and plate", [
    percent("Pitch Correct", 50.0, "How far it pulls notes to the right ones"),
    percent("Pitch Speed", 60.0, "At once to the left, like a robot; naturally slow to the right"),
    choice("Key", &["Chromatic", "C Major", "C Minor", "C# Major", "C# Minor", "D Major", "D Minor", "D# Major", "D# Minor", "E Major", "E Minor", "F Major", "F Minor", "F# Major", "F# Minor", "G Major", "G Minor", "G# Major", "G# Minor", "A Major", "A Minor", "A# Major", "A# Minor", "B Major", "B Minor"], 0.0, "The notes that are right. Chromatic is all of them."),
    percent("Drive", 30.0, "Warmth of the tube"),
    percent("Compression", 50.0, "Brings quiet and loud words closer"),
    percent("EQ Low", 50.0, "Lows. 50% changes nothing."),
    percent("EQ Mid", 50.0, "Mids. 50% changes nothing."),
    percent("EQ High", 50.0, "Highs. 50% changes nothing."),
    percent("Delay", 15.0, "Loudness of the echo"),
    knob("Delay Time", Unit::Ms, 50.0, 500.0, 185.0, "When the echo comes"),
    percent("Reverb", 25.0, "Loudness of the plate"),
    percent("Reverb Decay", 40.0, "How long the plate sounds"),
    blend(), output(),
], [
    ("Default", &[]),
    ("Pop Vocal", &[(0, 80.0), (1, 20.0), (3, 40.0), (4, 60.0), (5, 45.0), (6, 48.0), (7, 58.0), (8, 10.0), (9, 162.0), (10, 30.0), (11, 35.0)]),
    ("R&B Smooth", &[(0, 55.0), (1, 50.0), (3, 55.0), (4, 55.0), (5, 55.0), (7, 52.0), (8, 20.0), (9, 208.0), (10, 35.0), (11, 50.0)]),
    ("Natural", &[(0, 25.0), (1, 75.0), (3, 20.0), (4, 40.0), (8, 5.0), (10, 15.0), (11, 30.0)]),
    ("Robot", &[(0, 100.0), (1, 0.0)]),
], |rate| Producer {
    rate, v: [0.0; 14], ear: Listener::new(rate, 62.0), shift: Shift::new(rate), ratio: 1.0, sung: 0.0, tube: Tube::new(rate), level: Level(0.0), comp: Squeeze::new(),
    eq: Default::default(), echo: Line::new(frames(500.0, rate)), soft: [0.0; 2], room: Room::new(rate), dry: Line::new(frames(24.0, rate)), top: Ceiling::default(),
});

struct Producer { rate: f32, v: [f32; 14], ear: Listener, shift: Shift, ratio: f32, sung: f32, tube: Tube, level: Level, comp: Squeeze, eq: [Filter; 3], echo: Line, soft: [f32; 2], room: Room, dry: Line, top: Ceiling }
impl Part for Producer {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
        self.tube.tune(&[3.0 + v[3] * 0.06, v[3], 40.0 + v[3] * 0.3, 0.6, 90.0, 40.0, 0.0, 15.0, 1.5, 0.0]);
        self.eq[0].bend(Shape::LowShelf, (v[5] - 50.0) * 0.24, 150.0, 0.707, self.rate);
        self.eq[1].bend(Shape::Peak, (v[6] - 50.0) * 0.24, 1_500.0, 0.6, self.rate);
        self.eq[2].bend(Shape::HighShelf, (v[7] - 50.0) * 0.24, 6_000.0, 0.707, self.rate);
        self.room.build(Plan { lines: PLATE, wait: 30.0, size: 1.3, decay: 0.4 * 20f32.powf(v[11] * 0.01), damping: 0.4, cut: 150.0, sway: (0.8, 0.45), ..Plan::default() });
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let v = self.v;
        let (amount, soft) = (v[0] * 0.01, speed(1.0 + v[1] * v[1] * 0.03, self.rate));
        let wanted = if self.ear.hertz > 0.0 && amount > 0.01 {
            let note = 69.0 + 12.0 * (self.ear.hertz / 440.0).log2();
            self.sung = note;
            2f32.powf((nearest(note, which(v[2])) - note) * amount / 12.0)
        } else { 1.0 };
        for f in sound.iter_mut() {
            self.dry.push(*f);
            self.ear.hear((f[0] + f[1]) * 0.5);
            self.ratio += (wanted - self.ratio) * soft;
            *f = self.shift.run(*f, self.ratio);
        }
        self.tube.run(sound, &[]);
        let press = v[4] * 0.01;
        let p = Press { threshold: -6.0 - press * 24.0, ratio: 1.0 + press * 5.0, knee: 5.0, attack: speed(8.0, self.rate), release: speed(150.0, self.rate) };
        let (up, out) = (gain(press * press * 14.0), gain(v[13]));
        let (c, later, lets_go) = (speed(10.0, self.rate), frames(v[9], self.rate), speed(80.0, self.rate));
        let mut wet = [[0.0; 2]; 64];
        for part in sound.chunks_mut(64) {
            for (f, w) in part.iter_mut().zip(&mut wet) {
                let g = self.comp.run(self.level.rms(f[0].abs().max(f[1].abs()), c), &p) * up;
                let x = through(&mut self.eq, f.map(|x| x * g));
                let old = self.echo.back(later);
                self.soft = [0, 1].map(|s| self.soft[s] + (old[s] - self.soft[s]) * 0.35);
                self.echo.push([0, 1].map(|s| x[s] + self.soft[s] * 0.3));
                *f = [0, 1].map(|s| x[s] + self.soft[s] * v[8] * 0.01);
                *w = *f;
            }
            let wet = &mut wet[..part.len()];
            self.room.run(wet);
            for (f, w) in part.iter_mut().zip(wet) {
                let x = [0, 1].map(|s| (f[s] + w[s] * v[10] * 0.01) * out);
                *f = self.top.run(mix(self.dry.back(self.shift.latency()), x, v[12] * 0.01), 0.985, lets_go);
            }
        }
    }
    fn clear(&mut self) {
        self.ear.clear();
        self.shift.clear();
        self.tube.clear();
        self.room.clear();
        self.echo.clear();
        self.dry.clear();
        self.eq.iter_mut().for_each(Filter::clear);
        (self.ratio, self.sung, self.level, self.comp, self.soft, self.top) = (1.0, 0.0, Level(0.0), Squeeze::new(), [0.0; 2], Ceiling::default());
    }
    fn latency(&self) -> usize {
        self.shift.latency()
    }
    fn reduction(&mut self) -> f32 {
        self.comp.down()
    }
    fn sees(&self) -> [f32; 16] {
        let mut s = [0.0; 16];
        if self.ear.hertz > 0.0 { (s[0], s[1]) = (self.sung, self.sung + 12.0 * self.ratio.log2()) }
        s
    }
}

const WINDOW: usize = 8_192;

effect!(KEYS_OF, "mc1.analyzer.key_finder", "MC1 Topline Key Finder", "Key Finder", Analyzer, "Tells you the key of a song while it plays, and changes nothing", [
    percent("Sensitivity", 60.0, "Higher answers sooner, lower only when it is sure"),
    percent("Smoothing", 50.0, "Higher listens longer before it changes its mind"),
    knob("Concert Pitch", Unit::Hz, 430.0, 450.0, 440.0, "How high the A is tuned"),
    output(),
], [("Default", &[]), ("Steady", &[(0, 40.0), (1, 85.0)])], |rate: f32| {
    let every = (f32::max(rate, 8_000.0) / 8_000.0).round().max(1.0) as usize;
    let fft = RealFftPlanner::new().plan_fft_forward(WINDOW);
    let mut soft: [Filter; 2] = Default::default();
    soft.iter_mut().for_each(|s| s.bend(Shape::LowPass, 0.0, 2_500.0, 0.707, rate));
    Keys {
        rate: rate / every as f32, every, v: [0.0; 4], soft, held: vec![0.0; WINDOW], n: 0, time: vec![0.0; WINDOW],
        bins: vec![Complex32::default(); WINDOW / 2 + 1], scratch: vec![Complex32::default(); fft.get_scratch_len()], fft,
        window: (0..WINDOW).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / WINDOW as f32).cos()).collect(), notes: [0.0; 12], key: -1.0, sure: 0.0, next: (-1.0, 0),
    }
});

struct Keys {
    rate: f32, every: usize, v: [f32; 4], soft: [Filter; 2], held: Vec<f32>, n: usize, time: Vec<f32>, bins: Vec<Complex32>, scratch: Vec<Complex32>,
    fft: Arc<dyn RealToComplex<f32>>, window: Vec<f32>, notes: [f32; 12],
    /// 0 to 11 are C to B major, 12 to 23 minor, -1 is not known yet.
    key: f32, sure: f32, next: (f32, u32),
}

/// How much each note of a key is heard in real music (Krumhansl and Kessler).
const PROFILES: [[f32; 12]; 2] = [
    [6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88],
    [6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17],
];

/// How alike two rows are, from -1 to 1.
fn alike(a: &[f32; 12], b: &[f32; 12], turned: usize) -> f32 {
    let (ma, mb) = (a.iter().sum::<f32>() / 12.0, b.iter().sum::<f32>() / 12.0);
    let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
    for i in 0..12 {
        let (x, y) = (a[(i + turned) % 12] - ma, b[i] - mb);
        (ab, aa, bb) = (ab + x * y, aa + x * x, bb + y * y);
    }
    ab / (aa * bb).max(1e-12).sqrt()
}

impl Keys {
    fn listen(&mut self) {
        for i in 0..WINDOW { self.time[i] = self.held[(self.n + 1 + i) % WINDOW] * self.window[i] }
        let _ = self.fft.process_with_scratch(&mut self.time, &mut self.bins, &mut self.scratch);
        let wide = self.rate / WINDOW as f32;
        let mut notes = [0.0f32; 12];
        for i in (60.0 / wide) as usize..((2_000.0 / wide) as usize).min(WINDOW / 2 - 1) {
            let size = self.bins[i].norm_sqr();
            // Only tops, which are tones.
            if size < self.bins[i - 1].norm_sqr() || size < self.bins[i + 1].norm_sqr() { continue }
            let note = 69.0 + 12.0 * (i as f32 * wide / self.v[2]).log2();
            let off = (note - note.round()).abs();
            notes[(note.round() as i32).rem_euclid(12) as usize] += size.sqrt() * (1.0 - off);
        }
        let all: f32 = notes.iter().sum();
        if all < 0.5 {
            self.sure *= 0.95;
            return;
        }
        let soft = 0.5 * 0.05f32.powf(self.v[1] * 0.01);
        for (held, new) in self.notes.iter_mut().zip(notes) { *held += (new / all - *held) * soft }
        let (mut best, mut key) = (-1.0, -1.0);
        for turned in 0..12 {
            for (n, profile) in PROFILES.iter().enumerate() {
                let a = alike(&self.notes, profile, turned);
                if a > best { (best, key) = (a, (turned + n * 12) as f32) }
            }
        }
        self.next = if key == self.next.0 { (key, self.next.1 + 1) } else { (key, 1) };
        self.sure += (best.max(0.0) - self.sure) * 0.3;
        if best > 0.9 - self.v[0] * 0.006 && self.next.1 >= 3 { self.key = key }
    }
}

impl Part for Keys {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let out = gain(self.v[3]);
        for f in sound {
            let x = through_one(&mut self.soft, (f[0] + f[1]) * 0.5);
            self.n += 1;
            if self.n.is_multiple_of(self.every) {
                let n = self.n / self.every;
                self.held[n % WINDOW] = x;
                if n.is_multiple_of(WINDOW / 4) {
                    let all = std::mem::replace(&mut self.n, n);
                    self.listen();
                    self.n = all;
                }
            }
            *f = f.map(|x| x * out);
        }
    }
    fn clear(&mut self) {
        self.soft.iter_mut().for_each(Filter::clear);
        self.held.fill(0.0);
        (self.n, self.notes, self.key, self.sure, self.next) = (0, [0.0; 12], -1.0, 0.0, (-1.0, 0));
    }
    /// The twelve notes, the key and how sure it is.
    fn sees(&self) -> [f32; 16] {
        let mut s = [0.0; 16];
        s[..12].copy_from_slice(&self.notes);
        (s[12], s[13]) = (self.key, self.sure);
        s
    }
}
