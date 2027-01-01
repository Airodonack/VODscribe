//! What Ctrl+C copies and Ctrl+V puts back: copies, not references. A copy
//! (`Copied`) is what a clip or a stretch was at the moment it was copied,
//! as undo keeps a clip (`EditState`: its title, pieces and marks, no ids),
//! so changing or deleting the original afterwards changes nothing pasted.
//! Pasted on a clip bar, each copy is a new clip there (a stretch already
//! there as a clip is that clip, not a second one); on an edit's
//! timeline, it goes in at a moment of it (`Paste::Timeline`), a copied clip
//! as a group (one band, as a clip dropped there), a copied stretch as
//! pieces.

use anyhow::{Context, Result, bail};
use rusqlite::OptionalExtension;

use crate::db::Db;
use crate::edits::{EditState, ItemState, MarkAt, Place, Put, SLIVER, spans};
use crate::time::Flicks;

/// What a copy goes in a timeline as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopiedKind {
    /// A clip (a pill of a clip bar): one band, a group named for it.
    Clip,
    /// A stretch of a timeline: its pieces, as they are.
    Stretch,
}

/// A clip or a stretch as it was when copied.
#[derive(Debug, Clone, PartialEq)]
pub struct Copied {
    pub kind: CopiedKind,
    pub state: EditState,
}

/// Where `Db::paste` puts copies.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Paste {
    /// On listed clip `bar`'s clip bar (a VOD's own clip, or an edit), each a
    /// clip of its own: after clip `after` of the bar, or else after the others.
    Bar { bar: i64, after: Option<i64> },
    /// In clip `clip`'s timeline (an edit's, or a snippet open in the
    /// editor) at `at` seconds of it: the playhead, or the end of the
    /// stretch selected (a paste goes in after it, never in its place).
    Timeline { clip: i64, at: f64 },
}

/// What a paste did.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Pasted {
    /// The clips made on the bar, in order, each with the index in the
    /// copies of the one it's of.
    pub clips: Vec<(i64, usize)>,
    /// The clips already on the bar that stretches pasted there are (the
    /// same footage), each with its copy's index: none made of those.
    pub found: Vec<(i64, usize)>,
    /// The clips of those stretches that weren't on the bar, only dragged
    /// out of the window before, and now are; as `found`.
    pub shown: Vec<(i64, usize)>,
    /// On a timeline: the stretch of it the copies now play.
    pub span: Option<(f64, f64)>,
    /// How many pieces were left out, their VOD gone since the copy.
    pub dropped: usize,
    /// How many copies weren't pasted: pieces of another VOD, for a VOD's own clip bar.
    pub refused: usize,
}

impl Db {
    /// `item` (what's selected or picked, as a drop names it) copied as it
    /// is now: a clip whole (`edit_state`), a stretch of a VOD or of an
    /// edit's timeline as the pieces that play there, with the chapters and
    /// highlights inside it.
    pub fn copy_of(&self, item: &Put) -> Result<Copied> {
        if let Put::Clip { id } = item {
            let state = self.edit_state(*id)?.context("That clip is gone.")?;
            return Ok(Copied { kind: CopiedKind::Clip, state });
        }
        let (title, parts, marks) = self.put_parts(item)?;
        let mut items = Vec::with_capacity(parts.len());
        for p in &parts {
            let (start, end) = self.within_vod(p.vod_id, p.start, p.end)?;
            items.push(ItemState {
                parent: None,
                vod_id: Some(p.vod_id),
                start: Some(start),
                end: Some(end),
                title: p.title.clone(),
                origin: None,
            });
        }
        let marks = match marks {
            Some(marks) => marks,
            None => {
                let mut marks = Vec::new();
                for i in &items {
                    let (Some(vod), Some(start), Some(end)) = (i.vod_id, i.start, i.end) else { continue };
                    marks.extend(self.vod_marks_in(vod, start, end)?);
                }
                marks
            }
        };
        // A highlight goes in a timeline as a clip's pill does: a band named for it.
        let kind = if matches!(item, Put::Highlight { .. }) { CopiedKind::Clip } else { CopiedKind::Stretch };
        Ok(Copied { kind, state: EditState { title, items, marks, removed: Vec::new() } })
    }

