//! The speech model's download, which setup leaves for later: a job listed
//! with the others (`job_list`), with its progress, Cancel and Try again, while
//! the library is used. Transcriptions asked meanwhile wait for it, their
//! audio downloading (worker.rs `next_job`), and begin once it's in.
//!
//! It begins by itself once the tools it's set up with are here (`wanted`,
//! which the page asks as it opens): after setup, at a start after a quit or
//! a failure, and after an update that uses another model, each carrying on
//! from the bytes it has (core model.rs `install`). Canceled, or failed in a
//! way that trying again wouldn't mend (a full disk, a file that doesn't
//! match), it isn't started unasked again (`model::turn_down`) till it's
//! asked for (`ask`): by Try again, or by a transcription.
//!
//! That it's unfinished needs no record: the model isn't here.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tauri::Manager;
use vodscribe_core::{Progress, model, net};

use crate::{AppHandle, AppState, CmdResult, err};

/// How often the jobs list is told of its progress: every chunk read says
/// how far it is, thousands a second on a fast link.
const TOLD_EVERY: Duration = Duration::from_millis(250);

/// How long a download whose connection was lost waits before each try
/// again, then it has failed; counted anew once it has got further. None in
/// tests, which lose it on purpose.
const PAUSES: &[Duration] = if cfg!(test) {
    &[Duration::ZERO; 3]
} else {
    &[Duration::from_secs(5), Duration::from_secs(20), Duration::from_secs(60)]
};

/// The speech model's download, one at a time.
#[derive(Default)]
pub(crate) struct SpeechModel {
    /// Taken after the library's lock where both are, and never the other
    /// way round: a transcription is asked for with the library held.
    now: Mutex<Now>,
    /// Its threads, for a test's app to wait for (`end`).
    #[cfg(test)]
    threads: Mutex<Vec<std::thread::JoinHandle<()>>>,
}

/// How the download is.
#[derive(Default)]
struct Now {
    /// Under way: set, the flag stops it. It's still under way till what
    /// it leaves is dealt with (`stopped`), so no other begins on its files.
    under_way: Option<Arc<AtomicBool>>,
    /// How far it is, 0..1, once known.
    progress: Option<f64>,
    /// When the jobs list was last told of that.
    told: Option<Instant>,
    /// Told to stop by Cancel: what it had goes, and what waits for it is
    /// paused.
    canceled: bool,
    /// Asked for since it was told to stop, or while `held`: it begins
    /// again once it has stopped, or is let go.
    again: bool,
    /// Why the last one failed, till another begins or it's canceled.
    failed: Option<String>,
    /// Repair has the models' folder: none begins (`hold`).
    held: bool,
}

impl Now {
    /// Has it under way: returns its flag to run it with (`run`), None if it
    /// is already. One told to stop begins again once it has, and while
    /// Repair holds it, once that's over.
    fn begin(&mut self) -> Option<Arc<AtomicBool>> {
        self.failed = None;
        let stopping = self.under_way.as_ref().map(|stop| stop.load(Ordering::Relaxed));
        if self.held || stopping == Some(true) {
            (self.again, self.progress) = (true, None);
            None
        } else if stopping.is_some() {
            None
        } else {
            self.progress = None;
            Some(self.under_way.insert(Arc::default()).clone())
        }
    }

    /// Has it given up, as Cancel does: one under way stops, and what it had
    /// goes (`stopped`). With none under way, that's for the caller to do
    /// (true); it's under way till then, so none begins on its files.
    fn give_up(&mut self) -> bool {
        let idle = self.under_way.is_none();
        self.under_way.get_or_insert_default().store(true, Ordering::Relaxed);
        (self.canceled, self.again, self.failed) = (true, false, None);
        idle
    }

    /// Whether the model is on its way, or will be.
    fn coming(&self) -> bool {
        self.again || self.under_way.as_ref().is_some_and(|stop| !stop.load(Ordering::Relaxed))
    }
}

/// The download as the jobs list shows it (`SpeechModel::listed`).
pub(crate) enum Shown {
    /// How far it is, 0..1, once known.
    Downloading(Option<f64>),
    /// Why it failed.
    Failed(String),
}

