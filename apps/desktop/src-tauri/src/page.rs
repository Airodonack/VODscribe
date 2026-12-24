//! Events for the page, sent from any thread; and what went wrong on it, to
//! the log (`page_error`).
//!
//! Tauri sends an event from the main thread at once, and one from another
//! thread through its event loop's queue, which it reads only between its own
//! turns of the main loop. On Linux a drag out of the window holds the main
//! thread in a loop of its own while its clips are made (the hold,
//! `drag_source::linux`), so what other threads sent would wait for the drag
//! to end: the jobs, the time shown, the drag's own state. So there an event
//! from another thread goes to the main thread as a GLib source of its own,
//! which that loop runs too, and is sent from there. Elsewhere it goes as
//! Tauri sends it.
//!
//! In the tests, what the page is sent is kept as it's sent (`sent`), for
//! the test to read (`TestApp::heard`).

use std::io::Write;

use serde::Serialize;
use tauri::Emitter;

use crate::AppHandle;

/// Sends `event` with `payload` to the page.
pub(crate) fn emit<S: Serialize + Clone>(app: &AppHandle, event: &str, payload: S) {
    #[cfg(test)]
    sent(app, event, &payload);
    // (Not in the tests, which have no main loop: `testkit`.)
    #[cfg(all(target_os = "linux", not(test)))]
    if !gtk::is_initialized_main_thread() {
        // The source only sends: it takes no lock, so the loop it runs in
        // can't be waiting on one. Sources of one priority run in the order
        // they came, so the page hears a thread's events in order.
        let Ok(payload) = serde_json::to_value(payload) else { return };
        let (app, event) = (app.clone(), event.to_owned());
        glib::idle_add_full(glib::Priority::DEFAULT, move || {
            let _ = app.emit(&event, &payload);
            glib::ControlFlow::Break
        });
        return;
    }
    let _ = app.emit(event, payload);
}

/// Logs what went wrong on the page with nothing there to catch it
/// (uncaught.ts). A log that can't be written, its terminal gone, is no
/// reason to end the app, as `eprintln!` would.
#[tauri::command]
pub(crate) fn page_error(error: String) {
    let _ = writeln!(std::io::stderr(), "on the page: {error}");
}

/// Keeps `event` for the test as it's sent (`testkit::Heard`): every way
/// the app sends the page an event calls this. Not a listener of Tauri's,
/// which hears an event sent while another thread's is being heard only
/// once that one's listeners are done, after its sender has gone on.
#[cfg(test)]
pub(crate) fn sent<S: Serialize>(app: &AppHandle, event: &str, payload: &S) {
    use tauri::Manager;
    if let Some(heard) = app.try_state::<crate::testkit::Heard>() {
        heard.keep(event, payload);
    }
}
