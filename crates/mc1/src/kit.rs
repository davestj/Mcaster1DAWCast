// SPDX-License-Identifier: GPL-3.0-or-later
//! What most effects are made of.

use std::f64::consts::TAU;

use crate::{Effect, Param, Unit, db, gain, speed};

/// b0, b1, b2, a1, a2.
pub type Curve = [f64; 5];

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    Peak,
    LowShelf,
    HighShelf,
    LowPass,
    HighPass,
    /// 0 dB in the middle.
    BandPass,
    /// As loud as before, but what is lower comes later.
    AllPass,
}

/// Formulas from the Audio EQ Cookbook by Robert Bristow-Johnson. Only the first three use the decibels.
pub fn curve(shape: Shape, db: f32, hertz: f32, q: f32, rate: f32) -> Curve {
    let a = 10f64.powf(f64::from(db) / 40.0);
    let w = TAU * f64::from(hertz.clamp(1.0, rate * 0.49)) / f64::from(rate);
    let (sin, cos) = w.sin_cos();
    let alpha = sin / (2.0 * f64::from(q));
    let side = 2.0 * a.sqrt() * alpha;
    let (up, down) = (a + 1.0, a - 1.0);
    let plain = |b: [f64; 3]| [b[0], b[1], b[2], 1.0 + alpha, -2.0 * cos, 1.0 - alpha];
    let [b0, b1, b2, a0, a1, a2] = match shape {
        Shape::LowShelf => [a * (up - down * cos + side), 2.0 * a * (down - up * cos), a * (up - down * cos - side), up + down * cos + side, -2.0 * (down + up * cos), up + down * cos - side],
        Shape::HighShelf => [a * (up + down * cos + side), -2.0 * a * (down + up * cos), a * (up + down * cos - side), up - down * cos + side, 2.0 * (down - up * cos), up - down * cos - side],
        Shape::Peak => [1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a],
        Shape::LowPass => plain([(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0]),
        Shape::HighPass => plain([(1.0 + cos) / 2.0, -1.0 - cos, (1.0 + cos) / 2.0]),
        Shape::BandPass => plain([alpha, 0.0, -alpha]),
        Shape::AllPass => plain([1.0 - alpha, -2.0 * cos, 1.0 + alpha]),
    };
    [b0 / a0, b1 / a0, b2 / a0, a1 / a0, a2 / a0]
}

/// A curve for both sides.
#[derive(Debug, Clone, Copy)]
pub struct Filter {
    pub curve: Curve,
    past: [[f64; 2]; 2],
}

impl Default for Filter {
    fn default() -> Self {
        Self { curve: [1.0, 0.0, 0.0, 0.0, 0.0], past: [[0.0; 2]; 2] }
    }
}

impl Filter {
    pub fn bend(&mut self, shape: Shape, db: f32, hertz: f32, q: f32, rate: f32) {
        self.curve = curve(shape, db, hertz, q, rate);
    }

    pub fn clear(&mut self) {
        self.past = [[0.0; 2]; 2];
    }

    pub fn one(&mut self, side: usize, x: f32) -> f32 {
        let ([b0, b1, b2, a1, a2], p, x) = (self.curve, &mut self.past[side], f64::from(x));
        let y = b0 * x + p[0];
        p[0] = b1 * x - a1 * y + p[1];
        p[1] = b2 * x - a2 * y;
        y as f32
    }

    pub fn run(&mut self, f: [f32; 2]) -> [f32; 2] {
        [self.one(0, f[0]), self.one(1, f[1])]
    }
}

/// One curve after another.
pub fn through(all: &mut [Filter], f: [f32; 2]) -> [f32; 2] {
    all.iter_mut().fold(f, |f, e| e.run(f))
}
pub fn through_one(all: &mut [Filter], x: f32) -> f32 {
    all.iter_mut().fold(x, |x, e| e.one(0, x))
}

/// Keeps the last sound, to give it back later.
pub struct Line {
    held: Vec<[f32; 2]>,
    at: usize,
}

impl Line {
    /// Room for at least so many frames.
    pub fn new(frames: usize) -> Self {
        Self { held: vec![[0.0; 2]; (frames + 4).next_power_of_two()], at: 0 }
    }

    pub fn clear(&mut self) {
        self.held.fill([0.0; 2]);
        self.at = 0;
    }

    pub fn push(&mut self, f: [f32; 2]) {
        self.at = (self.at + 1) & (self.held.len() - 1);
        self.held[self.at] = f;
    }

    /// 0 is the last one pushed.
    pub fn back(&self, frames: usize) -> [f32; 2] {
        self.held[self.at.wrapping_sub(frames) & (self.held.len() - 1)]
    }

    /// Between two frames, on a curve through the four around it.
    pub fn between(&self, frames: f32) -> [f32; 2] {
        let whole = frames.max(1.0).min(self.held.len() as f32 - 4.0);
        let (n, t) = (whole as usize, whole.fract());
        let [a, b, c, d] = [n - 1, n, n + 1, n + 2].map(|i| self.back(i));
        [0, 1].map(|s| {
            let (k1, k2, k3) = (0.5 * (c[s] - a[s]), a[s] - 2.5 * b[s] + 2.0 * c[s] - 0.5 * d[s], 0.5 * (d[s] - a[s]) + 1.5 * (b[s] - c[s]));
            b[s] + t * (k1 + t * (k2 + t * k3))
        })
    }
}

/// Follows a level, fast upwards and slowly down or the other way around.
pub fn follow(level: &mut f32, to: f32, up: f32, down: f32) {
    *level += (to - *level) * if to > *level { up } else { down };
}

/// Turns loud moments down at once and lets go softly, so nothing gets over it.
#[derive(Debug, Clone, Copy)]
pub struct Ceiling {
    now: f32,
}

impl Default for Ceiling {
    fn default() -> Self {
        Self { now: 1.0 }
    }
}

impl Ceiling {
    pub fn run(&mut self, f: [f32; 2], top: f32, lets_go: f32) -> [f32; 2] {
        let loudest = f[0].abs().max(f[1].abs());
        let allowed = if loudest > top { top / loudest } else { 1.0 };
        self.now = if allowed < self.now { allowed } else { self.now + (allowed - self.now) * lets_go };
        let g = self.now.min(allowed);
        [f[0] * g, f[1] * g]
    }

    /// As a factor.
    pub fn down(&self) -> f32 {
        self.now
    }
}

/// Warm distortion: tanh, without the harsh mirror tones a digital one has (first order antiderivative anti-aliasing).
#[derive(Debug, Clone, Copy, Default)]
pub struct Warm {
    past: [f64; 2],
}

impl Warm {
    /// `lean` moves the middle, which adds even harmonics. Quiet sound stays exactly as it was, also the highs.
    pub fn run(&mut self, side: usize, x: f32, drive: f32, lean: f32) -> f32 {
        x + self.adds(side, x, drive, lean)
    }

    fn bent(&mut self, side: usize, x: f32, drive: f32, lean: f32) -> f32 {
        let (drive, lean) = (f64::from(drive.max(1e-3)), f64::from(lean));
        let x = f64::from(x) * drive + lean;
        let old = std::mem::replace(&mut self.past[side], x);
        // ln(cosh(x)), also where cosh would be too big.
        let whole = |x: f64| x.abs() + (-2.0 * x.abs()).exp().ln_1p() - std::f64::consts::LN_2;
        let y = if (x - old).abs() < 1e-4 { ((x + old) * 0.5).tanh() } else { (whole(x) - whole(old)) / (x - old) };
        let still = lean.tanh();
        ((y - still) / (drive * (1.0 - still * still))) as f32
    }

    /// Only what the distortion adds. Quiet sound gives nothing, so it can be added to the sound as it was.
    pub fn adds(&mut self, side: usize, x: f32, drive: f32, lean: f32) -> f32 {
        let old = self.past[side];
        let y = self.bent(side, x, drive, lean);
        let (d, lean) = (f64::from(drive.max(1e-3)), f64::from(lean));
        // `bent` is half a frame late, and so is the middle between two frames.
        y - ((old + self.past[side]) * 0.5 - lean) as f32 / d as f32
    }

    pub fn clear(&mut self) {
        self.past = [0.0; 2];
    }
}

/// Cheap noise that is the same every time.
#[derive(Debug, Clone, Copy)]
pub struct Dice(pub u32);

impl Dice {
    /// From 0 to 1.
    pub fn roll(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / 16_777_216.0
    }
}

/// The sound of an effect. Its knobs arrive already smoothed.
pub trait Part: Send {
    /// Called before the first sound and whenever a value is different, at most once in 32 frames.
    fn tune(&mut self, values: &[f32]);
    /// `key` is another track it listens to, as long as the sound, or empty.
    fn run(&mut self, sound: &mut [[f32; 2]], key: &[[f32; 2]]);
    fn clear(&mut self);
    fn latency(&self) -> usize {
        0
    }
    /// The most it turned down since last asked, in decibels.
    fn reduction(&mut self) -> f32 {
        0.0
    }
    /// The place in the song of the next frame.
    fn place(&mut self, _frame: i64) {}
    /// What its window shows, such as notes.
    fn sees(&self) -> [f32; 16] {
        [0.0; 16]
    }
}

/// Frames between two small steps towards new settings, so that turning a knob doesn't crackle.
const STEP: usize = 32;

struct Glide<P> {
    part: P,
    params: &'static [Param],
    wanted: Vec<f32>,
    now: Vec<f32>,
    fresh: bool,
}

pub fn glide<P: Part + 'static>(params: &'static [Param], part: P) -> Box<dyn Effect> {
    let normal: Vec<f32> = params.iter().map(|p| p.normal).collect();
    Box::new(Glide { part, params, wanted: normal.clone(), now: normal, fresh: true })
}

