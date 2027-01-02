//! The background queue, in two stages on their own threads: one downloads
//! while the other transcribes, so a stretch can download while another is
//! transcribed. Each stage runs one request (`stretches`) at a time, in the
//! order they were asked for. The queue is the library itself, so it
//! survives a quit.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use tauri::Manager;
use vodscribe_core::db::{Db, Status, Unsaved, Vod, unsaved};
use vodscribe_core::pipeline::{Transcription, WorkerSpec};
use vodscribe_core::settings::{Device, Settings};
use vodscribe_core::stretches::Stretch;
use vodscribe_core::{Paths, fetch, gpu, model, pipeline, tools};

use crate::AppHandle;

const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);
/// How long until the end of a job the library didn't take is written again.
const FINISH_AGAIN: Duration = Duration::from_secs(1);
/// How long until a request nothing could be saved for is begun again (`run`):
/// each time costs the worker's start, and room made on a disk gives no news.
const SAVE_AGAIN: Duration = Duration::from_secs(60);
/// How long until the queue is looked at again after the library couldn't be
/// read for it (`run`): no news tells that it can be.
const LOOK_AGAIN: Duration = if cfg!(test) { Duration::from_millis(100) } else { Duration::from_secs(2) };
/// How many downloaded requests may wait for the transcriber before the
/// downloader pauses, so finished audio doesn't pile up on disk.
const MAX_READY: usize = 2;
/// How long a site that couldn't be reached is left alone before the next try,
/// twice as long after each that fails too, to `LONGEST_AWAY`.
const FIRST_AWAY: Duration = Duration::from_secs(30);
const LONGEST_AWAY: Duration = Duration::from_secs(5 * 60);

/// Why a running job was stopped, from the least to the most final.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stop {
    /// Keep the partial download and transcript; resume later.
    Pause,
    /// End the request, keeping the lines it wrote; its audio goes.
    Cancel,
}

struct Job {
    stretch_id: i64,
    vod_id: i64,
    flag: Arc<AtomicBool>,
    reason: Arc<Mutex<Option<Stop>>>,
    /// Its work is over, its files let go of, but the library hasn't taken
    /// how it ended yet (`run`).
    over: bool,
}

/// Queue state shared by the stages and the commands. Stages pick and
/// register a job under this lock, and commands that stop or change a
/// request take it too, so a command can't slip in between the two.
struct Queue {
    jobs: Vec<Job>,
    /// While set, stages start nothing new (see `Worker::hold`), and from `Worker::start` to `Worker::run`.
    held: bool,
    /// Ended (`Worker::close`): the stages' threads stop.
    closed: bool,
    /// The sites that couldn't be reached when last tried.
    away: Vec<Away>,
}

/// A site that couldn't be reached (`fetch::is_offline`): no network, most
/// often. Its requests wait in their places, rather than fail one after
/// another for a reason that isn't theirs, and one of them is tried now and
/// then until the site answers.
struct Away {
    /// `VodInfo::platform`.
    site: String,
    /// When it was last tried, and how long it's left from then.
    tried: Instant,
    wait: Duration,
    /// The requests tried since it last answered, so that each has its turn: one
    /// whose video alone can't be reached mustn't keep back the rest.
    requests: Vec<i64>,
}

impl Away {
    /// How long from `now` until it's tried again; none left once it's time.
    fn left(&self, now: Instant) -> Duration {
        self.wait.saturating_sub(now.saturating_duration_since(self.tried))
    }
}

impl Queue {
    /// How long until one of the sites away is tried again; None with none
    /// waiting for its time.
    fn next_try(&self, now: Instant) -> Option<Duration> {
        self.away.iter().map(|away| away.left(now)).filter(|left| !left.is_zero()).min()
    }

    /// Request `id`'s download, from `site`, ended with `result`: notes
    /// whether the site could be reached. Returns the requests that waited
    /// for it, if it's back.
    fn heard(&mut self, site: &str, id: i64, result: &Result<()>, now: Instant) -> Vec<i64> {
        let known = self.away.iter().position(|away| away.site == site);
        match (result, known) {
            (Err(e), Some(n)) if fetch::is_offline(e) => {
                let away = &mut self.away[n];
                (away.tried, away.wait) = (now, (away.wait * 2).clamp(FIRST_AWAY, LONGEST_AWAY));
                // Each has had its turn: round again.
                if away.requests.contains(&id) {
                    away.requests.clear();
                }
                away.requests.push(id);
            }
            (Err(e), None) if fetch::is_offline(e) => {
                self.away.push(Away { site: site.into(), tried: now, wait: FIRST_AWAY, requests: vec![id] });
            }
            // Nothing that says the site's back: it was stopped, or the disk
            // is full, or the site won't give this one. The next is tried now.
            (Err(_), _) => {}
            // It came from there.
            (Ok(()), Some(n)) => return self.away.swap_remove(n).requests,
            (Ok(()), None) => {}
        }
        Vec::new()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Download,
    Transcribe,
}

pub struct Worker {
    wakes: Mutex<[Sender<()>; 2]>,
    queue: Arc<Mutex<Queue>>,
    /// The graphics card is transcribing for us now (`on_card`).
    on_card: Arc<AtomicBool>,
    /// The stages' threads, for `close` to wait for.
    #[cfg(test)]
    threads: Mutex<Vec<std::thread::JoinHandle<()>>>,
    /// For the tests: the next `control` or `control_vod` waits here, the
    /// queue locked (`holds_next_control`).
    #[cfg(test)]
    held_control: Mutex<Option<vodscribe_core::testkit::Gate>>,
}

/// Keeps the queue held until dropped; see `Worker::hold`.
pub struct Hold<'a>(&'a Worker);

impl Drop for Hold<'_> {
    fn drop(&mut self) {
        self.0.queue.lock().unwrap().held = false;
        self.0.wake();
    }
}

