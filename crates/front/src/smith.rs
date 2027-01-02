// SPDX-License-Identifier: GPL-3.0-or-later
//! The front of GuitarSmith: the amp in its room, the microphones before its speaker, and the pedals.

use std::path::Path;
use std::sync::Arc;

use egui::{self, Align2, FontId, Pos2, Rect, Sense, Stroke, Ui, UiBuilder, pos2, vec2};
use mc1::smith::{BEFORE, EACH, PEDALS, PLACES, at, files::Sort, pedals, room};
use mc1::{About, Unit};

use crate::brand::{self, AMPS, PEDAL, ROOMS};
use crate::controls::{self, Style};
use crate::panels::{Live, Look, controls_in_row};
use crate::stage;

pub const WIDTH: f32 = 900.0;
const HIGH: f32 = 300.0;
const TABS: [(&str, &str); 3] = [
    ("Amp and room", "The amp, its cabinet and the room around it"),
    ("Microphones", "Move the microphones in front of the speaker"),
    ("Pedals", "Put pedals on the board and turn their knobs"),
];
/// Points for one place on the board.
const PLACE: f32 = WIDTH / 8.3;

type V3 = [f32; 3];
fn add(a: V3, b: V3) -> V3 { [a[0] + b[0], a[1] + b[1], a[2] + b[2]] }
fn sub(a: V3, b: V3) -> V3 { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] }
fn dot(a: V3, b: V3) -> f32 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn cross(a: V3, b: V3) -> V3 { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
fn unit(a: V3) -> V3 { let l = dot(a, a).sqrt(); a.map(|v| v / l) }

/// The middle of the speaker with the microphones. As in `stage.wgsl`.
fn speaker(cabinet: f32) -> V3 {
    [[0.0, 0.215, 0.0], [0.165, 0.225, 0.0], [0.165, 0.5375, 0.0], [0.0, 0.35, 0.0], [0.14, 0.47, 0.0]][(cabinet as usize).min(4)]
}

/// Where a place before the speaker is in the picture of the microphones. The eye is the one of `ray` in `stage.wgsl`.
fn seen(rect: Rect, speaker: V3, p: V3) -> Pos2 {
    let (eye, to) = (add(speaker, [0.62, 0.40, 1.05]), add(speaker, [0.0, -0.03, 0.14]));
    let f = unit(sub(to, eye));
    let r = unit(cross(f, [0.0, 1.0, 0.0]));
    let (u, w) = (cross(r, f), sub(p, eye));
    let by = rect.height() * 0.5 / (0.24 * dot(w, f));
    rect.center() + vec2(dot(w, r) * by, -dot(w, u) * by)
}

fn scene(view: usize, v: &[f32], moved: &[(usize, f32, f32)]) -> [[f32; 4]; stage::ROWS] {
    let turn = |n: usize| v[n] * 0.1;
    let mic = |n: usize| [v[n], v[n + 1] * 0.01, v[n + 2] * 0.001_25, v[n + 3].to_radians()];
    let which = v[at::ROOM] as usize;
    let size = which.checked_sub(1).and_then(|n| room::ALL.get(n)).map_or([40.0, 40.0, 12.0], |r| r.size);
    let color = |c: egui::Color32, more: f32| { let [r, g, b, _] = c.to_normalized_gamma_f32(); [r, g, b, more] };
    let (amp, air) = (&AMPS[(v[at::AMP] as usize).min(5)], &ROOMS[which.min(9)]);
    let mut d = [[0.0; 4]; stage::ROWS];
    d[0][0] = view as f32;
    // Only what is in the picture, so that the rest doesn't make it anew.
    if view < 2 {
        d[1] = [v[at::AMP], v[at::CABINET], v[at::ROOM], v[at::AMP_ON]];
        d[2] = [turn(2), turn(3), turn(4), turn(5)];
        d[3] = [turn(6), v[at::BLEND] * 0.01, if view == 0 { v[at::AWAY] } else { 0.0 }, 0.0];
        d[4] = mic(at::MIC_A);
        d[5] = mic(at::MIC_B);
        d[6] = [size[0], size[1], size[2], 0.0];
        d[7] = color(amp.cover, 0.0);
        d[8] = color(amp.cloth, 0.0);
        d[9] = color(amp.plate.face, 0.0);
        d[10] = color(air.wall, air.bricks);
        d[11] = color(air.floor, air.kind);
    } else {
        d[6] = [40.0, 40.0, 12.0, 0.0];
        for n in 0..PLACES {
            let s = &v[PEDALS + n * EACH..];
            let (_, off, foot) = moved.iter().find(|m| m.0 == n).copied().unwrap_or((n, 0.0, 0.0));
            d[12 + n * 2] = [s[0], s[1], off, foot];
            d[13 + n * 2] = color(PEDAL[(s[0] as usize).min(14)], 0.0);
        }
    }
    d
}

/// True if a change begins.
pub fn front(ui: &mut Ui, look: &Look, about: &About, v: &mut [f32], live: &Live<'_>, tab: &mut usize) -> bool {
    *tab = (*tab).min(2);
    let amp = &AMPS[(v[at::AMP] as usize).min(5)];
    ui.horizontal(|ui| {
        for (n, (name, tip)) in TABS.iter().enumerate() {
            let text = egui::RichText::new(*name).size(13.0).color(if *tab == n { look.plate.face } else { look.plate.ink });
            let b = egui::Button::new(text).fill(if *tab == n { look.plate.accent } else { look.plate.face }).stroke(Stroke::new(1.0, look.plate.accent)).selected(*tab == n);
            if ui.add(b).on_hover_text(*tip).clicked() { *tab = n }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            level(ui, look, "Out", live.seen[2], "How loud it comes out. Turn Output down if it reaches the end");
            level(ui, look, "Guitar", live.seen[1], "How strong the guitar comes in. Firm strumming should reach the middle; Guitar Level matches it");
        });
    });
    ui.add_space(4.0);
    let (rect, _) = ui.allocate_exact_size(vec2(WIDTH, HIGH), Sense::hover());
    let id = live.id.wrapping_mul(3).wrapping_add(*tab as u64);
    let mut begins = match *tab {
        0 => { stage::draw(ui, rect, id, scene(0, v, &[])); false }
        1 => microphones(ui, rect, id, v),
        _ => board(ui, rect, id, about, v, live),
    };
    ui.painter().rect_stroke(rect, 4.0, Stroke::new(1.5, egui::Color32::BLACK), egui::StrokeKind::Inside);
    // The knobs of the amp are on a plate like its own.
    let row = Rect::from_min_size(ui.cursor().min + vec2(0.0, 6.0), vec2(WIDTH, 104.0));
    let own = Look { plate: amp.plate, style: amp.style, ..*look };
    ui.scope_builder(UiBuilder::new().max_rect(row), |ui| {
        ui.set_min_size(row.size());
        let look = if *tab == 0 {
            let plate = controls::plate(ui.ctx(), row, own.plate.face);
            ui.painter().add(plate);
            &own
        } else { look };
        ui.visuals_mut().override_text_color = Some(look.plate.ink);
        match *tab {
            // Away from the screws.
            0 => begins |= ui.horizontal_top(|ui| {
                ui.add_space(14.0);
                ui.vertical(|ui| controls_in_row(ui, look, about, &[at::AMP, 2, 3, 4, 5, 6, at::AMP_ON, at::CABINET], v, 56.0, (WIDTH - 44.0) / 8.0)).inner
            }).inner,
            1 => begins |= controls_in_row(ui, look, about, &[8, 9, 10, 11, at::BLEND, 12, 13, 14, 15], v, 56.0, WIDTH / 9.0),
            _ => {
                ui.add_space(8.0);
                let row = Rect::from_min_size(ui.cursor().min, vec2(WIDTH, 60.0));
                for n in 0..PLACES {
                    let r = Rect::from_center_size(pos2(rect.center().x + (n as f32 - 3.5) * PLACE, row.center().y), vec2(PLACE - 6.0, 60.0));
                    {
                        let ui = &mut ui.new_child(UiBuilder::new().max_rect(r));
                        ui.vertical_centered(|ui| {
                            ui.label(egui::RichText::new(if n < BEFORE { format!("{} before the amp", n + 1) } else { format!("{} after the amp", n + 1 - BEFORE) }).size(10.5));
                            let old = v[PEDALS + n * EACH] as usize;
                            let r = ui.scope(|ui| {
                                ui.visuals_mut().override_text_color = None;
                                egui::ComboBox::from_id_salt(("pedal", n)).width(PLACE - 14.0).truncate().selected_text(egui::RichText::new(pedals::NAMES[old.min(14)]).size(11.0)).show_ui(ui, |ui| begins |= choose(ui, v, n)).response
                            }).inner;
                            brand::name(ui, &r, about.params[PEDALS + n * EACH].name);
                            r.on_hover_text("Which pedal stands here. Drag a pedal on the board to put it somewhere else");
                        });
                    }
                }
            }
        }
    });
    ui.add_space(4.0);
    begins |= controls_in_row(ui, look, about, &[at::LEVEL, at::ROOM, at::AWAY, at::ROOM_LEVEL, at::OUTPUT], v, 50.0, WIDTH / 5.0);
    begins | files_row(ui, about, v, live)
}

