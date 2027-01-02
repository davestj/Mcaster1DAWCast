// SPDX-License-Identifier: GPL-3.0-or-later
//! The window, used the way a person does: with a pointer, a keyboard and what is written on it.

use std::path::PathBuf;
use std::sync::Arc;

use dawcast_core::{Clip, Control, GLIDE, MASTER, PluginFormat, Project};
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

fn apart(h: &Harness<'_, App>, size: Vec2, asking: bool) {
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
    // What is scrolled under the line at the bottom is cut off there.
    let line = h.get_by_label("Version").rect().top() - 2.0;
    let seen = |name: &str, r: &Rect| if ["Version", "Help"].contains(&name) { *r } else { r.intersect(Rect::everything_above(line)) };
    for (i, (name, a)) in all.iter().enumerate() {
        assert!(!name.is_empty(), "a control at {a:?} has no name");
        // The panel on the right scrolls.
        if a.top() > line && a.left() > size.x - 290.0 && !["Version", "Help"].contains(&name.as_str()) { continue }
        assert!(screen.expand(1.0).contains_rect(*a), "{name} leaves the window of {size:?}: {a:?}");
        for (other, b) in &all[i + 1..] {
            let both = seen(name, a).intersect(seen(other, b));
            assert!(both.width() <= 1.0 || both.height() <= 1.0, "{name} and {other} overlap in {size:?}: {a:?} {b:?}");
        }
    }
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
    h.state_mut().project.put_point(Control::Volume(track), 50_000, -6.0);
    h.state_mut().project.put_point(Control::Volume(track), 250_000, 0.0);
    for c in [Control::Volume(track), Control::Pan(bus), Control::Volume(MASTER)] { h.state_mut().show_line(c) }
    let usual = h.state().project.clone();
    for (size, asking, wave, mixer, show) in [(SCREEN, false, false, false, true), (small, false, false, false, true), (small, false, false, true, true), (SCREEN, false, false, false, false), (small, false, false, false, false), (SCREEN, false, false, true, false), (small, false, false, true, false), (small, false, true, false, false), (SCREEN, false, true, false, false), (SCREEN, true, false, false, false)] {
        h.set_size(size);
        h.state_mut().mixer.open = mixer;
        if show {
            let lanes = Project::default();
            h.state_mut().project = lanes;
            h.state_mut().begin_show();
            h.state_mut().project.chapters = vec![dawcast_core::Chapter { at: 48_000, title: "One".into() }];
            h.state_mut().project.pads = ["Applause from everyone", "Ding", "Intro", "Outro"].map(|n| dawcast_core::Pad { name: n.into(), file: n.into() }).into();
            h.state_mut().project.board();
        } else {
            h.state_mut().recorder.settings.mode = crate::keep::Mode::Pro;
            h.state_mut().project = usual.clone();
        }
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
        apart(&h, size, asking);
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

#[test]
fn lines_are_drawn_and_followed() {
    let mut h = window();
    let (one, two) = (h.state().project.tracks[0].id, h.state().project.tracks[1].id);
    click_on(&mut h, "Automation of one");
    let (line, all) = (place(&h, "Line of one"), place(&h, "Clip one.wav"));
    // Loudest at the top, off at the bottom, and time as in the clips above.
    let at = |part: f32, db: f32| pos2(all.left() + all.width() * part, line.bottom() - 9.0 - (db + 60.0) / 72.0 * (line.height() - 18.0));
    click(&mut h, at(0.25, 0.0));
    click(&mut h, at(0.75, -24.0));
    let points = |h: &Harness<'_, App>, c| h.state().project.lane(c).map_or_else(Vec::new, |l| l.points.clone());
    let volume = Control::Volume(one);
    let p = points(&h, volume);
    assert!(p.len() == 2 && near(p[0].at, LENGTH / 4) && near(p[1].at, LENGTH * 3 / 4) && p[0].value.abs() < 0.6 && (p[1].value + 24.0).abs() < 0.6, "{p:?}");
    drag(&mut h, at(0.25, 0.0), at(0.9, -12.0));
    let p = points(&h, volume);
    assert!(p[0].at == p[1].at - 1 && (p[0].value + 12.0).abs() < 1.0, "it can't pass its neighbor: {p:?}");
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert!(near(points(&h, volume)[0].at, LENGTH / 4), "one step of undo");
    // The knob shows the line at the playhead, and moves all of it.
    click(&mut h, pos2(all.center().x, all.top() - 18.0));
    assert!((h.state().now(volume) + 12.0).abs() < 0.8, "{}", h.state().now(volume));
    press(&mut h, Modifiers::NONE, Key::X);
    let f = place(&h, "Volume of one").center();
    let before = points(&h, volume);
    drag(&mut h, f, f - vec2(0.0, 26.0));
    let after = points(&h, volume);
    let by = after[0].value - before[0].value;
    assert!(by > 5.0 && (after[1].value - before[1].value - by).abs() < 1e-3 && h.state().project.tracks[0].gain == 0.0, "{before:?} {after:?}");
    press(&mut h, Modifiers::NONE, Key::X);
    // Two clicks take a point away, Clear all of them.
    press(&mut h, Modifiers::COMMAND, Key::Z);
    click(&mut h, at(0.25, 0.0));
    click(&mut h, at(0.25, 0.0));
    assert_eq!(points(&h, volume).len(), 1);
    click_on(&mut h, "Clear the line of one");
    assert!(h.state().project.automation.is_empty() && h.state().project.tracks[0].gain < -20.0, "the fader stays where the line was");

    // Something of an effect, chosen from the menu.
    h.state_mut().project.add_plugin(two, PluginFormat::Mc1, "mc1.dynamics.limiter", "MC1 Brickwall Limiter");
    click_on(&mut h, "Automation of two");
    click_on(&mut h, "What moves on two");
    h.get_by_label_contains("Limiter").click();
    h.run_steps(4);
    h.get_by_label("Drive").click();
    h.run_steps(4);
    let line = place(&h, "Line of two");
    click(&mut h, line.center());
    let id = h.state().project.tracks[1].inserts[0].id;
    assert!((points(&h, Control::Param(id, 0))[0].value - 0.5).abs() < 0.02);
}

#[test]
fn moves_are_written_while_it_plays() {
    let mut h = window();
    let id = h.state().project.tracks[0].id;
    click_on(&mut h, "Write moves");
    let knob = |h: &Harness<'_, App>| h.get_all_by_label("Volume").next().unwrap().rect().center();
    // Nothing plays, so it is only a fader.
    let k = knob(&h);
    drag(&mut h, k, k + vec2(0.0, 30.0));
    assert!(h.state().project.automation.is_empty() && h.state().project.tracks[0].gain < -5.0);
    press(&mut h, Modifiers::COMMAND, Key::Z);
    // No sound device in a test: the place in the song is set by hand.
    h.state_mut().pretend = true;
    h.state_mut().seek(96_000, true);
    pointer(&mut h, k, true);
    for i in 1..=20u64 {
        h.state_mut().seek(96_000 + i * 2_400, true);
        h.event(Event::PointerMoved(k + vec2(0.0, 2.0 * i as f32)));
        h.step();
    }
    assert!(h.state().now(Control::Volume(id)) < -10.0, "it is heard at once");
    pointer(&mut h, k + vec2(0.0, 40.0), false);
    h.run_steps(2);
    let line = h.state().project.lane(Control::Volume(id)).unwrap().clone();
    assert!((3..12).contains(&line.points.len()), "{line:?}");
    assert_eq!((line.value(0), line.value(90_000)), (0.0, 0.0), "as it was before");
    assert!(line.value(120_000) < -3.0 && line.value(120_000) > line.value(144_000) && line.value(400_000) < -10.0, "{line:?}");
    // Over it again: after the hand lets go, it glides back.
    h.state_mut().project.put_point(Control::Volume(id), 400_000, 6.0);
    let late = h.state().project.lane(Control::Volume(id)).unwrap().value(200_000 + GLIDE * 2);
    h.state_mut().seek(200_000, true);
    h.step();
    drag(&mut h, k, k - vec2(0.0, 30.0));
    let line = h.state().project.lane(Control::Volume(id)).unwrap().clone();
    assert!((line.value(200_000 + GLIDE * 2) - late).abs() < 0.01, "{line:?}");
    press(&mut h, Modifiers::COMMAND, Key::Z);
    press(&mut h, Modifiers::NONE, Key::W);
    assert!(!h.state().automation.writing);
}

/// Every effect has a front on which everything can be read, reached and turned.
#[test]
fn every_effect_has_a_front() {
    let all: Vec<_> = mc1::all().collect();
    // Side by side, because there are many.
    std::thread::scope(|s| for part in all.chunks(all.len().div_ceil(6)) { s.spawn(move || {
        // GuitarSmith has more than one page, and a test of its own.
        for a in part.iter().filter(|a| a.kind != mc1::Kind::Guitar) {
            let mut h = window();
            let id = h.state_mut().project.add_plugin(MASTER, PluginFormat::Mc1, a.id, a.name).unwrap();
            h.state_mut().mixer.effects = vec![id];
            h.run_steps(4);
            let mut places: Vec<(&str, Rect)> = Vec::new();
            for p in a.params {
                // For the first choice of a studio, one place to stand in stands for all.
                if a.kind == mc1::Kind::Studio && p.name == a.params[0].name { continue }
                let role = match p.unit { mc1::Unit::Choice(of) if of.len() == 2 => Role::Switch, mc1::Unit::Choice(_) => Role::ComboBox, _ => Role::Slider };
                if a.id == "mc1.eq.parametric10" && (p.name.starts_with("Frequency") || p.name.starts_with("Width")) { continue }
                let r = h.query_by_role_and_label(role, p.name).unwrap_or_else(|| panic!("{}: no {}", a.id, p.name)).rect();
                assert!(Rect::from_min_size(Pos2::ZERO, SCREEN).contains_rect(r), "{}: {} is outside at {r:?}", a.id, p.name);
                for (other, o) in &places {
                    let both = r.intersect(*o);
                    assert!(both.width() <= 1.0 || both.height() <= 1.0, "{}: {} and {other} overlap", a.id, p.name);
                }
                places.push((p.name, r));
            }
            // Turning the first knob is kept, and is one step of undo.
            let Some(n) = a.params.iter().position(|p| !matches!(p.unit, mc1::Unit::Choice(_))) else { continue };
            let value = |h: &Harness<'_, App>| a.complete(&h.state().project.master[0].values())[n];
            let before = value(&h);
            turn(&mut h, a.params[n].name, if before > a.params[n].low + (a.params[n].high - a.params[n].low) * 0.7 { -30.0 } else { 30.0 });
            assert!(value(&h) != before, "{}: {} doesn't turn", a.id, a.params[n].name);
            press(&mut h, Modifiers::COMMAND, Key::Z);
            assert_eq!(value(&h), before, "{}", a.id);
        }
    }); });
}

#[test]
fn guitarsmith_can_be_played_with_hands() {
    use mc1::smith::{BEFORE, EACH, PEDALS, at};
    let mut h = window();
    let id = h.state_mut().project.add_plugin(MASTER, PluginFormat::Mc1, "mc1.guitar.smith", "GuitarSmith").unwrap();
    h.state_mut().mixer.effects = vec![id];
    h.run_steps(4);
    let about = mc1::find("mc1.guitar.smith").unwrap();
    let values = |h: &Harness<'_, App>| about.complete(&h.state().project.master[0].values());
    let all = |h: &Harness<'_, App>, which: &[usize]| {
        let mut places: Vec<(&str, Rect)> = Vec::new();
        for n in which.iter().chain(&[at::LEVEL, at::ROOM, at::AWAY, at::ROOM_LEVEL, at::OUTPUT]) {
            let p = &about.params[*n];
            let role = match p.unit { mc1::Unit::Choice(of) if of.len() == 2 => Role::Switch, mc1::Unit::Choice(_) => Role::ComboBox, _ => Role::Slider };
            let r = h.query_by_role_and_label(role, p.name).unwrap_or_else(|| panic!("no {}", p.name)).rect();
            assert!(Rect::from_min_size(Pos2::ZERO, SCREEN).contains_rect(r), "{} is outside at {r:?}", p.name);
            for (other, o) in &places {
                let both = r.intersect(*o);
                assert!(both.width() <= 1.0 || both.height() <= 1.0, "{} at {r:?} and {other} at {o:?} overlap", p.name);
            }
            places.push((p.name, r));
        }
    };
    all(&h, &[1, 2, 3, 4, 5, 6, 7, 21]);
    turn(&mut h, "Gain", 30.0);
    assert!(values(&h)[at::GAIN] > 5.5);
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(values(&h)[at::GAIN], 5.0);
    // A microphone is pulled away from the speaker and to its edge.
    click_on(&mut h, "Microphones");
    h.run_steps(2);
    all(&h, &[8, 9, 10, 11, 12, 13, 14, 15, 16]);
    let a = h.get_by_label("Microphone A").rect().center();
    drag(&mut h, a, a + vec2(-20.0, 60.0));
    assert!(values(&h)[at::MIC_A + 1] > 8.0, "{:?}", &values(&h)[8..12]);
    // A pedal is put down, stepped on, turned, and carried behind the amp.
    click_on(&mut h, "Pedals");
    h.run_steps(2);
    let place = h.get_by_role_and_label(Role::Button, "Add pedal at 2").rect().center();
    click(&mut h, place);
    h.run_steps(3);
    click_on(&mut h, "Overdrive");
    h.run_steps(3);
    assert_eq!(values(&h)[PEDALS + EACH..][..5], [5.0, 1.0, 5.0, 5.0, 5.0]);
    all(&h, &[22, 27, 28, 29, 30, 31, 32, 37, 42, 47, 52, 57]);
    turn(&mut h, "Pedal 2 A", 30.0);
    let drive = values(&h)[PEDALS + EACH + 2];
    assert!(drive > 5.5);
    let foot = h.get_by_role_and_label(Role::Switch, "Pedal 2 On").rect().center();
    click(&mut h, foot);
    assert_eq!(values(&h)[PEDALS + EACH + 1], 0.0);
    let body = h.get_by_label("Overdrive at 2").rect();
    let hold = body.center_bottom() - vec2(0.0, 3.0);
    drag(&mut h, hold, hold + vec2(5.0 * 900.0 / 8.3, 0.0));
    assert_eq!(values(&h)[PEDALS + BEFORE * EACH..][..3], [5.0, 0.0, drive]);
    assert_eq!(values(&h)[PEDALS + EACH], 0.0);
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(values(&h)[PEDALS + EACH], 5.0);
}

#[test]
fn switches_lists_and_places_work() {
    let mut h = window();
    let open = |h: &mut Harness<'_, App>, id: &str| {
        let n = h.state_mut().project.add_plugin(MASTER, PluginFormat::Mc1, id, id).unwrap();
        h.state_mut().mixer.effects = vec![n];
        h.run_steps(4);
    };
    let last = |h: &Harness<'_, App>, n: usize| h.state().project.master.last().unwrap().values()[n];
    open(&mut h, "mc1.channel.580");
    let at = h.get_by_role_and_label(Role::Switch, "Pad").rect().center();
    click(&mut h, at);
    assert_eq!(last(&h, 1), 1.0);
    open(&mut h, "mc1.reverb.70");
    let at = h.get_by_role_and_label(Role::ComboBox, "Algorithm").rect().center();
    click(&mut h, at);
    click_on(&mut h, "Gated");
    assert_eq!(last(&h, 0), 3.0);
    open(&mut h, "mc1.studio.tidemark_a");
    click_on(&mut h, "Iso Booth");
    assert_eq!(last(&h, 0), 4.0);
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert!(h.state().project.master.last().unwrap().values().first().is_none_or(|v| *v == 2.0));
}

