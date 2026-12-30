//! Linux (GTK 3): what a drag dropped on a widget offers, its paths and the
//! files its source saves for you.
//!
//! Call these on GTK's thread, from your widget's drag handlers: [`saves`]
//! or [`may_save`], and [`items`] (and [`offers`]), in `drag-motion` to
//! decide whether to take the drag, [`paths`] in `drag-data-received` if you
//! ask for text/uri-list yourself, and [`receive`] in `drag-drop`, which asks
//! the source for everything and hands you a [`Received`]; then [`fetch`]
//! with the items you take.
//!
//! Four kinds of offer are read:
//!
//! - text/uri-list: file URIs, the paths.
//! - application/vnd.portal.filetransfer (and its older name
//!   application/vnd.portal.files): a key that the document portal's
//!   FileTransfer.RetrieveFiles turns into the files, as sandboxed (Flatpak)
//!   apps send them. The portal gives files that are on disk (their own
//!   paths to an app outside a sandbox, document-portal paths to one inside),
//!   so they are paths too, nothing to copy.
//! - XdndDirectSave0 (XDS): the source writes the file where the target
//!   names, as archive managers on GTK do (File Roller 3, Engrampa). Its
//!   offer suggests a name; [`receive`] names a file in a fresh folder inside
//!   the stage folder you give, and asks the source to save. Archive
//!   managers take only the folder from it and write each file picked in the
//!   archive under its own name (Engrampa suggests "xds.txt" for any). X11
//!   only: XDS works through a property of the source's X window.
//! - Ark's (KDE): application/x-kde-ark-dndextract-service and -path name a
//!   D-Bus object whose `extractSelectedFilesTo` writes the files picked into
//!   a folder; [`receive`] names a fresh one in the stage.
//!
//! A source that saves may do it before it answers (File Roller 3) or after
//! the drag ends (Engrampa, Ark): [`receive`] waits until the folder holds
//! files and they've stopped changing for a second, with no process still at
//! work there (an extractor writes nothing while it reads past what wasn't
//! picked), then gives each as an item with its own name and size. An XDS
//! source that answers "F" (it can't write there) is asked for
//! application/octet-stream instead, if it has it.
//!
//! An archive manager stopped as it saves (in its own window, or by a full
//! disk) leaves what it had written, and nothing says so to you:
//! [`Received::may_be_cut`] tells such a file where it can be told.
//!
//! XDS is made for an editor that saves its document into a file manager's
//! window, and marks it saved. So refuse in `drag-motion` a file you wouldn't
//! keep ([`may_save`]): its user would lose their work with your copy. And
//! [`receive`] empties the source's property before the drag ends, which
//! tells an editor that follows the protocol that its document isn't saved.
//!
//! Progress and cancel: the portal's files and the paths have nothing to
//! fetch. A source saves in its own process, so that part has no progress
//! and can't be canceled (the source shows its own progress); what [`fetch`]
//! then does, moving each file into a folder or copying it into a sink, has
//! both.
//!
//! The drag is finished (`gtk_drag_finish`) by [`receive`], as soon as the
//! source has answered (the paths read, the save asked, or the drop
//! refused), not when the items are fetched: some sources save only once the
//! drag is finished, and GTK's give a drop up that isn't finished within
//! five minutes.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use gtk::gdk;
use gtk::gio;
use gtk::glib::{self, ToVariant, translate::FromGlibPtrNone};
use gtk::prelude::*;

use crate::folder::{FolderSink, free_path};
use crate::{Destination, Error, Fetch, Item, Job, Offer, Shared, To, safe_file_name};

/// File URIs, the paths.
pub const URI_LIST: &str = "text/uri-list";
/// A document portal file transfer's key.
pub const PORTAL: &str = "application/vnd.portal.filetransfer";
/// The file transfer's first name, which GTK still offers beside it.
pub const PORTAL_FILES: &str = "application/vnd.portal.files";
/// XDS: the source writes the file where the target names.
pub const DIRECT_SAVE: &str = "XdndDirectSave0";
/// Ark's: the D-Bus name of the source that extracts the files.
pub const ARK_SERVICE: &str = "application/x-kde-ark-dndextract-service";
/// Ark's: the D-Bus object that extracts them.
pub const ARK_PATH: &str = "application/x-kde-ark-dndextract-path";

/// What an XDS source falls back to giving when it can't write ("F").
const OCTET_STREAM: &str = "application/octet-stream";
/// What the archive managers that save by XDS offer beside it, for drags
/// between their own windows: File Roller, Engrampa.
const ARCHIVE_MANAGERS: [&str; 2] = ["XdndFileRoller0", "XdndEngrampa0"];
/// The XDS property's type, as the protocol names it.
const TEXT_PLAIN: &str = "text/plain";
/// How much of a file is copied at a time.
const CHUNK: usize = 1 << 20;
/// How long the portal, or Ark, is given to answer.
const DBUS_TIMEOUT_MS: i32 = 30_000;
/// How often a folder being saved into is looked at.
const LOOK_EVERY: std::time::Duration = std::time::Duration::from_millis(250);
/// How long what's saved must stay as it is to be taken as whole.
const QUIET: std::time::Duration = std::time::Duration::from_secs(1);
/// The same where the source never said it saved, GTK having stopped waiting
/// for its answer: it may be between two files, and shows nowhere that it is.
const QUIET_UNSAID: std::time::Duration = std::time::Duration::from_secs(10);
/// How long a source that said it saves is given to start, unless it's seen
/// at work.
const SAVE_LIMIT: std::time::Duration = std::time::Duration::from_secs(120);
/// No answer sooner than this is the source's refusal; later, it's GTK, which
/// waits 30 s for one.
const REFUSAL: std::time::Duration = std::time::Duration::from_secs(25);

/// The targets drag `context` offers, by name: for a trace of what a source
/// sends.
pub fn formats(context: &gdk::DragContext) -> Vec<String> {
    context.list_targets().iter().map(|t| t.name().to_string()).collect()
}

/// Whether drag `context` offers target `name` (one of the consts here, or
/// any other).
pub fn offers(context: &gdk::DragContext, name: &str) -> bool {
    context.list_targets().iter().any(|t| t.name() == name)
}

/// The paths in `data`, as `drag-data-received` gave it: text/uri-list's
/// file URIs, or the files of a portal transfer key (asked of the portal
/// while you wait, as GTK's own `gtk_selection_data_get_uris` does). None
/// when `data` is neither, or empty (the source gave nothing).
pub fn paths(data: &gtk::SelectionData) -> Option<Vec<PathBuf>> {
    if data.length() < 0 {
        return None;
    }
    let kind = [data.target().name(), data.data_type().name()];
    if kind.iter().any(|k| k == URI_LIST) {
        return Some(data.uris().iter().filter_map(|u| file_path(u)).collect());
    }
    if kind.iter().any(|k| k == PORTAL || k == PORTAL_FILES) {
        let key = String::from_utf8_lossy(&data.data()).trim_end_matches('\0').to_string();
        let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
        let answer = bus.call_sync(
            Some("org.freedesktop.portal.Documents"),
            "/org/freedesktop/portal/documents",
            "org.freedesktop.portal.FileTransfer",
            "RetrieveFiles",
            Some(&retrieve_args(&key)),
            glib::VariantTy::new("(as)").ok(),
            gio::DBusCallFlags::NONE,
            DBUS_TIMEOUT_MS,
            gio::Cancellable::NONE,
        );
        return answer.ok().and_then(|a| a.get::<(Vec<String>,)>()).map(|(files,)| files_of(files));
    }
    None
}

/// Whether drag `context`'s source would save files for you at the drop
/// (XDS on X11, or Ark's): files with no path yet, to be had through
/// [`receive`].
pub fn saves(context: &gdk::DragContext) -> bool {
    direct_save_name(context).is_some() || ark_offers(context)
}

/// Whether drag `context`'s source would save files for you ([`saves`]) that
/// you may take, `takes` saying so by name. Refuse the drag in `drag-motion`
/// if not: an editor that offers its document (GIMP an image, suggesting
/// "Untitled.xcf") marks it saved once it has written it where you say, and
/// closes it unasked, though your copy is all there is. An archive manager's
/// drag always may: the name it suggests is nothing's ("xds.txt") or only the
/// first file's.
pub fn may_save(context: &gdk::DragContext, takes: impl Fn(&str) -> bool) -> bool {
    ark_offers(context) || direct_save_name(context).is_some_and(|name| worth_asking(&formats(context), &name, takes))
}

