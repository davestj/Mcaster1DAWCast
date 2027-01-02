// SPDX-License-Identifier: GPL-3.0-or-later

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::{Relaxed, SeqCst}};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::Result;
use dawcast_audio::{OutputSettings, Playback};
use dawcast_core::Project;

use crate::resample::Resampler;
use crate::{BLOCK, Desk, Meters, Rack, Sounds};

/// Plays from a place until it is dropped. Mixing has a thread of its own; the device only takes finished sound.
pub struct Player {
    output: Playback,
    project: Arc<Mutex<Arc<Project>>>,
    stop: Arc<AtomicBool>,
    problem: Arc<Mutex<Option<String>>>,
    thread: Option<JoinHandle<()>>,
    from: u64,
    /// The first frame that isn't mixed yet.
    ahead: Arc<AtomicU64>,
    late: u64,
    rate: u32,
    meters: Arc<Meters>,
}

impl Player {
    /// All plugins in the rack have to be ready. `volume` is for the ear only: meters don't see it.
    pub fn start(p: &Project, sounds: Sounds, rack: Rack, from: u64, settings: &OutputSettings, volume: f32) -> Result<Self> {
        let mut desk = Desk::new(p, &rack)?;
        let (late, meters) = (desk.late(), desk.meters());
        let (output, mut feed) = Playback::open(volume, settings, false)?;
        let project = Arc::new(Mutex::new(Arc::new(p.clone())));
        let (stop, problem) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(None)));
        let (ours, halt, trouble) = (project.clone(), stop.clone(), problem.clone());
        let ahead = Arc::new(AtomicU64::new(from));
        let (rate, device, next) = (p.rate, output.rate, ahead.clone());
        let thread = std::thread::Builder::new().name("mixing".into()).spawn(move || {
            let mut change = Resampler::new(rate, device, 2);
            let room = BLOCK * (device.div_ceil(rate) as usize) + 2;
            let mut at = from;
            while !halt.load(Relaxed) {
                if !feed.wants(room) {
                    std::thread::sleep(Duration::from_millis(2));
                    continue;
                }
                next.store(at + BLOCK as u64, SeqCst);
                let p = ours.lock().unwrap_or_else(PoisonError::into_inner).clone();
                let mut block = vec![0.0; BLOCK * 2];
                // A plugin that fails is passed by, so the music goes on.
                if let Err(e) = desk.run(&p, &sounds, at, &mut block) {
                    trouble.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert(e.to_string());
                }
                at += BLOCK as u64;
                if let Some(c) = &mut change {
                    let mut other = Vec::with_capacity(room * 2);
                    c.process(&block, &mut other);
                    block = other;
                }
                feed.push(block);
            }
        })?;
        output.play()?;
        Ok(Self { output, project, stop, problem, thread: Some(thread), from, ahead, late, rate, meters })
    }

    /// Faders, mutes and moved clips, heard after what is already on its way.
    pub fn change(&self, p: &Project) {
        *self.project.lock().unwrap_or_else(PoisonError::into_inner) = Arc::new(p.clone());
    }

    /// The frame being heard right now.
    pub fn position(&self) -> u64 {
        let played = self.output.position().unwrap_or(0.0).max(0.0) * f64::from(self.rate);
        self.from + (played as u64).saturating_sub(self.late)
    }

    /// From here on, what is put into the project now is heard in full. That is a little after what is heard right now.
    pub fn ahead(&self) -> u64 {
        // One block to spare, as the next one may begin before the change is there.
        self.ahead.load(SeqCst) + BLOCK as u64
    }

    /// The place that is heard at a moment on the clock of recordings. Unknown until sound has started.
    pub fn place_at(&self, nanos: i64) -> Option<i64> {
        let seconds = (nanos - self.output.started()?) as f64 / 1e9;
        Some(self.from as i64 - self.late as i64 + (seconds * f64::from(self.rate)).round() as i64)
    }

    /// Level and peak of both sides, since last asked.
    pub fn levels(&self) -> [(f32, f32); 2] {
        self.output.levels()
    }

    /// Those of tracks, buses and our own effects. A little ahead of what is heard.
    pub fn meters(&self) -> &Meters {
        &self.meters
    }

    pub fn gaps(&self) -> u64 {
        self.output.underrun_frames()
    }

    pub fn problem(&self) -> Option<String> {
        self.problem.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

    pub fn dead(&self) -> bool {
        self.output.dead()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
