//! The specs of undo and redo (`undo`, `redo`, `set_view`), through the
//! commands as the page calls them: which change a view takes back or puts
//! back, what it answers and tells the page, what's kept and what's
//! forgotten. Then what putting a change back does to a clip bar, at
//! `restore` and its steps, where the library alone is enough.

use super::*;

use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};
use vodscribe_core::testkit::{Gate, eventually, library};

use crate::testkit::api_ts::answers;
use crate::testkit::{Folder, TestApp};

fn vod_view(id: i64) -> Value {
    json!({ "kind": "vod", "id": id })
}

fn edit_view(id: i64) -> Value {
    json!({ "kind": "edit", "id": id })
}

/// Undo in `view`, as Ctrl+Z asks it: what it did (`Done`), or null.
fn undo_in(app: &TestApp, view: Value) -> Result<Value, Value> {
    app.invoke("undo", json!({ "view": view }))
}

/// Redo in `view`, as Ctrl+Shift+Z asks it.
fn redo_in(app: &TestApp, view: Value) -> Result<Value, Value> {
    app.invoke("redo", json!({ "view": view }))
}

/// Undo in `view`: the label of what it took back, if anything.
fn undo(app: &TestApp, view: Value) -> Option<String> {
    undo_in(app, view).unwrap()["label"].as_str().map(String::from)
}

/// Redo in `view`: the label of what it put back, if anything.
fn redo(app: &TestApp, view: Value) -> Option<String> {
    redo_in(app, view).unwrap()["label"].as_str().map(String::from)
}

/// The page opens `view` (a VOD's, an edit's, or none).
fn open(app: &TestApp, view: Option<Value>) {
    app.invoke("set_view", json!({ "view": view })).unwrap();
}

/// A cut added at `time` of VOD `vod` (`add_mark`, no kind given).
fn add_cut(app: &TestApp, vod: i64, time: f64) {
    app.invoke("add_mark", json!({ "vodId": vod, "time": time, "kind": null, "text": null })).unwrap();
}

/// VOD `vod`'s marks' moments.
fn marks(app: &TestApp, vod: i64) -> Vec<f64> {
    let marks = app.invoke("list_marks", json!({ "vodId": vod })).unwrap();
    marks.as_array().unwrap().iter().map(|m| m["start"].as_f64().unwrap()).collect()
}

fn rename_edit(app: &TestApp, edit: i64, title: &str) {
    app.invoke("rename_edit", json!({ "id": edit, "title": title })).unwrap();
}

/// Edit `edit` as the Edit view loads it (`get_edit`).
fn get_edit(app: &TestApp, edit: i64) -> Value {
    app.invoke("get_edit", json!({ "id": edit })).unwrap()
}

fn edit_title(app: &TestApp, edit: i64) -> String {
    get_edit(app, edit)["edit"]["title"].as_str().unwrap().to_string()
}

/// Edit `edit`'s pieces, each its VOD's stretch.
fn pieces(app: &TestApp, edit: i64) -> Vec<(f64, f64)> {
    let view = get_edit(app, edit);
    view["pieces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["start"].as_f64().unwrap(), p["end"].as_f64().unwrap()))
        .collect()
}

/// A VOD of a minute and an edit of its first ten seconds, already there.
fn vod_and_edit(app: &TestApp) -> (i64, i64) {
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    (vod, app.edit_of(&[(vod, 0.0, 10.0)]))
}

/// Undo takes back the newest change first, then the one before it
/// (history.rs `undo`: "Undoes the newest change in `view`'s history"; 0.7.1
/// Fixes: "Undo undoes the latest change.").
#[test]
fn undo_takes_back_the_newest_change_first() {
    let app = TestApp::new();
    let (vod, edit) = vod_and_edit(&app);
    rename_edit(&app, edit, "Highlights");
    app.invoke("add_range_to_edit", json!({ "editId": edit, "vodId": vod, "start": 20.0, "end": 30.0 })).unwrap();
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Piece added"));
    assert_eq!(pieces(&app, edit), [(0.0, 10.0)]);
    assert_eq!(edit_title(&app, edit), "Highlights", "only the newest taken back");
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Edit renamed"));
    assert_eq!(edit_title(&app, edit), "Best of");
}

/// Redo puts back what was undone last, then what was undone before it
/// (history.rs, its module doc: "redo puts back what was undone last, the
/// same way"; 0.4.0: "Undo and redo (Ctrl+Z and Ctrl+Shift+Z, or ⌘Z and
/// ⇧⌘Z) for edits, marks and the clip bar.").
#[test]
fn redo_puts_back_what_was_undone_last_first() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    add_cut(&app, vod, 5.0);
    add_cut(&app, vod, 9.0);
    undo(&app, vod_view(vod));
    undo(&app, vod_view(vod));
    assert!(marks(&app, vod).is_empty());
    assert_eq!(redo(&app, vod_view(vod)).as_deref(), Some("Cut added"));
    assert_eq!(marks(&app, vod), [5.0], "the one undone last, the first cut");
    assert_eq!(redo(&app, vod_view(vod)).as_deref(), Some("Cut added"));
    assert_eq!(marks(&app, vod), [5.0, 9.0]);
    assert_eq!(redo_in(&app, vod_view(vod)), Ok(Value::Null), "nothing more to redo");
}

/// VOD `vod`'s marks, each its id and moment.
fn marks_by_id(app: &TestApp, vod: i64) -> Vec<(i64, f64)> {
    let marks = app.invoke("list_marks", json!({ "vodId": vod })).unwrap();
    marks.as_array().unwrap().iter().map(|m| (m["id"].as_i64().unwrap(), m["start"].as_f64().unwrap())).collect()
}

/// A mark undo moves back, and those it leaves, are the same marks to the
/// page, which has one selected by its id (crates/core edits.rs
/// `ids_put_back`: "what's selected on the page is still itself").
#[test]
fn undo_leaves_each_mark_its_id() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    // Not in time order, so numbered again from the first they'd differ.
    for time in [9.0, 5.0, 12.0] {
        add_cut(&app, vod, time);
    }
    let were = marks_by_id(&app, vod);
    let (moved, _) = were[1];
    app.invoke("move_mark", json!({ "id": moved, "time": 10.0 })).unwrap();
    let after = marks_by_id(&app, vod);
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Mark moved"));
    assert_eq!(marks_by_id(&app, vod), were);
    redo(&app, vod_view(vod));
    assert_eq!(marks_by_id(&app, vod), after);
}

/// An edit's pieces keep their ids through an undo too, the one it puts
/// back as it was among them (crates/core edits.rs `Db::restore_edit`: "its
/// items in order, each under the id it has").
#[test]
fn undo_leaves_each_piece_its_id() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let edit = app.edit_of(&[(vod, 0.0, 10.0), (vod, 20.0, 30.0), (vod, 40.0, 50.0)]);
    let ids = || -> Vec<i64> {
        let view = get_edit(&app, edit);
        view["pieces"].as_array().unwrap().iter().map(|p| p["id"].as_i64().unwrap()).collect()
    };
    // Not in the order they were made in, so numbered again they'd differ.
    app.invoke("move_piece", json!({ "id": ids()[2], "index": 0 })).unwrap();
    let were = ids();
    app.invoke("trim_piece", json!({ "id": were[1], "start": 2.0, "end": 8.0 })).unwrap();
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Piece resized"));
    assert_eq!(pieces(&app, edit), [(40.0, 50.0), (0.0, 10.0), (20.0, 30.0)]);
    assert_eq!(ids(), were);
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Piece moved"));
    assert_eq!(ids(), [were[1], were[2], were[0]]);
}

/// So does a group (a clip dropped into the edit), which the page may have
/// open, with the pieces in it.
#[test]
fn undo_leaves_a_group_its_id() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let edit = app.edit_of(&[(vod, 40.0, 50.0)]);
    let clip = app.make_clip(vod, "0:10", "0:20");
    app.invoke("add_to_edit", json!({ "editId": edit, "clipId": clip.id, "index": 0 })).unwrap();
    let ids = || -> Vec<(Option<i64>, Option<i64>)> {
        let view = get_edit(&app, edit);
        view["pieces"].as_array().unwrap().iter().map(|p| (p["id"].as_i64(), p["group"]["id"].as_i64())).collect()
    };
    let were = ids();
    assert!(were[0].1.is_some(), "the clip isn't a group");
    app.invoke("trim_piece", json!({ "id": were[0].0, "start": 12.0, "end": 18.0 })).unwrap();
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Piece resized"));
    assert_eq!(ids(), were);
    app.invoke("add_edit_mark", json!({ "editId": edit, "time": 5.0, "kind": "chapter", "text": "Landed" })).unwrap();
    undo(&app, edit_view(edit)).expect("nothing undone");
    assert_eq!(ids(), were);
}

/// Each document has its own history: undo in a VOD's view takes back the
/// VOD's change, not a newer one made to an edit in the edit's view
/// (history.rs, its module doc: "Each document (an edit; a VOD's marks and
/// clip bar) has its own history").
#[test]
fn each_document_has_its_own_history() {
    let app = TestApp::new();
    let (vod, edit) = vod_and_edit(&app);
    open(&app, Some(vod_view(vod)));
    add_cut(&app, vod, 5.0);
    open(&app, Some(edit_view(edit)));
    rename_edit(&app, edit, "Highlights");
    open(&app, Some(vod_view(vod)));
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Cut added"));
    assert_eq!(edit_title(&app, edit), "Highlights", "the edit's change is the edit's");
    assert_eq!(undo_in(&app, vod_view(vod)), Ok(Value::Null));
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Edit renamed"));
}

/// Undo in a VOD's view takes back a clip dropped from it on an edit: the
/// newest thing done there, before the VOD's own change (history.rs, its
/// module doc: undo "puts back the newest change to its document, or one
/// made from it to another document (a clip dropped on an edit from a VOD's
/// view)"; `set_view`: "the origin of changes made").
#[test]
fn undo_in_a_view_takes_back_a_clip_dropped_from_it_on_an_edit() {
    let app = TestApp::new();
    let (vod, edit) = vod_and_edit(&app);
    open(&app, Some(vod_view(vod)));
    let clip = app.make_clip(vod, "0:20", "0:30");
    add_cut(&app, vod, 5.0);
    app.invoke("add_to_edit", json!({ "editId": edit, "clipId": clip.id })).unwrap();
    assert_eq!(pieces(&app, edit).len(), 2);
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Piece added"));
    assert_eq!(pieces(&app, edit), [(0.0, 10.0)], "the drop taken back");
    assert_eq!(marks(&app, vod), [5.0], "the VOD's own change still there");
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Cut added"));
    // Redone from the VOD's view too: the drop is the newest undone there.
    assert_eq!(redo(&app, vod_view(vod)).as_deref(), Some("Cut added"));
    assert_eq!(redo(&app, vod_view(vod)).as_deref(), Some("Piece added"));
    assert_eq!(pieces(&app, edit).len(), 2);
}

/// Once the edit has changed since a clip was dropped on it from a VOD's
/// view, the drop is no longer the VOD's to undo but the edit's, after the
/// edit's newer change (history.rs, its module doc: "as long as that
/// document hasn't changed since").
#[test]
fn a_drop_on_an_edit_changed_since_is_the_edits_to_undo() {
    let app = TestApp::new();
    let (vod, edit) = vod_and_edit(&app);
    open(&app, Some(vod_view(vod)));
    let clip = app.make_clip(vod, "0:20", "0:30");
    add_cut(&app, vod, 5.0);
    app.invoke("add_to_edit", json!({ "editId": edit, "clipId": clip.id })).unwrap();
    open(&app, Some(edit_view(edit)));
    rename_edit(&app, edit, "Highlights");
    open(&app, Some(vod_view(vod)));
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Cut added"), "not the drop under the rename");
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Clip added"));
    assert_eq!(undo_in(&app, vod_view(vod)), Ok(Value::Null), "nor the drop after the VOD's own");
    assert_eq!(pieces(&app, edit).len(), 2, "the drop still in");
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Edit renamed"));
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Piece added"));
    assert_eq!(pieces(&app, edit), [(0.0, 10.0)]);
}

