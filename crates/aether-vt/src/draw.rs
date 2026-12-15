use crate::modes::Modes;
use crate::search::Highlight;
use crate::terminal::{State, Terminal};
use aether_core::{BlockMark, Cursor, Frame, ImagePlacement, Line, RFlags, RenderCell, Rgb};
use aether_grid::{Attrs, Cell, CellFlags, Position, Style, StyleId};

const FLAGS: [(Attrs, RFlags); 9] = [
    (Attrs::BOLD, RFlags::BOLD),
    (Attrs::ITALIC, RFlags::ITALIC),
    (Attrs::UNDERLINE, RFlags::UNDERLINE),
    (Attrs::DOUBLE_UNDERLINE, RFlags::DOUBLE_UNDERLINE),
    (Attrs::CURLY_UNDERLINE, RFlags::CURLY_UNDERLINE),
    (Attrs::DOTTED_UNDERLINE, RFlags::DOTTED_UNDERLINE),
    (Attrs::DASHED_UNDERLINE, RFlags::DASHED_UNDERLINE),
    (Attrs::STRIKE, RFlags::STRIKE),
    (Attrs::OVERLINE, RFlags::OVERLINE),
];

impl Terminal {
    /// Copies changed rows into `frame` and marks them dirty there.
    ///
    /// `frame` may still hold changes the UI has not picked up; they stay
    /// marked, so a slow UI merges updates instead of queueing them.
    ///
    /// Returns `false` if the frame already showed the current state.
    pub fn draw(&mut self, frame: &mut Frame) -> bool {
        let modes = self.input_modes();
        let (cols, rows) = self.size();
        let s = self.state_mut();
        if (frame.cols, frame.rows) != (cols, rows) {
            frame.resize(cols, rows);
            s.force_full = true;
        }
        let start = s.grid().screen_start();
        let base = s.grid().history.base();
        if s.view.is_some_and(|v| v >= start) {
            s.view = None;
        }
        let top = s.view.map_or(start, |v| v.max(base));
        // A live view relies on per-row damage. A scrolled view mixes history
        // and screen rows, so any movement redraws it.
        let was_live = s.drawn.0 == s.drawn.1;
        let full =
            s.force_full || (top == start) != was_live || (top != start && s.drawn != (top, start));
        s.drawn = (top, start);

        let selection = s.selection_range();
        let hidden = (start - top) as usize;
        let mut changed = false;
        for (y, line) in frame.lines.iter_mut().enumerate() {
            if full || (y >= hidden && s.grid().screen.is_dirty(y - hidden)) {
                s.draw_line(top + y as u64, cols, selection, line);
                changed = true;
            }
        }
        s.force_full = false;
        s.grid_mut().screen.clear_dirty();

        let cursor = s.cursor_position();
        let row = cursor.row.saturating_sub(top) as usize;
        let cursor = Cursor {
            col: cursor.col,
            row,
            visible: s.modes.contains(Modes::CURSOR_VISIBLE) && row < rows,
            shape: s.cursor_shape,
            blink: s.modes.contains(Modes::CURSOR_BLINK),
            color: s.palette.cursor.packed(),
        };
        let background = s.screen_colors().1.packed();
        let total = (start - base) as usize;
        changed |= (frame.cursor, frame.modes, frame.background) != (cursor, modes, background)
            || (frame.scroll_offset, frame.scroll_total) != (hidden, total);
        frame.cursor = cursor;
        frame.modes = modes;
        frame.background = background;
        frame.scroll_offset = hidden;
        frame.scroll_total = total;
        // Placing, moving and deleting images all force a full redraw.
        frame.images.clear();
        for p in &s.graphics.placements[usize::from(s.alt_active)] {
            let row = p.pos.row as i64 - top as i64;
            if row < rows as i64 && row + i64::from(p.rows) > 0 {
                frame.images.push(ImagePlacement {
                    key: p.key,
                    data: p.data.clone(),
                    col: p.pos.col as i32,
                    row: row as i32,
                    cols: p.cols,
                    rows: p.rows,
                    z: p.z,
                });
            }
        }
        frame.images.sort_by_key(|i| i.z);
        changed
    }
}

impl State {
    /// Default foreground and background, swapped in reverse-screen mode.
    fn screen_colors(&self) -> (Rgb, Rgb) {
        let (fg, bg) = (self.palette.foreground, self.palette.background);
        if self.modes.contains(Modes::REVERSE_SCREEN) { (bg, fg) } else { (fg, bg) }
    }

    fn resolve(&self, id: StyleId) -> (RenderCell, bool) {
        let style = self.styles.get(u32::from(id)).copied().unwrap_or(Style::default());
        let (default_fg, default_bg) = self.screen_colors();
        let mut fg = self.palette.resolve(style.fg, default_fg);
        let mut bg = self.palette.resolve(style.bg, default_bg);
        if style.attrs.contains(Attrs::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if style.attrs.contains(Attrs::DIM) {
            fg = fg.mix(bg, 110);
        }
        let ul = self.palette.resolve(style.underline, fg);
        let mut flags = RFlags::empty();
        for (attr, flag) in FLAGS {
            flags.set(flag, style.attrs.contains(attr));
        }
        flags.set(RFlags::LINK, style.link != 0);
        flags.set(RFlags::BLINK, style.attrs.contains(Attrs::BLINK));
        let cell = RenderCell { ch: 0, fg: fg.packed(), bg: bg.packed(), ul: ul.packed(), flags };
        (cell, style.attrs.contains(Attrs::HIDDEN))
    }

    fn draw_line(
        &self,
        abs: u64,
        cols: usize,
        selection: Option<(Position, Position)>,
        line: &mut Line,
    ) {
        line.dirty = true;
        line.clusters.clear();
        line.mark = if self.alt_active { BlockMark::None } else { self.blocks.mark_at(abs) };
        line.cells.resize(cols, RenderCell::default());
        let row = self.grid().row(abs);
        let cells = row.as_ref().map_or(&[][..], |r| &r.cells);
        let blank = Cell::default();
        let selection_bg = self.palette.selection.packed();
        let mut memo = (0, self.resolve(0));
        for (x, out) in line.cells.iter_mut().enumerate() {
            let cell = cells.get(x).unwrap_or(&blank);
            if cell.style != memo.0 {
                memo = (cell.style, self.resolve(cell.style));
            }
            let (mut rendered, hidden) = memo.1;
            rendered.flags.set(RFlags::WIDE, cell.flags.contains(CellFlags::WIDE));
            rendered.flags.set(RFlags::SPACER, cell.flags.contains(CellFlags::SPACER));
            if !hidden {
                if let Some(text) = cell.cluster().and_then(|id| self.graphemes.get(id)) {
                    rendered.flags.insert(RFlags::CLUSTER);
                    rendered.ch = line.clusters.len() as u32;
                    line.clusters.push(text.clone());
                } else {
                    rendered.ch = cell.ch().map_or(0, |c| c as u32);
                }
            }
            let pos = Position { row: abs, col: x };
            if selection.is_some_and(|(start, end)| start <= pos && pos <= end) {
                rendered.bg = selection_bg;
            }
            *out = rendered;
        }
        let mark = self.palette.indexed[3];
        for (from, to, kind) in self.search.on_row(abs) {
            let to = to.saturating_add(1).min(cols);
            for out in line.cells.get_mut(from..to).unwrap_or_default() {
                match kind {
                    Highlight::Current => {
                        out.bg = mark.packed();
                        out.fg = self.palette.background.packed();
                    }
                    Highlight::Match => out.bg = mark.mix(self.palette.background, 160).packed(),
                }
            }
        }
    }
}
