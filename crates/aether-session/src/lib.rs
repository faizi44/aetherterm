//! One terminal session: a shell and the threads that serve it.
//!
//! ```text
//! shell ──read──▶ reader ──bounded buffers──▶ engine ──mailbox──▶ UI
//!   ▲                                           │ ▲
//!   └──write── writer ◀──bounded byte queue─────┘ └──commands── UI
//! ```
//!
//! The engine thread is the only owner of the terminal. The UI never waits on
//! it: input goes into a byte queue, commands into a channel, and the mailbox
//! holds at most one frame, into which later changes are merged.

use aether_core::{ByteQueue, Frame, Limits, QueueFull};
use aether_pty::{Killer, PtyDimensions, ShellSpec};
use aether_vt::{Event, Terminal, TerminalOptions};
use crossbeam_channel::{Receiver, Sender, TrySendError, bounded, select};
use std::cell::Cell;
use std::io::{Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Kernels hand out terminal output in pieces of 4 KiB or less.
const READ_BUFFER: usize = 8 << 10;
const READ_BUFFERS: usize = 4;
const MAX_COMMANDS: usize = 512;
/// A synchronized update may hold back drawing for this long at most.
const SYNC_TIMEOUT: Duration = Duration::from_millis(150);
/// How long to keep reading output after the shell itself has exited.
const DRAIN_TIMEOUT: Duration = Duration::from_millis(300);
/// How long a shell gets to end after its pane was closed.
const HANGUP_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_EVENTS: usize = 64;
const SMALL_STACK: usize = 256 << 10;

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error(transparent)]
    Pty(#[from] aether_pty::PtyError),
    #[error(transparent)]
    Grid(#[from] aether_grid::GridError),
    #[error("could not start a thread: {0}")]
    Thread(#[from] std::io::Error),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionEvent {
    /// A new frame is waiting in the mailbox.
    Frame,
    /// Events are waiting in [`Session::take_events`].
    Terminal,
    Exited(Option<u32>),
    /// The engine hit a bug and stopped. Other sessions are unaffected.
    Crashed,
}

/// Called from session threads. Must not block.
pub type Notify = Arc<dyn Fn(SessionEvent) + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub cols: usize,
    pub rows: usize,
    pub cell_px: (u16, u16),
}

impl Size {
    fn clamp(self, limits: &Limits) -> Self {
        Self {
            cols: self.cols.clamp(2, limits.max_cols),
            rows: self.rows.clamp(1, limits.max_rows),
            ..self
        }
    }

    fn pty(self) -> PtyDimensions {
        let px = |n: usize, cell: u16| (n * usize::from(cell)).min(u16::MAX.into()) as u16;
        PtyDimensions {
            cols: self.cols as u16,
            rows: self.rows as u16,
            pixel_width: px(self.cols, self.cell_px.0),
            pixel_height: px(self.rows, self.cell_px.1),
        }
    }
}

type Task = Box<dyn FnOnce(&mut Terminal) + Send>;

type Reply = Box<dyn FnOnce(Option<String>) + Send>;

enum Command {
    Run(Task),
    /// Asks which program is running.
    Foreground(Reply),
    /// The size slot or the mailbox changed.
    Wake,
    ChildExited(Option<u32>),
}

#[derive(Default)]
struct MailboxState {
    frame: Frame,
    /// The UI has not collected `frame` yet.
    fresh: bool,
    /// The engine has newer content to draw once the UI collects the frame.
    waiting: bool,
    /// Nobody is looking: draw nothing and keep no frame.
    hidden: bool,
    /// The engine has drawn its last frame.
    ended: bool,
}

/// Events the window has not collected yet. Bounded, and the window is told
/// only once, so a flood of events costs it no more than a flood of text.
#[derive(Default)]
struct Events {
    list: Vec<Event>,
    told: bool,
}

#[derive(Default)]
struct Shared {
    events: Mutex<Events>,
    /// The window has let go of the session.
    closed: AtomicBool,
    mailbox: Mutex<MailboxState>,
    size: Mutex<Option<Size>>,
    input: ByteQueue,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The UI's handle to a session. Dropping it hangs up the shell.
pub struct Session {
    shared: Arc<Shared>,
    commands: Sender<Command>,
    killer: Killer,
    limits: Limits,
    size: Cell<Size>,
}

impl Session {
    pub fn spawn(
        shell: &ShellSpec,
        options: TerminalOptions,
        cell_px: (u16, u16),
        notify: Notify,
    ) -> Result<Self, SessionError> {
        let limits = options.limits.clone();
        let size = Size { cols: options.cols, rows: options.rows, cell_px }.clamp(&limits);
        let mut terminal =
            Terminal::new(TerminalOptions { cols: size.cols, rows: size.rows, ..options })?;
        terminal.resize(size.cols, size.rows, cell_px)?;

        let aether_pty::Pty { mut reader, mut writer, child, killer, resizer, stopper } =
            aether_pty::spawn(shell, size.pty())?;
        let child_id = child.id();
        let shared = Arc::new(Shared::default());
        let (commands, command_rx) = bounded(MAX_COMMANDS);
        let (data_tx, data_rx) = bounded::<Vec<u8>>(READ_BUFFERS);
        let (spare_tx, spare_rx) = bounded::<Vec<u8>>(READ_BUFFERS);
        let thread = |name: &str| std::thread::Builder::new().name(name.into());

        thread("pty-read").stack_size(SMALL_STACK).spawn(move || {
            loop {
                let mut buf = spare_rx.try_recv().unwrap_or_default();
                buf.resize(READ_BUFFER, 0);
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => buf.truncate(n),
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
                // Blocks when the engine is behind, which slows the program down.
                if data_tx.send(buf).is_err() {
                    break;
                }
            }
        })?;

        let queue = shared.clone();
        thread("pty-write").stack_size(SMALL_STACK).spawn(move || {
            let mut buf = Vec::new();
            while queue.input.pop_into(&mut buf, 4096) {
                if writer.write_all(&buf).and_then(|()| writer.flush()).is_err() {
                    break;
                }
            }
            queue.input.close();
        })?;

        let exit = commands.clone();
        thread("pty-wait").stack_size(SMALL_STACK).spawn(move || {
            let _ = exit.send(Command::ChildExited(child.wait()));
        })?;

        let engine = Engine {
            terminal,
            shared: shared.clone(),
            limits: limits.clone(),
            notify: notify.clone(),
            resizer,
            _stopper: stopper,
            unseen_since: None,
            shell: child_id,
            size,
            spare: spare_tx,
        };
        thread("engine").spawn(move || {
            let run = AssertUnwindSafe(|| engine.run(&command_rx, &data_rx));
            match catch_unwind(run) {
                Ok(Some(code)) => notify(SessionEvent::Exited(code)),
                Ok(None) => {}
                Err(_) => notify(SessionEvent::Crashed),
            }
        })?;
        Ok(Self { shared, commands, killer, limits, size: Cell::new(size) })
    }

    /// Queues input for the shell. All of it is queued, or none.
    pub fn write(&self, bytes: &[u8]) -> Result<(), QueueFull> {
        self.shared.input.push(bytes, self.limits.max_input_bytes)
    }

    pub fn size(&self) -> Size {
        self.size.get()
    }

    /// Requests a new size. Only the latest request matters.
    pub fn resize(&self, size: Size) {
        let size = size.clamp(&self.limits);
        if self.size.replace(size) != size {
            *lock(&self.shared.size) = Some(size);
            self.wake();
        }
    }

    fn wake(&self) {
        // A full channel already guarantees that the engine will wake up.
        let _ = self.commands.try_send(Command::Wake);
    }

    /// Runs `task` on the engine thread. Returns `false` if it was dropped
    /// because the session is gone or hopelessly behind.
    pub fn run(&self, task: impl FnOnce(&mut Terminal) + Send + 'static) -> bool {
        match self.commands.try_send(Command::Run(Box::new(task))) {
            Ok(()) => true,
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
        }
    }

    /// Finds out whether something other than the shell is running, and gives
    /// its name to `reply`. Returns `false` if the session is gone. A session
    /// that is hopelessly behind returns `true` but never replies.
    pub fn foreground(&self, reply: impl FnOnce(Option<String>) + Send + 'static) -> bool {
        let sent = self.commands.try_send(Command::Foreground(Box::new(reply)));
        !matches!(sent, Err(TrySendError::Disconnected(_)))
    }

    /// Stops drawing while nobody looks, and frees the frame. Afterwards an
    /// empty frame has to be collected into, as for a new session.
    pub fn set_hidden(&self, hidden: bool) {
        let mut mailbox = lock(&self.shared.mailbox);
        if mailbox.ended || mailbox.hidden == hidden {
            return;
        }
        mailbox.hidden = hidden;
        if hidden {
            mailbox.frame = Frame::default();
            (mailbox.fresh, mailbox.waiting) = (false, false);
        } else {
            drop(mailbox);
            self.wake();
        }
    }

    /// What happened since the last call, after [`SessionEvent::Terminal`].
    pub fn take_events(&self) -> Vec<Event> {
        let mut events = lock(&self.shared.events);
        events.told = false;
        std::mem::take(&mut events.list)
    }

    /// Moves changes into `frame`. Returns `false` if there were none.
    pub fn collect(&self, frame: &mut Frame) -> bool {
        let mut mailbox = lock(&self.shared.mailbox);
        if !mailbox.fresh {
            return false;
        }
        mailbox.fresh = false;
        let next = &mut mailbox.frame;
        if (frame.cols, frame.rows) != (next.cols, next.rows) {
            frame.resize(next.cols, next.rows);
        }
        for (ours, theirs) in frame.lines.iter_mut().zip(&mut next.lines) {
            if theirs.dirty {
                // Swapping recycles both allocations. The engine rewrites a line
                // in full before marking it dirty again.
                std::mem::swap(ours, theirs);
                theirs.dirty = false;
                ours.dirty = true;
            }
        }
        frame.cursor = next.cursor;
        frame.modes = next.modes;
        frame.background = next.background;
        frame.scroll_offset = next.scroll_offset;
        frame.scroll_total = next.scroll_total;
        frame.images.clone_from(&next.images);
        if std::mem::take(&mut mailbox.waiting) {
            drop(mailbox);
            self.wake();
        }
        true
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shared.input.close();
        self.killer.kill();
        // The engine sees to it that the shell really ends.
        self.shared.closed.store(true, Ordering::Release);
        self.wake();
    }
}

struct Engine {
    terminal: Terminal,
    shared: Arc<Shared>,
    limits: Limits,
    notify: Notify,
    resizer: aether_pty::Resizer,
    /// Ends the reader and writer threads together with this one.
    _stopper: aether_pty::Stopper,
    /// When output arrived that is not drawn because an update is open.
    unseen_since: Option<Instant>,
    /// Process ID of the shell.
    shell: Option<u32>,
    size: Size,
    spare: Sender<Vec<u8>>,
}

impl Engine {
    /// Serves the session until the shell exits. Returns `None` if the UI let
    /// go of it first.
    fn run(
        mut self,
        commands: &Receiver<Command>,
        data: &Receiver<Vec<u8>>,
    ) -> Option<Option<u32>> {
        let mut exit: Option<(Option<u32>, Instant)> = None;
        let mut data_open = true;
        let mut closing: Option<Instant> = None;
        self.publish();
        loop {
            let deadline = match (&closing, &exit, self.terminal.sync_since()) {
                (Some(at), ..) => Some(*at + HANGUP_TIMEOUT),
                (_, Some((_, at)), _) => Some(*at + DRAIN_TIMEOUT),
                (_, None, Some(at)) => Some(at + SYNC_TIMEOUT),
                _ => None,
            };
            let never = crossbeam_channel::never();
            let data_rx = if data_open { data } else { &never };
            let timer = deadline.map_or(crossbeam_channel::never(), crossbeam_channel::at);
            select! {
                recv(commands) -> msg => self.command(msg.ok()?, &mut exit),
                recv(data_rx) -> msg => match msg {
                    // Nobody will see it, but the shell must be able to finish.
                    Ok(_) if closing.is_some() => {}
                    Ok(buf) => self.data(buf),
                    Err(_) => data_open = false,
                },
                recv(timer) -> _ => {}
            }
            // Handle what else is ready before drawing, but not without end.
            for _ in 0..MAX_COMMANDS {
                let Ok(command) = commands.try_recv() else { break };
                self.command(command, &mut exit);
            }
            if closing.is_none() && self.shared.closed.load(Ordering::Acquire) {
                closing = Some(Instant::now());
            }
            if let Some(at) = closing {
                if exit.is_none() && at.elapsed() < HANGUP_TIMEOUT {
                    continue;
                }
                if exit.is_none()
                    && let Some(pid) = self.shell
                {
                    aether_pty::kill_now(pid);
                }
                return None;
            }
            for _ in 0..READ_BUFFERS {
                let Ok(buf) = data.try_recv() else { break };
                self.data(buf);
            }
            if self.terminal.sync_since().is_some_and(|at| at.elapsed() >= SYNC_TIMEOUT) {
                self.terminal.end_sync();
            }
            // A program may open updates back to back. Show something anyway.
            let unseen = self.unseen_since.is_some_and(|at| at.elapsed() >= SYNC_TIMEOUT);
            if self.terminal.sync_since().is_none() || unseen {
                self.unseen_since = None;
                self.publish();
            } else {
                self.unseen_since.get_or_insert_with(Instant::now);
            }
            if let Some((code, at)) = exit
                && (!data_open || at.elapsed() >= DRAIN_TIMEOUT)
            {
                // Nothing will draw after this, so do not wait for the window
                // to collect the previous frame or for an update to end.
                self.terminal.end_sync();
                self.draw_into_mailbox(true);
                return Some(code);
            }
        }
    }

    fn command(&mut self, command: Command, exit: &mut Option<(Option<u32>, Instant)>) {
        match command {
            Command::Run(task) => task(&mut self.terminal),
            Command::Foreground(reply) => reply(self.foreground()),
            Command::Wake => {
                let requested = lock(&self.shared.size).take();
                if let Some(size) = requested
                    && self.terminal.resize(size.cols, size.rows, size.cell_px).is_ok()
                {
                    self.size = size;
                    self.resizer.resize(size.pty());
                }
            }
            Command::ChildExited(code) => *exit = Some((code, Instant::now())),
        }
        self.flush();
    }

    fn foreground(&self) -> Option<String> {
        // Another process has the terminal. Windows cannot tell.
        if let (Some(now), Some(shell)) = (self.resizer.foreground(), self.shell)
            && now != shell
        {
            return Some(aether_pty::process_name(now).unwrap_or("a program".into()));
        }
        // The shell is still starting the command, or runs it by itself, like
        // a loop. Only known with shell integration.
        let command = self.terminal.running_command()?;
        let first = command.split_whitespace().next().unwrap_or("a command");
        Some(first.chars().take(60).collect())
    }

    fn data(&mut self, buf: Vec<u8>) {
        self.terminal.advance(&buf);
        let _ = self.spare.try_send(buf);
        self.flush();
    }

    /// Passes on replies and events produced by the last step.
    fn flush(&mut self) {
        let replies = self.terminal.take_replies();
        if !replies.is_empty() {
            // If the shell is not reading, replies are dropped rather than piled
            // up. Only the clipboard, which the user agreed to, is bigger.
            let Limits { max_reply_bytes: small, max_input_bytes: big, .. } = self.limits;
            let limit = if replies.len() > small { big } else { small };
            let _ = self.shared.input.push(&replies, limit);
        }
        let new = self.terminal.take_events();
        if new.is_empty() {
            return;
        }
        let mut events = lock(&self.shared.events);
        for event in new {
            // Only the latest of these matters.
            if matches!(event, Event::Title(_) | Event::Cwd(_) | Event::Bell)
                || matches!(event, Event::ClipboardWrite { .. } | Event::ClipboardRead { .. })
            {
                let kind = std::mem::discriminant(&event);
                events.list.retain(|e| std::mem::discriminant(e) != kind);
            }
            if events.list.len() >= MAX_EVENTS {
                events.list.remove(0);
            }
            events.list.push(event);
        }
        let tell = !std::mem::replace(&mut events.told, true);
        drop(events);
        if tell {
            (self.notify)(SessionEvent::Terminal);
        }
    }

    fn publish(&mut self) {
        self.draw_into_mailbox(false);
    }

    /// Draws the current state for the window. If it has not collected the last
    /// frame, the engine normally waits; with `last` it merges into that frame.
    fn draw_into_mailbox(&mut self, last: bool) {
        let mut mailbox = lock(&self.shared.mailbox);
        mailbox.ended |= last;
        if mailbox.hidden && !last {
            return;
        }
        if mailbox.fresh && !last {
            mailbox.waiting = true;
            return;
        }
        if self.terminal.draw(&mut mailbox.frame) {
            mailbox.fresh = true;
            drop(mailbox);
            (self.notify)(SessionEvent::Frame);
        }
    }
}
