// SPDX-License-Identifier: GPL-3.0-or-later
//! The window, used the way a person does: with a pointer, a keyboard and what is written on it.

use std::path::PathBuf;
use std::sync::Arc;

use dawcast_core::{Clip, MASTER, PluginFormat, Project};
use dawcast_engine::{Sound, Sounds};
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Role, Vec2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use crate::Options;
use crate::app::App;

/// The smallest window everything has to fit in, at the size everything is drawn.
const SCREEN: Vec2 = vec2(1147.0 / crate::brand::SCALE, 667.0 / crate::brand::SCALE);
const SECONDS: u64 = 10;
const LENGTH: u64 = SECONDS * 48_000;

/// Two tracks with ten seconds each, which fill the timeline.
fn window() -> Harness<'static, App> {
    let (mut p, mut sounds) = (Project::default(), Sounds::new());
    for name in ["one.wav", "two.wav"] {
        let file = PathBuf::from(name);
        p.add_file(&file, LENGTH, 0);
        sounds.insert(file.as_path().into(), Arc::new(Sound::new(vec![[0.25, -0.25]; LENGTH as usize])));
    }
    let app = App::new(Options::default(), p, sounds);
    let mut h = Harness::builder().with_size(SCREEN).with_step_dt(1.0 / 60.0).build_ui_state(|ui, app: &mut App| app.show(ui), app);
    h.run_steps(3);
    h
}

fn clip(h: &Harness<'_, App>, track: usize) -> Clip {
    h.state().project.tracks[track].clips[0].clone()
}

fn pointer(h: &mut Harness<'_, App>, at: Pos2, pressed: bool) {
    h.event(Event::PointerMoved(at));
    h.step();
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    h.step();
}

fn drag(h: &mut Harness<'_, App>, from: Pos2, to: Pos2) {
    pointer(h, from, true);
    // On the way there, as a hand does it.
    for i in 1..=8 {
        h.event(Event::PointerMoved(from + (to - from) * (i as f32 / 8.0)));
        h.step();
    }
    pointer(h, to, false);
    h.run_steps(2);
}

fn click(h: &mut Harness<'_, App>, at: Pos2) {
    pointer(h, at, true);
    pointer(h, at, false);
    h.run_steps(2);
}

fn click_on(h: &mut Harness<'_, App>, name: &str) {
    let at = place(h, name).center();
    click(h, at);
}

/// What is written below a knob has the same name.
fn turn(h: &mut Harness<'_, App>, name: &str, up: f32) {
    let k = h.get_by_role_and_label(Role::Slider, name).rect().center();
    drag(h, k, k - vec2(0.0, up));
}

fn press(h: &mut Harness<'_, App>, modifiers: Modifiers, key: Key) {
    h.key_press_modifiers(modifiers, key);
    h.run_steps(3);
}

fn place(h: &Harness<'_, App>, name: &str) -> Rect {
    h.get_by_label(name).rect()
}

/// Close to what was asked for: a pixel is about 500 frames here.
fn near(is: u64, wanted: u64) -> bool {
    is.abs_diff(wanted) < 1_500
}

#[test]
fn edges_cut_and_bring_back() {
    let mut h = window();
    let all = place(&h, "Clip one.wav");
    let at = |part: f32| pos2(all.left() + all.width() * part, all.center().y + 10.0);
    drag(&mut h, at(0.0), at(0.25));
    let c = clip(&h, 0);
    assert!(near(c.start, LENGTH / 4) && c.start == c.offset && c.end() == LENGTH, "{c:?}");
    drag(&mut h, at(1.0), at(0.75));
    let c = clip(&h, 0);
    assert!(near(c.end(), LENGTH * 3 / 4), "{c:?}");
    drag(&mut h, at(0.25), at(-0.1));
    assert_eq!((clip(&h, 0).start, clip(&h, 0).offset), (0, 0), "no further than the file");
    press(&mut h, Modifiers::COMMAND, Key::Z);
    press(&mut h, Modifiers::COMMAND, Key::Z);
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(clip(&h, 0).length, LENGTH, "each drag is one step of undo");
    assert!(!h.state().history.can().0);
    assert_eq!(clip(&h, 1).length, LENGTH, "the other track stays as it was");
}

