//! Files dropped on the window with no path on this computer to play them
//! from, received (`drop_target`): virtual files on Windows (a video inside a
//! zip folder in Explorer), file promises on macOS, and on Linux the files an
//! archive manager saves for the app (File Roller, Engrampa, Ark), first into
//! a hidden folder of `received`. Each is written into the kept videos'
//! folder, under `received/arriving` (`make_incoming`), as `<name>.part`,
//! renamed once whole and added as a file (`vods::add_received`), which
//! moves it to its VOD's folder (`Paths::source_received`); meanwhile it's
//! listed with the jobs ("Receiving", how far, and Cancel). Canceled or
//! failed, nothing is left, but one received whole that can't be added now,
//! though it might be another time (the library's disk is full, say). Without
//! ffmpeg, which reads them, none is received.
//! The page hears ("received") the first file of each drop to be added, which
//! it opens, as it opens the first file of a drop with paths; and each file
//! that failed, or that an archive manager may have cut short, which it
//! says. At the next start a crash's leftovers go
//! (`tidy`), and a file received whole but not yet added is added
//! (`take_up`); one still being received can't be carried on, its drop gone.
//!
//! On Windows the window's drops are all taken here (`Window`, for
//! `drop_target`): those with paths reach the page as Tauri's own drag-drop
//! events did, so the page hears the same, and links from a browser the
//! same way, as paths. On macOS only drags of promises, and of links from
//! another app, are; wry gives the page the rest, as before. On Linux the web view keeps
//! the drops it takes (file addresses), and those taken here reach the page
//! the same way: a sandboxed app's files, which the document portal gives as
//! paths, as a drop with them.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// The files being received.
pub(crate) struct Receives {
    #[cfg_attr(not(any(windows, target_os = "macos", target_os = "linux")), allow(dead_code))]
    next: AtomicI64,
    list: Mutex<Vec<Arc<Receiving>>>,
    /// Held while one that has come whole is added: one at a time, each an
    /// ffmpeg's run.
    adding: Mutex<()>,
}

/// A file being received, as listed with the jobs.
struct Receiving {
    id: i64,
    name: String,
    /// Its length, if the app it comes from said.
    size: Option<u64>,
    /// Bytes written so far.
    got: AtomicU64,
    canceled: AtomicBool,
}

impl Receives {
    pub(crate) fn new() -> Self {
        Receives { next: AtomicI64::new(1), list: Mutex::default(), adding: Mutex::default() }
    }

    /// Each file being received: its id, name and how far it is (0..1; None
    /// while that isn't known).
    pub(crate) fn listed(&self) -> Vec<(i64, String, Option<f64>)> {
        let list = self.list.lock().unwrap();
        list.iter().map(|r| (r.id, r.name.clone(), along(r.got.load(Ordering::Relaxed), r.size))).collect()
    }

    /// Cancels receiving file `id` (the jobs' Cancel): it's off the list at
    /// once, and stops at its next bytes; what was written goes, and so does
    /// what its app still gives (a promise on macOS comes when its app has
    /// written it). One that has come whole goes too, while it's listed: it's
    /// taken off to be added (`Sink::end`). Whether it was listed.
    pub(crate) fn cancel(&self, id: i64) -> bool {
        let mut list = self.list.lock().unwrap();
        let Some(at) = list.iter().position(|r| r.id == id) else { return false };
        list.remove(at).canceled.store(true, Ordering::SeqCst);
        true
    }
}

/// How far `got` bytes of `size` are, if it's known.
fn along(got: u64, size: Option<u64>) -> Option<f64> {
    size.filter(|&s| s > 0).map(|s| (got as f64 / s as f64).min(1.0))
}

/// The name a file received as `name` is written under (as a file it
/// would be added from: one of the media extensions), else None. A Mac's
/// "._" files, kept beside each file in its zips, only look like videos; any
/// other loses its leading dots, which would hide it.
#[cfg_attr(not(any(windows, target_os = "macos", target_os = "linux")), allow(dead_code))]
fn file_name(name: &str) -> Option<String> {
    if name.starts_with("._") {
        return None;
    }
    // Split as text: another app's name isn't a path here (on Windows "a:b"
    // would read as a drive).
    let (stem, ext) = name.rsplit_once('.')?;
    let ext = ext.to_ascii_lowercase();
    vodscribe_core::local::media_type(std::path::Path::new(&format!("x.{ext}")))?;
    Some(format!("{}.{ext}", vodscribe_core::clips::safe_name(stem.trim_start_matches('.'))))
}

