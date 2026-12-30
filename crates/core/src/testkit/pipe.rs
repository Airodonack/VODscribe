//! The pipes between a fake program and the app (`tools`), in this process:
//! each holds 64 KB, as Linux's do. The system's own can hold less, and not
//! the same in every run: Linux gives a user who has a thousand of them, as
//! test runs side by side come to, new ones of 8 KB. A fake that's to write
//! more than that before the test reads on would then wait for good, and
//! what it writes goes over in so many small pieces that a busy computer
//! takes seconds over a few minutes of sound.

use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Result, Write};
use std::sync::{Arc, Condvar, Mutex};

/// How many bytes it holds that aren't read yet.
const HOLDS: usize = 1 << 16;

#[derive(Default)]
struct Pipe {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    unread: VecDeque<u8>,
    readers: usize,
    /// Its writer is gone: what's unread is the last of it.
    ended: bool,
}

/// Its read end. A clone is another of the same pipe: each byte goes to one
/// of them.
pub struct PipeReader(Arc<Pipe>);

/// Its write end.
pub struct PipeWriter(Arc<Pipe>);

/// A new pipe's ends.
pub(super) fn pipe() -> (PipeReader, PipeWriter) {
    let pipe = Arc::new(Pipe::default());
    pipe.state.lock().unwrap().readers = 1;
    (PipeReader(pipe.clone()), PipeWriter(pipe))
}

impl Read for PipeReader {
    /// Waits while there's nothing to read, till the write end is gone.
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        let nothing = |state: &mut State| state.unread.is_empty() && !state.ended;
        let mut state = self.0.changed.wait_while(self.0.state.lock().unwrap(), nothing).unwrap();
        let read = state.unread.read(buf);
        self.0.changed.notify_all();
        read
    }
}

impl Write for PipeWriter {
    /// Waits while it's full; fails once every read end is gone.
    fn write(&mut self, buf: &[u8]) -> Result<usize> {
        let full = |state: &mut State| state.unread.len() == HOLDS && state.readers > 0;
        let mut state = self.0.changed.wait_while(self.0.state.lock().unwrap(), full).unwrap();
        if state.readers == 0 {
            return Err(ErrorKind::BrokenPipe.into());
        }
        let n = buf.len().min(HOLDS - state.unread.len());
        state.unread.extend(&buf[..n]);
        self.0.changed.notify_all();
        Ok(n)
    }

    fn flush(&mut self) -> Result<()> {
        Ok(())
    }
}

impl Clone for PipeReader {
    fn clone(&self) -> Self {
        self.0.state.lock().unwrap().readers += 1;
        PipeReader(self.0.clone())
    }
}

impl Drop for PipeReader {
    fn drop(&mut self) {
        self.0.state.lock().unwrap().readers -= 1;
        self.0.changed.notify_all();
    }
}

impl Drop for PipeWriter {
    fn drop(&mut self) {
        self.0.state.lock().unwrap().ended = true;
        self.0.changed.notify_all();
    }
}