impl Worker {
    /// Starts the stages held: they start nothing until `run`, which comes
    /// once the app's state is managed, since a job reads it (`emit_vod`)
    /// and a job left from last time is there to start at once.
    pub fn start(app: AppHandle, paths: Paths) -> Result<Self> {
        let queue = Arc::new(Mutex::new(Queue { jobs: Vec::new(), held: true, closed: false, away: Vec::new() }));
        let on_card = Arc::new(AtomicBool::new(false));
        #[cfg(test)]
        let mut threads = Vec::new();
        let (dl_tx, dl_rx) = mpsc::channel();
        let (tr_tx, tr_rx) = mpsc::channel();
        for (stage, rx) in [(Stage::Download, dl_rx), (Stage::Transcribe, tr_rx)] {
            let ctx = Ctx {
                app: app.clone(),
                db: Db::open_in(&paths)?,
                paths: paths.clone(),
                queue: queue.clone(),
                on_card: on_card.clone(),
                wake_other: match stage {
                    Stage::Download => tr_tx.clone(),
                    Stage::Transcribe => dl_tx.clone(),
                },
                turn: None,
            };
            let name = match stage {
                Stage::Download => "download",
                Stage::Transcribe => "transcribe",
            };
            let thread = std::thread::Builder::new().name(name.into()).spawn(move || {
                crate::library::own_work();
                run(stage, ctx, rx)
            })?;
            #[cfg(test)]
            threads.push(thread);
            #[cfg(not(test))]
            drop(thread);
        }
        Ok(Self {
            wakes: Mutex::new([dl_tx, tr_tx]),
            queue,
            on_card,
            #[cfg(test)]
            threads: Mutex::new(threads),
            #[cfg(test)]
            held_control: Mutex::default(),
        })
    }

    /// Lets the stages start jobs; see `start`.
    pub fn run(&self) {
        self.queue.lock().unwrap().held = false;
        self.wake();
    }

    /// `run`, once `gate` opens: for a test, the stages starting late, as
    /// on a busy start (`testkit::Folder::holds_worker_start`).
    #[cfg(test)]
    pub(crate) fn run_at(&self, gate: vodscribe_core::testkit::Gate) {
        let (queue, wakes) = (self.queue.clone(), self.wakes.lock().unwrap().clone());
        std::thread::spawn(move || {
            gate.wait();
            queue.lock().unwrap().held = false;
            for tx in wakes.iter() {
                let _ = tx.send(());
            }
        });
    }

    /// Ends both stages for good: nothing new starts, what's running is
    /// paused, and their threads end; returns once they have. For the tests'
    /// app (`testkit`), which ends with its test.
    #[cfg(test)]
    pub(crate) fn close(&self) {
        {
            let mut queue = self.queue.lock().unwrap();
            (queue.held, queue.closed) = (true, true);
            for job in &queue.jobs {
                job.stop(Stop::Pause);
            }
        }
        self.wake();
        for thread in self.threads.lock().unwrap().drain(..) {
            let _ = thread.join();
        }
    }

    /// Whether a VOD is being transcribed with the graphics card now: what
    /// it has free is then without what we take of it.
    pub fn on_card(&self) -> bool {
        self.on_card.load(Ordering::Relaxed)
    }

    /// Tells both stages to look for work.
    pub fn wake(&self) {
        for tx in self.wakes.lock().unwrap().iter() {
            let _ = tx.send(());
        }
    }

    /// `wake`, for something the user asked for: a site that couldn't be
    /// reached is tried again now, not once its wait is up.
    pub fn asked(&self) {
        for away in &mut self.queue.lock().unwrap().away {
            away.wait = Duration::ZERO;
        }
        self.wake();
    }

    /// Stops new jobs from starting, pauses the running ones, and waits up to
    /// `timeout` for them to exit; one whose end is still to be written has
    /// (Repair may be what makes room for it on the disk). The queue stays
    /// held until the returned guard is dropped, so nothing starts while e.g.
    /// files are deleted.
    pub fn hold(&self, timeout: Duration) -> Result<Hold<'_>> {
        {
            let mut queue = self.queue.lock().unwrap();
            queue.held = true;
            for job in queue.jobs.iter().filter(|job| !job.over) {
                job.stop(Stop::Pause);
            }
        }
        let hold = Hold(self);
        let deadline = Instant::now() + timeout;
        while self.queue.lock().unwrap().jobs.iter().any(|job| !job.over) {
            if Instant::now() >= deadline {
                anyhow::bail!("Something was still running. Try again in a moment.");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(hold)
    }

    /// Stops new jobs from starting, without touching running ones, until the
    /// guard is dropped. Also returns the requests the stages are working on,
    /// so the caller can check what's running with nothing new slipping in.
    pub fn hold_starts(&self) -> (Hold<'_>, Vec<i64>) {
        let mut queue = self.queue.lock().unwrap();
        queue.held = true;
        let running = queue.jobs.iter().map(|j| j.stretch_id).collect();
        (Hold(self), running)
    }

    /// For the tests: the next `control` or `control_vod` waits at `gate`
    /// with the queue locked, once, so a test sees which locks it holds.
    #[cfg(test)]
    pub(crate) fn holds_next_control(&self, gate: &vodscribe_core::testkit::Gate) {
        *self.held_control.lock().unwrap() = Some(gate.clone());
    }

    /// The queue's lock, for `control` and `control_vod`.
    fn lock_to_control(&self) -> std::sync::MutexGuard<'_, Queue> {
        let queue = self.queue.lock().unwrap();
        #[cfg(test)]
        if let Some(gate) = self.held_control.lock().unwrap().take() {
            gate.wait();
        }
        queue
    }