/// A change made after a redo is newer than what was redone: undo in the
/// VOD's view takes back the new cut before the drop redone just before it
/// (history.rs, its module doc: undo "puts back the newest change to its
/// document, or one made from it to another document").
#[test]
fn a_change_made_after_a_redo_is_undone_before_what_was_redone() {
    let app = TestApp::new();
    let (vod, edit) = vod_and_edit(&app);
    open(&app, Some(vod_view(vod)));
    let clip = app.make_clip(vod, "0:20", "0:30");
    app.invoke("add_to_edit", json!({ "editId": edit, "clipId": clip.id })).unwrap();
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Piece added"));
    assert_eq!(redo(&app, vod_view(vod)).as_deref(), Some("Piece added"));
    add_cut(&app, vod, 5.0);
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Cut added"), "the cut, made last");
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Piece added"));
}

/// With no view open, a change has no origin: it's its document's alone, and
/// undo in a VOD's view doesn't take it back (history.rs `set_view`: "The
/// view open now (an edit, a VOD, or neither), the origin of changes made").
#[test]
fn a_change_made_with_no_view_open_is_its_documents_alone() {
    let app = TestApp::new();
    let (vod, edit) = vod_and_edit(&app);
    let clip = app.make_clip(vod, "0:20", "0:30");
    open(&app, Some(vod_view(vod)));
    open(&app, None);
    app.invoke("add_to_edit", json!({ "editId": edit, "clipId": clip.id })).unwrap();
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Clip added"), "the VOD's own, not the drop");
    assert_eq!(pieces(&app, edit).len(), 2);
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Piece added"));
}

/// The page says what's open while an undo waits for the disk to write, as it
/// may for a minute (core db.rs `TURN`): on the window's thread, which doesn't
/// wait with it (history.rs `History`: "Not among the stacks, which an undo
/// has for as long as its writes wait for the disk").
#[test]
fn a_view_opened_while_an_undo_waits_for_the_disk_doesnt_wait_for_it() {
    let app = TestApp::new();
    let (vod, edit) = vod_and_edit(&app);
    app.invoke("add_range_to_edit", json!({ "editId": edit, "vodId": vod, "start": 20.0, "end": 30.0 })).unwrap();
    let writing = library::beside(&app.paths().db());
    writing.execute_batch("BEGIN IMMEDIATE").unwrap();
    let handle = app.handle().clone();
    let undoing = std::thread::spawn(move || step(&handle, Doc::Edit(edit), true));
    let waits = || app.state().history.stacks.try_lock().is_err();
    eventually("the undo waits", waits);
    let (handle, (tx, opened)) = (app.handle().clone(), mpsc::channel());
    let opening = std::thread::spawn(move || {
        set_view(handle, Some(Doc::Edit(edit)));
        let _ = tx.send(());
    });
    let (answered, waiting) = (opened.recv_timeout(Duration::from_secs(30)), waits());
    drop(writing);
    opening.join().unwrap();
    assert_eq!((answered, waiting), (Ok(()), true), "it waited for the undo");
    assert_eq!(undoing.join().unwrap().unwrap().unwrap().label, "Piece added");
}

/// A new change takes away what could be redone (history.rs
/// `History::record`: "Takes back what could be redone of it.").
#[test]
fn a_new_change_takes_away_what_could_be_redone() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    add_cut(&app, vod, 5.0);
    undo(&app, vod_view(vod));
    add_cut(&app, vod, 9.0);
    assert_eq!(redo_in(&app, vod_view(vod)), Ok(Value::Null));
    assert_eq!(marks(&app, vod), [9.0]);
}

/// With nothing to undo or redo, each answers nothing and changes nothing,
/// so the page can say so (history.rs `undo`: "what it was, if there was
/// one"; 0.7.0 Fixes: "Undo in the message offers Redo": it "says when
/// there's nothing left to undo").
#[test]
fn with_nothing_to_undo_or_redo_each_answers_nothing() {
    let app = TestApp::new();
    let (vod, edit) = vod_and_edit(&app);
    let was = get_edit(&app, edit);
    assert_eq!(undo_in(&app, edit_view(edit)), Ok(Value::Null));
    assert_eq!(redo_in(&app, edit_view(edit)), Ok(Value::Null));
    assert_eq!(undo_in(&app, vod_view(vod)), Ok(Value::Null));
    assert_eq!(get_edit(&app, edit), was, "the edit as it was");
    assert!(app.heard("restored").is_empty(), "nothing put back");
}

/// Undo and redo answer what they did: the document, the change as people
/// would say it, and the revision they left it at, a new one, as every
/// change to a document is (history.rs, its module doc: "undo and redo say
/// which they leave"; `Done`).
#[test]
fn undo_and_redo_answer_the_document_the_change_and_the_new_revision() {
    let app = TestApp::new();
    let (_, edit) = vod_and_edit(&app);
    rename_edit(&app, edit, "Highlights");
    let changed = get_edit(&app, edit)["edit"]["revision"].as_i64().unwrap();
    let undone = undo_in(&app, edit_view(edit)).unwrap();
    let now = get_edit(&app, edit)["edit"]["revision"].as_i64().unwrap();
    assert!(now > changed, "undone at revision {now}, not past {changed}");
    assert_eq!(undone, json!({ "doc": edit_view(edit), "label": "Edit renamed", "revision": now }));
    let redone = redo_in(&app, edit_view(edit)).unwrap();
    let again = get_edit(&app, edit)["edit"]["revision"].as_i64().unwrap();
    assert!(again > now, "redone at revision {again}, not past {now}");
    assert_eq!(redone, json!({ "doc": edit_view(edit), "label": "Edit renamed", "revision": again }));
}

/// The page hears which document undo or redo put back, and its revision
/// now, so what shows it loads it again (history.rs `step`: "tells the page
/// which document changed (`restored`)"; api.ts `restored`).
#[test]
fn the_page_hears_which_document_undo_and_redo_put_back() {
    let app = TestApp::new();
    let (vod, edit) = vod_and_edit(&app);
    add_cut(&app, vod, 5.0);
    let undone = undo_in(&app, vod_view(vod)).unwrap();
    rename_edit(&app, edit, "Highlights");
    let renamed = undo_in(&app, edit_view(edit)).unwrap();
    let redone = redo_in(&app, edit_view(edit)).unwrap();
    let said =
        |done: &Value| json!({ "kind": done["doc"]["kind"], "id": done["doc"]["id"], "revision": done["revision"] });
    assert_eq!(app.heard("restored"), [said(&undone), said(&renamed), said(&redone)]);
    assert_eq!(said(&undone), json!({ "kind": "vod", "id": vod, "revision": undone["revision"] }));
}

/// An undo that can't be put back (its clip deleted since) is refused, and
/// kept: once the clip is back, the same undo goes through (history.rs
/// `step`: "Kept, to try again: it's the newest of its stack still").
#[test]
fn an_undo_that_cant_be_put_back_is_refused_and_kept_to_try_again() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let clip = app.make_clip(vod, "0:10", "0:20");
    // Opened in the editor, a stretch of it taken out: a step in its own history.
    app.invoke("remove_stretch", json!({ "id": clip.id, "from": 2.0, "to": 3.0 })).unwrap();
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    assert!(undo_in(&app, edit_view(clip.id)).is_err(), "nothing to put it back on");
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Clip deleted"));
    app.made(clip.id);
    assert_eq!(undo(&app, edit_view(clip.id)).as_deref(), Some("Stretch removed"), "kept, and tried again");
    assert_eq!(pieces(&app, clip.id), [(10.0, 20.0)], "the clip whole again");
    app.made(clip.id);
}

/// An undo that fails part-way (the library's disk fills) has put some of it
/// back: the page hears what document that's in, at its revision now, and so
/// shows it (history.rs `step`: "What was put back by the time one fails is
/// shown too"). The rest comes with the next try. One that put nothing back says nothing.
#[test]
fn an_undo_that_fails_part_way_shows_what_it_put_back() {
    use vodscribe_core::testkit::library::refuses;
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let clips = [app.make_clip(vod, "0:10", "0:20").id, app.make_clip(vod, "0:30", "0:40").id];
    app.invoke("delete_clips", json!({ "ids": clips })).unwrap();
    let here = || clips.map(|id| app.clip(id).is_some());
    let revision = || {
        let db = app.db();
        db.revision(db.vod_clip(vod).unwrap().unwrap()).unwrap().unwrap()
    };
    let library = app.paths().db();

    let none = refuses(&library, "INSERT ON clips");
    undo_in(&app, vod_view(vod)).unwrap_err();
    assert_eq!((here(), app.heard("restored")), ([false, false], vec![]), "nothing put back");
    none.takes();

    let second = refuses(&library, &format!("INSERT ON clips WHEN NEW.id = {}", clips[1]));
    undo_in(&app, vod_view(vod)).unwrap_err();
    assert_eq!(here(), [true, false], "put back part-way");
    assert_eq!(app.heard("restored"), [json!({ "kind": "vod", "id": vod, "revision": revision() })]);
    second.takes();

    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Clips deleted"));
    assert_eq!((here(), app.heard("restored").len()), ([true, true], 2));
}

/// A change that couldn't be recorded (a damaged mark in the library: what the
/// VOD had can't be read) leaves nothing to undo, rather than an undo of the
/// change before it, which would take both away (history.rs `record`: "with
/// this change left out of it, undoing the one before would take back both").
#[test]
fn a_change_that_cant_be_recorded_leaves_none_before_it_to_undo() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    add_cut(&app, vod, 10.0);
    let library = vodscribe_core::testkit::library::beside(&app.paths().db());
    library.execute_batch("UPDATE marks SET text = x'00'").unwrap();
    add_cut(&app, vod, 20.0);
    library.execute_batch("UPDATE marks SET text = NULL").unwrap();
    assert_eq!(undo_in(&app, vod_view(vod)), Ok(Value::Null));
    assert_eq!(marks(&app, vod), [10.0, 20.0]);
    add_cut(&app, vod, 30.0);
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Cut added"), "nothing to undo from then on");
    assert_eq!(marks(&app, vod), [10.0, 20.0]);
}

/// The most changes undo keeps for a document is 200: the oldest beyond
/// that go (history.rs `KEEP`: "The most changes kept for each document").
#[test]
fn undo_keeps_the_newest_200_changes_of_a_document() {
    let app = TestApp::new();
    let (_, edit) = vod_and_edit(&app);
    for n in 1..=201 {
        rename_edit(&app, edit, &format!("Take {n}"));
    }
    for n in (1..=200).rev() {
        assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Edit renamed"));
        assert_eq!(edit_title(&app, edit), format!("Take {n}"));
    }
    assert_eq!(undo_in(&app, edit_view(edit)), Ok(Value::Null), "the first rename's step gone");
    assert_eq!(edit_title(&app, edit), "Take 1");
}

/// A mark moved by a key held down is one step, back to where the key found
/// it, however far it went; pressed again, it's a step of its own (history.rs
/// `Moved`: "whether the key was `held` down since the move before: that and
/// this are one step then").
#[test]
fn a_mark_moved_by_a_held_key_is_one_step() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    add_cut(&app, vod, 5.0);
    let id = marks_by_id(&app, vod)[0].0;
    let press = |time: f64, held: bool| {
        app.invoke("move_mark", json!({ "id": id, "time": time, "held": held })).unwrap();
    };
    press(6.0, false);
    // More of them than undo keeps changes.
    for n in 1..=(KEEP as i64) {
        press(6.0 + n as f64 / 10.0, true);
    }
    press(30.0, false);
    press(31.0, true);
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Mark moved"));
    assert_eq!(marks(&app, vod), [26.0], "the last press taken back");
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Mark moved"));
    assert_eq!(marks(&app, vod), [5.0], "the first press and all it was held for");
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Cut added"));
    redo(&app, vod_view(vod));
    redo(&app, vod_view(vod));
    assert_eq!(marks(&app, vod), [26.0]);
}

