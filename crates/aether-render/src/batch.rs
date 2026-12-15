//! The part of GPU drawing that is the same for every graphics API: which
//! glyphs sit where in the atlas, which rows need uploading, and in what order
//! to draw. A [`Backend`] only moves bytes.

use crate::fonts::{Bitmap, CellMetrics, Fonts, GlyphKey};
use crate::scene::{GridView, Item, Scene};
use aether_core::ImageData;
use bytemuck::{Pod, Zeroable};
use foldhash::fast::RandomState;
use std::collections::HashMap;

#[derive(Debug, thiserror::Error)]
pub enum GpuError {
    #[error("no usable GPU: {0}")]
    Unavailable(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderOutcome {
    Presented,
    /// The window is not visible. Draw again once it is.
    Hidden,
    /// No frame buffer was free in time. Worth another try.
    Busy,
    /// The GPU failed for good; switch to the CPU renderer.
    Failed,
}

/// Set in `CellInstance::flags` when the glyph is in the colour atlas.
const COLOR_GLYPH: u32 = 1 << 31;
const FIRST_ATLAS: u32 = 512;
const FIRST_COLOR_ATLAS: u32 = 256;
const MAX_MASK_ATLAS: u32 = 2048;
const MAX_COLOR_ATLAS: u32 = 1024;
const MAX_GLYPHS: usize = 16_384;
const ATLAS_RETRIES: usize = 5;

/// One cell as the shaders read it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct CellInstance {
    pub bg: u32,
    pub fg: u32,
    pub ul: u32,
    pub flags: u32,
    /// Atlas x, y, width and height. Zero width draws nothing.
    pub glyph: [u16; 4],
    pub offset: [i16; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct RectInstance {
    pub rect: [f32; 4],
    pub color: u32,
}

/// Per-grid constants as the shaders read them.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct GridUniform {
    pub viewport: [f32; 2],
    pub origin: [f32; 2],
    pub cell: [f32; 2],
    pub cols: u32,
    pub cursor_col: u32,
    pub cursor_row: u32,
    pub cursor_wide: u32,
    pub cursor_color: u32,
    pub cursor_text: u32,
    pub underline: f32,
    pub strike: f32,
    pub line: f32,
    pub pad: f32,
}

/// What a graphics API has to provide.
pub trait Backend {
    type Cells;
    type Image;

    /// Replaces the mask or colour atlas with an empty texture.
    fn new_atlas(&mut self, color: bool, size: u32);
    /// Copies a glyph into the atlas its `color` field selects.
    fn write_glyph(&mut self, x: u32, y: u32, bitmap: &Bitmap);
    fn new_cells(&mut self, count: usize) -> Self::Cells;
    fn write_cells(&mut self, cells: &Self::Cells, first: usize, data: &[CellInstance]);
    /// `None` if the image is too big for the GPU.
    fn new_image(&mut self, image: &ImageData) -> Option<Self::Image>;
}

/// One step of a frame, back to front.
pub enum Draw {
    Rects(std::ops::Range<u32>),
    /// Cell backgrounds and underlines of a grid.
    Cells(u64),
    Glyphs(u64),
    /// `rect` indexes [`Frame::rects`]; `clip` is x, y, width, height.
    Image {
        key: u64,
        rect: u32,
        clip: [u32; 4],
    },
}

pub struct Frame {
    pub draws: Vec<Draw>,
    pub rects: Vec<RectInstance>,
    /// Constants for rectangles and images: only the viewport size matters.
    pub viewport: GridUniform,
}

#[derive(Clone, Copy, Debug)]
struct Slot {
    rect: [u16; 4],
    offset: [i16; 2],
    color: bool,
}

/// Fills a square texture row by row. When full it starts over.
#[derive(Debug, Default)]
struct Shelves {
    size: u32,
    x: u32,
    y: u32,
    row: u32,
}

impl Shelves {
    fn place(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        if self.x + w > self.size {
            self.x = 0;
            self.y += self.row;
            self.row = 0;
        }
        if w > self.size || self.y + h > self.size {
            return None;
        }
        let at = (self.x, self.y);
        self.x += w;
        self.row = self.row.max(h);
        Some(at)
    }
}

pub struct Grid<C> {
    pub cells: C,
    pub uniform: GridUniform,
    cols: usize,
    rows: usize,
    generation: u64,
    /// Block cursor in the last frame, as row and column.
    cursor: Option<(usize, usize)>,
}

impl<C> Grid<C> {
    pub fn count(&self) -> usize {
        self.cols * self.rows
    }
}

/// A glyph did not fit into the mask or colour atlas.
struct AtlasFull {
    color: bool,
}

pub struct Batch<B: Backend> {
    pub backend: B,
    mask: Shelves,
    color: Shelves,
    glyphs: HashMap<GlyphKey, Option<Slot>, RandomState>,
    /// Bumped whenever atlas contents move; grids from before must re-upload.
    generation: u64,
    /// Of the fonts that the atlases were filled from.
    fonts: u64,
    /// The atlases were made smaller once, and had to grow again since.
    shrunk: bool,
    keep_size: bool,
    grids: HashMap<u64, Grid<B::Cells>>,
    images: HashMap<u64, Option<B::Image>>,
    scratch: Vec<CellInstance>,
    row: Vec<Option<GlyphKey>>,
}

impl<B: Backend> Batch<B> {
    pub fn new(mut backend: B) -> Self {
        backend.new_atlas(false, FIRST_ATLAS);
        // One texel until the first colour glyph shows up.
        backend.new_atlas(true, 1);
        Self {
            backend,
            mask: Shelves { size: FIRST_ATLAS, ..Shelves::default() },
            color: Shelves { size: 1, ..Shelves::default() },
            glyphs: HashMap::default(),
            generation: 1,
            fonts: 0,
            shrunk: false,
            keep_size: false,
            grids: HashMap::new(),
            images: HashMap::new(),
            scratch: Vec::new(),
            row: Vec::new(),
        }
    }

    pub fn grid(&self, id: u64) -> Option<&Grid<B::Cells>> {
        self.grids.get(&id)
    }

    pub fn image(&self, key: u64) -> Option<&B::Image> {
        self.images.get(&key)?.as_ref()
    }

    /// Frees working memory until the next frame.
    pub fn trim(&mut self) {
        self.scratch = Vec::new();
        // Much text in other scripts, or many emoji, made these big. Once they
        // have scrolled away, small ones will do, and if not they grow again
        // and stay.
        let big = self.mask.size > FIRST_ATLAS || self.color.size > FIRST_COLOR_ATLAS;
        if big && !self.keep_size {
            self.shrunk = true;
            self.backend.new_atlas(false, FIRST_ATLAS);
            self.backend.new_atlas(true, 1);
            self.mask = Shelves { size: FIRST_ATLAS, ..Shelves::default() };
            self.color = Shelves { size: 1, ..Shelves::default() };
            self.glyphs.clear();
            self.generation += 1;
        }
    }

    /// Uploads everything that changed and returns what to draw. The GPU must
    /// be done with earlier frames if the backend writes buffers in place.
    pub fn prepare(&mut self, scene: &mut Scene<'_>, fonts: &mut Fonts) -> Frame {
        let metrics = fonts.metrics();
        let revision = fonts.revision();
        if self.fonts != revision || self.glyphs.len() > MAX_GLYPHS {
            self.reset_atlas(None);
            self.fonts = revision;
        }
        // A full atlas is emptied and enlarged, which invalidates every grid.
        // If one screen overflows even the largest atlas, the last pass leaves
        // out the glyphs that do not fit.
        for attempt in 0..=ATLAS_RETRIES {
            let last_try = attempt == ATLAS_RETRIES;
            match self.upload_grids(scene, fonts, &metrics, last_try) {
                Ok(()) => break,
                Err(full) => self.reset_atlas(Some(full)),
            }
        }
        self.plan(scene, &metrics)
    }

    /// Orders the draw calls and collects rectangles. Also uploads new images
    /// and drops textures and buffers this frame does not use.
    fn plan(&mut self, scene: &Scene<'_>, m: &CellMetrics) -> Frame {
        let mut draws = Vec::new();
        let mut rects: Vec<RectInstance> = Vec::new();
        let mut used_images = Vec::new();
        let mut used_grids = Vec::new();
        for item in &scene.items {
            match item {
                Item::Rect(r) => {
                    let at = rects.len() as u32;
                    rects.push(RectInstance { rect: [r.x, r.y, r.w, r.h], color: r.color });
                    match draws.last_mut() {
                        Some(Draw::Rects(range)) if range.end == at => range.end += 1,
                        _ => draws.push(Draw::Rects(at..at + 1)),
                    }
                }
                Item::Grid(grid) => {
                    used_grids.push(grid.id);
                    draws.push(Draw::Cells(grid.id));
                    let mut glyphs = Some(Draw::Glyphs(grid.id));
                    for image in grid.images {
                        if image.z >= 0 {
                            draws.extend(glyphs.take());
                        }
                        let Some(clip) = clip(scene, grid, m) else { continue };
                        used_images.push(image.key);
                        let backend = &mut self.backend;
                        self.images
                            .entry(image.key)
                            .or_insert_with(|| backend.new_image(&image.data));
                        let (cw, ch) = (m.width as f32, m.height as f32);
                        draws.push(Draw::Image { key: image.key, rect: rects.len() as u32, clip });
                        rects.push(RectInstance {
                            rect: [
                                grid.x as f32 + image.col as f32 * cw,
                                grid.y as f32 + image.row as f32 * ch,
                                image.cols as f32 * cw,
                                image.rows as f32 * ch,
                            ],
                            color: 0,
                        });
                    }
                    draws.extend(glyphs);
                }
            }
        }
        self.images.retain(|key, _| used_images.contains(key));
        self.grids.retain(|id, _| used_grids.contains(id));
        let mut viewport = GridUniform::zeroed();
        viewport.viewport = [scene.width as f32, scene.height as f32];
        Frame { draws, rects, viewport }
    }

    /// Empties and enlarges the atlas that was full, or empties both.
    fn reset_atlas(&mut self, full: Option<AtlasFull>) {
        for (shelves, color, first, max) in [
            (&mut self.mask, false, FIRST_ATLAS, MAX_MASK_ATLAS),
            (&mut self.color, true, FIRST_COLOR_ATLAS, MAX_COLOR_ATLAS),
        ] {
            if full.as_ref().is_some_and(|f| f.color != color) {
                continue;
            }
            let size = (shelves.size * 2).clamp(first, max);
            if full.is_some() && size != shelves.size {
                self.keep_size |= self.shrunk && size > first;
                self.backend.new_atlas(color, size);
                shelves.size = size;
            }
            (shelves.x, shelves.y, shelves.row) = (0, 0, 0);
            self.glyphs.retain(|_, slot| slot.is_some_and(|s| s.color != color));
        }
        self.generation += 1;
    }

    fn slot(&mut self, key: GlyphKey, fonts: &mut Fonts) -> Result<Option<Slot>, AtlasFull> {
        if let Some(slot) = self.glyphs.get(&key) {
            return Ok(*slot);
        }
        let slot = match fonts.rasterize(&key) {
            Some(b) if b.width > 0 && b.height > 0 => {
                let shelves = if b.color { &mut self.color } else { &mut self.mask };
                let (x, y) =
                    shelves.place(b.width, b.height).ok_or(AtlasFull { color: b.color })?;
                self.backend.write_glyph(x, y, &b);
                Some(Slot {
                    rect: [x as u16, y as u16, b.width as u16, b.height as u16],
                    offset: [b.x as i16, b.y as i16],
                    color: b.color,
                })
            }
            _ => None,
        };
        self.glyphs.insert(key, slot);
        Ok(slot)
    }

    /// Uploads changed rows of every grid. On `Err` the caller must reset the
    /// atlas and start over; `last_try` skips glyphs that do not fit instead.
    fn upload_grids(
        &mut self,
        scene: &mut Scene<'_>,
        fonts: &mut Fonts,
        m: &CellMetrics,
        last_try: bool,
    ) -> Result<(), AtlasFull> {
        let viewport = [scene.width as f32, scene.height as f32];
        for item in &mut scene.items {
            let Item::Grid(grid) = item else { continue };
            let (cols, rows) = (grid.cols, grid.lines.len());
            if cols == 0 || rows == 0 {
                continue;
            }
            if self.grids.get(&grid.id).is_none_or(|g| (g.cols, g.rows) != (cols, rows)) {
                let cells = self.backend.new_cells(cols * rows);
                let uniform = GridUniform::zeroed();
                let entry = Grid { cells, uniform, cols, rows, generation: 0, cursor: None };
                self.grids.insert(grid.id, entry);
            }
            let cursor = grid.cursor.map(|c| (c.row, c.col));
            if let Some(entry) = self.grids.get_mut(&grid.id)
                && entry.cursor != cursor
            {
                // Ligatures split around the cursor, so its old and new row
                // look different even if their text did not change.
                let moved = entry.cursor.into_iter().chain(cursor);
                for (row, _) in moved.filter(|_| fonts.has_ligatures()) {
                    if let Some(line) = grid.lines.get_mut(row) {
                        line.dirty = true;
                    }
                }
                entry.cursor = cursor;
            }
            let generation = self.generation;
            let fresh = self.grids.get(&grid.id).is_some_and(|g| g.generation == generation);
            let mut y = 0;
            while y < rows {
                if fresh && !grid.lines[y].dirty {
                    y += 1;
                    continue;
                }
                // Send neighbouring changed rows together.
                let first = y;
                self.scratch.clear();
                while y < rows && (!fresh || grid.lines[y].dirty) {
                    self.build_row(grid, y, fonts, last_try)?;
                    y += 1;
                }
                if let Some(entry) = self.grids.get(&grid.id) {
                    self.backend.write_cells(&entry.cells, first * cols, &self.scratch);
                }
            }
            let cursor = grid.cursor;
            if let Some(entry) = self.grids.get_mut(&grid.id) {
                entry.generation = generation;
                entry.uniform = GridUniform {
                    viewport,
                    origin: [grid.x as f32, grid.y as f32],
                    cell: [m.width as f32, m.height as f32],
                    cols: cols as u32,
                    cursor_col: cursor.map_or(u32::MAX - 1, |c| c.col as u32),
                    cursor_row: cursor.map_or(u32::MAX, |c| c.row as u32),
                    cursor_wide: cursor.map_or(0, |c| u32::from(c.wide)),
                    cursor_color: cursor.map_or(0, |c| c.color),
                    cursor_text: cursor.map_or(0, |c| c.text),
                    underline: m.underline as f32,
                    strike: m.strike as f32,
                    line: m.line as f32,
                    pad: 0.0,
                };
            }
            grid.lines.iter_mut().for_each(|l| l.dirty = false);
        }
        Ok(())
    }

    fn build_row(
        &mut self,
        grid: &GridView<'_>,
        y: usize,
        fonts: &mut Fonts,
        last_try: bool,
    ) -> Result<(), AtlasFull> {
        let line = &grid.lines[y];
        let column = grid.cursor.filter(|c| c.row == y).map(|c| c.col);
        let mut keys = std::mem::take(&mut self.row);
        crate::row::glyphs(line, grid.cols, column, fonts, &mut keys);
        let mut result = Ok(());
        for x in 0..grid.cols {
            let cell = line.cells.get(x).copied().unwrap_or_default();
            let mut out = CellInstance {
                bg: cell.bg,
                fg: cell.fg,
                ul: cell.ul,
                flags: cell.flags.bits(),
                ..Default::default()
            };
            if let Some(key) = keys.get_mut(x).and_then(Option::take) {
                match self.slot(key, fonts) {
                    Ok(Some(slot)) => {
                        out.glyph = slot.rect;
                        out.offset = slot.offset;
                        out.flags |= if slot.color { COLOR_GLYPH } else { 0 };
                    }
                    Ok(None) => {}
                    Err(_) if last_try => {}
                    Err(full) => {
                        result = Err(full);
                        break;
                    }
                }
            }
            self.scratch.push(out);
        }
        self.row = keys;
        result
    }
}

/// The part of a grid inside the window, as a scissor rectangle.
fn clip(scene: &Scene<'_>, grid: &GridView<'_>, m: &CellMetrics) -> Option<[u32; 4]> {
    let (width, height) = (scene.width as i32, scene.height as i32);
    let x0 = grid.x.clamp(0, width) as u32;
    let y0 = grid.y.clamp(0, height) as u32;
    let x1 = (grid.x + grid.cols as i32 * m.width as i32).clamp(0, width) as u32;
    let y1 = (grid.y + grid.lines.len() as i32 * m.height as i32).clamp(0, height) as u32;
    (x1 > x0 && y1 > y0).then(|| [x0, y0, x1 - x0, y1 - y0])
}