/// Numbers and names of files.
type Names = Arc<Vec<(u32, String)>>;

/// Amps and cabinets that the user has as files.
fn files_row(ui: &mut Ui, about: &About, v: &mut [f32], live: &Live<'_>) -> bool {
    const AGAIN: f64 = 1.0;
    let before = [at::CAPTURE, at::CAPTURE_IS, at::CABINET_FILE].map(|n| v[n]);
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.add_space(8.0);
        for (sort, n, wide, wrong) in [(Sort::Amps, at::CAPTURE, 190.0, live.seen[3]), (Sort::Cabinets, at::CABINET_FILE, 190.0, live.seen[4])] {
            // The folder is looked at once a second at most.
            let (id, now) = (egui::Id::unique(("mc1 files", n)), ui.input(|i| i.time));
            let kept: Option<(f64, Names)> = ui.data(|d| d.get_temp(id));
            let all = kept.filter(|k| (0.0..AGAIN).contains(&(now - k.0))).map(|k| k.1).unwrap_or_else(|| {
                let all = Arc::new(sort.all().into_iter().map(|f| (f.0, f.1)).collect::<Vec<_>>());
                ui.data_mut(|d| d.insert_temp(id, (now, all.clone())));
                all
            });
            let (name, number) = (about.params[n].name, v[n].round() as u32);
            let chosen = all.iter().find(|f| f.0 == number).map(|f| f.1.as_str());
            let text = if number == 0 { "None" } else { chosen.unwrap_or("File is missing") };
            let bad = number > 0 && (chosen.is_none() || wrong > 0.0);
            ui.label(egui::RichText::new(name).size(11.0));
            let r = ui.scope(|ui| {
                ui.visuals_mut().override_text_color = None;
                let text = egui::RichText::new(text).size(11.0);
                egui::ComboBox::from_id_salt(("file", n)).width(wide).truncate().selected_text(if bad { text.color(brand::RED) } else { text }).show_ui(ui, |ui| {
                    if ui.selectable_label(number == 0, "None").clicked() { v[n] = 0.0 }
                    for (k, name) in all.iter() {
                        if ui.selectable_label(*k == number, name).clicked() { v[n] = *k as f32 }
                    }
                    if ui.button("Open the folder").on_hover_text(format!("Put your files here:\n{}", sort.folder().display())).clicked() { open(&sort.folder()) }
                }).response
            }).inner;
            brand::name(ui, &r, name);
            let trouble = if !bad { "" } else if wrong == 2.0 { "\nThis file can't be used, so ours is heard" } else { "\nThe file isn't in its folder, so ours is heard" };
            r.on_hover_text(format!("{}{trouble}", about.params[n].about));
            if n == at::CAPTURE {
                let Unit::Choice(of) = about.params[at::CAPTURE_IS].unit else { continue };
                let is = (v[at::CAPTURE_IS].round() as usize).min(of.len() - 1);
                let r = ui.add_enabled_ui(number > 0, |ui| ui.scope(|ui| {
                    ui.visuals_mut().override_text_color = None;
                    egui::ComboBox::from_id_salt("capture is").width(110.0).truncate().selected_text(egui::RichText::new(of[is]).size(11.0)).show_ui(ui, |ui| {
                        for (k, name) in of.iter().enumerate() {
                            if ui.selectable_label(k == is, *name).clicked() { v[at::CAPTURE_IS] = k as f32 }
                        }
                    }).response
                }).inner).inner;
                brand::name(ui, &r, about.params[at::CAPTURE_IS].name);
                r.on_hover_text(about.params[at::CAPTURE_IS].about).on_disabled_hover_text("Choose a captured amp first");
                ui.add_space(8.0);
            }
        }
    });
    before != [at::CAPTURE, at::CAPTURE_IS, at::CABINET_FILE].map(|n| v[n])
}

