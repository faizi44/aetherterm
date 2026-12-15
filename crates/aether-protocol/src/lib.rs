//! Pure parsers for terminal protocols: bytes in, typed requests out.
//!
//! Nothing here acts on a request. The terminal asks `aether-security` first.

mod kitty;
mod osc;
mod params;
mod sgr;

pub use kitty::{Compression, GraphicsCommand, GraphicsError, Medium, PixelFormat};
pub use osc::{ClipboardOp, DynamicColor, Osc, SemanticMark};
pub use params::Params;
pub use sgr::{Sgr, SgrIter, Underline};
