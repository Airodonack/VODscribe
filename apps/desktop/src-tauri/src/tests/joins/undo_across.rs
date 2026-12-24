//! One history over what the app's parts change: a VOD's marks and its
//! clip bar, an edit's pieces, marks, clip bar and title, and pastes in
//! each. Undo takes back the latest change whichever part made it, and redo
//! puts them back in turn (history.rs). Each part's own steps are its own
//! tests'.

use std::fmt::Debug;

use serde_json::{Value, json};

use super::{COPIED, ctrl_c, edit_view, file_of, redo, undo, vod_view};
use crate::testkit::TestApp;

/// Makes each of `steps` in `view` (the label undo gives it, and the
/// change), then undoes them all, each leaving what `state` was before it,
/// and redoes them all, each leaving what it was after it.
fn undone_and_redone_in_turn<S: PartialEq + Debug>(
    app: &TestApp,
    view: &Value,
    state: impl Fn() -> S,
    steps: &[(&str, &dyn Fn())],
) {
    app.invoke("set_view", json!({ "view": view })).unwrap();
    let mut states = vec![state()];
    for (label, change) in steps {
        change();
        states.push(state());
        let [.., before, after] = &states[..] else { unreachable!("two at least") };
        assert_ne!(before, after, "{label}: nothing changed");
    }
    for (n, (label, _)) in steps.iter().enumerate().rev() {
        assert_eq!(undo(app, view.clone()).as_deref(), Some(*label), "undone");
        assert_eq!(state(), states[n], "{label}, undone");
    }
    assert_eq!(undo(app, view.clone()), None, "more to undo");
    for (n, (label, _)) in steps.iter().enumerate() {
        assert_eq!(redo(app, view.clone()).as_deref(), Some(*label), "redone");
        assert_eq!(state(), states[n + 1], "{label}, redone");
    }
    assert_eq!(redo(app, view.clone()), None, "more to redo");
}

/// A stretch of VOD `vod`, as the page names it for a copy.
fn range(vod: i64, start: f64, end: f64) -> Value {
    json!({ "kind": "range", "vodId": vod, "start": start, "end": end })
}

/// The pills of `clips`, each made, by their stretch.
fn pills(app: &TestApp, clips: Vec<vodscribe_core::db::Clip>) -> Vec<(f64, f64)> {
    let shown: Vec<_> = clips.into_iter().filter(|c| c.shown).collect();
    shown
        .into_iter()
        .map(|c| {
            app.made(c.id);
            (c.start, c.end)
        })
        .collect()
}

/// Marks as a command answers them, by moment and text.
fn marks(answer: Value) -> Vec<(f64, String)> {
    let mark = |m: &Value| (m["start"].as_f64().unwrap(), m["text"].as_str().unwrap_or_default().to_string());
    answer.as_array().unwrap().iter().map(mark).collect()
}

/// In a VOD's view, a chapter, a clip, its resize, a paste, the chapter
/// moved and a clip cut are one history: undone latest first, and redone in
/// the order they were made (CHANGELOG.md, 0.7.1 Fixes: "Undo undoes the
/// latest change."; 0.4.0: "Undo and redo … for edits, marks and the clip
/// bar."; history.rs, its module doc: "Undo in a view puts back the newest
/// change to its document").
#[test]
fn a_vods_marks_clips_and_pastes_are_undone_latest_first_and_redone_in_turn() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let list_marks = || app.invoke("list_marks", json!({ "vodId": vod })).unwrap();
    // The pill first made, whatever its stretch by now.
    let first = || app.clips(vod)[0].id;
    let state = || {
        let clips = app.clips(vod);
        (marks(list_marks()), pills(&app, clips))
    };
    undone_and_redone_in_turn(
        &app,
        &vod_view(vod),
        state,
        &[
            ("Chapter added", &|| {
                let chapter = json!({ "vodId": vod, "time": 5.0, "kind": "chapter", "text": "Landing" });
                app.invoke("add_mark", chapter).unwrap();
            }),
            ("Clip added", &|| {
                app.make_clip(vod, "0:10", "0:20");
            }),
            ("Clip resized", &|| {
                app.invoke("set_clip_range", json!({ "id": first(), "start": 12.0, "end": 20.0 })).unwrap();
            }),
            ("Clip pasted", &|| {
                ctrl_c(&app, range(vod, 30.0, 40.0));
                app.invoke("paste_items", json!({ "target": vod_view(vod), "bar": true, "text": COPIED })).unwrap();
            }),
            ("Mark moved", &|| {
                app.invoke("move_mark", json!({ "id": list_marks()[0]["id"], "time": 8.0 })).unwrap();
            }),
            ("Clip cut", &|| {
                let id = first();
                ctrl_c(&app, json!({ "kind": "clip", "id": id }));
                app.invoke("cut_clips", json!({ "ids": [id] })).unwrap();
            }),
        ],
    );
}

