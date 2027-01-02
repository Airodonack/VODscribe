//! Deleting files the app made (clips' and renders'), where Windows won't
//! while something has them open: those go later, and if the app quits
//! first, at its next start (`keep_leftovers_in`). So does a file a new one
//! was replacing when the app was killed (`Replaced`).

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use vodscribe_core::settings::ClipEncoding;

/// A file the app couldn't delete when it was to go, as it was then: one
/// changed or replaced since is another file, not this one, and stays.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Leftover {
    path: PathBuf,
    size: u64,
    modified: Option<SystemTime>,
}

impl Leftover {
    fn of(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        Some(Leftover { path: path.to_path_buf(), size: meta.len(), modified: meta.modified().ok() })
    }
}

/// File `file` of clip (or edit) `clip`, listed while the library is told of
/// the one that replaces it (`by`), until it's deleted (`clips::replacing`).
/// One still listed at start is where the app was killed in between: it goes
/// then only if the library has the one that was replacing it, as it was, or
/// one that replaced that (`clips::let_go_replaced`). Any other the clip has
/// came later, made perhaps by a version before 0.7.4, which knows nothing of
/// these and may have given `file` itself to another app since. They're kept
/// in a file of their own (`Paths::replaced`): such a version deletes whatever
/// the leftovers' list names, and one entry it can't read loses it the list.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(crate) struct Replaced {
    pub(crate) clip: i64,
    /// Whether the names it was handed out by go with it: no other app may
    /// have one (`clips::let_go_make`). Taken before the new file is recorded,
    /// which clears the library's mark that one does (`Db::hand_out_clip`).
    pub(crate) names: bool,
    #[serde(rename = "replaced")]
    file: Leftover,
    /// The new file, whole as it's listed. An entry without it lets nothing go,
    /// but for one that stays for an undo (`undo`), which may have none.
    by: Option<Leftover>,
    /// Set once the library has the new one, for a file that stays after it;
    /// or as its clip goes (`keep_for_undo`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) undo: Option<ForUndo>,
}

/// What a file is of (`Db::made_of`), and what it was made with, that a clip
/// had and an undo or a redo may ask for, as it couldn't be made again
/// (`history::asks_for`). Listed as `Replaced` though its new one is recorded:
/// the clip is given it back (`clips::have_back`), or it goes at the next
/// start. So is the file of a clip that goes with its edit, when an undo takes
/// that away (`clips::keep_for_redo`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(crate) struct ForUndo {
    pub(crate) made_of: String,
    pub(crate) encoding: Option<ClipEncoding>,
}

impl Replaced {
    pub(crate) fn path(&self) -> &Path {
        &self.file.path
    }

    /// Whether `now` is the file that was replacing it, unchanged, and not
    /// left empty as a power cut may leave one; or replaced that one in turn,
    /// as the entries listed after this one say (`later`).
    pub(crate) fn is_by(&self, now: &Path, later: &[Replaced]) -> bool {
        let is = |file: &Leftover| {
            self.by.as_ref().is_some_and(|by| {
                by.path.file_name() == file.path.file_name() && (by.size, by.modified) == (file.size, file.modified)
            })
        };
        Leftover::of(now).is_some_and(|now| is(&now) && now.size > 0)
            || later.iter().enumerate().any(|(i, next)| is(&next.file) && next.is_by(now, &later[i + 1..]))
    }
}

/// An entry of either list as its store has it: the leftovers' may hold
/// `Replaced` ones too, from builds before those had a file of their own.
/// The two are told apart by their fields.
#[derive(Deserialize)]
#[serde(untagged)]
enum Kept {
    Left(Leftover),
    Replaced(Replaced),
}

