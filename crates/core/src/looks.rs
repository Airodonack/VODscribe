//! Looks at the user's files where everything else waits for the look: with
//! the library held, as while an edit's footage is found. A drive that
//! doesn't answer (a network share still mounted whose server is gone) can
//! keep a look waiting for tens of seconds, or for good. Here it's waited for
//! only so long (`PATIENCE`), and then taken for away, as one unplugged is.
//!
//! A file being added is looked at so too (`answers`), as those added after it
//! wait for it, but for longer (`PATIENCE_ADDING`). A look with nothing waiting
//! for it asks the system itself (`local::source`, the storyboards' queue).

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

/// How long a look is waited for: a disk that sleeps takes some seconds to wake.
const PATIENCE: Duration = Duration::from_secs(10);
/// The same while another folder doesn't answer (`SILENT`): likely one on the
/// same drive, and an edit can have videos from many of its folders.
const PATIENCE_THEN: Duration = Duration::from_secs(2);
/// How long a file being added is waited for, whatever else doesn't answer:
/// nothing is held meanwhile, Cancel ends it, and a network drive's disks can
/// take half a minute to wake.
const PATIENCE_ADDING: Duration = Duration::from_secs(60);
/// How long a drive found away, once it did answer, isn't asked again: a
/// share on Windows says so after half a minute, each time.
const AWAY_FOR: Duration = Duration::from_secs(60);

/// What a look at a path found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    /// A file.
    File,
    /// Nothing, in a folder that's there: deleted or moved.
    Gone,
    /// Its folder isn't there, or doesn't answer: a drive unplugged, say.
    Away,
}

/// A thread that looks at what it's asked to: a drive that doesn't answer
/// holds it, and not who asks.
struct Looker {
    ask: Sender<PathBuf>,
    /// What each look finds; before it, None if the path is a link.
    answers: Receiver<Option<Seen>>,
}

/// The lookers with nothing to look at.
static IDLE: Mutex<Vec<Looker>> = Mutex::new(Vec::new());
/// The folder of each look given up on, till it's answered after all: not
/// waited for again meanwhile. Of a link the path alone: where it leads
/// doesn't answer, and its folder does.
static SILENT: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// What's at `path`.
pub fn at(path: &Path) -> Seen {
    let patience = if SILENT.lock().unwrap().is_empty() { PATIENCE } else { PATIENCE_THEN };
    look_within(path, patience, &AtomicBool::new(false)).unwrap_or(Seen::Away)
}

/// Whether the drive `path` is on answers within `PATIENCE_ADDING`, and before
/// `cancel` is set: one that doesn't would hold whoever goes on to open the file.
pub fn answers(path: &Path, cancel: &AtomicBool) -> bool {
    look_within(path, PATIENCE_ADDING, cancel).is_some()
}

/// What's at `path`. None if it's known not to answer (`SILENT`), doesn't
/// within `patience`, or hasn't once `cancel` is set.
fn look_within(path: &Path, patience: Duration, cancel: &AtomicBool) -> Option<Seen> {
    /// How often it's asked whether it's canceled.
    const POLL: Duration = Duration::from_millis(50);
    let mut unanswered = folder(path);
    if SILENT.lock().unwrap().iter().any(|p| p == unanswered || p == path) {
        return None;
    }
    #[cfg(any(test, feature = "testkit"))]
    let patience = crate::testkit::tools::patience(path, patience);
    let idle = IDLE.lock().unwrap().pop();
    let Some(looker) = idle.or_else(Looker::start) else { return Some(look(path)) };
    let _ = looker.ask.send(path.to_path_buf());
    // Counted in waits, not by the clock, which on Windows goes on while the
    // computer sleeps.
    let mut left = patience;
    while !left.is_zero() {
        let wait = POLL.min(left);
        match looker.answers.recv_timeout(wait) {
            Ok(Some(seen)) => {
                IDLE.lock().unwrap().push(looker);
                return Some(seen);
            }
            Ok(None) => unanswered = path,
            Err(_) => left -= wait,
        }
        // It may yet answer: only what was waited for to the end is silent.
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
    }
    // Before the looker is let go of, whose thread takes it out again.
    SILENT.lock().unwrap().push(unanswered.to_path_buf());
    None
}

impl Looker {
    /// None if the system has no thread to give.
    fn start() -> Option<Self> {
        let (ask, asked) = mpsc::channel::<PathBuf>();
        let (answer, answers) = mpsc::channel();
        let run = move || {
            let mut last = None;
            for path in asked {
                let link = path.is_symlink();
                if link {
                    let _ = answer.send(None);
                }
                let seen = look(&path);
                let _ = answer.send(Some(seen));
                last = Some((if link { path } else { folder(&path).to_path_buf() }, seen));
            }
            // Let go of: its last look was given up on, and is answered now.
            let Some((unanswered, seen)) = last else { return };
            if seen == Seen::Away {
                std::thread::sleep(AWAY_FOR);
            }
            let mut silent = SILENT.lock().unwrap();
            if let Some(at) = silent.iter().position(|p| *p == unanswered) {
                silent.swap_remove(at);
            }
        };
        std::thread::Builder::new().name("looks".into()).spawn(run).ok()?;
        Some(Self { ask, answers })
    }
}

/// The folder `path` is in.
fn folder(path: &Path) -> &Path {
    path.parent().unwrap_or(path)
}

/// The look itself, which waits for as long as the system does.
fn look(path: &Path) -> Seen {
    // (A test holds it here, as a drive that doesn't answer would.)
    #[cfg(any(test, feature = "testkit"))]
    crate::testkit::tools::held_at(crate::testkit::tools::At::Look, path);
    if path.is_file() {
        Seen::File
    } else if !path.exists() && folder(path).is_dir() {
        Seen::Gone
    } else {
        Seen::Away
    }
}

#[cfg(test)]
mod tests;
