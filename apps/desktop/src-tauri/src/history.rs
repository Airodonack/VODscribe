//! Undo and redo. Each document (an edit; a VOD's marks and clip bar) has
//! its own history, kept as long as the app is open: every change to one
//! records what it was before and after. Undo in a view puts back the
//! newest change to its document, or one made from it to another document
//! (a clip dropped on an edit from a VOD's view) as long as that document
//! hasn't changed since; redo puts back what was undone last, the same way.
//! What a key held down moves, a frame at a time, is one change (`Moved`).
//! Renders, downloads and deleting a VOD or an edit aren't undone.
//!
//! An edit made for what's put in it ("New edit" in "Add to edit…", a drop
//! on "Make new edit") goes with the undo of that, and comes back with its
//! redo, under its own id: the two are one step. One that has been given a
//! name first is the user's, and stays, empty; so does one that's open, or
//! with anything else to its name (`goes`).
//!
//! A document is a clip (an edit, or a VOD's own clip with its marks and
//! clip bar), and every change to one is a revision of it (`Db::change`):
//! each change here records the revision it left, and undo and redo say
//! which they leave.
//!
//! A clip on a clip bar is in two histories: its own (the editor), and that of
//! the VOD or edit whose bar it's on, whose snapshots hold it too. So a step
//! puts back only the parts of a clip its change touched (`meet`: its title,
//! its items, its marks, the marks taken off it), the rest left as it is now.
//! Where one of those has changed since in the other history, the step is
//! refused, saying where: the later change is undone there first
//! (`Stacks::put_back`). One that no step elsewhere leads back from (its
//! history was forgotten, or it was never a step) doesn't hold the step up for
//! good: it goes through, and the step back the other way brings back what was
//! there. But a redo whose clip has had something new done to it in the other
//! history is over (`Over`): it's dropped, saying why, and the redo after it
//! is next.
//!
//! A snapshot names a VOD removed with its video, not the stretches kept of
//! it the clip is on since (`state_of`): so steps from before the removal and
//! after it are told apart by what was changed, not by the removal. One
//! added back since is told from the stretches: its footage went.
//!
//! A snapshot has no files: a clip an undo or a redo brings back is made
//! again. One that perhaps couldn't be, its video not on this computer, is
//! kept with its file off its bar when a change takes it off, till no step
//! names it (`clips::take_off`, `let_go`). Of one that goes with its edit
//! (`goes`) the file alone is kept, and the redo gives it that back
//! (`clips::keep_for_redo`). Settings › Storage deletes what's kept either way
//! sooner (`clips::delete_held_clips`).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use tauri::Manager;
use vodscribe_core::db::{Clip, ClipStatus, Db, MarkDetail, MarkState};
use vodscribe_core::edits::{EditState, MarkAt};
use vodscribe_core::settings::ClipEncoding;

use crate::AppHandle;
use crate::{AppState, CmdResult, err};

/// The most changes kept for each document.
const KEEP: usize = 200;

/// The mark or piece (its id) a change moves by a key, a frame or a few at a
/// time, and whether the key was `held` down since the move before: that and
/// this are one step then (`Stacks::go_on`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Moved {
    pub(crate) id: i64,
    pub(crate) held: bool,
}

/// A document with a history: an edit, or a VOD's marks and clip bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "lowercase")]
pub(crate) enum Doc {
    Edit(i64),
    Vod(i64),
}

/// A clip in a clip bar, as a snapshot holds it: what its file is made of
/// (`made`: what it holds) and its title.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BarClip<M> {
    id: i64,
    made: M,
    title: String,
}

/// What a clip bar's clip is made from (`BarClip::made`), as undo tells one
/// clip from another and whether its file needs making again.
pub(crate) trait Made {
    /// Whether a clip made of `self` plays what one made of `other` does,
    /// whatever their titles.
    fn same(&self, other: &Self) -> bool;
}

/// A clip: its pieces and marks (its title is the clip's).
impl Made for EditState {
    fn same(&self, other: &Self) -> bool {
        self.items == other.items && same_marks(&self.marks, &other.marks) && same_marks(&self.removed, &other.removed)
    }
}

/// Whether two clips' marks are the same, whichever of their VODs' marks each
/// is a copy of (`MarkDetail::imported_as`). For a copy that doesn't keep
/// that, it's looked up among the VOD's marks as it's read (core db.rs
/// `COPY_OF`), so it changes with those, and the clip hasn't.
fn same_marks(a: &[MarkAt], b: &[MarkAt]) -> bool {
    let own = |m: &MarkAt| MarkAt { detail: MarkDetail { imported_as: None, ..m.detail.clone() }, ..m.clone() };
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| own(a) == own(b))
}

/// Whether two states are of one clip unchanged.
fn unchanged(a: &EditState, b: &EditState) -> bool {
    a.title == b.title && a.same(b)
}

/// What a document holds at one moment.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Snapshot {
    /// An edit, and the clips on its clip bar, each as it is. `just_made` as
    /// it was before the first thing was put in it, if nothing else had been
    /// done to it since it was made (`History::made`): put back so, it goes.
    Edit { state: EditState, bar: Vec<BarClip<EditState>>, just_made: bool },
    /// A VOD's marks, and the clips on its clip bar, each as it is: a
    /// clip's whole state, as one changed in the editor holds more than
    /// its first piece's stretch.
    Vod { marks: Vec<MarkState>, clips: Vec<BarClip<EditState>> },
}

impl Snapshot {
    /// The clips on its clip bar.
    fn bar(&self) -> &[BarClip<EditState>] {
        match self {
            Snapshot::Edit { bar, .. } => bar,
            Snapshot::Vod { clips, .. } => clips,
        }
    }

    fn bar_mut(&mut self) -> &mut Vec<BarClip<EditState>> {
        match self {
            Snapshot::Edit { bar, .. } => bar,
            Snapshot::Vod { clips, .. } => clips,
        }
    }

    /// Clip `id` as it holds it, a snapshot of `doc`: the clip whose
    /// document it is, or one on its clip bar.
    fn clip(&self, doc: Doc, id: i64) -> Option<&EditState> {
        match self {
            Snapshot::Edit { state, .. } if doc == Doc::Edit(id) => Some(state),
            _ => self.bar().iter().find(|c| c.id == id).map(|c| &c.made),
        }
    }

