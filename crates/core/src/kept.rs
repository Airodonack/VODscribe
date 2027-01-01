//! The stretches kept of VODs removed with their videos (sources.rs
//! `Db::add_realized`), found again by the VOD each is of. What still names
//! the VOD (undo's and redo's steps, a copy to paste, a piece put back while
//! the VOD was being removed) is of the stretch kept, as if it had been moved
//! with the pieces that were there (`Db::realize_piece`): each stretch says
//! in its row which VOD, and which part of it, it is, so nothing that names
//! the VOD needs to be told.

use std::cmp::Reverse;
use std::collections::HashMap;

use anyhow::{Context, Result};
use rusqlite::OptionalExtension;

use crate::db::Db;
use crate::edits::{EditPiece, EditState, ItemState, MarkAt, marks_in_pieces};
use crate::time::Flicks;

/// A stretch kept: source `id` holds `start`..`end` of the VOD it was of.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Kept {
    id: i64,
    start: Flicks,
    end: Flicks,
}

/// A VOD removed with its video, or being removed with it.
struct Removed {
    /// The stretches kept of it.
    kept: Vec<Kept>,
    /// Whether its row is still there: a piece of it is then a hole, not left out.
    row: bool,
}

/// Which VOD, and from which second to which, a kept stretch is of: its
/// `platform_id`, `<vod>:<start>-<end>:…`. None if it doesn't say.
fn kept_of(platform_id: &str) -> Option<(i64, Flicks, Flicks)> {
    let mut parts = platform_id.split(':');
    let (vod, span) = (parts.next()?.parse().ok()?, parts.next()?);
    let seconds = |text: &str| text.parse::<f64>().ok().map(Flicks::from_seconds);
    // The dash between them, not one in a number (1.0e-05).
    let (start, end) =
        span.match_indices('-').find_map(|(i, _)| Some((seconds(&span[..i])?, seconds(&span[i + 1..])?)))?;
    (start < end).then_some((vod, start, end))
}

/// What of `start`..`end` of a VOD `kept` (its stretches kept) has, in order,
/// each moment once: the stretch, from and to (the VOD's time).
fn parts(kept: &[Kept], start: Flicks, end: Flicks) -> Vec<(Kept, Flicks, Flicks)> {
    let mut out = Vec::new();
    let mut at = start;
    while at < end {
        // Just this stretch, or the one that plays on longest from here; the
        // first kept of those alike.
        let here = kept.iter().filter(|k| k.start <= at && k.end > at);
        let longest = here.min_by_key(|k| (k.start != start || k.end != end, Reverse(k.end.min(end)), k.id));
        // Or else the next to begin.
        let next = || kept.iter().filter(|k| k.start > at && k.start < end).min_by_key(|k| (k.start, k.id));
        let Some(&k) = longest.or_else(next) else { break };
        let (from, to) = (at.max(k.start), end.min(k.end));
        out.push((k, from, to));
        at = to;
    }
    out
}

/// Whether `parts` (`parts`) have all of `start`..`end`.
fn covers(parts: &[(Kept, Flicks, Flicks)], start: Flicks, end: Flicks) -> bool {
    parts.iter().fold(Flicks::ZERO, |sum, (_, from, to)| sum + (*to - *from)) == end - start
}

/// `parts` with what they don't have of `start`..`end` as parts of VOD `vod`
/// itself: holes, as long as what was there.
fn with_holes(vod: i64, parts: Vec<(Kept, Flicks, Flicks)>, start: Flicks, end: Flicks) -> Vec<(Kept, Flicks, Flicks)> {
    let hole = |from, to| (Kept { id: vod, start: Flicks::ZERO, end: to }, from, to);
    let mut out = Vec::with_capacity(2 * parts.len() + 1);
    let mut at = start;
    for (k, from, to) in parts {
        if from > at {
            out.push(hole(at, from));
        }
        out.push((k, from, to));
        at = to;
    }
    if at < end {
        out.push(hole(at, end));
    }
    out
}

impl Db {
    /// The VOD that source `id` holds a stretch of, and the moment of it that
    /// the stretch starts at; None if `id` isn't a stretch kept.
    pub(crate) fn kept_from(&self, id: i64) -> Result<Option<(i64, Flicks)>> {
        let platform_id: Option<String> = self
            .conn
            .query_row("SELECT platform_id FROM vods WHERE id = ?1 AND platform = 'realized'", [id], |r| r.get(0))
            .optional()?;
        Ok(platform_id.and_then(|p| kept_of(&p)).map(|(vod, start, _)| (vod, start)))
    }

