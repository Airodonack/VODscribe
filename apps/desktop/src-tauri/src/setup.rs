//! Commands for what the app needs to run: first-run setup, settings, the GPU
//! pack and downloaded files.

use std::cell::Cell;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{Manager, State};
use vodscribe_core::asked::Queue;
use vodscribe_core::db::Status;
use vodscribe_core::gpu::{self, GpuInfo};
use vodscribe_core::settings::{ClipCodec, Settings};
use vodscribe_core::{Paths, Progress, deps, model, tools};

use crate::AppHandle;
use crate::library::Library;
use crate::{AppState, CmdResult, err};

#[derive(Serialize)]
pub(crate) struct SetupStatus {
    yt_dlp: bool,
    /// yt-dlp is the app's own copy, verified when downloaded, rather than one found on PATH.
    yt_dlp_managed: bool,
    ffmpeg: bool,
    /// ffmpeg is the app's own checked copy (in its bin dir).
    ffmpeg_managed: bool,
    js_runtime: bool,
    js_runtime_managed: bool,
    /// Setup can download ffmpeg and Deno on this platform.
    can_install_tools: bool,
    running: bool,
}

#[tauri::command]
pub(crate) async fn setup_status(state: State<'_, AppState>) -> CmdResult<SetupStatus> {
    let bin = state.paths.bin();
    Ok(SetupStatus {
        yt_dlp: tools::find_yt_dlp(&bin).is_some(),
        yt_dlp_managed: tools::managed_yt_dlp(&bin).is_file(),
        ffmpeg: tools::find_ffmpeg(&bin).is_some(),
        ffmpeg_managed: deps::managed_path(&bin, "ffmpeg").is_file(),
        js_runtime: tools::find_js_runtime(&bin).is_some(),
        js_runtime_managed: deps::managed_path(&bin, "deno").is_file(),
        can_install_tools: deps::ffmpeg().is_some() && deps::deno().is_some(),
        running: state.setup.installing(),
    })
}

/// Whether this copy can update itself. On Linux the updater looks up the file
/// for the package this copy came from (.deb or .rpm), which the bundler stamps
/// into the binary, and latest.json has no file for anything else. A binary that
/// was never packaged (a development build, or one built from source) has no
/// stamp, and no file to fetch. Windows and macOS have a file for any copy.
/// A copy whose updates come from elsewhere (`updates_from`) leaves them to it,
/// whatever its stamp: a package made from the .deb has the .deb's.
///
/// VODSCRIBE_NO_UPDATE_CHECK (set by the end-to-end tests) makes it false, so
/// the app never asks for latest.json: test runs don't count as people using it.
#[tauri::command]
pub(crate) async fn self_updatable(app: AppHandle) -> CmdResult<bool> {
    if crate::system::var(&app, "VODSCRIBE_NO_UPDATE_CHECK").is_some() || updated_from(&app).is_some() {
        return Ok(false);
    }
    Ok(cfg!(not(target_os = "linux")) || crate::system::packaged(&app))
}

/// Where this copy's updates come from, if not from the app itself.
#[tauri::command]
pub(crate) async fn updates_from(app: AppHandle) -> CmdResult<Option<String>> {
    Ok(updated_from(&app))
}

/// The first line of `updates-from`, the file a package puts beside the app's
/// resources to turn the app's own updates off (packaging/README.md). They're
/// off whatever is there by that name: where it has no line to read (empty, a
/// folder, not this user's to read), the package manager is said to have them.
fn updated_from(app: &AppHandle) -> Option<String> {
    let file = crate::system::resource_dir(app)?.join("updates-from");
    if file.symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        return None;
    }
    // (Only a file is read: a pipe or a device might never end.)
    let text = if file.is_file() { std::fs::read(&file).unwrap_or_default() } else { Vec::new() };
    let text = String::from_utf8_lossy(&text);
    let from = text.lines().next().unwrap_or_default().trim();
    let from = if from.is_empty() { "your package manager" } else { from };
    Some(from.to_string())
}

/// Where the library and settings live, for the privacy section in Settings.
#[tauri::command]
pub(crate) async fn data_dir(state: State<'_, AppState>) -> CmdResult<String> {
    Ok(state.paths.root.display().to_string())
}

/// Opens the data folder in the system file manager. It takes no path, so the
/// UI can't use it to open anything else.
#[tauri::command]
pub(crate) async fn open_data_dir(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    crate::system::open(&app, &state.paths.root)
}

/// Where the clips and videos are, when that isn't the library's folder: on
/// Windows the library is in the roaming one and they're in the local one
/// (`Paths`).
#[tauri::command]
pub(crate) async fn files_dir(state: State<'_, AppState>) -> CmdResult<Option<String>> {
    let paths = &state.paths;
    Ok((paths.local != paths.root).then(|| paths.local.display().to_string()))
}

/// Opens the folder the clips and videos are in, as `open_data_dir` does the
/// library's.
#[tauri::command]
pub(crate) async fn open_files_dir(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    crate::system::open(&app, &state.paths.local)
}

/// A `setup-progress` event: which item, and its `Progress`.
#[derive(Clone, Serialize)]
struct ItemProgress<'a> {
    item: &'a str,
    #[serde(flatten)]
    progress: Progress<'a>,
}