impl<P: Part> Glide<P> {
    fn approach(&mut self) {
        let mut new = self.fresh;
        for ((now, to), p) in self.now.iter_mut().zip(&self.wanted).zip(self.params) {
            if now == to { continue }
            new = true;
            let rest = to - *now;
            let jumps = self.fresh || matches!(p.unit, Unit::Choice(_));
            *now = if jumps || rest.abs() <= 0.001 * (p.high - p.low) { *to } else { *now + rest * 0.15 };
        }
        if new { self.part.tune(&self.now) }
        self.fresh = false;
    }
}

impl<P: Part> Effect for Glide<P> {
    fn set(&mut self, values: &[f32]) {
        if values.len() == self.wanted.len() {
            self.wanted.copy_from_slice(values);
        }
    }

    fn process(&mut self, sound: &mut [f32]) {
        self.process_keyed(sound, &[]);
    }

    fn process_keyed(&mut self, sound: &mut [f32], key: &[f32]) {
        let key = key.as_chunks::<2>().0;
        for (n, part) in sound.as_chunks_mut::<2>().0.chunks_mut(STEP).enumerate() {
            self.approach();
            let key = key.get(n * STEP..n * STEP + part.len()).unwrap_or_default();
            self.part.run(part, key);
        }
    }

    fn reset(&mut self) {
        self.part.clear();
        self.fresh = true;
    }

