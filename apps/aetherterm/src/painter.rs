use aether_config::Renderer;
#[cfg(all(feature = "gpu", target_os = "macos"))]
use aether_render::MetalRenderer as GpuRenderer;
#[cfg(feature = "gpu")]
use aether_render::batch::RenderOutcome;
use aether_render::{CpuRenderer, Fonts, Scene};
#[cfg(all(feature = "gpu", not(target_os = "macos")))]
use aether_wgpu::WgpuRenderer as GpuRenderer;
use std::num::NonZeroU32;
use std::sync::Arc;
#[cfg(feature = "gpu")]
use std::time::{Duration, Instant};
use winit::window::Window;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(feature = "gpu"), allow(dead_code))]
pub enum Painted {
    Yes,
    /// The window is hidden; it will ask again when it is shown.
    Hidden,
    /// Not this time. Draw again soon.
    Retry,
    /// The GPU failed for good. Draw again: the CPU has taken over.
    LostGpu,
}

/// Puts scenes on the window, by GPU or, failing that, by CPU.
pub struct Painter {
    kind: Kind,
    /// When the GPU last failed. Once is a driver update or another program's
    /// fault; twice in a short time means it does not work.
    #[cfg(feature = "gpu")]
    failed_at: Option<Instant>,
}

enum Kind {
    #[cfg(feature = "gpu")]
    Gpu(Box<GpuRenderer>),
    Cpu(Box<CpuPainter>),
    /// Between two renderers: both cannot have the window.
    #[cfg(feature = "gpu")]
    None,
}

#[cfg(feature = "gpu")]
const FAILS_AGAIN: Duration = Duration::from_secs(60);

pub struct CpuPainter {
    renderer: CpuRenderer,
    surface: softbuffer::Surface<Arc<Window>, Arc<Window>>,
    pixels: Vec<u32>,
}

impl Painter {
    /// Returns the painter and, if the GPU was wanted but unusable, why.
    pub fn new(window: &Arc<Window>, wanted: Renderer) -> Result<(Self, Option<String>), String> {
        let mut problem = None;
        let ready = |kind| Self {
            kind,
            #[cfg(feature = "gpu")]
            failed_at: None,
        };
        #[cfg(feature = "gpu")]
        if wanted != Renderer::Cpu {
            match Self::gpu(window) {
                Ok(gpu) => return Ok((ready(gpu), None)),
                Err(e) if wanted == Renderer::Gpu => return Err(e),
                Err(e) => problem = Some(e),
            }
        }
        #[cfg(not(feature = "gpu"))]
        if wanted == Renderer::Gpu {
            problem = Some("built without GPU support".into());
        }
        Ok((ready(Self::cpu(window)?), problem))
    }

    #[cfg(feature = "gpu")]
    fn gpu(window: &Arc<Window>) -> Result<Kind, String> {
        let size = window.inner_size();
        #[cfg(target_os = "macos")]
        let created = GpuRenderer::new(Some(window), size.width, size.height);
        #[cfg(not(target_os = "macos"))]
        let created = GpuRenderer::new(Some(window.clone().into()), size.width, size.height);
        created.map(|gpu| Kind::Gpu(Box::new(gpu))).map_err(|e| e.to_string())
    }

    /// Starts over with a new GPU renderer, or with the CPU if that does not
    /// help.
    #[cfg(feature = "gpu")]
    fn gpu_failed(&mut self, window: &Arc<Window>) -> Result<Painted, String> {
        let again = self.failed_at.is_some_and(|at| at.elapsed() < FAILS_AGAIN);
        self.failed_at = Some(Instant::now());
        self.kind = Kind::None;
        if !again && let Ok(gpu) = Self::gpu(window) {
            self.kind = gpu;
            return Ok(Painted::Retry);
        }
        self.kind = Self::cpu(window)?;
        Ok(Painted::LostGpu)
    }

    #[cfg(feature = "gpu")]
    fn outcome(&mut self, window: &Arc<Window>, outcome: RenderOutcome) -> Result<Painted, String> {
        Ok(match outcome {
            RenderOutcome::Presented => Painted::Yes,
            RenderOutcome::Hidden => Painted::Hidden,
            RenderOutcome::Busy => Painted::Retry,
            RenderOutcome::Failed => return self.gpu_failed(window),
        })
    }

