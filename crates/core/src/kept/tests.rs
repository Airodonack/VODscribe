//! The specs of the stretches kept of VODs removed with their videos, found
//! again by what still names the VOD.

use std::path::Path;

use super::*;
use crate::clipboard::Paste;
use crate::db::{ClipStatus, MarkDetail};
use crate::edits::tests::{at_first, info};
use crate::edits::{PieceRow, Put, place_marks};

/// A library with VOD "x" (ten minutes) and an edit of these stretches of
/// it: the library, the VOD's id and the edit's.
fn an_edit(stretches: &[(f64, f64)]) -> (Db, i64, i64) {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let vod = db.add_vod(&info("x")).unwrap().0.id;
    let edit = db.add_edit("e").unwrap().id;
    for &stretch in stretches {
        db.add_piece(edit, vod, stretch, "p", None).unwrap();
    }
    (db, vod, edit)
}

/// Each stretch other clips use of VOD `vod` kept, as its removal with its
/// video begins: the stretches' sources, in the pieces' order.
fn keep(db: &Db, vod: i64) -> Vec<i64> {
    db.pieces_using(vod).unwrap().iter().map(|p| keep_piece(db, p)).collect()
}

/// The stretch piece `p` is of kept: its source.
fn keep_piece(db: &Db, p: &PieceRow) -> i64 {
    let new = db.add_realized(p.vod_id, p.start.seconds(), p.end.unwrap().seconds()).unwrap();
    let video = db.files.source_video(new, "mp4").to_string_lossy().into_owned();
    db.set_media_path(new, Some(&video)).unwrap();
    assert!(db.realize_piece(p.id, new, db.revision(p.clip_id).unwrap().unwrap()).unwrap());
    new
}

/// VOD `vod` removed with its video: what's used of it kept, the rest gone.
fn remove(db: &Db, vod: i64) -> Vec<i64> {
    let kept = keep(db, vod);
    assert!(db.remove_entry(vod).unwrap(), "still used");
    db.delete_vod(vod).unwrap();
    kept
}

/// Clip `id`'s pieces: each one's source, and what it plays of it.
fn pieces(db: &Db, id: i64) -> Vec<(i64, f64, f64)> {
    db.edit_pieces(id).unwrap().iter().map(|p| (p.vod_id, p.start, p.end)).collect()
}

/// Whether edit `id` shows a file made of `made_of` as of what it is now.
fn made_current(db: &Db, id: i64, made_of: &str) -> bool {
    let file = db.files().clip_file(id, "mp4").to_string_lossy().into_owned();
    db.set_edit_render(id, ClipStatus::Ready, Some(&file), None, None).unwrap();
    db.set_made_of(id, made_of).unwrap();
    db.edit(id, at_first()).unwrap().unwrap().current
}

/// Each piece of a stretch kept says which VOD it was kept from, and where in
/// it, so all those of one VOD are told as that VOD's, whatever others are
/// called (edits.rs `EditPiece::kept_from`).
#[test]
fn a_piece_of_a_stretch_kept_says_which_vod_it_was_kept_from() {
    let (db, vod, edit) = an_edit(&[(10.0, 20.0), (30.0, 45.0)]);
    // Another of the same title.
    let other = db.add_vod(&info("y")).unwrap().0.id;
    db.add_piece(edit, other, (5.0, 6.0), "p", None).unwrap();
    let from = || -> Vec<Option<(i64, f64)>> {
        let pieces = db.edit_pieces(edit).unwrap();
        pieces.iter().map(|p| p.kept_from.as_ref().map(|k| (k.vod_id, k.start))).collect()
    };
    assert_eq!(from(), [None, None, None]);
    remove(&db, vod);
    assert_eq!(from(), [Some((vod, 10.0)), Some((vod, 30.0)), None]);
    remove(&db, other);
    assert_eq!(from(), [Some((vod, 10.0)), Some((vod, 30.0)), Some((other, 5.0))]);
}

