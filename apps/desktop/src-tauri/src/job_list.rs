//! The list of jobs the library shows (Jobs.svelte): the clips' queue (clips
//! cut and edits rendered, one at a time: `clips::Cutter`), then the
//! erasures of removed VODs (`vods::Sweeper`), which run beside it, then the
//! edits being transcribed (`vods::transcribe_edit`), which no VOD's row may
//! show, then the files dropped on the window being received (`receive`), then
//! the speech model's download (`speech_model`), Deno's (`setup::begin_deno`),
//! that of an ffmpeg or a Deno newer than the one here (`newer_tools`) and the
//! GPU add-on's (`setup::start_addon`), each with how far it is. Sent whole as
//! `jobs` whenever it changes, by a thread of its own: the queues
//! (`Jobs::watch`) and the progress of what's running only send it word, so
//! nothing that changes a queue while holding the library's lock waits on
//! the list's reads.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};

use serde::{Deserialize, Serialize};
use tauri::Manager;
use vodscribe_core::db::Db;

use crate::AppHandle;
use crate::speech_model::Shown;
use crate::{AppState, CmdResult};

/// What a job makes.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    /// A clip's file (a snippet: cut, or rendered as an edit is once changed in the editor).
    Clip,
    /// A listed edit's video.
    Edit,
    /// A removed VOD's transcript, chat and files, erased.
    Erase,
    /// What an edit plays, transcribed: one job for all it asked for
    /// (`vods::transcribe_edit`). A VOD's own shows in its row.
    Transcribe,
    /// A file dropped on the window, received from the app it came from.
    Receive,
    /// The speech model, downloading, or its download failed.
    Model,
    /// Deno, which some YouTube VODs need, downloading.
    Deno,
    /// An ffmpeg or a Deno newer than the one here, downloading.
    Newer,
    /// The GPU add-on, downloading.
    Addon,
}

/// A queue whose running job reports its progress.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Queue {
    /// The clips' (`clips::Cutter`): clip and edit ids.
    Render,
    /// The erasures' (`vods::Sweeper`): VOD ids.
    Erase,
}

/// A job as the page shows it.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub(crate) struct Job {
    kind: Kind,
    /// The clip's or edit's id (the entry's it was asked from, for a
    /// transcription); the VOD's, for an erasure; the file's own
    /// (`receive`), for one received; which of the two, for a newer tool.
    id: i64,
    /// The clip's or edit's title; the VOD's, for an erasure; the file's name.
    label: String,
    /// Begun: the one each queue is at.
    running: bool,
    /// How far it is, 0..1; None while that isn't known (waiting, or just begun).
    progress: Option<f64>,
    /// Why it failed: a download transcriptions wait for, which stays in the
    /// list till it's begun again or canceled.
    error: Option<String>,
    /// Transcriptions wait for it: the speech model's download or the GPU
    /// add-on's, with nothing here that can transcribe.
    awaited: bool,
}

pub(crate) struct JobList {
    word: Mutex<Option<Sender<()>>>,
    /// The progress of each queue's running job, by its id.
    rendering: Mutex<Option<Reported>>,
    erasing: Mutex<Option<Reported>>,
    /// The progress of the edit's request being transcribed, by the edit's id.
    transcribing: Mutex<Option<Reported>>,
    /// Whether the list may show a transcription: from the first time one
    /// was asked from an edit. Till then no word is sent for them.
    transcribes: AtomicBool,
    /// Its thread, for `close` to wait for.
    #[cfg(test)]
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

/// A running job's id and how far it is (NaN: not known yet).
type Reported = (i64, f64);

impl JobList {
    pub(crate) fn new() -> Self {
        JobList {
            word: Mutex::default(),
            rendering: Mutex::default(),
            erasing: Mutex::default(),
            transcribing: Mutex::default(),
            transcribes: AtomicBool::default(),
            #[cfg(test)]
            thread: Mutex::default(),
        }
    }

    /// Starts the thread that sends the list as it changes.
    pub(crate) fn run(&self, app: AppHandle) -> anyhow::Result<()> {
        let (word, heard) = mpsc::channel();
        *self.word.lock().unwrap() = Some(word);
        let thread = std::thread::Builder::new().name("job-list".into()).spawn(move || send_changes(&app, heard))?;
        #[cfg(test)]
        {
            *self.thread.lock().unwrap() = Some(thread);
        }
        #[cfg(not(test))]
        drop(thread);
        Ok(())
    }

