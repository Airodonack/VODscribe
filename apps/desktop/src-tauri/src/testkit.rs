//! The app in a test (`TestApp`): its real state and queues, as it starts
//! them, on Tauri's mock runtime, over a library in a folder of its own,
//! with ffmpeg, yt-dlp and the network faked (`vodscribe_core::testkit`):
//! every site's host is the fake network's (`TestApp::net`). The commands
//! are called as the page calls them, by name and with its arguments
//! (`TestApp::invoke`), or as Rust functions; what the page would hear is
//! kept (`TestApp::heard`), and what the system's desktop would be asked to
//! do is heard by `Desktop` (system.rs). A drag out of the window begins
//! no system's drag: `Drags` keeps it, and the test lets it go where it
//! says (drag_source); a drop onto it is played as the system's drop target
//! hands it over (`drop_files`, receive.rs), its files' bytes given by the
//! test. None of the computer's programs is found on the PATH: the test's
//! computer has only those it gives it (`nvidia_smi`). The app's clock stands still till the test moves it
//! (`Clock`), and the variables it was started with are the test's own
//! (`Env`). The window has no screen for the player to draw on till the
//! test gives it one (`Screen`), and the player's sound goes to no device.
//! The transcription worker, a sidecar, is faked once a test asks for it
//! (`TestApp::worker`), with its model installed, or for the app to download
//! (`TestApp::speech_model`), and so is the graphics card's, with its add-on
//! (`TestApp::card_worker`). A test holds the app's own
//! code at a gate where a fake can't (`Held`): an erasure between its
//! parts, a plan worked out, a settings file read or saved, a search asked.
//! An app that quit or was killed leaves its folder (`Folder`) to the test,
//! which starts the app on it again.
//!
//! The helpers say what a test does in the words of its spec: "a file
//! `Day 3.mp4` of a minute is added" (`add_video_file`), "a clip of
//! 0:10–0:20 is made" (`make_clip`), "the library has these clips"
//! (`clips`). A command whose arguments change is changed here, once.
//!
//! The guide to writing tests with it is crates/core/src/testkit/README.md.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, mpsc};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use serde_json::Value;
use tauri::Manager;
use vodscribe_core::db::{Clip, ClipStatus, Vod};
use vodscribe_core::testkit::tools::{self as fakes, At, Fake, Run};
use vodscribe_core::testkit::{
    Addon, Ffmpeg, Gate, Media, Net, NvidiaSmi, SpeechModel, TempDir, WAIT, Worker, YtDlp, eventually, library, yt_dlp,
};

use crate::{AppHandle, AppState, CmdResult, Rt, WebviewWindow};

pub(crate) mod api_ts;

/// The events the page hears from the app (`page::emit`), each kept as it's
/// sent (`Heard`): the names a test may ask for (`TestApp::heard`).
const EVENTS: &[&str] = &[
    "annotations-found",
    "annotations-imported",
    "chat-progress",
    "chat-saved",
    "clip",
    "clip-progress",
    "clip-removed",
    "drag-ended",
    "drag-let-go",
    "drag-making",
    "edit",
    "edit-progress",
    "edit-removed",
    "ffmpeg-progress",
    "footage",
    "footage-progress",
    "gpu-done",
    "gpu-progress",
    "history",
    "jobs",
    "player-time",
    "quit-waits",
    "received",
    "tauri://drag-drop",
    "tauri://drag-enter",
    "restored",
    "setup-done",
    "setup-progress",
    "video-progress",
    "vod",
    "vod-progress",
    "vod-removed",
    "yt-dlp-progress",
];

/// What the page has been sent, by event, kept by the app as it sends it
/// (`page::sent`): by the time a send returns, the test reads it, in the
/// order sent. A send a test holds (`TestApp::holds_sent`) waits here.
#[derive(Default)]
pub(crate) struct Heard {
    sent: Mutex<HashMap<String, Vec<Value>>>,
    holds: Mutex<Vec<SendHeld>>,
}

/// A send to wait for (`TestApp::holds_sent`): its event, which of them, and
/// the gate it waits at.
struct SendHeld {
    event: String,
    which: Box<dyn Fn(&Value) -> bool + Send>,
    gate: Gate,
    /// Its send has come: it holds no other.
    begun: bool,
}

impl Heard {
    pub(crate) fn keep(&self, event: &str, payload: &impl serde::Serialize) {
        let payload = serde_json::to_value(payload).unwrap_or(Value::Null);
        let held = {
            let mut holds = self.holds.lock().unwrap();
            holds.iter_mut().find(|held| !held.begun && held.event == event && (held.which)(&payload)).map(|held| {
                held.begun = true;
                held.gate.clone()
            })
        };
        self.sent.lock().unwrap().entry(event.into()).or_default().push(payload);
        // Kept first, and with nothing locked: the test reads what's heard
        // while the send waits.
        if let Some(gate) = held {
            gate.wait();
        }
    }

    /// Lets go of the sends held, and holds none from now: the test's end.
    fn let_go(&self) {
        for held in self.holds.lock().unwrap_or_else(|e| e.into_inner()).drain(..) {
            held.gate.open();
        }
    }
}

/// The app as it runs, for one test.
pub(crate) struct TestApp {
    app: tauri::App<Rt>,
    window: WebviewWindow,
    /// Its library's layout, in its folder.
    paths: vodscribe_core::Paths,
    /// The ffmpeg the app finds, faked.
    pub(crate) ffmpeg: Ffmpeg,
    /// The yt-dlp the app finds, faked: it serves each site's VOD added with
    /// `add_site_vod`.
    pub(crate) yt_dlp: YtDlp,
    /// The network the app reaches, faked: every site's and service's host
    /// is the fake's (`Net::sites`), answered as the test says.
    pub(crate) net: Net,
    /// The transcription worker the app runs, faked once asked for (`worker`).
    worker: OnceLock<Worker>,
    /// Set once its speech model is on its way (`awaits_model`).
    model_awaited: OnceLock<()>,
    /// The graphics card's driver tool on the app's PATH, faked once asked
    /// for (`nvidia_smi`).
    nvidia_smi: OnceLock<NvidiaSmi>,
    /// Where the test's own files go (a VOD's file on this computer),
    /// outside the library's folder.
    files: PathBuf,
    /// The drags begun by `drag_out`, the page's number for the last.
    dragged: AtomicU64,
    /// How many drags' ends `drag_ended` has given.
    drags_ended: AtomicUsize,
    /// Where its library keeps the files it couldn't delete (`files`).
    leftovers: PathBuf,
    // What's asked of the chat queue, which waits till the test runs it
    // (`fetches_chats`). None on the recovery screen, or once it runs.
    chats: Mutex<Option<std::sync::mpsc::Receiver<i64>>>,
    /// The chat queue's threads once it runs (`fetches_chats`), and what
    /// ends them with the test.
    chat_queue: Mutex<Option<ChatQueue>>,
    // The app's while it runs: removed once `drop` has closed what the app
    // has open in it, unless `quit` or `kill` gave it to the test.
    folder: Option<Folder>,
}

/// The folder an app runs on, for a test: its library, and the test's own
/// files beside it. The app started on it owns it while it runs
/// (`TestApp::on`); once that app has quit or was killed (`TestApp::quit`,
/// `TestApp::kill`), the test does, and starts the app on it again. Removed
/// when it's dropped.
pub(crate) struct Folder {
    dir: TempDir,
    paths: vodscribe_core::Paths,
}

impl Folder {
    /// An empty one.
    pub(crate) fn new() -> Self {
        let dir = TempDir::new("app");
        let paths = vodscribe_core::Paths::new(dir.join("data")).with_old_clips(dir.join("Videos").join("VODscribe"));
        Folder { dir, paths }
    }

    /// An empty one whose clips and videos are in a folder of their own beside
    /// the library's, as on Windows (`Paths::split`).
    pub(crate) fn in_two() -> Self {
        let mut folder = Self::new();
        let (data, local) = (folder.dir.join("data"), folder.dir.join("local"));
        std::fs::create_dir(&local).unwrap();
        let paths = vodscribe_core::Paths::split(data, local);
        folder.paths = paths.with_old_clips(folder.dir.join("Videos").join("VODscribe"));
        folder
    }

    /// The library's paths in it, with 0.7.1's clip folder (`Paths::old_clips`)
    /// beside them, as in the user's Videos folder: not there till a test
    /// puts a clip 0.7.1 made in it. The same for each app started on it, so
    /// where a VOD's files are (`vodscribe_core::homes`) is known here too.
    pub(crate) fn paths(&self) -> vodscribe_core::Paths {
        self.paths.clone()
    }

    fn files(&self) -> PathBuf {
        self.dir.join("files")
    }

    /// Where everything of it is.
    fn root(&self) -> PathBuf {
        self.dir.to_path_buf()
    }

    /// The next app started on it holds its transcription back till `gate`
    /// opens (`Worker::run_at`), as a busy start does: the other queues
    /// take up what was left first.
    pub(crate) fn holds_worker_start(&self, gate: &Gate) {
        held().push((Held::WorkerStart, self.paths().local, gate.clone()));
    }

    /// The next app started on it holds each erasure of a removed VOD
    /// between its parts at `gate` (`TestApp::holds_erasures`), from its
    /// start: the erasures left are taken up, the first held.
    pub(crate) fn holds_erasures(&self, gate: &Gate) {
        held().push((Held::BetweenParts, self.paths().local, gate.clone()));
    }

    /// The next app started on it holds its storyboards' sweep
    /// (`storyboards::sweep`) at `gate` once it has read the library's
    /// VODs, before it goes through the storyboards: `TestApp::on` returns
    /// with the sweep held, and a VOD can be added meanwhile.
    pub(crate) fn holds_sweeps(&self, gate: &Gate) {
        held().push((Held::Sweep, self.paths().local, gate.clone()));
    }
}

