// SPDX-License-Identifier: GPL-3.0-or-later
//! Draws the 3D scenes of GuitarSmith. Each is kept as a picture and only made again when something in it changed.

use std::collections::HashMap;
use std::sync::Mutex;

use egui::{PaintCallbackInfo, Rect, Ui};
use egui_wgpu::wgpu;
use egui_wgpu::{Callback, CallbackResources, CallbackTrait, RenderState, ScreenDescriptor};

/// Four numbers each: see `Stage` in `stage.wgsl`.
pub const ROWS: usize = 28;
/// Pictures that are kept.
const MOST: usize = 9;

struct Picture {
    data: [[f32; 4]; ROWS],
    size: [u32; 2],
    view: wgpu::TextureView,
    buffer: wgpu::Buffer,
    scene: wgpu::BindGroup,
    shown: wgpu::BindGroup,
}

struct Gpu {
    format: wgpu::TextureFormat,
    make: wgpu::RenderPipeline,
    show: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    all: Mutex<HashMap<u64, Picture>>,
}

pub(crate) fn install(state: &RenderState) {
    let d = &state.device;
    let shader = d.create_shader_module(wgpu::include_wgsl!("stage.wgsl"));
    let pipeline = |entry: &str| d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("stage"),
        layout: None,
        vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some(entry), compilation_options: Default::default(), targets: &[Some(state.target_format.into())] }),
        multiview_mask: None,
        cache: None,
    });
    let sampler = d.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
    let gpu = Gpu { format: state.target_format, make: pipeline("fs"), show: pipeline("show"), sampler, all: Mutex::default() };
    state.renderer.write().callback_resources.insert(gpu);
}

struct Draw {
    id: u64,
    data: [[f32; 4]; ROWS],
    size: [u32; 2],
}

impl Gpu {
    fn picture(&self, d: &wgpu::Device, want: &Draw) -> Picture {
        let texture = d.create_texture(&wgpu::TextureDescriptor {
            label: Some("stage"),
            size: wgpu::Extent3d { width: want.size[0], height: want.size[1], depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let buffer = d.create_buffer(&wgpu::BufferDescriptor { label: Some("stage"), size: (ROWS * 16) as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let scene = d.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("stage"), layout: &self.make.get_bind_group_layout(0), entries: &[wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() }] });
        let shown = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("stage"),
            layout: &self.show.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&view) }, wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) }],
        });
        Picture { data: [[f32::NAN; 4]; ROWS], size: want.size, view, buffer, scene, shown }
    }
}

impl CallbackTrait for Draw {
    fn prepare(&self, device: &wgpu::Device, queue: &wgpu::Queue, _: &ScreenDescriptor, _: &mut wgpu::CommandEncoder, all: &mut CallbackResources) -> Vec<wgpu::CommandBuffer> {
        let Some(g) = all.get::<Gpu>() else { return Vec::new() };
        let Ok(mut all) = g.all.lock() else { return Vec::new() };
        if all.get(&self.id).is_none_or(|p| p.size != self.size) {
            if all.len() >= MOST { all.clear() }
            all.insert(self.id, g.picture(device, self));
        }
        let Some(p) = all.get_mut(&self.id).filter(|p| p.data != self.data) else { return Vec::new() };
        p.data = self.data;
        let bytes: Vec<u8> = self.data.as_flattened().iter().flat_map(|f| f.to_ne_bytes()).collect();
        queue.write_buffer(&p.buffer, 0, &bytes);
        // Sent at once: a frame that is never shown would take the picture with it.
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("stage"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &p.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&g.make);
        pass.set_bind_group(0, &p.scene, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        queue.submit([encoder.finish()]);
        Vec::new()
    }

    fn paint(&self, _: PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, all: &CallbackResources) {
        let Some(g) = all.get::<Gpu>() else { return };
        let Ok(all) = g.all.lock() else { return };
        if let Some(p) = all.get(&self.id) {
            pass.set_pipeline(&g.show);
            pass.set_bind_group(0, &p.shown, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

/// Fills in the first row itself, except for the view.
pub fn draw(ui: &Ui, rect: Rect, id: u64, mut data: [[f32; 4]; ROWS]) {
    let size = [rect.width(), rect.height()].map(|v| ((v * ui.ctx().pixels_per_point()).round() as u32).clamp(8, 4_096));
    // Rough while a hand moves something, so that it follows at once on slow computers too.
    let fine = if ui.input(|i| i.pointer.any_down()) { 1.0 } else { 2.0 };
    data[0] = [data[0][0], rect.width() / rect.height(), 1.0 / size[1] as f32, fine];
    ui.painter().add(Callback::new_paint_callback(rect, Draw { id, data, size }));
}
