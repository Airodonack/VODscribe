//! The Tauri shell: app state and startup. The commands the UI calls live in
//! `vods` (the library), `setup` (setup, settings, GPU pack, storage),
//! `speech_model` (its download), `thumbnails`, `chats` and `clips`; `worker`
//! runs the download and transcription queue, and `chats` the chat replay one.

mod annotations;
// `tauri dev` serves the app from its dev server instead; tests still cover it.
#[cfg(any(not(dev), test))]
mod app_server;
mod chats;
mod choices;
mod clipboard;
mod clips;
mod drag_source;
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
mod drop_target;
#[cfg(feature = "e2e")]
mod e2e;
mod edits;
mod embed;
mod erase;
mod files;
mod footage;
mod history;
mod job_list;
mod jobs;
mod last_copy;
mod leaving;
mod library;
mod loopback;
mod media;
mod muted;
mod newer_tools;
mod page;
mod player;
mod quitting;
mod receive;
mod recovery;
mod resolve;
// Its shared resources are used as the queues move onto them.
#[cfg_attr(not(test), allow(dead_code))]
mod sched;
mod screen;
mod setup;
mod speech_model;
mod storyboards;
mod system;
#[cfg(test)]
mod testkit;
mod thumbnails;
mod videos;
mod vods;
#[cfg(target_os = "linux")]
mod webview;
mod worker;

use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::Context;
use tauri::Manager;
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
use vodscribe_core::db::Db;
use vodscribe_core::homes::{Folders, Home};
use vodscribe_core::{Paths, model};

use worker::Worker;

/// The runtime the app runs on: Tauri's own, or in the tests Tauri's mock
/// (`tauri::test`), so the commands run with the app's real state and no
/// window (`testkit`).
#[cfg(not(test))]
type Rt = tauri::Wry;
#[cfg(test)]
type Rt = tauri::test::MockRuntime;
type AppHandle = tauri::AppHandle<Rt>;
type WebviewWindow = tauri::WebviewWindow<Rt>;

struct AppState {
    paths: Paths,
    db: library::Library,
    /// A read-only connection for what the views ask for (the transcript,
    /// chat, stretches, clips), which never waits for the writes on `db`.
    reads: Mutex<Db>,
    /// Search's own read-only connection, so those reads never wait behind
    /// a search of seconds; the newest search typed wins (`Searcher`).
    searches: vodscribe_core::searcher::Searcher,
    worker: Worker,
    /// First-run setup's downloads; Deno's, behind the library, listed with the jobs.
    setup: setup::Install,
    /// The speech model's download, listed with the jobs.
    speech_model: speech_model::SpeechModel,
    /// The GPU add-on's download, listed with the jobs.
    gpu: setup::Install,
    /// The newer ffmpeg and Deno this version is pinned to, listed with the jobs.
    newer_tools: newer_tools::NewerTools,
    media: media::MediaServer,
    chat: chats::ChatQueue,
    /// Clips being cut and edits being rendered, one at a time (`clips`).
    clips: clips::Cutter,
    /// Removed VODs being erased (`vods`).
    sweeper: vods::Sweeper,
    /// What the two queues above are at, for the library's list of jobs (`job_list`).
    job_list: job_list::JobList,
    /// Files dropped on the window being received (`receive`), listed with the jobs.
    receives: receive::Receives,
    /// Footage for edits being downloaded (`footage`).
    footage: footage::Footage,
    /// Whole videos downloaded on request (`videos`).
    videos: videos::Videos,
    /// Storyboards being made (`storyboards`).
    storyboards: storyboards::Storyboards,
    /// What can be undone and redone (`history`).
    history: history::History,
    /// What Ctrl+C copied last (`clipboard`).
    clipboard: Mutex<Option<clipboard::Clipboard>>,
    /// The app's own player, playing a VOD's file (player.rs).
    player: player::Native,
    /// What a site's player appends, played by `player` (embed.rs).
    embed: embed::Embed,
    /// Links being looked up and files being read to add, by the interface's ticket, so one can be canceled.
    adding: Mutex<std::collections::HashMap<u64, std::sync::Arc<std::sync::atomic::AtomicBool>>>,
    /// VODs whose details are being refreshed (`vods::refresh_details`), one at a time each.
    refreshing: Mutex<std::collections::HashSet<i64>>,
    /// VODs Twitch was asked about as they played (`muted::muted_asked`), since the app started.
    mutes_asked: Mutex<std::collections::HashSet<i64>>,
    /// A quit that waits for a change to be saved (`quitting`).
    quit: quitting::Quit,
    /// The work that couldn't start with the app (`start_queues`), in the
    /// page's words, for it to say (`not_started`).
    not_started: Mutex<Vec<&'static str>>,
}

type CmdResult<T> = Result<T, String>;

/// Runs `f` with the library's read-only connection (`AppState::reads`) on a
/// blocking thread, so it waits for neither the async runtime nor writes.
async fn with_reads<T: Send + 'static>(
    app: AppHandle,
    f: impl FnOnce(&Db) -> anyhow::Result<T> + Send + 'static,
) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(move || f(&app.state::<AppState>().reads.lock().unwrap()))
        .await
        .map_err(err)?
        .map_err(err)
}

fn err(e: impl Into<anyhow::Error>) -> String {
    format!("{:#}", e.into())
}

