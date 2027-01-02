// SPDX-License-Identifier: GPL-3.0-or-later
//! What listeners of a live show hear: the same mixer as for playing and exporting, with the microphones in it. It is a mix of
//! its own, so those who talk don't hear themselves late.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::Result;
use dawcast_audio::{Input, InputFormat, Tap, clock_nanos};
use dawcast_core::{PluginFormat, Project};

use crate::resample::Resampler;
use crate::{BLOCK, Desk, Rack, Sounds, launch};

/// Seconds the tracks may be away from what the speakers play before they jump back to it.
const AWAY: f64 = 0.05;
/// Seconds of voices that may wait, such as while a plugin starts. What is older is left out.
const WAITS: f64 = 0.25;
/// Without sound from the microphones for this long, the clock of the computer takes over.
const QUIET: Duration = Duration::from_millis(500);

/// Where the tracks are, by the clock of recordings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plays {
    /// The place at the beginning of that clock, as from `Player::place_at(0)`.
    pub zero: i64,
    /// Nothing before this is heard.
    pub from: u64,
}

struct Ear {
    tap: Tap,
    rate: u32,
    inputs: usize,
}

struct Now {
    project: Arc<Project>,
    sounds: Arc<Sounds>,
    plays: Option<Plays>,
    /// Counts changes of the project.
    version: u64,
    /// Other microphones, or none.
    ear: Option<Option<Ear>>,
}

struct Shared {
    now: Mutex<Now>,
    stop: AtomicBool,
    peak: AtomicU32,
    problem: Mutex<Option<String>>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn complain(&self, text: String) {
        self.problem.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert(text);
    }
}

/// Runs until it is dropped, also while no track plays.
pub struct Live {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Live {
    /// `send` gets left and right in turns, at the rate of the project, and must not wait.
    pub fn start(p: &Project, sounds: &Sounds, send: impl FnMut(&[f32]) + Send + 'static) -> Result<Self> {
        let now = Now { project: Arc::new(p.clone()), sounds: Arc::new(sounds.clone()), plays: None, version: 1, ear: None };
        let shared = Arc::new(Shared { now: Mutex::new(now), stop: AtomicBool::new(false), peak: AtomicU32::new(0), problem: Mutex::new(None) });
        let ours = shared.clone();
        let thread = std::thread::Builder::new().name("live".into()).spawn(move || work(&ours, send))?;
        Ok(Self { shared, thread: Some(thread) })
    }

    /// Which microphones are heard. Each track says by its `inputs` which of them are its own.
    pub fn listen(&self, input: Option<(&Input, &InputFormat)>) {
        let ear = input.map(|(i, f)| Ear { tap: i.listen(), rate: f.rate, inputs: usize::from(f.inputs).max(1) });
        self.shared.lock().ear = Some(ear);
    }

    /// Where the tracks play right now, or that they don't.
    pub fn follow(&self, plays: Option<Plays>) {
        self.shared.lock().plays = plays;
    }

    pub fn change(&self, p: &Project, sounds: &Sounds) {
        let (p, s) = (Arc::new(p.clone()), Arc::new(sounds.clone()));
        let mut now = self.shared.lock();
        (now.project, now.sounds) = (p, s);
        now.version += 1;
    }

    /// The highest sample since last asked.
    pub fn peak(&self) -> f32 {
        f32::from_bits(self.shared.peak.swap(0, Relaxed))
    }