#[test]
fn an_effect_listens_to_another_track() {
    let mut h = window();
    let (one, two) = (h.state().project.tracks[0].id, h.state().project.tracks[1].id);
    let id = h.state_mut().project.add_plugin(one, PluginFormat::Mc1, "mc1.podcast.stinger", "Bed").unwrap();
    h.state_mut().mixer.effects = vec![id];
    h.run_steps(4);
    click_on(&mut h, "Listens to another track");
    h.run_steps(2);
    // The name is also on the track itself; the one in the list came last.
    let at = h.get_all_by_label("two").last().unwrap().rect().center();
    click(&mut h, at);
    assert_eq!(h.state().project.tracks[0].inserts[0].key, Some(two));
}

#[test]
fn plugins_are_found_by_type_and_maker() {
    let mut h = window();
    press(&mut h, Modifiers::NONE, Key::X);
    click_on(&mut h, "Add effect to one");
    h.run_steps(4);
    click_on(&mut h, "Type");
    let reverbs = mc1::all().filter(|a| a.kind == mc1::Kind::Reverb).count();
    click_on(&mut h, &format!("Reverb  ({reverbs})"));
    h.run_steps(3);
    assert!(h.query_by_label("MC1 Lexicon 224 Digital Reverb").is_some());
    assert!(h.query_by_label("MC1 10-Band Parametric EQ").is_none());
    click_on(&mut h, "Show all");
    h.run_steps(3);
    assert!(h.query_by_label("MC1 10-Band Parametric EQ").is_some());
    click_on(&mut h, "Maker");
    click_on(&mut h, &format!("Mcaster1  ({})", mc1::all().count()));
    let search = place(&h, "Search plugins").center();
    click(&mut h, search);
    h.event(Event::Text("de-esser".into()));
    h.run_steps(3);
    h.get_by_label("MC1 dbx 520 De-Esser").click();
    h.run_steps(4);
    assert_eq!(h.state().project.tracks[0].inserts[0].plugin, "mc1.dynamics.520");
}

