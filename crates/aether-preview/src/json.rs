use crate::{Span, StyledLine, Tone, clean_line};

/// Re-indents valid JSON, keeping key order and number spelling. Returns
/// `None` if the text is not valid JSON.
pub fn format(text: &str) -> Option<Vec<StyledLine>> {
    // Validates structure, with the parser's own nesting limit.
    serde_json::from_str::<serde::de::IgnoredAny>(text).ok()?;
    let mut lines: Vec<StyledLine> = Vec::new();
    let mut line: StyledLine = Vec::new();
    let mut depth = 0usize;
    let mut rest = text.trim_start();
    let mut open = |line: &mut StyledLine, depth: usize| {
        let full = std::mem::take(line);
        lines.push(full);
        line.push(Span::new("  ".repeat(depth), Tone::Normal));
    };
    while let Some(c) = rest.chars().next() {
        match c {
            '{' | '[' => {
                let after = rest[1..].trim_start();
                if after.starts_with(['}', ']']) {
                    line.push(Span::new(if c == '{' { "{}" } else { "[]" }, Tone::Normal));
                    rest = after[1..].trim_start();
                    continue;
                }
                line.push(Span::new(c.to_string(), Tone::Normal));
                depth += 1;
                open(&mut line, depth);
                rest = after;
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                open(&mut line, depth);
                line.push(Span::new(c.to_string(), Tone::Normal));
                rest = rest[1..].trim_start();
            }
            ',' => {
                line.push(Span::new(",", Tone::Normal));
                open(&mut line, depth);
                rest = rest[1..].trim_start();
            }
            ':' => {
                line.push(Span::new(": ", Tone::Normal));
                rest = rest[1..].trim_start();
            }
            '"' => {
                let mut escaped = false;
                let end = rest[1..]
                    .find(|c| {
                        let done = c == '"' && !escaped;
                        escaped = c == '\\' && !escaped;
                        done
                    })
                    .map_or(rest.len(), |i| i + 2);
                let (string, after) = rest.split_at(end);
                rest = after.trim_start();
                let tone = if rest.starts_with(':') { Tone::Key } else { Tone::Text };
                line.push(Span::new(clean_line(string), tone));
            }
            _ => {
                let end = rest
                    .find(|c: char| c.is_whitespace() || ",]}".contains(c))
                    .unwrap_or(rest.len());
                line.push(Span::new(clean_line(&rest[..end]), Tone::Number));
                rest = rest[end..].trim_start();
            }
        }
    }
    lines.push(line);
    Some(lines)
}
