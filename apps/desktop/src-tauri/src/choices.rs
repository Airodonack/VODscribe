//! The page's small choices (crates/core `choices`), read once as the app
//! starts. One counts as soon as it's made, in memory, and is written beside
//! that: on a busy disk a write takes seconds, which only a quit waits for
//! (`Kept::finish`). Apart from the library's state, so they're there on the
//! recovery screen too.

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Instant;

use anyhow::Result;
use tauri::State;
use vodscribe_core::choices::{self, Choices};

use crate::{CmdResult, err};

pub(crate) struct Kept(Arc<Inner>);

struct Inner {
    path: PathBuf,
    /// Held only for a moment, never while they're written.
    now: Mutex<Now>,
    /// Told once a thread is done writing them.
    written: Condvar,
}

/// The choices as they are now, and how the file is behind them.
#[derive(Default)]
struct Now {
    /// None while they can't be read (core choices.rs `load`): tried again at
    /// each use, and nothing is written over them till then.
    choices: Option<Choices>,
    /// They've changed since they were last given to be written, or that
    /// failed.
    unwritten: bool,
    /// A thread is writing them (`Inner::write`).
    writing: bool,
}

impl Now {
    /// The choices, read now if they couldn't be before.
    fn read(&mut self, path: &std::path::Path) -> Result<&mut Choices> {
        Ok(match &mut self.choices {
            Some(read) => read,
            unread => unread.insert(choices::load(path)?),
        })
    }
}

impl Kept {
    pub(crate) fn load(path: PathBuf) -> Self {
        let kept = Self(Arc::new(Inner { path, now: Mutex::default(), written: Condvar::new() }));
        // (A failure is said when the page asks for them.)
        let _ = kept.all();
        kept
    }

    /// Every choice, as last made.
    fn all(&self) -> Result<Choices> {
        self.0.now().read(&self.0.path).cloned()
    }

    fn keep(&self, key: &str, value: &str) -> Result<()> {
        let mut now = self.0.now();
        now.unwritten |= choices::keep(now.read(&self.0.path)?, key, value)?;
        self.begin(&mut now);
        Ok(())
    }

    /// Has them written, on a thread of its own, if the file is behind and none
    /// is at it: one at a time, so an older state never lands over a newer.
    fn begin(&self, now: &mut Now) {
        if now.unwritten && !now.writing {
            now.writing = true;
            let kept = self.0.clone();
            std::thread::spawn(move || kept.write());
        }
    }

    /// As the app quits: waits for the choices made to be in their file, till
    /// `until` at the latest. Those a write failed for are tried once more.
    pub(crate) fn finish(&self, until: Instant) {
        let mut now = self.0.now();
        self.begin(&mut now);
        let left = until.saturating_duration_since(Instant::now());
        drop(self.0.written.wait_timeout_while(now, left, |now| now.writing));
    }
}

impl Inner {
    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap()
    }

    /// Writes the choices as they are, and again while they've changed
    /// meanwhile.
    fn write(&self) {
        let mut now = self.now();
        while now.unwritten
            && let Some(choices) = now.choices.clone()
        {
            now.unwritten = false;
            drop(now);
            let written = choices::write(&self.path, &choices);
            now = self.now();
            if let Err(e) = written {
                eprintln!("{}: the choices couldn't be written: {e:#}", self.path.display());
                // Tried again now if there's been another choice since, else
                // at the next one, or as the app quits (`Kept::finish`).
                if !std::mem::replace(&mut now.unwritten, true) {
                    break;
                }
            }
        }
        now.writing = false;
        self.written.notify_all();
    }
}

/// Every choice kept, for the page to read before it shows (stored.ts); none
/// if they can't be read just now.
#[tauri::command]
pub(crate) fn kept_choices(kept: State<'_, Kept>) -> Choices {
    kept.all().unwrap_or_else(|e| {
        eprintln!("{}: starting without the choices in it: {e:#}", kept.0.path.display());
        Choices::new()
    })
}

/// Keeps `value` under `key`: it counts from now, and is written beside
/// (`Kept::begin`). Not async, so each counts in the order the page sent
/// them, and before a page loaded, or a quit asked for, after it.
#[tauri::command]
pub(crate) fn keep_choice(kept: State<'_, Kept>, key: String, value: String) -> CmdResult<()> {
    kept.keep(&key, &value).map_err(err)
}

#[cfg(test)]
mod tests;
