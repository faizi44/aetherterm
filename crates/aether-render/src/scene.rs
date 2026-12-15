use aether_core::{ImagePlacement, Line};

/// A filled rectangle in pixels. `color` is packed like `Rgb::packed`, with
/// the top byte as alpha.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RectFill {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub color: u32,
}

/// A block cursor, drawn as a recoloured cell. Other shapes are rectangles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockCursor {
    pub col: usize,
    pub row: usize,
    pub wide: bool,
    pub color: u32,
    pub text: u32,
}

/// A grid of text cells at a pixel position.
pub struct GridView<'a> {
    /// Stable identity, so unchanged lines need not be uploaded again.
    pub id: u64,
    pub x: i32,
    pub y: i32,
    pub cols: usize,
    /// Renderers clear the dirty marks of the lines they have drawn.
    pub lines: &'a mut [Line],
    pub cursor: Option<BlockCursor>,
    pub images: &'a [ImagePlacement],
}

pub enum Item<'a> {
    Rect(RectFill),
    Grid(GridView<'a>),
}

/// Everything in one window frame, back to front.
pub struct Scene<'a> {
    pub width: u32,
    pub height: u32,
    pub background: u32,
    pub items: Vec<Item<'a>>,
}
