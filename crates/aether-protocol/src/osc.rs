use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DynamicColor {
    Foreground,
    Background,
    Cursor,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClipboardOp {
    Write(String),
    Query,
}

/// OSC 133 shell integration marks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SemanticMark {
    PromptStart,
    CommandStart,
    OutputStart,
    CommandEnd(Option<i32>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Osc<'a> {
    Title(&'a str),
    /// `None` spec asks for the current value.
    Palette(Vec<(u8, Option<&'a str>)>),
    /// Empty list resets the whole palette.
    ResetPalette(Vec<u8>),
    Dynamic(Vec<(DynamicColor, Option<&'a str>)>),
    ResetDynamic(DynamicColor),
    /// Host and decoded absolute path.
    Cwd {
        host: String,
        path: String,
    },
    LinkStart {
        id: Option<&'a str>,
        uri: &'a str,
    },
    LinkEnd,
    Clipboard(ClipboardOp),
    Mark(SemanticMark),
}

impl<'a> Osc<'a> {
    /// Parses the body of an OSC. Anything unknown or malformed yields `None`.
    pub fn parse(data: &'a [u8]) -> Option<Self> {
        let text = std::str::from_utf8(data).ok()?;
        let (code, rest) = text.split_once(';').unwrap_or((text, ""));
        match code {
            "0" | "2" => Some(Self::Title(rest)),
            "4" => {
                let mut parts = rest.split(';');
                let mut list = Vec::new();
                while let (Some(i), Some(spec)) = (parts.next(), parts.next()) {
                    list.push((i.parse().ok()?, (spec != "?").then_some(spec)));
                }
                (!list.is_empty()).then_some(Self::Palette(list))
            }
            "104" => Some(Self::ResetPalette(if rest.is_empty() {
                Vec::new()
            } else {
                rest.split(';').map(|v| v.parse().ok()).collect::<Option<_>>()?
            })),
            "10" | "11" | "12" => {
                use DynamicColor::{Background, Cursor, Foreground};
                let slots = [Foreground, Background, Cursor];
                let first = usize::from(code.as_bytes()[1] - b'0');
                Some(Self::Dynamic(
                    slots[first..]
                        .iter()
                        .zip(rest.split(';'))
                        .map(|(slot, spec)| (*slot, (spec != "?").then_some(spec)))
                        .collect(),
                ))
            }
            "110" => Some(Self::ResetDynamic(DynamicColor::Foreground)),
            "111" => Some(Self::ResetDynamic(DynamicColor::Background)),
            "112" => Some(Self::ResetDynamic(DynamicColor::Cursor)),
            "7" => {
                let (host, path) = rest.strip_prefix("file://")?.split_once('/')?;
                let path = percent_decode(&format!("/{path}"))?;
                Some(Self::Cwd { host: host.to_owned(), path })
            }
            "8" => {
                let (params, uri) = rest.split_once(';')?;
                if uri.is_empty() {
                    return Some(Self::LinkEnd);
                }
                let id = params.split(':').find_map(|p| p.strip_prefix("id="));
                Some(Self::LinkStart { id: id.filter(|i| !i.is_empty()), uri })
            }
            "52" => {
                let (_, data) = rest.split_once(';')?;
                if data == "?" {
                    return Some(Self::Clipboard(ClipboardOp::Query));
                }
                let bytes = STANDARD.decode(data).ok()?;
                Some(Self::Clipboard(ClipboardOp::Write(String::from_utf8(bytes).ok()?)))
            }
            "133" => {
                let mut parts = rest.split(';');
                Some(Self::Mark(match parts.next()? {
                    "A" => SemanticMark::PromptStart,
                    "B" => SemanticMark::CommandStart,
                    "C" => SemanticMark::OutputStart,
                    "D" => SemanticMark::CommandEnd(parts.next().and_then(|v| v.parse().ok())),
                    _ => return None,
                }))
            }
            _ => None,
        }
    }
}

fn percent_decode(text: &str) -> Option<String> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hi = (bytes.next()? as char).to_digit(16)?;
            let lo = (bytes.next()? as char).to_digit(16)?;
            out.push((hi * 16 + lo) as u8);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok().filter(|s| !s.contains('\0'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses() {
        let p = |s: &'static str| Osc::parse(s.as_bytes());
        assert_eq!(p("0;hi;there"), Some(Osc::Title("hi;there")));
        assert_eq!(p("4;1;?;2;#fff"), Some(Osc::Palette(vec![(1, None), (2, Some("#fff"))])));
        assert_eq!(p("104"), Some(Osc::ResetPalette(vec![])));
        assert_eq!(p("11;?"), Some(Osc::Dynamic(vec![(DynamicColor::Background, None)])));
        assert_eq!(
            p("7;file://host/a%20b"),
            Some(Osc::Cwd { host: "host".into(), path: "/a b".into() })
        );
        assert_eq!(
            p("8;id=x;https://e.com/?a;b"),
            Some(Osc::LinkStart { id: Some("x"), uri: "https://e.com/?a;b" })
        );
        assert_eq!(p("8;;"), Some(Osc::LinkEnd));
        assert_eq!(p("52;c;aGk="), Some(Osc::Clipboard(ClipboardOp::Write("hi".into()))));
        assert_eq!(p("52;c;?"), Some(Osc::Clipboard(ClipboardOp::Query)));
        assert_eq!(p("133;D;7"), Some(Osc::Mark(SemanticMark::CommandEnd(Some(7)))));
        for bad in
            ["", "9999;x", "4;1", "4;256;?", "7;http://x/y", "7;file://h/%zz", "52;c;!!", "8;x"]
        {
            assert_eq!(p(bad), None, "{bad}");
        }
    }
}