    /// The VOD that source `id` is a stretch kept of; `id` itself if it isn't one.
    pub(crate) fn first_vod(&self, id: i64) -> Result<i64> {
        Ok(self.kept_from(id)?.map_or(id, |(vod, _)| vod))
    }

    /// Which mark of which VOD `mark` is (`MarkAt::key`): on a stretch kept,
    /// still that of the VOD the stretch is of, so one on two stretches of a
    /// VOD is the same.
    pub(crate) fn mark_of(&self, mark: &MarkAt) -> Result<(i64, String)> {
        Ok(match self.kept_from(mark.vod_id)? {
            Some((vod, from)) => (vod, moved_mark(mark, vod, from).key()),
            None => (mark.vod_id, mark.key()),
        })
    }

    /// Whether source `id` is a stretch kept of a VOD removed with its video,
    /// its video here: the only copy an edit has, which no site gives again.
    pub fn is_kept(&self, id: i64) -> Result<bool> {
        Ok(self.kept_from(id)?.is_some() && !self.is_gone(id)?)
    }

    /// The stretches kept of VOD `vod_id` whose video is made.
    fn kept_stretches(&self, vod_id: i64) -> Result<Vec<Kept>> {
        // All that begin "<vod>:" (a semicolon comes after a colon).
        let mut stmt = self.conn.prepare(
            "SELECT id, platform_id FROM vods WHERE platform = 'realized' AND platform_id >= ?1 || ':'
             AND platform_id < ?1 || ';' AND gone = 0 AND video_ext IS NOT NULL ORDER BY id",
        )?;
        let rows = stmt.query_map([vod_id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        let rows: Vec<(i64, String)> = rows.collect::<rusqlite::Result<_>>()?;
        Ok(rows.iter().filter_map(|(id, of)| kept_of(of).map(|(_, start, end)| Kept { id: *id, start, end })).collect())
    }

    /// VOD `vod_id`, if it's gone with its video: no row, or gone and out of
    /// the list.
    fn removed(&self, vod_id: i64) -> Result<Option<Removed>> {
        let vod = self.vod(vod_id)?;
        if vod.as_ref().is_some_and(|v| v.listed) || (vod.is_some() && !self.is_gone(vod_id)?) {
            return Ok(None);
        }
        Ok(Some(Removed { kept: self.kept_stretches(vod_id)?, row: vod.is_some() }))
    }

    /// `state` with its pieces of VODs removed since with their videos of the
    /// stretches kept of them instead, playing what they did. Of one that was
    /// kept only in part (it was trimmed when the VOD was removed), what was
    /// kept plays, in as many pieces as it's in. The rest is left out, but
    /// for a VOD whose row is still there: that's a hole, as long as it was,
    /// so nothing after it moves. With `whole`, one kept only in part stays
    /// as it is, as one nothing was kept of does.
    ///
    /// Its marks, and those removed from it, go with the pieces they show
    /// in, those pieces too that are on the stretches kept already: undo can
    /// put back marks alone.
    pub fn with_kept(&self, state: &EditState, whole: bool) -> Result<EditState> {
        let mut removed: HashMap<i64, Removed> = HashMap::new();
        let mut named: Vec<i64> = state.items.iter().filter_map(|i| i.vod_id).collect();
        for mark in state.marks.iter().chain(&state.removed) {
            named.push(self.first_vod(mark.vod_id)?);
        }
        for vod in named {
            if !removed.contains_key(&vod)
                && let Some(of) = self.removed(vod)?
            {
                removed.insert(vod, of);
            }
        }
        self.moved_to(&removed, state, whole)
    }

    /// `state` with its pieces and marks on kept stretches of the VODs they
    /// were of instead, as before those were removed: the same for a clip
    /// whichever stretch each piece was moved to, so what it was can be told
    /// from what it is. What's on a stretch of a VOD added back since stays
    /// on it (`added_back`).
    pub fn before_kept(&self, state: &EditState) -> Result<EditState> {
        let mut state = state.clone();
        for item in &mut state.items {
            let Some((vod, from)) = item.vod_id.map(|id| self.gone_from(id)).transpose()?.flatten() else { continue };
            item.vod_id = Some(vod);
            item.start = item.start.map(|t| t + from);
            item.end = item.end.map(|t| t + from);
            item.origin = item.origin.map(|t| t - from).filter(|&t| t != Flicks::ZERO);
        }
        for marks in [&mut state.marks, &mut state.removed] {
            for mark in marks.iter_mut() {
                if let Some((vod, from)) = self.gone_from(mark.vod_id)? {
                    *mark = moved_mark(mark, vod, from);
                }
            }
            // In one order whichever source each is on, as a clip's marks are by time.
            marks.sort_by(|a, b| (a.vod_id, a.at, &a.kind, &a.text).cmp(&(b.vod_id, b.at, &b.kind, &b.text)));
        }
        Ok(state)
    }

    /// `kept_from`, for `before_kept`: None too for a stretch of a VOD added
    /// back since.
    fn gone_from(&self, id: i64) -> Result<Option<(i64, Flicks)>> {
        match self.kept_from(id)? {
            Some((vod, _)) if self.added_back(vod, id)? => Ok(None),
            from => Ok(from),
        }
    }

    /// Whether VOD `vod_id` was added back since stretch `kept` of it was
    /// kept, as one a piece still used is under its old id (`Db::add_vod`):
    /// it's in the list, by a clip of its own no older than the stretch. Its
    /// footage went as it was removed, and the stretch is all there is of it
    /// here. One still in the list as it's being removed, or because a
    /// stretch couldn't be kept, has its footage.
    fn added_back(&self, vod_id: i64, kept: i64) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM clips c, vods k
                            WHERE c.whole_of = ?1 AND k.id = ?2 AND c.created_at >= k.added_at)",
            [vod_id, kept],
            |r| r.get(0),
        )?)
    }

    /// `pieces`, those of kept stretches as of the VODs they were of
    /// (`before_kept`).
    pub(crate) fn pieces_before_kept(&self, pieces: &[EditPiece]) -> Result<Vec<EditPiece>> {
        let before = |p: &EditPiece| -> Result<EditPiece> {
            let Some((vod, from)) = self.kept_from(p.vod_id)? else { return Ok(p.clone()) };
            let at = |t: f64| (Flicks::from_seconds(t) + from).seconds();
            Ok(EditPiece { vod_id: vod, start: at(p.start), end: at(p.end), ..p.clone() })
        };
        pieces.iter().map(before).collect()
    }

    /// `marks`, those on kept stretches as on the VODs they were of
    /// (`before_kept`).
    pub(crate) fn marks_before_kept(&self, marks: &[(i64, MarkAt)]) -> Result<Vec<(i64, MarkAt)>> {
        let before = |(id, mark): &(i64, MarkAt)| -> Result<(i64, MarkAt)> {
            Ok((*id, self.kept_from(mark.vod_id)?.map_or(mark.clone(), |(vod, from)| moved_mark(mark, vod, from))))
        };
        marks.iter().map(before).collect()
    }

    /// Moves the pieces and marks clips have of VOD `vod_id`, which is being
    /// removed with its video, to the stretches kept of it: an undo put some
    /// back as they were before they were moved (`Db::realize_piece`). Not
    /// those of a clip held for an undo (`hold_clip`), which has its file.
    pub fn use_kept(&self, vod_id: i64) -> Result<()> {
        let removed = HashMap::from([(vod_id, Removed { kept: self.kept_stretches(vod_id)?, row: true })]);
        // Not its own clip nor its clip bar's, as `pieces_using`.
        let mut stmt = self.conn.prepare(
            "SELECT clip_id FROM items WHERE vod_id = ?1 UNION SELECT clip_id FROM marks WHERE vod_id = ?1
             UNION SELECT clip_id FROM removed_marks WHERE vod_id = ?1
             EXCEPT SELECT id FROM clips WHERE whole_of = ?1 OR bar_of IN (SELECT id FROM clips WHERE whole_of = ?1)
             EXCEPT SELECT id FROM temp.held_clips",
        )?;
        let clips: Vec<i64> = stmt.query_map([vod_id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        for clip in clips {
            let state = self.edit_state(clip)?.context("That clip is gone.")?;
            let moved = self.moved_to(&removed, &state, false)?;
            if moved != state {
                self.restore_edit(clip, &moved)?;
            }
        }
        Ok(())
    }

    /// `state` with its pieces of the VODs in `removed` of the stretches kept
    /// of each, and the marks that show in them on those, or would if they
    /// weren't removed (`Db::with_kept`).
    fn moved_to(&self, removed: &HashMap<i64, Removed>, state: &EditState, whole: bool) -> Result<EditState> {
        let mut items: Vec<ItemState> = Vec::with_capacity(state.items.len());
        // What the clip then plays of those VODs, in their own time, and what
        // each is of (its place in `of` is its id): for the marks.
        let mut played: Vec<EditPiece> = Vec::new();
        let mut of: Vec<Kept> = Vec::new();
        let mut plays = |vod: i64, title: &str, k: Kept, from: Flicks, to: Flicks| {
            played.push(EditPiece {
                id: of.len() as i64,
                edit_id: 0,
                vod_id: vod,
                start: from.seconds(),
                end: to.seconds(),
                title: title.into(),
                vod_title: String::new(),
                kept_from: None,
                hole: false,
                group: None,
            });
            of.push(k);
        };
        // Where each item is now (the first of what it's become).
        let mut at = Vec::with_capacity(state.items.len());
        for item in &state.items {
            at.push(items.len());
            let item = ItemState { parent: item.parent.and_then(|p| at.get(p).copied()), ..item.clone() };
            let (Some(vod), Some(start), Some(end)) = (item.vod_id, item.start, item.end) else {
                items.push(item);
                continue;
            };
            let Some(gone) = removed.get(&vod) else {
                // On a stretch kept of one already.
                if let Some((was, by)) = self.kept_from(vod)?.filter(|(was, _)| removed.contains_key(was)) {
                    plays(was, &item.title, Kept { id: vod, start: by, end: end + by }, start + by, end + by);
                }
                items.push(item);
                continue;
            };
            let mut parts = parts(&gone.kept, start, end);
            if whole && !covers(&parts, start, end) {
                parts.clear();
            }
            if gone.row {
                parts = with_holes(vod, parts, start, end);
            }
            if parts.is_empty() {
                items.push(item);
                continue;
            }
            for (k, from, to) in parts {
                plays(vod, &item.title, k, from, to);
                items.push(ItemState {
                    vod_id: Some(k.id),
                    start: Some(from - k.start),
                    end: Some(to - k.start),
                    // (A hole is where it was.)
                    origin: if k.id == vod { item.origin } else { Some(item.origin.unwrap_or(Flicks::ZERO) + k.start) },
                    ..item.clone()
                });
            }
        }
        // The marks to place, in their VOD's time: those on it, and those on
        // a stretch kept of it that the clip no longer has a piece of (`on`).
        // One on a stretch it has a piece of stays there, but is placed with
        // them: which chapter a piece begins with goes by all of the VOD's.
        // (Those removed from it, among the ones it has; not the other way.)
        let moved = |marks: &[MarkAt], beside: &[MarkAt]| -> Result<Vec<MarkAt>> {
            let mut all: Vec<(i64, MarkAt)> = Vec::new();
            let mut on: Vec<i64> = Vec::new();
            for (i, mark) in (0..).zip(marks.iter().chain(beside)) {
                if removed.contains_key(&mark.vod_id) {
                    all.push((i, mark.clone()));
                    on.push(i);
                } else if let Some((vod, by)) = self.kept_from(mark.vod_id)? {
                    all.push((i, moved_mark(mark, vod, by)));
                    if !items.iter().any(|item| item.vod_id == Some(mark.vod_id)) {
                        on.push(i);
                    }
                }
            }
            let mut marks = marks.to_vec();
            for (placed, piece) in marks_in_pieces(&played, &all) {
                let k = of[piece as usize];
                let Some(its) = marks.get_mut(placed.id as usize).filter(|_| on.contains(&placed.id)) else { continue };
                if let Some((_, mark)) = all.iter().find(|(i, _)| *i == placed.id) {
                    *its = moved_mark(mark, k.id, Flicks::ZERO - k.start);
                }
            }
            Ok(marks)
        };
        let (marks, taken) = (moved(&state.marks, &[])?, moved(&state.removed, &state.marks)?);
        Ok(EditState { title: state.title.clone(), items, marks, removed: taken })
    }
}

/// `mark` on source `to`, `by` later in it than in its own.
fn moved_mark(mark: &MarkAt, to: i64, by: Flicks) -> MarkAt {
    let mut mark = MarkAt { vod_id: to, at: mark.at + by, ..mark.clone() };
    mark.detail.end = mark.detail.end.map(|end| (Flicks::from_seconds(end) + by).seconds());
    mark
}

#[cfg(test)]
mod tests;
