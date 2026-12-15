use aether_core::Color;

pub type StyleId = u16;

bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct CellFlags: u16 {
        /// Left half of a two-column character.
        const WIDE = 1 << 0;
        /// Right half of a two-column character.
        const SPACER = 1 << 1;
        /// Blank last column left behind when a wide character wrapped.
        const WIDE_PAD = 1 << 2;
    }

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct Attrs: u16 {
        const BOLD = 1 << 0;
        const DIM = 1 << 1;
        const ITALIC = 1 << 2;
        const UNDERLINE = 1 << 3;
        const DOUBLE_UNDERLINE = 1 << 4;
        const CURLY_UNDERLINE = 1 << 5;
        const DOTTED_UNDERLINE = 1 << 6;
        const DASHED_UNDERLINE = 1 << 7;
        const BLINK = 1 << 8;
        const INVERSE = 1 << 9;
        const HIDDEN = 1 << 10;
        const STRIKE = 1 << 11;
        const OVERLINE = 1 << 12;
        const ANY_UNDERLINE = Self::UNDERLINE.bits() | Self::DOUBLE_UNDERLINE.bits()
            | Self::CURLY_UNDERLINE.bits() | Self::DOTTED_UNDERLINE.bits()
            | Self::DASHED_UNDERLINE.bits();
    }
}

/// Everything about a cell except its text. Interned, so cells hold a 16-bit ID.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Style {
    pub fg: Color,
    pub bg: Color,
    pub underline: Color,
    pub attrs: Attrs,
    /// Hyperlink table index plus one; zero means no link.
    pub link: u16,
}

const CLUSTER: u32 = 1 << 31;

/// A terminal cell: text, style and width in 8 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cell {
    content: u32,
    pub style: StyleId,
    pub flags: CellFlags,
}

const _: () = assert!(size_of::<Cell>() == 8);

impl Cell {
    pub const fn new(ch: char, style: StyleId) -> Self {
        Self { content: ch as u32, style, flags: CellFlags::empty() }
    }

    /// An empty cell carrying only a style (normally just a background).
    pub const fn blank(style: StyleId) -> Self {
        Self { content: 0, style, flags: CellFlags::empty() }
    }

    pub const fn with_flags(mut self, flags: CellFlags) -> Self {
        self.flags = flags;
        self
    }

    /// Points the cell at an interned multi-code-point grapheme.
    pub fn set_cluster(&mut self, index: u32) {
        self.content = CLUSTER | index;
    }

    pub const fn cluster(self) -> Option<u32> {
        if self.content & CLUSTER != 0 { Some(self.content & !CLUSTER) } else { None }
    }

    /// The single code point, or `None` for empty cells and clusters.
    pub const fn ch(self) -> Option<char> {
        if self.content == 0 || self.content & CLUSTER != 0 {
            None
        } else {
            char::from_u32(self.content)
        }
    }

    pub(crate) const fn from_parts(content: u32, style: StyleId, flags: CellFlags) -> Self {
        Self { content, style, flags }
    }

    pub(crate) const fn content(self) -> u32 {
        self.content
    }

    /// True if dropping the cell from the end of a row loses nothing.
    pub fn is_blank(self) -> bool {
        (self.content == 0 || self.content == ' ' as u32)
            && self.style == 0
            && (self.flags - CellFlags::WIDE_PAD).is_empty()
    }
}
