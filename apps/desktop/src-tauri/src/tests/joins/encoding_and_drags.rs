//! What a clip or an edit is made as (Settings › Encoding) and where it's
//! dragged (clips.rs `drag_clip`, edits.rs `drag_edit`, resolve.rs): the
//! settings saved, the file made and the drag, through the commands in the
//! order the page calls them.
//!
//! Stated elsewhere, not repeated: what each setting makes, and what's made
//! again after a change (clips/tests/encoding.rs); each single drop on
//! DaVinci Resolve (resolve/tests.rs); and whether a file is as clips are
//! made now, which the app and the page answer from one table (core
//! clips/tests.rs `a_file_is_as_wanted_for_the_app_exactly_when_it_is_for_the_page`).

use std::path::Path;

use serde_json::json;
use vodscribe_core::db::Clip;
use vodscribe_core::testkit::{Gate, Media};

use crate::testkit::{LetGo, Receiver, TestApp};

/// Switch to MOV, as the page saves it (resolveDrop.svelte.ts `answer`): the
/// settings as they are, with clips made as MOV DNxHR.
fn switch_to_mov(app: &TestApp) {
    let mut settings = app.invoke("get_settings", json!({})).unwrap();
    settings["clip_codec"] = json!("dnxhr");
    settings["clip_format"] = json!("mov");
    app.invoke("set_settings", json!({ "settings": settings })).unwrap();
}

/// A clip being made as MP4, held halfway at the gate, when clips are
/// switched to MOV.
fn being_made_as_mp4(app: &TestApp) -> (Clip, Gate) {
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let halfway = Gate::new();
    app.ffmpeg.holds_at(0.5, &halfway);
    let clip = app.add_clip(vod.id, "0:10", "0:20").unwrap();
    halfway.reached();
    switch_to_mov(app);
    (clip, halfway)
}

/// A clip copied as an MP4, clips switched to MOV, then pasted while another
/// is being made, held at the gate: the pasted one, waiting to be given a
/// copy of the MP4 (copyPaste.ts: Ctrl+C, then Ctrl+V on the clip bar).
fn pasted_as_mp4(app: &TestApp) -> (i64, Gate) {
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let copied = app.make_clip(vod.id, "0:10", "0:20");
    app.invoke("copy_items", json!({ "items": [{ "kind": "clip", "id": copied.id }] })).unwrap();
    app.invoke("copied_text", json!({ "text": "copied" })).unwrap();
    switch_to_mov(app);
    let halfway = Gate::new();
    app.ffmpeg.holds_at(0.5, &halfway);
    app.add_clip(vod.id, "0:30", "0:40").unwrap();
    halfway.reached();
    let target = json!({ "kind": "vod", "id": vod.id });
    let paste = json!({ "target": target, "bar": true, "at": null, "after": null, "text": "copied" });
    let pasted = app.invoke("paste_items", paste).unwrap();
    (pasted["clips"][0]["id"].as_i64().expect("a clip pasted"), halfway)
}

/// The name a clip of 0:10 to 0:20 of "Day 3" goes by as an MP4.
const AS_MP4: &str = "Day 3 00h00m10.000s-00h00m20.000s.mp4";

/// The container of the media in `file`, as ffmpeg names it.
fn container(file: &Path) -> String {
    Media::read(file).unwrap_or_else(|| panic!("no media at {}", file.display())).container
}

/// A clip dragged out while it's made goes by the extension of the file it's
/// made as, though clips were switched to another format meanwhile (clips.rs
/// `drag_name`: "With its file's extension if it's made, else the one it will
/// have"; dragout.ts `remadeOnceMade`: one still being made "is made in the
/// format its making began in").
#[test]
fn a_clip_dragged_while_it_is_made_goes_by_its_own_file_s_extension() {
    let app = TestApp::new();
    let (clip, halfway) = being_made_as_mp4(&app);
    app.drag_out(&[clip.id]).unwrap();
    is_dragged_and_given_as_mp4(&app, &halfway);
}

