//! Interface text (bars, dialogs, lists) built from the same cells as
//! terminal content, so one renderer draws everything.

use aether_core::{Line, Palette, RFlags, RenderCell, Rgb};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Interface colours derived from the terminal palette.
#[derive(Clone, Copy, Debug)]
pub struct Colors {
    pub text: Rgb,
    pub muted: Rgb,
    pub accent: Rgb,
    pub good: Rgb,
    pub bad: Rgb,
    pub warn: Rgb,
    pub bar: Rgb,
    pub panel: Rgb,
    pub raised: Rgb,
    pub line: Rgb,
}

impl Colors {
    pub fn new(p: &Palette) -> Self {
        let (fg, bg) = (p.foreground, p.background);
        Self {
            text: fg,
            muted: fg.mix(bg, 110),
            accent: p.indexed[6],
            good: p.indexed[2],
            bad: p.indexed[1],
            warn: p.indexed[3],
            bar: bg.mix(fg, 14),
            panel: bg.mix(fg, 22),
            raised: bg.mix(fg, 48),
            line: bg.mix(fg, 60),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Style {
    pub fg: Rgb,
    pub bg: Rgb,
    pub flags: RFlags,
}

impl Style {
    pub fn new(fg: Rgb, bg: Rgb) -> Self {
        Self { fg, bg, flags: RFlags::empty() }
    }

    pub fn bold(mut self) -> Self {
        self.flags |= RFlags::BOLD;
        self
    }
}

/// A block of styled text. Keeps track of which lines changed.
#[derive(Debug, Default)]
pub struct TextGrid {
    pub cols: usize,
    pub lines: Vec<Line>,
}

pub fn blank_line(cols: usize, bg: Rgb) -> Line {
    let cell = RenderCell { bg: bg.packed(), ..RenderCell::default() };
    Line { cells: vec![cell; cols], dirty: true, ..Line::default() }
}

/// Writes text into a line from column `at` and returns the next free column.
/// Text that does not fit is cut.
pub fn put(line: &mut Line, at: usize, text: &str, style: Style) -> usize {
    let mut col = at;
    for g in text.graphemes(true) {
        let width = g.width();
        if width == 0 {
            continue;
        }
        if col + width > line.cells.len() {
            break;
        }
        let mut cell = RenderCell {
            ch: 0,
            fg: style.fg.packed(),
            bg: style.bg.packed(),
            ul: style.fg.packed(),
            flags: style.flags,
        };
        let mut chars = g.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) => cell.ch = c as u32,
            _ => {
                cell.flags |= RFlags::CLUSTER;
                cell.ch = line.clusters.len() as u32;
                line.clusters.push(g.into());
            }
        }
        let spacer = RenderCell { ch: 0, flags: RFlags::SPACER, ..cell };
        if width > 1 {
            cell.flags |= RFlags::WIDE;
        }
        line.cells[col] = cell;
        for extra in 1..width {
            line.cells[col + extra] = spacer;
        }
        col += width;
    }
    col
}

/// Shortens text to `max` columns, marking the cut with an ellipsis.
pub fn fit(text: &str, max: usize) -> String {
    if text.width() <= max {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut used = 0;
    for g in text.graphemes(true) {
        if used + g.width() + 1 > max {
            break;
        }
        used += g.width();
        out.push_str(g);
    }
    if max > 0 {
        out.push('…');
    }
    out
}

/// Breaks text into lines of at most `width` columns, at spaces if possible.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut out = Vec::new();
    for paragraph in text.lines() {
        let mut line = String::new();
        for word in paragraph.split_inclusive(' ') {
            if line.width() + word.trim_end().width() > width && !line.is_empty() {
                out.push(std::mem::take(&mut line));
            }
            for g in word.graphemes(true) {
                if line.width() + g.width() > width {
                    if g == " " {
                        continue;
                    }
                    out.push(std::mem::take(&mut line));
                }
                line.push_str(g);
            }
        }
        out.push(line);
    }
    out
}

impl TextGrid {
    /// Replaces the contents, marking only the lines that differ.
    pub fn set(&mut self, cols: usize, mut lines: Vec<Line>) {
        if self.cols == cols && self.lines.len() == lines.len() {
            for (new, old) in lines.iter_mut().zip(&self.lines) {
                new.dirty = old.dirty || old.cells != new.cells || old.clusters != new.clusters;
            }
        }
        self.cols = cols;
        self.lines = lines;
    }

    pub fn text(&self) -> String {
        self.lines.iter().map(|l| l.text() + "\n").collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_and_fits() {
        assert_eq!(wrap("the quick brown fox", 10), ["the quick ", "brown fox"]);
        assert_eq!(wrap("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(wrap("a\n\nb", 4), ["a", "", "b"]);
        assert_eq!(fit("hello world", 6), "hello…");
        assert_eq!(fit("漢字漢字", 5), "漢字…");
        assert_eq!(fit("ok", 2), "ok");
    }

    #[test]
    fn only_changed_lines_are_dirty() {
        let style = Style::new(Rgb::default(), Rgb::default());
        let make = |text: &str| {
            let mut l = blank_line(5, Rgb::default());
            put(&mut l, 0, text, style);
            l
        };
        let mut grid = TextGrid::default();
        grid.set(5, vec![make("a"), make("b")]);
        grid.lines.iter_mut().for_each(|l| l.dirty = false);
        grid.set(5, vec![make("a"), make("c漢x")]);
        assert_eq!(grid.lines.iter().map(|l| l.dirty).collect::<Vec<_>>(), [false, true]);
        assert_eq!(grid.text(), "a\nc漢x\n");
    }
}