    fn latency(&self) -> usize {
        self.part.latency()
    }

    fn reduction(&mut self) -> f32 {
        self.part.reduction()
    }

    fn place(&mut self, frame: i64) {
        self.part.place(frame);
    }

    fn sees(&self) -> [f32; 16] {
        self.part.sees()
    }
}

/// K-weighted loudness, as in ITU-R BS.1770: how loud both sides together seem right now, as power.
pub struct Ear {
    shelf: Filter,
    low: Filter,
}

impl Ear {
    pub fn new(rate: f32) -> Self {
        let mut e = Self { shelf: Filter::default(), low: Filter::default() };
        e.shelf.bend(Shape::HighShelf, 4.0, 1_682.0, 0.707, rate);
        e.low.bend(Shape::HighPass, 0.0, 38.1, 0.5, rate);
        e
    }

    pub fn hear(&mut self, f: [f32; 2]) -> f32 {
        let f = self.shelf.run(f);
        let f = self.low.run(f);
        f[0] * f[0] + f[1] * f[1]
    }

    pub fn clear(&mut self) {
        self.shelf.clear();
        self.low.clear();
    }

    pub fn lufs(power: f32) -> f32 {
        -0.691 + 10.0 * power.max(1e-12).log10()
    }
}

/// The frames of a time.
pub fn frames(ms: f32, rate: f32) -> usize {
    (ms * 0.001 * rate).round().max(0.0) as usize
}