impl Drop for TestApp {
    /// Ends the app with its test: each queue is stopped and its thread
    /// joined, so no job of this test runs on after it, and the app's state
    /// is dropped, which closes the library before its folder goes.
    fn drop(&mut self) {
        self.app.state::<Ending>().over.store(true, Ordering::SeqCst);
        // First, so a job whose fake is held at a gate the test never
        // opened (it failed first) ends, and can be joined; and a drag's
        // receiver waiting for a file stops. The network's holds too: the
        // GPU add-on's download and the speech model's, joined below, may be
        // waiting at one, and a cancel doesn't reach a request held there
        // (core testkit/net.rs `respond`), so a test that fails with it held
        // fails rather than hangs.
        self.drags().end();
        self.net.let_go();
        self.app.state::<Heard>().let_go();
        library::disk_is(&self.paths(), None);
        // The rest is the state of a library that opened: none on the
        // recovery screen.
        let started = self.app.try_state::<AppState>().is_some();
        // The player first: its threads tell the state of each frame, and
        // end once it's closed, while the queues below are joined.
        if started {
            crate::player::close(self.handle());
            // The GPU add-on's download, setup's (Deno's, behind the
            // library), the speech model's and the newer tools' end too, their
            // threads joined.
            lets_addon_end(&self.paths().local);
            self.state().gpu.end();
            self.state().setup.end();
            self.state().speech_model.end();
            self.state().newer_tools.end();
        }
        self.ffmpeg.end();
        self.yt_dlp.end();
        if let Some(worker) = self.worker.get() {
            worker.end();
        }
        let models = [self.paths().model_dir(), self.paths().gpu_model_dir()];
        routes().retain(|(m, _)| !models.contains(m));
        // What the library's own code was held at lets go, as the app's
        // below; and a quit's stop of its folder's runs is forgotten.
        vodscribe_core::testkit::tools::let_go(&self.app.state::<Ending>().folder);
        // The choices still being written, before their folder goes.
        self.app.state::<crate::choices::Kept>().finish(Instant::now() + Duration::from_secs(30));
        if started {
            self.state().searches.lets_go();
        }
        no_links().retain(|dir| *dir != self.paths().local);
        held().retain(|(_, dir, gate)| {
            let ours = *dir == self.paths().local;
            if ours {
                gate.open();
            }
            !ours
        });
        // The threads its commands started end before the state they read
        // goes, the chat queue's too.
        self.threads_done();
        if let Some(queue) = self.chat_queue.lock().unwrap().take() {
            // The fetch under way stops, as a removed VOD's does.
            let vods = self.db().vods().unwrap_or_default();
            queue.end(|| vods.iter().for_each(|vod| self.state().chat.stop(vod.id)));
        }
        if !started {
            return;
        }
        let state = self.state();
        state.clips.close();
        state.sweeper.close();
        state.videos.close();
        state.storyboards.close();
        state.footage.close();
        state.worker.close();
        // The process-wide turns at its kept videos' files: an app started
        // on this folder again, as after a quit, starts with none.
        crate::videos::forget_turns(&self.paths());
        // Last: the queues above tell it of their changes.
        state.job_list.close();
        // The threads those queues started as they ended (muted.rs).
        self.threads_done();
        // With every thread that reads the state joined, nothing holds a
        // reference into it (what makes `unmanage` unsafe in a running app).
        // The media server ends with it (media.rs, its `Drop`).
        #[allow(deprecated)]
        drop(self.app.unmanage::<AppState>());
        crate::files::forget_leftovers(&self.leftovers);
    }
}

impl TestApp {
    /// The app started on an empty library (`on`).
    pub(crate) fn new() -> Self {
        Self::on(Folder::new())
    }

    /// The app started on `folder`'s library, as `lib.rs`'s `run` starts it
    /// (`open_at_start`, `open_library`; but with no page in its window, nor
    /// the background jobs that reach the network: thumbnails, streamer
    /// cards, and chat till the test asks, `fetches_chats`): the library
    /// opened and its files settled, what's left
    /// from before tidied, then its queues running, beginning with what was
    /// left unfinished. A library that won't open starts it on the recovery
    /// screen (recovery.rs), with none of the rest. A folder an app quit or
    /// was killed on is started on again as after that quit (`quit`,
    /// `kill`). The fakes start anew, and the fake site serves each site's
    /// VOD the library has.
    pub(crate) fn on(folder: Folder) -> Self {
        Self::on_with(folder, |_| {})
    }