/// Whether an XDS source that offers `formats` and suggests `name` may save a
/// file you take (`takes`, by name).
fn worth_asking(formats: &[String], name: &str, takes: impl Fn(&str) -> bool) -> bool {
    takes(name) || of_archive_manager(formats)
}

/// Whether an XDS source that offers `formats` is an archive manager.
fn of_archive_manager(formats: &[String]) -> bool {
    formats.iter().any(|f| ARCHIVE_MANAGERS.contains(&f.as_str()))
}

fn ark_offers(context: &gdk::DragContext) -> bool {
    offers(context, ARK_SERVICE) && offers(context, ARK_PATH)
}

/// The virtual files drag `context` offers before it's let go: its XDS offer,
/// named as its source suggests (an archive manager suggests the first file
/// picked, and writes them all). Empty without one, or with no X11 window
/// to read it from (Wayland).
pub fn items(context: &gdk::DragContext) -> Vec<Item> {
    direct_save_name(context).map(|name| vec![Item { name, size: None, index: 0 }]).unwrap_or_default()
}

/// What a drag let go on your widget gave: the paths, or the files its
/// source saved for you (each an [`Item`]), or why it gave nothing. The
/// saved files are in a folder of the stage you named, removed with this
/// (or once [`fetch`] is done with them).
pub struct Received {
    offer: Offer,
    failure: Option<Error>,
    /// The folder the source saved into, and each item's file there.
    stage: Option<(PathBuf, Vec<PathBuf>)>,
    /// Whether its source is an archive manager.
    archive: bool,
}

impl Received {
    /// The paths and the items.
    pub fn offer(&self) -> &Offer {
        &self.offer
    }

    /// Why the source gave nothing, if it was asked and didn't.
    pub fn failure(&self) -> Option<&Error> {
        self.failure.as_ref()
    }

    /// The file `item` was saved as, there till this is fetched or dropped.
    pub fn file(&self, item: &Item) -> Option<&Path> {
        self.stage.as_ref()?.1.get(item.index).map(PathBuf::as_path)
    }

    /// Whether `item` looks cut short: an archive manager's, stopped before
    /// it was whole. It's no more than a sign: `item` is fetched like any.
    pub fn may_be_cut(&self, item: &Item) -> bool {
        self.archive && self.file(item).is_some_and(|file| cut_short(file).unwrap_or(false))
    }

    /// These are an archive manager's files, or not.
    fn with_archive(mut self, archive: bool) -> Self {
        self.archive = archive;
        self
    }

    /// None at all is a failure.
    fn paths(paths: Vec<PathBuf>) -> Self {
        let failure = paths.is_empty().then(|| Error::Source("it gave no files".into()));
        Received { offer: Offer { paths, items: vec![] }, failure, stage: None, archive: false }
    }

    fn failed(why: Error) -> Self {
        Received { offer: Offer::default(), failure: Some(why), stage: None, archive: false }
    }
}

impl Drop for Received {
    fn drop(&mut self) {
        if let Some((dir, _)) = self.stage.take() {
            remove_saved(&dir);
        }
    }
}

/// Asks the source of drag `context`, let go on your widget at `time` (your
/// `drag-drop` handler's arguments; return true from it), for what it has:
/// its paths (text/uri-list, else a portal file transfer), else to save its
/// file into a new folder inside `stage` (XDS; the folder is made, and
/// `stage` with it). `done` hears it on this thread once the source has
/// answered, after the drag is finished. Call it only with a drag GTK has
/// brought to a widget of yours.
pub fn receive(
    context: &gdk::DragContext,
    time: u32,
    stage: impl Into<PathBuf>,
    done: impl FnOnce(Received) + 'static,
) {
    let finish = {
        let context = context.clone();
        move |ok: bool| context.drag_finish(ok, false, time)
    };
    if offers(context, URI_LIST) {
        return ask(context, URI_LIST, time, move |data| {
            let paths = data.and_then(paths).unwrap_or_default();
            finish(!paths.is_empty());
            done(Received::paths(paths))
        });
    }
    if let Some(portal) = [PORTAL, PORTAL_FILES].into_iter().find(|t| offers(context, t)) {
        return ask(context, portal, time, move |data| {
            let key = data.map(|d| String::from_utf8_lossy(&d.data()).trim_end_matches('\0').to_string());
            let Some(key) = key.filter(|k| !k.is_empty()) else {
                finish(false);
                return done(Received::failed(Error::Source("it gave no file transfer".into())));
            };
            retrieve(&key, move |files| {
                finish(files.as_ref().is_ok_and(|files| !files.is_empty()));
                done(match files {
                    Ok(paths) => Received::paths(paths),
                    Err(why) => Received::failed(Error::Source(why)),
                })
            })
        });
    }
    let stage = stage.into();
    // (A source is told where to save as an address, which a relative path has none of.)
    let stage = std::path::absolute(&stage).unwrap_or(stage);
    if direct_save_name(context).is_some() {
        let archive = of_archive_manager(&formats(context));
        return direct_save(context, time, stage, finish, move |received| done(received.with_archive(archive)));
    }
    if ark_offers(context) {
        return ark(context, time, stage, finish, move |received| done(received.with_archive(true)));
    }
    finish(false);
    done(Received::failed(Error::Source("it offers no files".into())))
}

/// Fetches `requests`, items of `received` and where each goes, on a thread
/// of its own: into a folder, each file is moved (copied if the folder is on
/// another disk); into a sink, copied. Keep the [`Fetch`] until it finishes:
/// dropped, it cancels. Every item ends exactly once; the stage goes once
/// all have.
pub fn fetch(mut received: Received, requests: Vec<(Item, Destination)>) -> Fetch {
    let (dir, files) = received.stage.take().unwrap_or_default();
    // Folder destinations are moved, not written: kept aside, their jobs'
    // sinks hear nothing.
    let mut folders: HashMap<usize, (PathBuf, Done)> = HashMap::new();
    let requests = requests
        .into_iter()
        .enumerate()
        .map(|(n, (item, to))| match to.0 {
            To::Folder { dir, done } => {
                folders.insert(n, (dir, done));
                (item, Destination::sink(Unused))
            }
            To::Sink(sink) => (item, Destination(To::Sink(sink))),
        })
        .collect();
    let (shared, jobs) = Shared::new(requests);
    let on_thread = shared.clone();
    let work = move |jobs: Vec<Job>| {
        let mut folders = folders;
        for job in jobs {
            let file = files
                .get(job.item.index)
                .filter(|f| f.file_name().is_some_and(|n| n.to_string_lossy() == job.item.name));
            let folder = folders.remove(&job.slot);
            fetch_one(&on_thread, job, file, folder);
        }
        if !dir.as_os_str().is_empty() {
            remove_saved(&dir);
        }
    };
    // (Taken back, and done here, if the thread can't start.)
    let queued = Arc::new(Mutex::new(Some((jobs, work))));
    let for_thread = queued.clone();
    let spawned = std::thread::Builder::new().name("dragndrop-fetch".into()).spawn(move || {
        if let Some((jobs, work)) = for_thread.lock().unwrap().take() {
            work(jobs)
        }
    });
    if spawned.is_err() {
        if let Some((jobs, work)) = queued.lock().unwrap().take() {
            work(jobs);
            return shared.handle(false);
        }
    }
    shared.handle(true)
}

type Done = Box<dyn FnOnce(Result<PathBuf, Error>) + Send>;

/// Fetches `job` from staged `file`: moved into `folder` if it goes to one,
/// else copied into its sink; ended either way.
fn fetch_one(shared: &Shared, mut job: Job, file: Option<&PathBuf>, folder: Option<(PathBuf, Done)>) {
    let Some(file) = file else {
        if let Some((_, done)) = folder {
            done(Err(Error::Source("not one of this drop's files".into())));
        }
        return shared.end(job, Err(Error::Source("not one of this drop's files".into())));
    };
    if shared.canceled() {
        if let Some((_, done)) = folder {
            done(Err(Error::Canceled));
        }
        return shared.end(job, Err(Error::Canceled));
    }
    if let Some((dir, done)) = folder {
        match move_into(&dir, &job.item.name, file) {
            Ok((to, len)) => {
                shared.items[job.slot].got.store(len, Ordering::Relaxed);
                done(Ok(to));
                return shared.end(job, Ok(len));
            }
            // Another disk: written as any folder's item is.
            Err(_) => job.sink = Box::new(FolderSink::new(dir, &job.item.name, done)),
        }
    }
    let copied = copy(shared, &mut job, file);
    shared.end(job, copied)
}