/// Files that couldn't be deleted when they were to go: on Windows a file
/// can't be while something has it open (a render or the player reading a
/// clip's file, or a paste's copy of a cut clip's). Tried again as renders
/// and cuts end, and as the app quits; kept in `store` (the library's
/// folder) as the list changes, so what's still left at quit is tried again
/// at the next start. Only what the app itself was deleting is listed, never
/// a file it inferred to be unused.
#[derive(Default)]
pub(crate) struct Leftovers {
    store: Option<PathBuf>,
    /// Where `replaced` is kept, as `list` is in `store`.
    replaced_store: Option<PathBuf>,
    list: Vec<Leftover>,
    replaced: Vec<Replaced>,
}

impl Leftovers {
    const fn new() -> Self {
        Leftovers { store: None, replaced_store: None, list: Vec::new(), replaced: Vec::new() }
    }

    /// Keeps the list in `paths`' store from now: what it held (the files left
    /// when the app last quit) is added and tried again. Only what it names in
    /// a folder of clips' files (`Paths::clips_with`), which the app deletes in,
    /// on disk as well as by name (`library::may_take`): the store is in the
    /// library's folder, and a library from elsewhere may bring one listing a
    /// file anywhere.
    pub(crate) fn keep_in(&mut self, paths: &vodscribe_core::Paths) {
        let (store, replaced_store) = (paths.leftovers(), paths.replaced());
        let kept = read_list(&store).into_iter().chain(read_list(&replaced_store));
        let ours =
            |path: &Path| paths.clips_with(path).is_some_and(|dir| vodscribe_core::library::may_take(path, &dir));
        // The library may have moved since: a clip's file, or one of the names
        // it was handed out by (in a folder named for the clip), is then where
        // the clip's files are now, by the clip's number in its name.
        let now = |path: &Path| {
            let (Some(dir), None) = (path.parent(), paths.clips_with(path)) else { return path.to_path_buf() };
            let number = |name: &std::ffi::OsStr| name.to_str()?.split(['.', '-']).next()?.parse::<i64>().ok();
            let folder = dir.file_name().and_then(|name| name.to_str()?.parse::<i64>().ok());
            match (folder, path.file_name()) {
                (Some(id), Some(name)) => paths.clip_moved(id, dir).join(name),
                (None, Some(name)) => number(name).map_or_else(|| path.to_path_buf(), |id| paths.clip_moved(id, path)),
                _ => path.to_path_buf(),
            }
        };
        for kept in kept {
            match kept {
                Kept::Left(mut left) => {
                    left.path = now(&left.path);
                    if ours(&left.path) && !self.list.contains(&left) {
                        self.list.push(left);
                    }
                }
                Kept::Replaced(mut replaced) => {
                    replaced.file.path = paths.clip_moved(replaced.clip, replaced.path());
                    if ours(replaced.path()) {
                        // In both files, if the app was killed as it moved to its own.
                        self.replaced.retain(|r| r.path() != replaced.path());
                        self.replaced.push(replaced);
                    }
                }
            }
        }
        (self.store, self.replaced_store) = (Some(store), Some(replaced_store));
        self.retry();
    }

    /// `path`, which couldn't be deleted, to be tried again.
    pub(crate) fn add(&mut self, path: &Path) {
        if let Some(left) = Leftover::of(path) {
            self.list.retain(|l| l.path != left.path);
            self.list.push(left);
            self.save();
        }
    }

    /// `path` is being written anew: it isn't left to delete.
    pub(crate) fn writing(&mut self, path: &Path) {
        let listed = |l: &Self| l.list.len() + l.replaced.len();
        let before = listed(self);
        self.list.retain(|l| l.path != path);
        self.replaced.retain(|r| r.path() != path);
        if listed(self) != before {
            self.save();
        }
    }

    /// `path`, a file of clip `clip`, is being replaced by `by` (`Replaced`).
    fn replacing(&mut self, clip: i64, path: &Path, by: &Path, names: bool) {
        if let (Some(file), by @ Some(_)) = (Leftover::of(path), Leftover::of(by)) {
            self.replaced.retain(|r| r.path() != path);
            self.replaced.push(Replaced { clip, names, file, by, undo: None });
            self.save();
        }
    }

