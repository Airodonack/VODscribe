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
use crate::edits::{EditPiece, EditState, ItemState};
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
    pub fn with_kept(&self, state: &EditState, whole: bool) -> Result<EditState> {
        let mut removed: HashMap<i64, Removed> = HashMap::new();
        for vod in state.items.iter().filter_map(|i| i.vod_id) {
            if !removed.contains_key(&vod)
                && let Some(of) = self.removed(vod)?
            {
                removed.insert(vod, of);
            }
        }
        Ok(moved_to(&removed, state, whole))
    }

    /// `state` with its pieces of kept stretches of the VODs they were of
    /// instead, as before those were removed: the same for a clip whichever
    /// stretch each piece was moved to, so what it was can be told from what
    /// it is.
    pub fn before_kept(&self, state: &EditState) -> Result<EditState> {
        let mut state = state.clone();
        for item in &mut state.items {
            let Some((vod, from)) = item.vod_id.map(|id| self.kept_from(id)).transpose()?.flatten() else { continue };
            item.vod_id = Some(vod);
            item.start = item.start.map(|t| t + from);
            item.end = item.end.map(|t| t + from);
            item.origin = item.origin.map(|t| t - from).filter(|&t| t != Flicks::ZERO);
        }
        Ok(state)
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

    /// Moves the pieces clips have of VOD `vod_id`, which is being removed
    /// with its video, to the stretches kept of it: an undo put a piece back
    /// as it was before it was moved (`Db::realize_piece`).
    pub fn use_kept(&self, vod_id: i64) -> Result<()> {
        let removed = HashMap::from([(vod_id, Removed { kept: self.kept_stretches(vod_id)?, row: true })]);
        let mut clips: Vec<i64> = self.pieces_using(vod_id)?.into_iter().map(|p| p.clip_id).collect();
        clips.dedup();
        for clip in clips {
            let state = self.edit_state(clip)?.context("That clip is gone.")?;
            let moved = moved_to(&removed, &state, false);
            if moved != state {
                self.restore_edit(clip, &moved)?;
            }
        }
        Ok(())
    }
}

/// `state` with its pieces of the VODs in `removed` of the stretches kept of
/// each (`Db::with_kept`).
fn moved_to(removed: &HashMap<i64, Removed>, state: &EditState, whole: bool) -> EditState {
    let mut items: Vec<ItemState> = Vec::with_capacity(state.items.len());
    // Where each item is now (the first of what it's become).
    let mut at = Vec::with_capacity(state.items.len());
    for item in &state.items {
        at.push(items.len());
        let item = ItemState { parent: item.parent.and_then(|p| at.get(p).copied()), ..item.clone() };
        let (Some(vod), Some(start), Some(end)) = (item.vod_id, item.start, item.end) else {
            items.push(item);
            continue;
        };
        let parts = removed.get(&vod).map(|of| {
            let mut parts = parts(&of.kept, start, end);
            if whole && !covers(&parts, start, end) {
                parts.clear();
            }
            if of.row { with_holes(vod, parts, start, end) } else { parts }
        });
        let Some(parts) = parts.filter(|parts| !parts.is_empty()) else {
            items.push(item);
            continue;
        };
        for (k, from, to) in parts {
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
    EditState { items, ..state.clone() }
}

#[cfg(test)]
mod tests;
