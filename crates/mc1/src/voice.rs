// SPDX-License-Identifier: GPL-3.0-or-later
//! Podcast and voice effects, after the `fx_mc1_*.h` of the first Mcaster1DAWCast, with the same knobs.
//! What is different on purpose is said at each of them.

use crate::kit::*;
use crate::spectral::{BINS, Spectral};
use crate::{About, Kind, Unit, db, gain, speed};

// ---- Voice Lift: real second harmonics, a steeper low cut, and it never gets over full level.

pub static LIFT: About = About {
    id: "mc1.podcast.voice_lift",
    name: "MC1 Voice Lift Pro",
    short: "Voice Lift",
    kind: Kind::Channel,
    about: "Brings quiet microphones up, clean or with the warmth of a tube",
    keyed: None,
    params: &[
        knob("Gain", Unit::Db, 0.0, 30.0, 12.0, "How much louder"),
        choice("Mode", &["Clean", "Vintage JFET"], 0.0, "Vintage adds warmth"),
        percent("Warmth", 30.0, "How much warmth Vintage adds"),
        knob("HPF", Unit::Hz, 0.0, 120.0, 36.0, "Takes away rumble below this"),
        knob("Output", Unit::Db, -12.0, 6.0, 0.0, "Level at the end"),
    ],
    presets: &[("Default", &[]), ("Quiet Dynamic Mic", &[(0, 25.0)]), ("Warm Ribbon", &[(0, 18.0), (1, 1.0), (2, 55.0), (3, 30.0)])],
    new: |rate| glide(LIFT.params, Lift::new(rate)),
};

impl Lift {
    pub fn new(rate: f32) -> Self {
        Lift { rate, v: [0.0; 5], low: Filter::default(), warm: Warm::default(), top: Ceiling::default(), most: 1.0 }
    }
}
pub struct Lift { rate: f32, v: [f32; 5], low: Filter, warm: Warm, top: Ceiling, most: f32 }

impl Part for Lift {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
        self.low.bend(Shape::HighPass, 0.0, v[3].max(5.0), 0.707, self.rate);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let (up, out, lets_go) = (gain(self.v[0]), gain(self.v[4]), speed(80.0, self.rate));
        for f in sound {
            let mut x = self.low.run(*f).map(|x| x * up);
            if on(self.v[1]) {
                let w = self.v[2] * 0.01;
                x = [0, 1].map(|s| self.warm.run(s, x[s], 0.2 + w * 0.8, w * 0.5));
            }
            *f = self.top.run(x.map(|x| x * out), 0.985, lets_go);
            self.most = self.most.min(self.top.down());
        }
    }
    fn clear(&mut self) {
        self.low.clear();
        self.warm.clear();
        (self.top, self.most) = (Ceiling::default(), 1.0);
    }
    fn reduction(&mut self) -> f32 {
        -db(std::mem::replace(&mut self.most, 1.0))
    }
}

// ---- Plosive Killer: turns down only the thump, not the whole voice, and sees it coming.

pub static PLOSIVE: About = About {
    id: "mc1.podcast.plosive",
    name: "MC1 Plosive Killer",
    short: "Plosive Killer",
    kind: Kind::Restoration,
    about: "Takes the thump out of P and B sounds and leaves the voice alone",
    keyed: None,
    params: &[
        knob("Sensitivity", Unit::Db, -50.0, -20.0, -34.0, "Thumps above this level count. Lower finds more."),
        knob("Depth", Unit::Db, 0.0, 18.0, 9.9, "How much it turns thumps down"),
        knob("Speed", Unit::Ms, 0.5, 10.0, 3.4, "How fast it turns down"),
        knob("Recovery", Unit::Ms, 30.0, 300.0, 138.0, "How fast it lets go"),
        knob("Range", Unit::Hz, 50.0, 150.0, 80.0, "Thumps are below this"),
        blend(),
    ],
    presets: &[("Default", &[]), ("Close to the Mic", &[(0, -40.0), (1, 16.0), (4, 110.0)]), ("Gentle", &[(0, -30.0), (1, 6.0)])],
    new: |rate| glide(PLOSIVE.params, Plosive::new(rate)),
};