/// An edit put back as it was before its VOD was removed with its video is
/// of the stretches kept, whatever else the change was, and its pieces keep
/// where they came from (edits.rs `restore_edit`: "those of a VOD removed
/// since with its video of the stretches kept of it").
#[test]
fn undo_after_a_vod_was_removed_with_its_video_finds_the_stretches_kept() {
    let (db, vod, edit) = an_edit(&[(10.0, 20.0), (30.0, 35.0)]);
    let before = db.edit_state(edit).unwrap().unwrap();
    db.rename_edit(edit, "f").unwrap();
    let kept = remove(&db, vod);
    let after = db.edit_state(edit).unwrap().unwrap();
    db.restore_edit(edit, &before).unwrap();
    assert_eq!(pieces(&db, edit), [(kept[0], 0.0, 10.0), (kept[1], 0.0, 5.0)]);
    assert_eq!(db.edit_state(edit).unwrap().unwrap().items, after.items, "not as the removal left them");
    assert!(db.unused_sources().unwrap().is_empty(), "a stretch kept is left to erase");
}

/// A piece split when its VOD was removed was kept as two stretches: undo of
/// the split plays both, one after the other (`with_kept`: "in as many
/// pieces as it's in").
#[test]
fn undo_of_a_split_kept_as_two_stretches_plays_both() {
    let (db, vod, edit) = an_edit(&[(10.0, 20.0)]);
    let before = db.edit_state(edit).unwrap().unwrap();
    assert!(db.split_piece(db.piece_rows(edit).unwrap()[0].id, 14.0).unwrap());
    let kept = remove(&db, vod);
    db.restore_edit(edit, &before).unwrap();
    assert_eq!(pieces(&db, edit), [(kept[0], 0.0, 4.0), (kept[1], 0.0, 6.0)]);
}

/// A piece trimmed when its VOD was removed was kept as it was then: undo of
/// the trim plays what was kept, rather than losing the piece (`with_kept`:
/// "One that was kept only in part ... plays what was kept").
#[test]
fn undo_of_a_trim_after_the_removal_keeps_the_stretch_kept() {
    let (db, vod, edit) = an_edit(&[(10.0, 20.0)]);
    let before = db.edit_state(edit).unwrap().unwrap();
    db.set_piece_range(db.piece_rows(edit).unwrap()[0].id, 12.0, 18.0).unwrap();
    let kept = remove(&db, vod);
    db.restore_edit(edit, &before).unwrap();
    assert_eq!(pieces(&db, edit), [(kept[0], 0.0, 6.0)]);
}

/// Clip `id`'s marks where its timeline shows them: each one's kind, start
/// and end, to the microsecond.
fn shown(db: &Db, id: i64) -> Vec<(String, f64, Option<f64>)> {
    let us = |t: f64| (t * 1e6).round() / 1e6;
    let marks = place_marks(&db.edit_pieces(id).unwrap(), &db.clip_marks(id).unwrap());
    marks.into_iter().map(|m| (m.kind, us(m.start), m.detail.end.map(us))).collect()
}

/// An edit's chapters, highlights and cuts stay on its timeline where they
/// were once its VOD is removed with its video, and after an undo back to
/// before that: a moment played twice in the piece that plays it first, a
/// chapter trimmed off at its piece's start, a highlight to its end
/// (sources.rs `realize_piece`: "The clip's marks that show in it ... go
/// with it, on the same moments").
#[test]
fn an_edits_marks_stay_where_they_were_when_its_vod_is_removed_with_its_video() {
    let (db, vod, edit) = an_edit(&[(30.0, 40.0), (10.0, 20.0), (15.0, 25.0)]);
    for (kind, at) in [("chapter", 5.0), ("chapter", 16.0), ("cut", 12.0), ("chapter", 33.0)] {
        db.add_clip_mark(edit, vod, kind, at, Some("m")).unwrap();
    }
    let wow = MarkDetail { end: Some(24.0), ..MarkDetail::default() };
    db.insert_mark_with(edit, vod, "highlight", Flicks::from_seconds(22.0), Some("Wow"), &wow).unwrap();
    let (before, state) = (shown(&db, edit), db.edit_state(edit).unwrap().unwrap());
    assert_eq!(before.len(), 5, "{before:?}");
    remove(&db, vod);
    assert_eq!(shown(&db, edit), before);
    db.restore_edit(edit, &state).unwrap();
    assert_eq!(shown(&db, edit), before, "after an undo");
    let now = db.edit_state(edit).unwrap().unwrap();
    assert_eq!(db.before_kept(&now).unwrap(), db.before_kept(&state).unwrap());
}