/// Downloads what's missing of the tools. Progress arrives as `setup-progress`
/// events (`ItemProgress`), and completion as `setup-done` (an error message
/// or null). What transcribing needs isn't setup's: it's asked about at the
/// first transcription (`speech_model`).
#[tauri::command]
pub(crate) async fn run_setup(app: AppHandle) -> CmdResult<()> {
    begin(&app)
}

/// Downloads Deno behind the library, if there's no JavaScript runtime:
/// where the computer has yt-dlp and ffmpeg of its own, setup never shows,
/// and all it would download is this. It's a job in the list then
/// (`downloading_deno`), and quiet if it fails, as setup is about Deno.
pub(crate) fn begin_deno(app: &AppHandle) {
    let bin = app.state::<AppState>().paths.bin();
    if tools_here(&bin)
        && tools::find_js_runtime(&bin).is_none()
        && deps::deno().is_some()
        && let Err(e) = begin(app)
    {
        eprintln!("Deno isn't downloaded now: {e}");
    }
}

/// Whether yt-dlp and ffmpeg are in `bin` or on the computer: the page shows
/// the library then, not setup.
pub(crate) fn tools_here(bin: &Path) -> bool {
    tools::find_yt_dlp(bin).is_some() && tools::find_ffmpeg(bin).is_some()
}

/// Whether what setup is downloading is Deno, its last, behind the library:
/// the jobs list shows it (`job_list`), and Repair stops it (`stop_deno`).
pub(crate) fn downloading_deno(state: &AppState) -> bool {
    state.setup.installing() && tools_here(&state.paths.bin())
}

/// `run_setup`'s work, begun; under way already, it goes on.
fn begin(app: &AppHandle) -> CmdResult<()> {
    let state = app.state::<AppState>();
    let paths = state.paths.clone();
    let busy = "VODscribe is updating or repairing its tools. Try again in a moment.";
    state.setup.spawn(app.clone(), "setup-progress", "setup-done", busy, move |app, cancel, report| {
        let progress = |item: &str, progress: Progress| report.send(ItemProgress { item, progress });
        let bin = paths.bin();
        if tools::find_yt_dlp(&bin).is_none() {
            tools::install_yt_dlp(&bin, cancel, |p| progress("yt-dlp", p))?;
        }
        if tools::find_ffmpeg(&bin).is_none()
            && let Some(dep) = deps::ffmpeg()
        {
            deps::install(&dep, &bin, cancel, |p| progress("ffmpeg", p))?;
        }
        // What was asked for while they were missing.
        app.state::<AppState>().worker.wake();
        // Last, since it's optional: only some YouTube VODs need it.
        // If it fails, setup still succeeded; YouTube links that need it will say so.
        if tools::find_js_runtime(&bin).is_none()
            && let Some(dep) = deps::deno()
            && let Err(e) = deps::install(&dep, &bin, cancel, |p| progress("deno", p))
        {
            eprintln!("Deno wasn't installed: {e:#}");
        }
        Ok(())
    })
}

/// Tells the page how far VODscribe's own ffmpeg is, at each percent, as it
/// downloads for what needs it now (`tools::ffmpeg_for_links`), and null once
/// it's over: what waits for it says so meanwhile (ffmpeg.svelte.ts).
pub(crate) fn ffmpeg_coming(app: &AppHandle) -> impl Fn(Option<f64>) + '_ {
    let told = Cell::new(None);
    move |far| {
        let percent = far.map(|far| (far * 100.0) as u32);
        if told.replace(percent) != percent {
            crate::page::emit(app, "ffmpeg-progress", far);
        }
    }
}

/// A long download's flags: `held` while it's under way (one at a time) and
/// `cancel`, which `cancel()` sets to stop it. Canceling isn't an error: the
/// done event carries null. Tools that finished stay; the GPU add-on's
/// canceled download goes (`settle_addon`). The jobs list is told as it
/// begins, goes on and ends (`job_list`).
pub(crate) struct Install {
    /// `FREE`, `INSTALLING`, or `CLAIMED`: held by something other than an
    /// install (a yt-dlp update, the add-on being removed), so no done event
    /// follows. One value, so taking it and saying by whom is one step.
    held: Arc<AtomicU8>,
    cancel: Arc<AtomicBool>,
    /// The latest progress event's payload while running (see `Reporter`).
    last: Arc<Mutex<Option<serde_json::Value>>>,
    /// Asked for again while a canceled one was still ending: it begins once
    /// that has. The GPU add-on's alone (`start_addon`).
    again: Arc<Mutex<bool>>,
    /// Why the last one failed, for the jobs list, till it's begun again or
    /// given up: the GPU add-on's, where transcriptions wait for it
    /// (`addon_awaited`).
    failed: Mutex<Option<String>>,
    /// Its thread, for a test's quit to stop as the process's end does (`end`).
    #[cfg(test)]
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

/// Sends a running install's progress events, telling the jobs list too, and
/// keeps the latest, so a panel opened partway through (Settings closes and
/// reopens) shows where it is rather than waiting for the next event, which
/// can be a while between files.
///
/// Downloads report every chunk read, thousands a second on a fast link, so
/// events go out at most every `INTERVAL`, and at once when the step changes
/// (a new file, a check), which is when it reads differently.
pub(crate) struct Reporter {
    app: AppHandle,
    event: &'static str,
    last: Arc<Mutex<Option<serde_json::Value>>>,
    /// When the last event went out, and its step.
    sent: Mutex<Option<(Instant, Option<String>)>>,
}

impl Reporter {
    const INTERVAL: Duration = Duration::from_millis(250);

