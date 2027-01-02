// SPDX-License-Identifier: GPL-3.0-or-later
//! The mixer: every track through its plugins and fader to the buses and the master, all in time with each other.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use anyhow::{Result, anyhow};
use dawcast_core::{Control, Insert, Lane, MASTER, Meter, Moment, PluginFormat, Project, Strike, Times, Track, gain};
use dawcast_host::Remote;
use mc1::Effect;

use crate::{Rack, Sounds};

/// Loudest since last asked, for the window.
#[derive(Default)]
pub struct Meters {
    /// Left and right of tracks and buses, and how much our own effects turn down, all by id.
    all: HashMap<u64, [AtomicU32; 2]>,
    /// What our own effects show in their windows.
    seen: HashMap<u64, [AtomicU32; 16]>,
}

impl Meters {
    fn note(&self, id: u64, values: [f32; 2]) {
        if let Some(m) = self.all.get(&id) {
            // The bits of positive numbers are in the same order as the numbers.
            m.iter().zip(values).for_each(|(m, v)| { m.fetch_max(v.max(0.0).to_bits(), Relaxed); });
        }
    }

    /// What an effect of our own saw last, such as notes.
    pub fn seen(&self, id: u64) -> [f32; 16] {
        let all = self.seen.get(&id);
        std::array::from_fn(|n| all.map_or(0.0, |s| f32::from_bits(s[n].load(Relaxed))))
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
    Ours { about: &'static mc1::About, effect: Box<dyn Effect>, state: Option<String>, values: Vec<f32> },
    /// And where its moving parameters were put last.
    Remote(Arc<Remote>, HashMap<u32, f32>),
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
    sides: [Option<f32>; 2],
}

/// Holds what sounds so far, so there is a new one for every start.
pub struct Desk {
    units: HashMap<u64, Unit>,
    strips: HashMap<u64, Strip>,
    /// Tracks that go to no bus wait as long as the buses need.
    direct: Delay,
    sends: HashMap<(u64, u64), Option<f32>>,
    /// How late the sound is behind the tracks' faders, and behind those of the buses.
    stages: [u64; 2],
    late: u64,
    /// The last sound of those who talk live, so effects that listen to them find it a little later.
    voices: HashMap<u64, Vec<f32>>,
    /// Keys that are down, of tracks that a plugin plays.
    held: HashMap<u64, [bool; 128]>,
    /// A keyboard, and the track whose plugin it plays.
    keys: Option<(u64, dawcast_audio::Keyboards)>,
    meters: Arc<Meters>,
    exact: bool,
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
                    (Works::Ours { about, effect, state: None, values: Vec::new() }, late)
                }
                Some(r) => {
                    let late = r.prepare(f64::from(p.rate)).map_err(|e| anyhow!("{}: {e:#}", i.name))?;
                    (Works::Remote(r.clone(), HashMap::new()), late)
                }
                None => continue,
            };
            units.insert(i.id, Unit { works, dry: Delay::new(late) });
        }
        let late = |chain: &[Insert]| chain.iter().filter_map(|i| units.get(&i.id)).map(|u| u.dry.held.len()).sum::<usize>();
        let whole = |t: &Track| late(t.player.as_slice()) + late(&t.inserts);
        let tracks = p.tracks.iter().map(whole).max().unwrap_or(0);
        let buses = p.buses.iter().map(|b| late(&b.inserts)).max().unwrap_or(0);
        let strip = |id, wait| (id, Strip { wait: Delay::new(wait), sides: [None; 2] });
        let strips = p.tracks.iter().map(|t| strip(t.id, tracks - whole(t)))
            .chain(p.buses.iter().map(|b| strip(b.id, buses - late(&b.inserts))))
            .chain([strip(MASTER, 0)]).collect();
        let all = p.tracks.iter().map(|t| t.id).chain(p.buses.iter().map(|b| b.id)).chain(p.inserts().map(|i| i.id));
        let ours = p.inserts().filter(|i| i.format == PluginFormat::Mc1);
        let meters = Arc::new(Meters { all: all.map(|id| (id, Default::default())).collect(), seen: ours.map(|i| (i.id, Default::default())).collect() });
        let late = (tracks + buses + late(&p.master)) as u64;
        Ok(Self { units, strips, direct: Delay::new(buses), sends: HashMap::new(), stages: [tracks as u64, (tracks + buses) as u64], late, voices: HashMap::new(), held: HashMap::new(), keys: None, meters, exact: false })
    }

    /// For a file: nothing in it depends on how fast the computer is.
    pub fn exact(mut self) -> Self {
        self.exact = true;
        self
    }

    /// This keyboard plays along on a track that a plugin plays.
    pub fn with_keys(mut self, keys: Option<(u64, dawcast_audio::Keyboards)>) -> Self {
        self.keys = keys;
        self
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
        self.run_live(p, sounds, from, &HashMap::new(), out)
    }

    /// The same with sound that comes in right now, by the id of its track.
    pub fn run_live(&mut self, p: &Project, sounds: &Sounds, from: u64, live: &HashMap<u64, Vec<f32>>, out: &mut [f32]) -> Result<()> {
        for id in live.keys() { self.voices.entry(*id).or_default(); }
        // Everything up to the end of this block. Who is silent now still has a past.
        let most = (self.late as usize + 2) * 2 + out.len() * 2;
        for (id, past) in &mut self.voices {
            match live.get(id) { Some(now) => past.extend(now), None => past.resize(past.len() + out.len(), 0.0) }
            past.drain(..past.len().saturating_sub(most));
        }
        let time = from as f64 / f64::from(p.rate);
        let times = p.times();
        let tempo = times.at(from as f64).tempo;
        let meter = Meter { beats: tempo.beats.max(1), unit: 4 };
        let at = Moment { playing: true, time, tempo: tempo.bpm, meter, quarters: times.beat(from as f64), bar: times.bar(from as f64).1 };
        out.fill(0.0);
        let mut buses: HashMap<u64, Vec<f32>> = p.buses.iter().map(|b| (b.id, vec![0.0; out.len()])).collect();
        let mut problem = None;
        let mut block = vec![0.0; out.len()];
        for t in &p.tracks {
            block.fill(0.0);
            clips(p, t, sounds, from, &mut block);
            if let Some(now) = live.get(&t.id) { block.iter_mut().zip(now).for_each(|(o, s)| *o += s) }
            let mut first = from as i64;
            if let Some(i) = t.instrument {
                match &t.player {
                    None => crate::synth::play(i, &t.sounding(&times, from as f64 - crate::synth::tail(i) * f64::from(p.rate), (from + block.len() as u64 / 2) as f64), from, p.rate, &mut block),
                    Some(player) => {
                        let keys = self.held.entry(t.id).or_insert([false; 128]);
                        let mut strikes = strikes(t, &times, from, block.len() / 2, keys);
                        if let Some((_, k)) = self.keys.as_ref().filter(|k| k.0 == t.id) { strikes.splice(0..0, crate::hands::strikes(&k.take())); }
                        self.chain(p, sounds, std::slice::from_ref(player), from, first, at, &mut block, &mut problem, &strikes);
                        first -= self.units.get(&player.id).map_or(0, |u| u.dry.held.len()) as i64;
                    }
                }
            }
            self.chain(p, sounds, &t.inserts, from, first, at, &mut block, &mut problem, &[]);
            let here = from as i64 - self.stages[0] as i64;
            self.fade(p, t.id, (p.heard(t), t.gain, t.pan), here, &mut block);
            for s in &t.sends {
                let Some(bus) = buses.get_mut(&s.bus) else { continue };
                let lane = p.lane(Control::Send(t.id, s.bus));
                let last = self.sends.entry((t.id, s.bus)).or_default();
                sweep(last, block.len() / 2, lane.is_some(), |i| gain(value(lane, here, i, s.gain)), |i, v| {
                    (i * 2..i * 2 + 2).for_each(|i| bus[i] += block[i] * v);
                });
            }
            let to = t.output.and_then(|b| buses.get_mut(&b)).map_or(&mut *out, |b| b.as_mut_slice());
            to.iter_mut().zip(&block).for_each(|(o, s)| *o += s);
        }
        self.direct.run(out);
        for b in &p.buses {
            let Some(mut sound) = buses.remove(&b.id) else { continue };
            self.chain(p, sounds, &b.inserts, from, from as i64 - self.stages[0] as i64, at, &mut sound, &mut problem, &[]);
            self.fade(p, b.id, (!b.mute, b.gain, b.pan), from as i64 - self.stages[1] as i64, &mut sound);
            out.iter_mut().zip(&sound).for_each(|(o, s)| *o += s);
        }
        self.chain(p, sounds, &p.master, from, from as i64 - self.stages[1] as i64, at, out, &mut problem, &[]);
        self.fade(p, MASTER, (true, p.master_gain, 0.0), from as i64 - self.late as i64, out);
        problem.map_or(Ok(()), |name| Err(anyhow!("{name} isn't working, so it is passed by")))
    }

    /// `from` is where the block begins, `here` the place in the song of the first frame that goes in.
    #[allow(clippy::too_many_arguments)]
    fn chain(&mut self, p: &Project, sounds: &Sounds, chain: &[Insert], from: u64, mut here: i64, at: Moment, sound: &mut [f32], problem: &mut Option<String>, notes: &[Strike]) {
        for i in chain {
            let Some(unit) = self.units.get_mut(&i.id) else {
                if !i.bypass { problem.get_or_insert(i.name.clone()); }
                continue;
            };
            let mut dry = sound.to_vec();
            unit.dry.run(&mut dry);
            let moving = || p.automation.iter().filter_map(|l| match l.control {
                Control::Param(id, n) if id == i.id => Some((n, l)),
                _ => None,
            });
            let fine = match &mut unit.works {
                Works::Ours { about, effect, state, values } => {
                    let new = state.is_none();
                    if state.as_ref() != Some(&i.state) {
                        *values = about.complete(&i.values());
                        *state = Some(i.state.clone());
                    }
                    effect.set(values);
                    let steps = if moving().next().is_some() { STEP * 2 } else { sound.len().max(1) };
                    let mut now = values.clone();
                    let listens = i.key.filter(|_| about.keyed.is_some());
                    let key = listens.map(|k| {
                        let mut key = vec![0.0; sound.len()];
                        // The effect may be behind others, so it works on sound from a little earlier.
                        let early = (-here).clamp(0, sound.len() as i64 / 2) as usize;
                        for t in p.tracks.iter().filter(|t| (t.id == k || t.output == Some(k)) && p.heard(t)) {
                            clips(p, t, sounds, here.max(0) as u64, &mut key[early * 2..]);
                            if let Some(past) = self.voices.get(&t.id) {
                                let behind = (from as i64 - here).max(0) as usize * 2;
                                let end = past.len().saturating_sub(behind);
                                let some = end.min(key.len());
                                let first = key.len() - some;
                                key[first..].iter_mut().zip(&past[end - some..end]).for_each(|(k, s)| *k += s);
                            }
                        }
                        key
                    });
                    let key = key.as_deref().unwrap_or_default();
                    for (n, part) in sound.chunks_mut(steps).enumerate() {
                        for (id, lane) in moving() {
                            if let (Some(v), Some(p)) = (now.get_mut(id as usize), about.params.get(id as usize)) {
                                *v = p.value(value(Some(lane), here, n * STEP, 0.0));
                            }
                        }
                        if steps == STEP * 2 { effect.set(&now) }
                        if new && n == 0 {
                            if self.exact { effect.exact() }
                            effect.reset();
                        }
                        effect.place(here + (n * steps / 2) as i64);
                        let first = (n * steps).min(key.len());
                        effect.process_keyed(part, &key[first..(first + part.len()).min(key.len())]);
                    }
                    if let Some(all) = self.meters.seen.get(&i.id) {
                        all.iter().zip(effect.sees()).for_each(|(a, v)| a.store(v.to_bits(), Relaxed));
                    }
                    self.meters.note(i.id, [if i.bypass { 0.0 } else { effect.reduction() }, 0.0]);
                    true
                }
                Works::Remote(r, last) => {
                    let to = moving().map(|(n, l)| (n, value(Some(l), here, 0, 0.0)));
                    let turns: Vec<_> = to.filter(|(n, v)| last.insert(*n, *v) != Some(*v)).collect();
                    r.turn(&turns);
                    r.play(sound, at, notes)
                }
            };
            here -= unit.dry.held.len() as i64;
            if !fine && !i.bypass {
                problem.get_or_insert(i.name.clone());
            }
            // It hears everything while it is bypassed, so nothing old comes out when it is turned on again.
            if !fine || i.bypass {
                sound.copy_from_slice(&dry);
            }
        }
    }

    /// Heard or not, decibels and balance, where there is no line for them.
    fn fade(&mut self, p: &Project, id: u64, (heard, volume, pan): (bool, f32, f32), here: i64, sound: &mut [f32]) {
        let Some(strip) = self.strips.get_mut(&id) else { return };
        strip.wait.run(sound);
        let (v, b) = (p.lane(Control::Volume(id)), p.lane(Control::Pan(id)));
        let mut peaks = [0.0f32; 2];
        for side in 0..2 {
            // A balance: the middle leaves both sides as they are.
            let to = |i: usize| {
                let pan = value(b, here, i, pan);
                let away = if side == 0 { pan.max(0.0) } else { -pan.min(0.0) };
                if heard { gain(value(v, here, i, volume)) * (1.0 - away) } else { 0.0 }
            };
            sweep(&mut strip.sides[side], sound.len() / 2, v.or(b).is_some(), to, |i, v| {
                let s = &mut sound[i * 2 + side];
                *s *= v;
                peaks[side] = peaks[side].max(s.abs());
            });
        }
        self.meters.note(id, peaks);
    }
}

