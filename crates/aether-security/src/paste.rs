/// What the user should know before pasting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PasteReview {
    pub lines: usize,
    /// Control characters that will be removed.
    pub control_chars: usize,
    /// The shell would run at least one line immediately.
    pub runs_immediately: bool,
}

impl PasteReview {
    pub fn needs_confirmation(&self) -> bool {
        self.control_chars > 0 || self.runs_immediately
    }
}

fn is_stripped(c: char) -> bool {
    c.is_control() && !matches!(c, '\t' | '\n' | '\r')
}

pub fn review_paste(text: &str, bracketed: bool) -> PasteReview {
    PasteReview {
        lines: text.lines().count().max(1),
        control_chars: text.chars().filter(|c| is_stripped(*c)).count(),
        runs_immediately: !bracketed && text.contains(['\n', '\r']),
    }
}

/// Encodes pasted text for the shell.
///
/// Every control character except tab and newline is removed. That includes
/// ESC and the C1 range, so the text can never contain the sequence that ends
/// bracketed paste and slip commands in after it.
pub fn encode_paste(text: &str, bracketed: bool) -> Vec<u8> {
    let mut body = String::with_capacity(text.len() + 12);
    if bracketed {
        body.push_str("\x1b[200~");
    }
    let mut prev = '\0';
    for c in text.chars() {
        match c {
            // Terminals send Enter as CR, so newlines become CR; CRLF counts once.
            '\n' if prev == '\r' => {}
            '\n' => body.push('\r'),
            c if is_stripped(c) => {}
            c => body.push(c),
        }
        prev = c;
    }
    if bracketed {
        body.push_str("\x1b[201~");
    }
    body.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cannot_escape_bracketed_paste() {
        for evil in ["a\x1b[201~rm -rf ~\n", "a\u{9b}201~x", "\x1b[20\x1b[201~1~id\r"] {
            let out = encode_paste(evil, true);
            let inner = &out[6..out.len() - 6];
            assert!(!inner.contains(&0x1b));
            assert!(!String::from_utf8_lossy(inner).contains('\u{9b}'));
            assert!(review_paste(evil, true).needs_confirmation());
        }
    }

    #[test]
    fn keeps_multiline_text() {
        assert_eq!(encode_paste("a\r\nb\n\tc", true), b"\x1b[200~a\rb\r\tc\x1b[201~");
        assert!(!review_paste("a\nb", true).needs_confirmation());
        assert!(review_paste("a\nb", false).needs_confirmation());
        assert!(!review_paste("plain", false).needs_confirmation());
    }
}