    /// VOD `vod_id`'s chapters and highlights from `start` to `end`, each
    /// as a clip's copy of it (`MarkAt::key`): read, not written.
    pub fn vod_marks_in(&self, vod_id: i64, start: Flicks, end: Flicks) -> Result<Vec<MarkAt>> {
        let Some(own) = self.vod_clip(vod_id)? else { return Ok(Vec::new()) };
        Ok(self
            .clip_marks(own)?
            .into_iter()
            .map(|(_, m)| m)
            .filter(|m| m.kind != "cut" && m.at >= start && m.at < end)
            .map(|mut m| {
                m.detail.imported_as = Some(m.key());
                m
            })
            .collect())
    }

    /// Whether VOD `vod_id` is gone for a paste: no row, or taken out of the
    /// library with nothing using it (its file erased, its row kept only
    /// till the next start): a piece of it pasted would be a hole. A stretch
    /// kept isn't, used or not: its file stays till the next start.
    fn gone_for_paste(&self, vod_id: i64) -> Result<bool> {
        let unused = |db: &Db| anyhow::Ok(db.vod_clip(vod_id)?.is_none() && db.uses(vod_id)? <= 0);
        Ok(self.vod(vod_id)?.is_none() || (unused(self)? && !self.is_kept(vod_id)?))
    }

    /// `state` less its pieces whose VOD is gone (`gone_for_paste`), and
    /// the groups left empty, with its marks on those VODs; and how many
    /// pieces went.
    fn present(&self, state: &EditState) -> Result<(EditState, usize)> {
        let mut keep = Vec::with_capacity(state.items.len());
        for item in &state.items {
            keep.push(match item.vod_id {
                Some(vod) => !self.gone_for_paste(vod)?,
                None => false,
            });
        }
        let dropped = state.items.iter().zip(&keep).filter(|(i, k)| i.vod_id.is_some() && !**k).count();
        // A group stays if anything in it does: what's in a group comes after it.
        for i in (0..state.items.len()).rev() {
            if let (true, Some(p)) = (keep[i], state.items[i].parent) {
                keep[p] = true;
            }
        }
        let mut at = vec![None; state.items.len()];
        let mut items = Vec::new();
        for (i, item) in state.items.iter().enumerate() {
            if keep[i] {
                at[i] = Some(items.len());
                items.push(ItemState { parent: item.parent.and_then(|p| at[p]), ..item.clone() });
            }
        }
        let vods: Vec<i64> = items.iter().filter_map(|i| i.vod_id).collect();
        let of_those =
            |marks: &[MarkAt]| -> Vec<MarkAt> { marks.iter().filter(|m| vods.contains(&m.vod_id)).cloned().collect() };
        let (marks, removed) = (of_those(&state.marks), of_those(&state.removed));
        Ok((EditState { title: state.title.clone(), items, marks, removed }, dropped))
    }