/// Host, guest and music appear with their effects, and everything can be reached with the pointer.
#[test]
fn a_show_begins_with_one_click() {
    let mut h = window();
    click_on(&mut h, "Podcaster mode");
    click_on(&mut h, "New show");
    let p = h.state().project.clone();
    assert_eq!(p.tracks.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["one", "two", "Host", "Guest", "Music"]);
    let bus = p.buses[0].id;
    assert!(p.tracks[2].output == Some(bus) && p.tracks[3].output == Some(bus) && p.tracks[4].output.is_none());
    assert_eq!(p.tracks[4].inserts[0].key, Some(bus), "music listens to everyone who talks");
    assert!(p.inserts().count() >= 9 && p.inserts().all(|i| mc1::find(&i.plugin).is_some()), "every effect exists");
    assert_eq!((h.state().target.format, h.state().target.loudness), (dawcast_engine::Format::Mp3, Some(-16.0)));
    click_on(&mut h, "Remote guest");
    assert_eq!(h.state().project.tracks.last().unwrap().name, "Guest 2");
    click_on(&mut h, "Remove Guest 2");
    assert_eq!(h.state().project.tracks.len(), 5);
    for _ in 0..3 { press(&mut h, Modifiers::COMMAND, Key::Z) }
    assert_eq!((h.state().project.tracks.len(), h.state().project.buses.len()), (2, 0), "the show is one step of undo");
    click_on(&mut h, "Pro mode");
    assert!(h.query_by_role_and_label(Role::Slider, "Master volume").is_some());
}