impl Plosive {
    pub fn new(rate: f32) -> Self {
        let ahead = frames(6.0, rate);
        Plosive { rate, v: [0.0; 6], low: Default::default(), line: Line::new(ahead), ahead, fast: 0.0, slow: 0.0, hold: 0, down: 1.0, most: 1.0 }
    }
}
pub struct Plosive { rate: f32, v: [f32; 6], low: [Filter; 2], line: Line, ahead: usize, fast: f32, slow: f32, hold: usize, down: f32, most: f32 }

impl Part for Plosive {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
        self.low[0].bend(Shape::LowPass, 0.0, v[4], 0.707, self.rate);
        self.low[1].bend(Shape::LowShelf, -v[1], v[4] * 1.6, 0.707, self.rate);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let (level, least) = (gain(self.v[0]), gain(-self.v[1]));
        let [down, up] = speeds(self.v[2], self.v[3], self.rate);
        let (quick, lets_go, slowly) = (speed(1.5, self.rate), speed(25.0, self.rate), speed(350.0, self.rate));
        for f in sound {
            let low = self.low[0].one(0, (f[0] + f[1]) * 0.5).abs();
            follow(&mut self.fast, low, quick, lets_go);
            self.slow += (self.fast - self.slow) * slowly;
            // A thump rises far above what was there before; a deep voice stays.
            if self.fast > level && self.fast > self.slow * 2.0 { self.hold = frames(25.0, self.rate) }
            let to = if self.hold > 0 { least } else { 1.0 };
            self.hold = self.hold.saturating_sub(1);
            follow(&mut self.down, to, up, down);
            self.most = self.most.min(self.down);
            self.line.push(*f);
            let dry = self.line.back(self.ahead);
            let low = self.low[1].run(dry);
            let share = (1.0 - self.down) / (1.0 - least).max(0.01);
            *f = mix(dry, low, share.min(1.0) * self.v[5] * 0.01);
        }
    }
    fn clear(&mut self) {
        self.low.iter_mut().for_each(Filter::clear);
        self.line.clear();
        (self.fast, self.slow, self.hold, self.down, self.most) = (0.0, 0.0, 0, 1.0, 1.0);
    }
    fn latency(&self) -> usize {
        self.ahead
    }
    fn reduction(&mut self) -> f32 {
        -db(std::mem::replace(&mut self.most, 1.0))
    }
}

// ---- Mouth Clicks: compares each tick with the voice before and after it, and turns it down exactly where it is.

pub static CLICKS: About = About {
    id: "mc1.podcast.mouth_click",
    name: "MC1 Mouth Click Remover",
    short: "Mouth Clicks",
    kind: Kind::Restoration,
    about: "Finds the small ticks of lips and tongue and turns them down",
    keyed: None,
    params: &[
        percent("Sensitivity", 55.0, "Higher finds quieter clicks"),
        knob("Depth", Unit::Db, 0.0, 30.0, 21.0, "How much it turns clicks down"),
        knob("Lookahead", Unit::Ms, 5.0, 30.0, 15.0, "How much of the voice before and after a click it compares with"),
        knob("Duck Length", Unit::Ms, 1.0, 8.0, 3.8, "How long a click is turned down"),
        knob("HF Band", Unit::Hz, 3_000.0, 8_000.0, 5_000.0, "Clicks are looked for above this"),
        blend(),
    ],
    presets: &[("Default", &[]), ("Dry Mouth", &[(0, 75.0), (1, 27.0), (3, 5.0)]), ("Careful", &[(0, 35.0), (1, 14.0)])],
    new: |rate| glide(CLICKS.params, Clicks::new(rate)),
};

impl Clicks {
    pub fn new(rate: f32) -> Self {
        let late = frames(30.0, rate) + frames(8.0, rate) + 2;
        let size = (late * 3).next_power_of_two();
        Clicks { rate, v: [0.0; 6], high: Default::default(), line: Line::new(late + frames(1.0, rate)), late, sums: vec![0.0; size], gains: vec![1.0; size], n: 0, free: 0, most: 1.0 }
    }
}
pub struct Clicks {
    rate: f32,
    v: [f32; 6],
    high: [Filter; 2],
    line: Line,
    late: usize,
    /// Sum of the power of the high sound up to each frame.
    sums: Vec<f64>,
    gains: Vec<f32>,
    n: usize,
    free: usize,
    most: f32,
}

