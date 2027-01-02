//! What transcribing downloads, once it's asked for: the speech model, for
//! the processor, or the GPU add-on with a model of its own (`setup`),
//! whichever the user picks the first time (`transcription_needs`, which the
//! page asks before each transcription, and shows the dialog). Nothing of
//! either downloads unasked: setup and the library don't mention them.
//!
//! This is the speech model's download, a job listed with the others
//! (`job_list`), with its progress, Cancel and Try again, while the library
//! is used; the add-on's is setup.rs's, listed the same way. Transcriptions
//! asked meanwhile wait for the one they need, their audio downloading
//! (worker.rs `next_job`), and begin once it's in.
//!
//! A download a quit cut short carries on at the next start, from the bytes
//! it has (core model.rs `install`), and so does one that failed while a
//! transcription waits for it (`carry_on`). Canceled, or failed in a way
//! that trying again wouldn't mend (a full disk, a file that doesn't match),
//! it isn't begun again (`model::turn_down`) till it's asked for: by Try
//! again, or by a transcription, which after a Cancel asks which to download
//! again.
//!
//! Who agreed once isn't asked again: a model or an add-on this version
//! replaced downloads anew at the next transcription (`model::had_earlier`,
//! `gpu::was_installed`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::Manager;
use vodscribe_core::db::Status;
use vodscribe_core::settings::{Device, Settings};
use vodscribe_core::{Paths, Progress, gpu, model, net};

use crate::worker::Stop;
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

    /// Whether what waits for it goes on waiting: it's coming, or it failed
    /// and is listed, with Try again.
    fn expected(&self) -> bool {
        self.coming() || self.failed.is_some()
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

/// Whether what the library at `paths` has can transcribe: the speech model,
/// or the graphics card where it's chosen (`on_card`).
pub(crate) fn can_transcribe(paths: &Paths) -> bool {
    model::is_here(&paths.models()) || on_card(paths)
}

/// Whether the graphics card is chosen and its add-on is here. Whether the
/// card takes a job is known only as it begins (worker.rs
/// `plan_transcription`).
pub(crate) fn on_card(paths: &Paths) -> bool {
    card_chosen(paths) && crate::setup::addon_installed(paths)
}

/// Whether transcribing is set to the graphics card (Settings › Transcription).
pub(crate) fn card_chosen(paths: &Paths) -> bool {
    Settings::load(&paths.settings()).device == Device::Gpu
}

/// What a transcription asked for now would have to run on.
enum Means {
    /// It's here, or on its way.
    Has,
    /// Its download was agreed to before, and begins again: it failed, or an
    /// earlier version's is here.
    Agreed,
    /// Nothing, and which to download is for the user to say.
    Asks,
}

fn means(state: &AppState) -> Means {
    let (paths, models) = (&state.paths, state.paths.models());
    if can_transcribe(paths) {
        return Means::Has;
    }
    let card = card_chosen(paths);
    let (model_coming, model_failed) = {
        let now = state.speech_model.now();
        (now.coming(), now.failed.is_some())
    };
    // The speech model, once here, does for the card too (worker.rs).
    if model_coming || (card && state.gpu.coming()) {
        return Means::Has;
    }
    let failed = if card { state.gpu.failed().is_some() } else { model_failed };
    let agreed = match model::turned_down(&models) {
        Some(why) => !why.is_empty(),
        None if card => gpu::was_installed(&paths.gpu_pack()),
        None => model::was_asked(&models) || model::had_earlier(&models),
    };
    if failed || agreed { Means::Agreed } else { Means::Asks }
}

/// What there is to download for a transcription, for the page to ask.
#[derive(Serialize, Debug, PartialEq)]
pub(crate) struct Needs {
    /// Bytes the processor needs: the speech model's.
    processor_bytes: u64,
    /// The graphics card, where it can be used instead.
    card: Option<Card>,
}

#[derive(Serialize, Debug, PartialEq)]
pub(crate) struct Card {
    name: String,
    /// Bytes it needs: the GPU add-on's, its own model among them.
    bytes: u64,
}

/// What the user has to choose between before a transcription can be asked
/// for; None if it can be: what it needs is here, on its way, or was agreed
/// to before. The card is looked for off the window's thread, as it may take
/// seconds to answer.
#[tauri::command]
pub(crate) async fn transcription_needs(app: AppHandle) -> CmdResult<Option<Needs>> {
    let needs = move || {
        let state = app.state::<AppState>();
        let card = || {
            let bytes = crate::setup::addon_left(&state.paths);
            // Here already, it's the processor that was chosen instead (Settings).
            (bytes > 0).then(|| crate::setup::usable_card(&state.paths)).flatten().map(|name| Card { name, bytes })
        };
        let card = match means(&state) {
            Means::Has => return None,
            Means::Agreed if !card_chosen(&state.paths) => return None,
            // Agreed to for a card that may be gone since.
            Means::Agreed if crate::setup::usable_card(&state.paths).is_some() => return None,
            Means::Agreed => None,
            Means::Asks => card(),
        };
        Some(Needs { processor_bytes: processor_left(&state.paths), card })
    };
    tauri::async_runtime::spawn_blocking(needs).await.map_err(err)
}

/// Bytes the speech model still downloads.
fn processor_left(paths: &Paths) -> u64 {
    let models = paths.models();
    model::left(&models, model::speech_model(&models))
}

/// Bytes the processor still needs to transcribe, for the page's offers to
/// use it; 0 once its model is here.
#[tauri::command]
pub(crate) async fn processor_bytes(app: AppHandle) -> CmdResult<u64> {
    Ok(processor_left(&app.state::<AppState>().paths))
}

/// Downloads the speech model in the background, if it isn't here, as the
/// user asked: in the dialog, or by Try again in the jobs list. How it goes
/// is the jobs list's to say.
#[tauri::command]
pub(crate) async fn download_speech_model(app: AppHandle) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || download_asked(&app)).await.map_err(err)
}

