// SPDX-License-Identifier: GPL-3.0-or-later
//! Every format is written and read back: right length, right place, right sound.

use std::f32::consts::TAU;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dawcast_core::Project;
use dawcast_engine::{Depth, Format, Sound, Sounds, Target, export};

const FRAMES: usize = 100_003;

/// Two voices that differ left and right, and get louder and softer, so a shift can't hide.
fn music() -> Vec<[f32; 2]> {
    let voice = |i: usize, hz: f32| (i as f32 / 48_000.0 * hz * TAU).sin();
    (0..FRAMES)
        .map(|i| {
            let loud = 0.25 + 0.2 * voice(i, 3.1);
            [loud * (voice(i, 441.0) + 0.3 * voice(i, 1_733.0)), loud * (voice(i, 587.0) + 0.3 * voice(i, 2_411.0))]
        })
        .collect()
}

/// How far the sound is above the difference, in decibels.
fn likeness(a: &[[f32; 2]], b: &[[f32; 2]]) -> f64 {
    let power = |s: f32| f64::from(s) * f64::from(s);
    let (mut sound, mut wrong) = (0.0, 1e-20);
    // Without the very ends, where filters start and stop.
    for (x, y) in a.iter().zip(b).skip(2_000).take(a.len() - 4_000) {
        sound += power(x[0]) + power(x[1]);
        wrong += power(x[0] - y[0]) + power(x[1] - y[1]);
    }
    10.0 * f64::log10(sound / wrong)
}

fn round(target: &Target) -> Sound {
    let (file, sound) = (Path::new("music"), music());
    let mut p = Project::default();
    p.add_file(file, sound.len() as u64, 0);
    p.tags.title = "Prüfung".into();
    let sounds = Sounds::from([(file.into(), Arc::new(Sound::new(sound)))]);
    let name = format!("dawcast-{}-{:?}-{}-{}-{}.{}", std::process::id(), target.format, target.depth.bits(), target.kbps, target.rate, target.format.ending());
    let out: PathBuf = std::env::temp_dir().join(name);
    export(&p, &sounds, &out, target, |_| true).unwrap();
    let back = Sound::load(&out, 48_000);
    std::fs::remove_file(&out).unwrap();
    back.unwrap_or_else(|e| panic!("{target:?}: {e:#}"))
}

#[test]
fn lossless_formats_lose_nothing() {
    for format in Format::ALL.iter().filter(|f| !f.depths().is_empty()) {
        for depth in format.depths() {
            let back = round(&Target { depth: *depth, ..Target::new(*format) });
            let (like, least) = (likeness(&music(), &back.frames), if *depth == Depth::Int16 { 75.0 } else { 120.0 });
            println!("{format:?} {depth:?}: {} frames, {like:.1} dB", back.frames.len());
            assert_eq!(back.frames.len(), FRAMES, "{format:?} {depth:?}");
            assert!(like > least, "{format:?} {depth:?}: {like}");
        }
    }
}

#[test]
fn small_formats_keep_length_place_and_sound() {
    for format in Format::ALL.iter().filter(|f| f.depths().is_empty()) {
        for rate in format.rates() {
            let back = round(&Target { rate: *rate, ..Target::new(*format) });
            let frames = back.frames.len();
            if *format == Format::Aac {
                // A raw stream can't say how much its encoder added.
                assert!((FRAMES..FRAMES + 6_000).contains(&frames), "{frames}");
                continue;
            }
            let like = likeness(&music(), &back.frames);
            println!("{format:?} {rate}: {frames} frames, {like:.1} dB");
            assert!(frames.abs_diff(FRAMES) <= 2, "{format:?} {rate}: {frames}");
            assert!(like > 20.0, "{format:?} {rate}: {like}");
        }
    }
}

#[test]
fn other_rates_stay_in_place() {
    for rate in [44_100, 88_200, 96_000] {
        let back = round(&Target { rate, ..Target::new(Format::Wav) });
        let like = likeness(&music(), &back.frames);
        println!("{rate}: {} frames, {like:.1} dB", back.frames.len());
        assert!(back.frames.len().abs_diff(FRAMES) <= 2 && like > 80.0, "{rate}: {like}");
    }
}

#[test]
fn loudness_is_reached_without_distortion() {
    use ebur128::{EbuR128, Mode};
    let (file, sound) = (Path::new("music"), music());
    let mut p = Project::default();
    p.add_file(file, sound.len() as u64, 0);
    let sounds = Sounds::from([(file.into(), Arc::new(Sound::new(sound)))]);
    for (wanted, limited) in [(-23.0, false), (-16.0, false), (-5.0, true)] {
        let out = std::env::temp_dir().join(format!("dawcast-{}-loud{wanted}.wav", std::process::id()));
        let told = export(&p, &sounds, &out, &Target { loudness: Some(wanted), ..Target::new(Format::Wav) }, |_| true).unwrap().loudness.unwrap();
        let back = Sound::load(&out, 48_000).unwrap();
        std::fs::remove_file(&out).unwrap();
        let mut meter = EbuR128::new(2, 48_000, Mode::I | Mode::TRUE_PEAK).unwrap();
        meter.add_frames_f32(back.frames.as_flattened()).unwrap();
        let (is, peak) = (meter.loudness_global().unwrap(), 20.0 * meter.true_peak(0).unwrap().max(meter.true_peak(1).unwrap()).log10());
        println!("wanted {wanted}: {is:.2} LUFS, peak {peak:.2} dB, {told:?}");
        assert!((is - told.after).abs() < 0.05 && told.limited == limited && peak < -0.95);
        assert!(limited || (is - wanted).abs() < 0.05);
    }
}
