//! The wgpu backend: Vulkan on Linux, Direct3D 12 on Windows.
//!
//! macOS uses `aether_render::MetalRenderer` instead, but this one also builds
//! and runs there, so one machine can test both.

use aether_core::ImageData;
use aether_render::batch::{
    Backend, Batch, CellInstance, Draw, Frame, GpuError, GridUniform, RectInstance, RenderOutcome,
};
use aether_render::{Bitmap, Fonts, Scene};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use wgpu::util::DeviceExt as _;

struct WgpuBackend {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipelines: Pipelines,
    /// Mask, then colour.
    atlases: [wgpu::Texture; 2],
    atlas_bind: wgpu::BindGroup,
    sampler: wgpu::Sampler,
}

struct Cells {
    buffer: wgpu::Buffer,
    uniform: wgpu::Buffer,
    bind: wgpu::BindGroup,
}

struct Pipelines {
    cell: wgpu::RenderPipeline,
    glyph: wgpu::RenderPipeline,
    rect: wgpu::RenderPipeline,
    image: wgpu::RenderPipeline,
    uniform_layout: wgpu::BindGroupLayout,
    atlas_layout: wgpu::BindGroupLayout,
    image_layout: wgpu::BindGroupLayout,
}

pub struct WgpuRenderer {
    batch: Batch<WgpuBackend>,
    surface: Option<wgpu::Surface<'static>>,
    config: wgpu::SurfaceConfiguration,
    rects: wgpu::Buffer,
    rect_capacity: usize,
    /// Set by wgpu's error callbacks.
    failed: Arc<AtomicBool>,
}

fn atlas_texture(device: &wgpu::Device, color: bool, size: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: if color { wgpu::TextureFormat::Rgba8Unorm } else { wgpu::TextureFormat::R8Unorm },
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

impl Backend for WgpuBackend {
    type Cells = Cells;
    type Image = wgpu::BindGroup;

    fn new_atlas(&mut self, color: bool, size: u32) {
        self.atlases[usize::from(color)] = atlas_texture(&self.device, color, size);
        self.atlas_bind = self.pipelines.bind_atlas(&self.device, &self.atlases);
    }

    fn write_glyph(&mut self, x: u32, y: u32, b: &Bitmap) {
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.atlases[usize::from(b.color)],
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            &b.data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(b.width * if b.color { 4 } else { 1 }),
                rows_per_image: None,
            },
            wgpu::Extent3d { width: b.width, height: b.height, depth_or_array_layers: 1 },
        );
    }

    fn new_cells(&mut self, count: usize) -> Cells {
        let buffer = |size: usize, usage| {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: size as u64,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let cells = buffer(count * size_of::<CellInstance>(), wgpu::BufferUsages::VERTEX);
        let uniform = buffer(size_of::<GridUniform>(), wgpu::BufferUsages::UNIFORM);
        let bind = self.pipelines.bind_uniform(&self.device, &uniform);
        Cells { buffer: cells, uniform, bind }
    }

    fn write_cells(&mut self, cells: &Cells, first: usize, data: &[CellInstance]) {
        let offset = (first * size_of::<CellInstance>()) as u64;
        self.queue.write_buffer(&cells.buffer, offset, bytemuck::cast_slice(data));
    }

    fn new_image(&mut self, image: &ImageData) -> Option<wgpu::BindGroup> {
        let (width, height) = (image.width, image.height);
        let max = self.device.limits().max_texture_dimension_2d;
        if width == 0 || height == 0 || width > max || height > max {
            return None;
        }
        let texture = self.device.create_texture_with_data(
            &self.queue,
            &wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &image.rgba,
        );
        let view = texture.create_view(&Default::default());
        Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.pipelines.image_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        }))
    }
}

