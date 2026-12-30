//! When the library won't open (a damaged file, say), the app still starts,
//! on a screen that says so (LibraryProblem.svelte) instead of the rest: none
//! of the app's state or background work is set up, so these commands need
//! none of it. Trying again restarts the app (from the page); starting a new
//! library sets the old one aside, its videos and clips with it, never
//! deleting it.
//!
//! So too for all else that keeps the app from running on its library: the
//! disk is full, another program is using the file, a folder of the app's is
//! on a drive that's away, or what it runs on can't be started. The screen
//! says which (`Wrong`) and what to do, and offers only to try again: the
//! library is well, and a new one would start no better. Only when no window
//! can be made to say it in does a message of the system's say it (lib.rs
//! `or_say_why`).
//!
//! A library marked for a newer version (crates/core `newer`) starts the app
//! the same way, on a screen that says so (NewerLibrary.svelte), before
//! anything opens it. Nothing there opens or changes it.

use std::path::PathBuf;

use serde::Serialize;
use tauri::State;
use vodscribe_core::Paths;
use vodscribe_core::db::{Wrong, whats_wrong};
use vodscribe_core::newer::Refused;

use crate::AppHandle;

/// Why the app isn't running on its library, if it isn't, and where that is:
/// set as the app starts, and not changed after.
pub(crate) struct Problem {
    why: Option<LibraryProblem>,
    /// It's marked for a newer version, and wasn't opened.
    refused: Option<Refused>,
    db: PathBuf,
    /// The library's layout, when its file is what's wrong: what's set aside.
    aside: Option<Paths>,
    /// The app's folders couldn't be had (`Paths::ensure`).
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    no_folders: bool,
}

/// What the recovery screen says (`library_problem`).
#[derive(Serialize, Clone)]
pub(crate) struct LibraryProblem {
    error: String,
    wrong: Wrong,
}

impl Problem {
    /// None: the app runs on its library.
    pub(crate) fn none(db: PathBuf) -> Problem {
        Problem { why: None, refused: None, db, aside: None, no_folders: false }
    }

    /// The library `paths` lays out won't open: `e`.
    pub(crate) fn new(e: &anyhow::Error, paths: &Paths) -> Problem {
        let wrong = whats_wrong(e, paths);
        let aside = (wrong == Wrong::Library).then(|| paths.clone());
        Problem { why: Some(LibraryProblem { error: format!("{e:#}"), wrong }), aside, ..Problem::none(paths.db()) }
    }

    pub(crate) fn refused(refused: Refused, db: PathBuf) -> Problem {
        Problem { refused: Some(refused), ..Problem::none(db) }
    }

    /// The library `paths` lays out opened, but the app can't run on it: `e`.
    pub(crate) fn cannot_run(e: &anyhow::Error, paths: &Paths) -> Problem {
        let wrong = match whats_wrong(e, paths) {
            Wrong::Library => Wrong::Other,
            wrong => wrong,
        };
        Problem { why: Some(LibraryProblem { error: format!("{e:#}"), wrong }), ..Problem::none(paths.db()) }
    }

    /// The folders of `paths` can't be had: `e`.
    pub(crate) fn no_folders(e: &anyhow::Error, paths: &Paths) -> Problem {
        Problem { no_folders: true, ..Problem::cannot_run(e, paths) }
    }
}

/// Why the app isn't running on its library since it started; none if it is.
#[tauri::command]
pub(crate) fn library_problem(problem: State<'_, Problem>) -> Option<LibraryProblem> {
    problem.why.clone()
}

/// Where the web view keeps its files when it can't in the app's own folder,
/// as that can't be had: the user's folder for what may go. None when it can.
#[cfg(not(target_os = "macos"))]
pub(crate) fn web_folder(app: &AppHandle) -> Option<PathBuf> {
    use tauri::Manager;
    if !app.state::<Problem>().no_folders {
        return None;
    }
    // (On Windows the caches' folder is the one the app's own is in.)
    let folder = if cfg!(windows) { app.path().temp_dir() } else { app.path().cache_dir() };
    Some(folder.ok()?.join(&app.config().identifier))
}

/// Moves the library that won't open aside, with its videos and clips
/// (`db::set_aside`), so a new one is made when the app starts again;
/// returns the name of the folder it went to. When another app has one of
/// its files open (on Windows), nothing moves, and the error the page shows
/// names that file.
#[tauri::command]
pub(crate) fn set_library_aside(problem: State<'_, Problem>) -> crate::CmdResult<String> {
    let Some(paths) = &problem.aside else {
        return Err("There's nothing to set aside: the library isn't what's wrong.".into());
    };
    let aside = vodscribe_core::db::set_aside(paths).map_err(crate::err)?;
    Ok(aside.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
}

/// The library being marked for a newer version, if it is: it wasn't opened.
#[tauri::command]
pub(crate) fn newer_library(problem: State<'_, Problem>) -> Option<Refused> {
    problem.refused.clone()
}

/// Shows the library's file in the file manager.
#[tauri::command]
pub(crate) async fn show_library(app: AppHandle, problem: State<'_, Problem>) -> crate::CmdResult<()> {
    let shown =
        if problem.db.is_file() { problem.db.clone() } else { problem.db.parent().unwrap_or(&problem.db).into() };
    crate::system::reveal(&app, &shown)
}

#[cfg(test)]
mod tests;
