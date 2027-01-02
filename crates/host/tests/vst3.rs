//! Our own test effect (`examples/test_effect.rs`) in real processes.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use dawcast_core::{Meter, Moment, Strike};
use dawcast_host::{Format, Remote, Status, use_host};

const SYNTH: &str = "4D4D5445535445464645435400000003";

const RATE: f64 = 48_000.0;

/// Puts the effect into a bundle, as an installer would. Cargo builds examples before running tests.
fn bundle(test: &str) -> PathBuf {
    let host = Path::new(env!("CARGO_BIN_EXE_dawcast-plugin-host"));
    use_host(host);
    let own = std::env::current_exe().unwrap();
    let file = format!("{}test_effect{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
    let built = own.ancestors().chain(host.ancestors()).map(|a| a.join("examples").join(&file)).find(|f| f.exists());
    let built = built.unwrap_or_else(|| panic!("{file} wasn't built"));
    let bundle = Path::new(env!("CARGO_TARGET_TMPDIR")).join(test).join("Test effect.vst3");
    let (folder, name) = if cfg!(target_os = "macos") {
        ("MacOS".into(), "Test effect")
    } else if cfg!(windows) {
        ("x86_64-win".into(), "Test effect.vst3")
    } else {
        (format!("{}-linux", std::env::consts::ARCH), "Test effect.so")
    };
    let folder = bundle.join("Contents").join(folder);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::copy(built, folder.join(name)).unwrap();
    if cfg!(target_os = "macos") {
        let info = r#"<plist version="1.0"><dict><key>CFBundleExecutable</key><string>Test effect</string><key>CFBundlePackageType</key><string>BNDL</string></dict></plist>"#;
        std::fs::write(bundle.join("Contents/Info.plist"), info).unwrap();
    }
    bundle
}

fn start(bundle: &Path, state: &[u8]) -> Remote {
    Remote::start(Format::Vst3, bundle.to_str().unwrap(), "Test effect", RATE, state).unwrap()
}

/// What becomes of a steady 0.8.
fn level(p: &Remote) -> f32 {
    let mut s = vec![0.8; 2048];
    assert!(p.process(&mut s, Moment::default()), "{:?}", p.status());
    s[2047]
}

#[test]
fn changes_sound_and_keeps_its_settings() {
    let bundle = bundle("settings");
    let p = start(&bundle, &[]);
    assert_eq!(p.prepare(RATE).unwrap(), 32, "its delay is known");
    assert!((level(&p) - 0.4).abs() < 1e-6);
    let mut state = p.state().unwrap();
    let at = state.windows(8).position(|w| w == 0.5f64.to_le_bytes()).unwrap();
    state[at..at + 8].copy_from_slice(&0.125f64.to_le_bytes());
    let q = start(&bundle, &state);
    q.prepare(RATE).unwrap();
    assert!((level(&q) - 0.1).abs() < 1e-6);
    assert_eq!(q.state().unwrap(), state);
}

#[test]
fn it_is_told_tempo_and_beat() {
    let bundle = bundle("tempo"); // only once: Windows doesn't let go of a file that is in use
    let p = start(&bundle, &[]);
    p.prepare(RATE).unwrap();
    let mut state = p.state().unwrap();
    let at = state.windows(8).position(|w| w == 0.5f64.to_le_bytes()).unwrap();
    state[at..at + 8].copy_from_slice(&9.0f64.to_le_bytes());
    let p = start(&bundle, &state);
    p.prepare(RATE).unwrap();
    let m = Moment { playing: true, time: 1.0, tempo: 90.0, meter: Meter { beats: 6, unit: 8 }, quarters: 5.99, bar: 3.0 };
    let mut s = vec![0.0; 2048];
    assert!(p.process(&mut s, m));
    let told = |from: usize| (0..7).map(|i| s[(from + i) * 2]).collect::<Vec<_>>();
    let known = (512 + 1024 + 2048 + 8192 + 131_072 + 2) as f32;
    assert_eq!(told(0), [known, 90.0, 5.99, 3.0, 6.0, 8.0, 48_000.0]);
    // Its second block comes 512 frames later, in the next bar.
    let next = told(512);
    assert!((next[2] - 6.006).abs() < 1e-4 && next[3] == 6.0 && next[6] == 48_512.0, "{next:?}");
    assert!(p.process(&mut s, Moment { playing: false, ..m }));
    assert_eq!(s[0], known - 2.0);
}

#[test]
fn an_instrument_plays_its_notes() {
    let bundle = bundle("synth");
    let p = Remote::start_instrument(Format::Vst3, bundle.to_str().unwrap(), "Test synth", RATE, &[]).unwrap();
    p.prepare(RATE).unwrap();
    assert!(p.choices().is_empty(), "the effects of the file are not offered");
    let strike = |frame, key, velocity| Strike { frame, key, velocity };
    let mut s = vec![0.0; 2048];
    let notes = [strike(100, 60, 127), strike(600, 64, 127), strike(700, 60, 0)];
    assert!(p.play(&mut s, Moment::default(), &notes), "{:?}", p.status());
    // One quarter for each key that is down.
    let steps: Vec<(usize, f32)> = (1..1024).filter(|i| s[i * 2] != s[i * 2 - 2]).map(|i| (i, s[i * 2 + 1])).collect();
    assert_eq!(steps, [(100, 0.25), (600, 0.5), (700, 0.25)]);
    // The wheel, in the middle of a block and also in the second part of a long one.
    let mut s = vec![0.0; 2048];
    assert!(p.play(&mut s, Moment::default(), &[Strike::wheel(50, 0.5), Strike::wheel(900, -1.0)]));
    let at = |i: usize| s[i * 2];
    for (i, v) in [(49, 0.25), (50, 0.5), (899, 0.5), (900, -0.25)] {
        assert!((at(i) - v).abs() < 1e-3, "{i}: {}", at(i));
    }
    // The second key is let go before a new start, and the wheel goes back.
    p.prepare(RATE).unwrap();
    let mut s = vec![0.0; 1024];
    assert!(p.play(&mut s, Moment::default(), &[]));
    assert!(s.iter().all(|v| *v == 0.0));
    assert!(p.play(&mut s, Moment::default(), &[strike(0, 60, 127)]));
    assert!((s[600] - 0.25).abs() < 1e-3, "{}", s[600]);
    let q = Remote::start_instrument(Format::Vst3, &format!("{}|{SYNTH}", bundle.display()), "Test synth", RATE, &p.state().unwrap()).unwrap();
    q.prepare(RATE).unwrap();
}

/// Files that don't say what they hold are loaded for it, once.
#[test]
#[cfg(unix)]
fn silent_files_are_asked() {
    let bundle = bundle("asked");
    let home = bundle.parent().unwrap().join("home");
    let folder = home.join(if cfg!(target_os = "macos") { "Library/Audio/Plug-Ins/VST3" } else { ".vst3" });
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&folder).unwrap();
    let there = folder.join("Test effect.vst3");
    std::fs::rename(&bundle, &there).unwrap();
    let broken = folder.join("Broken.vst3/Contents");
    if cfg!(target_os = "macos") {
        std::fs::create_dir_all(broken).unwrap();
    }
    let memory = home.join("plugins.json");
    // The folders come from the environment, so this is asked of the test host rather than of this process.
    let ask = || {
        let begun = Instant::now();
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_dawcast-plugin-host")).arg("list").arg(&memory).env("HOME", &home).output().unwrap();
        let ours = |l: &&str| l.contains(home.to_str().unwrap());
        (String::from_utf8(out.stdout).unwrap().lines().filter(ours).map(|l| l.replace(there.to_str().unwrap(), "")).collect::<Vec<_>>(), begun.elapsed())
    };
    let (first, _) = ask();
    let want = ["Tests\tSecond effect\tfalse\t|4D4D5445535445464645435400000002", "Tests\tTest effect\tfalse\t|4D4D5445535445464645435400000001", &format!("Tests\tTest synth\ttrue\t|{SYNTH}")];
    let (named, rest): (Vec<_>, Vec<_>) = first.iter().partition(|l| l.starts_with("Tests"));
    assert_eq!(named, want);
    assert_eq!(rest.len(), cfg!(target_os = "macos") as usize, "a broken one doesn't stop the others: {rest:?}");
    assert!(std::fs::read_to_string(&memory).unwrap().contains("Test synth"));
    assert_eq!(ask().0, first);
}

