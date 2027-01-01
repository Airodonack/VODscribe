//! A VOD removed (vods.rs `delete_vod`) under an edit that uses it: what the
//! edit says, plays and renders after, and what undo in it finds.
//!
//! Stated elsewhere, cited here and not repeated: which stretches are kept,
//! in what format, and the holes a VOD deleted anyway leaves
//! (vods/tests/removing.rs); a piece undo brings back of a VOD erased since
//! is a hole (there,
//! `a_vod_just_removed_keeps_its_row_as_a_gone_source_so_undo_in_an_edit_finds_a_hole`);
//! what a kept stretch has of its VOD's transcript and chat (core
//! sources/kept.rs).

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use vodscribe_core::db::Vod;
use vodscribe_core::testkit::{Gate, Media, eventually};

use super::{edit_view, undo};
use crate::testkit::{TestApp, frame_number, near};

/// A minute of YouTube VOD, "A talk"; the fake site serves it.
fn a_site_vod(app: &TestApp) -> Vod {
    app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 60.0)
}

/// Remove on VOD `id`'s row, its video deleted too: what edits use of it is
/// kept first.
fn remove_with_video(app: &TestApp, id: i64) {
    assert_eq!(app.invoke("delete_vod", json!({ "id": id, "deleteVideo": true })), Ok(Value::Null), "not removed");
    app.erasures_done();
}

/// The same with nothing kept ("delete it anyway").
fn remove_anyway(app: &TestApp, id: i64) {
    let removed = app.invoke("delete_vod", json!({ "id": id, "deleteVideo": true, "anyway": true }));
    assert_eq!(removed, Ok(Value::Null), "not removed");
    app.erasures_done();
}

/// Edit `edit`'s pieces as its view shows them.
fn pieces(app: &TestApp, edit: i64) -> Vec<Value> {
    app.invoke("get_edit", json!({ "id": edit })).unwrap()["pieces"].as_array().unwrap().clone()
}

/// The source edit `edit`'s one piece is of, and the video kept for it.
fn kept(app: &TestApp, edit: i64) -> (i64, PathBuf) {
    let [piece] = &pieces(app, edit)[..] else { panic!("not one piece: {:?}", pieces(app, edit)) };
    assert_eq!(piece["hole"], false, "a hole");
    let id = piece["vod_id"].as_i64().unwrap();
    let video = app.db().playable_path(id).unwrap().unwrap_or_else(|| panic!("no video kept for {id}"));
    (id, PathBuf::from(video))
}

/// Edit `id` as the library's list has it.
fn row(app: &TestApp, id: i64) -> Value {
    let edits = app.invoke("list_edits", json!({})).unwrap();
    edits.as_array().unwrap().iter().find(|e| e["id"] == id).cloned().unwrap_or_else(|| panic!("no edit {id}"))
}

/// Render (E) pressed on edit `id`.
fn render(app: &TestApp, id: i64) {
    app.invoke("render_edit_now", json!({ "id": id })).unwrap();
}

/// Edit `id`'s video, once its render is over.
fn rendered(app: &TestApp, id: i64) -> PathBuf {
    eventually(&format!("edit {id} rendered"), || {
        let (running, waiting) = app.state().clips.listed();
        running != Some(id) && !waiting.contains(&id) && row(app, id)["status"] != "cutting"
    });
    let done = row(app, id);
    assert_eq!(done["status"], "ready", "not rendered: {}", done["error"]);
    PathBuf::from(done["file_path"].as_str().expect("a rendered edit's video"))
}

/// What ffmpeg was asked for the last render.
fn last_render(app: &TestApp) -> Vec<String> {
    let render = |run: &Vec<String>| ["-filter_complex", "-progress"].iter().all(|a| run.iter().any(|b| b == a));
    app.ffmpeg.runs().into_iter().rfind(render).expect("a render")
}