#[test]
fn dots_fade() {
    let mut h = window();
    let (i, o, all) = (place(&h, "Fade in of one.wav"), place(&h, "Fade out of one.wav"), place(&h, "Clip one.wav"));
    drag(&mut h, i.center(), pos2(all.left() + all.width() * 0.2, i.center().y));
    drag(&mut h, o.center(), pos2(all.left() + all.width() * 0.6, o.center().y));
    let c = clip(&h, 0);
    assert!(near(c.fade_in, LENGTH / 5) && near(c.fade_out, LENGTH * 2 / 5), "{c:?}");
    assert_eq!((c.start, c.length), (0, LENGTH), "fading moves nothing");
}

#[test]
fn clips_move() {
    let mut h = window();
    let all = place(&h, "Clip two.wav");
    let from = all.center() + vec2(0.0, 12.0);
    drag(&mut h, from, from + vec2(all.width() * 0.1, 0.0));
    let c = clip(&h, 1);
    assert!(near(c.start, LENGTH / 10) && c.length == LENGTH && c.offset == 0, "{c:?}");
    drag(&mut h, from, from - vec2(all.width() * 0.5, 0.0));
    assert_eq!(clip(&h, 1).start, 0, "nothing is before the start");
}

#[test]
fn ruler_split_delete_undo() {
    let mut h = window();
    let all = place(&h, "Clip one.wav");
    // Above both clips, so both are cut.
    click(&mut h, pos2(all.center().x, all.top() - 18.0));
    assert!(near(h.state().playhead(), LENGTH / 2), "{}", h.state().playhead());
    press(&mut h, Modifiers::NONE, Key::S);
    assert!(h.state().project.tracks.iter().all(|t| t.clips.len() == 2 && t.clips[0].end() == t.clips[1].start));
    click(&mut h, all.left_center() + vec2(60.0, 12.0));
    press(&mut h, Modifiers::NONE, Key::Delete);
    assert_eq!(h.state().project.tracks[0].clips.len(), 1);
    press(&mut h, Modifiers::COMMAND, Key::Z);
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert!(h.state().project.tracks.iter().all(|t| t.clips.len() == 1));
    press(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    assert_eq!(h.state().project.tracks[0].clips.len(), 2, "done again");
}

#[test]
fn knobs_and_buttons() {
    let mut h = window();
    let k = place(&h, "Master volume").center();
    drag(&mut h, k, k + vec2(0.0, 30.0));
    let quiet = h.state().project.master_gain;
    assert!((-20.0..-8.0).contains(&quiet), "{quiet}");
    click(&mut h, k);
    click(&mut h, k);
    assert_eq!(h.state().project.master_gain, 0.0, "two clicks bring it back");
    click_on(&mut h, "Mute one");
    assert!(h.state().project.tracks[0].mute && !h.state().project.tracks[1].mute);
    click_on(&mut h, "Solo two");
    assert!(h.state().project.tracks[1].solo);
    click_on(&mut h, "Undo");
    assert!(!h.state().project.tracks[1].solo);
}

#[test]
fn a_warning_moves_nothing() {
    let mut h = window();
    let before = place(&h, "Input");
    h.state_mut().clipped = true;
    h.run_steps(2);
    assert!(h.query_by_label("CLIP").is_some());
    assert_eq!(place(&h, "Input"), before);
}

#[test]
fn export_window_takes_tags() {
    let mut h = window();
    click_on(&mut h, "Export");
    let title = h.get_by_role_and_label(Role::TextInput, "Title").rect().center();
    click(&mut h, title);
    h.event(Event::Text("Split me, S".into()));
    h.run_steps(2);
    let p = &h.state().project;
    assert_eq!(p.tags.title, "Split me, S");
    assert!(p.tracks.iter().all(|t| t.clips.len() == 1), "keys typed into a field do nothing else");
}

fn frames(h: &Harness<'_, App>) -> Vec<[f32; 2]> {
    let c = clip(h, 0);
    h.state().sounds[&c.source].frames[c.offset as usize..c.end() as usize - c.start as usize + c.offset as usize].to_vec()
}

/// The first track in the wave editor, and a function for places on it.
fn editor() -> (Harness<'static, App>, impl Fn(f32) -> Pos2) {
    let mut h = window();
    let at = place(&h, "Clip one.wav").center() + vec2(0.0, 12.0);
    for pressed in [true, false, true, false] {
        h.event(Event::PointerMoved(at));
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(3);
    let all = place(&h, "Sound wave");
    (h, move |part: f32| pos2(all.left() + 10.0 + (all.width() - 20.0) * part, all.top() + all.height() * 0.3))
}

fn chosen(h: &Harness<'_, App>) -> Option<(u64, u64)> {
    h.state().wave.as_ref().unwrap().chosen
}

#[test]
fn wave_select_delete_undo() {
    let (mut h, at) = editor();
    drag(&mut h, at(0.5), at(0.2));
    let (a, b) = chosen(&h).unwrap();
    assert!(near(a, LENGTH / 5) && near(b, LENGTH / 2), "{a} {b}");
    drag(&mut h, at(0.2), at(0.3));
    assert!(near(chosen(&h).unwrap().0, LENGTH * 3 / 10) && chosen(&h).unwrap().1 == b, "an edge can be moved alone");
    let (a, b) = chosen(&h).unwrap();
    press(&mut h, Modifiers::NONE, Key::Delete);
    assert_eq!(clip(&h, 0).length, LENGTH - (b - a));
    assert_eq!(frames(&h).len() as u64, LENGTH - (b - a));
    assert_eq!((h.state().playhead(), chosen(&h)), (a, None), "the playhead is at the cut");
    assert_eq!(clip(&h, 1).length, LENGTH, "the other track stays as it was");
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!((clip(&h, 0).length, frames(&h).len() as u64), (LENGTH, LENGTH));
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert!(h.state().wave.is_none() && h.query_by_label("Clip one.wav").is_some(), "Escape goes back to the tracks");
}

#[test]
fn wave_copy_cut_paste() {
    let (mut h, at) = editor();
    drag(&mut h, at(0.0), at(0.1));
    click_on(&mut h, "Silence");
    h.event(Event::Copy);
    h.run_steps(2);
    let n = chosen(&h).unwrap().1;
    assert!(near(n, LENGTH / 10));
    click(&mut h, at(0.5));
    let place = h.state().playhead();
    assert!(near(place, LENGTH / 2) && chosen(&h).is_none());
    h.event(Event::Paste(String::new()));
    h.run_steps(2);
    let all = frames(&h);
    assert_eq!((all.len() as u64, chosen(&h)), (LENGTH + n, Some((place, place + n))));
    let quiet = |f: u64| all[f as usize] == [0.0; 2];
    assert!(!quiet(place - 1) && quiet(place) && quiet(place + n - 1) && !quiet(place + n));
    // In place of everything.
    press(&mut h, Modifiers::COMMAND, Key::A);
    click_on(&mut h, "Paste");
    assert_eq!(frames(&h), vec![[0.0; 2]; n as usize]);
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(frames(&h), all, "one step of undo");
    h.event(Event::Cut);
    h.run_steps(2);
    assert_eq!(frames(&h).len() as u64, LENGTH, "the selection is still there, and is cut");
    press(&mut h, Modifiers::COMMAND, Key::Z);
    press(&mut h, Modifiers::NONE, Key::Escape);
    h.event(Event::Cut);
    h.run_steps(2);
    assert_eq!(clip(&h, 0).length, LENGTH + n, "without a selection, nothing is cut");
}

#[test]
fn wave_tools() {
    let (mut h, at) = editor();
    click_on(&mut h, "Normalize");
    let peak = frames(&h).iter().flatten().fold(0.0f32, |p, s| p.max(s.abs()));
    assert!((20.0 * peak.log10() + 1.0).abs() < 0.01, "{peak}");
    drag(&mut h, at(0.25), at(0.75));
    let (a, b) = chosen(&h).unwrap();
    for name in ["-3 dB", "+3 dB", "Reverse", "Fade in", "Fade out", "Center"] {
        let (before, edits) = (frames(&h), clip(&h, 0).source.edits.len());
        click_on(&mut h, name);
        let now = frames(&h);
        assert_eq!(clip(&h, 0).source.edits.len(), edits + 1, "{name}");
        assert_eq!((&now[..a as usize], &now[b as usize..]), (&before[..a as usize], &before[b as usize..]), "{name} stays inside the selection");
    }
    click_on(&mut h, "Measure");
    for _ in 0..300 {
        if h.query_by_label_contains("true peak").is_some() { break }
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.step();
    }
    assert!(h.query_by_label_contains("true peak").is_some());
    click_on(&mut h, "Keep only");
    let c = clip(&h, 0);
    assert_eq!((c.start, c.length), (a, b - a), "it stays where it was");
    click_on(&mut h, "Tracks");
    assert!(h.state().wave.is_none());
}

#[test]
fn spectrum_selects_frequencies() {
    let (mut h, _) = editor();
    click_on(&mut h, "Spectrum");
    for _ in 0..200 {
        if h.state().spectrum.ready() { break }
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.step();
    }
    assert!(h.state().spectrum.ready(), "the picture arrives");
    let all = place(&h, "Sound wave");
    let at = |x: f32, y: f32| all.min + all.size() * vec2(x, y);
    drag(&mut h, at(0.3, 0.2), at(0.6, 0.5));
    let (low, high) = h.state().wave.as_ref().unwrap().band.unwrap();
    // Half the height is the middle of 40 and 24000 in octaves.
    assert!((900.0..1_100.0).contains(&low) && (6_000.0..7_500.0).contains(&high), "{low} {high}");
    let (a, b) = chosen(&h).unwrap();
    press(&mut h, Modifiers::NONE, Key::Delete);
    assert_eq!(clip(&h, 0).length, LENGTH, "a box can't be cut out");
    let before = frames(&h);
    click_on(&mut h, "Silence");
    let c = clip(&h, 0);
    assert!(matches!(c.source.edits[..], [dawcast_core::Edit { change: dawcast_core::Change::Band { gain: i32::MIN, .. }, .. }]), "{:?}", c.source.edits);
    let now = frames(&h);
    assert_eq!((&now[..a as usize], &now[b as usize..]), (&before[..a as usize], &before[b as usize..]));
    drag(&mut h, at(0.2, 0.5), at(0.4, 0.505));
    assert!(chosen(&h).is_some() && h.state().wave.as_ref().unwrap().band.is_none(), "a flat drag takes all frequencies");
}

#[test]
fn marks_and_regions() {
    let (mut h, at) = editor();
    click(&mut h, at(0.5));
    press(&mut h, Modifiers::NONE, Key::M);
    drag(&mut h, at(0.1), at(0.2));
    click_on(&mut h, "Mark");
    let marks = clip(&h, 0).marks;
    assert!(marks.len() == 2 && marks[0].length == 0 && near(marks[0].at, LENGTH / 2) && near(marks[1].length, LENGTH / 10), "{marks:?}");
    let name = h.get_by_role_and_label(Role::TextInput, "Name of the mark").rect().center();
    click(&mut h, name);
    h.event(Event::Text("!".into()));
    h.run_steps(2);
    h.event(Event::Text("?".into()));
    h.run_steps(2);
    let typed = clip(&h, 0).marks[1].name.clone();
    assert!(typed.contains("!?") && typed.contains("Region 1"), "{typed}");
    click(&mut h, at(0.8));
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(clip(&h, 0).marks[1].name, "Region 1", "typing is one step of undo");
    click_on(&mut h, "Region: Region 1");
    assert_eq!(chosen(&h), Some((marks[1].at, marks[1].at + marks[1].length)));
    press(&mut h, Modifiers::NONE, Key::Delete);
    let left = clip(&h, 0).marks;
    assert!(left.len() == 1 && left[0].at == marks[0].at - marks[1].length, "{left:?}");
    click_on(&mut h, "Mark: Mark 1");
    assert_eq!(h.state().playhead(), left[0].at);
    click_on(&mut h, "Remove");
    assert!(clip(&h, 0).marks.is_empty());
}

#[test]
fn regions_become_files() {
    let (mut h, at) = editor();
    for (a, b) in [(0.1, 0.2), (0.4, 0.6)] {
        drag(&mut h, at(a), at(b));
        press(&mut h, Modifiers::NONE, Key::M);
    }
    click_on(&mut h, "Export regions");
    let folder = std::env::temp_dir().join(format!("dawcast-regions-{}", std::process::id()));
    h.state_mut().batch.as_mut().unwrap().folder = Some(folder.clone());
    h.run_steps(2);
    let normalize = h.get_by_role_and_label(Role::CheckBox, "Normalize").rect().center();
    click(&mut h, normalize);
    click_on(&mut h, "Make files");
    for _ in 0..500 {
        if !h.state().exports() { break }
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.step();
    }
    let marks = clip(&h, 0).marks;
    for m in &marks {
        let s = Sound::load(&folder.join(format!("{}.wav", m.name)), 48_000).unwrap();
        assert_eq!(s.frames.len() as u64, m.length);
    }
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(marks.len() == 2 && h.query_by_label("2 files were made.").is_some());
}

#[test]
fn batch_window_fits() {
    let mut h = window();
    h.set_size(vec2(1040.0, 560.0) / crate::brand::SCALE);
    h.run_steps(3);
    click_on(&mut h, "Export");
    click_on(&mut h, "Many files at once");
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(1040.0, 560.0) / crate::brand::SCALE);
    for name in ["Choose files", "Choose folder", "Cut silence off both ends", "Through the mastering plugins", "Make files"] {
        assert!(screen.contains_rect(place(&h, name)), "{name}");
    }
    assert!(h.query_by_role_and_label(Role::TextInput, "Title").is_none(), "one window at a time");
}

/// No two things that can be clicked are on top of each other, and nothing is cut off by the window.
#[test]
fn nothing_overlaps() {
    let mut h = window();
    let small = vec2(1040.0, 560.0) / crate::brand::SCALE;
    let bus = h.state_mut().project.add_bus();
    let track = h.state().project.tracks[0].id;
    for strip in [track, track, bus] {
        h.state_mut().project.add_plugin(strip, PluginFormat::Mc1, "mc1.eq.parametric10", "MC1 10-Band Parametric EQ");
    }
    for (size, asking, wave, mixer) in [(SCREEN, false, false, false), (small, false, false, false), (SCREEN, false, false, true), (small, false, false, true), (small, false, true, false), (SCREEN, false, true, false), (SCREEN, true, false, false)] {
        h.set_size(size);
        h.state_mut().mixer.open = mixer;
        match (wave, h.state().wave.is_some()) {
            (true, false) => h.state_mut().edit_chosen(),
            (false, true) => h.state_mut().close_wave(),
            _ => {}
        }
        h.run_steps(3);
        if wave {
            // With everything that can appear at the top.
            let w = h.state_mut().wave.as_mut().unwrap();
            (w.spectral, w.chosen, w.band) = (true, Some((100_000, 200_000)), Some((12_000.0, 20_000.0)));
            h.state_mut().use_tool(crate::wave::Tool::Mark);
            h.run_steps(3);
        }
        if asking {
            click_on(&mut h, "Export");
        }
        let screen = Rect::from_min_size(Pos2::ZERO, size);
        let roles = [Role::Button, Role::ComboBox, Role::TextInput, Role::Slider, Role::RadioButton];
        let all: Vec<(String, Rect)> = h.root().children_recursive().map(|n| n.accesskit_node()).filter(|n| roles.contains(&n.role())).filter_map(|n| {
            let b = n.bounding_box()?;
            let r = Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32));
            Some((n.label().or_else(|| n.value()).unwrap_or_default(), r))
        }).collect();
        assert!(all.len() > 15, "only {} controls were found", all.len());
        // An open window may cover the timeline, so then only its own controls count.
        let window = h.query_by_role_and_label(Role::TextInput, "Title").map(|t| t.rect().expand2(vec2(150.0, 400.0)));
        let all: Vec<_> = all.into_iter().filter(|(_, r)| window.is_none_or(|w| w.contains_rect(*r)) || !asking).collect();
        for (i, (name, a)) in all.iter().enumerate() {
            assert!(!name.is_empty(), "a control at {a:?} has no name");
            assert!(screen.expand(1.0).contains_rect(*a), "{name} leaves the window of {size:?}: {a:?}");
            for (other, b) in &all[i + 1..] {
                let both = a.intersect(*b);
                assert!(both.width() <= 1.0 || both.height() <= 1.0, "{name} and {other} overlap in {size:?}: {a:?} {b:?}");
            }
        }
    }
}

