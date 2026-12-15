#![allow(dead_code, clippy::unwrap_used, clippy::panic)]
use aether_core::{Frame, Limits, Palette};
use aether_pty::ShellSpec;
use aether_security::Policy;
use aether_session::{Session, SessionEvent};
use aether_vt::{Event, TerminalOptions};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

#[derive(Debug, PartialEq)]
pub enum Seen {
    Terminal(Event),
    Exited(Option<u32>),
    Crashed,
}

/// A session with a collected frame and the events seen so far.
pub struct Rig {
    pub session: Session,
    pub events: Receiver<SessionEvent>,
    pub seen: Vec<Seen>,
    pub frame: Frame,
}

pub fn host() -> String {
    let out = std::process::Command::new("hostname").output().unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

pub fn start(program: &str, args: &[&str], cwd: &Path, integration: Option<&Path>) -> Rig {
    let args = args.iter().map(Into::into).collect();
    let mut spec = ShellSpec::new(Some(program.into()), args, Some(cwd.into()), integration);
    // Keep the developer's own startup files out of the test.
    spec.env.push(("HOME".into(), cwd.into()));
    // Programs such as `screen` look the real home directory up themselves, and
    // a shell inside them would add to the developer's own history.
    spec.env.push(("HISTFILE".into(), "/dev/null".into()));
    spec.env.retain(|(n, _)| n != "AETHER_ZDOTDIR");
    let options = TerminalOptions {
        cols: 80,
        rows: 24,
        limits: Limits::default(),
        policy: Policy::default(),
        palette: Palette::default(),
        cursor_shape: Default::default(),
        cursor_blink: false,
        local_host: host(),
        decoder: Box::new(|_, _| None),
    };
    let (tx, events) = channel();
    let notify = Arc::new(move |e| {
        let _ = tx.send(e);
    });
    let session = Session::spawn(&spec, options, (8, 16), notify).unwrap();
    Rig { session, events, seen: Vec::new(), frame: Frame::default() }
}

impl Rig {
    pub fn wait(&mut self, what: &str, mut done: impl FnMut(&Frame, &[Seen]) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            self.session.collect(&mut self.frame);
            if done(&self.frame, &self.seen) {
                return;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            match self.events.recv_timeout(left) {
                Ok(SessionEvent::Frame) => {}
                Ok(SessionEvent::Terminal) => {
                    self.seen.extend(self.session.take_events().into_iter().map(Seen::Terminal));
                }
                Ok(SessionEvent::Exited(code)) => self.seen.push(Seen::Exited(code)),
                Ok(SessionEvent::Crashed) => self.seen.push(Seen::Crashed),
                Err(_) => {
                    panic!("no {what}; events {:?}; screen:\n{}", self.seen, self.frame.text())
                }
            }
        }
    }

    pub fn type_text(&self, text: &str) {
        self.session.write(text.as_bytes()).unwrap();
    }
}