/// The last drag begun, of a clip not made yet, promises an MP4 by its name,
/// as macOS and Explorer name the file from then; let go on Kdenlive, an MP4
/// of that name is what it's given once `halfway` opens.
fn is_dragged_and_given_as_mp4(app: &TestApp, halfway: &Gate) {
    let drag = app.drags().last();
    let promised = drag.names();
    drag.let_go(LetGo::On(Receiver::taking_files("Kdenlive")));
    halfway.open();
    app.drag_ended();
    let given = drag.given();
    assert_eq!(promised, [AS_MP4]);
    let [file] = &given[..] else { panic!("given {given:?}") };
    assert_eq!(container(file), "mp4");
    assert_eq!(file.file_name().and_then(|n| n.to_str()), Some(AS_MP4));
}

/// A pasted clip waiting to be given a copy of an MP4 is dragged out as that
/// MP4, clips switched to MOV since it was copied (clips.rs `drag_name`:
/// "With its file's extension if it's made, else the one it will have";
/// `Cutter::copy_file`: "given a copy of `file` when its turn comes ... not
/// made").
#[test]
fn a_pasted_clip_dragged_before_its_copy_is_made_goes_by_the_copied_file_s_extension() {
    let app = TestApp::new();
    let (pasted, halfway) = pasted_as_mp4(&app);
    app.drag_out(&[pasted]).unwrap();
    is_dragged_and_given_as_mp4(&app, &halfway);
}

/// A pasted clip that has its copy, an MP4, and is changed once clips are
/// switched to MOV is dragged out as the MOV it's to be made as (clips.rs
/// `drag_name`: "With its file's extension if it's made, else the one it will
/// have"; the copy it was given counts only while it "has never had a file").
#[test]
fn a_pasted_clip_changed_after_its_copy_goes_by_the_format_it_is_made_in_next() {
    let app = TestApp::new();
    let (pasted, halfway) = pasted_as_mp4(&app);
    halfway.open();
    let clip = app.made(pasted);
    assert_eq!(container(Path::new(clip.file_path.as_ref().expect("its copy"))), "mp4");
    let halfway = Gate::new();
    app.ffmpeg.holds_at(0.5, &halfway);
    app.add_clip(clip.vod_id, "0:40", "0:50").unwrap();
    halfway.reached();
    app.invoke("set_clip_range", json!({ "id": pasted, "start": clip.start, "end": clip.end + 5.0 })).unwrap();
    app.drag_out(&[pasted]).unwrap();
    let drag = app.drags().last();
    let promised = drag.names();
    drag.let_go(LetGo::On(Receiver::taking_files("Kdenlive")));
    halfway.open();
    app.drag_ended();
    let given = drag.given();
    let [file] = &given[..] else { panic!("given {given:?}") };
    assert_eq!(container(file), "mov");
    assert_eq!(promised, [file.file_name().unwrap().to_str().unwrap()]);
}

/// A clip dragged out before its making began is made as its drag named it,
/// clips switched to another format before it did (clips.rs
/// `Cutter::promise`: "Finder and Explorer name the file as the drag did");
/// that drag over, it's made as clips are now.
#[test]
fn a_clip_dragged_before_its_making_began_is_made_as_the_drag_named_it() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let halfway = Gate::new();
    app.ffmpeg.holds_at(0.5, &halfway);
    let first = app.add_clip(vod.id, "0:30", "0:40").unwrap();
    halfway.reached();
    let waiting = app.add_clip(vod.id, "0:10", "0:20").unwrap();
    app.drag_out(&[waiting.id]).unwrap();
    switch_to_mov(&app);
    is_dragged_and_given_as_mp4(&app, &halfway);
    app.made(first.id);
    let range = json!({ "id": waiting.id, "start": waiting.start, "end": waiting.end });
    app.invoke("set_clip_range", range).unwrap();
    assert_eq!(app.clip_media(&app.made(waiting.id)).container, "mov", "the drag over, not made as clips are now");
}

