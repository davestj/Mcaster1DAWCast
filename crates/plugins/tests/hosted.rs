// SPDX-License-Identifier: GPL-3.0-or-later
//! Every effect as a VST3 in a real process: it has to sound as it does inside the program, and keep its settings.
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};

use dawcast_core::Moment;
use dawcast_host::{Format, Remote, host_if_asked};
use mc1::About;

const RATE: f64 = 48_000.0;
const FRAMES: usize = 24_000;

/// A voice-like tone with noise, not the same on both sides.
fn sound() -> Vec<f32> {
    let mut seed = 7u32;
    (0..FRAMES).flat_map(|i| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let t = i as f32 / RATE as f32;
        let noise = (seed >> 8) as f32 / 16_777_216.0 - 0.5;
        let on = if (t * 4.0).fract() < 0.6 { 1.0 } else { 0.05 };
        let s = on * 0.25 * ((t * 1_382.0).sin() + (t * 5_530.0).sin() * 0.5 + noise * 0.2);
        [s, s * 0.7 + noise * 0.01]
    }).collect()
}

/// What the effect itself does.
fn direct(about: &About, values: &[f32]) -> Vec<f32> {
    let mut e = (about.new)(RATE as f32);
    e.set(values);
    e.reset();
    let mut s = sound();
    for block in s.chunks_mut(1024) { e.process(block) }
    s
}

fn hosted(p: &Remote) -> Vec<f32> {
    p.prepare(RATE).unwrap();
    let mut s = sound();
    for block in s.chunks_mut(1024) { assert!(p.process(block, Moment::default()), "{:?}", p.status()) }
    s
}

fn check(bundle: &Path, about: &About) {
    let id = format!("{}|{}", bundle.display(), mc1_plugins::class(about).iter().map(|w| format!("{w:08X}")).collect::<String>());
    let start = |state: &[u8]| Remote::start(Format::Vst3, &id, about.name, RATE, state).unwrap();
    let p = start(&[]);
    let normal = about.complete(&[]);
    assert_eq!(p.prepare(RATE).unwrap(), (about.new)(RATE as f32).latency(), "{}: its delay", about.id);
    let close = |a: &[f32], b: &[f32], what: &str| {
        let far = a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(far < 2e-3, "{}: {what} differs by {far}", about.id);
    };
    close(&hosted(&p), &direct(about, &normal), "the start");
    let all = p.parameters();
    assert!(about.params.iter().all(|q| all.iter().any(|a| a.name == q.name)), "{}: {all:?}", about.id);
    // Every knob a third further, from the host, with what it then is.
    let mut turned = normal.clone();
    let turns: Vec<(u32, f32)> = about.params.iter().enumerate().map(|(n, q)| {
        let to = (q.place(q.normal) + 0.3) % 1.0;
        turned[n] = q.value(to);
        (n as u32, to)
    }).collect();
    p.turn(&turns);
    hosted(&p);
    let q = start(&p.state().unwrap());
    close(&hosted(&q), &direct(about, &turned), "what was kept");
}

fn main() {
    host_if_asked();
    // Cargo builds only what Rust programs need before a test.
    let mut cargo = std::process::Command::new(env!("CARGO"));
    cargo.args(["build", "-q", "-p", "mc1-plugins", "--lib"]);
    if !cfg!(debug_assertions) { cargo.arg("--release"); }
    assert!(cargo.status().unwrap().success());
    let own = std::env::current_exe().unwrap();
    let file = format!("{}mc1_plugins{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
    let library: PathBuf = own.ancestors().map(|a| a.join(&file)).find(|f| f.exists()).unwrap();
    let platform = if cfg!(target_os = "macos") { "MacOS".into() } else { format!("{}-{}", std::env::consts::ARCH, if cfg!(windows) { "win" } else { "linux" }) };
    let to = Path::new(env!("CARGO_TARGET_TMPDIR")).join("hosted");
    let bundle = mc1_plugins::bundle::vst3(&library, &to, &platform).unwrap();
    let all: Vec<_> = mc1::all().collect();
    let failed: Vec<String> = std::thread::scope(|s| {
        let parts: Vec<_> = (0..4).map(|n| {
            let (all, bundle) = (&all, &bundle);
            s.spawn(move || all.iter().skip(n).step_by(4).filter(|a| std::panic::catch_unwind(|| check(bundle, a)).is_err()).map(|a| a.id.to_string()).collect::<Vec<_>>())
        }).collect();
        parts.into_iter().flat_map(|p| p.join().unwrap()).collect()
    });
    println!("{} of {} effects work as VST3", all.len() - failed.len(), all.len());
    assert!(failed.is_empty(), "{failed:?}");
}
