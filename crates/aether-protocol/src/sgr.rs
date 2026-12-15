use crate::Params;
use aether_core::{Color, Rgb};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Underline {
    None,
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

/// One "select graphic rendition" instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sgr {
    Reset,
    Bold,
    Dim,
    Italic,
    Underline(Underline),
    Blink,
    Inverse,
    Hidden,
    Strike,
    Overline,
    NoBoldDim,
    NoItalic,
    NoBlink,
    NoInverse,
    NoHidden,
    NoStrike,
    NoOverline,
    Foreground(Color),
    Background(Color),
    UnderlineColor(Color),
}

/// Iterates over the instructions in a parameter list, skipping unknown ones.
pub struct SgrIter<'a, I: Iterator<Item = &'a [u16]>> {
    groups: I,
    empty: bool,
}

impl Sgr {
    pub fn iter(params: &Params) -> SgrIter<'_, impl Iterator<Item = &[u16]>> {
        SgrIter { groups: params.groups(), empty: params.is_empty() }
    }
}

impl<'a, I: Iterator<Item = &'a [u16]>> SgrIter<'a, I> {
    /// Parses `38;5;n`, `38;2;r;g;b` and the colon forms of both.
    fn color(&mut self, group: &[u16]) -> Option<Color> {
        let byte = |v: u16| u8::try_from(v).ok();
        if group.len() > 1 {
            return match group[1..] {
                [5, n, ..] => Some(Color::Indexed(byte(n)?)),
                [2, r, g, b] | [2, _, r, g, b, ..] => {
                    Some(Color::Rgb(Rgb::new(byte(r)?, byte(g)?, byte(b)?)))
                }
                _ => None,
            };
        }
        let mut next = || self.groups.next().map(|g| g[0]);
        match next()? {
            5 => Some(Color::Indexed(byte(next()?)?)),
            2 => {
                let (r, g, b) = (next()?, next()?, next()?);
                Some(Color::Rgb(Rgb::new(byte(r)?, byte(g)?, byte(b)?)))
            }
            _ => None,
        }
    }
}

impl<'a, I: Iterator<Item = &'a [u16]>> Iterator for SgrIter<'a, I> {
    type Item = Sgr;

    fn next(&mut self) -> Option<Sgr> {
        if std::mem::take(&mut self.empty) {
            return Some(Sgr::Reset);
        }
        loop {
            let group = self.groups.next()?;
            let indexed = |v: u16| Color::Indexed(v as u8);
            return Some(match group[0] {
                0 => Sgr::Reset,
                1 => Sgr::Bold,
                2 => Sgr::Dim,
                3 => Sgr::Italic,
                4 => Sgr::Underline(match group.get(1) {
                    None | Some(1) => Underline::Single,
                    Some(0) => Underline::None,
                    Some(2) => Underline::Double,
                    Some(3) => Underline::Curly,
                    Some(4) => Underline::Dotted,
                    Some(5) => Underline::Dashed,
                    Some(_) => continue,
                }),
                5 | 6 => Sgr::Blink,
                7 => Sgr::Inverse,
                8 => Sgr::Hidden,
                9 => Sgr::Strike,
                21 => Sgr::Underline(Underline::Double),
                22 => Sgr::NoBoldDim,
                23 => Sgr::NoItalic,
                24 => Sgr::Underline(Underline::None),
                25 => Sgr::NoBlink,
                27 => Sgr::NoInverse,
                28 => Sgr::NoHidden,
                29 => Sgr::NoStrike,
                v @ 30..=37 => Sgr::Foreground(indexed(v - 30)),
                38 => match self.color(group) {
                    Some(c) => Sgr::Foreground(c),
                    None => continue,
                },
                39 => Sgr::Foreground(Color::Default),
                v @ 40..=47 => Sgr::Background(indexed(v - 40)),
                48 => match self.color(group) {
                    Some(c) => Sgr::Background(c),
                    None => continue,
                },
                49 => Sgr::Background(Color::Default),
                53 => Sgr::Overline,
                55 => Sgr::NoOverline,
                58 => match self.color(group) {
                    Some(c) => Sgr::UnderlineColor(c),
                    None => continue,
                },
                59 => Sgr::UnderlineColor(Color::Default),
                v @ 90..=97 => Sgr::Foreground(indexed(v - 82)),
                v @ 100..=107 => Sgr::Background(indexed(v - 92)),
                _ => continue,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> Vec<Sgr> {
        let mut p = Params::default();
        s.bytes().for_each(|b| p.feed(b));
        Sgr::iter(&p).collect()
    }

    #[test]
    fn parses() {
        let rgb = Color::Rgb(Rgb::new(1, 2, 3));
        assert_eq!(parse(""), [Sgr::Reset]);
        assert_eq!(parse("1;31"), [Sgr::Bold, Sgr::Foreground(Color::Indexed(1))]);
        assert_eq!(parse("38;2;1;2;3;1"), [Sgr::Foreground(rgb), Sgr::Bold]);
        assert_eq!(parse("38:2::1:2:3"), [Sgr::Foreground(rgb)]);
        assert_eq!(parse("38:2:1:2:3"), [Sgr::Foreground(rgb)]);
        assert_eq!(parse("48;5;200"), [Sgr::Background(Color::Indexed(200))]);
        assert_eq!(parse("4:3;58:5:9").len(), 2);
        assert_eq!(parse("97"), [Sgr::Foreground(Color::Indexed(15))]);
        // Malformed or truncated colours are skipped, not misread.
        assert_eq!(parse("38;5"), []);
        assert_eq!(parse("38;5;300;1"), [Sgr::Bold]);
        assert_eq!(parse("1000;7"), [Sgr::Inverse]);
    }
}