/// A held key's move goes on with no step but its own: not another mark's,
/// nor one that something undone came after (history.rs `go_on`: "`doc`'s
/// newest change, if its key is held since that moved it, and `doc` is as
/// that left it (`before` this move), nothing undone since").
#[test]
fn a_held_key_goes_on_with_its_own_step_alone() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    add_cut(&app, vod, 5.0);
    add_cut(&app, vod, 20.0);
    let ids: Vec<i64> = marks_by_id(&app, vod).iter().map(|m| m.0).collect();
    let hold = |id: i64, time: f64| {
        app.invoke("move_mark", json!({ "id": id, "time": time, "held": true })).unwrap();
    };
    hold(ids[0], 6.0);
    hold(ids[1], 21.0);
    undo(&app, vod_view(vod));
    assert_eq!(marks(&app, vod), [6.0, 20.0], "the other mark's move alone");
    hold(ids[0], 7.0);
    assert_eq!(redo_in(&app, vod_view(vod)), Ok(Value::Null), "a change of its own, which takes away the redo");
    undo(&app, vod_view(vod));
    assert_eq!(marks(&app, vod), [6.0, 20.0]);
}

/// So is a piece's edge moved by a key held down (edits.rs `trim_piece`:
/// "`held`, by a key held down since the trim before").
#[test]
fn a_piece_trimmed_by_a_held_key_is_one_step() {
    let app = TestApp::new();
    let (_, edit) = vod_and_edit(&app);
    let piece = get_edit(&app, edit)["pieces"][0]["id"].clone();
    for (end, held) in [(9.0, false), (8.0, true), (7.0, true)] {
        app.invoke("trim_piece", json!({ "id": piece, "start": 0.0, "end": end, "held": held })).unwrap();
    }
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Piece resized"));
    assert_eq!(pieces(&app, edit), [(0.0, 10.0)]);
    assert_eq!(undo_in(&app, edit_view(edit)), Ok(Value::Null));
}

/// A deleted edit isn't undone: its history goes with it, the clips dropped
/// on it from a VOD's view too (history.rs, its module doc: "deleting a VOD
/// or an edit aren't undone"; `forget`: "Forgets `doc`'s history (it's
/// deleted)"). A removed VOD's is vods/tests/removing.rs
/// `a_removed_vods_undo_history_goes_with_it`.
#[test]
fn a_deleted_edits_history_goes_with_it() {
    let app = TestApp::new();
    let (vod, edit) = vod_and_edit(&app);
    open(&app, Some(vod_view(vod)));
    let clip = app.make_clip(vod, "0:20", "0:30");
    app.invoke("add_to_edit", json!({ "editId": edit, "clipId": clip.id })).unwrap();
    rename_edit(&app, edit, "Highlights");
    app.invoke("delete_edit", json!({ "id": edit })).unwrap();
    assert_eq!(undo_in(&app, edit_view(edit)), Ok(Value::Null));
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Clip added"), "the VOD's own, not the drop");
    assert!(app.invoke("get_edit", json!({ "id": edit })).is_err(), "still deleted");
}

/// A new edit made for `items` of what's picked, as "Add to edit… › New
/// edit" makes it: the edit, then what goes in it. On its clip bar if `bar`.
fn new_edit_with(app: &TestApp, items: Value, bar: bool) -> i64 {
    let edit = app.invoke("create_edit", json!({})).unwrap()["id"].as_i64().unwrap();
    app.invoke("put_in_edit", json!({ "editId": edit, "items": items, "bar": bar })).unwrap();
    edit
}

/// The edits in the library's list, each its id and title.
fn listed(app: &TestApp) -> Vec<(i64, String)> {
    let edits = app.invoke("list_edits", json!({})).unwrap();
    let edits = edits.as_array().unwrap().iter();
    edits.map(|e| (e["id"].as_i64().unwrap(), e["title"].as_str().unwrap().to_string())).collect()
}

/// Undoing what was put in an edit made for it takes the edit away too, and
/// redo brings it back with what was in it, from the VOD's view it was made
/// from and by the edit itself, as the toast's buttons ask it (history.rs, its
/// module doc: "goes with the undo of that, and comes back with its redo, under
/// its own id").
#[test]
fn undoing_what_a_new_edit_was_made_for_takes_the_edit_away_and_redo_brings_it_back() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let older = app.edit_of(&[(vod, 0.0, 10.0)]);
    open(&app, Some(vod_view(vod)));
    let items = json!([
        { "kind": "range", "vodId": vod, "start": 20.0, "end": 30.0 },
        { "kind": "range", "vodId": vod, "start": 40.0, "end": 45.0 },
    ]);
    let edit = new_edit_with(&app, items, false);
    let before = [(older, "Best of".to_string())];
    let with_it = [(edit, "Edit 1".to_string()), before[0].clone()];
    assert_eq!(listed(&app), with_it);
    for view in [vod_view(vod), edit_view(edit)] {
        assert_eq!(undo(&app, view.clone()).as_deref(), Some("Pieces added"), "{view}");
        assert_eq!(listed(&app), before, "{view}: the new edit left in the library, empty");
        assert_eq!(redo(&app, view.clone()).as_deref(), Some("Pieces added"), "{view}");
        assert_eq!(listed(&app), with_it, "{view}: not back where it was, as it was named");
        assert_eq!(pieces(&app, edit), [(20.0, 30.0), (40.0, 45.0)], "{view}");
    }
}

/// The page hears that an edit undone so is gone, as when one is deleted,
/// and nothing of it to load again; redone, it hears of the edit before it's
/// told to load it (history.rs `step`: "has nothing to load again: the page
/// has heard it's gone"; `BarQueue::edit_back`).
#[test]
fn the_page_hears_that_a_new_edit_went_with_its_undo_and_is_back_with_its_redo() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let edit = new_edit_with(&app, json!([{ "kind": "range", "vodId": vod, "start": 20.0, "end": 30.0 }]), false);
    undo(&app, edit_view(edit));
    assert_eq!(app.heard("edit-removed"), [json!(edit)]);
    assert_eq!(app.heard("restored"), [] as [Value; 0], "told to load an edit that's gone");
    let told = app.heard("edit").len();
    redo(&app, edit_view(edit));
    let news = app.heard("edit");
    assert_eq!(news.len(), told + 1, "not told it's back");
    assert_eq!((&news[told]["id"], &news[told]["pieces"]), (&json!(edit), &json!(1)));
    assert_eq!(app.heard("restored").len(), 1);
}

/// Clips put on a new edit's clip bar go with the edit, their files too, and
/// redo makes them again (history.rs `Snapshot::Edit`: "put back so, it
/// goes"; `restore`: "A clip made anew keeps the id it had").
#[test]
fn a_new_edits_clips_go_with_it_and_are_made_again_by_redo() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let edit = new_edit_with(&app, json!([{ "kind": "range", "vodId": vod, "start": 20.0, "end": 30.0 }]), true);
    let on_bar = || app.db().bar_clips(edit).unwrap();
    let clip = app.made(on_bar()[0].id);
    let file = std::path::PathBuf::from(clip.file_path.unwrap());
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Clip added"));
    assert_eq!(listed(&app), []);
    assert!(!file.exists(), "its clip's file left behind");
    assert_eq!(redo(&app, edit_view(edit)).as_deref(), Some("Clip added"));
    assert_eq!(on_bar().iter().map(|c| c.id).collect::<Vec<_>>(), [clip.id]);
    assert_eq!(app.made(clip.id).status, ClipStatus::Ready);
}

/// A new edit changed since stays, empty, when all of it is undone from
/// elsewhere (a toast's Undo): its later changes can still be redone, and only
/// in it (history.rs `goes`: "Not ... with later changes to it undone before:
/// ... the way back to them would go with it").
#[test]
fn a_new_edit_with_later_changes_to_redo_stays_when_its_first_is_undone() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let edit = new_edit_with(&app, json!([{ "kind": "range", "vodId": vod, "start": 20.0, "end": 30.0 }]), false);
    rename_edit(&app, edit, "Highlights");
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Edit renamed"));
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Piece added"));
    assert_eq!(listed(&app), [(edit, "Edit 1".to_string())], "gone, and its redo with it");
    assert!(pieces(&app, edit).is_empty());
    assert_eq!(undo_in(&app, edit_view(edit)), Ok(Value::Null), "a step for its making");
    assert_eq!(redo(&app, edit_view(edit)).as_deref(), Some("Piece added"));
    assert_eq!(redo(&app, edit_view(edit)).as_deref(), Some("Edit renamed"));
    assert_eq!(listed(&app), [(edit, "Highlights".to_string())]);
    assert_eq!(pieces(&app, edit), [(20.0, 30.0)]);
}

/// A new edit that's open stays, empty, when what was put in it is undone
/// there, for redo to find (history.rs `goes`: "Not while it's the view
/// open").
#[test]
fn a_new_edit_open_stays_when_its_first_change_is_undone() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let edit = new_edit_with(&app, json!([{ "kind": "range", "vodId": vod, "start": 20.0, "end": 30.0 }]), false);
    open(&app, Some(edit_view(edit)));
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Piece added"));
    assert_eq!(listed(&app), [(edit, "Edit 1".to_string())], "gone while it was open");
    assert_eq!(app.heard("edit-removed"), [] as [Value; 0]);
    assert_eq!(redo(&app, edit_view(edit)).as_deref(), Some("Piece added"));
    assert_eq!(pieces(&app, edit), [(20.0, 30.0)]);
}

/// A new edit stays while the clipboard holds a clip of its bar, so a paste
/// still has the clip's file (history.rs `goes`: "or is held by the
/// clipboard, for a paste of its file").
#[test]
fn a_new_edit_whose_clip_was_copied_stays_with_the_clips_file() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let edit = new_edit_with(&app, json!([{ "kind": "range", "vodId": vod, "start": 20.0, "end": 30.0 }]), true);
    let clip = app.db().bar_clips(edit).unwrap()[0].id;
    let clip = app.made(clip);
    let file = std::path::PathBuf::from(clip.file_path.unwrap());
    app.invoke("copy_items", json!({ "items": [{ "kind": "clip", "id": clip.id }] })).unwrap();
    app.invoke("copied_text", json!({ "text": "copied" })).unwrap();
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Clip added"));
    assert!(file.is_file(), "the file a paste takes was deleted");
    assert_eq!(listed(&app), [(edit, "Edit 1".to_string())]);
    assert_eq!(redo(&app, edit_view(edit)).as_deref(), Some("Clip added"));
    let back = app.db().clip(clip.id).unwrap().unwrap();
    assert_eq!((back.shown, back.status), (true, ClipStatus::Ready), "made again");
}

/// A new edit, "Edit 1", with a clip on its clip bar, made, whose video is gone
/// since: deleted from this computer or, `on_site`, no longer on its site. And
/// that clip, with what its file holds, which no other does.
fn new_edit_of_a_lost_video(app: &TestApp, on_site: bool) -> (i64, vodscribe_core::db::Clip, Vec<u8>) {
    let vod = if on_site {
        app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0)
    } else {
        app.add_video_file("Day 3.mp4", 60.0)
    };
    let edit = new_edit_with(app, json!([{ "kind": "range", "vodId": vod.id, "start": 20.0, "end": 30.0 }]), true);
    let clip = app.db().bar_clips(edit).unwrap()[0].id;
    let clip = app.made(clip);
    match &vod.source_path {
        Some(file) => std::fs::remove_file(file).unwrap(),
        None => app.yt_dlp.refuses(&vod.info.url),
    }
    let held = b"the last copy of that moment".to_vec();
    std::fs::write(clip.file_path.as_deref().unwrap(), &held).unwrap();
    (edit, clip, held)
}