    /// `path`, replaced, stays for an undo (`ForUndo`), the names it was
    /// handed out by deleted but for those another app may have
    /// (`clips::let_go_make`), which stay when it goes.
    fn keep_for(&mut self, path: &Path, undo: &ForUndo) {
        if let Some(replaced) = self.replaced.iter_mut().find(|r| r.path() == path) {
            replaced.undo = Some(undo.clone());
            replaced.names = false;
            self.save();
        }
    }

    /// `path`, the file of clip `clip`, which is about to go from the library,
    /// stays for a redo (`ForUndo`): whether that's listed, on the disk too.
    fn keep_gone(&mut self, clip: i64, path: &Path, undo: &ForUndo) -> bool {
        let Some(file) = Leftover::of(path) else { return false };
        self.replaced.retain(|r| r.path() != path);
        self.replaced.push(Replaced { clip, names: false, file, by: None, undo: Some(undo.clone()) });
        self.save()
    }

    /// `path` is no longer being replaced: it was, or it stays. Its entry stays
    /// while the file it replaced is listed too (`Replacing::keep_listed`): it
    /// says which came after (`Replaced::is_by`).
    fn no_longer_replacing(&mut self, path: &Path) {
        let after = |r: &Replaced| r.by.as_ref().is_some_and(|by| by.path.file_name() == path.file_name());
        if !self.replaced.iter().any(after) {
            self.replaced.retain(|r| r.path() != path);
        }
        self.save();
    }

    /// Deletes each file listed that is still the one listed; keeps those
    /// that still can't be.
    pub(crate) fn retry(&mut self) {
        if self.list.is_empty() {
            return;
        }
        self.list.retain(|left| {
            // Gone, or not the file it was (written anew since): nothing to do.
            if Leftover::of(&left.path).as_ref() != Some(left) {
                return false;
            }
            std::fs::remove_file(&left.path).is_err() && left.path.exists()
        });
        self.save();
    }

    /// Writes each list to its store: those being replaced first, so one
    /// the leftovers' store had is in its own before it leaves that one.
    /// Whether those being replaced were written.
    fn save(&self) -> bool {
        let written = self.replaced_store.as_ref().is_some_and(|store| write_list(store, &self.replaced));
        if let Some(store) = &self.store {
            write_list(store, &self.list);
        }
        written
    }

    /// Its callers, specs with a read-only folder, are unix only.
    #[cfg(all(test, unix))]
    pub(crate) fn listed(&self) -> Vec<PathBuf> {
        self.list.iter().map(|l| l.path.clone()).collect()
    }
}

/// What the list in `store` has (nothing if there's none), each read on its
/// own: one this version can't read (a newer one's) loses that one alone,
/// and the file it names stays.
fn read_list(store: &Path) -> Vec<Kept> {
    let skipped = |e: serde_json::Error| eprintln!("the files left to delete in {}: {e}", store.display());
    let Ok(bytes) = std::fs::read(store) else { return Vec::new() };
    let entries: Vec<serde_json::Value> = serde_json::from_slice(&bytes).map_err(skipped).unwrap_or_default();
    entries.into_iter().filter_map(|entry| serde_json::from_value(entry).map_err(skipped).ok()).collect()
}

/// Writes `list` to `store` (removed once it's empty), under a name of its
/// own first so a write cut short leaves the last one whole. Whether it was.
fn write_list<T: Serialize>(store: &Path, list: &[T]) -> bool {
    if list.is_empty() {
        let _ = std::fs::remove_file(store);
        return true;
    }
    let part = store.with_extension("json.part");
    let written = serde_json::to_vec(list)
        .map_err(std::io::Error::other)
        .and_then(|bytes| vodscribe_core::fresh::write(&part, bytes))
        .and_then(|()| std::fs::rename(&part, store));
    if let Err(e) = &written {
        eprintln!("keeping the files left to delete in {}: {e}", store.display());
    }
    written.is_ok()
}

/// The files the app has left to delete later (`delete_file`), in every
/// library's list, for specs with a read-only folder.
#[cfg(all(test, unix))]
pub(crate) fn left_to_delete() -> Vec<PathBuf> {
    let mut all = Vec::new();
    with_leftovers(None, |l| all.extend(l.listed()));
    all
}

