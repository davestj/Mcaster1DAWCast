// SPDX-License-Identifier: GPL-3.0-or-later
//! Windows of our own effects.

use dawcast_core::{Control, PluginFormat};
use eframe::egui::{self, pos2};

use crate::app::App;
use crate::mixer::Ask;
use crate::panels::{self, Live};
use crate::brand;

impl App {
    pub fn effect_windows(&mut self, ctx: &egui::Context) {
        for (n, id) in self.mixer.effects.clone().into_iter().enumerate() {
            let found = self.project.inserts().find(|i| i.id == id && i.format == PluginFormat::Mc1).cloned();
            let Some((insert, about)) = found.and_then(|i| mc1::find(&i.plugin).map(|a| (i, a))) else {
                self.mixer.effects.retain(|e| *e != id);
                continue;
            };
            let on = self.project.tracks.iter().find(|t| t.inserts.iter().any(|i| i.id == id)).map(|t| &t.name)
                .or_else(|| self.project.buses.iter().find(|b| b.inserts.iter().any(|i| i.id == id)).map(|b| &b.name));
            let title = format!("{} on {}", about.name, on.map_or("the master", String::as_str));
            let set = about.complete(&insert.values());
            // Where a line or a hand has them right now.
            let led: Vec<bool> = (0..set.len()).map(|n| self.moves(Control::Param(id, n as u32)) || self.writes()).collect();
            let old: Vec<f32> = set.iter().enumerate().map(|(n, v)| if led[n] { about.params[n].value(self.now(Control::Param(id, n as u32))) } else { *v }).collect();
            let (mut values, mut open, mut begins, mut bypass) = (old.clone(), true, false, false);
            let past: Vec<f32> = self.mixer.past.get(&id).into_iter().flatten().copied().collect();
            let live = Live { past: &past, seen: self.strip_meters().map_or([0.0; 16], |m| m.seen(id)), id };
            // Other tracks it could listen to.
            let others: Vec<(u64, String)> = self.project.tracks.iter().filter(|t| t.inserts.iter().all(|i| i.id != id)).map(|t| (t.id, t.name.clone()))
                .chain(self.project.buses.iter().filter(|b| b.inserts.iter().all(|i| i.id != id)).map(|b| (b.id, format!("Everyone on {}", b.name)))).collect();
            let mut key = insert.key.filter(|k| others.iter().any(|o| o.0 == *k));
            let old_key = key;
            let band = &mut self.mixer.band;
            let place = pos2(60.0 + n as f32 * 30.0, 96.0 + n as f32 * 30.0);
            egui::Window::new(title).id(egui::Id::unique(("effect", id))).open(&mut open).collapsible(false).resizable(false).default_pos(place).show(ctx, |ui| {
                ui.set_width(panels::width(about) + 28.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(about.about).color(brand::MUTED));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        bypass = ui.button(if insert.bypass { "Turn on" } else { "Bypass" }).on_hover_text("Hear the sound with or without this effect").clicked();
                        begins |= panels::presets(ui, about, &mut values);
                    });
                });
                if let Some(tip) = about.keyed {
                    ui.horizontal(|ui| {
                        ui.label("Listens to");
                        let name = |k: Option<u64>| others.iter().find(|o| Some(o.0) == k).map_or("Nothing", |o| o.1.as_str());
                        let r = egui::ComboBox::from_id_salt("key").width(220.0).truncate().selected_text(name(key)).show_ui(ui, |ui| {
                            for k in [None].into_iter().chain(others.iter().map(|o| Some(o.0))) {
                                ui.selectable_value(&mut key, k, name(k));
                            }
                        });
                        brand::name(ui, &r.response, "Listens to another track");
                        r.response.on_hover_text(tip);
                        if key.is_none() && about.id.ends_with("stinger") { ui.label(egui::RichText::new("Choose the track with the voice").color(brand::MUTED)); }
                    });
                }
                ui.add_space(4.0);
                begins |= panels::effect(ui, about, &mut values, &live, band);
            });
            if key != old_key {
                self.remember();
                self.project.inserts_mut().filter(|i| i.id == id).for_each(|i| i.key = key);
                self.changed();
            }
            if begins { self.remember() }
            if values != old {
                let (mut set, p) = (set, about.params);
                for n in (0..set.len()).filter(|n| values[*n] != old[*n]) {
                    if led[n] { self.steer(Control::Param(id, n as u32), p[n].place(old[n]), p[n].place(values[n])) } else { set[n] = values[n] }
                }
                self.project.inserts_mut().filter(|i| i.id == id).for_each(|i| i.set_values(&set));
                self.changed();
            }
            if bypass { self.carry_out(Ask::Bypass(id)) }
            if !open { self.mixer.effects.retain(|e| *e != id) }
        }
    }
}