/// With VODSCRIBE_TRACE_EXIT set, each step of quitting goes to stderr with
/// the milliseconds since the first (the quit asked for), so where quitting's
/// time goes can be read (tests/e2e/scenarios/perf-exit.mjs). The first line
/// says when that was, in milliseconds since the epoch, to line the steps up
/// with the process's end as seen from outside.
fn trace_exit(step: &str) {
    use std::sync::{LazyLock, OnceLock};
    use std::time::{SystemTime, UNIX_EPOCH};
    static ON: LazyLock<bool> = LazyLock::new(|| std::env::var_os("VODSCRIBE_TRACE_EXIT").is_some());
    static BEGAN: OnceLock<Instant> = OnceLock::new();
    if !*ON {
        return;
    }
    let began = BEGAN.get_or_init(|| {
        let epoch = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        eprintln!("exit trace: began at {} ms since the epoch", epoch.as_millis());
        Instant::now()
    });
    eprintln!("exit trace: {:.1} ms {step}", began.elapsed().as_secs_f64() * 1000.0);
}

/// The arguments WebView2's browser starts with on Windows: wry's own, plus any
/// in WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS. WebView2 ignores that variable
/// once an app passes arguments itself, which wry always does, and it's how
/// msedgedriver asks for a debugging port (the end-to-end tests, tests/e2e).
/// Only in a build for those tests (the `e2e` feature): in a release, anything
/// that set the variable could open the page to any program here.
/// The features each disables are merged: of two --disable-features, only the
/// last would count.
#[cfg(any(all(windows, feature = "e2e"), test))]
fn webview_args(extra: &str) -> String {
    const WRY: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection";
    let (mut disabled, mut rest) = (Vec::new(), Vec::new());
    for arg in WRY.split_whitespace().chain(extra.split_whitespace()) {
        match arg.strip_prefix("--disable-features=") {
            Some(features) => disabled.extend(features.split(',').filter(|f| !f.is_empty())),
            None => rest.push(arg),
        }
    }
    std::iter::once(format!("--disable-features={}", disabled.join(",")))
        .chain(rest.into_iter().map(str::to_string))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The app's context, with the page's policy also letting pictures come from
/// the image server the end-to-end tests name, on this computer
/// (`annotations::AVATAR_ENV`): the policy built in lets them come only from
/// the real one and the sites' own picture hosts.
fn context() -> tauri::Context<Rt> {
    let mut context = tauri::generate_context!();
    if let Some(base) = vodscribe_core::annotations::avatar_base() {
        allow_images_from(&mut context.config_mut().app.security.csp, &base);
    }
    context
}

/// Adds `base`'s origin, if it's a web address, to `csp`'s image sources.
fn allow_images_from(csp: &mut Option<tauri::utils::config::Csp>, base: &str) {
    let Ok(url) = tauri::Url::parse(base) else { return };
    if !matches!(url.scheme(), "http" | "https") {
        return;
    }
    if let Some(tauri::utils::config::Csp::DirectiveMap(directives)) = csp
        && let Some(sources) = directives.get_mut("img-src")
    {
        sources.push(url.origin().ascii_serialization());
    }
}

fn emit_vod(app: &AppHandle, db: &Db, id: i64) -> CmdResult<()> {
    emit_vod_noting(app, db, id, None)
}

/// `emit_vod`, with `note`, if there's one, in the place of the VOD's own
/// for now: what the library can't be given to keep.
fn emit_vod_noting(app: &AppHandle, db: &Db, id: i64, note: Option<&str>) -> CmdResult<()> {
    if let Some(mut vod) = db.vod(id).map_err(err)? {
        let state = app.state::<AppState>();
        state.videos.mark_missing(db, &mut vod);
        vodscribe_core::pipeline::mark_partial(&state.paths, &mut vod);
        if let Some(note) = note {
            vod.note = Some(note.into());
        }
        crate::page::emit(app, "vod", vod);
    }
    job_list::transcriptions_changed(app, db);
    Ok(())
}

/// Each start's own steps before anything runs on the library: everything
/// deleted, if that was asked before the app restarted (erase.rs), the
/// choices kept read, its folders made, the models an upgrade left dropped,
/// then the library opened and its files settled. None if it won't open, or
/// is marked for a newer version, or a folder of its videos or clips is a
/// link (`Paths::linked_folders`), or the app's folders can't be had (one is a
/// link to a drive that's away): the window opens on a screen that says why
/// (recovery.rs) instead of the app failing to start. The tests' app starts
/// with it too (testkit.rs), on any library.
fn open_at_start(app: &AppHandle, paths: &Paths) -> Option<Db> {
    erase::at_start(app, paths);
    // Before anything is written: a newer version's folders aren't this one's
    // to change, nor what's in them.
    let mut refused = vodscribe_core::newer::refused(paths);
    let mut had = Ok(());
    if refused.is_err() {
        // Perhaps as the folder lost its permissions, which this gives back
        // (it changes nothing else that's there).
        had = paths.ensure();
        refused = vodscribe_core::newer::refused(paths);
    }
    app.manage(choices::Kept::load(paths.choices()));
    if let Err(e) = had {
        return no_folders(app, paths, e);
    }
    match refused {
        Ok(None) => {}
        Ok(Some(refused)) => {
            app.manage(recovery::Problem::refused(refused, paths.db()));
            return None;
        }
        Err(e) => return will_not_open(app, paths, &e),
    }
    if let Err(e) = paths.ensure() {
        return no_folders(app, paths, e);
    }
    // Upgrades: drop models this version no longer uses.
    if model::is_here(&paths.models()) {
        model::remove_others(&paths.models(), &[&model::CPU_MODEL, &model::GPU_MODEL]);
    }
    // Before the library is opened, which may upgrade it, and before
    // anything is moved or tidied in its folders.
    let linked = paths.linked_folders();
    if !linked.is_empty() {
        let problem = recovery::Problem::linked(&linked, paths);
        eprintln!("The library wasn't opened: {}", problem.error().unwrap_or_default());
        app.manage(problem);
        return None;
    }
    match open_to_run(paths) {
        Ok(db) => {
            erase::finish(app, paths, &db);
            // Files recorded where they were before 0.7.2 go where they're
            // built now (a move a crash cut short is finished): here only,
            // before any job has a path.
            if let Err(e) = vodscribe_core::library::settle(&db) {
                eprintln!("Some of the library's files couldn't be moved to where they go now: {e:#}");
            }
            Some(db)
        }
        Err(e) => will_not_open(app, paths, &e),
    }
}

/// The library `paths` lays out, opened and found fit to run on. Opening it
/// reads only its first pages, so one damaged past them is found here, not
/// by the queues or the page once the app runs on it: the requests left
/// mid-stage go back to their queue (`Db::requeue_interrupted`), and its
/// list is read (`Db::check_list`). There's no window yet, so one another
/// program is writing to is waited for only a moment (`Db::open_at_start`).
fn open_to_run(paths: &Paths) -> anyhow::Result<Db> {
    let db = Db::open_at_start(paths)?;
    db.requeue_interrupted()
        .and_then(|()| db.check_list())
        .with_context(|| format!("read the library at {}", vodscribe_core::tools::shown(paths.db())))?;
    Ok(db)
}

/// Has the window open on the recovery screen, as the library didn't: `e`
/// says why.
fn will_not_open(app: &AppHandle, paths: &Paths, e: &anyhow::Error) -> Option<Db> {
    eprintln!("The library couldn't be opened: {e:#}");
    app.manage(recovery::Problem::new(e, paths));
    None
}

/// The same, as the app's folders can't be had: `e` says which.
fn no_folders(app: &AppHandle, paths: &Paths, e: std::io::Error) -> Option<Db> {
    eprintln!("The app's folders couldn't be had: {e}");
    app.manage(recovery::Problem::no_folders(&e.into(), paths));
    None
}

/// Everything that runs on the library: the state the commands use, the
/// queues and the background jobs. When that state can't be had, the window
/// opens on the recovery screen instead.
fn start_library(app: &mut tauri::App<Rt>, paths: Paths, db: Db) {
    // The copies for Dolphin the last quit (or a crash) cut short, on a thread
    // of its own: the folder one was going to may be slow to answer.
    #[cfg(target_os = "linux")]
    {
        let copies = paths.copies_out();
        std::thread::spawn(move || dragndrop_source::linux::keep_copies_in(copies));
    }
    // On a Mac, the empty files a crash left where clips were dropped.
    #[cfg(target_os = "macos")]
    {
        let copies = paths.copies_out();
        std::thread::spawn(move || dragndrop_source::macos::keep_placeholders_in(copies));
    }
    let old = paths.clone();
    let Some(chat_rx) = open_library(app.handle(), paths, db) else { return };
    // Only to be deleted, big files or thousands of small ones, so beside
    // the start: what a quit left of removed VODs, then emotes and the like
    // where they were kept before 0.7.5.
    std::thread::spawn(move || {
        vodscribe_core::trash::empty_left(&old);
        vodscribe_core::cache::remove_old(&old);
    });
    let handle = app.handle().clone();
    std::thread::spawn(move || {
        library::own_work();
        thumbnails::cache_missing_thumbnails(handle)
    });
    let handle = app.handle().clone();
    std::thread::spawn(move || chats::run(handle, chat_rx));
    annotations::check_library_at_start(app.handle());
}

/// The library `db` opened for the app, as each start does before the
/// background jobs: what's left from before tidied, the state the commands
/// use, then the queues, which begin with what was left unfinished. Returns
/// what the chat queue's runner reads (`chats::run`); None if that state
/// can't be had, which the recovery screen says. The tests' app starts
/// on it too (testkit.rs), so it starts as the app does.
fn open_library(app: &AppHandle, paths: Paths, db: Db) -> Option<std::sync::mpsc::Receiver<i64>> {
    // Once for all that's tidied: there may be thousands.
    let folders = paths.folders();
    let sections = tidy_at_start(&paths, &folders, &db);
    match manage_library(app, paths.clone(), db) {
        Ok(chat_rx) => {
            app.manage(recovery::Problem::none(paths.db()));
            start_queues(app, &folders, &sections);
            // The window comes next.
            if let Err(e) = app.state::<AppState>().db.lock().unwrap().started() {
                eprintln!("The library's writes wait their turn only briefly: {e:#}");
            }
            Some(chat_rx)
        }
        Err(e) => {
            eprintln!("The app couldn't start on the library: {e:#}");
            app.manage(recovery::Problem::cannot_run(&e, &paths));
            None
        }
    }
}

/// What's left from before this start that nothing uses: tidied before
/// anything runs on the library, whose folders are `folders`. Returns the
/// footage sections that were downloading (`footage::tidy_work`), for the
/// queues to download again.
fn tidy_at_start(paths: &Paths, folders: &Folders, db: &Db) -> Vec<(i64, f64, f64)> {
    // Edits' preview segments, from before edits played in the app's own
    // player (up to 2 GB): nothing reads them now.
    let _ = std::fs::remove_dir_all(paths.temp_preview());
    embed::clear(&paths.temp_embed());
    // A video downloader updated on Windows while the one before still ran.
    vodscribe_core::deps::tidy(&paths.bin());
    // Footage sections a quit (or a crash) left downloading or downloaded in the work folder.
    let sections = footage::tidy_work(&paths.work());
    // And those on their way from there into the folder they're kept in (not
    // through a link, where the files would be the user's).
    for kept in folders.of(Home::footage).iter().filter(|kept| receive::own_folder(kept)) {
        vodscribe_core::footage::delete_left_moving(kept);
    }
    vodscribe_core::pipeline::tidy_look_ups(paths);
    folders.of(Home::storyboards).iter().for_each(|dir| storyboards::tidy(dir));
    // Only tidying from here, so a library that can't be read isn't a
    // reason not to start.
    // VODs 0.7.3 added back and left gone are VODs like any other again,
    // before any queue reads them: their pieces play, their chat is fetched.
    if let Err(e) = db.clear_listed_gone() {
        eprintln!("VODs added back by an older version stay gaps in edits: {e:#}");
    }
    if let Err(e) = db.clear_zero_lengths() {
        eprintln!("VODs of no known length still end at 0: {e:#}");
    }
    let vods = db.vods();
    // Files a quit (or a crash) left being received from another app's drop.
    receive::tidy(paths);
    // What downloads of kept videos left of VODs no longer in the library.
    if let Ok(vods) = vods {
        let library: Vec<i64> = vods.iter().map(|v| v.id).collect();
        if let Ok(next) = db.next_vod_id() {
            vodscribe_core::pipeline::tidy_media(folders, &vods, next);
        }
        // What VODs added before the library kept their channel's login and
        // page lack, from their info where it's still kept.
        vodscribe_core::pipeline::fill_channels(db, paths, &vods);
        folders.of(Home::peaks).iter().for_each(|dir| vodscribe_core::peaks::tidy(dir, &library));
        // Before a VOD can be added, which may be given a number they're named for.
        vodscribe_core::pipeline::tidy_downloads(paths, folders, &vods);
    }
    // Kept videos whose deletion, or download, an end partway left.
    if let Err(e) = vodscribe_core::pipeline::finish_media(db, paths) {
        eprintln!("kept videos left partway: {e:#}");
    }
    // Files a version that doesn't know VODs' own folders left there.
    if let Err(e) = vodscribe_core::library::finish_removed(db) {
        eprintln!("files of removed VODs left: {e:#}");
    }
    // Last, what the tidying above may have emptied.
    paths.remove_empty_homes(folders);
    sections
}

/// The state the commands use (`AppState`), on the library `db` that
/// `paths` lays out; returns what the chat queue's runner reads (`chats::run`).
fn manage_library(app: &AppHandle, paths: Paths, db: Db) -> anyhow::Result<std::sync::mpsc::Receiver<i64>> {
    let db = library::Library::new(db);
    let reads = Mutex::new(Db::open_reader(&paths)?);
    let searches = vodscribe_core::searcher::Searcher::new(Db::open_reader(&paths)?);
    let worker = Worker::start(app.clone(), paths.clone())?;
    let handle = app.clone();
    let media = media::MediaServer::start(move |asked| match asked {
        media::Served::Vod(id) => media::served_file(&handle, id),
        media::Served::Footage(name) => crate::footage::section_file(&handle, &name),
    })?;
    let (chat, chat_rx) = chats::ChatQueue::new();
    app.manage(AppState {
        paths,
        db,
        reads,
        searches,
        worker,
        setup: setup::Install::new(),
        speech_model: speech_model::SpeechModel::default(),
        gpu: setup::Install::new(),
        newer_tools: newer_tools::NewerTools::default(),
        media,
        chat,
        clips: clips::Cutter::new(),
        sweeper: vods::Sweeper::new(),
        job_list: job_list::JobList::new(),
        receives: receive::Receives::new(),
        footage: footage::Footage::default(),
        videos: videos::Videos::new(),
        storyboards: storyboards::Storyboards::new(),
        history: history::History::default(),
        clipboard: Mutex::default(),
        player: player::Native::default(),
        embed: embed::Embed::default(),
        adding: Mutex::default(),
        refreshing: Mutex::default(),
        mutes_asked: Mutex::default(),
        quit: quitting::Quit::default(),
        not_started: Mutex::default(),
    });
    Ok(chat_rx)
}

/// Starts the queues that work on the library (`manage_library`'s state),
/// each taking up what a quit (or a crash) left unfinished; `sections` are
/// the footage sections that were downloading (`tidy_at_start`), and
/// `folders` the library's, as this start found them. One that can't start,
/// as when it can't read what was left (in a library a newer version changed,
/// say), is no reason for the others or the app not to: it's logged, and
/// listed for the page to say (`not_started`).
fn start_queues(app: &AppHandle, folders: &Folders, sections: &[(i64, f64, f64)]) {
    let state = app.state::<AppState>();
    let started = |what: &'static str, run: anyhow::Result<()>| {
        if let Err(e) = run {
            eprintln!("{what} couldn't start: {e:#}");
            state.not_started.lock().unwrap().push(what);
        }
    };
    // First, so the queues' first news (what's left from last time) is heard.
    started("the list of jobs", state.job_list.run(app.clone()));
    vods::end_unlisted_requests(app);
    // (A test may hold the worker's start, as a busy start would hold it.)
    #[cfg(test)]
    match crate::testkit::worker_start_held(&state.paths.local) {
        Some(gate) => state.worker.run_at(gate),
        None => state.worker.run(),
    }
    #[cfg(not(test))]
    state.worker.run();
    started("making clips and edits", state.clips.run(app.clone(), folders));
    // What was left to erase of the VODs nothing uses any more (stopped, or the app quit first).
    started("erasing removed VODs", state.sweeper.run(app.clone(), folders));
    started("downloading videos", state.videos.run(app.clone()));
    let footage = folders.of(Home::footage);
    started("fetching video for clips and edits", state.footage.run(app.clone(), sections.to_vec(), footage));
    // The GPU add-on's download, if a quit stopped it.
    setup::resume_addon(app);
    // Beside its queue: the storyboards missing, of files changed since, or unfinished.
    started("the thumbnails shown when scrubbing", state.storyboards.run(app.clone(), folders.of(Home::storyboards)));
    // Files received whole from a drop, not yet added.
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    receive::take_up(app);
}

