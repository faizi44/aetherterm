use crate::terminal::State;
use aether_grid::{CellFlags, Position};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SelectionKind {
    #[default]
    Char,
    Word,
    Line,
}

#[derive(Clone, Copy, Debug)]
pub struct Selection {
    pub anchor: Position,
    pub head: Position,
    pub kind: SelectionKind,
}

const WORD_BREAKS: &str = " \t\"'`()[]{}<>|;,│";

impl State {
    /// Text in the active grid from `start` to `end`, both inclusive. Soft
    /// wraps are joined and trailing blanks dropped.
    pub(crate) fn text_between(&self, start: Position, end: Position, max: usize) -> String {
        let grid = self.grid();
        let mut out = String::new();
        let mut line_start = 0;
        for abs in start.row.max(grid.history.base())..=end.row.min(grid.end().saturating_sub(1)) {
            let Some(row) = grid.row(abs) else { continue };
            let from = if abs == start.row { start.col } else { 0 };
            let to = if abs == end.row { end.col + 1 } else { usize::MAX };
            for cell in row.cells.iter().take(to).skip(from) {
                if cell.flags.intersects(CellFlags::SPACER | CellFlags::WIDE_PAD) {
                    continue;
                }
                match cell.cluster() {
                    Some(id) => out.push_str(self.graphemes.get(id).map_or("\u{fffd}", |g| g)),
                    None => out.push(cell.ch().unwrap_or(' ')),
                }
            }
            if out.len() > max {
                let cut = (0..=max).rev().find(|i| out.is_char_boundary(*i)).unwrap_or(0);
                out.truncate(cut);
                return out;
            }
            if !row.wrapped {
                let keep = out[line_start..].trim_end_matches(' ').len();
                out.truncate(line_start + keep);
                if abs < end.row {
                    out.push('\n');
                }
                line_start = out.len();
            }
        }
        out
    }

    fn is_word_at(&self, pos: Position) -> bool {
        let Some(cell) = self.grid().row(pos.row).and_then(|r| r.cells.get(pos.col).copied())
        else {
            return false;
        };
        cell.cluster().is_some()
            || cell.flags.contains(CellFlags::SPACER)
            || cell.ch().is_some_and(|c| !WORD_BREAKS.contains(c))
    }

    /// The ordered, expanded ends of the selection, both inclusive.
    pub(crate) fn selection_range(&self) -> Option<(Position, Position)> {
        let sel = self.selection?;
        let (mut start, mut end) =
            if sel.anchor <= sel.head { (sel.anchor, sel.head) } else { (sel.head, sel.anchor) };
        let grid = self.grid();
        let cols = grid.screen.cols();
        match sel.kind {
            SelectionKind::Char => {}
            SelectionKind::Word => {
                if self.is_word_at(start) {
                    while start.col > 0 && self.is_word_at(Position { col: start.col - 1, ..start })
                    {
                        start.col -= 1;
                    }
                }
                if self.is_word_at(end) {
                    while end.col + 1 < cols
                        && self.is_word_at(Position { col: end.col + 1, ..end })
                    {
                        end.col += 1;
                    }
                }
            }
            SelectionKind::Line => {
                while start.row > grid.history.base()
                    && grid.row(start.row - 1).is_some_and(|r| r.wrapped)
                {
                    start.row -= 1;
                }
                while grid.row(end.row).is_some_and(|r| r.wrapped) {
                    end.row += 1;
                }
                start.col = 0;
                end.col = cols - 1;
            }
        }
        // Include both halves of wide characters at the edges.
        let flag = |p: Position, f| {
            grid.row(p.row).is_some_and(|r| r.cells.get(p.col).is_some_and(|c| c.flags.contains(f)))
        };
        if start.col > 0 && flag(start, CellFlags::SPACER) {
            start.col -= 1;
        }
        if flag(end, CellFlags::WIDE) {
            end.col += 1;
        }
        Some((start, end))
    }
}
