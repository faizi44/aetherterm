use crate::modes::Modes;
use crate::parser::Sequence;
use crate::terminal::{State, set_underline};
use aether_core::{Color, CursorShape};
use aether_grid::{Attrs, Style};
use aether_protocol::{Sgr, Underline};
use std::fmt::Write as _;

const MAX_KEY_STACK: usize = 16;

impl State {
    pub(crate) fn handle_csi(&mut self, seq: &Sequence) {
        let p = &seq.params;
        // Most counts treat zero and missing as one.
        let n = usize::from(p.get_or(0, 1));
        let (cols, rows) = (self.grid().screen.cols(), self.grid().screen.rows());
        let (row, col) = (self.cursor.row, self.cursor.col);
        match (seq.private, seq.intermediate, seq.action) {
            (0, 0, b'@') => self.insert_cells(n),
            (0, 0, b'A') => {
                let min = if row >= self.top { self.top } else { 0 };
                self.move_to(row.saturating_sub(n).max(min), col);
            }
            (0, 0, b'B' | b'e') => self.move_down(n, col),
            (0, 0, b'C' | b'a') => self.move_to(row, col + n),
            (0, 0, b'D') => self.move_to(row, col.saturating_sub(n)),
            (0, 0, b'E') => self.move_down(n, 0),
            (0, 0, b'F') => {
                let min = if row >= self.top { self.top } else { 0 };
                self.move_to(row.saturating_sub(n).max(min), 0);
            }
            (0, 0, b'G' | b'`') => self.move_to(row, n - 1),
            (0, 0, b'H' | b'f') => self.goto(n - 1, usize::from(p.get_or(1, 1)) - 1),
            (0, 0, b'I') => self.tab(n, false),
            (0 | b'?', 0, b'J') => self.erase_screen(p.get(0)),
            (0 | b'?', 0, b'K') => {
                let (from, to) = match p.get(0) {
                    0 => (col, cols),
                    1 => (0, col + 1),
                    2 => (0, cols),
                    _ => return,
                };
                let fill = self.fill();
                self.grid_mut().screen.erase(row, from, to, fill);
                self.cursor.pending_wrap = false;
            }
            (0, 0, b'L') if (self.top..self.bottom).contains(&row) => {
                self.scroll_down(row, n);
                self.move_to(row, 0);
            }
            (0, 0, b'M') if (self.top..self.bottom).contains(&row) => {
                // Deleted lines are gone, not history, even from the top row.
                let (bottom, fill) = (self.bottom, self.fill());
                self.grid_mut().screen.scroll_up(row, bottom, n, fill, None);
                self.move_to(row, 0);
            }
            (0, 0, b'P') => self.delete_cells(n),
            (0, 0, b'S') => self.scroll_up(self.top, n),
            (0, 0, b'T') => self.scroll_down(self.top, n),
            (0, 0, b'X') => {
                let fill = self.fill();
                self.grid_mut().screen.erase(row, col, col + n, fill);
                self.cursor.pending_wrap = false;
            }
            (0, 0, b'Z') => self.tab(n, true),
            (0, 0, b'b') => self.repeat(n),
            (0, 0, b'c') if p.get(0) == 0 => self.reply(b"\x1b[?62;22c"),
            (b'>', 0, b'c') if p.get(0) == 0 =>
            // Vim only uses modern mouse reports from version 277 on.
            {
                self.reply(b"\x1b[>1;277;0c")
            }
            (0, 0, b'd') => self.goto(n - 1, col),
            (0, 0, b'g') => match p.get(0) {
                0 => self.clear_tabs(false),
                3 => self.clear_tabs(true),
                _ => {}
            },
            (0, 0, b'h' | b'l') => {
                let on = seq.action == b'h';
                for group in p.groups() {
                    match group[0] {
                        4 => self.set_mode_flag(Modes::INSERT, on),
                        20 => self.set_mode_flag(Modes::NEWLINE, on),
                        _ => {}
                    }
                }
            }
            (b'?', 0, b'h' | b'l') => {
                let on = seq.action == b'h';
                p.groups().for_each(|g| self.set_dec_mode(g[0], on));
            }
            (0, 0, b'm') => self.set_graphics(seq),
            (0 | b'?', 0, b'n') => match p.get(0) {
                5 if seq.private == 0 => self.reply(b"\x1b[0n"),
                6 => {
                    let origin = self.modes.contains(Modes::ORIGIN);
                    let line = row + 1 - if origin { self.top } else { 0 };
                    let mark = if seq.private == 0 { "" } else { "?" };
                    self.reply(format!("\x1b[{mark}{line};{}R", col + 1).as_bytes());
                }
                _ => {}
            },
            (0, b'!', b'p') => self.soft_reset(),
            (b'?' | 0, b'$', b'p') => {
                let (mode, dec) = (p.get(0), seq.private != 0);
                let mark = if dec { "?" } else { "" };
                let value = self.query_mode(mode, dec);
                self.reply(format!("\x1b[{mark}{mode};{value}$y").as_bytes());
            }
            (0, b' ', b'q') => self.set_cursor_shape(p.get(0)),
            (b'>', 0, b'q') if p.get(0) == 0 => {
                let version = env!("CARGO_PKG_VERSION");
                self.reply(format!("\x1bP>|AetherTerm {version}\x1b\\").as_bytes());
            }
            (0, 0, b'r') => {
                let top = n - 1;
                let bottom = usize::from(p.get_or(1, rows as u16)).min(rows);
                if top + 1 < bottom {
                    self.top = top;
                    self.bottom = bottom;
                    self.goto(0, 0);
                }
            }
            (0, 0, b's') if p.is_empty() => self.save_cursor(),
            (0, 0, b'u') => self.restore_cursor(),
            // Sizes only. Moving the window and reporting its title are never
            // honoured: a reported title is program text arriving as input.
            (0, 0, b't') => {
                let (w, h) = (usize::from(self.cell_px.0), usize::from(self.cell_px.1));
                let text = match p.get(0) {
                    14 => format!("\x1b[4;{};{}t", h * rows, w * cols),
                    16 => format!("\x1b[6;{h};{w}t"),
                    18 => format!("\x1b[8;{rows};{cols}t"),
                    22 if p.get(1) != 1 => return self.save_title(),
                    23 if p.get(1) != 1 => return self.restore_title(),
                    _ => return,
                };
                self.reply(text.as_bytes());
            }
            (b'?' | b'>' | b'<' | b'=', 0, b'u') => self.key_protocol(seq),
            _ => {}
        }
    }

