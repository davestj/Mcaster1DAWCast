// SPDX-License-Identifier: GPL-3.0-or-later
//! The same for many files, or for the regions of one.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use dawcast_core::{Change, Clip, Insert, Project, Tags};

use crate::{Sound, Sounds, Target, export, prepare, room};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Steps {
    /// Take away a constant offset.
    pub center: bool,
    /// Cut silence off both ends.
    pub trim: bool,
    /// Highest peak to -1 dB.
    pub normalize: bool,
    /// Plugins everything goes through.
    pub master: Vec<Insert>,
    pub tags: Tags,
}

pub enum Job {
    File(PathBuf),
    /// Part of a clip, with the name of the file to come.
    Part(Box<Clip>, String),
}

/// Below -60 dB it is silent.
const SILENT: f32 = 0.001;
/// Frames that stay around the sound: 20 ms.
const AIR: usize = 960;

/// Makes a file of each in the folder, and never writes over another. `progress` stops it with `false`.
pub fn batch(jobs: &[Job], sounds: &Sounds, steps: &Steps, target: &Target, folder: &Path, mut progress: impl FnMut(f32) -> bool) -> Vec<(String, Result<PathBuf>)> {
    let mut all = Vec::new();
    for (n, j) in jobs.iter().enumerate() {
        let name = match j {
            Job::File(f) => f.file_stem().map_or_else(|| "Sound".into(), |n| n.to_string_lossy().into_owned()),
            Job::Part(_, name) => name.clone(),
        };
        let mut going = true;
        let done = one(j, &name, sounds, steps, target, folder, |part| {
            going = progress((n as f32 + part) / jobs.len() as f32);
            going
        });
        all.push((name, done));
        if !going {
            break;
        }
    }
    all
}

fn one(job: &Job, name: &str, sounds: &Sounds, steps: &Steps, target: &Target, folder: &Path, mut progress: impl FnMut(f32) -> bool) -> Result<PathBuf> {
    let mut p = Project::default();
    p.master.clone_from(&steps.master);
    p.tags = Tags { title: name.into(), ..steps.tags.clone() };
    ensure!(progress(0.0), "stopped");
    let (id, mut ours) = match job {
        Job::File(f) => {
            let s = Arc::new(Sound::load(f, p.rate)?);
            (p.add_file(f, s.frames.len() as u64, 0), Sounds::from([(f.as_path().into(), s)]))
        }
        Job::Part(c, _) => {
            let id = p.add_file(&c.source.file, c.length, 0);
            if let Some(there) = p.clip_mut(id) {
                *there = Clip { id, start: 0, ..(**c).clone() };
            }
            (id, sounds.clone())
        }
    };
    prepare(&p, &mut ours);
    let whole = |p: &mut Project, change| if let Some(l) = p.clip_mut(id).map(|c| c.length) { p.edit(id, 0, l, change); };
    if steps.center {
        whole(&mut p, Change::Center);
        prepare(&p, &mut ours);
    }
    if steps.trim {
        let loud = |f: &[f32; 2]| f[0].abs() > SILENT || f[1].abs() > SILENT;
        let part = heard(&mut p, &ours, id)?;
        let from = part.iter().position(loud).context("there is only silence in it")?.saturating_sub(AIR);
        let to = (part.iter().rposition(loud).unwrap_or(0) + 1 + AIR).min(part.len());
        p.keep_only(id, from as u64, (to - from) as u64);
        if let Some(c) = p.clip_mut(id) {
            c.start = 0;
        }
    }
    if steps.normalize {
        let gain = room(heard(&mut p, &ours, id)?).context("there is only silence in it")?;
        whole(&mut p, Change::Gain(gain));
        prepare(&p, &mut ours);
    }
    std::fs::create_dir_all(folder)?;
    let clean: String = name.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '-' } else { c }).collect();
    let clean = Some(clean.trim().trim_start_matches('.')).filter(|n| !n.is_empty()).unwrap_or("Sound");
    let ending = target.format.ending();
    let free = (1..).map(|n| folder.join(if n == 1 { format!("{clean}.{ending}") } else { format!("{clean} {n}.{ending}") })).find(|f| !f.exists());
    let file = free.context("there is no free name")?;
    export(&p, &ours, &file, target, progress)?;
    Ok(file)
}

fn heard<'a>(p: &mut Project, sounds: &'a Sounds, id: u64) -> Result<&'a [[f32; 2]]> {
    let c = p.clip_mut(id).context("the clip is gone")?;
    let s = sounds.get(&c.source).with_context(|| format!("{} isn't there", c.source.file.display()))?;
    s.frames.get(c.offset as usize..(c.offset + c.length) as usize).context("the file is shorter than it was")
}
