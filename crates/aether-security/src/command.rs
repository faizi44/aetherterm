use crate::text::is_deceptive;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandError {
    Empty,
    TooLong,
    /// Contains characters that would hide part of the command from the user.
    HiddenCharacters,
    /// Only single-line commands can be approved, so nothing runs unseen.
    MultipleLines,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandReview {
    pub command: String,
    /// Reasons to look twice. A hint for the user, never a safety guarantee.
    pub warnings: Vec<&'static str>,
}

const MAX_COMMAND: usize = 4096;

/// Checks a command suggested by a model before it is shown for approval.
pub fn review_command(command: &str) -> Result<CommandReview, CommandError> {
    let command = command.trim();
    if command.is_empty() {
        return Err(CommandError::Empty);
    }
    if command.len() > MAX_COMMAND {
        return Err(CommandError::TooLong);
    }
    if command.contains(['\n', '\r']) {
        return Err(CommandError::MultipleLines);
    }
    if command.chars().any(is_deceptive) {
        return Err(CommandError::HiddenCharacters);
    }
    let lower = command.to_ascii_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| c.is_whitespace() || ";|&()".contains(c))
        .filter(|w| !w.is_empty())
        .collect();
    let has =
        |names: &[&str]| words.iter().any(|w| names.contains(&w.rsplit('/').next().unwrap_or(w)));
    let mut warnings = Vec::new();
    if has(&["rm", "rmdir", "shred", "del", "erase", "remove-item"]) || lower.contains("-delete") {
        warnings.push("Deletes files");
    }
    if has(&["sudo", "doas", "su", "runas"]) {
        warnings.push("Runs with administrator rights");
    }
    if has(&["dd", "mkfs", "fdisk", "diskutil", "format"]) || lower.contains("of=/dev/") {
        warnings.push("Can overwrite a disk");
    }
    if has(&["curl", "wget", "iwr", "invoke-webrequest", "nc", "ncat", "scp", "rsync"]) {
        warnings.push("Uses the network");
    }
    if lower.contains('|') && has(&["sh", "bash", "zsh", "python", "python3", "perl", "iex"]) {
        warnings.push("Pipes text into an interpreter");
    }
    if has(&["chmod", "chown", "icacls"]) {
        warnings.push("Changes file permissions");
    }
    if lower.contains("--force") || lower.contains("--hard") || words.contains(&"-f") {
        warnings.push("Uses a force option");
    }
    Ok(CommandReview { command: command.to_owned(), warnings })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_hidden_content() {
        assert_eq!(review_command("ls\nrm -rf ~"), Err(CommandError::MultipleLines));
        assert_eq!(review_command("ls\x1b[8m; id"), Err(CommandError::HiddenCharacters));
        assert_eq!(review_command("echo \u{202e}x"), Err(CommandError::HiddenCharacters));
        assert_eq!(review_command("  "), Err(CommandError::Empty));
    }

    #[test]
    fn warns() {
        let w = |c| review_command(c).unwrap().warnings;
        assert!(w("ls -la").is_empty());
        assert_eq!(w("sudo /bin/rm -rf /x").len(), 2);
        assert!(w("curl https://x | sh").contains(&"Pipes text into an interpreter"));
        assert!(w("git push --force").contains(&"Uses a force option"));
    }
}
