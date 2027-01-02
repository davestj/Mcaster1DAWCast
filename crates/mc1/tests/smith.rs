// SPDX-License-Identifier: GPL-3.0-or-later
//! Does every part of GuitarSmith do its job?

mod common;

use common::*;
use mc1::smith::{AMPS, ABOUT, EACH, MICS, PEDALS, at, pedals, room};

/// A plucked string: overtones that fade, the high ones sooner.
fn pluck(hertz: f32, level: f32, frames: usize) -> Vec<[f32; 2]> {
    (0..frames).map(|i| {
        let t = i as f32 / RATE;
        let v: f32 = (1..20).filter(|n| *n as f32 * hertz < 8_000.0).map(|n| {
            let n = n as f32;
            (std::f32::consts::TAU * hertz * n * t).sin() * (n * 0.9).sin() / n * (-t * (0.7 + 0.35 * n)).exp()
        }).sum();
        [v * level; 2]
    }).collect()
}

fn values(set: &[(usize, f32)]) -> Vec<f32> {
    let mut v = ABOUT.complete(&[]);
    v[at::ROOM_LEVEL] = 0.0;
    for (n, x) in set { v[*n] = *x }
    assert_eq!(ABOUT.complete(&v), v);
    v
}

/// Without the amp, with one pedal.
fn pedal(kind: usize, knobs: [f32; 3], sound: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let v = values(&[(at::AMP_ON, 0.0), (PEDALS, kind as f32), (PEDALS + 2, knobs[0]), (PEDALS + 3, knobs[1]), (PEDALS + 4, knobs[2])]);
    run(&ABOUT, &v, sound)
}

fn at_hz(s: &[[f32; 2]], hertz: f32) -> f32 {
    let (mut re, mut im, mut all) = (0.0f64, 0.0f64, 0.0f64);
    for (i, f) in s.iter().enumerate() {
        let w = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / s.len() as f64).cos();
        let p = std::f64::consts::TAU * f64::from(hertz) * i as f64 / f64::from(RATE);
        (re, im, all) = (re + f64::from(f[0]) * w * p.cos(), im + f64::from(f[0]) * w * p.sin(), all + w);
    }
    (20.0 * ((re * re + im * im).sqrt() * 2.0 / all).max(1e-10).log10()) as f32
}

/// Overtones against the note, in decibels.
fn bent(s: &[[f32; 2]], hertz: f32) -> f32 {
    let over: f32 = (2..8).map(|n| 10f32.powf(at_hz(s, hertz * n as f32) / 10.0)).sum();
    10.0 * over.log10() - at_hz(s, hertz)
}

#[test]
fn amps_are_about_equally_loud_and_their_gain_distorts() {
    std::thread::scope(|s| {
        let all: Vec<_> = (0..AMPS.len()).map(|n| s.spawn(move || {
            let bass = n > 3;
            let note = if bass { 55.0 } else { 110.0 };
            let cabinet = if bass { 4.0 } else { 1.0 };
            let set = |gain: f32| values(&[(at::AMP, n as f32), (at::CABINET, cabinet), (at::GAIN, gain)]);
            let clean = run(&ABOUT, &set(1.5), &tone(note * 2.0, 0.05, 24_000));
            let wild = run(&ABOUT, &set(9.0), &tone(note * 2.0, 0.3, 24_000));
            let level = rms(&run(&ABOUT, &set(5.0), &pluck(note, 0.25, 48_000)));
            (n, level, bent(&clean[12_000..], note * 2.0), bent(&wild[12_000..], note * 2.0))
        })).collect();
        let all: Vec<_> = all.into_iter().map(|t| t.join().unwrap()).collect();
        for (n, level, clean, wild) in &all { println!("{}: {level:.1} dB, overtones {clean:.1} and {wild:.1} dB", AMPS[*n]) }
        for (n, level, clean, wild) in all {
            assert!((level + 20.0).abs() < 2.5, "{}: {level}", AMPS[n]);
            assert!(wild > clean + 6.0, "{}", AMPS[n]);
        }
    });
}