/// The work that couldn't start with the app (`start_queues`), in the
/// page's words, for it to say once it's up.
#[tauri::command]
fn not_started(state: tauri::State<'_, AppState>) -> Vec<&'static str> {
    state.not_started.lock().unwrap().clone()
}

/// The app's setup, `start`, with the reason said if it fails: an error out
/// of a setup ends the app without a word. A library that won't open isn't
/// one, as its window says why (recovery.rs); this is for when there's no
/// window to say it in, so in a message of the system's. The app ends once
/// it's read.
fn or_say_why(
    start: impl FnOnce(&mut tauri::App<Rt>) -> Result<(), Box<dyn std::error::Error>> + Send + 'static,
) -> impl FnOnce(&mut tauri::App<Rt>) -> Result<(), Box<dyn std::error::Error>> + Send + 'static {
    move |app| {
        if let Err(e) = start(app) {
            eprintln!("VODscribe couldn't start: {e}");
            let handle = app.handle().clone();
            let said = match e.downcast_ref::<last_copy::StillEnding>() {
                Some(still) => still.to_string(),
                None => format!(
                    "Its window couldn't be opened: {e}\n\nNothing has been deleted. Restart your computer and try \
                     again. If this keeps happening, tell us at vodscribe.com/support."
                ),
            };
            app.dialog()
                .message(said)
                .title("VODscribe couldn't start")
                .kind(MessageDialogKind::Error)
                .show(move |_| exit(&handle, 1));
        }
        Ok(())
    }
}

