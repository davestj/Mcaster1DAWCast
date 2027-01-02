// SPDX-License-Identifier: GPL-3.0-or-later
//! The mixer: every track through its plugins and fader to the buses and the master, all in time with each other.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use anyhow::{Result, anyhow};
use dawcast_core::{Insert, MASTER, Moment, PluginFormat, Project, Track, gain};
use dawcast_host::Remote;
use mc1::Effect;

use crate::{Rack, Sounds};

/// Loudest since last asked, for the window.
#[derive(Default)]
pub struct Meters {
    /// Left and right of tracks and buses, and how much our own effects turn down, all by id.
    all: HashMap<u64, [AtomicU32; 2]>,
}

impl Meters {
    fn note(&self, id: u64, values: [f32; 2]) {
        if let Some(m) = self.all.get(&id) {
            // The bits of positive numbers are in the same order as the numbers.
            m.iter().zip(values).for_each(|(m, v)| { m.fetch_max(v.max(0.0).to_bits(), Relaxed); });
        }
    }

    /// Peaks of a track or bus; or first how much an effect turned down, in decibels.
    pub fn take(&self, id: u64) -> [f32; 2] {
        self.all.get(&id).map_or([0.0; 2], |m| [0, 1].map(|i| f32::from_bits(m[i].swap(0, Relaxed))))
    }
}

/// Gives back sound some frames later.
struct Delay {
    held: Vec<[f32; 2]>,
    at: usize,
}

impl Delay {
    fn new(frames: usize) -> Self {
        Self { held: vec![[0.0; 2]; frames], at: 0 }
    }

    fn run(&mut self, sound: &mut [f32]) {
        if self.held.is_empty() {
            return;
        }
        for f in sound.as_chunks_mut::<2>().0 {
            std::mem::swap(f, &mut self.held[self.at]);
            self.at = (self.at + 1) % self.held.len();
        }
    }
}

enum Works {
    Ours { about: &'static mc1::About, effect: Box<dyn Effect>, state: Option<String> },
    Remote(Arc<Remote>),
}

struct Unit {
    works: Works,
    /// The sound without it, just as late, for when it is bypassed or fails.
    dry: Delay,
}

/// What a strip does between its plugins and where it goes.
struct Strip {
    wait: Delay,
    /// Gains of the last block, from which the next ones are reached without a step.
    sides: Option<[f32; 2]>,
}

/// Holds what sounds so far, so there is a new one for every start.
pub struct Desk {
    units: HashMap<u64, Unit>,
    strips: HashMap<u64, Strip>,
    /// Tracks that go to no bus wait as long as the buses need.
    direct: Delay,
    sends: HashMap<(u64, u64), f32>,
    late: u64,
    meters: Arc<Meters>,
}

impl Desk {
    /// Every plugin in the rack is made ready and forgets all sound. Those that are missing are passed by.
    pub fn new(p: &Project, rack: &Rack) -> Result<Self> {
        let mut units = HashMap::new();
        for i in p.inserts() {
            let (works, late) = match rack.get(&i.id) {
                _ if i.format == PluginFormat::Mc1 => {
                    let Some(about) = mc1::find(&i.plugin) else { continue };
                    let effect = (about.new)(p.rate as f32);
                    let late = effect.latency();
                    (Works::Ours { about, effect, state: None }, late)
                }
                Some(r) => {
                    let late = r.prepare(f64::from(p.rate)).map_err(|e| anyhow!("{}: {e:#}", i.name))?;
                    (Works::Remote(r.clone()), late)
                }
                None => continue,
            };
            units.insert(i.id, Unit { works, dry: Delay::new(late) });
        }
        let late = |chain: &[Insert]| chain.iter().filter_map(|i| units.get(&i.id)).map(|u| u.dry.held.len()).sum::<usize>();
        let tracks = p.tracks.iter().map(|t| late(&t.inserts)).max().unwrap_or(0);
        let buses = p.buses.iter().map(|b| late(&b.inserts)).max().unwrap_or(0);
        let strip = |id, wait| (id, Strip { wait: Delay::new(wait), sides: None });
        let strips = p.tracks.iter().map(|t| strip(t.id, tracks - late(&t.inserts)))
            .chain(p.buses.iter().map(|b| strip(b.id, buses - late(&b.inserts))))
            .chain([strip(MASTER, 0)]).collect();
        let all = p.tracks.iter().map(|t| t.id).chain(p.buses.iter().map(|b| b.id)).chain(p.inserts().map(|i| i.id));
        let meters = Arc::new(Meters { all: all.map(|id| (id, Default::default())).collect() });
        let late = (tracks + buses + late(&p.master)) as u64;
        Ok(Self { units, strips, direct: Delay::new(buses), sends: HashMap::new(), late, meters })
    }

    /// Frames by which everything comes out later.
    pub fn late(&self) -> u64 {
        self.late
    }

    pub fn meters(&self) -> Arc<Meters> {
        self.meters.clone()
    }