/// An edit says the same words at the same times after its VOD was removed
/// with its video, in its transcript and its captions (core sources.rs, its
/// module doc: "is made into a source of its own (a file in the data folder,
/// with that stretch's transcript and chat, in its own time)"; edits.rs
/// `edit_lines`: "its pieces' VODs' lines where they play").
#[test]
fn an_edit_says_the_same_words_after_its_vod_is_removed_with_its_video() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    app.says(vod.id, 12.0, "Not in it.");
    app.says(vod.id, 42.0, "The Eagle has landed.");
    app.says(vod.id, 46.0, "We copy you down.");
    let edit = app.edit_of(&[(vod.id, 40.0, 50.0)]);
    let said = |cmd: &str| -> Vec<(f64, f64, String)> {
        let answer = app.invoke(cmd, json!({ "id": edit })).unwrap();
        let line = |l: &Value| {
            (l["start"].as_f64().unwrap(), l["end"].as_f64().unwrap(), l["text"].as_str().unwrap().to_string())
        };
        answer.as_array().unwrap().iter().map(line).collect()
    };
    let before = (said("edit_lines"), said("edit_captions"));
    assert_eq!(before.0.len(), 2, "{:?}", before.0);
    remove_with_video(&app, vod.id);
    assert_ne!(kept(&app, edit).0, vod.id, "still of the VOD removed");
    let after = (said("edit_lines"), said("edit_captions"));
    for (before, after) in [(before.0, after.0), (before.1, after.1)] {
        let same = |((a, b, text), (c, d, now)): (&(f64, f64, String), &(f64, f64, String))| {
            near(*a, *c) && near(*b, *d) && text == now
        };
        assert!(before.len() == after.len() && before.iter().zip(&after).all(same), "{before:?}, then {after:?}");
    }
}

/// An edit whose VOD was removed with its video renders from the stretch
/// kept for it, with nothing more asked of the site (CHANGELOG.md, 0.5.0:
/// "only the stretches the edits use are kept, as videos of their own").
#[test]
fn an_edit_renders_from_the_stretch_kept_of_a_vod_removed_with_its_video() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let edit = app.edit_of(&[(vod.id, 40.0, 50.0)]);
    remove_with_video(&app, vod.id);
    let (_, video) = kept(&app, edit);
    // Asked again, the site would refuse, and the render fail.
    app.yt_dlp.refuses(&vod.info.url);
    render(&app, edit);
    let made = Media::read(&rendered(&app, edit)).expect("a video");
    let (from, at) = made.cut_from.expect("cut from its footage");
    // (A kept stretch is cut half a millisecond early: core clips.rs `cut`.)
    assert!(from == vod.info.url && near(at, 40.0), "rendered from {from} at {at}");
    assert!(last_render(&app).iter().any(|a| Path::new(a) == video), "not from the video kept");
}

/// A stretch kept for an edit is still there after VODscribe restarts, not in
/// the library's list, though nothing lists it (core sources.rs, its module
/// doc: "A source stays while any piece uses it").
#[test]
fn a_stretch_kept_for_an_edit_is_still_there_after_a_restart() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let edit = app.edit_of(&[(vod.id, 40.0, 50.0)]);
    remove_with_video(&app, vod.id);
    let had = kept(&app, edit);
    let app = TestApp::on(app.quit());
    app.erasures_done();
    assert_eq!(kept(&app, edit), had);
    assert!(had.1.is_file(), "its video went");
    assert_eq!(app.invoke("list_vods", json!({})), Ok(json!([])), "listed as a VOD");
}

/// A stretch kept for an edit goes, its video too, once that edit is deleted
/// and VODscribe starts again (CHANGELOG.md, 0.5.0: what a removed VOD leaves
/// stays "until no edit uses them", then is erased "when VODscribe quits (or
/// else the next time it starts)"; core sources.rs: "A source stays while any
/// piece uses it").
#[test]
fn a_stretch_kept_for_an_edit_goes_once_the_edit_is_deleted() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let edit = app.edit_of(&[(vod.id, 40.0, 50.0)]);
    remove_with_video(&app, vod.id);
    let (id, video) = kept(&app, edit);
    assert!(video.is_file());
    app.invoke("delete_edit", json!({ "id": edit })).unwrap();
    let app = TestApp::on(app.quit());
    app.erasures_done();
    assert!(app.db().vod(id).unwrap().is_none(), "still a source");
    assert!(!video.exists(), "its video stayed");
}

/// Delete all downloaded videos leaves the stretch kept for an edit, which no
/// site has: the edit still renders (videos.rs `delete_all_videos`: "What's
/// kept of a removed VOD for the edits that use it stays too"). Settings
/// counts it with what edits use, not with what's deleted (setup.rs
/// `media_size`: "but the stretches kept of removed VODs").
#[test]
fn deleting_all_videos_leaves_the_stretch_kept_for_an_edit() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let other = app.add_site_vod("twitch", "2901646294", "Day 4", 60.0);
    let edit = app.edit_of(&[(vod.id, 40.0, 50.0)]);
    remove_with_video(&app, vod.id);
    let (_, video) = kept(&app, edit);
    let bytes = |cmd: &str| app.invoke(cmd, json!({})).unwrap().as_u64().unwrap();
    let size = std::fs::metadata(&video).unwrap().len();
    assert_eq!((bytes("media_size"), bytes("footage_bytes")), (0, size));
    app.invoke("keep_video", json!({ "id": other.id })).unwrap();
    eventually("the other's video", || app.db().vod(other.id).unwrap().unwrap().media);
    assert!(bytes("media_size") > 0);
    assert_eq!(
        app.invoke("delete_all_videos", json!({})),
        Ok(json!({ "stopping": 0, "coming": 0, "unkept": 0, "given": 0 }))
    );
    assert!(!app.db().vod(other.id).unwrap().unwrap().media, "the other's video is still there");
    assert!(video.is_file(), "the stretch kept went");
    assert_eq!(bytes("media_size"), 0);
    app.yt_dlp.refuses(&vod.info.url);
    render(&app, edit);
    assert!(rendered(&app, edit).is_file());
}

