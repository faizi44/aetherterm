use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use std::fs::File;
use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::os::fd::{AsFd, BorrowedFd, RawFd};
use std::sync::Arc;
use std::time::Duration;

/// Our side of the PTY. Unlike the library's own reader and writer it can be
/// stopped from outside, and dropping it sends nothing: the library types
/// Enter and Ctrl-D into whatever program is waiting for an answer.
struct Master {
    file: File,
    stop: Arc<PipeReader>,
}

/// Dropping this ends the reader and the writer, even while they wait.
pub struct Stopper {
    _pipe: PipeWriter,
}

pub struct Reader(Master);

pub struct Writer(Master);

pub fn split(master: RawFd) -> io::Result<(Reader, Writer, Stopper)> {
    // SAFETY: the caller still owns the PTY that `master` belongs to, so the
    // descriptor is open while it is being duplicated here.
    #[allow(unsafe_code)]
    let master = unsafe { BorrowedFd::borrow_raw(master) };
    let (reader, writer) = (master.try_clone_to_owned()?, master.try_clone_to_owned()?);
    // All copies share this flag. Both sides wait in `ready` instead.
    fcntl_setfl(&reader, fcntl_getfl(&reader)? | OFlags::NONBLOCK)?;
    let (stop, pipe) = io::pipe()?;
    let stop = Arc::new(stop);
    Ok((
        Reader(Master { file: reader.into(), stop: stop.clone() }),
        Writer(Master { file: writer.into(), stop }),
        Stopper { _pipe: pipe },
    ))
}

impl Master {
    /// Waits for the PTY. Returns `false` once the session has been stopped.
    fn ready(&self, what: PollFlags) -> io::Result<bool> {
        loop {
            let mut fds = [
                PollFd::from_borrowed_fd(self.file.as_fd(), what),
                PollFd::from_borrowed_fd(self.stop.as_fd(), PollFlags::IN),
            ];
            match poll(&mut fds, None) {
                Err(rustix::io::Errno::INTR) => continue,
                result => result?,
            };
            if !fds[1].revents().is_empty() {
                return Ok(false);
            }
            if !fds[0].revents().is_empty() {
                return Ok(true);
            }
        }
    }
}

fn would_block(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted)
}

impl Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.0.ready(PollFlags::IN)? {
            match self.0.file.read(buf) {
                Err(e) if would_block(&e) => std::thread::sleep(Duration::from_millis(1)),
                // How a PTY says that the last program has closed it.
                Err(e) if e.raw_os_error() == Some(rustix::io::Errno::IO.raw_os_error()) => {
                    return Ok(0);
                }
                result => return result,
            }
        }
        Ok(0)
    }
}

impl Write for Writer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        while self.0.ready(PollFlags::OUT)? {
            match self.0.file.write(buf) {
                Err(e) if would_block(&e) => std::thread::sleep(Duration::from_millis(1)),
                result => return result,
            }
        }
        Err(io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Ends a shell that has ignored the request to hang up.
pub fn kill(pid: u32) {
    if let Some(pid) = i32::try_from(pid).ok().and_then(rustix::process::Pid::from_raw) {
        // Fails if it is gone, or belongs to another user after `exec sudo`.
        let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
    }
}