    /// `on`, with the fakes told what to do by `setup` before the start
    /// does anything with them: before its queues take up what was left (a
    /// cut held as it begins again, say).
    pub(crate) fn on_with(folder: Folder, setup: impl FnOnce(&Fakes)) -> Self {
        let paths = folder.paths();
        // For the fakes: the rest of its folders are the start's to make.
        std::fs::create_dir_all(paths.bin()).unwrap();
        // The app before it on this folder, if one was, stopped the library's
        // writes as it quit; and what files it saw, this one hasn't.
        library::set_stopped(&paths, false);
        vodscribe_core::gone::forget(&folder.root());
        let files = folder.files();
        std::fs::create_dir_all(&files).unwrap();
        let ffmpeg = Ffmpeg::in_bin(&paths.bin());
        let yt_dlp = YtDlp::in_bin(&paths.bin());
        let net = Net::new();
        net.sites();
        SpeechModel::hosted_by(&net, &paths.models());
        // No program of this computer's is found on the PATH (`tools::on_path`):
        // the test's computer has only what it says (`nvidia_smi`).
        fakes::path_for(&paths.bin(), &[]);
        let app = tauri::test::mock_builder()
            .invoke_handler(crate::commands())
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        app.manage(Heard::default());
        app.manage(Desktop::default());
        app.manage(Drags::default());
        app.manage(Clock::default());
        app.manage(Env::default());
        app.manage(Ending { folder: folder.root(), code: Mutex::default(), over: AtomicBool::default() });
        app.manage(crate::screen::Screen::default());
        app.manage(Screen::default());
        app.manage(Started::default());
        // A library whose model a test installed (`worker`), or gives to
        // download (`speech_model`), has its worker from the start, for a
        // transcription its queue takes up again.
        let worker = OnceLock::new();
        if vodscribe_core::model::is_here(&paths.models()) || SpeechModel::is_given(&paths.models()) {
            let _ = worker.set(fake_worker(&paths));
        }
        // The player's sound plays out in time on a stand-in, not the
        // computer's speakers (every player opened from now, in any test).
        vodscribe_player::sound::stand_in::choose();
        let store = paths.leftovers();
        let mut chats = None;
        if let Some(db) = crate::open_at_start(app.handle(), &paths) {
            // The site still has the VODs added before, for what's left to
            // make: those the library can read.
            for vod in db.vods().iter().flatten().filter(|v| v.info.platform != vodscribe_core::local::PLATFORM) {
                yt_dlp.serves(details(vod));
            }
            setup(&Fakes { ffmpeg: &ffmpeg, yt_dlp: &yt_dlp, net: &net });
            chats = Some(crate::open_library(app.handle(), paths.clone(), db).expect("the app runs on its library"));
            // The storyboards' sweep, which runs beside the start, has asked
            // for what's left, unless the test holds it (`Folder::holds_sweeps`).
            let sweep_held = held().iter().any(|(h, dir, _)| *h == Held::Sweep && *dir == paths.local);
            if !sweep_held {
                app.state::<AppState>().storyboards.swept();
            }
        }
        let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default()).build().unwrap();
        crate::erase::clear_web(app.handle(), || window.clear_all_browsing_data());
        TestApp {
            app,
            window,
            paths,
            ffmpeg,
            yt_dlp,
            net,
            worker,
            model_awaited: OnceLock::new(),
            nvidia_smi: OnceLock::new(),
            files,
            dragged: AtomicU64::new(0),
            drags_ended: AtomicUsize::new(0),
            leftovers: store,
            chats: Mutex::new(chats),
            chat_queue: Mutex::default(),
            folder: Some(folder),
        }
    }

    /// Quits, as closing the window does (`lib.rs`'s `quit`): nothing more
    /// is written to the library, what the app started stopped (its own, as
    /// the test's fakes: `stop_tracked`), the files left to delete tried
    /// again, then the app ends: what its jobs still write is refused at once
    /// (`library::set_stopped`), as nothing is written once the process is
    /// gone. Its folder is the test's from now, to start the app on again (`on`).
    pub(crate) fn quit(mut self) -> Folder {
        crate::quit(self.handle());
        self.folder.take().unwrap()
    }

    /// Whether the app has ended itself (`exited`).
    pub(crate) fn has_ended(&self) -> bool {
        self.app.state::<Ending>().code.lock().unwrap().is_some()
    }

    /// Once the app has ended itself (`lib.rs`'s `exit`, as Ctrl+Q's
    /// `quit_app` ends it), the code it ended with and its folder, the
    /// test's from now. It hasn't: the test fails.
    pub(crate) fn exited(mut self) -> (i32, Folder) {
        let code = self.app.state::<Ending>().code.lock().unwrap().expect("the app didn't end itself");
        (code, self.folder.take().unwrap())
    }

    /// Ends the app as if it were killed: none of the quit's work, and
    /// nothing it does from now reaches the library, as when its process
    /// is gone (what its jobs still write is in the transaction
    /// `stop_writes` began, gone as the library closes). Its folder is the
    /// test's from now, to start the app on again (`on`).
    pub(crate) fn kill(mut self) -> Folder {
        self.db().stop_writes().unwrap();
        self.folder.take().unwrap()
    }

    pub(crate) fn handle(&self) -> &AppHandle {
        self.app.handle()
    }

    pub(crate) fn state(&self) -> tauri::State<'_, AppState> {
        self.app.state::<AppState>()
    }

    /// The page's choices, for a test to have them written (`Kept::finish`).
    pub(crate) fn choices(&self) -> tauri::State<'_, crate::choices::Kept> {
        self.app.state()
    }

    /// The library's disk takes no hard links, as exFAT and FAT don't: a link
    /// made in its folder fails (`clips::hard_link`), as the system's does
    /// there.
    pub(crate) fn takes_no_hard_links(&self) {
        no_links().push(self.paths().local);
    }

    /// A pasted clip's copy of its file waits at `gate` once it's copied,
    /// before the library is taken to record it (`clipboard::copy_file`), as
    /// on a slow disk the copy itself would take a while.
    pub(crate) fn holds_copies(&self, gate: &Gate) {
        self.holds(Held::Copies, gate);
    }

    /// The copy of a clip's (or an edit's) file made for Show in folder where
    /// the disk takes no hard links waits at `gate` once it's written, before
    /// it has its name (`clips::copied_beside`), as a long one on a slow disk
    /// would take a while.
    pub(crate) fn holds_copies_to_show(&self, gate: &Gate) {
        self.holds(Held::CopiesToShow, gate);
    }

    /// A clip's (or an edit's) file, given a name for Show in folder, waits
    /// at `gate` before that's noted (`clips::shown`).
    pub(crate) fn holds_named(&self, gate: &Gate) {
        self.holds(Held::Named, gate);
    }

    /// A clip's cut, or an edit's render, once its encode is over (ffmpeg
    /// done, failed or stopped), waits at `gate` before the library is taken
    /// to record it (`clips::cut`, `edits::render_edit`): the moment between
    /// a clip made and its job's end.
    pub(crate) fn holds_cut_ends(&self, gate: &Gate) {
        self.holds(Held::CutEnds, gate);
    }

    /// Each clip's or edit's new file from now waits at `gate` as it's
    /// recorded, `writes` (1 to 3) of its writes to the library done and the
    /// library held (`clips::record_made`): what the app killed there leaves.
    pub(crate) fn holds_recording(&self, writes: usize, gate: &Gate) {
        self.holds(Held::Recording(writes), gate);
    }

    /// Each erasure from now (`vods::erase_unused`, `vods::erase_in_parts`)
    /// waits at `gate` after each part of a VOD's chat and transcript it
    /// erases, the library let go of: between its parts, when the commands
    /// have their turn.
    pub(crate) fn holds_erasures(&self, gate: &Gate) {
        self.holds(Held::BetweenParts, gate);
    }

    /// Each part of an erasure from now waits at `gate` once it's erased,
    /// the library still held, as a slow disk's delete keeps it: what reads
    /// on a connection of its own (the views, search) goes on meanwhile.
    pub(crate) fn holds_erasure_parts(&self, gate: &Gate) {
        self.holds(Held::InAPart, gate);
    }

    /// Each wait from now for a VOD's work to stop (Remove's and Delete
    /// video's, `vods::cancel_and_wait`, and its erasure's,
    /// `vods::erase_unused`) waits at `gate` each time it finds the work
    /// still running, before it looks at the time: the test moves the clock
    /// on meanwhile (`clock`) to have the wait run out.
    pub(crate) fn holds_work_waits(&self, gate: &Gate) {
        self.holds(Held::WorkWaits, gate);
    }

    /// Each queue from now (Play's downloads, or transcription's) that passes
    /// over a download of a VOD's kept video, the other writing that file
    /// (videos.rs `try_turn`), waits at `gate` with the queue let go of,
    /// once each time it looks again, before it waits for more to do.
    pub(crate) fn holds_video_waits(&self, gate: &Gate) {
        self.holds(Held::VideoWaits, gate);
    }

    /// Each look of transcription's download stage at the queue that fails
    /// from now waits at `gate`, the queue let go of, before the stage waits
    /// for more to do.
    pub(crate) fn holds_failed_looks(&self, gate: &Gate) {
        self.holds(Held::FailedLooks, gate);
    }

    /// The videos' queue, having passed over downloads whose VOD's kept
    /// video file a transcription writes, waits at `gate` with the queue let
    /// go of, before the page is told (`holds_video_waits`: after).
    pub(crate) fn holds_video_passed(&self, gate: &Gate) {
        self.holds(Held::VideoPassed, gate);
    }

    /// Each "Keep video" (or Play that downloads) from now waits at `gate`
    /// once its download is queued, before the page is told.
    pub(crate) fn holds_video_asked(&self, gate: &Gate) {
        self.holds(Held::VideoAsked, gate);
    }

    /// Each stop of video downloads from now (Stop, Remove, Delete all
    /// videos) waits at `gate`, those waiting taken out of the queue, before
    /// the one running is stopped.
    pub(crate) fn holds_video_stops(&self, gate: &Gate) {
        self.holds(Held::VideoStops, gate);
    }

    /// Each video download from now waits at `gate` as it ends, the page told
    /// it's over, before the queue is done with it, the library let go of.
    pub(crate) fn holds_video_ends(&self, gate: &Gate) {
        self.holds(Held::VideoEnds, gate);
    }

    /// Each delete of a VOD's kept video from now, or of what a stopped
    /// download left of one (`vods::remove_media`), waits at `gate` with no
    /// video kept any more and its files not yet gone, the library let go
    /// of: a "Keep video" asked meanwhile finds none kept.
    pub(crate) fn holds_video_deletes(&self, gate: &Gate) {
        self.holds(Held::VideoDeletes, gate);
    }

    /// Each install of the GPU add-on from now, once it's over (done, failed
    /// or canceled), waits at `gate` before what's left of it is settled
    /// (`setup::settle_addon`), as one canceled while it unpacks a large file
    /// takes a while to end. A quit opens it, the library's writes stopped
    /// by then (`stop_tracked`).
    pub(crate) fn holds_addon_ends(&self, gate: &Gate) {
        self.holds(Held::AddonEnds, gate);
    }

    /// Each removal of a VOD from now (`delete_vod`) waits at `gate` before
    /// the VOD is taken out of the list, the library let go of.
    pub(crate) fn holds_removals(&self, gate: &Gate) {
        self.holds(Held::Removals, gate);
    }

    /// Each removal of a VOD from now (`delete_vod`) waits at `gate` once
    /// the VOD is out of the list, before what was asked of it is ended and
    /// the page is told, the library let go of.
    pub(crate) fn holds_removed(&self, gate: &Gate) {
        self.holds(Held::Removed, gate);
    }

    /// VOD `vod_id` has work running that doesn't stop when told, till
    /// `gate` opens, as a download stuck on the network would
    /// (`Worker::busy_while`). The app's end opens it.
    pub(crate) fn busy_till(&self, vod_id: i64, gate: &Gate) {
        held().push((Held::Busy, self.paths().local, gate.clone()));
        let gate = gate.clone();
        self.state().worker.busy_while(vod_id, move || gate.wait());
    }

    /// Each plan of an edit the page asks for from now (`player_plan`) waits
    /// at `gate` once it's worked out, before it's played: one that takes
    /// longer than the next asked for.
    pub(crate) fn holds_plans(&self, gate: &Gate) {
        self.holds(Held::Planned, gate);
    }

    /// Each time from now more of a VOD's footage is in to play
    /// (`player::footage_grew`) waits at `gate` once the library is read,
    /// before the player has it: its video can be kept meanwhile.
    pub(crate) fn holds_growth(&self, gate: &Gate) {
        self.holds(Held::Growth, gate);
    }

    /// Each search from now (`search`) waits at `gate` once it's asked, a
    /// typed one numbered, before it has its connection: as one does behind
    /// a search of seconds (`vodscribe_core::searcher`).
    pub(crate) fn holds_searches(&self, gate: &Gate) {
        self.state().searches.holds(gate);
    }

    /// Each read of the settings file from now that finds it damaged
    /// (`Settings::read`) waits at `gate` before it sets the file aside.
    pub(crate) fn holds_settings_reads(&self, gate: &Gate) {
        fakes::hold_at(At::SettingsRead, &self.paths().settings(), gate);
    }

    /// Each save of the settings from now (`Settings::save`) waits at `gate`
    /// before it takes its turn and writes: a save asked later can go first.
    pub(crate) fn holds_settings_saves(&self, gate: &Gate) {
        fakes::hold_at(At::SettingsSave, &self.paths().settings(), gate);
    }

    /// Each write of `file` from now, the settings', the layers' or the
    /// choices' (core settings.rs `write_over`), waits at `gate` once it's
    /// written beside it, before it's on the disk itself, as on a busy disk.
    pub(crate) fn holds_writes(&self, file: &Path, gate: &Gate) {
        fakes::hold_at(At::FileFlush, &file.with_extension("tmp"), gate);
    }

    /// The app's own code waits at `gate` at `at` from now, in place of any
    /// gate it waited at there before (`Gate::opened()` to hold no more).
    fn holds(&self, at: Held, gate: &Gate) {
        let dir = self.paths().local;
        let mut held = held();
        held.retain(|(h, d, _)| !(*h == at && *d == dir));
        held.push((at, dir, gate.clone()));
    }

    /// Waits for the threads the app's commands started of their own
    /// (`started`: an added file's picture asked for) to end. The app's end
    /// waits for them too, before its state goes.
    pub(crate) fn threads_done(&self) {
        let threads = std::mem::take(&mut *self.app.state::<Started>().lock());
        for thread in threads {
            // One that panicked has said so on its own.
            let _ = thread.join();
        }
    }

    /// How many of the threads the app's commands started (`started`) are
    /// still running.
    pub(crate) fn threads_running(&self) -> usize {
        self.app.state::<Started>().lock().iter().filter(|t| !t.is_finished()).count()
    }

    /// The chat queue runs from now, as the app's start runs it
    /// (`chats::run`): the chats of the VODs that don't have theirs yet
    /// first, then each VOD's asked for, one at a time. Its fetches reach
    /// the fake network (`net`) and the fake yt-dlp. It ends with the test.
    pub(crate) fn fetches_chats(&self) {
        let Some(asked) = self.chats.lock().unwrap().take() else { return };
        let (relayed, queued) = mpsc::channel();
        let ending = Arc::new(AtomicBool::new(false));
        // The app's own channel stays open while its state does: the queue
        // reads a relay of it, which closes when the test ends.
        let relay = {
            let ending = ending.clone();
            std::thread::spawn(move || {
                while !ending.load(Ordering::SeqCst) {
                    match asked.recv_timeout(Duration::from_millis(10)) {
                        Ok(id) => {
                            if relayed.send(id).is_err() {
                                return;
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    }
                }
            })
        };
        let handle = self.handle().clone();
        let queue = std::thread::spawn(move || crate::chats::run(handle, queued));
        *self.chat_queue.lock().unwrap() = Some(ChatQueue { ending, relay, queue });
    }

    /// The transcription worker the app runs, faked (`Worker`), and its
    /// model installed: from the first call on, the app's queue transcribes
    /// what's asked, each file saying what the worker `hears`. A start on a
    /// library whose model is installed (`on`) has it from the start,
    /// hearing nothing till told.
    pub(crate) fn worker(&self) -> &Worker {
        self.worker.get_or_init(|| fake_worker(&self.paths()))
    }

    /// The speech model of this library, faked (`SpeechModel`), which it
    /// doesn't have yet, for the test to serve
    /// (`SpeechModel::served_by(&app.net)`): the app downloads it, and its
    /// worker, faked too (`worker`), transcribes once it's in. Held by the
    /// test across the app's starts on the same folder, as `addon` is.
    /// Asked for before `worker`, which installs the model.
    pub(crate) fn speech_model(&self) -> SpeechModel {
        assert!(self.worker.get().is_none(), "the speech model is installed already (`worker`)");
        let model = SpeechModel::at(&self.paths.models());
        SpeechModel::hosted_by(&self.net, &self.paths.models());
        self.worker();
        model
    }

    /// Its speech model was agreed to and is on its way, not in while the
    /// test runs: what's asked to be transcribed waits for it, as it isn't
    /// asked about (speech_model.rs `ask`). Nothing where there's a `worker`.
    pub(crate) fn awaits_model(&self) {
        if self.worker.get().is_some() {
            return;
        }
        self.model_awaited.get_or_init(|| {
            self.net.holds("https://dl.vodscribe.com/models/", &Gate::new());
            self.invoke("download_speech_model", serde_json::json!({})).unwrap();
        });
    }

    /// The GPU add-on's pack for this library, faked (`Addon`), for the
    /// test to serve (`Addon::served_by(&app.net)`), and the GPU speech
    /// model it downloads after it installed, so an install of the add-on
    /// is the pack's. Held by the test across the app's starts on the same
    /// folder: a start that carries the install on is given it to serve
    /// before it does (`on_with`, `addon.served_by(fakes.net)`).
    pub(crate) fn addon(&self) -> Addon {
        let addon = Addon::at(&self.paths.gpu_pack());
        install_model(&self.paths.gpu_model_dir(), &vodscribe_core::model::GPU_MODEL);
        addon
    }

    /// The GPU add-on installed, and its worker faked (`Worker`), beside
    /// the app as in a build that has one: what the app runs for a VOD with
    /// the graphics card chosen and room on it (`nvidia_smi`). The test's,
    /// which ends it as it's dropped, before the app.
    pub(crate) fn card_worker(&self) -> Worker {
        let addon = self.addon();
        addon.served_by(&self.net);
        self.invoke("install_gpu_pack", serde_json::json!({})).unwrap();
        eventually("the GPU add-on installed", || {
            // Failed, it says why at once, not that it never happened.
            let ends = self.heard("gpu-done");
            assert!(!ends.iter().any(Value::is_string), "the GPU add-on's install failed: {ends:?}");
            self.invoke("gpu_status", serde_json::json!({})).unwrap()["installed"] == true
        });
        self.card_program()
    }

    /// `card_worker`'s worker alone, its add-on not installed: a build that
    /// can use graphics cards, on a computer that could.
    pub(crate) fn card_program(&self) -> Worker {
        static SIDECAR: OnceLock<Fake> = OnceLock::new();
        SIDECAR.get_or_init(|| fake_sidecar("vodscribe-worker-cuda"));
        routed_worker(&self.paths(), "vodscribe-worker-cuda", self.paths().gpu_model_dir())
    }

    /// The computer has no yt-dlp: neither the app's own (the fake's file
    /// gone) nor one on the PATH (none of the computer's is found: `on`), as
    /// before setup has downloaded it. Till the app starts again. It goes
    /// with the queue held, as clear_cache deletes it: a look for the next
    /// request that had found it (worker.rs `next_job`) is over first, so a
    /// link asked for after this waits.
    pub(crate) fn lacks_yt_dlp(&self) {
        let state = self.state();
        let (_held, _) = state.worker.hold_starts();
        std::fs::remove_file(self.yt_dlp.path()).unwrap();
    }

    /// The graphics card driver's `nvidia-smi`, faked, on the app's PATH
    /// (`gpu::detect`): the computer has no card till it `shows` one.
    pub(crate) fn nvidia_smi(&self) -> &NvidiaSmi {
        self.nvidia_smi.get_or_init(|| {
            let driver = self.paths.root.with_file_name("driver");
            let smi = NvidiaSmi::in_dir(&driver);
            fakes::path_for(&self.paths.bin(), &[driver]);
            smi
        })
    }

    /// `forget_gone_clips`, once it has looked at the clips' files (without
    /// the library held), waits at `gate` before it takes the library to
    /// take those it found gone.
    pub(crate) fn holds_gone_looks(&self, gate: &Gate) {
        self.holds(Held::GoneLooks, gate);
    }

    /// The storyboards' queue, about to look at a VOD's files, waits at
    /// `gate`, as it would for a drive that's away.
    pub(crate) fn holds_file_looks(&self, gate: &Gate) {
        self.holds(Held::FileLooks, gate);
    }

    /// The app's clock (`Clock`): it stands still till the test moves it.
    pub(crate) fn clock(&self) -> &Clock {
        self.app.state::<Clock>().inner()
    }

    /// The app sees variable `name` as `value`, as if it had been started
    /// with it (`system::var`). The test's own: the process's aren't seen.
    pub(crate) fn started_with(&self, name: &str, value: &str) {
        self.app.state::<Env>().vars.lock().unwrap().insert(name.into(), value.into());
    }

    /// The app is a copy Tauri's bundler packaged, as the released ones are
    /// (`system::packaged`).
    pub(crate) fn packaged(&self) {
        self.app.state::<Env>().packaged.store(true, Ordering::SeqCst);
    }

    /// The app's package has the file `name`, holding `text`, among its
    /// resources (`system::resource_dir`), which are none till then.
    pub(crate) fn ships(&self, name: &str, text: &str) {
        let file = resource_dir(self.handle()).join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    /// The window has a screen from now, as the app's own player needs
    /// (`screen::attached`): what it's shown is kept (`screen`).
    pub(crate) fn with_screen(&self) {
        self.screen().attached.store(true, Ordering::SeqCst);
    }

    /// The window's screen, as the tests have it (`Screen`).
    pub(crate) fn screen(&self) -> &Screen {
        self.app.state::<Screen>().inner()
    }

    /// The library, held until the guard is dropped (as a command holds it).
    pub(crate) fn db(&self) -> crate::library::Held<'_> {
        self.state().inner().db.lock().unwrap()
    }

    pub(crate) fn paths(&self) -> vodscribe_core::Paths {
        self.paths.clone()
    }

    /// What's in the folder `kind` gives of each VOD's and edit's home, and of
    /// the one those from before 0.7.5 share (`vodscribe_core::homes`).
    pub(crate) fn in_homes(&self, kind: fn(&vodscribe_core::homes::Home) -> PathBuf) -> Vec<PathBuf> {
        let folders = self.paths.folders().of(kind);
        folders.iter().flat_map(std::fs::read_dir).flatten().flatten().map(|e| e.path()).collect()
    }

    /// What the system's desktop was asked (`Desktop`).
    pub(crate) fn desktop(&self) -> &Desktop {
        self.app.state::<Desktop>().inner()
    }

    /// The system's drags out of the window (`Drags`).
    pub(crate) fn drags(&self) -> &Drags {
        self.app.state::<Drags>().inner()
    }

    /// Starts dragging clips `ids` out of the window, as the page does with
    /// the mouse button still down (`clips::drag_clip`), with no picture of
    /// its own; the page numbers its drags 1, 2, … The command's answer:
    /// true if the drag began (`drags().last()`), false if the button came
    /// up first.
    pub(crate) fn drag_out(&self, ids: &[i64]) -> Result<Value, Value> {
        self.drag_out_showing(ids, &[])
    }

    /// `drag_out`, the page sending `picture` (a PNG) to show.
    pub(crate) fn drag_out_showing(&self, ids: &[i64], picture: &[u8]) -> Result<Value, Value> {
        let number = self.dragged.fetch_add(1, Ordering::SeqCst) + 1;
        let clips = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        let mut headers = tauri::http::HeaderMap::new();
        headers.insert("clip", clips.parse().unwrap());
        headers.insert("drag", number.to_string().parse().unwrap());
        self.invoke_with("drag_clip", tauri::ipc::InvokeBody::Raw(picture.to_vec()), headers)
    }

    /// Starts dragging rows of the library, "vod:3" or "edit:5", out of the
    /// window, as the page does (`vods::drag_entries`); as `drag_out` else.
    pub(crate) fn drag_out_rows(&self, rows: &[String]) -> Result<Value, Value> {
        let number = self.dragged.fetch_add(1, Ordering::SeqCst) + 1;
        let mut headers = tauri::http::HeaderMap::new();
        headers.insert("items", rows.join(",").parse().unwrap());
        headers.insert("drag", number.to_string().parse().unwrap());
        self.invoke_with("drag_entries", tauri::ipc::InvokeBody::Raw(Vec::new()), headers)
    }

    /// How the next drag to end ended, as the page hears it ("drag-ended",
    /// `clips::DragEnded`), once it has: the first call gives the first
    /// drag's end, the next the second's.
    pub(crate) fn drag_ended(&self) -> Value {
        let n = self.drags_ended.fetch_add(1, Ordering::SeqCst);
        eventually(&format!("drag {} ended", n + 1), || self.heard("drag-ended").len() > n);
        self.heard("drag-ended")[n].clone()
    }

    /// Files with paths on this computer dragged from another app (a file
    /// manager) and let go on the window: the page hears the drag come over
    /// and its drop, with the paths, as Tauri's own events
    /// ("tauri://drag-enter", "tauri://drag-drop"), from the window's own
    /// drop target (receive.rs) as on Windows.
    pub(crate) fn drop_paths(&self, paths: &[PathBuf]) {
        use crate::drop_target::{Event, Target};
        let target = self.drop_target();
        target.heard(Event::Enter { paths: paths.to_vec(), names: vec![], links: vec![], at: DROPPED_AT });
        target.heard(Event::Drop { paths: paths.to_vec(), links: vec![], at: DROPPED_AT });
    }

    /// Links dragged from a browser (`https://…`, as text) and let go on
    /// the window: the page hears them as a drop's paths, as wry gives them
    /// on Linux.
    pub(crate) fn drop_links(&self, links: &[&str]) {
        use crate::drop_target::{Event, Target};
        let target = self.drop_target();
        let links: Vec<String> = links.iter().map(|l| l.to_string()).collect();
        target.heard(Event::Enter { paths: vec![], names: vec![], links: links.clone(), at: DROPPED_AT });
        target.heard(Event::Drop { paths: vec![], links, at: DROPPED_AT });
    }

    /// Files with no path on this computer (a video inside a zip folder in
    /// Explorer, a macOS file promise, a file an archive manager saves),
    /// each a name and its length if its app says, dragged over the window
    /// and let go there, as the system's drop target hands them over
    /// (drop_target): those the window takes are heard by name as the drag
    /// comes over, then received (receive.rs); one offering none it takes
    /// is refused as it comes over, and nothing is heard. Each received is
    /// given, in order: the test gives its bytes (`give`) and ends it whole
    /// (`whole`), failed by its app (`fails`), or let go of (dropped:
    /// canceled, as the window closing), before the app ends.
    pub(crate) fn drop_files(&self, files: &[(&str, Option<u64>)]) -> Vec<Giving> {
        use crate::drop_target::{Event, Target};
        let target = self.drop_target();
        let taken: Vec<_> = files
            .iter()
            .filter(|(name, _)| target.takes(name))
            .map(|(name, size)| dragndrop_target::fake::item(name, *size))
            .collect();
        if taken.is_empty() {
            return Vec::new();
        }
        let names = taken.iter().map(|item| item.name().to_string()).collect();
        target.heard(Event::Enter { paths: vec![], names, links: vec![], at: DROPPED_AT });
        target.heard(Event::Drop { paths: vec![], links: vec![], at: DROPPED_AT });
        dragndrop_target::fake::fetch(target.incoming(taken))
    }

    /// A drop's app gave nothing at all, saying `why` (Linux: an archive
    /// manager that couldn't save its files, a portal's files that didn't
    /// come), as the window's drop target tells it.
    #[cfg(target_os = "linux")]
    pub(crate) fn drop_gives_nothing(&self, why: &str) {
        use crate::drop_target::Target;
        self.drop_target().nothing_given(&dragndrop_target::Error::Source(why.into()));
    }

    /// An archive manager saved a file at `file` for the window, to be
    /// received as `name` (Linux), `cut` if it looks stopped before its end,
    /// as the window's drop target tells it.
    #[cfg(target_os = "linux")]
    pub(crate) fn drop_saved(&self, name: &str, file: &Path, cut: bool) {
        use crate::drop_target::Target;
        self.drop_target().saved(name, file, cut);
    }

    /// The window's side of its drops, as the system's drop target is given it.
    fn drop_target(&self) -> impl crate::drop_target::Target {
        crate::receive::target(self.handle(), self.window.label())
    }

    /// Runs a command's future (`clips::add_clip(app.handle().clone(), …)`)
    /// to its end, as the page awaits it.
    pub(crate) fn run<T>(&self, command: impl std::future::Future<Output = T>) -> T {
        tauri::async_runtime::block_on(command)
    }

    /// Calls command `cmd` as the page does, through Tauri's IPC: by name,
    /// with `args` as the page writes them (camelCase), answered as JSON,
    /// which is what the page declares for it, or the test fails (`api_ts`).
    #[track_caller]
    pub(crate) fn invoke(&self, cmd: &str, args: Value) -> Result<Value, Value> {
        self.invoke_with(cmd, tauri::ipc::InvokeBody::Json(args), Default::default())
    }

    /// `invoke` for a command that answers in bytes (`player_still`), as the
    /// page gets them.
    pub(crate) fn invoke_bytes(&self, cmd: &str, args: Value) -> Result<Vec<u8>, Value> {
        self.request(cmd, tauri::ipc::InvokeBody::Json(args), Default::default()).map(|body| match body {
            tauri::ipc::InvokeResponseBody::Raw(bytes) => bytes,
            tauri::ipc::InvokeResponseBody::Json(json) => json.into_bytes(),
        })
    }

    /// `invoke`, with the request's `body` and `headers` as the page sends
    /// them (`drag_clip`'s clips in a header, its picture as bytes).
    #[track_caller]
    fn invoke_with(
        &self,
        cmd: &str,
        body: tauri::ipc::InvokeBody,
        headers: tauri::http::HeaderMap,
    ) -> Result<Value, Value> {
        let body = self.request(cmd, body, headers)?;
        // Bytes have no type to hold them against.
        let json = matches!(body, tauri::ipc::InvokeResponseBody::Json(_));
        let answer = body.deserialize::<Value>().unwrap();
        if json {
            api_ts::hold(cmd, &answer);
        }
        Ok(answer)
    }

    /// The command's answer to a request as the page makes it.
    fn request(
        &self,
        cmd: &str,
        body: tauri::ipc::InvokeBody,
        headers: tauri::http::HeaderMap,
    ) -> Result<tauri::ipc::InvokeResponseBody, Value> {
        tauri::test::get_ipc_response(&self.window, Self::asked(cmd, body, headers))
    }

    /// Has the page call `cmd` while something the command needs is held,
    /// which `let_go` ends: whether the thread it calls on, which stands for
    /// the window's, is free meanwhile. A command that isn't async, nor marked
    /// `command(async)`, runs on that thread, and the window stands still.
    pub(crate) fn leaves_the_window_free(&self, cmd: &str, let_go: impl FnOnce()) -> bool {
        let page: &tauri::Webview<Rt> = self.window.as_ref();
        let (page, request) = (page.clone(), Self::asked(cmd, Default::default(), Default::default()));
        let (answers, answer) = mpsc::channel();
        let (is_free, free) = mpsc::channel();
        let asking = std::thread::spawn(move || {
            page.on_message(request, Box::new(move |_, _, _, _, _| answers.send(()).unwrap()));
            let _ = is_free.send(());
        });
        let freed = free.recv_timeout(WAIT).is_ok();
        let_go();
        asking.join().unwrap();
        answer.recv_timeout(WAIT).expect("the command answers");
        freed
    }

    /// The request the page makes to call `cmd`.
    fn asked(
        cmd: &str,
        body: tauri::ipc::InvokeBody,
        headers: tauri::http::HeaderMap,
    ) -> tauri::webview::InvokeRequest {
        tauri::webview::InvokeRequest {
            cmd: cmd.into(),
            callback: tauri::ipc::CallbackFn(0),
            error: tauri::ipc::CallbackFn(1),
            // The page's own origin, whose calls need no capability. Windows
            // serves the page from http://tauri.localhost and takes a
            // tauri:// call for a remote site's, which the kit grants nothing.
            url: if cfg!(windows) { "http://tauri.localhost" } else { "tauri://localhost" }.parse().unwrap(),
            body,
            headers,
            invoke_key: tauri::test::INVOKE_KEY.into(),
        }
    }

    /// The payloads of the events `event` the page has heard so far, in order.
    pub(crate) fn heard(&self, event: &str) -> Vec<Value> {
        assert!(EVENTS.contains(&event), "no event {event} is sent (testkit::EVENTS)");
        self.app.state::<Heard>().sent.lock().unwrap().get(event).cloned().unwrap_or_default()
    }

    /// The next event `event` that `which` says yes to waits at `gate` as
    /// it's sent, once: heard, its sender not yet gone on, so the test sees
    /// what the app has done by then.
    pub(crate) fn holds_sent(&self, event: &str, which: impl Fn(&Value) -> bool + Send + 'static, gate: &Gate) {
        assert!(EVENTS.contains(&event), "no event {event} is sent (testkit::EVENTS)");
        let held = SendHeld { event: event.into(), which: Box::new(which), gate: gate.clone(), begun: false };
        self.app.state::<Heard>().holds.lock().unwrap().push(held);
    }

    /// A file on this computer, `name` (with its extension), holding
    /// `media`, added to the library as a VOD (`library::add_file`).
    pub(crate) fn add_file(&self, name: &str, media: &Media) -> Vod {
        library::add_file(&self.db(), &self.files, name, media)
    }

    /// A video file, `name`, `duration` seconds long (`Media::video`), added.
    pub(crate) fn add_video_file(&self, name: &str, duration: f64) -> Vod {
        self.add_file(name, &Media::video(duration))
    }

    /// A VOD of `platform` (youtube, twitch, kick) with `id`, `duration`
    /// seconds long, added to the library; the fake site serves it.
    pub(crate) fn add_site_vod(&self, platform: &str, id: &str, title: &str, duration: f64) -> Vod {
        let vod = library::add_site_vod(&self.db(), platform, id, title, duration);
        self.yt_dlp.serves(details(&vod));
        vod
    }

    /// `add_site_vod`, the VOD streamed on `channel`.
    pub(crate) fn add_site_vod_of(&self, platform: &str, id: &str, title: &str, duration: f64, channel: &str) -> Vod {
        let vod = library::add_site_vod_of(&self.db(), platform, id, title, duration, Some(channel));
        self.yt_dlp.serves(details(&vod));
        vod
    }

    /// `text` is said in VOD `vod_id` from `start` seconds (`library::said`).
    pub(crate) fn says(&self, vod_id: i64, start: f64, text: &str) {
        library::says(&mut self.db(), vod_id, library::said(start, text));
    }

    /// `says`, by `speaker`, as an imported VODscription names who says a line.
    pub(crate) fn says_as(&self, vod_id: i64, start: f64, text: &str, speaker: &str) {
        library::says_as(&mut self.db(), vod_id, library::said(start, text), speaker);
    }

    /// An edit, "Best of", already in the library: `pieces` end to end, each
    /// a VOD's id and the seconds of it it plays, `(vod, start, end)`. Its id.
    pub(crate) fn edit_of(&self, pieces: &[(i64, f64, f64)]) -> i64 {
        let db = self.db();
        let edit = db.add_edit("Best of").unwrap().id;
        for &(vod, start, end) in pieces {
            db.add_piece(edit, vod, (start, end), "piece", None).unwrap();
        }
        edit
    }

    /// Clip `clip` dragged out of the window and let go on an editor that
    /// takes the file itself (`drag_clip`, through the kit's drag), the drag
    /// waited out: the file it was given.
    pub(crate) fn dragged_out(&self, clip: &Clip) -> PathBuf {
        self.drag_out(&[clip.id]).unwrap();
        let drag = self.drags().last();
        drag.let_go(LetGo::On(Receiver::taking_files("Kdenlive")));
        self.drag_ended();
        let given = drag.given();
        assert_eq!(given.len(), 1, "clip {} not handed out", clip.id);
        given[0].clone()
    }

    /// Waits till the list of jobs (`list_jobs`) shows no VOD being erased,
    /// nor waiting to be.
    pub(crate) fn erasures_done(&self) {
        eventually("the erasures done", || {
            let jobs = self.invoke("list_jobs", serde_json::json!({})).unwrap();
            jobs.as_array().unwrap().iter().all(|job| job["kind"] != "erase")
        });
    }

    /// Makes a clip of VOD `vod_id` from `from` to `to` ("0:10", "1:02:03.5")
    /// as Clip in the clip bar does (`clips::add_clip`), and waits till its
    /// file is made or has failed (`made`).
    pub(crate) fn make_clip(&self, vod_id: i64, from: &str, to: &str) -> Clip {
        let clip = self.add_clip(vod_id, from, to).unwrap();
        self.made(clip.id)
    }

    /// `clips::add_clip`'s answer, its file not waited for.
    pub(crate) fn add_clip(&self, vod_id: i64, from: &str, to: &str) -> CmdResult<Clip> {
        self.run(crate::clips::add_clip(self.handle().clone(), vod_id, at(from), at(to), None))
    }

    /// Clip `id` once the clips' queue is done with it: made, failed or
    /// canceled.
    pub(crate) fn made(&self, id: i64) -> Clip {
        eventually(&format!("clip {id} made"), || {
            let (running, waiting) = self.state().clips.listed();
            // A clip canceled as it was made says so once its job has ended.
            let unmade = self.clip(id).is_some_and(|c| matches!(c.status, ClipStatus::Waiting | ClipStatus::Cutting));
            running != Some(id) && !waiting.contains(&id) && !unmade
        });
        self.clip(id).unwrap_or_else(|| panic!("clip {id} is gone"))
    }

    /// Clip `id` as the library has it.
    pub(crate) fn clip(&self, id: i64) -> Option<Clip> {
        self.db().clip(id).unwrap()
    }

    /// The clips VOD `vod_id`'s clip bar has, in its order.
    pub(crate) fn clips(&self, vod_id: i64) -> Vec<Clip> {
        self.db().clips(vod_id).unwrap()
    }

    /// The fake media clip `clip`'s file holds (`Media`); panics if it
    /// isn't made.
    pub(crate) fn clip_media(&self, clip: &Clip) -> Media {
        assert_eq!(clip.status, ClipStatus::Ready, "clip {} isn't made: {:?}", clip.id, clip.error);
        let path = clip.file_path.as_deref().expect("a made clip's file");
        Media::read(Path::new(path)).unwrap_or_else(|| panic!("no media at {path}"))
    }
}

/// Where on the window a test's drop is let go (`TestApp::drop_files`).
const DROPPED_AT: (f64, f64) = (100.0, 100.0);

/// A file of a test's drop, being received (`TestApp::drop_files`).
pub(crate) type Giving = dragndrop_target::fake::Giving;

/// The fakes a test tells what to do before a start runs (`TestApp::on_with`).
pub(crate) struct Fakes<'a> {
    pub(crate) ffmpeg: &'a Ffmpeg,
    pub(crate) yt_dlp: &'a YtDlp,
    pub(crate) net: &'a Net,
}