impl Part for Clicks {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
        self.high.iter_mut().for_each(|h| h.bend(Shape::HighPass, 0.0, v[4], 0.707, self.rate));
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let mask = self.sums.len() - 1;
        let (around, half) = (frames(self.v[2], self.rate), frames(self.v[3] * 0.5, self.rate).max(8));
        let short = frames(0.5, self.rate).max(4);
        let wide = (self.rate / self.v[4] * 1.2) as usize;
        let (times, least) = (3.0 + (100.0 - self.v[0]) * 0.11, gain(-self.v[1]));
        for f in sound {
            let mono = self.high[0].one(0, (f[0] + f[1]) * 0.5);
            let high = f64::from(self.high[1].one(0, mono));
            self.n += 1;
            let n = self.n;
            self.sums[n & mask] = self.sums[(n - 1) & mask] + high * high;
            self.gains[n & mask] = 1.0;
            if n > around * 2 + half && n > self.free {
                // The frame in question has as much sound after it as before.
                let c = n - around;
                let mean = |from: usize, to: usize| ((self.sums[to & mask] - self.sums[from & mask]).max(0.0) / (to - from) as f64).sqrt() as f32;
                let (tick, before, after) = (mean(c - short, c + short), mean(c - around, c - half), mean(c + half, n));
                if tick > 0.0006 && tick > times * before.max(after) {
                    for k in 0..=half * 2 {
                        let w = 0.5 - 0.5 * (std::f32::consts::PI * k as f32 / half as f32).cos();
                        // Flat in the middle.
                        self.gains[(c + k - half) & mask] = 1.0 - (w * 1.6).min(1.0);
                    }
                    self.free = n + half * 2;
                    self.most = self.most.min(least);
                }
            }
            self.line.push(*f);
            let dry = self.line.back(self.late);
            let g = if n > self.late { self.gains[(n - self.late) & mask] } else { 1.0 };
            *f = dry;
            if g < 1.0 {
                // The voice without its highs, from as much sound before as after, so the lows stay where they are.
                let (mut soft, mut all) = ([0.0; 2], 0.0);
                for k in 0..wide * 2 + 1 {
                    let w = 1.0 + (std::f32::consts::PI * (k as f32 - wide as f32) / (wide + 1) as f32).cos();
                    let x = self.line.back(self.late + wide - k);
                    (soft, all) = ([soft[0] + x[0] * w, soft[1] + x[1] * w], all + w);
                }
                *f = mix(dry, soft.map(|x| x / all), (1.0 - g) * (1.0 - least) * self.v[5] * 0.01);
            }
        }
    }
    fn clear(&mut self) {
        self.high.iter_mut().for_each(Filter::clear);
        self.line.clear();
        self.sums.fill(0.0);
        self.gains.fill(1.0);
        (self.n, self.free, self.most) = (0, 0, 1.0);
    }
    fn latency(&self) -> usize {
        self.late
    }
    fn reduction(&mut self) -> f32 {
        -db(std::mem::replace(&mut self.most, 1.0))
    }
}

// ---- Bleed: attack opens and release closes, hold and lookahead work, and it can listen to the other microphone.

pub static BLEED: About = About {
    id: "mc1.podcast.bleed",
    name: "MC1 Multi-Host Bleed Suppressor",
    short: "Bleed Suppressor",
    kind: Kind::Dynamics,
    about: "Closes a microphone while only the other person talks",
    keyed: Some("The other microphone. While that one is louder, this one closes."),
    params: &[
        knob("Threshold", Unit::Db, -60.0, -10.0, -32.5, "Quieter than this counts as bleed"),
        knob("Range", Unit::Db, 0.0, 40.0, 26.0, "How much it turns bleed down"),
        knob("Attack", Unit::Ms, 0.5, 30.0, 6.4, "How fast it opens"),
        knob("Release", Unit::Ms, 30.0, 500.0, 218.0, "How fast it closes"),
        knob("Hold", Unit::Ms, 0.0, 200.0, 60.0, "How long it stays open between words"),
        knob("Lookahead", Unit::Ms, 0.0, 10.0, 3.0, "Opens this much early, so no word loses its beginning"),
        blend(),
    ],
    presets: &[("Default", &[]), ("Same Table", &[(0, -28.0), (1, 18.0), (4, 120.0), (5, 6.0)]), ("Tight", &[(0, -26.0), (1, 40.0), (3, 120.0), (4, 40.0)])],
    new: |rate| glide(BLEED.params, Bleed::new(rate)),
};

