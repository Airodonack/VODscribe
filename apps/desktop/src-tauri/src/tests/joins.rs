//! Specs that cross the app's parts, through the commands as the page calls
//! them: each file in `joins/` is one join, and its specs are what no part's
//! own tests say.

use std::path::PathBuf;

use serde_json::{Value, json};
use vodscribe_core::db::Clip;
use vodscribe_core::testkit::said;

use crate::testkit::TestApp;

mod clipboard_files;
mod encoding_and_drags;
mod import_undo;
mod quit_and_queues;
mod received;
mod removed_vod;
mod settings;
mod settle_names;
mod transcription_and_search;
mod undo_across;

/// What the page writes to the system's clipboard for a copy, in these tests.
const COPIED: &str = "copied";

/// A VOD's view, as the page names it for undo.
fn vod_view(id: i64) -> Value {
    json!({ "kind": "vod", "id": id })
}

/// An edit's view, or that of a clip open in the editor.
fn edit_view(id: i64) -> Value {
    json!({ "kind": "edit", "id": id })
}

/// Ctrl+Z in `view`: what was undone, if anything was.
fn undo(app: &TestApp, view: Value) -> Option<String> {
    app.invoke("undo", json!({ "view": view })).unwrap()["label"].as_str().map(String::from)
}

/// Ctrl+Shift+Z in `view`: what was redone, if anything was.
fn redo(app: &TestApp, view: Value) -> Option<String> {
    app.invoke("redo", json!({ "view": view })).unwrap()["label"].as_str().map(String::from)
}

/// Ctrl+C on `item`, as the page does it (copyPaste.ts `copyPicked`):
/// copied, then the copy's text written.
fn ctrl_c(app: &TestApp, item: Value) {
    app.invoke("copy_items", json!({ "items": [item] })).unwrap();
    app.invoke("copied_text", json!({ "text": COPIED })).unwrap();
}

/// Clip `clip`'s own file.
fn file_of(clip: &Clip) -> PathBuf {
    PathBuf::from(clip.file_path.as_deref().expect("a made clip's file"))
}

/// From now every file the transcription worker is given says `words`,
/// (second, text) each.
fn hears(app: &TestApp, words: &[(f64, &str)]) {
    app.worker().hears(words.iter().flat_map(|(at, text)| said(*at, text)).collect());
}