/// A highlight on its piece's first frame stays there, though the join it's
/// at, a sum of lengths, rounds (edits.rs `marks_in_pieces`: "said by the
/// walk that places it, as its time there can round to the piece before").
#[test]
fn a_mark_on_a_pieces_first_frame_stays_there_when_the_vod_is_removed() {
    let (db, vod, edit) = an_edit(&[(100.0, 100.1), (0.4, 5.4)]);
    db.add_clip_mark(edit, vod, "highlight", 0.4, Some("Wow")).unwrap();
    let (before, state) = (shown(&db, edit), db.edit_state(edit).unwrap().unwrap());
    assert_eq!(before, [("highlight".to_string(), 0.1, None)]);
    remove(&db, vod);
    assert_eq!(shown(&db, edit), before);
    db.restore_edit(edit, &state).unwrap();
    assert_eq!(shown(&db, edit), before, "after an undo");
}

/// A chapter no piece plays stays where it shows, whichever piece that is and
/// whichever is kept first (sources.rs `realize_piece`: "Placed over the
/// pieces as they all were, …: one moved already still counts").
#[test]
fn a_chapter_no_piece_plays_stays_where_it_shows_when_the_vod_is_removed() {
    let (db, vod, edit) = an_edit(&[(0.0, 10.0), (20.0, 30.0), (15.0, 18.0)]);
    db.add_clip_mark(edit, vod, "chapter", 12.0, None).unwrap();
    let before = shown(&db, edit);
    assert_eq!(before.len(), 1);
    remove(&db, vod);
    assert_eq!(shown(&db, edit), before);
}

/// Chapters gone with their footage stay gone, and the one starting where a
/// piece begins stays there, whichever piece is kept first and once all are
/// (sources.rs `realize_piece`: "with the marks as they were: one moved
/// already still counts"), and after an undo (`moved_to`: "which chapter a
/// piece begins with goes by all of the VOD's").
#[test]
fn chapters_gone_with_their_footage_stay_gone_when_the_vod_is_removed() {
    for stretches in [[(30.0, 40.0), (6.0, 20.0)], [(6.0, 20.0), (30.0, 40.0)]] {
        let (db, vod, edit) = an_edit(&stretches);
        for at in [2.0, 5.0, 12.0, 22.0, 25.0] {
            db.add_clip_mark(edit, vod, "chapter", at, None).unwrap();
        }
        let (before, state) = (shown(&db, edit), db.edit_state(edit).unwrap().unwrap());
        assert_eq!(before.len(), 3, "5, 12 and 25: {before:?}");
        remove(&db, vod);
        assert_eq!(shown(&db, edit), before);
        // An undo of its pieces alone, or of all of it.
        let now = db.edit_state(edit).unwrap().unwrap();
        db.restore_edit(edit, &EditState { items: state.items.clone(), ..now }).unwrap();
        assert_eq!(shown(&db, edit), before, "after an undo of its pieces");
        db.restore_edit(edit, &state).unwrap();
        assert_eq!(shown(&db, edit), before, "after an undo of it all");
    }
}

/// A chapter where its piece ends stays where it shows after an undo too,
/// between pieces of other names: which piece it's in can go by the pieces'
/// names, which the stretches kept have as well (`with_kept`: "Its marks go
/// with the pieces they show in").
#[test]
fn a_chapter_where_its_piece_ends_stays_there_after_an_undo() {
    let (db, vod, edit) = an_edit(&[]);
    for (title, stretch) in [("b", (30.0, 40.0)), ("a", (10.0, 20.0)), ("c", (50.0, 60.0))] {
        db.add_piece(edit, vod, stretch, title, None).unwrap();
    }
    db.add_clip_mark(edit, vod, "chapter", 20.0, None).unwrap();
    let (before, state) = (shown(&db, edit), db.edit_state(edit).unwrap().unwrap());
    assert_eq!(before.len(), 1);
    remove(&db, vod);
    assert_eq!(shown(&db, edit), before);
    db.restore_edit(edit, &state).unwrap();
    assert_eq!(shown(&db, edit), before, "after an undo");
}