/// One that went with all downloaded videos, as before 0.7.4, is a hole in
/// its edit, not footage still to come (footage.rs `lost`).
#[test]
fn a_stretch_kept_that_was_deleted_with_all_videos_is_a_hole() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let edit = app.edit_of(&[(vod.id, 40.0, 50.0)]);
    remove_with_video(&app, vod.id);
    let (id, video) = kept(&app, edit);
    app.db().set_media_path(id, None).unwrap();
    std::fs::remove_file(video).unwrap();
    assert_eq!(pieces(&app, edit)[0]["hole"], true);
}

/// An edit being rendered as its VOD is removed is rendered all the same,
/// the footage it was downloading for it too (vods.rs `delete_vod`: "What
/// other clips use of it stays, a source only, until nothing does";
/// CHANGELOG.md, 0.5.0: "Removing a VOD that an edit uses leaves the edit's
/// pieces of it where they are").
#[test]
fn an_edit_being_rendered_as_its_vod_is_removed_is_still_rendered() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let edit = app.edit_of(&[(vod.id, 40.0, 50.0)]);
    let downloading = Gate::new();
    app.yt_dlp.holds(&downloading);
    render(&app, edit);
    downloading.reached();
    assert_eq!(app.invoke("delete_vod", json!({ "id": vod.id })), Ok(Value::Null));
    assert_eq!(app.invoke("list_vods", json!({})), Ok(json!([])));
    downloading.open();
    assert!(rendered(&app, edit).is_file());
    assert_eq!(pieces(&app, edit)[0]["hole"], false);
}

/// An edit with a piece of a VOD deleted anyway renders, that piece black
/// and silent for as long as it was, with nothing asked of the VOD's site
/// (CHANGELOG.md, 0.5.0: "or delete it anyway, leaving gaps in the edits";
/// core render.rs `Piece`: "with no file, a hole as long, black and silent";
/// edits.rs `missing`: "Not holes': theirs can't be had").
#[test]
fn an_edit_renders_a_piece_of_a_vod_deleted_anyway_black_and_silent() {
    let app = TestApp::new();
    let stays = app.add_video_file("Day 3.mp4", 60.0);
    let vod = a_site_vod(&app);
    let edit = app.edit_of(&[(stays.id, 10.0, 20.0), (vod.id, 40.0, 47.0)]);
    remove_anyway(&app, vod.id);
    // Asked, the site would refuse, and the render fail.
    app.yt_dlp.refuses(&vod.info.url);
    render(&app, edit);
    assert!(rendered(&app, edit).is_file());
    let asked = last_render(&app).join(" ");
    // (7 s of frames: the last is there by half its time.)
    for hole in ["color=c=black:s=1920x1080:r=30:d=6.983333", "anullsrc=r=48000:cl=stereo,atrim=duration=7.000000"] {
        assert!(asked.contains(hole), "no {hole} in {asked}");
    }
}

/// A VOD deleted anyway while an edit's render downloads its piece leaves
/// that piece black in the video being made, as in one started after
/// (CHANGELOG.md, 0.5.0: "or delete it anyway, leaving gaps in the edits";
/// edits.rs `still_missing`: "not if its VOD was removed with its video
/// meanwhile, which leaves a hole there").
#[test]
fn an_edit_being_rendered_as_its_vod_is_deleted_anyway_is_still_rendered() {
    let app = TestApp::new();
    let stays = app.add_video_file("Day 3.mp4", 60.0);
    let vod = a_site_vod(&app);
    let edit = app.edit_of(&[(stays.id, 10.0, 20.0), (vod.id, 40.0, 47.0)]);
    let downloading = Gate::new();
    app.yt_dlp.holds(&downloading);
    render(&app, edit);
    downloading.reached();
    let removed = app.invoke("delete_vod", json!({ "id": vod.id, "deleteVideo": true, "anyway": true }));
    assert_eq!(removed, Ok(Value::Null), "not removed");
    eventually("the VOD gone", || app.db().is_gone(vod.id).unwrap());
    downloading.open();
    assert!(rendered(&app, edit).is_file());
    let asked = last_render(&app).join(" ");
    assert!(asked.contains("color=c=black:s=1920x1080:r=30:d=6.983333"), "no hole in {asked}");
}

