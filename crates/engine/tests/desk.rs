// SPDX-License-Identifier: GPL-3.0-or-later
//! The mixer: plugins on tracks and buses, and everything in time.

use std::path::Path;
use std::sync::Arc;

use dawcast_core::{Control, MASTER, PluginFormat::{Au, Mc1}, Project, Send};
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

/// A steady sound, so that what comes out is the gain.
fn steady(frames: usize) -> (Project, Sounds) {
    let mut p = Project::default();
    p.add_file(Path::new("a"), frames as u64, 0);
    (p, Sounds::from([(Path::new("a").into(), Arc::new(Sound::new(vec![[0.5, 0.5]; frames])))]))
}

#[test]
fn faders_follow_their_lines_at_the_right_place() {
    let (mut p, s) = steady(20_000);
    let (track, bus) = (p.tracks[0].id, p.add_bus());
    p.tracks[0].output = Some(bus);
    // Whatever is late before, between and after the faders.
    for strip in [track, bus, MASTER] {
        let id = p.add_plugin(strip, Mc1, LIMITER, "L").unwrap();
        p.inserts_mut().filter(|i| i.id == id).for_each(|i| i.set_values(&[0.0, 0.0]));
    }
    for control in [Control::Volume(track), Control::Volume(bus), Control::Volume(MASTER)] {
        let mut p = p.clone();
        for (at, value) in [(5_000, 0.0), (10_000, -20.0), (10_001, -6.0)] { p.put_point(control, at, value); }
        let out = play(&p, &s);
        for (at, db) in [(1_000, 0.0), (5_000, 0.0), (7_500, -10.0), (8_750, -15.0), (10_100, -6.0), (19_999, -6.0)] {
            let is = 20.0 * (out[at * 2] / 0.5).log10();
            assert!((is - db).abs() < 0.3, "{control:?} at {at}: {is} instead of {db}");
        }
    }
    // Only left at first, then only right; and a send that opens.
    p.put_point(Control::Pan(track), 4_000, -1.0);
    p.put_point(Control::Pan(track), 12_000, 1.0);
    let out = play(&p, &s);
    assert!(out[2_000 * 2 + 1].abs() < 1e-4 && (out[8_000 * 2] - 0.5).abs() < 0.01 && out[15_000 * 2].abs() < 1e-4 && out[15_000 * 2 + 1] > 0.49);
    p.automation.clear();
    (p.tracks[0].output, p.tracks[0].gain) = (None, -12.0);
    p.tracks[0].sends.push(Send { bus, gain: 0.0 });
    p.put_point(Control::Send(track, bus), 5_000, -60.0);
    p.put_point(Control::Send(track, bus), 5_001, 0.0);
    let out = play(&p, &s);
    assert!((out[9_000 * 2] / out[3_000 * 2] - 2.0).abs() < 0.01);
}

#[test]
fn effects_follow_their_lines_and_an_export_does_too() {
    let (mut p, s) = project(&["a", "b"], 30_000);
    let (track, still) = (p.tracks[0].id, play(&p, &s));
    let eq = p.add_plugin(track, Mc1, EQ, "EQ").unwrap();
    // The lowest band: flat until 10,000, then up to +24 dB.
    p.put_point(Control::Param(eq, 0), 10_000, 0.5);
    p.put_point(Control::Param(eq, 0), 20_000, 1.0);
    p.put_point(Control::Volume(MASTER), 0, 0.0);
    p.put_point(Control::Volume(MASTER), 30_000, -12.0);
    let out = play(&p, &s);
    let (db, at) = (|n: f32| 10f32.powf(-n * 12.0 / 30_000.0 / 20.0), |n: usize| n * 2);
    assert!((0..9_900).all(|n| (out[at(n)] - still[at(n)] * db(n as f32)).abs() < 1e-4), "nothing before its first point");
    let power = |s: &[f32]| s.iter().map(|v| v * v).sum::<f32>();
    assert!(power(&out[at(22_000)..]) > 1.2 * power(&still[at(22_000)..]) * db(26_000.0).powi(2));
    let file = std::env::temp_dir().join(format!("dawcast-lines-{}.wav", std::process::id()));
    export(&p, &s, &file, &Target { depth: Depth::Float32, ..Target::new(Format::Wav) }, |_| true).unwrap();
    let back = Sound::load(&file, 48_000).unwrap();
    std::fs::remove_file(&file).unwrap();
    assert!(back.frames.as_flattened() == out, "an export is what was played");
}

/// Music steps back while another track talks, also when it comes later through the effects before.
#[test]
fn one_track_makes_another_step_back() {
    let (mut p, mut sounds) = (Project::default(), Sounds::new());
    let second = 48_000usize;
    for (name, sound) in [
        ("music", (0..second * 8).map(|i| [(i as f32 * 0.05).sin() * 0.5; 2]).collect::<Vec<_>>()),
        ("voice", (0..second * 8).map(|i| [if (second * 2..second * 4).contains(&i) { (i as f32 * 0.02).sin() * 0.4 } else { 0.0 }; 2]).collect()),
    ] {
        p.add_file(std::path::Path::new(name), sound.len() as u64, 0);
        sounds.insert(std::path::Path::new(name).into(), std::sync::Arc::new(dawcast_engine::Sound::new(sound)));
    }
    let (music, voice) = (p.tracks[0].id, p.tracks[1].id);
    p.add_plugin(music, Mc1, LIMITER, "L").unwrap();
    p.add_plugin(music, Mc1, "mc1.podcast.stinger", "Bed").unwrap();
    // Only the music is to be heard here, but its key still is the voice.
    p.tracks[1].gain = -200.0;
    let loud = |p: &Project| {
        let mut desk = dawcast_engine::Desk::new(p, &Default::default()).unwrap();
        let mut all = vec![0.0; second * 16];
        for (n, part) in all.chunks_mut(1_024).enumerate() { desk.run(p, &sounds, n as u64 * 512, part).unwrap() }
        [1.5, 3.5, 7.5].map(|s| all[(s * 96_000.0) as usize..][..9_600].iter().fold(0.0f32, |m, v| m.max(v.abs())))
    };
    let without = loud(&p);
    assert!((without[0] - without[1]).abs() < 0.01, "nobody talks: {without:?}");
    p.tracks[0].inserts[1].key = Some(voice);
    let with = loud(&p);
    assert!(with[1] < with[0] * 0.2 && (with[2] - with[0]).abs() < 0.02, "steps back and returns: {with:?}");
}
