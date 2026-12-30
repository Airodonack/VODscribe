//! What the player says on the app's stderr, its ffmpegs' words among it,
//! written by a thread of its own. A file there on a busy disk takes it seconds
//! later, a full pipe that nobody reads never, and whoever wrote there itself
//! waited as long: an ffmpeg in its decoder, and the frame a seek asked for
//! with it, or a paint, and the window with that.

use std::collections::VecDeque;
use std::io::Write;
use std::sync::{Condvar, Mutex, Once};

/// How many messages wait to be written, at most.
const WAITING: usize = 256;

/// The messages not written yet, in the order they were said.
struct Unsaid {
    waiting: VecDeque<Vec<u8>>,
    /// How many were left out after the last of them, `WAITING` being there.
    left_out: usize,
}

impl Unsaid {
    const fn new() -> Unsaid {
        Unsaid { waiting: VecDeque::new(), left_out: 0 }
    }

    fn add(&mut self, said: Vec<u8>) {
        if self.waiting.len() >= WAITING {
            self.left_out += 1;
            return;
        }
        let left_out = self.told_left_out();
        self.waiting.extend(left_out);
        self.waiting.push_back(said);
    }

    /// The next to write, if there's one.
    fn next(&mut self) -> Option<Vec<u8>> {
        self.waiting.pop_front().or_else(|| self.told_left_out())
    }

    /// The message that some were left out, if they were, in their place.
    fn told_left_out(&mut self) -> Option<Vec<u8>> {
        match std::mem::take(&mut self.left_out) {
            0 => None,
            1 => Some("1 more message wasn't written\n".into()),
            n => Some(format!("{n} more messages weren't written\n").into()),
        }
    }
}

static UNSAID: Mutex<Unsaid> = Mutex::new(Unsaid::new());
static MORE: Condvar = Condvar::new();

/// Writes `said` on the app's stderr, as lines of its own. Nothing waits for it
/// to be written. Once `WAITING` messages wait, the next are left out, and how
/// many is written in their place.
pub(crate) fn say(said: impl Into<Vec<u8>>) {
    static WRITER: Once = Once::new();
    let mut said = said.into();
    if said.is_empty() {
        return;
    }
    if !said.ends_with(b"\n") {
        said.push(b'\n');
    }
    // Without the thread nothing is written, and the player plays on.
    WRITER.call_once(|| drop(std::thread::Builder::new().name("say".into()).spawn(write)));
    UNSAID.lock().unwrap().add(said);
    MORE.notify_one();
}

/// The thread that writes them.
fn write() {
    let mut unsaid = UNSAID.lock().unwrap();
    loop {
        let Some(said) = unsaid.next() else {
            unsaid = MORE.wait(unsaid).unwrap();
            continue;
        };
        drop(unsaid);
        let _ = std::io::stderr().write_all(&said);
        unsaid = UNSAID.lock().unwrap();
    }
}

#[cfg(test)]
mod tests;
