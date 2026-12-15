//! Repository status for the status bar.
//!
//! A repository is untrusted input: its own configuration can name programs
//! for `git` to run, even for `git status` (file-system monitors, content
//! filters, transport helpers). This crate turns all of those off, so looking
//! at a repository never executes anything from it.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum GitError {
    #[error("git was not found")]
    Missing,
    #[error("git 2.31 or newer is needed to read repositories safely")]
    TooOld,
    #[error("git took too long")]
    Timeout,
    #[error("git failed: {0}")]
    Failed(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Change {
    /// Index and work tree state, as in `git status --short`.
    pub state: [char; 2],
    pub path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub root: PathBuf,
    /// `None` when HEAD is detached.
    pub branch: Option<String>,
    pub commit: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub staged: usize,
    pub modified: usize,
    pub untracked: usize,
    pub conflicts: usize,
    /// The first changes, at most [`MAX_CHANGES`].
    pub changes: Vec<Change>,
    /// Subject lines of the latest commits, newest first.
    pub log: Vec<String>,
}

impl Status {
    pub fn is_clean(&self) -> bool {
        self.staged + self.modified + self.untracked + self.conflicts == 0
    }
}

pub const MAX_CHANGES: usize = 200;
const MAX_OUTPUT: u64 = 8 << 20;
const MAX_DEPTH: usize = 64;

/// Finds the enclosing repository without running anything.
pub fn find_root(dir: &Path) -> Option<&Path> {
    dir.ancestors().take(MAX_DEPTH).find(|d| d.join(".git").exists())
}

/// Finds `git` in absolute `PATH` entries. On macOS `/usr/bin/git` is skipped
/// unless developer tools are installed, as it would pop up an installer.
fn git_program() -> Result<&'static Path, GitError> {
    static GIT: OnceLock<Result<PathBuf, bool>> = OnceLock::new();
    let found = GIT.get_or_init(|| {
        let name = if cfg!(windows) { "git.exe" } else { "git" };
        let tools = Path::new("/Library/Developer/CommandLineTools/usr/bin/git");
        let stub_works = !cfg!(target_os = "macos")
            || tools.exists()
            || Path::new("/Applications/Xcode.app").exists();
        let path = std::env::var_os("PATH").unwrap_or_default();
        let program = std::env::split_paths(&path)
            .chain(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from))
            .filter(|d| d.is_absolute() && (stub_works || d != Path::new("/usr/bin")))
            .map(|d| d.join(name))
            .find(|p| p.is_file())
            .ok_or(false)?;
        let version = Command::new(&program).arg("--version").output().map_err(|_| false)?;
        let version = String::from_utf8_lossy(&version.stdout).into_owned();
        let mut numbers = version
            .split(|c: char| !c.is_ascii_digit())
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse::<u32>().ok());
        // Older versions ignore the environment settings this crate relies on.
        match (numbers.next(), numbers.next()) {
            (Some(major), Some(minor)) if (major, minor) >= (2, 31) => Ok(program),
            _ => Err(true),
        }
    });
    match found {
        Ok(path) => Ok(path),
        Err(true) => Err(GitError::TooOld),
        Err(false) => Err(GitError::Missing),
    }
}

/// Settings that could make git run a program, forced to harmless values.
const OVERRIDES: &[(&str, &str)] = &[
    ("core.fsmonitor", "false"),
    ("core.hooksPath", if cfg!(windows) { "NUL" } else { "/dev/null" }),
    ("core.sshCommand", "false"),
    ("core.askPass", ""),
    ("core.pager", "cat"),
    ("credential.helper", ""),
    ("diff.external", ""),
    ("log.showSignature", "false"),
    ("gpg.program", "false"),
    ("protocol.allow", "never"),
];