#[test]
fn chapters_and_notes_are_typed() {
    let mut h = window();
    h.state_mut().begin_show();
    h.run_steps(2);
    press(&mut h, Modifiers::NONE, Key::C);
    h.state_mut().seek(LENGTH / 2, true);
    h.run_steps(2);
    click_on(&mut h, "Add chapter here");
    assert_eq!(h.state().project.chapters.iter().map(|c| c.at).collect::<Vec<_>>(), [0, LENGTH / 2]);
    click_on(&mut h, "Title of chapter 2");
    for letter in ["T", "a", "l", "k"] {
        h.event(Event::Text(letter.into()));
        h.run_steps(1);
    }
    assert_eq!(h.state().project.chapters[1].title, "Talk");
    click_on(&mut h, "Notes for listeners");
    h.event(Event::Text("About us".into()));
    h.run_steps(2);
    assert_eq!(h.state().project.told_notes(), "About us\n\n0:00 Chapter 1\n0:05 Talk");
    // The letters are one step, not four.
    h.state_mut().undo();
    h.state_mut().undo();
    assert_eq!((h.state().project.chapters[1].title.as_str(), h.state().project.notes.as_str()), ("", ""));
    h.state_mut().redo();
    h.run_steps(2);
    click_on(&mut h, "Go to chapter 1");
    assert_eq!(h.state().playhead(), 0);
    click_on(&mut h, "Remove chapter 2");
    assert_eq!(h.state().project.chapters.len(), 1);
}

/// Takes of one recording go to everyone's own track, and one undo takes all of them back.
#[test]
fn everyone_is_recorded_on_their_track() {
    let mut h = window();
    h.state_mut().begin_show();
    let ids: Vec<u64> = h.state().project.tracks.iter().filter(|t| t.talks()).map(|t| t.id).collect();
    let files = ["host.wav", "guest.wav"].map(PathBuf::from);
    let app = h.state_mut();
    app.recorder.fresh = true;
    for (f, id) in files.iter().zip(&ids) {
        app.sounds.insert(f.as_path().into(), Arc::new(Sound::new(vec![[0.1; 2]; 96_000])));
        app.recorder.takes.insert(f.clone(), crate::record::Goes { first: 47_000, from: 48_000, track: Some(*id) });
        app.put(f, 96_000);
    }
    for id in &ids {
        let c = &app.project.tracks.iter().find(|t| t.id == *id).unwrap().clips;
        assert_eq!((c.len(), c[0].start, c[0].offset, c[0].end()), (1, 48_000, 1_000, 143_000));
    }
    h.run_steps(2);
    h.state_mut().undo();
    assert!(h.state().project.tracks.iter().filter(|t| t.talks()).all(|t| t.clips.is_empty()));
    let all: Vec<_> = h.state_mut().project.tracks.iter_mut().collect();
    all.into_iter().for_each(|t| t.inputs.clear());
    h.state_mut().record();
    assert!(!h.state().recorder.busy(), "nobody has a microphone");
}

/// Everyone talks in bursts, the guest much quieter. Behind their effects both are equally loud, and nothing clips.
#[test]
fn a_show_evens_out_its_voices() {
    let mut h = window();
    let app = h.state_mut();
    app.project = Project::default();
    app.begin_show();
    let mut seed = 1u32;
    let mut voice = |loud: f32| -> Vec<[f32; 2]> {
        (0..30 * 48_000).map(|i| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let t = i as f32 / 48_000.0;
            let tone: f32 = (1..12).map(|n| (t * 140.0 * n as f32 * std::f32::consts::TAU).sin() / n as f32).sum();
            let word = (t * 3.0 * std::f32::consts::TAU).sin().max(0.0);
            [(tone * 0.5 + (seed as f32 / u32::MAX as f32 - 0.5) * 0.2) * word * loud; 2]
        }).collect()
    };
    let ids: Vec<u64> = app.project.tracks.iter().filter(|t| t.talks()).map(|t| t.id).collect();
    for (id, name, loud) in [(ids[0], "host", 0.25), (ids[1], "guest", 0.07)] {
        app.sounds.insert(PathBuf::from(name).as_path().into(), Arc::new(Sound::new(voice(loud))));
        app.project.add_take(id, &PathBuf::from(name), 30 * 48_000, 0, 0);
    }
    let of = |solo: usize| {
        let mut p = app.project.clone();
        p.tracks[solo].solo = true;
        let mut out = vec![0.0; 30 * 48_000 * 2];
        dawcast_engine::mix(&p, &app.sounds, 0, &mut out).unwrap();
        // The effects need some seconds to get used to a voice.
        dawcast_engine::measure(&out.as_chunks::<2>().0[15 * 48_000..]).unwrap()
    };
    let ((host, a), (guest, b)) = (of(0), of(1));
    let (host, guest) = (host.unwrap(), guest.unwrap());
    println!("host {host:.1} LUFS {a:.1} dB, guest {guest:.1} LUFS {b:.1} dB");
    assert!((host - guest).abs() < 2.0, "host {host:.1}, guest {guest:.1}");
    // Half of it is pauses, so the whole is below the -18 that the words have.
    assert!((-23.0..-16.0).contains(&host) && a < -0.9 && b < -0.9, "host {host:.1}, peaks {a:.1} and {b:.1}");
}

/// Play begins where there is something to hear, and the view goes along.
#[test]
fn the_playhead_stays_with_the_music() {
    let mut h = window();
    let app = h.state_mut();
    app.project.tracks.truncate(1);
    app.project.tracks[0].clips[0].start = 100 * 48_000;
    app.fit = true;
    h.run_steps(2);
    h.state_mut().toggle();
    assert_eq!(h.state().playhead(), 100 * 48_000, "no silence before the first clip");
    h.state_mut().stop();
    // Close up, the playhead is far outside. Every place it goes to comes into sight.
    for at in [100u64, 104, 109, 0, 101] {
        h.state_mut().zoom = 400.0;
        h.state_mut().seek(at * 48_000, true);
        h.run_steps(2);
        let (scroll, at) = (h.state().scroll, at as f64);
        assert!((scroll..scroll + 2.0).contains(&at), "{at} s isn't in sight from {scroll} s on");
    }
    // Who looks at another place while it plays is left alone.
    let all = place(&h, "Clip one.wav").center();
    h.event(Event::PointerMoved(all));
    h.run_steps(1);
    for _ in 0..12 {
        h.event(Event::MouseWheel { unit: eframe::egui::MouseWheelUnit::Point, delta: vec2(-400.0, 0.0), modifiers: Modifiers::NONE, phase: eframe::egui::TouchPhase::Move, source: eframe::egui::MouseWheelSource::Unknown });
        h.run_steps(1);
    }
    h.run_steps(20);
    assert!(h.state().scroll > 103.0, "jumped back to {}", h.state().scroll);
    h.state_mut().toggle();
    h.run_steps(1);
    assert!(h.state().scroll < 102.0, "play shows the playhead again");
}

