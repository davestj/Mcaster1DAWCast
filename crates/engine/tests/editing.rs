// SPDX-License-Identifier: GPL-3.0-or-later
//! Every change of the wave editor, to the sample.

use std::path::Path;
use std::sync::Arc;

use dawcast_core::{Change, Piece, Project};
use dawcast_engine::{Depth, Format, HIGHEST, Job, LOWEST, Sound, Sounds, Steps, Target, batch, export, measure, mix, picture, prepare};

const LENGTH: usize = 4_000;

fn ramp(from: usize) -> Vec<[f32; 2]> {
    (from..from + LENGTH).map(|i| [i as f32 / 10_000.0, -(i as f32) / 20_000.0]).collect()
}

fn one() -> (Project, Sounds, u64) {
    let (mut p, mut sounds) = (Project::default(), Sounds::new());
    let clip = p.add_file(Path::new("a"), LENGTH as u64, 0);
    sounds.insert(Path::new("a").into(), Arc::new(Sound::new(ramp(0))));
    sounds.insert(Path::new("b").into(), Arc::new(Sound::new(ramp(5_000))));
    (p, sounds, clip)
}

fn heard(p: &Project, sounds: &mut Sounds) -> Vec<[f32; 2]> {
    prepare(p, sounds);
    let mut out = vec![0.0; p.length() as usize * 2];
    mix(p, sounds, 0, &mut out).unwrap();
    out.as_chunks::<2>().0.to_vec()
}

#[test]
fn each_change_does_what_it_says() {
    let all = ramp(0);
    let after = |change: Change| {
        let (mut p, mut sounds, clip) = one();
        assert!(p.edit(clip, 1_000, 500, change));
        let out = heard(&p, &mut sounds);
        assert_eq!(out[..1_000], all[..1_000], "what is before stays");
        assert_eq!(out[out.len() - 2_500..], all[1_500..], "what is behind stays");
        out[1_000..out.len() - 2_500].to_vec()
    };
    assert!(after(Change::Delete).is_empty());
    assert_eq!(after(Change::Silence), [[0.0; 2]; 500]);
    assert!(after(Change::Reverse).iter().rev().eq(&all[1_000..1_500]));
    let half = after(Change::Gain(-6_021));
    assert!(half.iter().zip(&all[1_000..]).all(|(a, b)| (a[0] - b[0] / 2.0).abs() < 1e-5));
    let (fade_in, fade_out) = (after(Change::FadeIn), after(Change::FadeOut));
    assert!(fade_in[0] == [0.0; 2] && (fade_in[499][0] - all[1_499][0]).abs() < 1e-5);
    assert!(fade_out[499] == [0.0; 2] && (fade_out[0][0] - all[1_000][0]).abs() < 1e-5);
    let center = after(Change::Center);
    for side in 0..2 {
        assert!((center.iter().map(|f| f[side]).sum::<f32>() / 500.0).abs() < 1e-6);
    }
}

/// The same result whether the steps before are still in memory or everything starts from the files.
#[test]
fn a_long_list_is_the_same_step_by_step_and_at_once() {
    let (mut p, mut sounds, clip) = one();
    let mut wanted = ramp(0);
    let copy = |p: &mut Project, from, length| Piece { source: p.clip_mut(clip).unwrap().source.clone(), from, length };

    let first = copy(&mut p, 100, 50);
    let piece = wanted[100..150].to_vec();
    p.edit(clip, 0, 1_000, Change::Delete);
    wanted.drain(..1_000);
    assert_eq!(heard(&p, &mut sounds), wanted);

    p.paste(clip, 300, &first);
    wanted.splice(300..300, piece);
    assert_eq!(heard(&p, &mut sounds), wanted, "copied before the cut, pasted after it");

    let second = copy(&mut p, 250, 200);
    let piece = wanted[250..450].to_vec();
    p.paste(clip, 3_050, &second);
    wanted.extend(piece);
    assert_eq!(heard(&p, &mut sounds), wanted, "at the very end");

    p.paste(clip, 10, &Piece { source: Path::new("b").into(), from: 7, length: 20 });
    wanted.splice(10..10, ramp(5_000)[7..27].to_vec());
    p.edit(clip, 5, 100, Change::Reverse);
    wanted[5..105].reverse();
    assert_eq!(heard(&p, &mut sounds), wanted);
    assert_eq!(sounds.len(), 3, "both files and the result; steps in between are forgotten");

    sounds.retain(|s, _| s.edits.is_empty());
    assert_eq!(heard(&p, &mut sounds), wanted, "from the files alone");
}

#[test]
fn a_missing_file_makes_no_sound_and_no_crash() {
    let (mut p, mut sounds, clip) = one();
    p.paste(clip, 0, &Piece { source: Path::new("gone").into(), from: 0, length: 20 });
    assert!(heard(&p, &mut sounds).iter().all(|f| *f == [0.0; 2]));
}

fn tones(frames: usize, parts: &[(f32, f32)]) -> Vec<[f32; 2]> {
    (0..frames).map(|i| [parts.iter().map(|(f, v)| (i as f32 * f / 48_000.0 * std::f32::consts::TAU).sin() * v).sum(); 2]).collect()
}