/// An edit with a piece of a VOD deleted anyway plays that piece black, and
/// plays on into the next (player crate clock.rs `waits_for_footage`: "rather
/// than passing it in black (an edit)"; vods.rs `delete_vod`: "the pieces
/// other clips have of it are holes").
#[test]
fn an_edit_plays_a_piece_of_a_vod_deleted_anyway_black_and_goes_on() {
    let app = TestApp::new();
    app.with_screen();
    // Small, so its frames are quick to make.
    let mut small = Media::video(60.0);
    let picture = small.video.as_mut().unwrap();
    (picture.width, picture.height) = (64, 36);
    let stays = app.add_file("Day 3.mp4", &small);
    let vod = a_site_vod(&app);
    let edit = app.edit_of(&[(stays.id, 10.0, 20.0), (vod.id, 40.0, 41.0), (stays.id, 30.0, 40.0)]);
    remove_anyway(&app, vod.id);
    let opened = app.invoke("player_open_edit", json!({ "id": edit, "at": 0.0, "play": false })).unwrap();
    assert_eq!(opened["duration"], 21.0, "the hole as long as the piece was");
    assert_eq!(app.screen().frame_shown(), 300, "the first piece's start, 0:10");
    app.invoke("player_seek", json!({ "time": 10.5, "play": false })).unwrap();
    eventually("the screen black", || app.screen().showing().is_none());
    app.invoke("player_play", json!({})).unwrap();
    eventually("the piece after it plays", || app.screen().showing().is_some_and(|f| frame_number(&f) >= 900));
}

/// Undo of an edit's rename, after its VOD was removed with its video, gives
/// back the name and leaves the piece, which plays the stretch kept for it
/// (history.rs `restore`: "Puts back in `doc` what one change did to it ...
/// Only that: what the change didn't touch stays as it is now").
#[test]
fn undo_after_a_vod_was_removed_with_its_video_leaves_the_stretch_kept_in_the_edit() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let edit = app.edit_of(&[(vod.id, 40.0, 50.0)]);
    app.invoke("rename_edit", json!({ "id": edit, "title": "The landing" })).unwrap();
    remove_with_video(&app, vod.id);
    let had = kept(&app, edit);
    assert_eq!(undo(&app, edit_view(edit)).as_deref(), Some("Edit renamed"));
    assert_eq!(row(&app, edit)["title"], "Best of");
    assert_eq!(pieces(&app, edit).len(), 1, "the piece went with the undo of the name");
    assert_eq!(kept(&app, edit), had);
}

/// Redo after that is of the stretch kept too, and it's still there after a
/// restart: nothing erased what the edit names (core kept.rs, its module doc:
/// "What still names the VOD ... is of the stretch kept, as if it had been
/// moved with the pieces that were there").
#[test]
fn undo_and_redo_after_the_removal_keep_the_stretch_through_a_restart() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let edit = app.edit_of(&[(vod.id, 40.0, 50.0)]);
    let view = json!({ "view": edit_view(edit) });
    app.invoke("rename_edit", json!({ "id": edit, "title": "The landing" })).unwrap();
    remove_with_video(&app, vod.id);
    let had = kept(&app, edit);
    for step in ["undo", "redo", "undo"] {
        app.invoke(step, view.clone()).unwrap();
        assert_eq!(kept(&app, edit), had, "after {step}");
    }
    let app = TestApp::on(app.quit());
    app.erasures_done();
    assert_eq!(kept(&app, edit), had);
    assert!(had.1.is_file(), "its video was erased");
}