/// A clip that was moved by accident is easily put back to the very start.
#[test]
fn moved_clips_catch() {
    let mut h = window();
    let all = place(&h, "Clip two.wav");
    let from = all.center() + vec2(0.0, 12.0);
    drag(&mut h, from, from + vec2(all.width() * 0.2, 0.0));
    assert!(near(clip(&h, 1).start, LENGTH / 5));
    drag(&mut h, from + vec2(all.width() * 0.2, 0.0), from + vec2(5.0, 0.0));
    assert_eq!(clip(&h, 1).start, 0, "caught by the start");
    drag(&mut h, from, from + vec2(all.width() * 0.3, 0.0));
    h.state_mut().seek(LENGTH / 2, true);
    h.run_steps(2);
    drag(&mut h, from + vec2(all.width() * 0.3, 0.0), from + vec2(all.width() * 0.5 + 4.0, 0.0));
    assert_eq!(clip(&h, 1).start, LENGTH / 2, "caught by the playhead");
}

/// Buttons and keys play sounds onto their track while the show runs, and fade them out.
#[test]
fn the_soundboard_plays_into_the_show() {
    let mut h = window();
    h.state_mut().begin_show();
    let files = ["ding.wav", "claps.wav"].map(PathBuf::from);
    for f in &files { h.state_mut().sounds.insert(f.as_path().into(), Arc::new(Sound::new(vec![[0.1; 2]; 96_000]))); }
    h.state_mut().add_pads(files.to_vec());
    h.run_steps(3);
    let clips = |h: &Harness<'_, App>| h.state().project.tracks.iter().find(|t| t.role == Some(dawcast_core::Role::Sounds)).unwrap().clips.clone();
    assert_eq!((h.state().project.tracks.len(), h.state().project.pads.len()), (6, 2));
    press(&mut h, Modifiers::NONE, Key::Num1);
    assert!(clips(&h).is_empty(), "while nothing plays, nothing is added");
    h.state_mut().pretend = true;
    h.state_mut().seek(48_000, true);
    h.run_steps(2);
    click_on(&mut h, "Play sound ding");
    press(&mut h, Modifiers::NONE, Key::Num2);
    assert_eq!(clips(&h).iter().map(|c| (c.source.name(), c.start, c.length)).collect::<Vec<_>>(), [("ding.wav".to_string(), 48_000, 96_000), ("claps.wav".to_string(), 48_000, 96_000)]);
    h.state_mut().seek(60_000, true);
    press(&mut h, Modifiers::NONE, Key::Num2);
    let c = clips(&h);
    assert_eq!((c.len(), c[1].length, c[1].fade_out), (2, 21_600, 9_600), "the same key fades it out");
    h.state_mut().undo();
    assert_eq!(clips(&h)[1].length, 96_000);
    h.state_mut().pretend = false;
    h.run_steps(2);
    click_on(&mut h, "Remove sounds");
    click_on(&mut h, "Remove sound ding");
    click_on(&mut h, "Done removing");
    assert_eq!((h.state().project.pads[0].name.as_str(), clips(&h).len()), ("claps", 2), "what was played stays");
    press(&mut h, Modifiers::NONE, Key::Num9);
}

/// An export that is distorted is told, and can be made again without that.
#[test]
fn too_loud_exports_are_told() {
    let mut h = window();
    let file = std::env::temp_dir().join(format!("dawcast-too-loud-{}.wav", std::process::id()));
    h.state_mut().project.master_gain = 18.0;
    let target = h.state().target.clone();
    h.state_mut().start_export(file.clone(), target);
    let wait = |h: &mut Harness<'_, App>| for _ in 0..600 {
        h.run_steps(1);
        if !h.state().exports() { break }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    wait(&mut h);
    h.run_steps(3);
    let m = h.state().loud.clone().expect("it is told").2;
    assert!(m.cut > 0.9 && m.peak > 5.0, "{m:?}");
    click_on(&mut h, "Turn it down");
    wait(&mut h);
    h.run_steps(3);
    assert!(h.state().loud.is_none());
    let s = Sound::load(&file, 48_000).unwrap();
    let top = s.frames[24_000..456_000].iter().fold(0.0f32, |m, f| m.max(f[0].abs()));
    // Between samples the hard ends of this sound go higher, and that is what has to stay below -1 dB.
    assert!((0.7..0.9).contains(&top), "turned down to -1 dB: {top}");
    std::fs::remove_file(&file).unwrap();
}

#[test]
fn a_newer_version_is_shown() {
    let mut h = window();
    click_on(&mut h, "Version");
    assert!(h.query_by_label("Check now").is_some() && h.query_by_label("Get it").is_none());
    click_on(&mut h, "Check at every start");
    assert!(h.state().recorder.settings.no_updates);
    let new = crate::updates::Release { version: "9.0.0".into(), date: String::new(), notes: "Better.".into(), files: Vec::new(), order: std::cmp::Ordering::Greater };
    h.state_mut().updates.found = Some(Ok(new));
    h.run_steps(3);
    assert!(h.query_by_label("Get it").is_some() && h.query_by_label("9.0.0 is here").is_some());
}