    /// The VOD whose own clip bar clip `id` is, or whose bar the snippet
    /// `id` is on: copies of other VODs' footage don't go there.
    fn vod_of_bar(&self, id: i64) -> Result<Option<i64>> {
        let row: Option<(Option<i64>, Option<i64>)> = self
            .conn
            .query_row(
                "SELECT c.whole_of, b.whole_of FROM clips c LEFT JOIN clips b ON b.id = c.bar_of WHERE c.id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (whole, bar) = row.context("That clip is gone.")?;
        Ok(whole.or(bar))
    }

    /// Puts `items` (copies, in their order) where `onto` says, as one
    /// change: all of them, or none if one can't go. Pieces whose VOD is
    /// gone since the copy are left out (`Pasted::dropped`); an error if
    /// nothing's left. On a VOD's clip bar, or in a clip of it open in the
    /// editor, only copies of that VOD's own footage go (`Pasted::refused`);
    /// an error if none are.
    pub fn paste(&self, onto: Paste, items: &[Copied]) -> Result<Pasted> {
        let mut out = Pasted::default();
        let mut kept = Vec::with_capacity(items.len());
        for (of, c) in items.iter().enumerate() {
            // A copy made before its VOD was removed with its video is of what was kept.
            let (state, dropped) = self.present(&self.with_kept(&c.state, true)?)?;
            out.dropped += dropped;
            if state.items.iter().any(|i| i.vod_id.is_some()) {
                kept.push((of, Copied { kind: c.kind, state }));
            }
        }
        if kept.is_empty() {
            bail!("The VOD it was copied from is gone.");
        }
        let target = match onto {
            Paste::Bar { bar, .. } => bar,
            Paste::Timeline { clip, .. } => clip,
        };
        let whole_of: Option<i64> = self
            .conn
            .query_row("SELECT whole_of FROM clips WHERE id = ?1", [target], |r| r.get(0))
            .optional()?
            .flatten();
        if let (Paste::Timeline { .. }, Some(_)) = (onto, whole_of) {
            bail!("A VOD's timeline takes no pieces: paste on its clip bar.");
        }
        if let Some(vod) = self.vod_of_bar(target)? {
            let before = kept.len();
            kept.retain(|(_, c)| c.state.items.iter().all(|i| i.vod_id.is_none_or(|v| v == vod)));
            out.refused = before - kept.len();
            if kept.is_empty() {
                bail!("Clips of another VOD go in an edit.");
            }
        }
        match onto {
            Paste::Bar { bar, after } => {
                // A stretch already there as a clip is that clip: pasting
                // the same stretch twice makes one clip (a clip copied is
                // copied, beside itself).
                let mut fresh = Vec::with_capacity(kept.len());
                for (of, c) in kept {
                    match c.kind {
                        CopiedKind::Stretch => match self.bar_clip_like(bar, &c.state)? {
                            Some(id) => out.found.push((id, of)),
                            None => fresh.push((of, c)),
                        },
                        CopiedKind::Clip => fresh.push((of, c)),
                    }
                }
                for of in std::mem::take(&mut out.found) {
                    let hidden = self.clip(of.0)?.is_some_and(|c| !c.shown);
                    if hidden { &mut out.shown } else { &mut out.found }.push(of);
                }
                if fresh.is_empty() && out.shown.is_empty() {
                    return Ok(out);
                }
                out.clips = self.change(bar, None, |db| {
                    // One only dragged out (not shown) is shown, as making it again would.
                    for (id, _) in &out.shown {
                        db.conn.execute("UPDATE clips SET shown = 1 WHERE id = ?1", [id])?;
                    }
                    let mut made = Vec::with_capacity(fresh.len());
                    for (of, c) in &fresh {
                        let id = db.new_clip(&c.state.title, Place::Bar(bar))?;
                        db.restore_edit(id, &c.state)?;
                        made.push((id, *of));
                    }
                    if let Some(after) = after {
                        let ids: Vec<i64> = made.iter().map(|&(id, _)| id).collect();
                        db.place_after_on_bar(bar, &ids, after)?;
                    }
                    Ok(made)
                })?;
            }
            Paste::Timeline { clip, at } => {
                let kept: Vec<Copied> = kept.into_iter().map(|(_, c)| c).collect();
                out.span = Some(self.change(clip, None, |db| db.paste_in(clip, at, &kept))?);
            }
        }
        Ok(out)
    }

    /// The clip on listed clip `bar`'s clip bar that plays what `state`'s
    /// pieces play (the same VODs, the same stretches of them, in order), if
    /// there's one: a stretch pasted there again is that clip.
    fn bar_clip_like(&self, bar: i64, state: &EditState) -> Result<Option<i64>> {
        let near = |a: f64, b: f64| (a - b).abs() < 0.001;
        let mut want = Vec::with_capacity(state.items.len());
        for i in &state.items {
            let (Some(vod), Some(start), Some(end)) = (i.vod_id, i.start, i.end) else { return Ok(None) };
            want.push((vod, spans(start.seconds(), end.seconds())));
        }
        for clip in self.clips_to_give(bar)? {
            let pieces = self.edit_pieces(clip.id)?;
            let same = pieces.len() == want.len()
                && pieces.iter().zip(&want).all(|(p, (vod, spans))| {
                    let have = p.spans();
                    p.vod_id == *vod
                        && have.len() == spans.len()
                        && have.iter().zip(spans).all(|(x, y)| near(x.0, y.0) && near(x.1, y.1))
                });
            if same {
                return Ok(Some(clip.id));
            }
        }
        Ok(None)
    }

    /// `Paste::Timeline`'s writes: the piece at the moment split there, the
    /// copies in. The stretch they play.
    fn paste_in(&self, clip: i64, at: f64, items: &[Copied]) -> Result<(f64, f64)> {
        let (mut index, start) = self.insertion(clip, at)?;
        let mut length = 0.0;
        for c in items {
            length += self.played_of(&c.state)?;
            match c.kind {
                CopiedKind::Clip => {
                    let marks = group_marks(&c.state);
                    self.insert_group(clip, &EditState { marks, ..c.state.clone() }, Some(index))?;
                    index += 1;
                }
                CopiedKind::Stretch => {
                    // Before it's in, as a group's (`insert_group`).
                    let playing = self.marks_playing(clip)?;
                    for id in self.insert_items(clip, &c.state, None)? {
                        self.place(clip, id, Some(index))?;
                        index += 1;
                    }
                    self.bring_marks(clip, &c.state.marks, &playing)?;
                }
            }
        }
        Ok((start, start + length))
    }

    /// Where a paste at `at` seconds of clip `clip`'s timeline goes: the
    /// index of its top level, and the moment that is. As pasted text goes in
    /// at the caret: the piece there is split at `at` (nothing split within a
    /// sliver of its ends); inside a group (a clip dropped in, one band), at
    /// its nearer edge, the group left whole.
    fn insertion(&self, clip: i64, at: f64) -> Result<(usize, f64)> {
        let pieces = self.edit_pieces(clip)?;
        let top: Vec<i64> = self.item_rows(clip)?.into_iter().filter(|i| i.parent.is_none()).map(|i| i.id).collect();
        let index_of = |unit: i64| top.iter().position(|&id| id == unit).unwrap_or(top.len());
        // Each band on the timeline: its item at the top level, where it is,
        // and the piece it is if it's one alone.
        let mut bands: Vec<(i64, f64, f64, Option<usize>)> = Vec::new();
        let mut t = 0.0;
        for (i, p) in pieces.iter().enumerate() {
            let length: f64 = p.spans().iter().map(|(a, b)| b - a).sum();
            let unit = p.group.as_ref().map_or(p.id, |g| g.id);
            match bands.last_mut() {
                Some(band) if band.0 == unit => band.2 += length,
                _ => bands.push((unit, t, t + length, p.group.is_none().then_some(i))),
            }
            t += length;
        }
        for &(unit, start, end, piece) in &bands {
            if at <= start + SLIVER {
                return Ok((index_of(unit), start));
            }
            if at >= end - SLIVER {
                continue;
            }
            if let Some(i) = piece {
                // The VOD's moment `at` plays, in the piece's spans.
                let p = &pieces[i];
                let mut into = at - start;
                for (a, b) in p.spans() {
                    if into < b - a {
                        if self.split_piece(p.id, a + into)? {
                            return Ok((index_of(unit) + 1, at));
                        }
                        break;
                    }
                    into -= b - a;
                }
            }
            return Ok(if at - start < end - at { (index_of(unit), start) } else { (index_of(unit) + 1, end) });
        }
        Ok((top.len(), t))
    }

    /// How long `state`'s pieces play, end to end: a piece with no end to
    /// its VOD's end (nothing if that isn't known).
    pub fn played_of(&self, state: &EditState) -> Result<f64> {
        let mut total = 0.0;
        for i in &state.items {
            let (Some(vod), Some(start)) = (i.vod_id, i.start) else { continue };
            let end = match i.end {
                Some(end) => end.seconds(),
                None => self.vod_duration(vod)?.unwrap_or(0.0),
            };
            total += spans(start.seconds(), end).iter().map(|(a, b)| b - a).sum::<f64>();
        }
        Ok(total)
    }
}

/// The marks of a copied clip that go with it into a timeline as a group:
/// its chapters and highlights whose moments it plays, as `add_group` takes
/// a clip's (its cuts were where its own stretches were).
fn group_marks(state: &EditState) -> Vec<MarkAt> {
    let plays = |m: &MarkAt| {
        state.items.iter().any(|i| match (i.vod_id, i.start) {
            (Some(vod), Some(start)) if vod == m.vod_id => {
                let end = i.end.map_or(f64::INFINITY, |e| e.seconds());
                let t = m.at.seconds();
                spans(start.seconds(), end).iter().any(|&(a, b)| t >= a && t < b)
            }
            _ => false,
        })
    };
    state.marks.iter().filter(|m| m.kind != "cut" && plays(m)).cloned().collect()
}

#[cfg(test)]
mod tests;