/// A cut of an edit's clip undone after its VOD was removed with its video
/// brings back the clip itself, with its file (clipboard.rs `unhold`: "the
/// clip itself, with its file").
#[test]
fn a_cut_undone_after_the_vod_was_removed_brings_back_the_clip_itself() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let edit = app.edit_of(&[(vod.id, 40.0, 50.0)]);
    let clip = app.run(crate::clips::add_edit_clip(app.handle().clone(), edit, 2.0, 6.0, None)).unwrap();
    let clip = app.made(clip.id);
    app.invoke("copy_items", json!({ "items": [{ "kind": "clip", "id": clip.id }] })).unwrap();
    app.invoke("copied_text", json!({ "text": "copied" })).unwrap();
    let cut = json!({ "id": edit, "pieces": [], "stretches": [], "clips": [clip.id], "cut": true });
    app.invoke("remove_from_edit", cut).unwrap();
    remove_with_video(&app, vod.id);
    undo(&app, edit_view(edit)).expect("nothing to undo");
    let back = app.clip(clip.id).expect("another clip was made instead");
    assert!(back.shown, "not on its bar");
    assert_eq!(back.file_path, clip.file_path);
    assert!(Path::new(back.file_path.as_deref().unwrap()).is_file(), "its file went");
}

/// Edit `edit`'s marks on its timeline, as its view asks them: each one's
/// kind, start and text.
fn marks(app: &TestApp, edit: i64) -> Vec<(String, f64, String)> {
    let marks = app.invoke("edit_marks", json!({ "id": edit })).unwrap();
    let mark = |m: &Value| {
        let text = |key: &str| m[key].as_str().unwrap_or_default().to_string();
        (text("kind"), m["start"].as_f64().unwrap(), text("text"))
    };
    marks.as_array().unwrap().iter().map(mark).collect()
}

/// An edit keeps its chapters and highlights when its VOD is removed with its
/// video, on the same moments, through an undo and a restart, and its rendered
/// file is still of it (core sources.rs `Db::realize_piece`: "The clip's marks
/// that show in it ... go with it, on the same moments").
#[test]
fn an_edit_keeps_its_chapters_and_highlights_when_its_vod_is_removed_with_its_video() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let edit = app.edit_of(&[(vod.id, 40.0, 50.0)]);
    for (time, kind, text) in [(2.0, "chapter", "Start"), (6.0, "highlight", "Wow")] {
        app.invoke("add_edit_mark", json!({ "editId": edit, "time": time, "kind": kind, "text": text })).unwrap();
    }
    app.invoke("rename_edit", json!({ "id": edit, "title": "The landing" })).unwrap();
    render(&app, edit);
    rendered(&app, edit);
    let had = [("chapter".to_string(), 2.0, "Start".to_string()), ("highlight".to_string(), 6.0, "Wow".to_string())];
    let has = |app: &TestApp, when: &str| {
        let now = marks(app, edit);
        let same =
            now.len() == had.len() && now.iter().zip(&had).all(|(a, b)| a.0 == b.0 && near(a.1, b.1) && a.2 == b.2);
        assert!(same, "{when}: {now:?}");
    };
    has(&app, "before");
    remove_with_video(&app, vod.id);
    has(&app, "once removed");
    assert_eq!(row(&app, edit)["current"], true, "its file shown as changed");
    undo(&app, edit_view(edit)).expect("nothing to undo");
    has(&app, "after an undo");
    let app = TestApp::on(app.quit());
    app.erasures_done();
    has(&app, "after a restart");
}

/// Undo of one chapter, after its VOD was removed with its video, takes that
/// chapter alone and leaves the one before it (core kept.rs `with_kept`: "Its
/// marks, and those removed from it, go with the pieces they show in").
#[test]
fn undo_of_a_chapter_after_the_removal_leaves_the_chapter_before_it() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let edit = app.edit_of(&[(vod.id, 40.0, 50.0)]);
    for (time, text) in [(2.0, "Start"), (6.0, "Middle")] {
        let chapter = json!({ "editId": edit, "time": time, "kind": "chapter", "text": text });
        app.invoke("add_edit_mark", chapter).unwrap();
    }
    remove_with_video(&app, vod.id);
    let texts = || marks(&app, edit).into_iter().map(|(_, _, text)| text).collect::<Vec<_>>();
    assert_eq!(texts(), ["Start", "Middle"]);
    undo(&app, edit_view(edit)).expect("nothing to undo");
    assert_eq!(texts(), ["Start"]);
}

/// A rendered edit isn't changed since because its VOD was removed with its
/// video: what's kept is exactly what it played (CHANGELOG.md, 0.5.0: "It
/// shows as changed since it was rendered only when its video would be
/// different"; core sources.rs: "the stretch, exactly, is made into a source
/// of its own").
#[test]
fn a_rendered_edit_is_not_changed_since_when_its_vod_is_removed_with_its_video() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let edit = app.edit_of(&[(vod.id, 40.0, 50.0)]);
    render(&app, edit);
    rendered(&app, edit);
    assert_eq!(row(&app, edit)["current"], true);
    remove_with_video(&app, vod.id);
    assert_eq!(row(&app, edit)["current"], true, "shown as changed since it was rendered");
}