/// How a test's app ends: the folder it works in, the code it ended
/// itself with, if it did (`exit`), and whether its test is over (`ends`).
struct Ending {
    folder: PathBuf,
    code: Mutex<Option<i32>>,
    over: AtomicBool,
}

/// Whether `app`'s test is over, and the app ends with it: what's written
/// again till the library takes it (`jobs::till_taken`) is given up, whatever
/// the test has the library refuse.
pub(crate) fn ends(app: &AppHandle) -> bool {
    app.try_state::<Ending>().is_some_and(|ending| ending.over.load(Ordering::SeqCst))
}

/// `tools::stop_tracked` for the test's app: what its quit stops of what
/// it started is the test's own, its fakes working in its folder; others
/// run beside it (`tools::stop_tracked_in`).
pub(crate) fn stop_tracked(app: &AppHandle) {
    fakes::stop_tracked_in(&app.state::<Ending>().folder);
    // The GPU add-on's download, setup's, the speech model's and the newer
    // tools' run on threads of the app's own, which the process's end would end: stopped
    // here, the library's writes stopped already, as they are when the
    // process ends.
    if let Some(state) = app.try_state::<AppState>() {
        lets_addon_end(&state.paths.local);
        state.gpu.end();
        state.setup.end();
        state.speech_model.end();
        state.newer_tools.end();
    }
}

