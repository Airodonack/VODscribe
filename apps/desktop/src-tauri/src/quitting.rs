//! A quit while something the user has just changed is still being saved, on a
//! disk that doesn't answer. Once the app's event loop has ended nothing can be
//! drawn any more, so that's waited for before it ends (`may_end`): the window
//! stays, and after a second the page says why (QuitWaits.svelte). The app ends
//! by itself once the change is saved. The user can end it at once, giving the
//! change up (`quit_now`), and has to where the change couldn't be saved.
//!
//! None of it is waited for from the page alone: one that doesn't say it shows
//! the message (`quit_shown`) is taken not to answer, and the app ends as it
//! does when the system ends it, its window gone and lib.rs `quit` waiting for
//! the change.

use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::Manager;
use vodscribe_core::db::TURN;

use crate::library::Saved;
use crate::{AppHandle, AppState, trace_exit};

/// How long a change may take to save before the page says it's waited for.
const SAID_AFTER: Duration = Duration::from_secs(1);

/// How long the page may take to show what it's told.
const SHOWN_WITHIN: Duration = Duration::from_secs(2);

/// What the page says meanwhile ("quit-waits").
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Said {
    /// The change is being saved.
    Saving,
    /// It couldn't be.
    Unsaved,
}

/// Where a quit is, once asked for.
#[derive(Default)]
pub(crate) struct Quit {
    now: Mutex<Now>,
    changed: Condvar,
}

#[derive(Default)]
struct Now {
    stage: Stage,
    /// What the page shows.
    shown: Option<Said>,
    /// What isn't saved yet is given up.
    given_up: bool,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Stage {
    /// None asked for, or one that had nothing to wait for.
    #[default]
    None,
    Waiting,
    /// The change couldn't be saved: the user is to quit.
    Unsaved,
    /// The app ends.
    Ending,
}

impl Quit {
    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether what isn't saved yet is given up, for lib.rs `quit` not to wait
    /// for it.
    pub(crate) fn given_up(&self) -> bool {
        self.now().given_up
    }
}

/// The app is asked to end, as its user does: whether it does so now, which is
/// for the caller to do. If not, something changed is still being saved: `end`
/// is called once it is. Asked again meanwhile, that goes on; asked once the
/// change couldn't be saved, it ends. Called on any thread, and waits for
/// nothing.
pub(crate) fn may_end(app: &AppHandle, end: fn(&AppHandle)) -> bool {
    // (No library open: there's nothing to save.)
    let Some(state) = app.try_state::<AppState>() else { return true };
    let mut now = state.quit.now();
    match now.stage {
        Stage::Ending => return true,
        Stage::Waiting => return false,
        Stage::Unsaved => {
            drop(now);
            quit_now(app.clone());
            return false;
        }
        Stage::None => {}
    }
    if !state.db.saves_from_now() {
        return true;
    }
    trace_exit("waits for a change to be saved");
    let waiting = app.clone();
    let thread = std::thread::Builder::new().name("quit".into()).spawn(move || wait(&waiting, end));
    let Ok(thread) = thread else { return true };
    now.stage = Stage::Waiting;
    drop(now);
    // A test's app waits for it before it ends.
    #[cfg(test)]
    crate::testkit::started(app, thread);
    #[cfg(not(test))]
    drop(thread);
    false
}

/// Waits for what the user changed to be saved, the page saying so if it takes
/// long, then ends the app by `end`; or has the page say it couldn't be saved.
fn wait(app: &AppHandle, end: fn(&AppHandle)) {
    let state = app.state::<AppState>();
    let db = &state.db;
    let asked = Instant::now();
    let mut saved = db.changes_saved(asked + SAID_AFTER);
    if saved == Saved::NotYet {
        if !says(app, Said::Saving) {
            return end_by(app, false, end);
        }
        // A write gives up after `TURN`, but the disk may keep one for longer.
        saved = db.changes_saved(asked + TURN);
    }
    if saved == Saved::Yes {
        trace_exit("the change is saved");
        return end_by(app, false, end);
    }
    trace_exit("the change couldn't be saved");
    {
        let mut now = state.quit.now();
        if now.stage == Stage::Waiting {
            now.stage = Stage::Unsaved;
        }
    }
    if !says(app, Said::Unsaved) {
        end_by(app, true, end);
    }
}

/// Has the page say `said`; whether it shows it (or the app ends already).
fn says(app: &AppHandle, said: Said) -> bool {
    crate::page::emit(app, "quit-waits", said);
    // Closed from the taskbar while it's minimized, it would say it unseen.
    if let Some(window) = app.get_webview_window("main").filter(|w| w.is_minimized().unwrap_or_default()) {
        let _ = window.unminimize();
    }
    let state = app.state::<AppState>();
    let quit = &state.quit;
    let waits = |now: &mut Now| now.stage != Stage::Ending && now.shown != Some(said);
    !quit.changed.wait_timeout_while(quit.now(), SHOWN_WITHIN, waits).unwrap_or_else(|e| e.into_inner()).1.timed_out()
}

/// Ends the app by `end`, unless it ends already; what isn't saved yet is
/// waited for, or `given_up`. Its window goes first: a thread the disk keeps
/// can keep the process for a while.
fn end_by(app: &AppHandle, given_up: bool, end: fn(&AppHandle)) {
    {
        let state = app.state::<AppState>();
        let quit = &state.quit;
        let mut now = quit.now();
        if now.stage == Stage::Ending {
            return;
        }
        now.stage = Stage::Ending;
        now.given_up = given_up;
        quit.changed.notify_all();
    }
    // (Before the window goes, as when it's closed: lib.rs `run`.)
    crate::screen::close(app);
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }
    end(app);
}

/// The page shows `said`, which it was told to ("quit-waits").
#[tauri::command]
pub(crate) fn quit_shown(app: AppHandle, said: Said) {
    let Some(state) = app.try_state::<AppState>() else { return };
    state.quit.now().shown = Some(said);
    state.quit.changed.notify_all();
}

/// Quits at once, giving up what isn't saved yet: the message's button. The
/// library is as it was before that change, whose transaction never ends.
#[tauri::command]
pub(crate) fn quit_now(app: AppHandle) {
    let Some(state) = app.try_state::<AppState>() else { return };
    // (Only the message, which shows once there's a quit, asks for it.)
    if state.quit.now().stage == Stage::None {
        return;
    }
    trace_exit("the change is given up");
    end_by(&app, true, |app| crate::exit(app, 0));
}

#[cfg(target_os = "macos")]
pub(crate) mod macos;

#[cfg(test)]
mod tests;
