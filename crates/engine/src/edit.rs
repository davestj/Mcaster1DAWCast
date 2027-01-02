// SPDX-License-Identifier: GPL-3.0-or-later
//! Carries out what the wave editor lists.

use std::collections::HashMap;
use std::sync::Arc;

use dawcast_core::{Change, Edit, Origin, Project, Source};

use crate::{Sound, Sounds};

type Frames = Vec<[f32; 2]>;

/// Makes the edited sounds of all clips whose files are there, and forgets those no clip uses any more.
pub fn prepare(p: &Project, sounds: &mut Sounds) {
    let used: Vec<&Source> = p.tracks.iter().flat_map(|t| &t.clips).map(|c| &c.source).collect();
    for s in &used {
        if !sounds.contains_key(*s) && let Some(frames) = render(s, sounds) {
            sounds.insert((*s).clone(), Arc::new(Sound::new(frames)));
        }
    }
    sounds.retain(|s, _| s.edits.is_empty() || used.contains(&s));
}

/// How much louder a part can be, in thousandths of a decibel, when its highest peak goes to -1 dB. `None` for silence.
pub fn room(part: &[[f32; 2]]) -> Option<i32> {
    let peak = part.iter().flatten().fold(0.0f32, |p, s| p.max(s.abs()));
    (peak > 1e-5).then(|| (-1_000.0 - 20_000.0 * peak.log10()).floor() as i32)
}

fn after(s: &Source, edits: usize) -> Source {
    Source { file: s.file.clone(), edits: s.edits[..edits].to_vec() }
}

/// `None` if one of its files isn't there.
fn render(s: &Source, sounds: &Sounds) -> Option<Frames> {
    // From the last state that is still there. What later changes copy from before it has to be there too.
    let begin = (0..=s.edits.len()).rev().find(|n| {
        let known = |n: usize| sounds.contains_key(&after(s, n));
        known(*n) && s.edits[*n..].iter().all(|e| !matches!(e.change, Change::Insert { origin: Origin::Own(o), .. } if o < *n && !known(o)))
    })?;
    let mut frames = sounds.get(&after(s, begin))?.frames.clone();
    // Pieces of this sound as it is on the way, by the change that wants them.
    let mut copies: HashMap<usize, Frames> = HashMap::new();
    for n in begin..s.edits.len() {
        for (i, e) in s.edits.iter().enumerate().skip(n) {
            if let Change::Insert { origin: Origin::Own(o), from } = e.change {
                if o == n {
                    copies.insert(i, part(&frames, from, e.length));
                } else if o < begin && n == begin {
                    copies.insert(i, part(&sounds.get(&after(s, o))?.frames, from, e.length));
                }
            }
        }
        let e = &s.edits[n];
        let piece = match &e.change {
            Change::Insert { origin: Origin::Own(_), .. } => copies.remove(&n)?,
            Change::Insert { origin: Origin::Other(other), from } => match sounds.get(other) {
                Some(there) => part(&there.frames, *from, e.length),
                None => part(&render(other, sounds)?, *from, e.length),
            },
            _ => Vec::new(),
        };
        apply(&mut frames, e, piece);
    }
    Some(frames)
}

/// Always as long as asked for, so that the places of later changes fit.
fn part(all: &[[f32; 2]], from: u64, length: u64) -> Frames {
    let from = (from as usize).min(all.len());
    let mut out = all[from..(from + length as usize).min(all.len())].to_vec();
    out.resize(length as usize, [0.0; 2]);
    out
}

fn apply(frames: &mut Frames, e: &Edit, piece: Frames) {
    let from = (e.at as usize).min(frames.len());
    let to = (from + e.length as usize).min(frames.len());
    let range = &mut frames[from..to];
    let scale = |f: &mut [f32; 2], by: f32| *f = [f[0] * by, f[1] * by];
    // The same curve as the fades of clips.
    let curve = |i: usize, all: usize| (i as f32 / all as f32 * std::f32::consts::FRAC_PI_2).sin();
    let all = range.len();
    match e.change {
        Change::Delete => { frames.drain(from..to); }
        Change::Insert { .. } => { frames.splice(from..from, piece); }
        Change::Fit { frames: to, cents, round } => *frames = crate::stretch::fit(frames, to as usize, cents, round, dawcast_core::RATE),
        Change::Silence => range.fill([0.0; 2]),
        Change::Gain(g) => {
            let by = 10f32.powf(g as f32 / 20_000.0);
            range.iter_mut().for_each(|f| scale(f, by));
        }
        Change::Reverse => range.reverse(),
        Change::FadeIn => range.iter_mut().enumerate().for_each(|(i, f)| scale(f, curve(i, all))),
        Change::FadeOut => range.iter_mut().enumerate().for_each(|(i, f)| scale(f, curve(all - 1 - i, all))),
        Change::Band { low, high, gain } => {
            let by = if gain == i32::MIN { 0.0 } else { 10f32.powf(gain as f32 / 20_000.0) };
            crate::spectrum::change_band(frames, from..to, low as f32..high as f32, by);
        }
        Change::Center => {
            let middle = [0, 1].map(|side| (range.iter().map(|f| f64::from(f[side])).sum::<f64>() / all.max(1) as f64) as f32);
            range.iter_mut().for_each(|f| *f = [f[0] - middle[0], f[1] - middle[1]]);
        }
    }
}
