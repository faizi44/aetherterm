use aether_protocol::Params;

/// A complete CSI or DCS header.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sequence {
    pub params: Params,
    /// Private marker (`<=>?`), or zero.
    pub private: u8,
    /// Intermediate byte (`0x20..=0x2f`), or zero.
    pub intermediate: u8,
    pub action: u8,
}

/// Receives parsed output. Malformed and oversized sequences never get here.
pub trait Handler {
    fn print(&mut self, c: char);
    /// A run of printable ASCII.
    fn print_ascii(&mut self, text: &[u8]) {
        text.iter().for_each(|b| self.print(char::from(*b)));
    }
    /// A C0 control character.
    fn execute(&mut self, byte: u8);
    fn csi(&mut self, seq: &Sequence);
    fn esc(&mut self, intermediate: u8, action: u8);
    fn osc(&mut self, data: &[u8], bell: bool);
    fn dcs(&mut self, seq: &Sequence, data: &[u8]);
    fn apc(&mut self, data: &[u8]);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Ground,
    Escape,
    Csi,
    CsiIgnore,
    DcsHeader,
    String(StringKind),
    /// Saw ESC inside a string; a backslash completes it.
    StringEscape(StringKind),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StringKind {
    Osc,
    Dcs,
    Apc,
    /// SOS, PM and unusable DCS: consumed and dropped.
    Ignored,
}

/// Incremental parser for the DEC/ECMA-48 grammar, UTF-8 input.
///
/// String payloads are capped: an oversized one is consumed and dropped whole
/// instead of being acted on truncated.
#[derive(Debug)]
pub struct Parser {
    state: State,
    seq: Sequence,
    seq_len: usize,
    data: Vec<u8>,
    overflow: bool,
    utf8: [u8; 4],
    utf8_len: usize,
    max_osc: usize,
    max_apc: usize,
}

const MAX_DCS: usize = 4096;
/// Longest CSI header accepted, digits and separators included.
const MAX_SEQUENCE: usize = 256;

impl Parser {
    pub fn new(max_osc: usize, max_apc: usize) -> Self {
        Self {
            state: State::Ground,
            seq: Sequence::default(),
            seq_len: 0,
            data: Vec::new(),
            overflow: false,
            utf8: [0; 4],
            utf8_len: 0,
            max_osc,
            max_apc,
        }
    }

    pub fn advance(&mut self, mut bytes: &[u8], h: &mut impl Handler) {
        while !bytes.is_empty() {
            match self.state {
                State::Ground => bytes = self.ground(bytes, h),
                State::String(kind) => bytes = self.string(kind, bytes, h),
                _ => {
                    self.step(bytes[0], h);
                    bytes = &bytes[1..];
                }
            }
        }
    }

