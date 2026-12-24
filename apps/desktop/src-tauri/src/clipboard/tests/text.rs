//! The text a copy goes by: what the app tells the page of a copy, and the
//! paste that goes ahead only while the system's clipboard holds that text.

use crate::clipboard::{CopiedSaid, Pasted, Stretch};
use crate::testkit::TestApp;
use crate::testkit::api_ts::answers;
use crate::tests::answers::clips;
use serde_json::{Value, json};

/// Copies the stretch `start`..`end` of VOD `vod` as Ctrl+C does and writes
/// `text` to the system's clipboard for it, as the page does: what the app
/// told of the copy.
fn copy(app: &TestApp, vod: i64, start: f64, end: f64, text: &str) -> Value {
    let said = app
        .invoke("copy_items", json!({ "items": [{ "kind": "range", "vodId": vod, "start": start, "end": end }] }))
        .unwrap();
    app.invoke("copied_text", json!({ "text": text })).unwrap();
    said
}

/// A paste on VOD `vod`'s clip bar while the system's clipboard holds
/// `text`: the clips it made, or None if it didn't go ahead.
fn paste(app: &TestApp, vod: i64, text: &str) -> Option<Vec<i64>> {
    let pasted = app
        .invoke("paste_items", json!({ "target": { "kind": "vod", "id": vod }, "bar": true, "text": text }))
        .unwrap();
    if pasted.is_null() {
        return None;
    }
    let ids: Vec<i64> = pasted["clips"].as_array().unwrap().iter().map(|c| c["id"].as_i64().unwrap()).collect();
    // Let their making end, so the app can end with nothing in flight.
    ids.iter().for_each(|&id| {
        app.made(id);
    });
    Some(ids)
}

/// app clipboard.rs's module doc: "A paste goes ahead only while the
/// system's clipboard still holds that text: something copied since, in any
/// app, is what the user means to paste, not this." Decided: the text
/// doubles as the marker.
#[test]
fn a_paste_goes_ahead_only_while_the_clipboard_holds_the_copys_text() {
    let app = TestApp::new();
    let vod = app.add_site_vod("youtube", "x", "Stream", 60.0).id;
    assert_eq!(paste(&app, vod, "anything"), None, "nothing was copied");
    copy(&app, vod, 10.0, 20.0, "Hello (0:10–0:20)");
    assert_eq!(paste(&app, vod, "something copied in another app"), None);
    assert!(app.clips(vod).is_empty());
    let made = paste(&app, vod, "Hello (0:10–0:20)").expect("the clipboard holds the copy's text");
    assert_eq!(made.len(), 1);
    assert_eq!(app.clips(vod).len(), 1);
}

/// app clipboard.rs's module doc: "kept here, in the app, until the next
/// copy or the app quits (a reload of the page keeps it)": pastes don't use
/// it up.
#[test]
fn a_copy_lasts_till_the_next_copy_or_the_app_quits() {
    let app = TestApp::new();
    let vod = app.add_site_vod("youtube", "x", "Stream", 60.0).id;
    copy(&app, vod, 10.0, 20.0, "first");
    assert!(paste(&app, vod, "first").is_some());
    assert!(paste(&app, vod, "first").is_some(), "a paste leaves the copy");
    copy(&app, vod, 30.0, 40.0, "second");
    assert_eq!(paste(&app, vod, "first"), None, "the next copy took its place");
    assert!(paste(&app, vod, "second").is_some());
    let app = TestApp::on(app.quit());
    assert_eq!(paste(&app, vod, "second"), None, "the app's quit ended the copy");
}

/// clipboardText.ts `CopiedSaid` ("as the app says it (src-tauri
/// clipboard.rs `CopiedSaid`)"); app clipboard.rs `CopiedSaid`: the page
/// reads `kind`, `title`, `first` (`vodId`, `vodTitle`, `start`, `end`),
/// `pieces` and `length`.
#[test]
fn the_copy_the_app_says_is_the_shape_the_page_reads() {
    let app = TestApp::new();
    let vod = app.add_site_vod("youtube", "x", "Stream", 60.0).id;
    let said = copy(&app, vod, 10.0, 20.0, "text");
    assert_eq!(
        said,
        json!([{
            "kind": "stretch",
            "title": "Clip at 0:10",
            "first": { "vodId": vod, "vodTitle": "Stream", "start": 10.0, "end": 20.0 },
            "pieces": 1,
            "length": 10.0,
        }])
    );

    // A clip of its bar is said as a clip, by its own title.
    let clip = app.make_clip(vod, "0:30", "0:45");
    let said = app.invoke("copy_items", json!({ "items": [{ "kind": "clip", "id": clip.id }] })).unwrap();
    assert_eq!(
        said,
        json!([{
            "kind": "clip",
            "title": clip.title,
            "first": { "vodId": vod, "vodTitle": "Stream", "start": 30.0, "end": 45.0 },
            "pieces": 1,
            "length": 15.0,
        }])
    );
}

/// Decided for 0.7.4: an empty recorded copy text counts as no copy (no
/// paste goes ahead on it). A copy's text is empty until the page writes it
/// (`copied_text`), and an empty system clipboard isn't the copy's text.
#[test]
fn a_copy_whose_text_is_empty_is_no_copy() {
    let app = TestApp::new();
    let vod = app.add_site_vod("youtube", "x", "Stream", 60.0).id;
    app.invoke("copy_items", json!({ "items": [{ "kind": "range", "vodId": vod, "start": 10.0, "end": 20.0 }] }))
        .unwrap();
    assert_eq!(paste(&app, vod, ""), None, "the page hasn't written the copy's text yet");
    copy(&app, vod, 10.0, 20.0, "");
    assert_eq!(paste(&app, vod, ""), None, "the copy's text was written empty");
    assert!(app.clips(vod).is_empty());
}

/// What a copy says is of the type the page reads it as (clipboardText.ts
/// `CopiedSaid`): a clip's and a stretch's, and one with nothing in it,
/// whose `first` is null.
#[test]
fn a_copy_is_answered_as_the_page_declares_it() {
    let first = Stretch { vod_id: 1, vod_title: "Stream".into(), start: 10.0, end: 20.0 };
    let clip = CopiedSaid { kind: "clip", title: "One".into(), first: Some(first), pieces: 1, length: 10.0 };
    let empty = CopiedSaid { kind: "stretch", title: "Two".into(), first: None, pieces: 0, length: 0.0 };
    answers("copy_items", &[clip, empty]);
}

/// What a paste answers is of the type the page reads it as (src/lib/api.ts
/// `Pasted`): on a clip bar, with no edit; on a timeline, with the edit and
/// the stretch pasted; and null when there's nothing to paste.
#[test]
fn a_paste_is_answered_as_the_page_declares_it() {
    let app = TestApp::new();
    let edit = app.db().add_edit("Best of").unwrap().id;
    let view = crate::edits::view(app.handle(), &app.db(), edit).unwrap();
    let on_bar = Pasted { clips: clips(), found: clips(), view: None, span: None, dropped: 1, refused: 1 };
    let on_timeline = Pasted {
        clips: Vec::new(),
        found: Vec::new(),
        view: Some(view),
        span: Some((0.0, 10.0)),
        dropped: 0,
        refused: 0,
    };
    answers("paste_items", &Some(on_bar));
    answers("paste_items", &Some(on_timeline));
    answers("paste_items", &None::<Pasted>);
}