impl Bleed {
    pub fn new(rate: f32) -> Self {
        let late = frames(10.0, rate);
        Bleed { rate, v: [0.0; 7], line: Line::new(late), late, levels: Line::new(late), own: 0.0, other: 0.0, gate: Gate::new(), most: 1.0 }
    }
}
pub struct Bleed { rate: f32, v: [f32; 7], line: Line, late: usize, levels: Line, own: f32, other: f32, gate: Gate, most: f32 }

impl Part for Bleed {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], key: &[[f32; 2]]) {
        let [opens, closes] = speeds(self.v[2], self.v[3], self.rate);
        let (quick, slowly) = (speed(1.0, self.rate), speed(40.0, self.rate));
        let (level, least, hold) = (gain(self.v[0]), gain(-self.v[1]), frames(self.v[4], self.rate));
        let wait = self.late - frames(self.v[5], self.rate).min(self.late);
        for (i, f) in sound.iter_mut().enumerate() {
            follow(&mut self.own, f[0].abs().max(f[1].abs()), quick, slowly);
            let k = key.get(i).map_or(0.0, |k| k[0].abs().max(k[1].abs()));
            follow(&mut self.other, k, quick, slowly);
            self.levels.push([self.own, self.other]);
            let [own, other] = self.levels.back(wait);
            // Bleed is clearly quieter here than at its own microphone.
            let loud = if other > own * 1.5 { 0.0 } else { own };
            let g = self.gate.run(loud, level, hold, least, opens, closes);
            self.most = self.most.min(g);
            self.line.push(*f);
            let dry = self.line.back(self.late);
            *f = mix(dry, dry.map(|x| x * g), self.v[6] * 0.01);
        }
    }
    fn clear(&mut self) {
        self.line.clear();
        self.levels.clear();
        (self.own, self.other, self.gate, self.most) = (0.0, 0.0, Gate::new(), 1.0);
    }
    fn latency(&self) -> usize {
        self.late
    }
    fn reduction(&mut self) -> f32 {
        -db(std::mem::replace(&mut self.most, 1.0))
    }
}

// ---- Phone Line: steeper edges like a real line, and dropouts without clicks.

pub static PHONE: About = About {
    id: "mc1.podcast.phone_line",
    name: "MC1 Phone Line Sim",
    short: "Phone Line",
    kind: Kind::Creative,
    about: "Makes a voice sound as if it came over a phone, a call app or a walkie-talkie",
    keyed: None,
    params: &[
        choice("Line Type", &["Landline", "Cellphone", "Call App", "Walkie Talkie"], 1.0, "What the voice comes over"),
        percent("Artifacts", 40.0, "How coarse the digital sound is"),
        percent("Dropout", 10.0, "How often the line drops out for a moment"),
        percent("Static", 15.0, "Hiss on the line"),
        percent("Compression", 50.0, "How much the line evens out loud and quiet"),
        blend(),
    ],
    presets: &[("Default", &[]), ("Old Landline", &[(0, 0.0), (1, 15.0), (2, 0.0), (3, 30.0)]), ("Bad Video Call", &[(0, 2.0), (1, 70.0), (2, 60.0), (3, 5.0)]), ("Walkie Talkie", &[(0, 3.0), (1, 55.0), (3, 50.0), (4, 80.0)])],
    new: |rate| glide(PHONE.params, Phone::new(rate)),
};

impl Phone {
    pub fn new(rate: f32) -> Self {
        Phone { rate, v: [0.0; 6], edges: Default::default(), level: 0.0, dice: Dice(0xC0FFEE), out: 0, drop: 1.0 }
    }
}
pub struct Phone { rate: f32, v: [f32; 6], edges: [Filter; 4], level: f32, dice: Dice, out: usize, drop: f32 }

