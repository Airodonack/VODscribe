//! Copies on their way into a folder someone named ([`crate::ark`]): each is
//! written there as a hidden file of its own, renamed once it's whole, and
//! taken away if it never will be. One cut short by the end of the program
//! can't be taken away by it, and may hold many GB where nobody looks, so
//! each is listed in a file of yours while it's written ([`Parts::keep_in`]),
//! for the next start to take away.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::trace;

/// Those of every drag.
pub(super) static PARTS: Parts = Parts::new();

/// What a part's name begins and ends with; the time and a count between.
const NAME: (&str, &str) = (".dragndrop-", ".part");

/// The parts being written.
pub(super) struct Parts(Mutex<List>);

struct List {
    /// Where the list is kept, once that's said.
    store: Option<PathBuf>,
    parts: Vec<PathBuf>,
    /// The program is ending: no other begins.
    over: bool,
}

impl Parts {
    pub(super) const fn new() -> Self {
        Parts(Mutex::new(List { store: None, parts: Vec::new(), over: false }))
    }

    fn list(&self) -> MutexGuard<'_, List> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// An empty part in `folder`, under a name nothing else has: two drags
    /// may put the same file in one folder at once.
    pub(super) fn begin(&self, folder: &Path) -> io::Result<Part<'_>> {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let path = folder.join(format!("{}{now}-{count}{}", NAME.0, NAME.1));
        {
            let mut list = self.list();
            if list.over {
                return Err(io::Error::other("the app is quitting"));
            }
            // Listed before it's there: killed in between, there's nothing to take away.
            list.parts.push(path.clone());
            list.save();
        }
        if let Err(e) = File::create_new(&path) {
            let mut list = self.list();
            list.parts.retain(|part| *part != path);
            list.save();
            return Err(e);
        }
        Ok(Part { of: self, path })
    }

    /// Keeps the list in the file `store` from now, and takes away the parts
    /// it lists from before. Only files with a part's name, whatever it
    /// lists: it may have come from elsewhere. One in a folder that's away
    /// (a disk not plugged in) stays listed.
    pub(super) fn keep_in(&self, store: PathBuf) {
        let bytes = fs::read(&store).unwrap_or_default();
        let listed = bytes.split(|b| *b == 0).map(|path| PathBuf::from(OsStr::from_bytes(path)));
        let left: Vec<PathBuf> = listed.filter(|path| is_part(path)).collect();
        {
            let mut list = self.list();
            list.store = Some(store);
            list.parts.extend(left.iter().cloned());
        }
        for path in left.iter().filter(|path| fs::symlink_metadata(path).is_ok_and(|m| m.is_file())) {
            trace(&format!("Ark: {} left from before, taken away", path.display()));
            let _ = fs::remove_file(path);
        }
        self.unlist(&left);
    }

    /// The program is ending: no other part begins, and those being written
    /// go, each one's space as soon as the program has ended.
    pub(super) fn stop(&self) {
        let parts = {
            let mut list = self.list();
            list.over = true;
            list.parts.clone()
        };
        for path in parts {
            let _ = fs::remove_file(path);
        }
    }

    /// Takes those of `parts` that are gone off the list.
    fn unlist(&self, parts: &[PathBuf]) {
        // (Looked for with the list let go: a disk may be slow to answer.)
        let gone: Vec<&PathBuf> = parts.iter().filter(|path| is_gone(path)).collect();
        let mut list = self.list();
        list.parts.retain(|path| !gone.contains(&path));
        list.save();
    }
}

impl List {
    /// Writes the list, whole or not at all: each path, then a nul. (Not
    /// flushed to the disk: a copy long enough to matter outlasts that.)
    fn save(&self) {
        let Some(store) = &self.store else { return };
        let mut new = store.clone().into_os_string();
        new.push(".new");
        // One a kill left, or a link (your folder may have come from
        // elsewhere): a new file each time, never written through one.
        let saved = remove(Path::new(&new)).and_then(|()| {
            if self.parts.is_empty() {
                return remove(store);
            }
            let paths: Vec<u8> =
                self.parts.iter().flat_map(|path| [path.as_os_str().as_bytes(), b"\0"].concat()).collect();
            File::create_new(&new)?.write_all(&paths)?;
            fs::rename(&new, store)
        });
        if let Err(e) = saved {
            trace(&format!("Ark: the list of parts couldn't be written: {e}"));
        }
    }
}

/// Deletes the file at `path`; nothing there is no error.
fn remove(path: &Path) -> io::Result<()> {
    fs::remove_file(path).or_else(|e| if e.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
}

/// Whether `path` is named as a part is (`Parts::begin`).
fn is_part(path: &Path) -> bool {
    let name = path.file_name().and_then(OsStr::to_str);
    let numbers = name.and_then(|name| name.strip_prefix(NAME.0)?.strip_suffix(NAME.1));
    path.is_absolute() && numbers.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit() || b == b'-'))
}

/// Whether nothing's at `path` any more, in a folder that is there.
fn is_gone(path: &Path) -> bool {
    let nothing = fs::symlink_metadata(path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound);
    nothing && path.parent().is_some_and(Path::is_dir)
}

/// One being written: let go of before it's `named`, it's taken away.
pub(super) struct Part<'a> {
    of: &'a Parts,
    pub(super) path: PathBuf,
}

impl Part<'_> {
    /// It's whole: it goes by `name` in its folder, or the next free of
    /// "name (2)", "name (3)"… Returns where that is.
    pub(super) fn named(self, name: &str) -> io::Result<PathBuf> {
        /// One at a time: two ending at once would find the same name free.
        static NAMING: Mutex<()> = Mutex::new(());
        let _one = NAMING.lock().unwrap_or_else(|e| e.into_inner());
        let to = unique_path(self.path.parent().unwrap_or(Path::new("/")), name);
        fs::rename(&self.path, &to)?;
        Ok(to)
    }
}

impl Drop for Part<'_> {
    fn drop(&mut self) {
        // (Nothing's there under its own name once it's named.)
        let _ = fs::remove_file(&self.path);
        self.of.unlist(std::slice::from_ref(&self.path));
    }
}

/// `name` in `dir`, or with " (2)", " (3)"… before its extension if something has it.
fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let free = |path: &PathBuf| fs::symlink_metadata(path).is_err();
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) => (stem, format!(".{ext}")),
        None => (name, String::new()),
    };
    let numbered = (2..).map(|n| dir.join(format!("{stem} ({n}){ext}")));
    std::iter::once(dir.join(name)).chain(numbered).find(free).expect("a free name")
}