/// Moves `file` into folder `dir` under `name` made safe and numbered if
/// taken: its path there and length. Fails, leaving it, across disks.
fn move_into(dir: &Path, name: &str, file: &Path) -> io::Result<(PathBuf, u64)> {
    std::fs::create_dir_all(dir)?;
    let len = std::fs::metadata(file)?.len();
    loop {
        let to = free_path(dir, &safe_file_name(name));
        // A link never replaces a file that came since, as a rename would.
        match std::fs::hard_link(file, &to) {
            Ok(()) => {
                let _ = std::fs::remove_file(file);
                return Ok((to, len));
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

/// Copies `file` into `job`'s sink: how many bytes.
fn copy(shared: &Shared, job: &mut Job, file: &Path) -> Result<u64, Error> {
    let mut from = File::open(file).map_err(|e| Error::Source(format!("what it saved can't be read: {e}")))?;
    let mut buf = vec![0u8; CHUNK];
    let mut total = 0;
    loop {
        let got = from.read(&mut buf).map_err(|e| Error::Source(format!("what it saved can't be read: {e}")))?;
        if got == 0 {
            return Ok(total);
        }
        shared.write(job, &buf[..got])?;
        total += got as u64;
    }
}

/// The sink of an item moved, not written.
struct Unused;

impl crate::Sink for Unused {
    fn write(&mut self, _: &[u8]) -> io::Result<()> {
        Ok(())
    }
    fn finish(self: Box<Self>, _: Result<u64, Error>) {}
}

/// Asks drag `context`'s source for `target`, through a widget of the
/// crate's own (one with no drop site, so GTK hands it any target): `then`
/// hears the data, or None if the source gave none (GTK gives up on a
/// source silent for 30 s).
fn ask(context: &gdk::DragContext, target: &str, time: u32, then: impl FnOnce(Option<&gtk::SelectionData>) + 'static) {
    let asker = gtk::Invisible::new();
    let then = RefCell::new(Some(then));
    asker.connect_drag_data_received(move |asker, _, _, _, data, _, _| {
        let Some(then) = then.take() else { return };
        then(Some(data).filter(|d| d.length() >= 0));
        // Gone once GTK is done with it (it's a toplevel GTK keeps).
        let asker = asker.clone();
        glib::idle_add_local_once(move || {
            // SAFETY: the crate's own widget, nothing else holds it.
            unsafe { asker.destroy() };
        });
    });
    asker.drag_get_data(context, &gdk::Atom::intern(target), time);
}

/// Asks the document portal for the files of transfer `key`; `then` hears
/// their paths on this thread.
fn retrieve(key: &str, then: impl FnOnce(Result<Vec<PathBuf>, String>) + 'static) {
    let bus = match gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        Ok(bus) => bus,
        Err(e) => return then(Err(format!("no session bus to reach the portal: {e}"))),
    };
    bus.call(
        Some("org.freedesktop.portal.Documents"),
        "/org/freedesktop/portal/documents",
        "org.freedesktop.portal.FileTransfer",
        "RetrieveFiles",
        Some(&retrieve_args(key)),
        glib::VariantTy::new("(as)").ok(),
        gio::DBusCallFlags::NONE,
        DBUS_TIMEOUT_MS,
        gio::Cancellable::NONE,
        move |answer| {
            then(match answer {
                Ok(a) => a.get::<(Vec<String>,)>().map(|(f,)| files_of(f)).ok_or_else(|| "the portal's answer".into()),
                Err(e) => Err(format!("the portal didn't give its files: {e}")),
            })
        },
    );
}

/// RetrieveFiles' arguments: the key, no options.
fn retrieve_args(key: &str) -> glib::Variant {
    // (The options as a dictionary, not a variant holding one.)
    glib::Variant::tuple_from_iter([key.to_variant(), glib::VariantDict::new(None).end()])
}

/// The portal's answer as paths.
fn files_of(files: Vec<String>) -> Vec<PathBuf> {
    files.into_iter().filter(|f| !f.is_empty()).map(PathBuf::from).collect()
}

/// The local path of URI `uri`, if it's a file's.
fn file_path(uri: &str) -> Option<PathBuf> {
    glib::filename_from_uri(uri)
        .ok()
        .filter(|(_, host)| host.as_deref().is_none_or(|h| h == "localhost"))
        .map(|(p, _)| p)
}

/// The window drag `context` comes from (on Wayland none, or a stand-in of
/// GTK's with no properties to read).
fn source_window(context: &gdk::DragContext) -> Option<gdk::Window> {
    // SAFETY: a plain getter; the window may be null, and is taken as such.
    unsafe {
        let w = gdk::ffi::gdk_drag_context_get_source_window(context.as_ptr());
        (!w.is_null()).then(|| gdk::Window::from_glib_none(w))
    }
}

/// The name drag `context`'s XDS offer suggests, if it makes one.
fn direct_save_name(context: &gdk::DragContext) -> Option<String> {
    if !offers(context, DIRECT_SAVE) {
        return None;
    }
    suggested_name(&source_window(context)?)
}

/// The name an XDS source's window `window` suggests; None too if it's gone.
/// The source may end at any moment, and to ask a window that's gone is an X
/// error, at which GDK ends the program unless it's caught.
fn suggested_name(window: &gdk::Window) -> Option<String> {
    let atom = gdk::Atom::intern;
    gdk::error_trap_push();
    let said = gdk::property_get(window, &atom(DIRECT_SAVE), &atom(TEXT_PLAIN), 0, 4096, 0);
    gdk::error_trap_pop_ignored();
    let (_, _, bytes) = said?;
    let name = String::from_utf8_lossy(&bytes).trim_end_matches('\0').to_string();
    // (Some put a whole path there; the name is its last part.)
    let name = name.rsplit('/').next().unwrap_or_default().to_string();
    (!name.is_empty()).then_some(name)
}

/// Tells an XDS source's window `window` where to save: `uri`, or, empty,
/// that nothing is saved. False if it's gone (`suggested_name`).
fn suggest_place(window: &gdk::Window, uri: &str) -> bool {
    let atom = gdk::Atom::intern;
    let uri = gdk::ChangeData::UChars(uri.as_bytes());
    gdk::error_trap_push();
    gdk::property_change(window, &atom(DIRECT_SAVE), &atom(TEXT_PLAIN), 8, gdk::PropMode::Replace, uri);
    gdk::error_trap_pop() == 0
}

/// Asks drag `context`'s XDS source to save into a new folder of `stage`:
/// `finish` ends the drag once it has answered, `done` hears what it saved.
fn direct_save(
    context: &gdk::DragContext,
    time: u32,
    stage: PathBuf,
    finish: impl FnOnce(bool) + 'static,
    done: impl FnOnce(Received) + 'static,
) {
    let named = || {
        let name = direct_save_name(context).ok_or_else(|| Error::Source("it offers no files".into()))?;
        let cant = || Error::Source("it can't be asked to save here".into());
        let window = source_window(context).ok_or_else(cant)?;
        let dir = fresh_folder(&stage).map_err(Error::Write)?;
        let file = dir.join(safe_file_name(&name));
        let uri = glib::filename_to_uri(&file, None).map_err(|e| {
            remove_saved(&dir);
            Error::Write(io::Error::other(e.to_string()))
        })?;
        if !suggest_place(&window, &uri) {
            remove_saved(&dir);
            return Err(cant());
        }
        Ok((window, dir, file))
    };
    let (window, dir, file) = match named() {
        Ok(named) => named,
        Err(why) => {
            finish(false);
            return done(Received::failed(why));
        }
    };
    // Emptied before the drag ends, whatever the answer was: an editor that
    // finds its address there takes its document for saved, and what's saved
    // here is yours, to move or let go of.
    let finish = move |ok: bool| {
        suggest_place(&window, "");
        finish(ok)
    };
    let asked = context.clone();
    let asked_at = std::time::Instant::now();
    ask(context, DIRECT_SAVE, time, move |data| match answer(data) {
        // An archive manager busy with something else gives nothing at once.
        Answer::None if data.is_none() && asked_at.elapsed() < REFUSAL && look(&dir).is_empty() => {
            finish(false);
            done(failed(&dir, "it refused to save it"))
        }
        // Saved, or to be (some save once the drag ends).
        Answer::Saved => {
            finish(true);
            settled(dir, done)
        }
        // Silent, as one still saving when GTK stops waiting is.
        Answer::None => {
            finish(true);
            settled_unsaid(dir, done)
        }
        Answer::Cant if offers(&asked, OCTET_STREAM) => ask(&asked, OCTET_STREAM, time, move |data| {
            let written = data.map(|d| write_new(&file, &d.data()));
            finish(matches!(written, Some(Ok(()))));
            match written {
                Some(Ok(())) => settled(dir, done),
                _ => done(failed(&dir, "it couldn't save it, nor give it")),
            }
        }),
        Answer::Cant => {
            finish(false);
            done(failed(&dir, "it couldn't save it there"))
        }
        Answer::Error => {
            finish(false);
            done(failed(&dir, "it couldn't save it"))
        }
    });
}

/// Asks drag `context`'s Ark source to extract its files into a new folder
/// of `stage`: `finish` ends the drag once it has, `done` hears them.
fn ark(
    context: &gdk::DragContext,
    time: u32,
    stage: PathBuf,
    finish: impl FnOnce(bool) + 'static,
    done: impl FnOnce(Received) + 'static,
) {
    let text = |data: Option<&gtk::SelectionData>| {
        data.map(|d| String::from_utf8_lossy(&d.data()).trim_end_matches('\0').to_string()).filter(|t| !t.is_empty())
    };
    let asked = context.clone();
    ask(context, ARK_SERVICE, time, move |data| {
        // (Asked at a name or a path that isn't one, GIO never calls back.)
        let service = text(data).filter(|name| gio::dbus_is_name(name));
        ask(&asked, ARK_PATH, time, move |data| {
            let object = text(data).filter(|path| glib::Variant::is_object_path(path));
            let (Some(service), Some(object)) = (service, object) else {
                finish(false);
                return done(Received::failed(Error::Source("it didn't say where to ask".into())));
            };
            let dir = match fresh_folder(&stage) {
                Ok(dir) => dir,
                Err(e) => {
                    finish(false);
                    return done(Received::failed(Error::Write(e)));
                }
            };
            let bus = match gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
                Ok(bus) => bus,
                Err(e) => {
                    finish(false);
                    return done(failed(&dir, &format!("no session bus to reach it: {e}")));
                }
            };
            let to = dir.to_string_lossy().into_owned();
            bus.call(
                Some(&service),
                &object,
                "org.kde.ark.DndExtract",
                "extractSelectedFilesTo",
                Some(&(to,).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                DBUS_TIMEOUT_MS,
                gio::Cancellable::NONE,
                move |answer| {
                    finish(answer.is_ok());
                    match answer {
                        Ok(_) => settled(dir, done),
                        Err(e) => done(failed(&dir, &format!("it didn't extract them: {e}"))),
                    }
                },
            );
        })
    });
}

/// Nothing received, `dir` gone, for `why`.
fn failed(dir: &Path, why: &str) -> Received {
    remove_saved(dir);
    Received::failed(Error::Source(why.into()))
}

/// Removes `dir`, a folder of the stage a source saved into, with what's in
/// it: [`Received`] and [`fetch`] do, but not one a crash left. A folder in
/// it that came out of its archive read-only keeps its files until it's made
/// writable.
pub fn remove_saved(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if std::fs::remove_dir_all(dir).is_ok() {
        return;
    }
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(d) = dirs.pop() {
        let _ = std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700));
        let entries = std::fs::read_dir(&d).into_iter().flatten().flatten();
        dirs.extend(entries.filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()));
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Writes `bytes` to a new file at `path`, in place of what its source put
/// there: a link isn't followed to a file of the user's.
fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => File::create_new(path)?.write_all(bytes),
    }
}

