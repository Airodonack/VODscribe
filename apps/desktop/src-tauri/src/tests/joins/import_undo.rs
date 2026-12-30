//! An imported VODscription's chapters and highlights, the user's changes to
//! them, and undo: what undo leaves the import's, the next import replaces;
//! what it leaves the user's, the next import keeps (core annotations.rs
//! `import_marks`, history.rs). What an import alone replaces and keeps is
//! core annotations/tests/import.rs's.

use serde_json::{Value, json};
use vodscribe_core::testkit::TempDir;

use super::{edit_view, redo, undo, vod_view};
use crate::testkit::TestApp;

/// A VODscription of YouTube VOD `id`, a minute long: chapters "Start" at
/// 0:00 and `chapter` at 0:20, and a highlight, `highlight`, at 0:40.
fn vodscription(id: &str, chapter: &str, highlight: &str) -> Value {
    json!({
        "format": "vodscribe-annotations",
        "version": 1,
        "source": { "platform": "youtube", "id": id, "channel": "Marlowe", "title": "A stream", "duration": 60.0 },
        "transcript": { "segments": [{ "start": 1.0, "end": 3.0, "text": "hello there" }] },
        "chapters": [{ "start": 0.0, "title": "Start" }, { "start": 20.0, "title": chapter }],
        "highlights": [{ "start": 40.0, "end": 45.0, "title": highlight, "kind": "funny", "why": "A pun" }],
        "cast": [],
        "activity": []
    })
}

/// `annotations` imported from a file, as the page imports one: its VOD's id.
fn import(app: &TestApp, annotations: &Value) -> i64 {
    let dir = TempDir::new("vodscription");
    let path = dir.join("annotations.json");
    std::fs::write(&path, annotations.to_string()).unwrap();
    let imported = app.invoke("import_annotations_file", json!({ "path": path })).unwrap();
    imported["vod"]["id"].as_i64().unwrap()
}

/// A mark as the tests tell one: its moment, its text and whose it is.
type Seen = (f64, String, String);

fn seen(start: f64, text: &str, source: &str) -> Seen {
    (start, text.into(), source.into())
}

/// VOD `vod`'s marks, in time order.
fn marks(app: &TestApp, vod: i64) -> Vec<Seen> {
    let marks = app.db().marks(vod).unwrap();
    marks.into_iter().map(|m| (m.start, m.text.unwrap_or_default(), m.detail.source)).collect()
}

/// The id of VOD `vod`'s mark `text`.
fn mark(app: &TestApp, vod: i64, text: &str) -> i64 {
    let marks = app.db().marks(vod).unwrap();
    marks.into_iter().find(|m| m.text.as_deref() == Some(text)).unwrap_or_else(|| panic!("no mark {text}")).id
}

/// An imported chapter moved, and an imported highlight renamed, are the
/// user's; each undone is the import's again, as it came, and the next
/// import replaces it (core db.rs `MarkDetail`: "which the next import
/// replaces"; CHANGELOG.md, 0.7.0: "Newer annotations keep your own
/// changes." "They replace what the last ones brought, but your own marks
/// stay").
#[test]
fn an_imported_mark_changed_and_undone_is_the_imports_again_and_the_next_replaces_it() {
    let app = TestApp::new();
    let vod = import(&app, &vodscription("j4moved0001", "Middle", "Big laugh"));
    let came = app.db().mark_states(vod).unwrap();
    app.invoke("move_mark", json!({ "id": mark(&app, vod, "Middle"), "time": 25.0 })).unwrap();
    let rename = json!({ "id": mark(&app, vod, "Big laugh"), "text": "My laugh" });
    app.invoke("set_mark_text", rename).unwrap();
    assert_eq!(
        marks(&app, vod),
        [seen(0.0, "Start", "annotations"), seen(25.0, "Middle", "user"), seen(40.0, "My laugh", "user")]
    );
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Text changed"));
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Mark moved"));
    assert_eq!(app.db().mark_states(vod).unwrap(), came, "not as the import brought them");

    import(&app, &vodscription("j4moved0001", "New middle", "New laugh"));
    assert_eq!(
        marks(&app, vod),
        [
            seen(0.0, "Start", "annotations"),
            seen(20.0, "New middle", "annotations"),
            seen(40.0, "New laugh", "annotations")
        ]
    );
}

