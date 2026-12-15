//! Native Metal backend.
//!
//! macOS could use wgpu like the other platforms, but talking to Metal directly
//! saves several megabytes in every window: no command translation, no shader
//! compiler in the process, no staging buffers.
//!
//! One frame is in flight at a time. The CPU waits for it before touching
//! buffers again, which makes plain shared memory safe to write in place.

use crate::batch::{
    Backend, Batch, CellInstance, Draw, Frame, GpuError, GridUniform, RectInstance, RenderOutcome,
};
use crate::fonts::{Bitmap, Fonts};
use crate::scene::Scene;
use aether_core::ImageData;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{NSView, NSWindowOcclusionState};
use objc2_core_foundation::CGSize;
use objc2_core_graphics::{CGColor, CGColorSpace};
use objc2_foundation::{NSString, ns_string};
use objc2_metal::{
    MTLBlendFactor, MTLBlitCommandEncoder as _, MTLBuffer, MTLClearColor, MTLCommandBuffer,
    MTLCommandBufferStatus, MTLCommandEncoder as _, MTLCommandQueue, MTLCreateSystemDefaultDevice,
    MTLDevice, MTLLibrary, MTLLoadAction, MTLOrigin, MTLPixelFormat, MTLPrimitiveType, MTLRegion,
    MTLRenderCommandEncoder, MTLRenderPassDescriptor, MTLRenderPipelineDescriptor,
    MTLRenderPipelineState, MTLResourceOptions, MTLScissorRect, MTLSize, MTLStorageMode,
    MTLStoreAction, MTLTexture, MTLTextureDescriptor, MTLTextureUsage,
};
use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::{Rc, Weak};

type Object<T> = Retained<ProtocolObject<T>>;

const FORMAT: MTLPixelFormat = MTLPixelFormat::BGRA8Unorm;
/// Metal copies small constant data into the command buffer itself.
const MAX_INLINE: usize = 4096;
const MAX_TEXTURE: u32 = 16_384;

struct MetalBackend {
    device: Object<dyn MTLDevice>,
    /// Mask, then colour.
    atlases: [Option<Object<dyn MTLTexture>>; 2],
}

struct Pipelines {
    cell: Object<dyn MTLRenderPipelineState>,
    glyph: Object<dyn MTLRenderPipelineState>,
    rect: Object<dyn MTLRenderPipelineState>,
    image: Object<dyn MTLRenderPipelineState>,
}

struct Surface {
    layer: Retained<CAMetalLayer>,
    view: Retained<NSView>,
    has_presented: bool,
}

/// What all windows of the application can use together.
struct Gpu {
    device: Object<dyn MTLDevice>,
    pipelines: Pipelines,
}

impl Gpu {
    /// The shared instance, created by the first window that needs it and
    /// dropped with the last.
    fn shared() -> Result<Rc<Self>, GpuError> {
        thread_local! {
            static SHARED: RefCell<Weak<Gpu>> = const { RefCell::new(Weak::new()) };
        }
        SHARED.with_borrow_mut(|shared| {
            if let Some(gpu) = shared.upgrade() {
                return Ok(gpu);
            }
            let device = MTLCreateSystemDefaultDevice()
                .ok_or_else(|| GpuError::Unavailable("no Metal device".into()))?;
            let pipelines = Pipelines::new(&device)?;
            let gpu = Rc::new(Self { device, pipelines });
            *shared = Rc::downgrade(&gpu);
            Ok(gpu)
        })
    }
}

pub struct MetalRenderer {
    gpu: Rc<Gpu>,
    batch: Batch<MetalBackend>,
    queue: Object<dyn MTLCommandQueue>,
    surface: Option<Surface>,
    in_flight: Option<Object<dyn MTLCommandBuffer>>,
    /// The buffer to draw the next frame into, once there is one.
    next: Option<Object<dyn CAMetalDrawable>>,
    failed: bool,
}

fn region(x: u32, y: u32, w: u32, h: u32) -> MTLRegion {
    MTLRegion {
        origin: MTLOrigin { x: x as usize, y: y as usize, z: 0 },
        size: MTLSize { width: w as usize, height: h as usize, depth: 1 },
    }
}

