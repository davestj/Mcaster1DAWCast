// SPDX-License-Identifier: GPL-3.0-or-later
//! Does every effect do its job? One test for each.

mod common;

use common::*;
use mc1::find;

type Sound = Vec<[f32; 2]>;

/// With these values, and the others as they are at first. What comes out is moved back by the delay of the effect.
fn go(id: &str, set: &[(usize, f32)], sound: &[[f32; 2]]) -> Sound {
    keyed(id, set, sound, &[])
}

fn keyed(id: &str, set: &[(usize, f32)], sound: &[[f32; 2]], key: &[[f32; 2]]) -> Sound {
    let about = find(id).unwrap_or_else(|| panic!("no {id}"));
    let mut values = about.complete(&[]);
    for (n, v) in set { values[*n] = *v }
    assert_eq!(about.complete(&values), values, "{id}: out of range");
    let mut e = (about.new)(RATE);
    e.set(&values);
    e.reset();
    let late = e.latency();
    let mut out = sound.to_vec();
    out.resize(sound.len() + late, [0.0; 2]);
    let mut key = key.to_vec();
    if !key.is_empty() { key.resize(out.len(), [0.0; 2]) }
    for (n, part) in out.as_flattened_mut().chunks_mut(1_024).enumerate() {
        let key = if key.is_empty() { &[] } else { &key.as_flattened()[n * 1_024..n * 1_024 + part.len()] };
        e.process_keyed(part, key);
    }
    out.split_off(late)
}

/// Strength of one frequency in decibels; 0 is a full tone.
fn at(s: &[[f32; 2]], hertz: f32) -> f32 {
    let (mut re, mut im, mut all) = (0.0f64, 0.0f64, 0.0f64);
    for (i, f) in s.iter().enumerate() {
        let w = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / s.len() as f64).cos();
        let p = std::f64::consts::TAU * f64::from(hertz) * i as f64 / f64::from(RATE);
        let x = f64::from(f[0] + f[1]) * 0.5 * w;
        (re, im, all) = (re + x * p.cos(), im + x * p.sin(), all + w);
    }
    (20.0 * ((re * re + im * im).sqrt() * 2.0 / all).max(1e-10).log10()) as f32
}

fn add(a: &[[f32; 2]], b: &[[f32; 2]]) -> Sound {
    a.iter().zip(b).map(|(a, b)| [a[0] + b[0], a[1] + b[1]]).collect()
}
fn join(all: &[&[[f32; 2]]]) -> Sound {
    all.concat()
}
fn seconds(s: f32) -> usize {
    (s * RATE) as usize
}
fn near(a: f32, b: f32, by: f32, what: &str) {
    assert!((a - b).abs() <= by, "{what}: {a} instead of {b}");
}
/// The second half, where everything has settled.
fn end(s: &[[f32; 2]]) -> &[[f32; 2]] {
    &s[s.len() / 2..]
}
fn level(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}
/// How much louder a quiet tone comes out.
fn answer(id: &str, set: &[(usize, f32)], hertz: f32) -> f32 {
    let t = tone(hertz, 0.03, seconds(0.5));
    at(end(&go(id, set, &t)), hertz) - at(end(&t), hertz)
}
/// A voice: a low note with overtones that comes and goes like words.
fn voice(hertz: f32, db: f32, long: f32) -> Sound {
    let mut s = vec![[0.0; 2]; seconds(long)];
    for n in 1..12 { s = add(&s, &tone(hertz * n as f32, 1.0 / n as f32, seconds(long))) }
    let g = level(db) / top(&s);
    for (i, f) in s.iter_mut().enumerate() {
        let word = (i as f32 / RATE * 2.5).fract();
        let w = if word < 0.75 { (word * 20.0).min((0.75 - word) * 20.0).min(1.0) } else { 0.0 };
        *f = f.map(|x| x * g * w);
    }
    s
}
fn lufs(s: &[[f32; 2]]) -> f32 {
    // K weighting of tones in the middle is close to 0, which is enough here.
    rms(s) + 3.01 - 0.69
}

