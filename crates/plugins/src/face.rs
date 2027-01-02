// SPDX-License-Identifier: GPL-3.0-or-later
//! What a window shows: the same front as in our own program. Which system the window belongs to is the business of `window`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Event, Modifiers, MouseWheelUnit, PointerButton, Pos2, Rect, Ui, Vec2, pos2, vec2};
use egui_wgpu::{RenderState, RendererOptions, ScreenDescriptor, WgpuConfiguration};
use front::panels::{self, Live, MOMENTS};
use front::{brand, controls};
use mc1::About;

use crate::Core;

/// Around the front.
const MARGIN: i8 = 10;

/// What a hand does. Hosts write it down as automation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Touch {
    Begin,
    /// To this place, from 0 to 1.
    Turn(f32),
    End,
}

/// Told about every change made in the window. `None` is the bypass.
pub type Hands = Box<dyn Fn(Option<usize>, Touch)>;

pub struct Face {
    core: Arc<Core>,
    hands: Hands,
    ctx: egui::Context,
    state: RenderState,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    /// Pixels for each of the system's points.
    scale: f32,
    events: Vec<Event>,
    pointer: Pos2,
    begun: Instant,
    due: Instant,
    past: Vec<f32>,
    shown: (Vec<f32>, bool, [f32; 16]),
    band: usize,
    held: Vec<usize>,
    broken: bool,
}

fn draw(ui: &mut Ui, core: &Core, values: &mut Vec<f32>, bypass: &mut bool, live: &Live<'_>, band: &mut usize) -> f32 {
    let about = core.about;
    let r = egui::Frame::new().inner_margin(egui::Margin::same(MARGIN)).show(ui, |ui| {
        ui.set_width(panels::width(about) + 28.0);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(about.about).color(brand::MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(if *bypass { "Turn on" } else { "Bypass" }).on_hover_text("Hear the sound with or without this effect").clicked() { *bypass = !*bypass }
                panels::presets(ui, about, values);
            });
        });
        if let Some(tip) = about.keyed {
            ui.label(egui::RichText::new("Listens to the sound that your program sends to its side input").color(brand::MUTED)).on_hover_text(tip);
        }
        ui.add_space(4.0);
        panels::effect(ui, about, values, live, band);
    });
    r.response.rect.height()
}

/// How large the window has to be, in the system's points.
pub fn size(about: &'static About) -> (f32, f32) {
    let (ctx, core) = (egui::Context::default(), Core::new(about));
    brand::apply(&ctx);
    let wide = panels::width(about) + 28.0 + 2.0 * f32::from(MARGIN);
    let mut high = 0.0;
    // Fonts and the zoom are there from the second time on.
    for _ in 0..3 {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(wide, 2_000.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| high = draw(ui, &core, &mut core.values(), &mut false, &Live { past: &[], seen: [0.0; 16], id: 0 }, &mut 0));
        out.textures_delta.clear();
    }
    ((wide * brand::SCALE).ceil(), (high * brand::SCALE).ceil())
}

impl Face {
    /// `pixels` is the size of the window.
    pub fn new(core: Arc<Core>, hands: Hands, instance: wgpu::Instance, surface: wgpu::Surface<'static>, pixels: (u32, u32), scale: f32) -> Option<Self> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Self::make(core, hands, instance, surface, pixels, scale))).ok()?
    }

    fn make(core: Arc<Core>, hands: Hands, instance: wgpu::Instance, surface: wgpu::Surface<'static>, pixels: (u32, u32), scale: f32) -> Option<Self> {
        let state = pollster::block_on(RenderState::create(&WgpuConfiguration::default(), &instance, Some(&surface), RendererOptions::default())).inspect_err(|e| eprintln!("MC1: {e}")).ok()?;
        controls::install(&state);
        let mut config = surface.get_default_config(&state.adapter, pixels.0.max(1), pixels.1.max(1))?;
        config.format = state.target_format;
        // The host's own windows must never wait for this one.
        config.present_mode = wgpu::PresentMode::AutoNoVsync;
        surface.configure(&state.device, &config);
        let ctx = egui::Context::default();
        brand::apply(&ctx);
        let now = Instant::now();
        let shown = (core.values(), core.bypass(), [0.0; 16]);
        Some(Self { core, hands, ctx, state, surface, config, scale, events: Vec::new(), pointer: Pos2::ZERO, begun: now, due: now, past: Vec::new(), shown, band: 0, held: Vec::new(), broken: false })
    }

    /// Only macOS moves a window between screens with different pixels without a new size.
    #[cfg(target_os = "macos")]
    pub fn resize(&mut self, pixels: (u32, u32), scale: f32) {
        if (self.config.width, self.config.height, self.scale) == (pixels.0, pixels.1, scale) || pixels.0 == 0 || pixels.1 == 0 { return }
        (self.config.width, self.config.height, self.scale) = (pixels.0, pixels.1, scale);
        self.surface.configure(&self.state.device, &self.config);
        self.due = Instant::now();
    }

    /// From the system's points, counted from the top left.
    fn place(x: f32, y: f32) -> Pos2 {
        pos2(x / brand::SCALE, y / brand::SCALE)
    }

    pub fn moved(&mut self, x: f32, y: f32) {
        self.pointer = Self::place(x, y);
        self.events.push(Event::PointerMoved(self.pointer));
    }

