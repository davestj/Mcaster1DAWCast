//! Real plugins in real processes, using effects that come with macOS.
#![cfg(target_os = "macos")]

use std::time::{Duration, Instant};

use dawcast_core::{Moment, Strike};
use dawcast_host::{Format, Remote, Status, list, use_host};

const RATE: f64 = 48_000.0;

fn start(name: &str, state: &[u8]) -> Remote {
    use_host(env!("CARGO_BIN_EXE_dawcast-plugin-host"));
    let found = list(None).into_iter().find(|f| f.maker == "Apple" && f.name == name).unwrap();
    assert_eq!(found.format, Format::Au);
    Remote::start(found.format, &found.id, name, RATE, state).unwrap()
}

fn tone(hz: f64) -> Vec<f32> {
    (0..48_000).flat_map(|i| [(i as f64 * hz * std::f64::consts::TAU / RATE).sin() as f32 * 0.5; 2]).collect()
}

fn loudness(p: &Remote, hz: f64) -> f32 {
    p.prepare(RATE).unwrap();
    let mut s = tone(hz);
    for block in s.chunks_mut(1024) {
        assert!(p.process(block, Moment::default()));
    }
    s[48_000..].iter().fold(0.0, |m, v| m.max(v.abs()))
}

#[test]
fn filters_and_keeps_its_settings() {
    let p = start("AULowpass", &[]);
    assert!(loudness(&p, 200.0) > 0.45);
    let high = loudness(&p, 15_000.0);
    assert!(high < 0.2, "{high}");
    // The cutoff, parameter 0, is stored as a big-endian number: turn it all the way up.
    let mut state = p.state().unwrap();
    let cutoff = 6900f32.to_be_bytes();
    let at = state.windows(4).position(|w| w == cutoff).expect("the cutoff is in the settings");
    state[at..at + 4].copy_from_slice(&20_000f32.to_be_bytes());
    let q = start("AULowpass", &state);
    let open = loudness(&q, 15_000.0);
    assert!(open > high * 1.5, "{open} against {high}");
    assert_eq!(q.state().unwrap(), state);
}

#[test]
fn a_crash_is_survived() {
    let p = start("AUDelay", &[]);
    p.prepare(RATE).unwrap();
    let mut s = tone(500.0);
    assert!(p.process(&mut s[..1024], Moment::default()));
    assert!(std::process::Command::new("kill").args(["-ABRT", &p.process_id().to_string()]).status().unwrap().success());
    let before = s.clone();
    let begun = Instant::now();
    while p.process(&mut s[1024..2048], Moment::default()) {
        s = before.clone();
        assert!(begun.elapsed() < Duration::from_secs(5));
    }
    assert_eq!(s, before, "sound goes on as it was");
    assert_eq!(p.status(), Status::Failed("it stopped unexpectedly".into()));
    assert!(p.prepare(RATE).is_err() && p.state().is_err());
}

#[test]
fn an_instrument_plays_its_notes() {
    use_host(env!("CARGO_BIN_EXE_dawcast-plugin-host"));
    let found = list(None).into_iter().find(|f| f.id == "aumu:dls :appl").unwrap();
    assert!(found.instrument && list(None).iter().any(|f| !f.instrument));
    let p = Remote::start_instrument(found.format, &found.id, &found.name, RATE, &[]).unwrap();
    p.prepare(RATE).unwrap();
    let play = |notes: &[Strike]| {
        let mut s = vec![0.0; 48_000];
        for (i, block) in s.chunks_mut(1024).enumerate() {
            assert!(p.play(block, Moment::default(), if i == 0 { notes } else { &[] }), "{:?}", p.status());
        }
        s
    };
    let loud = |s: &[f32]| s.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    assert!(loud(&play(&[])) < 1e-4);
    let s = play(&[Strike { frame: 300, key: 69, velocity: 100 }]);
    assert!(loud(&s[..600]) < 1e-4 && loud(&s) > 0.01, "{} {}", loud(&s[..600]), loud(&s));
    let left: Vec<f32> = s[24_000..].iter().step_by(2).copied().collect();
    let ups = left.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
    assert!((100..=1000).contains(&ups), "{ups}");
    // A whole bend up is two semitones: from A to B.
    let strength = |s: &[f32], hz: f64| {
        let turn = |n: usize| std::f64::consts::TAU * hz * n as f64 / RATE;
        let sum = s.chunks(2).enumerate().fold((0.0, 0.0), |a, (n, f)| (a.0 + f[0] as f64 * turn(n).cos(), a.1 + f[0] as f64 * turn(n).sin()));
        sum.0.hypot(sum.1)
    };
    let (a, b) = (440.0, 440.0 * 2f64.powf(2.0 / 12.0));
    assert!(strength(&s, a) > 4.0 * strength(&s, b));
    p.prepare(RATE).unwrap();
    let bent = play(&[Strike::wheel(0, 1.0), Strike { frame: 300, key: 69, velocity: 100 }]);
    assert!(strength(&bent, b) > 4.0 * strength(&bent, a), "{} {}", strength(&bent, a), strength(&bent, b));
    p.prepare(RATE).unwrap();
    let straight = play(&[Strike { frame: 300, key: 69, velocity: 100 }]);
    assert!(strength(&straight, a) > 4.0 * strength(&straight, b), "the wheel goes back");
    // The key is still down; a new start must not carry it over.
    p.prepare(RATE).unwrap();
    let rest = play(&[]);
    assert!(loud(&rest) < 1e-3, "{:?}", rest.chunks(4800).map(loud).collect::<Vec<_>>());
    let wrong = Remote::start(found.format, &found.id, &found.name, RATE, &[]).unwrap();
    assert_eq!(wrong.prepare(RATE).unwrap_err().to_string(), "it isn't an effect");
}

#[test]
fn a_missing_plugin_is_reported() {
    use_host(env!("CARGO_BIN_EXE_dawcast-plugin-host"));
    let p = Remote::start(Format::Au, "aufx:none:none", "Gone", RATE, &[]).unwrap();
    assert_eq!(p.prepare(RATE).unwrap_err().to_string(), "it isn't installed");
}

#[test]
fn blocks_go_back_and_forth_quickly() {
    let p = start("AUPeakLimiter", &[]);
    p.prepare(RATE).unwrap();
    let mut s = tone(500.0);
    let mut times: Vec<_> = (0..2000)
        .map(|_| {
            let t = Instant::now();
            assert!(p.process(&mut s[..1024], Moment::default()));
            t.elapsed()
        })
        .collect();
    times.sort();
    eprintln!("round trip: median {:?}, 99% {:?}, worst {:?}", times[1000], times[1980], times[1999]);
    assert!(times[1000] < Duration::from_millis(1));
}

#[test]
fn knobs_can_be_turned_from_outside() {
    let p = start("AULowpass", &[]);
    let high = loudness(&p, 15_000.0);
    let all = p.parameters();
    let cutoff = all.iter().find(|q| q.name.to_lowercase().contains("cutoff")).unwrap_or_else(|| panic!("{all:?}"));
    assert!((0.0..1.0).contains(&cutoff.start));
    p.turn(&[(cutoff.id, 1.0), (999_999, 0.5)]);
    let open = loudness(&p, 15_000.0);
    assert!(open > high * 1.5, "{open} against {high}");
    p.turn(&[(cutoff.id, cutoff.start)]);
    assert!((loudness(&p, 15_000.0) - high).abs() < 0.01, "and back");
}
