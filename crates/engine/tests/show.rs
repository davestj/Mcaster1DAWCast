// SPDX-License-Identifier: GPL-3.0-or-later
//! A podcast as a whole: music steps back for everyone who talks, and chapters are in the file.

use std::path::Path;
use std::sync::Arc;

use dawcast_core::{PluginFormat, Project, Role};
use dawcast_engine::{BLOCK, Desk, Format, Live, Plays, Rack, Sound, Sounds, Target, check, export, mix};

const RATE: usize = 48_000;

fn tone(hz: f32, loud: f32, seconds: usize, on: impl Fn(usize) -> bool) -> Arc<Sound> {
    let one = |i: usize| if on(i / RATE) { (i as f32 / RATE as f32 * hz * std::f32::consts::TAU).sin() * loud } else { 0.0 };
    Arc::new(Sound::new((0..seconds * RATE).map(|i| [one(i); 2]).collect()))
}

fn loud(sound: &[f32], from: usize, to: usize) -> f32 {
    let part = &sound[from * RATE * 2..to * RATE * 2];
    20.0 * (part.iter().map(|s| s * s).sum::<f32>() / part.len() as f32).sqrt().max(1e-6).log10()
}

/// Host talks from 4 to 8 seconds, the guest from 14 to 18, music plays all the time.
#[test]
fn music_steps_back_for_host_and_guest() {
    let (mut p, mut sounds) = (Project::default(), Sounds::new());
    let bus = p.add_bus();
    for (name, role, sound) in [
        ("host", Role::Host, tone(300.0, 0.3, 24, |s| (4..8).contains(&s))),
        ("guest", Role::Guest, tone(500.0, 0.3, 24, |s| (14..18).contains(&s))),
        ("music", Role::Music, tone(1_000.0, 0.3, 24, |_| true)),
    ] {
        let t = p.add_track(name, role);
        p.add_take(t, Path::new(name), 24 * RATE as u64, 0, 0);
        sounds.insert(Path::new(name).into(), sound);
        if role.talks() {
            let n = p.tracks.len() - 1;
            // Only the music is to be heard here.
            (p.tracks[n].output, p.tracks[n].gain) = (Some(bus), -60.0);
        } else {
            let i = p.add_plugin(t, PluginFormat::Mc1, "mc1.podcast.stinger", "MC1 Stinger Bed").unwrap();
            p.inserts_mut().filter(|x| x.id == i).for_each(|x| x.key = Some(bus));
        }
    }
    let mut out = vec![0.0; 24 * RATE * 2];
    mix(&p, &sounds, 0, &mut out).unwrap();
    let (alone, host, between, guest) = (loud(&out, 2, 4), loud(&out, 6, 8), loud(&out, 11, 13), loud(&out, 16, 18));
    println!("alone {alone:.1}, host {host:.1}, between {between:.1}, guest {guest:.1} dB");
    assert!(alone - host > 8.0 && alone - guest > 8.0, "down for both");
    assert!((alone - between).abs() < 1.5, "and back in between");
    p.remove_bus(bus);
    assert!(p.inserts().all(|i| i.key.is_none()));
}