/// In an edit, a highlight, a clip of it on its clip bar, a paste in its
/// timeline, a piece trimmed and its new name are one history, as a VOD's
/// changes are (CHANGELOG.md, 0.7.1 Fixes: "Undo undoes the latest change.";
/// 0.4.0: "Undo and redo … for edits, marks and the clip bar."; history.rs
/// `Snapshot`: "An edit, and the clips on its clip bar, each as it is").
#[test]
fn an_edits_marks_clips_pieces_and_pastes_are_undone_latest_first_and_redone_in_turn() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let edit = app.edit_of(&[(vod, 0.0, 30.0)]);
    let view = || app.invoke("get_edit", json!({ "id": edit })).unwrap();
    let state = || {
        let now = view();
        let piece = |p: &Value| (p["start"].as_f64().unwrap(), p["end"].as_f64().unwrap());
        let pieces: Vec<(f64, f64)> = now["pieces"].as_array().unwrap().iter().map(piece).collect();
        let clips = app.db().bar_clips(edit).unwrap();
        let marks = marks(app.invoke("edit_marks", json!({ "id": edit })).unwrap());
        (now["edit"]["title"].clone(), pieces, marks, pills(&app, clips))
    };
    undone_and_redone_in_turn(
        &app,
        &edit_view(edit),
        state,
        &[
            ("Highlight added", &|| {
                let highlight = json!({ "editId": edit, "time": 5.0, "kind": "highlight", "text": "Landing" });
                app.invoke("add_edit_mark", highlight).unwrap();
            }),
            ("Clip added", &|| {
                app.invoke("add_edit_clip", json!({ "editId": edit, "from": 10.0, "to": 14.0 })).unwrap();
            }),
            ("Pasted", &|| {
                ctrl_c(&app, range(vod, 40.0, 45.0));
                let paste = json!({ "target": edit_view(edit), "bar": false, "at": 20.0, "text": COPIED });
                app.invoke("paste_items", paste).unwrap();
            }),
            ("Piece resized", &|| {
                let piece = view()["pieces"][0]["id"].clone();
                app.invoke("trim_piece", json!({ "id": piece, "start": 2.0, "end": 20.0 })).unwrap();
            }),
            ("Edit renamed", &|| {
                app.invoke("rename_edit", json!({ "id": edit, "title": "Highlights" })).unwrap();
            }),
        ],
    );
}