    /// Waits until there is something to draw into. Call this before deciding
    /// what to draw, and go on only with `Painted::Yes`.
    pub fn begin(&mut self, window: &Arc<Window>) -> Result<Painted, String> {
        #[cfg(all(feature = "gpu", target_os = "macos"))]
        if let Kind::Gpu(gpu) = &mut self.kind {
            let outcome = gpu.begin();
            return self.outcome(window, outcome);
        }
        let _ = window;
        Ok(Painted::Yes)
    }

    /// Gives back what is on screen, for a window that nobody can see.
    pub fn conceal(&mut self, background: u32) {
        #[cfg(all(feature = "gpu", target_os = "macos"))]
        if let Kind::Gpu(gpu) = &mut self.kind {
            return gpu.conceal(background);
        }
        let _ = background;
        self.trim();
    }

    /// Makes the GPU fail, for the self-test. Returns `false` without one.
    pub fn fail(&mut self) -> bool {
        #[cfg(all(feature = "gpu", target_os = "macos"))]
        if let Kind::Gpu(gpu) = &mut self.kind {
            gpu.fail();
            return true;
        }
        false
    }

    fn cpu(window: &Arc<Window>) -> Result<Kind, String> {
        let context = softbuffer::Context::new(window.clone()).map_err(|e| e.to_string())?;
        let surface =
            softbuffer::Surface::new(&context, window.clone()).map_err(|e| e.to_string())?;
        let renderer = CpuRenderer::default();
        Ok(Kind::Cpu(Box::new(CpuPainter { renderer, surface, pixels: Vec::new() })))
    }

    pub fn resize(&mut self, _width: u32, _height: u32) {
        match &mut self.kind {
            #[cfg(feature = "gpu")]
            Kind::Gpu(gpu) => gpu.resize(_width, _height),
            // The CPU surface takes its size from each frame.
            _ => {}
        }
    }

    pub fn paint(
        &mut self,
        window: &Arc<Window>,
        scene: &mut Scene<'_>,
        fonts: &mut Fonts,
    ) -> Result<Painted, String> {
        match &mut self.kind {
            #[cfg(feature = "gpu")]
            Kind::Gpu(gpu) => {
                let outcome = gpu.render(scene, fonts);
                return self.outcome(window, outcome);
            }
            Kind::Cpu(cpu) => {
                let (Some(w), Some(h)) =
                    (NonZeroU32::new(scene.width), NonZeroU32::new(scene.height))
                else {
                    return Ok(Painted::Hidden);
                };
                let CpuPainter { renderer, surface, pixels } = &mut **cpu;
                pixels.resize((scene.width * scene.height) as usize, 0);
                renderer.render(scene, fonts, pixels);
                surface.resize(w, h).map_err(|e| e.to_string())?;
                let mut buffer = surface.buffer_mut().map_err(|e| e.to_string())?;
                for (out, p) in buffer.iter_mut().zip(pixels.iter()) {
                    // 0xAABBGGRR to 0x00RRGGBB.
                    *out = (p & 0xff) << 16 | p & 0xff00 | p >> 16 & 0xff;
                }
                window.pre_present_notify();
                buffer.present().map_err(|e| e.to_string())?;
            }
            #[cfg(feature = "gpu")]
            Kind::None => return Ok(Painted::Hidden),
        }
        Ok(Painted::Yes)
    }

    /// Frees memory that only drawing needs. Called when the window is still.
    pub fn trim(&mut self) {
        match &mut self.kind {
            #[cfg(feature = "gpu")]
            Kind::Gpu(gpu) => gpu.trim(),
            Kind::Cpu(cpu) => cpu.pixels = Vec::new(),
            #[cfg(feature = "gpu")]
            Kind::None => {}
        }
    }

    /// RGBA pixels of a scene, for the self-test.
    pub fn capture(&mut self, scene: &mut Scene<'_>, fonts: &mut Fonts) -> Option<Vec<u8>> {
        match &mut self.kind {
            #[cfg(feature = "gpu")]
            Kind::Gpu(gpu) => gpu.capture(scene, fonts),
            Kind::Cpu(cpu) => {
                let mut pixels = vec![0; (scene.width * scene.height) as usize];
                cpu.renderer.render(scene, fonts, &mut pixels);
                Some(pixels.into_iter().flat_map(u32::to_le_bytes).collect())
            }
            #[cfg(feature = "gpu")]
            Kind::None => None,
        }
    }
}