/// What new edit `edit` was made for undone up to where the file of its clip
/// `clip`, held, is listed to stay for the redo, and no further: the edit and
/// the clip are there still, as when the library couldn't be written then.
fn undone_till_its_listed(app: &TestApp, edit: i64, clip: i64) {
    // Open, it stays, with its clip held: as `edits::remove` finds the two.
    open(app, Some(edit_view(edit)));
    undo(app, edit_view(edit));
    let db = app.db();
    let on_bar = db.bar_clips(edit).unwrap();
    assert_eq!(crate::clips::keep_for_redo(app.handle(), &db, &on_bar).unwrap(), [clip]);
}

/// Clip `id` is on its bar, ready with a file that holds `held`.
fn is_back(app: &TestApp, id: i64, held: &[u8]) {
    let back = app.made(id);
    assert_eq!((back.shown, back.status, back.error.as_deref()), (true, ClipStatus::Ready, None));
    let file = std::fs::read(back.file_path.unwrap()).expect("its file is gone");
    assert!(file == held, "not the file it had");
}

/// How many files and folders there are among the clips' files.
fn in_clips_folder(app: &TestApp) -> usize {
    app.in_homes(vodscribe_core::homes::Home::clips).len()
}

/// A new edit goes with the undo of what it was made for though the video of a
/// clip on its bar isn't on this computer, and nothing could make that again:
/// its redo brings both back under their ids, the clip with the file and the
/// picture it had, as often as it's asked. Not redone, the file goes at the
/// next start (history.rs `goes`: "goes with it, made or not: its file stays").
#[test]
fn a_new_edits_clip_whose_video_is_gone_goes_with_it_and_has_its_file_back_by_redo() {
    for on_site in [false, true] {
        let app = TestApp::new();
        let (edit, clip, held) = new_edit_of_a_lost_video(&app, on_site);
        for _ in 0..2 {
            assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Clip added"), "on a site: {on_site}");
            assert_eq!(listed(&app), [], "on a site: {on_site}: the new edit left in the library, empty");
            assert!(app.clip(clip.id).is_none(), "on a site: {on_site}: its clip left");
            assert_eq!(redo(&app, edit_view(edit)).as_deref(), Some("Clip added"), "on a site: {on_site}");
            assert_eq!(listed(&app), [(edit, "Edit 1".to_string())], "on a site: {on_site}");
            is_back(&app, clip.id, &held);
            assert!(app.paths().clip_thumb(clip.id).is_file(), "on a site: {on_site}: without its picture");
        }
        undo(&app, edit_view(edit));
        let next = TestApp::on(app.quit());
        assert_eq!(listed(&next), [], "on a site: {on_site}");
        assert_eq!(in_clips_folder(&next), 0, "on a site: {on_site}: its clip's file left for good");
        assert!(!next.paths().clip_thumb(clip.id).exists(), "on a site: {on_site}: its clip's picture left");
    }
}

/// VODscribe killed as an undo takes such an edit away leaves nothing of its
/// clip: the file listed to stay and the clip held still, the next start
/// deletes both, and the edit stays, empty; the two gone, it deletes the file
/// (clips.rs `keep_for_redo`: "killed in between, the next start deletes the
/// clip, held still, with it").
#[test]
fn a_new_edit_undone_as_the_app_is_killed_leaves_no_file_of_its_clip() {
    for gone in [false, true] {
        let app = TestApp::new();
        let (edit, clip, _) = new_edit_of_a_lost_video(&app, false);
        if gone {
            undo(&app, edit_view(edit));
        } else {
            undone_till_its_listed(&app, edit, clip.id);
        }
        assert!(std::path::Path::new(clip.file_path.as_deref().unwrap()).is_file(), "gone: {gone}: not kept");
        let folder = Folder::new();
        crate::files::copy_as_killed(&app.paths(), &folder.paths());
        let next = TestApp::on(folder);
        assert!(next.clip(clip.id).is_none(), "gone: {gone}: its clip left");
        assert_eq!(in_clips_folder(&next), 0, "gone: {gone}: its clip's file left for good");
        assert_eq!(listed(&next).len(), usize::from(!gone), "gone: {gone}");
    }
}

/// While the file of its clip can't be listed to stay, the list not written (a
/// folder in the way), such an edit stays, empty, and its redo gives the clip
/// back with that file (edits.rs `remove`: "so does the edit, empty, with the
/// clips still held").
#[test]
fn a_new_edit_stays_while_its_clips_file_cant_be_listed() {
    let app = TestApp::new();
    let (edit, clip, held) = new_edit_of_a_lost_video(&app, false);
    std::fs::create_dir_all(app.paths().replaced().with_extension("json.part").join("in the way")).unwrap();
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Clip added"));
    assert_eq!(listed(&app), [(edit, "Edit 1".to_string())], "gone, with nothing to say whose the file is");
    assert!(std::path::Path::new(clip.file_path.as_deref().unwrap()).is_file(), "its clip's file went");
    assert_eq!(redo(&app, edit_view(edit)).as_deref(), Some("Clip added"));
    is_back(&app, clip.id, &held);
    assert_eq!(app.made(clip.id).file_path, clip.file_path, "not the clip itself");
}

/// An edit that couldn't go once its clip's file was listed to stay, its redo
/// puts that clip itself back, and the file is its own again. So once the file
/// itself goes to another app, on a disk that takes no hard links, it stays
/// when the clip is made again: at the next start, and when everything is
/// deleted (clipboard.rs `unhold`: "Its file is its own again, not one listed
/// to stay for this redo").
#[test]
fn a_file_listed_for_a_redo_and_given_to_another_app_since_stays() {
    for erased in [false, true] {
        let app = TestApp::new();
        app.takes_no_hard_links();
        let vod = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0);
        let edit = new_edit_with(&app, json!([{ "kind": "range", "vodId": vod.id, "start": 20.0, "end": 30.0 }]), true);
        let clip = app.db().bar_clips(edit).unwrap()[0].id;
        let clip = app.made(clip);
        undone_till_its_listed(&app, edit, clip.id);
        assert_eq!(redo(&app, edit_view(edit)).as_deref(), Some("Clip added"));
        let back = app.made(clip.id);
        assert_eq!(back.file_path, clip.file_path, "not the clip itself");
        let given = app.dragged_out(&back);
        assert_eq!(given.to_str(), clip.file_path.as_deref(), "a drag here hands out the clip's own file");
        let held = std::fs::read(&given).unwrap();
        app.invoke("remove_stretch", json!({ "id": clip.id, "from": 3.0, "to": 5.0 })).unwrap();
        let again = app.made(clip.id);
        assert_eq!((again.status, again.error.as_deref()), (ClipStatus::Ready, None));
        assert_ne!(again.file_path, clip.file_path, "not made again");
        let folder = if erased {
            app.invoke("erase_everything", json!({ "word": "delete" })).unwrap();
            app.exited().1
        } else {
            app.quit()
        };
        let _next = TestApp::on(folder);
        assert!(std::fs::read(&given).is_ok_and(|now| now == held), "erased: {erased}: another app's file went");
    }
}

/// Killed once that's redone, the clip's turn in the queue not come yet, it has
/// its file back at the next start, and keeps it at the one after.
#[test]
fn a_new_edit_redone_as_the_app_is_killed_has_its_clips_file_at_the_next_start() {
    let app = TestApp::new();
    let (edit, clip, held) = new_edit_of_a_lost_video(&app, false);
    undo(&app, edit_view(edit));
    let other = app.add_video_file("Day 4.mp4", 60.0);
    let making = Gate::new();
    app.holds_cut_ends(&making);
    app.add_clip(other.id, "0:10", "0:20").unwrap();
    making.reached();
    redo(&app, edit_view(edit));
    let folder = Folder::new();
    crate::files::copy_as_killed(&app.paths(), &folder.paths());
    making.open();
    let next = TestApp::on(folder);
    is_back(&next, clip.id, &held);
    is_back(&TestApp::on(next.quit()), clip.id, &held);
}

/// The name another app was given such a clip's file by stays, the edit undone
/// once, or redone and undone again, and the file itself gone at the next start
/// (clips.rs `keep_for_redo`: "but for those another app may have").
#[test]
fn a_name_given_of_a_new_edits_clip_stays_though_its_edit_is_undone() {
    for again in [false, true] {
        let app = TestApp::new();
        let (edit, clip, held) = new_edit_of_a_lost_video(&app, false);
        app.invoke("show_clip", json!({ "id": clip.id })).unwrap();
        let name = app.desktop().shown().pop().expect("nothing shown");
        undo(&app, edit_view(edit));
        if again {
            redo(&app, edit_view(edit));
            is_back(&app, clip.id, &held);
            undo(&app, edit_view(edit));
        }
        let next = TestApp::on(app.quit());
        assert!(std::fs::read(&name).is_ok_and(|now| now == held), "again: {again}: the name another app took went");
        assert_eq!(in_clips_folder(&next), 1, "again: {again}: its clip's file left beside its name's folder");
    }
}

/// An edit given a name before anything is in it is the user's: it stays,
/// empty, when what was put in it is undone (history.rs, its module doc:
/// "One that has been given a name first is the user's, and stays, empty").
#[test]
fn an_edit_named_before_anything_is_in_it_stays_when_that_is_undone() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let edit = app.invoke("create_edit", json!({})).unwrap()["id"].as_i64().unwrap();
    rename_edit(&app, edit, "Highlights");
    app.invoke("add_range_to_edit", json!({ "editId": edit, "vodId": vod, "start": 20.0, "end": 30.0 })).unwrap();
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Piece added"));
    assert_eq!(listed(&app), [(edit, "Highlights".to_string())]);
    assert!(pieces(&app, edit).is_empty());
}

/// A new edit rendered since stays, with its video, when what was put in it
/// is undone (history.rs, its module doc: "Renders, downloads and deleting a
/// VOD or an edit aren't undone"; `goes`: "nor with a video, made or being
/// made").
#[test]
fn a_new_edit_with_a_video_stays_when_what_was_put_in_it_is_undone() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let edit = new_edit_with(&app, json!([{ "kind": "range", "vodId": vod, "start": 20.0, "end": 30.0 }]), false);
    app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
    let now = crate::edits::made_now(app.handle());
    let rendered = || app.db().edit(edit, now).unwrap().filter(|e| e.status == ClipStatus::Ready);
    let video = || rendered().and_then(|e| e.file_path);
    vodscribe_core::testkit::eventually("the edit rendered", || video().is_some());
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Piece added"));
    assert!(pieces(&app, edit).is_empty());
    assert!(std::path::Path::new(&video().expect("its video taken away")).is_file());
    assert_eq!(redo(&app, edit_view(edit)).as_deref(), Some("Piece added"));
    assert_eq!(pieces(&app, edit), [(20.0, 30.0)]);
}

/// A new edit being transcribed stays when what was put in it is undone, as
/// the list of jobs still shows it (history.rs `goes`: "nor while what it
/// asked to be transcribed waits or runs").
#[test]
fn a_new_edit_being_transcribed_stays_when_what_was_put_in_it_is_undone() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    open(&app, Some(vod_view(vod)));
    let edit = new_edit_with(&app, json!([{ "kind": "range", "vodId": vod, "start": 20.0, "end": 30.0 }]), false);
    // (No test installs the transcriber: it waits.)
    app.awaits_model();
    app.invoke("transcribe_edit", json!({ "id": edit })).unwrap();
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Piece added"));
    assert_eq!(listed(&app), [(edit, "Edit 1".to_string())], "gone, its transcription still waiting");
    assert_eq!(app.db().requests_asked_by(edit).unwrap().len(), 1);
}

