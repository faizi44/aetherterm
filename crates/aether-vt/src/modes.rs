bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Modes: u32 {
        const APP_CURSOR = 1 << 0;
        const REVERSE_SCREEN = 1 << 1;
        const ORIGIN = 1 << 2;
        const AUTOWRAP = 1 << 3;
        const CURSOR_VISIBLE = 1 << 4;
        const CURSOR_BLINK = 1 << 5;
        const APP_KEYPAD = 1 << 6;
        const FOCUS = 1 << 7;
        const MOUSE_SGR = 1 << 8;
        const ALT_SCROLL = 1 << 9;
        const BRACKETED_PASTE = 1 << 10;
        const SYNC = 1 << 11;
        const INSERT = 1 << 12;
        const NEWLINE = 1 << 13;
    }
}

impl Default for Modes {
    fn default() -> Self {
        Self::AUTOWRAP | Self::CURSOR_VISIBLE | Self::ALT_SCROLL
    }
}

impl Modes {
    /// DEC private modes that are plain flags.
    pub fn from_dec(number: u16) -> Option<Self> {
        Some(match number {
            1 => Self::APP_CURSOR,
            5 => Self::REVERSE_SCREEN,
            6 => Self::ORIGIN,
            7 => Self::AUTOWRAP,
            12 => Self::CURSOR_BLINK,
            25 => Self::CURSOR_VISIBLE,
            66 => Self::APP_KEYPAD,
            1004 => Self::FOCUS,
            1006 => Self::MOUSE_SGR,
            1007 => Self::ALT_SCROLL,
            2004 => Self::BRACKETED_PASTE,
            2026 => Self::SYNC,
            _ => return None,
        })
    }
}