    /// Clip `id`, if it holds it, made `state`.
    fn set_clip(&mut self, doc: Doc, id: i64, made: EditState) {
        match self {
            Snapshot::Edit { state, .. } if doc == Doc::Edit(id) => *state = made,
            _ => {
                if let Some(clip) = self.bar_mut().iter_mut().find(|c| c.id == id) {
                    clip.title = made.title.clone();
                    clip.made = made;
                }
            }
        }
    }
}

struct Entry {
    doc: Doc,
    /// The view it was made from, if another document's (`Doc`) was open.
    origin: Option<Doc>,
    /// What it was, as people would say it: "Piece removed".
    label: &'static str,
    /// The mark or piece it moved, which a key held goes on moving (`Moved`).
    moved: Option<i64>,
    before: Snapshot,
    after: Snapshot,
    /// The clip's revision once it was made, or last undone or redone.
    revision: i64,
    /// When it was made, or last undone or redone (one count for all documents).
    at: u64,
    /// What could be redone when it was made, which it took away: given back
    /// if it's taken back unmade (`unrecord`).
    cleared: Vec<Entry>,
}

impl Entry {
    /// What stepping back over it (`undo`) or forward goes from, and to.
    fn ways(&self, undo: bool) -> (&Snapshot, &Snapshot) {
        if undo { (&self.after, &self.before) } else { (&self.before, &self.after) }
    }

    /// Whether it changed clip `id`, or added it or took it away.
    fn changes(&self, id: i64) -> bool {
        match (self.before.clip(self.doc, id), self.after.clip(self.doc, id)) {
            (Some(before), Some(after)) => !unchanged(before, after),
            (before, after) => before.is_some() != after.is_some(),
        }
    }
}

/// A step's change to one clip, met with the clip as it is now (`meet`).
struct Met {
    /// The clip as it is, for the step back the other way to put back.
    from: EditState,
    /// The clip with what the change touched put back, the rest as it is.
    to: EditState,
    /// Whether something the change touched is no longer as it left it.
    clash: bool,
}

/// What putting a clip back from `from` to `to` comes to where it's `now`,
/// part by part.
fn meet(from: &EditState, to: &EditState, now: &EditState) -> Met {
    let mut clash = false;
    let marks_same = |a: &Vec<MarkAt>, b: &Vec<MarkAt>| same_marks(a, b);
    let (title_from, title) = meet_part(&from.title, &to.title, &now.title, |a, b| a == b, &mut clash);
    let (items_from, items) = meet_part(&from.items, &to.items, &now.items, |a, b| a == b, &mut clash);
    let (marks_from, marks) = meet_part(&from.marks, &to.marks, &now.marks, marks_same, &mut clash);
    let (removed_from, removed) = meet_part(&from.removed, &to.removed, &now.removed, marks_same, &mut clash);
    Met {
        from: EditState { title: title_from, items: items_from, marks: marks_from, removed: removed_from },
        to: EditState { title, items, marks, removed },
        clash,
    }
}

/// `meet` for one part, two of which are the same as `same` says: what it goes
/// from, and to.
fn meet_part<T: Clone>(from: &T, to: &T, now: &T, same: impl Fn(&T, &T) -> bool, clash: &mut bool) -> (T, T) {
    if same(from, to) {
        return (now.clone(), now.clone());
    }
    if same(now, to) {
        return (from.clone(), to.clone());
    }
    *clash |= !same(now, from);
    (now.clone(), to.clone())
}

#[derive(Default)]
struct Stacks {
    count: u64,
    /// The edits just made, nothing done to them yet.
    made: HashSet<i64>,
    undo: HashMap<Doc, Vec<Entry>>,
    redo: HashMap<Doc, Vec<Entry>>,
}

#[derive(Default)]
pub(crate) struct History {
    stacks: Mutex<Stacks>,
    /// The view open (set by the page), the origin of changes made now. Not
    /// among the stacks, which an undo has for as long as its writes wait for
    /// the disk: the page sets it on the window's thread.
    view: Mutex<Option<Doc>>,
}

/// What undo or redo did, for the page to say so and show it.
#[derive(Serialize, Clone)]
pub(crate) struct Done {
    doc: Doc,
    label: &'static str,
    /// The revision it left the document at.
    revision: i64,
}

/// News that `doc` was put back as it was (`restored`), at `revision`.
#[derive(Serialize, Clone)]
struct Restored {
    #[serde(flatten)]
    doc: Doc,
    revision: i64,
}

/// The revision of `doc`'s clip now (0 if it's gone).
pub(crate) fn revision(db: &Db, doc: Doc) -> i64 {
    let clip = match doc {
        Doc::Edit(id) => Some(id),
        Doc::Vod(id) => db.vod_clip(id).ok().flatten(),
    };
    clip.and_then(|c| db.revision(c).ok().flatten()).unwrap_or(0)
}

/// What `doc` holds now; None if it's gone.
pub(crate) fn snapshot(db: &Db, doc: Doc) -> Result<Option<Snapshot>> {
    Ok(match doc {
        Doc::Edit(id) => match state_of(db, id)? {
            Some(state) => Some(Snapshot::Edit { state, bar: edit_bar(db, id)?, just_made: false }),
            None => None,
        },
        Doc::Vod(id) => Some(Snapshot::Vod { marks: db.mark_states(id)?, clips: vod_bar(db, id)? }),
    })
}

/// Clip `id` as snapshots hold it: its pieces and marks on kept stretches as
/// of the VODs they were of (`Db::before_kept`), which `Db::restore_edit`
/// moves to the stretches again; None if it's gone.
fn state_of(db: &Db, id: i64) -> Result<Option<EditState>> {
    db.edit_state(id)?.map(|state| db.before_kept(&state)).transpose()
}

/// Makes a change to `doc` (`History::change`: `work`'s writes, all or
/// none, recorded as `label`), then makes an edit's snippet again if the
/// change reaches its file, as undoing or redoing it does (`changed`): every
/// change goes through here, so the two directions agree.
pub(crate) fn change<T>(
    app: &AppHandle,
    db: &Db,
    doc: Doc,
    label: &'static str,
    work: impl FnOnce(&Db) -> Result<T>,
) -> Result<T> {
    change_moving(app, db, doc, label, None, work)
}