impl SpeechModel {
    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap()
    }

    /// The download, under way or failed; not one told to stop, which
    /// leaves the list at once.
    pub(crate) fn listed(&self) -> Option<Shown> {
        let now = self.now();
        match &now.under_way {
            Some(stop) if stop.load(Ordering::Relaxed) && !now.again => None,
            Some(_) => Some(Shown::Downloading(now.progress)),
            None => now.failed.clone().map(Shown::Failed),
        }
    }

    /// Stops the download, if one is under way, and waits for its threads:
    /// for a test's app, whose quit stops it as the process's end stops the
    /// real one's (lib.rs `quit`), and whose end waits for it.
    #[cfg(test)]
    pub(crate) fn end(&self) {
        {
            let mut now = self.now();
            now.again = false;
            if let Some(stop) = &now.under_way {
                stop.store(true, Ordering::Relaxed);
            }
        }
        let threads = std::mem::take(&mut *self.threads.lock().unwrap());
        for thread in threads {
            let _ = thread.join();
        }
    }
}

/// Downloads the speech model in the background, if it isn't here: `asked`
/// by the user (Try again in the jobs list), or as the page opens, once the
/// rest is set up. How it goes is the jobs list's to say.
#[tauri::command]
pub(crate) async fn download_speech_model(app: AppHandle, asked: bool) -> CmdResult<()> {
    let begin = if asked { ask } else { wanted };
    tauri::async_runtime::spawn_blocking(move || begin(&app)).await.map_err(err)
}

/// The user asked for the model, or for a transcription, which needs it: it
/// downloads, if it isn't here, though it was canceled or failed before.
/// The library may be held.
pub(crate) fn ask(app: &AppHandle) {
    let state = app.state::<AppState>();
    let models = state.paths.models();
    if model::is_here(&models) {
        return;
    }
    let begun = {
        let mut now = state.speech_model.now();
        // With the lock taken: a Cancel comes before this, or its mark stays.
        if let Err(e) = model::forget_turned_down(&models) {
            eprintln!("the speech model is still marked as canceled: {e}");
        }
        now.begin()
    };
    go(app, begun);
}

/// The model is needed, though nobody asked just now: it downloads, if it
/// isn't here, unless it was canceled, or failed in a way that would only
/// happen again: that is said as it was. Not before yt-dlp and ffmpeg are
/// here: setup, which says it comes after them, is still to be done. Where
/// setup never shows, Deno comes this way too (`setup::begin_deno`).
fn wanted(app: &AppHandle) {
    let state = app.state::<AppState>();
    let (bin, models) = (state.paths.bin(), state.paths.models());
    if !crate::setup::tools_here(&bin) {
        return;
    }
    crate::setup::begin_deno(app);
    if model::is_here(&models) {
        return;
    }
    let begun = {
        let mut now = state.speech_model.now();
        match model::turned_down(&models) {
            None => now.begin(),
            // Asked for since, or being dealt with.
            Some(_) if now.held || now.under_way.is_some() => return,
            // Canceled: the app may have ended before what it had was gone
            // and what waited for it paused, and nothing else would say why
            // that waits.
            Some(why) if why.is_empty() => {
                now.give_up();
                drop(now);
                stopped(app)
            }
            Some(why) => {
                now.failed = Some(why);
                None
            }
        }
    };
    go(app, begun);
}

/// Runs the download just begun (`Now::begin`), if one was, and has the jobs
/// list say how it is.
fn go(app: &AppHandle, begun: Option<Arc<AtomicBool>>) {
    if let Some(stop) = begun {
        run(app, stop);
    }
    crate::job_list::changed(app);
}

/// The download under way (`stop` its flag), on a thread of its own, and
/// the one asked for after it was told to stop.
fn run(app: &AppHandle, stop: Arc<AtomicBool>) {
    let handle = app.clone();
    let thread = std::thread::spawn(move || {
        let mut next = Some(stop);
        while let Some(stop) = next {
            next = download(&handle, &stop);
        }
    });
    #[cfg(test)]
    app.state::<AppState>().speech_model.threads.lock().unwrap().push(thread);
    #[cfg(not(test))]
    drop(thread);
}

