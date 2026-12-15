use crate::cell::{Cell, CellFlags};
use crate::screen::Screen;
use crate::scrollback::{RowFlags, Scrollback};
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum GridError {
    #[error("terminal size must be at least 2 columns by 1 row")]
    InvalidDimensions,
    #[error("terminal size exceeds the configured limit")]
    CapacityExceeded,
    #[error("not enough memory for the terminal grid")]
    AllocationFailed,
}

/// A place in the buffer. `row` is absolute: it keeps counting as rows scroll
/// away, so it identifies the same text until the row is evicted or reflowed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub row: u64,
    pub col: usize,
}

#[derive(Clone, Debug)]
pub struct RowRef<'a> {
    /// May be shorter than the grid: trailing blanks are not stored in history.
    pub cells: Cow<'a, [Cell]>,
    pub wrapped: bool,
}

/// A screen plus the rows that scrolled off it.
#[derive(Debug)]
pub struct Grid {
    pub screen: Screen,
    pub history: Scrollback,
    max_cols: usize,
    max_rows: usize,
}

impl Grid {
    pub fn new(
        cols: usize,
        rows: usize,
        limits: &aether_core::Limits,
        scrollback_rows: usize,
    ) -> Result<Self, GridError> {
        let (max_cols, max_rows) = (limits.max_cols, limits.max_rows);
        Ok(Self {
            screen: Self::make_screen(cols, rows, max_cols, max_rows)?,
            history: Scrollback::new(scrollback_rows, limits.scrollback_bytes),
            max_cols,
            max_rows,
        })
    }

    fn make_screen(
        cols: usize,
        rows: usize,
        max_cols: usize,
        max_rows: usize,
    ) -> Result<Screen, GridError> {
        // Two columns is the minimum that can hold a wide character.
        if cols < 2 || rows == 0 {
            return Err(GridError::InvalidDimensions);
        }
        if cols > max_cols || rows > max_rows {
            return Err(GridError::CapacityExceeded);
        }
        Screen::try_new(cols, rows).ok_or(GridError::AllocationFailed)
    }

    /// Absolute number of the first screen row.
    pub fn screen_start(&self) -> u64 {
        self.history.next()
    }

    /// Absolute number one past the last row.
    pub fn end(&self) -> u64 {
        self.history.next() + self.screen.rows() as u64
    }