#[test]
fn a_crash_is_survived() {
    let p = start(&bundle("crash"), &[]);
    p.prepare(RATE).unwrap();
    #[cfg(unix)]
    assert_eq!(unsafe { libc::kill(p.process_id() as i32, libc::SIGABRT) }, 0);
    #[cfg(windows)]
    assert!(std::process::Command::new("taskkill").args(["/F", "/PID", &p.process_id().to_string()]).status().unwrap().success());
    let begun = Instant::now();
    let mut s = vec![0.8; 512];
    while p.process(&mut s, Moment::default()) {
        s.fill(0.8);
        assert!(begun.elapsed() < Duration::from_secs(5));
    }
    assert!(s.iter().all(|v| *v == 0.8), "sound goes on as it was");
    assert_eq!(p.status(), Status::Failed("it stopped unexpectedly".into()));
}

#[test]
fn a_missing_file_is_reported() {
    let p = start(&bundle("missing").with_file_name("Gone.vst3"), &[]);
    assert!(p.prepare(RATE).is_err());
    assert!(matches!(p.status(), Status::Failed(_)));
}

/// The window's knob is turned by a timer, after an event came through: both are the host's to deliver.
#[test]
#[cfg(not(target_os = "macos"))]
fn its_window_opens_works_and_grows() {
    if cfg!(target_os = "linux") && std::env::var_os("DISPLAY").is_none() {
        eprintln!("skipped: no display");
        return;
    }
    let bundle = bundle("window");
    let p = start(&bundle, &[]);
    p.prepare(RATE).unwrap();
    let until = |what: &str, done: &dyn Fn() -> bool| {
        let begun = Instant::now();
        while !done() {
            assert!(begun.elapsed() < Duration::from_secs(10), "waiting for {what}: {:?} {:?}", p.status(), p.complaint());
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    for round in 1..=2 {
        p.show();
        until("the window", &|| p.window_open());
        // No sound is playing, and yet the change must be in the settings.
        if round == 1 {
            until("the knob", &|| p.edited().is_some());
            let state = p.state().unwrap();
            let q = start(&bundle, &state);
            q.prepare(RATE).unwrap();
            assert!((level(&q) - 0.2).abs() < 1e-6, "saved while stopped");
        }
        assert!((level(&p) - 0.2).abs() < 1e-6);
        std::thread::sleep(Duration::from_millis(300));
        let file = bundle.with_file_name("window.png");
        assert!(p.picture(&file).unwrap());
        let png = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(file).unwrap()));
        let mut png = png.read_info().unwrap();
        let mut pixels = vec![0; png.output_buffer_size().unwrap()];
        let info = png.next_frame(&mut pixels).unwrap();
        assert_eq!((info.width, info.height), (500, 300));
        let middle = (150 * 500 + 250) * 3;
        assert_eq!(pixels[middle..middle + 3], [0x0e, 0xa5, 0xe9], "the plugin's own picture is in it");
        p.hide();
        until("closing", &|| !p.window_open());
    }
}