impl MetalBackend {
    fn texture(
        &self,
        format: MTLPixelFormat,
        w: u32,
        h: u32,
        target: bool,
    ) -> Option<Object<dyn MTLTexture>> {
        // SAFETY: all sizes are between one and the Metal limit; callers check.
        #[allow(unsafe_code)]
        let desc = unsafe {
            MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                format, w as usize, h as usize, false,
            )
        };
        if target {
            desc.setUsage(MTLTextureUsage::RenderTarget);
            desc.setStorageMode(MTLStorageMode::Private);
        } else {
            desc.setUsage(MTLTextureUsage::ShaderRead);
            // Intel Macs with a separate GPU cannot share textures.
            desc.setStorageMode(if self.device.hasUnifiedMemory() {
                MTLStorageMode::Shared
            } else {
                MTLStorageMode::Managed
            });
        }
        self.device.newTextureWithDescriptor(&desc)
    }

    fn buffer(&self, bytes: usize) -> Option<Object<dyn MTLBuffer>> {
        self.device.newBufferWithLength_options(bytes.max(4), MTLResourceOptions::StorageModeShared)
    }
}

/// Replaces part of a texture. `data` must hold `w * h` pixels.
fn write_texture(
    texture: &ProtocolObject<dyn MTLTexture>,
    at: (u32, u32),
    w: u32,
    h: u32,
    data: &[u8],
) {
    let pixels = w as usize * h as usize;
    let fits = at.0 as usize + w as usize <= texture.width()
        && at.1 as usize + h as usize <= texture.height();
    if pixels == 0 || !fits || data.is_empty() || !data.len().is_multiple_of(pixels) {
        return;
    }
    let stride = data.len() / h as usize;
    // SAFETY: the region lies inside the texture and `data` covers it at
    // `stride` bytes per row, both checked above. The GPU is idle.
    #[allow(unsafe_code)]
    unsafe {
        texture.replaceRegion_mipmapLevel_withBytes_bytesPerRow(
            region(at.0, at.1, w, h),
            0,
            NonNull::from(data).cast(),
            stride,
        );
    }
}

/// Copies plain data into a shared buffer at a byte offset.
fn write_buffer(buffer: &ProtocolObject<dyn MTLBuffer>, offset: usize, data: &[u8]) {
    if offset.checked_add(data.len()).is_none_or(|end| end > buffer.length()) {
        return;
    }
    // SAFETY: the range was checked against the buffer's length. The memory is
    // shared, and the GPU is idle: `finish_frame` ran before any upload.
    #[allow(unsafe_code)]
    unsafe {
        let start = buffer.contents().cast::<u8>().add(offset);
        std::ptr::copy_nonoverlapping(data.as_ptr(), start.as_ptr(), data.len());
    }
}

impl Backend for MetalBackend {
    type Cells = Option<Object<dyn MTLBuffer>>;
    type Image = Object<dyn MTLTexture>;

    fn new_atlas(&mut self, color: bool, size: u32) {
        let format = if color { MTLPixelFormat::RGBA8Unorm } else { MTLPixelFormat::R8Unorm };
        // Released first, so old and new never exist together.
        self.atlases[usize::from(color)] = None;
        self.atlases[usize::from(color)] = self.texture(format, size, size, false);
    }

    fn write_glyph(&mut self, x: u32, y: u32, b: &Bitmap) {
        if let Some(atlas) = &self.atlases[usize::from(b.color)] {
            write_texture(atlas, (x, y), b.width, b.height, &b.data);
        }
    }

    fn new_cells(&mut self, count: usize) -> Self::Cells {
        self.buffer(count * size_of::<CellInstance>())
    }

    fn write_cells(&mut self, cells: &Self::Cells, first: usize, data: &[CellInstance]) {
        if let Some(buffer) = cells {
            write_buffer(buffer, first * size_of::<CellInstance>(), bytemuck::cast_slice(data));
        }
    }

    fn new_image(&mut self, image: &ImageData) -> Option<Self::Image> {
        let (w, h) = (image.width, image.height);
        if w == 0 || h == 0 || w > MAX_TEXTURE || h > MAX_TEXTURE {
            return None;
        }
        let texture = self.texture(MTLPixelFormat::RGBA8Unorm, w, h, false)?;
        write_texture(&texture, (0, 0), w, h, &image.rgba);
        Some(texture)
    }
}

