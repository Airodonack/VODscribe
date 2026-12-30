//! "Delete all VODscribe data" (Settings, DeleteAll.svelte): what would go,
//! listed before it's confirmed; asking for it, which restarts the app; and
//! how it went, for the page to say after the restart (DeleteOutcome.svelte).
//! What goes and what stays, and what the app being killed on the way leaves,
//! is core erase.rs's.
//!
//! The app does it as it starts (`at_start`), not while it runs: the quit
//! before it stops every job as any quit does, and nothing of the library is
//! open. It starts again rather than staying closed, so it's done at once
//! and seen to be, and on the setup screen as when it was new.

use std::sync::Mutex;

use tauri::{Manager, State};
use vodscribe_core::Paths;
use vodscribe_core::db::Db;
use vodscribe_core::erase::{self, Listing, Outcome, Resumed};

use crate::{AppHandle, AppState, CmdResult, err};

/// What the page sends once the user has typed it (deleteAll.ts `WORD`):
/// nothing else asks for everything to be deleted.
const WORD: &str = "delete";

/// What this start did of a deleting, if one was asked, and what's still to
/// be said of it.
pub(crate) struct Erased(Mutex<Option<Resumed>>);

/// At start, before anything reads the app's folders: does what was asked
/// before the restart. The rest is `finish`'s, once the library is open, and
/// `clear_web`'s, once the window is there.
pub(crate) fn at_start(app: &AppHandle, paths: &Paths) {
    app.manage(Erased(Mutex::new(erase::resume(paths))));
}

/// Once this start's library is open.
pub(crate) fn finish(app: &AppHandle, paths: &Paths, db: &Db) {
    if let Some(resumed) = app.state::<Erased>().0.lock().unwrap().as_mut()
        && let Err(e) = resumed.finish(paths, db)
    {
        eprintln!("Deleting everything: the new library's ids: {e:#}");
    }
}

/// Once the window is there, before its page asks how it went: everything
/// was just deleted, so what the web view keeps of its own (the sites'
/// players' cookies, its cache) goes too, by `clear`. That it's been asked to
/// is all the web view says.
pub(crate) fn clear_web(app: &AppHandle, clear: impl FnOnce() -> tauri::Result<()>) {
    let (erased, state) = (app.state::<Erased>(), app.try_state::<AppState>());
    let mut erased = erased.0.lock().unwrap();
    let (Some(resumed), Some(state)) = (erased.as_mut().filter(|r| r.clears_web()), state) else { return };
    let cleared = clear().inspect_err(|e| eprintln!("The web view's data couldn't be deleted: {e}")).is_ok();
    resumed.web_cleared(&state.paths, cleared);
}

/// What "Delete all VODscribe data" would delete, and what would stay.
#[tauri::command]
pub(crate) async fn erase_listing(app: AppHandle) -> CmdResult<Listing> {
    let paths = app.state::<AppState>().paths.clone();
    // On a connection of its own: it looks at every file, and the views'
    // reads (`AppState::reads`) needn't wait for that.
    tauri::async_runtime::spawn_blocking(move || erase::list(&paths, &Db::open_reader(&paths)?))
        .await
        .map_err(err)?
        .map_err(err)
}

/// Deletes all VODscribe data, `word` being what the user typed to confirm:
/// asked for in the app's folder, then the library's writes stop, so it
/// stays as it was asked of, and the app starts again and does it
/// (`at_start`). An error means nothing goes.
#[tauri::command]
pub(crate) async fn erase_everything(app: AppHandle, word: String) -> CmdResult<()> {
    if word != WORD {
        return Err(format!("Type “{WORD}” to delete everything."));
    }
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        {
            let db = state.db.lock().unwrap();
            // Asked already, or quitting: the app is on its way out.
            if db.writes_stopped() {
                return Ok(());
            }
            // The library doesn't have it as given yet (`clips::Cutter::giving`).
            if state.clips.is_giving_any() {
                return Err("A clip is still being dragged to another app. Finish that first.".into());
            }
            erase::ask(&state.paths, &db).map_err(err)?;
            if let Err(e) = db.stop_writes() {
                eprintln!("Deleting everything: the library's writes couldn't be stopped: {e:#}");
                let busy = "VODscribe is busy writing to your library. Nothing was deleted";
                return Err(match erase::withdraw(&state.paths) {
                    Ok(()) => format!("{busy}. Try again in a moment."),
                    Err(e) => format!("{busy}, but {e}"),
                });
            }
        }
        crate::restart(&app);
        Ok(())
    })
    .await
    .map_err(err)?
}

/// How the deleting went that this start did, or an earlier one whose
/// outcome hasn't been seen (`erase_seen`); none if there's nothing to say.
/// That everything is gone is said once. Off the window's thread, as is
/// `erase_seen`: `erase_again` has what they read while it waits for the
/// library.
#[tauri::command(async)]
pub(crate) fn erase_outcome(erased: State<'_, Erased>) -> Option<Outcome> {
    let mut erased = erased.0.lock().unwrap();
    let outcome = erased.as_ref()?.outcome();
    if outcome.as_ref().is_some_and(Outcome::is_all) {
        *erased = None;
    }
    outcome
}

/// Tries again what couldn't be deleted, and how it went.
#[tauri::command]
pub(crate) async fn erase_again(app: AppHandle) -> CmdResult<Option<Outcome>> {
    let retry = move || {
        let state = app.state::<AppState>();
        if let Some(resumed) = app.state::<Erased>().0.lock().unwrap().as_mut() {
            resumed.try_again(&state.paths, &state.db.lock().unwrap());
        }
        erase_outcome(app.state::<Erased>())
    };
    tauri::async_runtime::spawn_blocking(retry).await.map_err(err)
}

/// The user has seen how it went: it isn't said again.
#[tauri::command(async)]
pub(crate) fn erase_seen(state: State<'_, AppState>, erased: State<'_, Erased>) {
    if let Some(mut resumed) = erased.0.lock().unwrap().take() {
        resumed.seen(&state.paths);
    }
}

/// Opens the folder `path`, one that `erase_outcome` named, is in. Any other
/// path is refused, so the page can't use it to open anything else.
#[tauri::command]
pub(crate) async fn open_erased(app: AppHandle, erased: State<'_, Erased>, path: String) -> CmdResult<()> {
    let folder = erased.0.lock().unwrap().as_ref().and_then(|r| r.folder_of(&path));
    crate::system::open(&app, &folder.ok_or("That's no longer there.")?)
}

#[cfg(test)]
mod tests;