/// Mixes an effect with what went in.
pub fn mix(dry: [f32; 2], wet: [f32; 2], share: f32) -> [f32; 2] {
    [dry[0] + (wet[0] - dry[0]) * share, dry[1] + (wet[1] - dry[1]) * share]
}

/// Opens and closes: compared with a level, held open for a while.
pub struct Gate {
    open: bool,
    hold: usize,
    pub now: f32,
}

impl Gate {
    pub fn new() -> Self {
        Self { open: true, hold: 0, now: 1.0 }
    }

    /// Opens above `level` and closes 3 dB below, after `hold` frames. Closed it lets `least` through.
    pub fn run(&mut self, loud: f32, level: f32, hold: usize, least: f32, opens: f32, closes: f32) -> f32 {
        if loud > level {
            (self.open, self.hold) = (true, hold);
        } else if loud < level * 0.708 {
            if self.hold > 0 { self.hold -= 1 } else { self.open = false }
        }
        follow(&mut self.now, if self.open { 1.0 } else { least }, opens, closes);
        self.now
    }
}

/// The speeds of both directions in milliseconds.
pub fn speeds(up: f32, down: f32, rate: f32) -> [f32; 2] {
    [speed(up, rate), speed(down, rate)]
}

pub const fn percent(name: &'static str, normal: f32, about: &'static str) -> Param {
    Param { name, unit: Unit::Percent, low: 0.0, high: 100.0, normal, about }
}
pub const fn blend() -> Param {
    percent("Mix", 100.0, "How much of the effect, and how much of the sound as it was")
}
pub const fn knob(name: &'static str, unit: Unit, low: f32, high: f32, normal: f32, about: &'static str) -> Param {
    Param { name, unit, low, high, normal, about }
}
pub const fn choice(name: &'static str, of: &'static [&'static str], normal: f32, about: &'static str) -> Param {
    Param { name, unit: Unit::Choice(of), low: 0.0, high: (of.len() - 1) as f32, normal, about }
}
pub const fn switch(name: &'static str, on: bool, about: &'static str) -> Param {
    choice(name, &["Off", "On"], if on { 1.0 } else { 0.0 }, about)
}

/// Whether a switch is on, and which of several is chosen.
pub fn on(v: f32) -> bool {
    v >= 0.5
}
pub fn which(v: f32) -> usize {
    v.round().max(0.0) as usize
}

/// One of our effects made of a `Part`.
macro_rules! effect {
    ($it:ident, $id:literal, $name:literal, $short:literal, $kind:ident, $about:literal, [$($p:expr),* $(,)?], [$($q:expr),* $(,)?], $new:expr) => {
        pub static $it: $crate::About = $crate::About {
            id: $id,
            name: $name,
            short: $short,
            kind: $crate::Kind::$kind,
            about: $about,
            keyed: None,
            params: &[$($p),*],
            presets: &[$($q),*],
            new: |rate| $crate::kit::glide($it.params, $new(rate)),
        };
    };
}
pub(crate) use effect;

pub const fn output() -> Param {
    knob("Output", Unit::Db, -12.0, 6.0, 0.0, "Level at the end")
}

/// Turns loud sound down.
pub struct Squeeze {
    pub now: f32,
    least: f32,
}

pub struct Press {
    pub threshold: f32,
    pub ratio: f32,
    /// How many decibels below and above the threshold it bends.
    pub knee: f32,
    /// Speeds.
    pub attack: f32,
    pub release: f32,
}

impl Squeeze {
    pub fn new() -> Self {
        Self { now: 1.0, least: 1.0 }
    }

    pub fn run(&mut self, loud: f32, p: &Press) -> f32 {
        let over = db(loud) - p.threshold;
        let over = if over >= p.knee { over } else if over > -p.knee { (over + p.knee).powi(2) / (4.0 * p.knee) } else { 0.0 };
        let to = if over > 0.0 { gain(-over * (1.0 - 1.0 / p.ratio.max(1.0))) } else { 1.0 };
        follow(&mut self.now, to, p.release, p.attack);
        self.least = self.least.min(self.now);
        self.now
    }

    pub fn down(&mut self) -> f32 {
        -db(std::mem::replace(&mut self.least, 1.0))
    }
}

/// Turns quiet sound further down, at most by 80 dB.
pub struct Expand {
    now: f32,
    hold: usize,
}

impl Expand {
    pub fn new() -> Self {
        Self { now: 1.0, hold: 0 }
    }

    pub fn run(&mut self, loud: f32, threshold: f32, ratio: f32, hold: usize, opens: f32, closes: f32) -> f32 {
        let under = threshold - db(loud);
        let to = if under <= 0.0 {
            self.hold = hold;
            1.0
        } else if self.hold > 0 {
            self.hold -= 1;
            return self.now;
        } else { gain(-(under * (ratio - 1.0)).min(80.0)) };
        follow(&mut self.now, to, opens, closes);
        self.now
    }
}

/// How loud both sides are, without following single waves.
#[derive(Default, Clone, Copy)]
pub struct Level(pub f32);

impl Level {
    pub fn peak(&mut self, f: [f32; 2], up: f32, down: f32) -> f32 {
        follow(&mut self.0, f[0].abs().max(f[1].abs()), up, down);
        self.0
    }

    pub fn rms(&mut self, x: f32, c: f32) -> f32 {
        self.0 += (x * x - self.0) * c;
        self.0.max(0.0).sqrt()
    }
}

/// Turns down one band when it gets loud, and leaves the rest as it was.
#[derive(Default)]
pub struct Hiss {
    hear: Filter,
    cut: Filter,
    level: f32,
    pub down: f32,
}

impl Hiss {
    pub fn bend(&mut self, hertz: f32, q: f32, rate: f32) {
        self.hear.bend(Shape::BandPass, 0.0, hertz, q, rate);
        self.cut.curve = self.hear.curve;
    }

    /// The sound, and what it listens to.
    pub fn run(&mut self, f: [f32; 2], threshold: f32, range: f32, rate: f32) -> ([f32; 2], f32) {
        let heard = self.hear.one(0, (f[0] + f[1]) * 0.5);
        follow(&mut self.level, heard.abs(), speed(0.5, rate), speed(20.0, rate));
        let over = (db(self.level) - threshold).clamp(0.0, range);
        self.down = self.down.max(over);
        let band = self.cut.run(f);
        let take = 1.0 - gain(-over);
        ([f[0] - band[0] * take, f[1] - band[1] * take], heard)
    }

    pub fn clear(&mut self) {
        self.hear.clear();
        self.cut.clear();
        (self.level, self.down) = (0.0, 0.0);
    }
}
