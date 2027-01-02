// SPDX-License-Identifier: GPL-3.0-or-later
//! Loops over a whole song.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use dawcast_core::{Project, Tempo};
use dawcast_engine::{Desk, Rack, Sound, Sounds, prepare};

fn mixed(p: &Project, sounds: &Sounds) -> Vec<[f32; 2]> {
    let mut desk = Desk::new(p, &Rack::new()).unwrap();
    let mut out = vec![0.0; p.length() as usize * 2];
    for (n, block) in out.chunks_mut(512 * 2).enumerate() { desk.run(p, sounds, n as u64 * 512, block).unwrap() }
    out.as_chunks::<2>().0.to_vec()
}

/// A click at the beginning of a loop has to be on the beat ten minutes later, whatever the tempo.
#[test]
fn loops_stay_in_time_for_ten_minutes() {
    let mut frames = vec![[0.0f32; 2]; 96_000];
    frames[..40].iter_mut().for_each(|f| *f = [0.8; 2]);
    for bpm in [127.31, 90.0, 173.2] {
        let (mut p, mut sounds) = (Project::default(), Sounds::new());
        sounds.insert(Path::new("a.wav").into(), Arc::new(Sound::new(frames.clone())));
        let clip = p.add_file(Path::new("a.wav"), 96_000, 0);
        assert!(p.set_loop(clip, 96_000, Some(4)));
        p.set_tempo(Tempo { bpm, beats: 4 });
        let bar = p.tempo.bar(p.rate);
        p.clip_mut(clip).unwrap().length = 600 * 48_000;
        let begun = Instant::now();
        prepare(&p, &mut sounds);
        let took = begun.elapsed();
        let out = mixed(&p, &sounds);
        let starts: Vec<usize> = (1..out.len()).filter(|n| out[*n][0] > 0.3 && out[*n - 1][0] <= 0.3).collect();
        let all = (600.0 * 48_000.0 / bar) as usize;
        println!("{bpm}: {} bars, made in {took:?}", starts.len());
        for n in [1, 2, 50, all - 1] {
            let due = n as f64 * bar;
            let near = starts.iter().map(|s| (*s as f64 - due).abs()).fold(f64::MAX, f64::min);
            assert!(near < 2.0, "{bpm}: bar {n} is {near} frames off");
        }
    }
}

#[test]
fn a_loop_that_was_cut_goes_on_where_it_should() {
    let frames: Vec<[f32; 2]> = (0..96_000).map(|n| [n as f32 / 96_000.0; 2]).collect();
    let (mut p, mut sounds) = (Project::default(), Sounds::new());
    sounds.insert(Path::new("a.wav").into(), Arc::new(Sound::new(frames)));
    let clip = p.add_file(Path::new("a.wav"), 96_000, 0);
    assert!(p.set_loop(clip, 96_000, Some(4)));
    p.clip_mut(clip).unwrap().length = 300_000;
    prepare(&p, &mut sounds);
    let whole = mixed(&p, &sounds);
    assert!(whole.iter().enumerate().all(|(n, f)| (f[0] - (n % 96_000) as f32 / 96_000.0).abs() < 1e-5));
    assert!(p.split(clip, 130_000));
    p.tracks[0].clips[1].trim_start(140_001);
    let cut = mixed(&p, &sounds);
    assert!(cut[130_000..140_001].iter().all(|f| f[0] == 0.0));
    assert!(cut[..130_000] == whole[..130_000] && cut[140_001..] == whole[140_001..]);
}