/// Whether `file`, saved by an archive manager, looks cut short. One that's
/// whole has the archive's date, given to it last: still dated by its last
/// write, it was stopped there. (7z, told to stop, dates what it leaves too,
/// and isn't found out.) Ark, stopped, dates it and makes it as long as the
/// whole, with nothing in the rest.
fn cut_short(file: &Path) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    const SECOND: i128 = 1_000_000_000;
    const END: u64 = 4096;
    let mut file = File::open(file)?;
    let meta = file.metadata()?;
    let nanos = |s: i64, rest: i64| i128::from(s) * SECOND + i128::from(rest);
    // (Its change time is when it was dated, or else its last write's too.)
    let since = nanos(meta.ctime(), meta.ctime_nsec()) - nanos(meta.mtime(), meta.mtime_nsec());
    if since.abs() < SECOND {
        return Ok(true);
    }
    file.seek(io::SeekFrom::Start(meta.len().saturating_sub(END)))?;
    let mut end = vec![];
    file.take(END).read_to_end(&mut end)?;
    Ok(!end.is_empty() && end.iter().all(|&b| b == 0))
}

/// Waits, on this thread's main loop, for what a source that said it saves
/// into `dir` to be whole: files there that have stayed as they are for
/// [`QUIET`], and no process still at work there. `done` then hears them as
/// items, or that none came within [`SAVE_LIMIT`].
fn settled(dir: PathBuf, done: impl FnOnce(Received) + 'static) {
    settled_as(dir, true, done)
}

/// `settled`, for a source that never said it saved: what's there already
/// may not be all, and must stay as it is for [`QUIET_UNSAID`].
fn settled_unsaid(dir: PathBuf, done: impl FnOnce(Received) + 'static) {
    settled_as(dir, false, done)
}

fn settled_as(dir: PathBuf, said: bool, done: impl FnOnce(Received) + 'static) {
    let quiet = if said { QUIET } else { QUIET_UNSAID };
    let started = std::time::Instant::now();
    let mut seen = look(&dir);
    let mut since = started;
    let mut worker = None;
    let mut done = Some(done);
    let mut check = move || {
        let now = look(&dir);
        if now != seen {
            (seen, since) = (now, std::time::Instant::now());
            return glib::ControlFlow::Continue;
        }
        let waited = match seen.is_empty() {
            true => started.elapsed() >= SAVE_LIMIT,
            false => (said && since == started) || since.elapsed() >= quiet,
        };
        if !waited || at_work(&dir, &mut worker) {
            return glib::ControlFlow::Continue;
        }
        let Some(done) = done.take() else { return glib::ControlFlow::Break };
        done(match seen.is_empty() {
            false => staged(dir.clone()),
            true => failed(&dir, "it said it would save them, and nothing came"),
        });
        glib::ControlFlow::Break
    };
    // Saved before it answered: taken at once.
    if check() == glib::ControlFlow::Break {
        return;
    }
    glib::timeout_add_local(LOOK_EVERY, check);
}

/// What's in `dir` now: each file, its length and when it last changed.
fn look(dir: &Path) -> Vec<(PathBuf, u64, Option<std::time::SystemTime>)> {
    staged_files(dir)
        .into_iter()
        .map(|f| {
            let meta = std::fs::metadata(&f).ok();
            let (len, modified) = meta.map(|m| (m.len(), m.modified().ok())).unwrap_or_default();
            (f, len, modified)
        })
        .collect()
}

/// Whether a process of this user's is still at work in `dir`. `worker` is
/// the one found last (its folder in /proc), looked at before all the others.
/// Processes it can't see (another sandbox's) aren't asked.
fn at_work(dir: &Path, worker: &mut Option<PathBuf>) -> bool {
    // As the kernel spells it: a folder on the way may be a link.
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    if worker.as_deref().is_some_and(|process| works_in(process, &dir)) {
        return true;
    }
    let entries = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    *worker = entries
        .filter(|p| p.file_name().to_str().is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit())))
        .map(|p| p.path())
        .find(|process| works_in(process, &dir));
    worker.is_some()
}

/// Whether process `process` (its folder in /proc) is at work in `dir`: it's
/// in that folder (as Ark and tar are while they extract), or was started
/// with its name (7z, unzip and unrar are told where to extract), or holds a
/// file there open.
fn works_in(process: &Path, dir: &Path) -> bool {
    let leads_there = |link: PathBuf| std::fs::read_link(link).is_ok_and(|to| to.starts_with(dir));
    leads_there(process.join("cwd"))
        || std::fs::read(process.join("cmdline")).is_ok_and(|command| tells_of(&command, dir))
        || std::fs::read_dir(process.join("fd")).is_ok_and(|fds| fds.flatten().any(|fd| leads_there(fd.path())))
}

/// Whether `command`, a process's command line, has the name of `dir` in it
/// (`fresh_folder`'s, which nothing else is called), and not just the start
/// of a longer one.
fn tells_of(command: &[u8], dir: &Path) -> bool {
    let Some(name) = dir.file_name().map(|n| n.as_encoded_bytes()) else { return false };
    let ended = |at: usize| command.get(at + name.len()).is_none_or(|b| !b.is_ascii_digit());
    command.windows(name.len()).enumerate().any(|(at, part)| part == name && ended(at))
}

