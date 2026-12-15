//! Read-only file previews with hard limits.
//!
//! Text formats are handled here. Images are decoded by [`ImageHelper`] in a
//! separate process, so a decoder bug cannot touch any terminal session.

mod helper;
mod json;
mod markdown;

pub use helper::{HELPER_FLAG, ImageHelper, helper_main};

use aether_core::{ImageData, Limits};
use aether_security::clean_text;
use std::io::Read;
use std::path::Path;

pub const MAX_TEXT_BYTES: u64 = 2 << 20;
pub const MAX_IMAGE_BYTES: u64 = 32 << 20;
/// Longest side of a previewed image, in pixels. More than the dialog can show.
const MAX_SHOWN: u32 = 1600;
const MAX_LINES: usize = 5_000;
const MAX_LINE_BYTES: usize = 2_000;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PreviewError {
    #[error("{0}")]
    Read(String),
    #[error("not a regular file")]
    NotAFile,
    #[error("the image is too large to preview")]
    TooLarge,
    #[error("the image could not be decoded")]
    BadImage,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Normal,
    Heading,
    Strong,
    Muted,
    Key,
    Text,
    Number,
    Code,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub tone: Tone,
}

impl Span {
    pub(crate) fn new(text: impl Into<String>, tone: Tone) -> Self {
        Self { text: text.into(), tone }
    }
}

pub type StyledLine = Vec<Span>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    Text(Vec<StyledLine>),
    Image(std::sync::Arc<ImageData>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    pub title: String,
    /// What was left out or looks unusual, for the footer.
    pub note: Option<String>,
    pub content: Content,
}

/// Loads a preview of `path`. May block on slow storage, so call it from a
/// worker thread.
pub fn load(
    path: &Path,
    limits: &Limits,
    helper: &mut ImageHelper,
) -> Result<Preview, PreviewError> {
    let read = |e: std::io::Error| PreviewError::Read(e.to_string());
    // Checked before opening: opening a pipe or device could block or have
    // side effects.
    let meta = std::fs::metadata(path).map_err(read)?;
    if !meta.is_file() {
        return Err(PreviewError::NotAFile);
    }
    let title = clean_text(&path.file_name().unwrap_or_default().to_string_lossy(), 200);
    let extension =
        path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let mut file = std::fs::File::open(path).map_err(read)?;

    if matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "gif") {
        if meta.len() > MAX_IMAGE_BYTES {
            return Err(PreviewError::TooLarge);
        }
        let mut data = Vec::new();
        file.take(MAX_IMAGE_BYTES).read_to_end(&mut data).map_err(read)?;
        let (image, (width, height)) =
            helper.decode_to_fit(&data, limits, MAX_SHOWN).ok_or(PreviewError::BadImage)?;
        let note = Some(format!("{width} × {height}"));
        return Ok(Preview { title, note, content: Content::Image(std::sync::Arc::new(image)) });
    }

    let mut data = Vec::new();
    file.by_ref().take(MAX_TEXT_BYTES).read_to_end(&mut data).map_err(read)?;
    let mut notes = Vec::new();
    if meta.len() > MAX_TEXT_BYTES {
        notes.push("first 2 MB shown");
    }
    if data.contains(&0) {
        return Ok(Preview {
            title,
            note: Some("binary file".into()),
            content: Content::Text(hex(&data)),
        });
    }
    let text = match String::from_utf8(data) {
        Ok(text) => text,
        Err(e) => {
            // A cut in the middle of a character is our doing, not the file's.
            let cut = e.utf8_error().error_len().is_none();
            if !cut {
                notes.push("not valid UTF-8");
            }
            String::from_utf8_lossy(e.as_bytes()).into_owned()
        }
    };
    let mut lines = match extension.as_str() {
        "json" => match json::format(&text) {
            Some(lines) => lines,
            None => {
                notes.push("not valid JSON");
                plain(&text)
            }
        },
        "md" | "markdown" => markdown::format(&text),
        _ => plain(&text),
    };
    if lines.len() > MAX_LINES {
        lines.truncate(MAX_LINES);
        notes.push("first 5000 lines shown");
    }
    let note = (!notes.is_empty()).then(|| notes.join(", "));
    Ok(Preview { title, note, content: Content::Text(lines) })
}

