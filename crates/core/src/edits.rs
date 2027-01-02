//! Clips as the record keeps them (schema v22): a clip is a document, with
//! a title, a revision and a tree of items, each a piece (a stretch of one
//! VOD) or a group (a whole clip placed inside another). A piece is its own:
//! made from a clip or a stretch of the timeline, it keeps no tie to either,
//! so changing one piece (trimming it, later growing it) changes no other.
//!
//! Three kinds of clip share the table. A *listed* clip has a place in the
//! library's list (`position`): what the interface calls an edit, or a VOD's
//! own clip (`whole_of`: one piece over the whole VOD, the document the VOD
//! view works on). A *snippet* has none, and hangs off a listed clip's clip
//! bar (`bar_of`): what the interface calls a clip. Every time in the record
//! is in flicks (`crate::time`); this module takes and gives seconds at its
//! edge for the interface, converting here.
//!
//! Rendered with `crate::render`, from the footage of each stretch
//! (`crate::footage`).

use std::collections::HashSet;

use anyhow::{Context, Result, bail};
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use crate::db::{
    CLIP_COLUMNS, CLIP_JOIN, COPY_OF, ClipStatus, Db, MARK_COLUMNS, MARK_DETAIL_COLUMNS, MarkDetail, mark_detail,
    mark_key, now,
};
use crate::footage::{self, Source};
use crate::render::Piece;
use crate::settings::ClipEncoding;
use crate::time::Flicks;
use crate::transcript::{Cue, Segment, Word};

/// Stretches shorter than this are left out (a sliver).
pub(crate) const SLIVER: f64 = 0.04;
/// How near a stretch's end a cut is to be at it: within half a
/// frame (at 25 fps), as marks sit on frames and lines end where they end.
const AT_END: f64 = 0.02;

/// How near a join a time of a clip's timeline is at it, in seconds: a join
/// is a sum of lengths, and a frame's time on it comes out a hair to either
/// side (the page's `inEdit`, media.ts, has the same).
const AT_JOIN: f64 = 1e-6;

/// A listed clip other than a VOD's own, for the interface's list of edits.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Edit {
    pub id: i64,
    pub title: String,
    /// The rendered file's: waiting (never rendered), cutting (rendering), ready or error.
    pub status: ClipStatus,
    pub file_path: Option<String>,
    pub error: Option<String>,
    /// The revision it's at (`Db::change`).
    pub revision: i64,
    /// Whether the rendered file is of the edit as it is now, made as clips
    /// are made now (`clips::made_as`).
    pub current: bool,
    /// What the rendered file was made with; None if it isn't rendered, or
    /// was before that was recorded (`Clip::encoding`).
    pub encoding: Option<ClipEncoding>,
    /// How many pieces it has, and how long it plays, in seconds.
    pub pieces: usize,
    pub length: f64,
    /// The VODs its pieces are of.
    pub vod_ids: Vec<i64>,
    /// What it plays of each VOD, in order: its pieces.
    pub ranges: Vec<EditRange>,
    /// A snippet (a clip on a clip bar, opened in the editor): whose bar it's
    /// on, a VOD's or an edit's. None for a listed clip.
    pub snippet_of: Option<crate::db::ClipBar>,
}

/// A stretch of a VOD an edit plays (`Edit::ranges`).
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct EditRange {
    pub vod_id: i64,
    pub start: f64,
    pub end: f64,
}

/// A row of the library's list: VODs and edits share one order.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(tag = "kind", content = "id", rename_all = "lowercase")]
pub enum LibraryItem {
    Vod(i64),
    Edit(i64),
}

/// What a clip holds, as `Db::edit_state` takes it and `Db::restore_edit`
/// puts it back: for undo.
#[derive(Debug, Clone, PartialEq)]
pub struct EditState {
    pub title: String,
    /// Its items in the clip's order, each group before what's in it.
    pub items: Vec<ItemState>,
    /// Its own marks (chapters, highlights), each on a VOD's moment.
    pub marks: Vec<MarkAt>,
    /// Its VODs' chapters and highlights removed from it (`Db::delete_mark`).
    pub removed: Vec<MarkAt>,
}

/// Something put in an edit (`Db::put`): several things picked, dropped on
/// it or added to it from a menu.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase", rename_all_fields = "camelCase")]
pub enum Put {
    /// `start`..`end` of VOD `vod_id` (a stretch of its timeline, or a clip
    /// of its clip bar, named `title`).
    Range { vod_id: i64, start: f64, end: f64, title: Option<String> },
    /// All of VOD `id`, as one piece, named for it.
    Vod { id: i64 },
    /// Clip `id` of an edit's clip bar, as it is.
    Clip { id: i64 },
    /// `from`..`to` seconds of clip `clip`'s timeline (an edit's): what plays there.
    Span { clip: i64, from: f64, to: f64 },
    /// A highlight of VOD `vod_id`, `start`..`end`, named `title`: on a
    /// timeline a group named for it, one band as a clip's pill goes in; on a
    /// clip bar a clip of it.
    Highlight { vod_id: i64, start: f64, end: f64, title: String },
}

/// Where `Db::put` puts things in an edit: on its timeline, at `index` of
/// its top level (or last), or on its clip bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Onto {
    Timeline(Option<usize>),
    Bar,
}

/// A mark of a clip, as the record holds it: on a moment of a VOD, wherever
/// that plays in the clip (`place_marks`).
#[derive(Debug, Clone, PartialEq)]
pub struct MarkAt {
    pub vod_id: i64,
    pub kind: String,
    pub at: Flicks,
    pub text: Option<String>,
    /// What an imported mark brings, and where it came from; its end in
    /// seconds of the VOD, as `at` is.
    pub detail: MarkDetail,
}

impl MarkAt {
    /// Which of its VOD's marks it is a copy of, whatever's been changed of
    /// it since; for one made in its clip, or copied before copies kept it,
    /// which it would be.
    pub(crate) fn key(&self) -> String {
        self.detail.imported_as.clone().unwrap_or_else(|| mark_key(&self.kind, self.at))
    }
}

/// An item as an `EditState` holds it: what it is and where, not which row
/// it was (`ids_put_back` finds that).
#[derive(Debug, Clone, PartialEq)]
pub struct ItemState {
    /// The group it's in, by its place in `EditState::items`; None: the
    /// clip's top level.
    pub parent: Option<usize>,
    /// The VOD it's a piece of; None for a group.
    pub vod_id: Option<i64>,
    pub start: Option<Flicks>,
    pub end: Option<Flicks>,
    pub title: String,
    pub origin: Option<Flicks>,
}

/// The ids of what undo puts back: `wanted` marks or items, where those of
/// `ids` are now. Each has the id of one that's the same (`same`, by their
/// places in the two); if one of each is left then, and they may be the same
/// one (`like`), it's the one the change undone moved, named or trimmed, and
/// has its id. So what's selected on the page is still itself. The others
/// have ids after `last`, the last given: never that of one now gone, which
/// the page may still have.
fn ids_put_back(
    ids: &[i64],
    wanted: usize,
    same: impl Fn(usize, usize) -> bool,
    like: impl Fn(usize, usize) -> bool,
    mut last: i64,
) -> Vec<i64> {
    let mut left: Vec<usize> = (0..ids.len()).collect();
    let mut found: Vec<Option<i64>> =
        (0..wanted).map(|w| left.iter().position(|&i| same(i, w)).map(|at| ids[left.remove(at)])).collect();
    let new: Vec<usize> = (0..wanted).filter(|&w| found[w].is_none()).collect();
    if let (&[i], &[w]) = (&left[..], &new[..])
        && like(i, w)
    {
        found[w] = Some(ids[i]);
    }
    let mut next = || {
        last += 1;
        last
    };
    found.into_iter().map(|id| id.unwrap_or_else(&mut next)).collect()
}

/// An item of a clip as the record holds it (`Db::item_rows`): a piece, or
/// a group (`vod_id` None) holding the items whose `parent` it is.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemRow {
    pub id: i64,
    pub parent: Option<i64>,
    pub position: i64,
    pub vod_id: Option<i64>,
    pub start: Option<Flicks>,
    pub end: Option<Flicks>,
    pub title: String,
    pub origin: Option<Flicks>,
}

/// The group an edit's piece is in at the edit's top level (`EditPiece::group`).
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct GroupOf {
    pub id: i64,
    pub title: String,
    /// Its ends, as resizing it from outside moves them.
    pub ends: Ends,
}

/// A side of a clip or a group: which of its ends a resize moves.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Start,
    End,
}

/// The ends of a clip or a group as resizing it from outside moves them
/// (`ends_of`), without opening it. None: that end stays where it is.
#[derive(Serialize, Clone, Copy, Debug, Default, PartialEq)]
pub struct Ends {
    pub start: Option<OuterEnd>,
    pub end: Option<OuterEnd>,
}

impl Ends {
    pub fn at(&self, side: Side) -> Option<OuterEnd> {
        match side {
            Side::Start => self.start,
            Side::End => self.end,
        }
    }
}

/// The piece whose start or end is a clip's (`Ends`): what it is of its VOD,
/// in seconds, and how long that is, if known.
#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
pub struct OuterEnd {
    pub piece: i64,
    pub vod_id: i64,
    pub start: f64,
    pub end: f64,
    pub max: Option<f64>,
}

/// A piece of a clip as the record holds it: `start`..`end` of VOD `vod_id`
/// (`end` None: to the VOD's end).
#[derive(Debug, Clone, PartialEq)]
pub struct PieceRow {
    pub id: i64,
    pub clip_id: i64,
    pub vod_id: i64,
    pub start: Flicks,
    pub end: Option<Flicks>,
    pub title: String,
    /// A realized piece: the VOD's time its file starts at.
    pub origin: Option<Flicks>,
}

/// Where a stretch kept of a VOD removed with its video is from
/// (`EditPiece::kept_from`): that VOD, which may be in the library again or
/// not, and the second of it that the stretch starts at.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct KeptFrom {
    pub vod_id: i64,
    pub start: f64,
}

/// A piece of an edit, in seconds for the interface: `start`..`end` of VOD
/// `vod_id`.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct EditPiece {
    pub id: i64,
    pub edit_id: i64,
    pub vod_id: i64,
    pub start: f64,
    pub end: f64,
    pub title: String,
    pub vod_title: String,
    /// If `vod_id` is a stretch kept (`Db::add_realized`), what it's of.
    pub kept_from: Option<KeptFrom>,
    /// Its footage is gone for good (its file was deleted outside the app,
    /// say): it plays and renders as black and silence. Said by the app,
    /// which looks for the files (`footage::lost`).
    pub hole: bool,
    /// The group it's in at the edit's top level, if it's in one: a clip
    /// dropped into the edit, which shows as one.
    pub group: Option<GroupOf>,
}

impl EditPiece {
    /// What plays of it, in its VOD's time: `start`..`end` (`spans`).
    pub fn spans(&self) -> Vec<(f64, f64)> {
        spans(self.start, self.end)
    }
}

/// A stretch a clip plays (`played`): `from`..`to` of its piece's VOD, from
/// `at` seconds into the clip's timeline.
#[derive(Debug, Clone, Copy)]
pub struct Played<'a> {
    pub piece: &'a EditPiece,
    pub from: f64,
    pub to: f64,
    pub at: f64,
}

impl Played<'_> {
    /// Where it ends on the clip's timeline.
    pub fn end(&self) -> f64 {
        self.at + self.to - self.from
    }
}

/// What a clip of `pieces` plays, in order: each piece's spans, end to end
/// on its timeline. The one walk of a clip's timeline.
pub fn played(pieces: &[EditPiece]) -> impl Iterator<Item = Played<'_>> {
    let spans = pieces.iter().flat_map(|piece| piece.spans().into_iter().map(move |(from, to)| (piece, from, to)));
    spans.scan(0.0, |at, (piece, from, to)| {
        let span = Played { piece, from, to, at: *at };
        *at += to - from;
        Some(span)
    })
}

/// The pieces of a clip or a group of `pieces` that resizing it from outside
/// moves: the first that still plays, by its start, and the last, by its
/// end. A piece `realized` says is one (its file holds just the stretch that
/// was used) keeps its ends, and the resize doesn't pass to the piece beside
/// it: that side is None.
fn ends_of<'a>(
    pieces: impl DoubleEndedIterator<Item = &'a EditPiece> + Clone,
    realized: impl Fn(i64) -> bool,
) -> (Option<&'a EditPiece>, Option<&'a EditPiece>) {
    let mut playing = pieces.filter(|p| !p.spans().is_empty());
    let moves = |p: &&EditPiece| !realized(p.id);
    (playing.clone().next().filter(moves), playing.next_back().filter(moves))
}

/// What plays of a file made of `made` (`Db::made_of`): each stretch's VOD,
/// and its start and end in microseconds. None if it doesn't say.
fn plays_of(made: &str) -> Option<Vec<(i64, i64, i64)>> {
    type MadeOf = (String, Vec<(i64, i64, i64)>, serde_json::Value);
    serde_json::from_str::<MadeOf>(made).ok().map(|(_, plays, _)| plays)
}

/// The VODs a file made of `made` (`Db::made_of`) has footage of: not those
/// it's black for.
pub fn footage_in(made: &str) -> Vec<i64> {
    plays_of(made).unwrap_or_default().into_iter().map(|(vod, ..)| vod).filter(|&vod| vod > 0).collect()
}

/// What a piece of `start`..`end` plays: all of it, or nothing if it's a sliver.
pub fn spans(start: f64, end: f64) -> Vec<(f64, f64)> {
    if end - start >= SLIVER { vec![(start, end)] } else { Vec::new() }
}

/// What of a thing over a stretch of a VOD shows where only part of it
/// plays (`on_timeline_cut`): `from`..`to` of it, in the VOD's time, put
/// `shift` seconds later on the clip's timeline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shown {
    pub from: f64,
    pub to: f64,
    pub shift: f64,
}

/// What each piece's VOD has (`of`: things over stretches of a VOD's time,
/// `(start, end, thing)`) where it plays in a clip of `pieces`, on the
/// clip's timeline: each piece's played stretches end to end, each thing
/// cut to the stretch it shows in, slivers left out; `cut` says what of the
/// thing shows there (none: it's left out).
pub fn on_timeline_cut<T, U>(
    pieces: &[EditPiece],
    mut of: impl FnMut(i64) -> Result<Vec<(f64, f64, T)>>,
    mut cut: impl FnMut(&T, Shown) -> Option<U>,
) -> Result<Vec<(f64, f64, U)>> {
    let mut known = std::collections::HashMap::new();
    let mut out = Vec::new();
    for Played { piece, from: a, to: b, at } in played(pieces) {
        let things = match known.entry(piece.vod_id) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => e.insert(of(piece.vod_id)?),
        };
        for (start, end, thing) in things.iter().filter(|(s, e, _)| *e > a && *s < b) {
            let (start, end) = (start.max(a), end.min(b));
            if end - start < SLIVER {
                continue;
            }
            let shown = Shown { from: start, to: end, shift: at - a };
            if let Some(shown) = cut(thing, shown) {
                out.push((at + start - a, at + end - a, shown));
            }
        }
    }
    Ok(out)
}