impl Pipelines {
    fn new(device: &ProtocolObject<dyn MTLDevice>) -> Result<Self, GpuError> {
        let error = |e: &dyn std::fmt::Display| GpuError::Unavailable(e.to_string());
        let source = NSString::from_str(include_str!("shader.metal"));
        let library = device
            .newLibraryWithSource_options_error(&source, None)
            .map_err(|e| error(&e.localizedDescription()))?;
        let pipeline = |vertex: &NSString, fragment: &NSString| {
            let desc = MTLRenderPipelineDescriptor::new();
            desc.setVertexFunction(library.newFunctionWithName(vertex).as_deref());
            desc.setFragmentFunction(library.newFunctionWithName(fragment).as_deref());
            // SAFETY: index 0 is always valid.
            #[allow(unsafe_code)]
            let target = unsafe { desc.colorAttachments().objectAtIndexedSubscript(0) };
            target.setPixelFormat(FORMAT);
            target.setBlendingEnabled(true);
            target.setSourceRGBBlendFactor(MTLBlendFactor::SourceAlpha);
            target.setDestinationRGBBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
            target.setSourceAlphaBlendFactor(MTLBlendFactor::One);
            target.setDestinationAlphaBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
            device
                .newRenderPipelineStateWithDescriptor_error(&desc)
                .map_err(|e| error(&e.localizedDescription()))
        };
        Ok(Self {
            cell: pipeline(ns_string!("vs_cell"), ns_string!("fs_cell"))?,
            glyph: pipeline(ns_string!("vs_glyph"), ns_string!("fs_glyph"))?,
            rect: pipeline(ns_string!("vs_rect"), ns_string!("fs_rect"))?,
            image: pipeline(ns_string!("vs_rect"), ns_string!("fs_image"))?,
        })
    }
}

impl Surface {
    fn new(
        window: &dyn HasWindowHandle,
        device: &ProtocolObject<dyn MTLDevice>,
    ) -> Result<Self, GpuError> {
        let error = |e: &str| GpuError::Unavailable(e.into());
        let handle = window.window_handle().map_err(|e| error(&e.to_string()))?;
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return Err(error("not an AppKit window"));
        };
        // SAFETY: the handle is borrowed from a live window, so `ns_view` is a
        // valid NSView, and window handles only exist on the main thread.
        // Retaining it keeps it alive as long as the surface. `into_raw` hands
        // over one reference, which `from_raw` takes.
        #[allow(unsafe_code)]
        let (view, layer) = unsafe {
            let view = Retained::retain(handle.ns_view.as_ptr().cast::<NSView>());
            let layer = raw_window_metal::Layer::from_ns_view(handle.ns_view);
            (view, Retained::from_raw(layer.into_raw().as_ptr().cast::<CAMetalLayer>()))
        };
        let (Some(view), Some(layer)) = (view, layer) else {
            return Err(error("the window has no layer"));
        };
        layer.setDevice(Some(device));
        layer.setPixelFormat(FORMAT);
        layer.setFramebufferOnly(true);
        layer.setOpaque(true);
        // Two buffers instead of three: less latency and less memory.
        layer.setMaximumDrawableCount(2);
        // SAFETY: a constant string provided by CoreGraphics.
        #[allow(unsafe_code)]
        let srgb = unsafe { objc2_core_graphics::kCGColorSpaceSRGB };
        layer.setColorspace(CGColorSpace::with_name(Some(srgb)).as_deref());
        Ok(Self { layer, view, has_presented: false })
    }

    /// Empties the layer's buffer pool. What is on screen belongs to the window
    /// server and stays until something else is shown.
    fn release_buffers(&self) {
        // Only a change of size has this effect.
        let size = self.layer.drawableSize();
        self.layer.setDrawableSize(CGSize::new(size.width + 1.0, size.height));
        self.layer.setDrawableSize(size);
    }

    /// Presenting to a hidden window blocks for a second, except for the very
    /// first frame, which may be drawn before the window is up.
    fn is_hidden(&mut self) -> bool {
        let visible = self
            .view
            .window()
            .is_some_and(|w| w.occlusionState().contains(NSWindowOcclusionState::Visible));
        !visible && self.has_presented
    }
}