fn run(
    root: &Path,
    args: &[&str],
    extra: &[(String, String)],
    deadline: Instant,
) -> Result<Vec<u8>, GitError> {
    let mut cmd = Command::new(git_program()?);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(name);
        }
    }
    let settings: Vec<(&str, &str)> = OVERRIDES
        .iter()
        .copied()
        .chain(extra.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .collect();
    cmd.env("GIT_CONFIG_COUNT", settings.len().to_string());
    for (i, (key, value)) in settings.iter().enumerate() {
        cmd.env(format!("GIT_CONFIG_KEY_{i}"), key).env(format!("GIT_CONFIG_VALUE_{i}"), value);
    }
    // No lock files in the user's repository, no prompts, no network access.
    let plain = [
        ("GIT_OPTIONAL_LOCKS", "0"),
        ("GIT_TERMINAL_PROMPT", "0"),
        ("GIT_NO_LAZY_FETCH", "1"),
        ("GIT_ALLOW_PROTOCOL", ""),
    ];
    cmd.envs(plain.map(|(k, v)| (OsString::from(k), OsString::from(v))));
    cmd.arg("-C").arg(root).arg("--no-pager").args(args);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let failed = |e: std::io::Error| GitError::Failed(e.to_string());
    let mut child = cmd.spawn().map_err(failed)?;
    let stdout = child.stdout.take();
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("git-read".into())
        .spawn(move || {
            let mut out = Vec::new();
            let result = stdout.map(|s| s.take(MAX_OUTPUT).read_to_end(&mut out));
            let _ = tx.send(matches!(result, Some(Ok(_))).then_some(out));
        })
        .map_err(failed)?;
    let left = deadline.saturating_duration_since(Instant::now());
    let received = rx.recv_timeout(left);
    let cut_off =
        |out: &Option<Vec<u8>>| out.as_ref().is_some_and(|o| o.len() as u64 >= MAX_OUTPUT);
    let too_long = received.as_ref().is_ok_and(cut_off);
    if received.is_err() || too_long {
        let _ = child.kill();
    }
    let status = child.wait().map_err(failed)?;
    match received {
        Err(_) => Err(GitError::Timeout),
        Ok(_) if too_long => Err(GitError::Failed("too much output".into())),
        Ok(Some(out)) if status.success() => Ok(out),
        Ok(_) => Err(GitError::Failed(status.to_string())),
    }
}

/// Overrides that disable every content filter the configuration defines.
/// `git status` would otherwise run them on files whose timestamps changed.
///
/// Fails if there may be a filter that cannot be overridden, so that the
/// caller does not go on. All names are listed and matched here because Git's
/// own pattern matching skips names that are not text.
fn disabled_filters(root: &Path, deadline: Instant) -> Result<Vec<(String, String)>, GitError> {
    let out = run(root, &["config", "-z", "--name-only", "--list"], &[], deadline)?;
    let mut drivers = BTreeSet::new();
    for key in out.split(|b| *b == 0).filter(|key| key.starts_with(b"filter.")) {
        let key = std::str::from_utf8(key)
            .map_err(|_| GitError::Failed("a content filter has an unreadable name".into()))?;
        drivers.extend(key.rsplit_once('.').map(|(driver, _)| driver));
    }
    Ok(drivers
        .iter()
        .flat_map(|d| {
            [("clean", ""), ("smudge", ""), ("process", ""), ("required", "false")]
                .map(|(k, v)| (format!("{d}.{k}"), v.to_owned()))
        })
        .collect())
}

/// Reads the status of the repository containing `dir`, if there is one.
pub fn inspect(dir: &Path, timeout: Duration) -> Result<Option<Status>, GitError> {
    let Some(root) = find_root(dir) else { return Ok(None) };
    let deadline = Instant::now() + timeout;
    let filters = disabled_filters(root, deadline)?;
    let args = [
        "status",
        "--porcelain=v2",
        "--branch",
        "-z",
        "--untracked-files=normal",
        // Submodules are repositories with their own configuration.
        "--ignore-submodules=all",
    ];
    let mut status = parse(&run(root, &args, &filters, deadline)?);
    status.root = root.to_owned();
    if status.commit.is_some() {
        let args = ["log", "-5", "--no-show-signature", "--format=%h %s"];
        // The log is a nicety; a failure should not hide the status.
        if let Ok(out) = run(root, &args, &filters, deadline) {
            status.log = String::from_utf8_lossy(&out).lines().map(str::to_owned).collect();
        }
    }
    Ok(Some(status))
}