/// What of transcript line `segment` shows where only `shown` of it plays:
/// all of it, or the words said there (each where most of it is), moved onto
/// the clip's timeline; none if no word is. A line without word times shows whole.
pub fn segment_shown(segment: &Segment, shown: Shown) -> Option<Segment> {
    let whole = shown.from <= segment.start + 1e-6 && shown.to >= segment.end - 1e-6;
    let plays = |w: &Word| whole || (w.start + w.end) / 2.0 >= shown.from && (w.start + w.end) / 2.0 < shown.to;
    let words: Vec<Word> = segment
        .words
        .iter()
        .filter(|w| plays(w))
        // Within what plays: a word begun just before it starts with it.
        .map(|w| Word {
            text: w.text.clone(),
            start: w.start.max(shown.from) + shown.shift,
            end: w.end.min(shown.to) + shown.shift,
        })
        .collect();
    if segment.words.is_empty() || whole {
        let text = segment.text.clone();
        return Some(Segment { start: shown.from + shown.shift, end: shown.to + shown.shift, text, words });
    }
    let text = crate::transcript::text_of(&segment.text, &segment.words, plays);
    let (first, last) = (words.first()?, words.last()?);
    Some(Segment { start: first.start, end: last.end, text, words })
}

/// A clip of `pieces`' transcript, on its timeline (`segments_of`: a VOD's
/// lines, in its time): each line where it plays, only the words said there.
pub fn clip_segments(
    pieces: &[EditPiece],
    mut segments_of: impl FnMut(i64) -> Result<Vec<Segment>>,
) -> Result<Vec<Segment>> {
    let placed = on_timeline_cut(
        pieces,
        |vod| Ok(segments_of(vod)?.into_iter().map(|s| (s.start, s.end, s)).collect()),
        segment_shown,
    )?;
    Ok(placed.into_iter().map(|(_, _, s)| s).collect())
}

/// Captions for a clip of `pieces`, on its timeline (`segments_of`: a VOD's
/// lines, in its time), made from the words that play: each held a moment
/// after its last word, as a VOD's are (`transcript::cues`), over a join too
/// (so captions don't blink off at each), but over no other, nor past the
/// clip's end.
pub fn clip_cues(pieces: &[EditPiece], mut segments_of: impl FnMut(i64) -> Result<Vec<Segment>>) -> Result<Vec<Cue>> {
    let placed = on_timeline_cut(
        pieces,
        |vod| Ok(segments_of(vod)?.into_iter().map(|s| (s.start, s.end, s)).collect()),
        |segment, shown| Some(crate::transcript::cues(std::slice::from_ref(&segment_shown(segment, shown)?))),
    )?;
    let mut out: Vec<Cue> = placed.into_iter().flat_map(|(_, _, cues)| cues).collect();
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    let end = played(pieces).last().map_or(0.0, |last| last.end());
    for i in 0..out.len() {
        let next = out.get(i + 1).map_or(end, |c| c.start);
        out[i].end = out[i].end.min(next).max(out[i].start);
    }
    Ok(out)
}

/// Where a clip of `pieces` shows its `marks` on its timeline, in time
/// order. A highlight shows where its moment plays; a chapter, where its
/// moment plays or, if that's trimmed away, where its piece plays again
/// after it (a chapter keeps its start in what's left). A chapter whose
/// moment no piece plays, nor plays again after it within its piece (taken
/// out with Remove, or trimmed off), starts where its own piece, or else the
/// next of its VOD after that one in the edit's order, plays after its moment
/// (`next_after`), if it's still running there: that piece begins before the
/// VOD's next chapter. One past them all, or with another before the next
/// piece, went with its footage: it shows nowhere till that's back. A moment
/// played more than once shows where it's first played.
pub fn place_marks(pieces: &[EditPiece], marks: &[(i64, MarkAt)]) -> Vec<crate::db::Mark> {
    marks_in_pieces(pieces, marks).into_iter().map(|(mark, _)| mark).collect()
}

/// `place_marks`, each mark with the id of the piece it shows in: said by
/// the walk that places it, as its time there can round to the piece before.
pub(crate) fn marks_in_pieces(pieces: &[EditPiece], marks: &[(i64, MarkAt)]) -> Vec<(crate::db::Mark, i64)> {
    let mut out: Vec<(crate::db::Mark, i64)> = Vec::new();
    let place = |id: i64, m: &MarkAt, start: f64, spans: &[(f64, f64)], t: f64| {
        let end = m.detail.end.map(|end| placed_end(spans, t, end)).filter(|&end| end > start);
        crate::db::Mark {
            id,
            vod_id: m.vod_id,
            kind: m.kind.clone(),
            start,
            text: m.text.clone(),
            detail: MarkDetail { end, ..m.detail.clone() },
        }
    };
    let mut at = 0.0;
    for p in pieces {
        let spans = p.spans();
        for (id, m) in marks.iter().filter(|(_, m)| m.vod_id == p.vod_id) {
            if out.iter().any(|(o, _)| o.id == *id) {
                continue;
            }
            let moment = m.at.seconds();
            let mut t = at;
            let mut placed = None;
            for (i, &(a, b)) in spans.iter().enumerate() {
                if moment >= a && moment < b {
                    // (In this order, so a mark on the piece's first frame is
                    // at the join itself, not a hair under it.)
                    placed = Some((t + (moment - a), i, t));
                } else if m.kind == "chapter" && moment < a && moment >= p.start {
                    placed = Some((t, i, t));
                }
                if placed.is_some() {
                    break;
                }
                t += b - a;
            }
            if let Some((start, i, t)) = placed {
                out.push((place(*id, m, start, &spans[i..], t), p.id));
            }
        }
        at += spans.iter().map(|(a, b)| b - a).sum::<f64>();
    }
    // The chapters not placed yet go where the next piece begins, if they run
    // on into it: every other chapter of a stretch taken out would be there
    // too. They come after the walk above, so a later piece that plays the
    // moment itself wins over an earlier one that only begins after it.
    let mut chapters: Vec<&(i64, MarkAt)> = marks.iter().filter(|(_, m)| m.kind == "chapter").collect();
    chapters.sort_by_key(|(id, m)| (m.vod_id, m.at, *id));
    for (n, (id, m)) in chapters.iter().enumerate() {
        if out.iter().any(|(o, _)| o.id == *id) {
            continue;
        }
        // It runs to the VOD's next one, whether or not that shows.
        let next = chapters.get(n + 1).filter(|(_, next)| next.vod_id == m.vod_id);
        let until = next.map_or(f64::INFINITY, |(_, next)| next.at.seconds());
        if let Some(next) = next_after(pieces, m.vod_id, m.at.seconds(), until) {
            out.push((place(*id, m, next.at, &[(next.from, next.to)], next.at), next.piece.id));
        }
    }
    out.sort_by(|(a, _), (b, _)| a.start.total_cmp(&b.start).then(a.id.cmp(&b.id)));
    out
}

/// Where a chapter at `moment` of VOD `vod_id`, which none of `pieces` plays,
/// starts instead: its own piece (`own_piece`) if that plays after the moment
/// (its start trimmed off), else the first after it, in the edit's order,
/// that does. With none after its own, it's the one that plays soonest after
/// the moment, wherever it is in the edit, so the chapter still shows. Only
/// where the chapter still runs, which it does `until` the next one; not for a
/// sliver: a chapter within a frame of the piece's start is the piece's own.
fn next_after(pieces: &[EditPiece], vod_id: i64, moment: f64, until: f64) -> Option<Played<'_>> {
    let of_vod: Vec<Played> = played(pieces).filter(|p| p.piece.vod_id == vod_id).collect();
    let own = own_piece(&of_vod, moment)?;
    let after = |p: &&Played| p.from > moment && until - p.from >= SLIVER;

    let next = of_vod[own..].iter().find(after);
    next.or_else(|| of_vod.iter().filter(after).min_by(|a, b| a.from.total_cmp(&b.from))).copied()
}

/// Which of `of_vod`, what a clip plays of a VOD, a chapter at `moment` of it
/// was in, none playing it now. No record says, so it's taken to be the one
/// that plays nearest the moment. One that ends just there was cut from the
/// chapter on, and is its own; unless it was split there, the chapter in the
/// second part: a split's parts have one title (`Db::split_piece`), so that's
/// a piece of the same title that plays after the moment and has been moved
/// before it.
fn own_piece(of_vod: &[Played], moment: f64) -> Option<usize> {
    let away = |p: &Played| if p.from > moment { p.from - moment } else { moment - p.to };
    let near = (0..of_vod.len()).min_by(|&a, &b| away(&of_vod[a]).total_cmp(&away(&of_vod[b])))?;
    let Some(first) = of_vod.iter().position(|p| (p.to - moment).abs() < 1e-6) else { return Some(near) };
    let second = (0..first)
        .filter(|&i| of_vod[i].from > moment && of_vod[i].piece.title == of_vod[first].piece.title)
        .min_by(|&a, &b| of_vod[a].from.total_cmp(&of_vod[b].from));
    Some(second.unwrap_or(first))
}

/// `removed`, marks taken off a clip (`removed_marks`), to place as if they
/// were on it, among the `marks` it has: a chapter shows only as far as the
/// next one. Each has its id below zero, as a mark on the clip can have the
/// same one.
pub(crate) fn among(removed: &[(i64, MarkAt)], marks: &[(i64, MarkAt)]) -> Vec<(i64, MarkAt)> {
    removed.iter().map(|(id, m)| (-id, m.clone())).chain(marks.iter().cloned()).collect()
}

/// Where a mark's `end` (seconds of its VOD) is on a clip's timeline, its
/// start in `spans` (what plays of its piece from there on; the first plays
/// from `t`): what plays of it up to there. One that ends where its piece
/// doesn't play (past the piece) ends where its piece last plays before
/// then: a highlight runs as long as it's in the clip.
fn placed_end(spans: &[(f64, f64)], mut t: f64, end: f64) -> f64 {
    let mut out = t;
    for &(a, b) in spans {
        if end <= a {
            break;
        }
        out = t + end.min(b) - a;
        t += b - a;
    }
    out
}

/// The VOD, and its moment (seconds), playing at `time` of a clip of
/// `pieces`' timeline: at a join (`AT_JOIN`), the start of the piece after
/// it; at its very end, a millisecond before (the end itself plays nothing,
/// and a mark there wouldn't show).
pub fn source_at(pieces: &[EditPiece], time: f64) -> Option<(i64, f64)> {
    if time < 0.0 {
        return None;
    }
    let mut last = None;
    for span in played(pieces) {
        if time < span.end() - AT_JOIN {
            return Some((span.piece.vod_id, span.from + (time - span.at).max(0.0)));
        }
        last = Some(span);
    }
    let last = last.filter(|span| (time - span.end()).abs() <= AT_JOIN)?;
    Some((last.piece.vod_id, (last.to - 0.001).max(last.from)))
}

/// A piece of a stretch of a clip (`stretch_pieces`): `start`..`end` of VOD
/// `vod_id`, titled `title`.
#[derive(Debug, Clone, PartialEq)]
pub struct StretchPiece {
    pub vod_id: i64,
    pub start: f64,
    pub end: f64,
    pub title: String,
}

/// Whether a clip bar's clip of `pieces` is cut straight from its VOD (one
/// piece, not a group) rather than rendered as an edit is.
pub fn cut_whole(pieces: &[EditPiece]) -> bool {
    matches!(pieces, [p] if p.group.is_none())
}

/// What `from`..`to` of a clip of `pieces`' timeline plays, as pieces of
/// their own: each piece it reaches, trimmed to it.
pub fn stretch_pieces(pieces: &[EditPiece], from: f64, to: f64) -> Vec<StretchPiece> {
    let mut out = Vec::new();
    for span in played(pieces) {
        let (s, e) = (from.max(span.at), to.min(span.end()));
        if e - s >= SLIVER {
            let (start, end) = (span.from + s - span.at, span.from + e - span.at);
            out.push(StretchPiece { vod_id: span.piece.vod_id, start, end, title: span.piece.title.clone() });
        }
    }
    out
}

/// What taking a slice of a clip's timeline out does to a piece it reaches
/// (`cutting_out`), in its VOD's seconds.
#[derive(Debug, Clone, PartialEq)]
pub enum Cutting {
    /// All of it goes.
    Whole,
    /// It keeps `start`..`end` (the slice took its beginning or its end).
    Keep(f64, f64),
    /// It's split: the first part ends at `first_end`, the second starts at
    /// `second_start`, and what's between goes.
    Split { first_end: f64, second_start: f64 },
}

/// Taking `from`..`to` of a clip of `pieces`' timeline out: for each piece
/// it reaches, what becomes of it. A slice is a slice, however it was
/// picked: the pieces split at its ends and the middle goes. Within a
/// sliver of a piece's edge counts as at it, unless slivers are all the
/// slice has: a frame or two picked, which go.
pub fn cutting_out(pieces: &[EditPiece], from: f64, to: f64) -> Vec<(i64, Cutting)> {
    // What it takes of each piece: from `lo` to `hi` seconds into it.
    let mut reached = Vec::new();
    let mut at = 0.0;
    for p in pieces {
        let spans = p.spans();
        let length: f64 = spans.iter().map(|(a, b)| b - a).sum();
        reached.push((p, spans, length, from.max(at) - at, to.min(at + length) - at));
        at += length;
    }
    let least = if reached.iter().any(|(.., lo, hi)| hi - lo >= SLIVER) { SLIVER } else { AT_JOIN };
    let mut out = Vec::new();
    for (p, spans, length, lo, hi) in reached {
        if hi - lo < least {
            continue;
        }
        // The VOD's moment `t` seconds into the piece: where a span ends
        // (`ending`), or where the next starts.
        let source = |t: f64, ending: bool| {
            let mut into = 0.0;
            for &(a, b) in &spans {
                if t < into + b - a || (ending && t <= into + b - a) {
                    return a + t - into;
                }
                into += b - a;
            }
            p.end
        };
        let (keeps_start, keeps_end) = (lo > SLIVER, hi < length - SLIVER);
        out.push((
            p.id,
            match (keeps_start, keeps_end) {
                (false, false) => Cutting::Whole,
                (true, false) => Cutting::Keep(p.start, source(lo, true)),
                (false, true) => Cutting::Keep(source(hi, false), p.end),
                (true, true) => Cutting::Split { first_end: source(lo, true), second_start: source(hi, false) },
            },
        ));
    }
    out
}

/// Whether `cover` (`footage::cover` of `start`..`end`) has all of it, with
/// no gap its leeway doesn't allow (`footage::EPSILON`), so what it says is
/// here isn't missing to a render.
pub fn covers(cover: &[(f64, f64, Source)], start: f64, end: f64) -> bool {
    let mut at = start;
    for (from, to, _) in cover {
        if *from > at + footage::EPSILON {
            return false;
        }
        at = at.max(*to);
    }
    at >= end - footage::EPSILON
}