/// A stretch of an edit dropped on its clip bar once its clip was cut is that
/// clip back, its file with it. Undo of the drop holds the clip for the cut's
/// pastes again, not deleted; undo of the cut then puts it back, and both are
/// redone (CHANGELOG.md, 0.7.3: "keeps the clip and its file until you paste
/// it, copy or cut again, or quit"; clipboard.rs, its module doc: "an undo or
/// redo that takes a clip off while the last copy has its file", "holds it
/// rather than deleting it").
#[test]
fn a_cut_clip_s_stretch_dropped_on_the_bar_brings_it_back_and_undo_holds_it_again() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let edit = app.edit_of(&[(vod, 0.0, 30.0)]);
    let made = app.invoke("add_edit_clip", json!({ "editId": edit, "from": 10.0, "to": 14.0 })).unwrap();
    let clip = made["id"].as_i64().unwrap();
    let file = file_of(&app.made(clip));
    let on_bar = || -> Vec<i64> {
        let clips = app.db().bar_clips(edit).unwrap();
        clips.iter().filter(|c| c.shown).map(|c| c.id).collect()
    };
    let held = || app.clip(clip).is_some_and(|c| !c.shown && file_of(&c) == file) && file.is_file();
    ctrl_c(&app, json!({ "kind": "clip", "id": clip }));
    app.invoke("cut_clips", json!({ "ids": [clip] })).unwrap();
    assert!(on_bar().is_empty() && held(), "not cut");
    let stretch = json!({ "kind": "span", "clip": edit, "from": 10.0, "to": 14.0 });
    app.invoke("put_in_edit", json!({ "editId": edit, "items": [stretch], "bar": true })).unwrap();
    assert_eq!(on_bar(), [clip], "the stretch dropped on the bar");
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Clip added"));
    assert!(on_bar().is_empty(), "still on the bar once undone");
    assert!(held(), "not held for the cut's pastes any more");
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Clip cut"));
    assert_eq!(on_bar(), [clip], "the cut undone");
    assert_eq!(redo(&app, edit_view(edit)).as_deref(), Some("Clip cut"));
    assert_eq!(redo(&app, edit_view(edit)).as_deref(), Some("Clip added"));
    assert_eq!(on_bar(), [clip], "the drop redone");
}

/// A change by one part takes away what another's undo left to redo: a
/// chapter undone can't come back once a clip is made (history.rs
/// `History::record`: "Takes back what could be redone of it").
#[test]
fn a_clip_made_after_a_mark_is_undone_leaves_nothing_to_redo() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let chapter = json!({ "vodId": vod, "time": 5.0, "kind": "chapter", "text": "Landing" });
    app.invoke("add_mark", chapter).unwrap();
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Chapter added"));
    app.make_clip(vod, "0:10", "0:20");
    assert_eq!(redo(&app, vod_view(vod)), None);
    assert!(marks(app.invoke("list_marks", json!({ "vodId": vod })).unwrap()).is_empty(), "the chapter back");
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Clip added"));
}

/// A chapter undone in a VOD's view leaves a clip of its clip bar as it was
/// changed in the editor since, that change being the clip's own to undo
/// (history.rs `restore`: "what the change didn't touch stays as it is now";
/// its module doc: "Each document … has its own history").
#[test]
fn a_mark_undone_leaves_a_clip_changed_in_the_editor_since() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0).id;
    let open = |view: Value| app.invoke("set_view", json!({ "view": view })).unwrap();
    let clip = app.make_clip(vod, "0:10", "0:20").id;
    let plays =
        || -> Vec<(f64, f64)> { app.db().edit_pieces(clip).unwrap().iter().map(|p| (p.start, p.end)).collect() };
    open(vod_view(vod));
    let chapter = json!({ "vodId": vod, "time": 5.0, "kind": "chapter", "text": "Landing" });
    app.invoke("add_mark", chapter).unwrap();
    open(edit_view(clip));
    app.invoke("remove_stretch", json!({ "id": clip, "from": 2.0, "to": 3.0 })).unwrap();
    app.made(clip);
    open(vod_view(vod));
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Chapter added"));
    assert_eq!(plays(), [(10.0, 12.0), (13.0, 20.0)], "the clip's own change taken back");
    assert_eq!(undo(&app, edit_view(clip)).as_deref(), Some("Stretch removed"));
    assert_eq!(plays(), [(10.0, 20.0)]);
    app.made(clip);
}