/// Frames after which something that moves is looked up again.
const STEP: usize = 64;

/// Of a line, some frames after a place in the song, or what it is without one.
fn value(lane: Option<&Lane>, here: i64, frames: usize, still: f32) -> f32 {
    lane.map_or(still, |l| l.value((here + frames as i64).max(0) as u64))
}

/// Gives every frame its gain. They go evenly from the last one to where `to` wants them, in small steps if it moves.
fn sweep(last: &mut Option<f32>, frames: usize, moves: bool, to: impl Fn(usize) -> f32, mut each: impl FnMut(usize, f32)) {
    let mut from = last.unwrap_or_else(|| to(0));
    let mut done = 0;
    while done < frames {
        let n = (frames - done).min(if moves { STEP } else { frames });
        let next = to(done + n);
        let step = (next - from) / n as f32;
        (0..n).for_each(|i| each(done + i, if from == next { next } else { from + step * (i + 1) as f32 }));
        (from, done) = (next, done + n);
    }
    *last = Some(from);
}

/// Keys that go down and up in a block, for a plugin. What sounded already is struck when playing begins in the middle
/// of it, and a note that was taken away while it sounded ends.
fn strikes(t: &Track, times: &Times, from: u64, frames: usize, keys: &mut [bool; 128]) -> Vec<Strike> {
    let (a, b) = (from as i64, from as i64 + frames as i64);
    let notes: Vec<(i64, i64, u8, u8)> = t.sounding(times, from as f64 - 1.0, b as f64 + 1.0).iter().map(|s| {
        let on = s.from.round() as i64;
        (on, (s.to.round() as i64).max(on + 1), s.key & 127, s.velocity)
    }).collect();
    // For each place: first what ends, then what begins.
    let mut all: Vec<(i64, bool, u8, u8)> = Vec::new();
    for k in 0..128u8 {
        let now = notes.iter().find(|n| n.2 == k && n.0 < a && n.1 > a);
        match (keys[usize::from(k)], now) {
            (true, None) => all.push((a, false, k, 0)),
            (false, Some(n)) => all.push((a, true, k, n.3)),
            _ => {}
        }
    }
    for (on, off, key, velocity) in &notes {
        if (a..b).contains(on) { all.push((*on, true, *key, *velocity)) }
        // Not if the same key was struck again meanwhile.
        if *off > a && *off < b && !notes.iter().any(|n| n.2 == *key && n.0 > *on && n.0 < *off) { all.push((*off, false, *key, 0)) }
    }
    all.sort_by_key(|s| (s.0, s.1));
    let mut out = Vec::new();
    for (at, down, key, velocity) in all {
        let frame = (at - a) as u32;
        let held = &mut keys[usize::from(key)];
        if *held { out.push(Strike { frame, key, velocity: 0 }) }
        if down { out.push(Strike { frame, key, velocity }) }
        *held = down;
    }
    out
}

