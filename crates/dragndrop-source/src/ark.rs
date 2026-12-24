//! KDE's way of taking files not made yet (Ark's, which Dolphin takes), for
//! [`crate::linux`]: the drag names a D-Bus object of yours (two more
//! targets: your name on the session bus, the object's path); let go on
//! Dolphin, it asks the object to put the files in its folder
//! (`extractSelectedFilesTo`), its drop done at once, and each file is
//! copied there as it's made, one by one. What a copy cut short has written
//! goes: `parts`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use gtk::{gio, glib};

use crate::linux::TICK;
use crate::{Item, State, trace};
use parts::{PARTS, Parts};

mod parts;

/// The drag's targets for it, by their `info`.
pub(crate) const SERVICE: u32 = 1;
pub(crate) const OBJECT: u32 = 2;
pub(crate) const SERVICE_TARGET: &str = "application/x-kde-ark-dndextract-service";
pub(crate) const OBJECT_TARGET: &str = "application/x-kde-ark-dndextract-path";

const INTERFACE: &str = r#"<node><interface name="org.kde.ark.DndExtract"><method name="extractSelectedFilesTo"><arg type="s" name="path" direction="in"/></method></interface></node>"#;

/// What the copies came to, once they're over: why not, if one failed.
type Then = Box<dyn FnOnce(Option<String>) + Send>;

#[derive(Default)]
struct Copies {
    /// The receiver asked for the files.
    asked: bool,
    /// The copies are over (why not, if they failed), and nobody told yet.
    over: Option<Option<String>>,
    /// What to do once they are (the drag over by then).
    then: Option<Then>,
}

/// One drag's object on the bus, while it's offered.
pub(crate) struct Offer {
    conn: gio::DBusConnection,
    id: Mutex<Option<gio::RegistrationId>>,
    /// Your name on the session bus.
    pub(crate) service: String,
    /// The object's path, this drag's own.
    pub(crate) path: String,
    copies: Arc<Mutex<Copies>>,
}

impl Offer {
    /// Puts the drag's object on the bus: asked, it copies `items` into the
    /// folder named as each is made, one by one, and tells those still being
    /// made that they're waited for. None without a bus.
    pub(crate) fn new(items: Arc<Vec<Box<dyn Item>>>) -> Option<Arc<Offer>> {
        static DRAGS: AtomicU32 = AtomicU32::new(0);
        let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
        let service = conn.unique_name()?.to_string();
        let path = format!("/DndExtract/{}", DRAGS.fetch_add(1, Ordering::Relaxed) + 1);
        let node = gio::DBusNodeInfo::for_xml(INTERFACE).ok()?;
        let interface = node.lookup_interface("org.kde.ark.DndExtract")?;
        let copies = Arc::new(Mutex::new(Copies::default()));
        let asked = copies.clone();
        let id = conn
            .register_object(
                &path,
                &interface,
                move |_, _, _, _, _, params, invocation| {
                    let folder: String = params.child_value(0).get().unwrap_or_default();
                    // Once: a second call would copy them all again.
                    let first = !std::mem::replace(&mut asked.lock().unwrap().asked, true);
                    invocation.return_value(None);
                    if first {
                        trace(&format!("Ark: asked to put them in {folder}"));
                        crate::linux::waited(&items);
                        let (items, copies) = (items.clone(), asked.clone());
                        std::thread::spawn(move || {
                            let result = copy_all(&items, Path::new(&folder));
                            let mut c = copies.lock().unwrap();
                            match c.then.take() {
                                Some(then) => {
                                    drop(c);
                                    then(result.err());
                                }
                                None => c.over = Some(result.err()),
                            }
                        });
                    }
                },
                |_, _, _, _, _| glib::Variant::from(""),
                |_, _, _, _, _, _| false,
            )
            .ok()?;
        Some(Arc::new(Offer { conn, id: Mutex::new(Some(id)), service, path, copies }))
    }

    /// The drag is over: `then` runs once the files went (why not, if they
    /// didn't), if the receiver asked for them, and true; else false, and
    /// the object goes from the bus.
    pub(crate) fn ended(self: &Arc<Self>, then: impl FnOnce(Option<String>) + Send + 'static) -> bool {
        let mut c = self.copies.lock().unwrap();
        if !c.asked {
            drop(c);
            self.withdraw();
            return false;
        }
        let me = self.clone();
        let then = move |failed| {
            me.withdraw();
            then(failed);
        };
        match c.over.take() {
            Some(failed) => {
                drop(c);
                then(failed);
            }
            None => c.then = Some(Box::new(then)),
        }
        true
    }

    /// Takes the object off the bus.
    fn withdraw(&self) {
        if let Some(id) = self.id.lock().unwrap().take() {
            let _ = self.conn.unregister_object(id);
        }
    }
}

/// `linux::keep_copies_in`.
pub(crate) fn keep_parts_in(list: PathBuf) {
    PARTS.keep_in(list);
}

/// `linux::stop_copies`.
pub(crate) fn stop() {
    PARTS.stop();
}

/// Copies each of `items` into `folder` once it's made, in their order, each
/// written beside and renamed, under its own name ([`Item::name`], with the
/// file's ending: `landing_name`; another if one's there); stops at one that
/// can't be.
fn copy_all(items: &[Box<dyn Item>], folder: &Path) -> Result<(), String> {
    let mut done = 0;
    loop {
        for item in items.iter().skip(done) {
            match item.state() {
                State::Ready(path) => {
                    copy_one(&PARTS, &path, &item.name(), folder)
                        .map_err(|e| format!("Couldn't put it in {}: {e}", folder.display()))?;
                    done += 1;
                }
                State::Failed(why) => return Err(why),
                State::Making(_) => break,
            }
        }
        if done == items.len() {
            return Ok(());
        }
        std::thread::sleep(TICK);
    }
}

/// Copies `from` into `folder` as `name`, whole or not at all.
fn copy_one(parts: &Parts, from: &Path, name: &str, folder: &Path) -> std::io::Result<PathBuf> {
    let part = parts.begin(folder)?;
    std::fs::copy(from, &part.path)?;
    let to = part.named(&landing_name(name, from))?;
    trace(&format!("Ark: {} put in the folder", to.display()));
    Ok(to)
}

/// What a copy of `file` goes by, `name` said as the drag began: ending as
/// `file` does, which may have come out in another format than was thought
/// then. The name alone: one with a folder in it doesn't lead out of where
/// the copy goes.
fn landing_name(name: &str, file: &Path) -> String {
    let name = Path::new(name).file_name().map_or_else(|| "file".into(), |name| name.to_string_lossy());
    match (name.rsplit_once('.'), file.extension()) {
        (Some((stem, _)), Some(ext)) => format!("{stem}.{}", ext.to_string_lossy()),
        _ => name.to_string(),
    }
}

#[cfg(test)]
mod tests;