    pub(crate) fn new(app: AppHandle, event: &'static str, last: Arc<Mutex<Option<serde_json::Value>>>) -> Self {
        Reporter { app, event, last, sent: Mutex::new(None) }
    }

    pub(crate) fn send(&self, payload: impl Serialize) {
        let Ok(value) = serde_json::to_value(payload) else { return };
        let step = value.get("step").and_then(|s| s.as_str()).map(str::to_string);
        *self.last.lock().unwrap() = Some(value.clone());
        let mut sent = self.sent.lock().unwrap();
        let due = match &*sent {
            Some((at, last_step)) => *last_step != step || at.elapsed() >= Self::INTERVAL,
            None => true,
        };
        if due {
            *sent = Some((Instant::now(), step));
            crate::page::emit(&self.app, self.event, value);
            crate::job_list::changed(&self.app);
        }
    }
}

const FREE: u8 = 0;
const INSTALLING: u8 = 1;
const CLAIMED: u8 = 2;

impl Install {
    pub(crate) fn new() -> Self {
        Self {
            held: Arc::new(AtomicU8::new(FREE)),
            cancel: Arc::new(AtomicBool::new(false)),
            last: Arc::new(Mutex::new(None)),
            again: Arc::default(),
            failed: Mutex::default(),
            #[cfg(test)]
            thread: Mutex::default(),
        }
    }

    /// Whether an install (not a claim) is under way.
    pub(crate) fn installing(&self) -> bool {
        self.held.load(Ordering::Relaxed) == INSTALLING
    }

    /// Whether it's under way and not being canceled, or begins once one that
    /// is has ended.
    pub(crate) fn coming(&self) -> bool {
        self.installing() && (!self.cancel.load(Ordering::Relaxed) || *self.again.lock().unwrap())
    }

    /// Why the last one failed (`failed`).
    pub(crate) fn failed(&self) -> Option<String> {
        self.failed.lock().unwrap().clone()
    }

    pub(crate) fn set_failed(&self, why: Option<String>) {
        *self.failed.lock().unwrap() = why;
    }

    /// Whether what waits for it goes on waiting: it's coming, or it failed
    /// and is listed, with Try again.
    pub(crate) fn expected(&self) -> bool {
        self.coming() || self.failed().is_some()
    }

    /// Stops the install under way, if one is, and waits for its thread to
    /// end: for a test's app, whose quit stops it as the process's end
    /// stops the real one's (lib.rs `quit`), and whose end waits for it.
    #[cfg(test)]
    pub(crate) fn end(&self) {
        self.cancel();
        if let Some(thread) = self.thread.lock().unwrap().take() {
            let _ = thread.join();
        }
    }

    pub(crate) fn running(&self) -> bool {
        self.held.load(Ordering::Relaxed) != FREE
    }

    /// The latest progress the running install reported, if any.
    pub(crate) fn progress(&self) -> Option<serde_json::Value> {
        self.last.lock().unwrap().clone()
    }

