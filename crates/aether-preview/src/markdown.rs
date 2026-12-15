use crate::{Span, StyledLine, Tone, clean_line};

/// Light styling for headings, lists, quotes, code and emphasis. Links keep
/// their address visible, and HTML is shown as text.
pub fn format(text: &str) -> Vec<StyledLine> {
    let mut lines = Vec::new();
    let mut in_code = false;
    for raw in text.lines() {
        let line = clean_line(raw);
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            lines.push(vec![Span::new(line, Tone::Code)]);
            continue;
        }
        let hashes = trimmed.bytes().take_while(|b| *b == b'#').count();
        if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
            lines.push(vec![Span::new(trimmed[hashes..].trim(), Tone::Heading)]);
            continue;
        }
        let indent = &line[..line.len() - trimmed.len()];
        let mut spans = Vec::new();
        let body =
            if let Some(rest) = ["- ", "* ", "+ "].iter().find_map(|m| trimmed.strip_prefix(m)) {
                spans.push(Span::new(format!("{indent}• "), Tone::Muted));
                rest
            } else if let Some(rest) = trimmed.strip_prefix("> ") {
                spans.push(Span::new(format!("{indent}│ "), Tone::Muted));
                rest
            } else {
                if !indent.is_empty() {
                    spans.push(Span::new(indent, Tone::Normal));
                }
                trimmed
            };
        inline(body, &mut spans);
        lines.push(spans);
    }
    lines
}

fn inline(mut text: &str, out: &mut Vec<Span>) {
    const MARKS: [(&str, Tone); 3] =
        [("**", Tone::Strong), ("__", Tone::Strong), ("`", Tone::Code)];
    while !text.is_empty() {
        // The earliest marker that also has a closing one.
        let next = MARKS
            .iter()
            .filter_map(|(mark, tone)| {
                let start = text.find(mark)?;
                let inner = start + mark.len();
                let len = text[inner..].find(mark).filter(|n| *n > 0)?;
                Some((start, inner, inner + len, mark.len(), *tone))
            })
            .min_by_key(|m| m.0);
        let Some((start, inner, end, mark, tone)) = next else { break };
        if start > 0 {
            out.push(Span::new(&text[..start], Tone::Normal));
        }
        out.push(Span::new(&text[inner..end], tone));
        text = &text[end + mark..];
    }
    if !text.is_empty() {
        out.push(Span::new(text, Tone::Normal));
    }
}