    /// Applies `reason` to request `stretch_id`. If a stage is running it,
    /// the stage is told to stop and finishes the stop itself; otherwise
    /// `idle` runs, with the queue locked so no stage can start it meanwhile.
    /// Returns whether a stage was running it. A caller whose `idle` uses
    /// the library takes the library's lock first, then calls this: the
    /// library's lock before the queue's, everywhere (an erasure holds the
    /// library and then controls its VOD, `vods::erase_unused`).
    pub fn control(&self, stretch_id: i64, reason: Stop, idle: impl FnOnce() -> Result<()>) -> Result<bool> {
        let queue = self.lock_to_control();
        if let Some(job) = queue.jobs.iter().find(|j| j.stretch_id == stretch_id) {
            job.stop(reason);
            return Ok(true);
        }
        idle()?;
        Ok(false)
    }

    /// Applies `reason` to every running request of VOD `vod_id` (the
    /// stages finish those stops themselves), then runs `idle` with the
    /// running ones' ids, with the queue locked so no stage can start
    /// another of the VOD's meanwhile: it does to the rest what's wanted.
    /// Returns whether a stage was running one. The library's lock is
    /// taken before this, as for `control`.
    pub fn control_vod(&self, vod_id: i64, reason: Stop, idle: impl FnOnce(&[i64]) -> Result<()>) -> Result<bool> {
        self.control_vod_but(vod_id, reason, &[], idle)
    }

    /// `control_vod`, less the requests `spared` (another entry's, going on
    /// as the VOD is removed): one of those running isn't stopped, nor
    /// given to `idle`, nor counted.
    pub fn control_vod_but(
        &self,
        vod_id: i64,
        reason: Stop,
        spared: &[i64],
        idle: impl FnOnce(&[i64]) -> Result<()>,
    ) -> Result<bool> {
        let queue = self.lock_to_control();
        let mut running = Vec::new();
        for job in queue.jobs.iter().filter(|j| j.vod_id == vod_id && !spared.contains(&j.stretch_id)) {
            job.stop(reason);
            running.push(job.stretch_id);
        }
        idle(&running)?;
        Ok(!running.is_empty())
    }

    /// For the e2e tests (readd-stuck.mjs): VOD `vod_id` has work running
    /// that doesn't stop when told, for `busy` (`busy_while`).
    #[cfg(feature = "e2e")]
    pub fn e2e_busy(&self, vod_id: i64, busy: Duration) {
        self.busy_while(vod_id, move || std::thread::sleep(busy));
    }

    /// For the tests: VOD `vod_id` has work running that doesn't stop when
    /// told, till `busy` returns, as a download stuck on the network would
    /// (`e2e_busy`; a unit test's ends when the test says,
    /// `TestApp::busy_till`). A job of no request, which no stage runs.
    #[cfg(any(test, feature = "e2e"))]
    pub fn busy_while(&self, vod_id: i64, busy: impl FnOnce() + Send + 'static) {
        let flag = Arc::new(AtomicBool::new(false));
        let job = Job { stretch_id: -1, vod_id, flag: flag.clone(), reason: Arc::default(), over: false };
        self.queue.lock().unwrap().jobs.push(job);
        let queue = self.queue.clone();
        std::thread::spawn(move || {
            busy();
            queue.lock().unwrap().jobs.retain(|j| !Arc::ptr_eq(&j.flag, &flag));
        });
    }
}

impl Job {
    /// Stops the job for `reason`, unless it's already stopping for a more
    /// final one: clearing the cache pauses every job, which mustn't turn a
    /// cancel on its way into a pause.
    fn stop(&self, reason: Stop) {
        let mut current = self.reason.lock().unwrap();
        *current = (*current).max(Some(reason));
        self.flag.store(true, Ordering::Relaxed);
    }
}

struct Ctx {
    app: AppHandle,
    db: Db,
    paths: Paths,
    queue: Arc<Mutex<Queue>>,
    /// `Worker::on_card`, set by the stage that transcribes.
    on_card: Arc<AtomicBool>,
    wake_other: Sender<()>,
    /// The job's turn at its VOD's kept video file, if it downloads that
    /// (videos.rs `turn_to_transcribe`): held till the job is finished.
    turn: Option<crate::videos::Turn>,
}

impl Ctx {
    fn emit_vod(&self, id: i64) {
        let _ = crate::emit_vod(&self.app, &self.db, id);
    }

    /// Tells the page of VOD `id` that its request waits, and why, in the
    /// place of its note: nothing can be saved, that neither.
    fn emit_waiting(&self, id: i64, why: Unsaved) {
        let note = match why {
            Unsaved::Full => "The disk is full. This goes on once there's room.",
            Unsaved::ReadOnly => "The disk can't be written to. This goes on once it can.",
        };
        let _ = crate::emit_vod_noting(&self.app, &self.db, id, Some(note));
    }
}