/// Shows a folder in the system's own window.
fn open(folder: &Path) {
    let _ = std::fs::create_dir_all(folder);
    let with = if cfg!(target_os = "macos") { "open" } else if cfg!(windows) { "explorer" } else { "xdg-open" };
    let folder = folder.to_path_buf();
    // Waited for elsewhere, or the finished program stays in the system's list.
    std::thread::spawn(move || { let _ = std::process::Command::new(with).arg(folder).status(); });
}

fn level(ui: &mut Ui, look: &Look, name: &str, peak: f32, tip: &str) {
    let (r, answer) = ui.allocate_exact_size(vec2(150.0, 18.0), Sense::hover());
    let bar = Rect::from_min_max(pos2(r.left() + 46.0, r.top() + 4.0), r.max - vec2(0.0, 4.0));
    let p = ui.painter();
    p.text(r.left_center(), Align2::LEFT_CENTER, name, FontId::proportional(11.0), look.plate.ink);
    p.rect_filled(bar, 3.0, brand::SCREEN);
    let place = |db: f32| ((db + 48.0) / 48.0).clamp(0.0, 1.0);
    let much = place(20.0 * peak.max(1e-6).log10());
    let color = if peak > 1.0 { brand::RED } else if much > place(-6.0) { brand::GOLD } else { brand::GREEN };
    p.rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * much, bar.height())), 3.0, color);
    p.vline(bar.left() + bar.width() * 0.5, bar.y_range(), Stroke::new(1.0, brand::ON_NAVY));
    answer.on_hover_text(tip);
}

