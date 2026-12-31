//! The empty file a promised file stands in for at the receiver's place
//! while it's made, and the copy that takes its place.
//!
//! The wait can be minutes, and meanwhile the place is the person's: they
//! may save another file of that name there, or something may put a link
//! there. So the placeholder is known by its file (device and inode, kept
//! open so neither is reused), not by its name: only that file is ever
//! removed, and the made file goes to a new name only, never onto or
//! through whatever is there.
//!
//! The end of the program would leave it there for good, an empty file of
//! the clip's name: a quit takes them away ([`Standing::stop`]), and each is
//! listed in a file of yours while it stands ([`Standing::keep_in`]), for
//! the next start to do so after a kill.

use std::ffi::OsStr;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::UNIX_EPOCH;

use crate::{kept, trace};

/// Those of every drag.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) static STANDING: Standing = Standing::new();

/// The placeholders standing.
pub(crate) struct Standing(Mutex<List>);

struct List {
    /// Where the list is kept, once that's said.
    store: Option<PathBuf>,
    /// This run's, each with its file, held open.
    ours: Vec<(Entry, Arc<File>)>,
    /// Those of a run before whose folder is away.
    left: Vec<Entry>,
    /// The program is ending: no other is made.
    over: bool,
}

/// A placeholder's place, and when the file was made (nanoseconds since
/// 1970), which tells it from another once it's let go of. (Not its inode:
/// on exFAT an empty file has none of its own, and each change to it gives
/// it another.)
#[derive(Clone)]
struct Entry {
    to: PathBuf,
    born: u128,
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
impl Standing {
    pub(crate) const fn new() -> Self {
        Standing(Mutex::new(List { store: None, ours: Vec::new(), left: Vec::new(), over: false }))
    }

    fn list(&self) -> MutexGuard<'_, List> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Makes one at `to`, as a new file: one already there is refused
    /// (AlreadyExists).
    pub(crate) fn create(&self, to: &Path) -> io::Result<Placeholder<'_>> {
        let quitting = || io::Error::other("the app is quitting");
        if self.list().over {
            return Err(quitting());
        }
        // (With the list let go: a slow disk mustn't hold the quit.)
        let file = OpenOptions::new().write(true).create_new(true).open(to)?;
        let file = Arc::new(file);
        let entry = Entry { to: to.to_path_buf(), born: file.metadata().map_or(0, |there| born(&there)) };
        let mut list = self.list();
        if list.over {
            drop(list);
            let _ = remove(to, &file);
            return Err(quitting());
        }
        list.ours.push((entry, file.clone()));
        list.save();
        drop(list);
        Ok(Placeholder { of: self, to: to.to_path_buf(), file })
    }

    /// Keeps the list in the file `store` from now, and takes away those it
    /// lists from before: only a file still empty, and the same one (made at
    /// the same moment), as the place may be another's since. One in a folder
    /// that's away (a disk not plugged in) stays listed.
    pub(crate) fn keep_in(&self, store: PathBuf) {
        let listed: Vec<Entry> = kept::read(&store).iter().filter_map(|entry| Entry::read(entry)).collect();
        {
            let mut list = self.list();
            list.store = Some(store);
            list.left.clone_from(&listed);
            list.save();
        }
        // (Looked for with the list let go: a disk may be slow to answer.)
        for Entry { to, born: then } in &listed {
            if fs::symlink_metadata(to).is_ok_and(|m| m.is_file() && m.len() == 0 && born(&m) == *then) {
                trace(&format!("placeholder: {} left from before, taken away", to.display()));
                let _ = fs::remove_file(to);
            }
        }
        let away: Vec<Entry> = listed.into_iter().filter(|e| !e.to.parent().is_some_and(Path::is_dir)).collect();
        let mut list = self.list();
        list.left = away;
        list.save();
    }

    /// The program is ending: those standing go, what's written of a copy
    /// with them, and no other is made.
    pub(crate) fn stop(&self) {
        let standing = {
            let mut list = self.list();
            list.over = true;
            list.ours.clone()
        };
        for (Entry { to, .. }, file) in standing {
            let _ = remove(&to, &file);
        }
    }
}