/// Renames `from` to `to`, unless something is at `to` already (an error of
/// kind AlreadyExists): `std::fs::rename` would replace it.
pub(crate) fn rename_new(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    // A second name, then the first one gone: the link fails if `to` is there.
    match std::fs::hard_link(from, to) {
        Ok(()) => std::fs::remove_file(from),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(e),
        // A file system without links (FAT): checked, then renamed.
        Err(_) if to.exists() => Err(std::io::ErrorKind::AlreadyExists.into()),
        Err(_) => std::fs::rename(from, to),
    }
}

/// `name` in `dir`, or the first of "<stem> (2).<ext>", "(3)"... that isn't
/// there, finished or being written.
#[cfg_attr(not(any(windows, target_os = "macos", target_os = "linux")), allow(dead_code))]
fn free_name(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let path = std::path::Path::new(name);
    let (stem, ext) = (path.file_stem().unwrap_or_default().to_string_lossy(), path.extension());
    let taken = |p: &std::path::Path| p.exists() || part_of(p).exists();
    let mut at = dir.join(name);
    for n in 2.. {
        if !taken(&at) {
            break;
        }
        let mut next = format!("{stem} ({n})");
        if let Some(ext) = ext {
            next = format!("{next}.{}", ext.to_string_lossy());
        }
        at = dir.join(next);
    }
    at
}

/// Where file `path` is written until it's whole.
#[cfg_attr(not(any(windows, target_os = "macos", target_os = "linux")), allow(dead_code))]
fn part_of(path: &std::path::Path) -> std::path::PathBuf {
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    part.into()
}

/// Makes the folder files are received into (`Paths::received_incoming`),
/// if it isn't there, and notes in it that the app made it
/// (`Paths::received_incoming_note`): the start removes files there, or adds
/// them, only then, as someone may have put a folder of their own there. One
/// that's there and empty is as good as made, unless it's a link to someone
/// else's: nothing in it is anyone's.
#[cfg_attr(not(any(windows, target_os = "macos", target_os = "linux")), allow(dead_code))]
pub(crate) fn make_incoming(paths: &vodscribe_core::Paths) -> std::io::Result<()> {
    let incoming = paths.received_incoming();
    std::fs::create_dir_all(paths.shared().received())?;
    let ours = match std::fs::create_dir(&incoming) {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            own_folder(&incoming) && std::fs::read_dir(&incoming).is_ok_and(|mut entries| entries.next().is_none())
        }
        Err(e) => return Err(e),
    };
    if ours && let Err(e) = std::fs::write(paths.received_incoming_note(), b"") {
        eprintln!("noting that {} is the app's: {e}", vodscribe_core::tools::shown(&incoming));
    }
    Ok(())
}

/// Whether what's in the folder files are received into is the app's: it
/// made it (`make_incoming`), and it's no link, nor is the folder it's in
/// (`own_folder`).
fn own_incoming(paths: &vodscribe_core::Paths) -> bool {
    let folders = [paths.shared().received(), paths.received_incoming()];
    folders.iter().all(|dir| own_folder(dir)) && paths.received_incoming_note().is_file()
}