/// Expands tabs and removes control characters, so a file cannot send escape
/// sequences or hide text.
pub(crate) fn clean_line(line: &str) -> String {
    clean_text(&line.replace('\t', "    "), MAX_LINE_BYTES)
}

fn plain(text: &str) -> Vec<StyledLine> {
    text.lines().take(MAX_LINES + 1).map(|l| vec![Span::new(clean_line(l), Tone::Normal)]).collect()
}

fn hex(data: &[u8]) -> Vec<StyledLine> {
    data.chunks(16)
        .take(256)
        .enumerate()
        .map(|(i, row)| {
            let bytes: String = row.iter().map(|b| format!("{b:02x} ")).collect();
            let text: String = row
                .iter()
                .map(|b| if b.is_ascii_graphic() { char::from(*b) } else { '.' })
                .collect();
            vec![
                Span::new(format!("{:08x}  ", i * 16), Tone::Muted),
                Span::new(format!("{bytes:<48} "), Tone::Normal),
                Span::new(text, Tone::Text),
            ]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn text_of(p: &Preview) -> String {
        let Content::Text(lines) = &p.content else { panic!("not text") };
        let lines: Vec<String> =
            lines.iter().map(|l| l.iter().map(|s| s.text.as_str()).collect()).collect();
        lines.join("\n")
    }

    fn preview(name: &str, data: &[u8]) -> Result<Preview, PreviewError> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        fs::write(&path, data).unwrap();
        load(&path, &Limits::default(), &mut ImageHelper::disabled())
    }

    #[test]
    fn text_is_neutralised() {
        let p = preview("x.txt", b"ok\x1b]52;c;aGk=\x07\tend\r\n\xe2\x80\xaeevil").unwrap();
        assert_eq!(text_of(&p), "ok]52;c;aGk=    end\nevil");
        let p = preview("latin.txt", b"caf\xe9 x").unwrap();
        assert_eq!(p.note.as_deref(), Some("not valid UTF-8"));
    }

    #[test]
    fn size_limits() {
        let p = preview("big.log", "line\n".repeat(1 << 20).as_bytes()).unwrap();
        assert_eq!(p.note.as_deref(), Some("first 2 MB shown, first 5000 lines shown"));
        let p = preview("one.txt", "x".repeat(1 << 20).as_bytes()).unwrap();
        assert_eq!(text_of(&p).len(), MAX_LINE_BYTES);
        let p = preview("a.bin", b"\0\x01ABC").unwrap();
        assert!(text_of(&p).starts_with("00000000  00 01 41 42 43 "));
    }

    #[test]
    fn json_and_markdown() {
        let p = preview("a.json", br#"{"b":[1,true,{}],"a":"x, {y}"}"#).unwrap();
        let expected = "{\n  \"b\": [\n    1,\n    true,\n    {}\n  ],\n  \"a\": \"x, {y}\"\n}";
        assert_eq!(text_of(&p), expected);
        assert_eq!(preview("a.json", b"{oops").unwrap().note.as_deref(), Some("not valid JSON"));
        let deep = "[".repeat(100_000);
        assert!(preview("a.json", deep.as_bytes()).is_ok());
        let p = preview("a.md", b"# Title\n\n- item **bold** `code`\n```\nlet x;\n```\n").unwrap();
        let Content::Text(lines) = &p.content else { panic!() };
        assert_eq!(lines[0], [Span::new("Title", Tone::Heading)]);
        assert_eq!(text_of(&p), "Title\n\n• item bold code\nlet x;");
    }

    #[cfg(unix)]
    #[test]
    fn special_files_are_refused() {
        let null = load(Path::new("/dev/zero"), &Limits::default(), &mut ImageHelper::disabled());
        assert_eq!(null, Err(PreviewError::NotAFile));
        let dir = load(Path::new("/tmp"), &Limits::default(), &mut ImageHelper::disabled());
        assert_eq!(dir, Err(PreviewError::NotAFile));
    }
}
