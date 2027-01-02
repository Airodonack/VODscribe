//! The library as the commands and the jobs share it: one connection that
//! writes, which they take in turn (`AppState::db`). It knows whether
//! something the user changed is still being saved, which a quit waits for
//! (quitting.rs): whoever takes it may be saving that (`Library::lock`), but
//! for the app's own work, taken up again at the next start (`own_work`), and
//! what only shows something (`Library::look`).

use std::cell::Cell;
use std::ops::{Deref, DerefMut};
use std::sync::{Condvar, LockResult, Mutex, MutexGuard, PoisonError, TryLockError, TryLockResult};
use std::time::{Duration, Instant};

use vodscribe_core::db::Db;

thread_local! {
    /// This thread does the app's own work (`own_work`).
    static OWN_WORK: Cell<bool> = const { Cell::new(false) };
}

/// This thread does the app's own work from now, and nothing the user changed:
/// a quit gives up what it's saving, for the next start to do again.
pub(crate) fn own_work() {
    OWN_WORK.set(true);
}

pub(crate) struct Library {
    db: Mutex<Db>,
    changes: Mutex<Changes>,
    /// One of `changes` is over.
    over: Condvar,
}

/// What the user changed that's being saved, or waits for its turn to be.
#[derive(Default)]
struct Changes {
    under_way: usize,
    /// One gave up since `Library::saves_from_now`: its disk didn't answer in
    /// time, or refused it (`Db::gave_up`).
    lost: bool,
}

/// How what the user changed is being saved (`Library::changes_saved`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Saved {
    Yes,
    NotYet,
    /// One gave up.
    No,
}

/// The library, held till this is dropped.
pub(crate) struct Held<'a> {
    /// (None only as it's dropped.)
    db: Option<MutexGuard<'a, Db>>,
    /// The library's, when it may be saving what the user changed.
    change: Option<&'a Library>,
}

impl Library {
    pub(crate) fn new(db: Db) -> Self {
        Self { db: Mutex::new(db), changes: Mutex::default(), over: Condvar::new() }
    }

    /// The library, once it's this one's turn: to change it. A quit meanwhile
    /// waits for it, unless it's for the app's own work (`own_work`).
    pub(crate) fn lock(&self) -> LockResult<Held<'_>> {
        let change = (!OWN_WORK.get()).then_some(self);
        if change.is_some() {
            self.changes().under_way += 1;
        }
        let (db, poisoned) = match self.db.lock() {
            Ok(db) => (db, false),
            Err(e) => (e.into_inner(), true),
        };
        // (What gave up before wasn't this one's.)
        db.gave_up();
        let held = Held { db: Some(db), change };
        if poisoned { Err(PoisonError::new(held)) } else { Ok(held) }
    }

    /// The same to show something, or note what was seen of a file: no quit
    /// waits for that.
    pub(crate) fn look(&self) -> Held<'_> {
        Held { db: Some(self.db.lock().unwrap()), change: None }
    }

    /// The library if nothing has it, as `look`.
    pub(crate) fn try_lock(&self) -> TryLockResult<Held<'_>> {
        match self.db.try_lock() {
            Ok(db) => Ok(Held { db: Some(db), change: None }),
            Err(TryLockError::Poisoned(e)) => {
                Err(PoisonError::new(Held { db: Some(e.into_inner()), change: None }).into())
            }
            Err(TryLockError::WouldBlock) => Err(TryLockError::WouldBlock),
        }
    }

    /// For the core's own work on it, which takes it as it goes, as `look`.
    pub(crate) fn shared(&self) -> &Mutex<Db> {
        &self.db
    }

    /// Whether something the user changed is being saved.
    pub(crate) fn is_saving(&self) -> bool {
        self.changes().under_way > 0
    }

    /// The same, for `changes_saved` to be asked of what's under way now: what
    /// gave up before has been said by what asked for it.
    pub(crate) fn saves_from_now(&self) -> bool {
        let mut changes = self.changes();
        changes.lost = false;
        changes.under_way > 0
    }

    /// How what the user changed is being saved, once it all is, or one gave
    /// up; `NotYet` if that's neither by `until`.
    pub(crate) fn changes_saved(&self, until: Instant) -> Saved {
        let left = until.saturating_duration_since(Instant::now());
        let waits = |changes: &mut Changes| changes.under_way > 0 && !changes.lost;
        let changes = self.over.wait_timeout_while(self.changes(), left, waits);
        let changes = changes.unwrap_or_else(|e| e.into_inner()).0;
        match changes.lost {
            true => Saved::No,
            false if changes.under_way > 0 => Saved::NotYet,
            false => Saved::Yes,
        }
    }

    /// The library for the app's end, which then writes no more to it: once
    /// all the user changed is saved, however long that takes, unless it's
    /// been `given_up`. The app's own work has it for no longer than
    /// `patience`, from when nothing the user changed is still being saved;
    /// what's left of that comes with it. None if it can't be had so.
    pub(crate) fn at_the_end(&self, given_up: bool, patience: Duration) -> Option<(Held<'_>, Duration)> {
        let mut until = Instant::now() + patience;
        let left = |until: Instant| until.saturating_duration_since(Instant::now());
        loop {
            // (Between two changes nothing has it for a moment.)
            if !given_up && self.is_saving() {
                // Its own work's time begins once the user's is saved.
                until = Instant::now() + patience;
            } else {
                match self.try_lock() {
                    Ok(db) => return Some((db, left(until))),
                    Err(TryLockError::Poisoned(e)) => return Some((e.into_inner(), left(until))),
                    Err(TryLockError::WouldBlock) => {}
                }
                if given_up || Instant::now() >= until {
                    return None;
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn changes(&self) -> MutexGuard<'_, Changes> {
        self.changes.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Deref for Held<'_> {
    type Target = Db;
    fn deref(&self) -> &Db {
        self.db.as_ref().expect("held till it's dropped")
    }
}

impl DerefMut for Held<'_> {
    fn deref_mut(&mut self) -> &mut Db {
        self.db.as_mut().expect("held till it's dropped")
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let Some(library) = self.change else { return };
        let lost = self.gave_up();
        // Let go of first: a quit that waited for this takes it next.
        self.db = None;
        let mut changes = library.changes();
        changes.under_way -= 1;
        changes.lost |= lost;
        drop(changes);
        library.over.notify_all();
    }
}

#[cfg(test)]
mod tests;