    /// Stops the download under way; it ends within a moment. With none running
    /// this sets nothing, so a click can't carry over into the next download.
    pub(crate) fn cancel(&self) {
        if self.running() {
            self.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Runs `install` on its own thread, unless one is already running, with a
    /// `Reporter` for its `progress_event`s. Then frees `held` and emits
    /// `done_event` with an error message, or null when it finished or was canceled.
    /// With one running already its done event comes as for this one; held
    /// by something else (`busy`), none would, so that's an error.
    pub(crate) fn spawn(
        &self,
        app: AppHandle,
        progress_event: &'static str,
        done_event: &'static str,
        busy: &'static str,
        install: impl FnOnce(&AppHandle, &AtomicBool, &Reporter) -> anyhow::Result<()> + Send + 'static,
    ) -> CmdResult<()> {
        // Cleared before `held` is taken, so a cancel that lands as this
        // starts is kept rather than wiped.
        self.cancel.store(false, Ordering::Relaxed);
        match self.held.compare_exchange(FREE, INSTALLING, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => {}
            Err(CLAIMED) => return Err(busy.into()),
            Err(_) => return Ok(()),
        }
        *self.last.lock().unwrap() = None;
        let (held, cancel, last) = (self.held.clone(), self.cancel.clone(), self.last.clone());
        let again = self.again.clone();
        crate::job_list::changed(&app);
        let thread = std::thread::spawn(move || {
            crate::library::own_work();
            let report = Reporter::new(app.clone(), progress_event, last.clone());
            let result = install(&app, &cancel, &report);
            *last.lock().unwrap() = None;
            held.store(FREE, Ordering::Relaxed);
            let error = result.err().filter(|e| !vodscribe_core::is_canceled(e)).map(err);
            crate::page::emit(&app, done_event, error);
            crate::job_list::changed(&app);
            // Free before this is looked at, so one asked for since began by itself.
            let again = std::mem::take(&mut *again.lock().unwrap());
            if again && let Err(e) = start_addon(&app) {
                eprintln!("the GPU add-on's download, asked for again: {e}");
            }
        });
        #[cfg(test)]
        {
            *self.thread.lock().unwrap() = Some(thread);
        }
        #[cfg(not(test))]
        drop(thread);
        Ok(())
    }
}

#[tauri::command]
/// Updates yt-dlp, reporting its steps as `yt-dlp-progress` events (`Progress`).
pub(crate) async fn update_yt_dlp(app: AppHandle, state: State<'_, AppState>) -> CmdResult<String> {
    // Setup installs yt-dlp too; the two mustn't write the same file at once.
    let Some(_setup) = Claim::take(&state.setup) else {
        // Behind the library, setup looks over: named as the jobs list has it.
        return Err(if downloading_deno(&state) {
            "The YouTube helper is still downloading. Try again when it's done.".into()
        } else {
            "VODscribe is setting up, updating or repairing its tools. Try again when it's done.".into()
        });
    };
    update_yt_dlp_now(app, state).await
}

async fn update_yt_dlp_now(app: AppHandle, state: State<'_, AppState>) -> CmdResult<String> {
    let bin = state.paths.bin();
    tauri::async_runtime::spawn_blocking(move || {
        tools::update_yt_dlp(&bin, |p| {
            crate::page::emit(&app, "yt-dlp-progress", p);
        })
    })
    .await
    .map_err(err)?
    .map_err(err)
}

/// The settings, for the page to hold (`Settings::read`). An error if they
/// can't be read just now: the page saves nothing over them till they can.
#[tauri::command]
pub(crate) async fn get_settings(state: State<'_, AppState>) -> CmdResult<Settings> {
    Settings::read(&state.paths.settings()).map_err(err)
}

/// The name of the settings file set aside since this was last asked, as
/// it couldn't be read (`Settings::read`), for the page to say so once.
#[tauri::command]
pub(crate) async fn settings_set_aside(state: State<'_, AppState>) -> CmdResult<Option<String>> {
    let aside = Settings::taken_aside(&state.paths.settings());
    Ok(aside.and_then(|aside| aside.file_name().map(|n| n.to_string_lossy().into_owned())))
}

/// Puts every setting back as it starts (the settings file goes), keeping
/// everything else; returns them as they are now.
#[tauri::command]
pub(crate) async fn reset_settings(app: AppHandle, state: State<'_, AppState>) -> CmdResult<Settings> {
    let path = state.paths.settings();
    match std::fs::remove_file(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("Your settings can't be reset: {e}")),
    }
    crate::speech_model::device_changed(&app);
    Ok(Settings::load(&path))
}

/// Takes effect from the next VOD; one already transcribing keeps its device.
/// A device chosen downloads nothing (`speech_model::device_changed`).
#[tauri::command]
pub(crate) async fn set_settings(app: AppHandle, settings: Settings) -> CmdResult<()> {
    let file = app.state::<AppState>().paths.settings();
    let before = Settings::load(&file).device;
    settings.save(&file).map_err(err)?;
    if settings.device != before {
        crate::speech_model::device_changed(&app);
    }
    Ok(())
}

/// The codecs the ffmpeg in use can't make, and whose it is.
#[derive(Serialize)]
pub(crate) struct FfmpegCodecs {
    missing: Vec<ClipCodec>,
    /// VODscribe's own (`tools::own_ffmpeg`), else the system's: the page
    /// says which can't make a format. With none found, its own, which
    /// setup downloads.
    own: bool,
}

/// The codecs Settings › Encoding offers that the ffmpeg in use can't make,
/// for the page to grey out; asked of that ffmpeg once (`tools::encoders`).
#[tauri::command]
pub(crate) async fn missing_clip_codecs(state: State<'_, AppState>) -> CmdResult<FfmpegCodecs> {
    let bin = state.paths.bin();
    tauri::async_runtime::spawn_blocking(move || match tools::find_ffmpeg(&bin) {
        Some(ffmpeg) => FfmpegCodecs {
            missing: vodscribe_core::clips::missing_codecs(&ffmpeg),
            own: tools::own_ffmpeg(&bin, &ffmpeg),
        },
        None => FfmpegCodecs { missing: Vec::new(), own: true },
    })
    .await
    .map_err(err)
}

#[derive(Serialize)]
pub(crate) struct GpuStatus {
    /// A GPU pack exists for this OS.
    supported: bool,
    installed: bool,
    installing: bool,
    /// While installing, the latest `gpu-progress` event's payload.
    progress: Option<serde_json::Value>,
    /// The GPU worker binary is part of this build.
    worker: bool,
    gpu: Option<GpuInfo>,
    /// What the smallest job needs free on the card: one with less in all never takes any.
    min_free_mb: u64,
    /// A VOD is being transcribed with the card now, which takes most of what it had free.
    transcribing: bool,
    /// Bytes the add-on still downloads, of the pack and the GPU speech
    /// model: only what's missing, such as just the pack after an update
    /// changes it, or the rest of a failed install.
    download_bytes: u64,
    /// Bytes of the two it has already, which an install doesn't download
    /// again (`gpu::downloaded`, `model::downloaded`).
    downloaded_bytes: u64,
}

/// Whether the GPU add-on is installed: its pack and its model.
pub(crate) fn addon_installed(paths: &Paths) -> bool {
    gpu::is_installed(&paths.gpu_pack()) && model::is_installed(&paths.gpu_model_dir(), &model::GPU_MODEL)
}

/// Bytes the GPU add-on still downloads, its pack and its model.
pub(crate) fn addon_left(paths: &Paths) -> u64 {
    let pack = paths.gpu_pack();
    gpu::download_size(&pack) - gpu::downloaded(&pack) + model::left(&paths.models(), &model::GPU_MODEL)
}

/// The name of the graphics card, if transcribing can use it: what Settings
/// asks of one before it offers the add-on. What it has free isn't looked
/// at, which is another matter by the time the add-on is here. It can take
/// seconds (`gpu::detect`).
pub(crate) fn usable_card(paths: &Paths) -> Option<String> {
    if !gpu::supported(&paths.gpu_pack()) || tools::sidecar("vodscribe-worker-cuda").is_err() {
        return None;
    }
    gpu::detect(&paths.bin()).filter(|card| card.total_mb >= gpu::MIN_FREE_MB).map(|card| card.name)
}

/// Whether transcriptions wait for the add-on, or would: the graphics card
/// is chosen, and nothing here can transcribe.
pub(crate) fn addon_awaited(paths: &Paths) -> bool {
    crate::speech_model::card_chosen(paths) && !crate::speech_model::can_transcribe(paths)
}

#[tauri::command]
pub(crate) async fn gpu_status(state: State<'_, AppState>) -> CmdResult<GpuStatus> {
    let pack = state.paths.gpu_pack();
    let bin = state.paths.bin();
    // Asked before and after: one that starts or ends as the card is read
    // may be in what it has free.
    let transcribing = state.worker.on_card();
    let gpu = tauri::async_runtime::spawn_blocking(move || gpu::detect(&bin)).await.map_err(err)?;
    let whole = gpu::download_size(&pack) + model::GPU_MODEL.total_bytes();
    let downloaded = gpu::downloaded(&pack) + model::downloaded(&state.paths.models(), &model::GPU_MODEL);
    Ok(GpuStatus {
        supported: gpu::supported(&pack),
        installed: addon_installed(&state.paths),
        installing: state.gpu.installing(),
        progress: state.gpu.progress(),
        worker: tools::sidecar("vodscribe-worker-cuda").is_ok(),
        gpu,
        min_free_mb: gpu::MIN_FREE_MB,
        transcribing: transcribing || state.worker.on_card(),
        download_bytes: whole - downloaded,
        downloaded_bytes: downloaded,
    })
}

/// Downloads the GPU pack and model. Progress arrives as `gpu-progress` events
/// (`Progress`) and completion as `gpu-done` (an error message or null).
#[tauri::command]
pub(crate) async fn install_gpu_pack(app: AppHandle) -> CmdResult<()> {
    start_addon(&app)
}

/// In the add-on's queue (`Queue::Addon`), beside its install (0): what a
/// canceled one had downloaded is to be deleted (`discard_addon`). A quit
/// while the install was still ending leaves that to the next start.
const ADDON_CANCELED: i64 = 1;

/// Starts the GPU add-on's install, a job of its own beside the clips'
/// (listed with the jobs: `job_list`), its place kept in the library
/// (`Db::keep_place`) for a start after a quit to carry it on (`resume_addon`).
/// It carries on from what an earlier install had (`gpu::install`,
/// `model::install`). How it ends is `settle_addon`'s. Asked for while a
/// canceled one is still ending, it begins once that has (`Install::again`).
/// The library may be held.
pub(crate) fn start_addon(app: &AppHandle) -> CmdResult<()> {
    let state = app.state::<AppState>();
    let paths = state.paths.clone();
    // Its failure or Cancel before is over.
    if let Err(e) = model::forget_turned_down(&paths.models()) {
        eprintln!("the GPU add-on's download is still marked as canceled: {e}");
    }
    state.gpu.set_failed(None);
    // Kept till it's begun: one ending now looks at it after (`Install::spawn`).
    let mut again = state.gpu.again.lock().unwrap();
    if state.gpu.installing() && state.gpu.cancel.load(Ordering::Relaxed) {
        *again = true;
        return Ok(());
    }
    let busy = "The GPU add-on is being removed or repaired. Try again in a moment.";
    state.gpu.spawn(app.clone(), "gpu-progress", "gpu-done", busy, move |app, cancel, report| {
        {
            // Not one canceled already: its place is forgotten (`cancel_addon`).
            let state = app.state::<AppState>();
            let db = state.db.lock().unwrap();
            if !cancel.load(Ordering::Relaxed) {
                db.keep_place(Queue::Addon, 0);
                let _ = db.forget_asked(Queue::Addon, ADDON_CANCELED);
            }
        }
        let result = install_addon(&paths, cancel, |p| report.send(p));
        settle_addon(app, &paths, &result);
        result
    })
}

/// The GPU add-on's downloads: the pack, then the model, with one count of
/// bytes and of files across them, so the bar only moves forward and the
/// files read "(1 of 10)" to "(10 of 10)". One of the two that's installed
/// counts as done from the start; files it has are counted as it comes to
/// them.
fn install_addon(paths: &Paths, cancel: &AtomicBool, progress: impl Fn(Progress)) -> anyhow::Result<()> {
    let pack = paths.gpu_pack();
    let (pack_total, pack_parts) = (gpu::download_size(&pack), gpu::download_parts(&pack));
    let (model_total, model_parts) = (model::GPU_MODEL.total_bytes(), model::GPU_MODEL.files.len());
    // What's counted ahead of the pack: the model, if it's here already.
    let (before, parts_before) = if model::is_installed(&paths.gpu_model_dir(), &model::GPU_MODEL) {
        (model_total, model_parts)
    } else {
        (0, 0)
    };
    let total_bytes = pack_total + model_total;
    let total = Some(total_bytes);
    let parts = pack_parts + model_parts;
    if !gpu::is_installed(&pack) {
        gpu::install(&pack, cancel, |p| {
            progress(Progress { done: before + p.done, total, part: parts_before + p.part, parts, ..p })
        })?;
    }
    // Returns at once if it's here.
    model::install(&paths.models(), &model::GPU_MODEL, cancel, |p| {
        progress(Progress { done: pack_total + p.done, total, part: pack_parts + p.part, parts, ..p })
    })?;
    progress(Progress {
        done: total_bytes,
        total,
        part: parts,
        parts,
        ..Progress::step("Every file matches its SHA‑256")
    });
    Ok(())
}

/// What the GPU add-on's install leaves as it ends (`result`). Stopped by a
/// quit (the library's writes stopped first), all of it stays, its place too,
/// for the next start to carry on (`resume_addon`). Canceled, what it had
/// downloaded goes, so asking again starts over (its place went as it was
/// canceled: `cancel_addon`). Done or failed, its place goes: a failed one
/// isn't started again at the next start, as a video's download isn't; the
/// files that matched stay, for asking again to carry on from. The
/// transcriptions that wait for it (`addon_awaited`) begin once it's done,
/// pause once it's canceled, and wait on while it's listed as failed.
fn settle_addon(app: &AppHandle, paths: &Paths, result: &anyhow::Result<()>) {
    let state = app.state::<AppState>();
    if state.db.lock().unwrap().writes_stopped() {
        return;
    }
    #[cfg(test)]
    crate::testkit::addon_settles(app);
    let awaited = addon_awaited(paths);
    match result {
        Ok(()) => {
            // A Cancel as it came in has marked it.
            if let Err(e) = model::forget_turned_down(&paths.models()) {
                eprintln!("the GPU add-on is here, and still marked as canceled: {e}");
            }
            state.worker.wake();
        }
        Err(e) if vodscribe_core::is_canceled(e) => {
            discard_addon(&state.db, paths);
            if awaited {
                crate::speech_model::pause_waiting(app);
            }
        }
        Err(e) if awaited => {
            let why = crate::speech_model::why(e, addon_left(paths));
            // Unasked, it would only fail again at each start.
            if (crate::speech_model::is_full(e) || vodscribe_core::net::is_damaged(e))
                && let Err(e) = model::turn_down(&paths.models(), &why)
            {
                eprintln!("the GPU add-on, failed, isn't marked so: {e}");
            }
            state.gpu.set_failed(Some(why));
        }
        // Settings says so (`gpu-done`).
        Err(_) => {}
    }
    let _ = state.db.lock().unwrap().forget_asked(Queue::Addon, 0);
}

/// Deletes what a canceled install of the add-on had downloaded, with the
/// library let go: the files are big. Then it's no longer to be deleted
/// (`ADDON_CANCELED`); what couldn't be, or was still being as the app quit,
/// goes at the next start (`resume_addon`).
fn discard_addon(db: &Library, paths: &Paths) {
    match gpu::discard(&paths.gpu_pack()).and(model::discard(&paths.models(), &model::GPU_MODEL)) {
        Ok(()) => {
            let _ = db.lock().unwrap().forget_asked(Queue::Addon, ADDON_CANCELED);
        }
        Err(e) => eprintln!("the GPU add-on's download, canceled: {e:#}"),
    }
}

/// At start: the GPU add-on's install a quit stopped carries on, if it was
/// under way (its place is in the library), there's a pack for this
/// platform, and the pack or its model is still missing; otherwise its
/// place goes (`Db::ordered_as_asked`). What one canceled before the app quit
/// had is deleted (`discard_addon`).
pub(crate) fn resume_addon(app: &AppHandle) {
    let state = app.state::<AppState>();
    let pack = state.paths.gpu_pack();
    let missing = !gpu::is_installed(&pack) || !model::is_installed(&state.paths.gpu_model_dir(), &model::GPU_MODEL);
    let left = {
        let db = state.db.lock().unwrap();
        let asked = |job| db.is_asked(Queue::Addon, job).unwrap_or(false);
        let wanted = gpu::supported(&pack) && missing && asked(0);
        let mut left = if wanted { vec![0] } else { Vec::new() };
        if asked(ADDON_CANCELED) {
            left.push(ADDON_CANCELED);
        }
        db.ordered_as_asked(Queue::Addon, left, |&job| job)
    };
    if left.contains(&ADDON_CANCELED) {
        discard_addon(&state.db, &state.paths);
    }
    if left.contains(&0)
        && let Err(e) = start_addon(app)
    {
        eprintln!("the GPU add-on's download couldn't carry on: {e}");
    }
}

/// Stops setup's downloads; what already finished stays installed.
#[tauri::command]
pub(crate) async fn cancel_setup(state: State<'_, AppState>) -> CmdResult<()> {
    state.setup.cancel();
    Ok(())
}

/// Stops the GPU add-on's download; what it had goes (`settle_addon`).
#[tauri::command]
pub(crate) async fn cancel_gpu_install(app: AppHandle) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || cancel_addon(&app)).await.map_err(err)
}

