//! Terminal engine: an incremental VT parser driving bounded terminal state.
//!
//! Feed bytes to [`Terminal::advance`], then collect replies, events and
//! damage. No threads, no I/O, no rendering.

mod blocks;
mod csi;
mod draw;
mod graphics;
mod modes;
mod parser;
mod search;
mod selection;
mod terminal;

pub use blocks::Block;
pub use graphics::ImageDecoder;
pub use parser::{Handler, Parser, Sequence};
pub use search::SearchStatus;
pub use selection::SelectionKind;
pub use terminal::{Event, Terminal, TerminalOptions};