/// The files saved into `dir`, as a drop's items.
fn staged(dir: PathBuf) -> Received {
    let files = staged_files(&dir);
    let items = files
        .iter()
        .enumerate()
        .map(|(index, f)| Item {
            name: f.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            size: std::fs::metadata(f).ok().map(|m| m.len()),
            index,
        })
        .collect();
    Received { offer: Offer { paths: vec![], items }, failure: None, stage: Some((dir, files)), archive: false }
}

/// An XDS source's answer.
#[derive(Debug, PartialEq)]
enum Answer {
    /// "S": saved where named.
    Saved,
    /// "F": it can't write there; the target may ask for the bytes.
    Cant,
    /// "E": it failed.
    Error,
    /// No answer (its refusal, or GTK stopped waiting for one), or one the
    /// protocol doesn't have.
    None,
}

fn answer(data: Option<&gtk::SelectionData>) -> Answer {
    match data.filter(|d| d.format() == 8 && d.length() == 1).map(|d| d.data()) {
        Some(bytes) => answer_of(&bytes),
        None => Answer::None,
    }
}

fn answer_of(bytes: &[u8]) -> Answer {
    match bytes {
        b"S" => Answer::Saved,
        b"F" => Answer::Cant,
        b"E" => Answer::Error,
        _ => Answer::None,
    }
}