impl WgpuRenderer {
    /// Creates a renderer for a window, or for [`Self::capture`] only if
    /// `target` is `None`.
    pub fn new(
        target: Option<wgpu::SurfaceTarget<'static>>,
        width: u32,
        height: u32,
    ) -> Result<Self, GpuError> {
        let unavailable = |e: &dyn std::fmt::Display| GpuError::Unavailable(e.to_string());
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        // Strict WebGPU keeps wgpu from preparing indirect draws on Metal, which
        // costs memory and start-up time and is never used here.
        desc.flags = wgpu::InstanceFlags::STRICT_WEBGPU_COMPLIANCE;
        let instance = wgpu::Instance::new(desc);
        let surface = match target {
            Some(t) => Some(instance.create_surface(t).map_err(|e| unavailable(&e))?),
            None => None,
        };
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: surface.as_ref(),
            ..Default::default()
        }))
        .map_err(|e| unavailable(&e))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: None,
            required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }))
        .map_err(|e| unavailable(&e))?;

        let failed = Arc::new(AtomicBool::new(false));
        let flag = failed.clone();
        device.on_uncaptured_error(Arc::new(move |_| flag.store(true, Ordering::Relaxed)));
        let flag = failed.clone();
        device.set_device_lost_callback(move |_, _| flag.store(true, Ordering::Relaxed));

        // Blending happens on sRGB values, as in most terminals, so pick a
        // format that stores them unconverted.
        let caps = surface.as_ref().map(|s| s.get_capabilities(&adapter));
        let format = match &caps {
            Some(caps) => caps
                .formats
                .iter()
                .copied()
                .find(|f| {
                    matches!(f, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm)
                })
                .ok_or_else(|| unavailable(&"no plain 8-bit surface format"))?,
            None => wgpu::TextureFormat::Bgra8Unorm,
        };
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: Default::default(),
            width: width.max(1),
            height: height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            // Two buffers instead of three: less latency and less memory.
            desired_maximum_frame_latency: 1,
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            view_formats: Vec::new(),
        };
        if let Some(surface) = &surface {
            surface.configure(&device, &config);
        }

        let pipelines = Pipelines::new(&device, format);
        let atlases = [false, true].map(|color| atlas_texture(&device, color, 1));
        let atlas_bind = pipelines.bind_atlas(&device, &atlases);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let rect_capacity = 64;
        let rects = rect_buffer(&device, rect_capacity);
        let backend = WgpuBackend { device, queue, pipelines, atlases, atlas_bind, sampler };
        let batch = Batch::new(backend);
        let renderer =
            Self { batch, surface, config, rects, rect_capacity, failed: failed.clone() };
        if failed.load(Ordering::Relaxed) {
            return Err(unavailable(&"the GPU rejected the rendering setup"));
        }
        Ok(renderer)
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        let max = self.batch.backend.device.limits().max_texture_dimension_2d;
        self.config.width = width.clamp(1, max);
        self.config.height = height.clamp(1, max);
        if let Some(surface) = &self.surface {
            surface.configure(&self.batch.backend.device, &self.config);
        }
    }

    /// Draws a scene to the window.
    pub fn render(&mut self, scene: &mut Scene<'_>, fonts: &mut Fonts) -> RenderOutcome {
        if self.failed.load(Ordering::Relaxed) {
            return RenderOutcome::Failed;
        }
        let Some(surface) = &self.surface else { return RenderOutcome::Hidden };
        use wgpu::CurrentSurfaceTexture as Current;
        let texture = match surface.get_current_texture() {
            Current::Success(t) | Current::Suboptimal(t) => t,
            Current::Occluded => return RenderOutcome::Hidden,
            Current::Timeout => return RenderOutcome::Busy,
            Current::Outdated | Current::Lost => {
                surface.configure(&self.batch.backend.device, &self.config);
                match surface.get_current_texture() {
                    Current::Success(t) | Current::Suboptimal(t) => t,
                    Current::Validation | Current::Lost => return RenderOutcome::Failed,
                    Current::Occluded => return RenderOutcome::Hidden,
                    Current::Timeout | Current::Outdated => return RenderOutcome::Busy,
                }
            }
            Current::Validation => return RenderOutcome::Failed,
        };
        let view = texture.texture.create_view(&Default::default());
        self.draw(&view, scene, fonts);
        self.batch.backend.queue.present(texture);
        if self.failed.load(Ordering::Relaxed) {
            return RenderOutcome::Failed;
        }
        RenderOutcome::Presented
    }

    /// Frees what the last frames left behind. wgpu otherwise keeps finished
    /// command buffers and staging memory until something new is submitted.
    pub fn trim(&mut self) {
        // Only fails on a lost device, which the next frame will notice.
        let _ = self.batch.backend.device.poll(wgpu::PollType::Poll);
        self.batch.trim();
    }

    /// Draws a scene off screen and returns RGBA pixels.
    pub fn capture(&mut self, scene: &mut Scene<'_>, fonts: &mut Fonts) -> Option<Vec<u8>> {
        let size =
            wgpu::Extent3d { width: scene.width, height: scene.height, depth_or_array_layers: 1 };
        let texture = self.batch.backend.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.config.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        self.draw(&texture.create_view(&Default::default()), scene, fonts);
        let stride = (scene.width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.batch.backend.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(stride * scene.height),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self.batch.backend.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: None,
                },
            },
            size,
        );
        self.batch.backend.queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        self.batch.backend.device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        if self.failed.load(Ordering::Relaxed) {
            return None;
        }
        let data = buffer.slice(..).get_mapped_range().ok()?;
        let swap = self.config.format == wgpu::TextureFormat::Bgra8Unorm;
        let mut out = Vec::with_capacity((scene.width * scene.height * 4) as usize);
        for row in data.chunks(stride as usize) {
            for p in row[..scene.width as usize * 4].as_chunks::<4>().0 {
                out.extend(if swap { [p[2], p[1], p[0], 255] } else { [p[0], p[1], p[2], 255] });
            }
        }
        Some(out)
    }

    fn draw(&mut self, view: &wgpu::TextureView, scene: &mut Scene<'_>, fonts: &mut Fonts) {
        let Frame { draws, rects, viewport } = self.batch.prepare(scene, fonts);
        self.upload_rects(&rects);
        // Binding the unwritten rest would make wgpu clear it first.
        let rect_bytes = size_of_val(rects.as_slice()) as u64;
        let WgpuBackend { device, queue, pipelines, atlas_bind, .. } = &self.batch.backend;
        let constants = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::bytes_of(&viewport),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let viewport = pipelines.bind_uniform(device, &constants);
        for draw in &draws {
            if let Draw::Cells(id) = draw
                && let Some(grid) = self.batch.grid(*id)
            {
                queue.write_buffer(&grid.cells.uniform, 0, bytemuck::bytes_of(&grid.uniform));
            }
        }

        let bg = scene.background.to_le_bytes().map(|b| f64::from(b) / 255.0);
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color { r: bg[0], g: bg[1], b: bg[2], a: 1.0 }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        for draw in &draws {
            match draw {
                Draw::Rects(range) => {
                    pass.set_pipeline(&pipelines.rect);
                    pass.set_bind_group(0, &viewport, &[]);
                    pass.set_vertex_buffer(0, self.rects.slice(..rect_bytes));
                    pass.draw(0..4, range.clone());
                }
                Draw::Cells(id) | Draw::Glyphs(id) => {
                    let Some(grid) = self.batch.grid(*id) else { continue };
                    if matches!(draw, Draw::Cells(_)) {
                        pass.set_pipeline(&pipelines.cell);
                    } else {
                        pass.set_pipeline(&pipelines.glyph);
                        pass.set_bind_group(1, atlas_bind, &[]);
                    }
                    pass.set_bind_group(0, &grid.cells.bind, &[]);
                    pass.set_vertex_buffer(0, grid.cells.buffer.slice(..));
                    pass.draw(0..4, 0..grid.count() as u32);
                }
                Draw::Image { key, rect, clip: [x, y, w, h] } => {
                    let Some(bind) = self.batch.image(*key) else { continue };
                    pass.set_scissor_rect(*x, *y, *w, *h);
                    pass.set_pipeline(&pipelines.image);
                    pass.set_bind_group(0, &viewport, &[]);
                    pass.set_bind_group(1, bind, &[]);
                    pass.set_vertex_buffer(0, self.rects.slice(..rect_bytes));
                    pass.draw(0..4, *rect..*rect + 1);
                    pass.set_scissor_rect(0, 0, scene.width, scene.height);
                }
            }
        }
        drop(pass);
        queue.submit([encoder.finish()]);
    }

    fn upload_rects(&mut self, rects: &[RectInstance]) {
        let backend = &self.batch.backend;
        if rects.len() > self.rect_capacity {
            self.rect_capacity = rects.len().next_power_of_two();
            self.rects = rect_buffer(&backend.device, self.rect_capacity);
        }
        if !rects.is_empty() {
            backend.queue.write_buffer(&self.rects, 0, bytemuck::cast_slice(rects));
        }
    }
}