#[test]
fn a_file_may_have_several_effects() {
    let bundle = bundle("several");
    let p = start(&bundle, &[]);
    p.prepare(RATE).unwrap();
    let choices = p.choices();
    assert_eq!(choices.iter().map(|c| &*c.1).collect::<Vec<_>>(), ["Test effect", "Second effect"]);
    for ((id, name), expected) in choices.iter().zip([0.4, 0.2]) {
        let q = Remote::start(Format::Vst3, id, name, RATE, &[]).unwrap();
        q.prepare(RATE).unwrap();
        assert!((level(&q) - expected).abs() < 1e-6, "{name}");
    }
    let gone = Remote::start(Format::Vst3, &format!("{}|{:032X}", bundle.display(), 7), "Gone", RATE, &[]).unwrap();
    assert!(gone.prepare(RATE).unwrap_err().to_string().contains("no longer has"));
}

#[test]
#[cfg(target_os = "linux")]
fn a_wrongly_named_folder_is_no_obstacle() {
    let bundle = bundle("misnamed");
    let folder = bundle.join("Contents").join(format!("{}-linux", std::env::consts::ARCH));
    let wrong = folder.with_file_name("other-linux");
    let _ = std::fs::remove_dir_all(&wrong);
    std::fs::rename(folder, wrong).unwrap();
    start(&bundle, &[]).prepare(RATE).unwrap();
}

#[test]
fn its_knobs_can_be_turned_from_outside() {
    let p = start(&bundle("knobs"), &[]);
    p.prepare(RATE).unwrap();
    let all = p.parameters();
    assert_eq!(all.iter().map(|q| (q.id, q.name.as_str(), q.start)).collect::<Vec<_>>(), [(5, "Gain", 0.5)]);
    p.turn(&[(5, 0.25)]);
    assert!((level(&p) - 0.2).abs() < 1e-6, "with the very next sound");
    p.turn(&[(5, 0.75)]);
    assert!((level(&p) - 0.6).abs() < 1e-6);
    assert!((level(&p) - 0.6).abs() < 1e-6, "and it stays there");
}