impl Drop for Surface {
    /// AppKit can keep a closed window around for a while. It should not keep
    /// our buffers with it.
    fn drop(&mut self) {
        self.layer.removeFromSuperlayer();
        self.layer.setDevice(None);
        self.release_buffers();
    }
}

fn set_vertex_bytes(pass: &ProtocolObject<dyn MTLRenderCommandEncoder>, data: &[u8], index: usize) {
    // SAFETY: Metal copies `data.len()` bytes during the call. Callers keep it
    // below Metal's 4 KiB limit, and the shaders expect these layouts.
    #[allow(unsafe_code)]
    unsafe {
        pass.setVertexBytes_length_atIndex(NonNull::from(data).cast::<c_void>(), data.len(), index);
    }
}

/// Draws `count` quads starting at instance `first`.
fn draw_quads(pass: &ProtocolObject<dyn MTLRenderCommandEncoder>, first: usize, count: usize) {
    if count == 0 {
        return;
    }
    // SAFETY: every caller has bound buffers with at least `first + count`
    // instances for the current pipeline.
    #[allow(unsafe_code)]
    unsafe {
        pass.drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
            MTLPrimitiveType::TriangleStrip,
            0,
            4,
            count,
            first,
        );
    }
}

impl MetalRenderer {
    /// Creates a renderer for a window, or for [`Self::capture`] only if
    /// `window` is `None`. Must run on the main thread.
    pub fn new(
        window: Option<&dyn HasWindowHandle>,
        width: u32,
        height: u32,
    ) -> Result<Self, GpuError> {
        autoreleasepool(|_| {
            let gpu = Gpu::shared()?;
            let queue = gpu
                .device
                .newCommandQueueWithMaxCommandBufferCount(2)
                .ok_or_else(|| GpuError::Unavailable("no command queue".into()))?;
            let surface = window.map(|w| Surface::new(w, &gpu.device)).transpose()?;
            let device = gpu.device.clone();
            let batch = Batch::new(MetalBackend { device, atlases: [None, None] });
            let mut renderer =
                Self { gpu, batch, queue, surface, in_flight: None, next: None, failed: false };
            renderer.resize(width, height);
            Ok(renderer)
        })
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if let Some(surface) = &self.surface {
            let side = |v: u32| f64::from(v.clamp(1, MAX_TEXTURE));
            surface.layer.setDrawableSize(CGSize::new(side(width), side(height)));
        }
    }

    /// Waits for the last frame, so its buffers may be written again.
    fn finish_frame(&mut self) {
        if let Some(buffer) = self.in_flight.take() {
            buffer.waitUntilCompleted();
            self.failed |= buffer.status() == MTLCommandBufferStatus::Error;
        }
    }

    /// Waits until a frame can be drawn. Do this before collecting what to
    /// draw: it can take until the screen is refreshed, and the frame should
    /// show the latest by then. On `Presented`, go on with [`Self::render`].
    pub fn begin(&mut self) -> RenderOutcome {
        autoreleasepool(|_| {
            self.finish_frame();
            if self.failed {
                return RenderOutcome::Failed;
            }
            let Some(surface) = &mut self.surface else { return RenderOutcome::Hidden };
            if surface.is_hidden() {
                return RenderOutcome::Hidden;
            }
            if self.next.is_none() {
                self.next = surface.layer.nextDrawable();
            }
            if self.next.is_some() { RenderOutcome::Presented } else { RenderOutcome::Busy }
        })
    }

    /// Draws a scene to the window.
    pub fn render(&mut self, scene: &mut Scene<'_>, fonts: &mut Fonts) -> RenderOutcome {
        autoreleasepool(|_| {
            let size = (scene.width as usize, scene.height as usize);
            // The window may have changed its size since `begin`.
            self.next.take_if(|d| (d.texture().width(), d.texture().height()) != size);
            match self.begin() {
                RenderOutcome::Presented => {}
                other => return other,
            }
            let Some(drawable) = self.next.take() else { return RenderOutcome::Busy };
            if let Some(surface) = &mut self.surface {
                surface.has_presented = true;
            }
            let Some(buffer) = self.draw(&drawable.texture(), scene, fonts) else {
                return RenderOutcome::Failed;
            };
            buffer.presentDrawable(ProtocolObject::from_ref(&*drawable));
            buffer.commit();
            self.in_flight = Some(buffer);
            RenderOutcome::Presented
        })
    }

