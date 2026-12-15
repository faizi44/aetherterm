//! Draws text grids, images and rectangles.
//!
//! The same [`Scene`] goes to every renderer: Metal here, wgpu in the
//! `aether-wgpu` crate, or the CPU. The same [`Fonts`] rasterises glyphs for all
//! of them, so they agree on every metric.

#[cfg(feature = "gpu")]
pub mod batch;
mod boxdraw;
mod cpu;
mod fonts;
#[cfg(all(target_os = "macos", feature = "gpu"))]
mod metal;
mod row;
mod scene;
mod search;

pub use cpu::CpuRenderer;
pub use fonts::{Bitmap, CellMetrics, FontError, Fonts, GlyphKey, GlyphText, RunCell};
#[cfg(all(target_os = "macos", feature = "gpu"))]
pub use metal::MetalRenderer;
pub use scene::{BlockCursor, GridView, Item, RectFill, Scene};
pub use search::on_found_fonts;
