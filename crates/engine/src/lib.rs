// SPDX-License-Identifier: GPL-3.0-or-later
//! Reading files, mixing with plugins, playing and exporting.
//! Playing and exporting use the same `Desk`, so they sound the same.

mod batch;
mod desk;
mod edit;
mod export;
mod formats;
mod hands;
mod midi;
mod synth;
mod live;
mod player;
#[allow(dead_code)]
mod resample;
mod sound;
mod stretch;
mod through;
mod spectrum;
mod tags;

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Context, Result};
pub use dawcast_audio::{asio, Keyboards, Struck, hurry, Devices, Event, Heard, Input, InputFormat, InputSettings, OutputSettings, Part, Take, clock_nanos, watch_devices};
use dawcast_core::{Insert, Project, Source};
use dawcast_host::{Load, Remote};
pub use batch::{Job, Steps, batch};
pub use desk::{Desk, Meters};
pub use edit::{prepare, room};
pub use export::{Loudness, Made, check, export, measure};
pub use midi::{MidiFile, MidiPart, is_midi, read_midi, song_to_midi, write_midi};
pub use hands::{Hands, Voice};
pub use formats::{Depth, Format, Target};
pub use live::{Live, Plays};
pub use player::{Beat, Player};
pub use through::{Link, Through};
pub use sound::{PEAK, Sound};
pub use stretch::{guess_beats, loop_beats};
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
        instrument: insert.instrument,
        offline,
        rate: f64::from(dawcast_core::RATE),
        state: insert.settings(),
    };
    Ok(Arc::new(Remote::launch(load).with_context(|| insert.name.clone())?))
}

/// One stretch of the mix by itself, without plugins that run in a process of their own.
pub fn mix(p: &Project, sounds: &Sounds, from: u64, out: &mut [f32]) -> Result<()> {
    Desk::new(p, &Rack::new())?.run(p, sounds, from, out)
}