fn rect_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (capacity * size_of::<RectInstance>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl Pipelines {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });
        let layout = |entries: &[(wgpu::ShaderStages, wgpu::BindingType)]| {
            let entries: Vec<_> = entries
                .iter()
                .enumerate()
                .map(|(i, (visibility, ty))| wgpu::BindGroupLayoutEntry {
                    binding: i as u32,
                    visibility: *visibility,
                    ty: *ty,
                    count: None,
                })
                .collect();
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: None,
                entries: &entries,
            })
        };
        let texture = |filterable| wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let fragment = wgpu::ShaderStages::FRAGMENT;
        let uniform_layout = layout(&[(
            wgpu::ShaderStages::VERTEX_FRAGMENT,
            wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
        )]);
        let atlas_layout = layout(&[(fragment, texture(false)), (fragment, texture(false))]);
        let image_layout = layout(&[
            (fragment, texture(true)),
            (fragment, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
        ]);

        let cell_attributes = wgpu::vertex_attr_array![0 => Uint32x4, 1 => Uint16x4, 2 => Sint16x2];
        let cells = wgpu::VertexBufferLayout {
            array_stride: size_of::<CellInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &cell_attributes,
        };
        let rect_attributes = wgpu::vertex_attr_array![0 => Float32x4, 1 => Uint32];
        let rects = wgpu::VertexBufferLayout {
            array_stride: size_of::<RectInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &rect_attributes,
        };
        let pipeline = |vs: &str,
                        fs: &str,
                        buffer: &wgpu::VertexBufferLayout<'_>,
                        second: Option<&wgpu::BindGroupLayout>| {
            let mut layouts = vec![Some(&uniform_layout)];
            layouts.extend(second.map(Some));
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &layouts,
                immediate_size: 0,
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: &[Some(buffer.clone())],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            cell: pipeline("vs_cell", "fs_cell", &cells, None),
            glyph: pipeline("vs_glyph", "fs_glyph", &cells, Some(&atlas_layout)),
            rect: pipeline("vs_rect", "fs_rect", &rects, None),
            image: pipeline("vs_rect", "fs_image", &rects, Some(&image_layout)),
            uniform_layout,
            atlas_layout,
            image_layout,
        }
    }

    fn bind_uniform(&self, device: &wgpu::Device, buffer: &wgpu::Buffer) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.uniform_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() }],
        })
    }

    fn bind_atlas(&self, device: &wgpu::Device, atlases: &[wgpu::Texture; 2]) -> wgpu::BindGroup {
        let views = atlases.each_ref().map(|a| a.create_view(&Default::default()));
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.atlas_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&views[0]),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&views[1]),
                },
            ],
        })
    }
}
