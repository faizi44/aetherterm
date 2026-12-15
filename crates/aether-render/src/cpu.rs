use crate::fonts::{Bitmap, CellMetrics, Fonts, GlyphKey};
use crate::scene::{GridView, Item, RectFill, Scene};
use aether_core::{ImagePlacement, RFlags, RenderCell};
use foldhash::fast::RandomState;
use std::collections::HashMap;

const MAX_GLYPHS: usize = 4096;

/// Software renderer, used when no GPU is available and for tests.
#[derive(Default)]
pub struct CpuRenderer {
    glyphs: HashMap<GlyphKey, Option<Bitmap>, RandomState>,
    /// Of the fonts that the bitmaps were made from.
    fonts: u64,
    row: Vec<Option<GlyphKey>>,
}

/// Pixels are packed like `Rgb::packed`.
struct Target<'a> {
    pixels: &'a mut [u32],
    w: i32,
    h: i32,
}

fn blend(under: u32, over: u32, alpha: u32) -> u32 {
    let f = |shift: u32| {
        let (a, b) = (under >> shift & 255, over >> shift & 255);
        ((a * (255 - alpha) + b * alpha + 127) / 255) << shift
    };
    0xff00_0000 | f(0) | f(8) | f(16)
}

impl Target<'_> {
    fn blend(&mut self, x: i32, y: i32, color: u32, alpha: u32) {
        if x >= 0 && y >= 0 && x < self.w && y < self.h && alpha > 0 {
            let p = &mut self.pixels[(y * self.w + x) as usize];
            *p = if alpha == 255 { color | 0xff00_0000 } else { blend(*p, color, alpha) };
        }
    }

    fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        let alpha = color >> 24;
        for y in y.max(0)..(y + h).min(self.h) {
            for x in x.max(0)..(x + w).min(self.w) {
                self.blend(x, y, color, alpha);
            }
        }
    }

    fn glyph(&mut self, x: i32, y: i32, b: &Bitmap, fg: u32) {
        for row in 0..b.height as i32 {
            for col in 0..b.width as i32 {
                let at = (row as u32 * b.width + col as u32) as usize;
                let (color, alpha) = if b.color {
                    let p = &b.data[at * 4..at * 4 + 4];
                    (u32::from_le_bytes([p[0], p[1], p[2], 255]), p[3])
                } else {
                    (fg, b.data[at])
                };
                self.blend(x + b.x + col, y + b.y + row, color, u32::from(alpha));
            }
        }
    }

    fn image(&mut self, p: &ImagePlacement, grid: &GridView<'_>, m: &CellMetrics) {
        let (w, h) = ((p.cols * m.width) as i32, (p.rows * m.height) as i32);
        let (left, top) = (grid.x + p.col * m.width as i32, grid.y + p.row * m.height as i32);
        let right = grid.x + (grid.cols as u32 * m.width) as i32;
        let bottom = grid.y + (grid.lines.len() as u32 * m.height) as i32;
        for y in top.max(grid.y).max(0)..(top + h).min(bottom).min(self.h) {
            for x in left.max(grid.x).max(0)..(left + w).min(right).min(self.w) {
                let sx = (x - left) as u64 * u64::from(p.data.width) / w as u64;
                let sy = (y - top) as u64 * u64::from(p.data.height) / h as u64;
                let at = (sy * u64::from(p.data.width) + sx) as usize * 4;
                if let Some([r, g, b, a]) = p.data.rgba.get(at..at + 4) {
                    let color = u32::from_le_bytes([*r, *g, *b, 255]);
                    self.blend(x, y, color, u32::from(*a));
                }
            }
        }
    }
}

impl CpuRenderer {
    /// Draws the whole scene into `pixels`, which holds `width * height` values
    /// packed like `Rgb::packed`.
    pub fn render(&mut self, scene: &mut Scene<'_>, fonts: &mut Fonts, pixels: &mut [u32]) {
        let (w, h) = (scene.width as i32, scene.height as i32);
        if pixels.len() < (w * h) as usize {
            return;
        }
        let metrics = fonts.metrics();
        let revision = fonts.revision();
        if self.fonts != revision || self.glyphs.len() > MAX_GLYPHS {
            self.glyphs.clear();
            self.fonts = revision;
        }
        pixels.fill(scene.background | 0xff00_0000);
        let mut target = Target { pixels, w, h };
        for item in &mut scene.items {
            match item {
                Item::Rect(RectFill { x, y, w, h, color }) => {
                    let (x0, y0) = (x.round() as i32, y.round() as i32);
                    let (x1, y1) = ((*x + *w).round() as i32, (*y + *h).round() as i32);
                    target.fill(x0, y0, x1 - x0, y1 - y0, *color);
                }
                Item::Grid(grid) => self.grid(grid, fonts, &metrics, &mut target),
            }
        }
    }