#[test]
fn mixer_faders_buses_and_sends() {
    let mut h = window();
    press(&mut h, Modifiers::NONE, Key::X);
    let f = place(&h, "Volume of one");
    // Zero lies five sixths up the way of the cap.
    let cap = pos2(f.center().x, f.bottom() - 26.0 - 60.0 / 72.0 * (f.height() - 52.0));
    drag(&mut h, cap, cap + vec2(0.0, 23.0));
    let gain = h.state().project.tracks[0].gain;
    assert!((-12.5..-8.0).contains(&gain), "the cap follows the pointer: {gain}");
    click(&mut h, cap);
    click(&mut h, cap);
    assert_eq!(h.state().project.tracks[0].gain, 0.0);
    click_on(&mut h, "Mute two");
    assert!(h.state().project.tracks[1].mute);

    click_on(&mut h, "Add bus");
    let bus = h.state().project.buses[0].id;
    let k = place(&h, "one to Bus 1").center();
    drag(&mut h, k, k - vec2(0.0, 120.0));
    let sends = h.state().project.tracks[0].sends.clone();
    assert!(sends.len() == 1 && sends[0].bus == bus && (-12.0..0.0).contains(&sends[0].gain), "{sends:?}");
    drag(&mut h, k, k + vec2(0.0, 200.0));
    assert!(h.state().project.tracks[0].sends.is_empty(), "all the way down it is off");
    click_on(&mut h, "Output of two");
    h.get_by_role_and_label(Role::Button, "Bus 1").click();
    h.run_steps(3);
    assert_eq!(h.state().project.tracks[1].output, Some(bus));
    click_on(&mut h, "Remove Bus 1");
    assert!(h.state().project.buses.is_empty() && h.state().project.tracks[1].output.is_none());
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(h.state().project.tracks[1].output, Some(bus), "one step brings it all back");

    click_on(&mut h, "Name of track 1");
    h.event(Event::Text(" x".into()));
    h.run_steps(2);
    h.event(Event::Text("s".into()));
    h.run_steps(2);
    let name = h.state().project.tracks[0].name.clone();
    assert!(name.len() == 6 && !h.state().project.tracks[0].clips.is_empty(), "typing is no command: {name}");
    press(&mut h, Modifiers::NONE, Key::Escape);
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(h.state().project.tracks[0].name, "one", "a new name is one step of undo");
    press(&mut h, Modifiers::NONE, Key::X);
    assert!(h.query_by_label("Clip one.wav").is_some());
}