impl List {
    fn save(&self) {
        let Some(store) = &self.store else { return };
        let ours = self.ours.iter().map(|(entry, _)| entry);
        // (On a disk that doesn't note when, it can't be told later.)
        kept::write(store, ours.chain(&self.left).filter(|entry| entry.born != 0).map(Entry::written));
    }
}

impl Entry {
    /// As the list holds it: when it was made, then the place, a full path.
    fn written(&self) -> Vec<u8> {
        [self.born.to_string().as_bytes(), self.to.as_os_str().as_bytes()].concat()
    }

    fn read(entry: &[u8]) -> Option<Self> {
        let (born, to) = entry.split_at(entry.iter().position(|b| *b == b'/')?);
        let born = std::str::from_utf8(born).ok()?.parse().ok()?;
        Some(Entry { to: PathBuf::from(OsStr::from_bytes(to)), born })
    }
}

/// When `file` was made; 0 where its disk doesn't note that.
fn born(file: &Metadata) -> u128 {
    file.created().ok().and_then(|at| at.duration_since(UNIX_EPOCH).ok()).map_or(0, |at| at.as_nanos())
}

/// `Placeholder::remove`, of the one at `to` that's `file`.
fn remove(to: &Path, file: &File) -> io::Result<()> {
    let there = match fs::symlink_metadata(to) {
        Ok(there) => there,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let ours = file.metadata()?;
    if !there.is_file() || (there.dev(), there.ino()) != (ours.dev(), ours.ino()) {
        return Err(io::Error::new(ErrorKind::AlreadyExists, "a file of that name is already there"));
    }
    fs::remove_file(to)
}

/// The empty file at a promised file's place.
pub(crate) struct Placeholder<'a> {
    of: &'a Standing,
    to: PathBuf,
    /// Held open: while it is, its inode isn't given to another file.
    file: Arc<File>,
}

impl Placeholder<'static> {
    /// `Standing::create`, among those of every drag.
    pub(crate) fn create(to: &Path) -> io::Result<Self> {
        STANDING.create(to)
    }
}

impl Placeholder<'_> {
    /// Takes it away, if it's still what's there: the place left empty for
    /// the made file, or for nothing when it won't come. Anything else there
    /// (a file saved at that name since, a link) is left as it is and
    /// refused with AlreadyExists; nothing there at all is fine.
    pub(crate) fn remove(&self) -> io::Result<()> {
        remove(&self.to, &self.file)
    }
}

impl Drop for Placeholder<'_> {
    /// Settled, the made file there or nothing: it's off the list.
    fn drop(&mut self) {
        let mut list = self.of.list();
        list.ours.retain(|(_, file)| !Arc::ptr_eq(file, &self.file));
        list.save();
    }
}

/// Copies `from` to `to` as a new file, never onto or through one there
/// (AlreadyExists): on APFS a clone, at once; elsewhere written out, and
/// taken away again if that fails partway.
pub(crate) fn copy_new(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    match clone(from, to) {
        Ok(()) => return Ok(()),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => return Err(e),
        // Not APFS, or another volume: written out instead.
        Err(_) => {}
    }
    let mut source = File::open(from)?;
    let copy = Placeholder::create(to)?;
    if let Err(e) = io::copy(&mut source, &mut &*copy.file) {
        let _ = copy.remove();
        return Err(e);
    }
    Ok(())
}

/// APFS's clone of `from` at `to`, which must be a new name: clonefile(2)
/// refuses one taken (EEXIST), a link included, and never follows it.
#[cfg(target_os = "macos")]
fn clone(from: &Path, to: &Path) -> io::Result<()> {
    use std::ffi::{CString, c_char, c_int};
    use std::os::unix::ffi::OsStrExt;
    unsafe extern "C" {
        fn clonefile(src: *const c_char, dst: *const c_char, flags: u32) -> c_int;
    }
    /// CLONE_NOFOLLOW: a link at `from` is cloned as the link.
    const NO_FOLLOW: u32 = 1;
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: two NUL-terminated paths that outlive the call.
    if unsafe { clonefile(from.as_ptr(), to.as_ptr(), NO_FOLLOW) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests;