    fn grid(
        &mut self,
        grid: &mut GridView<'_>,
        fonts: &mut Fonts,
        m: &CellMetrics,
        target: &mut Target<'_>,
    ) {
        let (cw, ch) = (m.width as i32, m.height as i32);
        let cursor = grid.cursor;
        let under_cursor = |col: usize, row: usize| {
            cursor.filter(|c| c.row == row && (c.col == col || (c.wide && c.col + 1 == col)))
        };
        for (row, line) in grid.lines.iter().enumerate() {
            let y = grid.y + row as i32 * ch;
            for (col, cell) in line.cells.iter().take(grid.cols).enumerate() {
                let x = grid.x + col as i32 * cw;
                let bg = under_cursor(col, row).map_or(cell.bg, |c| c.color);
                target.fill(x, y, cw, ch, bg);
                decorate(target, x, y, col as i32 * cw, cell, m);
            }
        }
        grid.images.iter().filter(|i| i.z < 0).for_each(|i| target.image(i, grid, m));
        for (row, line) in grid.lines.iter().enumerate() {
            let y = grid.y + row as i32 * ch;
            let column = cursor.filter(|c| c.row == row).map(|c| c.col);
            crate::row::glyphs(line, grid.cols, column, fonts, &mut self.row);
            for (col, (cell, key)) in line.cells.iter().zip(self.row.drain(..)).enumerate() {
                let Some(key) = key else { continue };
                let x = grid.x + col as i32 * cw;
                let fg = under_cursor(col, row).map_or(cell.fg, |c| c.text);
                let glyph = self.glyphs.entry(key).or_insert_with_key(|key| fonts.rasterize(key));
                if let Some(bitmap) = glyph {
                    target.glyph(x, y, bitmap, fg);
                }
            }
        }
        grid.images.iter().filter(|i| i.z >= 0).for_each(|i| target.image(i, grid, m));
        grid.lines.iter_mut().for_each(|l| l.dirty = false);
    }
}

/// Underlines, strike-through and overline. Mirrors `decoration` in the shader.
fn decorate(
    target: &mut Target<'_>,
    x: i32,
    y: i32,
    phase: i32,
    cell: &RenderCell,
    m: &CellMetrics,
) {
    let f = cell.flags;
    let t = m.line as i32;
    let (w, u) = (m.width as i32, y + m.underline);
    if f.intersects(RFlags::UNDERLINE | RFlags::DOUBLE_UNDERLINE) {
        target.fill(x, u, w, t, cell.ul);
    }
    if f.contains(RFlags::DOUBLE_UNDERLINE) {
        target.fill(x, u - 2 * t, w, t, cell.ul);
    }
    if f.contains(RFlags::DOTTED_UNDERLINE) {
        (0..w)
            .filter(|i| (phase + i) / t % 2 == 0)
            .for_each(|i| target.fill(x + i, u, 1, t, cell.ul));
    }
    if f.contains(RFlags::DASHED_UNDERLINE) {
        (0..w)
            .filter(|i| (phase + i) % w < w * 2 / 3)
            .for_each(|i| target.fill(x + i, u, 1, t, cell.ul));
    }
    if f.contains(RFlags::CURLY_UNDERLINE) {
        for i in 0..w {
            let angle = (phase + i) as f32 * std::f32::consts::TAU / w as f32;
            let top = (angle.sin() * t as f32).round() as i32;
            target.fill(x + i, u - t + top, 1, t, cell.ul);
        }
    }
    if f.contains(RFlags::STRIKE) {
        target.fill(x, y + m.strike, w, t, cell.fg);
    }
    if f.contains(RFlags::OVERLINE) {
        target.fill(x, y, w, t, cell.fg);
    }
}