/// The plugin that keeps the app to one copy: a second one tells the first and
/// ends, and the first's window comes to the front.
fn one_copy() -> tauri::plugin::TauriPlugin<Rt> {
    // On a Mac the plugin's socket is one for the whole computer. Whoever
    // listens there is taken for this account's copy, so another account's
    // program could end every start of the app without a word. No plugin
    // then: the app starts as it does while another account runs VODscribe,
    // whose socket can't be opened from here.
    #[cfg(unix)]
    if cfg!(target_os = "macos") && vodscribe_core::fresh::another_accounts(MAC_SOCKET.as_ref()) {
        return tauri::plugin::Builder::new("single-instance").build();
    }
    last_copy::waited_for(last_copy::ENDS_WITHIN, || {
        tauri_plugin_single_instance::init(|app, _args, _cwd| opened_again(app))
    })
}

/// The single-instance plugin's socket on a Mac, as it names it (its
/// macos.rs `socket_path`): from the app's identifier.
#[cfg(unix)]
const MAC_SOCKET: &str = "/tmp/app_vodscribe_si.sock";

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::<Rt>::new()
        // One copy at a time: two would share the library and the queue, and on Linux
        // a second copy's window stays blank. Launching again focuses the open window.
        // (First, so a second copy exits before setting anything up.)
        .plugin(one_copy())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .setup(or_say_why(|app| {
            last_copy::gone(app.handle())?;
            // On Windows the data dir roams, so downloads go in the local one.
            let mut paths = Paths::split(app.path().app_data_dir()?, app.path().app_local_data_dir()?);
            // Where 0.7.1 made clips; without a Videos folder it made them in
            // the library, whose own files are known anyway.
            if let Ok(videos) = app.path().video_dir() {
                paths = paths.with_old_clips(videos.join("VODscribe"));
            }
            if let Some(db) = open_at_start(app.handle(), &paths) {
                start_library(app, paths, db);
            }
            // The window is created here rather than from the config, so release builds
            // open it only once the app server is listening (see app_server.rs).
            let window = app.config().app.windows.first().cloned().ok_or("no window configured")?;
            #[cfg(not(dev))]
            let home: tauri::Url = app_server::start(app.handle())?.parse()?;
            #[cfg(dev)]
            let home = app.config().build.dev_url.clone().ok_or("no dev server configured")?;
            #[cfg(not(dev))]
            let window =
                tauri::utils::config::WindowConfig { url: tauri::WebviewUrl::External(home.clone()), ..window };
            // Hidden until App.svelte has mounted and shows it, so it never opens
            // as a blank white window. If the page never gets that far, it's
            // shown anyway, broken page and all.
            let builder = tauri::WebviewWindowBuilder::from_config(app.handle(), &window)?;
            // The web view keeps its files in the app's folder: when that can't
            // be had, in another, or there'd be no window to say so in. (On
            // macOS it keeps them in one of the system's anyway.)
            #[cfg(not(target_os = "macos"))]
            let builder = match recovery::web_folder(app.handle()) {
                Some(folder) => builder.data_directory(folder),
                None => builder,
            };
            // In a site's player's frame, what it plays goes to the app's player
            // (embedBridge.ts, embed.rs); it does nothing in other frames. Only where
            // built in (the embed-takeover feature): their frames are otherwise
            // left as they are.
            #[cfg(feature = "embed-takeover")]
            let builder = builder.initialization_script_for_all_frames(include_str!("embed_shim.js"));
            let builder = builder
                // No background behind the page: it paints its own, and where it's
                // clear the player's picture under it shows (a site's player over
                // it). On macOS it's given as the WKWebView is made: wry turns its
                // drawsBackground off only then.
                .background_color(tauri::window::Color(0, 0, 0, 0))
                // Asked as each page starts to show, in the window itself, not its frames.
                .on_page_load({
                    let home = home.clone();
                    move |window, page| {
                        if page.event() == tauri::webview::PageLoadEvent::Started {
                            leaving::shown(&window, page.url(), &home);
                        }
                    }
                });
            // Under Wayland the picture lies under the window's own surface, which
            // is see-through there. (Under X11 it never goes under the page, and on
            // macOS and Windows it's under the page inside the window.)
            // Only a site's VOD's picture goes under (embed-takeover).
            #[cfg(all(target_os = "linux", feature = "embed-takeover"))]
            let see_through = vodscribe_player::present::can_go_under();
            #[cfg(all(target_os = "linux", not(feature = "embed-takeover")))]
            let see_through = false;
            #[cfg(not(target_os = "linux"))]
            let see_through = false;
            let builder = builder.transparent(see_through);
            #[cfg(all(windows, feature = "e2e"))]
            let builder = match std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS") {
                Ok(extra) if !extra.trim().is_empty() => builder.additional_browser_args(&webview_args(&extra)),
                _ => builder,
            };
            // The app takes drops itself (receive.rs), files without a path
            // too; the page hears the same events. On Windows instead of wry's
            // drop target, on macOS through it, on Linux beside it (for the
            // drops the web view can't take: files an archive manager saves,
            // a sandboxed app's).
            #[cfg(windows)]
            let builder = builder.disable_drag_drop_handler();
            let main = builder.build()?;
            #[cfg(target_os = "linux")]
            if let Err(e) = leaving::refuse(&main, home) {
                eprintln!("A site can take the page's place till it's put back: {e:#}");
            }
            erase::clear_web(app.handle(), || main.clear_all_browsing_data());
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            if let Err(e) = receive::take_drops(&main) {
                eprintln!("The window can't take dropped files: {e}");
            }
            #[cfg(feature = "e2e")]
            e2e::start(app.handle());
            app.manage(screen::Screen::default());
            // Without a screen, the page plays files itself as before.
            if let Err(e) = screen::attach(app.handle(), &main) {
                eprintln!("The player's screen couldn't be put in the window: {e:#}");
            }
            #[cfg(target_os = "macos")]
            quitting::macos::ask_before_ending(app.handle());
            let closing = app.handle().clone();
            main.on_window_event(move |event| {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    if !quitting::may_end(&closing, |app| exit(app, 0)) {
                        api.prevent_close();
                        return;
                    }
                    // Closed before the window goes, while the player may be painting.
                    screen::close(&closing);
                    trace_exit("screen closed, before the window goes");
                }
            });
            // Behind the page, the window's background is the theme's (--bg in
            // app.css), not white; but clear where the window is see-through. The
            // system's, till the page has the one chosen (theme.svelte.ts).
            if !see_through {
                let bg = match main.theme() {
                    Ok(tauri::Theme::Dark) => tauri::window::Color(0x14, 0x14, 0x13, 0xff),
                    _ => tauri::window::Color(0xf4, 0xf4, 0xf2, 0xff),
                };
                // On Linux nothing goes under the page then (X11, NVIDIA's driver):
                // the page's view has it too, as it always did there.
                #[cfg(target_os = "linux")]
                let _ = main.set_background_color(Some(bg));
                #[cfg(not(target_os = "linux"))]
                let _ = main.as_ref().window().set_background_color(Some(bg));
            }
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(5));
                if !main.is_visible().unwrap_or(true) {
                    let _ = main.show();
                }
            });
            Ok(())
        }))
        .invoke_handler(commands())
        .build(context())
        .expect("error while building tauri application")
        .run(|app, event| match event {
            tauri::RunEvent::WindowEvent { event: tauri::WindowEvent::CloseRequested { .. }, .. } => {
                trace_exit("window close asked for")
            }
            tauri::RunEvent::WindowEvent { event: tauri::WindowEvent::Destroyed, .. } => trace_exit("window destroyed"),
            tauri::RunEvent::ExitRequested { .. } => trace_exit("exit asked for"),
            tauri::RunEvent::Exit => ended(app),
            _ => {}
        });
}