#[test]
fn chapters_notes_and_loudness_are_in_the_file() {
    let (mut p, mut sounds) = (Project::default(), Sounds::new());
    p.add_file(Path::new("all"), 20 * RATE as u64, 0);
    sounds.insert(Path::new("all").into(), tone(440.0, 0.05, 20, |_| true));
    (p.tags.title, p.notes) = ("Folge 1".into(), "Worüber wir reden".into());
    for (at, title) in [(0, "Anfang"), (7 * RATE + 24_000, "Gäste"), (15 * RATE, "Schluss")] { assert!(p.add_chapter(at as u64, title)) }
    let (before, _) = check(&p, &sounds, |_| true).unwrap();
    assert!(before.is_some_and(|l| l < -20.0));
    let folder = std::env::temp_dir().join(format!("dawcast-show-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let probe = std::process::Command::new("ffprobe").arg("-version").output().is_ok_and(|o| o.status.success());
    for f in [Format::Mp3, Format::M4a, Format::Opus, Format::Vorbis, Format::Flac] {
        let file = folder.join(format!("{f:?}.{}", f.ending()));
        let l = export(&p, &sounds, &file, &Target { loudness: Some(-16.0), ..Target::new(f) }, |_| true).unwrap().loudness.unwrap();
        assert!((l.after + 16.0).abs() < 0.2, "{f:?}: {l:?}");
        assert_eq!(Sound::load(&file, 48_000).unwrap().frames.len(), 20 * RATE, "{f:?} still plays from end to end");
        let bytes = std::fs::read(&file).unwrap();
        let has = |text: &[u8]| bytes.windows(text.len()).any(|w| w == text);
        let wide: Vec<u8> = "Gäste".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(has("Gäste".as_bytes()) || has(&wide), "{f:?} has no chapters");
        if probe {
            let out = std::process::Command::new("ffprobe").args(["-v", "error", "-show_chapters", "-show_entries", "format_tags:stream_tags", "-of", "json"]).arg(&file).output().unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            println!("{f:?}: {}", text.split_whitespace().collect::<Vec<_>>().join(" "));
            assert!(out.stderr.is_empty(), "{f:?}: {}", String::from_utf8_lossy(&out.stderr));
            for wanted in ["\"start_time\": \"0.000000\"", "\"start_time\": \"7.500000\"", "\"start_time\": \"15.000000\"", "Anfang", "Gäste", "Schluss", "Folge 1", "Worüber wir reden"] {
                assert!(text.contains(wanted), "{f:?} without {wanted}");
            }
        }
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

/// A voice that comes in live sounds exactly like one from a file, also to the music that steps back for it.
#[test]
fn live_voices_are_mixed_like_recorded_ones() {
    let (mut p, mut sounds) = (Project::default(), Sounds::new());
    let bus = p.add_bus();
    let (host, music) = (p.add_track("host", Role::Host), p.add_track("music", Role::Music));
    p.tracks[0].output = Some(bus);
    p.add_plugin(host, PluginFormat::Mc1, "mc1.podcast.plosive", "Plosive").unwrap();
    p.add_plugin(host, PluginFormat::Mc1, "mc1.podcast.mouth_click", "Click").unwrap();
    p.add_plugin(music, PluginFormat::Mc1, "mc1.dynamics.limiter", "Limiter").unwrap();
    let i = p.add_plugin(music, PluginFormat::Mc1, "mc1.podcast.stinger", "Stinger").unwrap();
    p.inserts_mut().filter(|x| x.id == i).for_each(|x| x.key = Some(bus));
    let voice = tone(300.0, 0.3, 6, |s| (2..4).contains(&s));
    p.add_take(music, Path::new("music"), 6 * RATE as u64, 0, 0);
    sounds.insert(Path::new("music").into(), tone(1_000.0, 0.3, 6, |_| true));
    let mut live = vec![0.0; 6 * RATE / BLOCK * BLOCK * 2];
    let mut desk = Desk::new(&p, &Rack::new()).unwrap();
    for (n, out) in live.chunks_mut(BLOCK * 2).enumerate() {
        let now = voice.frames[n * BLOCK..(n + 1) * BLOCK].as_flattened().to_vec();
        desk.run_live(&p, &sounds, (n * BLOCK) as u64, &[(host, now)].into(), out).unwrap();
    }
    p.add_take(host, Path::new("voice"), 6 * RATE as u64, 0, 0);
    sounds.insert(Path::new("voice").into(), voice);
    let (mut file, mut desk) = (vec![0.0; live.len()], Desk::new(&p, &Rack::new()).unwrap());
    for (n, out) in file.chunks_mut(BLOCK * 2).enumerate() { desk.run(&p, &sounds, (n * BLOCK) as u64, out).unwrap() }
    let worst = live.iter().zip(&file).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(loud(&live, 3, 4) > -40.0 && worst < 1e-5, "{worst}");
}

/// Goes on in real time without a microphone, and plays the tracks only while they play here.
#[test]
fn a_live_show_follows_the_tracks() {
    use std::sync::Mutex;
    use std::time::Duration;
    let (mut p, mut sounds) = (Project::default(), Sounds::new());
    p.add_file(Path::new("all"), 20 * RATE as u64, 0);
    sounds.insert(Path::new("all").into(), tone(1_000.0, 0.3, 20, |s| s >= 10));
    let got = Arc::new(Mutex::new(Vec::<f32>::new()));
    let to = got.clone();
    let live = Live::start(&p, &sounds, move |s| to.lock().unwrap().extend(s)).unwrap();
    std::thread::sleep(Duration::from_millis(700));
    let still = std::mem::take(&mut *got.lock().unwrap());
    assert!((0.4..0.9).contains(&(still.len() as f64 / 2.0 / RATE as f64)) && still.iter().all(|s| *s == 0.0));
    let now = (dawcast_engine::clock_nanos() as f64 / 1e9 * RATE as f64) as i64;
    live.follow(Some(Plays { zero: 12 * RATE as i64 - now, from: 0 }));
    std::thread::sleep(Duration::from_millis(700));
    assert!((0.2..0.35).contains(&live.peak()));
    live.follow(None);
    std::thread::sleep(Duration::from_millis(200));
    got.lock().unwrap().clear();
    std::thread::sleep(Duration::from_millis(200));
    assert!(got.lock().unwrap().iter().all(|s| s.abs() < 1e-4) && live.problem().is_none());
}