    /// Plugins that don't work are passed by; the first of them is the error, and the sound is complete all the same.
    pub fn run(&mut self, p: &Project, sounds: &Sounds, from: u64, out: &mut [f32]) -> Result<()> {
        let time = from as f64 / f64::from(p.rate);
        let quarters = time * 2.0;
        let at = Moment { playing: true, time, quarters, bar: (quarters / 4.0).floor() * 4.0, ..Default::default() };
        out.fill(0.0);
        let mut buses: HashMap<u64, Vec<f32>> = p.buses.iter().map(|b| (b.id, vec![0.0; out.len()])).collect();
        let mut problem = None;
        let mut block = vec![0.0; out.len()];
        for t in &p.tracks {
            block.fill(0.0);
            clips(t, sounds, from, &mut block);
            self.chain(&t.inserts, at, &mut block, &mut problem);
            self.fade(t.id, if p.heard(t) { gain(t.gain) } else { 0.0 }, t.pan, &mut block);
            for s in &t.sends {
                let (to, last) = (gain(s.gain), self.sends.get(&(t.id, s.bus)).copied());
                if let Some(bus) = buses.get_mut(&s.bus) {
                    ramp(last.unwrap_or(to), to, block.len(), |i, v| bus[i] += block[i] * v);
                }
                self.sends.insert((t.id, s.bus), to);
            }
            let to = t.output.and_then(|b| buses.get_mut(&b)).map_or(&mut *out, |b| b.as_mut_slice());
            to.iter_mut().zip(&block).for_each(|(o, s)| *o += s);
        }
        self.direct.run(out);
        for b in &p.buses {
            let Some(mut sound) = buses.remove(&b.id) else { continue };
            self.chain(&b.inserts, at, &mut sound, &mut problem);
            self.fade(b.id, if b.mute { 0.0 } else { gain(b.gain) }, b.pan, &mut sound);
            out.iter_mut().zip(&sound).for_each(|(o, s)| *o += s);
        }
        self.chain(&p.master, at, out, &mut problem);
        self.fade(MASTER, gain(p.master_gain), 0.0, out);
        problem.map_or(Ok(()), |name| Err(anyhow!("{name} isn't working, so it is passed by")))
    }

    fn chain(&mut self, chain: &[Insert], at: Moment, sound: &mut [f32], problem: &mut Option<String>) {
        for i in chain {
            let Some(unit) = self.units.get_mut(&i.id) else {
                if !i.bypass { problem.get_or_insert(i.name.clone()); }
                continue;
            };
            let mut dry = sound.to_vec();
            unit.dry.run(&mut dry);
            let fine = match &mut unit.works {
                Works::Ours { about, effect, state } => {
                    let new = state.is_none();
                    if state.as_ref() != Some(&i.state) {
                        effect.set(&about.complete(&i.values()));
                        *state = Some(i.state.clone());
                    }
                    if new { effect.reset() }
                    effect.process(sound);
                    self.meters.note(i.id, [if i.bypass { 0.0 } else { effect.reduction() }, 0.0]);
                    true
                }
                Works::Remote(r) => r.process(sound, at),
            };
            if !fine && !i.bypass {
                problem.get_or_insert(i.name.clone());
            }
            // It hears everything while it is bypassed, so nothing old comes out when it is turned on again.
            if !fine || i.bypass {
                sound.copy_from_slice(&dry);
            }
        }
    }

    fn fade(&mut self, id: u64, volume: f32, pan: f32, sound: &mut [f32]) {
        // A balance: the middle leaves both sides as they are.
        let to = [volume * (1.0 - pan.max(0.0)), volume * (1.0 + pan.min(0.0))];
        let Some(strip) = self.strips.get_mut(&id) else { return };
        strip.wait.run(sound);
        let from = strip.sides.replace(to).unwrap_or(to);
        let mut peaks = [0.0f32; 2];
        for side in 0..2 {
            ramp(from[side], to[side], sound.len() / 2, |i, v| {
                let s = &mut sound[i * 2 + side];
                *s *= v;
                peaks[side] = peaks[side].max(s.abs());
            });
        }
        self.meters.note(id, peaks);
    }
}

/// Every number with a gain that goes evenly from one to the other.
fn ramp(from: f32, to: f32, count: usize, mut each: impl FnMut(usize, f32)) {
    let step = (to - from) / count.max(1) as f32;
    (0..count).for_each(|i| each(i, if from == to { to } else { from + step * (i + 1) as f32 }));
}

/// A track's own sound, before everything else.
fn clips(t: &Track, sounds: &Sounds, from: u64, out: &mut [f32]) {
    let to = from + out.len() as u64 / 2;
    for c in &t.clips {
        let (begin, end) = (c.start.max(from), c.end().min(to));
        let Some(sound) = sounds.get(&c.source).filter(|_| begin < end) else { continue };
        let first = (c.offset + begin - c.start) as usize;
        let frames = sound.frames.get(first..).unwrap_or_default();
        let place = &mut out[(begin - from) as usize * 2..(end - from) as usize * 2];
        let (base, fades) = (begin - c.start, c.fade_in + c.fade_out > 0);
        for (i, (o, f)) in place.as_chunks_mut::<2>().0.iter_mut().zip(frames).enumerate() {
            let v = if fades { c.volume(base + i as u64) } else { 1.0 };
            o[0] += f[0] * v;
            o[1] += f[1] * v;
        }
    }
}
