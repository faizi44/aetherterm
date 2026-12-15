use crate::app::{Shared, UiEvent};
use aether_config::{Config, THEMES};
use aether_core::{Frame, Palette};
use aether_layout::PaneId;
use aether_pty::ShellSpec;
use aether_session::{Session, SessionError, Size};
use aether_vt::TerminalOptions;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long to wait for a pane's first frame before showing it without one.
const WAKE_TIME: Duration = Duration::from_millis(100);

/// One terminal pane: a session and what the interface knows about it.
pub struct Pane {
    pub session: Rc<Session>,
    pub frame: Frame,
    /// Set by the program in the terminal.
    pub title: Option<String>,
    /// When the title was last set, to tell whose it is.
    pub titled: Instant,
    /// Name of the shell, for want of anything better.
    shell: String,
    /// The running command, if the shell reports them.
    pub running: Option<String>,
    /// Since when the pane has not been on screen.
    pub unseen: Option<Instant>,
    /// It keeps no frame, as it has been off screen for a while.
    pub asleep: bool,
    /// When it was last woken from that.
    pub woken: Option<Instant>,
    /// Index of a built-in theme, if not the configured one.
    pub theme: Option<u8>,
    /// `None` while the shell is on another host.
    pub cwd: Option<PathBuf>,
    #[cfg(feature = "git")]
    pub git: Option<aether_git::Status>,
    pub last_exit: Option<i32>,
    pub bell: bool,
    /// Set once the shell is gone but the pane stays open to show why.
    pub ended: Option<String>,
    /// The user refused a clipboard request; do not ask again.
    pub clipboard_refused: bool,
    pub started: Instant,
}

pub fn local_host() -> String {
    // Only used to recognise our own shell's directory reports.
    let name = if cfg!(windows) { std::env::var("COMPUTERNAME").ok() } else { None };
    name.or_else(|| {
        let out = std::process::Command::new("hostname").output().ok()?;
        String::from_utf8(out.stdout).ok()
    })
    .map(|s| s.trim().to_owned())
    .unwrap_or_default()
}

/// The colours of a theme, or the configured ones.
pub fn palette(config: &Config, theme: Option<u8>) -> Palette {
    match theme.and_then(|i| THEMES.get(usize::from(i))) {
        Some(theme) => theme.palette(),
        None => config.palette().unwrap_or_default(),
    }
}

impl Pane {
    /// Notes whether the pane is on screen, and wakes it if necessary.
    pub fn seen(&mut self, visible: bool) {
        if !visible {
            self.unseen.get_or_insert_with(Instant::now);
            return;
        }
        self.unseen = None;
        if std::mem::take(&mut self.asleep) {
            self.session.set_hidden(false);
            self.woken = Some(Instant::now());
        }
    }

    /// Frees the frame of a pane that has not been on screen for a while.
    pub fn sleep(&mut self) {
        if self.ended.is_none() && !self.asleep {
            self.asleep = true;
            self.session.set_hidden(true);
            self.frame.lines = Vec::new();
            (self.frame.cols, self.frame.rows) = (0, 0);
        }
    }

    /// Its first frame after sleeping is due any moment.
    pub fn is_waking(&self) -> bool {
        self.frame.cols == 0 && self.woken.is_some_and(|at| at.elapsed() < WAKE_TIME)
    }

    /// What to call this pane: the title its program chose, else the running
    /// command, else the directory.
    pub fn label(&self) -> String {
        if let Some(title) = self.title.as_ref().filter(|t| !t.trim().is_empty()) {
            return title.clone();
        }
        if let Some(command) = self.running.as_ref().filter(|c| !c.is_empty()) {
            return command.clone();
        }
        let home = std::env::var_os("HOME").map(PathBuf::from);
        match &self.cwd {
            Some(cwd) if home.as_ref() == Some(cwd) => "~".into(),
            Some(cwd) => cwd.file_name().map_or_else(
                || self.shell.clone(),
                |name| aether_security::clean_text(&name.to_string_lossy(), 200),
            ),
            None => self.shell.clone(),
        }
    }

    pub fn spawn(
        id: PaneId,
        cx: &Shared,
        cwd: Option<PathBuf>,
        theme: Option<u8>,
        size: Size,
    ) -> Result<Self, SessionError> {
        let config = &cx.config;
        let args = config.shell.args.iter().map(Into::into).collect();
        let mut shell = ShellSpec::new(
            config.shell.program.clone(),
            args,
            cwd,
            cx.integration.as_deref().filter(|_| config.shell.integration),
        );
        #[cfg(feature = "preview")]
        let decoder = {
            let mut helper = aether_preview::ImageHelper::new();
            Box::new(move |data: &[u8], limits: &aether_core::Limits| helper.decode(data, limits))
        };
        #[cfg(not(feature = "preview"))]
        let decoder = Box::new(|_: &[u8], _: &aether_core::Limits| None);
        let options = TerminalOptions {
            cols: size.cols,
            rows: size.rows,
            limits: config.limits(),
            policy: config.policy(),
            palette: palette(config, theme),
            cursor_shape: config.cursor.shape(),
            cursor_blink: config.cursor.blink,
            local_host: cx.host.clone(),
            decoder,
        };
        // The scripts report directories under this name, whatever the network
        // calls the computer by then.
        shell.env.push(("AETHER_HOST".into(), cx.host.clone().into()));
        let proxy = cx.proxy.clone();
        let notify = Arc::new(move |event| proxy.send(UiEvent::Session(id, event)));
        let name = shell.program.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        Ok(Self {
            session: Rc::new(Session::spawn(&shell, options, size.cell_px, notify)?),
            frame: Frame::default(),
            title: None,
            titled: Instant::now(),
            shell: name,
            running: None,
            unseen: None,
            asleep: false,
            woken: None,
            theme,
            cwd: shell.cwd.clone(),
            #[cfg(feature = "git")]
            git: None,
            last_exit: None,
            bell: false,
            ended: None,
            clipboard_refused: false,
            started: Instant::now(),
        })
    }
}