impl Part for Phone {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
        let (low, high) = [(300.0, 3_400.0), (200.0, 3_500.0), (80.0, 7_000.0), (300.0, 2_200.0)][which(v[0]).min(3)];
        for (i, q) in [0.541, 1.307].into_iter().enumerate() {
            self.edges[i].bend(Shape::HighPass, 0.0, low, q, self.rate);
            self.edges[i + 2].bend(Shape::LowPass, 0.0, high, q, self.rate);
        }
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let [_, coarse, drops, hiss, even, wet] = self.v;
        let steps = 2f32.powf(12.0 - coarse * 0.07);
        let (walkie, soft) = (which(self.v[0]) == 3, speed(2.0, self.rate));
        let [quick, slowly] = speeds(2.0, 120.0, self.rate);
        for f in sound {
            let mut x = (f[0] + f[1]) * 0.5;
            x = self.edges.iter_mut().fold(x, |x, e| e.one(0, x));
            follow(&mut self.level, x.abs(), quick, slowly);
            x *= 1.0 / (1.0 + self.level * even * 0.05) * (1.0 + even * 0.01);
            if coarse > 0.1 { x = (x * steps).round() / steps }
            x += (self.dice.roll() - 0.5) * hiss * 0.0004;
            if walkie { x = (x * 1.6).clamp(-0.7, 0.7) }
            let chance = self.dice.roll();
            if self.out > 0 { self.out -= 1 } else if chance < drops * 0.015 / self.rate { self.out = frames(80.0, self.rate) }
            self.drop += (if self.out > 0 { 0.03 } else { 1.0 } - self.drop) * soft;
            *f = mix(*f, [x * self.drop; 2], wet * 0.01);
        }
    }
    fn clear(&mut self) {
        self.edges.iter_mut().for_each(Filter::clear);
        (self.level, self.dice, self.out, self.drop) = (0.0, Dice(0xC0FFEE), 0, 1.0);
    }
}

// ---- Remote Guest: cleans noise and room sound by frequency. The first version turned single samples down, which distorts.

pub static REMOTE: About = About {
    id: "mc1.podcast.remote_restore",
    name: "MC1 Remote Guest Restorer",
    short: "Guest Restorer",
    kind: Kind::Restoration,
    about: "Cleans up a guest who recorded in a bad room: noise, echo, boom and dullness",
    keyed: None,
    params: &[
        percent("De-Noise", 45.0, "Takes away steady noise, such as fans and hiss"),
        percent("De-Reverb", 45.0, "Shortens the sound of the room"),
        percent("De-Resonance", 35.0, "Takes away the boom around 250 Hz"),
        percent("Presence", 40.0, "Makes speech clearer above 4 kHz"),
        knob("Low Cut", Unit::Hz, 60.0, 400.0, 162.0, "Takes away everything below this"),
        blend(),
    ],
    presets: &[("Default", &[]), ("Noisy Laptop", &[(0, 80.0), (1, 30.0), (3, 55.0)]), ("Empty Kitchen", &[(0, 35.0), (1, 80.0), (2, 55.0)]), ("Light Touch", &[(0, 20.0), (1, 15.0), (2, 15.0), (3, 20.0), (4, 80.0)])],
    new: |rate| glide(REMOTE.params, Remote { rate, v: [0.0; 6], row: Spectral::new(), clean: Cleaner::default(), dry: Line::new(Spectral::latency()), eq: Default::default() }),
};

/// What it knows about each frequency.
struct Cleaner {
    noise: Vec<f32>,
    smooth: Vec<f32>,
    room: Vec<f32>,
    gains: Vec<f32>,
    seen: u32,
}

impl Default for Cleaner {
    fn default() -> Self {
        Self { noise: vec![0.0; BINS], smooth: vec![0.0; BINS], room: vec![0.0; BINS], gains: vec![1.0; BINS], seen: 0 }
    }
}

struct Remote { rate: f32, v: [f32; 6], row: Spectral, clean: Cleaner, dry: Line, eq: [Filter; 3] }

