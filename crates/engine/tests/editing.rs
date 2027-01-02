// SPDX-License-Identifier: GPL-3.0-or-later
//! Every change of the wave editor, to the sample.

use std::path::Path;
use std::sync::Arc;

use dawcast_core::{Change, Piece, Project};
use dawcast_engine::{Sound, Sounds, mix, prepare};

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
    mix(p, sounds, 0, &mut out);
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