/// What to render for `pieces`: each one's spans, from the footage `cover`
/// gives for its stretch of its VOD (`footage::cover`: file by file), and
/// where none is, a hole's black and silence. Fails if some footage of a
/// piece that isn't a hole isn't here yet.
pub fn render_pieces(
    pieces: &[EditPiece],
    cover: impl Fn(i64, f64, f64) -> Vec<(f64, f64, Source)>,
) -> Result<Vec<Piece>> {
    let mut out = Vec::new();
    for p in pieces {
        let gap = |out: &mut Vec<Piece>, from: f64, to: f64| {
            // (As `covers`.)
            if to - from <= footage::EPSILON {
                return Ok(());
            }
            if !p.hole {
                bail!("The footage of “{}” isn't here yet.", p.title);
            }
            out.push(Piece { source: None, start: 0.0, end: to - from });
            Ok(())
        };
        for (a, b) in p.spans() {
            let mut done = a;
            for (from, to, source) in cover(p.vod_id, a, b) {
                let (from, to) = (from.max(done), to.min(b));
                if to - from < 1e-6 {
                    continue;
                }
                gap(&mut out, done, from)?;
                out.push(Piece { source: Some(source.path), start: from - source.offset, end: to - source.offset });
                done = to;
            }
            gap(&mut out, done, b)?;
        }
    }
    if out.is_empty() {
        bail!("There's nothing in this edit to render.");
    }
    Ok(out)
}

pub(crate) const PIECE_COLUMNS: &str = "id, clip_id, vod_id, start, end, title, origin";

pub(crate) fn piece_from_row(r: &Row) -> rusqlite::Result<PieceRow> {
    Ok(PieceRow {
        id: r.get("id")?,
        clip_id: r.get("clip_id")?,
        vod_id: r.get("vod_id")?,
        start: Flicks(r.get("start")?),
        end: r.get::<_, Option<i64>>("end")?.map(Flicks),
        title: r.get("title")?,
        origin: r.get::<_, Option<i64>>("origin")?.map(Flicks),
    })
}

/// A change asked against revision `base` of clip `clip`, which is at
/// revision `now`: made from what the clip held before someone else's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stale {
    pub clip: i64,
    pub base: i64,
    pub now: i64,
}

impl std::fmt::Display for Stale {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "That clip has changed since (revision {}, not {}).", self.now, self.base)
    }
}

impl std::error::Error for Stale {}

/// Where a new clip goes.
pub(crate) enum Place {
    /// At the top of the library's list (as new VODs go).
    Listed,
    /// On listed clip `bar_of`'s clip bar, after its others.
    Bar(i64),
}

/// What a file was made of, as `Db::made_of` writes it: its name, what plays
/// (each stretch's VOD, start and end, in microseconds) and its chapters.
type MadeOf = (String, Vec<(i64, i64, i64)>, serde_json::Value);

/// What a clip's file from before a change is of (`Db::made_before`).
#[derive(Debug, Clone, PartialEq)]
pub enum Before {
    /// Cut straight from a VOD: which, from where to where (seconds).
    Range(i64, f64, f64),
    /// Rendered, with this title.
    Title(String),
}

