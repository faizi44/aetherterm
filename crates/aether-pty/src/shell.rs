use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// What to run and how. Build one with [`ShellSpec::new`].
#[derive(Clone, Debug)]
pub struct ShellSpec {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(OsString, OsString)>,
    /// Inherited variables to remove.
    pub unset: Vec<OsString>,
}

/// Variables that describe the terminal we were started from, not us.
const FOREIGN: &[&str] = &[
    "TERM_SESSION_ID",
    "ITERM_SESSION_ID",
    "ITERM_PROFILE",
    "LC_TERMINAL",
    "LC_TERMINAL_VERSION",
    "KITTY_WINDOW_ID",
    "KITTY_PID",
    "KITTY_PUBLIC_KEY",
    "GHOSTTY_RESOURCES_DIR",
    "GHOSTTY_BIN_DIR",
    "WEZTERM_PANE",
    "WEZTERM_UNIX_SOCKET",
    "ALACRITTY_WINDOW_ID",
    "ALACRITTY_SOCKET",
    "WT_SESSION",
    "WT_PROFILE_ID",
    "VTE_VERSION",
    "WINDOWID",
    "COLUMNS",
    "LINES",
];

impl ShellSpec {
    /// `program` of `None` uses the user's default shell. `integration` is the
    /// directory from [`crate::install_integration`].
    pub fn new(
        program: Option<PathBuf>,
        args: Vec<OsString>,
        cwd: Option<PathBuf>,
        integration: Option<&Path>,
    ) -> Self {
        let custom_args = !args.is_empty();
        let program = program.unwrap_or_else(default_shell);
        let mut spec = Self {
            program,
            args,
            cwd: cwd.or_else(home_dir),
            env: Vec::new(),
            unset: FOREIGN.iter().map(OsString::from).collect(),
        };
        // xterm-256color exists on practically every host, so SSH sessions work
        // without installing a terminfo entry first.
        spec.set("TERM", "xterm-256color");
        spec.set("COLORTERM", "truecolor");
        spec.set("TERM_PROGRAM", "AetherTerm");
        spec.set("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));
        if cfg!(unix)
            && ["LC_ALL", "LC_CTYPE", "LANG"].iter().all(|v| std::env::var_os(v).is_none())
        {
            // Apps started from the macOS Dock get no locale, which breaks UTF-8.
            spec.set("LANG", if cfg!(target_os = "macos") { "en_US.UTF-8" } else { "C.UTF-8" });
        }
        if !custom_args {
            spec.add_default_args(integration);
        }
        spec
    }

    fn set(&mut self, name: &str, value: impl Into<OsString>) {
        self.env.push((name.into(), value.into()));
    }

    fn add_default_args(&mut self, integration: Option<&Path>) {
        let name = self.program.file_stem().map(|n| n.to_string_lossy().to_ascii_lowercase());
        // macOS terminals start login shells; elsewhere the desktop session did.
        let login = cfg!(target_os = "macos");
        match (name.as_deref(), integration) {
            (Some("zsh"), Some(dir)) => {
                if let Some(old) = std::env::var_os("ZDOTDIR") {
                    self.set("AETHER_ZDOTDIR", old);
                }
                self.set("ZDOTDIR", dir.join("zsh"));
                if login {
                    self.args.push("-l".into());
                }
            }
            (Some("bash"), Some(dir)) => {
                if login {
                    self.set("AETHER_LOGIN", "1");
                }
                self.args = vec!["--rcfile".into(), dir.join("aether.bash").into()];
            }
            (Some("zsh" | "bash" | "fish" | "sh" | "dash" | "ksh"), _) if login => {
                self.args.push("-l".into());
            }
            (Some("pwsh" | "powershell"), _) => self.args.push("-NoLogo".into()),
            _ => {}
        }
    }
}

fn home_dir() -> Option<PathBuf> {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(name).map(PathBuf::from)
}

pub fn default_shell() -> PathBuf {
    if cfg!(windows) {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let found = ["pwsh.exe", "powershell.exe"].iter().find_map(|name| {
            // Absolute entries only: never run a shell planted in the current directory.
            std::env::split_paths(&path)
                .filter(|d| d.is_absolute())
                .map(|d| d.join(name))
                .find(|p| p.is_file())
        });
        return found
            .or_else(|| std::env::var_os("COMSPEC").map(PathBuf::from))
            .unwrap_or_else(|| r"C:\Windows\System32\cmd.exe".into());
    }
    std::env::var_os("SHELL")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_file())
        .unwrap_or_else(|| {
            if cfg!(target_os = "macos") { "/bin/zsh".into() } else { "/bin/sh".into() }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(s: &'a ShellSpec, name: &str) -> Option<&'a OsString> {
        s.env.iter().find(|(n, _)| n == name).map(|(_, v)| v)
    }

    #[test]
    fn integration_is_wired_per_shell() {
        let dir = Path::new("/x");
        let zsh = ShellSpec::new(Some("/bin/zsh".into()), vec![], None, Some(dir));
        assert_eq!(env(&zsh, "ZDOTDIR").unwrap(), dir.join("zsh").as_os_str());
        let bash = ShellSpec::new(Some("/bin/bash".into()), vec![], None, Some(dir));
        assert_eq!(bash.args[0], "--rcfile");
        let plain = ShellSpec::new(Some("/bin/zsh".into()), vec!["-f".into()], None, Some(dir));
        assert_eq!((plain.args.len(), env(&plain, "ZDOTDIR")), (1, None));
        assert_eq!(env(&plain, "TERM").unwrap(), "xterm-256color");
    }
}