#[test]
fn effects_open_turn_and_go() {
    let mut h = window();
    press(&mut h, Modifiers::NONE, Key::X);
    click_on(&mut h, "Add effect to one");
    h.run_steps(4);
    h.get_by_label("MC1 10-Band Parametric EQ").click();
    h.run_steps(4);
    let values = |h: &Harness<'_, App>| h.state().project.tracks[0].inserts[0].values();
    // Its window is open. A dot goes where it is dragged.
    let dot = place(&h, "Dot 5").center();
    drag(&mut h, dot, dot - vec2(0.0, 46.5));
    assert!((values(&h)[4] - 12.0).abs() < 1.0, "{:?}", values(&h));
    assert!((values(&h)[14] - 1_500.0).abs() < 30.0);
    turn(&mut h, "Width", 30.0);
    assert!(values(&h)[24] > 1.5, "the knobs below belong to the dragged band");
    turn(&mut h, "Band 2", 30.0);
    assert!(values(&h)[1] > 5.0);
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(values(&h)[1], 0.0);
    click_on(&mut h, "Preset");
    h.get_by_label("Broadcast Voice").click();
    h.run_steps(3);
    assert_eq!((values(&h)[0], values(&h)[4], values(&h)[5]), (-3.0, 1.0, 3.0));
    click_on(&mut h, "Bypass");
    assert!(h.state().project.tracks[0].inserts[0].bypass);

    h.state_mut().mixer.effects.clear();
    h.run_steps(3);
    click_on(&mut h, "More about MC1 10-Band Parametric EQ");
    click_on(&mut h, "Remove");
    assert!(h.state().project.tracks[0].inserts.is_empty());

    // The same on the master, with the other two.
    for name in ["MC1 Compressor / Gate / Limiter", "MC1 Brickwall Limiter"] {
        click_on(&mut h, "Add a plugin");
        h.run_steps(4);
        h.get_by_label(name).click();
        h.run_steps(4);
        h.state_mut().mixer.effects.remove(0);
        h.run_steps(3);
    }
    let chain = h.state().project.chain(MASTER).unwrap().clone();
    assert_eq!(chain.iter().map(|i| i.plugin.as_str()).collect::<Vec<_>>(), ["mc1.dynamics.compressor", "mc1.dynamics.limiter"]);
    click_on(&mut h, "More about MC1 Brickwall Limiter");
    click_on(&mut h, "Move up");
    assert_eq!(h.state().project.master[0].plugin, "mc1.dynamics.limiter");
    for (n, knob) in [(1, "Threshold"), (0, "Drive")] {
        let id = h.state().project.master[n].id;
        h.state_mut().mixer.effects = vec![id];
        h.run_steps(3);
        turn(&mut h, knob, 20.0);
        assert_eq!(h.state().project.master[n].values().len(), if n == 0 { 4 } else { 9 });
    }
}