    /// Frees what only drawing needs. Call when the window has been still for
    /// a moment; the next frame brings everything back by itself.
    pub fn trim(&mut self) {
        self.finish_frame();
        self.next = None;
        self.batch.trim();
        if let Some(surface) = &self.surface {
            surface.release_buffers();
        }
    }

    /// Also gives back what is on screen, for a window that nobody can see.
    /// Until the next frame it would show `color`.
    pub fn conceal(&mut self, color: u32) {
        self.trim();
        if let Some(surface) = &self.surface {
            let part = |shift: u32| f64::from(color >> shift & 255) / 255.0;
            let color = CGColor::new_srgb(part(0), part(8), part(16), 1.0);
            surface.layer.setBackgroundColor(Some(&color));
            // SAFETY: taking the contents away is always allowed.
            #[allow(unsafe_code)]
            unsafe {
                surface.layer.setContents(None);
            }
        }
    }

    /// Makes the next frame fail, for the self-test.
    pub fn fail(&mut self) {
        self.failed = true;
    }

    /// Draws a scene off screen and returns RGBA pixels.
    pub fn capture(&mut self, scene: &mut Scene<'_>, fonts: &mut Fonts) -> Option<Vec<u8>> {
        autoreleasepool(|_| {
            self.finish_frame();
            let (w, h) = (scene.width, scene.height);
            if w == 0 || h == 0 || w > MAX_TEXTURE || h > MAX_TEXTURE {
                return None;
            }
            let texture = self.batch.backend.texture(FORMAT, w, h, true)?;
            let buffer = self.draw(&texture, scene, fonts)?;
            let stride = (w as usize * 4).next_multiple_of(256);
            let pixels = self.batch.backend.buffer(stride * h as usize)?;
            let blit = buffer.blitCommandEncoder()?;
            let MTLRegion { origin, size } = region(0, 0, w, h);
            // SAFETY: the region is the whole texture, and the buffer holds
            // `h` rows of `stride` bytes.
            #[allow(unsafe_code)]
            unsafe {
                blit.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toBuffer_destinationOffset_destinationBytesPerRow_destinationBytesPerImage(
                    &texture, 0, 0, origin, size, &pixels, 0, stride, stride * h as usize,
                );
            }
            blit.endEncoding();
            buffer.commit();
            self.in_flight = Some(buffer);
            self.finish_frame();
            if self.failed {
                return None;
            }
            // SAFETY: the copy has finished, and the buffer has this length.
            #[allow(unsafe_code)]
            let data = unsafe {
                std::slice::from_raw_parts(pixels.contents().as_ptr().cast::<u8>(), pixels.length())
            };
            let mut out = Vec::with_capacity((w * h * 4) as usize);
            for row in data.chunks(stride).take(h as usize) {
                for p in row[..w as usize * 4].as_chunks::<4>().0 {
                    out.extend([p[2], p[1], p[0], 255]);
                }
            }
            Some(out)
        })
    }

