//! Background work that must never block the window: one thread for quick
//! file and repository jobs, and one per AI request.

use crate::app::{WinEvent, WinProxy};
use aether_layout::PaneId;
use std::path::PathBuf;
use std::sync::mpsc::{Sender, channel};

pub enum Job {
    Complete {
        pane: PaneId,
        line: String,
        cwd: PathBuf,
    },
    #[cfg(feature = "git")]
    Git {
        pane: PaneId,
        dir: PathBuf,
    },
    #[cfg(feature = "preview")]
    Preview {
        path: PathBuf,
        limits: aether_core::Limits,
    },
}

/// Starts its thread on first use.
#[derive(Default)]
pub struct Workers {
    jobs: Option<Sender<(Job, WinProxy)>>,
}

impl Workers {
    pub fn send(&mut self, job: Job, proxy: WinProxy) {
        let jobs = self.jobs.get_or_insert_with(|| {
            let (tx, rx) = channel::<(Job, WinProxy)>();
            let spawned = std::thread::Builder::new().name("worker".into()).spawn(move || {
                let mut queue = Vec::new();
                while let Ok(job) = rx.recv() {
                    queue.push(job);
                    queue.extend(rx.try_iter());
                    drop_outdated(&mut queue);
                    queue.drain(..).for_each(|(job, proxy)| run(job, &proxy));
                }
            });
            if let Err(e) = spawned {
                eprintln!("aetherterm: could not start a worker thread: {e}");
            }
            tx
        });
        // Fails only if the thread is gone; the job is then simply not done.
        let _ = jobs.send((job, proxy));
    }
}

/// Keeps only the newest repository job of each pane.
fn drop_outdated(queue: &mut Vec<(Job, WinProxy)>) {
    #[cfg(feature = "git")]
    {
        let mut seen = std::collections::HashSet::new();
        queue.reverse();
        queue.retain(|(job, _)| match job {
            Job::Git { pane, .. } => seen.insert(*pane),
            _ => true,
        });
        queue.reverse();
    }
    let _ = queue;
}

fn run(job: Job, proxy: &WinProxy) {
    match job {
        Job::Complete { pane, line, cwd } => {
            let items = crate::complete::suggest(&line, &cwd);
            proxy.send(WinEvent::Completions { pane, items });
        }
        #[cfg(feature = "git")]
        Job::Git { pane, dir } => {
            let status = aether_git::inspect(&dir, std::time::Duration::from_secs(5));
            proxy.send(WinEvent::Git { pane, dir, status });
        }
        #[cfg(feature = "preview")]
        Job::Preview { path, limits } => {
            let mut helper = aether_preview::ImageHelper::new();
            let result = aether_preview::load(&path, &limits, &mut helper);
            proxy.send(WinEvent::Preview(result));
        }
    }
}

#[cfg(feature = "ai")]
pub fn ask_ai(client: aether_ai::Client, prompt: aether_ai::Prompt, request: u64, proxy: WinProxy) {
    let spawned = std::thread::Builder::new().name("ai".into()).spawn(move || {
        proxy.send(WinEvent::Ai { request, answer: client.ask(&prompt) });
    });
    if let Err(e) = spawned {
        eprintln!("aetherterm: could not start a thread: {e}");
    }
}
