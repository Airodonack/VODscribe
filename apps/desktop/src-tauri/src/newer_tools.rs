//! Brings VODscribe's own ffmpeg and Deno to the builds this version is pinned
//! to, when an older version put others there (core deps.rs, `renew`): behind
//! the library, one after the other, each a job in the list with Cancel
//! (`job_list`). What's there goes on being used till the newer one has taken
//! its place, so nothing waits for this, and it says nothing if it fails: the
//! next start tries again. (Its specs are with setup's, setup/tests/newer_tools.rs:
//! they take turns at the same downloads.)

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tauri::Manager;
use vodscribe_core::deps::{self, Dep};

use crate::{AppHandle, AppState};

/// What a program is pinned to on this system (deps.rs).
type Pin = fn() -> Option<Dep>;

/// The programs, in the order they're downloaded: each as setup's screen names
/// it, and its pin.
const TOOLS: [(&str, Pin); 2] = [("Video reader", deps::ffmpeg), ("YouTube helper", deps::deno)];

/// The downloads, one at a time.
#[derive(Default)]
pub(crate) struct NewerTools {
    now: Mutex<Now>,
    /// Their thread, for a test's quit to stop as the process's end does (`end`).
    #[cfg(test)]
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

#[derive(Default)]
struct Now {
    /// Repair has the tools (`hold`), or the app has quit: nothing begins.
    held: bool,
    /// The thread that downloads them is at it.
    under_way: bool,
    coming: Option<Coming>,
}

/// The one downloading.
struct Coming {
    /// Its place in `TOOLS`, its job's id.
    tool: usize,
    stop: Arc<AtomicBool>,
    /// How far it is, 0..1, by whole percents: the page is told of each.
    progress: Option<f64>,
}

/// One downloading, for the list of jobs.
pub(crate) struct Listed {
    pub(crate) id: i64,
    pub(crate) label: &'static str,
    pub(crate) progress: Option<f64>,
}

impl NewerTools {
    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap()
    }

    pub(crate) fn listed(&self) -> Option<Listed> {
        let now = self.now();
        let coming = now.coming.as_ref()?;
        Some(Listed { id: coming.tool as i64, label: TOOLS[coming.tool].0, progress: coming.progress })
    }

    /// Nothing begins from here on, and the one downloading is told to stop.
    fn stop(&self) {
        let mut now = self.now();
        now.held = true;
        if let Some(coming) = &now.coming {
            coming.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Stops them as the process's end does, and waits for their thread: for
    /// a test's app (`Install::end`).
    #[cfg(test)]
    pub(crate) fn end(&self) {
        self.stop();
        self.over();
    }

    /// Waits for their thread, which goes through both.
    #[cfg(test)]
    pub(crate) fn over(&self) {
        if let Some(thread) = self.thread.lock().unwrap().take() {
            let _ = thread.join();
        }
    }
}

/// Downloads what's behind its pin, if anything is; under way already, it goes
/// on. It reads a few small files, and the rest is a thread's.
pub(crate) fn begin(app: &AppHandle) {
    let state = app.state::<AppState>();
    let bin = state.paths.bin();
    if !TOOLS.iter().any(|(_, pinned)| pinned().is_some_and(|dep| deps::is_behind(&dep, &bin))) {
        return;
    }
    {
        let mut now = state.newer_tools.now();
        if now.held || now.under_way {
            return;
        }
        now.under_way = true;
    }
    let handle = app.clone();
    let thread = std::thread::spawn(move || {
        crate::library::own_work();
        (0..TOOLS.len()).for_each(|tool| renew(&handle, tool));
        handle.state::<AppState>().newer_tools.now().under_way = false;
    });
    #[cfg(test)]
    {
        *state.newer_tools.thread.lock().unwrap() = Some(thread);
    }
    #[cfg(not(test))]
    drop(thread);
}

/// Downloads `tool` and puts it in place, if it's behind its pin.
fn renew(app: &AppHandle, tool: usize) {
    let state = app.state::<AppState>();
    let bin = state.paths.bin();
    let Some(dep) = TOOLS[tool].1().filter(|dep| deps::is_behind(dep, &bin)) else { return };
    let stop = Arc::new(AtomicBool::new(false));
    {
        let mut now = state.newer_tools.now();
        if now.held {
            return;
        }
        now.coming = Some(Coming { tool, stop: stop.clone(), progress: None });
    }
    crate::job_list::changed(app);
    let renewed = deps::renew(&dep, &bin, &stop, |p| {
        let percent = (p.done * 100).checked_div(dep.size).map(|percent| percent.min(100) as f64 / 100.0);
        let mut now = state.newer_tools.now();
        if let Some(coming) = now.coming.as_mut().filter(|coming| coming.progress != percent) {
            coming.progress = percent;
            drop(now);
            crate::job_list::changed(app);
        }
    });
    state.newer_tools.now().coming = None;
    crate::job_list::changed(app);
    if let Err(e) = renewed
        && !vodscribe_core::is_canceled(&e)
    {
        eprintln!("{} isn't here yet, and the one before it stays: {e:#}", dep.label);
    }
}

/// Cancels the download of the one with job id `id`: what came of it goes, the
/// one there stays, and it isn't asked for again till a version of VODscribe
/// is pinned to another, or Repair (`deps::turn_down`). The next one goes on.
pub(crate) fn cancel(state: &AppState, id: i64) {
    let now = state.newer_tools.now();
    let Some(coming) = now.coming.as_ref().filter(|coming| coming.tool as i64 == id) else { return };
    // First, as the app may quit before the download has ended.
    if let Some(dep) = TOOLS[coming.tool].1()
        && let Err(e) = deps::turn_down(&dep, &state.paths.bin())
    {
        eprintln!("{}, canceled, downloads again at the next start: {e}", dep.label);
    }
    coming.stop.store(true, Ordering::Relaxed);
}

/// Stops the download and holds off any other till what it returns is dropped,
/// waiting up to `timeout` for it to end: for Repair, which deletes the tools.
pub(crate) fn hold(app: &AppHandle, timeout: Duration) -> anyhow::Result<Hold> {
    let tools = &app.state::<AppState>().newer_tools;
    tools.stop();
    let hold = Hold(app.clone());
    let deadline = Instant::now() + timeout;
    while tools.now().under_way {
        if Instant::now() >= deadline {
            anyhow::bail!("Something was still running. Try again in a moment.");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(hold)
}

/// The tools' downloads held off (`hold`).
pub(crate) struct Hold(AppHandle);

impl Drop for Hold {
    fn drop(&mut self) {
        self.0.state::<AppState>().newer_tools.now().held = false;
    }
}