/// The app's leftovers, one list for the library it has open.
#[cfg(not(test))]
static LEFTOVERS: Mutex<Leftovers> = Mutex::new(Leftovers::new());

/// Runs `f` on the leftovers list, the one of the library holding `path`
/// where one is named (`with_leftovers` in the tests, where it matters).
#[cfg(not(test))]
fn with_leftovers<T>(_path: Option<&Path>, f: impl FnOnce(&mut Leftovers) -> T) -> T {
    f(&mut LEFTOVERS.lock().unwrap_or_else(|e| e.into_inner()))
}

/// In the tests several apps run at once, each on a library of its own
/// (`testkit::TestApp`): a list per library, by its store, so one's
/// leftovers go to its own store, and a list for files in none.
#[cfg(test)]
static LEFTOVERS: Mutex<Vec<Leftovers>> = Mutex::new(Vec::new());

/// Runs `f` on the list of the library holding `path` (its store's
/// folder), or the list for files in none; with no `path`, on each.
#[cfg(test)]
fn with_leftovers<T>(path: Option<&Path>, mut f: impl FnMut(&mut Leftovers) -> T) -> T {
    let mut lists = LEFTOVERS.lock().unwrap_or_else(|e| e.into_inner());
    if lists.is_empty() {
        lists.push(Leftovers::new());
    }
    let Some(path) = path else {
        let mut last = None;
        for list in lists.iter_mut() {
            last = Some(f(list));
        }
        return last.unwrap();
    };
    let held = |l: &Leftovers| l.store.as_ref().and_then(|s| s.parent()).is_some_and(|dir| path.starts_with(dir));
    match lists.iter().position(held) {
        Some(i) => f(&mut lists[i]),
        None => f(&mut lists[0]),
    }
}

/// Deletes `path` now, or once nothing has it open (`delete_leftovers`).
pub(crate) fn delete_file(path: impl AsRef<Path>) {
    let path = path.as_ref();
    if std::fs::remove_file(path).is_err() && path.exists() {
        with_leftovers(Some(path), |l| l.add(path));
    }
}

/// `path` is about to be written: if an earlier file there was left to delete
/// later (and has gone since), the new one isn't. Or it's a clip's own again,
/// not one that stays only for a redo (`clipboard::unhold`).
pub(crate) fn writing(path: &Path) {
    with_leftovers(Some(path), |l| l.writing(path));
}

/// Deletes what couldn't be deleted before, if it can be now.
pub(crate) fn delete_leftovers() {
    with_leftovers(None, |l| l.retry());
}

/// A file listed as being replaced (`replacing`) till this is dropped, or
/// till the next start (`keep_listed`).
pub(crate) struct Replacing {
    path: PathBuf,
    names: bool,
    /// What it is, if it's to stay for an undo.
    undo: Option<ForUndo>,
}

impl Replacing {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Whether the names it was handed out by go with it (`Replaced`).
    pub(crate) fn names(&self) -> bool {
        self.names
    }

    /// The file is to stay once it's replaced if `undo` says what it is, for
    /// an undo that asks for it.
    pub(crate) fn for_undo(mut self, undo: Option<ForUndo>) -> Self {
        self.undo = undo;
        self
    }

    /// Whether the file stays for an undo (`for_undo`).
    pub(crate) fn is_for_undo(&self) -> bool {
        self.undo.is_some()
    }

    /// The file stays for now, its new one not on the disk yet, or for an undo
    /// (`for_undo`): still listed, so the next start lets go of it
    /// (`clips::let_go_replaced`).
    pub(crate) fn keep_listed(self) {
        if let Some(undo) = &self.undo {
            with_leftovers(Some(&self.path), |l| l.keep_for(&self.path, undo));
        }
        std::mem::forget(self);
    }
}

impl Drop for Replacing {
    fn drop(&mut self) {
        with_leftovers(Some(&self.path), |l| l.no_longer_replacing(&self.path));
    }
}

