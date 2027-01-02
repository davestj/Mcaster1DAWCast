// SPDX-License-Identifier: GPL-3.0-or-later
//! Knobs and buttons in 3D.

use egui::{self, Color32, Key, PaintCallbackInfo, Rect, Response, Sense, Ui, vec2};
use egui_wgpu::{Callback, CallbackResources, CallbackTrait, RenderState, ScreenDescriptor};
use egui_wgpu::wgpu;

use crate::brand;

/// Most controls in one frame, and the bytes each has in the buffer.
const MOST: u32 = 512;
const STEP: u32 = 256;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Knob = 0,
    Play = 1,
    Stop = 2,
    Start = 3,
    Record = 4,
    Fader = 5,
    Plate = 6,
    Tube = 7,
    Switch = 8,
}

/// How a knob looks.
#[derive(Clone, Copy, PartialEq)]
pub enum Style {
    Chrome = 0,
    Pointer = 1,
    Rubber = 2,
    Ring = 3,
    Bakelite = 4,
}

struct Gpu {
    pipeline: wgpu::RenderPipeline,
    buffer: wgpu::Buffer,
    bind: wgpu::BindGroup,
}

/// Call once at startup.
pub fn install(state: &RenderState) {
    let d = &state.device;
    let shader = d.create_shader_module(wgpu::include_wgsl!("controls.wgsl"));
    let buffer = d.create_buffer(&wgpu::BufferDescriptor {
        label: Some("controls"),
        size: u64::from(MOST * STEP),
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let size = wgpu::BufferSize::new(48);
    let bindings = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("controls"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: true, min_binding_size: size },
            count: None,
        }],
    });
    let layout = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("controls"), bind_group_layouts: &[Some(&bindings)], ..Default::default() });
    let pipeline = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("controls"),
        layout: Some(&layout),
        vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: state.target_format,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });
    let bind = d.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("controls"),
        layout: &bindings,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &buffer, offset: 0, size }) }],
    });
    state.renderer.write().callback_resources.insert(Gpu { pipeline, buffer, bind });
    crate::stage::install(state);
}

struct Draw {
    slot: u32,
    data: [f32; 12],
}

impl CallbackTrait for Draw {
    fn prepare(&self, _: &wgpu::Device, queue: &wgpu::Queue, _: &ScreenDescriptor, _: &mut wgpu::CommandEncoder, all: &mut CallbackResources) -> Vec<wgpu::CommandBuffer> {
        if let Some(g) = all.get::<Gpu>() {
            let bytes: Vec<u8> = self.data.iter().flat_map(|f| f.to_ne_bytes()).collect();
            queue.write_buffer(&g.buffer, u64::from(self.slot * STEP), &bytes);
        }
        Vec::new()
    }

    fn paint(&self, _: PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, all: &CallbackResources) {
        if let Some(g) = all.get::<Gpu>() {
            pass.set_pipeline(&g.pipeline);
            pass.set_bind_group(0, &g.bind, &[self.slot * STEP]);
            pass.draw(0..3, 0..1);
        }
    }
}

/// The next free place in the buffer, counted anew in every pass.
fn slot(ctx: &egui::Context) -> u32 {
    let now = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let (pass, next) = d.get_temp_mut_or(egui::Id::unique("control slots"), (now, 0u32));
        if *pass != now {
            (*pass, *next) = (now, 0);
        }
        *next += 1;
        (*next - 1).min(MOST - 1)
    })
}

/// The front of a device, to be put behind what is on it.
pub fn plate(ctx: &egui::Context, rect: Rect, color: Color32) -> egui::Shape {
    let [red, green, blue, _] = color.to_normalized_gamma_f32();
    let data = [Kind::Plate as u8 as f32, rect.width(), rect.height(), 0.0, red, green, blue, 1.0, 1.0 / ctx.pixels_per_point(), 0.0, 0.0, 1.0];
    Callback::new_paint_callback(rect, Draw { slot: slot(ctx), data }).into()
}

/// A tube that glows from 0 to 1.
pub fn tube(ui: &Ui, rect: Rect, glow: f32) {
    let data = [Kind::Tube as u8 as f32, glow.clamp(0.0, 1.0), 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 2.0 / (rect.height() * ui.ctx().pixels_per_point()), 0.0, 0.0, rect.width() / rect.height()];
    ui.painter().add(Callback::new_paint_callback(rect, Draw { slot: slot(ui.ctx()), data }));
}

/// Up or down. True if it was clicked.
pub fn switch(ui: &mut Ui, on: bool, size: f32, name: &str, tip: &str) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let at = ui.ctx().animate_bool_with_time(r.id.with("lever"), on, 0.08);
    draw(ui, rect, Kind::Switch, at, &r, brand::WHITE, false, Style::Ring);
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, true, on, name));
    r.on_hover_text(tip).clicked()
}

#[allow(clippy::too_many_arguments)]
fn draw(ui: &Ui, rect: Rect, kind: Kind, value: f32, r: &Response, color: Color32, lit: bool, style: Style) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let hover = ui.ctx().animate_bool(r.id.with("hover"), r.hovered() || r.has_focus());
    let down = ui.ctx().animate_bool_with_time(r.id.with("down"), r.is_pointer_button_down_on(), 0.06);
    let [red, green, blue, _] = color.to_normalized_gamma_f32();
    let pixel = 2.24 / (rect.width() * ui.ctx().pixels_per_point());
    let data = [kind as u8 as f32, value, hover, down, red, green, blue, 1.0, pixel, f32::from(lit), style as u8 as f32, 1.0];
    ui.painter().add(Callback::new_paint_callback(rect, Draw { slot: slot(ui.ctx()), data }));
    if r.has_focus() {
        ui.painter().circle_stroke(rect.center(), rect.width() * 0.5, egui::Stroke::new(2.0, brand::GOLD));
    }
}

