use aether_core::{Palette, Rgb};

/// A built-in colour theme. Colours are `0xRRGGBB`.
pub struct Theme {
    pub name: &'static str,
    pub background: u32,
    pub foreground: u32,
    cursor: u32,
    selection: u32,
    /// The 8 normal colours, then the 8 bright ones. `None` keeps the defaults.
    ansi: Option<[u32; 16]>,
}

pub const THEMES: &[Theme] = &[
    Theme {
        name: "Aether",
        background: 0x11141c,
        foreground: 0xd5dae6,
        cursor: 0x86e6e4,
        selection: 0x2f3b57,
        ansi: None,
    },
    Theme {
        name: "Dracula",
        background: 0x282a36,
        foreground: 0xf8f8f2,
        cursor: 0xf8f8f2,
        selection: 0x44475a,
        ansi: Some([
            0x21222c, 0xff5555, 0x50fa7b, 0xf1fa8c, 0xbd93f9, 0xff79c6, 0x8be9fd, 0xf8f8f2,
            0x6272a4, 0xff6e6e, 0x69ff94, 0xffffa5, 0xd6acff, 0xff92df, 0xa4ffff, 0xffffff,
        ]),
    },
    Theme {
        name: "Nord",
        background: 0x2e3440,
        foreground: 0xd8dee9,
        cursor: 0xd8dee9,
        selection: 0x434c5e,
        ansi: Some([
            0x3b4252, 0xbf616a, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x88c0d0, 0xe5e9f0,
            0x4c566a, 0xbf616a, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x8fbcbb, 0xeceff4,
        ]),
    },
    Theme {
        name: "Tokyo Night",
        background: 0x1a1b26,
        foreground: 0xc0caf5,
        cursor: 0xc0caf5,
        selection: 0x283457,
        ansi: Some([
            0x15161e, 0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xa9b1d6,
            0x414868, 0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xc0caf5,
        ]),
    },
    Theme {
        name: "Catppuccin Mocha",
        background: 0x1e1e2e,
        foreground: 0xcdd6f4,
        cursor: 0xf5e0dc,
        selection: 0x585b70,
        ansi: Some([
            0x45475a, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xbac2de,
            0x585b70, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xa6adc8,
        ]),
    },
    Theme {
        name: "One Dark",
        background: 0x282c34,
        foreground: 0xabb2bf,
        cursor: 0x528bff,
        selection: 0x3e4451,
        ansi: Some([
            0x282c34, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xabb2bf,
            0x5c6370, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xffffff,
        ]),
    },
    Theme {
        name: "Gruvbox Dark",
        background: 0x282828,
        foreground: 0xebdbb2,
        cursor: 0xebdbb2,
        selection: 0x504945,
        ansi: Some([
            0x282828, 0xcc241d, 0x98971a, 0xd79921, 0x458588, 0xb16286, 0x689d6a, 0xa89984,
            0x928374, 0xfb4934, 0xb8bb26, 0xfabd2f, 0x83a598, 0xd3869b, 0x8ec07c, 0xebdbb2,
        ]),
    },
    Theme {
        name: "Solarized Dark",
        background: 0x002b36,
        foreground: 0x839496,
        cursor: 0x93a1a1,
        selection: 0x073642,
        ansi: Some([
            0x073642, 0xdc322f, 0x859900, 0xb58900, 0x268bd2, 0xd33682, 0x2aa198, 0xeee8d5,
            0x586e75, 0xcb4b16, 0x586e75, 0x657b83, 0x839496, 0x6c71c4, 0x93a1a1, 0xfdf6e3,
        ]),
    },
    Theme {
        name: "Green on Black",
        background: 0x000000,
        foreground: 0x28fe14,
        cursor: 0x38fe27,
        selection: 0x0b4a08,
        ansi: None,
    },
    Theme {
        name: "Solarized Light",
        background: 0xfdf6e3,
        foreground: 0x657b83,
        cursor: 0x586e75,
        selection: 0xeee8d5,
        ansi: Some([
            0x073642, 0xdc322f, 0x859900, 0xb58900, 0x268bd2, 0xd33682, 0x2aa198, 0xeee8d5,
            0x93a1a1, 0xcb4b16, 0x586e75, 0x657b83, 0x839496, 0x6c71c4, 0x93a1a1, 0x002b36,
        ]),
    },
    Theme {
        name: "GitHub Light",
        background: 0xffffff,
        foreground: 0x1f2328,
        cursor: 0x0969da,
        selection: 0xb6d6fd,
        ansi: Some([
            0x24292f, 0xcf222e, 0x116329, 0x4d2d00, 0x0969da, 0x8250df, 0x1b7c83, 0x6e7781,
            0x57606a, 0xa40e26, 0x1a7f37, 0x633c01, 0x218bff, 0xa475f9, 0x3192aa, 0x8c959f,
        ]),
    },
];

impl Theme {
    pub fn find(name: &str) -> Option<&'static Self> {
        THEMES.iter().find(|t| t.name.eq_ignore_ascii_case(name))
    }

    pub fn palette(&self) -> Palette {
        let mut palette = Palette {
            foreground: Rgb::hex(self.foreground),
            background: Rgb::hex(self.background),
            cursor: Rgb::hex(self.cursor),
            selection: Rgb::hex(self.selection),
            ..Palette::default()
        };
        for (slot, color) in palette.indexed.iter_mut().zip(self.ansi.iter().flatten()) {
            *slot = Rgb::hex(*color);
        }
        palette
    }
}