/// Lists `path`, a file of clip `clip`, as being replaced by `by`, whole by
/// now, before the library is told of it (`Replaced`; `names`: with the names
/// it was handed out by), till what this gives is dropped: the app killed
/// meanwhile, the next start sees to it.
pub(crate) fn replacing(clip: i64, path: &Path, by: &Path, names: bool) -> Replacing {
    with_leftovers(Some(path), |l| l.replacing(clip, path, by, names));
    Replacing { path: path.to_path_buf(), names, undo: None }
}

/// Lists `path`, the file of clip `clip`, which is about to go from the library
/// with its edit, as staying for the redo that brings the two back (`ForUndo`;
/// `clips::keep_for_redo`): false if it couldn't be, as nothing would then say
/// whose it is once the clip is gone.
pub(crate) fn keep_for_undo(clip: i64, path: &Path, undo: &ForUndo) -> bool {
    with_leftovers(Some(path), |l| l.keep_gone(clip, path, undo))
}

/// The files clip `clip` had that stay for an undo (`ForUndo`), those still as
/// they were listed, the last one it had first.
pub(crate) fn for_undo(paths: &vodscribe_core::Paths, clip: i64) -> Vec<(PathBuf, ForUndo)> {
    with_leftovers(Some(&paths.leftovers()), |l| {
        let its = l.replaced.iter().rev().filter(|r| r.clip == clip);
        let kept = its.filter_map(|r| Some((r, r.undo.clone()?)));
        let there = kept.filter(|(r, _)| Leftover::of(r.path()).as_ref() == Some(&r.file));
        there.map(|(r, undo)| (r.path().to_path_buf(), undo)).collect()
    })
}

/// Every clip's files that stay for an undo (`for_undo`), each with its clip.
pub(crate) fn all_for_undo(paths: &vodscribe_core::Paths) -> Vec<(i64, PathBuf)> {
    with_leftovers(Some(&paths.leftovers()), |l| {
        let kept = l.replaced.iter().filter(|r| r.undo.is_some());
        let there = kept.filter(|r| Leftover::of(r.path()).as_ref() == Some(&r.file));
        there.map(|r| (r.clip, r.path().to_path_buf())).collect()
    })
}

/// At start, after `keep_leftovers_in`: whether any file was being replaced
/// when the app last stopped, for `settle_replaced`.
pub(crate) fn any_replaced(paths: &vodscribe_core::Paths) -> bool {
    with_leftovers(Some(&paths.leftovers()), |l| !l.replaced.is_empty())
}

/// What became of a file listed as replaced at a start (`settle_replaced`).
pub(crate) enum Settled {
    /// It's gone, or isn't for the app to delete: listed no more.
    Done,
    /// It stays, still listed.
    Stays,
    /// Not to be said yet, the disk failing.
    NotYet,
}

/// At start, after `keep_leftovers_in`: `settle` is given each file that was
/// being replaced when the app was killed, or stayed for an undo, if it's
/// still the file listed, with the entries listed after it
/// (`Replaced::is_by`), and says what became of it. If one isn't settled yet,
/// all stay listed for the next start: those listed after it say what came
/// after it.
pub(crate) fn settle_replaced(paths: &vodscribe_core::Paths, settle: impl Fn(&Replaced, &[Replaced]) -> Settled) {
    let replaced = with_leftovers(Some(&paths.leftovers()), |l| l.replaced.clone());
    let (mut done, mut stay) = (true, Vec::new());
    for (i, file) in replaced.iter().enumerate() {
        if Leftover::of(file.path()).as_ref() != Some(&file.file) {
            continue;
        }
        match settle(file, &replaced[i + 1..]) {
            Settled::Done => {}
            Settled::Stays => stay.push(file.clone()),
            Settled::NotYet => done = false,
        }
    }
    // Only now, so a start killed meanwhile leaves them for the next.
    if done && !replaced.is_empty() {
        with_leftovers(Some(&paths.leftovers()), |l| {
            l.replaced.clone_from(&stay);
            l.save();
        });
    }
}