fn run(stage: Stage, mut ctx: Ctx, rx: Receiver<()>) {
    // Whether a request passed over (`Picked::passed`) was told of since the last wake.
    let mut told = false;
    // Whether the last look at the queue failed: that's no empty queue.
    let mut failed = false;
    loop {
        // Pick and register the job in one step; see `Queue`.
        let (picked, passed, next_try) = {
            let mut queue = ctx.queue.lock().unwrap();
            if queue.closed {
                return;
            }
            let next = if queue.held { Ok(Picked::default()) } else { next_job(stage, &ctx, &queue.away) };
            // Said once, not at every look till it can be read.
            if let Err(e) = &next
                && !failed
            {
                eprintln!("queue: {e:#}");
            }
            failed = next.is_err();
            let next = next.unwrap_or_default();
            let picked = next
                .job
                // The download stage marks a request Ready a moment before it lets
                // go of it; the other stage's wake follows.
                .filter(|(_, stretch, _)| queue.jobs.iter().all(|j| j.stretch_id != stretch.id))
                .map(|(vod, stretch, turn)| {
                    let flag = Arc::new(AtomicBool::new(false));
                    let reason = Arc::new(Mutex::new(None));
                    queue.jobs.push(Job {
                        stretch_id: stretch.id,
                        vod_id: vod.id,
                        flag: flag.clone(),
                        reason: reason.clone(),
                        over: false,
                    });
                    (vod, stretch, turn, flag, reason)
                });
            let waits = stage == Stage::Download && !queue.away.is_empty();
            let next_try = waits.then(|| queue.next_try(crate::system::now(&ctx.app))).flatten();
            (picked, next.passed, next_try)
        };
        let Some((vod, stretch, turn, flag, reason)) = picked else {
            if passed && !told {
                // A test holds it here once (`TestApp::holds_video_waits`).
                told = true;
                #[cfg(test)]
                crate::testkit::video_waits(&ctx.app);
                continue;
            }
            // A test holds it here (`TestApp::holds_failed_looks`).
            #[cfg(test)]
            if failed && stage == Stage::Download {
                crate::testkit::look_failed(&ctx.app);
            }
            // Sleep until something is queued, a stage finishes, setup
            // completes, the speech model is in, a turn one was passed over
            // for is done, or it's time to try a site that couldn't be
            // reached, or to look again at a queue that couldn't be read.
            let next_try = [next_try, failed.then_some(LOOK_AGAIN)].into_iter().flatten().min();
            let woken = match next_try {
                Some(wait) => rx.recv_timeout(wait),
                None => rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected),
            };
            if woken == Err(mpsc::RecvTimeoutError::Disconnected) {
                return;
            }
            told = false;
            continue;
        };
        ctx.turn = turn;

        // Gone already (a VOD removed with its video and added back is
        // listed again, not gone: `Db::add_vod`), it isn't erased under it.
        let was_gone = ctx.db.is_gone(vod.id).unwrap_or(true);
        // Looked at before it has what it needs.
        let asks_site = stage == Stage::Download && from_site(&ctx.db, &vod);
        let mut progress = 0.0;
        let result = match stage {
            Stage::Download => download(&mut ctx, &vod, &stretch, &flag, &mut progress),
            Stage::Transcribe => transcribe(&mut ctx, &vod, &stretch, &flag, &mut progress),
        };
        // The requests that waited for its site, now that it answered.
        let mut waited = Vec::new();
        if asks_site {
            let now = crate::system::now(&ctx.app);
            waited = ctx.queue.lock().unwrap().heard(&vod.info.platform, stretch.id, &result, now);
        }
        // Finish and unregister under the queue lock, so a stop can't land
        // after its reason has been read. An end the library doesn't take
        // (the disk full, another program writing to it) is written again
        // till it does: unregistered before, the request would go on saying
        // it's transcribing, with nothing running it for a stop to reach. No
        // other job could be recorded meanwhile either.
        let mut tried = false;
        let waits = loop {
            let refused = {
                let mut queue = ctx.queue.lock().unwrap();
                if tried && queue.closed {
                    return;
                }
                let stop = *reason.lock().unwrap();
                let finished = finish(stage, &ctx.db, &ctx.paths, stretch.id, &result, stop, progress)
                    .and_then(|()| if was_gone { Ok(()) } else { forget_if_erased(&ctx.db, vod.id) });
                let finished = finished.and_then(|()| match stage {
                    Stage::Transcribe => end_others_met(&ctx.db, &ctx.paths, vod.id, &queue),
                    Stage::Download => Ok(()),
                });
                let Err(e) = finished else {
                    queue.jobs.retain(|j| !Arc::ptr_eq(&j.flag, &flag));
                    break result.as_ref().err().filter(|_| stop.is_none()).and_then(unsaved);
                };
                for job in queue.jobs.iter_mut().filter(|j| Arc::ptr_eq(&j.flag, &flag)) {
                    job.over = true;
                }
                e
            };
            if !tried {
                eprintln!("queue: {refused:#}");
                if let Some(why) = unsaved(&refused) {
                    ctx.emit_waiting(vod.id, why);
                }
            }
            tried = true;
            // Or as soon as there's news: the next job is looked for after
            // this one's end in any case.
            if rx.recv_timeout(FINISH_AGAIN) == Err(mpsc::RecvTimeoutError::Disconnected) {
                return;
            }
        };
        if stage == Stage::Transcribe && stretch.asked_by.is_some() {
            crate::job_list::transcribing(&ctx.app, None);
        }
        // Its files dealt with (`cancel`): Play's download may write them now.
        ctx.turn = None;
        // Nothing could be saved, so it's back in its queue (`finish`): begun
        // again after a while, or as soon as there's news. The other stage
        // has none from this: woken, it would wake this one.
        if let Some(why) = waits {
            ctx.emit_waiting(vod.id, why);
            if rx.recv_timeout(SAVE_AGAIN) == Err(mpsc::RecvTimeoutError::Disconnected) {
                return;
            }
            continue;
        }
        ctx.emit_vod(vod.id);
        // They wait for their turn alone now.
        for id in waited {
            if let Ok(Some(vod_id)) = ctx.db.site_answered(id) {
                ctx.emit_vod(vod_id);
            }
        }
        let _ = ctx.wake_other.send(());
    }
}

/// What a stage's look for its next request found.
#[derive(Default)]
struct Picked {
    /// The request, its VOD, and its turn at the VOD's kept video file if it
    /// downloads that.
    job: Option<(Vod, Stretch, Option<crate::videos::Turn>)>,
    /// One was passed over: Play's download writes the file it would.
    passed: bool,
}

/// Whether VOD `vod`'s sound is still to come from its site: there's no
/// file of it here (`pipeline::audio_for`).
fn from_site(db: &Db, vod: &Vod) -> bool {
    let here = |file: Result<Option<String>>| file.ok().flatten().is_some_and(|p| std::path::Path::new(&p).is_file());
    vod.source_path.is_none() && !here(db.media_path(vod.id)) && !here(db.audio_path(vod.id))
}

