//! Terminal storage: 8-byte cells, interned styles, a ring-buffer screen and
//! chunked scrollback. Single owner, no locks, no I/O.

mod cell;
mod grid;
mod intern;
mod screen;
mod scrollback;

pub use cell::{Attrs, Cell, CellFlags, Style, StyleId};
pub use grid::{Grid, GridError, Position, RowRef};
pub use intern::{BitSet, Interner};
pub use screen::Screen;
pub use scrollback::{RowFlags, Scrollback};
