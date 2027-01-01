//! What a clip changes of its VODs' chapters and highlights is its own: the
//! VOD's stay as they were, and the clip's stay changed when more of the VOD
//! is put in it.

use super::*;

/// A library with VOD "x", its chapters at 12 s (Intro) and 15 s (Raid) and
/// its highlight at 18 s (Wow), and an edit with 10-20 s of it: the library,
/// the VOD's id and the edit's.
fn with_marks() -> (Db, i64, i64) {
    let (db, vod, edit) = with_edit();
    db.add_mark(vod, "chapter", 12.0, Some("Intro")).unwrap();
    db.add_mark(vod, "chapter", 15.0, Some("Raid")).unwrap();
    db.add_mark(vod, "highlight", 18.0, Some("Wow")).unwrap();
    db.add_piece(edit, vod, (10.0, 20.0), "a", None).unwrap();
    (db, vod, edit)
}

/// Clip `id`'s marks, where they show on its timeline.
fn shown(db: &Db, id: i64) -> Vec<(f64, String)> {
    place_marks(&db.edit_pieces(id).unwrap(), &db.clip_marks(id).unwrap())
        .into_iter()
        .map(|m| (m.start, m.text.unwrap_or_default()))
        .collect()
}

/// VOD `vod`'s own marks.
fn on_vod(db: &Db, vod: i64) -> Vec<(f64, String)> {
    db.marks(vod).unwrap().into_iter().map(|m| (m.start, m.text.unwrap_or_default())).collect()
}

/// `marks` as `shown` and `on_vod` give them.
fn said(marks: &[(f64, &str)]) -> Vec<(f64, String)> {
    marks.iter().map(|&(at, text)| (at, text.to_string())).collect()
}

/// The mark of clip `id` whose text is `text`.
fn mark(db: &Db, id: i64, text: &str) -> i64 {
    db.clip_marks(id).unwrap().into_iter().find(|(_, m)| m.text.as_deref() == Some(text)).unwrap().0
}

/// The same part of a VOD put in an edit again brings each of its chapters
/// and highlights once, in the edit and in its file (edits.rs
/// `Db::bring_marks`: "One of the VOD's that `into` has already (its footage
/// put in again) isn't copied beside it"). Two of one moment both showed
/// where it's first played.
#[test]
fn a_part_of_a_vod_put_in_an_edit_again_brings_its_chapters_once() {
    let (db, vod, edit) = with_marks();
    let once = said(&[(2.0, "Intro"), (5.0, "Raid"), (8.0, "Wow")]);
    // As a stretch, a highlight's band, a clip's band, and pasted.
    db.add_piece(edit, vod, (10.0, 20.0), "again", None).unwrap();
    assert_eq!(shown(&db, edit), once, "a stretch");
    db.add_stretch_group(edit, vod, (17.0, 19.0), "Wow", None).unwrap();
    assert_eq!(shown(&db, edit), once, "a highlight");
    let clip = db.add_clip(vod, 10.0, 20.0, "c", true).unwrap().id;
    db.add_group(edit, clip, None).unwrap();
    assert_eq!(shown(&db, edit), once, "a clip");
    let copy = db.copy_of(&Put::Range { vod_id: vod, start: 10.0, end: 20.0, title: None }).unwrap();
    db.paste(crate::clipboard::Paste::Timeline { clip: edit, at: 0.0 }, &[copy]).unwrap();
    assert_eq!(shown(&db, edit), once, "pasted");
    let chapters = db.file_chapters(edit, &db.edit_pieces(edit).unwrap()).unwrap();
    assert_eq!(chapters, said(&[(2.0, "Intro"), (5.0, "Raid")]), "in its file");
}