/// The requests that wait for a site in `away`: all of its own, but for one
/// once it's time to try it again, the first not tried yet since it last
/// answered.
fn kept_back(ctx: &Ctx, away: &[Away]) -> Result<Vec<i64>> {
    if away.is_empty() {
        return Ok(Vec::new());
    }
    let mut waiting = vec![Vec::new(); away.len()];
    ctx.db.next_stretch_where(Status::Queued, false, |vod, stretch| {
        if let Some(n) = away.iter().position(|away| away.site == vod.info.platform)
            && from_site(&ctx.db, vod)
        {
            waiting[n].push(stretch.id);
        }
        false
    })?;
    let now = crate::system::now(&ctx.app);
    for (away, waiting) in away.iter().zip(&mut waiting) {
        if away.left(now).is_zero() && !waiting.is_empty() {
            waiting.remove(waiting.iter().position(|id| !away.requests.contains(id)).unwrap_or(0));
        }
    }
    Ok(waiting.concat())
}

/// The next request for `stage`, the sites `away` left alone till it's time.
fn next_job(stage: Stage, ctx: &Ctx, away: &[Away]) -> Result<Picked> {
    let bin = ctx.paths.bin();
    if tools::find_ffmpeg(&bin).is_none() {
        return Ok(Picked::default());
    }
    // Without the video downloader, only local files can be fetched; online VODs wait.
    // (Only looked for: `download` finds its JavaScript runtime, which may hang,
    // and the queue is locked here.)
    let has_yt_dlp = tools::yt_dlp_path(&bin).is_some();
    match stage {
        Stage::Download => {
            if ctx.db.count_stretches(Status::Ready)? >= MAX_READY {
                return Ok(Picked::default());
            }
            // All of a VOD from a site without its own player downloads its
            // video, into the file Play's download writes: it begins with its
            // turn at that file, and while Play's download has it, waits in
            // its place as the next request goes ahead (videos.rs `try_turn`).
            let (mut turn, mut passed) = (None, false);
            let kept_back = kept_back(ctx, away)?;
            let found = ctx.db.next_stretch_where(Status::Queued, !has_yt_dlp, |vod, stretch| {
                if kept_back.contains(&stretch.id) {
                    return false;
                }
                if !(stretch.is_whole() && vod.source_path.is_none() && pipeline::keeps_video(&vod.info.platform)) {
                    return true;
                }
                turn = crate::videos::turn_to_transcribe(&ctx.app, vod.id);
                passed |= turn.is_none();
                turn.is_some()
            })?;
            Ok(Picked { job: found.map(|(vod, stretch)| (vod, stretch, turn)), passed })
        }
        Stage::Transcribe => {
            // What transcribes is on its way (speech_model.rs), or canceled:
            // those downloaded wait for it. One the card didn't take waits
            // for the processor's model.
            if !crate::speech_model::can_transcribe(&ctx.paths) {
                return Ok(Picked::default());
            }
            let processor = model::is_here(&ctx.paths.models());
            let found = ctx.db.next_stretch_where(Status::Ready, false, |_, s| processor || s.refused().is_none())?;
            Ok(Picked { job: found.map(|(v, s)| (v, s, None)), passed: false })
        }
    }
}

/// Records how a job ended: success, a stop the user asked for, or an error,
/// but for one of nothing being saved for now (`unsaved`): its request is back
/// in the stage's queue. Failing, it can be called again.
fn finish(
    stage: Stage,
    db: &Db,
    paths: &Paths,
    stretch_id: i64,
    result: &Result<()>,
    stop: Option<Stop>,
    progress: f64,
) -> Result<()> {
    match (result, stop) {
        // A transcript finished before the stop took effect is kept: once
        // done it's no request any more (`Db::finish_stretch`), so neither
        // finds one. A request sent back to download is one still.
        (_, Some(Stop::Pause)) => db.set_stretch_status(stretch_id, Status::Paused, progress, None)?,
        (_, Some(Stop::Cancel)) => cancel(db, paths, stretch_id)?,
        (Ok(()), None) => {}
        // Stopped without a recorded reason: keep the work, as a pause would.
        (Err(e), None) if vodscribe_core::is_canceled(e) => {
            db.set_stretch_status(stretch_id, Status::Paused, progress, None)?
        }
        // Its site couldn't be reached (`Away`): it waits in its place, saying so.
        (Err(e), None) if stage == Stage::Download && fetch::is_offline(e) => {
            db.set_stretch_status(stretch_id, Status::Queued, 0.0, Some(fetch::NO_CONNECTION))?
        }
        (Err(e), None) if unsaved(e).is_some() => {
            let queued = match stage {
                Stage::Download => Status::Queued,
                Stage::Transcribe => Status::Ready,
            };
            db.set_stretch_status(stretch_id, queued, 0.0, None)?
        }
        // The card didn't take it, and the processor's model isn't here: the
        // user says what next. Asked for meanwhile, it waits for that.
        (Err(e), None) if let Some(why) = e.downcast_ref::<Refused>() => {
            let models = paths.models();
            let asked = model::is_here(&models) || model::was_asked(&models);
            let status = if asked { Status::Ready } else { Status::Paused };
            db.set_stretch_status(stretch_id, status, progress, Some(&why.to_string()))?
        }
        // The VOD may have been deleted while running; ignore that case. (No
        // row to change is no error.)
        (Err(e), None) => db.set_stretch_status(stretch_id, Status::Error, 0.0, Some(&format!("{e:#}")))?,
    }
    Ok(())
}