/// Marks put back alone, as they were before the removal, go on the stretches
/// the pieces are on already (`with_kept`: "undo can put back marks alone").
#[test]
fn marks_put_back_alone_go_on_the_stretches_kept() {
    let (db, vod, edit) = an_edit(&[(10.0, 20.0)]);
    db.add_clip_mark(edit, vod, "chapter", 12.0, None).unwrap();
    let one = db.edit_state(edit).unwrap().unwrap().marks;
    db.add_clip_mark(edit, vod, "chapter", 14.0, None).unwrap();
    remove(&db, vod);
    let now = db.edit_state(edit).unwrap().unwrap();
    db.restore_edit(edit, &EditState { marks: one, ..now }).unwrap();
    assert_eq!(shown(&db, edit), [("chapter".to_string(), 2.0, None)]);
}

/// The same while the VOD is being removed, its piece kept already
/// (`use_kept`: "Moves the pieces and marks clips have of VOD").
#[test]
fn marks_put_back_during_the_removal_stay_once_the_vod_is_gone() {
    let (db, vod, edit) = an_edit(&[(10.0, 20.0)]);
    db.add_clip_mark(edit, vod, "chapter", 12.0, None).unwrap();
    let marks = db.edit_state(edit).unwrap().unwrap().marks;
    keep(&db, vod);
    let now = db.edit_state(edit).unwrap().unwrap();
    db.restore_edit(edit, &EditState { marks, ..now }).unwrap();
    db.use_kept(vod).unwrap();
    db.remove_entry(vod).unwrap();
    db.delete_vod(vod).unwrap();
    assert_eq!(shown(&db, edit), [("chapter".to_string(), 2.0, None)]);
}

/// Pieces put back alone, as they were before the removal, bring the marks of
/// the stretch they replace onto the one they're on now (`moved_to`: "those
/// on a stretch kept of it that the clip no longer has a piece of").
#[test]
fn pieces_put_back_alone_keep_the_marks_of_the_stretch_they_replace() {
    let (db, vod, edit) = an_edit(&[(10.0, 20.0)]);
    let other = db.add_edit("f").unwrap().id;
    db.add_piece(other, vod, (10.0, 20.0), "p", None).unwrap();
    db.add_clip_mark(edit, vod, "chapter", 14.0, None).unwrap();
    let whole = db.edit_state(edit).unwrap().unwrap().items;
    db.set_piece_range(db.piece_rows(edit).unwrap()[0].id, 12.0, 18.0).unwrap();
    let kept = remove(&db, vod);
    let now = db.edit_state(edit).unwrap().unwrap();
    db.restore_edit(edit, &EditState { items: whole, ..now }).unwrap();
    assert_eq!(pieces(&db, edit), [(kept[1], 0.0, 10.0)]);
    assert_eq!(shown(&db, edit), [("chapter".to_string(), 4.0, None)]);
}

/// What's copied brings its marks to the stretch kept too (`with_kept`: "Its
/// marks go with the pieces they show in").
#[test]
fn a_copy_from_before_the_removal_pastes_with_its_marks() {
    let (db, vod, edit) = an_edit(&[(10.0, 20.0)]);
    db.add_clip_mark(edit, vod, "chapter", 14.0, Some("Start")).unwrap();
    let copy = db.copy_of(&Put::Span { clip: edit, from: 2.0, to: 8.0 }).unwrap();
    remove(&db, vod);
    let onto = db.add_edit("f").unwrap().id;
    db.paste(Paste::Timeline { clip: onto, at: 0.0 }, &[copy]).unwrap();
    assert_eq!(shown(&db, onto), [("chapter".to_string(), 2.0, None)]);
}

/// A clip of the same moments as its edit's piece is kept as a stretch of
/// its own; each is told for what it was whichever stretch it's of
/// (`before_kept`: "the same for a clip whichever stretch each piece was
/// moved to").
#[test]
fn a_clip_is_told_for_what_it_was_before_the_removal() {
    let (db, vod, edit) = an_edit(&[(10.0, 20.0)]);
    let clip = db.add_edit_clip(edit, 0.0, 10.0, "clip", true).unwrap().id;
    let before = db.edit_state(clip).unwrap().unwrap();
    remove(&db, vod);
    let now = db.edit_state(clip).unwrap().unwrap();
    assert_ne!(now.items, before.items);
    assert_eq!(db.before_kept(&now).unwrap().items, before.items);
}

