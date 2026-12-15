use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

/// Returned when a push would exceed the byte limit. Nothing was queued.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueueFull;

#[derive(Default)]
struct State {
    bytes: VecDeque<u8>,
    closed: bool,
}

/// A byte-bounded queue with a blocking consumer.
///
/// Producers never block: a push either fits completely or is refused, so a
/// keystroke is never half-delivered and the UI thread never waits on a shell.
pub struct ByteQueue {
    state: Mutex<State>,
    ready: Condvar,
}

impl Default for ByteQueue {
    fn default() -> Self {
        Self { state: Mutex::new(State::default()), ready: Condvar::new() }
    }
}

impl ByteQueue {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queues all of `bytes` if the total stays within `limit`.
    pub fn push(&self, bytes: &[u8], limit: usize) -> Result<(), QueueFull> {
        let mut state = self.lock();
        if state.closed || state.bytes.len() + bytes.len() > limit {
            return Err(QueueFull);
        }
        state.bytes.extend(bytes);
        drop(state);
        self.ready.notify_one();
        Ok(())
    }

    /// Blocks until bytes arrive, then moves up to `max` of them into `out`.
    /// Returns `false` once the queue is closed and drained.
    pub fn pop_into(&self, out: &mut Vec<u8>, max: usize) -> bool {
        out.clear();
        let mut state = self.lock();
        while state.bytes.is_empty() {
            if state.closed {
                return false;
            }
            state = self.ready.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
        let n = state.bytes.len().min(max);
        out.extend(state.bytes.drain(..n));
        if state.bytes.is_empty() && state.bytes.capacity() > 64 << 10 {
            state.bytes = VecDeque::new();
        }
        true
    }

    pub fn close(&self) {
        self.lock().closed = true;
        self.ready.notify_all();
    }

    pub fn len(&self) -> usize {
        self.lock().bytes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_whole_push_when_full() {
        let q = ByteQueue::default();
        assert_eq!(q.push(b"abcd", 6), Ok(()));
        assert_eq!(q.push(b"efg", 6), Err(QueueFull));
        assert_eq!(q.len(), 4);
        let mut out = Vec::new();
        assert!(q.pop_into(&mut out, 3));
        assert_eq!(out, b"abc");
        q.close();
        assert!(q.pop_into(&mut out, 3));
        assert_eq!(out, b"d");
        assert!(!q.pop_into(&mut out, 3));
        assert_eq!(q.push(b"x", 6), Err(QueueFull));
    }
}