impl Db {
    /// The library's list, VODs and edits, in its order.
    pub fn library_order(&self) -> Result<Vec<LibraryItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT whole_of, id FROM clips WHERE position IS NOT NULL ORDER BY position, whole_of IS NULL, id DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(match r.get::<_, Option<i64>>(0)? {
                Some(vod_id) => LibraryItem::Vod(vod_id),
                None => LibraryItem::Edit(r.get(1)?),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Puts the library's list in the order of `items`.
    pub fn reorder_library(&self, items: &[LibraryItem]) -> Result<()> {
        self.atomically(|db| {
            for (position, item) in items.iter().enumerate() {
                let (sql, id) = match item {
                    LibraryItem::Vod(id) => ("UPDATE clips SET position = ?2 WHERE whole_of = ?1", id),
                    LibraryItem::Edit(id) => ("UPDATE clips SET position = ?2 WHERE id = ?1 AND whole_of IS NULL", id),
                };
                db.conn.execute(sql, params![id, position as i64])?;
            }
            Ok(())
        })
    }

    /// VOD `vod_id`'s own clip (the one over the whole VOD), if the VOD is there.
    pub fn vod_clip(&self, vod_id: i64) -> Result<Option<i64>> {
        Ok(self.conn.query_row("SELECT id FROM clips WHERE whole_of = ?1", [vod_id], |r| r.get(0)).optional()?)
    }

    /// How many pieces of clips use VOD `vod_id` (a source), its own clip's
    /// included; 0 if it's unused, or gone.
    pub fn uses(&self, vod_id: i64) -> Result<i64> {
        Ok(self
            .conn
            .query_row("SELECT pieces FROM vods WHERE id = ?1", [vod_id], |r| r.get(0))
            .optional()?
            .unwrap_or(0))
    }

    /// The sources nothing uses: no entry lists them and no clip holds any
    /// of them. They're erased as they're removed, their rows kept as gone
    /// sources till the app next starts (so what's undone meanwhile still
    /// finds them, holes), and go then.
    pub fn unused_sources(&self) -> Result<Vec<i64>> {
        let mut stmt = self.conn.prepare("SELECT id FROM vods WHERE pieces <= 0 ORDER BY id")?;
        Ok(stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// The sources removed with their videos that clips still use: out of
    /// the list and gone (`set_gone`), their pieces holes. Their erasure may
    /// not have finished, the app quitting first.
    pub fn gone_sources_used(&self) -> Result<Vec<i64>> {
        let mut stmt = self.conn.prepare(
            "SELECT id FROM vods WHERE gone = 1 AND pieces > 0
             AND NOT EXISTS (SELECT 1 FROM clips WHERE clips.whole_of = vods.id) ORDER BY id",
        )?;
        Ok(stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// Takes VOD `vod_id` out of the library's list: its own clip goes, with
    /// its marks and the snippets on its bar. The VOD stays a source while
    /// other clips use it; true if nothing does now.
    pub fn remove_entry(&self, vod_id: i64) -> Result<bool> {
        self.conn.execute("DELETE FROM clips WHERE whole_of = ?1", [vod_id])?;
        Ok(self.uses(vod_id)? <= 0)
    }

    /// Makes VOD `vod_id`'s own clip, over the whole VOD, at the top of the
    /// library's list: as the VOD is added. The clips on its bar have their
    /// files where the VOD's are (`new_clip_as`).
    pub(crate) fn add_vod_clip(&self, vod_id: i64, title: &str) -> Result<i64> {
        let id = self.new_clip(title, Place::Listed)?;
        self.conn.execute("UPDATE clips SET whole_of = ?2 WHERE id = ?1", params![id, vod_id])?;
        let folder = self.conn.query_row("SELECT folder FROM vods WHERE id = ?1", [vod_id], |r| r.get(0))?;
        self.house_clip(id, folder)?;
        self.conn.execute(
            "INSERT INTO items (clip_id, position, kind, vod_id, start, end) VALUES (?1, 0, 'piece', ?2, 0, NULL)",
            params![id, vod_id],
        )?;
        Ok(id)
    }

    /// A new, empty clip titled `title`, where `place` says; its id, one
    /// never given before (`db::MIGRATE_V42`). Every clip, edit and VOD's
    /// own clip is made here.
    pub(crate) fn new_clip(&self, title: &str, place: Place) -> Result<i64> {
        self.new_clip_as(title, place, None)
    }

    /// `new_clip`, under id `old` if that's given and no clip has it: a
    /// deleted clip brought back by undo keeps its id, so what still holds
    /// it (the page, the clip's history) finds it. No other clip can have
    /// been given it (`db::MIGRATE_V42`), and the counter stays past it.
    ///
    /// An edit's files go in a folder of its own (`homes`), so its id is one no
    /// folder there is named for: one may be left from a library this one was
    /// before (its copy from before an upgrade put back). Those of a clip on a
    /// bar go where the bar's edit or VOD has its own.
    fn new_clip_as(&self, title: &str, place: Place, old: Option<i64>) -> Result<i64> {
        let free = |id: i64| -> Result<bool> {
            Ok(self.conn.query_row("SELECT NOT EXISTS (SELECT 1 FROM clips WHERE id = ?1)", [id], |r| r.get(0))?)
        };
        let id: i64 = match old {
            Some(id) if free(id)? => id,
            _ => {
                let sql = "SELECT max(next, (SELECT coalesce(max(id), 0) + 1 FROM clips)) FROM clip_ids";
                let next: i64 = self.conn.query_row(sql, [], |r| r.get(0))?;
                match place {
                    Place::Listed => (next..).find(|&id| !self.files.has_edit_folder(id)).unwrap_or(next),
                    Place::Bar(_) => next,
                }
            }
        };
        match place {
            Place::Listed => self.conn.execute(
                "INSERT INTO clips (id, title, created_at, position)
                 VALUES (?1, ?2, ?3, (SELECT coalesce(min(position), 0) - 1 FROM clips))",
                params![id, title, now()],
            )?,
            Place::Bar(bar_of) => self.conn.execute(
                "INSERT INTO clips (id, title, created_at, bar_of, bar_position)
                 VALUES (?1, ?2, ?3, ?4, (SELECT coalesce(max(bar_position), 0) + 1 FROM clips WHERE bar_of = ?4))",
                params![id, title, now(), bar_of],
            )?,
        };
        let folder = match place {
            Place::Listed => Some(crate::homes::edit_folder(id)),
            Place::Bar(bar_of) => {
                let sql = "SELECT folder FROM clips WHERE id = ?1";
                self.conn.query_row(sql, [bar_of], |r| r.get::<_, Option<String>>(0)).optional()?.flatten()
            }
        };
        self.house_clip(id, folder)?;
        // A clip brought back goes on from the last make it had (`GONE_MAKES`).
        self.conn.execute(
            "INSERT INTO renders (clip_id, make) VALUES (?1, (SELECT make FROM temp.gone_makes WHERE id = ?1))",
            [id],
        )?;
        Ok(id)
    }

    /// Clip `id`, just made, has its files in `folder` (`homes`; none: the
    /// folders all share), before it has any.
    fn house_clip(&self, id: i64, folder: Option<String>) -> Result<()> {
        self.conn.execute("UPDATE clips SET folder = ?2 WHERE id = ?1", params![id, folder])?;
        self.files.set_clip_home(id, folder);
        Ok(())
    }

    /// Every edit (listed clips other than VODs' own), in their order, each
    /// `current` as `edit` says with clips made with `now`.
    pub fn edits(&self, now: ClipEncoding) -> Result<Vec<Edit>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM clips WHERE position IS NOT NULL AND whole_of IS NULL ORDER BY position, id")?;
        let ids: Vec<i64> = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        ids.into_iter().filter_map(|id| self.edit(id, now).transpose()).collect()
    }

    /// Edit `id`; `current` if its file is of it as it is and made as one is
    /// made with `now` (Settings' `clip_encoding`, the caller's to read).
    pub fn edit(&self, id: i64, now: ClipEncoding) -> Result<Option<Edit>> {
        let row = self
            .conn
            .query_row(
                "SELECT c.title, r.status, r.file_ext, r.error, c.revision, r.revision,
                        c.bar_of, (SELECT whole_of FROM clips o WHERE o.id = c.bar_of), r.made_of, r.file_path,
                        r.encoding, r.make
                 FROM clips c JOIN renders r ON r.clip_id = c.id WHERE c.id = ?1",
                [id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, Option<i64>>(5)?,
                        crate::db::ClipBar::of(r.get(6)?, r.get(7)?),
                        r.get::<_, Option<String>>(8)?,
                        r.get::<_, Option<String>>(9)?,
                        r.get::<_, Option<String>>(10)?.and_then(|e| serde_json::from_str(&e).ok()),
                        r.get::<_, Option<i64>>(11)?,
                    ))
                },
            )
            .optional()?;
        let Some((title, status, file_ext, error, revision, rendered, snippet_of, made_of, old, encoding, make)) = row
        else {
            return Ok(None);
        };
        let file_path = crate::db::clip_file_of(&self.files, id, file_ext, make, old);
        let pieces = self.edit_pieces(id)?;
        // Of the edit as it is if made of what it's made of now (a file made
        // before that was recorded: of the revision it was made at), and as
        // clips are made now: Settings › Encoding changed since, it's made
        // again, as a clip is.
        let made_as =
            file_path.as_deref().is_none_or(|f| crate::clips::made_as(std::path::Path::new(f), encoding, now));
        let current = made_as
            && match made_of {
                Some(made) => self.is_made_from(id, &title, &pieces, &made)?,
                None => rendered == Some(revision),
            };
        let ranges: Vec<EditRange> = pieces
            .iter()
            .flat_map(|p| p.spans().into_iter().map(|(start, end)| EditRange { vod_id: p.vod_id, start, end }))
            .collect();
        let mut vod_ids: Vec<i64> = pieces.iter().map(|p| p.vod_id).collect();
        vod_ids.sort_unstable();
        vod_ids.dedup();
        Ok(Some(Edit {
            id,
            title,
            status: ClipStatus::parse(&status),
            file_path,
            error,
            revision,
            current,
            encoding,
            pieces: pieces.len(),
            length: ranges.iter().map(|r| r.end - r.start).sum(),
            vod_ids,
            ranges,
            snippet_of,
        }))
    }

    /// The chapters a file of clip `id` (of `pieces`) has, on its timeline:
    /// each one's start and title ("Chapter n" if it has none).
    pub fn file_chapters(&self, id: i64, pieces: &[EditPiece]) -> Result<Vec<(f64, String)>> {
        Ok(place_marks(pieces, &self.clip_marks(id)?)
            .into_iter()
            .filter(|m| m.kind == "chapter")
            .enumerate()
            .map(|(i, m)| (m.start, m.text.unwrap_or_else(|| format!("Chapter {}", i + 1))))
            .collect())
    }

    /// What a file of clip `id` (titled `title`, of `pieces`) is made of: its
    /// name, what plays (each VOD's stretches, in order, to the microsecond)
    /// and its chapters. A change that leaves this as it was (a highlight, a
    /// cut, a group opened) leaves its file as it is. A clip bar's clip cut
    /// straight from its VOD (`cut_whole`) has neither name nor chapters in
    /// its file: only what plays counts. A piece of a stretch kept of a VOD
    /// removed with its video (`Db::realize_piece`) counts as the stretch of
    /// that VOD it was: it plays the same. A hole, black and silent, counts
    /// as of minus the VOD, so the file isn't taken for one of its footage:
    /// a gone VOD's, and each the app says is one (`EditPiece::hole`).
    pub fn made_of(&self, id: i64, title: &str, pieces: &[EditPiece]) -> Result<String> {
        let mut played = self.pieces_before_kept(pieces)?;
        for (p, is) in played.iter_mut().zip(pieces) {
            if is.hole || self.is_gone(is.vod_id)? {
                p.vod_id = -p.vod_id;
            }
        }
        self.made_playing(id, title, pieces, &played)
    }

    /// Whether a file made of `made` (`made_of`) is of what clip `id` holds
    /// now: of its footage, though that's gone since (the file still has
    /// it), black where that was gone while it still is, and one made before
    /// 0.7.4, for which a kept stretch's piece counted as of the stretch, too.
    pub fn is_made_of(&self, id: i64, made: &str) -> Result<bool> {
        let title: String = self.conn.query_row("SELECT title FROM clips WHERE id = ?1", [id], |r| r.get(0))?;
        self.is_made_from(id, &title, &self.edit_pieces(id)?, made)
    }

    /// `is_made_of`, for clip `id` titled `title`, of `pieces`.
    fn is_made_from(&self, id: i64, title: &str, pieces: &[EditPiece], made: &str) -> Result<bool> {
        Ok(made == self.made_playing(id, title, pieces, &self.played_as(pieces, made)?)?
            || made == self.made_playing(id, title, pieces, pieces)?)
    }

    /// `pieces` as `made_of` says what plays, to compare with `made`, what a
    /// file was made of: one it has black is of minus its VOD, if its footage
    /// is still gone. Only those are looked for, as a file on a slow drive
    /// would hold up the list of edits.
    fn played_as(&self, pieces: &[EditPiece], made: &str) -> Result<Vec<EditPiece>> {
        let plays = serde_json::from_str::<MadeOf>(made).map(|(_, plays, _)| plays).unwrap_or_default();
        let mut played = self.pieces_before_kept(pieces)?;
        // `plays` has a stretch for each piece that plays (`EditPiece::spans`).
        let playing = played.iter_mut().zip(pieces).filter(|(p, _)| !p.spans().is_empty());
        for ((p, is), (vod, ..)) in playing.zip(plays) {
            if vod < 0 && crate::footage::lost(self, is.vod_id) {
                p.vod_id = -p.vod_id;
            }
        }
        Ok(played)
    }

    /// What `made_of` says of clip `id` (titled `title`, of `pieces`), what
    /// plays said as `played` has it.
    fn made_playing(&self, id: i64, title: &str, pieces: &[EditPiece], played: &[EditPiece]) -> Result<String> {
        let us = |t: f64| (t * 1e6).round() as i64;
        let plays: Vec<(i64, i64, i64)> =
            played.iter().flat_map(|p| p.spans().into_iter().map(|(a, b)| (p.vod_id, us(a), us(b)))).collect();
        if self.is_snippet(id)? == Some(true) && cut_whole(pieces) {
            return Ok(serde_json::to_string(&("", plays, ()))?);
        }
        let chapters: Vec<(i64, String)> =
            self.file_chapters(id, pieces)?.into_iter().map(|(start, text)| (us(start), text)).collect();
        Ok(serde_json::to_string(&(title, plays, chapters))?)
    }

    /// Whether clip `id`'s file still plays what the clip does now (what
    /// plays of `made_of`, as `is_made_of` takes it), though its name, its
    /// chapters or how clips are made changed since. One made before what
    /// it's of was recorded is of the revision it was made at.
    pub fn still_plays(&self, id: i64) -> Result<bool> {
        self.still_has(id, 1..2)
    }

    /// What clip `id`'s file is of, if that isn't what the clip plays now
    /// (`still_plays`): the file from before a change it wasn't made again
    /// for. None too for one made before that was recorded.
    pub fn made_before(&self, id: i64) -> Result<Option<Before>> {
        if self.still_plays(id)? {
            return Ok(None);
        }
        let made: Option<String> =
            self.conn.query_row("SELECT made_of FROM renders WHERE clip_id = ?1", [id], |r| r.get(0))?;
        let Some((title, plays, chapters)) = made.and_then(|made| serde_json::from_str::<MadeOf>(&made).ok()) else {
            return Ok(None);
        };
        // One cut straight from its VOD has no chapters said (`made_playing`).
        if !chapters.is_null() {
            return Ok(Some(Before::Title(title)));
        }
        let seconds = |us: i64| us as f64 / 1e6;
        Ok(match plays[..] {
            [(vod, start, end)] => Some(Before::Range(vod.abs(), seconds(start), seconds(end))),
            _ => None,
        })
    }

    /// `still_plays`, with the chapters the clip has now: at most its name
    /// (which no file has in it) or how clips are made changed since.
    pub fn still_plays_with_chapters(&self, id: i64) -> Result<bool> {
        self.still_has(id, 1..3)
    }

    /// Whether `parts` of what clip `id`'s file was made of (`made_of`: its
    /// name, what plays, its chapters) are what they are of the clip now.
    fn still_has(&self, id: i64, parts: std::ops::Range<usize>) -> Result<bool> {
        let (made, rendered, revision): (Option<String>, Option<i64>, i64) = self.conn.query_row(
            "SELECT r.made_of, r.revision, c.revision FROM clips c JOIN renders r ON r.clip_id = c.id WHERE c.id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let Some(made) = made else { return Ok(rendered == Some(revision)) };
        let has =
            |of: &str| Some(serde_json::from_str::<Vec<serde_json::Value>>(of).ok()?.get(parts.clone())?.to_vec());
        // Each way `is_made_from` takes a file for one of the clip as it is.
        let pieces = self.edit_pieces(id)?;
        let now = [
            self.made_playing(id, "", &pieces, &self.played_as(&pieces, &made)?)?,
            self.made_playing(id, "", &pieces, &pieces)?,
        ];
        let Some(made) = has(&made) else { return Ok(false) };
        Ok(now.iter().any(|now| has(now).as_ref() == Some(&made)))
    }

    /// Whether a file made of `made` (`made_of`) plays what a clip of `state`
    /// does, whatever the name and the chapters of either: a piece of a stretch
    /// kept of a VOD as the VOD's, or, as recorded before 0.7.4, as the
    /// stretch's. A file black where a VOD was gone doesn't.
    pub fn plays(&self, state: &EditState, made: &str) -> Result<bool> {
        let Some(made) = plays_of(made) else { return Ok(false) };
        let us = |t: f64| (t * 1e6).round() as i64;
        let of = |state: &EditState| -> Result<Vec<(i64, i64, i64)>> {
            let mut plays = Vec::new();
            for item in &state.items {
                let (Some(vod), Some(start)) = (item.vod_id, item.start) else { continue };
                let end = match item.end {
                    Some(end) => end.seconds(),
                    None => self.vod_duration(vod)?.unwrap_or(0.0),
                };
                plays.extend(spans(start.seconds(), end).into_iter().map(|(a, b)| (vod, us(a), us(b))));
            }
            Ok(plays)
        };
        Ok(of(&self.before_kept(state)?)? == made || of(state)? == made)
    }

    /// What clip `id`'s file is recorded as made of (`set_made_of`), if it is.
    pub fn file_made_of(&self, id: i64) -> Result<Option<String>> {
        let made = self.conn.query_row("SELECT made_of FROM renders WHERE clip_id = ?1", [id], |r| r.get(0));
        Ok(made.optional()?.flatten())
    }

    /// What a file of clip `id` made now would be made of (`made_of`): taken
    /// as its make begins, and recorded with the file (`set_made_of`), so a
    /// change made meanwhile leaves it not current, to be made again.
    pub fn made_of_now(&self, id: i64) -> Result<String> {
        let title: String = self.conn.query_row("SELECT title FROM clips WHERE id = ?1", [id], |r| r.get(0))?;
        self.made_of(id, &title, &self.edit_pieces(id)?)
    }

    /// Records that clip `id`'s file, just made, is of what the clip holds
    /// now (`made_of`).
    pub fn set_made_now(&self, id: i64) -> Result<()> {
        self.set_made_of(id, &self.made_of_now(id)?)
    }

    /// Records what the files of clips cut before that was recorded (`made_of`,
    /// 0.7.0) are of: what each plays, as one ready is of what it plays. So a
    /// change to one undone finds its file is still of it, and keeps it. Only
    /// those cut whole on a VOD's clip bar: a rendered one goes by its
    /// revision, and undo could leave one on an edit's bar ready with another
    /// length's file (till 0.7.1).
    pub fn know_old_cuts(&self) -> Result<()> {
        let old: Vec<i64> = self
            .conn
            .prepare(
                "SELECT c.id FROM clips c JOIN renders r ON r.clip_id = c.id JOIN clips bar ON bar.id = c.bar_of
                 WHERE bar.whole_of IS NOT NULL AND r.status = 'ready' AND r.made_of IS NULL
                   AND r.revision IS NULL AND coalesce(r.file_ext, r.file_path) IS NOT NULL",
            )?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for id in old {
            if cut_whole(&self.edit_pieces(id)?) {
                self.set_made_now(id)?;
            }
        }
        Ok(())
    }

    /// Records that clip `id`'s file was made of `made_of` (`made_of`).
    pub fn set_made_of(&self, id: i64, made_of: &str) -> Result<()> {
        self.conn.execute("UPDATE renders SET made_of = ?2 WHERE clip_id = ?1", params![id, made_of])?;
        Ok(())
    }

    /// A new, empty edit, at the top of the library's list (as new VODs go).
    pub fn add_edit(&self, title: &str) -> Result<Edit> {
        let id = self.new_clip(title, Place::Listed)?;
        // Not rendered: how clips are made doesn't come into it.
        Ok(self.edit(id, ClipEncoding::default())?.expect("just inserted"))
    }

    /// Edit `id`, deleted, in the library again under its own id, empty and
    /// titled `title`: at the top of its list, as a new one goes. For the
    /// redo of what undo took it away with.
    pub fn bring_back_edit(&self, id: i64, title: &str) -> Result<()> {
        self.atomically(|db| {
            let back = db.new_clip_as(title, Place::Listed, Some(id))?;
            anyhow::ensure!(back == id, "That edit is still there.");
            Ok(())
        })
    }

    pub fn rename_edit(&self, id: i64, title: &str) -> Result<()> {
        self.change(id, None, |db| {
            db.conn.execute("UPDATE clips SET title = ?2 WHERE id = ?1", params![id, title])?;
            Ok(())
        })
    }

    /// Whether clip `id` is an edit, as `delete_edit` takes one.
    pub fn is_edit(&self, id: i64) -> Result<bool> {
        let sql = "SELECT EXISTS (SELECT 1 FROM clips WHERE id = ?1 AND position IS NOT NULL AND whole_of IS NULL)";
        Ok(self.conn.query_row(sql, [id], |r| r.get(0))?)
    }

    /// Deletes edit `id`, if it's one (a clip of the library's list, not a
    /// VOD's own nor one on a clip bar); false if it isn't.
    pub fn delete_edit(&self, id: i64) -> Result<bool> {
        let deleted =
            self.conn.execute("DELETE FROM clips WHERE id = ?1 AND position IS NOT NULL AND whole_of IS NULL", [id])?;
        Ok(deleted > 0)
    }

    /// Clip `id`'s pieces at its top level, in order, as the record holds them.
    pub fn piece_rows(&self, clip_id: i64) -> Result<Vec<PieceRow>> {
        let sql = format!(
            "SELECT {PIECE_COLUMNS} FROM items WHERE clip_id = ?1 AND parent IS NULL AND kind = 'piece' ORDER BY position, id"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        Ok(stmt.query_map([clip_id], piece_from_row)?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn piece_row(&self, id: i64) -> Result<Option<PieceRow>> {
        let sql = format!("SELECT {PIECE_COLUMNS} FROM items WHERE id = ?1 AND kind = 'piece'");
        Ok(self.conn.query_row(&sql, [id], piece_from_row).optional()?)
    }

    /// Where piece `row` ends, in seconds: its end, or its VOD's (0 if that
    /// isn't known yet).
    fn piece_end(&self, row: &PieceRow) -> Result<f64> {
        Ok(match row.end {
            Some(end) => end.seconds(),
            None => self.vod_duration(row.vod_id)?.unwrap_or(0.0),
        })
    }

    pub(crate) fn vod_duration(&self, vod_id: i64) -> Result<Option<f64>> {
        Ok(self.conn.query_row("SELECT duration FROM vods WHERE id = ?1", [vod_id], |r| r.get(0)).optional()?.flatten())
    }

    /// Clip `clip_id`'s items in its order: each group followed by what's in
    /// it, depth first.
    pub fn item_rows(&self, clip_id: i64) -> Result<Vec<ItemRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, parent, position, vod_id, start, end, title, origin FROM items
             WHERE clip_id = ?1 ORDER BY position, id",
        )?;
        let all: Vec<ItemRow> = stmt
            .query_map([clip_id], |r| {
                Ok(ItemRow {
                    id: r.get(0)?,
                    parent: r.get(1)?,
                    position: r.get(2)?,
                    vod_id: r.get(3)?,
                    start: r.get::<_, Option<i64>>(4)?.map(Flicks),
                    end: r.get::<_, Option<i64>>(5)?.map(Flicks),
                    title: r.get(6)?,
                    origin: r.get::<_, Option<i64>>(7)?.map(Flicks),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        fn walk(all: &[ItemRow], parent: Option<i64>, out: &mut Vec<ItemRow>) {
            for item in all.iter().filter(|i| i.parent == parent) {
                out.push(item.clone());
                if item.vod_id.is_none() {
                    walk(all, Some(item.id), out);
                }
            }
        }
        let mut out = Vec::with_capacity(all.len());
        walk(&all, None, &mut out);
        Ok(out)
    }

    /// Edit `id`'s pieces, in order (those in groups where the groups are),
    /// in seconds.
    pub fn edit_pieces(&self, id: i64) -> Result<Vec<EditPiece>> {
        let items = self.item_rows(id)?;
        // Each item's group at the top level, if it's in one.
        let mut top: std::collections::HashMap<i64, GroupOf> = std::collections::HashMap::new();
        for item in &items {
            let group = match item.parent {
                None if item.vod_id.is_none() => {
                    Some(GroupOf { id: item.id, title: item.title.clone(), ends: Ends::default() })
                }
                None => None,
                Some(parent) => top.get(&parent).cloned(),
            };
            if let Some(group) = group {
                top.insert(item.id, group);
            }
        }
        let mut out = Vec::new();
        for item in items.iter().filter(|i| i.vod_id.is_some()) {
            let Some(row) = self.piece_row(item.id)? else { continue };
            let vod_title =
                self.conn.query_row("SELECT title FROM vods WHERE id = ?1", [row.vod_id], |r| r.get(0)).optional()?;
            let kept_from = self.kept_from(row.vod_id)?;
            let end = self.piece_end(&row)?;
            out.push(EditPiece {
                id: row.id,
                edit_id: row.clip_id,
                vod_id: row.vod_id,
                start: row.start.seconds(),
                end,
                title: row.title,
                vod_title: vod_title.unwrap_or_default(),
                kept_from: kept_from.map(|(vod_id, start)| KeptFrom { vod_id, start: start.seconds() }),
                hole: false,
                group: top.get(&item.id).cloned(),
            });
        }
        for group in items.iter().filter(|i| i.parent.is_none() && i.vod_id.is_none()) {
            let inside = |p: &EditPiece| p.group.as_ref().is_some_and(|g| g.id == group.id);
            let ends = self.ends(out.iter().filter(|p| inside(p)), &items)?;
            for of in out.iter_mut().filter_map(|p| p.group.as_mut()).filter(|g| g.id == group.id) {
                of.ends = ends;
            }
        }
        Ok(out)
    }

    /// The ends of a clip or a group of `pieces` (`ends_of`), `items` its
    /// clip's: one with an origin is a realized piece.
    fn ends<'a>(
        &self,
        pieces: impl DoubleEndedIterator<Item = &'a EditPiece> + Clone,
        items: &[ItemRow],
    ) -> Result<Ends> {
        let (first, last) = ends_of(pieces, |id| items.iter().any(|i| i.id == id && i.origin.is_some()));
        let outer = |p: &EditPiece| -> Result<OuterEnd> {
            let max = self.vod_duration(p.vod_id)?;
            Ok(OuterEnd { piece: p.id, vod_id: p.vod_id, start: p.start, end: p.end, max })
        };
        Ok(Ends { start: first.map(outer).transpose()?, end: last.map(outer).transpose()? })
    }

    /// Clip `id`'s ends, as resizing its pill on a clip bar moves them.
    pub fn clip_ends(&self, id: i64) -> Result<Ends> {
        self.ends(self.edit_pieces(id)?.iter(), &self.item_rows(id)?)
    }

    /// Puts a copy of clip `from` (a snippet, or another listed clip) in
    /// clip `into` as a group, at `index` of its top level (or last): its
    /// items as they are, with ids of their own, titled as `from` is. It's
    /// the group's own from then on: changing `from` changes nothing here.
    pub fn add_group(&self, into: i64, from: i64, index: Option<usize>) -> Result<i64> {
        let state = self.edit_state(from)?.context("That clip is gone.")?;
        anyhow::ensure!(into != from, "A clip can't go inside itself.");
        // Its chapters and highlights that show in it come too, on the same
        // moments (cuts are where its own stretches were, not its).
        let marks = self.clip_marks(from)?;
        let shown: Vec<MarkAt> = place_marks(&self.edit_pieces(from)?, &marks)
            .iter()
            .filter(|m| m.kind != "cut")
            .filter_map(|m| marks.iter().find(|(id, _)| *id == m.id).map(|(_, at)| at.clone()))
            .collect();
        self.change(into, None, |db| db.insert_group(into, &EditState { marks: shown, ..state }, index))
    }

    /// Puts what `state` holds in clip `into` as a group titled as it is, at
    /// `index` of its top level (or last), with `state`'s marks: a clip
    /// dropped in (`add_group`), or one pasted (`Db::paste`). Not a change of
    /// its own: the caller's. The group's id.
    pub(crate) fn insert_group(&self, into: i64, state: &EditState, index: Option<usize>) -> Result<i64> {
        // Before its footage is in: a mark left from the clip put in before
        // and taken out is not the clip's own, and this one's name wins.
        let playing = self.marks_playing(into)?;
        self.conn.execute(
            "INSERT INTO items (clip_id, position, kind, title) VALUES (?1, 0, 'group', ?2)",
            params![into, state.title],
        )?;
        let group = self.conn.last_insert_rowid();
        self.insert_items(into, state, Some(group))?;
        self.bring_marks(into, &state.marks, &playing)?;
        self.place(into, group, index)?;
        Ok(group)
    }

    /// Inserts `state`'s items in clip `into`, with ids of their own, those
    /// at its top level in group `parent` (None: at the clip's top level,
    /// unplaced, for the caller to `place`). Its marks aren't; the new
    /// top-level items' ids, in order.
    pub(crate) fn insert_items(&self, into: i64, state: &EditState, parent: Option<i64>) -> Result<Vec<i64>> {
        let mut ids: Vec<i64> = Vec::with_capacity(state.items.len());
        let mut top = Vec::new();
        for (i, item) in state.items.iter().enumerate() {
            let within = item.parent.map_or(parent, |p| ids.get(p).copied());
            let position = state.items[..i].iter().filter(|o| o.parent == item.parent).count() as i64;
            self.conn.execute(
                "INSERT INTO items (clip_id, parent, position, kind, vod_id, start, end, title, origin)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    into,
                    within,
                    position,
                    if item.vod_id.is_some() { "piece" } else { "group" },
                    item.vod_id,
                    item.start.map(|f| f.0),
                    item.end.map(|f| f.0),
                    item.title,
                    item.origin.map(|f| f.0)
                ],
            )?;
            let id = self.conn.last_insert_rowid();
            ids.push(id);
            if item.parent.is_none() {
                top.push(id);
            }
        }
        Ok(top)
    }

    /// Puts `start`..`end` of VOD `vod_id` in clip `into` as a group titled
    /// `title`, holding it as one piece, at `index` of its top level (or
    /// last), with the VOD's chapters and highlights there: a highlight goes
    /// in as a clip's pill does, one band named for it. The one that begins
    /// the stretch comes though it was removed from `into`: put in by itself,
    /// it's asked for again. The group's id.
    pub fn add_stretch_group(
        &self,
        into: i64,
        vod_id: i64,
        (start, end): (f64, f64),
        title: &str,
        index: Option<usize>,
    ) -> Result<i64> {
        self.vod(vod_id)?.context("That VOD is gone.")?;
        let (start, end) = self.within_vod(vod_id, start, end)?;
        self.change(into, None, |db| {
            db.conn.execute(
                "INSERT INTO items (clip_id, position, kind, title) VALUES (?1, 0, 'group', ?2)",
                params![into, title],
            )?;
            let group = db.conn.last_insert_rowid();
            let piece = db.insert_piece(into, vod_id, (start, end), title)?;
            db.conn.execute("UPDATE items SET parent = ?2 WHERE id = ?1", params![piece, group])?;
            let mut asked = HashSet::new();
            for m in db.vod_marks_in(vod_id, start, end)?.iter().filter(|m| m.kind == "highlight" && m.at == start) {
                asked.insert(db.mark_of(m)?);
            }
            for (id, m) in db.clip_marks_in("removed_marks", into)? {
                if asked.contains(&db.mark_of(&m)?) {
                    db.conn.execute("DELETE FROM removed_marks WHERE id = ?1", [id])?;
                }
            }
            db.copy_vod_marks(into, vod_id, start, end)?;
            db.place(into, group, index)?;
            Ok(group)
        })
    }

    /// Clip `id`'s own marks, with their ids, in the order they were made at,
    /// each with which of its VOD's it's a copy of (`COPY_OF`).
    pub fn clip_marks(&self, id: i64) -> Result<Vec<(i64, MarkAt)>> {
        self.clip_marks_in("marks", id)
    }

    /// `clip_marks`, of `table`: `marks`, or `removed_marks`.
    pub(crate) fn clip_marks_in(&self, table: &str, id: i64) -> Result<Vec<(i64, MarkAt)>> {
        let detail = MARK_DETAIL_COLUMNS.replace("imported_as", COPY_OF);
        let mut stmt = self.conn.prepare(&format!(
            "SELECT m.id, m.vod_id, m.kind, m.at, m.text, {detail} FROM {table} m WHERE m.clip_id = ?1 ORDER BY m.at, m.id"
        ))?;
        let rows = stmt.query_map([id], |r| {
            let at = MarkAt {
                vod_id: r.get(1)?,
                kind: r.get(2)?,
                at: Flicks(r.get(3)?),
                text: r.get(4)?,
                detail: mark_detail(r, 5)?,
            };
            Ok((r.get(0)?, at))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Those of clip `id`'s marks that show on its timeline (`place_marks`);
    /// the others are left from footage taken out of it.
    pub(crate) fn marks_showing(&self, id: i64) -> Result<HashSet<i64>> {
        let marks = self.clip_marks(id)?;
        if marks.is_empty() {
            return Ok(HashSet::new());
        }
        Ok(place_marks(&self.edit_pieces(id)?, &marks).into_iter().map(|m| m.id).collect())
    }

    /// Those of clip `id`'s marks whose moments play in it: not a chapter
    /// that only shows where its VOD's next piece begins, its own footage
    /// taken out.
    pub(crate) fn marks_playing(&self, id: i64) -> Result<HashSet<i64>> {
        let marks = self.clip_marks(id)?;
        if marks.is_empty() {
            return Ok(HashSet::new());
        }
        let pieces = self.edit_pieces(id)?;
        let plays = |m: &MarkAt| {
            let t = m.at.seconds();
            pieces.iter().any(|p| p.vod_id == m.vod_id && p.spans().iter().any(|&(a, b)| t >= a && t < b))
        };
        Ok(marks.iter().filter(|(_, m)| plays(m)).map(|(id, _)| *id).collect())
    }

    /// The chapters and highlights of its VODs removed from clip `id`, each
    /// where it would show on the clip's timeline (`place_marks`), those that
    /// would: what `put_back_removed` puts back. Not one the clip has again (an
    /// older version, which doesn't know of these, brings it with its footage).
    pub fn removed_marks(&self, id: i64) -> Result<Vec<crate::db::Mark>> {
        let removed = self.clip_marks_in("removed_marks", id)?;
        if removed.is_empty() {
            return Ok(Vec::new());
        }
        let mut have = HashSet::new();
        let have_marks = self.clip_marks(id)?;
        for (_, m) in &have_marks {
            have.insert(self.mark_of(m)?);
        }
        let mut gone = Vec::with_capacity(removed.len());
        for (mark, m) in removed {
            if !have.contains(&self.mark_of(&m)?) {
                gone.push((mark, m));
            }
        }
        let shown = place_marks(&self.edit_pieces(id)?, &among(&gone, &have_marks));
        Ok(shown.into_iter().filter(|m| m.id < 0).map(|m| crate::db::Mark { id: -m.id, ..m }).collect())
    }

    /// Puts back in clip `id`, as they were, its VODs' chapters and highlights
    /// removed from it that would show there (`removed_marks`).
    pub fn put_back_removed(&self, id: i64) -> Result<()> {
        self.change(id, None, |db| {
            for m in db.removed_marks(id)? {
                db.conn.execute(
                    &format!(
                        "INSERT INTO marks ({MARK_COLUMNS}) SELECT {MARK_COLUMNS} FROM removed_marks WHERE id = ?1"
                    ),
                    [m.id],
                )?;
                db.conn.execute("DELETE FROM removed_marks WHERE id = ?1", [m.id])?;
            }
            Ok(())
        })
    }

    /// Puts a mark on clip `clip`, on VOD `vod_id`'s moment `at` (seconds of
    /// it), as a change to the clip; its id.
    pub fn add_clip_mark(&self, clip: i64, vod_id: i64, kind: &str, at: f64, text: Option<&str>) -> Result<i64> {
        self.change(clip, None, |db| db.insert_mark(clip, vod_id, kind, Flicks::from_seconds(at), text))
    }

    /// Makes `from`..`to` of edit `edit`'s timeline a clip on its clip bar
    /// (only dragged out, unless `shown`): the pieces that play there, and
    /// the edit's chapters and highlights in it, copied.
    /// A clip there already of exactly that stretch is given instead (C
    /// pressed twice), put on the bar if `shown` and it was only dragged out.
    /// Of a clip that's on a clip bar, the bar is that one (`bar_for`).
    pub fn add_edit_clip(&self, edit: i64, from: f64, to: f64, title: &str, shown: bool) -> Result<crate::db::Clip> {
        self.check_edit_span(edit, from, to)?;
        let pieces = self.edit_pieces(edit)?;
        let parts = stretch_pieces(&pieces, from, to);
        if parts.is_empty() {
            bail!("Nothing of the edit plays there.");
        }
        let bar = self.bar_for(edit)?;
        if let Some(clip) = self.bar_clip_of(edit, &parts)? {
            if shown && !clip.shown {
                self.show_clip(clip.id)?;
            }
            return Ok(self.clip(clip.id)?.expect("on the bar"));
        }
        let inside = self.marks_inside(edit, &pieces, from, to)?;
        let add = |db: &Db| {
            let id = db.new_clip(title, Place::Bar(bar))?;
            db.conn.execute("UPDATE clips SET shown = ?2 WHERE id = ?1", params![id, shown])?;
            for (i, p) in parts.iter().enumerate() {
                let range = (Flicks::from_seconds(p.start), Flicks::from_seconds(p.end));
                let piece = db.insert_piece(id, p.vod_id, range, &p.title)?;
                db.conn.execute("UPDATE items SET position = ?2 WHERE id = ?1", params![piece, i as i64])?;
            }
            for m in &inside {
                db.insert_mark_with(id, m.vod_id, &m.kind, m.at, m.text.as_deref(), &m.detail)?;
            }
            Ok(id)
        };
        let id = if shown { self.change(bar, None, add)? } else { self.atomically(add)? };
        Ok(self.clip(id)?.expect("just inserted"))
    }

    /// The clip bar that a clip made of a stretch of `edit` goes on: the
    /// edit's own. A clip that's on a clip bar has none of its own (open in
    /// the editor, it has a way back to the bar it's on and no bar under it),
    /// so its stretches' go on that one, a VOD's or an edit's.
    pub(crate) fn bar_for(&self, edit: i64) -> Result<i64> {
        let sql = "SELECT bar_of FROM clips WHERE id = ?1";
        let on: Option<i64> = self.conn.query_row(sql, [edit], |r| r.get(0)).optional()?.flatten();
        Ok(on.unwrap_or(edit))
    }

    /// Clip `clip`'s chapters and highlights (of `pieces`, its pieces) whose
    /// moments play in `from`..`to` of its timeline: what a stretch of it
    /// made a clip, or copied, brings. A mark a hair before `from` is at it,
    /// and one a hair before `to` is past it: a join is a sum of lengths, and
    /// a frame's time on it comes out a hair to either side.
    pub(crate) fn marks_inside(&self, clip: i64, pieces: &[EditPiece], from: f64, to: f64) -> Result<Vec<MarkAt>> {
        let marks = self.clip_marks(clip)?;
        Ok(place_marks(pieces, &marks)
            .iter()
            .filter(|m| m.kind != "cut" && m.start >= from - 1e-6 && m.start < to - 1e-6)
            .filter_map(|m| marks.iter().find(|(id, _)| *id == m.id).map(|(_, at)| at.clone()))
            .collect())
    }

    /// The clip on edit `edit`'s clip bar of exactly what plays from `from`
    /// to `to` of its timeline, if there's one (`add_edit_clip` gives it).
    pub fn edit_clip_of(&self, edit: i64, from: f64, to: f64) -> Result<Option<crate::db::Clip>> {
        let parts = stretch_pieces(&self.edit_pieces(edit)?, from, to);
        if parts.is_empty() {
            return Ok(None);
        }
        self.bar_clip_of(edit, &parts)
    }

    /// The clip on VOD `vod_id`'s clip bar (in it, or only dragged out) listed
    /// at exactly `start`..`end` seconds of it, its end cut at the VOD's
    /// (`vod_span`), if there's one: its first piece's stretch, whatever the
    /// editor changed after it (a piece added), as the page finds it
    /// (clips.svelte.ts `find`). The app gives it (C on its stretch), as
    /// `edit_clip_of` for an edit. Not one deleted (`hold_clip`).
    /// Nor one only dragged out that plays more than it's listed at (several
    /// stretches of a clip open in the editor, `add_edit_clip`): nobody's
    /// changed that one, it was made of more.
    pub fn vod_clip_of(&self, vod_id: i64, start: f64, end: f64) -> Result<Option<crate::db::Clip>> {
        Ok(self.vod_clips_at(vod_id, start, end)?.into_iter().find(|c| c.shown || c.plain))
    }

    /// The clip on VOD `vod_id`'s clip bar (in it, or only dragged out) that
    /// plays just `start`..`end` seconds of it, its end cut at the VOD's: one
    /// piece as it came, as `add_clip` makes it (`Clip::plain`).
    /// The app gives it for a stretch dragged from a VOD, the one shown or a
    /// piece of an edit, whose file has to be just that stretch of its footage.
    pub fn vod_clip_playing(&self, vod_id: i64, start: f64, end: f64) -> Result<Option<crate::db::Clip>> {
        Ok(self.vod_clips_at(vod_id, start, end)?.into_iter().find(|c| c.plain))
    }

    /// The clips on VOD `vod_id`'s clip bar listed at `start`..`end` seconds of
    /// it (`vod_clip_of`), in the bar's order, those on it before those off it
    /// (one cut, its paste on the bar), but those held for an undo
    /// (`hold_clip`): one query.
    fn vod_clips_at(&self, vod_id: i64, start: f64, end: f64) -> Result<Vec<crate::db::Clip>> {
        let (start, end) = self.vod_span(vod_id, start, end)?;
        let sql = format!(
            "SELECT {CLIP_COLUMNS} FROM clips c {CLIP_JOIN}
             WHERE c.bar_of = (SELECT id FROM clips WHERE whole_of = ?1)
               AND abs(i.start - ?2) < ?4 AND abs(i.end - ?3) < ?4
               AND c.id NOT IN (SELECT id FROM temp.held_clips)
             ORDER BY c.shown DESC, c.bar_position, c.id"
        );
        let (start, end, near) =
            (Flicks::from_seconds(start).0, Flicks::from_seconds(end).0, Flicks::from_seconds(0.001).0);
        let mut stmt = self.conn.prepare(&sql)?;
        let clips = stmt.query_map(params![vod_id, start, end, near], |r| crate::db::clip_from_row(r, &self.files))?;
        Ok(clips.collect::<rusqlite::Result<_>>()?)
    }

    /// The clip on the clip bar of edit `edit`'s stretches (`bar_for`) that
    /// plays just what `parts` of it do. A clip that's on that bar, asked
    /// for all of itself, is that clip, whatever else there plays the same
    /// (one pasted beside it, renamed since). Else of several (one pasted
    /// beside itself), one that's shown before one that isn't (cut).
    fn bar_clip_of(&self, edit: i64, parts: &[StretchPiece]) -> Result<Option<crate::db::Clip>> {
        let near = |a: f64, b: f64| (a - b).abs() < 0.001;
        let same_spans = |a: &[(f64, f64)], b: &[(f64, f64)]| {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| near(x.0, y.0) && near(x.1, y.1))
        };
        let mut hidden = None;
        let mut clips = self.clips_to_give(self.bar_for(edit)?)?;
        clips.sort_by_key(|clip| clip.id != edit);
        for clip in clips {
            let pieces = self.edit_pieces(clip.id)?;
            let same = pieces.len() == parts.len()
                && pieces
                    .iter()
                    .zip(parts)
                    .all(|(p, s)| p.vod_id == s.vod_id && same_spans(&p.spans(), &spans(s.start, s.end)));
            if same {
                if clip.shown || clip.id == edit {
                    return Ok(Some(clip));
                }
                hidden = hidden.or(Some(clip));
            }
        }
        Ok(hidden)
    }

    /// A clip on listed clip `bar`'s clip bar, made anew as `state` has it
    /// (undo bringing back one an edit's change took away); its id.
    pub fn add_bar_clip(&self, bar: i64, state: &EditState) -> Result<i64> {
        self.bring_back_bar_clip(bar, None, state)
    }

    /// `add_bar_clip` for a clip undo brings back: under its own id, `old`,
    /// if no clip has it (`new_clip_as`), else a new one; its id.
    pub fn bring_back_bar_clip(&self, bar: i64, old: Option<i64>, state: &EditState) -> Result<i64> {
        self.change(bar, None, |db| {
            let id = db.new_clip_as(&state.title, Place::Bar(bar), old)?;
            db.restore_edit(id, state)?;
            Ok(id)
        })
    }

    /// Moves clips `ids` (in their order) of listed clip `bar`'s clip bar to
    /// just after its clip `after`; where they are if `after` isn't there.
    /// Part of a change (`change`), as the paste is.
    pub fn place_after_on_bar(&self, bar: i64, ids: &[i64], after: i64) -> Result<()> {
        let mut order: Vec<i64> =
            self.bar_clips(bar)?.into_iter().map(|c| c.id).filter(|id| !ids.contains(id)).collect();
        let Some(at) = order.iter().position(|&id| id == after) else { return Ok(()) };
        order.splice(at + 1..at + 1, ids.iter().copied());
        self.order_bar(&order)
    }

    /// Moves clip `id` of listed clip `bar`'s clip bar to its end. Part of a
    /// change (`change`).
    fn last_on_bar(&self, bar: i64, id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE clips SET bar_position = (SELECT max(bar_position) + 1 FROM clips WHERE bar_of = ?2) WHERE id = ?1",
            params![id, bar],
        )?;
        Ok(())
    }

    /// Puts clips `ids` of one clip bar in that order (undo putting a bar
    /// back as it was). Part of a change (`change`).
    pub fn order_bar(&self, ids: &[i64]) -> Result<()> {
        for (i, id) in ids.iter().enumerate() {
            self.conn
                .execute("UPDATE clips SET bar_position = ?2 WHERE id = ?1", rusqlite::params![id, i as i64 + 1])?;
        }
        Ok(())
    }

    /// Puts `items` in edit `edit`, one after another in their order, where
    /// `onto` says, as one change (all of them, or none if one can't go):
    /// several things picked, dropped on the edit or added from a menu. On
    /// its timeline each is a piece (a clip of an edit's clip bar, a group);
    /// on its clip bar each is a clip of its own, and one already there is
    /// left as it is. A stretch of the edit whose clip is off the bar (only
    /// dragged out, or cut) is that clip, shown. The clips put on the bar,
    /// made or shown, in order.
    pub fn put(&self, edit: i64, items: &[Put], onto: Onto) -> Result<Vec<i64>> {
        self.revision(edit)?.context("That edit is gone.")?;
        self.atomically(|db| {
            let mut made = Vec::new();
            // Where the next one goes on the timeline: after those put so far.
            let mut index = match onto {
                Onto::Timeline(index) => index,
                Onto::Bar => None,
            };
            // What the stretches of the edit's own timeline play, read before
            // anything goes in and moves what's after it: each is what it was
            // when it was picked. (Their marks are in it already.)
            let of_its_own = |item: &Put| match item {
                Put::Span { clip, .. } if *clip == edit && onto != Onto::Bar => {
                    db.put_parts(item).map(|(title, parts, _)| Some((title, parts, Some(Vec::new()))))
                }
                _ => Ok(None),
            };
            let own = items.iter().map(of_its_own).collect::<Result<Vec<_>>>()?;
            for (item, own) in items.iter().zip(own) {
                match (item, onto) {
                    (Put::Clip { id }, Onto::Timeline(_)) => {
                        db.add_group(edit, *id, index)?;
                        index = index.map(|i| i + 1);
                    }
                    (Put::Clip { id }, Onto::Bar) => {
                        let clip = db.clip(*id)?.context("That clip is gone.")?;
                        if clip.bar != Some(crate::db::ClipBar::Edit { id: edit }) {
                            let state = db.edit_state(clip.id)?.context("That clip is gone.")?;
                            made.push(db.add_bar_clip(edit, &state)?);
                        }
                    }
                    (Put::Highlight { vod_id, start, end, title }, Onto::Timeline(_)) => {
                        db.add_stretch_group(edit, *vod_id, (*start, *end), title, index)?;
                        index = index.map(|i| i + 1);
                    }
                    (Put::Span { clip, from, to }, _) if *clip == edit && onto == Onto::Bar => {
                        // One on the bar already is left as it is; one off it
                        // is given, shown (`add_edit_clip`), and goes last as
                        // one made does.
                        let had = db.edit_clip_of(edit, *from, *to)?;
                        if had.as_ref().is_none_or(|had| !had.shown) {
                            let title = db.span_title(edit, *from, *to)?;
                            let id = db.add_edit_clip(edit, *from, *to, &title, true)?.id;
                            if had.is_some() {
                                db.last_on_bar(db.bar_for(edit)?, id)?;
                            }
                            made.push(id);
                        }
                    }
                    _ => {
                        let (title, parts, marks) = own.map_or_else(|| db.put_parts(item), Ok)?;
                        if onto == Onto::Bar {
                            made.push(db.add_parts_clip(edit, &title, &parts, marks.as_deref())?);
                        } else {
                            db.add_parts(edit, &parts, marks.as_deref(), index)?;
                            index = index.map(|i| i + parts.len());
                        }
                    }
                }
            }
            Ok(made)
        })
    }

    /// What `item` (not a clip of an edit's clip bar) plays, as pieces, and
    /// its name: a stretch's own or for what's said at its start, a VOD's title.
    /// Then the marks it brings, of an edit's timeline (`marks_inside`); None
    /// is those of its VOD.
    pub(crate) fn put_parts(&self, item: &Put) -> Result<(String, Vec<StretchPiece>, Option<Vec<MarkAt>>)> {
        let part = |vod_id, start, end, title: &str| StretchPiece { vod_id, start, end, title: title.to_string() };
        Ok(match item {
            Put::Range { vod_id, start, end, title } => {
                self.vod(*vod_id)?.context("That VOD is gone.")?;
                let title = match title {
                    Some(title) => title.clone(),
                    None => crate::clips::title(&self.words_between(*vod_id, *start, *end)?, *start),
                };
                (title.clone(), vec![part(*vod_id, *start, *end, &title)], None)
            }
            Put::Highlight { vod_id, start, end, title } => {
                self.vod(*vod_id)?.context("That VOD is gone.")?;
                (title.clone(), vec![part(*vod_id, *start, *end, title)], None)
            }
            Put::Vod { id } => {
                let vod = self.vod(*id)?.context("That VOD is gone.")?;
                let end =
                    vod.info.duration.with_context(|| format!("How long “{}” is isn't known yet.", vod.info.title))?;
                (vod.info.title.clone(), vec![part(*id, 0.0, end, &vod.info.title)], None)
            }
            Put::Span { clip, from, to } => {
                self.check_edit_span(*clip, *from, *to)?;
                let pieces = self.edit_pieces(*clip)?;
                let parts = stretch_pieces(&pieces, *from, *to);
                anyhow::ensure!(!parts.is_empty(), "Nothing of the edit plays there.");
                let marks = self.marks_inside(*clip, &pieces, *from, *to)?;
                (self.span_title(*clip, *from, *to)?, parts, Some(marks))
            }
            Put::Clip { .. } => unreachable!("a clip is put as a group or a copy"),
        })
    }

    /// The name for `from`..`to` of clip `clip`'s timeline made a clip: what's
    /// said at its start.
    pub fn span_title(&self, clip: i64, from: f64, to: f64) -> Result<String> {
        self.check_edit_span(clip, from, to)?;
        let parts = stretch_pieces(&self.edit_pieces(clip)?, from, to);
        let first = parts.first().context("Nothing of the edit plays there.")?;
        Ok(crate::clips::title(&self.words_between(first.vod_id, first.start, first.end)?, first.start))
    }

    /// Puts `parts` in clip `clip` as pieces, in order, from `index` of its
    /// top level (or last), with `marks`, or (None) the chapters and highlights
    /// of their VODs in them.
    fn add_parts(
        &self,
        clip: i64,
        parts: &[StretchPiece],
        marks: Option<&[MarkAt]>,
        index: Option<usize>,
    ) -> Result<()> {
        self.change(clip, None, |db| {
            // Before they're in, as a group's (`insert_group`).
            let playing = db.marks_playing(clip)?;
            for (i, p) in parts.iter().enumerate() {
                let (start, end) = db.within_vod(p.vod_id, p.start, p.end)?;
                let new = db.insert_piece(clip, p.vod_id, (start, end), &p.title)?;
                if marks.is_none() {
                    db.copy_vod_marks(clip, p.vod_id, start, end)?;
                }
                db.place(clip, new, index.map(|n| n + i))?;
            }
            db.bring_marks(clip, marks.unwrap_or_default(), &playing)
        })
    }

    /// A clip on listed clip `bar`'s clip bar titled `title`, of `parts` in
    /// order, with the marks `add_parts` gives them; its id.
    fn add_parts_clip(&self, bar: i64, title: &str, parts: &[StretchPiece], marks: Option<&[MarkAt]>) -> Result<i64> {
        self.change(bar, None, |db| {
            let id = db.new_clip(title, Place::Bar(bar))?;
            db.add_parts(id, parts, marks, None)?;
            Ok(id)
        })
    }

    /// VOD `vod_id`'s lines that a clip of `pieces` plays some of, for
    /// `clip_segments` and `clip_cues` to place: not all of a long VOD's for
    /// an edit of a minute of it. Without `every_word`, only a line that an
    /// end of a piece cuts has its words, which say what of it is shown;
    /// another's, whose text is, are left out.
    pub fn segments_played(&self, vod_id: i64, pieces: &[EditPiece], every_word: bool) -> Result<Vec<Segment>> {
        let mut spans: Vec<(f64, f64)> =
            pieces.iter().filter(|p| p.vod_id == vod_id).flat_map(EditPiece::spans).collect();
        let mut ends: Vec<f64> = spans.iter().flat_map(|&(from, to)| [from, to]).collect();
        ends.sort_by(f64::total_cmp);
        let (Some(&first), Some(&last)) = (ends.first(), ends.last()) else { return Ok(Vec::new()) };
        // Each span with the furthest end of those begun by its start: the
        // last one begun before a line ends says whether any plays some of it.
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut furthest = f64::MIN;
        for (_, to) in &mut spans {
            furthest = furthest.max(*to);
            *to = furthest;
        }
        let plays = |start: f64, end: f64| {
            let begun = spans.partition_point(|&(from, _)| from < end);
            begun > 0 && spans[begun - 1].1 > start
        };
        // (With `segment_shown`'s leeway.)
        let cut = |start: f64, end: f64| {
            ends.get(ends.partition_point(|&at| at <= start + 1e-6)).is_some_and(|&at| at < end - 1e-6)
        };
        let mut stmt = self.conn.prepare(
            "SELECT start, end, text, words FROM segments
             WHERE vod_id = ?1 AND start < ?2 AND end > ?3 ORDER BY start",
        )?;
        let mut rows = stmt.query(params![vod_id, last, first])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let (start, end) = (r.get(0)?, r.get(1)?);
            if plays(start, end) {
                let wanted = every_word || cut(start, end);
                let words = if wanted { serde_json::from_str(r.get_ref(3)?.as_str()?)? } else { Vec::new() };
                out.push(Segment { start, end, text: r.get(2)?, words });
            }
        }
        Ok(out)
    }

    /// For each stretch (`from`, `to`: seconds of edit `edit`'s timeline),
    /// the first `cap` chat messages of what plays there and how many it
    /// has: each piece's VOD's chat where it plays, at its time in the edit.
    pub fn edit_chat_windows(
        &self,
        edit: i64,
        ranges: &[(f64, f64)],
        cap: usize,
    ) -> Result<Vec<crate::db::ChatWindow>> {
        let pieces = self.edit_pieces(edit)?;
        let mut platforms = std::collections::HashMap::new();
        let mut out = Vec::with_capacity(ranges.len());
        for &(from, to) in ranges {
            let mut messages = Vec::new();
            let mut total = 0;
            let mut had: Vec<(i64, f64, f64)> = Vec::new();
            for span in played(&pieces) {
                let (s, e) = (from.max(span.at), to.min(span.end()));
                if e <= s {
                    continue;
                }
                let vod = span.piece.vod_id;
                let (src, end) = (span.from + s - span.at, span.from + e - span.at);
                // A moment played twice in the window: its messages once, where first played.
                let mut new = vec![(src, end)];
                for &(_, a, b) in had.iter().filter(|(of, ..)| *of == vod) {
                    let apart = new.iter().flat_map(|&(from, to)| [(from, to.min(a)), (from.max(b), to)]);
                    new = apart.filter(|(from, to)| from < to).collect();
                }
                had.push((vod, src, end));
                if let std::collections::hash_map::Entry::Vacant(e) = platforms.entry(vod) {
                    e.insert(self.vod(vod)?.map(|v| v.info.platform));
                }
                for w in self.chat_windows(vod, &new, cap)? {
                    total += w.total;
                    for mut m in w.messages {
                        m.time = s + m.time - src;
                        m.platform = platforms[&vod].clone();
                        m.vod_id = Some(vod);
                        messages.push(m);
                    }
                }
            }
            messages.truncate(cap);
            out.push(crate::db::ChatWindow { messages, total });
        }
        Ok(out)
    }

    /// Edit `edit`'s chat events (subs, gifts, tips) where they play, on its
    /// timeline, in order: each piece's VOD's, from the stretches it plays.
    pub fn edit_chat_events(&self, edit: i64) -> Result<Vec<crate::db::ChatLine>> {
        let pieces = self.edit_pieces(edit)?;
        let mut known: std::collections::HashMap<i64, (Vec<crate::db::ChatLine>, Option<String>)> =
            std::collections::HashMap::new();
        let mut out = Vec::new();
        for Played { piece, from: a, to: b, at } in played(&pieces) {
            if let std::collections::hash_map::Entry::Vacant(e) = known.entry(piece.vod_id) {
                e.insert((self.chat_events(piece.vod_id)?, self.vod(piece.vod_id)?.map(|v| v.info.platform)));
            }
            let (events, platform) = &known[&piece.vod_id];
            for event in events.iter().filter(|e| e.time >= a && e.time < b) {
                let mut event = event.clone();
                event.time = at + event.time - a;
                event.platform = platform.clone();
                event.vod_id = Some(piece.vod_id);
                out.push(event);
            }
        }
        out.sort_by(|a, b| a.time.total_cmp(&b.time));
        Ok(out)
    }

    /// How many chat messages play in each of `bins` equal stretches of
    /// edit `edit`'s timeline (`duration` seconds), and in all: each piece's
    /// VOD's chat where it plays.
    pub fn edit_chat_histogram(&self, edit: i64, duration: f64, bins: usize) -> Result<(u32, Vec<u32>)> {
        let mut out = vec![0u32; bins];
        let mut count = 0;
        // Counted even before the length is known (an edit just opened):
        // the count says whether it has chat at all.
        let binned = duration > 0.0 && bins > 0;
        let mut stmt = self.conn.prepare("SELECT time FROM chat WHERE vod_id = ?1 AND time >= ?2 AND time < ?3")?;
        let pieces = self.edit_pieces(edit)?;
        for Played { piece, from: a, to: b, at } in played(&pieces) {
            for time in stmt.query_map(params![piece.vod_id, a, b], |r| r.get::<_, f64>(0))? {
                let t = at + time? - a;
                if binned {
                    out[((t / duration * bins as f64) as usize).min(bins - 1)] += 1;
                }
                count += 1;
            }
        }
        Ok((count, out))
    }

    /// Moves mark `id` of an edit to VOD `vod_id`'s moment `at` (seconds of
    /// it), as `changing_mark`, a highlight whole and the user's from then on
    /// (`put_mark_at`); false if it's gone.
    pub fn move_mark_to(&self, id: i64, vod_id: i64, at: f64) -> Result<bool> {
        self.changing_mark(id, |db, pieces| {
            // No earlier than what plays it there begins: a highlight stopped
            // by its VOD's end would show nowhere before that.
            let there = played(pieces).find(|s| s.piece.vod_id == vod_id && s.from <= at && at < s.to);
            db.put_mark_at(id, vod_id, at, there.map_or(at, |s| s.from))
        })
    }

    /// Takes mark `id` out of an edit, as `changing_mark`; false if it's gone.
    pub fn remove_edit_mark(&self, id: i64) -> Result<bool> {
        self.changing_mark(id, |db, _| db.delete_mark(id))
    }

    /// Runs `f`, which moves mark `id` of an edit (its pieces given) or takes
    /// it out, as one change. The chapters that would only show with it gone
    /// go too: their footage is, and one of them would stand where a chapter
    /// was just taken off the start of a piece (`place_marks`), then the next
    /// as that's taken off. False, and nothing done, if the mark's gone.
    fn changing_mark(&self, id: i64, f: impl FnOnce(&Db, &[EditPiece]) -> Result<()>) -> Result<bool> {
        let clip = self.conn.query_row("SELECT clip_id FROM marks WHERE id = ?1", [id], |r| r.get(0)).optional()?;
        let Some(clip) = clip else { return Ok(false) };
        self.change(clip, None, |db| {
            let pieces = db.edit_pieces(clip)?;
            let shown = || -> Result<Vec<i64>> {
                Ok(place_marks(&pieces, &db.clip_marks(clip)?).into_iter().map(|m| m.id).collect())
            };
            let mut stays = shown()?;
            stays.push(id);
            f(db, &pieces)?;
            while let Some(uncovered) = shown()?.into_iter().find(|m| !stays.contains(m)) {
                db.conn.execute("DELETE FROM marks WHERE id = ?1", [uncovered])?;
            }
            Ok(())
        })?;
        Ok(true)
    }

    /// What clip `id` holds (its title, pieces and marks), to be put back
    /// later with `restore_edit` (for undo); None if it's gone.
    pub fn edit_state(&self, id: i64) -> Result<Option<EditState>> {
        let Some(title) =
            self.conn.query_row("SELECT title FROM clips WHERE id = ?1", [id], |r| r.get(0)).optional()?
        else {
            return Ok(None);
        };
        let rows = self.item_rows(id)?;
        let items = rows
            .iter()
            .map(|i| ItemState {
                parent: i.parent.and_then(|p| rows.iter().position(|r| r.id == p)),
                vod_id: i.vod_id,
                start: i.start,
                end: i.end,
                title: i.title.clone(),
                origin: i.origin,
            })
            .collect();
        let marks = self.clip_marks(id)?.into_iter().map(|(_, m)| m).collect();
        let removed = self.clip_marks_in("removed_marks", id)?.into_iter().map(|(_, m)| m).collect();
        Ok(Some(EditState { title, items, marks, removed }))
    }

    /// Puts clip `id` back as `state` had it: its title, and its items in
    /// order, each under the id it has (`ids_put_back`), those of a VOD
    /// removed since with its video of the stretches kept of it
    /// (`Db::with_kept`), less pieces of a VOD since deleted, and the groups
    /// that leaves empty. An error if the clip's gone.
    pub fn restore_edit(&self, id: i64, state: &EditState) -> Result<()> {
        self.change(id, None, |db| {
            let state = &db.with_kept(state, false)?;
            db.conn.execute("UPDATE clips SET title = ?2 WHERE id = ?1", params![id, state.title])?;
            let now = db.item_rows(id)?;
            let same = |i: usize, w: usize| {
                let (a, b) = (&now[i], &state.items[w]);
                (a.vod_id, a.start, a.end, a.origin) == (b.vod_id, b.start, b.end, b.origin) && a.title == b.title
            };
            let like = |i: usize, w: usize| now[i].vod_id.is_some() == state.items[w].vod_id.is_some();
            let had: Vec<i64> = now.iter().map(|i| i.id).collect();
            let given = ids_put_back(&had, state.items.len(), same, like, db.last_id("items")?);
            db.conn.execute("DELETE FROM items WHERE clip_id = ?1", [id])?;
            let mut ids: Vec<Option<i64>> = Vec::with_capacity(state.items.len());
            for (i, item) in state.items.iter().enumerate() {
                let parent = item.parent.and_then(|p| ids.get(p).copied().flatten());
                let position = state.items[..i].iter().filter(|o| o.parent == item.parent).count() as i64;
                let kind = if item.vod_id.is_some() { "piece" } else { "group" };
                let made = db.conn.execute(
                    "INSERT INTO items (clip_id, parent, position, kind, vod_id, start, end, title, origin, id)
                     SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10
                     WHERE ?5 IS NULL OR EXISTS (SELECT 1 FROM vods WHERE id = ?5)",
                    params![
                        id,
                        parent,
                        position,
                        kind,
                        item.vod_id,
                        item.start.map(|f| f.0),
                        item.end.map(|f| f.0),
                        item.title,
                        item.origin.map(|f| f.0),
                        given[i]
                    ],
                )?;
                ids.push((made > 0).then_some(given[i]));
            }
            db.remove_empty_groups(id)?;
            db.put_back_marks(id, &state.marks)?;
            db.conn.execute("DELETE FROM removed_marks WHERE clip_id = ?1", [id])?;
            for m in &state.removed {
                if db.vod(m.vod_id)?.is_some() {
                    db.insert_mark_in("removed_marks", id, m.vod_id, &m.kind, m.at, m.text.as_deref(), &m.detail)?;
                }
            }
            Ok(())
        })
    }

    /// Makes clip `clip`'s marks those of `marks`, less those of a VOD since
    /// deleted, each under the id it has (`ids_put_back`). Part of a change
    /// (`change`), as what puts them back is.
    pub(crate) fn put_back_marks(&self, clip: i64, marks: &[MarkAt]) -> Result<()> {
        let now = self.clip_marks(clip)?;
        let had: Vec<i64> = now.iter().map(|(id, _)| *id).collect();
        let same = |i: usize, w: usize| now[i].1 == marks[w];
        let like = |i: usize, w: usize| now[i].1.kind == marks[w].kind;
        let ids = ids_put_back(&had, marks.len(), same, like, self.last_id("marks")?);
        self.conn.execute("DELETE FROM marks WHERE clip_id = ?1", [clip])?;
        for (m, id) in marks.iter().zip(ids) {
            if self.vod(m.vod_id)?.is_some() {
                let made = self.insert_mark_with(clip, m.vod_id, &m.kind, m.at, m.text.as_deref(), &m.detail)?;
                self.conn.execute("UPDATE marks SET id = ?2 WHERE id = ?1", [made, id])?;
            }
        }
        Ok(())
    }

    /// The highest id in `table` (items or marks).
    fn last_id(&self, table: &str) -> Result<i64> {
        Ok(self.conn.query_row(&format!("SELECT coalesce(max(id), 0) FROM {table}"), [], |r| r.get(0))?)
    }

    /// Every piece of every edit (listed clips other than VODs' own), as
    /// (VOD, start, end) in seconds: the footage edits use, kept however old.
    /// Not snippets': once made, a snippet's own file is its stretch's footage.
    /// More than it uses rather than less: a piece whose times can't be read
    /// is all of its VOD, one whose end isn't known goes on for good.
    pub fn piece_ranges(&self) -> Result<Vec<(i64, f64, f64)>> {
        self.ranges_in("SELECT id FROM clips WHERE position IS NOT NULL AND whole_of IS NULL")
    }

    /// Every piece of every snippet whose file is being made or still to be,
    /// as `piece_ranges` gives edits': the footage they're made from, kept
    /// till they are.
    pub fn unmade_ranges(&self) -> Result<Vec<(i64, f64, f64)>> {
        self.ranges_in(
            "SELECT c.id FROM clips c JOIN renders r ON r.clip_id = c.id
             WHERE c.bar_of IS NOT NULL AND r.status IN ('waiting', 'cutting')",
        )
    }

    /// The pieces of the clips `clips` (a query) finds, as (VOD, start, end) in seconds.
    fn ranges_in(&self, clips: &str) -> Result<Vec<(i64, f64, f64)>> {
        let sql = format!(
            "SELECT i.vod_id, i.start, coalesce(i.end, -1), v.duration FROM items i LEFT JOIN vods v ON v.id = i.vod_id
             WHERE i.kind = 'piece' AND i.clip_id IN ({clips}) ORDER BY i.id"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], |r| {
            let vod: i64 = r.get(0)?;
            let (start, end): (rusqlite::Result<i64>, rusqlite::Result<i64>) = (r.get(1), r.get(2));
            let (Ok(start), Ok(end)) = (start, end) else { return Ok((vod, 0.0, f64::INFINITY)) };
            let end = match end {
                // Its VOD's end.
                -1 => r.get::<_, Option<f64>>(3).ok().flatten().unwrap_or(f64::INFINITY),
                end => Flicks(end).seconds(),
            };
            Ok((vod, Flicks(start).seconds(), end))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The clip piece `id` is in, if it's there.
    pub fn piece_edit(&self, id: i64) -> Result<Option<i64>> {
        Ok(self.conn.query_row("SELECT clip_id FROM items WHERE id = ?1", [id], |r| r.get(0)).optional()?)
    }

    /// The one writer of clips' documents: runs `f`'s writes to clip `clip`
    /// as one change, one transaction that moves the clip to its next
    /// revision. Against revision `base`, if given: refused (`Stale`) if the
    /// clip is at another by then. A snippet in a clip bar is part of the
    /// listed clip's document as the bar shows it, so a change to it moves
    /// that clip's revision too. Changes made in one transaction (a change's
    /// own, or several in `atomically`) are one: each clip they change moves
    /// on by one. An error if the clip's gone.
    pub fn change<T>(&self, clip: i64, base: Option<i64>, f: impl FnOnce(&Db) -> Result<T>) -> Result<T> {
        self.atomically(|db| {
            let (now, bar_of): (i64, Option<i64>) = db
                .conn
                .query_row("SELECT revision, CASE WHEN shown THEN bar_of END FROM clips WHERE id = ?1", [clip], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .optional()?
                .context("That clip is gone.")?;
            if let Some(base) = base.filter(|&b| b != now) {
                return Err(Stale { clip, base, now }.into());
            }
            let out = f(db)?;
            for id in std::iter::once(clip).chain(bar_of) {
                if !db.revised.borrow().contains(&id) {
                    db.conn.execute("UPDATE clips SET revision = revision + 1 WHERE id = ?1", [id])?;
                    db.revised.borrow_mut().insert(id);
                }
            }
            Ok(out)
        })
    }

    /// Whether clip `id` is a snippet (on a clip bar) rather than a listed
    /// clip; None if it's gone.
    pub fn is_snippet(&self, id: i64) -> Result<Option<bool>> {
        Ok(self.conn.query_row("SELECT bar_of IS NOT NULL FROM clips WHERE id = ?1", [id], |r| r.get(0)).optional()?)
    }

    /// Clip `id`'s title (an edit's, or a clip's on a clip bar); None if it's gone.
    pub fn clip_title(&self, id: i64) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT title FROM clips WHERE id = ?1", [id], |r| r.get(0)).optional()?)
    }

    /// Clip `id`'s revision now; None if it's gone.
    pub fn revision(&self, id: i64) -> Result<Option<i64>> {
        Ok(self.conn.query_row("SELECT revision FROM clips WHERE id = ?1", [id], |r| r.get(0)).optional()?)
    }

    /// Puts `start`..`end` of VOD `vod_id` in clip `edit_id` as a piece titled
    /// `title`, at `index` (or last). It's a copy: nothing else changes with it.
    pub fn add_piece(
        &self,
        edit_id: i64,
        vod_id: i64,
        (start, end): (f64, f64),
        title: &str,
        index: Option<usize>,
    ) -> Result<()> {
        let (start, end) = self.within_vod(vod_id, start, end)?;
        self.change(edit_id, None, |db| {
            let new = db.insert_piece(edit_id, vod_id, (start, end), title)?;
            db.copy_vod_marks(edit_id, vod_id, start, end)?;
            db.place(edit_id, new, index)
        })
    }

    /// Copies `marks` into clip `into`, with the footage they came with. One
    /// of the VOD's that `into` has already (its footage put in again) isn't
    /// copied beside it: the clip's own stays, as it was renamed or moved
    /// there; nor is one removed from `into`, which stays removed. `into` has
    /// those of its marks in `has` (`marks_showing`, or for a clip's
    /// `marks_playing`); one left from footage taken out gives way to the one
    /// that comes.
    pub(crate) fn bring_marks(&self, into: i64, marks: &[MarkAt], has: &HashSet<i64>) -> Result<()> {
        let (mut have, mut left) = (HashSet::new(), Vec::new());
        for (id, m) in self.clip_marks(into)? {
            let of = self.mark_of(&m)?;
            if has.contains(&id) {
                have.insert(of);
            } else {
                left.push((id, of));
            }
        }
        for (_, m) in self.clip_marks_in("removed_marks", into)? {
            have.insert(self.mark_of(&m)?);
        }
        let mut coming = Vec::with_capacity(marks.len());
        for m in marks {
            let of = self.mark_of(m)?;
            if !have.contains(&of) {
                coming.push((m, of));
            }
        }
        for (id, _) in left.iter().filter(|(_, l)| coming.iter().any(|(_, of)| of == l)) {
            self.conn.execute("DELETE FROM marks WHERE id = ?1", [id])?;
        }
        for (m, _) in coming {
            self.insert_mark_with(into, m.vod_id, &m.kind, m.at, m.text.as_deref(), &m.detail)?;
        }
        Ok(())
    }

    /// Copies VOD `vod_id`'s chapters and highlights from `start` to `end`
    /// into clip `into` (`bring_marks`): a stretch of it made a clip, or put
    /// in one, brings them with it. Called once the stretch is in: a mark the
    /// clip had there, renamed before that footage was taken out, is its own again.
    pub(crate) fn copy_vod_marks(&self, into: i64, vod_id: i64, start: Flicks, end: Flicks) -> Result<()> {
        self.bring_marks(into, &self.vod_marks_in(vod_id, start, end)?, &self.marks_showing(into)?)
    }

    /// Inserts a piece of `vod_id` in clip `clip_id`, unplaced (position 0).
    pub(crate) fn insert_piece(
        &self,
        clip_id: i64,
        vod_id: i64,
        (start, end): (Flicks, Flicks),
        title: &str,
    ) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO items (clip_id, position, kind, vod_id, start, end, title) VALUES (?1, 0, 'piece', ?2, ?3, ?4, ?5)",
            params![clip_id, vod_id, start.0, end.0, title],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Moves piece `id` to `index` in its clip.
    pub fn move_piece(&self, id: i64, index: usize) -> Result<()> {
        let Some(edit_id) = self.piece_edit(id)? else { return Ok(()) };
        self.change(edit_id, None, |db| db.place(edit_id, id, Some(index)))
    }

    /// Numbers item `id`'s siblings in clip `clip_id` (the items in the same
    /// group, or at the top level) in order, with `id` at `index` (or last).
    pub(crate) fn place(&self, clip_id: i64, id: i64, index: Option<usize>) -> Result<()> {
        let mut stmt = self.conn.prepare(
            "SELECT id FROM items WHERE clip_id = ?1 AND id != ?2
               AND parent IS (SELECT parent FROM items WHERE id = ?2) ORDER BY position, id",
        )?;
        let mut ids: Vec<i64> = stmt.query_map(params![clip_id, id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        ids.insert(index.unwrap_or(ids.len()).min(ids.len()), id);
        for (position, id) in ids.iter().enumerate() {
            self.conn.execute("UPDATE items SET position = ?2 WHERE id = ?1", params![id, position as i64])?;
        }
        Ok(())
    }

    /// `start`..`end` seconds of VOD `vod_id` (`vod_span`), on the flick.
    pub(crate) fn within_vod(&self, vod_id: i64, start: f64, end: f64) -> Result<(Flicks, Flicks)> {
        let (start, end) = self.vod_span(vod_id, start, end)?;
        Ok((Flicks::from_seconds(start), Flicks::from_seconds(end)))
    }

    /// `start`..`end` seconds of VOD `vod_id` if it's a span of it
    /// (`clips::check_span`), its end cut at the VOD's.
    pub fn vod_span(&self, vod_id: i64, start: f64, end: f64) -> Result<(f64, f64)> {
        let duration = self.vod_duration(vod_id)?;
        crate::clips::check_span(start, end, duration).map_err(anyhow::Error::msg)?;
        Ok((start, duration.map_or(end, |d| end.min(d))))
    }

    /// Whether `from`..`to` seconds is a span of clip `clip`'s timeline (an
    /// edit's: as long as what its pieces play), `clips::check_span`.
    pub fn check_edit_span(&self, clip: i64, from: f64, to: f64) -> Result<()> {
        let length: f64 = self.edit_pieces(clip)?.iter().flat_map(|p| p.spans()).map(|(a, b)| b - a).sum();
        // An edit with nothing in it has no end to be past.
        anyhow::ensure!(length > 0.0, "Nothing of the edit plays there.");
        crate::clips::check_span(from, to, Some(length)).map_err(anyhow::Error::msg)
    }

    /// Sets piece `id` to `start`..`end` seconds of its VOD (within the VOD).
    pub fn set_piece_range(&self, id: i64, start: f64, end: f64) -> Result<()> {
        let Some(piece) = self.piece_row(id)? else { return Ok(()) };
        let (start, end) = self.within_vod(piece.vod_id, start, end)?;
        self.change(piece.clip_id, None, |db| {
            db.conn.execute("UPDATE items SET start = ?2, end = ?3 WHERE id = ?1", params![id, start.0, end.0])?;
            Ok(())
        })
    }

    /// Resizes group `group` (at its clip's top level) from outside it: its
    /// `side` moved to `at` seconds of the VOD of `piece`, the piece that has
    /// that end (`Ends`). Only that end of that piece moves.
    pub fn resize_group(&self, group: i64, side: Side, piece: i64, at: f64) -> Result<()> {
        let clip = self.piece_edit(group)?.context("That piece is gone.")?;
        let pieces = self.edit_pieces(clip)?;
        let ends = pieces.iter().filter_map(|p| p.group.as_ref()).find(|g| g.id == group).map(|g| g.ends);
        self.move_end(clip, ends.context("That piece is gone.")?, side, piece, at)
    }

    /// Resizes clip `id` (one of a clip bar) from outside it, as
    /// `resize_group` does a group; its file is to be made again.
    pub fn resize_clip(&self, id: i64, side: Side, piece: i64, at: f64) -> Result<()> {
        anyhow::ensure!(self.is_snippet(id)?.context("That clip is gone.")?, "That isn't a clip of a clip bar.");
        self.move_end(id, self.clip_ends(id)?, side, piece, at)
    }

    /// Moves the `side` of `ends`, in clip `clip`, to `at` seconds of the VOD
    /// of the piece that has it. Refused if that isn't `piece` (the clip
    /// changed since it was picked, and `at` is another VOD's), if the end
    /// stays where it is, or if nothing of the piece would still play: the
    /// piece beside it would become the end.
    fn move_end(&self, clip: i64, ends: Ends, side: Side, piece: i64, at: f64) -> Result<()> {
        let of = ends.at(side).filter(|e| e.piece == piece).context("That end can't be moved.")?;
        let (start, end) = match side {
            Side::Start => (at, of.end),
            Side::End => (of.start, at),
        };
        let (start, end) = self.vod_span(of.vod_id, start, end)?;
        anyhow::ensure!(!spans(start, end).is_empty(), crate::clips::ENDS_BEFORE_START);
        // The one end only: the other stays to the flick, or at its VOD's end.
        let (sql, to) = match side {
            Side::Start => ("UPDATE items SET start = ?2 WHERE id = ?1", start),
            Side::End => ("UPDATE items SET end = ?2 WHERE id = ?1", end),
        };
        self.change(clip, None, |db| {
            db.conn.execute(sql, params![piece, Flicks::from_seconds(to).0])?;
            // A clip of a clip bar is made again: said in the same step, so
            // nothing finds the file of what it was as the one of what it is.
            db.conn.execute(
                "UPDATE renders SET status = 'waiting', error = NULL
                 WHERE clip_id = (SELECT id FROM clips WHERE id = ?1 AND bar_of IS NOT NULL)",
                [clip],
            )?;
            Ok(())
        })
    }

    /// Takes `from`..`to` of edit `edit`'s timeline out, as one change: the
    /// pieces it reaches split at its ends, and what's between goes
    /// (`cutting_out`); a group left empty goes too. Its cuts at either end,
    /// and any in it, go as well: where what's left meets is a real split.
    pub fn remove_edit_stretch(&self, edit: i64, from: f64, to: f64) -> Result<()> {
        self.check_edit_span(edit, from, to)?;
        let pieces = self.edit_pieces(edit)?;
        let spent: Vec<i64> = place_marks(&pieces, &self.clip_marks(edit)?)
            .into_iter()
            .filter(|m| m.kind == "cut" && m.start >= from - AT_END && m.start <= to + AT_END)
            .map(|m| m.id)
            .collect();
        self.change(edit, None, |db| {
            for (id, cutting) in cutting_out(&pieces, from, to) {
                let Some(p) = pieces.iter().find(|p| p.id == id) else { continue };
                match cutting {
                    Cutting::Whole => {
                        db.conn.execute("DELETE FROM items WHERE id = ?1", [id])?;
                    }
                    Cutting::Keep(start, end) => db.set_piece_range(id, start, end)?,
                    Cutting::Split { first_end, second_start } => {
                        // The second part split off where it starts, then the
                        // first cut short where it ends.
                        db.split_piece(id, second_start)?;
                        db.set_piece_range(id, p.start, first_end)?;
                    }
                }
            }
            db.remove_empty_groups(edit)?;
            for id in &spent {
                db.conn.execute("DELETE FROM marks WHERE id = ?1", [id])?;
            }
            Ok(())
        })
    }

    /// Splits piece `id` in two at `at` seconds (its VOD's time), the second
    /// right after the first. False if `at` isn't inside it.
    pub fn split_piece(&self, id: i64, at: f64) -> Result<bool> {
        let Some(piece) = self.piece_row(id)? else { return Ok(false) };
        let (start, end) = (piece.start.seconds(), self.piece_end(&piece)?);
        if !(at > start + SLIVER && at < end - SLIVER) {
            return Ok(false);
        }
        let at = Flicks::from_seconds(at);
        let parent: Option<i64> = self.conn.query_row("SELECT parent FROM items WHERE id = ?1", [id], |r| r.get(0))?;
        let index = self
            .item_rows(piece.clip_id)?
            .iter()
            .filter(|i| i.parent == parent)
            .position(|i| i.id == id)
            .map(|i| i + 1);
        self.change(piece.clip_id, None, |db| {
            db.conn.execute("UPDATE items SET end = ?2 WHERE id = ?1", params![id, at.0])?;
            let end = piece.end.unwrap_or(Flicks::from_seconds(end));
            let new = db.insert_piece(piece.clip_id, piece.vod_id, (at, end), &piece.title)?;
            // Beside it, in its group if it's in one, and from where it came from too.
            db.conn.execute(
                "UPDATE items SET parent = ?2, origin = (SELECT origin FROM items WHERE id = ?3) WHERE id = ?1",
                params![new, parent, id],
            )?;
            db.place(piece.clip_id, new, index)
        })?;
        Ok(true)
    }

    /// Takes piece (or group) `id` out of its clip, and the group that
    /// leaves empty.
    pub fn remove_piece(&self, id: i64) -> Result<()> {
        let Some(edit_id) = self.piece_edit(id)? else { return Ok(()) };
        self.change(edit_id, None, |db| {
            db.conn.execute("DELETE FROM items WHERE id = ?1", [id])?;
            db.remove_empty_groups(edit_id)
        })
    }

    /// Takes the groups with nothing in them out of clip `clip`, from the
    /// innermost out: they show nowhere, but `place` would count them among
    /// the pieces the page shows. Part of a change.
    fn remove_empty_groups(&self, clip: i64) -> Result<()> {
        while self.conn.execute(
            "DELETE FROM items WHERE clip_id = ?1 AND kind = 'group'
             AND NOT EXISTS (SELECT 1 FROM items i WHERE i.clip_id = items.clip_id AND i.parent = items.id)",
            [clip],
        )? > 0
        {}
        Ok(())
    }

    /// Takes several things out of edit `edit` at once, as one change: the
    /// stretches `stretches` of its timeline (as `remove_edit_stretch`, from
    /// the last back, so each one's times are still where they were when it
    /// was picked), then its pieces `pieces` (as `remove_piece`). Stretches that
    /// touch, or leave less than a sliver between them, go as one: apart, the
    /// later could take all that's left, the earlier with it. A piece of
    /// another edit, or one that's gone, is left alone.
    pub fn remove_from_edit(&self, edit: i64, stretches: &[(f64, f64)], pieces: &[i64]) -> Result<()> {
        let mut stretches = stretches.to_vec();
        stretches.sort_by(|a, b| a.0.total_cmp(&b.0));
        stretches.dedup_by(|next, last| {
            let touch = next.0 - last.1 < SLIVER;
            if touch {
                last.1 = last.1.max(next.1);
            }
            touch
        });
        self.atomically(|db| {
            for (from, to) in stretches.into_iter().rev() {
                db.remove_edit_stretch(edit, from, to)?;
            }
            for &piece in pieces {
                if db.piece_edit(piece)? == Some(edit) {
                    db.remove_piece(piece)?;
                }
            }
            Ok(())
        })
    }

    /// Edit `id`'s video was dragged out of the app, so another app may use it.
    pub fn hand_out_edit(&self, id: i64) -> Result<()> {
        self.hand_out_clip(id)
    }

    /// Whether edit `id`'s video, the one it has now, was dragged out of the
    /// app (`Db::hand_out_clip`).
    pub fn edit_handed_out(&self, id: i64) -> Result<bool> {
        self.clip_handed_out(id)
    }

    /// Records edit `id`'s render: its status, file (kept if None) and error,
    /// and the revision it's of, when done. What's marked of the file before
    /// goes or stays with a new one (`handed_out::once_recorded`).
    pub fn set_edit_render(
        &self,
        id: i64,
        status: ClipStatus,
        file: Option<&str>,
        error: Option<&str>,
        version: Option<i64>,
    ) -> Result<()> {
        let (ext, make) = file.map(|f| crate::db::built_make(&self.files, id, f)).transpose()?.unzip();
        let mark = crate::db::handed_out::once_recorded("?3", "?7");
        self.conn.execute(
            &format!(
                "UPDATE renders SET status = ?2, file_ext = coalesce(?3, file_ext), file_path = coalesce(?6, file_path),
               error = ?4, revision = coalesce(?5, revision), make = CASE WHEN ?3 IS NULL THEN make ELSE ?7 END,
               handed_out = {mark}
             WHERE clip_id = ?1"
            ),
            params![id, status.as_str(), ext, error, version, file, make],
        )?;
        Ok(())
    }

    /// Edits left rendering (or asked to, `ClipStatus::Cutting`) when the app
    /// stopped: rendered again at the start (`clips::Cutter::run`). Those
    /// only waiting (changed since their file) are rendered when asked.
    pub fn unfinished_renders(&self) -> Result<Vec<i64>> {
        let mut stmt = self.conn.prepare(
            "SELECT clip_id FROM renders
             WHERE status = 'cutting' AND clip_id IN (SELECT id FROM clips WHERE position IS NOT NULL)
             ORDER BY clip_id",
        )?;
        Ok(stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
pub(crate) mod tests;