/// One whose transcription is only paused goes, and that ends with it: no
/// edit would show it any more (edits.rs `remove`: "What it had asked to be
/// transcribed, paused or failed by now, ends as there").
#[test]
fn a_new_edits_paused_transcription_ends_as_the_edit_goes_with_its_undo() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    open(&app, Some(vod_view(vod)));
    let edit = new_edit_with(&app, json!([{ "kind": "range", "vodId": vod, "start": 20.0, "end": 30.0 }]), false);
    let state = app.state();
    let (_held, _) = state.worker.hold_starts();
    app.awaits_model();
    app.invoke("transcribe_edit", json!({ "id": edit })).unwrap();
    app.invoke("pause_vod", json!({ "id": vod })).unwrap();
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Piece added"));
    assert_eq!(listed(&app), []);
    assert_eq!(app.db().requests(vod).unwrap(), [], "asked by an edit that's gone");
    assert_eq!(redo(&app, vod_view(vod)).as_deref(), Some("Piece added"));
    assert_eq!(pieces(&app, edit), [(20.0, 30.0)]);
}

/// A render isn't a change undo takes back: undo after it takes back the
/// change before it (history.rs, its module doc: "Renders, downloads and
/// deleting a VOD or an edit aren't undone").
#[test]
fn a_render_is_no_step_to_undo() {
    let app = TestApp::new();
    let (_, edit) = vod_and_edit(&app);
    rename_edit(&app, edit, "Highlights");
    let steps = app.state().history.steps(Doc::Edit(edit));
    app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
    let now = crate::edits::made_now(app.handle());
    vodscribe_core::testkit::eventually("the edit rendered", || {
        app.db().edit(edit, now).unwrap().is_some_and(|e| e.status == ClipStatus::Ready)
    });
    assert_eq!(app.state().history.steps(Doc::Edit(edit)), steps, "no step for the render");
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Edit renamed"));
    assert_eq!(edit_title(&app, edit), "Best of");
}

/// Undo in a clip opened from the clip bar puts back what was done to
/// that clip, not to one deleted before it: the new clip's id is one
/// never given before (core db.rs `clip_ids_are_never_reused`), so the
/// deleted clip's steps, kept under its id, aren't the new one's (0.7.3
/// Fixes: "Undo no longer changes another clip.").
#[test]
fn undo_in_a_new_clip_never_brings_back_a_deleted_one() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let old = app.make_clip(vod.id, "0:10", "0:20");
    // Opened in the editor, a stretch of it taken out: a step to undo.
    app.invoke("remove_stretch", json!({ "id": old.id, "from": 2.0, "to": 3.0 })).unwrap();
    app.invoke("delete_clip", json!({ "id": old.id })).unwrap();
    let new = app.make_clip(vod.id, "0:30", "0:40");
    let undone = app.invoke("undo", json!({ "view": { "kind": "edit", "id": new.id } })).unwrap();
    assert_eq!(undone, Value::Null, "nothing to undo in the new clip");
    let clip = app.clip(new.id).unwrap();
    assert_eq!((clip.start, clip.end), (30.0, 40.0), "the new clip as it was made");
    assert_ne!(new.id, old.id, "the deleted clip's id isn't given out again");
}

/// Undo of a delete brings the clip back, made anew under its own id, and
/// an undo past it of a change to that clip changes the clip brought
/// back, rather than making another beside it (the clip e2e scenario:
/// resized, deleted, then both undone; 0.7.3 Fixes: "Undo past a delete
/// keeps one clip.").
#[test]
fn undo_past_a_delete_changes_the_clip_it_brought_back() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:01", "0:03");
    app.invoke("set_clip_range", json!({ "id": clip.id, "start": 1.0, "end": 4.0 })).unwrap();
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    let view = json!({ "view": { "kind": "vod", "id": vod.id } });
    app.invoke("undo", view.clone()).unwrap();
    let on = || -> Vec<_> { app.clips(vod.id).into_iter().map(|c| (c.start, c.end)).collect() };
    assert_eq!(on(), [(1.0, 4.0)], "the delete undone");
    app.invoke("undo", view.clone()).unwrap();
    assert_eq!(on(), [(1.0, 3.0)], "the resize undone, on the clip brought back");
    // Redone twice: resized again, then deleted.
    app.invoke("redo", view.clone()).unwrap();
    assert_eq!(on(), [(1.0, 4.0)], "the resize redone");
    app.invoke("redo", view).unwrap();
    assert_eq!(on(), [], "the delete redone");
    // Its files made or stopped before the test ends.
    for c in app.clips(vod.id) {
        app.made(c.id);
    }
}

/// As above with a clip that isn't the newest, which an undo of its
/// delete made anew under a new id in 0.7.2 already: undone past the
/// delete, the resize changes the clip brought back, and the other
/// clip stays as it is (0.7.3 Fixes: "Undo past a delete keeps one clip.").
#[test]
fn undo_past_the_delete_of_an_older_clip_changes_the_clip_it_brought_back() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let older = app.make_clip(vod.id, "0:01", "0:03");
    app.make_clip(vod.id, "0:10", "0:12");
    app.invoke("set_clip_range", json!({ "id": older.id, "start": 1.0, "end": 4.0 })).unwrap();
    app.invoke("delete_clip", json!({ "id": older.id })).unwrap();
    let view = json!({ "view": { "kind": "vod", "id": vod.id } });
    app.invoke("undo", view.clone()).unwrap();
    app.invoke("undo", view).unwrap();
    let mut on: Vec<_> = app.clips(vod.id).into_iter().map(|c| (c.start, c.end)).collect();
    on.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(on, [(1.0, 3.0), (10.0, 12.0)], "the resize undone, on the clip brought back");
    // Their files made before the test ends.
    for c in app.clips(vod.id) {
        app.made(c.id);
    }
}

/// Clip `clip`'s revision, which every change to it moves on.
fn revision_of(app: &TestApp, clip: i64) -> i64 {
    app.clip(clip).unwrap().revision
}

/// Clip `clip`'s name on its pill.
fn pill(app: &TestApp, clip: i64) -> String {
    app.clip(clip).unwrap().title
}

/// VOD `vod`'s title, as its page has it.
fn vod_title(app: &TestApp, vod: i64) -> String {
    app.db().vod(vod).unwrap().unwrap().info.title
}

fn rename_pill(app: &TestApp, clip: i64, title: &str) {
    app.invoke("rename_clip", json!({ "id": clip, "title": title })).unwrap();
}

/// Clip `clip` resized from its clip bar.
fn resize(app: &TestApp, clip: i64, start: f64, end: f64) {
    app.invoke("set_clip_range", json!({ "id": clip, "start": start, "end": end })).unwrap();
}

/// `from`..`to` seconds of clip `clip` taken out in the editor.
fn take_out(app: &TestApp, clip: i64, from: f64, to: f64) {
    app.invoke("remove_stretch", json!({ "id": clip, "from": from, "to": to })).unwrap();
}

/// A pill renamed, then a stretch of the clip taken out in the editor: undo
/// in the VOD's view gives back the name alone, and redo the new one, what
/// the editor did kept both times (history.rs, its module doc: "a step puts
/// back only the parts of a clip its change touched").
#[test]
fn undo_of_a_pills_rename_keeps_what_the_editor_changed_since() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let clip = app.make_clip(vod, "0:10", "0:20");
    rename_pill(&app, clip.id, "The landing");
    take_out(&app, clip.id, 2.0, 3.0);
    let cut = [(10.0, 12.0), (13.0, 20.0)];
    let changed = revision_of(&app, clip.id);
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Clip renamed"));
    assert_eq!((pill(&app, clip.id), pieces(&app, clip.id)), (clip.title.clone(), cut.to_vec()));
    assert!(revision_of(&app, clip.id) > changed, "an undo is a change of its own");
    assert_eq!(redo(&app, vod_view(vod)).as_deref(), Some("Clip renamed"));
    assert_eq!((pill(&app, clip.id), pieces(&app, clip.id)), ("The landing".into(), cut.to_vec()));
    // The editor's own step is still there to undo, and keeps the name.
    assert_eq!(undo(&app, edit_view(clip.id)).as_deref(), Some("Stretch removed"));
    assert_eq!((pill(&app, clip.id), pieces(&app, clip.id)), ("The landing".into(), vec![(10.0, 20.0)]));
    app.made(clip.id);
}

/// The other order: a stretch taken out in the editor, then the pill
/// renamed: undo in the editor brings the stretch back and keeps the name
/// (history.rs, its module doc: "the rest left as it is now").
#[test]
fn undo_in_the_editor_keeps_a_rename_made_on_the_clip_bar_since() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let clip = app.make_clip(vod, "0:10", "0:20");
    take_out(&app, clip.id, 2.0, 3.0);
    rename_pill(&app, clip.id, "The landing");
    assert_eq!(undo(&app, edit_view(clip.id)).as_deref(), Some("Stretch removed"));
    assert_eq!((pill(&app, clip.id), pieces(&app, clip.id)), ("The landing".into(), vec![(10.0, 20.0)]));
    assert_eq!(redo(&app, edit_view(clip.id)).as_deref(), Some("Stretch removed"));
    assert_eq!(pill(&app, clip.id), "The landing");
    assert_eq!(pieces(&app, clip.id), [(10.0, 12.0), (13.0, 20.0)]);
    app.made(clip.id);
}

/// A clip resized on its bar, then a stretch of it taken out in the editor:
/// undo of the resize would take the later change with it, so it's refused,
/// saying where that was made, and nothing changes. Once it's undone there
/// the resize is undone too, and redo goes the same way forward, each in its
/// turn (history.rs, its module doc: "the step is refused, saying where: the
/// later change is undone there first").
#[test]
fn an_undo_that_would_take_a_later_change_in_the_editor_is_refused_till_thats_undone() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let clip = app.make_clip(vod, "0:10", "0:20");
    resize(&app, clip.id, 10.0, 25.0);
    take_out(&app, clip.id, 2.0, 3.0);
    let cut = [(10.0, 12.0), (13.0, 25.0)];
    let changed = revision_of(&app, clip.id);
    for _ in 0..2 {
        let refused = undo_in(&app, vod_view(vod)).unwrap_err();
        assert_eq!(refused, format!("“{}” was changed since in the editor. Undo that there first.", clip.title));
    }
    assert_eq!(pieces(&app, clip.id), cut, "nothing taken back");
    assert_eq!(revision_of(&app, clip.id), changed, "no change made");
    assert!(app.heard("restored").is_empty(), "nothing said to be put back");

    assert_eq!(undo(&app, edit_view(clip.id)).as_deref(), Some("Stretch removed"));
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Clip resized"), "kept, and free to go");
    assert_eq!(pieces(&app, clip.id), [(10.0, 20.0)]);

    // Forward, the editor's change was made to the resized clip.
    let refused = redo_in(&app, edit_view(clip.id)).unwrap_err();
    assert_eq!(
        refused,
        format!(
            "“{}” was first changed on the clip bar of “{}”. Redo that there first.",
            clip.title,
            vod_title(&app, vod)
        )
    );
    assert_eq!(redo(&app, vod_view(vod)).as_deref(), Some("Clip resized"));
    assert_eq!(redo(&app, edit_view(clip.id)).as_deref(), Some("Stretch removed"));
    assert_eq!(pieces(&app, clip.id), cut, "all of it back");
    app.made(clip.id);
}

/// The other order: a stretch taken out in the editor, then the clip resized
/// on its bar. Undo in the editor is refused till the resize is undone there
/// (history.rs, its module doc: "the step is refused, saying where").
#[test]
fn an_undo_in_the_editor_that_would_take_a_later_resize_is_refused_till_thats_undone() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let clip = app.make_clip(vod, "0:10", "0:20");
    take_out(&app, clip.id, 2.0, 3.0);
    resize(&app, clip.id, 10.0, 11.0);
    let changed = revision_of(&app, clip.id);
    let refused = undo_in(&app, edit_view(clip.id)).unwrap_err();
    assert_eq!(
        refused,
        format!(
            "“{}” was changed since on the clip bar of “{}”. Undo that there first.",
            clip.title,
            vod_title(&app, vod)
        )
    );
    assert_eq!(pieces(&app, clip.id), [(10.0, 11.0), (13.0, 20.0)], "nothing taken back");
    assert_eq!(revision_of(&app, clip.id), changed, "no change made");
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Clip resized"));
    assert_eq!(undo(&app, edit_view(clip.id)).as_deref(), Some("Stretch removed"));
    assert_eq!(pieces(&app, clip.id), [(10.0, 20.0)]);
    app.made(clip.id);
}