/// A drag called off before the clip's making began promises nothing: it's
/// made as clips are by then.
#[test]
fn a_clip_whose_drag_was_called_off_before_its_making_began_is_made_as_clips_are_then() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let halfway = Gate::new();
    app.ffmpeg.holds_at(0.5, &halfway);
    app.add_clip(vod.id, "0:30", "0:40").unwrap();
    halfway.reached();
    let waiting = app.add_clip(vod.id, "0:10", "0:20").unwrap();
    app.drag_out(&[waiting.id]).unwrap();
    app.drags().last().let_go(LetGo::CalledOff);
    app.drag_ended();
    switch_to_mov(&app);
    halfway.open();
    assert_eq!(app.clip_media(&app.made(waiting.id)).container, "mov");
}

/// Drops on DaVinci Resolve, which only Linux asks of (resolve.rs: "Linux
/// only: elsewhere a drag never asks").
#[cfg(target_os = "linux")]
mod on_resolve {
    use super::*;

    use std::path::PathBuf;

    use serde_json::Value;
    use vodscribe_core::testkit::eventually;

    /// The last drag begun, let go on Resolve: what the page hears of its
    /// end, and what Resolve was given.
    fn let_go(app: &TestApp) -> (Value, Vec<PathBuf>) {
        let drag = app.drags().last();
        drag.let_go(LetGo::On(Receiver::taking_files("resolve")));
        (app.drag_ended(), drag.given())
    }

    /// The last drag begun, let go on Resolve, is held back.
    fn held_back(app: &TestApp) {
        let (ended, given) = let_go(app);
        assert_eq!(ended["resolve"], "refused", "{ended}");
        assert!(given.is_empty(), "Resolve was given {given:?}");
    }

    /// The last drag begun, let go on Resolve, lands with nothing asked: the
    /// one file it was given.
    fn lands(app: &TestApp) -> PathBuf {
        let (ended, mut given) = let_go(app);
        assert_eq!((&ended["delivered"], &ended["resolve"]), (&json!(true), &Value::Null), "{ended}");
        assert_eq!(given.len(), 1, "given {given:?}");
        given.remove(0)
    }

    /// Clip `clip` made again as clips are made now, as the page asks it
    /// (dragout.ts `remade`: `setClipRange` on its own range).
    fn made_again(app: &TestApp, clip: &Clip) -> Clip {
        app.invoke("set_clip_range", json!({ "id": clip.id, "start": clip.start, "end": clip.end })).unwrap();
        app.made(clip.id)
    }

    /// `file` is a MOV with a DNxHR picture, by its name and by what's in it.
    fn is_mov(file: &Path) {
        assert_eq!(file.extension().and_then(|e| e.to_str()), Some("mov"), "{}", file.display());
        let media = Media::read(file).expect("the file given");
        let picture = media.video.map(|v| v.codec);
        assert_eq!((media.container.as_str(), picture.as_deref()), ("mov", Some("dnxhd")));
    }

    /// An MP4 clip held back from Resolve, then made again as Switch to MOV
    /// asks, lands there as a MOV; its MP4, which no app was given, goes
    /// (CHANGELOG.md, 0.7.2: "Dropping on DaVinci Resolve offers MOV.";
    /// tests/e2e/scenarios/drag-resolve.mjs: "Switch to MOV makes clips as MOV
    /// DNxHR and the pill again as MOV, which then lands in Resolve with
    /// nothing asked"; clips.rs: "a clip whose range or encoding changes is
    /// made again as a new file, and the one before goes").
    #[test]
    fn a_clip_held_back_from_resolve_lands_there_once_switched_to_mov() {
        let app = TestApp::new();
        let vod = app.add_video_file("Day 3.mp4", 60.0);
        let clip = app.make_clip(vod.id, "0:10", "0:20");
        let mp4 = PathBuf::from(clip.file_path.clone().unwrap());
        app.drag_out(&[clip.id]).unwrap();
        held_back(&app);
        switch_to_mov(&app);
        made_again(&app, &clip);
        app.drag_out(&[clip.id]).unwrap();
        is_mov(&lands(&app));
        assert!(!mp4.exists(), "the MP4 no app was given is left");
    }

