// SPDX-License-Identifier: GPL-3.0-or-later
//! The mixer: plugins on tracks and buses, and everything in time.

use std::path::Path;
use std::sync::Arc;

use dawcast_core::{MASTER, PluginFormat::{Au, Mc1}, Project, Send};
use dawcast_engine::{BLOCK, Depth, Desk, Format, Rack, Sound, Sounds, Target, export};

const LIMITER: &str = "mc1.dynamics.limiter";
const EQ: &str = "mc1.eq.parametric10";

/// Quiet enough that the limiter leaves it as it is.
fn noise(seed: u32, frames: usize) -> Vec<[f32; 2]> {
    let mut x = seed;
    let mut next = || {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        ((x >> 8) as f32 / 16_777_216.0 - 0.5) * 0.3
    };
    (0..frames).map(|_| [next(), next()]).collect()
}

fn project(names: &[&str], frames: usize) -> (Project, Sounds) {
    let (mut p, mut s) = (Project::default(), Sounds::new());
    for (n, name) in names.iter().enumerate() {
        p.add_file(Path::new(name), frames as u64, 0);
        s.insert(Path::new(name).into(), Arc::new(Sound::new(noise(n as u32 + 1, frames))));
    }
    (p, s)
}

/// Everything, without what comes before it.
fn play(p: &Project, s: &Sounds) -> Vec<f32> {
    let mut desk = Desk::new(p, &Rack::new()).unwrap();
    let (late, length) = (desk.late() as usize, p.length() as usize);
    let mut all = Vec::new();
    while all.len() < (length + late) * 2 {
        let mut block = vec![0.0; BLOCK * 2];
        desk.run(p, s, all.len() as u64 / 2, &mut block).unwrap();
        all.extend(block);
    }
    all[late * 2..(late + length) * 2].to_vec()
}

fn furthest(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).fold(0.0, |m, (a, b)| m.max((a - b).abs()))
}

#[test]
fn tracks_stay_in_time_whatever_their_plugins_need() {
    let (mut p, s) = project(&["a", "b", "c"], 9_000);
    let plain = play(&p, &s);
    let (a, b) = (p.tracks[0].id, p.tracks[1].id);
    // One track is later than the others, then a bus as well, then one of two on a track is bypassed.
    p.add_plugin(a, Mc1, LIMITER, "L").unwrap();
    assert!(furthest(&play(&p, &s), &plain) < 1e-6);
    let bus = p.add_bus();
    p.add_plugin(bus, Mc1, LIMITER, "L").unwrap();
    p.tracks[1].output = Some(bus);
    assert!(furthest(&play(&p, &s), &plain) < 1e-6);
    let second = p.add_plugin(b, Mc1, LIMITER, "L").unwrap();
    p.inserts_mut().filter(|i| i.id == second).for_each(|i| i.bypass = true);
    p.add_plugin(MASTER, Mc1, LIMITER, "L").unwrap();
    assert!(furthest(&play(&p, &s), &plain) < 1e-6);
    assert_eq!(Desk::new(&p, &Rack::new()).unwrap().late(), 3 * 496);
}

#[test]
fn an_export_is_what_was_played() {
    let (mut p, s) = project(&["a", "b"], 20_000);
    let (a, bus) = (p.tracks[0].id, p.add_bus());
    for (strip, id) in [(a, EQ), (a, "mc1.dynamics.compressor"), (bus, EQ), (MASTER, LIMITER)] {
        p.add_plugin(strip, Mc1, id, id).unwrap();
    }
    p.chain_mut(a).unwrap()[0].set_values(&[6.0, 3.0, 0.0, -4.0]);
    p.chain_mut(bus).unwrap()[0].set_values(&[-12.0]);
    p.chain_mut(MASTER).unwrap()[0].set_values(&[24.0]);
    p.tracks[1].sends.push(Send { bus, gain: -3.0 });
    let played = play(&p, &s);
    let file = std::env::temp_dir().join(format!("dawcast-desk-{}.wav", std::process::id()));
    export(&p, &s, &file, &Target { depth: Depth::Float32, ..Target::new(Format::Wav) }, |_| true).unwrap();
    let back = Sound::load(&file, 48_000).unwrap();
    std::fs::remove_file(&file).unwrap();
    assert!(back.frames.as_flattened() == played, "every sample is the same");
    assert!(played.iter().all(|v| v.abs() <= 0.892), "and the limiter did its work");
    assert!(played.iter().any(|v| v.abs() > 0.6));
}

#[test]
fn sends_buses_and_mutes() {
    let (mut p, s) = project(&["a"], 3_000);
    let one = play(&p, &s);
    let bus = p.add_bus();
    let times = |p: &Project, n: f32| furthest(&play(p, &s), &one.iter().map(|v| v * n).collect::<Vec<_>>()) < 1e-5;
    p.tracks[0].sends.push(Send { bus, gain: 0.0 });
    assert!(times(&p, 2.0), "the track and its copy on the bus");
    p.buses[0].gain = -60.0;
    assert!(times(&p, 1.0));
    (p.buses[0].gain, p.buses[0].mute) = (0.0, true);
    assert!(times(&p, 1.0));
    p.tracks[0].output = Some(bus);
    assert!(times(&p, 0.0), "a silent bus silences what goes only there");
    p.buses[0].mute = false;
    p.tracks[0].mute = true;
    assert!(times(&p, 0.0), "a silent track sends nothing");
    // Gone without `remove_bus`, as in a damaged file: it is still heard.
    (p.tracks[0].mute, p.tracks[0].output) = (false, Some(999));
    p.buses.clear();
    assert!(times(&p, 1.0));
}

#[test]
fn a_plugin_that_fails_is_passed_by_and_named() {
    let (mut p, s) = project(&["a"], 2_000);
    let plain = play(&p, &s);
    let (track, mut out) = (p.tracks[0].id, vec![0.0; BLOCK * 2]);
    p.add_plugin(track, Au, "aufx:none:none", "Gone").unwrap();
    let error = Desk::new(&p, &Rack::new()).unwrap().run(&p, &s, 0, &mut out).unwrap_err();
    assert!(error.to_string().contains("Gone") && out == plain[..BLOCK * 2]);
}

#[test]
fn faders_move_without_steps_and_meters_show_it() {
    let (mut p, _) = project(&["a"], BLOCK * 8);
    let s = Sounds::from([(Path::new("a").into(), Arc::new(Sound::new(vec![[0.5, -0.5]; BLOCK * 8])))]);
    let id = p.tracks[0].id;
    let limiter = p.add_plugin(MASTER, Mc1, LIMITER, "L").unwrap();
    p.master[0].set_values(&[12.0]);
    let mut desk = Desk::new(&p, &Rack::new()).unwrap();
    let meters = desk.meters();
    let mut block = |p: &Project, n: usize| {
        let mut out = vec![0.0; BLOCK * 2];
        desk.run(p, &s, (n * BLOCK) as u64, &mut out).unwrap();
        out
    };
    block(&p, 0);
    assert_eq!(meters.take(id), [0.5, 0.5]);
    assert_eq!(meters.take(id), [0.0; 2], "only once");
    block(&p, 1);
    assert!(meters.take(limiter)[0] > 5.0);
    p.master.clear();
    let mut out = block(&p, 2);
    p.tracks[0].gain = -60.0;
    out.extend(block(&p, 3));
    let steps = out.as_chunks::<2>().0.windows(2).map(|w| (w[0][0] - w[1][0]).abs()).fold(0.0, f32::max);
    assert!(steps < 0.002 && out.last() == Some(&0.0), "{steps}");
}