    /// Moves without regard to origin mode, clamped to the screen.
    fn move_to(&mut self, row: usize, col: usize) {
        let screen = &self.grid().screen;
        let (cols, rows) = (screen.cols(), screen.rows());
        self.cursor.row = row.min(rows - 1);
        self.cursor.col = col.min(cols - 1);
        self.cursor.pending_wrap = false;
    }

    fn move_down(&mut self, n: usize, col: usize) {
        let rows = self.grid().screen.rows();
        let max = if self.cursor.row < self.bottom { self.bottom } else { rows };
        self.move_to((self.cursor.row + n).min(max - 1), col);
    }

    fn set_dec_mode(&mut self, number: u16, on: bool) {
        if let Some(flag) = Modes::from_dec(number) {
            return self.set_mode_flag(flag, on);
        }
        match number {
            9 | 1000 | 1002 | 1003 => self.mouse = if on { number } else { 0 },
            47 | 1047 => self.set_alt_screen(on, false),
            1048 if on => self.save_cursor(),
            1048 => self.restore_cursor(),
            1049 => self.set_alt_screen(on, true),
            _ => {}
        }
    }

    /// DECRPM values: 0 unknown, 1 set, 2 reset.
    fn query_mode(&self, number: u16, dec: bool) -> u8 {
        let on = match (dec, number) {
            (false, 4) => self.modes.contains(Modes::INSERT),
            (false, 20) => self.modes.contains(Modes::NEWLINE),
            (false, _) => return 0,
            (true, 9 | 1000 | 1002 | 1003) => self.mouse == number,
            (true, 47 | 1047 | 1049) => self.alt_active,
            (true, _) => match Modes::from_dec(number) {
                Some(flag) => self.modes.contains(flag),
                None => return 0,
            },
        };
        if on { 1 } else { 2 }
    }

    fn set_graphics(&mut self, seq: &Sequence) {
        let mut style = self.cursor.style;
        for op in Sgr::iter(&seq.params) {
            let attrs = &mut style.attrs;
            match op {
                Sgr::Reset => style = Style { link: style.link, ..Style::default() },
                Sgr::Bold => attrs.insert(Attrs::BOLD),
                Sgr::Dim => attrs.insert(Attrs::DIM),
                Sgr::Italic => attrs.insert(Attrs::ITALIC),
                Sgr::Blink => attrs.insert(Attrs::BLINK),
                Sgr::Inverse => attrs.insert(Attrs::INVERSE),
                Sgr::Hidden => attrs.insert(Attrs::HIDDEN),
                Sgr::Strike => attrs.insert(Attrs::STRIKE),
                Sgr::Overline => attrs.insert(Attrs::OVERLINE),
                Sgr::NoBoldDim => attrs.remove(Attrs::BOLD | Attrs::DIM),
                Sgr::NoItalic => attrs.remove(Attrs::ITALIC),
                Sgr::NoBlink => attrs.remove(Attrs::BLINK),
                Sgr::NoInverse => attrs.remove(Attrs::INVERSE),
                Sgr::NoHidden => attrs.remove(Attrs::HIDDEN),
                Sgr::NoStrike => attrs.remove(Attrs::STRIKE),
                Sgr::NoOverline => attrs.remove(Attrs::OVERLINE),
                Sgr::Underline(kind) => set_underline(
                    &mut style,
                    match kind {
                        Underline::None => Attrs::empty(),
                        Underline::Single => Attrs::UNDERLINE,
                        Underline::Double => Attrs::DOUBLE_UNDERLINE,
                        Underline::Curly => Attrs::CURLY_UNDERLINE,
                        Underline::Dotted => Attrs::DOTTED_UNDERLINE,
                        Underline::Dashed => Attrs::DASHED_UNDERLINE,
                    },
                ),
                Sgr::Foreground(c) => style.fg = c,
                Sgr::Background(c) => style.bg = c,
                Sgr::UnderlineColor(c) => style.underline = c,
            }
        }
        if style != self.cursor.style {
            self.cursor.style = style;
            self.style_changed();
        }
    }