    /// A stretch carried onto Resolve, its clip made only for the drag and
    /// still being made, is held back at once; kept on the clip bar and made
    /// again once it's made as MP4, it lands there as a MOV
    /// (tests/e2e/scenarios/drag-resolve.mjs: "a stretch carried from the
    /// timeline onto Resolve, its clip still being made …: refused, and Switch
    /// to MOV makes it again as MOV once it's made as MP4").
    #[test]
    fn a_stretch_held_back_from_resolve_while_it_is_made_lands_there_once_made_as_mov() {
        let app = TestApp::new();
        let vod = app.add_video_file("Day 3.mp4", 60.0);
        let halfway = Gate::new();
        app.ffmpeg.holds_at(0.5, &halfway);
        let clip = app.run(crate::clips::add_clip(app.handle().clone(), vod.id, 10.0, 20.0, Some(false))).unwrap();
        halfway.reached();
        app.drag_out(&[clip.id]).unwrap();
        held_back(&app);
        app.invoke("keep_clip", json!({ "id": clip.id })).unwrap();
        switch_to_mov(&app);
        halfway.open();
        assert_eq!(app.clip_media(&app.made(clip.id)).container, "mp4", "not made in the format its making began in");
        assert!(made_again(&app, &clip).shown, "not on the clip bar");
        app.drag_out(&[clip.id]).unwrap();
        is_mov(&lands(&app));
    }

    /// Edit `id` rendered as Render (E) asks: its video, once made.
    fn rendered(app: &TestApp, id: i64) -> PathBuf {
        app.invoke("render_edit_now", json!({ "id": id })).unwrap();
        let edit = || {
            let edits = app.invoke("list_edits", json!({})).unwrap();
            edits.as_array().unwrap().iter().find(|e| e["id"] == id).cloned().expect("the edit")
        };
        eventually("the edit rendered", || {
            let (running, waiting) = app.state().clips.listed();
            running != Some(id) && !waiting.contains(&id) && edit()["status"] != "cutting"
        });
        let edit = edit();
        assert_eq!(edit["status"], "ready", "{edit}");
        PathBuf::from(edit["file_path"].as_str().expect("its video"))
    }

    /// An edit's MP4 video held back from Resolve, then rendered again as
    /// Switch to MOV asks, lands there as a MOV; its MP4, which no app was
    /// given, goes (CHANGELOG.md, 0.7.2: "Dropping on DaVinci Resolve offers
    /// MOV." "a clip or edit dropped on it is held back";
    /// tests/e2e/scenarios/drag-resolve.mjs: "Switch to MOV renders it again as
    /// MOV, which then lands").
    #[test]
    fn an_edit_held_back_from_resolve_lands_there_once_switched_to_mov() {
        let app = TestApp::new();
        let vod = app.add_video_file("Day 3.mp4", 60.0);
        let edit = app.edit_of(&[(vod.id, 10.0, 20.0), (vod.id, 30.0, 35.0)]);
        let mp4 = rendered(&app, edit);
        let drag = |number: u64| {
            assert_eq!(app.invoke("drag_edit", json!({ "id": edit, "drag": number })), Ok(json!(true)));
        };
        drag(1);
        held_back(&app);
        switch_to_mov(&app);
        rendered(&app, edit);
        drag(2);
        let given = lands(&app);
        assert_eq!(given.extension().and_then(|e| e.to_str()), Some("mov"), "{}", given.display());
        assert_eq!(container(&given), "mov");
        // The fake ffmpeg's file of a render says no picture (core
        // testkit/ffmpeg.rs: "a file it writes may say neither"), so its
        // codec is the one the last render asked ffmpeg for.
        let runs = app.ffmpeg.runs();
        let render = runs.iter().rfind(|run| run.iter().any(|a| a == "-filter_complex")).expect("a render");
        assert!(render.windows(2).any(|a| a == ["-c:v", "dnxhd"]), "rendered with {render:?}");
        assert!(!mp4.exists(), "the MP4 no app was given is left");
    }