/// The commands the page calls, by name.
fn commands() -> impl Fn(tauri::ipc::Invoke<Rt>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        recovery::library_problem,
        recovery::set_library_aside,
        recovery::newer_library,
        recovery::show_library,
        setup::setup_status,
        setup::self_updatable,
        setup::updates_from,
        setup::data_dir,
        setup::open_data_dir,
        setup::files_dir,
        setup::open_files_dir,
        setup::run_setup,
        setup::cancel_setup,
        speech_model::carry_on_downloads,
        speech_model::transcription_needs,
        speech_model::processor_bytes,
        speech_model::download_speech_model,
        vods::add_vod,
        annotations::import_annotations_file,
        annotations::check_annotations,
        annotations::check_library_annotations,
        annotations::annotations_offer,
        annotations::fetch_annotations,
        annotations::vod_annotations,
        annotations::avatar_base,
        annotations::streamer_card,
        annotations::streamer_index,
        vods::cancel_add,
        vods::refresh_details,
        muted::muted_asked,
        vods::list_vods,
        vods::add_files,
        vods::media_extensions,
        vods::show_file,
        vods::drag_entries,
        vods::open_file,
        media::media_url,
        media::peaks,
        media::frame_rate,
        media::frame,
        vods::captions,
        clips::list_clips,
        clips::add_clip,
        clips::add_piece_clip,
        clips::add_piece_clips,
        clips::add_clips,
        clips::set_clip_range,
        clips::clip_ends,
        clips::resize_clip,
        clips::rename_clip,
        clips::keep_clip,
        clips::delete_clip,
        clips::delete_clips,
        clips::cut_clips,
        clips::forget_gone_clips,
        clips::held_clips_size,
        clips::delete_held_clips,
        clips::show_clip,
        clips::drag_clip,
        clips::drag_before_made,
        clips::list_marks,
        clips::add_mark,
        clips::move_mark,
        clips::set_mark_text,
        edits::list_edits,
        edits::create_edit,
        edits::get_edit,
        edits::edit_captions,
        edits::edit_lines,
        clips::edit_marks,
        clips::removed_marks,
        clips::put_back_marks,
        clips::add_edit_mark,
        clips::edit_clips,
        clips::add_edit_clip,
        clips::add_edit_clips,
        chats::edit_chat_overview,
        chats::edit_chat_windows,
        edits::remove_stretch,
        edits::rename_edit,
        edits::delete_edit,
        edits::add_to_edit,
        edits::add_range_to_edit,
        edits::put_in_edit,
        clipboard::copy_items,
        clipboard::copied_text,
        clipboard::paste_items,
        edits::edit_thumb,
        storyboards::storyboard_frame,
        footage::vod_frame,
        footage::footage_bytes,
        footage::clear_footage,
        footage::look_ahead,
        history::set_view,
        history::undo,
        history::redo,
        screen::set_screen,
        screen::set_screen_overlay,
        player::player_available,
        player::player_open,
        player::player_open_edit,
        player::player_plan,
        player::retry_footage,
        player::player_close,
        embed::embed_takeover,
        embed::embed_open,
        embed::embed_append,
        embed::embed_close,
        player::player_still,
        player::player_frame,
        player::player_preview,
        #[cfg(feature = "e2e")]
        e2e::player_decoders_started,
        #[cfg(feature = "e2e")]
        e2e::e2e_player_state,
        #[cfg(feature = "e2e")]
        e2e::e2e_set_inner_size,
        #[cfg(feature = "e2e")]
        e2e::e2e_work_busy,
        #[cfg(feature = "e2e")]
        e2e::e2e_hold_cuts,
        screen::screen_under,
        player::player_play,
        player::player_pause,
        player::player_seek,
        player::player_step,
        player::player_set_speed,
        player::player_set_volume,
        edits::move_piece,
        edits::trim_piece,
        edits::resize_group,
        edits::remove_piece,
        edits::remove_from_edit,
        edits::split_piece,
        edits::render_edit_now,
        edits::stop_render,
        job_list::list_jobs,
        job_list::reorder_jobs,
        job_list::cancel_job,
        edits::show_edit,
        edits::drag_edit,
        clips::delete_mark,
        clips::cancel_mark,
        videos::keep_video,
        videos::stop_video,
        videos::video_downloads,
        videos::delete_all_videos,
        videos::open_videos_dir,
        videos::given_videos,
        thumbnails::thumbnail,
        vods::library_order,
        vods::reorder_library,
        vods::removal,
        vods::delete_vod,
        vods::retry_vod,
        vods::use_processor,
        vods::pause_vod,
        vods::retranscribe_vod,
        vods::resume_vod,
        vods::cancel_vod,
        vods::cancel_stretch,
        vods::search,
        vods::author_suggestions,
        vods::transcript,
        vods::transcript_stretches,
        vods::transcribe_stretch,
        vods::transcribe_edit,
        vods::edit_stretches,
        chats::chat_overview,
        chats::chat_windows,
        chats::chat_emotes,
        chats::chat_word_emotes,
        chats::retry_chat,
        chats::emote,
        chats::get_timeline,
        chats::layers_set_aside,
        chats::set_timeline,
        chats::chat_matches,
        setup::update_yt_dlp,
        vods::kick_stream,
        vods::twitch_clip_video,
        setup::get_settings,
        choices::kept_choices,
        choices::keep_choice,
        page::page_error,
        setup::set_settings,
        setup::settings_set_aside,
        setup::missing_clip_codecs,
        setup::reset_settings,
        setup::gpu_status,
        setup::install_gpu_pack,
        setup::cancel_gpu_install,
        setup::remove_gpu_pack,
        setup::cache_size,
        setup::media_size,
        setup::old_library_size,
        setup::delete_old_library,
        setup::set_playable,
        vods::delete_video,
        setup::clear_cache,
        erase::erase_listing,
        erase::erase_everything,
        erase::erase_outcome,
        erase::erase_again,
        erase::erase_seen,
        erase::open_erased,
        not_started,
        quit_app,
        restart_app,
        quitting::quit_shown,
        quitting::quit_now,
    ]
}

