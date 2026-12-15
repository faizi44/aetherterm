//! Shared primitives used by every other crate. No I/O, no platform code.

mod color;
mod frame;
mod limits;
mod queue;

pub use color::{Color, Palette, Rgb, parse_color};
pub use frame::{
    BlockMark, Cursor, CursorShape, Frame, ImageData, ImagePlacement, InputModes, Line, RFlags,
    RenderCell,
};
pub use limits::Limits;
pub use queue::{ByteQueue, QueueFull};