impl Part for Remote {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
        self.eq[0].bend(Shape::HighPass, 0.0, v[4], 0.707, self.rate);
        self.eq[1].bend(Shape::Peak, v[2] * -0.1, 250.0, 1.2, self.rate);
        self.eq[2].bend(Shape::HighShelf, v[3] * 0.07, 4_000.0, 0.707, self.rate);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let (hiss, room) = (self.v[0] * 0.01, self.v[1] * 0.01);
        // Slower than any room fades: what falls behind this is only the room.
        let fades = gain(-60.0 * 256.0 / self.rate / 2.5).powi(2);
        // The floor of the noise rises by about 3 dB in a second.
        let rises = 10f32.powf(0.3 * 256.0 / self.rate);
        for f in sound {
            self.dry.push(*f);
            let dry = self.dry.back(Spectral::latency());
            let c = &mut self.clean;
            let x = self.row.run(*f, |bins| {
                let [left, right] = bins;
                c.seen += 1;
                for i in 0..BINS {
                    let power = (left[i].norm_sqr() + right[i].norm_sqr()) * 0.5;
                    c.smooth[i] = if c.seen < 4 { power } else { c.smooth[i] * 0.7 + power * 0.3 };
                    c.noise[i] = if c.seen < 8 { c.noise[i].max(c.smooth[i]) } else { (c.noise[i] * rises).min(c.smooth[i]) };
                    c.room[i] = (c.room[i] * fades).max(c.smooth[i]);
                    let wanted = (1.0 - (c.noise[i] * 4.0 * hiss * 2.0) / (power + 1e-12)).max(0.0).sqrt();
                    let wanted = wanted.max(1.0 - hiss * 0.97);
                    let close = (c.smooth[i] * 1.25 / (c.room[i] + 1e-12)).min(1.0).powf(room * 1.2).max(1.0 - room * 0.9);
                    let g = wanted * close;
                    c.gains[i] += (g - c.gains[i]) * if g > c.gains[i] { 0.7 } else { 0.35 };
                }
                for i in 0..BINS {
                    // Neighbors together, or single tones would chirp.
                    let (a, b) = (c.gains[i.saturating_sub(1)], c.gains[(i + 1).min(BINS - 1)]);
                    let g = (a + c.gains[i] * 2.0 + b) * 0.25;
                    left[i] *= g;
                    right[i] *= g;
                }
            });
            let x = self.eq.iter_mut().fold(x, |x, e| e.run(x));
            *f = mix(dry, x, self.v[5] * 0.01);
        }
    }
    fn clear(&mut self) {
        self.row.clear();
        self.dry.clear();
        self.eq.iter_mut().for_each(Filter::clear);
        for all in [&mut self.clean.noise, &mut self.clean.smooth, &mut self.clean.room] { all.fill(0.0) }
        self.clean.gains.fill(1.0);
        self.clean.seen = 0;
    }
    fn latency(&self) -> usize {
        Spectral::latency()
    }
}

// ---- Loudness Match: measures as broadcasters do, moves slowly and waits in pauses. The first version pumped.

pub static MATCH: About = About {
    id: "mc1.podcast.loudness_match",
    name: "MC1 Loudness Match",
    short: "Loudness Match",
    kind: Kind::Dynamics,
    about: "Keeps everybody equally loud, at the loudness podcasts ask for",
    keyed: None,
    params: &[
        knob("Target", Unit::Lufs, -30.0, -10.0, -16.0, "The loudness to reach. Podcasts use -16."),
        knob("Range", Unit::Db, 0.0, 18.0, 9.0, "The most it turns up or down"),
        percent("Speed", 40.0, "How fast it follows"),
        knob("Ceiling", Unit::Db, -3.0, 0.0, -1.2, "Nothing comes out louder than this"),
        blend(),
    ],
    presets: &[("Default", &[]), ("Apple Podcasts -16", &[(3, -1.0)]), ("Spotify -14", &[(0, -14.0), (3, -1.0)]), ("Broadcast -23", &[(0, -23.0), (1, 12.0), (3, -1.0)])],
    new: |rate| glide(MATCH.params, Match::new(rate)),
};

impl Match {
    pub fn new(rate: f32) -> Self {
        Match { rate, v: [0.0; 5], ear: Ear::new(rate), power: 0.0, heard: 0.0, now: 0.0, top: Ceiling::default(), most: 0.0 }
    }
}
pub struct Match { rate: f32, v: [f32; 5], ear: Ear, power: f32, heard: f32, now: f32, top: Ceiling, most: f32 }