pub fn button(ui: &mut Ui, kind: Kind, size: f32, color: Color32, lit: bool, name: &str, tip: &str) -> Response {
    let (rect, r) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    draw(ui, rect, kind, 0.0, &r, color, lit, Style::Chrome);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    r.on_hover_text(tip)
}

pub struct Turn {
    pub changed: bool,
    /// A change begins here, which is when undo has to remember.
    pub begins: bool,
}

/// Drag up or down, or use the arrow keys; a double click brings back `normal`.
#[allow(clippy::too_many_arguments)]
pub fn knob(ui: &mut Ui, value: &mut f32, range: std::ops::RangeInclusive<f32>, normal: f32, size: f32, color: Color32, name: &str, shown: &str) -> Turn {
    styled_knob(ui, value, range, normal, size, (color, Style::Chrome), name, shown)
}

#[allow(clippy::too_many_arguments)]
pub fn styled_knob(ui: &mut Ui, value: &mut f32, range: std::ops::RangeInclusive<f32>, normal: f32, size: f32, (color, style): (Color32, Style), name: &str, shown: &str) -> Turn {
    let (rect, r) = ui.allocate_exact_size(vec2(size, size), Sense::click_and_drag());
    let (low, high) = (*range.start(), *range.end());
    let before = *value;
    if r.dragged() {
        let fine = if ui.input(|i| i.modifiers.shift) { 0.1 } else { 1.0 };
        *value -= r.drag_delta().y / 160.0 * (high - low) * fine;
    }
    if r.has_focus() {
        let steps = ui.input_mut(|i| {
            let mut n = |k| i.count_and_consume_key(egui::Modifiers::NONE, k) as f32;
            n(Key::ArrowUp) - n(Key::ArrowDown)
        });
        *value += steps * (high - low) / 100.0;
    }
    if r.double_clicked() {
        *value = normal;
    }
    *value = value.clamp(low, high);
    draw(ui, rect, Kind::Knob, (*value - low) / (high - low), &r, color, false, style);
    let now = f64::from(*value);
    r.widget_info(|| egui::WidgetInfo::slider(true, now, name));
    let changed = *value != before;
    let begins = r.drag_started() || changed && !r.dragged();
    r.on_hover_text(format!("{name}: {shown}\nDrag up or down, with Shift for small steps. Double click to reset."));
    Turn { changed, begins }
}

/// A knob that is a slide, with its loud end at the top.
pub fn fader(ui: &mut Ui, value: &mut f32, range: std::ops::RangeInclusive<f32>, normal: f32, size: egui::Vec2, name: &str, shown: &str) -> Turn {
    slide(ui, value, range, normal, size, (&[12, 6, 0, -6, -12, -24, -36, -48, -60], brand::BORDER, brand::NAVY), name, shown)
}

/// The same with its own scale: marks, their color and that of 0.
#[allow(clippy::too_many_arguments)]
pub fn slide(ui: &mut Ui, value: &mut f32, range: std::ops::RangeInclusive<f32>, normal: f32, size: egui::Vec2, (marks, line, zero): (&[i32], Color32, Color32), name: &str, shown: &str) -> Turn {
    let (rect, r) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let (low, high, before) = (*range.start(), *range.end(), *value);
    let way = size.y - size.x;
    if r.dragged() {
        let fine = if ui.input(|i| i.modifiers.shift) { 0.1 } else { 1.0 };
        *value -= r.drag_delta().y / way * (high - low) * fine;
    }
    if r.has_focus() {
        let steps = ui.input_mut(|i| {
            let mut n = |k| i.count_and_consume_key(egui::Modifiers::NONE, k) as f32;
            n(Key::ArrowUp) - n(Key::ArrowDown)
        });
        *value += steps * 0.5;
    }
    if r.double_clicked() {
        *value = normal;
    }
    *value = value.clamp(low, high);
    let y = |v: f32| rect.bottom() - size.x / 2.0 - (v - low) / (high - low) * way;
    let p = ui.painter();
    for db in marks.iter().copied() {
        let long = size.x * if db == 0 { 0.385 } else { 0.27 };
        p.hline(rect.center().x - long..=rect.center().x + long, y(db as f32), egui::Stroke::new(1.0, if db == 0 { zero } else { line }));
    }
    p.rect_filled(Rect::from_center_size(rect.center(), vec2((size.x * 0.1).max(3.0), size.y - 12.0)), 2.5, if line == brand::BORDER { brand::NAVY } else { Color32::BLACK });
    draw(ui, Rect::from_center_size(egui::pos2(rect.center().x, y(*value)), vec2(size.x, size.x)), Kind::Fader, 0.0, &r, brand::GOLD, false, Style::Chrome);
    let now = f64::from(*value);
    r.widget_info(|| egui::WidgetInfo::slider(true, now, name));
    let changed = *value != before;
    let begins = r.drag_started() || changed && !r.dragged();
    r.on_hover_text(format!("{name}: {shown}\nDrag up or down, with Shift for small steps. Double click to reset."));
    Turn { changed, begins }
}
