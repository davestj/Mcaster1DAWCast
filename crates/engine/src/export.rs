// SPDX-License-Identifier: GPL-3.0-or-later

use std::path::Path;

use anyhow::{Context, Result, ensure};
use dawcast_core::Project;

use crate::formats::{Output, Target};
use crate::resample::Resampler;
use crate::{BLOCK, Rack, Sounds, launch, master, mix};

/// The finished mix as a file, through plugins of its own. `progress` gets parts of 1 and stops it with `false`.
pub fn export(p: &Project, sounds: &Sounds, file: &Path, target: &Target, mut progress: impl FnMut(f32) -> bool) -> Result<()> {
    let length = p.length();
    ensure!(length > 0, "there is nothing to export");
    let missing = p.tracks.iter().flat_map(|t| &t.clips).find(|c| !sounds.contains_key(&c.file));
    ensure!(missing.is_none(), "{} isn't there", missing.map_or_else(String::new, |c| c.file.display().to_string()));
    let mut rack = Rack::new();
    for i in p.master.iter().filter(|i| !i.bypass) {
        rack.insert(i.id, launch(i, true)?);
    }
    let mut late = 0;
    for i in p.master.iter().filter(|i| !i.bypass) {
        late += rack[&i.id].prepare(f64::from(p.rate)).with_context(|| i.name.clone())? as u64;
    }
    let part = file.with_added_extension("part");
    let result = (|| {
        let frames = (length * u64::from(target.rate)).div_ceil(u64::from(p.rate));
        let mut out = Output::new(std::fs::File::create(&part)?, target, &p.tags, frames)?;
        let mut change = Resampler::new(p.rate, target.rate, 2);
        let (mut at, mut left, mut block, mut other) = (0, frames as usize * 2, vec![0.0; BLOCK * 2], Vec::new());
        // What plugins hold back is waited for at the end and left out at the beginning.
        while at < length + late {
            mix(p, sounds, at, &mut block);
            master(p, &rack, at, &mut block)?;
            let keep = late.saturating_sub(at).min(BLOCK as u64) as usize..(length + late - at).min(BLOCK as u64) as usize;
            let mut sound = block.get(keep.start * 2..keep.end * 2).unwrap_or_default();
            if let Some(c) = &mut change {
                other.clear();
                c.process(sound, &mut other);
                sound = &other;
            }
            let sound = &sound[..sound.len().min(left)];
            out.write(sound)?;
            left -= sound.len();
            at += BLOCK as u64;
            ensure!(progress((at as f32 / (length + late) as f32).min(1.0)), "stopped");
        }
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
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}