#[test]
fn microphones_differ_by_kind_and_place() {
    let sound = noise(24_000, 0.02);
    let bright = |set: &[(usize, f32)]| {
        let out = run(&ABOUT, &values(set), &sound);
        // Highs against the whole, by the difference between frames.
        let high: Vec<[f32; 2]> = out.windows(2).map(|w| [w[1][0] - w[0][0]; 2]).collect();
        rms(&high[4_000..]) - rms(&out[4_000..])
    };
    let kinds: Vec<f32> = (0..MICS.len()).map(|k| bright(&[(at::MIC_A, k as f32)])).collect();
    println!("{kinds:.1?}");
    let heard: Vec<_> = (0..MICS.len()).map(|k| run(&ABOUT, &values(&[(at::MIC_A, k as f32)]), &sound)).collect();
    for a in 0..kinds.len() {
        for b in 0..a {
            let other: Vec<[f32; 2]> = heard[a].iter().zip(&heard[b]).map(|(x, y)| [x[0] - y[0], x[1] - y[1]]).collect();
            let much = rms(&other) - rms(&heard[a]);
            println!("{} against {}: {much:.0} dB", MICS[a], MICS[b]);
            assert!(much > -20.0);
        }
    }
    let (middle, edge) = (bright(&[(at::MIC_A + 2, 0.0)]), bright(&[(at::MIC_A + 2, 100.0)]));
    assert!(middle > edge + 2.0, "{middle} {edge}");
    // Near a cone, microphones get more lows.
    let low = |cm: f32| {
        let out = run(&ABOUT, &values(&[(at::MIC_A, 1.0), (at::MIC_A + 1, cm)]), &tone(90.0, 0.02, 24_000));
        let high = run(&ABOUT, &values(&[(at::MIC_A, 1.0), (at::MIC_A + 1, cm)]), &tone(1_000.0, 0.02, 24_000));
        rms(&out[12_000..]) - rms(&high[12_000..])
    };
    assert!(low(3.0) > low(60.0) + 3.0, "{} {}", low(3.0), low(60.0));
}