/// A VOD deleted anyway with one of its two pieces kept, then added back: its
/// footage went, so the piece kept stays on its stretch, with its chapter,
/// through an undo of something else (`added_back`: "the stretch is all there
/// is of it here").
#[test]
fn a_stretch_kept_of_a_vod_added_back_since_stays_in_use() {
    let (db, vod, edit) = an_edit(&[(10.0, 20.0), (30.0, 35.0)]);
    db.add_clip_mark(edit, vod, "chapter", 14.0, None).unwrap();
    let before = db.edit_state(edit).unwrap().unwrap();
    let kept = keep_piece(&db, &db.pieces_using(vod).unwrap()[0]);
    assert!(!db.remove_entry(vod).unwrap(), "nothing uses it");
    db.set_gone(vod).unwrap();
    let now = db.edit_state(edit).unwrap().unwrap();
    assert_eq!(db.before_kept(&now).unwrap(), before, "removed, all of the VOD");
    assert_eq!(db.add_vod(&info("x")).unwrap().0.id, vod, "added back under another id");
    let held = db.before_kept(&now).unwrap();
    db.restore_edit(edit, &EditState { title: "f".into(), ..held }).unwrap();
    assert_eq!(pieces(&db, edit), [(kept, 0.0, 10.0), (vod, 30.0, 35.0)]);
    assert_eq!(shown(&db, edit), [("chapter".to_string(), 4.0, None)]);
}

/// A VOD still in the list because a stretch of it couldn't be kept has its
/// footage: what was kept already is told for the VOD's (`added_back`: "One
/// still in the list as it's being removed ... has its footage").
#[test]
fn a_stretch_kept_of_a_vod_still_listed_is_told_for_the_vods() {
    let (db, vod, edit) = an_edit(&[(10.0, 20.0), (30.0, 35.0)]);
    // Added a while before the stretch was kept.
    db.conn.execute("UPDATE clips SET created_at = created_at - 60 WHERE whole_of = ?1", [vod]).unwrap();
    let before = db.edit_state(edit).unwrap().unwrap();
    keep_piece(&db, &db.pieces_using(vod).unwrap()[0]);
    let now = db.edit_state(edit).unwrap().unwrap();
    assert_ne!(now.items, before.items);
    assert_eq!(db.before_kept(&now).unwrap(), before);
}

/// A piece in a group stays in it (edits.rs `EditState::items`: "Its items in
/// the clip's order, each group before what's in it").
#[test]
fn undo_puts_the_stretches_kept_of_a_group_back_in_it() {
    let (db, vod, edit) = an_edit(&[(1.0, 2.0)]);
    let clip = db.add_edit_clip(edit, 0.0, 1.0, "snippet", true).unwrap().id;
    db.put(edit, &[Put::Clip { id: clip }], crate::edits::Onto::Timeline(None)).unwrap();
    let before = db.edit_state(edit).unwrap().unwrap();
    assert!(before.items.iter().any(|i| i.parent.is_some()), "no group");
    db.rename_edit(edit, "f").unwrap();
    remove(&db, vod);
    let after = db.edit_state(edit).unwrap().unwrap();
    db.restore_edit(edit, &before).unwrap();
    let items = db.edit_state(edit).unwrap().unwrap().items;
    let parents = |items: &[ItemState]| items.iter().map(|i| (i.parent, i.vod_id.is_some())).collect::<Vec<_>>();
    assert_eq!(parents(&items), parents(&after.items));
}