/// A live show reaches the encoder, and ends only after a question.
#[test]
fn a_show_goes_on_air() {
    let folder = crate::keep::base();
    std::fs::create_dir_all(&folder).unwrap();
    let hub = player_link::Hub::open_at(&folder).unwrap();
    hub.attach();
    let mut h = window();
    h.state_mut().recorder.settings.mode = crate::keep::Mode::Podcaster;
    h.state_mut().begin_show();
    // No microphone is opened in tests.
    h.state_mut().project.tracks.iter_mut().for_each(|t| t.inputs.clear());
    h.state_mut().project.tags.title = "Show one".into();
    h.run_steps(3);
    click_on(&mut h, "Go on air");
    let wait = |h: &mut Harness<'_, App>, what: &str, done: &dyn Fn() -> bool| {
        for _ in 0..500 {
            h.run_steps(1);
            if done() { return }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("never: {what}");
    };
    wait(&mut h, "connected", &|| hub.player().is_some_and(|p| p.name == "Mcaster1DAWCast" && p.title.as_deref() == Some("Show one")));
    let got = std::cell::RefCell::new(Vec::new());
    wait(&mut h, "sound", &|| { hub.read(&mut got.borrow_mut()); got.borrow().len() > 20_000 });
    click_on(&mut h, "End the live show");
    assert!(h.state().on_air(), "asked first");
    click_on(&mut h, "Stay on air");
    assert!(h.state().on_air() && !h.state().ending);
    click_on(&mut h, "End the live show");
    click_on(&mut h, "End it");
    assert!(!h.state().on_air());
    wait(&mut h, "gone", &|| hub.player().is_none());
}

/// Cleaning, fades and files with one click each, and nothing there that needs more knowledge.
#[test]
fn basic_mode_does_it_with_one_click() {
    let mut h = window();
    click_on(&mut h, "Basic mode");
    assert!(h.query_by_label("Write moves").is_none() && h.query_by_label("Automation of one").is_none());
    h.event(Event::Key { key: Key::X, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert!(!h.state().mixer.open, "the mixer isn't for this mode");
    let c = clip(&h, 0).id;
    h.state_mut().chosen = Some(c);
    for size in [vec2(1040.0, 560.0) / crate::brand::SCALE, SCREEN] {
        h.set_size(size);
        h.run_steps(3);
        apart(&h, size, false);
    }
    let before = h.state().project.clone();
    click_on(&mut h, "Fade in");
    click_on(&mut h, "Fade out");
    assert_eq!((clip(&h, 0).fade_in, clip(&h, 0).fade_out), (96_000, 96_000));
    click_on(&mut h, "Fade in");
    assert_eq!(clip(&h, 0).fade_in, 0);
    click_on(&mut h, "Clean up this voice");
    assert_eq!(h.state().project.tracks[0].inserts.len(), 4);
    click_on(&mut h, "Clean up this voice");
    assert!(h.state().project.tracks[0].inserts.is_empty());
    (0..5).for_each(|_| h.state_mut().undo());
    assert_eq!(h.state().project.tracks, before.tracks);
    click_on(&mut h, "Podcast");
    let t = &h.state().target;
    assert!(t.format == dawcast_engine::Format::Mp3 && t.loudness == Some(-16.0) && h.query_by_role_and_label(Role::TextInput, "Title").is_some());
}

#[test]
fn help_opens_and_finds() {
    let mut h = window();
    click_on(&mut h, "Help");
    assert!(h.query_by_role_and_label(Role::Button, "First steps").is_some() && h.query_by_role_and_label(Role::Button, "Keys").is_some());
    // The text is below its heading, in lines of a good width.
    let first = h.get_by_label_contains("records, edits, mixes").rect();
    let step = h.get_by_label_contains("Press Add files").rect();
    assert!(step.top() > first.bottom() && step.width() > 250.0, "{first:?} {step:?}");
    click_on(&mut h, "Search the help");
    h.event(Event::Text("chapter".into()));
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::Button, "Podcast shows").is_some() && h.query_by_role_and_label(Role::Button, "Recording").is_none());
    for (name, text) in crate::help::TOPICS {
        assert!(!name.is_empty() && text.len() > 100, "{name}");
    }
}

/// A guitar with its amp, and everything around it, in windows of all sizes.
#[test]
fn a_guitar_session_is_ready_with_one_click() {
    let mut h = window();
    click_on(&mut h, "Guitar mode");
    click_on(&mut h, "New bass session");
    click_on(&mut h, "Add guitar");
    let p = h.state().project.clone();
    assert_eq!(p.tracks.iter().skip(2).map(|t| (t.name.as_str(), t.inputs.clone(), t.inserts.len())).collect::<Vec<_>>(), [("Bass", vec![0], 1), ("Guitar", vec![0], 1)]);
    assert_ne!(p.tracks[2].inserts[0].values(), p.tracks[3].inserts[0].values(), "a bass needs another amp");
    assert_eq!(h.state().guitar().map(|t| t.name.clone()).as_deref(), Some("Guitar"));
    for size in [vec2(1040.0, 560.0) / crate::brand::SCALE, SCREEN] {
        h.set_size(size);
        h.run_steps(3);
        apart(&h, size, false);
    }
    click_on(&mut h, "Metronome");
    click_on(&mut h, "Hear the amp");
    let s = &h.state().recorder.settings;
    assert!(s.metronome && s.hear_guitar);
    assert_eq!((h.state().beat(true).count, h.state().beat(false).count, h.state().beat(false).clicks), (1, 0, true));
    click_on(&mut h, "Open amp");
    h.run_steps(3);
    assert!(h.query_by_label("Microphones").is_some(), "GuitarSmith opens");
    let id = h.state().project.tracks[3].inserts[0].id;
    assert_eq!(h.state().mixer.effects, [id]);
    // Recording goes on the track that is played on, without other modes noticing.
    h.state_mut().undo();
    h.state_mut().undo();
    assert!(h.state().guitar().is_none() && h.state().project.tracks.len() == 2);
}

#[test]
fn a_tempo_is_kept_in_the_project() {
    let mut p = Project::default();
    assert!(!serde_json::to_string(&p).unwrap().contains("tempo"), "older versions don't know it");
    p.tempo = dawcast_core::Tempo { bpm: 90.0, beats: 3 };
    assert!((p.tempo.bar(48_000) - 96_000.0).abs() < 1e-6);
    let back: Project = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    assert_eq!(back.tempo, p.tempo);
}