/// The list of pedals for one place.
fn choose(ui: &mut Ui, v: &mut [f32], n: usize) -> bool {
    let mut begins = false;
    for (k, p) in pedals::ALL.iter().enumerate() {
        if ui.selectable_label(v[PEDALS + n * EACH] as usize == k, p.name).on_hover_text(p.about).clicked() {
            v[PEDALS + n * EACH..][..EACH].copy_from_slice(&[k as f32, 1.0, 5.0, 5.0, 5.0]);
            begins = true;
            ui.close();
        }
    }
    begins
}

/// How far behind its front the middle of a microphone is: some are held upright.
fn behind(kind: f32) -> f32 {
    if kind == 0.0 || kind == 3.0 { 0.07 } else { 0.02 }
}

fn microphones(ui: &mut Ui, rect: Rect, id: u64, v: &mut [f32]) -> bool {
    let mut begins = false;
    let middle = speaker(v[at::CABINET]);
    for (name, n, side) in [("Microphone A", at::MIC_A, 1.0), ("Microphone B", at::MIC_B, -1.0)] {
        let place = |away: f32, aside: f32| add(middle, [aside * 0.001_25 * side, 0.0, away * 0.01]);
        let (away, aside) = (v[n + 1], v[n + 2]);
        let angle = v[n + 3].to_radians();
        let back = behind(v[n]);
        let body = seen(rect, middle, add(place(away, aside), [back * angle.sin() * side, 0.0, back * angle.cos()]));
        let r = ui.interact(Rect::from_center_size(body, vec2(54.0, 46.0)).intersect(rect), ui.scope_id().with(name), Sense::drag());
        brand::name(ui, &r, name);
        if r.drag_started() { begins = true }
        if r.dragged() {
            // How far the picture of it goes for a step to the side and one forwards, turned round.
            let here = seen(rect, middle, place(away, aside));
            let (x, z) = (seen(rect, middle, place(away, aside + 1.0)) - here, seen(rect, middle, place(away + 1.0, aside)) - here);
            let (d, whole) = (r.drag_delta(), x.x * z.y - x.y * z.x);
            if whole.abs() > 1e-4 {
                v[n + 2] = (aside + (d.x * z.y - d.y * z.x) / whole).clamp(0.0, 100.0);
                v[n + 1] = (away + (d.y * x.x - d.x * x.y) / whole).clamp(1.0, 100.0);
            }
        }
        if r.hovered() || r.dragged() {
            ui.ctx().set_cursor_icon(if r.dragged() { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
        }
        r.on_hover_text(format!("{name}: {}\n{:.0} cm away, {:.0}% to the edge\nDrag it", mc1::smith::MICS[(v[n] as usize).min(4)], v[n + 1], v[n + 2]));
    }
    stage::draw(ui, rect, id, scene(1, v, &[]));
    for (text, n, side) in [("A", at::MIC_A, 1.0), ("B", at::MIC_B, -1.0)] {
        let (back, high) = (behind(v[n]), [0.045, 0.085, 0.065, 0.075, 0.075][(v[n] as usize).min(4)]);
        let end = seen(rect, middle, add(middle, [(v[n + 2] * 0.001_25 + back * v[n + 3].to_radians().sin()) * side, high, v[n + 1] * 0.01 + back]));
        let on = if side > 0.0 { v[at::BLEND] < 99.5 } else { v[at::BLEND] > 0.5 };
        let p = ui.painter_at(rect);
        let at = end + vec2(0.0, -12.0);
        p.circle(at, 10.0, if on { brand::GOLD } else { brand::BORDER }, Stroke::new(1.0, brand::NAVY));
        p.text(at, Align2::CENTER_CENTER, text, FontId::proportional(12.0), brand::NAVY);
    }
    begins
}

fn board(ui: &mut Ui, rect: Rect, id: u64, about: &About, v: &mut [f32], live: &Live<'_>) -> bool {
    let mut begins = false;
    // A place on the board: across in places, up, and over it.
    let spot = |x: f32, y: f32, z: f32| rect.center() + vec2(x, -(y + 0.3145 * z - 0.16)) * PLACE;
    let mut moved: Vec<(usize, f32, f32)> = Vec::new();
    let mut swap = None;
    // First the hands, then the picture, then what lies on it.
    for n in 0..PLACES {
        let x = n as f32 - 3.5;
        let body = Rect::from_center_size(spot(x, 0.0, 0.16), vec2(0.78, 1.66) * PLACE);
        let full = v[PEDALS + n * EACH] as usize != 0;
        if !full {
            let r = ui.interact(body, ui.scope_id().with(("place", n)), Sense::click());
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Add pedal at {}", n + 1)));
            let r = r.on_hover_text("Click to put a pedal here").on_hover_cursor(egui::CursorIcon::PointingHand);
            egui::Popup::menu(&r).show(|ui| begins |= choose(ui, v, n));
            continue;
        }
        let r = ui.interact(body, ui.scope_id().with(("place", n)), Sense::drag());
        brand::name(ui, &r, &format!("{} at {}", pedals::NAMES[(v[PEDALS + n * EACH] as usize).min(14)], n + 1));
        let way = r.id.with("way");
        // From where it was taken, which the pointer forgets when it lets go.
        if r.drag_started() && let Some(from) = ui.input(|i| i.pointer.press_origin()) { ui.data_mut(|d| { d.insert_temp(way, from.x); }); }
        let from = ui.data(|d| d.get_temp::<f32>(way));
        let total = ui.input(|i| i.pointer.latest_pos()).zip(from).map_or(0.0, |(p, from)| (p.x - from) / PLACE).clamp(-(n as f32), (PLACES - 1 - n) as f32);
        if r.dragged() { moved.push((n, total, 0.0)) }
        if r.drag_stopped() && total.round() != 0.0 { swap = Some((n, (n as f32 + total.round()) as usize)) }
        if r.hovered() || r.dragged() { ui.ctx().set_cursor_icon(if r.dragged() { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab }) }
        r.on_hover_text(pedals::ALL[(v[PEDALS + n * EACH] as usize).min(14)].about);
        let foot = ui.interact(Rect::from_center_size(spot(x, -0.57, 0.25), vec2(0.36, 0.32) * PLACE), ui.scope_id().with(("foot", n)), Sense::click());
        let on = v[PEDALS + n * EACH + 1] > 0.5;
        foot.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, true, on, about.params[PEDALS + n * EACH + 1].name));
        if foot.is_pointer_button_down_on() { moved.push((n, 0.0, 1.0)) }
        if foot.on_hover_text(if on { "Step on it to turn it off" } else { "Step on it to turn it on" }).clicked() {
            v[PEDALS + n * EACH + 1] = if on { 0.0 } else { 1.0 };
            begins = true;
        }
    }
    stage::draw(ui, rect, id, scene(2, v, &moved));
    for n in 0..PLACES {
        let kind = (v[PEDALS + n * EACH] as usize).min(14);
        let x = n as f32 - 3.5 + moved.iter().find(|m| m.0 == n).map_or(0.0, |m| m.1);
        if kind == 0 {
            ui.painter().text(spot(x, 0.0, 0.0), Align2::CENTER_CENTER, "+", FontId::proportional(30.0), brand::ON_NAVY);
            continue;
        }
        let pedal = &pedals::ALL[kind];
        let ink = brand::ink_on(PEDAL[kind]);
        ui.painter().text(spot(x, -0.30, 0.18), Align2::CENTER_CENTER, pedal.name, FontId::proportional(12.5), ink);
        for (k, (name, (kx, ky))) in pedal.knobs.iter().zip([(-0.185, 0.50), (0.185, 0.50), (0.0, 0.07)]).enumerate() {
            if name.is_empty() { continue }
            let i = PEDALS + n * EACH + 2 + k;
            let c = spot(x + kx, ky, 0.18);
            let r = Rect::from_center_size(c, vec2(36.0, 36.0));
            {
                // A place of its own that doesn't push what follows.
                let ui = &mut ui.new_child(UiBuilder::new().max_rect(r));
                let mut at = v[i] * 0.1;
                let style = [Style::Rubber, Style::Pointer, Style::Bakelite][kind % 3];
                let t = controls::styled_knob(ui, &mut at, 0.0..=1.0, 0.5, 36.0, (brand::GOLD, style), about.params[i].name, &format!("{name} of the {}, {:.1}", pedal.name, v[i]));
                if t.changed { v[i] = at * 10.0 }
                begins |= t.begins;
            }
            ui.painter().text(c + vec2(0.0, 23.0), Align2::CENTER_CENTER, name, FontId::proportional(9.5), ink);
        }
        if kind == 1 { tuner(ui, Rect::from_center_size(spot(x, 0.24, 0.18), vec2(74.0, 76.0)), live.seen[0], v[PEDALS + n * EACH + 1] > 0.5) }
    }
    if let Some((from, to)) = swap {
        begins = true;
        let (low, high) = (from.min(to), from.max(to));
        let part = &mut v[PEDALS + low * EACH..PEDALS + (high + 1) * EACH];
        if from < to { part.rotate_left(EACH) } else { part.rotate_right(EACH) }
    }
    begins
}