/// `change`, for one that moves something (`Moved`): with its key held, one
/// step with the move before.
pub(crate) fn change_moving<T>(
    app: &AppHandle,
    db: &Db,
    doc: Doc,
    label: &'static str,
    moved: Option<Moved>,
    work: impl FnOnce(&Db) -> Result<T>,
) -> Result<T> {
    let out = app.state::<AppState>().history.change_moving(db, doc, label, moved, work)?;
    changed(app, db, doc);
    Ok(out)
}

/// Records a change to `doc` already made, from `before`
/// (`History::record`), then remakes an edit's snippet as `change` does: for
/// a change that may take itself back instead (`cancel_mark`).
pub(crate) fn record(app: &AppHandle, db: &Db, doc: Doc, label: &'static str, before: Option<Snapshot>) {
    app.state::<AppState>().history.record(db, doc, label, before);
    changed(app, db, doc);
}

/// `doc` changed (a change, or its undo or redo): an edit's snippet is made
/// again (`edits::remake_snippet`, which leaves it if its file is as it was),
/// the clips held for steps now gone go (`let_go`), and what edits asked to be
/// transcribed is looked at again: the last piece of a removed VOD taken out
/// leaves nothing to transcribe of it, put back it does.
pub(crate) fn changed(app: &AppHandle, db: &Db, doc: Doc) {
    if let Doc::Edit(id) = doc {
        crate::edits::remake_snippet(app, db, id);
    }
    let_go(app, db);
    crate::job_list::transcriptions_changed(app, db);
    app.state::<AppState>().worker.wake();
}

/// Lets go of the clips held (`Db::hold_clip`) that no undo or redo can ask for
/// any more: each is deleted as Delete takes a clip; one whose file a clip
/// pasted from it is still to be given (`Cutter::awaits`) is held on. Called
/// once a change is recorded. Those held as the app quits, or is killed, go at
/// its next start, which has no history (`clips::tidy_at_start`).
pub(crate) fn let_go(app: &AppHandle, db: &Db) {
    let state = app.state::<AppState>();
    let mut over = db.held_clips().unwrap_or_default();
    if over.is_empty() {
        return;
    }
    let steps = state.history.stacks.lock().unwrap();
    over.retain(|&id| !steps.may_ask_for(id));
    drop(steps);
    for id in over {
        let file = db.clip(id).ok().flatten().and_then(|clip| clip.file_path);
        if file.is_some_and(|file| state.clips.awaits(db, Path::new(&file))) {
            continue;
        }
        if let Err(e) = crate::clips::remove(app, db, id) {
            eprintln!("clip {id}, deleted and no longer to be undone: {e:#}");
        }
    }
}

/// Clip `id`, held and just put back on its bar, made what it was at the step
/// that brings it back (`made`): changed after that step in the editor, it
/// was held as that left it. Ready if its file is still of `made`, as when
/// such a change is undone.
pub(crate) fn as_it_was(app: &AppHandle, db: &Db, id: i64, made: &EditState) -> Result<()> {
    let want = BarClip { id, title: made.title.clone(), made: made.clone() };
    remake_clip(db, crate::edits::made_now(app), id, &want)?;
    app.remade(db, id);
    Ok(())
}

