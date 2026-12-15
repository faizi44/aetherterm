/// A terminal colour as the program asked for it, before palette lookup.
///
/// `Default` is distinct from any indexed colour, so "default foreground" and
/// "colour 0" never get confused.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Color {
    #[default]
    Default,
    Indexed(u8),
    Rgb(Rgb),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub const fn hex(v: u32) -> Self {
        Self::new((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }

    /// Packed as `0xAABBGGRR`, which is RGBA byte order in little-endian memory.
    pub const fn packed(self) -> u32 {
        0xff00_0000 | (self.b as u32) << 16 | (self.g as u32) << 8 | self.r as u32
    }

    pub const fn from_packed(v: u32) -> Self {
        Self::new(v as u8, (v >> 8) as u8, (v >> 16) as u8)
    }

    /// Linear blend towards `other`; `t` runs from 0 to 255.
    pub fn mix(self, other: Rgb, t: u8) -> Rgb {
        let f = |a: u8, b: u8| {
            ((u32::from(a) * (255 - u32::from(t)) + u32::from(b) * u32::from(t)) / 255) as u8
        };
        Rgb::new(f(self.r, other.r), f(self.g, other.g), f(self.b, other.b))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Palette {
    pub indexed: Box<[Rgb; 256]>,
    pub foreground: Rgb,
    pub background: Rgb,
    pub cursor: Rgb,
    pub selection: Rgb,
}

const ANSI: [u32; 16] = [
    0x1b1f2a, 0xf0717b, 0x8fd18a, 0xe9c274, 0x6cb0f5, 0xc38bf0, 0x5fd0cf, 0xc6ccd8, 0x5a6377,
    0xff8f98, 0xa9e6a2, 0xf7d797, 0x93c8ff, 0xd9aeff, 0x86e6e4, 0xf1f4fa,
];

impl Default for Palette {
    fn default() -> Self {
        let mut indexed = Box::new([Rgb::default(); 256]);
        for (slot, hex) in indexed.iter_mut().zip(ANSI) {
            *slot = Rgb::hex(hex);
        }
        let level = |v: usize| if v == 0 { 0 } else { (55 + v * 40) as u8 };
        for i in 0..216 {
            indexed[16 + i] = Rgb::new(level(i / 36), level(i / 6 % 6), level(i % 6));
        }
        for i in 0..24 {
            let v = (8 + i * 10) as u8;
            indexed[232 + i] = Rgb::new(v, v, v);
        }
        Self {
            indexed,
            foreground: Rgb::hex(0xd5dae6),
            background: Rgb::hex(0x11141c),
            cursor: Rgb::hex(0x86e6e4),
            selection: Rgb::hex(0x2f3b57),
        }
    }
}

impl Palette {
    pub fn resolve(&self, color: Color, default: Rgb) -> Rgb {
        match color {
            Color::Default => default,
            Color::Indexed(i) => self.indexed[usize::from(i)],
            Color::Rgb(rgb) => rgb,
        }
    }
}

/// Parses `#rgb`, `#rrggbb` and the X11 `rgb:rr/gg/bb` form (1 to 4 digits each).
pub fn parse_color(text: &str) -> Option<Rgb> {
    if let Some(hex) = text.strip_prefix('#') {
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let v = u32::from_str_radix(hex, 16).ok()?;
        return match hex.len() {
            3 => Some(Rgb::new(
                (v >> 8 & 15) as u8 * 17,
                (v >> 4 & 15) as u8 * 17,
                (v & 15) as u8 * 17,
            )),
            6 => Some(Rgb::hex(v)),
            _ => None,
        };
    }
    let mut parts = text.strip_prefix("rgb:")?.split('/');
    let mut channel = || {
        let p = parts.next()?;
        if p.is_empty() || p.len() > 4 || !p.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let max = (1u32 << (4 * p.len())) - 1;
        Some((u32::from_str_radix(p, 16).ok()? * 255 / max) as u8)
    };
    let rgb = Rgb::new(channel()?, channel()?, channel()?);
    parts.next().is_none().then_some(rgb)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_colors() {
        assert_eq!(parse_color("#fff"), Some(Rgb::new(255, 255, 255)));
        assert_eq!(parse_color("#102030"), Some(Rgb::new(16, 32, 48)));
        assert_eq!(parse_color("rgb:ffff/0000/8080"), Some(Rgb::new(255, 0, 128)));
        for bad in ["", "#", "#12", "#+12", "rgb:1/2", "rgb:1/2/3/4", "rgb:/1/2", "rgb:12345/0/0"] {
            assert_eq!(parse_color(bad), None, "{bad}");
        }
    }

    #[test]
    fn default_differs_from_index_zero() {
        let p = Palette::default();
        assert_ne!(
            p.resolve(Color::Default, p.foreground),
            p.resolve(Color::Indexed(0), p.foreground)
        );
        assert_eq!(p.indexed[231], Rgb::new(255, 255, 255));
    }
}