/// What was copied of a VOD before it was removed with its video pastes from
/// the stretch kept, if that has all of it; what wasn't kept whole is left
/// out, as pieces of a VOD gone are, and said so (clipboard.rs `paste`:
/// "Pieces whose VOD is gone since the copy are left out").
#[test]
fn a_copy_from_before_the_removal_pastes_from_the_stretch_kept() {
    let (db, vod, _) = an_edit(&[(10.0, 20.0)]);
    let copy = |start, end| db.copy_of(&Put::Range { vod_id: vod, start, end, title: None }).unwrap();
    let (within, past) = (copy(12.0, 15.0), copy(15.0, 25.0));
    let kept = remove(&db, vod);
    let onto = db.add_edit("f").unwrap().id;
    let pasted = db.paste(Paste::Timeline { clip: onto, at: 0.0 }, &[within, past.clone()]).unwrap();
    assert_eq!((pieces(&db, onto), pasted.dropped), (vec![(kept[0], 2.0, 5.0)], 1));
    assert!(db.paste(Paste::Timeline { clip: onto, at: 0.0 }, &[past]).is_err());
}

/// A piece of a kept stretch cut out of its edit, the only one of it, pastes
/// back: its video stays till the next start (clipboard.rs `gone_for_paste`:
/// "A stretch kept isn't, used or not").
#[test]
fn the_last_piece_of_a_kept_stretch_cut_out_of_its_edit_pastes_back() {
    let (db, vod, edit) = an_edit(&[(10.0, 20.0)]);
    let kept = remove(&db, vod);
    let copy = db.copy_of(&Put::Span { clip: edit, from: 0.0, to: 10.0 }).unwrap();
    db.remove_piece(db.piece_rows(edit).unwrap()[0].id).unwrap();
    db.paste(Paste::Timeline { clip: edit, at: 0.0 }, &[copy]).unwrap();
    assert_eq!(pieces(&db, edit), [(kept[0], 0.0, 10.0)]);
}

/// A piece an undo put back while its VOD was being removed, after it was
/// kept, is moved to the stretch kept too (`use_kept`).
#[test]
fn a_piece_put_back_during_the_removal_is_of_the_stretch_kept() {
    let (db, vod, edit) = an_edit(&[(10.0, 20.0)]);
    let before = db.edit_state(edit).unwrap().unwrap();
    let kept = keep(&db, vod);
    db.restore_edit(edit, &before).unwrap();
    assert_eq!(pieces(&db, edit), [(vod, 10.0, 20.0)], "the VOD is still there");
    db.use_kept(vod).unwrap();
    assert_eq!(pieces(&db, edit), [(kept[0], 0.0, 10.0)]);
}

/// The same, the stretch kept used by another clip by then (`use_kept`:
/// "Moves the pieces clips have of VOD ... to the stretches kept of it").
#[test]
fn a_piece_put_back_during_the_removal_is_of_a_stretch_another_clip_uses() {
    let (db, vod, edit) = an_edit(&[(10.0, 20.0)]);
    let before = db.edit_state(edit).unwrap().unwrap();
    let kept = keep(&db, vod);
    let other = db.add_edit("f").unwrap().id;
    db.add_piece(other, kept[0], (0.0, 5.0), "p", None).unwrap();
    db.restore_edit(edit, &before).unwrap();
    db.use_kept(vod).unwrap();
    assert_eq!(pieces(&db, edit), [(kept[0], 0.0, 10.0)]);
}