/// After a job of VOD `vod_id` ended (`finish`), the VOD not gone as it
/// began: if it was erased meanwhile (out of the list and gone, its work
/// slow to stop as it was removed with its video: `vods::delete_vod`), what
/// the job wrote as it stopped goes too, its last lines and its stretch done
/// over lines erased, as the erasure clears them (`vods::erase_source`). In
/// one transaction, so an add back can't come between the look and the
/// clearing.
fn forget_if_erased(db: &Db, vod_id: i64) -> Result<()> {
    db.atomically(|db| {
        if db.vod(vod_id)?.is_some_and(|v| !v.listed) && db.is_gone(vod_id)? {
            db.clear_segments(vod_id)?;
            db.clear_stretches(vod_id)?;
        }
        Ok(())
    })
}

pub const NO_FFMPEG: &str = "ffmpeg isn't installed. VODscribe needs it to read and cut audio and video.";

/// Ends request `stretch_id`, keeping the lines it wrote: it's done as far
/// as it reached (`Db::end_request`). Its section of audio goes. With no
/// other request of its VOD left, the VOD's work files go too. Other
/// requests left or not, if it asked for all of the VOD, so does a partly
/// downloaded video where downloading it is part of transcribing
/// (`videos::let_go_parts`); a video kept whole, or downloaded on request
/// (videos.rs), stays, as do the files of one downloading on request now
/// (`videos::played`), or waiting to, which carries them on. A stretch's own
/// section never downloads the video: a download there is "Keep video"'s, or
/// Play's. A stretch already done isn't a request: it's left as it is.
pub fn cancel(db: &Db, paths: &Paths, stretch_id: i64) -> Result<()> {
    let Some(stretch) = db.stretch(stretch_id)?.filter(|s| s.status != Status::Done) else { return Ok(()) };
    let vod_id = stretch.vod_id;
    let whole = stretch.is_whole();
    pipeline::remove_section(paths, stretch.vod_id, stretch.id);
    db.end_request(stretch_id)?;
    if whole {
        crate::videos::let_go_parts(db, paths, vod_id)?;
    }
    let_audio_go(db, paths, vod_id)
}

/// Deletes VOD `vod_id`'s work files, its whole audio among them, unless a
/// request of it left may use them.
pub(crate) fn let_audio_go(db: &Db, paths: &Paths, vod_id: i64) -> Result<()> {
    if db.requests(vod_id)?.is_empty() {
        pipeline::remove_work_files(&paths.work(), vod_id);
        db.set_audio_path(vod_id, None)?;
    }
    Ok(())
}

/// Ends request `stretch`, no stage at it but the caller's, if it has
/// nothing left to do (`Db::is_met`: an edit's, its stretch transcribed
/// since for another entry): whether it did. It goes with its audio; its
/// lines are there.
pub fn ended_as_met(db: &Db, paths: &Paths, stretch: &Stretch) -> Result<bool> {
    if !db.is_met(stretch)? {
        return Ok(false);
    }
    pipeline::remove_section(paths, stretch.vod_id, stretch.id);
    db.end_met(stretch)?;
    let_audio_go(db, paths, stretch.vod_id)?;
    Ok(true)
}

/// As a stage lets go of a stretch of VOD `vod_id` transcribed: ends the
/// requests it left with nothing to do (`ended_as_met`), a paused or failed
/// one too, which no stage would take up to find out. One a stage is at
/// (`queue`) finds out itself.
fn end_others_met(db: &Db, paths: &Paths, vod_id: i64, queue: &Queue) -> Result<()> {
    for request in db.requests(vod_id)? {
        if queue.jobs.iter().all(|j| j.stretch_id != request.id) {
            ended_as_met(db, paths, &request)?;
        }
    }
    Ok(())
}

/// A progress reporter that remembers the last value, and throttles a
/// download's events. A transcription's come a few at once, then none for a
/// while: each is sent, or the page would go on showing the first.
/// The event says which request of which VOD, and its progress within it;
/// the list of jobs hears of an edit's too.
fn reporter<'a>(app: &'a AppHandle, stretch: &Stretch, progress: &'a mut f64) -> impl FnMut(Status, f64) + 'a {
    let (vod_id, stretch_id, asked_by) = (stretch.vod_id, stretch.id, stretch.asked_by);
    let mut last = (Status::Queued, Instant::now());
    move |status, p| {
        *progress = p;
        let now = Instant::now();
        if status != last.0 || status == Status::Transcribing || now - last.1 >= PROGRESS_INTERVAL {
            last = (status, now);
            crate::page::emit(app, "vod-progress", (vod_id, stretch_id, status, p));
            match asked_by {
                Some(entry) if status == Status::Transcribing => {
                    crate::job_list::transcribing(app, Some((entry, p)));
                }
                // Another part of an edit's may be at the transcriber.
                Some(_) => crate::job_list::changed(app),
                None => {}
            }
        }
    }
}

