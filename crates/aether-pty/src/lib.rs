//! Shell processes: discovery, environment, shell integration and the PTY.

mod integration;
mod shell;
#[cfg(unix)]
mod unix;

pub use integration::install_integration;
pub use shell::{ShellSpec, default_shell};

use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::io::{Read, Write};

#[derive(Debug, thiserror::Error)]
pub enum PtyError {
    #[error("could not open a pseudo-terminal: {0}")]
    Open(String),
    #[error("could not start {program}: {reason}")]
    Spawn { program: String, reason: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PtyDimensions {
    pub cols: u16,
    pub rows: u16,
    pub pixel_width: u16,
    pub pixel_height: u16,
}

impl From<PtyDimensions> for PtySize {
    fn from(d: PtyDimensions) -> Self {
        PtySize {
            rows: d.rows,
            cols: d.cols,
            pixel_width: d.pixel_width,
            pixel_height: d.pixel_height,
        }
    }
}

/// A running shell, split so each part can move to its own thread.
pub struct Pty {
    pub reader: Box<dyn Read + Send>,
    pub writer: Box<dyn Write + Send>,
    pub child: ChildHandle,
    pub killer: Killer,
    pub resizer: Resizer,
    pub stopper: Stopper,
}

/// Dropping this ends the reader and the writer, even while they wait for a
/// program that never reads or writes again. Windows does that by itself when
/// the console goes away.
pub struct Stopper {
    #[cfg(unix)]
    _stopper: unix::Stopper,
}

/// Ends a shell that has ignored the request to hang up.
pub fn kill_now(pid: u32) {
    #[cfg(unix)]
    unix::kill(pid);
    // On Windows the first request cannot be ignored.
    let _ = pid;
}

pub struct ChildHandle(Box<dyn portable_pty::Child + Send + Sync>);

impl ChildHandle {
    /// Process ID of the shell.
    pub fn id(&self) -> Option<u32> {
        self.0.process_id()
    }

    /// Blocks until the shell exits. `None` means its status is unknown.
    pub fn wait(mut self) -> Option<u32> {
        self.0.wait().ok().map(|s| s.exit_code())
    }
}

/// Asks the shell to hang up. Never blocks.
pub struct Killer(Box<dyn ChildKiller + Send + Sync>);

impl Killer {
    pub fn kill(&mut self) {
        // Fails only if the process is already gone.
        let _ = self.0.kill();
    }
}

pub struct Resizer(Box<dyn MasterPty + Send>);

impl Resizer {
    /// The process that currently has the terminal, where the system can tell.
    pub fn foreground(&self) -> Option<u32> {
        #[cfg(unix)]
        return self.0.process_group_leader().and_then(|pid| u32::try_from(pid).ok());
        #[cfg(not(unix))]
        None
    }

    pub fn resize(&self, size: PtyDimensions) {
        // A failure leaves the shell at its old size, which is harmless.
        let _ = self.0.resize(size.into());
    }
}

/// Short name of a running process.
pub fn process_name(pid: u32) -> Option<String> {
    if !cfg!(unix) {
        return None;
    }
    let pid = pid.to_string();
    let out = std::process::Command::new("/bin/ps").args(["-o", "comm=", "-p", &pid]).output();
    let text = String::from_utf8(out.ok()?.stdout).ok()?;
    let name = text.trim().rsplit('/').next().unwrap_or_default().trim_start_matches('-');
    (!name.is_empty()).then(|| name.chars().take(60).collect())
}

/// Starts the shell described by `spec` on a new PTY.
pub fn spawn(spec: &ShellSpec, size: PtyDimensions) -> Result<Pty, PtyError> {
    let open = |e: anyhow::Error| PtyError::Open(e.to_string());
    let pair = native_pty_system().openpty(size.into()).map_err(open)?;
    let mut cmd = CommandBuilder::new(&spec.program);
    cmd.args(&spec.args);
    if let Some(dir) = spec.cwd.as_ref().filter(|d| d.is_dir()) {
        cmd.cwd(dir);
    }
    for name in &spec.unset {
        cmd.env_remove(name);
    }
    for (name, value) in &spec.env {
        cmd.env(name, value);
    }
    let child = pair.slave.spawn_command(cmd).map_err(|e| PtyError::Spawn {
        program: spec.program.display().to_string(),
        reason: e.to_string(),
    })?;
    // Closing our copy lets the reader see end-of-file when the shell exits.
    drop(pair.slave);
    #[cfg(unix)]
    let (reader, writer, stopper) = {
        let failed = |e: std::io::Error| PtyError::Open(e.to_string());
        let master = pair.master.as_raw_fd().ok_or(PtyError::Open("no descriptor".into()))?;
        let (reader, writer, stopper) = unix::split(master).map_err(failed)?;
        (Box::new(reader), Box::new(writer), Stopper { _stopper: stopper })
    };
    #[cfg(not(unix))]
    let (reader, writer, stopper) = (
        pair.master.try_clone_reader().map_err(open)?,
        pair.master.take_writer().map_err(open)?,
        Stopper {},
    );
    Ok(Pty {
        reader,
        writer,
        stopper,
        killer: Killer(child.clone_killer()),
        child: ChildHandle(child),
        resizer: Resizer(pair.master),
    })
}