/// The test's app ends itself with `code` (`lib.rs`'s `exit`), as the real
/// one's event loop ends: `ended`, quit's work, and the code kept for the
/// test (`TestApp::exited`).
pub(crate) fn exit(app: &AppHandle, code: i32) {
    *app.state::<Ending>().code.lock().unwrap() = Some(code);
    crate::ended(app);
}

/// The folders whose disk takes no hard links (`TestApp::takes_no_hard_links`),
/// one per test that says so: the tests run at once, in one process.
static NO_LINKS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn no_links() -> MutexGuard<'static, Vec<PathBuf>> {
    NO_LINKS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether a hard link at `at` fails, its disk taking none.
pub(crate) fn refuses_links(at: &Path) -> bool {
    no_links().iter().any(|dir| at.starts_with(dir))
}

/// The threads the app's commands start of their own and don't wait for
/// (`started`), for the test's app to wait for (`TestApp::threads_done`):
/// one still reading the state as the app ends would read freed memory.
#[derive(Default)]
pub(crate) struct Started(Mutex<Vec<std::thread::JoinHandle<()>>>);

impl Started {
    /// The threads, though a test failed holding them.
    fn lock(&self) -> MutexGuard<'_, Vec<std::thread::JoinHandle<()>>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// The chat queue as the app's start runs it (`chats::run`), for a test
/// (`TestApp::fetches_chats`): what's asked of it is relayed till the test
/// ends, then the queue ends once its fetch under way has.
struct ChatQueue {
    ending: Arc<AtomicBool>,
    relay: std::thread::JoinHandle<()>,
    queue: std::thread::JoinHandle<()>,
}

impl ChatQueue {
    /// Ends it: nothing more is relayed, `stop` stops the fetch under way,
    /// and the queue ends once it has.
    fn end(self, stop: impl FnOnce()) {
        self.ending.store(true, Ordering::SeqCst);
        let _ = self.relay.join();
        stop();
        let _ = self.queue.join();
    }
}

/// A command of `app`'s started `thread`, which it doesn't wait for: the
/// test's app waits for it before it ends.
pub(crate) fn started(app: &AppHandle, thread: std::thread::JoinHandle<()>) {
    // An app the kit didn't start has no list: the thread is its test's.
    if let Some(started) = app.try_state::<Started>() {
        started.lock().push(thread);
    }
}

/// Runs `check`, then `then`, then fails as `check` did, if it did: a gate
/// left closed by a failed check is opened first, so the app can end.
pub(crate) fn checked_then(check: impl FnOnce(), then: impl FnOnce()) {
    let checked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(check));
    then();
    if let Err(failed) = checked {
        std::panic::resume_unwind(failed);
    }
}