fn download(ctx: &mut Ctx, vod: &Vod, stretch: &Stretch, flag: &AtomicBool, progress: &mut f64) -> Result<()> {
    if ended_as_met(&ctx.db, &ctx.paths, stretch)? {
        return Ok(());
    }
    let bin = ctx.paths.bin();
    // Local files don't need the video downloader; pipeline::download asks for it otherwise.
    let yt_dlp = tools::find_yt_dlp(&bin);
    let ffmpeg = tools::find_ffmpeg(&bin).context(NO_FFMPEG)?;
    let app = ctx.app.clone();
    let coming = crate::setup::ffmpeg_coming(&app);
    let tools = pipeline::Tools { yt_dlp: yt_dlp.as_ref(), ffmpeg: &ffmpeg, ffmpeg_coming: &coming };
    // A kept video (sites without embeds) in a format this computer plays, as tall as the settings allow.
    let height = Settings::load(&ctx.paths.settings()).video_height();
    let playable = vodscribe_core::playable::Playable::load(&ctx.paths.playable());
    // Play of it waiting for this download shows how far it is.
    let relays = ctx.turn.is_some();
    let mut last_relayed: Option<Instant> = None;
    let found = {
        let mut report = reporter(&app, stretch, progress);
        let report = |status: Status, p: f64| {
            report(status, p);
            let due = last_relayed.is_none_or(|at| at.elapsed() >= PROGRESS_INTERVAL);
            if relays && status == Status::Downloading && due && crate::videos::waiting_progress(&app, vod.id, p) {
                last_relayed = Some(Instant::now());
            }
        };
        pipeline::audio_for(&mut ctx.db, vod, stretch, &tools, &ctx.paths, Some((&playable, height)), flag, report)?
    };
    // Its audio is in. Paused from now, it shows none done, as while it waits
    // for the transcriber: all of a download, it would look transcribed.
    *progress = 0.0;
    // Silence in what came from Twitch may be its muting.
    let downloaded = match found {
        pipeline::Source::Section { downloaded, .. } | pipeline::Source::Whole { downloaded, .. } => downloaded,
    };
    if downloaded {
        crate::muted::look_up(&ctx.app, vod);
    }
    // The waveform, read while the audio is here: a VOD from a site with its
    // own player doesn't keep it once transcribed. A section's levels go at
    // their place; whole audio just downloaded is read anew over them; a
    // file or kept video only if all of it is asked for and there's none of it
    // as it is (the page reads theirs, and a minute of hours mustn't wait for
    // it). Only a stop fails the stage.
    let peaks = ctx.paths.vod_home(vod.id).peaks();
    let (path, at) = match &found {
        pipeline::Source::Section { path, start, .. } => (path, Some(*start)),
        pipeline::Source::Whole { path, downloaded } => {
            let read = *downloaded || stretch.is_whole() && !vodscribe_core::peaks::are_of(&peaks, vod.id, path);
            (path, read.then_some(0.0))
        }
    };
    if let Some(at) = at {
        // The file it plays from, as it is before it's read (audio downloaded
        // only for this isn't).
        let own = matches!(found, pipeline::Source::Whole { downloaded: false, .. });
        let mark = own.then(|| vodscribe_core::peaks::mark_of(path)).flatten();
        match vodscribe_core::peaks::read(&ffmpeg, path, flag) {
            Ok(levels) => {
                // Its video kept since the section was asked for: the page
                // reads all of it from that, and these would pass for it.
                let kept = matches!(ctx.db.media_path(vod.id), Ok(Some(p)) if std::path::Path::new(&p).is_file());
                let saved = match found {
                    pipeline::Source::Section { .. } if kept => Ok(()),
                    pipeline::Source::Section { .. } => vodscribe_core::peaks::merge(&peaks, vod.id, at, &levels),
                    pipeline::Source::Whole { .. } => {
                        vodscribe_core::peaks::save_of(&peaks, vod.id, &levels, mark.as_deref())
                    }
                };
                if let Err(e) = saved {
                    eprintln!("VOD {}: save its waveform: {e:#}", vod.id);
                }
            }
            Err(e) if vodscribe_core::is_canceled(&e) => return Err(e),
            Err(e) => eprintln!("VOD {}: read its waveform: {e:#}", vod.id),
        }
    }
    match &found {
        pipeline::Source::Section { path, .. } => {
            ctx.db.set_stretch_audio(stretch.id, Some(&path.to_string_lossy()))?
        }
        pipeline::Source::Whole { path, .. } => {
            ctx.db.set_audio_path(vod.id, Some(&path.to_string_lossy()))?;
            // Its video isn't kept, if it doesn't play here: a part another
            // download left has no one to carry it on.
            if stretch.is_whole() {
                crate::videos::let_go_parts(&ctx.db, &ctx.paths, vod.id)?;
            }
        }
    }
    ctx.db.set_stretch_status(stretch.id, Status::Ready, 0.0, None)?;
    Ok(())
}

fn transcribe(ctx: &mut Ctx, vod: &Vod, stretch: &Stretch, flag: &AtomicBool, progress: &mut f64) -> Result<()> {
    if ended_as_met(&ctx.db, &ctx.paths, stretch)? {
        return Ok(());
    }
    // Its own section, its 0 at its start; or else the VOD's whole audio.
    let file = |path: Option<String>| path.map(std::path::PathBuf::from).filter(|p| p.is_file());
    let audio = match file(stretch.audio.clone()) {
        Some(path) => Some(pipeline::Audio { path, offset: stretch.start }),
        None => file(ctx.db.audio_path(vod.id)?).map(|path| pipeline::Audio { path, offset: 0.0 }),
    };
    let Some(audio) = audio else {
        // The download went missing (e.g. the work dir was cleared): fetch it again.
        ctx.db.set_audio_path(vod.id, None)?;
        ctx.db.set_stretch_audio(stretch.id, None)?;
        ctx.db.set_stretch_status(stretch.id, Status::Queued, 0.0, None)?;
        return Ok(());
    };
    let ffmpeg = tools::find_ffmpeg(&ctx.paths.bin()).context(NO_FFMPEG)?;
    let (transcription, note) = plan_transcription(&ctx.paths, bundled_lib_dir(&ctx.app), stretch.refused().is_some())?;
    ctx.db.set_note(vod.id, note.as_deref())?;
    ctx.emit_vod(vod.id);

    let app = ctx.app.clone();
    let mut report = reporter(&app, stretch, progress);
    // The pipeline holds the stage's connection, so notices go through a second one.
    let notes = Db::open_in(&ctx.paths)?;
    let on_card = ctx.on_card.clone();
    // The card failed, and the processor goes on.
    let mut notice = |notice: String| {
        on_card.store(false, Ordering::Relaxed);
        let _ = notes.set_note(vod.id, Some(&notice));
        let _ = crate::emit_vod(&app, &notes, vod.id);
    };
    ctx.on_card.store(transcription.worker.provider == "cuda", Ordering::Relaxed);
    let transcribed = pipeline::transcribe(
        &mut ctx.db,
        vod,
        stretch,
        &ffmpeg,
        &audio,
        &transcription,
        flag,
        &mut report,
        &mut notice,
    );
    ctx.on_card.store(false, Ordering::Relaxed);
    let card_alone = transcription.worker.provider == "cuda" && transcription.fallback.is_none();
    transcribed
        .map_err(|e| {
            if card_alone && e.is::<pipeline::WorkerFailed>() && !flag.load(Ordering::Relaxed) {
                eprintln!("GPU transcription failed: {e:#}");
                return Refused::Failed.into();
            }
            e
        })
        .inspect_err(|e| {
            // A download damaged on the disk since it came goes: Retry reads
            // the one that's there, and would fail the same way each time,
            // where with none it downloads it again (`vods::requeue`). A file
            // from anywhere else is the user's, or their kept video.
            if e.is::<pipeline::Unreadable>() && audio.path.parent() == Some(ctx.paths.work().as_path()) {
                let _ = std::fs::remove_file(&audio.path);
            }
        })?;
    pipeline::remove_section(&ctx.paths, vod.id, stretch.id);
    // The whole audio stays while another request of the VOD may use it.
    if ctx.db.requests(vod.id)?.is_empty() {
        pipeline::remove_work_files(&ctx.paths.work(), vod.id);
        ctx.db.set_audio_path(vod.id, None)?;
    }
    Ok(())
}

