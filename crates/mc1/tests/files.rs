// SPDX-License-Identifier: GPL-3.0-or-later
//! Captured amps and cabinets from files.

mod common;

use common::*;
use mc1::smith::{ABOUT, at, files::{Sort, set_base}};

/// A capture that changes nothing, made at this rate.
fn plain(rate: u32, more: &str) -> String {
    format!(r#"{{"version":"0.5.4","architecture":"Linear","config":{{"receptive_field":1,"bias":false}},"weights":[1.0],"sample_rate":{rate},"metadata":{{"loudness":-20.0{more}}}}}"#)
}

fn wave(sound: &[f32], rate: u32) -> Vec<u8> {
    let mut w = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x03\0\x01\0".to_vec();
    for v in [rate, rate * 4] { w.extend(v.to_le_bytes()) }
    w.extend([4, 0, 32, 0]);
    w.extend(b"data");
    w.extend((sound.len() as u32 * 4).to_le_bytes());
    sound.iter().for_each(|v| w.extend(v.to_le_bytes()));
    w
}

fn values(set: &[(usize, f32)]) -> Vec<f32> {
    let mut v = ABOUT.complete(&[]);
    v[at::ROOM_LEVEL] = 0.0;
    for (n, x) in set { v[*n] = *x }
    v
}

fn play(rate: f32, v: &[f32], sound: &[[f32; 2]]) -> (Vec<f32>, [f32; 16]) {
    let mut e = (ABOUT.new)(rate);
    e.set(v);
    e.reset();
    let mut out = sound.as_flattened().to_vec();
    out.chunks_mut(2 * 317).for_each(|p| e.process(p));
    (out.as_chunks::<2>().0.iter().map(|f| f[0]).collect(), e.sees())
}

/// Level and delay of a tone in what came out.
fn found(s: &[f32], hertz: f32, rate: f32) -> (f32, f32) {
    let s = &s[s.len() / 2..];
    let from = s.len() as f64;
    let (mut re, mut im) = (0.0f64, 0.0f64);
    for (i, v) in s.iter().enumerate() {
        let w = 1.0 - (std::f64::consts::TAU * i as f64 / from).cos();
        let p = std::f64::consts::TAU * f64::from(hertz) * (i as f64 + from) / f64::from(rate);
        (re, im) = (re + f64::from(*v) * w * p.sin(), im + f64::from(*v) * w * p.cos());
    }
    ((re.hypot(im) * 2.0 / from) as f32, (-im.atan2(re) / std::f64::consts::TAU / f64::from(hertz) * f64::from(rate)) as f32)
}

#[test]
fn captures_and_cabinets_are_heard() {
    let home = std::env::temp_dir().join(format!("mc1-files-{}", std::process::id()));
    set_base(home.clone());
    let (amps, cabinets) = (Sort::Amps.folder(), Sort::Cabinets.folder());
    std::fs::create_dir_all(&amps).unwrap();
    std::fs::create_dir_all(&cabinets).unwrap();
    let keep = |sort: Sort, name: &str, what: &[u8]| {
        std::fs::write(sort.folder().join(name), what).unwrap();
        sort.all().iter().find(|f| f.2.ends_with(name)).unwrap().0 as f32
    };
    let whole = (at::CAPTURE_IS, 2.0);

    // Whatever rate it was made at, and whatever rate we run at: as loud at all heights, and always 32 frames late.
    for made in [44_100u32, 48_000, 96_000, 192_000] {
        let n = keep(Sort::Amps, &format!("plain {made}.nam"), plain(made, "").as_bytes());
        for rate in [44_100.0f32, 48_000.0, 96_000.0, 192_000.0] {
            let mut levels = Vec::new();
            for hertz in [200.0f32, 1_000.0, 5_000.0, 12_000.0] {
                let sound: Vec<[f32; 2]> = (0..(rate * 0.2) as usize).map(|i| [(f64::from(hertz) * i as f64 / f64::from(rate) * std::f64::consts::TAU).sin() as f32 * 0.1; 2]).collect();
                let (level, late) = found(&play(rate, &values(&[(at::CAPTURE, n), whole]), &sound).0, hertz, rate);
                let turn = rate / hertz;
                let off = (late - 32.0 + turn * 100.5).rem_euclid(turn) - turn * 0.5;
                assert!(off.abs() < 0.1, "{made} at {rate}, {hertz} Hz: {off} frames off");
                levels.push(20.0 * level.log10());
            }
            let (low, high) = levels.iter().fold((99.0f32, -99.0f32), |(l, h), v| (l.min(*v), h.max(*v)));
            assert!(high - low < if made.min(rate as u32) < 48_000 || rate > 96_000.0 { 1.0 } else { 0.3 }, "{made} at {rate}: {levels:?}");
        }
    }

    // A cabinet file shapes the sound of a capture and of our own amps.
    let dull: Vec<f32> = (0..2_000).map(|n| 0.8f32.powi(n)).collect();
    let bright: Vec<f32> = (0..2_000).map(|n| if n == 0 { 1.0 } else { -0.2 * 0.8f32.powi(n - 1) }).collect();
    let n = keep(Sort::Amps, "plain.nam", plain(48_000, "").as_bytes());
    let (d, b) = (keep(Sort::Cabinets, "dull.wav", &wave(&dull, 44_100)), keep(Sort::Cabinets, "bright.wav", &wave(&bright, 48_000)));
    let sound = noise(24_000, 0.05);
    let (mut all, mut highs) = (Vec::new(), Vec::new());
    for (amp, file) in [(0.0, d), (0.0, b), (n, d), (n, b), (n, 0.0), (0.0, 0.0)] {
        let (out, seen) = play(48_000.0, &values(&[(at::CAPTURE, amp), (at::CABINET_FILE, file)]), &sound);
        assert_eq!(seen[3..5], [0.0; 2]);
        let high: Vec<[f32; 2]> = out.windows(2).map(|w| [w[1] - w[0]; 2]).collect();
        let out: Vec<[f32; 2]> = out.iter().map(|v| [*v; 2]).collect();
        println!("amp {amp} cabinet {file}: {:.1} dB, highs {:.1}", rms(&out[8_000..]), rms(&high[8_000..]) - rms(&out[8_000..]));
        // How loud it is for the ear is told by notes, as noise has most of its power above a guitar.
        let notes: Vec<[f32; 2]> = (0..24_000).map(|i| [[110.0f32, 196.0, 330.0, 523.0, 880.0, 1_400.0].iter().map(|h| (i as f32 * h / RATE * std::f32::consts::TAU).sin()).sum::<f32>() * 0.01; 2]).collect();
        let (out2, _) = play(48_000.0, &values(&[(at::CAPTURE, amp), (at::CABINET_FILE, file)]), &notes);
        all.push(rms(&out2[8_000..].iter().map(|v| [*v; 2]).collect::<Vec<_>>()));
        highs.push(rms(&high[8_000..]) - rms(&out[8_000..]));
    }
    println!("notes: {all:.1?} dB");
    assert!(highs[1] > highs[0] + 4.0 && highs[3] > highs[2] + 4.0, "{highs:?}");
    assert!((all[0] - all[5]).abs() < 6.0 && (all[1] - all[5]).abs() < 6.0 && (all[4] - all[2]).abs() < 6.0, "{all:?}");

    // What can't be read is told, and our own amp plays on.
    let broken = keep(Sort::Amps, "broken.nam", b"{}");
    let (own, _) = play(48_000.0, &values(&[]), &sound);
    for (v, wrong) in [(vec![(at::CAPTURE, broken)], [2.0, 0.0]), (vec![(at::CAPTURE, 77.0), (at::CABINET_FILE, 78.0)], [1.0, 1.0])] {
        let (out, seen) = play(48_000.0, &values(&v), &sound);
        assert_eq!(seen[3..5], wrong);
        assert_eq!(out, own);
    }

    // A real one, if there is one to try: as loud as ours, and how much of a processor it takes.
    if let Some(f) = std::env::var_os("MC1_CAPTURE") {
        let n = keep(Sort::Amps, "real.nam", &std::fs::read(f).unwrap()) ;
        for rate in [48_000.0, 44_100.0] {
            let begun = std::time::Instant::now();
            let (out, seen) = play(rate, &values(&[(at::CAPTURE, n)]), &tone(220.0, 0.2, 96_000));
            let out: Vec<[f32; 2]> = out.iter().map(|v| [*v; 2]).collect();
            println!("real at {rate}: {:.1} dB, {:?}, {:.0} % of a core", rms(&out[48_000..]), &seen[3..5], begun.elapsed().as_secs_f32() / (96_000.0 / rate) * 100.0);
            assert_eq!(seen[3..5], [0.0; 2]);
        }
    }
    std::fs::remove_dir_all(home).unwrap();
}