/// Cancels the GPU add-on's install, from Settings or the list of jobs: its
/// place in the library goes at once, not as the install ends, which can be
/// a while (a large file being unpacked, then what it had being deleted). A
/// quit meanwhile would have the next start carry it on (`resume_addon`);
/// kept in its place is that what it had is to go (`ADDON_CANCELED`). Not
/// with none under way: a failed one's stays, for asking again to carry on
/// from, unless the list has it, whose Cancel gives it up. Under the
/// library's lock, as its place is kept (`start_addon`). The transcriptions
/// waiting for it pause, as they do for the speech model's
/// (`speech_model::cancel`).
pub(crate) fn cancel_addon(app: &AppHandle) {
    let state = app.state::<AppState>();
    let awaited = addon_awaited(&state.paths);
    let failed = state.gpu.failed.lock().unwrap().take().is_some();
    let installing = {
        let db = state.db.lock().unwrap();
        *state.gpu.again.lock().unwrap() = false;
        state.gpu.cancel();
        let _ = db.forget_asked(Queue::Addon, 0);
        let installing = state.gpu.installing();
        if installing {
            db.keep_place(Queue::Addon, ADDON_CANCELED);
        }
        installing
    };
    if failed && !installing {
        discard_addon(&state.db, &state.paths);
    }
    if awaited && (failed || installing) {
        crate::speech_model::turn_down(&state.paths);
        crate::speech_model::pause_waiting(app);
    }
    crate::job_list::changed(app);
}