/// At start: the leftovers are kept in the library's folder (`paths`) from
/// now, and those the app last quit with are tried again (`Leftovers::keep_in`).
#[cfg(not(test))]
pub(crate) fn keep_leftovers_in(paths: &vodscribe_core::Paths) {
    with_leftovers(None, |l| l.keep_in(paths));
}

/// At a test app's start (`keep_leftovers_in`): its library's list begins
/// anew from its store, as the app's does at a start after a quit.
#[cfg(test)]
pub(crate) fn keep_leftovers_in(paths: &vodscribe_core::Paths) {
    let store = paths.leftovers();
    let mut lists = LEFTOVERS.lock().unwrap_or_else(|e| e.into_inner());
    if lists.is_empty() {
        lists.push(Leftovers::new());
    }
    lists.retain(|l| l.store.as_ref() != Some(&store));
    let mut list = Leftovers::new();
    list.keep_in(paths);
    lists.push(list);
}

/// A test app's library is gone: its list goes with it.
#[cfg(test)]
pub(crate) fn forget_leftovers(store: &Path) {
    LEFTOVERS.lock().unwrap_or_else(|e| e.into_inner()).retain(|l| l.store.as_deref() != Some(store));
}

/// The gates a file being replaced waits at (`holds_replaced`), each with the
/// library's folder it's for: the tests run at once, in one process.
#[cfg(test)]
static HELD: Mutex<Vec<(PathBuf, vodscribe_core::testkit::Gate)>> = Mutex::new(Vec::new());

/// The next file replaced in `paths`' library (`clips::let_go_make`)
/// waits at `gate` before it's deleted, the new one recorded and the library
/// held: nothing that takes the library can run till the gate opens.
#[cfg(test)]
pub(crate) fn holds_replaced(paths: &vodscribe_core::Paths, gate: &vodscribe_core::testkit::Gate) {
    HELD.lock().unwrap_or_else(|e| e.into_inner()).push((paths.local.clone(), gate.clone()));
}

/// `old`, a file replaced, is about to be deleted: it waits there if its
/// test holds it (`holds_replaced`).
#[cfg(test)]
pub(crate) fn replaced_held(old: &Path) {
    let gate = {
        let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
        held.iter().position(|(dir, _)| old.starts_with(dir)).map(|i| held.remove(i).1)
    };
    if let Some(gate) = gate {
        gate.wait();
    }
}

/// The library at `paths` as it is on disk this moment, copied into `to`:
/// what the next start finds had the app been killed now. (Its database,
/// its clips' files, with what else is in the folders VODs and edits have of
/// their own, and the lists of files left to delete and being replaced, with
/// their times; no other file of it.) The lists are copied as they are, so
/// they name the files where the library was: it has moved.
#[cfg(test)]
pub(crate) fn copy_as_killed(paths: &vodscribe_core::Paths, to: &vodscribe_core::Paths) {
    fn copy(from: &Path, to: &Path) {
        if from.is_dir() {
            std::fs::create_dir_all(to).unwrap();
            for entry in std::fs::read_dir(from).unwrap().flatten() {
                copy(&entry.path(), &to.join(entry.file_name()));
            }
        } else if from.is_file() {
            std::fs::copy(from, to).unwrap();
            let modified = std::fs::metadata(from).unwrap().modified().unwrap();
            std::fs::File::options().write(true).open(to).unwrap().set_modified(modified).unwrap();
        }
    }
    to.ensure().unwrap();
    let wal = |db: PathBuf| db.with_extension("sqlite-wal");
    copy(&paths.db(), &to.db());
    copy(&wal(paths.db()), &wal(to.db()));
    copy(&paths.shared().clips(), &to.shared().clips());
    copy(&paths.sources(), &to.sources());
    copy(&paths.edits(), &to.edits());
    copy(&paths.leftovers(), &to.leftovers());
    copy(&paths.replaced(), &to.replaced());
}

#[cfg(test)]
mod tests;
