//! When the library won't open (a damaged file, say), the app still starts,
//! on a screen that says so (LibraryProblem.svelte) instead of the rest: none
//! of the app's state or background work is set up, so these commands need
//! none of it. Trying again restarts the app (from the page); starting a new
//! library sets the old one aside, its videos and clips with it, never
//! deleting it.
//!
//! So too when what's wrong isn't the library's file: a folder of the app's
//! can't be had (its data folder, or one in it, is a link to a drive that's
//! away, say), or it can't start what it runs on. The screen names what it
//! was, and offers only to try again: another library would start no better.
//!
//! A library marked for a newer version (crates/core `newer`) starts the app
//! the same way, on a screen that says so (NewerLibrary.svelte), before
//! anything opens it. Nothing there opens or changes it.

use std::path::PathBuf;

use serde::Serialize;
use tauri::State;
use vodscribe_core::newer::Refused;

use crate::AppHandle;

/// Why the app isn't running on its library, if it isn't, and where that is:
/// set as the app starts, and not changed after.
pub(crate) struct Problem {
    error: Option<String>,
    /// It's marked for a newer version, and wasn't opened.
    refused: Option<Refused>,
    db: PathBuf,
    /// The library's layout, when it's what didn't open: what's set aside.
    paths: Option<vodscribe_core::Paths>,
    /// The app's folders couldn't be had (`Paths::ensure`).
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    no_folders: bool,
}

impl Problem {
    pub(crate) fn none(db: PathBuf) -> Problem {
        Problem { error: None, refused: None, db, paths: None, no_folders: false }
    }

    pub(crate) fn new(error: String, paths: vodscribe_core::Paths) -> Problem {
        let db = paths.db();
        Problem { error: Some(error), paths: Some(paths), ..Problem::none(db) }
    }

    pub(crate) fn refused(refused: Refused, db: PathBuf) -> Problem {
        Problem { refused: Some(refused), ..Problem::none(db) }
    }

    /// The library, at `db`, opened, but the app can't run on it: `error`.
    pub(crate) fn cannot_run(error: String, db: PathBuf) -> Problem {
        Problem { error: Some(error), ..Problem::none(db) }
    }

    /// The app's folders can't be had: `error`.
    pub(crate) fn no_folders(error: String, db: PathBuf) -> Problem {
        Problem { no_folders: true, ..Problem::cannot_run(error, db) }
    }
}

/// What the recovery screen says (`library_problem`).
#[derive(Serialize)]
pub(crate) struct LibraryProblem {
    error: String,
    /// Whether the library's file is what's wrong, so that setting it aside
    /// lets the app start.
    aside: bool,
}

/// Why the app isn't running on its library since it started; none if it is.
#[tauri::command]
pub(crate) fn library_problem(problem: State<'_, Problem>) -> Option<LibraryProblem> {
    let error = problem.error.clone()?;
    Some(LibraryProblem { error, aside: problem.paths.is_some() })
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
    let (Some(_), Some(paths)) = (&problem.error, &problem.paths) else {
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
pub(crate) fn show_library(app: AppHandle, problem: State<'_, Problem>) -> crate::CmdResult<()> {
    let shown =
        if problem.db.is_file() { problem.db.clone() } else { problem.db.parent().unwrap_or(&problem.db).into() };
    crate::system::reveal(&app, &shown)
}

#[cfg(test)]
mod tests;