    /// A clip of sound alone is held back from Resolve as an M4A, and lands
    /// there as a WAV once switched to MOV (resolve.rs `applies`: an MP4's
    /// "sound alone, M4A: AAC too"; core clips.rs `extension`: "sound alone is
    /// M4A (AAC) or WAV (PCM)").
    #[test]
    fn a_clip_of_sound_alone_is_held_back_from_resolve_as_an_m4a_and_lands_as_a_wav() {
        let app = TestApp::new();
        let talk = app.add_file("Talk.m4a", &Media::sound(60.0));
        let clip = app.make_clip(talk.id, "0:10", "0:20");
        app.drag_out(&[clip.id]).unwrap();
        held_back(&app);
        switch_to_mov(&app);
        made_again(&app, &clip);
        app.drag_out(&[clip.id]).unwrap();
        let given = lands(&app);
        assert_eq!(given.extension().and_then(|e| e.to_str()), Some("wav"), "{}", given.display());
        assert_eq!(container(&given), "wav");
    }

    /// Resolve is never given an MP4 while the note's on, one still being made
    /// as clips are switched to MOV and dragged there again among them
    /// (resolve.rs: "An MP4 clip or edit dragged out onto Resolve is refused
    /// there"; the page then says "Clips are MOV now. Drag it again from the
    /// clip bar.": resolveDrop.svelte.ts `switched`).
    #[test]
    fn a_clip_still_being_made_as_mp4_is_held_back_from_resolve_after_a_switch_to_mov() {
        let app = TestApp::new();
        let (clip, halfway) = being_made_as_mp4(&app);
        app.drag_out(&[clip.id]).unwrap();
        held_back_once_made(&app, &halfway);
    }

    /// Nor one dragged there as a MOV before its making began, clips switched
    /// back to MP4 before it did: it's given the MOV.
    #[test]
    fn a_clip_dragged_to_resolve_as_a_mov_lands_there_as_one_after_a_switch_to_mp4() {
        let app = TestApp::new();
        let vod = app.add_video_file("Day 3.mp4", 60.0);
        let before = app.invoke("get_settings", json!({})).unwrap();
        switch_to_mov(&app);
        let halfway = Gate::new();
        app.ffmpeg.holds_at(0.5, &halfway);
        app.add_clip(vod.id, "0:30", "0:40").unwrap();
        halfway.reached();
        let waiting = app.add_clip(vod.id, "0:10", "0:20").unwrap();
        app.drag_out(&[waiting.id]).unwrap();
        app.drags().last().let_go(LetGo::On(Receiver::taking_files("resolve")));
        app.invoke("set_settings", json!({ "settings": before })).unwrap();
        halfway.open();
        let ended = app.drag_ended();
        assert_eq!((&ended["delivered"], &ended["resolve"]), (&json!(true), &Value::Null), "{ended}");
        let given = app.drags().last().given();
        let [file] = &given[..] else { panic!("given {given:?}") };
        is_mov(file);
    }

    /// Nor one pasted since, waiting to be given a copy of an MP4 (resolve.rs:
    /// "An MP4 clip or edit dragged out onto Resolve is refused there").
    #[test]
    fn a_pasted_clip_waiting_for_its_mp4_is_held_back_from_resolve_after_a_switch_to_mov() {
        let app = TestApp::new();
        let (pasted, halfway) = pasted_as_mp4(&app);
        app.drag_out(&[pasted]).unwrap();
        held_back_once_made(&app, &halfway);
    }

    /// The last drag begun, of a clip not made yet, let go on Resolve, is held
    /// back, what's being made let go on so that one given it is seen.
    fn held_back_once_made(app: &TestApp, halfway: &Gate) {
        let drag = app.drags().last();
        drag.let_go(LetGo::On(Receiver::taking_files("resolve")));
        halfway.open();
        let ended = app.drag_ended();
        assert!(drag.given().is_empty(), "Resolve was given {:?}", drag.given());
        assert_eq!(ended["resolve"], "refused", "{ended}");
    }
}