/// The `lib` folder the installer ships: the no-tts sherpa-onnx library the GPU
/// worker links (the GPU add-on supplies only ONNX Runtime and the CUDA libraries).
/// None if it's missing; the worker then fails to start and the CPU takes the job.
fn bundled_lib_dir(app: &AppHandle) -> Option<std::path::PathBuf> {
    let dir = app.path().resource_dir().ok()?.join("lib");
    if !dir.is_dir() {
        eprintln!("bundled library folder missing: {}", dir.display());
        return None;
    }
    Some(dir)
}

/// Why the graphics card didn't take a job, or didn't finish it: what the
/// job says, paused, where the processor's model isn't here to do it instead
/// (`Stretch::refused`); where it is, the VOD's note says it (`note`).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Refused {
    NotInstalled,
    NoCard,
    SmallCard,
    LittleFree,
    NoWorker,
    Failed,
}

impl Refused {
    /// The VOD's note, the processor doing it.
    fn note(self) -> &'static str {
        match self {
            Refused::NotInstalled => "Transcribed with the processor: the GPU add-on isn't installed.",
            Refused::NoCard => "Transcribed with the processor: no NVIDIA graphics card was found.",
            Refused::SmallCard => "Transcribed with the processor: the graphics card has too little memory.",
            Refused::LittleFree => "Transcribed with the processor: the graphics card had too little memory free.",
            Refused::NoWorker => "Transcribed with the processor: this version of VODscribe can't use graphics cards.",
            // (`pipeline::transcribe` says so itself.)
            Refused::Failed => "Transcribed with the processor: the graphics card ran into a problem.",
        }
    }
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Refused::NotInstalled => "The GPU add-on isn't installed.",
            Refused::NoCard => "No NVIDIA graphics card was found.",
            Refused::SmallCard => "Your graphics card has too little memory.",
            Refused::LittleFree => "Your graphics card has too little memory free.",
            Refused::NoWorker => "This version of VODscribe can't use graphics cards.",
            Refused::Failed => "Your graphics card ran into a problem.",
        })
    }
}

impl std::error::Error for Refused {}

/// Picks the worker for the next job. GPU is used only when selected, installed
/// and free enough; otherwise the CPU runs it and the note says why, or, its
/// model not here, the job isn't taken (`Refused`). One the card `refused`
/// before is the processor's. The GPU worker searches `bundled_libs` before
/// the add-on's folder.
fn plan_transcription(
    paths: &Paths,
    bundled_libs: Option<std::path::PathBuf>,
    refused: bool,
) -> Result<(Transcription, Option<String>)> {
    let processor = model::is_here(&paths.models());
    let cpu = WorkerSpec {
        program: tools::sidecar("vodscribe-worker").context("transcription worker")?,
        model_id: model::CPU_MODEL.id,
        model_dir: paths.model_dir(),
        provider: "cpu",
        batch: 1,
        lib_dirs: Vec::new(),
    };
    let cpu_only = |note: Option<String>| (Transcription { worker: cpu.clone(), fallback: None }, note);
    if processor && refused {
        return Ok(cpu_only(Some("Transcribed with the processor.".into())));
    }
    // (Without the processor's model only the card was there to begin this,
    // whatever was chosen since.)
    if processor && Settings::load(&paths.settings()).device != Device::Gpu {
        return Ok(cpu_only(None));
    }
    let pack = paths.gpu_pack();
    let skip = |why: Refused| match processor {
        true => Ok(cpu_only(Some(why.note().into()))),
        false => Err(why.into()),
    };
    if !crate::setup::addon_installed(paths) {
        return skip(Refused::NotInstalled);
    }
    let Some(info) = gpu::detect(&paths.bin()) else {
        return skip(Refused::NoCard);
    };
    if info.total_mb < gpu::MIN_FREE_MB {
        return skip(Refused::SmallCard);
    }
    let Some(batch) = gpu::batch_for_free_vram(info.free_mb) else {
        return skip(Refused::LittleFree);
    };
    let Ok(program) = tools::sidecar("vodscribe-worker-cuda") else {
        return skip(Refused::NoWorker);
    };
    let cuda = WorkerSpec {
        program,
        model_id: model::GPU_MODEL.id,
        model_dir: paths.gpu_model_dir(),
        provider: "cuda",
        batch,
        lib_dirs: bundled_libs.into_iter().chain([gpu::lib_dir(&pack)]).collect(),
    };
    let fallback = processor.then(|| cpu.clone());
    Ok((Transcription { worker: cuda, fallback }, Some("Transcribed with the graphics card.".into())))
}

#[cfg(test)]
mod tests;