/// Downloads the model, till `stop` is set, and deals with how that ended.
/// Returns the flag of the download to go on with, if it's asked for again.
fn download(app: &AppHandle, stop: &AtomicBool) -> Option<Arc<AtomicBool>> {
    let state = app.state::<AppState>();
    let models = state.paths.models();
    let spec = model::speech_model(&models);
    let result = install(app, stop);
    // Quitting: what it has stays as it is, for the next start to carry on from.
    if state.db.lock().unwrap().writes_stopped() {
        return None;
    }
    if let Err(e) = result {
        // The disk is full: what came goes first, or nothing else the app
        // does has room either.
        if is_full(&e) {
            discard(app);
        }
        {
            let mut now = state.speech_model.now();
            // Looked at with the lock taken: a Cancel comes before this, or
            // finds that it failed.
            if !stop.load(Ordering::Relaxed) {
                eprintln!("the speech model's download failed: {e:#}");
                let why = why(&e, spec.total_bytes());
                // Unasked, it would fill the disk again, or fetch the same
                // file again, at each start.
                if (is_full(&e) || net::is_damaged(&e))
                    && let Err(e) = model::turn_down(&models, &why)
                {
                    eprintln!("the speech model, failed, isn't marked so: {e}");
                }
                (now.under_way, now.progress, now.failed) = (None, None, Some(why));
                drop(now);
                crate::job_list::changed(app);
                return None;
            }
        }
        return stopped(app);
    }
    // The models earlier versions used.
    model::remove_others(&models, &[spec, &model::GPU_MODEL]);
    {
        let mut now = state.speech_model.now();
        (now.under_way, now.progress) = (None, None);
        (now.canceled, now.again) = (false, false);
    }
    // After that: a Cancel as it came in has marked it, and none does now.
    if let Err(e) = model::forget_turned_down(&models) {
        eprintln!("the speech model is here, and still marked as canceled: {e}");
    }
    crate::job_list::changed(app);
    // The transcriptions that waited for it.
    state.worker.wake();
    None
}

