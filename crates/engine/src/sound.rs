// SPDX-License-Identifier: GPL-3.0-or-later

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use anyhow::{Context, Result, ensure};
use codec::Decoder as _;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS;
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
    /// Lowest and highest sample of every `PEAK` frames, left and right.
    pub peaks: Vec<[[f32; 2]; 2]>,
}

impl Sound {
    pub fn new(frames: Vec<[f32; 2]>) -> Self {
        let outline = |c: &[[f32; 2]]| [0, 1].map(|side| c.iter().fold([f32::MAX, f32::MIN], |[l, h], f| [l.min(f[side]), h.max(f[side])]));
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

/// Opus, which symphonia unpacks but can't decode.
struct Opus {
    decoder: opus::Decoder,
    out: Vec<f32>,
}

/// From Mcaster1PodBooth, with Opus and edit lists added.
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
    let edit = edit(path);
    let (mut out, mut part, mut rate) = (Vec::new(), Vec::<f32>::new(), 0);
    if params.codec == CODEC_ID_OPUS {
        let head = params.extra_data.as_deref().unwrap_or_default();
        // In MP4 the header is the same, but with the high bytes first.
        let mut head = head.to_vec();
        if head.get(8) == Some(&0) && head.len() >= 19 {
            head[8] = 1;
            head[10..12].reverse();
            head[12..16].reverse();
            head[16..18].reverse();
        }
        let mut o = Opus { decoder: opus::Decoder::new(&head).map_err(|e| anyhow::anyhow!("{e}"))?, out: Vec::new() };
        let channels = o.decoder.info().map_or(2, |i| usize::from(i.channels));
        let mut trimmed = false;
        while let Some(packet) = format.next_packet()? {
            if packet.track_id != id {
                continue;
            }
            o.out.clear();
            if o.decoder.decode(&packet.data, &mut o.out).is_err() {
                continue;
            }
            let frames = o.out.len() / channels;
            let (from, to) = (packet.trim_start.get() as usize, packet.trim_end.get() as usize);
            trimmed |= from > 0;
            let kept = from.min(frames)..frames.saturating_sub(to).max(from.min(frames));
            out.extend(o.out[kept.start * channels..kept.end * channels].chunks_exact(channels).map(sides));
        }
        if !trimmed && edit.is_none() {
            out.drain(..(o.decoder.delay() as usize).min(out.len()));
        }
        rate = 48_000;
    } else {
        let mut decoder = symphonia::default::get_codecs().make_audio_decoder(params, &AudioDecoderOptions::default()).context("its kind of sound can't be read")?;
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
    }
    if let Some((skip, length)) = edit {
        let frames = |seconds: f64| (seconds * f64::from(rate)).round() as usize;
        out.drain(..frames(skip).min(out.len()));
        if length > 0.0 {
            out.truncate(frames(length));
        }
    }
    ensure!(rate > 0 && !out.is_empty(), "there is no sound in it");
    Ok((out, rate))
}

/// Start and length in seconds of the sound in an MP4 file, without what its encoder added around it.
/// Only for files with one part, as encoders write them.
fn edit(path: &Path) -> Option<(f64, f64)> {
    fn find<'a>(data: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
        boxes(data).find(|(n, _)| *n == name).map(|(_, c)| c)
    }
    fn boxes(mut data: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
        std::iter::from_fn(move || {
            let size = u32::from_be_bytes(*data.first_chunk::<4>()?) as usize;
            let (name, content) = (data.get(4..8)?, data.get(8..size)?);
            data = &data[size..];
            Some((name, content))
        })
    }
    let number = |data: &[u8], at: usize| Some(u32::from_be_bytes(*data.get(at..)?.first_chunk::<4>()?));
    let mut file = File::open(path).ok()?;
    let (end, mut at) = (file.metadata().ok()?.len(), 0);
    let moov = loop {
        let mut head = [0; 16];
        file.seek(SeekFrom::Start(at)).ok()?;
        file.read_exact(&mut head[..8]).ok()?;
        if at == 0 && &head[4..8] != b"ftyp" {
            return None;
        }
        let mut size = u64::from(number(&head, 0)?);
        if size == 1 {
            file.read_exact(&mut head[8..]).ok()?;
            size = u64::from_be_bytes(*head[8..].first_chunk::<8>()?);
        }
        if &head[4..8] == b"moov" && (8..1 << 28).contains(&size) && at + size <= end {
            let mut content = vec![0; size as usize - 8];
            file.seek(SeekFrom::Start(at + 8)).ok()?;
            file.read_exact(&mut content).ok()?;
            break content;
        }
        at = at.checked_add(size.max(8)).filter(|a| *a < end)?;
    };
    // Version 0 everywhere, as for all sound shorter than a day.
    let scale = f64::from(number(find(&moov, b"mvhd")?, 12)?);
    let is_sound = |t: &&[u8]| find(t, b"mdia").and_then(|m| find(m, b"hdlr")).and_then(|h| h.get(8..12)) == Some(b"soun");
    let trak = boxes(&moov).filter(|(n, _)| n == b"trak").map(|(_, c)| c).find(is_sound)?;
    let clock = find(find(trak, b"mdia")?, b"mdhd")?;
    let list = find(find(trak, b"edts")?, b"elst")?;
    if number(list, 0)? != 0 || number(list, 4)? != 1 || clock.first() != Some(&0) {
        return None;
    }
    let (length, skip, media) = (number(list, 8)?, number(list, 12)?, number(clock, 12)?);
    (skip < 1 << 31 && media > 0 && scale > 0.0).then(|| (f64::from(skip) / f64::from(media), f64::from(length) / scale))
}
