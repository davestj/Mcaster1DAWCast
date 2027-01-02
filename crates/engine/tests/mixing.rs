// SPDX-License-Identifier: GPL-3.0-or-later
//! What is exported, sample by sample.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use dawcast_core::Project;
use dawcast_engine::{Depth, Format, Sound, Sounds, Target, export, mix};

fn scratch(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("dawcast-mix-{}-{name}", std::process::id()))
}

fn wav(depth: Depth) -> Target {
    Target { depth, ..Target::new(Format::Wav) }
}

fn noise(frames: usize) -> Vec<[f32; 2]> {
    let mut x = 1u32;
    let mut next = || {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (x >> 8) as f32 / 16_777_216.0 - 0.5
    };
    (0..frames).map(|_| [next(), next()]).collect()
}

fn one(frames: &[[f32; 2]]) -> (Project, Sounds, u64) {
    let file = Path::new("noise");
    let mut p = Project::default();
    let clip = p.add_file(file, frames.len() as u64, 0);
    (p, Sounds::from([(file.into(), Arc::new(Sound::new(frames.to_vec())))]), clip)
}

#[test]
fn a_float_export_is_the_original_even_when_cut() {
    let sound = noise(10_001);
    let (mut p, sounds, clip) = one(&sound);
    assert!(p.split(clip, 4_321));
    let file = scratch("float.wav");
    export(&p, &sounds, &file, &wav(Depth::Float32), |_| true).unwrap();
    let back = Sound::load(&file, 48_000).unwrap();
    std::fs::remove_file(&file).unwrap();
    assert!(back.frames == sound, "every sample is the same");
}

#[test]
fn whole_numbers_are_within_two_steps() {
    let sound = noise(5_000);
    let (p, sounds, _) = one(&sound);
    for (depth, step) in [(Depth::Int16, 1.0 / 32_768.0), (Depth::Int24, 1.0 / 8_388_608.0)] {
        let file = scratch(&format!("{depth:?}.wav"));
        export(&p, &sounds, &file, &wav(depth), |_| true).unwrap();
        let back = Sound::load(&file, 48_000).unwrap();
        std::fs::remove_file(&file).unwrap();
        assert_eq!(back.frames.len(), sound.len());
        let worst = back.frames.iter().flatten().zip(sound.iter().flatten()).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(worst <= step * 1.6 && worst > 0.0, "{depth:?}: {worst}");
    }
}

#[test]
fn a_moved_clip_starts_exactly_there_and_faders_count() {
    let sound = noise(1_000);
    let (mut p, sounds, clip) = one(&sound);
    p.clip_mut(clip).unwrap().start = 700;
    p.tracks[0].gain = -6.0;
    p.tracks[0].pan = 1.0;
    let mut out = vec![9.0; 2_048 * 2];
    mix(&p, &sounds, 0, &mut out).unwrap();
    assert!(out[..1400].iter().chain(&out[3400..]).all(|s| *s == 0.0));
    assert!(out[1400..3400].chunks(2).zip(&sound).all(|(o, s)| o[0] == 0.0 && (o[1] - s[1] * 0.501_187).abs() < 1e-5));
}

#[test]
fn a_stopped_export_leaves_nothing() {
    let (p, sounds, _) = one(&noise(5_000));
    let file = scratch("stopped.wav");
    assert!(export(&p, &sounds, &file, &wav(Depth::Int16), |_| false).is_err());
    assert!(!file.exists() && !file.with_extension("wav-part").exists());
}

#[test]
fn fades_are_heard() {
    let (mut p, sounds, clip) = one(&[[0.5, 0.5]; 2_000]);
    let c = p.clip_mut(clip).unwrap();
    c.set_fade_in(1_000);
    c.set_fade_out(500);
    let mut out = vec![0.0; 4_000];
    // In two blocks: a fade goes on across them.
    let (a, b) = out.split_at_mut(1_400);
    mix(&p, &sounds, 0, a).unwrap();
    mix(&p, &sounds, 700, b).unwrap();
    let at = |frame: usize| out[frame * 2];
    assert!(at(0) == 0.0 && at(1_200) == 0.5 && at(1_999) < 0.01);
    assert!((at(500) - 0.353_55).abs() < 1e-3 && (at(1_750) - 0.353_55).abs() < 1e-3);
    assert!((1..1_000).all(|i| at(i) > at(i - 1)), "no step between blocks");
}

/// What is too loud is told, and turning it down keeps its shape.
#[test]
fn too_loud_is_told_and_turned_down() {
    let (mut p, mut sounds) = (Project::default(), Sounds::new());
    let tone: Vec<[f32; 2]> = (0..96_000).map(|i| [(i as f32 * 0.05).sin() * 0.8; 2]).collect();
    sounds.insert(Path::new("tone").into(), Arc::new(Sound::new(tone.clone())));
    p.add_file(Path::new("tone"), 96_000, 0);
    p.master_gain = 12.0;
    let file = std::env::temp_dir().join(format!("dawcast-loud-{}.wav", std::process::id()));
    let made = export(&p, &sounds, &file, &wav(Depth::Int24), |_| true).unwrap();
    assert!((made.peak - 10.06).abs() < 0.1 && (0.75..0.85).contains(&made.cut) && made.down == 0.0, "{made:?}");
    let made = export(&p, &sounds, &file, &Target { safe: true, ..wav(Depth::Int24) }, |_| true).unwrap();
    assert!((made.down - 11.06).abs() < 0.1 && made.cut == 0.0 && (made.peak + 1.0).abs() < 0.1, "{made:?}");
    let back = Sound::load(&file, 48_000).unwrap();
    let part = 10f32.powf(-1.0 / 20.0) / 0.8;
    let worst = back.frames.iter().zip(&tone).map(|(a, b)| (a[0] - b[0] * part).abs()).fold(0.0, f32::max);
    assert!(worst < 0.005, "the wave keeps its shape: {worst}");
    p.master_gain = -6.0;
    let made = export(&p, &sounds, &file, &Target { safe: true, ..wav(Depth::Int24) }, |_| true).unwrap();
    assert!(made.down == 0.0 && (made.peak + 7.94).abs() < 0.1, "what fits is left alone: {made:?}");
    std::fs::remove_file(&file).unwrap();
}
