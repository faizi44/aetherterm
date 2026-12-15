use crate::cell::{Cell, CellFlags};
use memmap2::MmapMut;
use std::collections::VecDeque;

bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct RowFlags: u8 {
        /// The logical line continues on the next row.
        const WRAPPED = 1 << 0;
    }
}

/// Size of a chunk's data. Offsets into it fit in 16 bits.
const CHUNK_DATA: usize = 64 << 10;
const CHUNK_ROWS: usize = 1024;
const CHUNK_BYTES: usize = CHUNK_DATA + CHUNK_ROWS * size_of::<RowMeta>();

#[derive(Clone, Copy, Debug)]
struct RowMeta {
    start: u16,
    /// Number of cells.
    len: u16,
    /// Number of style runs.
    runs: u16,
    flags: RowFlags,
}

#[derive(Debug)]
struct Chunk {
    /// Absolute number of the first row stored here.
    first: u64,
    /// Packed rows, see [`pack`]. Mapped directly instead of allocated, so the
    /// system gets the memory back as soon as a chunk is dropped, and pages that
    /// were never written cost nothing.
    data: MmapMut,
    used: usize,
    rows: Vec<RowMeta>,
}

impl Chunk {
    fn new() -> Option<Self> {
        let data = MmapMut::map_anon(CHUNK_DATA).ok()?;
        Some(Self { first: 0, data, used: 0, rows: Vec::with_capacity(CHUNK_ROWS) })
    }

    fn row(&self, meta: RowMeta) -> &[u8] {
        &self.data[usize::from(meta.start)..self.used]
    }
}

/// Rows that scrolled off the top, packed and without trailing blanks.
///
/// A plain ASCII row takes one byte per character instead of the eight a screen
/// cell takes. Memory grows one chunk at a time and the oldest chunk is
/// recycled, so a full scrollback stops allocating.
#[derive(Debug)]
pub struct Scrollback {
    chunks: VecDeque<Chunk>,
    spare: Option<Chunk>,
    /// Absolute number of the oldest row still visible.
    base: u64,
    /// Absolute number the next pushed row will get.
    next: u64,
    max_rows: usize,
    max_chunks: usize,
    /// Reused to pack rows before they are stored.
    scratch: Vec<u8>,
}

// Lead bytes of cells that are not a plain ASCII character. The low three bits
// hold the cell flags.
const CHAR: u8 = 0x80;
const CLUSTER: u8 = 0x90;
const EMPTY: u8 = 0xa0;
const CLUSTER_BIT: u32 = 1 << 31;

/// Packs cells into `out` and returns the number of style runs.
///
/// First come the runs, each a style and a cell count of two bytes. Then the
/// cells: one byte for ASCII and for empty cells, four for anything else.
fn pack(cells: &[Cell], out: &mut Vec<u8>) -> u16 {
    out.clear();
    let mut runs = 0;
    for run in cells.chunk_by(|a, b| a.style == b.style) {
        out.extend(run[0].style.to_le_bytes());
        out.extend((run.len() as u16).to_le_bytes());
        runs += 1;
    }
    for cell in cells {
        let (content, flags) = (cell.content(), cell.flags.bits() as u8 & 7);
        match content {
            0..=0x7f if flags == 0 => out.push(content as u8),
            0 => out.push(EMPTY | flags),
            _ => {
                let kind = if content & CLUSTER_BIT != 0 { CLUSTER } else { CHAR };
                let [a, b, c, _] = content.to_le_bytes();
                out.extend([kind | flags, a, b, c]);
            }
        }
    }
    runs
}

/// Appends the cells of a packed row to `out`.
fn unpack(data: &[u8], runs: u16, len: u16, out: &mut Vec<Cell>) {
    let (runs, mut text) = data.split_at(usize::from(runs) * 4);
    out.reserve(usize::from(len));
    for run in runs.as_chunks::<4>().0 {
        let style = u16::from_le_bytes([run[0], run[1]]);
        for _ in 0..u16::from_le_bytes([run[2], run[3]]) {
            let [lead, rest @ ..] = text else { return };
            let flags = CellFlags::from_bits_truncate(u16::from(lead & 7));
            let (content, flags, used) = match (lead & 0xf8, rest) {
                (EMPTY, _) => (0, flags, 0),
                (CHAR, [a, b, c, ..]) => (u32::from_le_bytes([*a, *b, *c, 0]), flags, 3),
                (CLUSTER, [a, b, c, ..]) => {
                    (u32::from_le_bytes([*a, *b, *c, 0]) | CLUSTER_BIT, flags, 3)
                }
                _ => (u32::from(*lead), CellFlags::empty(), 0),
            };
            out.push(Cell::from_parts(content, style, flags));
            text = &rest[used..];
        }
    }
}

