// SPDX-License-Identifier: GPL-3.0-or-later
//! One effect with its values, without knowing in what kind of plugin it is.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

use mc1::{About, Effect};

/// Frames that go through at a time, at most.
pub const BLOCK: usize = 512;
const MAGIC: &[u8; 4] = b"MC1\x01";

/// What window, host and sound share.
pub struct Core {
    pub about: &'static About,
    values: Box<[AtomicU32]>,
    bypass: AtomicBool,
    seen: [AtomicU32; 16],
    down: AtomicU32,
}

impl Core {
    pub fn new(about: &'static About) -> Arc<Self> {
        let values = about.params.iter().map(|p| AtomicU32::new(p.normal.to_bits())).collect();
        Arc::new(Self { about, values, bypass: AtomicBool::new(false), seen: Default::default(), down: AtomicU32::new(0) })
    }

    pub fn get(&self, n: usize) -> f32 {
        self.values.get(n).map_or(0.0, |v| f32::from_bits(v.load(Relaxed)))
    }

    pub fn set(&self, n: usize, v: f32) {
        if let (Some(to), Some(p)) = (self.values.get(n), self.about.params.get(n)) && v.is_finite() {
            to.store(v.clamp(p.low, p.high).to_bits(), Relaxed);
        }
    }

    pub fn values(&self) -> Vec<f32> {
        (0..self.values.len()).map(|n| self.get(n)).collect()
    }

    pub fn bypass(&self) -> bool {
        self.bypass.load(Relaxed)
    }

    pub fn set_bypass(&self, on: bool) {
        self.bypass.store(on, Relaxed);
    }

    /// What the effect shows in its window, and the most it turned down since last asked.
    pub fn sees(&self) -> ([f32; 16], f32) {
        (std::array::from_fn(|n| f32::from_bits(self.seen[n].load(Relaxed))), f32::from_bits(self.down.swap(0, Relaxed)))
    }

    pub fn save(&self) -> Vec<u8> {
        let mut all = MAGIC.to_vec();
        all.push(self.bypass().into());
        self.values().iter().for_each(|v| all.extend(v.to_le_bytes()));
        all
    }

    /// Values that an older version didn't have yet are as they start.
    pub fn load(&self, from: &[u8]) -> bool {
        let Some((bypass, values)) = from.strip_prefix(MAGIC).and_then(|r| r.split_first()) else { return false };
        let values: Vec<f32> = values.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
        self.about.complete(&values).into_iter().enumerate().for_each(|(n, v)| self.set(n, v));
        self.set_bypass(*bypass == 1);
        true
    }
}

/// Belongs to the thread with the sound.
pub struct Engine {
    core: Arc<Core>,
    effect: Box<dyn Effect>,
    values: Vec<f32>,
    /// Left and right in turns, filled before `run` and read after it, and the sound it listens to.
    pub sound: Vec<f32>,
    pub key: Vec<f32>,
    /// The sound without the effect, just as late.
    dry: Vec<[f32; 2]>,
    at: usize,
    /// How much of the effect is heard, from 0 to 1, and how fast that changes.
    wet: f32,
    step: f32,
}

impl Engine {
    pub fn new(core: &Arc<Core>, rate: f32) -> Self {
        let mut effect = (core.about.new)(rate);
        let values = core.values();
        effect.set(&values);
        effect.reset();
        let late = effect.latency();
        Self { core: core.clone(), effect, values, sound: vec![0.0; BLOCK * 2], key: vec![0.0; BLOCK * 2], dry: vec![[0.0; 2]; late], at: 0, wet: if core.bypass() { 0.0 } else { 1.0 }, step: 1.0 / (rate * 0.01) }
    }

    pub fn latency(&self) -> usize {
        self.dry.len()
    }

    pub fn reset(&mut self) {
        self.effect.reset();
        self.dry.fill([0.0; 2]);
    }

    /// Changes the first `frames` of `sound`. `place` is where they are in the song.
    pub fn run(&mut self, frames: usize, keyed: bool, place: Option<i64>) {
        let frames = frames.min(BLOCK);
        for (v, now) in self.values.iter_mut().zip(&self.core.values) { *v = f32::from_bits(now.load(Relaxed)) }
        self.effect.set(&self.values);
        if let Some(p) = place { self.effect.place(p) }
        let sound = &mut self.sound[..frames * 2];
        let mut old = [0.0; BLOCK * 2];
        let old = &mut old[..frames * 2];
        old.copy_from_slice(sound);
        if !self.dry.is_empty() {
            for f in old.as_chunks_mut::<2>().0 {
                std::mem::swap(f, &mut self.dry[self.at]);
                self.at = (self.at + 1) % self.dry.len();
            }
        }
        self.effect.process_keyed(sound, if keyed { &self.key[..frames * 2] } else { &[] });
        let to = if self.core.bypass() { 0.0 } else { 1.0 };
        if self.wet != to || to == 0.0 {
            for (s, o) in sound.as_chunks_mut::<2>().0.iter_mut().zip(old.as_chunks::<2>().0) {
                self.wet += (to - self.wet).clamp(-self.step, self.step);
                for c in 0..2 { s[c] = o[c] + (s[c] - o[c]) * self.wet }
            }
        }
        for (a, v) in self.core.seen.iter().zip(self.effect.sees()) { a.store(v.to_bits(), Relaxed) }
        // The bits of positive numbers are in the same order as the numbers.
        self.core.down.fetch_max(self.effect.reduction().max(0.0).to_bits(), Relaxed);
    }
}