/// Whether an undo or a redo may ask for the file clip `id` has, made of
/// `made_of` (`Db::made_of`), once a newer one replaces it: a step has the
/// clip as that file plays it (or the clip is so now, undone as the newer one
/// was made), and it couldn't be made so again, a video it has being gone
/// (`footage::cant_be_had`), and what was kept of it too (`Db::with_kept`).
pub(crate) fn asks_for(app: &AppHandle, db: &Db, id: i64, made_of: &str) -> Result<bool> {
    if db.is_snippet(id)? != Some(true) {
        return Ok(false);
    }
    let mut states = app.state::<AppState>().history.stacks.lock().unwrap().states_of(id);
    states.extend(db.edit_state(id)?);
    for state in &states {
        if db.plays(state, made_of)? {
            let again = db.with_kept(state, false)?;
            if again.items.iter().filter_map(|i| i.vod_id).any(|vod| crate::footage::cant_be_had(db, vod)) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

impl History {
    /// Makes a change to `doc`: `work`'s writes, as one transaction, then
    /// recorded as `label` (`record`). One that fails part-way leaves the
    /// library as it was and records nothing.
    pub(crate) fn change<T>(
        &self,
        db: &Db,
        doc: Doc,
        label: &'static str,
        work: impl FnOnce(&Db) -> Result<T>,
    ) -> Result<T> {
        self.change_moving(db, doc, label, None, work)
    }

    /// `change`, for one that moves something (`Moved`).
    fn change_moving<T>(
        &self,
        db: &Db,
        doc: Doc,
        label: &'static str,
        moved: Option<Moved>,
        work: impl FnOnce(&Db) -> Result<T>,
    ) -> Result<T> {
        let before = snapshot(db, doc).ok().flatten();
        let out = db.atomically(work)?;
        self.record_moving(db, doc, label, moved, before);
        Ok(out)
    }

    /// Edit `id` was made just now, empty: undoing the first change to it
    /// takes it away again, if that change put something in it (`record`).
    pub(crate) fn made(&self, id: i64) {
        self.stacks.lock().unwrap().made.insert(id);
    }

    /// Records a change to `doc` (`label`), from `before` to what it holds now;
    /// nothing if it didn't change. Takes back what could be redone of it. If
    /// either couldn't be read, its history is forgotten: with this change left
    /// out of it, undoing the one before would take back both.
    pub(crate) fn record(&self, db: &Db, doc: Doc, label: &'static str, before: Option<Snapshot>) {
        self.record_moving(db, doc, label, None, before);
    }

    /// `record`, for a change that moves something (`Moved`).
    fn record_moving(&self, db: &Db, doc: Doc, label: &'static str, moved: Option<Moved>, before: Option<Snapshot>) {
        let (Some(mut before), Ok(Some(after))) = (before, snapshot(db, doc)) else {
            eprintln!("{doc:?}: “{label}” can't be undone, nor what came before it, as it couldn't be read");
            return self.forget(doc);
        };
        if before == after {
            return;
        }
        let revision = revision(db, doc);
        let mut s = self.stacks.lock().unwrap();
        if let Some(step) = moved.and_then(|m| s.go_on(doc, label, m, &before)) {
            step.after = after;
            step.revision = revision;
            return;
        }
        if let (Doc::Edit(id), Snapshot::Edit { just_made, .. }, Snapshot::Edit { state, bar, .. }) =
            (doc, &mut before, &after)
        {
            *just_made = s.made.remove(&id) && !(state.items.is_empty() && bar.is_empty());
        }
        let origin = self.view.lock().unwrap().filter(|v| *v != doc);
        s.add(doc, origin, label, before, after, revision);
        if let (Some(moved), Some(step)) = (moved, s.undo.get_mut(&doc).and_then(|steps| steps.last_mut())) {
            step.moved = Some(moved.id);
        }
    }

    /// Forgets `doc`'s newest change if what it holds now is what it was
    /// before that change (the change taken back), as if it had never been
    /// made; false, and nothing forgotten, otherwise.
    pub(crate) fn unrecord(&self, db: &Db, doc: Doc) -> bool {
        let Ok(Some(now)) = snapshot(db, doc) else { return false };
        self.stacks.lock().unwrap().take_back(doc, &now)
    }

    /// Gives back what `doc`'s newest change, just recorded, took from redo:
    /// for one the user didn't make in the app (a clip's file deleted outside
    /// it), which leaves what they undid before it theirs to redo.
    pub(crate) fn keep_redo(&self, doc: Doc) {
        let mut s = self.stacks.lock().unwrap();
        let Some(newest) = s.undo.get_mut(&doc).and_then(|steps| steps.last_mut()) else { return };
        let cleared = std::mem::take(&mut newest.cleared);
        if !cleared.is_empty() {
            s.redo.insert(doc, cleared);
        }
    }

    /// Holds the history till what it gives is dropped: what changes it waits.
    #[cfg(test)]
    pub(crate) fn held(&self) -> std::sync::MutexGuard<'_, impl Sized> {
        self.stacks.lock().unwrap()
    }

    /// How many changes to `doc` undo can take back.
    #[cfg(test)]
    pub(crate) fn steps(&self, doc: Doc) -> usize {
        self.stacks.lock().unwrap().undo.get(&doc).map_or(0, Vec::len)
    }

    /// Forgets `doc`'s history (it's deleted).
    pub(crate) fn forget(&self, doc: Doc) {
        let mut s = self.stacks.lock().unwrap();
        s.undo.remove(&doc);
        s.redo.remove(&doc);
        if let Doc::Edit(id) = doc {
            s.made.remove(&id);
        }
    }

    /// VOD `vod`'s marks were replaced from outside its history (an import):
    /// no step of its puts marks back any more; what the steps did to its
    /// clip bar can still be undone and redone.
    pub(crate) fn forget_marks(&self, vod: i64) {
        let doc = Doc::Vod(vod);
        let mut s = self.stacks.lock().unwrap();
        let Stacks { undo, redo, .. } = &mut *s;
        for steps in [undo.get_mut(&doc), redo.get_mut(&doc)].into_iter().flatten() {
            steps.retain_mut(|step| {
                for side in [&mut step.before, &mut step.after] {
                    if let Snapshot::Vod { marks, .. } = side {
                        marks.clear();
                    }
                }
                step.cleared.clear();
                step.before != step.after
            });
        }
    }

    /// Takes the newest change to step back (`undo`) or forward from `stacks`,
    /// as seen from `view`: its document's own, or one made from it to another
    /// whose newest change it is.
    fn take(s: &mut Stacks, view: Doc, undo: bool) -> Option<Entry> {
        let stacks = if undo { &s.undo } else { &s.redo };
        let doc = stacks
            .iter()
            .filter_map(|(doc, list)| Some((*doc, list.last()?)))
            .filter(|(doc, e)| *doc == view || e.origin == Some(view))
            .max_by_key(|(_, e)| e.at)
            .map(|(doc, _)| doc)?;
        let stacks = if undo { &mut s.undo } else { &mut s.redo };
        stacks.get_mut(&doc)?.pop()
    }
}

impl Stacks {
    fn add(
        &mut self,
        doc: Doc,
        origin: Option<Doc>,
        label: &'static str,
        before: Snapshot,
        after: Snapshot,
        revision: i64,
    ) {
        self.count += 1;
        let cleared = self.redo.remove(&doc).unwrap_or_default();
        let entry = Entry { doc, origin, label, moved: None, before, after, revision, at: self.count, cleared };
        let stack = self.undo.entry(doc).or_default();
        // What the change before it took away can come back only if both are
        // taken back unmade (`take_back`), this one first: two marks added,
        // and canceled the later one first. No way to do that in the page is
        // known, and keeping it would hold the clips it names for as long.
        if let Some(last) = stack.last_mut() {
            last.cleared.clear();
        }
        stack.push(entry);
        if stack.len() > KEEP {
            stack.remove(0);
        }
    }

    /// The step that moving `moved` once more goes on with, now the newest of
    /// all: `doc`'s newest change, if its key is held since that moved it, and
    /// `doc` is as that left it (`before` this move), nothing undone since.
    fn go_on(&mut self, doc: Doc, label: &'static str, moved: Moved, before: &Snapshot) -> Option<&mut Entry> {
        if !moved.held || self.redo.get(&doc).is_some_and(|undone| !undone.is_empty()) {
            return None;
        }
        let step = self.undo.get_mut(&doc)?.last_mut()?;
        if (step.moved, step.label) != (Some(moved.id), label) || step.after != *before {
            return None;
        }
        self.count += 1;
        step.at = self.count;
        Some(step)
    }

    /// Puts back in the library what `entry` (taken from its stack) did, or
    /// does it again, and has it hold what was there, for the way back.
    /// Refused, with nothing changed, if that would take away a later change
    /// made in another history that can be undone there, or for a redo that's
    /// over (`may_go`).
    fn put_back(&self, queue: &impl BarQueue, db: &Db, now: ClipEncoding, entry: &mut Entry, undo: bool) -> Result<()> {
        let (from, to) = self.met(db, entry, undo)?;
        restore(queue, db, now, entry.doc, &from, &to)?;
        (entry.before, entry.after) = if undo { (to, from) } else { (from, to) };
        Ok(())
    }

    /// What `entry`'s step goes from, and to, with its document as it is now:
    /// each clip it changed as `meet` has it. An error if it can't go for one
    /// of them (`may_go`): that it's over, if it is for any.
    fn met(&self, db: &Db, entry: &Entry, undo: bool) -> Result<(Snapshot, Snapshot)> {
        let doc = entry.doc;
        let (was, want) = entry.ways(undo);
        let (mut from, mut to) = (was.clone(), want.clone());
        // Gone: `restore` says so.
        let Some(now) = snapshot(db, doc)? else { return Ok((from, to)) };
        let own = match doc {
            Doc::Edit(id) => Some(id),
            Doc::Vod(_) => None,
        };
        let mut refused = None;
        for id in own.into_iter().chain(was.bar().iter().map(|c| c.id)) {
            let (Some(had), Some(is)) = (was.clip(doc, id), now.clip(doc, id)) else { continue };
            let may = if let Some(wanted) = want.clip(doc, id) {
                let met = meet(had, wanted, is);
                from.set_clip(doc, id, met.from);
                to.set_clip(doc, id, met.to);
                if met.clash {
                    self.may_go(db, entry, undo, id, is, |clip| !meet(had, wanted, clip).clash)
                } else {
                    Ok(())
                }
            } else if !unchanged(is, had) && takes_off(was.bar(), want.bar(), id) {
                from.set_clip(doc, id, is.clone());
                self.may_go(db, entry, undo, id, is, |clip| unchanged(clip, had))
            } else {
                Ok(())
            };
            match may {
                Err(e) if e.is::<Over>() => return Err(e),
                Err(e) => refused = refused.or(Some(e)),
                Ok(()) => {}
            }
        }
        match refused {
            Some(e) => Err(e),
            None => Ok((from, to)),
        }
    }

    /// Whether `entry`'s step may go though clip `id`, `now` as it is, isn't
    /// as the step left it. An error saying where it was changed, if undoing
    /// (or redoing) in another history brings it to where `free` says the
    /// step can go; `Over` for a redo if something new was done to the clip
    /// in another history since the undo.
    fn may_go(
        &self,
        db: &Db,
        entry: &Entry,
        undo: bool,
        id: i64,
        now: &EditState,
        free: impl Fn(&EditState) -> bool,
    ) -> Result<()> {
        let title = &now.title;
        for (stacks, back) in [(&self.undo, true), (&self.redo, false)] {
            for (other, steps) in stacks.iter().filter(|(other, _)| **other != entry.doc) {
                if let Some(count) = steps_to(steps, back, id, now, &free) {
                    let there = place(db, id, *other, entry.doc)?;
                    anyhow::bail!("“{title}” {}", first_there(&there, back, count));
                }
            }
        }
        let newer = |steps: &[Entry]| steps.iter().any(|e| e.at > entry.at && e.changes(id));
        match self.undo.iter().find(|(other, steps)| **other != entry.doc && newer(steps)) {
            Some((other, _)) if !undo => {
                let there = place(db, id, *other, entry.doc)?;
                Err(Over(format!("“{title}” was changed since {there}, so that can't be redone.")).into())
            }
            _ => Ok(()),
        }
    }

    /// What clip `id` is at each step undo or redo has, on its clip bar or
    /// open in the editor; and at those the newest change took away, which may
    /// come back (`take_back`).
    fn states_of(&self, id: i64) -> Vec<EditState> {
        let mut states = Vec::new();
        let steps = self.undo.values().chain(self.redo.values()).flatten();
        for step in steps.flat_map(|e| std::iter::once(e).chain(&e.cleared)) {
            for snapshot in [&step.before, &step.after] {
                let clips = match snapshot {
                    Snapshot::Edit { state, bar, .. } => {
                        states.extend((step.doc == Doc::Edit(id)).then(|| state.clone()));
                        bar
                    }
                    Snapshot::Vod { clips, .. } => clips,
                };
                states.extend(clips.iter().filter(|c| c.id == id).map(|c| c.made.clone()));
            }
        }
        states.dedup();
        states
    }

    /// Whether an undo or a redo names clip `id` on a clip bar, so may ask for
    /// it back; or a redo the newest change took away, which may come back.
    fn may_ask_for(&self, id: i64) -> bool {
        let on = |of: &Snapshot| match of {
            Snapshot::Edit { bar: clips, .. } | Snapshot::Vod { clips, .. } => clips.iter().any(|c| c.id == id),
        };
        let mut steps = self.undo.values().chain(self.redo.values()).flatten();
        steps.any(|e| std::iter::once(e).chain(&e.cleared).any(|e| on(&e.before) || on(&e.after)))
    }

    /// `History::unrecord`, given what `doc` holds now.
    fn take_back(&mut self, doc: Doc, now: &Snapshot) -> bool {
        let Some(stack) = self.undo.get_mut(&doc) else { return false };
        if stack.last().is_none_or(|e| e.before != *now) {
            return false;
        }
        let entry = stack.pop().expect("checked above");
        if !entry.cleared.is_empty() {
            self.redo.insert(doc, entry.cleared);
        }
        true
    }
}

/// How many of `steps` (one history's, the newest last), taken one after
/// another, bring clip `id` from `now` to where `free` says; None if they
/// don't. Not past a step that can't go itself, or that adds the clip or
/// takes it away.
fn steps_to(steps: &[Entry], undo: bool, id: i64, now: &EditState, free: impl Fn(&EditState) -> bool) -> Option<usize> {
    let mut at = now.clone();
    for (i, entry) in steps.iter().rev().enumerate() {
        let (from, to) = entry.ways(undo);
        let met = match (from.clip(entry.doc, id), to.clip(entry.doc, id)) {
            (Some(from), Some(to)) => meet(from, to, &at),
            (None, None) => continue,
            _ => return None,
        };
        if met.clash {
            return None;
        }
        at = met.to;
        if free(&at) {
            return Some(i + 1);
        }
    }
    None
}

/// A redo that can't go any more, and why: something new was done to its clip
/// in another history (`Stacks::may_go`).
#[derive(Debug)]
struct Over(String);

impl std::fmt::Display for Over {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Over {}

/// Where clip `id` was changed, in `other`'s history, as said to whoever
/// steps `doc`'s: an edit is in the editor itself, so there a clip of its bar
/// was changed with the clip open.
fn place(db: &Db, id: i64, other: Doc, doc: Doc) -> Result<String> {
    let whose = match (other, doc) {
        (Doc::Edit(edit), Doc::Vod(_)) if edit == id => return Ok("in the editor".into()),
        (Doc::Edit(edit), Doc::Edit(_)) if edit == id => return Ok("with the clip open".into()),
        (Doc::Edit(edit), _) => db.clip_title(edit)?.context("That edit is gone.")?,
        (Doc::Vod(vod), _) => db.vod(vod)?.context("That VOD is gone.")?.info.title,
    };
    Ok(format!("on the clip bar of “{whose}”"))
}

/// Why a step is refused, after its clip's title: the clip was changed
/// `there` (`place`), where `count` steps back (`undo`) or forward come first.
fn first_there(there: &str, undo: bool, count: usize) -> String {
    match (undo, count) {
        (true, 1) => format!("was changed since {there}. Undo that there first."),
        (true, _) => format!("was changed since {there}. Undo the last {count} changes there first."),
        (false, 1) => format!("was first changed {there}. Redo that there first."),
        (false, _) => format!("was first changed {there}. Redo {count} changes there first."),
    }
}

/// Whether a step from clip bar `from` to `to` takes clip `id` off it, with
/// all it holds (as `bar_steps` tells it).
fn takes_off(from: &[BarClip<EditState>], to: &[BarClip<EditState>], id: i64) -> bool {
    from.iter().find(|c| c.id == id).is_some_and(|clip| find(to, clip, from).is_none())
}

/// What putting a clip bar back asks of the clip queue (the app's, through
/// its `AppHandle`): a trait so the library's half can be checked alone.
pub(crate) trait BarQueue {
    /// Clip `id` was made of what it was: its file is made again.
    fn remade(&self, db: &Db, id: i64);
    /// Clip `id` was made anew: its file is made.
    fn added(&self, db: &Db, id: i64);
    /// Clip `id` is taken off, its file too unless it was dragged out, or
    /// couldn't be made again (`clips::take_off`).
    fn remove(&self, db: &Db, id: i64) -> Result<()>;
    /// The clip a cut, or an undo or a redo, holds off `doc`'s bar that is
    /// clip `id` made of `made` (`clipboard::unhold`), put back itself with
    /// its file: false if none is, to make it anew.
    fn unhold(&self, _db: &Db, _doc: Doc, _id: i64, _made: &EditState) -> Result<bool> {
        Ok(false)
    }
    /// Edit `id`, which an undo took away (`goes`), is in the library again.
    fn edit_back(&self, _db: &Db, _id: i64) {}
}

impl BarQueue for AppHandle {
    fn remade(&self, db: &Db, id: i64) {
        let state = self.state::<AppState>();
        state.clips.stop(id);
        state.clips.queue_once(db, id);
    }

    fn added(&self, db: &Db, id: i64) {
        self.state::<AppState>().clips.queue(db, id);
    }

    /// A cut redone holds its clip again rather than deleting it
    /// (`clipboard::hold_again`).
    fn remove(&self, db: &Db, id: i64) -> Result<()> {
        if crate::clipboard::hold_again(self, db, id)? {
            return Ok(());
        }
        crate::clips::take_off(self, db, id)
    }

    fn unhold(&self, db: &Db, doc: Doc, id: i64, made: &EditState) -> Result<bool> {
        crate::clipboard::unhold(self, db, doc, id, made)
    }

    fn edit_back(&self, db: &Db, id: i64) {
        crate::edits::emit(self, db, id);
    }
}

/// Puts back in `doc` what one change did to it, taking it from `from` (as
/// the change left it, or as an undo of it did) to `to`. Only that: what the
/// change didn't touch stays as it is now, so a clip that went meanwhile
/// without a change of its own (its file deleted outside the app) stays gone.
/// A clip is made again unless its file is as clips are made `now`. A clip
/// made anew keeps the id it had in `to` (`Db::bring_back_bar_clip`), so
/// every step and holder that names it by that id finds it. An edit that went
/// with what was first put in it (`goes`) is brought back first, under its own
/// id too.
fn restore(queue: &impl BarQueue, db: &Db, now: ClipEncoding, doc: Doc, from: &Snapshot, to: &Snapshot) -> Result<()> {
    let remake = |db: &Db, clip: i64, want: &BarClip<EditState>| remake_clip(db, now, clip, want);
    match (doc, from, to) {
        (
            Doc::Edit(id),
            Snapshot::Edit { state: was, bar: had, just_made: made_for },
            Snapshot::Edit { state, bar, .. },
        ) => {
            let back = *made_for && db.revision(id)?.is_none();
            // One change: the edit isn't back without what goes in it.
            db.atomically(|db| {
                if back {
                    db.bring_back_edit(id, &was.title)?;
                }
                if was != state { db.restore_edit(id, state) } else { Ok(()) }
            })?;
            let add = |db: &Db, want: &BarClip<EditState>| {
                if queue.unhold(db, doc, want.id, &want.made)? {
                    return Ok(None);
                }
                db.bring_back_bar_clip(id, Some(want.id), &want.made).map(Some)
            };
            restore_bar(queue, db, had, bar, &edit_bar(db, id)?, remake, add)?;
            order_bar(db, id, bar, &edit_bar(db, id)?)?;
            // (Even if it's here: a try that failed after bringing it back
            // told nobody.)
            if *made_for {
                queue.edit_back(db, id);
            }
            Ok(())
        }
        (Doc::Vod(id), Snapshot::Vod { marks: was, clips: had }, Snapshot::Vod { marks, clips }) => {
            if was != marks {
                db.restore_marks(id, marks)?;
            }
            let add = |db: &Db, want: &BarClip<EditState>| {
                if queue.unhold(db, doc, want.id, &want.made)? {
                    return Ok(None);
                }
                let bar = db.vod_clip(id)?.context("That VOD is gone.")?;
                db.bring_back_bar_clip(bar, Some(want.id), &want.made).map(Some)
            };
            restore_bar(queue, db, had, clips, &vod_bar(db, id)?, remake, add)?;
            if let Some(bar) = db.vod_clip(id)? {
                order_bar(db, bar, clips, &vod_bar(db, id)?)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Whether edit `id` goes with `entry`, just undone: the first thing put in
/// it, which it was made for (`Snapshot::Edit`'s `just_made`). Not while it's
/// the view open, nor with later changes to it undone before: its history is
/// reached from it alone, so the way back to them would go with it. Not with
/// anything in it still, nor with a video, made or being made (a render isn't
/// undone), nor while what it asked to be transcribed waits or runs
/// (`Db::clips_transcribing`). Nor while a clip off its bar is still being
/// made for the app it was dragged to, or is held by the clipboard, for a
/// paste of its file. One held for the redo, which perhaps couldn't make it
/// again (`Db::hold_clip`), goes with it, made or not: its file stays
/// (`edits::remove`).
fn goes(app: &AppHandle, db: &Db, s: &Stacks, id: i64, entry: &Entry) -> Result<bool> {
    let made_for = matches!(entry.before, Snapshot::Edit { just_made: true, .. });
    let later = s.redo.get(&entry.doc).is_some_and(|later| !later.is_empty());
    if !made_for || later || open_view(app) == Some(entry.doc) {
        return Ok(false);
    }
    // (How clips are made now doesn't come into it.)
    let Some(edit) = db.edit(id, ClipEncoding::default())? else { return Ok(false) };
    let for_redo = db.held_clips()?;
    let unmade = |c: &Clip| matches!(c.status, ClipStatus::Waiting | ClipStatus::Cutting) && !for_redo.contains(&c.id);
    Ok(edit.pieces == 0
        && edit.file_path.is_none()
        && edit.status != ClipStatus::Cutting
        && !db.clips_transcribing()?.iter().any(|&(clip, ..)| clip == id)
        && !db.bar_clips(id)?.iter().any(|c| c.shown || unmade(c) || crate::clipboard::held_by_cut(app, c.id)))
}

/// Takes away the edit that goes with `entry`, just undone, if one does.
fn take_along(app: &AppHandle, db: &Db, s: &Stacks, entry: &Entry) -> Result<()> {
    match entry.doc {
        Doc::Edit(id) if goes(app, db, s, id, entry)? => crate::edits::remove(app, db, id),
        _ => Ok(()),
    }
}

/// Clip `clip` of a clip bar made of what `want` holds and titled as it:
/// waiting to be made again unless its file is of that already, made as
/// clips are made `now`. The cutter
/// makes only a clip that isn't ready (`clips::cut`), so one left ready kept
/// the file of what the undone change made it. One change: in between, the
/// clip read from elsewhere (`list_clips`) would be back as it was yet ready,
/// with the file of what it no longer is.
fn remake_clip(db: &Db, now: ClipEncoding, clip: i64, want: &BarClip<EditState>) -> Result<()> {
    db.atomically(|db| {
        db.restore_edit(clip, &EditState { title: want.title.clone(), ..want.made.clone() })?;
        if db.edit(clip, now)?.is_some_and(|e| !e.current) {
            db.set_edit_render(clip, ClipStatus::Waiting, None, None, None)?;
        }
        Ok(())
    })
}

/// The clips on edit `id`'s clip bar (those in it, not only dragged out),
/// each as it is.
fn edit_bar(db: &Db, id: i64) -> Result<Vec<BarClip<EditState>>> {
    bar_states(db, db.bar_clips(id)?)
}

/// The clips on VOD `id`'s clip bar (those in it, not only dragged out),
/// each as it is.
fn vod_bar(db: &Db, id: i64) -> Result<Vec<BarClip<EditState>>> {
    bar_states(db, db.clips(id)?)
}

/// Each of `clips` in the bar (not only dragged out), as it is.
fn bar_states(db: &Db, clips: Vec<Clip>) -> Result<Vec<BarClip<EditState>>> {
    let mut out = Vec::new();
    for clip in clips.into_iter().filter(|c| c.shown) {
        if let Some(state) = state_of(db, clip.id)? {
            out.push(BarClip { id: clip.id, title: state.title.clone(), made: state });
        }
    }
    Ok(out)
}

/// One step in putting a clip bar back (`bar_steps`).
#[derive(Debug, PartialEq)]
enum BarStep<'a, M> {
    /// Clip `id` made of what it was and titled as it was: its file is made again.
    Remake(i64, &'a BarClip<M>),
    /// Clip `id` given back its title: what it's made of, and its file, stay.
    Rename(i64, &'a str),
    /// Clip `id` taken off.
    Remove(i64),
    /// A clip made again.
    Add(&'a BarClip<M>),
}

/// The clip in `list` that is `clip`, one of `beside`: of its id, or else
/// made of the same (a clip made again by an undo under a new id, its own
/// taken: `Db::bring_back_bar_clip`), but not one
/// that is another of `beside` by its id (two clips of one stretch, a pill
/// pasted beside itself, are two).
fn find<'a, M: Made>(list: &'a [BarClip<M>], clip: &BarClip<M>, beside: &[BarClip<M>]) -> Option<&'a BarClip<M>> {
    list.iter().find(|c| c.id == clip.id).or_else(|| {
        list.iter().find(|c| c.made.same(&clip.made) && !beside.iter().any(|b| b.id == c.id && b.id != clip.id))
    })
}

impl<M: Made> BarClip<M> {
    fn same(&self, other: &BarClip<M>) -> bool {
        self.made.same(&other.made) && self.title == other.title
    }
}

/// What takes clip bar `now` from `from` to `to` for one change: each clip
/// the change made, changed or took away, put back as `to` has it. Clips the
/// change didn't touch aren't steps, whatever's become of them since. A clip
/// only renamed is renamed back, its file left as it is.
fn bar_steps<'a, M: Made>(from: &[BarClip<M>], to: &'a [BarClip<M>], now: &[BarClip<M>]) -> Vec<BarStep<'a, M>> {
    let mut steps = Vec::new();
    for want in to {
        if find(from, want, to).is_some_and(|was| was.same(want)) {
            continue;
        }
        match find(now, want, to) {
            Some(clip) if clip.same(want) => {}
            Some(clip) if clip.made.same(&want.made) => steps.push(BarStep::Rename(clip.id, &want.title)),
            Some(clip) => steps.push(BarStep::Remake(clip.id, want)),
            None => steps.push(BarStep::Add(want)),
        }
    }
    for was in from.iter().filter(|was| find(to, was, from).is_none()) {
        if let Some(clip) = find(now, was, from) {
            steps.push(BarStep::Remove(clip.id));
        }
    }
    steps
}

/// Puts back what one change did to a clip bar, `now` as it is
/// (`bar_steps`): a clip renamed back, made of what it was (`remake`, and
/// made again), taken off (its file too, unless dragged out), or put back
/// (`add`: the clip held off it, None, or else one made anew, its id).
fn restore_bar<M: Made>(
    queue: &impl BarQueue,
    db: &Db,
    from: &[BarClip<M>],
    to: &[BarClip<M>],
    now: &[BarClip<M>],
    remake: impl Fn(&Db, i64, &BarClip<M>) -> Result<()>,
    add: impl Fn(&Db, &BarClip<M>) -> Result<Option<i64>>,
) -> Result<()> {
    for step in bar_steps(from, to, now) {
        match step {
            BarStep::Remake(id, want) => {
                remake(db, id, want)?;
                queue.remade(db, id);
            }
            BarStep::Rename(id, title) => db.rename_clip(id, title)?,
            BarStep::Remove(id) => queue.remove(db, id)?,
            BarStep::Add(want) => {
                if let Some(id) = add(db, want)? {
                    queue.added(db, id);
                }
            }
        }
    }
    Ok(())
}

/// The order `now`'s clips go in for clip bar `to`'s order: those that are
/// `to`'s clips take the places they hold among them in `to`, others stay
/// where they are. None if that's the order they're in already.
fn bar_order<M: Made>(to: &[BarClip<M>], now: &[BarClip<M>]) -> Option<Vec<i64>> {
    let mut ours: Vec<i64> = Vec::new();
    for want in to {
        if let Some(clip) = find(now, want, to).filter(|c| !ours.contains(&c.id)) {
            ours.push(clip.id);
        }
    }
    let mut next = ours.iter();
    let order: Vec<i64> =
        now.iter().map(|c| if ours.contains(&c.id) { *next.next().expect("one of ours") } else { c.id }).collect();
    (order.iter().ne(now.iter().map(|c| &c.id))).then_some(order)
}

/// Puts listed clip `bar`'s clip bar, `now` as it is once a change was put
/// back (`restore_bar`), in `to`'s order: a clip made again comes back where
/// it was, not last.
fn order_bar<M: Made>(db: &Db, bar: i64, to: &[BarClip<M>], now: &[BarClip<M>]) -> Result<()> {
    match bar_order(to, now) {
        Some(order) => db.change(bar, None, |db| db.order_bar(&order)),
        None => Ok(()),
    }
}

/// Steps `view`'s history back (`undo`) or forward, and tells the page which
/// document changed (`restored`). What was put back by the time one fails is
/// shown too: a clip bar goes back one clip at a time (`restore_bar`).
fn step(app: &AppHandle, view: Doc, undo: bool) -> CmdResult<Option<Done>> {
    let state = app.state::<AppState>();
    let db = state.db.lock().unwrap();
    let mut s = state.history.stacks.lock().unwrap();
    let Some(mut entry) = History::take(&mut s, view, undo) else { return Ok(None) };
    let was = revision(&db, entry.doc);
    if let Err(e) = s.put_back(app, &db, crate::edits::made_now(app), &mut entry, undo) {
        let doc = entry.doc;
        // Kept, to try again: it's the newest of its stack still. But for a
        // redo that's over: the document's others stay, to be redone, and what
        // was held for this one alone goes.
        if !e.is::<Over>() {
            let stacks = if undo { &mut s.undo } else { &mut s.redo };
            stacks.entry(doc).or_default().push(entry);
        }
        // Let go of first, as below.
        drop(s);
        let revision = revision(&db, doc);
        if revision != was {
            changed(app, &db, doc);
            crate::page::emit(app, "restored", Restored { doc, revision });
        } else {
            let_go(app, &db);
        }
        return Err(err(e));
    }
    if undo && let Err(e) = take_along(app, &db, &s, &entry) {
        // What was asked is undone: the edit stays, empty.
        eprintln!("a new edit, undone: {e:#}");
    }
    s.count += 1;
    entry.at = s.count;
    entry.revision = revision(&db, entry.doc);
    // Undone or redone, it's no longer the change that took those away.
    entry.cleared.clear();
    let done = Done { doc: entry.doc, label: entry.label, revision: entry.revision };
    let other = if undo { &mut s.redo } else { &mut s.undo };
    other.entry(entry.doc).or_default().push(entry);
    // Let go of first: what's held is let go of by what the steps name (`let_go`).
    drop(s);
    changed(app, &db, done.doc);
    // An edit that went with what was put in it (`goes`) has nothing to load
    // again: the page has heard it's gone.
    if !matches!(done.doc, Doc::Edit(id) if db.revision(id).ok().flatten().is_none()) {
        crate::page::emit(app, "restored", Restored { doc: done.doc, revision: done.revision });
    }
    Ok(Some(done))
}

/// The view open now (an edit, a VOD, or neither), the origin of changes made.
#[tauri::command]
pub(crate) fn set_view(app: AppHandle, view: Option<Doc>) {
    *app.state::<AppState>().history.view.lock().unwrap() = view;
    crate::storyboards::opened(&app, view);
}

/// Runs `f` if `view` is still the one open, before another can be.
pub(crate) fn while_open(app: &AppHandle, view: Doc, f: impl FnOnce()) {
    let state = app.state::<AppState>();
    let open = state.history.view.lock().unwrap();
    if *open == Some(view) {
        f();
    }
}

/// The view open (`set_view`).
fn open_view(app: &AppHandle) -> Option<Doc> {
    *app.state::<AppState>().history.view.lock().unwrap()
}

/// The VODs in the view open: the VOD, or those its edit has pieces of.
pub(crate) fn open_vods(app: &AppHandle) -> Vec<i64> {
    let state = app.state::<AppState>();
    match open_view(app) {
        Some(Doc::Vod(id)) => vec![id],
        Some(Doc::Edit(id)) => {
            let pieces = state.db.lock().unwrap().edit_pieces(id).unwrap_or_default();
            pieces.into_iter().map(|p| p.vod_id).collect()
        }
        None => Vec::new(),
    }
}

/// Undoes the newest change in `view`'s history; what it was, if there was
/// one. Refused if it would take a later change made elsewhere with it.
#[tauri::command]
pub(crate) async fn undo(app: AppHandle, view: Doc) -> CmdResult<Option<Done>> {
    step(&app, view, true)
}

/// Redoes what was undone last in `view`'s history; what it was, if there was
/// one. Refused as undo is, or if something new done elsewhere has ended it.
#[tauri::command]
pub(crate) async fn redo(app: AppHandle, view: Doc) -> CmdResult<Option<Done>> {
    step(&app, view, false)
}

#[cfg(test)]
mod tests;