/// `download_speech_model`'s work; the library may be held.
pub(crate) fn download_asked(app: &AppHandle) {
    let state = app.state::<AppState>();
    let models = state.paths.models();
    if model::is_here(&models) {
        return;
    }
    let begun = begin(&models, &mut state.speech_model.now());
    go(app, begun);
}

/// `Now::begin`, kept for a start after a quit to carry on
/// (`model::keep_asked`), though it was canceled or failed before.
fn begin(models: &std::path::Path, now: &mut Now) -> Option<Arc<AtomicBool>> {
    // With the lock taken: a Cancel comes before this, or its mark stays.
    if let Err(e) = model::forget_turned_down(models) {
        eprintln!("the speech model is still marked as canceled: {e}");
    }
    if let Err(e) = model::keep_asked(models) {
        eprintln!("the speech model's download isn't kept for the next start: {e}");
    }
    now.begin()
}

/// A transcription is asked for, new or again: what it needs downloads, if
/// that was agreed to before. An error if nothing here can transcribe and
/// nothing was: the page asks which to download first
/// (`transcription_needs`). Before the request is made, so that it has
/// something to wait for. The library may be held.
pub(crate) fn ask(app: &AppHandle) -> CmdResult<()> {
    let state = app.state::<AppState>();
    match means(&state) {
        Means::Has => {}
        Means::Agreed if card_chosen(&state.paths) => crate::setup::start_addon(app)?,
        Means::Agreed => download_asked(app),
        Means::Asks => return Err("Transcribing needs a one-time download first.".into()),
    }
    Ok(())
}

/// As the page opens, once the tools are here (not before: setup is still to
/// be done): what was cut short goes on. Where setup never shows, Deno comes
/// this way too (`setup::begin_deno`), and so do the newer ffmpeg and Deno
/// this version is pinned to (`newer_tools`).
#[tauri::command]
pub(crate) async fn carry_on_downloads(app: AppHandle) -> CmdResult<()> {
    let carried = move || {
        if crate::setup::tools_here(&app.state::<AppState>().paths.bin()) {
            crate::setup::begin_deno(&app);
            crate::newer_tools::begin(&app);
        }
        carry_on(&app);
    };
    tauri::async_runtime::spawn_blocking(carried).await.map_err(err)
}

