//! A start while the last copy of VODscribe is still ending. The
//! single-instance plugin tells the copy that runs of this start and ends
//! this one. But one that was killed, or whose quit waits for a slow disk,
//! still has the name it's found by (on Windows, the mutex) and answers no
//! one: the plugin then fails the start on Linux and ends it without a word
//! on Windows. So the start waits here till the last copy answers or is gone,
//! and takes its place if it's gone; if it's neither in time, a message says
//! so (`gone`; lib.rs `or_say_why`).
//!
//! Not on macOS: whether the last copy heard can't be told there. One that
//! quits does (`opened_again`).

use std::time::Duration;

use tauri::Manager;
use tauri::plugin::{Plugin, TauriPlugin};

use crate::{AppHandle, Rt};

/// How long the last copy may take to end or answer. A disk so busy that a
/// write takes seconds is what keeps one from ending.
pub(crate) const ENDS_WITHIN: Duration = Duration::from_secs(20);

/// The last copy neither ended nor answered: this one can't run beside it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StillEnding;

impl std::fmt::Display for StillEnding {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(
            "VODscribe is already running, but it doesn't answer. It may still be opening or closing, which can take \
             minutes on a slow disk.\n\nWait a little, then try again. If this keeps happening, restart your computer.",
        )
    }
}

impl std::error::Error for StillEnding {}

/// The plugin `single_instance` makes, started once the last copy answers it
/// (this one then ends) or is gone, `within` that long. If it's neither, the
/// app is built all the same, for its setup to say so (`gone`).
pub(crate) fn waited_for(
    within: Duration,
    single_instance: impl Fn() -> TauriPlugin<Rt> + Send + 'static,
) -> TauriPlugin<Rt> {
    tauri::plugin::Builder::new("single-instance")
        .setup(move |app, _| {
            if let Err(e) = start(app, within, single_instance) {
                eprintln!("The last VODscribe is still ending: {e}");
                app.manage(StillEnding);
            }
            Ok(())
        })
        .build()
}

/// Whether the last copy is gone (`waited_for`), for the app's setup.
pub(crate) fn gone(app: &AppHandle) -> Result<(), StillEnding> {
    app.try_state::<StillEnding>().map_or(Ok(()), |still| Err(*still))
}

/// Starts the plugin, again if it fails: it does when the last copy goes
/// from the bus without having answered, and the name is free then. On a
/// thread of its own, as it waits for the answer for as long as it takes.
#[cfg(target_os = "linux")]
fn start(
    app: &AppHandle,
    within: Duration,
    single_instance: impl Fn() -> TauriPlugin<Rt> + Send + 'static,
) -> Result<(), String> {
    let (tell, told) = std::sync::mpsc::channel();
    let app = app.clone();
    let until = std::time::Instant::now() + within;
    std::thread::spawn(move || {
        while let Err(e) = single_instance().initialize(&app, serde_json::Value::Null) {
            if std::time::Instant::now() >= until {
                let _ = tell.send(Err(e.to_string()));
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = tell.send(Ok(()));
    });
    told.recv_timeout(within).unwrap_or_else(|_| Err("no answer".into()))
}

/// Starts the plugin once the last copy is gone or can be told of this start.
#[cfg(not(target_os = "linux"))]
fn start(
    app: &AppHandle,
    within: Duration,
    single_instance: impl Fn() -> TauriPlugin<Rt> + Send + 'static,
) -> Result<(), String> {
    #[cfg(windows)]
    if !ended_or_answers(&app.config().identifier, within) {
        return Err("no answer".into());
    }
    let _ = within;
    single_instance().initialize(app, serde_json::Value::Null).map_err(|e| e.to_string())
}

/// Waits till the copy of `identifier`'s app that runs has ended, or its
/// window for other copies answers, `within` that long; whether it did. They
/// go by the plugin's names (its windows.rs `init`). The window answers from
/// the app's main thread, which a quit keeps till the end.
#[cfg(windows)]
fn ended_or_answers(identifier: &str, within: Duration) -> bool {
    use windows::Win32::Foundation::{CloseHandle, LPARAM, WPARAM};
    use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SMTO_NORMAL, SendMessageTimeoutW, WM_NULL};
    use windows::core::HSTRING;

    let [mutex, class, name] = ["sim", "sic", "siw"].map(|which| HSTRING::from(format!("{identifier}-{which}")));
    let until = std::time::Instant::now() + within;
    loop {
        // SAFETY: the strings outlive the calls, and the handle is closed once.
        unsafe {
            let Ok(held) = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &mutex) else { return true };
            let _ = CloseHandle(held);
            if let Ok(window) = FindWindowW(&class, &name)
                && SendMessageTimeoutW(window, WM_NULL, WPARAM(0), LPARAM(0), SMTO_NORMAL, 250, None).0 != 0
            {
                return true;
            }
        }
        if std::time::Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests;