/// Removes the GPU add-on, or what an install that failed left of it. Not
/// while it downloads: Cancel stops that and deletes what it had
/// (`settle_addon`). Without the speech model, nothing here can transcribe
/// then, and the next transcription asks which to download.
#[tauri::command]
pub(crate) async fn remove_gpu_pack(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    remove_addon(&state)?;
    crate::speech_model::device_changed(&app);
    Ok(())
}

fn remove_addon(state: &AppState) -> CmdResult<()> {
    // Held till it's gone, so an install can't start on it meanwhile.
    let Some(_removing) = Claim::take(&state.gpu) else {
        return Err("The GPU add-on is still downloading.".into());
    };
    // A transcription may have the pack's libraries loaded, including one the
    // transcribe stage has picked but not yet marked as transcribing. Nothing
    // new starts until the pack is gone. An add-on not installed whole is in
    // no transcription's use (worker.rs `plan_transcription`), and doesn't
    // become so while it's claimed.
    let _held = if addon_installed(&state.paths) {
        let (held, running) = state.worker.hold_starts();
        let db = state.db.lock().unwrap();
        for id in running {
            if matches!(db.stretch(id).map_err(err)?.map(|s| s.status), Some(Status::Ready | Status::Transcribing)) {
                return Err("Wait for the current transcription to finish, or pause it, first.".into());
            }
        }
        Some(held)
    } else {
        None
    };
    gpu::uninstall(&state.paths.gpu_pack()).map_err(err)?;
    model::uninstall(&state.paths.models(), &model::GPU_MODEL).map_err(err)
}