    pub fn row(&self, abs: u64) -> Option<RowRef<'_>> {
        if let Some(y) = abs.checked_sub(self.screen_start()) {
            let y = y as usize;
            return (y < self.screen.rows()).then(|| RowRef {
                cells: Cow::Borrowed(self.screen.row(y)),
                wrapped: self.screen.flags(y).contains(RowFlags::WRAPPED),
            });
        }
        let mut cells = Vec::new();
        let flags = self.history.read(abs, &mut cells)?;
        Some(RowRef { cells: Cow::Owned(cells), wrapped: flags.contains(RowFlags::WRAPPED) })
    }

    pub fn for_each_cell(&self, mut f: impl FnMut(Cell)) {
        self.screen.for_each_cell(&mut f);
        self.history.for_each_cell(&mut f);
    }

    /// Resizes without rewrapping, for the alternate screen. `cursor_row` is a
    /// screen row and is kept visible.
    pub fn resize_plain(
        &mut self,
        cols: usize,
        rows: usize,
        cursor_row: &mut usize,
    ) -> Result<(), GridError> {
        let mut next = Self::make_screen(cols, rows, self.max_cols, self.max_rows)?;
        let skip = (*cursor_row + 1).saturating_sub(rows);
        for y in 0..rows.min(self.screen.rows() - skip) {
            let row = self.screen.row(y + skip);
            next.load_row(y, &row[..row.len().min(cols)], RowFlags::empty());
            next.split_cut_wide(y);
        }
        *cursor_row -= skip;
        self.screen = next;
        Ok(())
    }

    /// Resizes and rewraps logical lines to the new width.
    ///
    /// `cursor` and every position in `tracked` are moved along with their text.
    pub fn resize(
        &mut self,
        cols: usize,
        rows: usize,
        cursor: &mut Position,
        tracked: &mut [&mut Position],
    ) -> Result<(), GridError> {
        let mut screen = Self::make_screen(cols, rows, self.max_cols, self.max_rows)?;
        let old_start = self.screen_start();
        let old_rows = self.screen.rows();
        let cursor_row = cursor.row.saturating_sub(old_start) as usize;
        let used = self.screen.used_rows().max(cursor_row + 1).min(old_rows);
        let was_full = used == old_rows;
        let end = old_start + used as u64;

        let mut top = Position { row: old_start, col: 0 };
        // Room for everything the old screen can turn into, so that nothing at
        // or below the cursor is evicted before the new screen is cut out.
        let screen_rows = rows + used * self.screen.cols().div_ceil(cols - 1);
        let mut out = Reflow {
            rows: Scrollback::new(
                self.history.max_rows() + screen_rows,
                self.history.max_bytes() + 2 * screen_rows * cols * size_of::<Cell>() + (1 << 20),
            ),
            cols,
            line: Vec::new(),
            marks: Vec::new(),
        };
        let mut order: Vec<&mut Position> = Vec::with_capacity(tracked.len() + 2);
        order.push(cursor);
        order.push(&mut top);
        order.extend(tracked.iter_mut().map(|p| &mut **p));
        order.sort_by_key(|p| p.row);
        let mut order = order.into_iter().peekable();

        for abs in self.history.base()..end {
            let Some(row) = self.row(abs) else { continue };
            let offset = out.line.len();
            while let Some(p) = order.next_if(|p| p.row <= abs) {
                // Positions in evicted rows stay pinned to the oldest row.
                let col = if p.row < abs { 0 } else { p.col };
                out.marks.push((offset + col, p));
            }
            let cells = match row.cells.last() {
                Some(c) if c.flags.contains(CellFlags::WIDE_PAD) => {
                    &row.cells[..row.cells.len() - 1]
                }
                _ => &row.cells,
            };
            out.line.extend_from_slice(cells);
            if !row.wrapped || abs + 1 == end {
                out.finish_line();
            }
        }
        for p in order {
            *p = Position { row: out.rows.next(), col: 0 };
        }

        let mut lines = out.rows;
        let total = lines.next();
        let last_screen = total.saturating_sub(rows as u64);
        let mut start = top.row.max(last_screen);
        if was_full && rows > old_rows {
            // Growing a full screen pulls history back into view.
            start = last_screen;
        }
        // The cursor must stay on screen, even if rows below it are cut off.
        start = start.min(cursor.row).max(lines.base());
        let mut buf = Vec::with_capacity(cols);
        while lines.next() > start + rows as u64 {
            buf.clear();
            if lines.pop(&mut buf).is_none() {
                break;
            }
        }
        let total = lines.next();
        for y in (0..(total - start) as usize).rev() {
            buf.clear();
            if let Some(flags) = lines.pop(&mut buf) {
                screen.load_row(y, &buf, flags);
            }
        }
        // Re-apply the real limits now that the screen rows are out.
        lines.trim();
        lines.set_limits(self.history.max_rows(), self.history.max_bytes());
        self.history = lines;
        self.screen = screen;
        Ok(())
    }
}

struct Reflow<'a> {
    rows: Scrollback,
    cols: usize,
    line: Vec<Cell>,
    /// Offsets into `line` and the positions that should follow them.
    marks: Vec<(usize, &'a mut Position)>,
}

impl Reflow<'_> {
    fn finish_line(&mut self) {
        let keep = self.line.iter().rposition(|c| !c.is_blank()).map_or(0, |i| i + 1);
        self.line.truncate(keep);
        let mut at = 0;
        loop {
            let rest = &self.line[at..];
            let last = rest.len() <= self.cols;
            let mut take = rest.len().min(self.cols);
            let cut = !last && rest[take - 1].flags.contains(CellFlags::WIDE);
            if cut {
                take -= 1;
            }
            let row = self.rows.next();
            for (offset, p) in &mut self.marks {
                if *offset != usize::MAX && (*offset < at + take || last) {
                    **p = Position { row, col: (*offset - at).min(self.cols - 1) };
                    *offset = usize::MAX;
                }
            }
            if cut {
                let mut padded = rest[..take].to_vec();
                padded.push(Cell::default().with_flags(CellFlags::WIDE_PAD));
                self.rows.push(&padded, RowFlags::WRAPPED);
            } else {
                let flags = if last { RowFlags::empty() } else { RowFlags::WRAPPED };
                self.rows.push(&rest[..take], flags);
            }
            at += take;
            if last {
                break;
            }
        }
        self.line.clear();
        self.marks.clear();
    }
}