impl Scrollback {
    pub fn new(max_rows: usize, max_bytes: usize) -> Self {
        Self {
            chunks: VecDeque::new(),
            spare: None,
            base: 0,
            next: 0,
            max_rows,
            max_chunks: (max_bytes / CHUNK_BYTES).max(1),
            scratch: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        (self.next - self.base) as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn base(&self) -> u64 {
        self.base
    }

    pub fn next(&self) -> u64 {
        self.next
    }

    pub fn max_rows(&self) -> usize {
        self.max_rows
    }

    pub fn max_bytes(&self) -> usize {
        self.max_chunks * CHUNK_BYTES
    }

    /// Bytes reserved for rows, including unused chunk space.
    pub fn allocated_bytes(&self) -> usize {
        (self.chunks.len() + usize::from(self.spare.is_some())) * CHUNK_BYTES
    }

    /// Appends a row of at most `u16::MAX / 8` cells, which is far more than
    /// the column limit allows.
    pub fn push(&mut self, cells: &[Cell], flags: RowFlags) {
        if self.max_rows == 0 {
            self.next += 1;
            self.base = self.next;
            return;
        }
        // Wrapped rows keep their blanks: they are real text in the middle of a line.
        let len = if flags.contains(RowFlags::WRAPPED) {
            cells.len()
        } else {
            cells.iter().rposition(|c| !c.is_blank()).map_or(0, |i| i + 1)
        };
        // A cell takes at most eight bytes: four itself and four for a run.
        let cells = &cells[..len.min(CHUNK_DATA / 8 - 1)];
        let runs = pack(cells, &mut self.scratch);
        let size = self.scratch.len();
        let fits = self
            .chunks
            .back()
            .is_some_and(|c| c.used + size < CHUNK_DATA && c.rows.len() < CHUNK_ROWS);
        if !fits {
            if self.chunks.len() >= self.max_chunks {
                self.drop_front_chunk();
            }
            let Some(mut chunk) = self.spare.take().or_else(Chunk::new) else {
                // Out of memory: losing history beats losing the session.
                self.chunks.clear();
                self.next += 1;
                self.base = self.next;
                return;
            };
            chunk.first = self.next;
            self.chunks.push_back(chunk);
        }
        if let Some(chunk) = self.chunks.back_mut() {
            let start = chunk.used as u16;
            chunk.rows.push(RowMeta { start, len: cells.len() as u16, runs, flags });
            chunk.data[chunk.used..chunk.used + size].copy_from_slice(&self.scratch);
            chunk.used += size;
            self.next += 1;
        }
        if self.len() > self.max_rows {
            self.base = self.next - self.max_rows as u64;
            while self.chunks.front().is_some_and(|c| c.first + c.rows.len() as u64 <= self.base) {
                self.drop_front_chunk();
            }
        }
    }

    fn drop_front_chunk(&mut self) {
        if let Some(mut chunk) = self.chunks.pop_front() {
            self.base = self.base.max(chunk.first + chunk.rows.len() as u64);
            chunk.used = 0;
            chunk.rows.clear();
            self.spare = Some(chunk);
        }
    }

    /// Removes the newest row, appending its cells to `out`.
    pub fn pop(&mut self, out: &mut Vec<Cell>) -> Option<RowFlags> {
        if self.is_empty() {
            return None;
        }
        let chunk = self.chunks.back_mut()?;
        let meta = chunk.rows.pop()?;
        unpack(chunk.row(meta), meta.runs, meta.len, out);
        chunk.used = usize::from(meta.start);
        if chunk.rows.is_empty() {
            self.spare = self.chunks.pop_back();
        }
        self.next -= 1;
        Some(meta.flags)
    }

    /// Appends the row with an absolute number to `out`.
    pub fn read(&self, abs: u64, out: &mut Vec<Cell>) -> Option<RowFlags> {
        if abs < self.base || abs >= self.next {
            return None;
        }
        let i = self.chunks.partition_point(|c| c.first <= abs).checked_sub(1)?;
        let chunk = &self.chunks[i];
        let meta = *chunk.rows.get((abs - chunk.first) as usize)?;
        unpack(chunk.row(meta), meta.runs, meta.len, out);
        Some(meta.flags)
    }

    /// Drops about half of the rows, the oldest ones.
    pub fn drop_older_half(&mut self) {
        for _ in 0..self.chunks.len().div_ceil(2) {
            self.drop_front_chunk();
        }
    }

    /// Drops all rows and their memory. Row numbers keep counting.
    pub fn clear(&mut self) {
        self.chunks.clear();
        self.spare = None;
        self.base = self.next;
    }

    /// Changes the limits, dropping the oldest rows if needed.
    pub fn set_limits(&mut self, max_rows: usize, max_bytes: usize) {
        self.max_rows = max_rows;
        self.max_chunks = (max_bytes / CHUNK_BYTES).max(1);
        self.base = self.base.max(self.next.saturating_sub(max_rows as u64));
        while self.chunks.len() > self.max_chunks
            || self.chunks.front().is_some_and(|c| c.first + c.rows.len() as u64 <= self.base)
        {
            self.drop_front_chunk();
        }
        self.spare = None;
    }

    /// Releases the recycled chunk, if any.
    pub fn trim(&mut self) {
        self.spare = None;
    }

    pub fn for_each_cell(&self, mut f: impl FnMut(Cell)) {
        let mut cells = Vec::new();
        for chunk in &self.chunks {
            for meta in &chunk.rows {
                cells.clear();
                unpack(chunk.row(*meta), meta.runs, meta.len, &mut cells);
                cells.iter().for_each(|c| f(*c));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(text: &str) -> Vec<Cell> {
        text.chars().map(|c| Cell::new(c, 0)).collect()
    }

    #[test]
    fn enforces_row_limit_and_recycles() {
        let mut s = Scrollback::new(1000, 64 << 20);
        for i in 0..50_000u32 {
            s.push(&row(&format!("{i:<80}")), RowFlags::empty());
            assert!(s.len() <= 1000);
        }
        assert_eq!(s.len(), 1000);
        assert_eq!(s.base(), 49_000);
        let mut cells = Vec::new();
        assert!(s.read(49_000, &mut cells).is_some());
        let text: String = cells.iter().filter_map(|c| c.ch()).collect();
        assert_eq!(text, "49000");
        assert!(s.read(48_999, &mut cells).is_none() && s.read(50_000, &mut cells).is_none());
        // 1000 short rows span two chunks at most; one spare may remain.
        assert!(s.allocated_bytes() <= 3 * CHUNK_BYTES);
    }

    #[test]
    fn enforces_byte_limit() {
        let mut s = Scrollback::new(1_000_000, 4 * CHUNK_BYTES);
        let wide = row(&"x".repeat(1000));
        for _ in 0..10_000 {
            s.push(&wide, RowFlags::empty());
        }
        assert!(s.allocated_bytes() <= 5 * CHUNK_BYTES);
        assert!(s.read(s.base(), &mut Vec::new()).is_some());
    }

    #[test]
    fn plain_text_takes_a_byte_per_character() {
        let mut s = Scrollback::new(10_000, 64 << 20);
        for _ in 0..10_000 {
            s.push(&row(&"x".repeat(60)), RowFlags::empty());
        }
        assert!(s.allocated_bytes() < 900 << 10, "{}", s.allocated_bytes());
    }

    #[test]
    fn pop_returns_rows_in_reverse() {
        let mut s = Scrollback::new(10, 1 << 20);
        s.push(&row("a"), RowFlags::WRAPPED);
        s.push(&row("b"), RowFlags::empty());
        let mut out = Vec::new();
        assert_eq!(s.pop(&mut out), Some(RowFlags::empty()));
        assert_eq!(s.pop(&mut out), Some(RowFlags::WRAPPED));
        assert_eq!(s.pop(&mut out), None);
        assert_eq!(out, [row("b"), row("a")].concat());
    }

    #[test]
    fn zero_rows_stores_nothing() {
        let mut s = Scrollback::new(0, 1 << 20);
        s.push(&row("a"), RowFlags::empty());
        assert!(s.is_empty() && s.allocated_bytes() == 0);
        assert_eq!(s.next(), 1);
    }
}