const DONE: &[(&str, fn())] = &[
    ("mc1.eq.parametric10", || {}), ("mc1.dynamics.compressor", || {}), ("mc1.dynamics.limiter", || {}), // in effects.rs
    ("mc1.eq.graphic31", graphic), ("mc1.eq.dual15", dual), ("mc1.eq.530", eq530), ("mc1.dynamics.agc", agc),
    ("mc1.dynamics.166xs", || presses("mc1.dynamics.166xs", 0, 1, &[(5, 0.0)])), ("mc1.dynamics.266xs", || presses("mc1.dynamics.266xs", 0, 1, &[(4, 0.0)])),
    ("mc1.dynamics.560a", || presses("mc1.dynamics.560a", 0, 1, &[(4, 0.0)])), ("mc1.dynamics.520", deesser), ("mc1.channel.286s", voice286),
    ("mc1.channel.676", tube676), ("mc1.channel.580", pre580), ("mc1.channel.console", console), ("mc1.enhancer.510", sub),
    ("mc1.channel.tube", tube), ("mc1.channel.castertube", caster), ("mc1.channel.mic", mics), ("mc1.channel.vocal_producer", producer),
    ("mc1.reverb.224", || fades("mc1.reverb.224", 2, &[(5, 0.0), (6, 20.0), (7, 1.0), (8, 1.0), (10, 100.0)])),
    ("mc1.reverb.70", reverb70), ("mc1.reverb.96", || fades("mc1.reverb.96", 1, &[(9, 0.0), (4, 0.0), (12, 100.0)])),
    ("mc1.reverb.480", || fades("mc1.reverb.480", 1, &[(8, 0.0), (9, 20.0), (3, 0.0), (13, 100.0)])),
    ("mc1.reverb.vault", || fades("mc1.reverb.vault", 1, &[(4, 0.0), (6, 100.0)])), ("mc1.delay.mpx1", mpx1),
    ("mc1.studio.signal_hill_a", signal_hill), ("mc1.studio.tidemark_a", || studio("mc1.studio.tidemark_a", 6, 7, 10)),
    ("mc1.studio.tidemark_b", || studio("mc1.studio.tidemark_b", 6, 7, 10)), ("mc1.studio.granite_a", || studio("mc1.studio.granite_a", 7, 8, 11)),
    ("mc1.analyzer.key_finder", key_finder), ("mc1.enhancer.sonic", || enhances("mc1.enhancer.sonic")), ("mc1.enhancer.d82", d82),
    ("mc1.enhancer.h82", h82), ("mc1.dynamics.l82", l82), ("mc1.enhancer.bass3", bass), ("mc1.podcast.voice_lift", lift),
    ("mc1.podcast.plosive", plosive), ("mc1.podcast.mouth_click", clicks), ("mc1.podcast.bleed", bleed), ("mc1.podcast.phone_line", phone),
    ("mc1.podcast.remote_restore", remote), ("mc1.podcast.loudness_match", loudness), ("mc1.podcast.stinger", bed), ("mc1.podcast.vodcast_lipsync", lipsync),
    ("mc1.guitar.smith", guitar),
];

#[test]
fn every_effect_does_its_job() {
    let listed: Vec<&str> = DONE.iter().map(|d| d.0).collect();
    for a in mc1::all() { assert!(listed.contains(&a.id), "{} has no test", a.id) }
    assert_eq!(listed.len(), mc1::all().count());
    // All of them, even if one fails, side by side.
    let failed: Vec<String> = std::thread::scope(|s| {
        let all: Vec<_> = DONE.iter().map(|(id, job)| (id, s.spawn(job))).collect();
        all.into_iter().filter_map(|(id, t)| t.join().err().map(|e| format!("{id}: {}", e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| (*s).into())).unwrap_or_default()))).collect()
    });
    assert!(failed.is_empty(), "\n{}", failed.join("\n"));
}