impl Part for Match {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let time = 3_000.0 * (0.1f32).powf(self.v[2] * 0.01);
        let (slowly, lets_go, top) = (speed(time, self.rate), speed(80.0, self.rate), gain(self.v[3]));
        for f in sound {
            let p = self.ear.hear(*f);
            // Pauses don't count, or the next word would be far too loud.
            if p > 1e-6 || self.power > 1e-5 && p > self.power * 0.003 {
                self.heard = (self.heard + 1.0).min(1.0 / slowly);
                self.power += (p - self.power) / self.heard;
                let to = (self.v[0] - Ear::lufs(self.power)).clamp(-self.v[1], self.v[1]);
                // Nothing is known in the first tenth of a second.
                if self.heard > self.rate * 0.1 { self.now += (to - self.now) * slowly * 3.0 }
            }
            let g = gain(self.now);
            let wet = self.top.run(f.map(|x| x * g), top, lets_go);
            self.most = self.most.max(-self.now - db(self.top.down()));
            *f = mix(*f, wet, self.v[4] * 0.01);
        }
    }
    fn clear(&mut self) {
        self.ear.clear();
        (self.power, self.heard, self.now, self.top, self.most) = (0.0, 0.0, 0.0, Ceiling::default(), 0.0);
    }
    fn reduction(&mut self) -> f32 {
        std::mem::take(&mut self.most)
    }
}

// ---- Stinger Bed: listens to the voice itself. The first version waited for somebody to tell it, and nobody did.

pub static BED: About = About {
    id: "mc1.podcast.stinger",
    name: "MC1 Stinger Bed",
    short: "Stinger Bed",
    kind: Kind::Dynamics,
    about: "Turns music down by itself while somebody talks. Put it on the music.",
    keyed: Some("The voice. The music goes down while it talks."),
    params: &[
        choice("Mode", &["Voice Over", "Hard Duck"], 0.0, "Voice Over goes down with the loudness of the voice, Hard Duck all the way at once"),
        knob("Duck Depth", Unit::Db, 0.0, 30.0, 16.5, "How far the music goes down"),
        knob("Threshold", Unit::Db, -50.0, -10.0, -28.0, "The voice counts above this level"),
        knob("Attack", Unit::Ms, 5.0, 200.0, 44.0, "How fast the music goes down"),
        knob("Release", Unit::Ms, 100.0, 2_000.0, 860.0, "How fast it comes back"),
        knob("Hold", Unit::Seconds, 0.0, 3.0, 0.5, "How long it stays down between sentences"),
        knob("Fade In", Unit::Seconds, 0.0, 3.0, 0.9, "How softly the music begins after silence"),
        knob("Bed Level", Unit::Db, -24.0, 0.0, -8.0, "Loudness of the music"),
    ],
    presets: &[("Default", &[]), ("Talk Over Intro", &[(0, 1.0), (1, 14.0), (3, 60.0), (4, 1_200.0), (5, 0.8)]), ("Quiet Bed", &[(1, 10.0), (7, -16.0)])],
    new: |rate| glide(BED.params, Bed { rate, v: [0.0; 8], voice: 0.0, hold: 0, held: 1.0, duck: 1.0, quiet: usize::MAX / 2, begin: 0.0, most: 1.0 }),
};

struct Bed { rate: f32, v: [f32; 8], voice: f32, hold: usize, held: f32, duck: f32, quiet: usize, begin: f32, most: f32 }