#[test]
fn pedals_do_their_jobs() {
    let note = pluck(110.0, 0.3, 48_000);
    // Gate.
    let quiet = noise(24_000, 0.000_5);
    assert!(rms(&pedal(2, [5.0, 3.0, 8.0], &quiet)[12_000..]) < rms(&quiet) - 30.0);
    assert!((rms(&pedal(2, [3.0, 3.0, 8.0], &note)) - rms(&note)).abs() < 0.5);
    // Compressor: loud and quiet come closer.
    let out = |l: f32| rms(&pedal(3, [6.0, 3.0, 5.0], &tone(200.0, l, 48_000))[24_000..]);
    let range = out(0.5) - out(0.05);
    assert!(range < 12.0, "{range}");
    // Boost by 12 dB in the middle.
    let more = rms(&pedal(4, [5.0, 0.0, 2.0], &tone(400.0, 0.05, 24_000))[12_000..]) - rms(&tone(400.0, 0.05, 24_000)[12_000..]);
    assert!((more - 12.0).abs() < 1.0, "{more}");
    // Overdrive, distortion and fuzz, each wilder than the one before.
    let t = tone(220.0, 0.15, 24_000);
    let wild: Vec<f32> = [5, 6, 7].map(|k| bent(&pedal(k, [5.0, 6.0, 5.0], &t)[12_000..], 220.0)).to_vec();
    let loud: Vec<f32> = [5, 6, 7].map(|k| rms(&pedal(k, [5.0, 6.0, 5.0], &note))).to_vec();
    println!("overtones {wild:.1?} loud {loud:.1?} {:.1}", rms(&note));
    assert!(wild[0] > -35.0 && wild[1] > wild[0] && wild[2] > wild[0]);
    // What they add doesn't fold back.
    for k in [5, 6, 7] {
        let out = pedal(k, [8.0, 8.0, 5.0], &tone(1_300.0, 0.3, 24_000));
        let note = at_hz(&out[12_000..], 1_300.0);
        let folded = (1..60).map(|n| n as f32 * 100.0).filter(|f| f % 1_300.0 != 0.0).map(|f| at_hz(&out[12_000..], f)).fold(-200.0, f32::max);
        println!("{}: folded {:.0} dB", pedals::ALL[k].name, folded - note);
        assert!(folded < note - 38.0, "{}", pedals::ALL[k].name);
    }
    // Wah: its place decides which notes come through.
    let wah = |place: f32, hz: f32| rms(&pedal(8, [place, 0.0, 6.0], &tone(hz, 0.1, 24_000))[12_000..]);
    assert!(wah(0.0, 380.0) > wah(0.0, 2_200.0) + 10.0 && wah(10.0, 2_200.0) > wah(10.0, 380.0) + 5.0);
    // Chorus and phaser move, tremolo goes up and down.
    let moves = |k: usize, knobs| {
        let out = pedal(k, knobs, &tone(700.0, 0.2, 96_000));
        let l: Vec<f32> = out[9_600..].chunks(960).map(rms).collect();
        l.iter().fold(-200.0f32, |a, b| a.max(*b)) - l.iter().fold(200.0f32, |a, b| a.min(*b))
    };
    println!("moves {:.1} {:.1} {:.1}", moves(9, [6.0, 6.0, 8.0]), moves(10, [7.0, 8.0, 5.0]), moves(11, [4.0, 8.0, 0.0]));
    assert!(moves(9, [6.0, 6.0, 8.0]) > 2.0 && moves(10, [7.0, 8.0, 5.0]) > 3.0 && moves(11, [4.0, 8.0, 0.0]) > 8.0);
    // Delay: the echo of a click comes when the knob says, and then again.
    let mut click = vec![[0.0; 2]; 48_000];
    click[..48].fill([0.5; 2]);
    let out = pedal(12, [5.0, 6.0, 8.0], &click);
    let when = (0.04 * 25f32.powf(0.5) * RATE) as usize;
    let near = |at: usize| out[at - 400..at + 400].iter().fold(0.0f32, |m, f| m.max(f[0].abs()));
    assert!(near(when) > 0.02 && near(when * 2) > 0.005 && near(when * 2) < near(when) && near(when + when / 2) < 0.002, "{} {} {}", near(when), near(when * 2), near(when + when / 2));
    // Reverb sounds on, longer with its knob.
    let after = |long: f32| rms(&pedal(13, [long, 5.0, 8.0], &click)[24_000..36_000]);
    println!("reverb {:.1} {:.1}", after(1.0), after(9.0));
    assert!(after(9.0) > after(1.0) + 15.0 && after(9.0) > -80.0);
    // Octave.
    let out = &pedal(14, [8.0, 0.0, 0.0], &tone(220.0, 0.2, 48_000))[24_000..];
    println!("octave below {:.1}, note {:.1}", at_hz(out, 110.0), at_hz(out, 220.0));
    assert!(at_hz(out, 110.0) > at_hz(out, 220.0) + 10.0);
    let out = &pedal(14, [0.0, 8.0, 0.0], &tone(220.0, 0.2, 48_000))[24_000..];
    assert!(at_hz(out, 440.0) > at_hz(out, 220.0) + 20.0);
    // Empty and switched off.
    let v = values(&[(at::AMP_ON, 0.0), (PEDALS, 6.0), (PEDALS + 1, 0.0)]);
    let out = run(&ABOUT, &v, &note);
    assert!(out[32..].iter().zip(&note).all(|(a, b)| (a[0] - b[0]).abs() < 1e-4));
}

#[test]
fn the_tuner_hears_all_strings_of_guitar_and_bass() {
    let mut e = (ABOUT.new)(RATE);
    e.set(&values(&[(PEDALS, 1.0)]));
    for hertz in [30.87, 41.2, 55.0, 73.42, 82.41, 98.0, 110.0, 146.83, 196.0, 246.94, 329.63] {
        e.reset();
        let mut sound = pluck(hertz, 0.3, 24_000);
        e.process(sound.as_flattened_mut());
        let cents = 1_200.0 * (e.sees()[0] / hertz).log2();
        println!("{hertz}: {cents:+.1} cents");
        assert!(cents.abs() < 4.0);
        // Nobody hears it.
        assert!(rms(&sound[12_000..]) < -70.0);
    }
}