/// A clip changed in the editor since it was made isn't taken off its bar by
/// undoing its making, nor by redoing a delete undone before that change:
/// either would take the change with it, and bring the clip back without it
/// (history.rs, its module doc: "the step is refused, saying where").
#[test]
fn a_clip_changed_in_the_editor_isnt_taken_away_by_an_undo_or_a_redo() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let clip = app.make_clip(vod, "0:10", "0:20");
    let refusal = |first: &str| format!("“{}” was changed since in the editor. {first} that there first.", clip.title);
    let cut = [(10.0, 12.0), (13.0, 20.0)];
    take_out(&app, clip.id, 2.0, 3.0);
    assert_eq!(undo_in(&app, vod_view(vod)).unwrap_err(), refusal("Undo"));
    assert_eq!(pieces(&app, clip.id), cut);
    assert_eq!(undo(&app, edit_view(clip.id)).as_deref(), Some("Stretch removed"));

    // Deleted and brought back, then changed: the delete isn't redone over that.
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Clip deleted"));
    take_out(&app, clip.id, 2.0, 3.0);
    assert_eq!(redo_in(&app, vod_view(vod)).unwrap_err(), refusal("Undo"));
    assert_eq!(pieces(&app, clip.id), cut);
    assert_eq!(undo(&app, edit_view(clip.id)).as_deref(), Some("Stretch removed"));
    assert_eq!(redo(&app, vod_view(vod)).as_deref(), Some("Clip deleted"));
    assert!(app.clip(clip.id).is_none(), "gone, as it was when it was deleted");
}

/// A copy pasted beside its original, then changed twice in the editor: undo
/// of the paste would take the copy off with both changes, so it's refused,
/// saying how many come first, and goes once they're undone (history.rs, its
/// module doc: "the step is refused, saying where"; `find`: "two clips of one
/// stretch, a pill pasted beside itself, are two").
#[test]
fn undo_of_a_paste_is_refused_till_the_copys_changes_are_undone() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let clip = app.make_clip(vod, "0:10", "0:20");
    app.invoke("copy_items", json!({ "items": [{ "kind": "clip", "id": clip.id }] })).unwrap();
    app.invoke("copied_text", json!({ "text": "copied" })).unwrap();
    let paste = json!({ "target": vod_view(vod), "bar": true, "text": "copied" });
    let copy = app.invoke("paste_items", paste).unwrap()["clips"][0]["id"].as_i64().unwrap();
    app.made(copy);
    take_out(&app, copy, 2.0, 3.0);
    take_out(&app, copy, 5.0, 6.0);
    let refused = undo_in(&app, vod_view(vod)).unwrap_err();
    let why = format!("“{}” was changed since in the editor. Undo the last 2 changes there first.", pill(&app, copy));
    assert_eq!(refused, why);
    assert_eq!(pieces(&app, copy), [(10.0, 12.0), (13.0, 16.0), (17.0, 20.0)], "nothing taken back");
    assert_eq!(undo(&app, edit_view(copy)).as_deref(), Some("Stretch removed"));
    assert_eq!(undo(&app, edit_view(copy)).as_deref(), Some("Stretch removed"));
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Clip pasted"));
    assert!(app.clip(copy).is_none(), "the copy off its bar");
    assert_eq!(pieces(&app, clip.id), [(10.0, 20.0)], "its original there still");
}

/// A resize and a stretch taken out after it, both undone, then the clip
/// resized anew: the stretch's redo would put back the old size over the new
/// one, so it's over: that's said once, and there's nothing more to redo
/// (history.rs, its module doc: "a redo whose clip has had something new done
/// to it in the other history is over").
#[test]
fn a_redo_in_the_editor_is_over_once_the_clip_is_resized_anew() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let clip = app.make_clip(vod, "0:10", "0:20");
    resize(&app, clip.id, 10.0, 25.0);
    take_out(&app, clip.id, 2.0, 3.0);
    assert_eq!(undo(&app, edit_view(clip.id)).as_deref(), Some("Stretch removed"));
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Clip resized"));
    resize(&app, clip.id, 10.0, 15.0);
    let place = format!("on the clip bar of “{}”", vod_title(&app, vod));
    let over = format!("“{}” was changed since {place}, so that can't be redone.", clip.title);
    assert_eq!(redo_in(&app, edit_view(clip.id)).unwrap_err(), over);
    assert_eq!(redo_in(&app, edit_view(clip.id)), Ok(Value::Null), "nothing to redo");
    assert_eq!(pieces(&app, clip.id), [(10.0, 15.0)], "as it was resized last");
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Clip resized"));
    assert_eq!(pieces(&app, clip.id), [(10.0, 20.0)]);
    app.made(clip.id);
}

/// A clip renamed in the editor and deleted from its bar, both undone, then
/// a stretch of it taken out: the delete's redo would take that with it, so
/// it's over (history.rs, its module doc, as above).
#[test]
fn a_redo_of_a_delete_is_over_once_the_clip_is_changed_anew_in_the_editor() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let clip = app.make_clip(vod, "0:10", "0:20");
    rename_edit(&app, clip.id, "The landing");
    app.invoke("delete_clip", json!({ "id": clip.id })).unwrap();
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Clip deleted"));
    assert_eq!(undo(&app, edit_view(clip.id)).as_deref(), Some("Clip renamed"));
    take_out(&app, clip.id, 2.0, 3.0);
    let over = format!("“{}” was changed since in the editor, so that can't be redone.", clip.title);
    assert_eq!(redo_in(&app, vod_view(vod)).unwrap_err(), over);
    assert_eq!(redo_in(&app, vod_view(vod)), Ok(Value::Null), "nothing to redo");
    assert_eq!(pieces(&app, clip.id), [(10.0, 12.0), (13.0, 20.0)], "still on its bar, as it was changed");
    app.made(clip.id);
}

/// A redo that's over leaves its document's others: a pill renamed over the
/// editor's name for it, a chapter, another pill renamed, all undone and the
/// editor's name too; then the clip named anew in the editor. The pill's name
/// can't be redone, but the chapter and the other's name can (history.rs, its
/// module doc: "it's dropped, saying why, and the redo after it is next").
#[test]
fn a_redo_thats_over_leaves_the_others_of_its_document() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let (one, two) = (app.make_clip(vod, "0:10", "0:20").id, app.make_clip(vod, "0:30", "0:40").id);
    rename_edit(&app, one, "The landing");
    rename_pill(&app, one, "Touchdown");
    let chapter = json!({ "vodId": vod, "time": 5.0, "kind": "chapter", "text": "Descent" });
    app.invoke("add_mark", chapter).unwrap();
    rename_pill(&app, two, "First steps");
    for label in ["Clip renamed", "Chapter added", "Clip renamed"] {
        assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some(label));
    }
    assert_eq!(undo(&app, edit_view(one)).as_deref(), Some("Clip renamed"));
    rename_edit(&app, one, "The Eagle");
    let over = "“The Eagle” was changed since in the editor, so that can't be redone.";
    assert_eq!(redo_in(&app, vod_view(vod)).unwrap_err(), over);
    assert_eq!(redo(&app, vod_view(vod)).as_deref(), Some("Chapter added"));
    assert_eq!(redo(&app, vod_view(vod)).as_deref(), Some("Clip renamed"));
    assert_eq!(redo_in(&app, vod_view(vod)), Ok(Value::Null), "nothing more to redo");
    assert_eq!((pill(&app, one), pill(&app, two)), ("The Eagle".into(), "First steps".into()));
    assert_eq!(marks(&app, vod), [5.0]);
    app.made(one);
    app.made(two);
}

/// A redo of several clips' delete that's over for one of them says so, not
/// what could be undone for another first: that would lead nowhere
/// (history.rs `Stacks::met`: "that it's over, if it is for any").
#[test]
fn a_redo_over_for_one_of_its_clips_isnt_refused_for_another() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let (one, two) = (app.make_clip(vod, "0:10", "0:20").id, app.make_clip(vod, "0:30", "0:40").id);
    rename_edit(&app, two, "First steps");
    app.invoke("delete_clips", json!({ "ids": [one, two] })).unwrap();
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Clips deleted"));
    assert_eq!(undo(&app, edit_view(two)).as_deref(), Some("Clip renamed"));
    rename_edit(&app, one, "The landing");
    rename_edit(&app, two, "The flag");
    let over = "“The flag” was changed since in the editor, so that can't be redone.";
    assert_eq!(redo_in(&app, vod_view(vod)).unwrap_err(), over);
    assert_eq!(redo_in(&app, vod_view(vod)), Ok(Value::Null), "nothing to redo");
    assert_eq!((pill(&app, one), pill(&app, two)), ("The landing".into(), "The flag".into()));
    app.made(one);
    app.made(two);
}

/// A step that changed two parts of a clip puts both back, and keeps a third
/// changed on its bar since: a stretch taken out in the editor with the cut
/// in it, then the pill renamed (history.rs, its module doc: "a step puts
/// back only the parts of a clip its change touched").
#[test]
fn an_undo_of_a_stretch_and_the_cut_in_it_brings_both_back_and_keeps_the_name() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let clip = app.make_clip(vod, "0:10", "0:20");
    let cut = json!({ "editId": clip.id, "time": 2.5, "kind": "cut", "text": null });
    app.invoke("add_edit_mark", cut).unwrap();
    let cuts = || app.invoke("edit_marks", json!({ "id": clip.id })).unwrap().as_array().unwrap().len();
    take_out(&app, clip.id, 2.0, 3.0);
    rename_pill(&app, clip.id, "The landing");
    assert_eq!(cuts(), 0, "the cut went with its stretch");
    assert_eq!(undo(&app, edit_view(clip.id)).as_deref(), Some("Stretch removed"));
    assert_eq!((pieces(&app, clip.id), cuts()), (vec![(10.0, 20.0)], 1));
    assert_eq!(pill(&app, clip.id), "The landing");
    app.made(clip.id);
}

/// An edit of a minute of a VOD with a clip of 10-20 s on its bar, a chapter
/// put in the clip at 12 s in the editor, then the clip resized on the bar to
/// 10-15 s: the VOD, the edit and the clip.
fn resized_with_a_chapter(app: &TestApp) -> (i64, i64, i64) {
    let vod = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 60.0).id;
    let edit = app.edit_of(&[(vod, 0.0, 60.0)]);
    let made = app.invoke("add_edit_clip", json!({ "editId": edit, "from": 10.0, "to": 20.0 })).unwrap();
    let clip = made["id"].as_i64().unwrap();
    let chapter = json!({ "editId": clip, "time": 2.0, "kind": "chapter", "text": "Landing" });
    app.invoke("add_edit_mark", chapter).unwrap();
    resize(app, clip, 10.0, 15.0);
    app.made(clip);
    (vod, edit, clip)
}

/// Remove on VOD `vod`'s row, its video deleted too: what clips use is kept.
fn remove_with_video(app: &TestApp, vod: i64) {
    app.invoke("delete_vod", json!({ "id": vod, "deleteVideo": true })).unwrap();
    app.erasures_done();
}

/// Where clip `clip`'s chapters and highlights show on its timeline.
fn marks_in(app: &TestApp, clip: i64) -> Vec<f64> {
    let marks = app.invoke("edit_marks", json!({ "id": clip })).unwrap();
    marks.as_array().unwrap().iter().map(|m| m["start"].as_f64().unwrap()).collect()
}