/// A file made before a VOD was removed with its video is still of what its
/// clip holds after, and so is one a version before 0.7.4 made of the kept
/// stretch; one of other moments isn't (edits.rs `made_of`: "counts as the
/// stretch of that VOD it was: it plays the same").
#[test]
fn a_file_is_still_of_its_clip_once_the_vod_is_removed_with_its_video() {
    let (db, vod, edit) = an_edit(&[(10.1, 20.3), (30.0, 35.0)]);
    let before = db.made_of_now(edit).unwrap();
    let kept = remove(&db, vod);
    assert_eq!(db.made_of_now(edit).unwrap(), before);
    let current = |made_of: &str| made_current(&db, edit, made_of);
    assert!(current(&before));
    let as_0_7_3 = format!(r#"["e",[[{},0,10200000],[{},0,5000000]],[]]"#, kept[0], kept[1]);
    assert!(current(&as_0_7_3), "a file 0.7.3 made of the kept stretches");
    db.set_piece_range(db.piece_rows(edit).unwrap()[1].id, 0.0, 4.0).unwrap();
    assert!(!current(&before), "what plays changed");
}

/// A piece of a VOD deleted anyway, a hole, keeps its length through an undo
/// and a redo, though another edit's stretch of the VOD was kept and has some
/// of it (`with_kept`: "that's a hole, as long as it was, so nothing after it
/// moves").
#[test]
fn a_hole_stays_as_long_as_it_was_through_an_undo() {
    let (db, vod, one) = an_edit(&[(0.0, 30.0)]);
    let two = db.add_edit("two").unwrap().id;
    db.add_piece(two, vod, (10.0, 50.0), "p", None).unwrap();
    // The first's is kept, the second's can't be, and it's deleted anyway.
    let kept = keep_piece(&db, &db.piece_rows(one).unwrap()[0]);
    db.remove_entry(vod).unwrap();
    db.set_gone(vod).unwrap();
    let before = db.edit_state(two).unwrap().unwrap();
    db.rename_edit(two, "renamed").unwrap();
    let after = db.edit_state(two).unwrap().unwrap();
    for state in [&before, &after] {
        db.restore_edit(two, state).unwrap();
        assert_eq!(pieces(&db, two), [(kept, 10.0, 30.0), (vod, 30.0, 50.0)]);
    }
}

/// An edit rendered with a hole is changed since once an undo gives it the
/// stretch kept: its file is black there. One rendered before its footage
/// went is still of it, hole or not (edits.rs `made_of`: "A hole, black and
/// silent, counts as of minus the VOD"; `is_made_of`: "of its footage,
/// though that's gone since (the file still has it)").
#[test]
fn a_file_with_a_hole_is_not_of_the_stretch_that_fills_it() {
    let (db, vod, edit) = an_edit(&[(10.0, 20.0)]);
    let (before, whole) = (db.edit_state(edit).unwrap().unwrap(), db.made_of_now(edit).unwrap());
    let kept = keep(&db, vod);
    db.restore_edit(edit, &before).unwrap();
    db.remove_entry(vod).unwrap();
    db.set_gone(vod).unwrap();
    let black = db.made_of_now(edit).unwrap();
    let current = |made_of: &str| made_current(&db, edit, made_of);
    assert_eq!((current(&whole), current(&black)), (true, true), "a hole still");
    db.restore_edit(edit, &before).unwrap();
    assert_eq!(pieces(&db, edit), [(kept[0], 0.0, 10.0)]);
    assert_eq!((current(&whole), current(&black)), (true, false), "filled");
}

/// Which VOD and which seconds of it a kept stretch is of, as its row says,
/// in every version's way of writing it (sources.rs `add_realized`; db.rs
/// `MIGRATE_V36`: "`<vod>:<start>-<end>:<when>`").
#[test]
fn a_kept_stretchs_row_says_what_it_is_of() {
    let of = |vod, start, end| Some((vod, Flicks::from_seconds(start), Flicks::from_seconds(end)));
    assert_eq!(kept_of("7:40.0-50.5:9"), of(7, 40.0, 50.5));
    assert_eq!(kept_of("7:40.0-50.5:1760000000"), of(7, 40.0, 50.5));
    assert_eq!(kept_of("7:1.0e-05-5.0:9"), of(7, 0.00001, 5.0));
    for unsaid in ["x", "7:50.0-40.0:9", "7:40.0-40.0:9"] {
        assert_eq!(kept_of(unsaid), None, "{unsaid}");
    }
}

/// A library with VOD "x", its chapters at 12 s (Intro) and 15 s (Raid), and
/// an edit of 10-20 s of it with Intro removed: the library, the VOD's id and
/// the edit's.
fn with_a_chapter_removed() -> (Db, i64, i64) {
    let (db, vod, _) = an_edit(&[]);
    db.add_mark(vod, "chapter", 12.0, Some("Intro")).unwrap();
    db.add_mark(vod, "chapter", 15.0, Some("Raid")).unwrap();
    let edit = db.add_edit("f").unwrap().id;
    db.add_piece(edit, vod, (10.0, 20.0), "p", None).unwrap();
    db.delete_mark(named(&db, edit, "Intro")).unwrap();
    (db, vod, edit)
}

/// The mark of clip `id` whose text is `text`.
fn named(db: &Db, id: i64, text: &str) -> i64 {
    db.clip_marks(id).unwrap().into_iter().find(|(_, m)| m.text.as_deref() == Some(text)).unwrap().0
}

/// Clip `id`'s chapters on its timeline, and those removed from it: each
/// one's start and name.
fn chapters(db: &Db, id: i64) -> [Vec<(f64, String)>; 2] {
    let marks = place_marks(&db.edit_pieces(id).unwrap(), &db.clip_marks(id).unwrap());
    [marks, db.removed_marks(id).unwrap()].map(|m| m.into_iter().map(|m| (m.start, m.text.unwrap())).collect())
}

/// A chapter removed from an edit stays removed once its VOD is removed with
/// its video: it doesn't come with a copy from before, and is put back where
/// it was (sources.rs `realize_piece`: "so do those removed from the clip
/// that would show in it").
#[test]
fn a_chapter_removed_from_an_edit_stays_so_when_its_vod_is_removed_with_its_video() {
    let (db, vod, edit) = with_a_chapter_removed();
    let copy = db.copy_of(&Put::Range { vod_id: vod, start: 10.0, end: 20.0, title: None }).unwrap();
    remove(&db, vod);
    let (raid, intro) = ((5.0, "Raid".to_string()), (2.0, "Intro".to_string()));
    assert_eq!(chapters(&db, edit), [vec![raid.clone()], vec![intro.clone()]]);
    db.paste(Paste::Timeline { clip: edit, at: 10.0 }, &[copy]).unwrap();
    assert_eq!(chapters(&db, edit), [vec![raid.clone()], vec![intro.clone()]], "after a paste");
    db.put_back_removed(edit).unwrap();
    assert_eq!(chapters(&db, edit), [vec![intro, raid], vec![]]);
}

/// Undo back to before the VOD was removed with its video keeps what was
/// removed from the edit, on the stretch kept (`with_kept`: "Its marks, and
/// those removed from it, go with the pieces they show in").
#[test]
fn undo_after_the_removal_keeps_what_was_removed_from_the_edit() {
    let (db, vod, edit) = with_a_chapter_removed();
    let state = db.edit_state(edit).unwrap().unwrap();
    let before = chapters(&db, edit);
    remove(&db, vod);
    db.put_back_removed(edit).unwrap();
    db.restore_edit(edit, &state).unwrap();
    assert_eq!(chapters(&db, edit), before);
}

/// A clip is told for what it was before the removal with what's removed from
/// it too, and with its copies an older version made (`before_kept`: "so what
/// it was can be told from what it is"; db.rs `COPY_OF`).
#[test]
fn a_clip_with_a_chapter_removed_is_told_for_what_it_was() {
    let (db, vod, edit) = with_a_chapter_removed();
    db.conn.execute("UPDATE marks SET imported_as = NULL WHERE clip_id = ?1", [edit]).unwrap();
    let before = db.edit_state(edit).unwrap().unwrap();
    remove(&db, vod);
    let now = db.edit_state(edit).unwrap().unwrap();
    assert_eq!(now.removed.len(), 1);
    assert_ne!(now.removed, before.removed, "not on the stretch kept");
    let told = db.before_kept(&now).unwrap();
    assert_eq!((told.marks, told.removed), (before.marks, before.removed));
}

/// A chapter of a VOD removed with its video is one chapter on whichever
/// stretches of it are kept: an edit has it once, and moved from one to
/// another it's still that one (kept.rs `Db::mark_of`: "one on two stretches
/// of a VOD is the same").
#[test]
fn a_chapter_on_two_stretches_kept_of_a_vod_is_one() {
    let (db, vod, edit) = with_a_chapter_removed();
    let other = db.add_edit("g").unwrap().id;
    db.add_piece(other, vod, (10.0, 20.0), "p", None).unwrap();
    db.add_piece(edit, vod, (40.0, 50.0), "p", None).unwrap();
    remove(&db, vod);
    let far = db.edit_pieces(edit).unwrap()[1].vod_id;
    db.move_mark_to(named(&db, edit, "Raid"), far, 3.0).unwrap();
    db.add_group(edit, other, None).unwrap();
    assert_eq!(chapters(&db, edit), [vec![(13.0, "Raid".to_string())], vec![(2.0, "Intro".to_string())]]);
}