    /// Encodes a scene. The caller presents or copies the result and commits.
    fn draw(
        &mut self,
        target: &ProtocolObject<dyn MTLTexture>,
        scene: &mut Scene<'_>,
        fonts: &mut Fonts,
    ) -> Option<Object<dyn MTLCommandBuffer>> {
        let Frame { draws, rects, viewport } = self.batch.prepare(scene, fonts);
        let buffer = self.queue.commandBuffer()?;
        let desc = MTLRenderPassDescriptor::new();
        // SAFETY: index 0 is always valid.
        #[allow(unsafe_code)]
        let attachment = unsafe { desc.colorAttachments().objectAtIndexedSubscript(0) };
        let [red, green, blue, _] = scene.background.to_le_bytes().map(|b| f64::from(b) / 255.0);
        attachment.setTexture(Some(target));
        attachment.setLoadAction(MTLLoadAction::Clear);
        attachment.setStoreAction(MTLStoreAction::Store);
        attachment.setClearColor(MTLClearColor { red, green, blue, alpha: 1.0 });
        let pass = buffer.renderCommandEncoderWithDescriptor(&desc)?;

        let rect_bytes: &[u8] = bytemuck::cast_slice(&rects);
        let rect_buffer = if rect_bytes.len() > MAX_INLINE {
            let buffer = self.batch.backend.buffer(rect_bytes.len())?;
            write_buffer(&buffer, 0, rect_bytes);
            Some(buffer)
        } else {
            None
        };
        let bind_rects = || {
            set_vertex_bytes(&pass, bytemuck::bytes_of(&viewport), 0);
            match &rect_buffer {
                Some(buffer) => bind_buffer(&pass, buffer, 1),
                None => set_vertex_bytes(&pass, rect_bytes, 1),
            }
        };
        let whole = [0, 0, scene.width, scene.height];
        for draw in &draws {
            match draw {
                Draw::Rects(range) => {
                    pass.setRenderPipelineState(&self.gpu.pipelines.rect);
                    bind_rects();
                    draw_quads(&pass, range.start as usize, range.len());
                }
                Draw::Cells(id) | Draw::Glyphs(id) => {
                    let Some(grid) = self.batch.grid(*id) else { continue };
                    let Some(cells) = &grid.cells else { continue };
                    let uniform: &GridUniform = &grid.uniform;
                    set_vertex_bytes(&pass, bytemuck::bytes_of(uniform), 0);
                    bind_buffer(&pass, cells, 1);
                    if matches!(draw, Draw::Cells(_)) {
                        pass.setRenderPipelineState(&self.gpu.pipelines.cell);
                        set_fragment_uniform(&pass, uniform);
                    } else {
                        pass.setRenderPipelineState(&self.gpu.pipelines.glyph);
                        for (i, atlas) in self.batch.backend.atlases.iter().enumerate() {
                            bind_texture(&pass, atlas.as_deref(), i);
                        }
                    }
                    draw_quads(&pass, 0, grid.count());
                }
                Draw::Image { key, rect, clip } => {
                    let Some(image) = self.batch.image(*key) else { continue };
                    pass.setRenderPipelineState(&self.gpu.pipelines.image);
                    bind_rects();
                    bind_texture(&pass, Some(image), 0);
                    pass.setScissorRect(scissor(*clip));
                    draw_quads(&pass, *rect as usize, 1);
                    pass.setScissorRect(scissor(whole));
                }
            }
        }
        pass.endEncoding();
        Some(buffer)
    }
}

fn scissor([x, y, width, height]: [u32; 4]) -> MTLScissorRect {
    let [x, y, width, height] = [x, y, width, height].map(|v| v as usize);
    MTLScissorRect { x, y, width, height }
}

fn bind_buffer(
    pass: &ProtocolObject<dyn MTLRenderCommandEncoder>,
    buffer: &ProtocolObject<dyn MTLBuffer>,
    index: usize,
) {
    // SAFETY: offset zero is inside every buffer, and the command buffer keeps
    // the buffer alive.
    #[allow(unsafe_code)]
    unsafe {
        pass.setVertexBuffer_offset_atIndex(Some(buffer), 0, index);
    }
}

fn bind_texture(
    pass: &ProtocolObject<dyn MTLRenderCommandEncoder>,
    texture: Option<&ProtocolObject<dyn MTLTexture>>,
    index: usize,
) {
    // SAFETY: the shaders use at most two textures, and the command buffer
    // keeps them alive.
    #[allow(unsafe_code)]
    unsafe {
        pass.setFragmentTexture_atIndex(texture, index);
    }
}

fn set_fragment_uniform(pass: &ProtocolObject<dyn MTLRenderCommandEncoder>, uniform: &GridUniform) {
    let data = bytemuck::bytes_of(uniform);
    // SAFETY: as in `set_vertex_bytes`.
    #[allow(unsafe_code)]
    unsafe {
        pass.setFragmentBytes_length_atIndex(NonNull::from(data).cast::<c_void>(), data.len(), 0);
    }
}

const _: () = assert!(size_of::<RectInstance>() == 20 && size_of::<CellInstance>() == 28);
