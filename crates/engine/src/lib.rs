// SPDX-License-Identifier: GPL-3.0-or-later
//! Reading files, mixing, the plugins on the master, playing and exporting.
//! Playing and exporting use the same `Desk`, so they sound the same.

mod batch;
mod edit;
mod export;
mod formats;
mod player;
#[allow(dead_code)]
mod resample;
mod sound;
mod spectrum;
mod tags;

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Context, Result};
pub use dawcast_audio::{Devices, Event, Input, InputFormat, InputSettings, OutputSettings, Part, Take, watch_devices};
use dawcast_core::{Insert, Moment, Project, Source, gain};
use dawcast_host::{Load, Remote};
pub use batch::{Job, Steps, batch};
pub use edit::{prepare, room};
pub use export::{Loudness, export, measure};
pub use formats::{Depth, Format, Target};
pub use player::Player;
pub use sound::{PEAK, Sound};
pub use spectrum::{HIGHEST, LOWEST, picture};

/// Every file as it is, and the edited sounds of clips.
pub type Sounds = HashMap<Source, Arc<Sound>>;
/// Running plugins by the id of their insert.
pub type Rack = HashMap<u64, Arc<Remote>>;

/// Frames mixed at a time.
pub const BLOCK: usize = 512;

pub fn launch(insert: &Insert, offline: bool) -> Result<Arc<Remote>> {
    let load = Load {
        format: insert.format,
        id: insert.plugin.clone(),
        name: insert.name.clone(),
        instrument: false,
        offline,
        rate: f64::from(dawcast_core::RATE),
        state: insert.settings(),
    };
    Ok(Arc::new(Remote::launch(load).with_context(|| insert.name.clone())?))
}

/// The tracks together, before the master.
pub fn mix(p: &Project, sounds: &Sounds, from: u64, out: &mut [f32]) {
    out.fill(0.0);
    let to = from + out.len() as u64 / 2;
    for t in p.tracks.iter().filter(|t| p.heard(t)) {
        let volume = gain(t.gain);
        // A balance: the middle leaves both sides as they are.
        let sides = [volume * (1.0 - t.pan.max(0.0)), volume * (1.0 + t.pan.min(0.0))];
        for c in &t.clips {
            let (begin, end) = (c.start.max(from), c.end().min(to));
            let Some(sound) = sounds.get(&c.source).filter(|_| begin < end) else { continue };
            let first = (c.offset + begin - c.start) as usize;
            let frames = sound.frames.get(first..).unwrap_or_default();
            let place = &mut out[(begin - from) as usize * 2..(end - from) as usize * 2];
            let (base, fades) = (begin - c.start, c.fade_in + c.fade_out > 0);
            for (i, (o, f)) in place.chunks_exact_mut(2).zip(frames).enumerate() {
                let v = if fades { c.volume(base + i as u64) } else { 1.0 };
                o[0] += f[0] * sides[0] * v;
                o[1] += f[1] * sides[1] * v;
            }
        }
    }
}

/// The master's plugins and fader.
pub fn master(p: &Project, rack: &Rack, from: u64, out: &mut [f32]) -> Result<()> {
    let time = from as f64 / f64::from(p.rate);
    let quarters = time * 2.0;
    let at = Moment { playing: true, time, quarters, bar: (quarters / 4.0).floor() * 4.0, ..Default::default() };
    for i in p.master.iter().filter(|i| !i.bypass) {
        let works = rack.get(&i.id).is_some_and(|r| r.process(out, at));
        anyhow::ensure!(works, "{} isn't working", i.name);
    }
    let volume = gain(p.master_gain);
    out.iter_mut().for_each(|s| *s *= volume);
    Ok(())
}
