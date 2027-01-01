// SPDX-License-Identifier: GPL-3.0-or-later

use std::fs::File;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::TrackType;
use symphonia::core::formats::probe::Hint;
use symphonia::core::io::MediaSourceStream;

use crate::resample::Resampler;

/// Frames in each step of the outline.
pub const PEAK: usize = 256;

/// A whole file in memory, in stereo at the project's rate.
pub struct Sound {
    pub frames: Vec<[f32; 2]>,
    /// Lowest and highest sample of every `PEAK` frames.
    pub peaks: Vec<[f32; 2]>,
}

impl Sound {
    pub fn new(frames: Vec<[f32; 2]>) -> Self {
        let outline = |c: &[[f32; 2]]| c.iter().flatten().fold([0.0f32; 2], |[l, h], s| [l.min(*s), h.max(*s)]);
        Self { peaks: frames.chunks(PEAK).map(outline).collect(), frames }
    }

    pub fn load(path: &Path, rate: u32) -> Result<Self> {
        let (sound, from) = decode(path).with_context(|| format!("{} can't be read", path.display()))?;
        let Some(mut r) = Resampler::new(from, rate, 2) else { return Ok(Self::new(sound)) };
        let wanted = (sound.len() as u64 * u64::from(rate)).div_ceil(u64::from(from)) as usize;
        let mut out = Vec::with_capacity(wanted * 2 + 1024);
        r.process(sound.as_flattened(), &mut out);
        // Silence pushes the last frames out of the filter.
        while out.len() < wanted * 2 {
            r.process(&[0.0; 2048], &mut out);
        }
        out.truncate(wanted * 2);
        Ok(Self::new(out.as_chunks::<2>().0.to_vec()))
    }
}

/// Left and right of any number of channels, in the order left, right, center, bass, rear.
fn sides(all: &[f32]) -> [f32; 2] {
    let (center, rear) = match all.len() {
        0 => return [0.0; 2],
        1 => return [all[0]; 2],
        2 => return [all[0], all[1]],
        3 => (Some(2), None),
        4 => (None, Some(2)),
        5 => (Some(2), Some(3)),
        _ => (Some(2), Some(4)),
    };
    let part = |i: Option<usize>| i.map_or(0.0, |i| all[i] * std::f32::consts::FRAC_1_SQRT_2);
    [all[0] + part(center) + part(rear), all[1] + part(center) + part(rear.map(|r| r + 1))]
}

/// From Mcaster1PodBooth.
fn decode(path: &Path) -> Result<(Vec<[f32; 2]>, u32)> {
    let stream = MediaSourceStream::new(Box::new(File::open(path)?), Default::default());
    let mut hint = Hint::new();
    if let Some(ending) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ending);
    }
    let mut format = symphonia::default::get_probe().probe(&hint, stream, Default::default(), Default::default())?;
    let track = format.default_track(TrackType::Audio).context("there is no sound in it")?;
    let id = track.id;
    let params = track.codec_params.as_ref().and_then(|p| p.audio()).context("its kind of sound is unknown")?;
    let mut decoder = symphonia::default::get_codecs().make_audio_decoder(params, &AudioDecoderOptions::default()).context("its kind of sound can't be read yet (Opus comes in phase 1)")?;
    let (mut out, mut part, mut rate) = (Vec::new(), Vec::<f32>::new(), 0);
    while let Some(packet) = format.next_packet()? {
        if packet.track_id != id {
            continue;
        }
        let sound = match decoder.decode(&packet) {
            Ok(sound) => sound,
            Err(Error::DecodeError(_)) => continue,
            Err(e) => return Err(e.into()),
        };
        let channels = sound.spec().channels().count().max(1);
        rate = sound.spec().rate();
        part.resize(sound.samples_interleaved(), 0.0);
        sound.copy_to_slice_interleaved(&mut part);
        out.extend(part.chunks_exact(channels).map(sides));
    }
    ensure!(rate > 0 && !out.is_empty(), "there is no sound in it");
    Ok((out, rate))
}