/// A track's own sound, before everything else.
fn clips(p: &Project, t: &Track, sounds: &Sounds, from: u64, out: &mut [f32]) {
    let to = from + out.len() as u64 / 2;
    for c in &t.clips {
        let (begin, end) = (c.start.max(from), c.end().min(to));
        let Some(sound) = sounds.get(&c.source).filter(|_| begin < end) else { continue };
        if let Some(round) = c.round(&p.tempo_at(c.start), p.rate) {
            // Each time is as near to its beat as a frame can be, so it never drifts.
            let (mut at, all) = (begin, sound.frames.len() as u64);
            while at < end {
                let place = c.offset + at - c.start;
                let time = ((place as f64 + 0.5) / round).floor();
                let (first, next) = ((time * round).round() as u64, ((time + 1.0) * round).round() as u64);
                let (inside, many) = (place.saturating_sub(first), next.max(place + 1) - place);
                for n in 0..many.min(end - at) {
                    let Some(f) = sound.frames.get((inside + n).min(all.saturating_sub(1)) as usize) else { break };
                    let v = c.volume(at + n - c.start);
                    let o = (at + n - from) as usize * 2;
                    out[o] += f[0] * v;
                    out[o + 1] += f[1] * v;
                }
                at += many;
            }
            continue;
        }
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

#[cfg(test)]
mod tests {
    use dawcast_core::{Instrument, Note};

    use super::*;

    #[test]
    fn plugins_get_every_key_down_and_up_once() {
        let mut p = Project::default();
        let t = p.add_instrument(Instrument::Lead);
        let note = |at, length, key| Note { at, length, key, velocity: 90 };
        // A key that is struck again while it sounds, one that fills the whole pattern, and a short one.
        let id = p.add_notes(t, 0, 4, vec![note(0.0, 2.0, 60), note(1.0, 1.0, 60), note(0.0, 4.0, 40), note(2.5, 0.001, 70)]).unwrap();
        p.clip_mut(id).unwrap().trim_end(192_000, u64::MAX);
        let run = |p: &Project, from: u64, to: u64, step: usize, keys: &mut [bool; 128]| -> Vec<(u64, u8, bool)> {
            (from..to).step_by(step).flat_map(|f| strikes(&p.tracks[0], &p.times(), f, step, keys).into_iter().map(move |s| (f + u64::from(s.frame), s.key, s.velocity > 0))).collect()
        };
        let mut keys = [false; 128];
        let all = run(&p, 0, 200_000, 500, &mut keys);
        let of = |k: u8| all.iter().filter(|s| s.1 == k).map(|s| (s.0, s.2)).collect::<Vec<_>>();
        assert_eq!(of(60), [(0, true), (24_000, false), (24_000, true), (48_000, false), (96_000, true), (120_000, false), (120_000, true), (144_000, false)]);
        assert_eq!(of(40), [(0, true), (96_000, false), (96_000, true), (192_000, false)]);
        assert_eq!(of(70).len(), 4);
        assert!(keys.iter().all(|k| !k));
        // Begun in the middle; then the notes go away.
        let held = run(&p, 30_000, 30_500, 500, &mut keys);
        assert_eq!(held, [(30_000, 40, true), (30_000, 60, true)]);
        if let Some(c) = p.clip_mut(id) { c.notes = Some(Vec::new()) }
        assert_eq!(run(&p, 30_500, 31_000, 500, &mut keys), [(30_500, 40, false), (30_500, 60, false)]);
    }
}