/// How long clip `clip` plays, in whole seconds.
fn plays(app: &TestApp, clip: i64) -> f64 {
    pieces(app, clip).iter().map(|(start, end)| end - start).sum::<f64>().round()
}

/// A clip on an edit's bar resized, its VOD removed with its video, then the
/// resize undone and redone: the clip keeps its chapter where it was, on the
/// stretch it then plays (history.rs, its module doc: "steps from before the
/// removal and after it are told apart by what was changed").
#[test]
fn undo_of_a_resize_after_its_vod_was_removed_with_its_video_keeps_the_chapter() {
    let app = TestApp::new();
    let (vod, edit, clip) = resized_with_a_chapter(&app);
    remove_with_video(&app, vod);
    assert_eq!((plays(&app, clip), marks_in(&app, clip)), (5.0, vec![2.0]), "as it was, on what was kept");
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Clip resized"));
    assert_eq!((plays(&app, clip), marks_in(&app, clip)), (10.0, vec![2.0]));
    assert_eq!(redo(&app, edit_view(edit)).as_deref(), Some("Clip resized"));
    assert_eq!((plays(&app, clip), marks_in(&app, clip)), (5.0, vec![2.0]));
    app.made(clip);
}

/// The removal doesn't take the refusal away: a stretch taken out in the
/// editor after the resize still has to be undone there first (history.rs,
/// its module doc: "the step is refused, saying where").
#[test]
fn an_undo_is_still_refused_after_the_vod_was_removed_with_its_video() {
    let app = TestApp::new();
    let (vod, edit, clip) = resized_with_a_chapter(&app);
    take_out(&app, clip, 3.0, 4.0);
    app.made(clip);
    remove_with_video(&app, vod);
    let refused = undo_in(&app, edit_view(edit)).unwrap_err();
    let why = format!("“{}” was changed since with the clip open. Undo that there first.", pill(&app, clip));
    assert_eq!(refused, why);
    assert_eq!(plays(&app, clip), 4.0, "nothing taken back");
    assert_eq!(undo(&app, edit_view(clip)).as_deref(), Some("Stretch removed"));
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Clip resized"));
    assert_eq!((plays(&app, clip), marks_in(&app, clip)), (10.0, vec![2.0]));
    app.made(clip);
}

/// An edit's clip bar goes by the same rule as a VOD's (history.rs, its
/// module doc: "that of the VOD or edit whose bar it's on"), and says where
/// as an edit's view needs it (`place`: "an edit is in the editor itself").
#[test]
fn undo_in_an_edit_keeps_what_the_editor_did_to_a_clip_on_its_bar() {
    let app = TestApp::new();
    let (_, edit) = vod_and_edit(&app);
    let made = app.invoke("add_edit_clip", json!({ "editId": edit, "from": 1.0, "to": 9.0 })).unwrap();
    let clip = made["id"].as_i64().unwrap();
    let title = pill(&app, clip);
    resize(&app, clip, 1.0, 8.0);
    rename_pill(&app, clip, "The landing");
    take_out(&app, clip, 2.0, 3.0);
    let cut = [(1.0, 3.0), (4.0, 8.0)];
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Clip renamed"));
    assert_eq!((pill(&app, clip), pieces(&app, clip)), (title.clone(), cut.to_vec()));
    let refused = undo_in(&app, edit_view(edit)).unwrap_err();
    assert_eq!(refused, format!("“{title}” was changed since with the clip open. Undo that there first."));
    assert_eq!(undo(&app, edit_view(clip)).as_deref(), Some("Stretch removed"));
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Clip resized"));
    assert_eq!(pieces(&app, clip), [(1.0, 9.0)]);
    app.made(clip);
}

/// A chapter put in a clip in the editor, then one on the VOD at the same
/// moment: the clip's reads as a copy of the VOD's from then on, but nothing
/// was done to the clip, so undo in the editor takes its chapter back, and
/// the VOD's stays (history.rs `same_marks`: "it changes with those, and the
/// clip hasn't").
#[test]
fn a_chapter_added_to_the_vod_doesnt_hold_up_undo_in_its_clip() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let clip = app.make_clip(vod, "0:10", "0:20");
    let own = json!({ "editId": clip.id, "time": 2.0, "kind": "chapter", "text": "Landing" });
    app.invoke("add_edit_mark", own).unwrap();
    app.invoke("add_mark", json!({ "vodId": vod, "time": 12.0, "kind": "chapter", "text": "Landing" })).unwrap();
    assert_eq!(undo(&app, edit_view(clip.id)).as_deref(), Some("Chapter added"));
    assert_eq!(app.invoke("edit_marks", json!({ "id": clip.id })), Ok(json!([])));
    assert_eq!(marks(&app, vod), [12.0], "the VOD's own");
    app.made(clip.id);
}

/// A later change no undo can take back any more (an import forgets the
/// VOD's history) doesn't hold up the steps before it for good: the undo
/// goes through, and its redo brings that change back too (history.rs, its
/// module doc: "it goes through, and the step back the other way brings back
/// what was there").
#[test]
fn a_later_change_whose_history_is_gone_holds_nothing_up_and_comes_back_with_redo() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let clip = app.make_clip(vod, "0:10", "0:20");
    take_out(&app, clip.id, 2.0, 3.0);
    resize(&app, clip.id, 10.0, 11.0);
    app.state().history.forget(Doc::Vod(vod));
    assert_eq!(undo(&app, edit_view(clip.id)).as_deref(), Some("Stretch removed"));
    assert_eq!(pieces(&app, clip.id), [(10.0, 20.0)]);
    assert_eq!(redo(&app, edit_view(clip.id)).as_deref(), Some("Stretch removed"));
    assert_eq!(pieces(&app, clip.id), [(10.0, 11.0), (13.0, 20.0)], "the resize too");
    app.made(clip.id);
}

fn library() -> (Db, i64) {
    let db = Db::open(std::path::Path::new(":memory:")).unwrap();
    let info = vodscribe_core::fetch::VodInfo {
        platform: "youtube".into(),
        platform_id: "x".into(),
        url: "https://youtu.be/x".into(),
        title: "t".into(),
        channel: None,
        channel_login: None,
        channel_url: None,
        duration: Some(60.0),
        thumbnail: None,
        published: None,
        started_at: None,
    };
    let vod = db.add_vod(&info).unwrap().0.id;
    (db, vod)
}

/// A change that fails part-way leaves the library as it was and records
/// nothing; one that changes nothing records no step (history.rs
/// `History::change`: "One that fails part-way leaves the library as it was
/// and records nothing"; `History::record`: "nothing if it didn't change").
/// At `History::change`, as no command fails part-way on purpose: two clips
/// added at once went in one at a time, and one that failed after the first
/// left that one in the library, with no step to undo it.
#[test]
fn a_change_that_fails_part_way_leaves_nothing() {
    let (db, vod) = library();
    let history = History::default();
    let doc = Doc::Vod(vod);
    let failed: Result<()> = history.change(&db, doc, "Clips added", |db| {
        db.add_clip(vod, 1.0, 2.0, "a", true)?;
        anyhow::bail!("the second one couldn't go in");
    });
    assert!(failed.is_err());
    assert!(db.clips(vod).unwrap().is_empty(), "the first one taken back");
    assert_eq!(history.steps(doc), 0, "no step recorded");

    let made = history.change(&db, doc, "Clips added", |db| {
        db.add_clip(vod, 1.0, 2.0, "a", true)?;
        db.add_clip(vod, 3.0, 4.0, "b", true)
    });
    assert_eq!(made.unwrap().title, "b");
    assert_eq!(db.clips(vod).unwrap().len(), 2);
    assert_eq!(history.steps(doc), 1, "one step for both");
    // Nothing changed (a clip only dragged out isn't in the bar): no step.
    history.change(&db, doc, "Clip added", |db| db.add_clip(vod, 5.0, 6.0, "c", false)).unwrap();
    assert_eq!(history.steps(doc), 1);
}

/// A paste after a stretch selected splits the piece at its end and
/// puts the copy there, and the split is part of the paste: one step,
/// whose undo is the edit as it was, its one piece whole (history.rs
/// `History::change`: "`work`'s writes, as one transaction, then recorded
/// as `label`").
#[test]
fn a_paste_after_a_selection_is_one_step_with_its_split() {
    use vodscribe_core::clipboard::Paste;
    use vodscribe_core::edits::Put;
    let (db, vod) = library();
    let history = History::default();
    let edit = db.add_edit("e").unwrap().id;
    db.add_piece(edit, vod, (10.0, 20.0), "a", None).unwrap();
    let doc = Doc::Edit(edit);
    let was = db.edit_state(edit).unwrap().unwrap();
    let copy = db.copy_of(&Put::Range { vod_id: vod, start: 1.0, end: 2.0, title: None }).unwrap();
    // 2-4 s selected: pasted at its end.
    let pasted = history.change(&db, doc, "Pasted", |db| db.paste(Paste::Timeline { clip: edit, at: 4.0 }, &[copy]));
    assert_eq!(pasted.unwrap().span, Some((4.0, 5.0)));
    let ranges: Vec<(f64, f64)> = db.edit_pieces(edit).unwrap().iter().map(|p| (p.start, p.end)).collect();
    assert_eq!(ranges, [(10.0, 14.0), (1.0, 2.0), (14.0, 20.0)]);
    assert_eq!(history.steps(doc), 1, "the split and the copy, one step");
    let mut s = history.stacks.lock().unwrap();
    let Some(Entry { before: Snapshot::Edit { state, .. }, .. }) = History::take(&mut s, doc, true) else {
        panic!("no edit step to undo")
    };
    assert_eq!(state, was, "undone, the one piece whole");
}

/// A clip by its stretch alone, for the steps' cases.
impl Made for (f64, f64) {
    fn same(&self, other: &Self) -> bool {
        (self.0 - other.0).abs() < 1e-6 && (self.1 - other.1).abs() < 1e-6
    }
}

fn bar(clips: &[(i64, f64, f64, &str)]) -> Vec<BarClip<(f64, f64)>> {
    clips.iter().map(|&(id, start, end, title)| BarClip { id, made: (start, end), title: title.into() }).collect()
}

/// Undo puts back only what its change did to the clip bar: clips the
/// change didn't touch stay as they are now, whatever's become of them
/// (history.rs `restore`: "what the change didn't touch stays as it is now,
/// so a clip that went meanwhile without a change of its own (its file
/// deleted outside the app) stays gone"; `bar_steps`; 0.5.0 Fixes: "The clip
/// going is now its own step").
#[test]
fn undo_puts_back_only_what_its_change_did_to_the_clip_bar() {
    // A chapter added with clip 1 in the bar; clip 1 gone since with its
    // file: undoing the chapter leaves the bar as it is.
    let with = bar(&[(1, 1.0, 3.0, "a")]);
    assert_eq!(bar_steps(&with, &with, &[]), []);
    // Clip 2 deleted: undone, it's made again; redone, the one made again goes.
    let both = bar(&[(1, 1.0, 3.0, "a"), (2, 5.0, 6.0, "b")]);
    assert_eq!(bar_steps(&with, &both, &with), [BarStep::Add(&both[1])]);
    let again = bar(&[(1, 1.0, 3.0, "a"), (7, 5.0, 6.0, "b")]);
    assert_eq!(bar_steps(&both, &with, &again), [BarStep::Remove(7)]);
    // Clip 1 resized and renamed: undone, back as it was; others untouched.
    let resized = bar(&[(1, 1.0, 4.0, "c"), (2, 5.0, 6.0, "b")]);
    let now = bar(&[(1, 1.0, 4.0, "c")]);
    assert_eq!(bar_steps(&resized, &both, &now), [BarStep::Remake(1, &both[0])]);
    // Clip 1 only renamed: undone, renamed back, its file as it is.
    let renamed = bar(&[(1, 1.0, 3.0, "c"), (2, 5.0, 6.0, "b")]);
    assert_eq!(bar_steps(&renamed, &both, &renamed), [BarStep::Rename(1, "a")]);
    // Clip 3 added: undone, it goes, if it's still there.
    let added = bar(&[(1, 1.0, 3.0, "a"), (3, 8.0, 9.0, "d")]);
    assert_eq!(bar_steps(&added, &with, &added), [BarStep::Remove(3)]);
    assert_eq!(bar_steps(&added, &with, &with), []);
}