/// Installs the model, till `stop` is set. A connection lost (a laptop
/// asleep, the Wi-Fi gone) or a server's error is tried again after each of
/// `PAUSES`; not a full disk, a file that isn't there (a 4xx) or one that
/// doesn't match, which would only happen again.
fn install(app: &AppHandle, stop: &AtomicBool) -> anyhow::Result<()> {
    let models = app.state::<AppState>().paths.models();
    let spec = model::speech_model(&models);
    let (mut furthest, mut pauses) = (0, PAUSES.iter());
    loop {
        let mut got = 0;
        let result = model::install(&models, spec, stop, |p| {
            got = p.done;
            progressed(app, &p);
        });
        let Err(e) = result else { return Ok(()) };
        if stop.load(Ordering::Relaxed) || is_full(&e) || net::is_client_error(&e) || net::is_damaged(&e) {
            return Err(e);
        }
        if got > furthest {
            (furthest, pauses) = (got, PAUSES.iter());
        }
        let Some(&pause) = pauses.next() else { return Err(e) };
        eprintln!("the speech model's download: {e:#}; trying again in {} s", pause.as_secs());
        // Told to stop meanwhile, the next try ends at once.
        let until = Instant::now() + pause;
        while Instant::now() < until && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}

/// Deletes what the download had.
fn discard(app: &AppHandle) {
    let models = app.state::<AppState>().paths.models();
    if let Err(e) = model::discard(&models, model::speech_model(&models)) {
        eprintln!("what the speech model's download had is still there: {e}");
    }
}

/// A download told to stop has: by Cancel, what it had goes and what waited
/// for it is paused; by Repair (`hold`), it stays, for Repair to delete, or
/// for the download to carry on from if Repair can't. It's over then, or
/// asked for again meanwhile, it goes on: the flag of that one.
fn stopped(app: &AppHandle) -> Option<Arc<AtomicBool>> {
    let state = app.state::<AppState>();
    let next = loop {
        let mut now = state.speech_model.now();
        if std::mem::take(&mut now.canceled) {
            // With the lock let go: the files are big. They go before the
            // pausing, which a disk they fill may have no room to write.
            drop(now);
            discard(app);
            pause_waiting(app);
            continue;
        }
        // Held, it's for the hold's end to begin (`Held`).
        let again = !now.held && std::mem::take(&mut now.again);
        now.under_way = again.then(Arc::default);
        now.progress = None;
        break now.under_way.clone();
    };
    crate::job_list::changed(app);
    next
}

/// Pauses the transcriptions waiting for the model, as Pause does, now that
/// it isn't coming: resuming one asks for it again. None, if one has
/// meanwhile, or the model came in as it was canceled.
fn pause_waiting(app: &AppHandle) {
    let state = app.state::<AppState>();
    // The library's lock before the download's (`SpeechModel::now`), and
    // kept: a transcription is asked for with it held.
    let db = state.db.lock().unwrap();
    if db.writes_stopped() || state.speech_model.now().coming() || model::is_here(&state.paths.models()) {
        return;
    }
    let paused = db
        .vods_asked_for()
        .map_err(err)
        .and_then(|vods| vods.into_iter().try_for_each(|id| crate::vods::pause_requests(app, &db, id)));
    if let Err(e) = paused {
        eprintln!("what waits for the speech model isn't paused: {e}");
    }
}

/// The download is at `p`.
fn progressed(app: &AppHandle, p: &Progress) {
    let state = app.state::<AppState>();
    let due = {
        let mut now = state.speech_model.now();
        if now.under_way.as_ref().is_none_or(|stop| stop.load(Ordering::Relaxed)) {
            return;
        }
        now.progress = p.total.filter(|&t| t > 0).map(|total| (p.done as f64 / total as f64).clamp(0.0, 1.0));
        let due = now.told.is_none_or(|at| at.elapsed() >= TOLD_EVERY);
        if due {
            now.told = Some(Instant::now());
        }
        due
    };
    if due {
        crate::job_list::changed(app);
    }
}

/// Whether `e` is a disk without room.
fn is_full(e: &anyhow::Error) -> bool {
    use std::io::ErrorKind;
    let full = |e: &std::io::Error| matches!(e.kind(), ErrorKind::StorageFull | ErrorKind::QuotaExceeded);
    e.chain().filter_map(|e| e.downcast_ref::<std::io::Error>()).any(full)
}

/// Why the download failed (`e`), for the jobs list, in plain words where it
/// can: a disk without room for its `size` bytes, no connection, a file that
/// didn't match.
fn why(e: &anyhow::Error, size: u64) -> String {
    if is_full(e) {
        return format!("There's no room for it on your disk. It takes {} MB.", size.div_ceil(1_000_000));
    }
    if net::is_connection_lost(e) {
        return "Couldn't connect. Check your internet connection and try again.".into();
    }
    if net::is_damaged(e) {
        return e.root_cause().to_string();
    }
    format!("{e:#}")
}

/// Cancel in the jobs list: the download stops, or the one that failed is
/// given up, and what it had goes. It isn't started unasked again, so the
/// transcriptions waiting for it are paused, as Pause does: resuming one
/// asks for the model again.
pub(crate) fn cancel(app: &AppHandle) {
    let state = app.state::<AppState>();
    let idle = {
        let mut now = state.speech_model.now();
        // It ended as Cancel was clicked.
        if now.under_way.is_none() && now.failed.is_none() {
            return;
        }
        // Not kept, it begins by itself at the next start: no reason not to stop it now.
        if let Err(e) = model::turn_down(&state.paths.models(), "") {
            eprintln!("the speech model, canceled, isn't marked so: {e}");
        }
        now.give_up()
    };
    if idle {
        let begun = stopped(app);
        go(app, begun);
    } else {
        // Its thread deals with the rest once it has stopped, which can take
        // a while; what waits is paused now, if it can be.
        crate::job_list::changed(app);
        pause_waiting(app);
    }
}

/// Keeps the model's download from beginning till dropped (`hold`); then
/// one that was stopped or asked for meanwhile begins.
pub(crate) struct Held(AppHandle);

/// Stops the download, if one is under way, and waits up to `timeout` for
/// it, for Repair to delete the models' folder: none begins till the
/// returned guard is dropped.
pub(crate) fn hold(app: &AppHandle, timeout: Duration) -> anyhow::Result<Held> {
    let state = app.state::<AppState>();
    {
        let mut now = state.speech_model.now();
        now.held = true;
        now.failed = None;
        if let Some(stop) = &now.under_way {
            stop.store(true, Ordering::Relaxed);
        }
    }
    let held = Held(app.clone());
    crate::job_list::changed(app);
    let deadline = Instant::now() + timeout;
    while state.speech_model.now().under_way.is_some() {
        if Instant::now() >= deadline {
            anyhow::bail!("Something was still running. Try again in a moment.");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(held)
}

impl Drop for Held {
    fn drop(&mut self) {
        let asked = {
            let state = self.0.state::<AppState>();
            let mut now = state.speech_model.now();
            now.held = false;
            std::mem::take(&mut now.again).then(|| now.begin())
        };
        match asked {
            Some(begun) => go(&self.0, begun),
            None => wanted(&self.0),
        }
    }
}

#[cfg(test)]
mod tests;