    pub fn problem(&self) -> Option<String> {
        self.shared.problem.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.shared.stop.store(true, Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// What a desk is made for. Another one needs a new desk.
fn shape(p: &Project) -> Vec<(u64, String)> {
    let strips = p.tracks.iter().map(|t| t.id).chain(p.buses.iter().map(|b| b.id)).map(|id| (id, String::new()));
    strips.chain(p.inserts().map(|i| (i.id, i.plugin.clone()))).collect()
}

/// A desk with plugins of its own. Those that run already stay.
fn desk(p: &Project, rack: &mut Rack, shared: &Shared) -> Option<Desk> {
    rack.retain(|id, _| p.inserts().any(|i| i.id == *id));
    for i in p.inserts().filter(|i| i.format != PluginFormat::Mc1) {
        if rack.contains_key(&i.id) { continue }
        match launch(i, false) {
            Ok(r) => { rack.insert(i.id, r); }
            Err(e) => shared.complain(format!("On air without {}: {e:#}", i.name)),
        }
    }
    Desk::new(p, rack).map_err(|e| shared.complain(format!("On air without effects: {e:#}"))).ok()
}

fn work(shared: &Shared, mut send: impl FnMut(&[f32])) {
    let (mut p, mut sounds) = { let now = shared.lock(); (now.project.clone(), now.sounds.clone()) };
    let rate = f64::from(p.rate);
    let mut version = 0;
    let (mut still, mut made, mut mixer, mut rack) = (Project::default(), None, None, Rack::new());
    let mut ear: Option<Ear> = None;
    let mut change = None;
    // All inputs in turns, at the rate of the project.
    let (mut voices, mut raw): (Vec<f32>, Vec<f32>) = (Vec::new(), Vec::new());
    let mut heard: Option<Instant> = None;
    let (mut began, mut done) = (Instant::now(), 0u64);
    let (mut at, mut played) = (0u64, false);
    // Whatever the master does, nothing too loud goes out.
    let mut guard = mc1::find("mc1.dynamics.limiter").map(|a| { let mut e = (a.new)(rate as f32); e.set(&a.preset(0)); e });
    let mut block = vec![0.0f32; BLOCK * 2];
    while !shared.stop.load(Relaxed) {
        let new = {
            let mut now = shared.lock();
            if now.version != version {
                (p, sounds, version) = (now.project.clone(), now.sounds.clone(), now.version);
                still = Project::clone(&p);
                still.tracks.iter_mut().for_each(|t| t.clips.clear());
                still.automation.clear();
            }
            now.ear.take()
        };
        if let Some(new) = new {
            change = new.as_ref().and_then(|e| Resampler::new(e.rate, p.rate, e.inputs));
            (ear, heard) = (new, None);
            voices.clear();
        }
        let wanted = shape(&p);
        if made.as_ref() != Some(&wanted) {
            mixer = desk(&p, &mut rack, shared);
            made = Some(wanted);
        }
        let inputs = ear.as_ref().map_or(1, |e| e.inputs);
        if let Some(e) = &ear {
            raw.clear();
            e.tap.read(e.inputs, &mut raw);
            if !raw.is_empty() {
                heard = Some(Instant::now());
                match &mut change { Some(c) => c.process(&raw, &mut voices), None => voices.extend_from_slice(&raw) }
            }
            let most = (WAITS * rate) as usize * inputs;
            if voices.len() > most { voices.drain(..voices.len() - most); }
        }
        // The microphones are the clock while there are any.
        let by_ear = heard.is_some_and(|h| h.elapsed() < QUIET);
        let ready = if by_ear {
            (began, done) = (Instant::now(), 0);
            voices.len() / inputs
        } else {
            voices.clear();
            let due = (began.elapsed().as_secs_f64() * rate) as u64;
            if due > done + rate as u64 { done = due }
            (due.saturating_sub(done)) as usize
        };
        if ready < BLOCK {
            std::thread::sleep(Duration::from_millis(3));
            continue;
        }
        // The voices of this block were spoken this long ago, and belong to what was heard then.
        let ago = if by_ear { ready as f64 / rate } else { 0.0 };
        let plays = shared.lock().plays;
        let place = plays.map(|w| (w, w.zero + ((clock_nanos() as f64 / 1e9 - ago) * rate).round() as i64)).filter(|(w, at)| *at >= w.from as i64);
        if let Some((_, to)) = place
            && (!played || (to - at as i64).unsigned_abs() > (AWAY * rate) as u64)
        {
            at = to.max(0) as u64;
        }
        played = place.is_some();
        let song = if played { &*p } else { &still };
        let mut live = HashMap::new();
        if by_ear {
            let part = &voices[..BLOCK * inputs];
            for t in p.tracks.iter().filter(|t| t.talks() && !t.inputs.is_empty()) {
                let second = t.inputs.get(1).unwrap_or(&t.inputs[0]);
                let side = |f: &[f32], c: &usize| f.get(*c).copied().unwrap_or(0.0);
                live.insert(t.id, part.chunks_exact(inputs).flat_map(|f| [side(f, &t.inputs[0]), side(f, second)]).collect());
            }
            voices.drain(..BLOCK * inputs);
        } else {
            done += BLOCK as u64;
        }
        block.fill(0.0);
        if let Some(d) = &mut mixer && let Err(e) = d.run_live(song, &sounds, at, &live, &mut block) {
            shared.complain(format!("On air: {e}"));
        }
        at += BLOCK as u64;
        if let Some(g) = &mut guard { g.process(&mut block) }
        let top = block.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        shared.peak.fetch_max(top.to_bits(), Relaxed);
        send(&block);
    }
}