/// A new empty folder inside `stage` (made if needed), named for this
/// process and a count.
fn fresh_folder(stage: &Path) -> io::Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    std::fs::create_dir_all(stage)?;
    loop {
        let dir = stage.join(format!(".dragndrop-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

/// The regular files under `dir`, at any depth, in name order (links not
/// followed).
fn staged_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = vec![];
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(d) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else { continue };
        for entry in entries.flatten() {
            match entry.file_type() {
                Ok(t) if t.is_dir() => dirs.push(entry.path()),
                Ok(t) if t.is_file() => found.push(entry.path()),
                _ => {}
            }
        }
    }
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{Kept, fresh, names};
    use crate::{Progress, Sink};
    use std::sync::mpsc;

    /// A drop whose source saved `files` (name, bytes) into a fresh folder of `stage`.
    fn saved(stage: &Path, files: &[(&str, &[u8])]) -> Received {
        let dir = fresh_folder(stage).unwrap();
        for (name, bytes) in files {
            let at = dir.join(name);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, bytes).unwrap();
        }
        staged(dir)
    }

    /// Waits until `fetch` has ended every item.
    fn wait(fetch: &Fetch) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !fetch.is_finished() {
            assert!(std::time::Instant::now() < until, "the fetch never ended");
            std::thread::yield_now();
        }
    }

    /// Waits until `path` is gone (the stage goes just after the last item ends).
    fn wait_gone(path: &Path) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while path.exists() {
            assert!(std::time::Instant::now() < until, "{path:?} is still there");
            std::thread::yield_now();
        }
    }

    /// The timer that keeps a test's main loop waking, removed when the test is done with it.
    struct Wake(Option<glib::SourceId>);

    impl Drop for Wake {
        fn drop(&mut self) {
            if let Some(id) = self.0.take() {
                id.remove();
            }
        }
    }

    /// Runs `body` with GLib's default main context held by this thread, as `settled` (which puts
    /// a timer on it) is used inside GTK's loop; one test at a time, as the context is held. A timer
    /// of its own keeps the loop waking, so that one with nothing to wait for fails at `spin`'s
    /// deadline rather than hanging.
    fn on_main_loop<R>(body: impl FnOnce(&glib::MainContext) -> R) -> R {
        static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let context = glib::MainContext::default();
        let _held = context.acquire().expect("the default main context is free");
        let _wake =
            Wake(Some(glib::timeout_add_local(std::time::Duration::from_millis(50), || glib::ControlFlow::Continue)));
        body(&context)
    }

    /// Iterates `context` until `done`: the timers get their turns, nothing is slept on.
    fn spin(context: &glib::MainContext, done: impl Fn() -> bool) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !done() {
            assert!(std::time::Instant::now() < until, "the main loop never got there");
            context.iteration(true);
        }
    }

    /// Iterates `context` for `long`, whatever comes.
    fn turn_for(context: &glib::MainContext, long: std::time::Duration) {
        let until = std::time::Instant::now() + long;
        while std::time::Instant::now() < until {
            context.iteration(true);
        }
    }

    /// The names `settled` hears of the files that shell `script` saves into a fresh folder of
    /// `stage`: run in that folder, or, not `inside`, told it as $1.
    fn saved_by(stage: &Path, script: &str, inside: bool) -> Vec<String> {
        let dir = fresh_folder(stage).unwrap();
        let mut shell = std::process::Command::new("sh");
        shell.args(["-c", script]);
        match inside {
            true => shell.current_dir(&dir),
            false => shell.arg("sh").arg(&dir),
        };
        let mut shell = shell.spawn().unwrap();
        let got = Arc::new(Mutex::new(None));
        let received: Received = on_main_loop(|context| {
            let hear = got.clone();
            settled(dir, move |received| *hear.lock().unwrap() = Some(received));
            spin(context, || got.lock().unwrap().is_some());
            got.lock().unwrap().take().unwrap()
        });
        shell.wait().unwrap();
        received.offer().items.iter().map(|i| i.name().to_string()).collect()
    }

    /// Module doc: "An XDS source that answers "F" (it can't write there) is asked for
    /// application/octet-stream instead". `Answer`: "S": saved where named, "F", "E", and "No
    /// answer, or one the protocol doesn't have".
    #[test]
    fn the_xds_answers_are_the_protocols() {
        assert_eq!(answer_of(b"S"), Answer::Saved);
        assert_eq!(answer_of(b"F"), Answer::Cant);
        assert_eq!(answer_of(b"E"), Answer::Error);
    }

    /// `Answer::None`: "No answer, or one the protocol doesn't have".
    #[test]
    fn an_xds_answer_the_protocol_doesnt_have_is_none() {
        for bytes in [&b"s"[..], b"", b"SS", b"X"] {
            assert_eq!(answer_of(bytes), Answer::None, "{bytes:?}");
        }
    }

    /// Module doc: "text/uri-list: file URIs, the paths." `file_path`: "The local path of URI `uri`,
    /// if it's a file's": an escaped one is unescaped.
    #[test]
    fn a_file_uri_is_its_path_unescaped() {
        assert_eq!(file_path("file:///a%20b/c.mp4"), Some(PathBuf::from("/a b/c.mp4")));
    }

    /// `file_path`: only local files: no host, or "localhost".
    #[test]
    fn a_file_uri_of_another_host_or_a_web_link_is_no_path() {
        assert_eq!(file_path("file://localhost/c.mp4"), Some(PathBuf::from("/c.mp4")));
        assert_eq!(file_path("file://elsewhere/c.mp4"), None);
        assert_eq!(file_path("https://example.com/c.mp4"), None);
        assert_eq!(file_path("not a uri"), None);
    }

    /// Module doc: "application/vnd.portal.filetransfer ... The portal gives files that are on disk
    /// ..., so they are paths too". `files_of`: "The portal's answer as paths", an empty entry
    /// being none.
    #[test]
    fn the_portals_files_are_paths_without_its_empty_entries() {
        let files = ["/run/user/1000/doc/a/a.mp4", "", "/home/me/b.mp4"].map(String::from).to_vec();
        assert_eq!(files_of(files), [PathBuf::from("/run/user/1000/doc/a/a.mp4"), PathBuf::from("/home/me/b.mp4")]);
    }

    /// `retrieve_args`: "RetrieveFiles' arguments: the key, no options": a string and a dictionary,
    /// as the portal's method is typed.
    #[test]
    fn the_portal_is_asked_with_the_key_and_a_dictionary_of_no_options() {
        let args = retrieve_args("a-key");
        assert_eq!(args.type_().as_str(), "(sa{sv})");
        assert_eq!(args.child_value(0).str(), Some("a-key"));
        assert_eq!(args.child_value(1).n_children(), 0);
    }

    /// `may_save`: "Refuse the drag in `drag-motion` if not: an editor that offers its document ...
    /// marks it saved once it has written it": only one named as a file to take is asked for.
    #[test]
    fn an_editors_document_is_asked_for_only_if_it_is_a_file_to_take() {
        let takes = |name: &str| name.ends_with(".mp4");
        let editor = [DIRECT_SAVE, "image/png"].map(String::from);
        assert!(worth_asking(&editor, "Day 3.mp4", takes));
        for name in ["Untitled.xcf", "Untitled", "xds.txt"] {
            assert!(!worth_asking(&editor, name, takes), "{name}");
        }
    }

    /// `may_save`: "An archive manager's drag always may: the name it suggests is nothing's
    /// ("xds.txt") or only the first file's."
    #[test]
    fn an_archive_managers_files_are_asked_for_whatever_name_it_suggests() {
        for own in ["XdndFileRoller0", "XdndEngrampa0"] {
            let offered = [own, DIRECT_SAVE].map(String::from);
            for name in ["xds.txt", "notes.txt", "Season 1"] {
                assert!(worth_asking(&offered, name, |_| false), "{own}: {name}");
            }
        }
    }

    /// `fresh_folder`: "A new empty folder inside `stage` (made if needed)", each one new.
    #[test]
    fn each_fresh_folder_is_a_new_empty_one_in_the_stage_which_is_made() {
        let stage = fresh("linux-fresh").join("not yet");
        let (one, two) = (fresh_folder(&stage).unwrap(), fresh_folder(&stage).unwrap());
        assert_ne!(one, two);
        assert!(one.starts_with(&stage) && two.starts_with(&stage));
        assert!(one.read_dir().unwrap().next().is_none());
        std::fs::remove_dir_all(stage.parent().unwrap()).unwrap();
    }

    /// `fresh_folder`: "A new empty folder": one whose name is already taken is skipped.
    #[test]
    fn a_fresh_folder_never_reuses_a_name_already_in_the_stage() {
        let stage = fresh("linux-fresh-taken");
        let first = fresh_folder(&stage).unwrap();
        let number = |dir: &Path| -> u64 { dir.to_string_lossy().rsplit('-').next().unwrap().parse().unwrap() };
        let at = number(&first);
        let taken: Vec<_> =
            (at + 1..=at + 50).map(|n| stage.join(format!(".dragndrop-{}-{n}", std::process::id()))).collect();
        taken.iter().for_each(|dir| std::fs::create_dir(dir).unwrap());
        // (No test makes fifty more of them.)
        let next = fresh_folder(&stage).unwrap();
        assert!(!taken.contains(&next) && next != first && number(&next) > at + 50, "{next:?}");
        std::fs::remove_dir_all(&stage).unwrap();
    }

    /// `fresh_folder` returns `io::Result`: a stage that can't be written to is an error, which
    /// `receive` tells as the drop's failure.
    #[test]
    fn a_stage_that_cant_be_written_to_gives_no_fresh_folder() {
        use std::os::unix::fs::PermissionsExt;
        let stage = fresh("linux-fresh-readonly");
        std::fs::set_permissions(&stage, std::fs::Permissions::from_mode(0o555)).unwrap();
        let made = fresh_folder(&stage);
        std::fs::set_permissions(&stage, std::fs::Permissions::from_mode(0o755)).unwrap();
        // (A user the permission doesn't bind, root, can make it.)
        if let Ok(dir) = &made {
            assert!(dir.is_dir());
        } else {
            assert_eq!(made.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        }
        std::fs::remove_dir_all(&stage).unwrap();
    }

    /// `staged_files`: "The regular files under `dir`, at any depth, in name order (links not
    /// followed)".
    #[test]
    fn what_a_source_saved_is_found_at_any_depth_in_name_order_and_links_are_not_followed() {
        let dir = fresh("linux-found");
        std::fs::create_dir_all(dir.join("in/deeper")).unwrap();
        std::fs::write(dir.join("b.mp4"), b"b").unwrap();
        std::fs::write(dir.join("in/a.mp4"), b"a").unwrap();
        std::fs::write(dir.join("in/deeper/c.mp4"), b"c").unwrap();
        std::os::unix::fs::symlink(dir.join("b.mp4"), dir.join("link.mp4")).unwrap();
        std::os::unix::fs::symlink(dir.join("in"), dir.join("linked-folder")).unwrap();
        assert_eq!(staged_files(&dir), [dir.join("b.mp4"), dir.join("in/a.mp4"), dir.join("in/deeper/c.mp4")]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Module doc: "then gives each as an item with its own name and size".
    #[test]
    fn each_file_a_source_saved_is_an_item_with_its_own_name_and_size() {
        let stage = fresh("linux-staged");
        let received = saved(&stage, &[("b.mp4", b"bb"), ("in/a.mp4", b"a")]);
        let items: Vec<_> = received.offer().items.iter().map(|i| (i.name().to_string(), i.size())).collect();
        assert_eq!(items, [("b.mp4".to_string(), Some(2)), ("a.mp4".to_string(), Some(1))]);
        assert!(received.offer().paths.is_empty() && received.failure().is_none());
        std::fs::remove_dir_all(&stage).unwrap();
    }

    /// `Received`: "The saved files are in a folder of the stage you named, removed with this", and
    /// `remove_saved`: "A folder in it that came out of its archive read-only" goes too.
    #[test]
    fn a_folder_the_archive_kept_read_only_goes_too() {
        use std::os::unix::fs::PermissionsExt;
        let stage = fresh("linux-read-only");
        let received = saved(&stage, &[("disc/season/a.mp4", b"a")]);
        let dir = received.stage.as_ref().unwrap().0.clone();
        for folder in ["disc/season", "disc"] {
            std::fs::set_permissions(dir.join(folder), std::fs::Permissions::from_mode(0o555)).unwrap();
        }
        drop(received);
        assert_eq!(names(&stage), Vec::<String>::new());
        std::fs::remove_dir_all(&stage).unwrap();
    }

    /// `write_new`: "in place of what its source put there: a link isn't followed to a file of the
    /// user's".
    #[test]
    fn bytes_given_are_never_written_through_a_link() {
        let dir = fresh("linux-octets-link");
        let (theirs, at) = (dir.join("the user's.txt"), dir.join("a.mp4"));
        std::fs::write(&theirs, b"theirs").unwrap();
        std::os::unix::fs::symlink(&theirs, &at).unwrap();
        write_new(&at, b"given").unwrap();
        assert_eq!(std::fs::read(&theirs).unwrap(), b"theirs");
        assert_eq!(std::fs::read(&at).unwrap(), b"given");
        assert!(at.symlink_metadata().unwrap().is_file());
        write_new(&at, b"again").unwrap();
        assert_eq!(std::fs::read(&at).unwrap(), b"again");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `cut_short`: "One that's whole has the archive's date, given to it last"; "Ark, stopped, dates it
    /// and makes it as long as the whole, with nothing in the rest". `Received::may_be_cut` tells it of
    /// an archive manager's files alone: another source gives a file no date.
    #[test]
    fn an_archive_managers_file_with_no_date_of_its_own_or_no_end_may_be_cut() {
        let stage = fresh("linux-cut");
        let received = saved(&stage, &[("no end.mp4", b"half"), ("undated.mp4", b"half"), ("whole.mp4", b"whole")]);
        let items = received.offer().items.clone();
        let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(86_400);
        for at in [0, 2] {
            let file = File::options().write(true).open(received.file(&items[at]).unwrap()).unwrap();
            if at == 0 {
                file.set_len(10_000).unwrap();
            }
            file.set_modified(long_ago).unwrap();
        }
        let told = |received: &Received| items.iter().map(|i| received.may_be_cut(i)).collect::<Vec<_>>();
        assert_eq!(told(&received), [false; 3], "told of a source that's no archive manager");
        assert_eq!(told(&received.with_archive(true)), [true, true, false]);
        std::fs::remove_dir_all(&stage).unwrap();
    }

    /// `Received`: "The saved files are in a folder of the stage you named, removed with this".
    #[test]
    fn a_drop_let_go_of_takes_its_folder_with_it() {
        let stage = fresh("linux-let-go");
        let received = saved(&stage, &[("a.mp4", b"a")]);
        let (dir, _) = received.stage.clone().unwrap();
        assert!(dir.exists());
        drop(received);
        assert!(!dir.exists());
        std::fs::remove_dir_all(&stage).unwrap();
    }

    /// `Received::failure`: "Why the source gave nothing, if it was asked and didn't."; a drop of
    /// paths has none, and no items.
    #[test]
    fn a_drop_of_paths_has_the_paths_and_no_items_or_failure() {
        let received = Received::paths(vec![PathBuf::from("/a.mp4")]);
        assert_eq!(received.offer().paths, [PathBuf::from("/a.mp4")]);
        assert!(received.offer().items.is_empty() && received.failure().is_none());
        let none = Received::paths(vec![]);
        assert!(none.failure().is_some(), "Received::failure: Why the source gave nothing, if it was asked");
        let failed = Received::failed(Error::Source("it offers no files".into()));
        assert!(failed.offer().paths.is_empty() && failed.failure().is_some());
    }

    /// Module doc: "[`receive`] waits until the folder holds files and they've stopped changing for
    /// a second, with no process still at work there". `works_in`: one that "holds a file there open".
    #[test]
    fn a_file_held_open_in_the_folder_is_seen() {
        let dir = fresh("linux-open");
        let file = File::create(dir.join("a.mp4")).unwrap();
        let mut worker = None;
        assert!(at_work(&dir, &mut worker) && worker.is_some());
        drop(file);
        // (Soon: a process another test starts just now has this one's files open till it runs.)
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while at_work(&dir, &mut worker) {
            assert!(std::time::Instant::now() < until, "still {worker:?}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `at_work`: the process found last is "looked at before all the others", and no longer there,
    /// nobody is.
    #[test]
    fn a_process_found_at_work_is_no_longer_once_it_has_ended() {
        let dir = fresh("linux-worker");
        let mut sleeper = std::process::Command::new("sleep").arg("60").current_dir(&dir).spawn().unwrap();
        let mut worker = None;
        assert!(at_work(&dir, &mut worker) && at_work(&dir, &mut worker));
        sleeper.kill().unwrap();
        sleeper.wait().unwrap();
        assert!(!at_work(&dir, &mut worker) && worker.is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `tells_of`: a command line "has the name of `dir` in it (...), and not just the start of a longer
    /// one".
    #[test]
    fn a_command_names_a_folder_by_its_whole_name() {
        let dir = Path::new("/library/.dragndrop-12-1");
        assert!(tells_of(b"7z\0x\0-o/library/.dragndrop-12-1\0--\0v.7z\0", dir));
        assert!(tells_of(b"unrar\0x\0v.rar\0/library/.dragndrop-12-1/", dir));
        assert!(tells_of(b"unzip\0-d\0/library/.dragndrop-12-1", dir));
        for other in [&b"7z\0x\0-o/library/.dragndrop-12-10\0--"[..], b"7z\0x\0-o/library", b""] {
            assert!(!tells_of(other, dir), "{}", String::from_utf8_lossy(other));
        }
    }

    /// Module doc: "an extractor writes nothing while it reads past what wasn't picked": what it has
    /// still to write is waited for, whether it extracts into its own folder or one it was told.
    #[test]
    fn the_files_an_extractor_at_work_has_still_to_write_are_waited_for() {
        let stage = fresh("linux-settled-gap");
        for (script, inside) in [
            ("printf a > a.mp4; sleep 2; printf c > c.mp4", true),
            (r#"printf a > "$1/a.mp4"; sleep 2; printf c > "$1/c.mp4""#, false),
        ] {
            assert_eq!(saved_by(&stage, script, inside), ["a.mp4", "c.mp4"], "{script}");
        }
        std::fs::remove_dir_all(&stage).unwrap();
    }

    /// `at_work`: "a folder on the way may be a link": a file held open in it is waited for.
    #[test]
    fn a_file_still_held_open_in_a_library_reached_through_a_link_is_waited_for() {
        let top = fresh("linux-settled-linked");
        std::fs::create_dir(top.join("disk")).unwrap();
        std::os::unix::fs::symlink(top.join("disk"), top.join("library")).unwrap();
        let dir = fresh_folder(&top.join("library")).unwrap();
        let mut file = File::create(dir.join("a.mp4")).unwrap();
        file.write_all(b"half").unwrap();
        let got = Arc::new(Mutex::new(None));
        let received: Received = on_main_loop(|context| {
            let hear = got.clone();
            settled(dir.clone(), move |received| *hear.lock().unwrap() = Some(received));
            turn_for(context, QUIET + LOOK_EVERY * 2);
            assert!(got.lock().unwrap().is_none(), "taken half written");
            file.write_all(b" and half").unwrap();
            drop(file);
            spin(context, || got.lock().unwrap().is_some());
            got.lock().unwrap().take().unwrap()
        });
        assert_eq!(received.offer().items[0].size(), Some(13));
        drop(received);
        std::fs::remove_dir_all(&top).unwrap();
    }

    /// `settled_unsaid`: "what's there already may not be all, and must stay as it is for
    /// [`QUIET_UNSAID`]".
    #[test]
    fn a_source_that_never_said_it_saved_is_given_longer() {
        let stage = fresh("linux-settled-unsaid");
        let dir = fresh_folder(&stage).unwrap();
        std::fs::write(dir.join("a.mp4"), b"a").unwrap();
        let got = Arc::new(Mutex::new(None));
        let received: Received = on_main_loop(|context| {
            let (hear, began) = (got.clone(), std::time::Instant::now());
            settled_unsaid(dir.clone(), move |received| *hear.lock().unwrap() = Some(received));
            spin(context, || got.lock().unwrap().is_some());
            assert!(began.elapsed() >= QUIET_UNSAID, "taken after {:?}", began.elapsed());
            got.lock().unwrap().take().unwrap()
        });
        assert_eq!(received.offer().items.len(), 1);
        drop(received);
        std::fs::remove_dir_all(&stage).unwrap();
    }

    /// `settled`: "Saved before it answered: taken at once." (Module doc: "A source that saves may do
    /// it before it answers (File Roller 3)".)
    #[test]
    fn files_saved_before_the_source_answered_are_taken_at_once() {
        let stage = fresh("linux-settled-now");
        let dir = fresh_folder(&stage).unwrap();
        std::fs::write(dir.join("a.mp4"), b"abc").unwrap();
        let got = Arc::new(Mutex::new(None));
        let hear = got.clone();
        settled(dir.clone(), move |received| *hear.lock().unwrap() = Some(received));
        let received = got.lock().unwrap().take().expect("heard before settled returned");
        assert_eq!(received.offer().items.iter().map(|i| i.size()).collect::<Vec<_>>(), [Some(3)]);
        drop(received);
        std::fs::remove_dir_all(&stage).unwrap();
    }

    /// Module doc: "(Engrampa, Ark): [`receive`] waits until the folder holds files and they've
    /// stopped changing for a second": files that come after are taken once `QUIET` has passed.
    #[test]
    fn files_saved_after_the_source_answered_are_taken_once_they_have_stopped_changing() {
        let stage = fresh("linux-settled-later");
        let dir = fresh_folder(&stage).unwrap();
        let got = Arc::new(Mutex::new(None));
        let received = on_main_loop(|context| {
            let hear = got.clone();
            settled(dir.clone(), move |received| *hear.lock().unwrap() = Some(received));
            assert!(got.lock().unwrap().is_none(), "nothing has come");
            std::fs::write(dir.join("a.mp4"), b"abc").unwrap();
            let came = std::time::Instant::now();
            spin(context, || got.lock().unwrap().is_some());
            assert!(came.elapsed() >= QUIET, "taken before it had stayed as it was for a second");
            got.lock().unwrap().take().unwrap()
        });
        assert_eq!(received.offer().items.len(), 1);
        drop(received);
        std::fs::remove_dir_all(&stage).unwrap();
    }

    /// Module doc: "with no process still at work there": a file still held open is waited for, at
    /// every look, and taken once let go.
    #[test]
    fn a_file_still_held_open_is_waited_for() {
        let stage = fresh("linux-settled-open");
        let dir = fresh_folder(&stage).unwrap();
        let file = File::create(dir.join("a.mp4")).unwrap();
        let got = Arc::new(Mutex::new(None));
        let received = on_main_loop(|context| {
            let hear = got.clone();
            settled(dir.clone(), move |received| *hear.lock().unwrap() = Some(received));
            assert!(got.lock().unwrap().is_none(), "taken at once, held open");
            turn_for(context, QUIET + LOOK_EVERY * 2);
            assert!(got.lock().unwrap().is_none(), "taken at a look, held open");
            drop(file);
            spin(context, || got.lock().unwrap().is_some());
            got.lock().unwrap().take().unwrap()
        });
        assert_eq!(received.offer().items.len(), 1);
        drop(received);
        std::fs::remove_dir_all(&stage).unwrap();
    }

    /// `fetch`: "into a folder, each file is moved ... Every item ends exactly once": a moved file
    /// is in the folder (numbered if its name is taken) and gone from the stage.
    #[test]
    fn into_a_folder_a_file_is_moved_under_its_name_numbered_if_taken() {
        let stage = fresh("linux-move");
        let into = stage.join("into");
        std::fs::create_dir_all(&into).unwrap();
        std::fs::write(into.join("a.mp4"), b"there already").unwrap();
        let received = saved(&stage, &[("a.mp4", b"aaa")]);
        let (dir, _) = received.stage.clone().unwrap();
        let item = received.offer().items[0].clone();
        let (tell, heard) = mpsc::channel();
        let fetch = super::fetch(received, vec![(item, Destination::folder(&into, move |r| tell.send(r).unwrap()))]);
        assert!(fetch.in_background());
        assert_eq!(heard.recv().unwrap().unwrap(), into.join("a (2).mp4"));
        wait(&fetch);
        assert_eq!(std::fs::read(into.join("a (2).mp4")).unwrap(), b"aaa");
        assert_eq!(std::fs::read(into.join("a.mp4")).unwrap(), b"there already");
        assert_eq!(fetch.progress()[0].got, 3);
        wait_gone(&dir);
        std::fs::remove_dir_all(&stage).unwrap();
    }

    /// `fetch`: "into a sink, copied", with the progress of what's copied.
    #[test]
    fn into_a_sink_a_file_is_copied_in_order_with_its_progress() {
        let stage = fresh("linux-copy");
        let received = saved(&stage, &[("b.mp4", b"bbbb")]);
        let item = received.offer().items[0].clone();
        let kept = Kept::default();
        let fetch = super::fetch(received, vec![(item, Destination::sink(kept.clone()))]);
        wait(&fetch);
        assert_eq!(kept.given(), (b"bbbb".to_vec(), Some(Ok(4))));
        assert_eq!(fetch.progress(), [Progress { got: 4, size: Some(4), ended: true }]);
        std::fs::remove_dir_all(&stage).unwrap();
    }

    /// `fetch`: "the stage goes once all have": what no request took goes with it.
    #[test]
    fn the_stage_with_what_wasnt_taken_is_gone_once_every_item_has_ended() {
        let stage = fresh("linux-stage-gone");
        let received = saved(&stage, &[("a.mp4", b"a"), ("left.txt", b"")]);
        let (dir, _) = received.stage.clone().unwrap();
        let item = received.offer().items[0].clone();
        let fetch = super::fetch(received, vec![(item, Destination::sink(Kept::default()))]);
        wait(&fetch);
        wait_gone(&dir);
        std::fs::remove_dir_all(&stage).unwrap();
    }

    /// `fetch_one`: an item that isn't one of this drop's files (its name not the staged file's) ends
    /// with a source error, its folder's callback told too, and nothing is moved.
    #[test]
    fn an_item_that_isnt_one_of_the_drops_files_ends_with_a_source_error() {
        let stage = fresh("linux-stranger");
        let received = saved(&stage, &[("a.mp4", b"a")]);
        let stranger = crate::testkit::item("other.mp4", None);
        let (tell, heard) = mpsc::channel();
        let into = stage.join("into");
        let fetch =
            super::fetch(received, vec![(stranger, Destination::folder(&into, move |r| tell.send(r).unwrap()))]);
        assert!(matches!(heard.recv().unwrap(), Err(Error::Source(_))));
        wait(&fetch);
        assert!(!into.join("other.mp4").exists());
        std::fs::remove_dir_all(&stage).unwrap();
    }

    /// `Fetch::cancel`: "every item not yet whole ends with `Error::Canceled`": held at its first
    /// bytes, the item being read stops at its next, and the item after it never starts.
    #[test]
    fn a_cancel_stops_the_item_being_copied_and_the_one_after_it() {
        struct Held {
            first: mpsc::Sender<()>,
            go: mpsc::Receiver<()>,
            kept: Kept,
        }
        impl Sink for Held {
            fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
                if self.kept.given().0.is_empty() {
                    self.first.send(()).unwrap();
                    self.go.recv().unwrap();
                }
                self.kept.0.lock().unwrap().0.extend_from_slice(bytes);
                Ok(())
            }
            fn finish(self: Box<Self>, result: Result<u64, Error>) {
                Box::new(self.kept).finish(result)
            }
        }
        let stage = fresh("linux-cancel");
        let big = vec![7u8; CHUNK + 10];
        let received = saved(&stage, &[("a.mp4", &big), ("b.mp4", b"b")]);
        let items = received.offer().items.clone();
        let (first, at_first) = mpsc::channel();
        let (release, go) = mpsc::channel();
        let (a, b) = (Kept::default(), Kept::default());
        let fetch = super::fetch(
            received,
            vec![
                (items[0].clone(), Destination::sink(Held { first, go, kept: a.clone() })),
                (items[1].clone(), Destination::sink(b.clone())),
            ],
        );
        at_first.recv().unwrap();
        fetch.cancel();
        release.send(()).unwrap();
        wait(&fetch);
        assert_eq!(a.given(), (vec![7u8; CHUNK], Some(Err("canceled".into()))), "one chunk given, the next refused");
        assert_eq!(b.given(), (vec![], Some(Err("canceled".into()))));
        std::fs::remove_dir_all(&stage).unwrap();
    }

    /// `fetch`: "into a folder, each file is moved (copied if the folder is on another disk)".
    #[test]
    fn a_file_for_a_folder_on_another_disk_is_copied_in_and_the_stage_goes() {
        let other = std::path::Path::new("/dev/shm");
        let stage = fresh("linux-other-disk");
        let on_other_disk = |a: &Path, b: &Path| {
            use std::os::unix::fs::MetadataExt;
            a.metadata().unwrap().dev() != b.metadata().unwrap().dev()
        };
        assert!(
            other.is_dir() && on_other_disk(other, &stage),
            "this test needs /dev/shm on another disk than the temp folder"
        );
        let into = other.join(format!("dragndrop-target-linux-other-{}", std::process::id()));
        let received = saved(&stage, &[("a.mp4", b"aaa")]);
        let (dir, _) = received.stage.clone().unwrap();
        let item = received.offer().items[0].clone();
        let (tell, heard) = mpsc::channel();
        let fetch = super::fetch(received, vec![(item, Destination::folder(&into, move |r| tell.send(r).unwrap()))]);
        assert_eq!(heard.recv().unwrap().unwrap(), into.join("a.mp4"));
        wait(&fetch);
        assert_eq!(std::fs::read(into.join("a.mp4")).unwrap(), b"aaa");
        assert_eq!(names(&into), ["a.mp4"], "no part file left");
        wait_gone(&dir);
        std::fs::remove_dir_all(&into).unwrap();
        std::fs::remove_dir_all(&stage).unwrap();
    }

    /// A source that ended as its drag was over the window offers no name and
    /// can't be told where to save, and asking doesn't end the program
    /// (`suggested_name`). Alone in its process: an X error uncaught ends it,
    /// and GTK runs on one thread.
    #[test]
    #[ignore = "needs an X display: xvfb-run cargo test -p dragndrop-target -- --ignored"]
    fn a_source_that_is_gone_offers_nothing() {
        use gtk::glib::translate::{FromGlibPtrFull, ToGlibPtr};
        unsafe extern "C" {
            fn gdk_x11_window_get_xid(window: *mut gdk::ffi::GdkWindow) -> std::ffi::c_ulong;
            fn gdk_x11_window_foreign_new_for_display(
                display: *mut gdk::ffi::GdkDisplay,
                xid: std::ffi::c_ulong,
            ) -> *mut gdk::ffi::GdkWindow;
        }
        gdk::set_allowed_backends("x11");
        gtk::init().unwrap();
        let ours = gdk::Display::default().unwrap();
        // Another program's: a connection of its own.
        let theirs = gdk::Display::open(&ours.name()).unwrap();
        let attributes = gdk::WindowAttr { width: 10, height: 10, ..Default::default() };
        let window = gdk::Window::new(Some(&theirs.default_screen().root_window().unwrap()), &attributes);
        assert!(suggest_place(&window, "Day 1.mp4"));
        theirs.sync();
        // SAFETY: both are alive; the window asked for is there.
        let seen = unsafe {
            let xid = gdk_x11_window_get_xid(window.to_glib_none().0);
            gdk::Window::from_glib_full(gdk_x11_window_foreign_new_for_display(ours.to_glib_none().0, xid))
        };
        assert_eq!(suggested_name(&seen).as_deref(), Some("Day 1.mp4"));
        assert!(suggest_place(&seen, "file:///tmp/Day%201.mp4"));
        window.destroy();
        theirs.sync();
        assert_eq!(suggested_name(&seen), None);
        assert!(!suggest_place(&seen, "file:///tmp/Day%201.mp4"));
    }
}