    fn ground<'a>(&mut self, bytes: &'a [u8], h: &mut impl Handler) -> &'a [u8] {
        if self.utf8_len > 0 {
            return self.finish_char(bytes, h);
        }
        let ascii = bytes.iter().position(|b| !(0x20..0x7f).contains(b)).unwrap_or(bytes.len());
        if ascii > 0 {
            h.print_ascii(&bytes[..ascii]);
            return &bytes[ascii..];
        }
        let first = bytes[0];
        if first < 0x80 {
            match first {
                0x1b => self.enter_escape(),
                0x7f => {}
                _ => h.execute(first),
            }
            return &bytes[1..];
        }
        let end = bytes.iter().position(|b| *b < 0x80).unwrap_or(bytes.len());
        let run = &bytes[..end];
        match std::str::from_utf8(run) {
            Ok(text) => text.chars().for_each(|c| print_char(c, h)),
            Err(e) => {
                let valid = e.valid_up_to();
                if let Ok(text) = std::str::from_utf8(&run[..valid]) {
                    text.chars().for_each(|c| print_char(c, h));
                }
                match e.error_len() {
                    Some(n) => {
                        h.print('\u{fffd}');
                        return &bytes[valid + n..];
                    }
                    None if end == bytes.len() => {
                        let tail = &run[valid..];
                        self.utf8[..tail.len()].copy_from_slice(tail);
                        self.utf8_len = tail.len();
                    }
                    None => h.print('\u{fffd}'),
                }
            }
        }
        &bytes[end..]
    }

    /// Continues a character split across two reads.
    fn finish_char<'a>(&mut self, bytes: &'a [u8], h: &mut impl Handler) -> &'a [u8] {
        let n = self.utf8_len;
        self.utf8[n] = bytes[0];
        match std::str::from_utf8(&self.utf8[..=n]) {
            Ok(text) => {
                self.utf8_len = 0;
                text.chars().for_each(|c| print_char(c, h));
                &bytes[1..]
            }
            Err(e) if e.error_len().is_none() => {
                self.utf8_len = n + 1;
                &bytes[1..]
            }
            Err(_) => {
                // The new byte does not belong; it gets parsed afresh.
                self.utf8_len = 0;
                h.print('\u{fffd}');
                bytes
            }
        }
    }

    fn enter_escape(&mut self) {
        self.state = State::Escape;
        self.seq = Sequence::default();
        self.seq_len = 0;
    }

    fn start_string(&mut self, kind: StringKind) {
        self.state = State::String(kind);
        self.data.clear();
        self.overflow = false;
    }

    fn step(&mut self, byte: u8, h: &mut impl Handler) {
        if let State::StringEscape(kind) = self.state {
            if byte == b'\\' {
                self.finish_string(kind, false, h);
            } else {
                // Any other escape cancels the string and starts over.
                self.release_data();
                self.enter_escape();
                self.step(byte, h);
            }
            return;
        }
        match byte {
            0x18 | 0x1a => {
                self.state = State::Ground;
                return;
            }
            0x1b => return self.enter_escape(),
            0x00..=0x1f => {
                return if self.state != State::DcsHeader {
                    h.execute(byte)
                };
            }
            0x7f => return,
            0x80.. => {
                // Not part of any sequence: abandon it and decode as text.
                self.state = State::Ground;
                self.ground(&[byte], h);
                return;
            }
            _ => {}
        }
        match self.state {
            State::Escape => match byte {
                0x20..=0x2f => self.seq.intermediate = byte,
                _ if self.seq.intermediate != 0 => {
                    self.state = State::Ground;
                    h.esc(self.seq.intermediate, byte);
                }
                b'[' => self.state = State::Csi,
                b']' => self.start_string(StringKind::Osc),
                b'P' => self.state = State::DcsHeader,
                b'_' => self.start_string(StringKind::Apc),
                b'X' | b'^' => self.start_string(StringKind::Ignored),
                _ => {
                    self.state = State::Ground;
                    h.esc(0, byte);
                }
            },
            State::Csi | State::DcsHeader => {
                let dcs = self.state == State::DcsHeader;
                self.seq_len += 1;
                let valid = self.seq_len <= MAX_SEQUENCE
                    && match byte {
                        b'0'..=b'9' | b';' | b':' if self.seq.intermediate == 0 => {
                            self.seq.params.feed(byte);
                            true
                        }
                        b'<'..=b'?' if self.seq_len == 1 => {
                            self.seq.private = byte;
                            true
                        }
                        0x20..=0x2f if self.seq.intermediate == 0 => {
                            self.seq.intermediate = byte;
                            true
                        }
                        0x40.. => !self.seq.params.overflowed(),
                        _ => false,
                    };
                if dcs {
                    if !valid {
                        self.start_string(StringKind::Ignored);
                    } else if byte >= 0x40 {
                        self.seq.action = byte;
                        self.start_string(StringKind::Dcs);
                    }
                } else if byte >= 0x40 {
                    self.state = State::Ground;
                    if valid {
                        self.seq.action = byte;
                        h.csi(&self.seq);
                    }
                } else if !valid {
                    self.state = State::CsiIgnore;
                }
            }
            State::CsiIgnore if byte >= 0x40 => self.state = State::Ground,
            _ => {}
        }
    }

    fn string<'a>(&mut self, kind: StringKind, bytes: &'a [u8], h: &mut impl Handler) -> &'a [u8] {
        let ends =
            |b: &u8| matches!(*b, 0x1b | 0x18 | 0x1a) || (*b == 0x07 && kind == StringKind::Osc);
        let end = bytes.iter().position(ends).unwrap_or(bytes.len());
        let max = match kind {
            StringKind::Osc => self.max_osc,
            StringKind::Apc => self.max_apc,
            StringKind::Dcs => MAX_DCS,
            StringKind::Ignored => 0,
        };
        if self.data.len() + end > max {
            self.overflow = true;
            self.release_data();
        }
        if !self.overflow {
            self.data.extend_from_slice(&bytes[..end]);
        }
        let Some(terminator) = bytes.get(end) else { return &[] };
        match terminator {
            0x1b => self.state = State::StringEscape(kind),
            0x07 => self.finish_string(kind, true, h),
            _ => {
                self.release_data();
                self.state = State::Ground;
            }
        }
        &bytes[end + 1..]
    }

    fn finish_string(&mut self, kind: StringKind, bell: bool, h: &mut impl Handler) {
        self.state = State::Ground;
        if !self.overflow {
            match kind {
                StringKind::Osc => h.osc(&self.data, bell),
                StringKind::Dcs => h.dcs(&self.seq, &self.data),
                StringKind::Apc => h.apc(&self.data),
                StringKind::Ignored => {}
            }
        }
        self.release_data();
    }

    /// Empties the payload buffer, giving large allocations back.
    fn release_data(&mut self) {
        if self.data.capacity() > 8 << 10 {
            self.data = Vec::new();
        } else {
            self.data.clear();
        }
    }
}

fn print_char(c: char, h: &mut impl Handler) {
    // C1 controls in UTF-8 are ignored: honouring them helps only attackers.
    if !('\u{80}'..'\u{a0}').contains(&c) {
        h.print(c);
    }
}
