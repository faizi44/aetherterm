use crate::fonts::{Fonts, GlyphKey, GlyphText, RunCell};
use aether_core::{Line, RFlags, RenderCell};

/// Longest run handed to the shaper at once.
const MAX_RUN: usize = 32;

fn cell_key(cell: &RenderCell, line: &Line) -> Option<GlyphKey> {
    let text = if cell.flags.contains(RFlags::CLUSTER) {
        GlyphText::Cluster(line.clusters.get(cell.ch as usize)?.clone())
    } else {
        GlyphText::Char(char::from_u32(cell.ch).filter(|c| !matches!(c, '\0' | ' '))?)
    };
    Some(GlyphKey {
        text,
        bold: cell.flags.contains(RFlags::BOLD),
        italic: cell.flags.contains(RFlags::ITALIC),
        wide: cell.flags.contains(RFlags::WIDE),
    })
}

/// The symbols that programming fonts combine.
fn symbol(cell: &RenderCell) -> Option<char> {
    let special = RFlags::CLUSTER | RFlags::WIDE | RFlags::SPACER;
    char::from_u32(cell.ch)
        .filter(|c| c.is_ascii_punctuation() && !matches!(c, '"' | '\'' | '`' | ','))
        .filter(|_| !cell.flags.intersects(special))
}

/// Finds the glyph of every cell in a line. `cursor` is the column of a block
/// cursor: ligatures are split there, so the character under it stays visible.
pub(crate) fn glyphs(
    line: &Line,
    cols: usize,
    cursor: Option<usize>,
    fonts: &mut Fonts,
    out: &mut Vec<Option<GlyphKey>>,
) {
    out.clear();
    out.extend(line.cells.iter().take(cols).map(|c| cell_key(c, line)));
    if !fonts.has_ligatures() {
        return;
    }
    let style = RFlags::BOLD | RFlags::ITALIC;
    let mut text = String::new();
    let mut x = 0;
    while x < out.len() {
        let first = line.cells[x];
        let start = x;
        text.clear();
        while x < out.len()
            && x - start < MAX_RUN
            && cursor != Some(x)
            && let Some(c) = symbol(&line.cells[x])
            && line.cells[x].fg == first.fg
            && line.cells[x].flags & style == first.flags & style
        {
            text.push(c);
            x += 1;
        }
        if text.len() < 2 {
            x = x.max(start + 1);
            continue;
        }
        let (bold, italic) =
            (first.flags.contains(RFlags::BOLD), first.flags.contains(RFlags::ITALIC));
        if let Some(cells) = fonts.shape_run(&text, bold, italic) {
            for (slot, cell) in out[start..x].iter_mut().zip(cells.iter()) {
                *slot = match *cell {
                    RunCell::Empty => None,
                    RunCell::Glyph { glyph, shift } => Some(GlyphKey {
                        text: GlyphText::Shaped { glyph, shift },
                        bold,
                        italic,
                        wide: false,
                    }),
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(text: &str, cursor: Option<usize>, colors: &[u32]) -> Vec<bool> {
        let (mut fonts, _) = Fonts::new("", 20.0, 1.0).unwrap();
        let cells = text
            .chars()
            .enumerate()
            .map(|(i, c)| RenderCell {
                ch: c as u32,
                fg: colors.get(i).copied().unwrap_or(1),
                ..RenderCell::default()
            })
            .collect();
        let line = Line { cells, ..Line::default() };
        let mut out = Vec::new();
        glyphs(&line, text.len(), cursor, &mut fonts, &mut out);
        assert_eq!(out.len(), text.len());
        out.iter().map(|k| !matches!(k, Some(GlyphKey { text: GlyphText::Char(_), .. }))).collect()
    }

    #[test]
    fn combines_only_where_it_should() {
        let t = true;
        let f = false;
        assert_eq!(keys("a->b", None, &[]), [f, t, t, f]);
        // The cursor splits the arrow.
        assert_eq!(keys("a->b", Some(1), &[]), [f, f, f, f]);
        assert_eq!(keys("a->b", Some(2), &[]), [f, f, f, f]);
        assert_eq!(keys("a->b", Some(3), &[]), [f, t, t, f]);
        // So does a change of colour.
        assert_eq!(keys("->", None, &[1, 2]), [f, f]);
    }
}