/// A chapter renamed in an edit is renamed there only, and stays so when its
/// part of the VOD is put in again; one moved there stays where it was moved
/// (edits.rs `Db::bring_marks`: "the clip's own stays, as it was renamed or
/// moved there").
#[test]
fn a_chapter_renamed_or_moved_in_an_edit_stays_so_when_its_part_comes_again() {
    let (db, vod, edit) = with_marks();
    db.set_mark_text(mark(&db, edit, "Intro"), Some("Cold open")).unwrap();
    db.move_mark_to(mark(&db, edit, "Raid"), vod, 16.0).unwrap();
    let own = said(&[(2.0, "Cold open"), (6.0, "Raid"), (8.0, "Wow")]);
    assert_eq!(shown(&db, edit), own);
    // Undo puts them back still copies of the VOD's.
    let state = db.edit_state(edit).unwrap().unwrap();
    db.restore_edit(edit, &state).unwrap();
    db.add_piece(edit, vod, (5.0, 25.0), "again", None).unwrap();
    assert_eq!(shown(&db, edit), own);
    assert_eq!(on_vod(&db, vod), said(&[(12.0, "Intro"), (15.0, "Raid"), (18.0, "Wow")]), "the VOD's as they were");
}

/// A clip put in an edit brings its own names for its chapters, unless the
/// edit has those chapters already: its own stay (edits.rs `Db::bring_marks`).
#[test]
fn a_clip_put_in_an_edit_brings_its_own_names() {
    let (db, vod, edit) = with_marks();
    let clip = db.add_clip(vod, 10.0, 14.0, "c", true).unwrap().id;
    db.set_mark_text(mark(&db, clip, "Intro"), Some("Cold open")).unwrap();
    let other = db.add_edit("f").unwrap().id;
    db.add_group(other, clip, None).unwrap();
    assert_eq!(shown(&db, other), said(&[(2.0, "Cold open")]));
    db.add_group(edit, clip, None).unwrap();
    assert_eq!(shown(&db, edit), said(&[(2.0, "Intro"), (5.0, "Raid"), (8.0, "Wow")]));
}

/// A chapter moved onto another VOD's moment is no copy of one of that VOD's,
/// so that VOD's still come with its footage (edits.rs `Db::move_mark_to`).
#[test]
fn a_chapter_moved_onto_another_vod_leaves_that_vod_s_to_come() {
    let (db, _, edit) = with_marks();
    let other = db.add_vod(&info("y")).unwrap().0.id;
    db.add_mark(other, "chapter", 12.0, Some("Theirs")).unwrap();
    db.add_piece(edit, other, (30.0, 40.0), "b", None).unwrap();
    db.move_mark_to(mark(&db, edit, "Intro"), other, 35.0).unwrap();
    db.add_piece(edit, other, (10.0, 20.0), "c", None).unwrap();
    assert!(shown(&db, edit).iter().any(|(_, text)| text == "Theirs"));
}

/// A clip taken out of an edit and put in again under a new name for its
/// chapter brings that name: the mark left from before shows nowhere, so it
/// isn't the edit's own (edits.rs `Db::bring_marks`: "one left from footage
/// taken out gives way to the one that comes"). One renamed in the edit still
/// is, when the VOD's footage comes back.
#[test]
fn a_clip_put_in_again_brings_its_new_name() {
    let (db, vod, _) = with_marks();
    let edit = db.add_edit("f").unwrap().id;
    let clip = db.add_clip(vod, 10.0, 14.0, "c", true).unwrap().id;
    db.add_group(edit, clip, None).unwrap();
    db.remove_edit_stretch(edit, 0.0, 4.0).unwrap();
    db.set_mark_text(mark(&db, clip, "Intro"), Some("Cold open")).unwrap();
    db.add_group(edit, clip, None).unwrap();
    assert_eq!(shown(&db, edit), said(&[(2.0, "Cold open")]));
    db.remove_edit_stretch(edit, 0.0, 4.0).unwrap();
    db.add_piece(edit, vod, (10.0, 14.0), "again", None).unwrap();
    assert_eq!(shown(&db, edit), said(&[(2.0, "Cold open")]));
}

/// A chapter moved in an edit onto footage since taken out of it shows
/// nowhere, so the VOD's comes again with its own (edits.rs
/// `Db::bring_marks`), and once.
#[test]
fn a_chapter_moved_to_footage_taken_out_comes_again() {
    let (db, vod, edit) = with_marks();
    db.add_piece(edit, vod, (40.0, 50.0), "b", None).unwrap();
    db.move_mark_to(mark(&db, edit, "Raid"), vod, 45.0).unwrap();
    for p in db.piece_rows(edit).unwrap() {
        db.remove_piece(p.id).unwrap();
    }
    db.add_piece(edit, vod, (10.0, 20.0), "a", None).unwrap();
    let all = said(&[(2.0, "Intro"), (5.0, "Raid"), (8.0, "Wow")]);
    assert_eq!(shown(&db, edit), all);
    db.add_piece(edit, vod, (40.0, 50.0), "b", None).unwrap();
    assert_eq!(shown(&db, edit), all, "the one left there was still beside it");
}

