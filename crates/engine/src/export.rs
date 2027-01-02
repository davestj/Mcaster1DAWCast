// SPDX-License-Identifier: GPL-3.0-or-later

use std::path::Path;

use anyhow::{Result, ensure};
use dawcast_core::{PluginFormat, Project};
use ebur128::{EbuR128, Mode};

use crate::formats::{Output, Target};
use crate::resample::Resampler;
use crate::{BLOCK, Desk, Rack, Sounds, launch};

/// No sample between the samples may be louder than this, in decibels. Leaves room for MP3 and its like.
const CEILING: f64 = -1.0;

/// What was done to reach a loudness.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Loudness {
    /// In LUFS, before and after.
    pub before: f64,
    pub after: f64,
    /// Louder would have distorted it.
    pub limited: bool,
}

/// Loudness in LUFS, `None` if it is too quiet or too short for that, and true peak in decibels.
pub fn measure(frames: &[[f32; 2]]) -> Result<(Option<f64>, f64)> {
    let mut meter = EbuR128::new(2, dawcast_core::RATE, Mode::I | Mode::TRUE_PEAK)?;
    meter.add_frames_f32(frames.as_flattened())?;
    let peak = 20.0 * meter.true_peak(0)?.max(meter.true_peak(1)?).max(1e-6).log10();
    Ok((Some(meter.loudness_global()?).filter(|l| l.is_finite()), peak))
}

/// Everything from the first to the last frame, through plugins of its own.
fn render(p: &Project, sounds: &Sounds, mut progress: impl FnMut(f32) -> bool, mut take: impl FnMut(&[f32]) -> Result<()>) -> Result<()> {
    let length = p.length();
    let mut rack = Rack::new();
    for i in p.inserts().filter(|i| !i.bypass && i.format != PluginFormat::Mc1) {
        rack.insert(i.id, launch(i, true)?);
    }
    let mut desk = Desk::new(p, &rack)?;
    let late = desk.late();
    let (mut at, mut block) = (0, vec![0.0; BLOCK * 2]);
    // What plugins hold back is waited for at the end and left out at the beginning.
    while at < length + late {
        desk.run(p, sounds, at, &mut block)?;
        let keep = late.saturating_sub(at).min(BLOCK as u64) as usize..(length + late - at).min(BLOCK as u64) as usize;
        take(block.get(keep.start * 2..keep.end * 2).unwrap_or_default())?;
        at += BLOCK as u64;
        ensure!(progress((at as f32 / (length + late) as f32).min(1.0)), "stopped");
    }
    Ok(())
}

/// Loudness in LUFS and true peak in decibels of the finished mix, as `measure` gives them.
pub fn check(p: &Project, sounds: &Sounds, progress: impl FnMut(f32) -> bool) -> Result<(Option<f64>, f64)> {
    let mut all = Vec::new();
    render(p, sounds, progress, |s| {
        all.extend(s.as_chunks::<2>().0);
        Ok(())
    })?;
    measure(&all)
}

/// The finished mix as a file. `progress` gets parts of 1 and stops it with `false`.
pub fn export(p: &Project, sounds: &Sounds, file: &Path, target: &Target, mut progress: impl FnMut(f32) -> bool) -> Result<Option<Loudness>> {
    let length = p.length();
    ensure!(length > 0, "there is nothing to export");
    let missing = p.tracks.iter().flat_map(|t| &t.clips).find(|c| !sounds.contains_key(&c.source));
    ensure!(missing.is_none(), "{} isn't there", missing.map_or_else(String::new, |c| c.source.file.display().to_string()));
    let (mut volume, mut loudness) = (1.0, None);
    if let Some(wanted) = target.loudness {
        let mut meter = EbuR128::new(2, p.rate, Mode::I | Mode::TRUE_PEAK)?;
        render(p, sounds, |part| progress(part * 0.5), |s| Ok(meter.add_frames_f32(s)?))?;
        let before = meter.loudness_global()?;
        ensure!(before.is_finite(), "it is too quiet or too short to measure its loudness");
        let peak = 20.0 * meter.true_peak(0)?.max(meter.true_peak(1)?).log10();
        let change = (wanted - before).min(CEILING - peak);
        volume = 10f64.powf(change / 20.0) as f32;
        loudness = Some(Loudness { before, after: before + change, limited: change < wanted - before });
    }
    let part = file.with_added_extension("part");
    let result = (|| {
        let frames = (length * u64::from(target.rate)).div_ceil(u64::from(p.rate));
        let mut out = Output::new(std::fs::File::create(&part)?, target, p, frames)?;
        let mut change = Resampler::new(p.rate, target.rate, 2);
        let (mut left, mut louder, mut other) = (frames as usize * 2, Vec::new(), Vec::new());
        let progress = |part: f32| progress(if loudness.is_some() { 0.5 + part * 0.5 } else { part });
        render(p, sounds, progress, |rendered| {
            let mut sound = rendered;
            if loudness.is_some() {
                louder.clear();
                louder.extend(sound.iter().map(|s| s * volume));
                sound = &louder;
            }
            if let Some(c) = &mut change {
                other.clear();
                c.process(sound, &mut other);
                sound = &other;
            }
            let sound = &sound[..sound.len().min(left)];
            left -= sound.len();
            out.write(sound)
        })?;
        // Silence pushes the last frames out of the filter.
        while let Some(c) = change.as_mut().filter(|_| left > 0) {
            other.clear();
            c.process(&[0.0; BLOCK * 2], &mut other);
            let sound = &other[..other.len().min(left)];
            out.write(sound)?;
            left -= sound.len();
        }
        out.finish()?;
        std::fs::rename(&part, file)?;
        Ok(loudness)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}