/// A second clip of the same stretch and title on one bar (a pill
/// pasted beside itself): undone, the copy goes and the first stays;
/// redone, a copy is made again. Matched by what it's made of alone,
/// the copy was taken for the first and neither step happened (history.rs
/// `find`: "two clips of one stretch, a pill pasted beside itself, are two").
#[test]
fn a_copy_beside_its_original_is_undone_and_redone_on_its_own() {
    let one = bar(&[(1, 1.0, 2.0, "a")]);
    let two = bar(&[(1, 1.0, 2.0, "a"), (2, 1.0, 2.0, "a")]);
    assert_eq!(bar_steps(&two, &one, &two), [BarStep::Remove(2)]);
    assert_eq!(bar_steps(&one, &two, &one), [BarStep::Add(&two[1])]);
    // Brought back under another id (its own taken): undone again, that one goes.
    let again = bar(&[(1, 1.0, 2.0, "a"), (5, 1.0, 2.0, "a")]);
    assert_eq!(bar_steps(&two, &one, &again), [BarStep::Remove(5)]);
}

/// The edit's clip bar had an undo of its own, which made a clip's file
/// again on any change, a rename too; the VOD's renamed it back alone
/// (history.rs `bar_steps`: "A clip only renamed is renamed back, its file
/// left as it is").
#[test]
fn undo_on_an_edits_clip_bar_goes_by_the_same_steps() {
    let (db, vod) = library();
    let edit = db.add_edit("e").unwrap().id;
    db.add_piece(edit, vod, (0.0, 30.0), "a", None).unwrap();
    let made = db.add_edit_clip(edit, 1.0, 5.0, "one", true).unwrap().id;
    let one = edit_bar(&db, edit).unwrap();

    // Renamed: undone, renamed back, its file as it is.
    db.rename_clip(made, "two").unwrap();
    let renamed = edit_bar(&db, edit).unwrap();
    assert_eq!(bar_steps(&renamed, &one, &renamed), [BarStep::Rename(made, "one")]);
    // What it plays changed: undone, made of what it was, and made again.
    let piece = db.piece_rows(made).unwrap()[0].id;
    db.set_piece_range(piece, 2.0, 5.0).unwrap();
    let trimmed = edit_bar(&db, edit).unwrap();
    assert_eq!(bar_steps(&trimmed, &renamed, &trimmed), [BarStep::Remake(made, &renamed[0])]);
    // Deleted: undone, made anew; redone, the one made anew goes.
    db.delete_clip(made).unwrap();
    assert!(edit_bar(&db, edit).unwrap().is_empty());
    assert_eq!(bar_steps(&[], &trimmed, &[]), [BarStep::Add(&trimmed[0])]);
    assert_eq!(bar_steps(&trimmed, &[], &trimmed), [BarStep::Remove(made)]);
}

/// The library alone, for `restore`: no files to make or delete.
struct NoQueue;

impl BarQueue for NoQueue {
    fn remade(&self, _: &Db, _: i64) {}
    fn added(&self, _: &Db, _: i64) {}
    fn remove(&self, db: &Db, id: i64) -> Result<()> {
        db.delete_clip(id)
    }
}

/// Steps `doc`'s history back (`undo`) or forward in the library, as
/// `step` does.
fn step_library(history: &History, db: &Db, doc: Doc, undo: bool) {
    let mut s = history.stacks.lock().unwrap();
    let mut entry = History::take(&mut s, doc, undo).expect("a step to take");
    s.put_back(&NoQueue, db, ClipEncoding::default(), &mut entry, undo).unwrap();
    let other = if undo { &mut s.redo } else { &mut s.undo };
    other.entry(doc).or_default().push(entry);
}

/// VOD `vod`'s clip bar, each clip as it is.
fn vod_bar_states(db: &Db, vod: i64) -> Vec<EditState> {
    db.clips(vod).unwrap().iter().map(|c| db.edit_state(c.id).unwrap().unwrap()).collect()
}

/// A clip of VOD `vod`'s clip bar changed in the editor (a second clip
/// dropped in); its id and what it holds.
fn changed_vod_clip(db: &Db, vod: i64) -> (i64, EditState) {
    let clip = db.add_clip(vod, 1.0, 3.0, "a", true).unwrap().id;
    db.add_piece(clip, vod, (10.0, 12.0), "b", None).unwrap();
    (clip, db.edit_state(clip).unwrap().unwrap())
}

/// A clip of a VOD's clip bar changed in the editor, deleted: undone, it
/// comes back whole (0.7.1 Fixes: "Undo brings a clip back whole. Editor
/// changes to a clip on a VOD's clip bar, a line struck or a clip dropped
/// in, survive Delete then Undo"; it used to come back as its first piece's
/// stretch alone, what was dropped in lost).
#[test]
fn undo_of_a_delete_brings_a_vod_bar_clip_back_whole() {
    let (db, vod) = library();
    let history = History::default();
    let doc = Doc::Vod(vod);
    let (clip, was) = changed_vod_clip(&db, vod);
    history.change(&db, doc, "Clip deleted", |db| db.delete_clip(clip)).unwrap();
    assert!(vod_bar_states(&db, vod).is_empty());
    step_library(&history, &db, doc, true);
    assert_eq!(vod_bar_states(&db, vod), [was], "undone, the clip as it was");
}

/// The same clip copied and pasted beside itself: redone after an undo,
/// the paste is whole (0.7.1 Fixes: "Undo brings a clip back whole": they
/// survive "a paste's Undo then Redo"; it used to be its first piece's
/// stretch alone).
#[test]
fn redo_of_a_paste_brings_a_vod_bar_clip_back_whole() {
    use vodscribe_core::clipboard::Paste;
    use vodscribe_core::edits::Put;
    let (db, vod) = library();
    let history = History::default();
    let doc = Doc::Vod(vod);
    let (clip, was) = changed_vod_clip(&db, vod);
    let on_bar = |db: &Db| vod_bar_states(db, vod);
    let copy = db.copy_of(&Put::Clip { id: clip }).unwrap();
    let bar = db.vod_clip(vod).unwrap().unwrap();
    history.change(&db, doc, "Clip pasted", |db| db.paste(Paste::Bar { bar, after: None }, &[copy])).unwrap();
    assert_eq!(on_bar(&db), [was.clone(), was.clone()]);
    step_library(&history, &db, doc, true);
    assert_eq!(on_bar(&db), std::slice::from_ref(&was), "the paste undone");
    step_library(&history, &db, doc, false);
    assert_eq!(on_bar(&db), [was.clone(), was], "redone, the copy as it was");
}

/// A clip pasted between two on a VOD's bar, then the middle one
/// deleted: undone or redone, it comes back where it was, not last (0.7.2
/// Fixes: "Undo keeps the clip bar's order.").
#[test]
fn undo_and_redo_keep_the_bars_order() {
    use vodscribe_core::clipboard::Paste;
    use vodscribe_core::edits::Put;
    let (db, vod) = library();
    let history = History::default();
    let doc = Doc::Vod(vod);
    let bar = db.vod_clip(vod).unwrap().unwrap();
    let a = db.add_clip(vod, 1.0, 2.0, "a", true).unwrap().id;
    db.add_clip(vod, 3.0, 4.0, "b", true).unwrap();
    let starts = |db: &Db| db.clips(vod).unwrap().iter().map(|c| c.start).collect::<Vec<_>>();
    let copy = db.copy_of(&Put::Range { vod_id: vod, start: 5.0, end: 6.0, title: None }).unwrap();
    history.change(&db, doc, "Clip pasted", |db| db.paste(Paste::Bar { bar, after: Some(a) }, &[copy])).unwrap();
    assert_eq!(starts(&db), [1.0, 5.0, 3.0], "pasted after the first");
    step_library(&history, &db, doc, true);
    assert_eq!(starts(&db), [1.0, 3.0]);
    step_library(&history, &db, doc, false);
    assert_eq!(starts(&db), [1.0, 5.0, 3.0], "redone, in the middle again");

    // The middle one deleted: undone, it's back in the middle.
    let middle = db.clips(vod).unwrap()[1].id;
    history.change(&db, doc, "Clip deleted", |db| db.delete_clip(middle)).unwrap();
    assert_eq!(starts(&db), [1.0, 3.0]);
    step_library(&history, &db, doc, true);
    assert_eq!(starts(&db), [1.0, 5.0, 3.0], "undone, in the middle again");
}

/// Clip `clip` of `doc`'s clip bar, made of `made`, resized and its
/// file made of that: undone, it's back to `made` and waits to be made
/// again. The cutter makes only a clip that isn't ready (`clips::cut`),
/// so one left ready would keep the resized file.
fn undone_resize_is_made_again(db: &Db, doc: Doc, clip: i64, made: (f64, f64)) {
    let history = History::default();
    let ready = |(start, end): (f64, f64)| {
        let file = db.files().clip_file(clip, "mp4").to_string_lossy().into_owned();
        assert!(db.set_clip_file(clip, start, end, ClipStatus::Ready, Some(&file), None).unwrap());
        db.set_made_now(clip).unwrap();
    };
    ready(made);
    let resized = (made.0, made.0 + 1.0);
    history.change(db, doc, "Clip resized", |db| db.set_clip_range(clip, resized.0, resized.1)).unwrap();
    ready(resized);
    step_library(&history, db, doc, true);
    let now = db.clip(clip).unwrap().unwrap();
    assert_eq!((now.start, now.end), made, "back as it was");
    assert_eq!(now.status, ClipStatus::Waiting, "its file, of the resize, to be made again");
    // Redone, the same.
    step_library(&history, db, doc, false);
    let now = db.clip(clip).unwrap().unwrap();
    assert_eq!((now.start, now.end), resized, "resized again");
    assert_eq!(now.status, ClipStatus::Waiting, "its file, of the undo, to be made again");
}

/// A resize undone on a VOD's clip bar waits to be made again (history.rs
/// `remake_clip`: "waiting to be made again unless its file is of that
/// already").
#[test]
fn a_resize_undone_on_a_vod_bar_is_made_again() {
    let (db, vod) = library();
    let clip = db.add_clip(vod, 1.0, 3.0, "a", true).unwrap().id;
    undone_resize_is_made_again(&db, Doc::Vod(vod), clip, (1.0, 3.0));
}

/// A resize undone on an edit's clip bar waits to be made again (0.7.1
/// Fixes: "Undoing a resize makes the clip again. On an edit's clip bar,
/// Undo or Redo of a clip's new length left its video as it was.").
#[test]
fn a_resize_undone_on_an_edits_bar_is_made_again() {
    let (db, vod) = library();
    let edit = db.add_edit("e").unwrap().id;
    db.add_piece(edit, vod, (0.0, 30.0), "a", None).unwrap();
    let clip = db.add_edit_clip(edit, 5.0, 9.0, "one", true).unwrap().id;
    undone_resize_is_made_again(&db, Doc::Edit(edit), clip, (5.0, 9.0));
}

/// What an undo or a redo did is of the type the page reads it as
/// (src/lib/api.ts `Undone`), and null when there was nothing to do.
#[test]
fn an_undo_is_answered_as_the_page_declares_it() {
    for doc in [Doc::Vod(1), Doc::Edit(2)] {
        answers("undo", &Some(Done { doc, label: "Piece removed", revision: 3 }));
    }
    answers("undo", &None::<Done>);
}