/// Loud music through every effect and preset: nothing explodes, and nothing disappears.
#[test]
fn every_preset_is_usable() {
    let music = add(&add(&tone(110.0, 0.25, seconds(3.0)), &tone(440.0, 0.15, seconds(3.0))), &add(&tone(3_000.0, 0.08, seconds(3.0)), &noise(seconds(3.0), 0.05)));
    // In words, as real sound is; what never changes is noise for some of them.
    let music: Sound = music.iter().enumerate().map(|(i, f)| f.map(|x| x * if (i / 9_600) % 4 == 3 { 0.05 } else { 1.0 })).collect();
    let wrong: Vec<String> = std::thread::scope(|s| {
        let all: Vec<_> = mc1::all().map(|a| { let music = &music; s.spawn(move || (0..a.presets.len()).filter_map(|n| {
            let out = run(a, &a.preset(n), music);
            let (peak, change) = (top(end(&out)), rms(end(&out)) - rms(end(music)));
            // Echoes add up to a little more than full level; the mixer has room for that.
            (peak > 1.6 || !(-16.0..14.0).contains(&change)).then(|| format!("{} {}: peak {peak}, {change} dB", a.name, a.presets[n].0))
        }).collect::<Vec<_>>()) }).collect();
        all.into_iter().flat_map(|t| t.join().unwrap_or_else(|_| vec!["crashed".into()])).collect()
    });
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// Its parts have tests of their own in `smith.rs`.
fn guitar() {
    let over = |gain: f32| {
        let out = go("mc1.guitar.smith", &[(1, 2.0), (2, gain), (19, 0.0)], &tone(220.0, 0.2, seconds(1.0)));
        at(end(&out), 660.0) - at(end(&out), 220.0)
    };
    assert!(over(9.0) > over(1.0) + 15.0, "{} {}", over(1.0), over(9.0));
}

fn graphic() {
    near(answer("mc1.eq.graphic31", &[(17, 6.0)], 1_000.0), 6.0, 0.1, "1 kHz up");
    near(answer("mc1.eq.graphic31", &[(17, 6.0)], 250.0), 0.0, 0.2, "250 Hz stays");
    near(answer("mc1.eq.graphic31", &[(0, -12.0)], 1_000.0), 0.0, 0.1, "far away");
    near(answer("mc1.eq.graphic31", &[(30, -12.0)], 20_000.0), -12.0, 0.1, "20 kHz");
    near(answer("mc1.eq.graphic31", &[(0, 12.0)], 20.0), 12.0, 0.6, "20 Hz");
}
fn dual() {
    let t = tone(1_000.0, 0.1, seconds(0.5));
    let out = go("mc1.eq.dual15", &[(8, 6.0), (23, -6.0)], &t);
    let side = |s: usize| end(&out).iter().map(|f| [f[s]; 2]).collect::<Sound>();
    near(at(&side(0), 1_000.0), -14.0, 0.1, "left up");
    near(at(&side(1), 1_000.0), -26.0, 0.1, "right down");
}
fn eq530() {
    let id = "mc1.eq.530";
    near(answer(id, &[], 1_000.0), 0.0, 0.01, "flat");
    near(answer(id, &[(6, 2_000.0), (7, 9.0)], 2_000.0), 9.0, 0.1, "high mids");
    near(answer(id, &[(0, 200.0)], 200.0), -3.0, 0.2, "low cut");
    near(answer(id, &[(11, 5_000.0)], 5_000.0), -3.0, 0.2, "high cut");
    near(answer(id, &[(2, 6.0)], 30.0), 6.0, 0.5, "lows");
}
fn agc() {
    for db in [-30.0, -3.0] {
        near(rms(end(&go("mc1.dynamics.agc", &[], &tone(500.0, level(db + 3.0), seconds(6.0))))), -14.0, 0.5, "target");
    }
    let quiet = go("mc1.dynamics.agc", &[], &tone(500.0, level(-60.0), seconds(2.0)));
    near(rms(end(&quiet)), -63.0, 1.0, "noise stays quiet");
}
/// A tone 20 dB over the threshold at 4:1 gets 15 dB quieter, one below stays.
fn presses(id: &str, threshold: usize, ratio: usize, set: &[(usize, f32)]) {
    let mut set = set.to_vec();
    set.extend([(threshold, -30.0), (ratio, 4.0)]);
    let loud = tone(1_000.0, level(-10.0), seconds(2.0));
    let change = rms(end(&go(id, &set, &loud))) - rms(end(&loud));
    // Peak or average: 15 or 13 dB.
    near(change, -14.0, 1.6, "loud");
    let quiet = tone(1_000.0, level(-36.0), seconds(1.0));
    near(rms(end(&go(id, &set, &quiet))), rms(end(&quiet)), 0.3, "quiet");
    if id.contains("560") { return }
    let gate = if id.contains("166") { [(6, -20.0), (7, 10.0)] } else { [(5, -20.0), (6, 10.0)] };
    assert!(rms(end(&go(id, &gate, &quiet))) < -70.0, "the gate closes");
}
fn deesser() {
    let id = "mc1.dynamics.520";
    for hertz in [300.0, 3_000.0, 5_950.0, 12_000.0] { near(answer(id, &[], hertz), 0.0, 0.1, "nothing to do") }
    let s = tone(5_950.0, 0.5, seconds(1.0));
    near(rms(end(&go(id, &[], &s))) - rms(&s), -9.8, 2.5, "S");
    let both = add(&s, &tone(300.0, 0.3, seconds(1.0)));
    near(at(end(&go(id, &[], &both)), 300.0), at(end(&both), 300.0), 0.3, "the voice stays");
}
fn voice286() {
    let id = "mc1.channel.286s";
    assert!(rms(end(&go(id, &[], &tone(300.0, level(-50.0), seconds(1.0))))) < -70.0, "gate");
    let loud = tone(700.0, 0.7, seconds(1.0));
    let plain = [(8, 0.0), (9, 0.0)];
    near(rms(end(&go(id, &plain, &loud))) - rms(&loud), -6.7, 1.5, "compressor");
    assert!(answer(id, &[(0, -80.0), (8, 12.0)], 60.0) > 9.0, "lows");
    let s = tone(6_000.0, 0.5, seconds(1.0));
    let (with, without) = (go(id, &[(9, 0.0), (7, -40.0), (3, 1.0)], &s), go(id, &[(9, 0.0), (7, 0.0), (3, 1.0)], &s));
    assert!(rms(end(&with)) < rms(end(&without)) - 8.0, "de-esser");
}
/// A tube adds overtones, and more of them when it is driven.
fn overtones(id: &str, drive: usize, low: f32, high: f32) {
    // The tube itself takes no highs away.
    assert!(answer(id, &[], 12_000.0) > answer(id, &[], 1_000.0) - 5.0, "{id} is dull: {} and {}", answer(id, &[], 1_000.0), answer(id, &[], 12_000.0));
    let t = tone(400.0, 0.4, seconds(1.0));
    let second = |v: f32| { let o = go(id, &[(drive, v)], &t); let o = end(&o).to_vec(); (at(&o, 800.0) - at(&o, 400.0)).max(at(&o, 1_200.0) - at(&o, 400.0)) };
    let (little, much) = (second(low), second(high));
    assert!(much > little + 6.0 && (-40.0..0.0).contains(&much), "{id}: overtones {little} and {much}");
}
fn tube676() {
    overtones("mc1.channel.676", 1, 0.0, 10.0);
    near(answer("mc1.channel.676", &[(0, 0.0), (9, 0.0), (6, 12.0)], 16_000.0), 12.0, 1.5, "highs");
    near(answer("mc1.channel.676", &[(0, 12.0), (9, 0.0)], 1_000.0), 12.0, 0.3, "gain");
}
fn pre580() {
    let id = "mc1.channel.580";
    near(answer(id, &[(0, 20.0)], 1_000.0), 20.0, 0.5, "gain");
    near(answer(id, &[(0, 20.0)], 16_000.0), 20.0, 0.5, "highs");
    near(answer(id, &[(0, 20.0), (1, 1.0)], 1_000.0), 0.0, 0.5, "pad");
    let t = tone(1_000.0, 0.01, seconds(0.5));
    let (a, b) = (go(id, &[], &t), go(id, &[(2, 1.0)], &t));
    assert!(rms(&add(&a, &b)) < -120.0, "phase");
    near(answer(id, &[(0, 0.0), (4, 300.0)], 300.0), -3.0, 0.3, "low cut");
}
fn console() {
    let id = "mc1.channel.console";
    near(answer(id, &[], 1_000.0), 0.0, 0.05, "flat");
    near(answer(id, &[(5, 12.0)], 2_500.0), 12.0, 0.2, "mids");
    near(answer(id, &[(1, 1.0), (2, 200.0)], 200.0), -3.0, 0.3, "low cut");
    let gap = |amount: f32| {
        let [loud, quiet] = [-4.0, -24.0].map(|db| rms(end(&go(id, &[(3, amount)], &tone(700.0, level(db), seconds(1.0))))));
        loud - quiet
    };
    assert!(gap(0.0) > 19.5 && gap(60.0) < 13.0, "compressor: {} and {}", gap(0.0), gap(60.0));
}
fn sub() {
    for hertz in [60.0, 90.0] {
        let t = tone(hertz, 0.5, seconds(2.0));
        let out = go("mc1.enhancer.510", &[(5, 100.0)], &t);
        assert!(at(end(&out), hertz / 2.0) > -26.0 && at(end(&t), hertz / 2.0) < -60.0, "octave below {hertz}: {}", at(end(&out), hertz / 2.0));
    }
    let high = tone(1_000.0, 0.5, seconds(1.0));
    near(rms(end(&go("mc1.enhancer.510", &[], &high))), rms(&high), 0.1, "a high tone stays");
}
fn tube() {
    overtones("mc1.channel.tube", 1, 0.0, 100.0);
    assert!(answer("mc1.channel.tube", &[(3, 6.0)], 3_500.0) - answer("mc1.channel.tube", &[(3, -6.0)], 3_500.0) > 11.0, "presence");
    let t = tone(400.0, 0.4, seconds(1.0));
    let even = |w: f32| at(end(&go("mc1.channel.tube", &[(2, w)], &t)), 800.0);
    assert!(even(100.0) > even(0.0) + 15.0, "warmth");
}
fn caster() {
    overtones("mc1.channel.castertube", 1, 0.0, 100.0);
    let id = "mc1.channel.castertube";
    assert!(answer(id, &[(4, 4.0), (7, 100.0)], 4_500.0) > answer(id, &[(4, 0.0), (7, 100.0)], 4_500.0) + 1.0, "the range moves the filters");
    assert!(answer(id, &[(5, 100.0)], 90.0) > answer(id, &[(5, 0.0)], 90.0) + 3.0, "depth");
}
fn mics() {
    let id = "mc1.channel.mic";
    let shape = |m: f32| [60.0, 200.0, 1_000.0, 3_500.0, 8_000.0, 14_000.0].map(|h| answer(id, &[(0, m), (1, 0.0), (2, 0.0), (6, 20.0)], h));
    let all: Vec<_> = (0..12).map(|m| shape(m as f32)).collect();
    for a in 0..12 { for b in 0..a {
        assert!(all[a].iter().zip(all[b]).any(|(x, y)| (x - y).abs() > 0.4), "{a} and {b} sound the same");
    } }
    assert!(all[8][5] < -4.5 && all[2][4] > 3.0, "a ribbon is dark and a C12 bright: {:?} {:?}", all[8], all[2]);
    assert!(answer(id, &[(1, 100.0)], 150.0) > answer(id, &[(1, 0.0)], 150.0) + 4.0, "close up");
}
fn producer() {
    let id = "mc1.channel.vocal_producer";
    // 40 cents too low, 30 too high, and a note that is not in the key.
    let off = |note: f32| 440.0 * 2f32.powf((note - 69.0) / 12.0);
    let clean = [(0, 100.0), (1, 10.0), (3, 0.0), (4, 0.0), (8, 0.0), (10, 0.0)];
    for (sung, key, right) in [(56.6, 0.0, 57.0), (60.3, 0.0, 60.0), (61.2, 1.0, 62.0), (69.0, 0.0, 69.0)] {
        let mut set = clean.to_vec();
        set.push((2, key));
        let mut s = vec![[0.0; 2]; seconds(3.0)];
        for n in 1..6 { s = add(&s, &tone(off(sung) * n as f32, 0.3 / n as f32, seconds(3.0))) }
        let out = go(id, &set, &s);
        let loud = |cents: f32| at(end(&out), off(right + cents * 0.01));
        let best = (-60..=60).map(|c| c as f32).max_by(|a, b| loud(*a).total_cmp(&loud(*b))).unwrap_or(99.0);
        assert!(best.abs() <= 8.0, "{sung} became {best} cents off {right}");
        assert!(loud(best) > -16.0, "and is still there: {}", loud(best));
    }
}
/// The time in which a room gets 60 dB quieter, measured from -5 to -25 dB.
fn fades(id: &str, decay: usize, set: &[(usize, f32)]) {
    for wanted in [1.0, 2.5] {
        let mut set = set.to_vec();
        set.push((decay, wanted));
        let click = join(&[&noise(seconds(0.05), 0.7), &vec![[0.0; 2]; seconds(3.0)]]);
        let out = go(id, &set, &click);
        // What is left from each place on.
        let mut rest: Vec<f64> = out.iter().rev().scan(0.0, |s, f| { *s += f64::from(f[0]).powi(2) + f64::from(f[1]).powi(2); Some(*s) }).collect();
        rest.reverse();
        let from = seconds(0.25);
        let when = |db: f64| rest[from..].iter().position(|r| *r < rest[from] * 10f64.powf(db / 10.0)).unwrap_or(rest.len()) as f32 / RATE;
        near((when(-25.0) - when(-5.0)) * 3.0, wanted, wanted * 0.2, &format!("{id} fades in {wanted} s"));
        assert!(rms(&out[..seconds(0.5)]) > -45.0, "{id} is heard");
        let (m, d): (f32, f32) = out[from..].iter().fold((0.0, 0.0), |s, f| (s.0 + (f[0] + f[1]).powi(2), s.1 + (f[0] - f[1]).powi(2)));
        assert!(d > m * 0.1, "{id} is wide");
    }
    let (t, mut dry) = (noise(seconds(0.5), 0.5), set.to_vec());
    let Some(mix) = find(id).and_then(|a| a.params.iter().position(|p| p.name == "Mix")) else { panic!("no mix") };
    dry.push((mix, 0.0));
    assert_eq!(go(id, &dry, &t), t, "{id} without the room");
}
fn reverb70() {
    let id = "mc1.reverb.70";
    fades(id, 2, &[(7, 0.0), (11, 100.0)]);
    let click = join(&[&noise(seconds(0.3), 0.7), &vec![[0.0; 2]; seconds(2.0)]]);
    let late = |way: f32| { let o = go(id, &[(0, way), (2, 4.0), (5, 0.0), (11, 100.0)], &click); (rms(&o[seconds(0.1)..seconds(0.3)]), rms(&o[seconds(0.9)..seconds(1.1)])) };
    let (plate, gated, inverse) = (late(0.0), late(3.0), late(2.0));
    assert!(plate.1 > -45.0 && gated.0 > -40.0 && gated.1 < plate.1 - 40.0, "gated stops: {plate:?} {gated:?}");
    assert!(inverse.0 - inverse.1 < plate.0 - plate.1 - 6.0, "inverse grows: {plate:?} {inverse:?}");
    let shake = go(id, &[(0, 5.0), (5, 100.0), (9, 2.0), (2, 30.0), (11, 100.0)], &noise(seconds(4.0), 0.5));
    let steps: Vec<f32> = shake[seconds(2.0)..].chunks(seconds(0.125)).map(rms).collect();
    assert!(steps.iter().fold(f32::MIN, |m, v| m.max(*v)) - steps.iter().fold(f32::MAX, |m, v| m.min(*v)) > 8.0, "tremolo");
}
fn mpx1() {
    let id = "mc1.delay.mpx1";
    let only = |p: f32| [(0, p), (1, p), (2, 0.0), (3, 0.0), (4, 1_500.0), (5, 1_500.0), (6, 1_500.0), (7, 1_500.0), (8, 0.0), (10, 1.0), (11, 100.0)];
    for (semitones, hertz) in [(12.0, 880.0), (-12.0, 220.0), (7.0, 659.26)] {
        let out = go(id, &only(semitones), &tone(440.0, 0.5, seconds(1.4)));
        let out = &out[seconds(0.4)..];
        assert!(at(out, hertz) > -12.0 && at(out, 440.0) < at(out, hertz) - 20.0, "{semitones}: {} and {}", at(out, hertz), at(out, 440.0));
    }
    let click = join(&[&noise(200, 0.8), &vec![[0.0; 2]; seconds(2.0)]]);
    let out = go(id, &[(8, 0.0), (10, 1.0), (11, 100.0)], &click);
    for ms in [300.0, 600.0, 900.0, 1_200.0] { assert!(rms(&out[seconds(ms * 0.001)..seconds(ms * 0.001) + 200]) > -25.0, "echo at {ms}") }
    let duck = |r: f32| rms(end(&go(id, &[(10, r), (11, 100.0)], &tone(440.0, 0.5, seconds(3.0)))));
    assert!(duck(20.0) < duck(1.0) - 15.0, "steps back");
}
/// Gets louder at the ends and stays nearly as it was in the middle.
fn enhances(id: &str) {
    let more = |h: f32, v: f32| answer(id, &[(0, v), (1, v)], h) - answer(id, &[(0, 0.0), (1, 0.0)], h);
    assert!(more(50.0, 10.0) > 8.0 && more(10_000.0, 10.0) > 8.0 && more(700.0, 10.0).abs() < 4.0, "{id}: {} {} {}", more(50.0, 10.0), more(700.0, 10.0), more(10_000.0, 10.0));
}
fn d82() {
    // Nothing cancels where the bands meet.
    for id in ["mc1.enhancer.d82", "mc1.enhancer.sonic"] { for h in [60.0, 120.0, 250.0, 400.0, 500.0, 1_000.0, 1_500.0, 3_000.0, 8_000.0] {
        near(answer(id, &if id.ends_with("d82") { vec![(0, 0.0), (1, 0.0), (2, 0.0)] } else { vec![(0, 0.0), (1, 0.0)] }, h), 0.0, 0.5, &format!("{id} flat at {h}"));
    } }
    enhances("mc1.enhancer.d82");
    let side: Sound = tone(500.0, 0.3, seconds(0.5)).iter().map(|f| [f[0], -f[1]]).collect();
    assert!(at(end(&go("mc1.enhancer.d82", &[(3, 0.0)], &side)), 500.0) < -60.0 && rms(end(&go("mc1.enhancer.d82", &[(3, 0.0)], &side))) < -38.0, "mono");
    near(rms(end(&go("mc1.enhancer.d82", &[(3, 100.0)], &side))) - rms(&side), 6.0, 0.5, "wide");
}
fn h82() {
    let id = "mc1.enhancer.h82";
    let t = tone(3_000.0, 0.4, seconds(1.0));
    let part = |odd: f32| { let o = go(id, &[(1, 10.0), (2, odd)], &t); (at(end(&o), 6_000.0), at(end(&o), 9_000.0)) };
    let (even, odd) = (part(0.0), part(100.0));
    assert!(even.0 > -35.0 && odd.1 > -35.0 && even.0 > odd.0 + 20.0 && odd.1 > even.1 + 3.0, "{even:?} {odd:?}");
    let low = tone(60.0, 0.4, seconds(1.0));
    assert!(at(end(&go(id, &[(3, 100.0)], &low)), 120.0) > -25.0, "harmonics of the bass");
}
fn l82() {
    let id = "mc1.dynamics.l82";
    // A mix with high peaks.
    let s: Sound = noise(seconds(3.0), 0.9).iter().enumerate().map(|(i, f)| f.map(|x| x * if i % 12_000 < 300 { 0.8 } else { 0.08 })).collect();
    for n in 0..4 {
        let Some(a) = find(id) else { panic!("gone") };
        let out = run(a, &a.preset(n), &s);
        assert!(rms(end(&out)) > rms(&s) + if n == 2 { 2.0 } else { 4.0 }, "{} only {} dB louder", a.presets[n].0, rms(end(&out)) - rms(&s));
        assert!(top(&out) <= level(a.preset(n)[5]) + 1e-4, "ceiling: {}", top(&out));
    }
}
fn bass() {
    let id = "mc1.enhancer.bass3";
    near(answer(id, &[(2, 0.0), (1, 12.0), (4, 100.0)], 45.0), 11.0, 1.5, "louder");
    let t = tone(80.0, 0.2, seconds(1.0));
    assert!(at(end(&go(id, &[(0, 80.0), (2, 10.0)], &t)), 160.0) > at(end(&go(id, &[(0, 80.0), (2, 0.0)], &t)), 160.0) + 30.0, "harmonics");
    near(answer(id, &[], 3_000.0), 0.0, 0.3, "highs stay");
}
fn lift() {
    let id = "mc1.podcast.voice_lift";
    near(answer(id, &[(0, 20.0)], 1_000.0), 20.0, 0.1, "gain");
    assert!(top(&go(id, &[(0, 30.0)], &tone(300.0, 0.9, 20_000))) <= 0.986, "never over full level");
    let t = tone(300.0, 0.1, seconds(1.0));
    let second = |mode: f32| at(end(&go(id, &[(1, mode), (2, 60.0)], &t)), 600.0);
    assert!(second(1.0) > second(0.0) + 30.0, "warmth");
    near(answer(id, &[(3, 100.0)], 100.0) - 12.0, -3.0, 0.3, "low cut");
}
fn plosive() {
    let speech = tone(400.0, 0.2, seconds(2.0));
    let mut thump = vec![[0.0; 2]; seconds(2.0)];
    for (i, f) in thump.iter_mut().enumerate().skip(seconds(1.0)).take(seconds(0.08)) {
        let t = (i - seconds(1.0)) as f32 / RATE;
        *f = [(t * 45.0 * std::f32::consts::TAU).sin() * 0.6 * (-t * 25.0).exp() * (t * 400.0).min(1.0); 2];
    }
    let out = go("mc1.podcast.plosive", &[(1, 18.0)], &add(&speech, &thump));
    let part = |s: &[[f32; 2]], h: f32| at(&s[seconds(1.0)..seconds(1.08)], h);
    let before = add(&speech, &thump);
    assert!(part(&out, 45.0) < part(&before, 45.0) - 6.0, "thump: {} and {}", part(&before, 45.0), part(&out, 45.0));
    near(part(&out, 400.0), part(&before, 400.0), 0.7, "the voice stays");
    let deep = tone(90.0, 0.3, seconds(2.0));
    near(rms(end(&go("mc1.podcast.plosive", &[], &deep))), rms(&deep), 0.5, "a deep voice stays");
}
fn clicks() {
    let speech = add(&tone(200.0, 0.2, seconds(2.0)), &noise(seconds(2.0), 0.002));
    let mut ticks = speech.clone();
    let places: Vec<usize> = (1..8).map(|n| n * 11_000).collect();
    for p in &places {
        for (k, f) in ticks[*p..*p + 40].iter_mut().enumerate() {
            let x = (k as f32 * 7_000.0 / RATE * std::f32::consts::TAU).sin() * 0.15 * (-(k as f32) * 0.08).exp();
            *f = f.map(|v| v + x);
        }
    }
    let out = go("mc1.podcast.mouth_click", &[], &ticks);
    let (mut was, mut is) = (0.0f32, 0.0f32);
    for p in &places {
        let err = |s: &[[f32; 2]]| (*p..*p + 40).map(|i| (s[i][0] - speech[i][0]).powi(2)).sum::<f32>();
        (was, is) = (was + err(&ticks), is + err(&out));
    }
    assert!(is < was * 0.06, "clicks only {} dB down", 10.0 * (was / is).log10());
    let calm = go("mc1.podcast.mouth_click", &[], &speech);
    assert!(calm.iter().zip(&speech).all(|(a, b)| (a[0] - b[0]).abs() < 1e-5), "a clean voice stays");
}
fn bleed() {
    let id = "mc1.podcast.bleed";
    let (loud, quiet) = (tone(300.0, 0.3, seconds(1.0)), tone(300.0, 0.01, seconds(2.0)));
    let out = go(id, &[], &join(&[&loud, &quiet]));
    near(rms(&out[seconds(0.5)..seconds(1.0)]), rms(&loud), 0.1, "open");
    near(rms(&out[seconds(2.9)..]), rms(&quiet) - 26.0, 1.0, "closed by the range");
    near(rms(&out[seconds(1.005)..seconds(1.05)]), rms(&quiet), 1.5, "held open");
    // The beginning of a word is there thanks to the lookahead.
    let out = go(id, &[(5, 10.0), (2, 1.0)], &join(&[&vec![[0.0; 2]; seconds(1.0)], &loud]));
    near(rms(&out[seconds(1.0)..seconds(1.01)]), rms(&loud[..seconds(0.01)]), 1.0, "first 10 ms");
    // Loud bleed closes too, because the other microphone is louder.
    let (spill, loud) = (tone(300.0, 0.1, seconds(4.0)), tone(300.0, 0.3, seconds(4.0)));
    near(rms(end(&keyed(id, &[], &spill, &loud))), rms(&spill) - 26.0, 1.5, "listens to the other microphone");
    near(rms(end(&keyed(id, &[], &loud, &spill))), rms(&loud), 0.1, "stays open for its own");
}
fn phone() {
    let id = "mc1.podcast.phone_line";
    let clean = |line: f32| [(0, line), (1, 0.0), (2, 0.0), (3, 0.0), (4, 0.0)];
    for (line, low, high) in [(0.0, 300.0, 3_400.0), (1.0, 200.0, 3_500.0), (2.0, 80.0, 7_000.0)] {
        near(answer(id, &clean(line), 1_000.0), 0.0, 0.5, "middle");
        assert!(answer(id, &clean(line), low / 2.0) < -20.0 && answer(id, &clean(line), high * 2.0) < -20.0, "edges of {line}");
    }
    let t = tone(1_000.0, 0.3, seconds(20.0));
    let gaps = |v: f32| go(id, &[(2, v), (3, 0.0)], &t).chunks(seconds(0.02)).skip(2).filter(|c| rms(c) < -30.0).count();
    assert!(gaps(100.0) > 30 && gaps(0.0) == 0, "dropouts");
    let silence = vec![[0.0; 2]; seconds(0.5)];
    assert!(rms(&go(id, &[(3, 100.0)], &silence)) > -50.0, "static");
}
fn remote() {
    let id = "mc1.podcast.remote_restore";
    let (speech, hiss) = (voice(180.0, -10.0, 6.0), noise(seconds(6.0), 0.02));
    let only = [(0, 90.0), (1, 0.0), (2, 0.0), (3, 0.0), (4, 60.0)];
    let noisy = add(&speech, &hiss);
    let out = go(id, &only, &noisy);
    // Between two words, and in one.
    let pause = seconds(4.0 + 0.32)..seconds(4.0 + 0.38);
    assert!(rms(&out[pause.clone()]) < rms(&noisy[pause.clone()]) - 10.0, "noise: {} and {}", rms(&noisy[pause.clone()]), rms(&out[pause]));
    let word = seconds(4.05)..seconds(4.25);
    near(rms(&out[word.clone()]), rms(&noisy[word]), 1.5, "the voice stays");
    // A room behind the same voice.
    let Some(hall) = find("mc1.reverb.224") else { panic!("no room") };
    let mut values = hall.complete(&[]);
    (values[2], values[10]) = (0.9, 45.0);
    let echoing = run(hall, &values, &speech);
    let out = go(id, &[(0, 0.0), (1, 90.0), (2, 0.0), (3, 0.0), (4, 60.0)], &echoing);
    let (tail, word) = (seconds(4.33)..seconds(4.39), seconds(4.05)..seconds(4.25));
    let drier = (rms(&out[word.clone()]) - rms(&out[tail.clone()])) - (rms(&echoing[word]) - rms(&echoing[tail]));
    assert!(drier > 4.0, "the room only {drier} dB less");
    near(answer(id, &[(0, 0.0), (1, 0.0), (2, 100.0), (3, 0.0), (4, 60.0)], 250.0), -10.0, 0.7, "boom");
}
fn loudness() {
    for db in [-24.0, -10.0] {
        let out = go("mc1.podcast.loudness_match", &[], &tone(1_000.0, level(db + 3.0), seconds(12.0)));
        near(lufs(&out[seconds(10.0)..]), -16.0, 0.8, "target");
    }
    // It doesn't turn up in pauses.
    let s = join(&[&tone(1_000.0, level(-17.0), seconds(6.0)), &vec![[0.0; 2]; seconds(5.0)], &tone(1_000.0, level(-17.0), seconds(1.0))]);
    let out = go("mc1.podcast.loudness_match", &[], &s);
    near(rms(&out[seconds(11.05)..seconds(11.3)]), rms(&out[seconds(5.5)..seconds(6.0)]), 0.3, "after a pause");
}
fn bed() {
    let id = "mc1.podcast.stinger";
    let music = tone(440.0, 0.5, seconds(8.0));
    let talk = join(&[&vec![[0.0; 2]; seconds(2.0)], &tone(200.0, 0.4, seconds(2.0)), &vec![[0.0; 2]; seconds(4.0)]]);
    for mode in [0.0, 1.0] {
        let out = keyed(id, &[(0, mode)], &music, &talk);
        near(rms(&out[seconds(1.5)..seconds(2.0)]), rms(&music) - 8.0, 0.3, "before");
        near(rms(&out[seconds(3.0)..seconds(4.0)]), rms(&music) - 24.5, 0.7, "while somebody talks");
        near(rms(&out[seconds(7.5)..]), rms(&music) - 8.0, 0.5, "after");
    }
    near(rms(end(&go(id, &[], &music))), rms(&music) - 8.0, 0.1, "without a voice");
}
fn lipsync() {
    let id = "mc1.podcast.vodcast_lipsync";
    let mut click = vec![[0.0; 2]; seconds(2.0)];
    click[seconds(1.0)] = [1.0; 2];
    let when = |set: &[(usize, f32)], s: &[[f32; 2]]| {
        let out = go(id, set, s);
        let n = (0..out.len()).max_by(|a, b| out[*a][0].abs().total_cmp(&out[*b][0].abs())).unwrap_or(0);
        n as f32 / RATE * 1_000.0
    };
    for ms in [0.0, 120.0, -200.0] { near(when(&[(1, ms)], &click), 1_000.0 + ms, 0.05, "moved") }
    let mut late = vec![[0.0; 2]; seconds(61.0)];
    late[seconds(60.0)] = [1.0; 2];
    near(when(&[(0, 1.0), (2, 10.0)], &late), 60_010.0, 0.3, "ten milliseconds in a minute");
}
fn studio(id: &str, room: usize, chamber: usize, mix: usize) {
    let click = join(&[&noise(2_000, 0.5), &vec![[0.0; 2]; seconds(1.5)]]);
    let tail = |set: &[(usize, f32)], from: f32, to: f32| rms(&go(id, set, &click)[seconds(from)..seconds(to)]);
    assert!(tail(&[(chamber, 100.0)], 0.3, 0.6) > tail(&[(chamber, 0.0)], 0.3, 0.6) + 20.0, "{id}: chamber");
    let far = if id.ends_with("tidemark_a") { 3.0 } else if id.ends_with("tidemark_b") { 2.0 } else { 0.0 };
    let beep = join(&[&tone(3_000.0, 0.5, 2_000), &vec![[0.0; 2]; seconds(0.5)]]);
    let walls = |v: f32| rms(&go(id, &[(0, far), (chamber, 0.0), (room, v)], &beep)[seconds(0.048)..seconds(0.053)]);
    assert!(walls(100.0) > walls(0.0) + 6.0, "{id}: room {} and {}", walls(0.0), walls(100.0));
    let s = add(&tone(300.0, 0.3, seconds(1.0)), &tone(5_000.0, 0.1, seconds(1.0)));
    let heard = |set: &[(usize, f32)]| { let o = go(id, set, &s); at(end(&o), 5_000.0) - at(end(&o), 300.0) };
    assert!(heard(&[(4, 100.0)]) > heard(&[(4, 0.0)]) + 3.0, "{id}: tone");
    assert!((heard(&[(1, 0.0)]) - heard(&[(1, 3.0)])).abs() > 1.0, "{id}: microphones");
    let out = go(id, &[(mix, 0.0)], &s);
    assert!(out.iter().zip(&s).all(|(a, b)| (a[0] - b[0]).abs() < 1e-5), "{id}: mix");
}
fn signal_hill() {
    let id = "mc1.studio.signal_hill_a";
    for (way, target) in [(0.0, -16.0), (1.0, -19.0), (2.0, -23.0)] {
        for db in [-22.0, -6.0] {
            let Some(a) = find(id) else { panic!("gone") };
            let mut v = a.complete(&[]);
            v[10] = way;
            let out = run(a, &v, &voice(160.0, db, 14.0));
            // Words with pauses: measured as broadcasters do.
            let mut meter = ebur128::EbuR128::new(2, 48_000, ebur128::Mode::I).unwrap_or_else(|e| panic!("{e}"));
            meter.add_frames_f32(out[seconds(8.0)..].as_flattened()).unwrap_or_else(|e| panic!("{e}"));
            near(meter.loudness_global().unwrap_or(0.0) as f32, target, 1.5, &format!("a voice at {db}"));
        }
    }
    let s = add(&tone(300.0, 0.2, seconds(2.0)), &tone(12_000.0, 0.02, seconds(2.0)));
    let high = |v: f32| at(end(&go(id, &[(9, v)], &s)), 12_000.0);
    assert!(high(100.0) < high(0.0) - 12.0, "phone: {} and {}", high(0.0), high(100.0));
}
fn key_finder() {
    let id = "mc1.analyzer.key_finder";
    let Some(a) = find(id) else { panic!("gone") };
    let note = |n: i32| 440.0 * 2f32.powf((n as f32 - 69.0) / 12.0);
    // I IV V I and i iv v i, in some keys.
    for (root, minor) in [(0, false), (7, false), (9, true), (2, true), (6, false)] {
        let mut song = Sound::new();
        for _ in 0..3 {
            for step in [0, 5, 7, 0] {
                let third = if minor && step != 7 { 3 } else { 4 };
                let mut chord = vec![[0.0; 2]; seconds(1.0)];
                for n in [-12, 0, third, 7] {
                    for over in 1..4 { chord = add(&chord, &tone(note(60 + root + step + n) * over as f32, 0.1 / (over * over) as f32, seconds(1.0))) }
                }
                song.extend(chord);
            }
        }
        let mut e = (a.new)(RATE);
        e.set(&a.complete(&[]));
        e.reset();
        let mut out = song.clone();
        for part in out.as_flattened_mut().chunks_mut(1_024) { e.process(part) }
        let found = e.sees()[12];
        assert_eq!(found, (root + if minor { 12 } else { 0 }) as f32, "key with root {root}, minor {minor}");
        assert!(out == song, "it changes nothing");
    }
}