/// The details the fake site serves of site VOD `vod` (`yt_dlp::details`),
/// its channel among them.
fn details(vod: &Vod) -> Value {
    let info = &vod.info;
    let mut details =
        yt_dlp::details(&info.platform, &info.platform_id, &info.url, &info.title, info.duration.unwrap_or_default());
    if let Some(channel) = &info.channel {
        details["channel"] = channel.as_str().into();
    }
    details
}

/// The app's workers, sidecars beside the app (`tools::sidecar`), are each
/// at one path for every test in this process, so one fake there passes each
/// run on to its test's own (`Worker`), found by the model folder the app
/// gives it, which is in its library.
fn routes() -> MutexGuard<'static, Vec<(PathBuf, PathBuf)>> {
    static ROUTES: Mutex<Vec<(PathBuf, PathBuf)>> = Mutex::new(Vec::new());
    ROUTES.lock().unwrap_or_else(|e| e.into_inner())
}

/// A fake worker for the library at `paths`, its model installed, unless
/// the test gives one to download (`TestApp::speech_model`), and each run
/// of the sidecar for it passed on to it (`relay`).
fn fake_worker(paths: &vodscribe_core::Paths) -> Worker {
    static SIDECAR: OnceLock<Fake> = OnceLock::new();
    SIDECAR.get_or_init(|| fake_sidecar("vodscribe-worker"));
    if !SpeechModel::is_given(&paths.models()) {
        install_model(&paths.model_dir(), &vodscribe_core::model::CPU_MODEL);
    }
    routed_worker(paths, "vodscribe-worker", paths.model_dir())
}

/// Sidecar `name` beside the app, faked: each run goes to its test's own.
fn fake_sidecar(name: &str) -> Fake {
    let exe = std::env::current_exe().unwrap();
    fakes::fake(exe.with_file_name(format!("{name}{}", std::env::consts::EXE_SUFFIX)), relay)
}

/// The test's own worker for the library at `paths`, which has the runs of
/// sidecar `name` with the model at `model`.
fn routed_worker(paths: &vodscribe_core::Paths, name: &str, model: PathBuf) -> Worker {
    let worker = Worker::at(paths.root.with_file_name("worker").join(name));
    routes().push((model, worker.path().to_path_buf()));
    worker
}

/// Model `spec` (the CPU worker's, the GPU add-on's) at `dir`, as
/// installed: `model::is_installed` goes by each file's size, so each is
/// that long and empty (`empty_file`). They go with the test's folder.
pub(crate) fn install_model(dir: &Path, spec: &vodscribe_core::model::ModelSpec) {
    if vodscribe_core::model::is_installed(dir, spec) {
        return;
    }
    std::fs::create_dir_all(dir).unwrap();
    for file in spec.files {
        empty_file(&dir.join(file.name), file.size);
    }
}

/// A program `name` on the computer's PATH, in `dir`: an executable file,
/// and where it is. The app finds it there once told of `dir`
/// (`fakes::path_for`).
pub(crate) fn on_the_path(dir: &Path, name: &str) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&path, b"").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

/// A file at `path` `size` bytes long with nothing written in it, which
/// takes no room on the disk.
pub(crate) fn empty_file(path: &Path, size: u64) {
    let file = std::fs::File::create(path).unwrap();
    // NTFS sets the room aside for a file made longer, unless it's sparse.
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::IO::DeviceIoControl;
        use windows::Win32::System::Ioctl::FSCTL_SET_SPARSE;
        let handle = HANDLE(file.as_raw_handle());
        // SAFETY: the handle is the open file's, and the call is given no
        // buffers (none means sparse) and waits for its answer.
        unsafe { DeviceIoControl(handle, FSCTL_SET_SPARSE, None, 0, None, 0, Some(&mut 0), None) }.unwrap();
    }
    file.set_len(size).unwrap();
}

