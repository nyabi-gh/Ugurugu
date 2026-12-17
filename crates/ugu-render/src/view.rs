// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Shows the document on the GPU: changed document pixels are uploaded as
//! they are, and the shader maps each screen pixel to a document pixel by
//! the view's scale, offset, rotation and mirroring. At 100% and above a
//! screen pixel shows one document pixel; below, neighbouring pixels are
//! blended. From
//! `GRID_SCALE` up, a grid can mark the document pixels (decisions.md M5-17).

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use vello_cpu::Pixmap;

use crate::raster::PixelRect;

const SHADER: &str = r"
struct View {
    // Screen pixels of the document's top-left corner, and screen pixels
    // per document pixel.
    offset: vec2<f32>,
    scale: f32,
    blended: f32,
    size: vec2<f32>,
    // Above 0.5, the pixel grid shows.
    grid: f32,
    _pad: f32,
    workspace: vec4<f32>,
    // Cosine and sine of the rotation, and -1 when mirrored.
    turn: vec4<f32>,
}

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var document: texture_2d<f32>;
@group(0) @binding(2) var blend: sampler;

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    // One triangle over the viewport.
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(corner * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
}

@fragment
fn fragment(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let v = (position.xy - view.offset) / view.scale;
    let at = vec2<f32>(
        view.turn.z * (view.turn.x * v.x + view.turn.y * v.y),
        view.turn.x * v.y - view.turn.y * v.x,
    );
    if (any(at < vec2<f32>(0.0)) || any(at >= view.size)) {
        return view.workspace;
    }
    var ink: vec4<f32>;
    if (view.blended > 0.5) {
        ink = textureSampleLevel(document, blend, at / view.size, 0.0);
    } else {
        ink = textureLoad(document, vec2<i32>(floor(at)), 0);
    }
    // A transparent background shows a checkerboard of 8 screen pixels.
    let cell = vec2<i32>(floor(position.xy / 8.0));
    let light = select(0.8, 1.0, ((cell.x + cell.y) & 1) == 0);
    var color = ink + vec4<f32>(light, light, light, 1.0) * (1.0 - ink.a);
    // A screen pixel wide along each document pixel's top and left edges.
    let inside = fract(at) * view.scale;
    if (view.grid > 0.5 && (inside.x < 1.0 || inside.y < 1.0)) {
        color = vec4<f32>(mix(color.rgb, vec3<f32>(0.5), 0.35), 1.0);
    }
    return color;
}
";

/// Where the document sits on screen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Placement {
    /// Target pixels of the document's top-left corner.
    pub offset: [f32; 2],
    /// Target pixels per document pixel.
    pub scale: f32,
    /// Clockwise on screen, in degrees.
    pub angle: f32,
    /// Flipped left to right before it is turned.
    pub mirrored: bool,
}

impl Placement {
    /// Upright and unmirrored.
    pub fn new(offset: [f32; 2], scale: f32) -> Self {
        Self {
            offset,
            scale,
            ..Self::default()
        }
    }

    /// The cosine and sine of `angle`, exactly 1 and 0 when upright.
    fn turn(self) -> [f64; 2] {
        if self.angle == 0.0 {
            return [1.0, 0.0];
        }
        let radians = f64::from(self.angle).to_radians();
        [radians.cos(), radians.sin()]
    }

    /// From document pixels to target pixels by rows, `[a, b, c, d, e, f]`
    /// for `x' = a x + b y + c` and `y' = d x + e y + f`.
    pub fn affine(self) -> [f64; 6] {
        let [cos, sin] = self.turn();
        let scale = f64::from(self.scale);
        let flip = if self.mirrored { -1.0 } else { 1.0 };
        [
            scale * flip * cos,
            -scale * sin,
            f64::from(self.offset[0]),
            scale * flip * sin,
            scale * cos,
            f64::from(self.offset[1]),
        ]
    }

    /// The target pixel of document point `point`.
    pub fn to_target(self, [x, y]: [f64; 2]) -> [f64; 2] {
        let [a, b, c, d, e, f] = self.affine();
        [a * x + b * y + c, d * x + e * y + f]
    }