/// Removes what a crash or a quit left being received, and only what the
/// app is known to have left: part files where files are received, if the
/// app made that folder (`own_incoming`), and the folders an archive
/// manager saved into first (Linux). Any other file where received files
/// are kept stays, whether a VOD has it or not: someone may have put it
/// there, and one of a VOD's that couldn't be deleted with it keeps the
/// VOD's row, and the start erases both (`vods::erase_source`). One received
/// whole that no VOD has (a quit or a crash before it was added) is left for
/// `take_up`. Called at start, after `library::settle`, and before any drop.
/// Either folder a link to another (`own_folder`), nothing in it goes:
/// they'd be the user's files.
pub(crate) fn tidy(paths: &vodscribe_core::Paths) {
    let received = paths.shared().received();
    if !own_folder(&received) {
        return;
    }
    for (name, kind, path) in entries(&received) {
        if kind.is_dir() && is_staged(&name) {
            #[cfg(target_os = "linux")]
            dragndrop_target::linux::remove_saved(&path);
            #[cfg(not(target_os = "linux"))]
            let _ = std::fs::remove_dir_all(path);
        }
    }
    if !own_incoming(paths) {
        return;
    }
    for (name, kind, path) in entries(&paths.received_incoming()) {
        if kind.is_file() && name.ends_with(".part") {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// What's in `dir`: each entry's name, its own type (a link's isn't its
/// target's) and its path.
fn entries(dir: &std::path::Path) -> Vec<(String, std::fs::FileType, std::path::PathBuf)> {
    let read = std::fs::read_dir(dir).into_iter().flatten().flatten();
    read.filter_map(|e| Some((e.file_name().to_string_lossy().into_owned(), e.file_type().ok()?, e.path()))).collect()
}

/// Whether `name` is a folder's that an archive manager's files are saved
/// into first (dragndrop-target linux.rs `fresh_folder`):
/// `.dragndrop-<process>-<count>`.
fn is_staged(name: &str) -> bool {
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let ids = name.strip_prefix(".dragndrop-").and_then(|ids| ids.split_once('-'));
    ids.is_some_and(|(process, count)| number(process) && number(count))
}

/// Whether `dir` is a folder of the library's own, not a link to a folder
/// elsewhere (a library restored or shared with one, or a junction on
/// Windows, which `symlink_metadata` reports as a link too); a link is left
/// alone, and said.
pub(crate) fn own_folder(dir: &std::path::Path) -> bool {
    match std::fs::symlink_metadata(dir) {
        Ok(found) if found.file_type().is_dir() => true,
        Ok(_) => {
            eprintln!("{} isn't a folder of the library's own (a link?): what's in it is left alone.", dir.display());
            false
        }
        Err(_) => false,
    }
}

/// At start, once the app's state is in place: adds each file received
/// whole that a quit (or a crash) stopped before it was added, or that
/// couldn't be added then (left in `Paths::received_incoming` by `tidy`), as
/// its drop would have (`vods::add_received`). One that isn't a video
/// VODscribe can read goes, as then; any other that can't be added waits for
/// the next start. Not while ffmpeg is missing, which reads it: they wait for
/// a start with it. Only files: a link there isn't one received, and neither
/// is what's in that folder if the app didn't make it, or it's reached
/// through a link (`own_incoming`). The window waits for this, so the VODs'
/// own files are looked at only for those that arrived (`added_from`).
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
pub(crate) fn take_up(app: &crate::AppHandle) {
    use tauri::Manager;
    let state = app.state::<crate::AppState>();
    if !own_incoming(&state.paths) || vodscribe_core::tools::find_ffmpeg(&state.paths.bin()).is_none() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(state.paths.received_incoming()) else { return };
    let Ok(vods) = state.db.lock().unwrap().vods() else { return };
    // In the order they arrived (when each was last written), not the folder's.
    let mut entries: Vec<std::fs::DirEntry> = entries.flatten().collect();
    entries.sort_by_key(|e| (e.metadata().and_then(|m| m.modified()).ok(), e.file_name()));
    for entry in entries {
        let (name, path) = (entry.file_name().to_string_lossy().into_owned(), entry.path());
        // (An entry's type is its own: a link's isn't its target's.)
        let file = entry.file_type().is_ok_and(|t| t.is_file());
        // (0.7.4 received a file under a hidden name too.)
        let whole = (!name.starts_with('.') || file_name(&name).is_some()) && !name.ends_with(".part") && file;
        if !whole || vodscribe_core::pipeline::added_from(&path, &vods) {
            continue;
        }
        if let Err(e) = crate::vods::add_received(app, &path) {
            eprintln!("{name} was received but couldn't be added: {e:#}");
            if e.is::<vodscribe_core::local::Unreadable>() {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
}

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
pub(crate) use taking::take_drops;
#[cfg(test)]
pub(crate) use taking::target;

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
mod taking {
    use std::fs::File;
    use std::io::{BufWriter, Write};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use serde::Serialize;
    use tauri::{Emitter, Manager};

    use super::{Receiving, file_name, free_name, part_of, rename_new};
    use dragndrop_target::{Destination, Error, Item};

    use crate::AppHandle;
    use crate::AppState;
    use crate::drop_target::{self, Event};
    use crate::worker::NO_FFMPEG;

    /// How often the jobs' list hears how far a file is.
    const TELL_EVERY: Duration = Duration::from_millis(250);

    /// A line about a drop, in the tests' builds only.
    #[cfg(feature = "e2e")]
    fn trace(what: &str) {
        eprintln!("drop: {what}");
    }
    #[cfg(not(feature = "e2e"))]
    fn trace(_: &str) {}

    /// Takes the drops on `window` (built without Tauri's drag-drop handler)
    /// with the app's own drop target, the web view's own turned off.
    #[cfg(windows)]
    pub(crate) fn take_drops(window: &crate::WebviewWindow) -> tauri::Result<()> {
        use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Controller4;
        use windows_core::Interface;

        let hwnd = window.hwnd()?.0 as isize;
        let target = Window { app: window.app_handle().clone(), label: window.label().to_string() };
        window.with_webview(move |webview| {
            // SAFETY: the web view's controller, on the window's thread.
            let off = unsafe {
                webview.controller().cast::<ICoreWebView2Controller4>().and_then(|c| c.SetAllowExternalDrop(false))
            };
            if let Err(e) = off {
                eprintln!("The web view's own drops couldn't be turned off: {e}");
            }
            match drop_target::register(hwnd, Box::new(target), trace) {
                Ok(on) => trace(&format!("taking drops on {}", on.join(", "))),
                Err(e) => eprintln!("The window can't take dropped files: {e}"),
            }
        })
    }

    /// Takes the drops of file promises on `window`'s web view (wry's drop
    /// target, hooked), and the promises' types.
    #[cfg(target_os = "macos")]
    pub(crate) fn take_drops(window: &crate::WebviewWindow) -> tauri::Result<()> {
        let target = Window { app: window.app_handle().clone(), label: window.label().to_string() };
        window.with_webview(move |webview| match drop_target::register(webview.inner(), Box::new(target), trace) {
            Ok(()) => trace("taking promised files on the web view"),
            Err(e) => eprintln!("The window can't take promised files: {e}"),
        })
    }

    /// Takes the drops on `window`'s page that its web view can't (files with
    /// no address yet); the web view keeps the rest.
    #[cfg(target_os = "linux")]
    pub(crate) fn take_drops(window: &crate::WebviewWindow) -> tauri::Result<()> {
        let target = Window { app: window.app_handle().clone(), label: window.label().to_string() };
        match crate::webview::page(window) {
            Ok(page) => {
                drop_target::register(&page, Box::new(target), trace);
                trace("taking the drops the web view can't");
            }
            Err(e) => eprintln!("The window can't take files saved for it: {e:#}"),
        }
        Ok(())
    }

    /// The window `label`'s side of its drops, as `take_drops` gives it to
    /// the system's drop target: for a test's drop (`testkit::Drops`).
    #[cfg(test)]
    pub(crate) fn target(app: &AppHandle, label: &str) -> impl drop_target::Target {
        Window { app: app.clone(), label: label.into() }
    }

    /// Where a drag over the window is, as Tauri's drag-drop events say it.
    #[derive(Serialize, Clone)]
    struct Position {
        x: f64,
        y: f64,
    }

    #[derive(Serialize, Clone)]
    struct Payload {
        #[serde(skip_serializing_if = "Option::is_none")]
        paths: Option<Vec<PathBuf>>,
        position: Position,
    }

    /// What the page hears of a file received ("received"): the first of its
    /// drop to be added, to open; or one that failed, to say, with why in one
    /// plain sentence (the whole error goes to the log); or one received
    /// whose end may be missing, to say.
    #[derive(Serialize, Clone)]
    #[serde(tag = "kind", rename_all = "lowercase")]
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))] // Cut
    enum Received {
        Open { vod: i64 },
        Failed { name: Option<String>, why: &'static str },
        Cut { name: String },
    }

    /// Why, for one of no type VODscribe uses.
    const NOT_MEDIA: &str = "It isn't a video or audio file VODscribe can use.";
    /// Why, for one its app didn't give.
    const NOT_GIVEN: &str = "The app it came from didn't hand it over.";
    /// Why, for one received that's no video (`local::Unreadable`).
    const UNREADABLE: &str = "It isn't a video VODscribe can read.";
    /// Why, for one whose path the page can't be given (`readable`).
    const NOT_TEXT: &str = "Its name has letters VODscribe can't read. Rename the file, then drop it again.";
    /// Why, for one received that couldn't be added for another reason: it's
    /// kept for the next start (`take_up`).
    const NOT_ADDED: &str = "It couldn't be added. VODscribe tries again when it next starts.";

    /// Why, for one that couldn't be written (`e`).
    fn unsaved(e: Option<&std::io::Error>) -> &'static str {
        use std::io::ErrorKind;
        match e.map(|e| e.kind()) {
            Some(ErrorKind::StorageFull | ErrorKind::QuotaExceeded) => "There's no room to save it.",
            _ => "It couldn't be saved.",
        }
    }

    /// Why, for one that didn't come whole (`e`).
    fn not_received(e: &Error) -> &'static str {
        match e {
            Error::Source(_) => NOT_GIVEN,
            Error::Write(e) => unsaved(Some(e)),
            _ => unsaved(None),
        }
    }

    /// Whether ffmpeg is here, which reads each file received as it's added.
    fn has_ffmpeg(state: &AppState) -> bool {
        vodscribe_core::tools::find_ffmpeg(&state.paths.bin()).is_some()
    }

    fn tell_page(app: &AppHandle, received: Received) {
        crate::page::emit(app, "received", received);
    }

    /// Those of `paths` the page can be given, as text, and the names of the
    /// rest: letters no text has, as in files from an old disk or zip. (One
    /// of them, and the page heard nothing of the whole drop.)
    fn readable(paths: Vec<PathBuf>) -> (Vec<PathBuf>, Vec<String>) {
        let (read, rest): (Vec<_>, Vec<_>) = paths.into_iter().partition(|path| path.to_str().is_some());
        let name = |path: &PathBuf| path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
        (read, rest.iter().map(name).collect())
    }

    /// The window's side of its drops.
    struct Window {
        app: AppHandle,
        label: String,
    }

    impl Window {
        fn tell(&self, event: &str, paths: Option<Vec<PathBuf>>, (x, y): (f64, f64)) {
            let target = tauri::EventTarget::Webview { label: self.label.clone() };
            let payload = Payload { paths, position: Position { x, y } };
            #[cfg(test)]
            crate::page::sent(&self.app, event, &payload);
            let _ = self.app.emit_to(target, event, payload);
        }
    }

    impl drop_target::Target for Window {
        /// Told to the page as Tauri's own events: a drag of virtual files
        /// comes with their names for paths (the page shows it's welcome),
        /// and its drop without them (they come in as jobs); links come as
        /// paths, as wry gives them on Linux (the page adds the links among
        /// a drop's paths).
        fn heard(&self, event: Event) {
            match event {
                Event::Enter { paths, names, links, at } => {
                    let named = names.into_iter().chain(links).map(PathBuf::from);
                    self.tell("tauri://drag-enter", Some(readable(paths).0.into_iter().chain(named).collect()), at)
                }
                Event::Over { at } => self.tell("tauri://drag-over", None, at),
                Event::Leave => {
                    let target = tauri::EventTarget::Webview { label: self.label.clone() };
                    #[cfg(test)]
                    crate::page::sent(&self.app, "tauri://drag-leave", &());
                    let _ = self.app.emit_to(target, "tauri://drag-leave", ());
                }
                Event::Drop { paths, links, at } => {
                    let (paths, unread) = readable(paths);
                    let paths = paths.into_iter().chain(links.into_iter().map(PathBuf::from)).collect();
                    self.tell("tauri://drag-drop", Some(paths), at);
                    for name in unread {
                        tell_page(&self.app, Received::Failed { name: Some(name), why: NOT_TEXT });
                    }
                }
            }
        }

        fn takes(&self, name: &str) -> bool {
            file_name(name).is_some()
        }

        #[cfg(target_os = "linux")]
        fn stage(&self) -> Option<PathBuf> {
            // (Not while the library can't be opened: the recovery screen.)
            let state = self.app.try_state::<AppState>()?;
            // Said before anything is saved for it, as `incoming` says it.
            if !has_ffmpeg(&state) {
                tell_page(&self.app, Received::Failed { name: None, why: NO_FFMPEG });
                return None;
            }
            Some(state.paths.shared().received())
        }

        fn incoming(&self, items: Vec<Item>) -> Vec<(Item, Destination)> {
            // (Not while the library can't be opened: the recovery screen.)
            let Some(state) = self.app.try_state::<AppState>() else { return vec![] };
            let first = items.first().map(|item| item.name().to_string());
            let takes = |item: &Item| drop_target::Target::takes(self, item.name());
            let items: Vec<Item> = items.into_iter().filter(takes).collect();
            if items.is_empty() {
                if first.is_some() {
                    tell_page(&self.app, Received::Failed { name: first, why: NOT_MEDIA });
                }
                return vec![];
            }
            // None could be added: said now, not once they've come.
            if !has_ffmpeg(&state) {
                for item in &items {
                    let name = Some(item.name().to_string());
                    tell_page(&self.app, Received::Failed { name, why: NO_FFMPEG });
                }
                return vec![];
            }
            // Whether one of this drop's files was opened yet.
            let opened = Arc::new(AtomicBool::new(false));
            items
                .into_iter()
                .filter_map(|item| match Sink::start(&self.app, item.name(), item.size(), opened.clone()) {
                    Ok(sink) => Some((item, Destination::sink(sink))),
                    Err(e) => {
                        eprintln!("{} couldn't be received: {e:#}", item.name());
                        let why = unsaved(e.downcast_ref());
                        tell_page(&self.app, Received::Failed { name: Some(item.name().to_string()), why });
                        None
                    }
                })
                .collect()
        }

        /// One its app was stopped on is received as any other, and only
        /// said: it may be all there is of it, in the archive too. The file
        /// itself may tell where its app's traces don't.
        #[cfg(target_os = "linux")]
        fn saved(&self, name: &str, file: &std::path::Path, cut: bool) {
            if cut || vodscribe_core::local::ends_early(file).unwrap_or(false) {
                eprintln!("{name} may have been cut short as it was saved.");
                tell_page(&self.app, Received::Cut { name: name.to_string() });
            }
        }

        #[cfg(target_os = "linux")]
        fn nothing_given(&self, why: &Error) {
            eprintln!("A dropped file wasn't received: {why}");
            tell_page(&self.app, Received::Failed { name: None, why: not_received(why) });
        }
    }

    /// Where a file being received is written.
    struct Sink {
        app: AppHandle,
        job: Arc<Receiving>,
        /// Its name once whole.
        to: PathBuf,
        /// Its part file (`part_of`), open from its first bytes till it
        /// ends: a drop's files come one after another, and more may wait
        /// than the system lets the app have open.
        file: Option<BufWriter<File>>,
        /// Whole or not, it's no longer being received (`finish`).
        ended: bool,
        told: Instant,
        /// Whether a file of its drop was opened: the first added is.
        opened: Arc<AtomicBool>,
    }

    impl Sink {
        fn start(app: &AppHandle, name: &str, size: Option<u64>, opened: Arc<AtomicBool>) -> anyhow::Result<Sink> {
            let state = app.state::<AppState>();
            let shown = file_name(name).ok_or_else(|| anyhow::anyhow!("not a video or audio file"))?;
            let dir = state.paths.received_incoming();
            super::make_incoming(&state.paths)?;
            let receives = &state.receives;
            let mut list = receives.list.lock().unwrap();
            let to = free_name(&dir, &shown);
            // Made now, so the name is its own; opened at its first bytes.
            File::create_new(part_of(&to))?;
            let job = Arc::new(Receiving {
                id: receives.next.fetch_add(1, Ordering::SeqCst),
                name: shown,
                size,
                got: Default::default(),
                canceled: Default::default(),
            });
            list.push(job.clone());
            drop(list);
            crate::job_list::changed(app);
            Ok(Sink { app: app.clone(), job, to, file: None, ended: false, told: Instant::now(), opened })
        }

        /// Its file, whole at `part`, under the name it was written for; or,
        /// something there now, the next free one (`free_name`).
        fn keep(&mut self, part: &std::path::Path) -> std::io::Result<()> {
            match rename_new(part, &self.to) {
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let receives = &self.app.state::<AppState>().receives;
                    let _list = receives.list.lock().unwrap();
                    let (dir, name) = (self.to.parent().unwrap_or(part), self.to.file_name().unwrap_or_default());
                    self.to = free_name(dir, &name.to_string_lossy());
                    rename_new(part, &self.to)
                }
                kept => kept,
            }
        }

        /// Its job off the list; whether it was still there, not canceled
        /// (`Receives::cancel`).
        fn end(&self) -> bool {
            let state = self.app.state::<AppState>();
            let mut list = state.receives.list.lock().unwrap();
            let at = list.iter().position(|r| r.id == self.job.id);
            if let Some(at) = at {
                list.remove(at);
            }
            drop(list);
            crate::job_list::changed(&self.app);
            at.is_some()
        }
    }

    impl dragndrop_target::Sink for Sink {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<()> {
            if self.job.canceled.load(Ordering::SeqCst) {
                return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "Canceled."));
            }
            let file = match &mut self.file {
                Some(file) => file,
                None => {
                    let part = File::options().write(true).open(part_of(&self.to))?;
                    self.file.insert(BufWriter::with_capacity(1 << 20, part))
                }
            };
            file.write_all(bytes)?;
            self.job.got.fetch_add(bytes.len() as u64, Ordering::Relaxed);
            if self.told.elapsed() >= TELL_EVERY {
                self.told = Instant::now();
                crate::job_list::changed(&self.app);
            }
            Ok(())
        }

        fn finish(mut self: Box<Self>, result: Result<u64, Error>) {
            trace(&format!(
                "{}: {}",
                self.job.name,
                result.as_ref().map(|n| format!("{n} bytes read")).unwrap_or_else(|e| e.to_string())
            ));
            self.ended = true;
            let file = self.file.take();
            let part = part_of(&self.to);
            // Canceled from the jobs, or the fetch let go of (the window
            // closing): not a failure to tell.
            let job = self.job.clone();
            let canceled = || job.canceled.load(Ordering::SeqCst);
            let whole = match canceled() {
                true => Err(Error::Canceled),
                false => result,
            }
            .and_then(|_| {
                // (None: it came whole with no bytes.)
                let flushed = file
                    .map_or(Ok(()), |file| vodscribe_core::db::sync(&file.into_inner().map_err(|e| e.into_error())?));
                flushed.and_then(|()| self.keep(&part)).map_err(Error::Write)
            });
            if let Err(why) = whole {
                // (The file is closed before it goes: Windows keeps an open one.)
                let _ = std::fs::remove_file(&part);
                if !canceled() && !matches!(why, Error::Canceled) {
                    eprintln!("{} wasn't received: {why}", self.job.name);
                    let name = Some(self.job.name.clone());
                    tell_page(&self.app, Received::Failed { name, why: not_received(&why) });
                }
                self.end();
                return;
            }
            // Added off the reading thread (it may be the window's).
            let app = self.app.clone();
            let adding = std::thread::spawn(move || {
                let state = self.app.state::<AppState>();
                let turn = state.receives.adding.lock().unwrap_or_else(|e| e.into_inner());
                // Off the jobs first: nothing cancels it once it's being
                // added, and the page opens it with its job gone.
                if !self.end() {
                    let _ = std::fs::remove_file(&self.to);
                    return;
                }
                let added = crate::vods::add_received(&self.app, &self.to);
                drop(turn);
                match added {
                    Ok(vod) => {
                        if !self.opened.swap(true, Ordering::SeqCst) {
                            tell_page(&self.app, Received::Open { vod });
                        }
                    }
                    Err(e) => {
                        eprintln!("{} was received but couldn't be added: {e:#}", self.job.name);
                        let why = if e.is::<vodscribe_core::local::Unreadable>() {
                            let _ = std::fs::remove_file(&self.to);
                            UNREADABLE
                        } else {
                            NOT_ADDED
                        };
                        tell_page(&self.app, Received::Failed { name: Some(self.job.name.clone()), why });
                    }
                }
            });
            // A test's app waits for it before it ends.
            #[cfg(test)]
            crate::testkit::started(&app, adding);
            #[cfg(not(test))]
            drop((app, adding));
        }
    }

    impl Drop for Sink {
        /// Never finished (dropped unread): what was written goes.
        fn drop(&mut self) {
            if !self.ended {
                // (Closed before it goes: Windows keeps an open one.)
                drop(self.file.take());
                let _ = std::fs::remove_file(part_of(&self.to));
                self.end();
            }
        }
    }
}

#[cfg(test)]
mod tests;
