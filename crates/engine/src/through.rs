// SPDX-License-Identifier: GPL-3.0-or-later
//! Hearing a guitar while it is played: from the input through the effects of its track, with as little delay as the
//! devices allow.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{Sender, channel};

use dawcast_audio::{Heard, Hearing, Input, InputFormat, OutputSettings};
use mc1::{About, Effect, Tuner};

/// One of our effects with its values.
#[derive(Clone, PartialEq)]
pub struct Link {
    pub id: u64,
    pub plugin: String,
    pub values: Vec<f32>,
    pub bypass: bool,
}

#[derive(Default)]
struct Seen {
    hertz: AtomicU32,
    peak: AtomicU32,
    all: HashMap<u64, [AtomicU32; 16]>,
}

struct Unit {
    id: u64,
    about: &'static About,
    effect: Box<dyn Effect>,
    values: Vec<f32>,
    bypass: bool,
}

struct Chain {
    units: Vec<Unit>,
    tuner: Tuner,
    seen: Arc<Seen>,
    dry: Vec<f32>,
}

impl Chain {
    fn new(links: &[Link], rate: u32, seen: Arc<Seen>) -> Self {
        let units = links.iter().filter_map(|l| {
            let about = mc1::find(&l.plugin)?;
            let (mut effect, values) = ((about.new)(rate as f32), about.complete(&l.values));
            effect.set(&values);
            effect.reset();
            Some(Unit { id: l.id, about, effect, values, bypass: l.bypass })
        });
        Self { units: units.collect(), tuner: Tuner::new(rate as f32, 30.0), seen, dry: Vec::new() }
    }

    fn change(&mut self, links: &[Link]) {
        for u in &mut self.units {
            if let Some(l) = links.iter().find(|l| l.id == u.id) { (u.values, u.bypass) = (u.about.complete(&l.values), l.bypass) }
        }
    }

    fn run(&mut self, sound: &mut [f32]) {
        for f in sound.as_chunks::<2>().0 { self.tuner.hear((f[0] + f[1]) * 0.5) }
        let peak = sound.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        self.seen.hertz.store(self.tuner.hertz.to_bits(), Relaxed);
        if peak > f32::from_bits(self.seen.peak.load(Relaxed)) { self.seen.peak.store(peak.to_bits(), Relaxed) }
        for u in &mut self.units {
            u.effect.set(&u.values);
            self.dry.clear();
            self.dry.extend_from_slice(sound);
            u.effect.process(sound);
            // It goes on hearing everything, so it is ready when it is turned on again.
            if u.bypass { sound.copy_from_slice(&self.dry) }
            if let Some(all) = self.seen.all.get(&u.id) { all.iter().zip(u.effect.sees()).for_each(|(a, v)| a.store(v.to_bits(), Relaxed)) }
        }
    }
}

/// Runs until dropped.
pub struct Through {
    hearing: Hearing,
    send: Sender<Vec<Link>>,
    seen: Arc<Seen>,
    last: Vec<Link>,
    late: f32,
}

impl Through {
    pub fn start(input: &Input, format: &InputFormat, inputs: Vec<usize>, links: Vec<Link>, output: &OutputSettings, volume: f32) -> Self {
        let all = links.iter().map(|l| (l.id, Default::default())).collect();
        let seen = Arc::new(Seen { all, ..Default::default() });
        let (send, changes) = channel::<Vec<Link>>();
        let (rate, first, ours) = (format.rate, links.clone(), seen.clone());
        let late: usize = links.iter().filter(|l| !l.bypass).filter_map(|l| mc1::find(&l.plugin)).map(|a| (a.new)(rate as f32).latency()).sum();
        let mut chain = None;
        let hearing = Hearing::start(input, format, vec![Heard { inputs, sides: [volume; 2] }], output, move |_, sound| {
            // Made on the thread of the sound, before the first of it.
            let chain = chain.get_or_insert_with(|| Chain::new(&first, rate, ours.clone()));
            if let Some(new) = changes.try_iter().last() { chain.change(&new) }
            chain.run(sound);
        });
        Self { hearing, send, seen, last: links, late: late as f32 / rate as f32 * 1_000.0 }
    }

    /// New values for the same effects.
    pub fn change(&mut self, links: &[Link]) {
        if self.last != links {
            self.last = links.to_vec();
            let _ = self.send.send(self.last.clone());
        }
    }

    pub fn volume(&self, v: f32) {
        self.hearing.set_sides([[v; 2]].into_iter());
    }

    /// The note that is played in hertz, or 0.
    pub fn hertz(&self) -> f32 {
        f32::from_bits(self.seen.hertz.load(Relaxed))
    }

    /// The highest level of the guitar since last asked, before all effects.
    pub fn peak(&self) -> f32 {
        f32::from_bits(self.seen.peak.swap(0, Relaxed))
    }

    /// What an effect shows in its window.
    pub fn sees(&self, id: u64) -> Option<[f32; 16]> {
        self.seen.all.get(&id).map(|all| std::array::from_fn(|n| f32::from_bits(all[n].load(Relaxed))))
    }

    /// From the string to the ear in milliseconds, once it is known.
    pub fn delay(&self) -> Option<f32> {
        self.hearing.delay_ms().map(|d| d + self.late)
    }

    pub fn gaps(&self) -> u64 {
        self.hearing.gaps()
    }

    pub fn problem(&self) -> Option<String> {
        self.hearing.problem()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guitar_goes_through_its_effects() {
        let values = |gain: f32| { let mut v = mc1::smith::ABOUT.complete(&[]); v[mc1::smith::at::OUTPUT] = gain; v };
        let link = |gain, bypass| Link { id: 7, plugin: "mc1.guitar.smith".into(), values: values(gain), bypass };
        let seen = Arc::new(Seen { all: HashMap::from([(7, Default::default())]), ..Default::default() });
        let mut chain = Chain::new(&[link(0.0, false)], 48_000, seen.clone());
        let tone = |n: usize| -> Vec<f32> { (0..24_000).flat_map(|i| [((n + i) as f32 * 110.0 / 48_000.0 * std::f32::consts::TAU).sin() * 0.2; 2]).collect() };
        let play = |chain: &mut Chain, n: usize| { let mut s = tone(n * 24_000); s.chunks_mut(256).for_each(|b| chain.run(b)); s[24_000..].iter().fold(0.0f32, |m, v| m.max(v.abs())) };
        let first = play(&mut chain, 0);
        assert!((f32::from_bits(seen.hertz.load(Relaxed)) - 110.0).abs() < 0.5);
        assert!((f32::from_bits(seen.peak.load(Relaxed)) - 0.2).abs() < 0.01);
        assert!(f32::from_bits(seen.all[&7][2].load(Relaxed)) > 0.0);
        chain.change(&[link(-12.0, false)]);
        let quiet = play(&mut chain, 1);
        assert!((20.0 * (quiet / first).log10() + 12.0).abs() < 1.0, "{first} {quiet}");
        chain.change(&[link(0.0, true)]);
        assert!((play(&mut chain, 2) - 0.2).abs() < 1e-4);
    }
}