    /// Ends the thread that sends the list, once its word is all sent, and
    /// waits for it (`Jobs::close`).
    #[cfg(test)]
    pub(crate) fn close(&self) {
        self.word.lock().unwrap().take();
        if let Some(thread) = self.thread.lock().unwrap().take() {
            let _ = thread.join();
        }
    }

    fn progress(&self, queue: Queue) -> &Mutex<Option<Reported>> {
        match queue {
            Queue::Render => &self.rendering,
            Queue::Erase => &self.erasing,
        }
    }
}

/// Word that the list may have changed: a queue's jobs, or which is running.
pub(crate) fn changed(app: &AppHandle) {
    if let Some(state) = app.try_state::<AppState>()
        && let Some(word) = &*state.job_list.word.lock().unwrap()
    {
        let _ = word.send(());
    }
}

/// The job `id` running on `queue` has begun: no progress known yet.
pub(crate) fn begun(app: &AppHandle, queue: Queue, id: i64) {
    if let Some(state) = app.try_state::<AppState>() {
        *state.job_list.progress(queue).lock().unwrap() = Some((id, f64::NAN));
    }
}

/// How far (0..1) job `id` on the clips' queue is along, if it's the one
/// running and that's known.
pub(crate) fn progress_of(app: &AppHandle, id: i64) -> Option<f64> {
    let state = app.try_state::<AppState>()?;
    let running = *state.job_list.rendering.lock().unwrap();
    running.filter(|&(job, along)| job == id && along.is_finite()).map(|(_, along)| along)
}

/// The job `id` running on the clips' queue is `progress` (0..1) along.
pub(crate) fn progressed(app: &AppHandle, id: i64, progress: f64) {
    progressed_on(app, Queue::Render, id, progress);
}

/// The job `id` running on `queue` is `progress` (0..1) along.
pub(crate) fn progressed_on(app: &AppHandle, queue: Queue, id: i64, progress: f64) {
    if let Some(state) = app.try_state::<AppState>() {
        *state.job_list.progress(queue).lock().unwrap() = Some((id, progress));
        changed(app);
    }
}

/// Word that VODs' requests changed: the edits being transcribed may have.
pub(crate) fn transcriptions_changed(app: &AppHandle, db: &Db) {
    let Some(state) = app.try_state::<AppState>() else { return };
    let transcribes = &state.job_list.transcribes;
    if !transcribes.load(Ordering::Relaxed) {
        if db.clips_transcribing().is_ok_and(|clips| clips.is_empty()) {
            return;
        }
        transcribes.store(true, Ordering::Relaxed);
    }
    changed(app);
}

/// How far the request being transcribed is, by the id of the edit it was
/// asked from; None once it's over.
pub(crate) fn transcribing(app: &AppHandle, along: Option<Reported>) {
    if let Some(state) = app.try_state::<AppState>() {
        *state.job_list.transcribing.lock().unwrap() = along;
        changed(app);
    }
}

/// Sends the list each time word comes that it may have changed, if it has.
fn send_changes(app: &AppHandle, heard: Receiver<()>) {
    let mut last = None;
    while heard.recv().is_ok() {
        // Word that came meanwhile is answered by this one list.
        while heard.try_recv().is_ok() {}
        let jobs = listed(app);
        if last.as_ref() != Some(&jobs) {
            crate::page::emit(app, "jobs", &jobs);
            last = Some(jobs);
        }
    }
}

/// The list as it is now.
fn listed(app: &AppHandle) -> Vec<Job> {
    let state = app.state::<AppState>();
    let render = state.clips.listed();
    let erase = state.sweeper.listed();
    let rendering = *state.job_list.rendering.lock().unwrap();
    let erasing = *state.job_list.erasing.lock().unwrap();
    // Read-only: never waits for the library's writes.
    let db = state.reads.lock().unwrap();
    let out = |id| state.clips.is_out(id);
    let mut jobs = arrange(render, erase, (rendering, erasing), |queue, id| describe(&db, queue, id, out));
    jobs.extend(edits_transcribed(&state, &db));
    jobs.extend(receiving(&state));
    jobs.extend(speech_model(&state));
    jobs.extend(deno(&state));
    jobs.extend(newer_tool(&state));
    jobs.extend(addon(&state));
    jobs
}

/// The edits with transcriptions of theirs waiting or running, as jobs: one
/// each, however many stretches it asked for, its progress that of the one
/// being transcribed.
fn edits_transcribed(state: &AppState, db: &Db) -> Vec<Job> {
    let clips = db.clips_transcribing().unwrap_or_else(|e| {
        eprintln!("the edits being transcribed: {e:#}");
        Vec::new()
    });
    if !clips.is_empty() {
        state.job_list.transcribes.store(true, Ordering::Relaxed);
    }
    let along = *state.job_list.transcribing.lock().unwrap();
    let progress =
        |id: i64, running: bool| along.filter(|&(of, _)| running && of == id).map(|(_, p)| p.clamp(0.0, 1.0));
    let job = |(id, label, running): (i64, String, bool)| Job {
        kind: Kind::Transcribe,
        id,
        label,
        running,
        progress: progress(id, running),
        error: None,
        awaited: false,
    };
    clips.into_iter().map(job).collect()
}

/// The speech model's download, as a job, while it's under way, and once it
/// has failed.
fn speech_model(state: &AppState) -> Option<Job> {
    let (running, progress, error) = match state.speech_model.listed()? {
        Shown::Downloading(progress) => (true, progress, None),
        Shown::Failed(why) => (false, None, Some(why)),
    };
    let awaited = !crate::speech_model::can_transcribe(&state.paths);
    Some(Job { kind: Kind::Model, id: 0, label: "Speech model".into(), running, progress, error, awaited })
}

/// Deno's download, as a job, while setup is at it behind the library
/// (`setup::downloading_deno`): named as setup's screen names it.
fn deno(state: &AppState) -> Option<Job> {
    if !crate::setup::downloading_deno(state) {
        return None;
    }
    // Not what setup last said of ffmpeg, before Deno's first bytes.
    let progress = state.setup.progress().filter(|p| p["item"] == "deno").and_then(|p| along(&p));
    let label = "YouTube helper".into();
    Some(Job { kind: Kind::Deno, id: 0, label, running: true, progress, error: None, awaited: false })
}

/// The download of an ffmpeg or a Deno newer than the one here, as a job, while
/// it's under way.
fn newer_tool(state: &AppState) -> Option<Job> {
    let crate::newer_tools::Listed { id, label, progress } = state.newer_tools.listed()?;
    Some(Job { kind: Kind::Newer, id, label: label.into(), running: true, progress, error: None, awaited: false })
}

/// The GPU add-on's download, as a job, while it's under way, how far it is
/// by bytes across its files; and once it has failed, where transcriptions
/// wait for it (`setup::settle_addon`).
fn addon(state: &AppState) -> Option<Job> {
    let error = state.gpu.failed();
    let running = error.is_none();
    if running && !state.gpu.installing() {
        return None;
    }
    let progress = state.gpu.progress().filter(|_| running).and_then(|p| along(&p));
    let awaited = crate::setup::addon_awaited(&state.paths);
    Some(Job { kind: Kind::Addon, id: 0, label: "GPU add-on".into(), running, progress, error, awaited })
}

/// How far an install is, 0..1, by the bytes its progress `p` gives
/// (`Install::progress`).
fn along(p: &serde_json::Value) -> Option<f64> {
    let total = p["total"].as_f64().filter(|t| *t > 0.0)?;
    Some((p["done"].as_f64()? / total).clamp(0.0, 1.0))
}

/// The files being received, as jobs: each running.
fn receiving(state: &AppState) -> Vec<Job> {
    let listed = state.receives.listed().into_iter();
    let job = |(id, label, progress)| Job {
        kind: Kind::Receive,
        id,
        label,
        running: true,
        progress,
        error: None,
        awaited: false,
    };
    listed.map(job).collect()
}

/// What job `id` on `queue` makes and what it's called; None if it's gone,
/// or if it's a clip made only for a drag out of the window that's still in
/// the window's drag (not `out`: let go on another app), which is seen only
/// once it's been let go there (Cancel then refuses it).
pub(crate) fn describe(db: &Db, queue: Queue, id: i64, out: impl Fn(i64) -> bool) -> Option<(Kind, String)> {
    match queue {
        Queue::Render => match db.is_snippet(id).ok()?? {
            true => {
                let clip = db.clip(id).ok()??;
                (clip.shown || out(id)).then_some((Kind::Clip, clip.title))
            }
            false => Some((Kind::Edit, db.clip_title(id).ok()??)),
        },
        Queue::Erase => Some((Kind::Erase, db.vod(id).ok()??.info.title)),
    }
}

/// Running and waiting ids on each queue (`Cutter::listed`, `Sweeper::listed`).
type Listed = (Option<i64>, Vec<i64>);

/// The list: the clips' queue, its running job then those waiting, then the
/// erasures the same way; each job once (one asked for again while it runs
/// is made again after: it's the same job to see), those `describe` doesn't
/// find left out (gone meanwhile). `progress` is each queue's running job's.
fn arrange(
    render: Listed,
    erase: Listed,
    progress: (Option<Reported>, Option<Reported>),
    describe: impl Fn(Queue, i64) -> Option<(Kind, String)>,
) -> Vec<Job> {
    let mut jobs: Vec<Job> = Vec::new();
    for (queue, (running, waiting), progress) in
        [(Queue::Render, render, progress.0), (Queue::Erase, erase, progress.1)]
    {
        let all = running.map(|id| (id, true)).into_iter().chain(waiting.into_iter().map(|id| (id, false)));
        let mut seen = Vec::new();
        for (id, running) in all {
            if seen.contains(&id) {
                continue;
            }
            seen.push(id);
            let Some((kind, label)) = describe(queue, id) else { continue };
            let progress =
                progress.filter(|&(of, p)| running && of == id && p.is_finite()).map(|(_, p)| p.clamp(0.0, 1.0));
            jobs.push(Job { kind, id, label, running, progress, error: None, awaited: false });
        }
    }
    jobs
}

/// The jobs as they are, for the page's first look (then `jobs` news).
#[tauri::command]
pub(crate) async fn list_jobs(app: AppHandle) -> CmdResult<Vec<Job>> {
    // Asked before an update too, which may be the cure on the screen shown
    // when the library can't be opened: there's none under way then.
    if app.try_state::<AppState>().is_none() {
        return Ok(Vec::new());
    }
    tauri::async_runtime::spawn_blocking(move || listed(&app)).await.map_err(crate::err)
}

/// Puts the clips and edits waiting in the order of `ids`, as dragged in
/// the list, and keeps that order for a start after a quit.
#[tauri::command]
pub(crate) async fn reorder_jobs(app: AppHandle, ids: Vec<i64>) -> CmdResult<()> {
    app.state::<AppState>().clips.reorder(&ids);
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        state.clips.keep_order(&state.db.lock().unwrap());
    })
    .await
    .map_err(crate::err)
}