/// An imported chapter deleted, then brought back by undo, is the import's
/// still, so the next import replaces it rather than adding its own beside
/// it (core db.rs `MarkDetail`: "which the next import replaces"; history.rs,
/// its module doc: "A snapshot is the whole document").
#[test]
fn an_imported_mark_deleted_and_undone_is_replaced_by_the_next_import() {
    let app = TestApp::new();
    let vod = import(&app, &vodscription("j4delete001", "Middle", "Big laugh"));
    let came = app.db().mark_states(vod).unwrap();
    app.invoke("delete_mark", json!({ "id": mark(&app, vod, "Middle") })).unwrap();
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Mark removed"));
    assert_eq!(app.db().mark_states(vod).unwrap(), came, "not as the import brought it");
    import(&app, &vodscription("j4delete001", "New middle", "Big laugh"));
    let texts: Vec<String> = marks(&app, vod).into_iter().map(|(_, text, _)| text).collect();
    assert_eq!(texts, ["Start", "New middle", "Big laugh"]);
}

/// A move of an imported chapter undone, then redone, is the user's as when
/// they made it: a newer import leaves it, and doesn't add its own beside it
/// (CHANGELOG.md, 0.7.0: "Newer annotations keep your own changes." "so does
/// an imported chapter or highlight you renamed or moved, without the newer
/// annotations adding their copy beside yours"; history.rs, its module doc:
/// "redo puts back what was undone last").
#[test]
fn a_move_of_an_imported_mark_redone_is_the_users_and_the_next_import_leaves_it() {
    let app = TestApp::new();
    let vod = import(&app, &vodscription("j4redone001", "Middle", "Big laugh"));
    app.invoke("move_mark", json!({ "id": mark(&app, vod, "Middle"), "time": 25.0 })).unwrap();
    undo(&app, vod_view(vod));
    assert_eq!(redo(&app, vod_view(vod)).as_deref(), Some("Mark moved"));
    import(&app, &vodscription("j4redone001", "New middle", "New laugh"));
    assert_eq!(
        marks(&app, vod),
        [seen(0.0, "Start", "annotations"), seen(25.0, "Middle", "user"), seen(40.0, "New laugh", "annotations")]
    );
}

/// What was undone before an import can't be redone after it (app
/// annotations.rs `import`: "Undo there would put marks back from before the
/// import, beside a transcript it doesn't bring back"; history.rs
/// `forget_marks`: "no step of its puts marks back any more"). Undo after it is
/// annotations/tests/import.rs `after_an_import_undo_puts_back_nothing_from_before_it`.
#[test]
fn after_an_import_redo_puts_back_nothing_from_before_it() {
    let app = TestApp::new();
    let vod = import(&app, &vodscription("j4redo00001", "Middle", "Big laugh"));
    let mine = json!({ "vodId": vod, "time": 30.0, "kind": "chapter", "text": "Mine" });
    app.invoke("add_mark", mine).unwrap();
    assert_eq!(undo(&app, vod_view(vod)).as_deref(), Some("Chapter added"));
    import(&app, &vodscription("j4redo00001", "New middle", "Big laugh"));
    assert_eq!(redo(&app, vod_view(vod)), None);
    let texts: Vec<String> = marks(&app, vod).into_iter().map(|(_, text, _)| text).collect();
    assert_eq!(texts, ["Start", "New middle", "Big laugh"]);
}

/// An edit's chapters and highlights are its own: a newer import for the VOD
/// they came from leaves them, and the edit's undo, as they are
/// (CHANGELOG.md, 0.5.0: "Edits have chapters and highlights of their own";
/// history.rs, its module doc: "Each document (an edit; a VOD's marks and
/// clip bar) has its own history").
#[test]
fn a_newer_import_leaves_an_edits_marks_and_its_undo() {
    let app = TestApp::new();
    let vod = import(&app, &vodscription("j4edits0001", "Middle", "Big laugh"));
    let edit = app.edit_of(&[(vod, 10.0, 50.0)]);
    let edit_marks = || -> Vec<(f64, String)> {
        let marks = app.invoke("edit_marks", json!({ "id": edit })).unwrap();
        let mark = |m: &Value| (m["start"].as_f64().unwrap(), m["text"].as_str().unwrap().to_string());
        marks.as_array().unwrap().iter().map(mark).collect()
    };
    let came = [(10.0, "Middle".to_string()), (30.0, "Big laugh".to_string())];
    assert_eq!(edit_marks(), came);
    let mine = json!({ "editId": edit, "time": 5.0, "kind": "highlight", "text": "Mine" });
    app.invoke("add_edit_mark", mine).unwrap();
    let with_mine = edit_marks();

    import(&app, &vodscription("j4edits0001", "New middle", "New laugh"));
    assert_eq!(edit_marks(), with_mine, "changed by the import");
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Highlight added"));
    assert_eq!(edit_marks(), came);
}