/// Bytes of the downloaded videos (`Paths::media_size`), but the stretches kept of
/// removed VODs, which aren't deleted with them (`footage::stretches_bytes`).
#[tauri::command]
pub(crate) async fn media_size(app: AppHandle, state: State<'_, AppState>) -> CmdResult<u64> {
    let paths = state.paths.clone();
    let size = move || paths.media_size().saturating_sub(crate::footage::stretches_bytes(&app));
    tauri::async_runtime::spawn_blocking(size).await.map_err(err)
}

/// Bytes the copy of the library from before 0.7.5 changed it takes
/// (`db::kept_copies`), 0 if there's none.
#[tauri::command]
pub(crate) async fn old_library_size(state: State<'_, AppState>) -> CmdResult<u64> {
    let copies = vodscribe_core::db::kept_copies(&state.paths);
    Ok(copies.iter().filter_map(|copy| copy.metadata().ok()).map(|m| m.len()).sum())
}

/// Deletes that copy, the way back to an older version, which otherwise goes
/// only with everything else.
#[tauri::command]
pub(crate) async fn delete_old_library(state: State<'_, AppState>) -> CmdResult<()> {
    vodscribe_core::db::kept_copies(&state.paths).iter().try_for_each(std::fs::remove_file).map_err(err)
}