/// Dropped on the window, a captured amp is played at once, and it can be chosen and taken away in GuitarSmith.
#[test]
fn a_captured_amp_is_played_when_it_is_dropped() {
    let mut h = window();
    click_on(&mut h, "Guitar mode");
    click_on(&mut h, "New guitar session");
    let folder = std::env::temp_dir().join(format!("dawcast-drop-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("My old amp.nam");
    std::fs::write(&file, r#"{"version":"0.5.4","architecture":"Linear","config":{"receptive_field":1,"bias":false},"weights":[1.0],"sample_rate":48000}"#).unwrap();
    h.state_mut().add_files(vec![file]);
    std::fs::remove_dir_all(folder).unwrap();
    let kept = crate::keep::base().join("Amp captures/My old amp.nam");
    h.run_steps(2);
    assert!(kept.exists() && h.query_by_label("You play through My old amp").is_some());
    let amp = |h: &Harness<'_, App>| h.state().project.tracks[2].inserts[0].values()[mc1::smith::at::CAPTURE];
    let number = amp(&h);
    assert!(number > 0.0 && h.state().project.tracks.len() == 3);
    click_on(&mut h, "Open amp");
    h.run_steps(3);
    for (pick, want) in [("None", 0.0), ("My old amp", number)] {
        let at = h.get_by_role_and_label(Role::ComboBox, "Captured Amp").rect().center();
        click(&mut h, at);
        h.run_steps(2);
        let at = h.get_by_role_and_label(Role::Button, pick).rect().center();
        click(&mut h, at);
        h.run_steps(2);
        assert_eq!(amp(&h), want);
    }
}

/// From a clip to a loop that follows the tempo, with the hands.
#[test]
fn a_clip_becomes_a_loop_and_follows_the_tempo() {
    let mut h = window();
    h.state_mut().recorder.settings.mode = crate::keep::Mode::Pro;
    h.run_steps(2);
    click_on(&mut h, "Bars and beats");
    let c = place(&h, "Clip one.wav").center();
    click(&mut h, c);
    for size in [vec2(1040.0, 560.0) / crate::brand::SCALE, SCREEN] {
        h.set_size(size);
        h.run_steps(3);
        apart(&h, size, false);
    }
    // Ten seconds at 120: 16 beats are nearest.
    click_on(&mut h, "Loop");
    h.run_steps(3);
    assert_eq!((clip(&h, 0).repeat, clip(&h, 0).length), (Some(16), 384_000));
    let source = clip(&h, 0).source;
    assert_eq!(h.state().sounds.get(&source).unwrap().frames.len(), 384_000, "its sound was made");
    // The end is dragged beyond the sound and caught by a bar.
    h.state_mut().project.tracks.truncate(1);
    let end = place(&h, "End of one.wav").center();
    let (zoom, bar) = (h.state().zoom, 2.0);
    drag(&mut h, end, end + vec2(zoom * bar * 1.01, 0.0));
    assert_eq!(clip(&h, 0).length, 480_000);
    h.state_mut().undo();
    assert_eq!(clip(&h, 0).length, 384_000);
    press(&mut h, Modifiers::NONE, Key::D);
    h.run_steps(2);
    assert_eq!(h.state().project.tracks[0].clips[1].start, 384_000);
    let tempo = h.get_by_role_and_label(Role::SpinButton, "Tempo").rect().center();
    drag(&mut h, tempo, tempo + vec2(40.0, 0.0));
    let t = h.state().project.tempo;
    assert!(t.bpm > 125.0, "{}", t.bpm);
    let c = h.state().project.tracks[0].clips[1].clone();
    assert!((c.start as f64 - 16.0 * t.beat(48_000)).abs() < 1.0);
    assert!(h.state().sounds.contains_key(&c.source));
    press(&mut h, Modifiers::NONE, Key::E);
    h.run_steps(2);
    assert!(h.state().wave.is_none(), "its wave is made anew with every tempo");
}

/// Notes with the hands: drawn, moved, made longer, louder, copied and taken away.
#[test]
fn notes_are_written_in_the_piano_roll() {
    let mut h = window();
    h.state_mut().recorder.settings.mode = crate::keep::Mode::Pro;
    h.run_steps(2);
    h.get_by_role_and_label(Role::ComboBox, "Add an instrument").click();
    h.run_steps(3);
    click_on(&mut h, "Bass");
    h.run_steps(3);
    assert_eq!(h.state().project.tracks[2].name, "Bass");
    for size in [vec2(1040.0, 560.0) / crate::brand::SCALE, SCREEN] {
        h.set_size(size);
        h.run_steps(3);
        apart(&h, size, false);
    }
    let notes = |h: &Harness<'_, App>| clip(h, 2).notes.unwrap();
    let at = |h: &Harness<'_, App>, beat: f64, key: u8| { let (g, wide, top) = h.state().roll.as_ref().unwrap().drawn.unwrap(); pos2(g.left() + beat as f32 * wide, g.top() + (top - f32::from(key) - 0.5) * 15.0) };
    h.run_steps(40);
    for (beat, key) in [(0.1, 60), (1.1, 62)] {
        let p = at(&h, beat, key);
        click(&mut h, p);
        click(&mut h, p);
        h.run_steps(40);
    }
    let of = |h: &Harness<'_, App>| notes(h).iter().map(|n| (n.at, n.length, n.key)).collect::<Vec<_>>();
    assert_eq!(of(&h), [(0.0, 0.25, 60), (1.0, 0.25, 62)]);
    let (a, b) = (at(&h, 1.1, 62), at(&h, 2.13, 65));
    drag(&mut h, a, b);
    assert_eq!(of(&h)[1], (2.0, 0.25, 65));
    let (a, b) = (at(&h, 2.24, 65), at(&h, 2.99, 65));
    drag(&mut h, a, b);
    assert_eq!(of(&h)[1], (2.0, 1.0, 65));
    h.state_mut().undo();
    assert_eq!(of(&h)[1], (2.0, 0.25, 65), "a drag is one step");
    // The loudness of the first.
    let (g, _, _) = h.state().roll.as_ref().unwrap().drawn.unwrap();
    let foot = pos2(g.left() + 2.0, g.bottom() + 20.0);
    drag(&mut h, foot, foot + vec2(0.0, 30.0));
    assert!(notes(&h)[0].velocity < 50);
    press(&mut h, Modifiers::COMMAND, Key::A);
    press(&mut h, Modifiers::NONE, Key::ArrowUp);
    assert_eq!(of(&h).iter().map(|n| n.2).collect::<Vec<_>>(), [61, 66]);
    h.event(Event::Copy);
    h.run_steps(2);
    press(&mut h, Modifiers::NONE, Key::Delete);
    assert!(notes(&h).is_empty());
    h.event(Event::Paste("2 notes".into()));
    h.run_steps(2);
    assert_eq!(notes(&h).len(), 2);
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert!(h.state().roll.is_none());
    h.get_by_label("Clip Bass");
}

#[test]
fn a_keyboard_is_recorded_into_the_notes() {
    use dawcast_engine::Struck;
    let mut h = window();
    h.state_mut().add_instrument(dawcast_core::Instrument::Lead);
    h.run_steps(2);
    let key = |key, velocity, at| (Struck { at: 0, key, velocity, track: None }, Some(at));
    // A little early, held over the end, and one from the counting.
    h.state_mut().write_keys(0, 72_000.0, &[key(70, 90, -40_000), key(70, 0, -30_000), key(60, 90, -900), key(60, 0, 12_000), key(64, 80, 48_000)]);
    let c = clip(&h, 2);
    let notes: Vec<_> = c.notes.unwrap().iter().map(|n| (n.key, n.at, n.length)).collect();
    assert_eq!(notes, [(60, 0.0, 0.5), (64, 2.0, 1.0)]);
    assert_eq!(h.state().roll.as_ref().unwrap().chosen, [0, 1]);
    // From the wire to the roll, without a player: nothing has a place yet, so nothing is written.
    h.state_mut().hands.from = Some(0);
    h.state().hands.keys.start_take();
    h.state().hands.keys.message(&[0x90, 60, 100]);
    assert!(h.state().taking());
    h.state_mut().stop();
    assert!(!h.state().taking());
}

#[test]
fn the_tempo_changes_within_a_song() {
    let mut h = window();
    h.state_mut().recorder.settings.mode = crate::keep::Mode::Pro;
    h.state_mut().recorder.settings.bars = true;
    h.state_mut().add_instrument(dawcast_core::Instrument::Organ);
    h.state_mut().close_roll();
    let id = clip(&h, 2).id;
    h.state_mut().project.clip_mut(id).unwrap().length = 480_000;
    h.state_mut().seek(200_000, true);
    h.run_steps(2);
    click_on(&mut h, "Change tempo here");
    assert_eq!(h.state().project.tempos[0].bar, 2);
    apart(&h, SCREEN, false);
    let p = h.get_by_role_and_label(Role::SpinButton, "Tempo 2").rect().center();
    drag(&mut h, p, p - vec2(60.0, 0.0));
    let t = h.state().project.tempos[0].tempo;
    assert!(t.bpm < 100.0);
    // Twenty beats, of which eight are in the first tempo.
    let want = 192_000.0 + 12.0 * t.beat(48_000);
    assert!((clip(&h, 2).length as f64 - want).abs() < 2.0);
    click_on(&mut h, "Remove tempo 2");
    assert!(h.state().project.tempos.is_empty() && clip(&h, 2).length.abs_diff(480_000) < 3);
}

/// A server is added, asked about, and gets a file; a blog gets a draft.
#[test]
fn files_are_published() {
    use crate::publish::State;
    let mut h = window();
    click_on(&mut h, "Publishing mode");
    for size in [vec2(1040.0, 560.0) / crate::brand::SCALE, SCREEN] {
        h.set_size(size);
        h.run_steps(3);
        apart(&h, size, false);
    }
    let write = |h: &mut Harness<'_, App>, name: &str, text: &str| {
        h.get_by_role_and_label(if name == "Password" { Role::PasswordInput } else { Role::TextInput }, name).focus();
        h.run_steps(2);
        h.event(Event::Text(text.into()));
        h.run_steps(2);
    };
    click_on(&mut h, "Add a place");
    h.run_steps(3);
    apart(&h, SCREEN, true);
    click_on(&mut h, "Save place");
    h.get_by_label("Give the place a name");
    write(&mut h, "Name", "Home");
    write(&mut h, "Address", "example.com");
    write(&mut h, "User", "dave");
    click_on(&mut h, "Save place");
    h.get_by_label("Enter the password");
    write(&mut h, "Password", "hunter2");
    click_on(&mut h, "Save place");
    let places = &h.state().recorder.settings.places;
    assert_eq!((places.len(), places[0].port), (1, 22));
    assert!(!toml::to_string(&h.state().recorder.settings).unwrap().contains("hunter2"));

    h.state_mut().publishing.pretend = Some(|s, e| Ok(format!("https://example.com/{}/{}", s.name, e.post.title)));
    h.state_mut().publishing.offer(std::path::Path::new("/a/Mix.mp3"), "", String::new());
    h.run_steps(2);
    click_on(&mut h, "Send");
    h.run_steps(3);
    assert_eq!(h.state().publishing.entries[0].state, State::Waiting, "a server nobody knows is asked about first");
    click_on(&mut h, "Yes, it's mine");
    h.run_steps(4);
    assert_eq!(h.state().publishing.entries[0].state, State::Sent("https://example.com/Home/Mix".into()));
    apart(&h, SCREEN, false);

    // A post is a draft unless one chooses otherwise, each time.
    h.state_mut().recorder.settings.places[0].method = dawcast_publish::Method::WordPress;
    h.state_mut().publishing.pretend = Some(|_, e| if e.post.live { Ok(String::new()) } else { Err(anyhow::anyhow!("No room").into()) });
    h.state_mut().publishing.offer(std::path::Path::new("/a/Two.mp3"), "Second", "Hello".into());
    h.run_steps(2);
    apart(&h, SCREEN, false);
    click_on(&mut h, "Public");
    click_on(&mut h, "Send");
    h.run_steps(3);
    assert!(h.state().publishing.entries[1].post.live);
    h.state_mut().publishing.offer(std::path::Path::new("/a/Three.mp3"), "Third", "Hello".into());
    h.run_steps(2);
    click_on(&mut h, "Send");
    h.run_steps(3);
    let last = h.state().publishing.entries[2].clone();
    assert_eq!((last.post.live, last.state), (false, State::Failed("No room".into())));
    h.state_mut().publishing.pretend = Some(|_, _| Ok(String::new()));
    h.get_by_label("Try again Three.mp3").click();
    h.run_steps(4);
    assert!(matches!(h.state().publishing.entries[2].state, State::Sent(_)));
}

/// The stand-in for a driver is in the audio crate; here only what the panel offers.
#[test]
fn asio_devices_are_offered_for_the_guitar() {
    let mut h = window();
    h.state_mut().recorder.settings.mode = crate::keep::Mode::Guitar;
    h.state_mut().add_guitar(false);
    h.run_steps(3);
    assert!(h.query_by_label("Driver settings").is_none());
    h.state_mut().recorder.settings.output = Some("asio:{1}".into());
    h.run_steps(3);
    h.get_by_label("Driver settings");
    apart(&h, SCREEN, false);
}