    /// The document point at target pixel `point`.
    pub fn to_document(self, point: [f64; 2]) -> [f64; 2] {
        let [cos, sin] = self.turn();
        let scale = f64::from(self.scale);
        let [vx, vy] = [0, 1].map(|axis| (point[axis] - f64::from(self.offset[axis])) / scale);
        let flip = if self.mirrored { -1.0 } else { 1.0 };
        [flip * (cos * vx + sin * vy), cos * vy - sin * vx]
    }
}

/// Screen pixels per document pixel from which the pixel grid shows.
pub const GRID_SCALE: f32 = 8.0;

fn uniform_bytes(
    placement: Placement,
    size: [u32; 2],
    grid: bool,
    workspace: [f32; 4],
) -> [u8; 64] {
    let turn = placement.turn().map(|value| value as f32);
    let values = [
        placement.offset[0],
        placement.offset[1],
        placement.scale,
        if placement.scale < 1.0 { 1.0 } else { 0.0 },
        size[0] as f32,
        size[1] as f32,
        if grid && placement.scale >= GRID_SCALE {
            1.0
        } else {
            0.0
        },
        0.0,
        workspace[0],
        workspace[1],
        workspace[2],
        workspace[3],
        turn[0],
        turn[1],
        if placement.mirrored { -1.0 } else { 1.0 },
        0.0,
    ];
    let mut bytes = [0; 64];
    for (chunk, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(values) {
        chunk.copy_from_slice(&value.to_ne_bytes());
    }
    bytes
}

pub struct DocumentView {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    workspace: [f32; 4],
    uploaded: Option<(Placement, [u32; 2], bool)>,
    staging: Option<Staging>,
}

/// Uploads at least this large go through `Staging`.
const STAGED_LEAST: u64 = 1 << 20;

/// Grow in steps as a dirty rectangle expands, capped at one padded canvas.
fn upload_capacity(bytes: u64, width: u32, height: u32) -> u64 {
    let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    bytes
        .next_power_of_two()
        .min(u64::from(row) * u64::from(height))
}

/// A buffer large uploads are copied through, kept for the next one: the
/// device takes small memory blocks, so each large upload would otherwise
/// get fresh memory, which costs as much again as the copy (16MiB: 1.5ms).
const STAGING_PENDING: u8 = 0;
const STAGING_MAPPED: u8 = 1;
const STAGING_FAILED: u8 = 2;

struct Staging {
    buffer: wgpu::Buffer,
    /// Mapping state after the last copy from it.
    state: Arc<AtomicU8>,
}

impl DocumentView {
    /// `format` is the target's format; `workspace`, opaque straight RGBA, is
    /// shown around the document.
    /// Shows `workspace`, opaque straight RGBA, around the document from the
    /// next draw.
    pub fn set_workspace(&mut self, workspace: [u8; 4]) {
        self.workspace = workspace.map(|value| f32::from(value) / 255.0);
        self.uploaded = None;
    }

    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat, workspace: [u8; 4]) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("document view"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("document view"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("document view"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("document view"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fragment"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("document view"),
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("document view"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });
        let texture = Self::create_texture(device, [1, 1]);
        let bind_group = Self::create_bind_group(device, &layout, &uniform, &texture, &sampler);
        Self {
            pipeline,
            layout,
            uniform,
            sampler,
            texture,
            bind_group,
            workspace: workspace.map(|value| f32::from(value) / 255.0),
            uploaded: None,
            staging: None,
        }
    }

    fn create_texture(device: &wgpu::Device, [width, height]: [u32; 2]) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("document"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            // Not sRGB: the document holds encoded values, as the swap chain
            // does.
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        })
    }

    fn create_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniform: &wgpu::Buffer,
        texture: &wgpu::Texture,
        sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("document view"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        })
    }

    /// The pixels uploaded, premultiplied RGBA8.
    pub fn texture(&self) -> &wgpu::Texture {
        &self.texture
    }

    /// Uploads `rect` of `document` (premultiplied RGBA8); a new size
    /// replaces the texture and uploads everything.
    pub fn update(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        document: &Pixmap,
        rect: Option<PixelRect>,
    ) {
        let (width, height) = (u32::from(document.width()), u32::from(document.height()));
        let mut rect = rect;
        if self.texture.width() != width || self.texture.height() != height {
            self.texture = Self::create_texture(device, [width, height]);
            self.bind_group = Self::create_bind_group(
                device,
                &self.layout,
                &self.uniform,
                &self.texture,
                &self.sampler,
            );
            self.uploaded = None;
            // The upload buffer holds bytes only and is independent of the
            // texture. Keep it across similar tab sizes and preview changes.
            if self
                .staging
                .as_ref()
                .is_some_and(|s| s.buffer.size() > 2 * u64::from(width) * u64::from(height) * 4)
            {
                self.staging = None;
            }
            rect = Some([0, 0, width, height]);
        }
        let Some([left, top, right, bottom]) = rect else {
            return;
        };
        if left >= right || top >= bottom {
            return;
        }
        let row = width * 4;
        let staged_row = ((right - left) * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let staged = u64::from(staged_row) * u64::from(bottom - top);
        if staged >= STAGED_LEAST {
            // Takes the map callback of the last staged upload, if it is done.
            let _ = device.poll(wgpu::PollType::Poll);
            if self.staging.as_ref().is_some_and(|staging| {
                staging.buffer.size() < staged
                    || staging.state.load(Ordering::Acquire) == STAGING_FAILED
            }) {
                self.staging = None;
            }
            let staging = self.staging.get_or_insert_with(|| Staging {
                buffer: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("document upload"),
                    size: upload_capacity(staged, width, height),
                    usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
                    mapped_at_creation: true,
                }),
                state: Arc::new(AtomicU8::new(STAGING_MAPPED)),
            });
            // Still being copied from: the rare upload right after another
            // takes fresh memory instead of waiting.
            if staging.state.load(Ordering::Acquire) == STAGING_MAPPED
                && let Ok(mut view) = staging.buffer.slice(..staged).get_mapped_range_mut()
            {
                let pixels = document.data_as_u8_slice();
                let width = ((right - left) * 4) as usize;
                for (index, y) in (top..bottom).enumerate() {
                    let source = (y * row + left * 4) as usize;
                    let target = index * staged_row as usize;
                    view.slice(target..target + width)
                        .copy_from_slice(&pixels[source..source + width]);
                }
                drop(view);
                staging.buffer.unmap();
                staging.state.store(STAGING_PENDING, Ordering::Release);
                let mut encoder =
                    device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
                encoder.copy_buffer_to_texture(
                    wgpu::TexelCopyBufferInfo {
                        buffer: &staging.buffer,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(staged_row),
                            rows_per_image: None,
                        },
                    },
                    wgpu::TexelCopyTextureInfo {
                        texture: &self.texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d {
                            x: left,
                            y: top,
                            z: 0,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::Extent3d {
                        width: right - left,
                        height: bottom - top,
                        depth_or_array_layers: 1,
                    },
                );
                queue.submit([encoder.finish()]);
                let state = staging.state.clone();
                staging
                    .buffer
                    .slice(..)
                    .map_async(wgpu::MapMode::Write, move |result| {
                        state.store(
                            if result.is_ok() {
                                STAGING_MAPPED
                            } else {
                                STAGING_FAILED
                            },
                            Ordering::Release,
                        );
                    });
                return;
            }
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: left,
                    y: top,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            document.data_as_u8_slice(),
            wgpu::TexelCopyBufferLayout {
                offset: u64::from(top * row + left * 4),
                bytes_per_row: Some(row),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: right - left,
                height: bottom - top,
                depth_or_array_layers: 1,
            },
        );
    }

    /// Draws into `area` (left, top, right, bottom target pixels) of a
    /// target of `target_size`, the document placed by `placement`, with the
    /// pixel grid when `grid` and it is enlarged enough.
    pub fn draw(
        &mut self,
        queue: &wgpu::Queue,
        pass: &mut wgpu::RenderPass<'_>,
        area: [u32; 4],
        placement: Placement,
        grid: bool,
        target_size: [u32; 2],
    ) {
        let right = area[2].min(target_size[0]);
        let bottom = area[3].min(target_size[1]);
        if right <= area[0] || bottom <= area[1] {
            return;
        }
        let size = [self.texture.width(), self.texture.height()];
        if self.uploaded != Some((placement, size, grid)) {
            queue.write_buffer(
                &self.uniform,
                0,
                &uniform_bytes(placement, size, grid, self.workspace),
            );
            self.uploaded = Some((placement, size, grid));
        }
        pass.set_viewport(
            area[0] as f32,
            area[1] as f32,
            (right - area[0]) as f32,
            (bottom - area[1]) as f32,
            0.0,
            1.0,
        );
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const WORKSPACE: [u8; 4] = [60, 62, 66, 255];

    /// Held while a test has a device, so there is one at a time as in the
    /// app: WARP, the adapter on CI, sometimes reads freed memory on a
    /// worker thread of its own while devices on other threads are in use
    /// (evidence.md 90).
    static ONE_DEVICE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn device() -> Option<(wgpu::Device, wgpu::Queue)> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: crate::gpu::BACKEND.0,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
                .ok()?;
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()
    }

    /// Draws `document` into the whole of a `target`-sized image and reads
    /// it back.
    fn render(document: &Pixmap, placement: Placement, target: [u32; 2]) -> Option<Vec<u8>> {
        render_grid(document, placement, false, target)
    }

    fn render_grid(
        document: &Pixmap,
        placement: Placement,
        grid: bool,
        target: [u32; 2],
    ) -> Option<Vec<u8>> {
        render_with(target, |device, queue, format| {
            let mut view = DocumentView::new(device, format, WORKSPACE);
            view.update(device, queue, document, None);
            move |queue: &wgpu::Queue, pass: &mut wgpu::RenderPass<'_>| {
                let area = [0, 0, target[0], target[1]];
                view.draw(queue, pass, area, placement, grid, target);
            }
        })
    }

    /// Clears a `target`-sized RGBA8 image to black, runs what `prepare`
    /// makes in one render pass over it and reads it back; `None` without an
    /// adapter.
    pub(crate) fn render_with<D: FnOnce(&wgpu::Queue, &mut wgpu::RenderPass<'_>)>(
        target: [u32; 2],
        prepare: impl FnOnce(&wgpu::Device, &wgpu::Queue, wgpu::TextureFormat) -> D,
    ) -> Option<Vec<u8>> {
        with_device(|device, queue| {
            let format = wgpu::TextureFormat::Rgba8Unorm;
            let draw = prepare(device, queue, format);
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: target[0],
                    height: target[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            {
                let target_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &target_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                draw(queue, &mut pass);
            }
            queue.submit([encoder.finish()]);
            read(device, queue, &texture)
        })
        .flatten()
    }

    /// Says that a test checked nothing because there is no adapter, or,
    /// with `UGU_REQUIRE_ADAPTER` set as on CI, fails it: a runner whose
    /// adapter stopped opening would otherwise pass every GPU test unseen.
    pub(crate) fn no_adapter() {
        let message = format!("no {} adapter", crate::gpu::BACKEND.1);
        assert!(
            std::env::var_os("UGU_REQUIRE_ADAPTER").is_none(),
            "{message}"
        );
        eprintln!("skipped: {message}");
    }

    /// Runs `work` with the one test device; `None` without an adapter.
    pub(crate) fn with_device<R>(work: impl FnOnce(&wgpu::Device, &wgpu::Queue) -> R) -> Option<R> {
        // Declared first, so released after everything made with the device.
        let _alone = ONE_DEVICE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (device, queue) = device()?;
        Some(work(&device, &queue))
    }

    /// The RGBA8 pixels of `texture`, after the work submitted so far.
    pub(crate) fn read(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        texture: &wgpu::Texture,
    ) -> Option<Vec<u8>> {
        let target = [texture.width(), texture.height()];
        let row = (target[0] * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row * target[1]),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            texture.size(),
        );
        queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        let mapped = buffer.slice(..).get_mapped_range().ok()?;
        let mut pixels = Vec::new();
        for y in 0..target[1] {
            let start = (y * row) as usize;
            pixels.extend_from_slice(&mapped[start..start + (target[0] * 4) as usize]);
        }
        Some(pixels)
    }

    /// An opaque document with a distinct colour per pixel.
    fn document() -> Pixmap {
        let mut pixmap = Pixmap::new(20, 12);
        for (index, pixel) in pixmap.data_as_u8_slice_mut().chunks_mut(4).enumerate() {
            pixel.copy_from_slice(&[(index * 7 % 256) as u8, (index * 13 % 256) as u8, 90, 255]);
        }
        pixmap
    }

    #[test]
    fn at_whole_scales_each_screen_pixel_shows_one_document_pixel() {
        let document = document();
        for scale in [1.0, 3.0] {
            let placement = Placement::new([5.0, 3.0], scale);
            let target = [80, 48];
            let Some(shown) = render(&document, placement, target) else {
                crate::view::tests::no_adapter();
                return;
            };
            let source = document.data_as_u8_slice();
            for y in 0..target[1] {
                for x in 0..target[0] {
                    let at = ((y * target[0] + x) * 4) as usize;
                    let document_x = ((x as f32 + 0.5 - 5.0) / scale).floor();
                    let document_y = ((y as f32 + 0.5 - 3.0) / scale).floor();
                    let inside =
                        (0.0..20.0).contains(&document_x) && (0.0..12.0).contains(&document_y);
                    let expected: [u8; 4] = if inside {
                        let from = ((document_y as usize) * 20 + document_x as usize) * 4;
                        source[from..from + 4].try_into().unwrap()
                    } else {
                        WORKSPACE
                    };
                    assert_eq!(
                        &shown[at..at + 4],
                        &expected,
                        "scale {scale}, screen pixel {x},{y}"
                    );
                }
            }
        }
    }

    #[test]
    fn turned_and_mirrored_placements_map_both_ways() {
        for (angle, mirrored) in [(0.0, false), (35.0, false), (-90.0, true), (180.0, true)] {
            let placement = Placement {
                offset: [40.0, -12.5],
                scale: 2.5,
                angle,
                mirrored,
            };
            for point in [[0.0, 0.0], [3.25, -7.0], [120.0, 64.5]] {
                let back = placement.to_document(placement.to_target(point));
                assert!(
                    (back[0] - point[0]).abs() < 1e-9 && (back[1] - point[1]).abs() < 1e-9,
                    "{angle} {mirrored}: {point:?} -> {back:?}"
                );
            }
        }
        // Clockwise on screen: the document's x axis points down at 90.
        let quarter = Placement {
            angle: 90.0,
            ..Placement::new([0.0, 0.0], 1.0)
        };
        let [x, y] = quarter.to_target([1.0, 0.0]);
        assert!(x.abs() < 1e-12 && (y - 1.0).abs() < 1e-12);
        // Mirrored: the document's x axis points left.
        let mirrored = Placement {
            mirrored: true,
            ..Placement::new([0.0, 0.0], 1.0)
        };
        assert_eq!(mirrored.to_target([1.0, 0.0]), [-1.0, 0.0]);
    }

    #[test]
    fn a_turned_mirrored_view_shows_the_document_pixel_under_each_screen_pixel() {
        let document = document();
        let placement = Placement {
            offset: [30.0, 4.0],
            scale: 2.0,
            angle: 90.0,
            mirrored: true,
        };
        let target = [40, 48];
        let Some(shown) = render(&document, placement, target) else {
            crate::view::tests::no_adapter();
            return;
        };
        let source = document.data_as_u8_slice();
        let mut inside_count = 0;
        for y in 0..target[1] {
            for x in 0..target[0] {
                let at = ((y * target[0] + x) * 4) as usize;
                let [dx, dy] = placement
                    .to_document([f64::from(x) + 0.5, f64::from(y) + 0.5])
                    .map(f64::floor);
                let inside = (0.0..20.0).contains(&dx) && (0.0..12.0).contains(&dy);
                let expected: [u8; 4] = if inside {
                    inside_count += 1;
                    let from = ((dy as usize) * 20 + dx as usize) * 4;
                    source[from..from + 4].try_into().unwrap()
                } else {
                    WORKSPACE
                };
                assert_eq!(&shown[at..at + 4], &expected, "screen pixel {x},{y}");
            }
        }
        assert!(inside_count > 0);
    }

    #[test]
    fn expanding_uploads_reuse_capacity() {
        let mut capacity = 0;
        let mut allocations = 0;
        for rows in 256..=1024 {
            let bytes = 4096 * rows;
            if capacity < bytes {
                allocations += 1;
                capacity = upload_capacity(bytes, 1024, 1024);
            }
            assert!(capacity >= bytes && capacity <= 4096 * 1024);
        }
        assert_eq!(allocations, 3);
        assert_eq!(upload_capacity(3_000_000, 1100, 700), 4608 * 700);
    }

    #[test]
    fn large_uploads_one_after_another_show_the_pixels_given() {
        let size = [1100u32, 700];
        let mut document = Pixmap::new(size[0] as u16, size[1] as u16);
        let paint = |document: &mut Pixmap, salt: usize| {
            for (index, pixel) in document.data_as_u8_slice_mut().chunks_mut(4).enumerate() {
                let value = index * 31 + salt;
                pixel.copy_from_slice(&[(value % 251) as u8, (value % 241) as u8, salt as u8, 255]);
            }
        };
        paint(&mut document, 0);
        let mut changed = document.clone();
        paint(&mut changed, 7);
        let rect = [37, 21, 1000, 400];
        let mut expected = document.clone();
        let row = size[0] as usize * 4;
        for y in rect[1] as usize..rect[3] as usize {
            let span = y * row + rect[0] as usize * 4..y * row + rect[2] as usize * 4;
            expected.data_as_u8_slice_mut()[span.clone()]
                .copy_from_slice(&changed.data_as_u8_slice()[span]);
        }
        let placement = Placement::new([0.0, 0.0], 1.0);
        let shown = render_with(size, |device, queue, format| {
            let mut view = DocumentView::new(device, format, WORKSPACE);
            // The whole, then a part twice in a row: the second finds the
            // staging buffer still being copied from or mapped again.
            view.update(device, queue, &document, None);
            view.update(device, queue, &changed, Some(rect));
            view.update(device, queue, &changed, Some(rect));
            move |queue: &wgpu::Queue, pass: &mut wgpu::RenderPass<'_>| {
                view.draw(
                    queue,
                    pass,
                    [0, 0, size[0], size[1]],
                    placement,
                    false,
                    size,
                );
            }
        });
        let Some(shown) = shown else {
            crate::view::tests::no_adapter();
            return;
        };
        assert!(shown == expected.data_as_u8_slice());
    }

    #[test]
    fn below_100_percent_neighbouring_pixels_blend() {
        let mut document = Pixmap::new(4, 4);
        for (index, pixel) in document.data_as_u8_slice_mut().chunks_mut(4).enumerate() {
            let white = (index % 4 + index / 4) % 2 == 0;
            pixel.copy_from_slice(&if white { [255; 4] } else { [0, 0, 0, 255] });
        }
        let placement = Placement::new([0.0, 0.0], 0.5);
        let Some(shown) = render(&document, placement, [2, 2]) else {
            crate::view::tests::no_adapter();
            return;
        };
        for pixel in shown.chunks(4) {
            assert!((100..=155).contains(&pixel[0]), "{pixel:?}");
        }
    }

    #[test]
    fn the_grid_marks_each_pixel_s_top_and_left_edges_when_enlarged_enough() {
        let mut document = Pixmap::new(2, 2);
        document.data_as_u8_slice_mut().fill(255);
        let at = |shown: &[u8], x: usize, y: usize| shown[(y * 20 + x) * 4];
        let enlarged = |scale| Placement::new([0.0, 0.0], scale);
        let Some(shown) = render_grid(&document, enlarged(10.0), true, [20, 20]) else {
            crate::view::tests::no_adapter();
            return;
        };
        for (x, y) in [(0, 5), (10, 5), (5, 0), (5, 10)] {
            assert!(at(&shown, x, y) < 230, "{x}, {y}: {}", at(&shown, x, y));
        }
        for (x, y) in [(5, 5), (15, 15), (9, 9)] {
            assert_eq!(at(&shown, x, y), 255, "{x}, {y}");
        }
        // Not below `GRID_SCALE`, nor when turned off.
        let shown = render_grid(&document, enlarged(5.0), true, [20, 20]).unwrap();
        assert!((0..10).all(|y| (0..10).all(|x| at(&shown, x, y) == 255)));
        let shown = render_grid(&document, enlarged(10.0), false, [20, 20]).unwrap();
        assert!(shown.iter().all(|&channel| channel == 255));
    }
}