    pub fn pressed(&mut self, x: f32, y: f32, button: PointerButton, pressed: bool, modifiers: Modifiers) {
        self.pointer = Self::place(x, y);
        self.events.push(Event::PointerMoved(self.pointer));
        self.events.push(Event::PointerButton { pos: self.pointer, button, pressed, modifiers });
    }

    pub fn left(&mut self) {
        self.events.push(Event::PointerGone);
    }

    /// `points` if it comes from a trackpad, or else whole steps of a wheel.
    pub fn wheel(&mut self, by: Vec2, points: bool, modifiers: Modifiers) {
        let unit = if points { MouseWheelUnit::Point } else { MouseWheelUnit::Line };
        self.events.push(Event::MouseWheel { unit, delta: by, phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown, modifiers });
    }

    /// Call it about sixty times a second. It draws only if something has changed.
    pub fn tick(&mut self) {
        let (seen, down) = self.core.sees();
        let quiet = self.past.iter().all(|v| *v == 0.0) && down == 0.0;
        self.past.push(down);
        if self.past.len() > MOMENTS { self.past.remove(0); }
        let now = (self.core.values(), self.core.bypass(), seen);
        if quiet && self.events.is_empty() && now == self.shown && Instant::now() < self.due { return }
        self.shown = now;
        // A fault in here must never take the host down with it.
        if !self.broken { self.broken = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.paint())).is_err() }
    }

    fn paint(&mut self) {
        let (core, old, was) = (self.core.clone(), self.shown.0.clone(), self.shown.1);
        let (mut values, mut bypass) = (old.clone(), was);
        let live = Live { past: &self.past, seen: self.shown.2, id: Arc::as_ptr(&core) as u64 };
        let per_point = self.scale * brand::SCALE;
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(self.config.width as f32, self.config.height as f32) / per_point)),
            time: Some(self.begun.elapsed().as_secs_f64()),
            max_texture_side: Some(self.state.device.limits().max_texture_dimension_2d as usize),
            events: std::mem::take(&mut self.events),
            ..Default::default()
        };
        if let Some(v) = input.viewports.get_mut(&input.viewport_id) { v.native_pixels_per_point = Some(self.scale) }
        let band = &mut self.band;
        let mut out = self.ctx.run_ui(input, |ui| { draw(ui, &core, &mut values, &mut bypass, &live, band); });
        self.tell(&old, &values, was, bypass);
        let delay = out.viewport_output.values().map(|v| v.repaint_delay).min().unwrap_or(Duration::MAX);
        self.due = Instant::now() + delay.min(Duration::from_secs(3_600));

        let triangles = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        let (device, queue) = (&self.state.device, &self.state.queue);
        let mut renderer = self.state.renderer.write();
        for (id, changes) in &out.textures_delta.set {
            for change in changes { renderer.update_texture(device, queue, *id, change) }
        }
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => Some(f),
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(device, &self.config);
                self.due = Instant::now();
                None
            }
            // Nobody can see it. Later, somebody may.
            _ => {
                self.due = self.due.min(Instant::now() + Duration::from_millis(250));
                None
            }
        };
        if let Some(frame) = frame {
            let to = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
            let screen = ScreenDescriptor { size_in_pixels: [self.config.width, self.config.height], pixels_per_point: out.pixels_per_point };
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            let before = renderer.update_buffers(device, queue, &mut encoder, &triangles, &screen);
            let [r, g, b, _] = egui::Rgba::from(brand::LIGHT).to_array();
            let back = if self.config.format.is_srgb() { [r, g, b].map(f64::from) } else { let c = brand::LIGHT; [c.r(), c.g(), c.b()].map(|v| f64::from(v) / 255.0) };
            {
                let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("front"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &to,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: back[0], g: back[1], b: back[2], a: 1.0 }), store: wgpu::StoreOp::Store },
                    })],
                    ..Default::default()
                });
                renderer.render(&mut pass.forget_lifetime(), &triangles, &screen);
            }
            queue.submit(before.into_iter().chain([encoder.finish()]));
            queue.present(frame);
        }
        for id in &out.textures_delta.free { renderer.free_texture(id) }
        out.textures_delta.clear();
    }

    /// Carries out what was done and tells the host about it, as one movement from the press to the release.
    fn tell(&mut self, old: &[f32], new: &[f32], was: bool, bypass: bool) {
        for (n, v) in new.iter().enumerate().filter(|(n, v)| old[*n] != **v) {
            if !self.held.contains(&n) {
                self.held.push(n);
                (self.hands)(Some(n), Touch::Begin);
            }
            self.core.set(n, *v);
            (self.hands)(Some(n), Touch::Turn(self.core.about.params[n].place(*v)));
        }
        if !self.ctx.input(|i| i.pointer.any_down()) { self.held.drain(..).for_each(|n| (self.hands)(Some(n), Touch::End)) }
        if bypass != was {
            self.core.set_bypass(bypass);
            for t in [Touch::Begin, Touch::Turn(f32::from(u8::from(bypass))), Touch::End] { (self.hands)(None, t) }
        }
        // What was just done is no news from outside.
        self.shown.0 = self.core.values();
        self.shown.1 = bypass;
    }
}
