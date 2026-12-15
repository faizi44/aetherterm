use std::sync::Arc;

bitflags::bitflags! {
    /// Render flags. Colours are already resolved, so renderers need no palette.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct RFlags: u32 {
        const BOLD = 1 << 0;
        const ITALIC = 1 << 1;
        const UNDERLINE = 1 << 2;
        const DOUBLE_UNDERLINE = 1 << 3;
        const CURLY_UNDERLINE = 1 << 4;
        const DOTTED_UNDERLINE = 1 << 5;
        const DASHED_UNDERLINE = 1 << 6;
        const STRIKE = 1 << 7;
        const OVERLINE = 1 << 8;
        const WIDE = 1 << 9;
        /// Right half of a wide cell. Drawn by the cell to its left.
        const SPACER = 1 << 10;
        /// `ch` indexes `Line::clusters` instead of holding a code point.
        const CLUSTER = 1 << 11;
        const LINK = 1 << 12;
        const BLINK = 1 << 13;
    }
}

/// One cell ready to draw. `fg`, `bg` and `ul` are packed as `Rgb::packed`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderCell {
    pub ch: u32,
    pub fg: u32,
    pub bg: u32,
    pub ul: u32,
    pub flags: RFlags,
}

impl Default for RenderCell {
    fn default() -> Self {
        Self { ch: 0, fg: u32::MAX, bg: 0xff00_0000, ul: u32::MAX, flags: RFlags::empty() }
    }
}

/// State of the command block that starts on a line, for the gutter mark.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BlockMark {
    #[default]
    None,
    Running,
    Success,
    Failure,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    pub cells: Vec<RenderCell>,
    /// Multi-code-point graphemes used on this line.
    pub clusters: Vec<Arc<str>>,
    pub mark: BlockMark,
    pub dirty: bool,
}

impl Line {
    /// Text of the line without trailing blanks.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for cell in &self.cells {
            if cell.flags.contains(RFlags::SPACER) {
                continue;
            }
            if cell.flags.contains(RFlags::CLUSTER) {
                out.push_str(self.clusters.get(cell.ch as usize).map_or("\u{fffd}", |c| c));
            } else {
                out.push(char::from_u32(cell.ch).filter(|c| *c != '\0').unwrap_or(' '));
            }
        }
        out.truncate(out.trim_end().len());
        out
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorShape {
    #[default]
    Block,
    Underline,
    Bar,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cursor {
    pub col: usize,
    pub row: usize,
    pub visible: bool,
    pub shape: CursorShape,
    pub blink: bool,
    pub color: u32,
}

/// Terminal modes that change how input is encoded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InputModes {
    pub app_cursor: bool,
    pub app_keypad: bool,
    pub bracketed_paste: bool,
    pub focus_events: bool,
    pub alternate_scroll: bool,
    pub alt_screen: bool,
    /// 0 = off, otherwise the DEC mode number (9, 1000, 1002 or 1003).
    pub mouse: u16,
    pub mouse_sgr: bool,
    /// Kitty keyboard protocol flags.
    pub kitty_keys: u8,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ImageData {
    pub width: u32,
    pub height: u32,
    /// Straight-alpha RGBA, `width * height * 4` bytes.
    pub rgba: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct ImagePlacement {
    /// Unique per pixel content, so renderers can cache textures by it.
    pub key: u64,
    pub data: Arc<ImageData>,
    pub col: i32,
    /// Viewport row; may be negative when the top is scrolled off.
    pub row: i32,
    pub cols: u32,
    pub rows: u32,
    pub z: i32,
}

/// Everything the UI needs to draw and drive one session.
#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub cols: usize,
    pub rows: usize,
    pub lines: Vec<Line>,
    pub cursor: Cursor,
    pub modes: InputModes,
    pub images: Vec<ImagePlacement>,
    pub background: u32,
    /// Rows between the viewport and the bottom of the buffer.
    pub scroll_offset: usize,
    pub scroll_total: usize,
}

impl Frame {
    /// Resizes line storage and marks everything dirty.
    pub fn resize(&mut self, cols: usize, rows: usize) {
        self.cols = cols;
        self.rows = rows;
        self.lines.resize_with(rows, Line::default);
        for line in &mut self.lines {
            line.cells.resize(cols, RenderCell::default());
            line.dirty = true;
        }
    }

    pub fn text(&self) -> String {
        let mut out = String::new();
        for line in &self.lines {
            out.push_str(&line.text());
            out.push('\n');
        }
        out.truncate(out.trim_end().len());
        out
    }
}