/// The marks of clip `id` as an older version copied them: without which of
/// the VOD's each is.
fn as_copied_before(db: &Db, id: i64) {
    db.conn.execute("UPDATE marks SET imported_as = NULL WHERE clip_id = ?1", [id]).unwrap();
}

/// A chapter copied into an edit by an older version, and moved there since,
/// is still that chapter of the VOD's (db.rs `Db::keep_key`: "once it's
/// moved, its moment no longer says").
#[test]
fn a_copy_from_before_moved_stays_so() {
    let (db, vod, edit) = with_marks();
    as_copied_before(&db, edit);
    db.move_mark_to(mark(&db, edit, "Raid"), vod, 16.0).unwrap();
    db.add_piece(edit, vod, (10.0, 20.0), "again", None).unwrap();
    assert_eq!(shown(&db, edit), said(&[(2.0, "Intro"), (6.0, "Raid"), (8.0, "Wow")]));
}

/// A chapter moved on the VOD is the same chapter, not another beside the
/// edit's copy, and one made since where it was is another (db.rs
/// `Db::add_mark`: "its copies in clips are known for its wherever it's
/// moved"); so too for a chapter made before chapters had keys, and for a copy
/// from then (`Db::keep_key`: "they keep it too"), whose clip isn't changed by
/// the move.
#[test]
fn a_chapter_moved_on_the_vod_is_not_another() {
    for before in ["neither", "the chapter", "both"] {
        let (db, vod, edit) = with_marks();
        if before != "neither" {
            as_copied_before(&db, db.vod_clip(vod).unwrap().unwrap());
            db.remove_piece(db.piece_rows(edit).unwrap()[0].id).unwrap();
            db.conn.execute("DELETE FROM marks WHERE clip_id = ?1", [edit]).unwrap();
            db.add_piece(edit, vod, (10.0, 20.0), "a", None).unwrap();
        }
        if before == "both" {
            as_copied_before(&db, edit);
        }
        let was = db.edit_state(edit).unwrap();
        let intro = db.marks(vod).unwrap()[0].id;
        db.move_mark(intro, 14.0).unwrap();
        assert_eq!(db.edit_state(edit).unwrap(), was, "from before: {before}");
        db.add_mark(vod, "chapter", 12.0, Some("New")).unwrap();
        db.add_piece(edit, vod, (10.0, 20.0), "again", None).unwrap();
        let mut names: Vec<String> = shown(&db, edit).into_iter().map(|(_, text)| text).collect();
        names.sort();
        assert_eq!(names, ["Intro", "New", "Raid", "Wow"], "from before: {before}");
    }
}

/// A clip put in again under a new name for its chapter brings that name also
/// where the edit has later footage of the VOD, which the chapter left behind
/// shows at (edits.rs `Db::marks_playing`: "not a chapter that only shows
/// where its VOD's next piece begins").
#[test]
fn a_clip_put_in_again_before_later_footage_brings_its_new_name() {
    let (db, vod, _) = with_marks();
    let edit = db.add_edit("f").unwrap().id;
    let clip = db.add_clip(vod, 10.0, 14.0, "c", true).unwrap().id;
    db.add_group(edit, clip, None).unwrap();
    db.add_piece(edit, vod, (100.0, 200.0), "z", None).unwrap();
    db.remove_edit_stretch(edit, 0.0, 4.0).unwrap();
    assert_eq!(shown(&db, edit), said(&[(0.0, "Intro")]), "left at the next piece");
    db.set_mark_text(mark(&db, clip, "Intro"), Some("Cold open")).unwrap();
    db.add_group(edit, clip, Some(0)).unwrap();
    assert_eq!(shown(&db, edit), said(&[(2.0, "Cold open")]));
}
