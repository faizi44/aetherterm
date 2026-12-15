//! Helpers for tests that span several crates.

use aether_core::{Limits, Palette};
use aether_security::Policy;
use aether_vt::{Terminal, TerminalOptions};

/// A terminal with default settings and no image decoder.
pub fn terminal(cols: usize, rows: usize) -> Option<Terminal> {
    Terminal::new(TerminalOptions {
        cols,
        rows,
        limits: Limits::default(),
        policy: Policy::default(),
        palette: Palette::default(),
        cursor_shape: Default::default(),
        cursor_blink: false,
        local_host: String::new(),
        decoder: Box::new(|_, _| None),
    })
    .ok()
}
