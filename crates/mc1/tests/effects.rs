// SPDX-License-Identifier: GPL-3.0-or-later

use mc1::{ALL, About, Effect, find, response};

const RATE: f32 = 48_000.0;

fn run(about: &About, values: &[f32], sound: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let mut e = (about.new)(RATE);
    e.set(values);
    e.reset();
    let mut out = sound.as_flattened().to_vec();
    // Uneven blocks, as at the ends of a project.
    for part in out.chunks_mut(2 * 317) {
        e.set(values);
        e.process(part);
    }
    out.as_chunks::<2>().0.to_vec()
}

fn tone(hertz: f32, level: f32, frames: usize) -> Vec<[f32; 2]> {
    (0..frames).map(|i| [(i as f64 * f64::from(hertz) / f64::from(RATE) * std::f64::consts::TAU).sin() as f32 * level; 2]).collect()
}

fn noise(frames: usize, level: f32) -> Vec<[f32; 2]> {
    let mut x = 7u32;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        (x as f32 / u32::MAX as f32 * 2.0 - 1.0) * level
    };
    (0..frames).map(|_| [next(), next()]).collect()
}

fn rms(s: &[[f32; 2]]) -> f32 {
    10.0 * (s.iter().flatten().map(|v| f64::from(*v).powi(2)).sum::<f64>() / (s.len() * 2) as f64).max(1e-20).log10() as f32
}

fn top(s: &[[f32; 2]]) -> f32 {
    s.iter().flatten().fold(0.0, |m, v| m.max(v.abs()))
}

/// Highest point, also at eight places between the samples.
fn true_peak(s: &[[f32; 2]]) -> f32 {
    let mut most = top(s);
    for part in s.windows(64) {
        if part[28..36].iter().flatten().all(|v| v.abs() < most * 0.6) { continue }
        for n in 1..8 {
            for side in 0..2 {
                let v: f32 = part.iter().enumerate().map(|(i, f)| {
                    let x = (i as f32 - 31.0 - n as f32 / 8.0) * std::f32::consts::PI;
                    f[side] * x.sin() / x * (x / 64.0).cos().powi(2)
                }).sum();
                most = most.max(v.abs());
            }
        }
    }
    most
}

#[test]
fn every_effect_is_sound() {
    for a in ALL {
        assert!(a.id.starts_with("mc1.") && a.name.starts_with("MC1 ") && find(a.id).is_some());
        for p in a.params {
            assert!(p.low < p.high && (p.low..=p.high).contains(&p.normal) && !p.about.is_empty(), "{} {}", a.name, p.name);
            for v in [p.low, p.normal, p.high] {
                assert!((p.value(p.place(v)) - v).abs() < (p.high - p.low) * 1e-4, "{} {v}", p.name);
            }
        }
        for n in 0..a.presets.len() {
            let values = a.preset(n);
            assert_eq!(a.complete(&values), values, "{} {} is out of range", a.name, a.presets[n].0);
            let out = run(a, &values, &noise(20_000, 0.7));
            assert!(out.iter().flatten().all(|v| v.is_finite()) && top(&out) > 0.05);
        }
        // The worst settings, and sound that is broken.
        for side in [0.0, 1.0] {
            let values: Vec<f32> = a.params.iter().map(|p| p.value(side)).collect();
            assert!(run(a, &values, &noise(20_000, 1.0)).iter().flatten().all(|v| v.is_finite()), "{}", a.name);
        }
        assert_eq!(a.complete(&[f32::NAN]).len(), a.params.len());
        // After a reset it is as new.
        let (mut e, sound) = ((a.new)(RATE), noise(5_000, 0.9));
        e.set(&a.preset(1));
        e.reset();
        let (mut first, mut second) = (sound.as_flattened().to_vec(), sound.as_flattened().to_vec());
        e.process(&mut first);
        e.reset();
        e.process(&mut second);
        assert!(first == second, "{}", a.name);
    }
}

#[test]
fn flat_changes_nothing_and_bands_do_what_the_picture_shows() {
    let a = find("mc1.eq.parametric10").unwrap();
    let sound = noise(10_000, 0.5);
    assert!(run(a, &a.preset(0), &sound) == sound);
    let mut values = a.preset(1);
    (values[13], values[3], values[23]) = (1_000.0, -9.0, 4.0);
    for hertz in [50.0, 300.0, 1_000.0, 3_000.0, 9_000.0, 15_000.0] {
        let out = run(a, &values, &tone(hertz, 0.1, 48_000));
        let change = rms(&out[24_000..]) - rms(&tone(hertz, 0.1, 48_000)[24_000..]);
        let shown = response(&values, hertz, RATE);
        assert!((change - shown).abs() < 0.02, "{hertz}: {change} {shown}");
    }
}