/// VODscribe was opened again while this copy runs, and the other ends, having
/// said so: this one's window comes to the front. If this one is quitting
/// (`quit`, which can take seconds) its window has gone, so it starts again
/// once it has, or nothing would open. (On Windows it can't be told then: the
/// other waits till it has gone and starts itself, last_copy.rs.) One that
/// still waits for a change to be saved (`quitting`) has its window.
fn opened_again(app: &AppHandle) {
    if app.try_state::<Quitting>().is_some() {
        restart(app);
    } else if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Part of the app's state from when it quits.
struct Quitting;

/// The app's end, once its event loop has: `quit`'s work, then the process
/// ends.
fn ended(app: &AppHandle) {
    trace_exit("event loop ended");
    quit(app);
    trace_exit("quit's work done: the process ends");
}

/// How long into a quit it still waits for the disk to have the choices and the
/// settings just made: less than the few seconds a system shutting down gives an app.
const DISK_WAIT: Duration = Duration::from_secs(3);

/// How long into a quit it waits for the app's own work to let go of the
/// library, whose disk may not answer: it's done again at the next start.
const WORK_WAIT: Duration = Duration::from_secs(5);

/// As the app quits: what it started (downloads, transcription, encodes,
/// a removed VOD's erasure) stops with it rather than running on without
/// it. The library's writes stop first, so the jobs whose processes stop
/// don't record that as a failure: they carry on at the next start as
/// after any quit (an erasure too: `vods::Sweeper`). What the user has just
/// changed is saved before that: waited for before the event loop ended,
/// where it could be (`quitting`), and here where the system ends the app.
/// A clip cut and not pasted goes at the next start
/// (`clips::tidy_at_start`): it's to wait for the disk, and quitting isn't,
/// but for the choices and the settings just made, small and lost otherwise
/// (`DISK_WAIT`).
fn quit(app: &AppHandle) {
    let until = Instant::now() + DISK_WAIT;
    app.manage(Quitting);
    // First: the player may be painting, and must stop before the program ends.
    screen::close(app);
    trace_exit("screen closed");
    // A window closed is destroyed by now, but the display is only told when
    // the main loop next runs, which it won't: flushed, it leaves the screen
    // at once instead of staying up through the work below.
    // (A test's app has no display.)
    #[cfg(all(target_os = "linux", not(test)))]
    if let Some(display) = gtk::gdk::Display::default() {
        display.flush();
    }
    let saves = || {
        if let Some(kept) = app.try_state::<choices::Kept>() {
            kept.finish(until);
        }
        vodscribe_core::settings::finish_saves(until);
        trace_exit("choices and settings on the disk");
    };
    if let Some(state) = app.try_state::<AppState>() {
        // However long that takes: whoever has it may be saving what the user
        // has just changed, on a disk that doesn't answer (`db::TURN` at
        // most), and that would be lost. Not once the user gave it up.
        let given_up = state.quit.given_up();
        if let Some((db, left)) = state.db.at_the_end(given_up, WORK_WAIT) {
            trace_exit("library's lock taken");
            // What's left of it, for another connection's write.
            let _ = db.stop_writes_within(if given_up { Duration::ZERO } else { left });
            trace_exit("library's writes stopped");
            // Held till the process ends. A test's app lets go, so it can end:
            // what its jobs still write is in the transaction `stop_writes`
            // began, gone as the library closes.
            #[cfg(not(test))]
            std::mem::forget(db);
        } else {
            trace_exit("library left to what has it");
            // Before the processes stop: with the library's writes going on, a
            // job could record that as a failure while these are waited for.
            saves();
        }
    }
    // In a test, only the test's own: others run beside it.
    #[cfg(not(test))]
    vodscribe_core::tools::stop_tracked();
    #[cfg(test)]
    crate::testkit::stop_tracked(app);
    trace_exit("started processes stopped");
    files::delete_leftovers();
    trace_exit("leftover files deleted");
    // The copies being written for Dolphin. (Not in a test: every app's.)
    #[cfg(all(target_os = "linux", not(test)))]
    {
        dragndrop_source::linux::stop_copies();
        trace_exit("copies for Dolphin stopped");
    }
    // The empty files where clips still being made were dropped.
    #[cfg(all(target_os = "macos", not(test)))]
    {
        dragndrop_source::macos::stop_placeholders();
        trace_exit("clips dropped and not made yet called off");
    }
    // Last: they're being written meanwhile.
    saves();
}

/// Quits, as closing the window does (Ctrl+Q, ⌘Q): once what the user has just
/// changed is saved (`quitting`), the event loop ends and `quit` runs its work.
#[tauri::command]
fn quit_app(app: AppHandle) {
    trace_exit("quit asked for by key");
    if quitting::may_end(&app, |app| exit(app, 0)) {
        exit(&app, 0);
    }
}

/// Quits as `quit_app` does, then starts the app again, into an update just
/// installed.
#[tauri::command]
fn restart_app(app: AppHandle) {
    if quitting::may_end(&app, restart) {
        restart(&app);
    }
}

/// Ends the app with `code`: its event loop ends, then `ended`. On Linux it
/// hears of that only once no app waits for a clip dragged there, so that
/// wait is ended first (`drag_source::linux`). Tauri's mock runtime, a
/// test's, has no event loop to end, so the test's app ends as one would
/// (`testkit::exit`).
fn exit(app: &AppHandle, code: i32) {
    #[cfg(all(target_os = "linux", not(test)))]
    dragndrop_source::linux::stop_waiting();
    #[cfg(not(test))]
    app.exit(code);
    #[cfg(test)]
    crate::testkit::exit(app, code);
}

/// Ends the app as `exit` does, then starts it again.
fn restart(app: &AppHandle) {
    #[cfg(all(target_os = "linux", not(test)))]
    dragndrop_source::linux::stop_waiting();
    #[cfg(not(test))]
    app.request_restart();
    #[cfg(test)]
    crate::testkit::exit(app, tauri::RESTART_EXIT_CODE);
}

/// Opens `path` as ffmpeg does, for tests: on Windows without sharing its
/// deletion, so the file can't be deleted while it's open (as while the
/// player or a storyboard reads it).
#[cfg(test)]
pub(crate) fn open_as_ffmpeg(path: &std::path::Path) -> std::fs::File {
    let mut options = std::fs::File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ | FILE_SHARE_WRITE, not FILE_SHARE_DELETE (the C runtime's _wsopen).
        options.share_mode(0x1 | 0x2);
    }
    options.open(path).unwrap()
}

#[cfg(test)]
mod tests;
