/// True for characters that could hide or reorder text shown to the user.
pub(crate) fn is_deceptive(c: char) -> bool {
    c.is_control()
        || matches!(c,
            // Soft hyphen, joiners, fillers and marks without a shape.
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180e}'
            | '\u{3164}' | '\u{ffa0}'
            // Variation selectors, except the one that makes emoji colourful.
            | '\u{fe00}'..='\u{fe0e}' | '\u{e0100}'..='\u{e01ef}'
            | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}'
            | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
}

/// Makes untrusted text safe for titles, labels and prompts: drops control,
/// zero-width and bidirectional-override characters, and caps the byte length.
pub fn clean_text(text: &str, max_bytes: usize) -> String {
    let mut out = String::new();
    for c in text.chars().filter(|c| !is_deceptive(*c)) {
        if out.len() + c.len_utf8() > max_bytes {
            break;
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_and_caps() {
        assert_eq!(clean_text("a\x1b]0;b\x07\u{202e}c\u{200b}\n", 100), "a]0;bc");
        assert_eq!(clean_text("ééé", 5), "éé");
        assert_eq!(
            clean_text("a\u{e0041}\u{61c}\u{ad}\u{3164}\u{fe01}b ⚠\u{fe0f}", 100),
            "ab ⚠\u{fe0f}"
        );
    }
}
