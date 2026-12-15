//! Offline completion from shell history and the file system.

use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const MAX_ITEMS: usize = 12;
const MAX_HISTORY_ITEMS: usize = 6;
const MAX_HISTORY_BYTES: u64 = 1 << 20;
const MAX_DIR_ENTRIES: usize = 5_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    /// Shown in the list.
    pub label: String,
    /// Typed into the shell when chosen. Always extends what is there.
    pub insert: String,
    pub from_history: bool,
}

/// The last word of a command line, as the shell would read it.
struct Word {
    text: String,
    quote: Option<char>,
}

fn last_word(line: &str) -> Word {
    let mut word = Word { text: String::new(), quote: None };
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match (word.quote, c) {
            (Some(q), c) if c == q => word.quote = None,
            (Some('\''), c) => word.text.push(c),
            (_, '\\') => word.text.extend(chars.next()),
            (Some(_), c) => word.text.push(c),
            (None, '"' | '\'') => word.quote = Some(c),
            (None, ' ' | '\t' | ';' | '|' | '&' | '<' | '>' | '(' | '=') => word.text.clear(),
            (None, c) => word.text.push(c),
        }
    }
    word
}

fn escape(text: &str, quote: Option<char>) -> String {
    let special = match quote {
        Some('\'') => "",
        Some(_) => "\"\\$`",
        None => " \t\"'\\$&;|<>()*?[]{}#~!`=",
    };
    let mut out = String::new();
    for c in text.chars() {
        if special.contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

fn paths(line: &str, cwd: &Path, out: &mut Vec<Suggestion>) {
    let word = last_word(line);
    let (dir_text, prefix) = match word.text.rfind('/') {
        Some(i) => word.text.split_at(i + 1),
        None => ("", word.text.as_str()),
    };
    // Without a typed word, only offer files after a command name.
    if word.text.is_empty() && line.trim().is_empty() {
        return;
    }
    let dir = match dir_text.strip_prefix("~/") {
        Some(rest) => match home() {
            Some(home) => home.join(rest),
            None => return,
        },
        None => cwd.join(dir_text),
    };
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut found: Vec<(String, bool)> = entries
        .take(MAX_DIR_ENTRIES)
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let hidden = name.starts_with('.') && !prefix.starts_with('.');
            // A control character in a name could run as a keystroke.
            let usable = name.starts_with(prefix) && !hidden && !name.chars().any(char::is_control);
            usable.then(|| (name, e.path().is_dir()))
        })
        .collect();
    found.sort();
    for (name, is_dir) in found {
        if out.len() >= MAX_ITEMS {
            break;
        }
        let mut insert = escape(&name[prefix.len()..], word.quote);
        if word.quote == Some('\'') && insert.contains('\'') {
            continue;
        }
        let label = if is_dir { format!("{name}/") } else { name };
        if is_dir {
            insert.push('/');
        } else {
            insert.extend(word.quote);
            insert.push(' ');
        }
        out.push(Suggestion { label, insert, from_history: false });
    }
}

/// Undoes zsh's encoding of bytes above 0x7f in its history file.
fn unmetafy(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut bytes = data.iter();
    while let Some(b) = bytes.next() {
        match b {
            0x83 => out.extend(bytes.next().map(|b| b ^ 32)),
            b => out.push(*b),
        }
    }
    out
}

/// Commands from a history file, newest first.
fn read_history(path: &Path) -> Vec<String> {
    let Ok(mut file) = std::fs::File::open(path) else { return Vec::new() };
    let len = file.metadata().map_or(0, |m| m.len());
    let cut = len.saturating_sub(MAX_HISTORY_BYTES);
    let mut data = Vec::new();
    if file.seek(SeekFrom::Start(cut)).is_err()
        || file.take(MAX_HISTORY_BYTES).read_to_end(&mut data).is_err()
    {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&unmetafy(&data)).into_owned();
    let mut lines: Vec<String> = text
        .lines()
        .skip(usize::from(cut > 0))
        .map(|line| {
            // zsh's extended format: `: 1700000000:0;command`.
            let command = line.strip_prefix(": ").and_then(|l| l.split_once(';')).map(|(_, c)| c);
            command.unwrap_or(line).to_owned()
        })
        // Multi-line entries continue with a backslash; skip those.
        .filter(|l| !l.ends_with('\\') && !l.chars().any(char::is_control))
        .collect();
    lines.reverse();
    lines
}

fn history(line: &str, files: &[PathBuf], out: &mut Vec<Suggestion>) {
    if line.trim().is_empty() {
        return;
    }
    let mut seen = HashSet::new();
    for command in files.iter().flat_map(|f| read_history(f)) {
        if out.len() >= MAX_HISTORY_ITEMS {
            return;
        }
        if let Some(rest) = command.strip_prefix(line)
            && !rest.trim().is_empty()
            && seen.insert(command.clone())
        {
            let insert = rest.to_owned();
            out.push(Suggestion { label: command, insert, from_history: true });
        }
    }
}

/// Suggestions for a partly typed command line. Reads files, so call it from
/// a worker thread.
pub fn suggest(line: &str, cwd: &Path) -> Vec<Suggestion> {
    let files = match (std::env::var_os("HISTFILE"), home()) {
        (Some(file), _) => vec![PathBuf::from(file)],
        (None, Some(home)) => vec![home.join(".zsh_history"), home.join(".bash_history")],
        _ => Vec::new(),
    };
    let mut out = Vec::new();
    history(line, &files, &mut out);
    paths(line, cwd, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn complete(line: &str, cwd: &Path) -> Vec<String> {
        let mut out = Vec::new();
        paths(line, cwd, &mut out);
        out.into_iter().map(|s| s.insert).collect()
    }

    #[test]
    fn completes_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join("src")).unwrap();
        for f in ["src/main.rs", "my file.txt", ".hidden", "it's"] {
            std::fs::write(root.join(f), "").unwrap();
        }
        assert_eq!(complete("cat s", root), ["rc/"]);
        assert_eq!(complete("cat src/m", root), ["ain.rs "]);
        assert_eq!(complete("cat my", root), ["\\ file.txt "]);
        assert_eq!(complete("cat my\\ f", root), ["ile.txt "]);
        assert_eq!(complete("cat \"my", root), [" file.txt\" "]);
        assert_eq!(complete("cat 'it", root), Vec::<String>::new());
        assert_eq!(complete("cat .h", root), ["idden "]);
        assert_eq!(complete("", root), Vec::<String>::new());
        assert_eq!(complete("cat zzz", root), Vec::<String>::new());
        #[cfg(unix)]
        {
            std::fs::write(root.join("evil\nrm -rf x"), "").unwrap();
            assert_eq!(complete("cat evil", root), Vec::<String>::new());
        }
    }

    #[test]
    fn completes_history() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("h");
        std::fs::write(
            &file,
            b": 1:0;git log\n: 2:0;git status\ngit log\ngit x\\\ny\nls \x83\xe3\x83\x89\n",
        )
        .unwrap();
        let mut out = Vec::new();
        history("git ", std::slice::from_ref(&file), &mut out);
        let labels: Vec<_> = out.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(labels, ["git log", "git status"]);
        assert_eq!(out[0].insert, "log");
        assert_eq!(read_history(&file)[0], "ls é");
    }
}