/// Cancels a job from the list: a clip or edit is taken out of the queue or
/// stopped (`Cutter::cancel_job`); an erasure is stopped, what's left of the
/// VOD erased at the next start (`Sweeper::cancel`); an edit's transcription
/// ends, its lines so far kept, but for its parts paused or failed, which
/// aren't in the job (`vods::cancel_asked_by`); a file being received
/// stops, and what came of it goes (`Receives::cancel`); the speech model's
/// download stops, or is given up once it has failed, and what it had goes
/// (`speech_model::cancel`), as the GPU add-on's does (`setup::cancel_addon`);
/// Deno's stops, and begins again at the next start (`setup::begin_deno`); a
/// newer ffmpeg's or Deno's stops, and the one here stays (`newer_tools::cancel`).
#[tauri::command]
pub(crate) async fn cancel_job(app: AppHandle, kind: Kind, id: i64) -> CmdResult<()> {
    let state = app.state::<AppState>();
    match kind {
        Kind::Clip | Kind::Edit => state.clips.cancel_job(&app, id),
        Kind::Erase => state.sweeper.cancel(id),
        Kind::Transcribe => crate::vods::cancel_asked_by(&app, &state.db.lock().unwrap(), id, |s| !s.is_stopped()),
        Kind::Receive => {
            if state.receives.cancel(id) {
                changed(&app);
            }
        }
        Kind::Model => {
            let app = app.clone();
            let cancel = move || crate::speech_model::cancel(&app);
            tauri::async_runtime::spawn_blocking(cancel).await.map_err(crate::err)?;
        }
        Kind::Deno => state.setup.cancel(),
        Kind::Newer => crate::newer_tools::cancel(&state, id),
        Kind::Addon => {
            let app = app.clone();
            let cancel = move || crate::setup::cancel_addon(&app);
            tauri::async_runtime::spawn_blocking(cancel).await.map_err(crate::err)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