/// Runs the test's own worker with the arguments the app gave, passing on
/// what it writes, and stops it when the app stops this run.
fn relay(run: &mut Run) -> i32 {
    let model = run.after("--model").map(PathBuf::from);
    let Some(to) = routes().iter().find(|(m, _)| Some(m) == model.as_ref()).map(|(_, w)| w.clone()) else {
        run.err("Error: no test's worker for this library\n");
        return 1;
    };
    let mut cmd = vodscribe_core::tools::command(&to);
    cmd.args(run.args());
    let mut child = vodscribe_core::tools::spawn(&mut cmd).unwrap();
    let errors = vodscribe_core::tools::drain(child.stderr.take().unwrap());
    let (tx, rx) = mpsc::channel();
    vodscribe_core::tools::send_lines(child.stdout.take().unwrap(), tx);
    loop {
        match rx.recv_timeout(Duration::from_millis(2)) {
            Ok(line) => run.out(&format!("{line}\n")),
            Err(mpsc::RecvTimeoutError::Timeout) if run.stopped() => {
                child.kill_tree();
                return 255;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let status = child.wait().unwrap();
    run.err(&errors.join().unwrap_or_default());
    status.code().unwrap_or(255)
}

/// Where in the app's own code a test holds it at a gate.
#[derive(Clone, Copy, PartialEq)]
enum Held {
    /// A pasted clip's copy of its file, written (`TestApp::holds_copies`).
    Copies,
    /// A copy made for Show in folder, written (`TestApp::holds_copies_to_show`).
    CopiesToShow,
    /// A file named for Show in folder, not yet noted (`TestApp::holds_named`).
    Named,
    /// A clip's cut, its encode over (`TestApp::holds_cut_ends`).
    CutEnds,
    /// A clip's or edit's new file being recorded, this many of its writes
    /// to the library done (`TestApp::holds_recording`).
    Recording(usize),
    /// `forget_gone_clips`, its files looked at (`TestApp::holds_gone_looks`).
    GoneLooks,
    /// An erasure between its parts (`TestApp::holds_erasures`).
    BetweenParts,
    /// An erasure's part erased, the library held (`TestApp::holds_erasure_parts`).
    InAPart,
    /// An edit's plan worked out, not yet played (`TestApp::holds_plans`).
    Planned,
    /// More of a VOD's footage read, not yet played (`TestApp::holds_growth`).
    Growth,
    /// The storyboards' sweep, the library read (`Folder::holds_sweeps`).
    Sweep,
    /// The storyboards, about to look at a VOD's files (`TestApp::holds_file_looks`).
    FileLooks,
    /// The worker's start (`Folder::holds_worker_start`).
    WorkerStart,
    /// A wait for a VOD's work to stop, the work still running
    /// (`TestApp::holds_work_waits`).
    WorkWaits,
    /// A queue passing over a download of a VOD's kept video, the other
    /// writing it (`TestApp::holds_video_waits`).
    VideoWaits,
    /// A look at transcription's queue that failed
    /// (`TestApp::holds_failed_looks`).
    FailedLooks,
    /// Downloads passed over, the page not yet told
    /// (`TestApp::holds_video_passed`).
    VideoPassed,
    /// A video asked for, the page not yet told
    /// (`TestApp::holds_video_asked`).
    VideoAsked,
    /// Video downloads being stopped, the one running not yet
    /// (`TestApp::holds_video_stops`).
    VideoStops,
    /// A video download over, the queue not yet done with it
    /// (`TestApp::holds_video_ends`).
    VideoEnds,
    /// No video kept any more, its files not yet deleted
    /// (`TestApp::holds_video_deletes`).
    VideoDeletes,
    /// The GPU add-on's install over, not yet settled
    /// (`TestApp::holds_addon_ends`).
    AddonEnds,
    /// A VOD about to be taken out of the list (`TestApp::holds_removals`).
    Removals,
    /// A VOD just taken out of the list (`TestApp::holds_removed`).
    Removed,
    /// Work that doesn't stop when told (`TestApp::busy_till`): never waited
    /// at, only opened as the app ends.
    Busy,
}

/// The gates the app's own code waits at, each with where (`Held`) and the
/// library's folder it's for: the tests run at once, in one process.
static HELD: Mutex<Vec<(Held, PathBuf, Gate)>> = Mutex::new(Vec::new());

fn held() -> MutexGuard<'static, Vec<(Held, PathBuf, Gate)>> {
    HELD.lock().unwrap_or_else(|e| e.into_inner())
}

/// Waits at the gate `at` is held at in the library `file` is in (or whose
/// folder it is), if its test holds it there.
fn hold(at: Held, file: &Path) {
    let gate = held().iter().find(|(h, dir, _)| *h == at && file.starts_with(dir)).map(|(_, _, gate)| gate.clone());
    if let Some(gate) = gate {
        gate.wait();
    }
}

/// Opens the gate the GPU add-on's install waits at as it ends
/// (`TestApp::holds_addon_ends`), if its test holds it there: its thread is
/// about to be waited for.
fn lets_addon_end(clips: &Path) {
    for (_, _, gate) in held().iter().filter(|(h, dir, _)| *h == Held::AddonEnds && dir == clips) {
        gate.open();
    }
}

/// A pasted clip's file was just copied to `to`: it waits there if its
/// test holds copies (`TestApp::holds_copies`).
pub(crate) fn copied(to: &Path) {
    hold(Held::Copies, to);
}

/// A file to show in its folder was just copied to `part`: it waits there if
/// its test holds those (`TestApp::holds_copies_to_show`).
pub(crate) fn copied_to_show(part: &Path) {
    hold(Held::CopiesToShow, part);
}

/// A file to show in its folder was just named `given`, not yet noted: it
/// waits there if its test holds those (`TestApp::holds_named`).
pub(crate) fn named_to_show(given: &Path) {
    hold(Held::Named, given);
}

/// A clip's encode into `out` is over: it waits there if its test holds
/// cuts' ends (`TestApp::holds_cut_ends`).
pub(crate) fn cut_ended(out: &Path) {
    hold(Held::CutEnds, out);
}

/// `writes` of the writes that record `out`, a clip's or edit's new file, are
/// done: it waits there if its test holds it (`TestApp::holds_recording`).
pub(crate) fn recording(out: &Path, writes: usize) {
    hold(Held::Recording(writes), out);
}

/// `forget_gone_clips` has looked at the clips' files in the library whose
/// folder is `library`: it waits there if its test holds those looks
/// (`TestApp::holds_gone_looks`).
pub(crate) fn gone_looked(library: &Path) {
    hold(Held::GoneLooks, library);
}

/// An erasure has erased a part and let go of the library: it waits there
/// if its test holds erasures (`TestApp::holds_erasures`).
pub(crate) fn between_parts(app: &AppHandle) {
    hold(Held::BetweenParts, &app.state::<AppState>().paths.local);
}

/// An erasure has erased a part, the library still held: it waits there if
/// its test holds erasures' parts (`TestApp::holds_erasure_parts`).
pub(crate) fn in_a_part(app: &AppHandle) {
    hold(Held::InAPart, &app.state::<AppState>().paths.local);
}

/// A wait for a VOD's work to stop has found it still running: it waits
/// there if its test holds those waits (`TestApp::holds_work_waits`).
pub(crate) fn work_waits(app: &AppHandle) {
    hold(Held::WorkWaits, &app.state::<AppState>().paths.local);
}

/// A queue has passed over a download of a VOD's kept video, the other
/// writing it: it waits there if its test holds those
/// (`TestApp::holds_video_waits`).
pub(crate) fn video_waits(app: &AppHandle) {
    hold(Held::VideoWaits, &app.state::<AppState>().paths.local);
}

/// Transcription's download stage couldn't read its queue: it waits there if
/// its test holds those looks (`TestApp::holds_failed_looks`).
pub(crate) fn look_failed(app: &AppHandle) {
    hold(Held::FailedLooks, &app.state::<AppState>().paths.local);
}

/// The GPU add-on's install is over, not yet settled: it waits there if its
/// test holds those ends (`TestApp::holds_addon_ends`).
pub(crate) fn addon_settles(app: &AppHandle) {
    hold(Held::AddonEnds, &app.state::<AppState>().paths.local);
}

/// A VOD is about to be taken out of the list: its removal waits there if
/// its test holds that (`TestApp::holds_removals`).
pub(crate) fn removes(app: &AppHandle) {
    hold(Held::Removals, &app.state::<AppState>().paths.local);
}

/// A VOD was just taken out of the list: the rest of its removal waits
/// there if its test holds that (`TestApp::holds_removed`).
pub(crate) fn removed(app: &AppHandle) {
    hold(Held::Removed, &app.state::<AppState>().paths.local);
}

/// The videos' queue has passed over what waits for a transcription's
/// download: it waits there if its test holds that
/// (`TestApp::holds_video_passed`).
pub(crate) fn video_passed(app: &AppHandle) {
    hold(Held::VideoPassed, &app.state::<AppState>().paths.local);
}

/// A video was asked for, its download queued: it waits there if its test
/// holds that (`TestApp::holds_video_asked`).
pub(crate) fn video_asked(app: &AppHandle) {
    hold(Held::VideoAsked, &app.state::<AppState>().paths.local);
}

/// Video downloads of the library at `paths` are being stopped, the one
/// running about to be: it waits there if its test holds that
/// (`TestApp::holds_video_stops`).
pub(crate) fn video_stops(paths: &vodscribe_core::Paths) {
    hold(Held::VideoStops, &paths.local);
}

/// A video download of the library at `paths` is over, the page told: its
/// job waits there if its test holds that (`TestApp::holds_video_ends`).
pub(crate) fn video_ends(paths: &vodscribe_core::Paths) {
    hold(Held::VideoEnds, &paths.local);
}

/// A video of the library at `paths` is no longer kept, its files about to
/// be deleted: it waits there if its test holds those deletes
/// (`TestApp::holds_video_deletes`).
pub(crate) fn deletes_video(paths: &vodscribe_core::Paths) {
    hold(Held::VideoDeletes, &paths.local);
}

/// An edit's plan is worked out: it waits there if its test holds plans
/// (`TestApp::holds_plans`).
pub(crate) fn planned(app: &AppHandle) {
    hold(Held::Planned, &app.state::<AppState>().paths.local);
}

/// What's in of a VOD's footage has been read, for the player open: it waits
/// there if its test holds that (`TestApp::holds_growth`).
pub(crate) fn growth_read(app: &AppHandle) {
    hold(Held::Growth, &app.state::<AppState>().paths.local);
}

/// The storyboards' sweep has read the library's VODs: it waits there if
/// its test holds sweeps (`Folder::holds_sweeps`).
pub(crate) fn sweep_read(app: &AppHandle) {
    hold(Held::Sweep, &app.state::<AppState>().paths.local);
}

/// The storyboards are about to look at a VOD's files: they wait there if
/// the test holds that (`TestApp::holds_file_looks`).
pub(crate) fn looks_at_files(app: &AppHandle) {
    hold(Held::FileLooks, &app.state::<AppState>().paths.local);
}

/// The gate the worker's start waits at in the library whose folder is
/// `library`, if its test holds it there (`Folder::holds_worker_start`).
pub(crate) fn worker_start_held(library: &Path) -> Option<Gate> {
    held().iter().find(|(h, dir, _)| *h == Held::WorkerStart && dir == library).map(|(_, _, gate)| gate.clone())
}

/// The app's clock in a test (`TestApp::clock`): it stands still till the
/// test moves it, so what goes by the time (a cut's progress, sent at most
/// every quarter second) happens when the test says. Each app's own.
pub(crate) struct Clock(Mutex<Instant>);

impl Default for Clock {
    fn default() -> Self {
        Clock(Mutex::new(Instant::now()))
    }
}

impl Clock {
    /// The time now, as the app reads it.
    pub(crate) fn now(&self) -> Instant {
        *self.0.lock().unwrap()
    }

    /// Moves it on by `by`.
    pub(crate) fn advance(&self, by: Duration) {
        *self.0.lock().unwrap() += by;
    }
}

/// The app's `Clock`.
pub(crate) fn clock(app: &AppHandle) -> &Clock {
    app.state::<Clock>().inner()
}

/// The variables the app was started with, in a test (`TestApp::started_with`):
/// the test's own, none of the process's; and whether it was packaged
/// (`TestApp::packaged`).
#[derive(Default)]
pub(crate) struct Env {
    vars: Mutex<HashMap<String, String>>,
    packaged: AtomicBool,
}

impl Env {
    /// Variable `name`, if the test set it.
    pub(crate) fn var(&self, name: &str) -> Option<String> {
        self.vars.lock().unwrap().get(name).cloned()
    }

    /// Whether the test said the app was packaged.
    pub(crate) fn packaged(&self) -> bool {
        self.packaged.load(Ordering::SeqCst)
    }
}

/// The app's `Env` (system.rs).
pub(crate) fn env(app: &AppHandle) -> &Env {
    app.state::<Env>().inner()
}

/// Where the app's resources are, in a test (`TestApp::ships`): in its own
/// folder, beside its library.
pub(crate) fn resource_dir(app: &AppHandle) -> PathBuf {
    app.state::<Ending>().folder.join("resources")
}

/// The screen the player draws on, as the tests have it (screen.rs): none
/// till the test gives the window one (`TestApp::with_screen`); then the
/// frame it shows is kept, and once it's closed, for good, it shows nothing
/// more, as the real one.
#[derive(Default)]
pub(crate) struct Screen {
    attached: AtomicBool,
    closed: AtomicBool,
    showing: Mutex<Option<Arc<vodscribe_player::decode::Frame>>>,
    shows: AtomicU64,
}

impl Screen {
    pub(crate) fn attached(&self) -> bool {
        self.attached.load(Ordering::SeqCst)
    }

    /// The frame on it: None while it's black, or before anything's shown.
    pub(crate) fn showing(&self) -> Option<Arc<vodscribe_player::decode::Frame>> {
        self.showing.lock().unwrap().clone()
    }

    /// The number in its file of the fake video frame on it
    /// (`media::frame_number`), once one shows (waited for).
    pub(crate) fn frame_shown(&self) -> u64 {
        eventually("a frame on the screen", || self.showing().is_some());
        frame_number(&self.showing().unwrap())
    }

    /// How many times it's been shown something, a frame or black.
    pub(crate) fn shows(&self) -> u64 {
        self.shows.load(Ordering::SeqCst)
    }

    /// Whether it's been taken away for good (`screen::close`).
    pub(crate) fn closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub(crate) fn show(&self, frame: Option<Arc<vodscribe_player::decode::Frame>>) {
        // Under the frame's lock, as `close` sets it closed: none comes after.
        let mut showing = self.showing.lock().unwrap();
        if self.attached() && !self.closed() {
            *showing = frame;
            self.shows.fetch_add(1, Ordering::SeqCst);
        }
    }

    pub(crate) fn close(&self) {
        let _showing = self.showing.lock().unwrap();
        self.closed.store(true, Ordering::SeqCst);
    }
}

/// The app's `Screen` (screen.rs).
pub(crate) fn screen(app: &AppHandle) -> &Screen {
    app.state::<Screen>().inner()
}

/// The number in its file of fake video frame `frame`, as the fake ffmpeg
/// decodes it (`media::numbered_frame`).
pub(crate) fn frame_number(frame: &vodscribe_player::decode::Frame) -> u64 {
    vodscribe_core::testkit::media::frame_number(&frame.yuv, frame.width, frame.height, 0)
        .expect("a fake video's frame")
}

/// `stamp` (`0:10`, `1:02:03.5`, `75`) in seconds.
pub(crate) fn at(stamp: &str) -> f64 {
    stamp
        .split(':')
        .try_fold(0.0, |total, part| part.parse::<f64>().map(|n| total * 60.0 + n))
        .expect("a time as 1:02:03")
}

/// Whether two lengths in seconds are the same to the millisecond.
pub(crate) fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.001
}

/// The system's desktop as the tests have it (system.rs): what it was asked
/// to show and open.
#[derive(Default)]
pub(crate) struct Desktop {
    shown: Mutex<Vec<PathBuf>>,
    /// The thread that asked for the last one.
    shown_on: Mutex<Option<ThreadId>>,
    opened: Mutex<Vec<PathBuf>>,
}

impl Desktop {
    /// The files shown in the file manager, in order.
    pub(crate) fn shown(&self) -> Vec<PathBuf> {
        self.shown.lock().unwrap().clone()
    }

    /// The thread the last one was asked for on.
    pub(crate) fn shown_on(&self) -> Option<ThreadId> {
        *self.shown_on.lock().unwrap()
    }

    /// The files, folders and links opened, in order.
    pub(crate) fn opened(&self) -> Vec<PathBuf> {
        self.opened.lock().unwrap().clone()
    }

    pub(crate) fn reveal(&self, path: &Path) -> CmdResult<()> {
        self.shown.lock().unwrap().push(path.into());
        *self.shown_on.lock().unwrap() = Some(std::thread::current().id());
        Ok(())
    }

    pub(crate) fn open(&self, path: &Path) -> CmdResult<()> {
        self.opened.lock().unwrap().push(path.into());
        Ok(())
    }
}

/// The app's `Desktop` (system.rs).
pub(crate) fn desktop(app: &AppHandle) -> &Desktop {
    app.state::<Desktop>().inner()
}

/// The system's drags out of the window as the tests have them
/// (drag_source): each begun is kept (`last`) until the test lets it go
/// where it says (`Drag::let_go`). The drag offers the files as the
/// system's do (`dragndrop_source`): each asked after as it's made, the
/// receiver told how it went, and the app hears the end as it would.
#[derive(Default)]
pub(crate) struct Drags {
    /// The next drag is refused: the button came up before it could begin.
    early: AtomicBool,
    begun: Mutex<Vec<Arc<Drag>>>,
    /// The app is ending: receivers waiting for a file stop.
    ended: Arc<AtomicBool>,
}

impl Drags {
    /// The button comes up before the next drag can begin, so it doesn't
    /// (`ReleasedEarly`).
    pub(crate) fn releases_early(&self) {
        self.early.store(true, Ordering::SeqCst);
    }

    /// How many drags have begun.
    pub(crate) fn begun(&self) -> usize {
        self.begun.lock().unwrap().len()
    }

    /// The last drag begun; panics if none has.
    pub(crate) fn last(&self) -> Arc<Drag> {
        self.begun.lock().unwrap().last().cloned().expect("a drag begun")
    }

    /// The app's end: each receiver stops waiting, and is waited for. What
    /// the drags hold of the app goes with them.
    fn end(&self) {
        self.ended.store(true, Ordering::SeqCst);
        let begun = std::mem::take(&mut *self.begun.lock().unwrap());
        for drag in begun {
            if let Some(receiving) = drag.receiving.lock().unwrap().take() {
                let _ = receiving.join();
            }
        }
    }

    fn start(
        &self,
        items: Vec<Box<dyn crate::drag_source::Item>>,
        image: &[u8],
        resolve: Option<Arc<crate::resolve::Watch>>,
        on: impl Fn(crate::drag_source::Event) + Send + Sync + 'static,
    ) -> anyhow::Result<()> {
        if self.early.swap(false, Ordering::SeqCst) {
            return Err(crate::drag_source::ReleasedEarly.into());
        }
        let drag = Drag {
            items,
            image: image.to_vec(),
            resolve,
            on: Box::new(on),
            given: Mutex::default(),
            app_ended: self.ended.clone(),
            receiving: Mutex::default(),
        };
        self.begun.lock().unwrap().push(Arc::new(drag));
        Ok(())
    }
}

/// Begins a drag of `items` out of `window`, showing `image`, as each
/// system's `drag_source::start` does: the tests' (`Drags`). On Linux,
/// `resolve` refuses the files to DaVinci Resolve as it asks.
pub(crate) fn start_drag(
    window: &WebviewWindow,
    items: Vec<Box<dyn crate::drag_source::Item>>,
    image: &[u8],
    #[cfg(target_os = "linux")] resolve: Arc<crate::resolve::Watch>,
    on: impl Fn(crate::drag_source::Event) + Send + Sync + 'static,
) -> anyhow::Result<()> {
    #[cfg(target_os = "linux")]
    let resolve = Some(resolve);
    #[cfg(not(target_os = "linux"))]
    let resolve = None;
    window.app_handle().state::<Drags>().start(items, image, resolve, on)
}

/// Where a drag out of the window is let go (`Drag::let_go`).
pub(crate) enum LetGo {
    /// Called off (Escape).
    CalledOff,
    /// Back on the app's own window.
    Back,
    /// On nothing, or an app that refused it.
    Nowhere,
    /// On another app, which asks for the files.
    On(Receiver),
}

/// An app a drag is let go on (`LetGo::On`).
pub(crate) struct Receiver {
    /// Its name, where the system says (X11's window class); None where
    /// it doesn't (Wayland).
    pub(crate) name: Option<String>,
    pub(crate) takes: Takes,
}

/// What an app a drag is let go on takes of its files.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Takes {
    /// The files themselves, by their addresses, waiting for those still
    /// being made (a file manager, most editors).
    Files,
    /// Copies of them written for it, waiting for those still being made
    /// (a macOS file promise, Explorer's virtual files): still the app's
    /// own files.
    Copies,
    /// Only files already made: one still being made, it takes none.
    FinishedOnly,
}