#[test]
fn turning_a_band_does_not_crackle() {
    let a = find("mc1.eq.parametric10").unwrap();
    let mut e = (a.new)(RATE);
    let mut sound = tone(100.0, 0.2, 24_000);
    let mut values = a.preset(0);
    for (n, part) in sound.as_flattened_mut().chunks_mut(1_024).enumerate() {
        if n == 10 { (values[0], values[1]) = (18.0, 12.0) }
        e.set(&values);
        e.process(part);
    }
    // A click is a corner: a sudden change of direction.
    let corner = sound.windows(3).map(|w| (w[0][0] - 2.0 * w[1][0] + w[2][0]).abs()).fold(0.0, f32::max);
    assert!(corner < 0.01, "{corner}");
}

#[test]
fn compressor_follows_its_ratio() {
    let a = find("mc1.dynamics.compressor").unwrap();
    let out = |level: f32, change: &[(usize, f32)]| {
        let mut v = a.preset(0);
        (v[3], v[4], v[5]) = (1.0, 1_000.0, 0.0);
        change.iter().for_each(|(i, x)| v[*i] = *x);
        let all = run(a, &v, &tone(1_000.0, 10f32.powf(level / 20.0), 96_000));
        20.0 * top(&all[48_000..]).log10()
    };
    assert!((out(-30.0, &[]) + 30.0).abs() < 0.05, "below the threshold nothing happens");
    // 12 dB over at 4:1 come out as 3 dB over.
    assert!((out(-6.0, &[]) + 15.0).abs() < 0.3, "{}", out(-6.0, &[]));
    assert!((out(-6.0, &[(2, 1.0)]) + 6.0).abs() < 0.05);
    assert!(out(-70.0, &[]) < -100.0, "the gate closes");
    assert!((out(-70.0, &[(7, -80.0)]) + 70.0).abs() < 0.05, "and can be off");
    let loud = out(0.0, &[(0, 24.0), (6, 24.0)]);
    assert!((loud + 1.0).abs() < 0.05, "{loud}");
}

#[test]
fn nothing_gets_over_the_limiter() {
    let a = find("mc1.dynamics.limiter").unwrap();
    // Noise, lone peaks, and the tone whose real peaks lie between the samples.
    let mut peaks = vec![[0.05, -0.05]; 48_000];
    for i in (1_000..48_000).step_by(3_777) { peaks[i] = [1.0, -0.9]; peaks[i + 200] = [-0.8, 1.0] }
    let quarter: Vec<[f32; 2]> = (0..24_000).map(|i| [if i / 2 % 2 == 0 { 0.7 } else { -0.7 }; 2]).collect();
    // Music has little at the very highest frequencies. White noise has, and there a finite look between samples misses a bit.
    let soft: Vec<[f32; 2]> = noise(24_000, 1.0).windows(2).map(|w| [(w[0][0] + w[1][0]) * 0.7, (w[0][1] + w[1][1]) * 0.7]).collect();
    for (name, sound, over) in [("white", noise(24_000, 1.0), 0.5), ("soft", soft, 0.05), ("peaks", peaks, 0.05), ("quarter", quarter, 0.05)] {
        for (drive, ceiling, release, ahead) in [(12.0, -1.0, 50.0, 5.0), (24.0, -3.0, 5.0, 1.0), (6.0, 0.0, 1_000.0, 10.0), (3.0, -1.0, 5.0, 10.0)] {
            let out = run(a, &[drive, ceiling, release, ahead], &sound);
            let (sample, real) = (20.0 * top(&out).log10(), 20.0 * true_peak(&out).log10());
            assert!(sample <= ceiling && real <= ceiling + over, "{name} {drive} {ceiling} {release} {ahead}: {sample} {real}");
            assert!(sample > ceiling - 4.0, "{name}: it isn't much quieter than it has to be: {sample}");
        }
    }
    // What stays below comes out exactly as it was, only later.
    let quiet = noise(10_000, 0.3);
    let late = (a.new)(RATE).latency();
    let out = run(a, &a.preset(0), &quiet);
    assert!(out[late..] == quiet[..10_000 - late] && late == 496);
    let mut e: Box<dyn Effect> = (a.new)(RATE);
    e.set(&[12.0, -1.0, 50.0, 5.0]);
    let mut loud = tone(500.0, 0.8, 24_000);
    e.process(loud.as_flattened_mut());
    let down = e.reduction();
    assert!((9.5..12.0).contains(&down), "{down}");
    assert!(e.reduction() < 1e-3, "only once");
}