/// Saves what this computer's webview plays (playable.ts asks it at each
/// start), for the formats of videos kept from other sites.
#[tauri::command]
pub(crate) async fn set_playable(
    state: State<'_, AppState>,
    playable: vodscribe_core::playable::Playable,
) -> CmdResult<()> {
    playable.save(&state.paths.playable()).map_err(err)
}

/// Bytes of downloaded files that `clear_cache` would delete.
#[tauri::command]
pub(crate) async fn cache_size(state: State<'_, AppState>) -> CmdResult<u64> {
    let paths = state.paths.clone();
    tauri::async_runtime::spawn_blocking(move || paths.cache_size()).await.map_err(err)
}

/// Deletes everything that can be downloaded again (models, tools, the GPU
/// pack, unfinished downloads), pausing transcriptions, stopping the speech
/// model's download, and the tools' behind the library, and closing the player
/// first; refused while clips, edits or videos are on their way. The library,
/// transcripts and settings are kept; setup runs again afterwards, and the
/// next transcription asks what to download for it.
#[tauri::command]
pub(crate) async fn clear_cache(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    let app2 = app.clone();
    let cleared = tauri::async_runtime::spawn_blocking(move || {
        let deno = downloading_deno(&app2.state::<AppState>());
        let cleared = clear(&app2);
        // Stopped for a repair that couldn't, Deno is still to come.
        if !matches!(cleared, Ok(Ok(()))) && deno {
            begin_deno(&app2);
        }
        // With the add-on no longer held too.
        crate::speech_model::carry_on(&app2);
        // And one that's still here may be behind its pin.
        crate::newer_tools::begin(&app2);
        cleared
    })
    .await
    .map_err(err)??;
    // Only a VOD something was asked of can have changed: its download is to
    // come again, what it had begun of it gone.
    let vods = state.db.lock().unwrap().vods().map_err(err)?;
    for vod in vods.iter().filter(|v| v.stretch.is_some()) {
        crate::emit_vod(&app, &state.db.lock().unwrap(), vod.id)?;
    }
    cleared
}

/// `clear_cache`'s work: an error while all of it is still there; once the
/// tools are gone, whether the rest went too.
fn clear(app: &AppHandle) -> CmdResult<CmdResult<()>> {
    let state = app.state::<AppState>();
    let busy = "VODscribe is still downloading, updating or removing parts. Try again when it's done.";
    let stopping = Duration::from_secs(15);
    // Claimed for the whole clear, so setup, a yt-dlp update or the GPU add-on
    // can't start downloading into folders that are being deleted.
    let _gpu = Claim::take(&state.gpu).ok_or(busy)?;
    // These can't be paused, as a transcription is: with the tools gone each
    // would fail, one waiting too as its turn came.
    let on_their_way = || state.clips.busy() || state.videos.busy();
    let wait = "Wait for the clips, edits and video downloads to finish first, or stop them.";
    if on_their_way() {
        return Err(wait.into());
    }
    stop_deno(&state, stopping)?;
    let _setup = Claim::take(&state.setup).ok_or(busy)?;
    // (One may have been asked for while Deno's stopped.)
    if on_their_way() {
        return Err(wait.into());
    }
    // Nothing may start while files are deleted; the holds end as they drop.
    let _model = crate::speech_model::hold(app, stopping).map_err(err)?;
    state.gpu.set_failed(None);
    let _newer = crate::newer_tools::hold(app, stopping).map_err(err)?;
    let _held = state.worker.hold(stopping).map_err(err)?;
    // Nor may ffmpeg run, for the player (as long as something's open,
    // paused too) or a storyboard: on Windows it couldn't be deleted.
    crate::player::close(app);
    state.storyboards.let_go_all();
    // And no footage may download for an edit, which nothing shows or
    // stops: it's asked for again.
    let _none_fetched = state.footage.let_go();
    // With a tool in use all the rest is still there.
    state.paths.clear_tools().map_err(err)?;
    // Past them some are gone, also when one can't be.
    let cleared = state.paths.clear_cache().map_err(err);
    state.db.lock().unwrap().forget_downloads().map_err(err)?;
    Ok(cleared)
}

/// Stops Deno's download, if that's what setup is at behind the library
/// (`downloading_deno`), and waits up to `timeout` for it.
fn stop_deno(state: &AppState, timeout: Duration) -> CmdResult<()> {
    if !downloading_deno(state) {
        return Ok(());
    }
    state.setup.cancel();
    let deadline = Instant::now() + timeout;
    while state.setup.installing() {
        if Instant::now() >= deadline {
            return Err("Something was still running. Try again in a moment.".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// An `Install`'s busy flag, held by something other than an install until
/// dropped.
struct Claim(Arc<AtomicU8>);

impl Claim {
    /// Holds `install`'s flag, or returns None if something already does.
    fn take(install: &Install) -> Option<Self> {
        install.held.compare_exchange(FREE, CLAIMED, Ordering::Relaxed, Ordering::Relaxed).ok()?;
        Some(Claim(install.held.clone()))
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        self.0.store(FREE, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests;