/// Level of one frequency in decibels.
fn level(frames: &[[f32; 2]], hertz: f64) -> f64 {
    let (mut a, mut b) = (0.0, 0.0);
    for (i, f) in frames.iter().enumerate() {
        let (s, c) = (i as f64 * hertz / 48_000.0 * std::f64::consts::TAU).sin_cos();
        (a, b) = (a + f64::from(f[0]) * s, b + f64::from(f[0]) * c);
    }
    20.0 * (2.0 * a.hypot(b) / frames.len() as f64).max(1e-9).log10()
}

#[test]
fn only_the_chosen_frequencies_change() {
    let original = tones(96_000, &[(400.0, 0.4), (5_000.0, 0.2)]);
    let after = |gain| {
        let (mut p, mut sounds, _) = one();
        let clip = p.add_file(Path::new("t"), 96_000, 0);
        p.tracks.remove(0);
        sounds.insert(Path::new("t").into(), Arc::new(Sound::new(original.clone())));
        p.edit(clip, 24_000, 48_000, Change::Band { low: 4_000, high: 6_000, gain });
        heard(&p, &mut sounds)
    };
    for (gain, wanted) in [(i32::MIN, -90.0), (-6_000, -20.0), (3_000, -11.0)] {
        let out = after(gain);
        assert_eq!((&out[..24_000], &out[72_000..]), (&original[..24_000], &original[72_000..]), "outside nothing changes");
        let inside = &out[28_800..67_200];
        let (low, high) = (level(inside, 400.0), level(inside, 5_000.0));
        assert!((low + 7.96).abs() < 0.01, "the other tone stays: {low}");
        assert!(if gain == i32::MIN { high < wanted } else { (high - wanted - 0.02).abs() < 0.05 }, "{gain}: {high}");
    }
}

#[test]
fn the_picture_shows_tones_where_they_are() {
    let (width, height) = (40, 200);
    let sound = tones(96_000, &[(1_000.0, 1.0)]);
    let all = picture(&sound, 0.0, 2_400.0, width, height);
    let column: Vec<u8> = (0..height).map(|y| all[y * width + 20]).collect();
    let loudest = column.iter().enumerate().max_by_key(|(_, v)| **v).unwrap();
    let row = (1.0 - (1_000.0 / LOWEST).log2() / (HIGHEST / LOWEST).log2()) * height as f32;
    assert!((loudest.0 as f32 - row).abs() < 3.0 && *loudest.1 > 250, "{loudest:?}, expected {row}");
    assert!(column[20] < 20 && column[190] < 20, "elsewhere it is silent: {} {}", column[20], column[190]);
}

#[test]
fn many_files_at_once() {
    let folder = std::env::temp_dir().join(format!("dawcast-batch-{}", std::process::id()));
    let wav = Target { depth: Depth::Float32, ..Target::new(Format::Wav) };
    std::fs::create_dir_all(&folder).unwrap();
    let (mut p, mut sounds) = (Project::default(), Sounds::new());
    let mut quiet = vec![[0.0; 2]; 20_000];
    quiet.extend(tones(30_000, &[(480.0, 0.1)]));
    quiet.extend(vec![[0.0; 2]; 20_000]);
    quiet.iter_mut().for_each(|f| f[0] += 0.0001);
    let clip = p.add_file(Path::new("q"), 70_000, 0);
    sounds.insert(Path::new("q").into(), Arc::new(Sound::new(quiet)));
    let input = folder.join("one.wav");
    export(&p, &sounds, &input, &wav, |_| true).unwrap();
    let mut part = p.clip_mut(clip).unwrap().clone();
    (part.offset, part.length) = (25_000, 9_600);

    let steps = Steps { center: true, trim: true, normalize: true, ..Default::default() };
    let jobs = [Job::File(input.clone()), Job::File(folder.join("gone.wav")), Job::Part(Box::new(part), "a/b".into())];
    let mut last = 0.0;
    let done = batch(&jobs, &sounds, &steps, &wav, &folder, |part| { assert!(part >= last); last = part; true });
    assert_eq!((done.len(), last), (3, 1.0));
    let first = done[0].1.as_ref().unwrap();
    assert_eq!(first.file_name().unwrap(), "one 2.wav", "the original stays");
    assert!(done[1].1.is_err(), "a missing file doesn't stop the rest");
    assert!(done[2].1.as_ref().unwrap().ends_with("a-b.wav"));
    let out = Sound::load(first, 48_000).unwrap().frames;
    assert!(out.len().abs_diff(30_000 + 2 * 960) < 20, "{}", out.len());
    let peak = out.iter().flatten().fold(0.0f32, |p, s| p.max(s.abs()));
    assert!((20.0 * peak.log10() + 1.0).abs() < 0.02, "{peak}");
    assert_eq!(Sound::load(done[2].1.as_ref().unwrap(), 48_000).unwrap().frames.len(), 9_600);
    assert_eq!(batch(&jobs, &sounds, &steps, &wav, &folder, |_| false).len(), 1, "it can be stopped");
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn loudness_and_true_peak() {
    // By definition a sine of 997 Hz at 0 dB on one side is at -3.01 LUFS, so on both sides at 0.
    let (loudness, peak) = measure(&tones(240_000, &[(997.0, 0.1)])).unwrap();
    assert!((loudness.unwrap() + 20.0).abs() < 0.1 && (peak + 20.0).abs() < 0.1, "{loudness:?} {peak}");
    assert_eq!(measure(&[[0.0; 2]; 48_000]).unwrap().0, None);
}