/// The note and how far it is off.
fn tuner(ui: &Ui, rect: Rect, hertz: f32, on: bool) {
    const NOTES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
    let p = ui.painter_at(rect);
    p.rect(rect, 5.0, brand::SCREEN, Stroke::new(1.0, egui::Color32::BLACK), egui::StrokeKind::Inside);
    if !on || hertz < 20.0 {
        p.text(rect.center(), Align2::CENTER_CENTER, if on { "Play" } else { "Off" }, FontId::proportional(13.0), brand::ON_NAVY);
        return;
    }
    let note = 69.0 + 12.0 * (hertz / 440.0).log2();
    let (whole, off) = (note.round(), (note - note.round()) * 100.0);
    let fine = off.abs() < 3.0;
    let color = if fine { brand::GREEN } else { brand::GOLD };
    p.text(rect.center_top() + vec2(0.0, 24.0), Align2::CENTER_CENTER, NOTES[whole.rem_euclid(12.0) as usize], FontId::proportional(28.0), color);
    p.text(rect.center_bottom() - vec2(0.0, 9.0), Align2::CENTER_CENTER, format!("{off:+.0} cents"), FontId::proportional(10.5), brand::ON_NAVY);
    let y = rect.bottom() - 26.0;
    p.hline(rect.left() + 8.0..=rect.right() - 8.0, y, Stroke::new(1.0, brand::ON_NAVY));
    p.vline(rect.center().x, y - 6.0..=y + 6.0, Stroke::new(1.0, brand::ON_NAVY));
    p.circle_filled(pos2(rect.center().x + off / 50.0 * (rect.width() * 0.5 - 8.0), y), 4.5, color);
}