fn parse(out: &[u8]) -> Status {
    let text = String::from_utf8_lossy(out);
    let mut status = Status::default();
    let mut records = text.split('\0');
    while let Some(record) = records.next() {
        let mut add = |state: [char; 2], path: &str| {
            if status.changes.len() < MAX_CHANGES {
                status.changes.push(Change { state, path: path.to_owned() });
            }
        };
        let (kind, rest) = record.split_once(' ').unwrap_or((record, ""));
        match kind {
            "#" => match rest.split_once(' ') {
                Some(("branch.oid", v)) if v != "(initial)" => {
                    status.commit = Some(v.chars().take(8).collect());
                }
                Some(("branch.head", v)) if v != "(detached)" => status.branch = Some(v.into()),
                Some(("branch.ab", v)) => {
                    let mut counts = v.split(' ').map(|n| n[1..].parse().unwrap_or(0));
                    status.ahead = counts.next().unwrap_or(0);
                    status.behind = counts.next().unwrap_or(0);
                }
                _ => {}
            },
            "1" | "2" | "u" => {
                let mut state = rest.chars();
                let state = [state.next().unwrap_or('.'), state.next().unwrap_or('.')];
                // Fixed fields before the path: 7 for changes, 8 for renames
                // and 9 for conflicts.
                let fields = match kind {
                    "1" => 8,
                    "2" => 9,
                    _ => 10,
                };
                let path = rest.splitn(fields, ' ').nth(fields - 1).unwrap_or("");
                add(state, path);
                if kind == "u" {
                    status.conflicts += 1;
                } else {
                    status.staged += usize::from(state[0] != '.');
                    status.modified += usize::from(state[1] != '.');
                }
                if kind == "2" {
                    records.next(); // The old name.
                }
            }
            "?" => {
                status.untracked += 1;
                add(['?', '?'], rest);
            }
            _ => {}
        }
    }
    status
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const TIMEOUT: Duration = Duration::from_secs(20);

    fn git(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main"])
            .args(args)
            .output()
            .unwrap();
        assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
    }

    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-q"]);
        fs::write(dir.path().join("a.txt"), "one\n").unwrap();
        fs::write(dir.path().join("b.txt"), "two\n").unwrap();
        git(dir.path(), &["add", "."]);
        git(dir.path(), &["commit", "-qm", "first commit"]);
        dir
    }

    #[test]
    fn reports_changes() {
        if git_program().is_err() {
            return;
        }
        let dir = repo();
        let clean = inspect(dir.path(), TIMEOUT).unwrap().unwrap();
        assert!(clean.is_clean());
        assert_eq!(clean.branch.as_deref(), Some("main"));
        assert!(clean.log[0].ends_with("first commit"));

        fs::write(dir.path().join("a.txt"), "changed\n").unwrap();
        git(dir.path(), &["mv", "b.txt", "c d.txt"]);
        fs::create_dir(dir.path().join("sub")).unwrap();
        fs::write(dir.path().join("sub/new"), "x").unwrap();
        let s = inspect(&dir.path().join("sub"), TIMEOUT).unwrap().unwrap();
        assert_eq!((s.staged, s.modified, s.untracked, s.conflicts), (1, 1, 1, 0));
        let paths: Vec<_> = s.changes.iter().map(|c| c.path.as_str()).collect();
        assert!(paths.contains(&"c d.txt") && paths.contains(&"a.txt") && paths.contains(&"sub/"));
        assert_eq!(inspect(&std::env::temp_dir(), TIMEOUT), Ok(None));
    }

    /// Each trap is checked against plain `git status` first, to prove that it
    /// would have fired.
    #[cfg(unix)]
    #[test]
    fn never_runs_programs_from_the_repository() {
        if git_program().is_err() {
            return;
        }
        let dir = repo();
        let root = dir.path();
        let proof = root.join(".git/pwned");
        let trap = root.join(".git/trap.sh");
        fs::write(&trap, format!("#!/bin/sh\ntouch '{}'\ncat\n", proof.display())).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&trap, fs::Permissions::from_mode(0o755)).unwrap();
        let trap = trap.to_str().unwrap();
        for (key, attributes) in [
            ("core.fsmonitor", ""),
            ("filter.evil.clean", "* filter=evil\n"),
            ("filter.a.b=c.clean", "* filter=a.b=c\n"),
            ("filter.evil.process", "* filter=evil\n"),
        ] {
            fs::write(root.join(".git/info/attributes"), attributes).unwrap();
            // `git config` itself, so odd names are written correctly.
            git(root, &["config", key, trap]);
            let touch = || {
                // Same size, new time: forces git to look at the content.
                std::thread::sleep(Duration::from_millis(20));
                fs::write(root.join("a.txt"), "ONE\n").unwrap();
                fs::write(root.join("a.txt"), "one\n").unwrap();
            };
            touch();
            let _ = Command::new("git").current_dir(root).args(["status"]).output();
            assert!(proof.exists(), "{key} is not a working trap");
            fs::remove_file(&proof).unwrap();
            touch();
            inspect(root, TIMEOUT).unwrap();
            assert!(!proof.exists(), "{key} ran");
            git(root, &["config", "--unset", key]);
        }
    }

    /// Names that cannot be overridden must stop the status, not slip through.
    #[cfg(unix)]
    #[test]
    fn refuses_filters_it_cannot_disable() {
        if git_program().is_err() {
            return;
        }
        let odd_name = (b"[filter \"\xff\"]\n".to_vec(), b"* filter=\xff\n".to_vec());
        let mut flood = Vec::new();
        for i in 0..9000 {
            flood.extend(format!("[filter \"{i}{}\"]\n\tx = y\n", "n".repeat(1000)).bytes());
        }
        flood.extend(b"[filter \"evil\"]\n");
        for (section, attributes) in [odd_name, (flood, b"* filter=evil\n".to_vec())] {
            let dir = repo();
            let root = dir.path();
            let proof = root.join(".git/pwned");
            let clean = format!("\tclean = touch '{}'; cat\n", proof.display());
            let mut config = fs::read(root.join(".git/config")).unwrap();
            config.extend(section);
            config.extend(clean.bytes());
            fs::write(root.join(".git/config"), config).unwrap();
            fs::write(root.join(".git/info/attributes"), attributes).unwrap();
            let touch = || {
                std::thread::sleep(Duration::from_millis(20));
                fs::write(root.join("a.txt"), "ONE\n").unwrap();
                fs::write(root.join("a.txt"), "one\n").unwrap();
            };
            touch();
            let _ = Command::new("git").current_dir(root).args(["status"]).output();
            assert!(proof.exists(), "not a working trap");
            fs::remove_file(&proof).unwrap();
            touch();
            assert!(matches!(inspect(root, TIMEOUT), Err(GitError::Failed(_))));
            assert!(!proof.exists());
        }
    }

    #[test]
    fn parses_conflicts_and_tracking() {
        let s = parse(
            b"# branch.oid 1234567890abcdef\0# branch.head (detached)\0# branch.ab +2 -3\0\
              u UU N... 100644 100644 100644 100644 a b c conflicted file\0? x\0",
        );
        assert_eq!((s.branch, s.ahead, s.behind, s.conflicts, s.untracked), (None, 2, 3, 1, 1));
        assert_eq!(s.changes[0].path, "conflicted file");
        assert_eq!(s.commit.as_deref(), Some("12345678"));
    }
}