impl Receiver {
    /// An app named `name` that takes the files themselves (`Takes::Files`).
    pub(crate) fn taking_files(name: &str) -> Self {
        Receiver { name: Some(name.into()), takes: Takes::Files }
    }

    /// An app named `name` that takes copies written for it (`Takes::Copies`).
    pub(crate) fn taking_copies(name: &str) -> Self {
        Receiver { name: Some(name.into()), takes: Takes::Copies }
    }

    /// An app named `name` that takes only files already made.
    pub(crate) fn finished_only(name: &str) -> Self {
        Receiver { name: Some(name.into()), takes: Takes::FinishedOnly }
    }
}

/// A drag out of the window, begun (`Drags::last`): what it offers, and
/// what the app it was let go on was given.
pub(crate) struct Drag {
    items: Vec<Box<dyn crate::drag_source::Item>>,
    image: Vec<u8>,
    resolve: Option<Arc<crate::resolve::Watch>>,
    on: Box<dyn Fn(crate::drag_source::Event) + Send + Sync>,
    given: Mutex<Vec<PathBuf>>,
    app_ended: Arc<AtomicBool>,
    /// The thread that plays where it was let go, till the drag is over.
    receiving: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Drag {
    /// The names its files go by where they're dropped, in order.
    pub(crate) fn names(&self) -> Vec<String> {
        self.items.iter().map(|item| item.name()).collect()
    }

    /// Its files' types, as macOS names them.
    pub(crate) fn file_types(&self) -> Vec<String> {
        self.items.iter().map(|item| item.file_type()).collect()
    }

    /// Whether macOS offers it as a copy only (`dragndrop_source::Item::only_copied`).
    pub(crate) fn only_copied(&self) -> bool {
        self.items.iter().any(|item| item.only_copied())
    }

    /// The picture shown under the pointer (a PNG).
    pub(crate) fn image(&self) -> &[u8] {
        &self.image
    }

    /// The files the app it was let go on was given, in order: none till
    /// it has every one.
    pub(crate) fn given(&self) -> Vec<PathBuf> {
        self.given.lock().unwrap().clone()
    }

    /// Lets it go `where`. On another app, it's heard as let go there at
    /// once, as the system says on its own thread; that app then asks for
    /// the files, waiting for those still being made if it does
    /// (`Takes`), and the drag is over once it has them or one fails. The
    /// end is heard on a thread of its own, as the system's is
    /// (`TestApp::drag_ended` waits for it).
    pub(crate) fn let_go(self: &Arc<Self>, to: LetGo) {
        use crate::drag_source::Event;
        if let LetGo::On(_) = to {
            (self.on)(Event::LetGo);
        }
        let drag = self.clone();
        let receiving = std::thread::spawn(move || {
            let Some(outcome) = drag.receive(to) else { return };
            (drag.on)(Event::Ended(outcome));
        });
        *self.receiving.lock().unwrap() = Some(receiving);
    }

    /// How the drag let go `to` ends; None if the app ended first.
    fn receive(&self, to: LetGo) -> Option<dragndrop_source::Outcome> {
        use dragndrop_source::{Ending, Failure, Outcome};
        let nothing =
            |ending| Outcome { ending, delivered: false, copied: false, failure: None, made: false, receiver: None };
        let receiver = match to {
            LetGo::CalledOff => return Some(nothing(Ending::CalledOff)),
            LetGo::Back => return Some(nothing(Ending::Back)),
            LetGo::Nowhere => return Some(nothing(Ending::Nowhere)),
            LetGo::On(receiver) => receiver,
        };
        // On Linux, as `drag_source::linux` asks: Resolve, told by its
        // window's class, is refused the files, and refuses the drop.
        if let Some(resolve) = self.resolve.as_ref().filter(|r| r.applies()) {
            match receiver.name.as_deref() {
                Some(class) if resolve.refuses(Some(class), None) => return Some(nothing(Ending::Nowhere)),
                Some(_) => {}
                None => resolve.unnamed(),
            }
        }
        let mut told = false;
        let (given, failure) = loop {
            match self.settled() {
                Some(Ok(paths)) => break (Some(paths), None),
                Some(Err(why)) => break (None, Some(Failure::Failed(why))),
                // Answered with none, as it asked.
                None if receiver.takes == Takes::FinishedOnly => break (None, None),
                None => {
                    if !told {
                        told = true;
                        self.waits();
                    }
                    if self.app_ended.load(Ordering::SeqCst) {
                        return None;
                    }
                    // As the system's hold looks again at each tick.
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
            }
        };
        let delivered = given.is_some();
        *self.given.lock().unwrap() = given.unwrap_or_default();
        Some(Outcome {
            ending: Ending::Elsewhere,
            delivered,
            copied: delivered && receiver.takes == Takes::Copies,
            failure,
            made: matches!(self.settled(), Some(Ok(_))),
            receiver: receiver.name,
        })
    }

    /// The app it was let go on waits for those still being made, as the
    /// system's hold tells each.
    pub(crate) fn waits(&self) {
        for item in &self.items {
            if matches!(item.state(), crate::drag_source::State::Making(_)) {
                item.waited_for();
            }
        }
    }

    /// Its files' paths if all are made; else, if one won't be, why; else
    /// (some still being made) None.
    pub(crate) fn settled(&self) -> Option<Result<Vec<PathBuf>, String>> {
        use crate::drag_source::State;
        let mut paths = Vec::new();
        let mut making = false;
        for item in &self.items {
            match item.state() {
                State::Ready(path) => paths.push(path),
                State::Making(_) => making = true,
                State::Failed(why) => return Some(Err(why)),
            }
        }
        (!making).then_some(Ok(paths))
    }
}

mod tests;