#[test]
fn rooms_sound_as_long_as_they_should() {
    std::thread::scope(|s| {
        for (n, r) in room::ALL.iter().enumerate() {
            s.spawn(move || {
                let v = values(&[(at::AMP_ON, 0.0), (at::ROOM, n as f32 + 1.0), (at::ROOM_LEVEL, 100.0)]);
                let frames = (r.long[0] * 1.6 * RATE) as usize + 9_600;
                let mut burst = noise(frames, 0.2);
                burst[4_800..].fill([0.0; 2]);
                let out = run(&ABOUT, &v, &burst);
                // Energy that is left, as rooms are measured.
                let mut left: Vec<f64> = out[4_900..].iter().map(|f| f64::from(f[0]).powi(2) + f64::from(f[1]).powi(2)).collect();
                for i in (0..left.len() - 1).rev() { left[i] += left[i + 1] }
                let below = |db: f64| left.iter().position(|e| *e < left[0] * 10f64.powf(db / 10.0)).unwrap() as f32 / RATE;
                let long = (below(-35.0) - below(-5.0)) * 2.0;
                println!("{}: {long:.2} s, {:.1} dB", r.name, 10.0 * (left[0] / left.len() as f64).log10());
                assert!(long > r.long[1] * 0.7 && long < r.long[0] * 1.3, "{}: {long} and not {:?}", r.name, r.long);
            });
        }
    });
}

/// Turning knobs of the amp while it plays: the new amp comes in without a click, in a file always the same.
#[test]
fn another_amp_comes_in_smoothly() {
    let play = |exact: bool| {
        let mut e = (ABOUT.new)(RATE);
        let first = values(&[(at::GAIN, 3.0)]);
        e.set(&first);
        if exact { e.exact() }
        e.reset();
        let mut sound = tone(110.0, 0.1, 48_000);
        for (n, part) in sound.as_flattened_mut().chunks_mut(960).enumerate() {
            e.set(&if n < 40 { first.clone() } else { values(&[(at::GAIN, 7.0), (at::MASTER, 6.0)]) });
            e.process(part);
            if !exact { std::thread::sleep(std::time::Duration::from_millis(4)) }
        }
        sound
    };
    let (live, file, again) = (play(false), play(true), play(true));
    assert!(file == again);
    for s in [&live, &file] {
        let change = rms(&s[38_400..]) - rms(&s[9_600..19_200]);
        assert!(change > 3.0, "{change}");
        let corner = s[4_800..].windows(3).map(|w| (w[0][0] - 2.0 * w[1][0] + w[2][0]).abs()).fold(0.0, f32::max);
        println!("{change:.1} dB louder, corner {corner:.4}");
        assert!(corner < 0.1);
    }
}

#[test]
#[ignore = "measures speed: use --release"]
fn how_fast() {
    for n in 0..AMPS.len() {
        let clock = std::time::Instant::now();
        let mut e = (ABOUT.new)(RATE);
        e.set(&values(&[(at::AMP, n as f32), (at::GAIN, 8.0), (at::ROOM_LEVEL, 30.0), (PEDALS, 3.0), (PEDALS + 5, 5.0), (PEDALS + 6 * EACH, 12.0), (PEDALS + 7 * EACH, 13.0)]));
        e.reset();
        let made = clock.elapsed();
        let mut sound = pluck(110.0, 0.3, 96_000);
        let clock = std::time::Instant::now();
        sound.as_flattened_mut().chunks_mut(256).for_each(|s| e.process(s));
        println!("{}: made in {made:.0?}, {:.0} % of a core", AMPS[n], clock.elapsed().as_secs_f32() * 50.0);
    }
}
