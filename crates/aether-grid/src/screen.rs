use crate::cell::{Cell, CellFlags};
use crate::scrollback::{RowFlags, Scrollback};

#[derive(Clone, Copy, Debug)]
struct RowState {
    flags: RowFlags,
    dirty: bool,
}

/// The visible rows, stored as a ring so a full-screen scroll moves no cells.
#[derive(Debug)]
pub struct Screen {
    cols: usize,
    rows: usize,
    top: usize,
    cells: Vec<Cell>,
    state: Vec<RowState>,
}

impl Screen {
    pub(crate) fn try_new(cols: usize, rows: usize) -> Option<Self> {
        let count = cols.checked_mul(rows)?;
        let mut cells = Vec::new();
        cells.try_reserve_exact(count).ok()?;
        cells.resize(count, Cell::default());
        let state = vec![RowState { flags: RowFlags::empty(), dirty: true }; rows];
        Some(Self { cols, rows, top: 0, cells, state })
    }

    pub fn cols(&self) -> usize {
        self.cols
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    /// Bytes of cell storage.
    pub fn cell_bytes(&self) -> usize {
        size_of_val(self.cells.as_slice())
    }

    fn slot(&self, y: usize) -> usize {
        debug_assert!(y < self.rows);
        let i = self.top + y;
        if i >= self.rows { i - self.rows } else { i }
    }

    pub fn row(&self, y: usize) -> &[Cell] {
        let start = self.slot(y) * self.cols;
        &self.cells[start..start + self.cols]
    }

    /// Mutable access to a row; marks it dirty.
    pub fn row_mut(&mut self, y: usize) -> &mut [Cell] {
        let slot = self.slot(y);
        self.state[slot].dirty = true;
        let start = slot * self.cols;
        &mut self.cells[start..start + self.cols]
    }

    pub fn flags(&self, y: usize) -> RowFlags {
        self.state[self.slot(y)].flags
    }

    pub fn set_wrapped(&mut self, y: usize, wrapped: bool) {
        let slot = self.slot(y);
        self.state[slot].flags.set(RowFlags::WRAPPED, wrapped);
    }

    pub fn is_dirty(&self, y: usize) -> bool {
        self.state[self.slot(y)].dirty
    }

    pub fn mark_dirty(&mut self, y: usize) {
        let slot = self.slot(y);
        self.state[slot].dirty = true;
    }

    pub fn mark_all_dirty(&mut self) {
        self.state.iter_mut().for_each(|s| s.dirty = true);
    }

    pub fn clear_dirty(&mut self) {
        self.state.iter_mut().for_each(|s| s.dirty = false);
    }

    /// Blanks `from..to` in row `y`, also clearing wide characters cut in half.
    pub fn erase(&mut self, y: usize, from: usize, to: usize, fill: Cell) {
        let to = to.min(self.cols);
        if from >= to {
            return;
        }
        self.split_wide(y, from);
        self.split_wide(y, to);
        self.row_mut(y)[from..to].fill(fill);
        if to == self.cols {
            self.set_wrapped(y, false);
        }
    }

    /// Replaces a wide character that straddles column `x` with blanks.
    pub fn split_wide(&mut self, y: usize, x: usize) {
        if x == 0 || x >= self.cols || !self.row(y)[x].flags.contains(CellFlags::SPACER) {
            return;
        }
        let row = self.row_mut(y);
        for i in [x - 1, x] {
            row[i] = Cell::blank(row[i].style);
        }
    }

    fn blank_row(&mut self, y: usize, fill: Cell) {
        self.row_mut(y).fill(fill);
        self.set_wrapped(y, false);
    }

    fn copy_row(&mut self, from: usize, to: usize) {
        let (src, dst) = (self.slot(from), self.slot(to));
        self.cells.copy_within(src * self.cols..(src + 1) * self.cols, dst * self.cols);
        self.state[dst] = RowState { flags: self.state[src].flags, dirty: true };
    }

    /// Scrolls rows `top..bottom` up by `n`. Rows leaving the top of the screen
    /// go to `history` if given.
    pub fn scroll_up(
        &mut self,
        top: usize,
        bottom: usize,
        n: usize,
        fill: Cell,
        history: Option<&mut Scrollback>,
    ) {
        let bottom = bottom.min(self.rows);
        if top >= bottom || n == 0 {
            return;
        }
        let n = n.min(bottom - top);
        if top == 0
            && let Some(history) = history
        {
            for y in 0..n {
                history.push(self.row(y), self.flags(y));
            }
        }
        if top == 0 && bottom == self.rows {
            self.top = (self.top + n) % self.rows;
            self.mark_all_dirty();
        } else {
            for y in top..bottom - n {
                self.copy_row(y + n, y);
            }
        }
        for y in bottom - n..bottom {
            self.blank_row(y, fill);
        }
    }

    pub fn scroll_down(&mut self, top: usize, bottom: usize, n: usize, fill: Cell) {
        let bottom = bottom.min(self.rows);
        if top >= bottom || n == 0 {
            return;
        }
        let n = n.min(bottom - top);
        if top == 0 && bottom == self.rows {
            self.top = (self.top + self.rows - n) % self.rows;
            self.mark_all_dirty();
        } else {
            for y in (top + n..bottom).rev() {
                self.copy_row(y - n, y);
            }
        }
        for y in top..top + n {
            self.blank_row(y, fill);
        }
    }

    pub(crate) fn load_row(&mut self, y: usize, cells: &[Cell], flags: RowFlags) {
        let n = cells.len().min(self.cols);
        let row = self.row_mut(y);
        row[..n].copy_from_slice(&cells[..n]);
        row[n..].fill(Cell::default());
        let slot = self.slot(y);
        self.state[slot].flags = flags;
    }

    /// Blanks a wide character whose right half was cut off by a narrower width.
    pub(crate) fn split_cut_wide(&mut self, y: usize) {
        let last = self.cols - 1;
        if self.row(y)[last].flags.contains(CellFlags::WIDE) {
            let row = self.row_mut(y);
            row[last] = Cell::blank(row[last].style);
        }
    }

    /// Index after the last row holding anything, or zero.
    pub(crate) fn used_rows(&self) -> usize {
        (0..self.rows)
            .rev()
            .find(|y| self.row(*y).iter().any(|c| !c.is_blank()))
            .map_or(0, |y| y + 1)
    }

    pub fn for_each_cell(&self, mut f: impl FnMut(Cell)) {
        self.cells.iter().for_each(|c| f(*c));
    }
}