    /// Kitty keyboard protocol: query, push, pop and set flags.
    fn key_protocol(&mut self, seq: &Sequence) {
        let p = &seq.params;
        let stack = &mut self.kitty_keys[usize::from(self.alt_active)];
        let current = stack.last().copied().unwrap_or(0);
        // Flags 1 (disambiguate), 2 (event types) and 8 (all keys) are supported.
        let flags = p.get(0) as u8 & 0b1011;
        match seq.private {
            b'?' => self.reply(format!("\x1b[?{current}u").as_bytes()),
            b'>' => {
                if stack.len() == MAX_KEY_STACK {
                    stack.remove(0);
                }
                stack.push(flags);
            }
            b'<' => {
                let keep = stack.len().saturating_sub(usize::from(p.get_or(0, 1)));
                stack.truncate(keep);
            }
            _ => {
                let value = match p.get_or(1, 1) {
                    1 => flags,
                    2 => current | flags,
                    3 => current & !flags,
                    _ => return,
                };
                stack.pop();
                stack.push(value);
            }
        }
    }

    /// DECRQSS. Replies contain only numbers this terminal produced.
    pub(crate) fn report_setting(&mut self, what: &[u8]) {
        let value = match what {
            b"r" => format!("{};{}r", self.top + 1, self.bottom),
            b" q" => {
                let blink = self.modes.contains(Modes::CURSOR_BLINK);
                let base = match self.cursor_shape {
                    CursorShape::Block => 2,
                    CursorShape::Underline => 4,
                    CursorShape::Bar => 6,
                };
                format!("{} q", base - u8::from(blink))
            }
            b"m" => {
                let mut out = String::from("0");
                let style = self.cursor.style;
                // Neovim looks for a curly underline right at the start.
                for (flag, code) in [
                    (Attrs::UNDERLINE, "4"),
                    (Attrs::DOUBLE_UNDERLINE, "4:2"),
                    (Attrs::CURLY_UNDERLINE, "4:3"),
                    (Attrs::DOTTED_UNDERLINE, "4:4"),
                    (Attrs::DASHED_UNDERLINE, "4:5"),
                    (Attrs::BOLD, "1"),
                    (Attrs::DIM, "2"),
                    (Attrs::ITALIC, "3"),
                    (Attrs::BLINK, "5"),
                    (Attrs::INVERSE, "7"),
                    (Attrs::HIDDEN, "8"),
                    (Attrs::STRIKE, "9"),
                    (Attrs::OVERLINE, "53"),
                ] {
                    if style.attrs.contains(flag) {
                        let _ = write!(out, ";{code}");
                    }
                }
                for (color, code) in [(style.fg, 38), (style.bg, 48), (style.underline, 58)] {
                    let _ = match color {
                        Color::Default => Ok(()),
                        Color::Indexed(i) => write!(out, ";{code}:5:{i}"),
                        Color::Rgb(c) => write!(out, ";{code}:2::{}:{}:{}", c.r, c.g, c.b),
                    };
                }
                out + "m"
            }
            _ => return self.reply(b"\x1bP0$r\x1b\\"),
        };
        self.reply(format!("\x1bP1$r{value}\x1b\\").as_bytes());
    }

    /// XTGETTCAP for a fixed set of names. Others get no answer: Vim asks for
    /// dozens at once, and what arrives after it has quit ends up at the prompt.
    pub(crate) fn report_capabilities(&mut self, names: &[u8]) {
        for name in names.split(|b| *b == b';') {
            let reply: &[u8] = match name.to_ascii_uppercase().as_slice() {
                // TN, Co, colors, RGB
                b"544E" => b"\x1bP1+r544E=787465726D2D323536636F6C6F72\x1b\\",
                b"436F" => b"\x1bP1+r436F=323536\x1b\\",
                b"636F6C6F7273" => b"\x1bP1+r636F6C6F7273=323536\x1b\\",
                b"524742" => b"\x1bP1+r524742=38\x1b\\",
                _ => continue,
            };
            self.reply(reply);
        }
    }
}