/// `carry_on_downloads`'s work, and Repair's as it ends: a download asked
/// for that a quit cut short, and one a transcription waits for, unless it
/// was canceled, or failed in a way that would only happen again, which is
/// said as it was. Nothing else downloads.
pub(crate) fn carry_on(app: &AppHandle) {
    let state = app.state::<AppState>();
    let (paths, models) = (&state.paths, state.paths.models());
    if !crate::setup::tools_here(&paths.bin()) {
        return;
    }
    if model::is_here(&models) {
        // Its download is over, though a quit may have come before that was
        // noted: kept, a Repair would have it download again unasked.
        over(&models);
        return;
    }
    let (card, addon) = (card_chosen(paths), crate::setup::addon_installed(paths));
    // Before the download's lock (`SpeechModel::now`).
    let (waits, for_processor) = {
        let db = state.db.look();
        let some = |found: anyhow::Result<bool>| found.unwrap_or(false);
        (some(db.vods_asked_for().map(|v| !v.is_empty())), some(db.for_processor().map(|s| !s.is_empty())))
    };
    let mut addon_waited = false;
    let begun = {
        let mut now = state.speech_model.now();
        match model::turned_down(&models) {
            // Asked for since, or being dealt with.
            Some(_) if now.held || now.under_way.is_some() || state.gpu.installing() => return,
            // Canceled: the app may have ended before what it had was gone
            // and what waited for it paused, and nothing else would say why
            // that waits.
            Some(why) if why.is_empty() => {
                now.give_up();
                drop(now);
                stopped(app)
            }
            Some(why) if card && !addon => {
                state.gpu.set_failed(Some(why));
                None
            }
            Some(why) => {
                now.failed = Some(why);
                None
            }
            None if model::was_asked(&models) || for_processor || (waits && !card) => begin(&models, &mut now),
            None => {
                addon_waited = waits && !addon;
                None
            }
        }
    };
    go(app, begun);
    if addon_waited && !state.gpu.coming() {
        if crate::setup::usable_card(paths).is_none() {
            // Its card is gone: resuming asks what to download instead.
            pause_waiting(app);
        } else if let Err(e) = crate::setup::start_addon(app) {
            eprintln!("the GPU add-on isn't downloaded now: {e}");
        }
    }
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
        crate::library::own_work();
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
                over(&models);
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
        over(&models);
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

/// The speech model's download is over, for good or till it's asked for
/// again: the next start doesn't carry it on.
fn over(models: &std::path::Path) {
    if let Err(e) = model::forget_asked(models) {
        eprintln!("the speech model's download, over, is still kept for the next start: {e}");
    }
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

/// Keeps that what transcribing downloads was canceled: none of it begins
/// unasked.
pub(crate) fn turn_down(paths: &Paths) {
    if let Err(e) = model::turn_down(&paths.models(), "") {
        eprintln!("the download for transcribing, canceled, isn't marked so: {e}");
    }
}

/// What transcribes was changed in Settings, or the GPU add-on removed.
/// Nothing downloads for it: what was agreed to before was for the other,
/// so with nothing here that can transcribe, nor on its way, what waits
/// pauses, and the next transcription asks.
pub(crate) fn device_changed(app: &AppHandle) {
    let state = app.state::<AppState>();
    let (paths, models) = (&state.paths, state.paths.models());
    if can_transcribe(paths) {
        state.worker.wake();
        return;
    }
    if state.speech_model.now().coming() || (card_chosen(paths) && state.gpu.coming()) {
        return;
    }
    state.gpu.set_failed(None);
    let failed = state.speech_model.now().failed.take().is_some();
    if failed || model::turned_down(&models).is_some_and(|why| !why.is_empty()) {
        turn_down(paths);
    }
    crate::job_list::changed(app);
    pause_waiting(app);
}

/// Pauses the transcriptions that wait for a download that isn't coming, as
/// Pause does: resuming one asks for it again. None where what they wait for
/// is here or on its way after all, or failed and is listed, with Try again.
/// Those only the processor is to do (`Stretch::refused`) wait for the
/// speech model, and keep why; the rest for either. One being transcribed
/// goes on.
pub(crate) fn pause_waiting(app: &AppHandle) {
    let state = app.state::<AppState>();
    // The library's lock before the download's (`SpeechModel::now`), and
    // kept: a transcription is asked for with it held.
    let db = state.db.lock().unwrap();
    let paths = &state.paths;
    if db.writes_stopped() || model::is_here(&paths.models()) {
        return;
    }
    let card = card_chosen(paths);
    let model_expected = state.speech_model.now().expected();
    // The speech model coming for those the card refused does for all.
    if model_expected {
        return;
    }
    let all = !on_card(paths) && !(card && state.gpu.expected());
    let paused = (|| -> anyhow::Result<Vec<i64>> {
        let mut vods = Vec::new();
        for vod in db.vods_asked_for()? {
            for request in db.requests(vod)?.into_iter().filter(|s| !s.is_stopped()) {
                let refused = request.refused();
                if (refused.is_none() && !all) || request.status == Status::Transcribing {
                    continue;
                }
                state.worker.control(request.id, Stop::Pause, || {
                    db.set_stretch_status(request.id, Status::Paused, request.progress, refused)
                })?;
                vods.push(vod);
            }
        }
        vods.dedup();
        Ok(vods)
    })();
    match paused {
        Ok(vods) => vods.into_iter().for_each(|id| drop(crate::emit_vod(app, &db, id))),
        Err(e) => eprintln!("what waits for a download isn't paused: {e:#}"),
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
pub(crate) fn is_full(e: &anyhow::Error) -> bool {
    use std::io::ErrorKind;
    let full = |e: &std::io::Error| matches!(e.kind(), ErrorKind::StorageFull | ErrorKind::QuotaExceeded);
    e.chain().filter_map(|e| e.downcast_ref::<std::io::Error>()).any(full)
}

/// Why a download failed (`e`), for the jobs list, in plain words where it
/// can: a disk without room for its `size` bytes, no connection, a file that
/// didn't match.
pub(crate) fn why(e: &anyhow::Error, size: u64) -> String {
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
        turn_down(&state.paths);
        over(&state.paths.models());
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
            std::mem::take(&mut now.again).then(|| begin(&state.paths.models(), &mut now))
        };
        match asked {
            Some(begun) => go(&self.0, begun),
            None => carry_on(&self.0),
        }
    }
}

#[cfg(test)]
mod tests;