impl Part for Bed {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], key: &[[f32; 2]]) {
        let [down, up] = speeds(self.v[3], self.v[4], self.rate);
        let (quick, slowly) = (speed(3.0, self.rate), speed(120.0, self.rate));
        let (level, least, out) = (gain(self.v[2]), gain(-self.v[1]), gain(self.v[7]));
        let fade = 1.0 / (self.v[6] * self.rate).max(1.0);
        for (i, f) in sound.iter_mut().enumerate() {
            let k = key.get(i).map_or(0.0, |k| k[0].abs().max(k[1].abs()));
            follow(&mut self.voice, k, quick, slowly);
            if self.voice > level {
                // All the way down 12 dB above the threshold.
                let share = if on(self.v[0]) { 1.0 } else { (db(self.voice / level) / 12.0).clamp(0.25, 1.0) };
                let to = gain(-self.v[1] * share).max(least);
                self.held = if self.hold > 0 { self.held.min(to) } else { to };
                self.hold = frames(self.v[5] * 1_000.0, self.rate);
            } else if self.hold > 0 { self.hold -= 1 } else { self.held = 1.0 }
            follow(&mut self.duck, self.held, up, down);
            self.most = self.most.min(self.duck);
            if f[0].abs().max(f[1].abs()) > 1e-4 {
                if self.quiet > self.rate as usize { self.begin = 0.0 }
                self.quiet = 0;
            } else { self.quiet = self.quiet.saturating_add(1) }
            self.begin = (self.begin + fade).min(1.0);
            let g = self.duck * out * self.begin * self.begin * (3.0 - 2.0 * self.begin);
            *f = f.map(|x| x * g);
        }
    }
    fn clear(&mut self) {
        // In the middle of a song it is already playing.
        (self.voice, self.hold, self.held, self.duck, self.quiet, self.begin, self.most) = (0.0, 0, 1.0, 1.0, 0, 1.0, 1.0);
    }
    fn place(&mut self, frame: i64) {
        if frame <= 0 { self.quiet = usize::MAX / 2 }
    }
    fn reduction(&mut self) -> f32 {
        -db(std::mem::replace(&mut self.most, 1.0))
    }
}

// ---- Lipsync: the rest of the song is told how late it is, so earlier works as well, and drift counts from the beginning.

pub static LIPSYNC: About = About {
    id: "mc1.podcast.vodcast_lipsync",
    name: "MC1 Vodcast Lipsync",
    short: "Lipsync",
    kind: Kind::Delay,
    about: "Moves a voice a little earlier or later until it fits the lips, also if it drifts away",
    keyed: None,
    params: &[
        choice("Mode", &["Static Offset", "Drift Correct"], 0.0, "Drift Correct also moves more and more along the song"),
        knob("Offset", Unit::Ms, -250.0, 250.0, 0.0, "Later to the right, earlier to the left"),
        knob("Drift Rate", Unit::PerMinute, -10.0, 10.0, 0.0, "How much later it gets in every minute"),
        knob("Smooth Time", Unit::Ms, 50.0, 1_000.0, 525.0, "How gently it moves to a new place"),
        blend(),
    ],
    presets: &[("Default", &[]), ("Bluetooth Mic (200 ms late)", &[(1, -200.0)]), ("Capture Card (80 ms early)", &[(1, 80.0)])],
    new: |rate| glide(LIPSYNC.params, Lipsync { rate, v: [0.0; 5], middle: frames(250.0, rate) + 4, line: Line::new(frames(500.0, rate) + 64), now: None, frame: 0 }),
};

struct Lipsync { rate: f32, v: [f32; 5], middle: usize, line: Line, now: Option<f32>, frame: i64 }

impl Part for Lipsync {
    fn tune(&mut self, v: &[f32]) {
        self.v.copy_from_slice(v);
    }
    fn run(&mut self, sound: &mut [[f32; 2]], _: &[[f32; 2]]) {
        let moves = if on(self.v[0]) { self.v[2] * self.frame.max(0) as f32 / self.rate / 60.0 } else { 0.0 };
        let to = self.middle as f32 + (self.v[1] + moves).clamp(-250.0, 250.0) * 0.001 * self.rate;
        let soft = speed(self.v[3], self.rate);
        for f in sound.iter_mut() {
            self.line.push(*f);
            let now = self.now.get_or_insert(to);
            *now += (to - *now) * soft;
            if (to - *now).abs() < 0.01 { *now = to }
            *f = mix(self.line.back(self.middle), self.line.between(*now), self.v[4] * 0.01);
        }
        self.frame += sound.len() as i64;
    }
    fn clear(&mut self) {
        self.line.clear();
        (self.now, self.frame) = (None, 0);
    }
    fn latency(&self) -> usize {
        self.middle
    }
    fn place(&mut self, frame: i64) {
        self.frame = frame;
    }
}

/// Used by the list of all effects.
pub static ALL: [&About; 9] = [&LIFT, &PLOSIVE, &CLICKS, &BLEED, &PHONE, &REMOTE, &MATCH, &BED, &LIPSYNC];

