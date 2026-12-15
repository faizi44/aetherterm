#![allow(dead_code, clippy::unwrap_used)]
use aether_core::{Frame, ImageData, Limits, Palette};
use aether_security::Policy;
use aether_vt::{Terminal, TerminalOptions};

pub fn options(cols: usize, rows: usize) -> TerminalOptions {
    TerminalOptions {
        cols,
        rows,
        limits: Limits::default(),
        policy: Policy::default(),
        palette: Palette::default(),
        cursor_shape: Default::default(),
        cursor_blink: false,
        local_host: "myhost.local".into(),
        decoder: Box::new(|data, _| {
            (data == b"PNG").then(|| ImageData { width: 1, height: 1, rgba: vec![1, 2, 3, 4] })
        }),
    }
}

pub fn term(cols: usize, rows: usize) -> Terminal {
    Terminal::new(options(cols, rows)).unwrap()
}

/// Feeds text and returns the visible rows.
pub fn show(t: &mut Terminal, input: &str) -> Vec<String> {
    t.advance(input.as_bytes());
    rows(t)
}

pub fn rows(t: &mut Terminal) -> Vec<String> {
    let mut frame = Frame::default();
    t.draw(&mut frame);
    // A fresh frame forces a full redraw, so nothing depends on damage here.
    frame.lines.iter().map(|l| l.text()).collect()
}

pub fn frame(t: &mut Terminal) -> Frame {
    let mut frame = Frame::default();
    t.draw(&mut frame);
    frame
}
