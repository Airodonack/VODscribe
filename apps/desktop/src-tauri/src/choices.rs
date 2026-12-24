//! The page's small choices (crates/core `choices`), read once as the app
//! starts and written as each changes. Apart from the library's state, so
//! they're there on the recovery screen too.

use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::Result;
use tauri::State;
use vodscribe_core::choices::{self, Choices};

use crate::{CmdResult, err};

pub(crate) struct Kept {
    path: PathBuf,
    /// None while they can't be read (core choices.rs `load`): tried again at
    /// each use, and nothing is written over them till then.
    choices: Mutex<Option<Choices>>,
}

impl Kept {
    pub(crate) fn load(path: PathBuf) -> Self {
        let kept = Self { path, choices: Mutex::default() };
        // (A failure is said when the page asks for them.)
        let _ = kept.with(|_| Ok(()));
        kept
    }

    /// Does `f` with the choices, read now if they couldn't be before.
    fn with<T>(&self, f: impl FnOnce(&mut Choices) -> Result<T>) -> Result<T> {
        let mut choices = self.choices.lock().unwrap();
        f(match &mut *choices {
            Some(read) => read,
            unread => unread.insert(choices::load(&self.path)?),
        })
    }
}

/// Every choice kept, for the page to read before it shows (stored.ts); none
/// if they can't be read just now.
#[tauri::command]
pub(crate) fn kept_choices(kept: State<'_, Kept>) -> Choices {
    kept.with(|choices| Ok(choices.clone())).unwrap_or_else(|e| {
        eprintln!("{}: starting without the choices in it: {e:#}", kept.path.display());
        Choices::new()
    })
}

/// Keeps `value` under `key`, written at once. The page sends one at a time,
/// in order, so the last sent is the one kept.
#[tauri::command]
pub(crate) async fn keep_choice(kept: State<'_, Kept>, key: String, value: String) -> CmdResult<()> {
    kept.with(|choices| choices::keep(&kept.path, choices, &key, &value)).map_err(err)
}

#[cfg(test)]
mod tests;
