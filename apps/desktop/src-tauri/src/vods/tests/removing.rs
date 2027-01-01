//! Removing VODs (`delete_vod`), which ends their transcription and their
//! chat's download, erasing those nothing uses (`Sweeper`), and deleting a
//! VOD's kept video (`delete_video`, Settings' `delete_all_videos`).
//! Transcriptions run on the kit's faked worker (`TestApp::worker`), chats
//! on its chat queue (`TestApp::fetches_chats`). Work slow to stop runs till
//! the test lets it go (`TestApp::busy_till`), and a wait for it runs out
//! when the test moves the app's clock on (`wait_runs_out`).
//!
//! Stated elsewhere, cited here and not repeated: removing a VOD while its
//! clips wait to be made makes none of them (CHANGELOG.md, 0.4.1 Fixes:
//! "Removing a VOD while its clips waited to be made could still download
//! them, leaving their files behind."), clips/tests/queue.rs
//! `removing_a_vod_stops_its_clip_being_made_and_makes_none_of_its_others`.

use super::*;

use std::path::PathBuf;
use std::sync::mpsc;

use serde_json::{Value, json};
use vodscribe_core::chat::{ChatMessage, ChatPart, Kind};
use vodscribe_core::db::ChatStatus;
use vodscribe_core::db::ClipStatus;
use vodscribe_core::settings::ClipCodec;
use vodscribe_core::testkit::sites::{self, KickVod, TwitchChat};
use vodscribe_core::testkit::{Gate, Media, PowerCut, WAIT, eventually, library, yt_dlp};
use vodscribe_core::transcript::Segment;

use crate::testkit::{TestApp, checked_then, near};

/// A minute of YouTube VOD, "A talk"; the fake site serves it.
fn a_site_vod(app: &TestApp) -> Vod {
    app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 60.0)
}

/// Remove on VOD `id`'s row (its video kept for edits that use it): the
/// command's answer, null when it's removed.
fn remove(app: &TestApp, id: i64) -> Value {
    app.invoke("delete_vod", json!({ "id": id })).unwrap()
}

/// Remove on VOD `id`'s row with its video deleted too.
fn remove_with_video(app: &TestApp, id: i64) -> Value {
    app.invoke("delete_vod", json!({ "id": id, "deleteVideo": true })).unwrap()
}

/// `remove_with_video` on a thread of its own, as the page awaits it while
/// it goes on: its answer once it's done.
fn removing_with_video(app: &TestApp, id: i64) -> std::thread::JoinHandle<CmdResult<Option<String>>> {
    let handle = app.handle().clone();
    std::thread::spawn(move || {
        let state = handle.state::<AppState>();
        tauri::async_runtime::block_on(delete_vod(handle.clone(), state, id, Some(true), None))
    })
}

/// Remove on VOD `id`'s row with its video deleted anyway, whatever edits
/// use of it, on a thread of its own as the page awaits it while it goes on:
/// its answer, once it's done. The app's end waits for it.
fn removing_anyway(app: &TestApp, id: i64) -> mpsc::Receiver<CmdResult<Option<String>>> {
    let (answer, answered) = mpsc::channel();
    let handle = app.handle().clone();
    let thread = std::thread::spawn(move || {
        let state = handle.state::<AppState>();
        let _ =
            answer.send(tauri::async_runtime::block_on(delete_vod(handle.clone(), state, id, Some(true), Some(true))));
    });
    crate::testkit::started(app.handle(), thread);
    answered
}

/// Remove on VOD `id`'s row, its video kept for edits that use it, on a
/// thread of its own (`removing_anyway`): its answer, once it's done.
fn removing_plainly(app: &TestApp, id: i64) -> mpsc::Receiver<CmdResult<Option<String>>> {
    let (answer, answered) = mpsc::channel();
    let handle = app.handle().clone();
    let thread = std::thread::spawn(move || {
        let state = handle.state::<AppState>();
        let _ = answer.send(tauri::async_runtime::block_on(delete_vod(handle.clone(), state, id, None, None)));
    });
    crate::testkit::started(app.handle(), thread);
    answered
}

/// Has the wait for a VOD's work held at `waits` (`TestApp::holds_work_waits`)
/// run out: once it has come to the gate, the app's clock is moved past
/// `WORK_STOPPING` and the gate opened. The waits after it are held at
/// `next` (`Gate::opened()`: none are).
fn wait_runs_out(app: &TestApp, waits: &Gate, next: &Gate) {
    waits.reached();
    app.holds_work_waits(next);
    app.clock().advance(WORK_STOPPING + Duration::from_millis(1));
    waits.open();
}

/// The ids of the VODs in the library's list, in its order.
fn listed(app: &TestApp) -> Vec<i64> {
    let vods = app.invoke("list_vods", json!({})).unwrap();
    vods.as_array().unwrap().iter().map(|v| v["id"].as_i64().unwrap()).collect()
}

/// An edit holding `start`..`end` seconds of VOD `vod_id`
/// (`TestApp::edit_of`): the edit's id and its piece's.
fn an_edit(app: &TestApp, vod_id: i64, start: f64, end: f64) -> (i64, i64) {
    let edit = app.edit_of(&[(vod_id, start, end)]);
    (edit, pieces(app, edit)[0]["id"].as_i64().unwrap())
}

/// Edit `edit`'s pieces as its view shows them.
fn pieces(app: &TestApp, edit: i64) -> Vec<Value> {
    app.invoke("get_edit", json!({ "id": edit })).unwrap()["pieces"].as_array().unwrap().clone()
}

/// What the video VOD `id` plays from holds; panics if it has none.
fn video_of(app: &TestApp, id: i64) -> Media {
    let file = app.db().playable_path(id).unwrap().unwrap_or_else(|| panic!("VOD {id} has no video"));
    Media::read(Path::new(&file)).unwrap_or_else(|| panic!("no media at {file}"))
}

/// Whether `media` is a cut of `link` whose 0 is second `at` of it, to the
/// millisecond (a cut seeks half a millisecond early: core clips.rs `cut`).
fn cut_of(media: &Media, link: &str, at: f64) -> bool {
    media.cut_from.as_ref().is_some_and(|(from, its)| from == link && near(*its, at))
}

/// The lines of VOD `id`'s transcript, as the page reads them.
fn transcript(app: &TestApp, id: i64) -> Vec<String> {
    let lines = app.invoke("transcript", json!({ "vodId": id })).unwrap();
    lines.as_array().unwrap().iter().map(|l| l["text"].as_str().unwrap().to_string()).collect()
}

/// Asks for VOD `id`'s whole video to be kept and waits till it is.
fn keep_video(app: &TestApp, id: i64) {
    app.invoke("keep_video", json!({ "id": id })).unwrap();
    eventually("its video kept", || app.db().vod(id).unwrap().is_some_and(|v| v.media));
}

/// Before VODs are removed, the page is told of each what uses it and stays,
/// and whether its video is the copy the app received (vods.rs `removal`):
/// the only ones it can say are kept are those something uses.
#[test]
fn a_removal_says_which_vods_something_uses_and_which_were_received() {
    let app = TestApp::new();
    let (used, added) = (a_site_vod(&app), app.add_video_file("Day 2.mp4", 60.0));
    an_edit(&app, used.id, 10.0, 20.0);
    let mut file = app.drop_files(&[("Day 3.mp4", None)]).remove(0);
    file.give(&Media::video(60.0).to_bytes()).unwrap();
    file.whole();
    eventually("the file received in the library", || listed(&app).len() == 3);
    let received = listed(&app).into_iter().find(|id| ![used.id, added.id].contains(id)).unwrap();
    let going = app.invoke("removal", json!({ "vods": [used.id, added.id, received], "edits": [] })).unwrap();
    let said: Vec<_> = going["vods"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| (v["id"].as_i64().unwrap(), v["received"] == true, v["users"].as_array().unwrap().len()))
        .collect();
    assert_eq!(said, [(used.id, false, 1), (added.id, false, 0), (received, true, 0)]);
}

/// A removed VOD leaves the library's list, and the page hears it went
/// (vods.rs `delete_vod`: "Takes VOD `id` out of the library's list";
/// vods.rs the `vod-removed` the page is sent).
#[test]
fn a_removed_vod_leaves_the_list_and_the_page_hears_it() {
    let app = TestApp::new();
    let removed = app.add_video_file("Day 3.mp4", 60.0);
    let kept = app.add_video_file("Day 4.mp4", 60.0);
    assert_eq!(remove(&app, removed.id), Value::Null);
    assert_eq!(listed(&app), [kept.id]);
    assert_eq!(app.heard("vod-removed"), [json!(removed.id)]);
}

/// A removed VOD's clips go with their files, except a file another app
/// took (vods.rs `delete_vod`: "its own clip goes, with its marks and
/// its clip bar (the clips' files too, unless dragged out of the app)").
/// clips/tests/handed_out.rs states the same from the clip's side, on a
/// disk without hard links (`a_vod_removed_keeps_the_clip_file_another_app_was_given`).
#[test]
fn a_removed_vods_clips_go_with_their_files_unless_another_app_took_them() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let taken = app.make_clip(vod.id, "0:10", "0:20");
    let left = app.make_clip(vod.id, "0:30", "0:40");
    let given = app.dragged_out(&taken);
    remove(&app, vod.id);
    assert_eq!((app.clip(taken.id), app.clip(left.id)), (None, None), "its clips are still there");
    assert!(!Path::new(left.file_path.as_deref().unwrap()).exists(), "a clip's file stayed");
    assert!(given.is_file(), "the file another app took was deleted");
}

/// A removal the library refuses partway (its disk full) takes nothing: the
/// VOD is still in the list with its clips and their files, and what was done
/// to it can still be undone (vods.rs `delete_vod`: "All of it or none:
/// refused partway (a full disk), the VOD stays as it was, its clips with
/// it.").
#[test]
fn a_removal_refused_partway_leaves_the_vod_and_its_clips_as_they_were() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let refusing = library::refuses(&app.paths().db(), "DELETE ON clips WHEN OLD.whole_of IS NOT NULL");
    assert!(app.invoke("delete_vod", json!({ "id": vod.id })).is_err(), "the page isn't told");
    refusing.takes();
    assert_eq!(listed(&app), [vod.id]);
    assert_eq!(app.clip(clip.id).as_ref(), Some(&clip), "its clip went");
    assert!(Path::new(clip.file_path.as_deref().unwrap()).is_file(), "its clip's file went");
    assert_eq!(app.heard("clip-removed"), Vec::<Value>::new());
    let undone = app.invoke("undo", json!({ "view": { "kind": "vod", "id": vod.id } })).unwrap();
    assert_eq!(undone["label"], "Clip added", "its history went");
}

/// A removal the library refuses (its disk full) leaves the VOD's video
/// downloading too, at the height it was asked at (vods.rs `delete_vod`:
/// "Refused by the library (a full disk), nothing is removed, and a download
/// of its video begins again.").
#[test]
fn a_refused_removal_has_its_vods_video_downloading_again() {
    for delete_video in [false, true] {
        let app = TestApp::new();
        let vod = a_site_vod(&app);
        let (begun, again) = (Gate::new(), Gate::new());
        app.yt_dlp.holds(&begun);
        app.invoke("keep_video", json!({ "id": vod.id, "height": 480 })).unwrap();
        begun.reached();
        app.yt_dlp.holds(&again);
        let refusing = library::refuses(&app.paths().db(), "DELETE ON clips WHEN OLD.whole_of IS NOT NULL");
        let answer = app.invoke("delete_vod", json!({ "id": vod.id, "deleteVideo": delete_video }));
        refusing.takes();
        assert!(answer.is_err(), "removed after all: {answer:?}");
        assert_eq!(app.db().wanted_videos().unwrap(), [(vod.id, 480)], "its download is gone");
        again.open();
        eventually("its video kept", || app.db().vod(vod.id).unwrap().unwrap().media);
    }
}

/// Removed with its video when the library then refuses to erase its
/// transcript (its disk full), a VOD is out of the list and the page hears it
/// went, not that it couldn't be removed; what's left of it goes once the
/// library takes that, at the next start at the latest (vods.rs `delete_vod`:
/// "It's out of the library from here: what goes wrong below is only said in
/// the log, and what's left of it is the sweeper's, or the next start's.").
#[test]
fn a_vod_whose_erasure_is_refused_is_removed_and_erased_later() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    app.says(vod.id, 12.0, "The Eagle has landed");
    let refusing = library::refuses(&app.paths().db(), "DELETE ON segments");
    let answer = app.invoke("delete_vod", json!({ "id": vod.id, "deleteVideo": true }));
    assert_eq!(listed(&app), Vec::<i64>::new());
    assert_eq!(answer, Ok(Value::Null), "said it couldn't be removed");
    assert_eq!(app.heard("vod-removed"), [json!(vod.id)]);
    app.erasures_done();
    refusing.takes();
    let app = TestApp::on(app.quit());
    app.erasures_done();
    assert!(app.db().vod(vod.id).unwrap().is_none(), "what's left of it stays for good");
}

/// A removed VOD's download stops where it is: its erasure, which waits for
/// that, finishes with the download never let go on (vods.rs
/// `delete_vod`: "its download stops where it is. Its transcription,
/// started from it, ends";
/// CHANGELOG.md, 0.4.0 Fixes: "Removing a VOD, or deleting its downloaded
/// video, didn't stop what was still using it.").
#[test]
fn a_removed_vods_download_or_transcription_stops_where_it_is() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    app.invoke("transcribe_stretch", json!({ "vodId": vod.id, "start": 0.0, "end": null })).unwrap();
    begun.reached();
    remove(&app, vod.id);
    // The gate stays shut: only a download that stopped lets the erasure
    // past waiting for it (`WORK_STOPPING`, longer than `eventually` waits).
    app.erasures_done();
    assert!(app.db().stretches(vod.id).unwrap().is_empty(), "its request is still there");
    assert!(!app.paths().source_audio(vod.id, "m4a").exists(), "its download went on");
}

/// A removed VOD's download stopped partway leaves no file behind: what
/// was written of it, in its part file, goes with the VOD (CHANGELOG.md,
/// 0.3.0 Fixes: "Stopping or removing a download could leave partial files
/// behind.").
#[test]
fn a_removed_vods_partial_download_leaves_no_files() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let halfway = Gate::new();
    app.yt_dlp.holds_at(0.5, &halfway);
    app.invoke("transcribe_stretch", json!({ "vodId": vod.id, "start": 0.0, "end": null })).unwrap();
    halfway.reached();
    let audio = app.paths().source_audio(vod.id, "m4a");
    let part = PathBuf::from(format!("{}.part", audio.display()));
    assert!(part.is_file(), "half of it written");
    remove(&app, vod.id);
    app.erasures_done();
    assert!(!part.exists(), "its part file stayed");
    assert!(!audio.exists(), "its download went on");
}

/// A removed VOD nothing uses is erased at once, each as it's removed,
/// while a clip of another is still being made (vods.rs `delete_vod`:
/// "if nothing does now, it's erased at once, a job beside the encodes";
/// vods.rs `Sweeper`: "Each is queued as it's removed"; CHANGELOG.md,
/// 0.7.1: "Removed VODs are erased at once." "It's erased beside whatever is
/// being made rather than as VODscribe quits").
#[test]
fn a_removed_vod_nothing_uses_is_erased_at_once_beside_whats_being_made() {
    let app = TestApp::new();
    let making = app.add_video_file("Day 3.mp4", 60.0);
    let removed = [app.add_video_file("Day 4.mp4", 60.0), app.add_video_file("Day 5.mp4", 60.0)];
    for vod in &removed {
        app.says(vod.id, 12.0, "The Eagle has landed");
    }
    let halfway = Gate::new();
    app.ffmpeg.holds_at(0.5, &halfway);
    let clip = app.add_clip(making.id, "0:10", "0:20").unwrap();
    halfway.reached();
    for vod in &removed {
        remove(&app, vod.id);
    }
    app.erasures_done();
    for vod in &removed {
        assert!(app.db().lines(vod.id).unwrap().is_empty(), "VOD {}'s transcript is still there", vod.id);
        assert!(app.db().is_gone(vod.id).unwrap(), "VOD {} not erased", vod.id);
    }
    assert_eq!(app.clip(clip.id).unwrap().status, ClipStatus::Cutting, "the clip was made first");
    halfway.open();
    assert_eq!(app.made(clip.id).status, ClipStatus::Ready);
}

/// An erasure erases the VOD's files, footage and pictures, by their names
/// and the video its row says it has, and no other VOD's (vods.rs
/// `erase_source`: "Erases VOD `id`'s files, footage and pictures";
/// tests/e2e/scenarios/readd-erasing.mjs: "its work files, kept video,
/// thumbnail, peaks, storyboard and footage").
#[test]
fn an_erasure_erases_the_vods_files_footage_and_pictures() {
    let app = TestApp::new();
    let removed = a_site_vod(&app);
    let other = app.add_site_vod("twitch", "2901646294", "Another talk", 60.0);
    let paths = app.paths();
    let files_of = |id: i64| {
        let video = paths.source_video(id, "mp4");
        let section = format!("{}.mkv", vodscribe_core::footage::section_stem(id, 0.0, 50.0));
        vec![
            // What a download of 0.7.3's, opened on this library, left of one.
            paths.shared().media().join(format!("{id}.f399.mp4.part")),
            paths.source_audio(id, "m4a"),
            paths.source_info(id),
            video.clone(),
            paths.source_thumb(&format!("{id}-1.jpg")),
            vodscribe_core::peaks::path(&paths.vod_home(id).peaks(), id),
            paths.vod_home(id).peaks().join(format!("{id}.peaks.of")),
            paths.source_storyboard(id, &video),
            paths.vod_home(id).footage().join(section),
        ]
    };
    for file in files_of(removed.id).into_iter().chain(files_of(other.id)) {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"made").unwrap();
    }
    for id in [removed.id, other.id] {
        app.db().set_media_path(id, Some(&paths.source_video(id, "mp4").to_string_lossy())).unwrap();
    }
    remove(&app, removed.id);
    app.erasures_done();
    let left: Vec<PathBuf> = files_of(removed.id).into_iter().filter(|f| f.exists()).collect();
    assert_eq!(left, Vec::<PathBuf>::new(), "its files stayed");
    assert!(files_of(other.id).iter().all(|f| f.is_file()), "another VOD's files went");
    assert!(!paths.trash().exists(), "its files stayed in the trash");
    let home = paths.source_video(removed.id, "mp4").ancestors().nth(2).unwrap().to_path_buf();
    assert!(home != paths.local && !home.exists(), "its folder, {}, stayed", home.display());
}

/// An erasure that fails once the files are in the trash (the library can't
/// be written, its disk full) leaves none of them there, whichever way the
/// VOD was removed: it's then that the space is wanted (vods.rs
/// `erase_source`: "failed or not (the disk full, say)"). The VOD is out of
/// the list all the same, its row there to erase at the next start.
#[test]
fn an_erasure_that_fails_leaves_nothing_in_the_trash() {
    for with_video in [false, true] {
        let app = TestApp::new();
        let vod = a_site_vod(&app);
        let video = app.paths().source_video(vod.id, "mp4");
        std::fs::create_dir_all(video.parent().unwrap()).unwrap();
        std::fs::write(&video, b"made").unwrap();
        app.db().set_media_path(vod.id, Some(&video.to_string_lossy())).unwrap();
        let refuses = "CREATE TRIGGER full BEFORE DELETE ON vods BEGIN SELECT RAISE(ABORT, 'full'); END";
        vodscribe_core::testkit::library::beside(&app.paths().db()).execute_batch(refuses).unwrap();
        let answer = app.invoke("delete_vod", json!({ "id": vod.id, "deleteVideo": with_video }));
        app.erasures_done();
        assert_eq!(answer, Ok(json!(null)), "with its video: {with_video}");
        assert!(app.db().vod(vod.id).unwrap().is_some_and(|v| !v.listed), "with its video: {with_video}");
        assert!(!video.exists(), "with its video: {with_video}: its video stayed");
        assert!(!app.paths().trash().exists(), "with its video: {with_video}: its video stayed in the trash");
    }
}

/// What a removed VOD's chat and transcript said isn't left in the library's
/// file, with its video or without, and another VOD's words are still found
/// (vods.rs `tidy_indexes`: "the words of rows just erased out of the search
/// indexes"; core db.rs `tidy_index`: "which otherwise stay in the file").
#[test]
fn a_removed_vods_words_do_not_stay_in_the_library_file() {
    let app = TestApp::new();
    let removed = a_site_vod(&app);
    let removed_with_video = app.add_site_vod("youtube", "dQw4w9WgXcQ", "A song", 60.0);
    let other = app.add_site_vod("twitch", "2901646294", "Another talk", 60.0);
    for (vod, word) in [(&removed, "zanzibarquokka"), (&removed_with_video, "mandrillocelot"), (&other, "eagle")] {
        let said = ChatMessage {
            time: 1.0,
            author: "ada".into(),
            color: None,
            parts: vec![ChatPart::Text { text: format!("chat{word}") }],
            kind: Kind::Message,
            amount: None,
            event_time: None,
            at: None,
        };
        app.db().add_chat(vod.id, &[said], &[1.0]).unwrap();
        let line = Segment { start: 1.0, end: 2.0, text: format!("line{word}"), words: Vec::new() };
        app.db().insert_segments(vod.id, &[line]).unwrap();
    }
    remove(&app, removed.id);
    app.erasures_done();
    remove_with_video(&app, removed_with_video.id);
    for word in ["chateagle", "lineeagle"] {
        assert_eq!(app.db().search(word, &SearchFilter::default(), 10).unwrap().hits.len(), 1, "{word}");
    }
    // While the app has it open, its log beside it, which a quit leaves too,
    // and once it's closed and the log is in it.
    let gone = |library: &Path, when: &str| {
        let log = std::fs::read(library.with_extension("sqlite-wal")).unwrap_or_default();
        let bytes = [std::fs::read(library).unwrap(), log].concat();
        for word in ["quokka", "ocelot"] {
            assert!(!bytes.windows(word.len()).any(|w| w == word.as_bytes()), "{word} is still on disk, {when}");
        }
    };
    gone(&app.paths().db(), "open");
    let folder = app.quit();
    gone(&folder.paths().db(), "closed");
}

/// A removed VOD whose video can't be deleted (on Windows, something has it
/// open) keeps its row, gone, till a start deletes the video, however many
/// that takes: the row is what says the file is the app's (vods.rs
/// `erase_source`; core pipeline.rs `tidy_media`: "a removed VOD's is deleted
/// by its row, which is kept till its files are gone"). So too where 0.7.3,
/// opened on this library, moved it (core db.rs `VideoLeft::Moved`). A folder
/// it can't write to holds the file here, as Windows holds one open.
#[cfg(unix)]
#[test]
fn a_removed_vod_whose_video_cant_be_deleted_is_erased_once_it_can_be() {
    for moved in [false, true] {
        a_removed_vod_whose_video_cant_be_deleted_is_erased(moved);
    }
}

#[cfg(unix)]
fn a_removed_vod_whose_video_cant_be_deleted_is_erased(moved: bool) {
    use std::os::unix::fs::PermissionsExt;
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let own = app.paths().source_video(vod.id, "mp4");
    app.db().set_media_path(vod.id, Some(&own.to_string_lossy())).unwrap();
    let video = if moved { app.paths().shared().media().join(format!("{}.mp4", vod.id)) } else { own };
    std::fs::create_dir_all(video.parent().unwrap()).unwrap();
    std::fs::write(&video, b"made").unwrap();
    let sql = format!("UPDATE vods SET media_path = '{}' WHERE id = {}", video.display(), vod.id);
    vodscribe_core::testkit::library::beside(&app.paths().db()).execute_batch(&sql).unwrap();
    let media = video.parent().unwrap().to_path_buf();
    let mode = |m| std::fs::set_permissions(&media, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o555);
    remove(&app, vod.id);
    app.erasures_done();
    let app = TestApp::on(app.quit());
    app.erasures_done();
    let row = app.db().vod(vod.id).unwrap();
    // Let go before anything can fail: the test's folder is deleted with it.
    mode(0o755);
    assert!(video.is_file(), "moved: {moved}: deleted after all");
    assert!(row.is_some_and(|v| !v.listed), "moved: {moved}: its row went before its video, or it's back in the list");
    let app = TestApp::on(app.quit());
    app.erasures_done();
    assert!(!video.exists(), "moved: {moved}: its video stays for good");
    assert!(app.db().vod(vod.id).unwrap().is_none(), "moved: {moved}: its row stays for good");
}

/// A removed VOD an edit uses is kept as a source, its transcript and all,
/// till nothing uses it; then it goes, at the next start (vods.rs
/// `delete_vod`: "What other clips use of it stays, a source only, until
/// nothing does"; CHANGELOG.md, 0.5.0: "Removing a VOD that an edit uses
/// leaves the edit's pieces of it where they are").
#[test]
fn a_vod_used_by_an_edit_is_kept_as_a_source_until_nothing_uses_it() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    app.says(vod.id, 12.0, "The Eagle has landed");
    let (edit, _) = an_edit(&app, vod.id, 10.0, 20.0);
    remove(&app, vod.id);
    app.erasures_done();
    assert_eq!(listed(&app), Vec::<i64>::new());
    assert!(!app.db().is_gone(vod.id).unwrap(), "erased while the edit uses it");
    assert_eq!(transcript(&app, vod.id), ["The Eagle has landed"]);
    assert_eq!(pieces(&app, edit)[0]["hole"], false);
    app.invoke("delete_edit", json!({ "id": edit })).unwrap();
    let app = TestApp::on(app.quit());
    app.erasures_done();
    assert!(app.db().vod(vod.id).unwrap().is_none(), "kept once nothing used it");
}

/// A VOD just removed keeps its row as a gone source, so an undo in an edit
/// that puts back a piece of it finds a hole (vods.rs `Sweep`: "one
/// just removed keeps its row as a gone source till the next start
/// (`kept`), so an undo in an edit that puts back a piece of it finds it, a
/// hole").
#[test]
fn a_vod_just_removed_keeps_its_row_as_a_gone_source_so_undo_in_an_edit_finds_a_hole() {
    let app = TestApp::new();
    // A site's: a file's own file stays where it is, and plays.
    let vod = a_site_vod(&app);
    let (edit, piece) = an_edit(&app, vod.id, 10.0, 20.0);
    app.invoke("remove_piece", json!({ "id": piece })).unwrap();
    remove(&app, vod.id);
    app.erasures_done();
    assert!(app.db().is_gone(vod.id).unwrap(), "its row isn't a gone source");
    let undone = app.invoke("undo", json!({ "view": { "kind": "edit", "id": edit } })).unwrap();
    assert!(!undone.is_null(), "nothing to undo");
    let pieces = pieces(&app, edit);
    assert_eq!(pieces.len(), 1, "the piece isn't back");
    assert_eq!((&pieces[0]["vod_id"], &pieces[0]["hole"]), (&json!(vod.id), &json!(true)));
}

/// Removed with its video, a VOD keeps only the stretch an edit uses, as a
/// video of its own holding exactly that stretch, and the edit's piece plays
/// it; the rest is erased at once (vods.rs `delete_vod`: "With
/// `delete_video`, it's erased now: first each stretch other clips use is
/// realized"; CHANGELOG.md, 0.5.0: "Removed with its video, only the
/// stretches the edits use are kept, as videos of their own, and the rest is
/// erased at once").
#[test]
fn removing_with_its_video_keeps_only_the_stretches_edits_use_as_videos_of_their_own() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    // Past the first half minute: its footage is fetched from half a minute
    // before (core footage.rs `MARGIN`), so where the stretch is in it counts.
    let (edit, piece) = an_edit(&app, vod.id, 40.0, 50.0);
    assert_eq!(remove_with_video(&app, vod.id), Value::Null);
    let pieces = pieces(&app, edit);
    let kept = pieces[0]["vod_id"].as_i64().unwrap();
    assert_eq!((&pieces[0]["id"], &pieces[0]["hole"]), (&json!(piece), &json!(false)));
    assert_ne!(kept, vod.id, "the piece is still of the VOD removed");
    let video = video_of(&app, kept);
    assert!(cut_of(&video, &vod.info.url, 40.0), "kept from {:?}", video.cut_from);
    assert!(near(video.duration, 10.0), "kept {} s", video.duration);
    assert!(app.db().vod(vod.id).unwrap().is_none(), "the rest of it is still there");
}

/// A file the user added, removed the same way, stays where it is, as it was:
/// what goes is its transcript, all but the lines of the stretch an edit uses
/// (src/lib/removal.svelte.ts `DELETE_TRANSCRIPT`).
#[test]
fn a_file_the_user_added_stays_as_its_transcript_is_deleted() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    app.says(vod.id, 12.0, "The Eagle has landed");
    app.says(vod.id, 42.0, "That's one small step");
    let (edit, _) = an_edit(&app, vod.id, 40.0, 50.0);
    let file = PathBuf::from(vod.source_path.as_ref().unwrap());
    let before = std::fs::read(&file).unwrap();
    assert_eq!(remove_with_video(&app, vod.id), Value::Null);
    assert!(std::fs::read(&file).unwrap() == before, "the user's file isn't as it was");
    assert!(app.db().vod(vod.id).unwrap().is_none(), "its transcript is still there");
    let pieces = pieces(&app, edit);
    assert_eq!(pieces[0]["kept_from"], json!({ "vod_id": vod.id, "start": 40.0 }));
    assert_eq!(transcript(&app, pieces[0]["vod_id"].as_i64().unwrap()), ["That's one small step"]);
}

/// A power cut just after a VOD is removed with its video leaves the stretch
/// an edit uses whole: the VOD's files go only once it's on the disk (vods.rs
/// `realize`).
#[test]
fn a_stretch_kept_of_a_vod_removed_with_its_video_is_whole_after_a_power_cut() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let (edit, _) = an_edit(&app, vod.id, 40.0, 50.0);
    let cut = PowerCut::coming(&app.paths());
    assert_eq!(remove_with_video(&app, vod.id), Value::Null);
    let kept = pieces(&app, edit)[0]["vod_id"].as_i64().unwrap();
    let file = app.db().playable_path(kept).unwrap().expect("the stretch's video");
    let folder = app.kill();
    cut.reaches(Path::new(&file));
    cut.strikes();
    let next = TestApp::on(folder);
    assert_eq!(pieces(&next, edit)[0]["vod_id"], json!(kept));
    assert!(near(video_of(&next, kept).duration, 10.0), "the stretch isn't whole");
}

/// The stretch kept of a VOD of sound alone (a podcast) is sound alone, as
/// an M4A, though it came in a video's container (vods.rs `realize`; clips.rs
/// `sound_alone`: "as ffmpeg finds no picture in it").
#[test]
fn removing_a_vod_of_sound_alone_with_its_video_keeps_the_stretches_as_sound() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let mut details = yt_dlp::details("youtube", "noa29qsTc4g", &vod.info.url, "A talk", 60.0);
    details["vcodec"] = "none".into();
    app.yt_dlp.serves(details);
    let (edit, _) = an_edit(&app, vod.id, 40.0, 50.0);
    assert_eq!(remove_with_video(&app, vod.id), Value::Null);
    let kept = pieces(&app, edit)[0]["vod_id"].as_i64().unwrap();
    assert_ne!(kept, vod.id, "the piece is still of the VOD removed");
    assert!(app.db().playable_path(kept).unwrap().unwrap().ends_with(".m4a"));
    let sound = video_of(&app, kept);
    assert!(sound.video.is_none() && near(sound.duration, 10.0), "kept {sound:?}");
}

/// Removed with its video, a VOD two edits use the same moments of keeps
/// that stretch for each of them, one kept right after the other (vods.rs
/// `delete_vod`: "With `delete_video`, it's erased now: first each stretch
/// other clips use is realized").
#[test]
fn removing_with_its_video_keeps_a_stretch_two_edits_use_for_each() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let (one, _) = an_edit(&app, vod.id, 40.0, 45.0);
    let (two, _) = an_edit(&app, vod.id, 40.0, 45.0);
    assert_eq!(remove_with_video(&app, vod.id), Value::Null);
    let (one, two) = (&pieces(&app, one)[0], &pieces(&app, two)[0]);
    assert_eq!((&one["hole"], &two["hole"]), (&json!(false), &json!(false)));
    assert_ne!(one["vod_id"], two["vod_id"], "both pieces moved to one kept stretch");
    assert!(app.db().vod(vod.id).unwrap().is_none(), "the rest of it is still there");
}

/// As each stretch an edit uses is kept of a VOD being removed with its
/// video, the page hears of the edit, the VOD's others still to be kept: the
/// piece's times are the kept stretch's from then on, and trimmed by the
/// VOD's it would keep other moments (vods.rs `realize`: "which the page is
/// told at once").
#[test]
fn the_page_hears_as_each_stretch_an_edit_uses_is_kept() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let edit = app.edit_of(&[(vod.id, 10.0, 20.0), (vod.id, 40.0, 50.0)]);
    assert_eq!(remove_with_video(&app, vod.id), Value::Null);
    let of = |stretches: &[Value]| -> Vec<i64> { stretches.iter().map(|s| s["vod_id"].as_i64().unwrap()).collect() };
    let kept = of(&pieces(&app, edit));
    let told: Vec<Vec<i64>> = app.heard("edit").iter().map(|e| of(e["ranges"].as_array().unwrap())).collect();
    assert!(told.contains(&vec![kept[0], vod.id]), "not at the first: {told:?}");
    assert!(told.contains(&kept), "not at the last: {told:?}");
}

/// A stretch kept from a VOD removed with its video is made in the format
/// chosen in Settings › Encoding when ffmpeg can't make H.264 (CHANGELOG.md,
/// 0.7.3 Fixes: "Removing a VOD works without H.264. The stretch an edit
/// uses is now kept in your chosen format."; clips.rs
/// `encoding_to_keep`: "only an ffmpeg without that makes it in the codec
/// Settings › Encoding names").
#[test]
fn a_stretch_kept_from_a_removed_vod_is_made_in_the_chosen_format() {
    let app = TestApp::new();
    app.ffmpeg.lacks("libx264");
    let mut settings = vodscribe_core::settings::Settings::load(&app.paths().settings());
    settings.clip_codec = Some(ClipCodec::H265);
    settings.normalized().save(&app.paths().settings()).unwrap();
    let vod = a_site_vod(&app);
    let (edit, _) = an_edit(&app, vod.id, 40.0, 50.0);
    assert_eq!(remove_with_video(&app, vod.id), Value::Null);
    let kept = pieces(&app, edit)[0]["vod_id"].as_i64().unwrap();
    assert_eq!(video_of(&app, kept).video.map(|v| v.codec), Some("hevc".into()));
}

/// A stretch that can't be kept (the site refuses it) removes nothing, and
/// the answer says why (vods.rs `delete_vod`: "if one can't be
/// (offline, a full disk), nothing is removed and the answer is why";
/// CHANGELOG.md, 0.5.0: "if those stretches can't be kept (offline, say), it
/// asks whether to try again").
#[test]
fn a_stretch_that_cannot_be_kept_removes_nothing_and_says_why() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    app.says(vod.id, 12.0, "The Eagle has landed");
    let (edit, piece) = an_edit(&app, vod.id, 10.0, 20.0);
    app.yt_dlp.refuses(&vod.info.url);
    let why = remove_with_video(&app, vod.id);
    assert!(why.as_str().is_some_and(|why| !why.is_empty()), "no reason given: {why}");
    assert_eq!(listed(&app), [vod.id]);
    assert_eq!(app.heard("vod-removed"), Vec::<Value>::new());
    let pieces = pieces(&app, edit);
    assert_eq!((&pieces[0]["id"], &pieces[0]["vod_id"]), (&json!(piece), &json!(vod.id)));
    assert_eq!(transcript(&app, vod.id), ["The Eagle has landed"]);
}

/// With no ffmpeg, a VOD no edit uses is removed with its video all the same:
/// there's nothing of it to keep (vods.rs `realize_all`: "looked for once there's
/// something to keep"); one an edit uses stays, and the answer says why.
#[test]
fn without_ffmpeg_a_vod_nothing_uses_is_removed_with_its_video() {
    let app = TestApp::new();
    let unused = a_site_vod(&app);
    let used = app.add_video_file("Day 3.mp4", 60.0);
    an_edit(&app, used.id, 10.0, 20.0);
    std::fs::remove_file(app.ffmpeg.path()).unwrap();
    assert_eq!(remove_with_video(&app, unused.id), Value::Null);
    assert_eq!(remove_with_video(&app, used.id), json!(worker::NO_FFMPEG));
    assert_eq!(listed(&app), [used.id]);
}

/// A VOD whose video was downloading as it was to be removed with it, and
/// that stays as what an edit uses couldn't be kept, has that download
/// still, at the height it was asked at (vods.rs `delete_vod`: "nothing is
/// removed, a download of its video begins again").
#[test]
fn a_stretch_that_cannot_be_kept_has_its_vods_video_downloading_again() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    an_edit(&app, vod.id, 40.0, 50.0);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    app.invoke("keep_video", json!({ "id": vod.id, "height": 480 })).unwrap();
    begun.reached();
    // What an edit uses is fetched, but can't be cut; what's downloaded
    // from then on is held.
    app.yt_dlp.holds(&Gate::opened());
    let (cutting, again) = (Gate::new(), Gate::new());
    app.ffmpeg.holds_at(0.2, &cutting);
    app.ffmpeg.fails_at(0.5, "No space left on device");
    let removing = removing_with_video(&app, vod.id);
    cutting.reached();
    app.yt_dlp.holds(&again);
    cutting.open();
    let why = removing.join().unwrap().unwrap().expect("why it couldn't be kept");
    assert!(why.contains("No space left on device"), "the reason given: {why}");
    assert_eq!(app.db().wanted_videos().unwrap(), [(vod.id, 480)], "its download is gone");
    again.open();
    eventually("its video kept", || app.db().vod(vod.id).unwrap().unwrap().media);
}

/// Removed with its video, a VOD whose footage is on the disk waits for no
/// other VOD's download, which can take hours: what an edit uses is kept
/// from it at once (footage.rs `ensure_as`: "On the disk already, it waits
/// for no download"). The other's, from a site without its own player, comes
/// as footage does, one at a time, and is held once begun.
#[test]
fn removing_with_its_video_waits_for_no_other_vods_download() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let (edit, _) = an_edit(&app, vod.id, 40.0, 50.0);
    keep_video(&app, vod.id);
    let other = app.add_site_vod("rumble", "r1", "Day 2", 60.0);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    app.invoke("keep_video", json!({ "id": other.id })).unwrap();
    begun.reached();
    let removing = removing_with_video(&app, vod.id);
    checked_then(|| eventually("the VOD removed", || removing.is_finished()), || begun.open());
    assert_eq!(removing.join().unwrap(), Ok(None));
    assert_eq!(pieces(&app, edit)[0]["hole"], json!(false));
}

/// Removed with its video as that downloads, a VOD's download ends first,
/// and what an edit uses is fetched alone, not once all of it is in (vods.rs
/// `delete_vod`: "Before what's used of it is kept, which waits for the
/// download under way").
#[test]
fn removing_with_its_video_ends_its_own_download_first() {
    let app = TestApp::new();
    let vod = app.add_site_vod("rumble", "r1", "A talk", 60.0);
    let (edit, _) = an_edit(&app, vod.id, 40.0, 50.0);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    app.invoke("keep_video", json!({ "id": vod.id })).unwrap();
    begun.reached();
    // What's fetched after it isn't held.
    app.yt_dlp.holds(&Gate::opened());
    let removing = removing_with_video(&app, vod.id);
    checked_then(|| eventually("the VOD removed", || removing.is_finished()), || begun.open());
    assert_eq!(removing.join().unwrap(), Ok(None));
    assert_eq!(pieces(&app, edit)[0]["hole"], json!(false));
}

/// Removed with its video anyway, without keeping what an edit uses, a VOD
/// leaves holes where the edit's pieces of it were (vods.rs
/// `delete_vod`: "With `anyway` too, it's erased without that: the pieces
/// other clips have of it are holes"; CHANGELOG.md, 0.5.0: "or delete it
/// anyway, leaving gaps in the edits").
#[test]
fn removed_anyway_the_pieces_other_clips_have_of_it_are_holes() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let (edit, _) = an_edit(&app, vod.id, 10.0, 20.0);
    let answer = app.invoke("delete_vod", json!({ "id": vod.id, "deleteVideo": true, "anyway": true })).unwrap();
    assert_eq!(answer, Value::Null);
    let pieces = pieces(&app, edit);
    assert_eq!((&pieces[0]["vod_id"], &pieces[0]["hole"]), (&json!(vod.id), &json!(true)));
}

/// Delete fetched video, pressed as a stretch only a clip of an edit's clip
/// bar uses is kept from a VOD being removed with its video, leaves the
/// footage it's made from (vods.rs `realize_all`: "Its footage stays till
/// every stretch is made, though no edit uses it (a clip's)").
#[test]
fn delete_fetched_video_leaves_the_footage_a_stretch_is_being_kept_from() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let (edit, piece) = an_edit(&app, vod.id, 40.0, 50.0);
    let made = app.invoke("add_edit_clip", json!({ "editId": edit, "from": 0.0, "to": 10.0 })).unwrap();
    app.made(made["id"].as_i64().unwrap());
    // The clip alone uses the VOD now, its own file made.
    app.db().remove_piece(piece).unwrap();
    let halfway = Gate::new();
    app.ffmpeg.holds_at(0.5, &halfway);
    let removing = removing_with_video(&app, vod.id);
    halfway.reached();
    app.invoke("clear_footage", json!({})).unwrap();
    let left = vodscribe_core::footage::sections(&app.paths().vod_home(vod.id).footage(), vod.id).len();
    halfway.open();
    assert_eq!(removing.join().unwrap(), Ok(None));
    assert_eq!(left, 1, "the footage went as it was read");
}

/// A stretch being kept from a VOD removed with its video, whose piece is
/// changed meanwhile, is made again as it is now (vods.rs `realize`:
/// "Made from the clip at one revision and moved against it: if the clip
/// changed meanwhile, made again").
#[test]
fn a_stretch_kept_from_a_clip_changed_meanwhile_is_made_again() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let (edit, piece) = an_edit(&app, vod.id, 40.0, 50.0);
    let halfway = Gate::new();
    app.ffmpeg.holds_at(0.5, &halfway);
    let removing = removing_with_video(&app, vod.id);
    halfway.reached();
    // Moved, as long as it was: only its clip's revision tells it changed.
    app.invoke("trim_piece", json!({ "id": piece, "start": 41.0, "end": 51.0 })).unwrap();
    halfway.open();
    assert_eq!(removing.join().unwrap(), Ok(None));
    let kept = pieces(&app, edit)[0]["vod_id"].as_i64().unwrap();
    let video = video_of(&app, kept);
    assert!(cut_of(&video, &vod.info.url, 41.0), "kept as it was: {:?}", video.cut_from);
    assert!(near(video.duration, 10.0), "kept {} s", video.duration);
}

/// Deleting a VOD's kept video deletes its file and keeps its transcript
/// (vods.rs `delete_video`: "Deletes the video kept for VOD `id`,
/// keeping its transcript"; CHANGELOG.md, 0.3.0: "the crossed-out camera
/// in its row deletes the video and keeps the transcript").
#[test]
fn deleting_a_vods_video_keeps_its_transcript() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    app.says(vod.id, 12.0, "The Eagle has landed");
    keep_video(&app, vod.id);
    let file = app.db().playable_path(vod.id).unwrap().unwrap();
    app.invoke("delete_video", json!({ "id": vod.id })).unwrap();
    assert!(!Path::new(&file).exists(), "its video is still there");
    assert!(!app.db().vod(vod.id).unwrap().unwrap().media, "it says its video is kept");
    assert_eq!(transcript(&app, vod.id), ["The Eagle has landed"]);
}

/// Deleting a VOD's video keeps what an edit uses of it as footage, so the
/// edit plays and renders still though its site no longer has the VOD, and
/// the page hears of it (vods.rs `delete_video`: "What edits use of it is
/// kept first").
#[test]
fn deleting_a_vods_video_keeps_what_an_edit_uses_of_it() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    an_edit(&app, vod.id, 40.0, 50.0);
    keep_video(&app, vod.id);
    let file = app.db().playable_path(vod.id).unwrap().unwrap();
    app.yt_dlp.refuses(&vod.info.url);
    assert_eq!(app.invoke("delete_video", json!({ "id": vod.id })), Ok(json!({ "unkept": null, "stays": false })));
    assert!(!Path::new(&file).exists(), "its video is still there");
    let footage = crate::footage::find(app.handle(), &app.db(), vod.id, 40.0, 50.0).expect("what the edit uses");
    let media = Media::read(&footage.path).unwrap();
    // Half a minute before it (core footage.rs `MARGIN`), and to the VOD's end.
    assert!(near(footage.offset, 10.0) && near(media.duration, 50.0), "{footage:?}, {} s", media.duration);
    assert!(media.cut_from.is_some_and(|(_, at)| near(at, 10.0)), "not the stretch its name says");
    assert_eq!(app.heard("footage"), [json!({ "vod_id": vod.id, "error": null })]);
}

/// A VOD's video whose footage an edit uses can't be kept from (a full disk)
/// stays, and the answer says why; deleted anyway, it goes (vods.rs
/// `delete_video`: "if it can't be (a full disk), nothing is deleted and the
/// answer is why, for the page to ask what then").
#[test]
fn a_video_whose_used_footage_cant_be_kept_stays_unless_deleted_anyway() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    an_edit(&app, vod.id, 40.0, 50.0);
    keep_video(&app, vod.id);
    let file = app.db().playable_path(vod.id).unwrap().unwrap();
    app.ffmpeg.fails_at(0.5, "No space left on device");
    let why = app.invoke("delete_video", json!({ "id": vod.id })).unwrap();
    assert!(
        why["unkept"].as_str().is_some_and(|why| why.contains("No space left on device")),
        "the reason given: {why}"
    );
    assert!(Path::new(&file).is_file(), "its video is gone");
    assert!(app.db().vod(vod.id).unwrap().unwrap().media, "it says its video isn't kept");
    assert_eq!(
        app.invoke("delete_video", json!({ "id": vod.id, "anyway": true })),
        Ok(json!({ "unkept": null, "stays": false }))
    );
    assert!(!Path::new(&file).exists(), "its video is still there");
}

/// Deleting a VOD's video while its transcription waits in the queue takes
/// the transcription out, keeping the lines it wrote as Stop does, and
/// deletes the video (decided for 0.7.4: deleting a VOD's video while it's
/// transcribed cancels the transcription;
/// vods.rs `cancel_vod`: "Ends a VOD's requests, keeping the lines they
/// wrote").
#[test]
fn deleting_a_vods_video_while_its_transcription_waits_cancels_it_keeping_its_lines() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    keep_video(&app, vod.id);
    let file = app.db().playable_path(vod.id).unwrap().unwrap();
    let request = app.asked(vod.id, 0.0, None);
    // Its audio is the kept video: it's ready at once, and waits for the
    // transcriber, which no test installs.
    eventually("the request ready", || app.db().stretch(request).unwrap().unwrap().status == Status::Ready);
    // What its transcription wrote before it was paused and resumed: the
    // worker's first batch, through to 0:30.
    let line = Segment { start: 12.0, end: 14.0, text: "The Eagle has landed".into(), words: Vec::new() };
    app.db().replace_segments(vod.id, request, (0.0, Some(30.0)), &[line], 30.0).unwrap();
    assert_eq!(app.invoke("delete_video", json!({ "id": vod.id })), Ok(json!({ "unkept": null, "stays": false })));
    assert!(!Path::new(&file).exists(), "its video is still there");
    assert!(!app.db().vod(vod.id).unwrap().unwrap().media, "it says its video is kept");
    assert!(app.db().requests(vod.id).unwrap().is_empty(), "its transcription still waits");
    let stretches = app.db().stretches(vod.id).unwrap();
    assert_eq!(stretches.iter().map(|s| (s.start, s.end)).collect::<Vec<_>>(), [(0.0, Some(30.0))]);
    assert_eq!(transcript(&app, vod.id), ["The Eagle has landed"]);
}

/// Deleting a VOD's video while it's being transcribed stops the
/// transcription where it is and deletes the video, with nothing of it left
/// running (decided for 0.7.4: deleting a VOD's video while it's
/// transcribed cancels the transcription;
/// CHANGELOG.md, 0.4.0 Fixes: "Removing a VOD, or deleting its downloaded
/// video, didn't stop what was still using it."). The transcription reads
/// the kept video, and is held after its first minute.
#[test]
fn deleting_a_vods_video_while_it_is_transcribed_stops_the_transcription() {
    let app = transcribing();
    app.hears(&[(10.0, "The Eagle has landed."), (200.0, "Later on.")]);
    let vod = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0);
    keep_video(&app, vod.id);
    let file = app.db().playable_path(vod.id).unwrap().unwrap();
    let gate = Gate::new();
    app.worker().holds(&gate);
    app.asked(vod.id, 0.0, None);
    app.held(vod.id, &gate);
    assert_eq!(app.invoke("delete_video", json!({ "id": vod.id })), Ok(json!({ "unkept": null, "stays": false })));
    assert!(!Path::new(&file).exists(), "its video is still there");
    assert!(!app.db().vod(vod.id).unwrap().unwrap().media, "it says its video is kept");
    // The gate stays shut: the transcription was stopped, not let go on.
    assert!(app.db().requests(vod.id).unwrap().is_empty(), "its transcription is still there");
    assert!(!app.transcribing(vod.id), "its transcription is still running");
    assert_eq!(app.lines(vod.id), lines(&[(10.0, "The Eagle has landed.")]));
}

/// A removed VOD's chat download stops where it is (CHANGELOG.md, 0.3.0:
/// "YouTube chat shows how far it has got and appears as it downloads, and
/// removing the VOD stops it."; `vods.rs` `delete_vod`'s `chat.stop`).
/// The site is held once the chat's first line is in: the download, stopped,
/// leaves nothing while it's still held, and the chat queue goes on to the
/// next VOD's chat.
#[test]
fn a_removed_vods_chat_fetch_stops() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let lines = [10.0, 20.0, 30.0].iter().map(|&at| yt_dlp::chat_line(at, "@ada", "hi")).collect();
    app.yt_dlp.serves_chat(&vod.info.url, lines);
    let downloading = Gate::new();
    app.yt_dlp.holds_chat(&downloading);
    app.fetches_chats();
    downloading.reached();
    eventually("how far it has got shows", || !app.heard("chat-progress").is_empty());
    let part = PathBuf::from(format!("{}.live_chat.json.part", app.paths().temp_chat(vod.id).display()));
    assert!(part.exists(), "it's downloading");
    remove(&app, vod.id);
    eventually("its download stops, leaving nothing", || !part.exists());
    let next = app.add_site_vod("twitch", "1000000002", "A stream", 60.0);
    app.net.twitch_chat("1000000002", &[(5.0, "bo", "o7")]);
    app.invoke("retry_chat", json!({ "id": next.id })).unwrap();
    eventually("the next VOD's chat is fetched", || app.db().vod(next.id).unwrap().unwrap().chat == ChatStatus::Done);
}

/// A VOD an edit uses, removed with its video kept and added back by its
/// link before the removal is done, stays as added back: the page isn't told
/// it was removed, and what's asked of it since goes on (vods.rs
/// `delete_vod`: "Added back since it was taken out, its requests are the
/// VOD's listed now").
#[test]
fn a_vod_added_back_as_a_plain_remove_ends_stays_with_what_it_was_asked_since() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    an_edit(&app, vod.id, 10.0, 20.0);
    let gate = Gate::new();
    app.holds_removed(&gate);
    let removing = removing_plainly(&app, vod.id);
    gate.reached();
    app.invoke("add_vod", json!({ "url": vod.info.url })).unwrap();
    assert_eq!(listed(&app), [vod.id], "added back");
    // Its download held, so the request is there to look for.
    app.yt_dlp.holds(&Gate::new());
    let request = app.asked(vod.id, 0.0, None);
    let before = app.heard("vod").len();
    gate.open();
    assert_eq!(removing.recv_timeout(WAIT).unwrap(), Ok(None));
    assert_eq!(app.heard("vod-removed"), Vec::<Value>::new(), "the page drops its row");
    let since = app.heard("vod").split_off(before);
    let shown = since.iter().rfind(|v| v["id"] == json!(vod.id));
    assert_eq!(shown.map(|v| &v["listed"]), Some(&json!(true)), "the page isn't shown it again");
    assert!(app.requests(vod.id).iter().any(|r| r.id == request), "its new request was canceled");
}

/// A removed VOD's video isn't downloaded: asked for just as the VOD is
/// taken out of the list, its download is stopped with it, and asked for
/// after that, it's refused, though an edit keeps the VOD a source (vods.rs
/// `delete_vod`: "its download stops where it is"; videos.rs
/// `keep_video`: "a VOD taken out of the list is refused, or its removal
/// finds the download to stop").
#[test]
fn a_video_asked_for_as_its_vod_is_removed_is_not_downloaded() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    an_edit(&app, vod.id, 10.0, 20.0);
    app.yt_dlp.holds(&Gate::new());
    let gate = Gate::new();
    app.holds_removals(&gate);
    let removing = removing_plainly(&app, vod.id);
    gate.reached();
    app.invoke("keep_video", json!({ "id": vod.id })).unwrap();
    gate.open();
    assert_eq!(removing.recv_timeout(WAIT).unwrap(), Ok(None));
    eventually("its download stopped", || app.invoke("video_downloads", json!({})).unwrap() == json!([]));

    assert_eq!(app.invoke("keep_video", json!({ "id": vod.id })), Err(json!("That VOD is gone.")));
    assert_eq!(app.invoke("video_downloads", json!({})).unwrap(), json!([]));
}

/// A VOD an edit uses, removed and added back by its link before the
/// removal is done: its video, asked for since, downloads (videos.rs
/// `stop_unlisted`: "unless it's back in it: what was asked for since is the
/// listed VOD's").
#[test]
fn a_video_asked_for_once_its_vod_is_added_back_downloads_as_the_removal_ends() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    an_edit(&app, vod.id, 10.0, 20.0);
    let (gate, begun) = (Gate::new(), Gate::new());
    app.holds_removed(&gate);
    let removing = removing_plainly(&app, vod.id);
    gate.reached();
    app.invoke("add_vod", json!({ "url": vod.info.url })).unwrap();
    app.yt_dlp.holds(&begun);
    app.invoke("keep_video", json!({ "id": vod.id })).unwrap();
    begun.reached();
    gate.open();
    assert_eq!(removing.recv_timeout(WAIT).unwrap(), Ok(None));
    assert!(app.state().videos.wanted(vod.id), "its download was stopped");
    begun.open();
    eventually("its video kept", || app.db().vod(vod.id).unwrap().unwrap().media);
}

/// A VOD whose chat waits its turn behind another's, that other one, and the
/// gate its chat is held at once its first line is in.
fn waiting_for_its_chat(app: &TestApp) -> (Vod, Vod, Gate) {
    let first = app.add_site_vod("youtube", "aaaaaaaaaaa", "Another talk", 60.0);
    serves_its_chat(app, &first);
    let downloading = Gate::new();
    app.yt_dlp.holds_chat(&downloading);
    app.fetches_chats();
    downloading.reached();
    let vod = a_site_vod(app);
    serves_its_chat(app, &vod);
    app.state().chat.push(vod.id);
    (vod, first, downloading)
}

/// A VOD removed while its chat waited its turn that nothing uses doesn't
/// have it fetched: it's being erased, and the queue goes on to the next
/// (CHANGELOG.md, 0.3.0: "removing the VOD stops it"; chats.rs `shows_chat`:
/// "One removed while it waited its turn here that nothing uses … is being
/// erased").
#[test]
fn a_removed_vods_chat_still_waiting_is_not_fetched() {
    let app = TestApp::new();
    let (vod, first, downloading) = waiting_for_its_chat(&app);
    remove(&app, vod.id);
    app.erasures_done();
    let next = app.add_site_vod("twitch", "1000000002", "A stream", 60.0);
    app.net.twitch_chat("1000000002", &[(5.0, "bo", "o7")]);
    app.state().chat.push(next.id);
    downloading.open();
    eventually("the next VOD's chat is fetched", || app.db().vod(next.id).unwrap().unwrap().chat == ChatStatus::Done);
    assert!(has_its_chat(&app, first.id));
    let fetched = app.db().chat_count(vod.id).unwrap();
    assert_eq!(fetched, 0, "the removed VOD's chat was fetched");
}

/// A VOD removed, its video kept, that an edit uses still gets its chat,
/// which the edit shows: waiting its turn, on its way, or left for the next
/// start by a quit (vods.rs `delete_vod`: "what they show of it carries on
/// downloading: its footage, and its chat").
#[test]
fn a_removed_vod_an_edit_uses_still_gets_its_chat() {
    // Waiting its turn.
    let app = TestApp::new();
    let (vod, _, downloading) = waiting_for_its_chat(&app);
    an_edit(&app, vod.id, 10.0, 20.0);
    remove(&app, vod.id);
    downloading.open();
    eventually("its chat, waiting as it was removed", || has_its_chat(&app, vod.id));
    // On its way.
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    serves_its_chat(&app, &vod);
    an_edit(&app, vod.id, 10.0, 20.0);
    let downloading = Gate::new();
    app.yt_dlp.holds_chat(&downloading);
    app.fetches_chats();
    downloading.reached();
    remove(&app, vod.id);
    downloading.open();
    eventually("its chat, on its way as it was removed", || has_its_chat(&app, vod.id));
    // Left for the next start.
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    an_edit(&app, vod.id, 10.0, 20.0);
    remove(&app, vod.id);
    let app = TestApp::on(app.quit());
    serves_its_chat(&app, &vod);
    app.fetches_chats();
    eventually("its chat, after a restart", || has_its_chat(&app, vod.id));
}

/// A VOD from a site without a player of its own, whose video was deleted,
/// downloads it again when it's played: the play asks for it to be kept
/// (Player.svelte `startDownload`), and it is (vods.rs `delete_video`:
/// "elsewhere is downloaded again when played (`pipeline::keeps_video`)").
#[test]
fn a_vod_whose_video_was_deleted_downloads_it_again_when_played_where_its_site_has_no_player() {
    let app = TestApp::new();
    let vod = app.add_site_vod("rumble", "v1", "A talk", 60.0);
    keep_video(&app, vod.id);
    app.invoke("delete_video", json!({ "id": vod.id })).unwrap();
    assert!(!app.db().vod(vod.id).unwrap().unwrap().media);
    keep_video(&app, vod.id);
    assert!(near(video_of(&app, vod.id).duration, 60.0));
}

/// The same while its download, the video recorded, is still ending (the
/// page told it's over, the queue not yet done with it): played again, it
/// downloads again, a new download, not the one ending (videos.rs `record`:
/// "Recorded, the download is only ending: Play asked for again, once
/// Delete video has forgotten it, is a new download";
/// vods.rs `delete_video`: "elsewhere is downloaded again when played").
#[test]
fn a_vod_whose_video_was_deleted_as_its_download_ended_downloads_it_again_when_played() {
    let app = TestApp::new();
    let vod = app.add_site_vod("rumble", "v1", "A talk", 60.0);
    let gate = Gate::new();
    app.holds_video_ends(&gate);
    keep_video(&app, vod.id);
    gate.reached();
    app.invoke("delete_video", json!({ "id": vod.id })).unwrap();
    assert!(!app.db().vod(vod.id).unwrap().unwrap().media);
    app.invoke("keep_video", json!({ "id": vod.id })).unwrap();
    gate.open();
    eventually("its video kept again", || app.db().vod(vod.id).unwrap().is_some_and(|v| v.media));
    assert!(near(video_of(&app, vod.id).duration, 60.0));
}

/// A removed VOD's history goes with it: undo in its view finds nothing to
/// put back (vods.rs `delete_vod`'s `history.forget`; history.rs
/// `forget`: "Forgets `doc`'s history (it's deleted)"; history.rs, its module doc:
/// "deleting a VOD or an edit aren't undone"). Going back and forward is
/// the page's; this is what the app does for it.
#[test]
fn a_removed_vods_undo_history_goes_with_it() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    app.make_clip(vod.id, "0:10", "0:20");
    remove(&app, vod.id);
    let undone = app.invoke("undo", json!({ "view": { "kind": "vod", "id": vod.id } }));
    assert_eq!(undone, Ok(Value::Null));
}

/// A removed VOD nothing uses has its transcription canceled, the request
/// running and the one waiting, and is erased (decided for 0.7.4: a VOD
/// nothing uses has all its transcription canceled, then is erased).
#[test]
fn a_removed_vod_nothing_uses_has_its_transcription_canceled_then_is_erased() {
    let app = transcribing();
    app.hears(&[(10.0, "The Eagle has landed.")]);
    let vod = app.file("Ten minutes.mp4", 10.0);
    let gate = Gate::new();
    app.worker().holds(&gate);
    app.asked(vod, 0.0, Some(180.0));
    app.held(vod, &gate);
    app.waiting(vod, 200.0, 260.0);
    remove(&app, vod);
    app.erasures_done();
    assert!(app.db().is_gone(vod).unwrap(), "not erased");
    assert_eq!(app.db().stretches(vod).unwrap(), [], "its transcription is still there");
    assert_eq!(app.lines(vod), []);
}

/// Settings › Delete all videos deletes the video of a VOD whose
/// transcription waits too, canceling it first and keeping the lines it
/// wrote, as the row's Delete video does (decided for 0.7.4: Settings ›
/// Delete all videos cancels transcriptions too, as the row's Delete video
/// does).
#[test]
fn delete_all_videos_cancels_the_transcriptions_reading_them_keeping_their_lines() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    keep_video(&app, vod.id);
    let file = app.db().playable_path(vod.id).unwrap().unwrap();
    let request = app.asked(vod.id, 0.0, None);
    // Its audio is the kept video: it's ready at once, and waits for the
    // transcriber, which no test installs.
    eventually("the request ready", || app.db().stretch(request).unwrap().unwrap().status == Status::Ready);
    let line = Segment { start: 12.0, end: 14.0, text: "The Eagle has landed".into(), words: Vec::new() };
    app.db().replace_segments(vod.id, request, (0.0, Some(30.0)), &[line], 30.0).unwrap();
    assert_eq!(
        app.invoke("delete_all_videos", json!({})),
        Ok(json!({ "stopping": 0, "coming": 0, "unkept": 0, "given": 0 })),
        "a video kept"
    );
    assert!(!Path::new(&file).exists(), "its video is still there");
    assert!(!app.db().vod(vod.id).unwrap().unwrap().media, "it says its video is kept");
    assert!(app.db().requests(vod.id).unwrap().is_empty(), "its transcription still waits");
    let stretches = app.db().stretches(vod.id).unwrap();
    assert_eq!(stretches.iter().map(|s| (s.start, s.end)).collect::<Vec<_>>(), [(0.0, Some(30.0))]);
    assert_eq!(transcript(&app, vod.id), ["The Eagle has landed"]);
}

/// Removed when its requests can't be ended (the library refuses the
/// change), a VOD is still out of the list, the page hears it went, and
/// it's erased: its requests are left for the next start
/// (`end_unlisted_requests`) (vods.rs the `vod-removed` the page is
/// sent; vods.rs `delete_vod`: "if nothing does now, it's erased at
/// once").
#[test]
fn a_vod_whose_requests_cant_be_ended_is_still_removed_and_erased() {
    let app = TestApp::new();
    let vod = app.file("Ten minutes.mp4", 10.0);
    let request = app.asked(vod, 0.0, None);
    // Its audio is the file: it's ready at once, and waits for the
    // transcriber, which no test installs, with no stage holding it.
    app.ready(request);
    let line = Segment { start: 12.0, end: 14.0, text: "The Eagle has landed".into(), words: Vec::new() };
    app.db().replace_segments(vod, request, (0.0, Some(30.0)), &[line], 30.0).unwrap();
    // Ending it keeps it done as far as it reached: a change the library
    // now refuses. An erasure deletes rows, and isn't refused.
    let refuses = vodscribe_core::testkit::library::beside(&app.paths().db());
    refuses
        .execute_batch("CREATE TRIGGER refused BEFORE UPDATE ON stretches BEGIN SELECT RAISE(ABORT, 'refused'); END;")
        .unwrap();
    assert_eq!(app.invoke("delete_vod", json!({ "id": vod })), Ok(Value::Null));
    assert_eq!(listed(&app), Vec::<i64>::new());
    assert_eq!(app.heard("vod-removed"), [json!(vod)]);
    app.erasures_done();
    assert!(app.db().is_gone(vod).unwrap(), "not erased");
}

/// Remove takes the library before the queue as it ends a VOD's requests,
/// as an erasure does, so removing one VOD while another's erasure ends
/// can't wait for it for good: taking them the other way round, removing
/// one VOD deadlocked with another's erasure (worker.rs
/// `control`: "the library's lock before the queue's, everywhere").
#[test]
fn remove_takes_the_library_before_the_queue() {
    let app = TestApp::new();
    let vod = app.file("Ten minutes.mp4", 10.0);
    an_edit(&app, vod, 300.0, 360.0);
    app.ready(app.asked(vod, 0.0, Some(100.0)));
    let remove =
        move |app: AppHandle| tauri::async_runtime::block_on(delete_vod(app.clone(), app.state(), vod, None, None));
    let (first, removed) = took_the_library_first(&app, remove);
    assert_eq!(removed, Ok(None));
    assert!(first, "the queue taken before the library");
}

/// Delete video takes the library before the queue as it cancels the
/// transcription, as an erasure does (worker.rs `control`: "the
/// library's lock before the queue's, everywhere").
#[test]
fn delete_video_takes_the_library_before_the_queue() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    keep_video(&app, vod.id);
    let id = vod.id;
    let delete = move |app: AppHandle| tauri::async_runtime::block_on(delete_video(app.clone(), app.state(), id, None));
    let (first, deleted) = took_the_library_first(&app, delete);
    assert_eq!(deleted, Ok(VideoDeleted { unkept: None, stays: false }));
    assert!(first, "the queue taken before the library");
}

/// Settings › Delete all videos takes the library before the queue as it
/// cancels a transcription reading a video, as an erasure does (worker.rs
/// `control`: "the library's lock before the queue's, everywhere").
#[test]
fn delete_all_videos_takes_the_library_before_the_queue() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    keep_video(&app, vod.id);
    let request = app.asked(vod.id, 0.0, None);
    eventually("the request ready", || app.db().stretch(request).unwrap().unwrap().status == Status::Ready);
    let delete = |app: AppHandle| {
        let state = app.state::<AppState>();
        tauri::async_runtime::block_on(crate::videos::delete_all_videos(app.clone(), state))
    };
    let (first, deleted) = took_the_library_first(&app, delete);
    assert_eq!(deleted.map(|_| ()), Ok(()));
    assert!(first, "the queue taken before the library");
}

/// The rule for a removed VOD's transcription (decided for 0.7.4: Remove
/// ends a VOD's transcriptions).
const ENDS: &str = "a deleted source VOD should end a transcription that was started from that VOD";

/// Removing a VOD an edit uses ends its transcription, the request running
/// and the one waiting, though the edit plays what one asks for: each
/// keeps its lines so far, as Stop does (decided for 0.7.4: `ENDS`;
/// vods.rs `delete_vod`: "Its transcription, started
/// from it, ends, whatever uses it").
#[test]
fn removing_a_vod_an_edit_uses_ends_its_transcription_keeping_its_lines() {
    let app = transcribing();
    app.hears(&[(10.0, "The Eagle has landed."), (330.0, "Said in the edit."), (500.0, "Said after it.")]);
    let vod = app.file("Ten minutes.mp4", 10.0);
    an_edit(&app, vod, 300.0, 360.0);
    let gate = Gate::new();
    app.worker().holds(&gate);
    app.asked(vod, 0.0, Some(180.0));
    app.held(vod, &gate);
    app.waiting(vod, 300.0, 360.0);
    remove(&app, vod);
    app.settled(vod);
    assert_eq!(app.requests(vod), [], "{ENDS}");
    assert_eq!(app.lines(vod), lines(&[(10.0, "The Eagle has landed.")]));
    let [(start, end, done)] = app.stretches(vod).try_into().unwrap();
    assert_eq!((start, done), (0.0, Status::Done), "done as far as it reached");
    assert!(end.is_some_and(|end| end < 100.0), "done to {end:?}");
}

/// A VOD added back after it was removed while an edit used it shows what
/// its transcription had written, done, with nothing paused or waiting
/// (decided for 0.7.4: `ENDS`; core db.rs `add_vod`: "Taken out of the list but kept for other clips: listed
/// again").
#[test]
fn a_vod_added_back_shows_what_its_transcription_had_written_and_nothing_asked() {
    let app = transcribing();
    app.hears(&[(10.0, "The Eagle has landed."), (330.0, "Said in the edit.")]);
    let vod = app.file("Ten minutes.mp4", 10.0);
    an_edit(&app, vod, 300.0, 360.0);
    let gate = Gate::new();
    app.worker().holds(&gate);
    app.asked(vod, 0.0, None);
    app.held(vod, &gate);
    remove(&app, vod);
    app.settled(vod);
    let kept = app.stretches(vod);
    let file = app.db().vod(vod).unwrap().unwrap().source_path.unwrap();
    let added = app.invoke("add_files", json!({ "paths": [file] })).unwrap();
    assert_eq!(added["vods"][0]["id"], json!(vod), "not the VOD removed: {added}");
    assert_eq!(listed(&app), [vod]);
    let shown = app.db().vod(vod).unwrap().unwrap();
    assert_eq!((shown.status, shown.transcribed), (Status::None, vodscribe_core::stretches::Transcribed::Some));
    assert_eq!(app.stretches(vod), kept);
    assert!(kept.iter().all(|s| s.2 == Status::Done), "{kept:?}");
    assert_eq!(app.lines(vod), lines(&[(10.0, "The Eagle has landed.")]));
}

/// The requests an older build left on a VOD it took out of the list, one
/// paused part way and one waiting, are ended at the next start, the lines
/// so far kept (decided for 0.7.4: at start, the requests an older build
/// left on removed VODs are ended; vods.rs `end_unlisted_requests`).
#[test]
fn requests_an_older_build_left_on_a_removed_vod_are_ended_at_the_next_start() {
    let app = TestApp::new();
    let vod = app.file("Ten minutes.mp4", 10.0);
    an_edit(&app, vod, 300.0, 360.0);
    {
        // As an older build left it: out of the list, a request paused
        // after its first half minute and another waiting.
        let state = app.state();
        let (_held, _) = state.worker.hold_starts();
        let paused = app.asked(vod, 0.0, Some(120.0));
        let line = Segment { start: 12.0, end: 14.0, text: "The Eagle has landed".into(), words: Vec::new() };
        app.db().replace_segments(vod, paused, (0.0, Some(30.0)), &[line], 30.0).unwrap();
        app.db().set_stretch_status(paused, Status::Paused, 0.25, None).unwrap();
        app.asked(vod, 300.0, Some(360.0));
        app.db().remove_entry(vod).unwrap();
    }
    let app = TestApp::on(app.quit());
    assert_eq!(app.requests(vod), [], "left asked for");
    assert_eq!(app.stretches(vod), [(0.0, Some(30.0), Status::Done)]);
    assert_eq!(transcript(&app, vod), ["The Eagle has landed"]);
}

/// What the Remove dialog says of Remove and delete the video, when an edit
/// uses the VOD (decided for 0.7.4, with Remove ending all of a VOD's
/// transcriptions).
const KEEPS_ONLY: &str = "Remove and delete the video keeps only what the edit uses.";

/// Removed with its video anyway while it's being transcribed, a VOD an
/// edit uses is erased all the same: its transcription ends, and it's a
/// gone source, no lines or stretch done left of it, now and after a
/// restart (`KEEPS_ONLY`; vods.rs `delete_vod`: "With `anyway` too, it's
/// erased without that: the pieces other clips have of it are holes"). A
/// file on this computer is the user's and stays, so the edit's piece
/// plays from it (edits.rs `pieces`).
#[test]
fn removed_with_its_video_anyway_while_transcribed_a_vod_an_edit_uses_is_erased() {
    let app = transcribing();
    app.hears(&[(10.0, "The Eagle has landed.")]);
    let vod = app.file("Ten minutes.mp4", 10.0);
    an_edit(&app, vod, 300.0, 360.0);
    let gate = Gate::new();
    app.worker().holds(&gate);
    app.asked(vod, 0.0, Some(180.0));
    app.held(vod, &gate);
    let answer = app.invoke("delete_vod", json!({ "id": vod, "deleteVideo": true, "anyway": true })).unwrap();
    assert_eq!(answer, Value::Null);
    gate.open();
    app.erasures_done();
    let erased = |app: &TestApp, when: &str| {
        assert!(app.db().is_gone(vod).unwrap(), "{when}: kept as a source, its video with it ({KEEPS_ONLY})");
        assert_eq!(app.stretches(vod), [], "{when}: a stretch done with no lines");
        assert_eq!(app.lines(vod), [], "{when}");
    };
    erased(&app, "removed");
    let app = TestApp::on(app.quit());
    app.erasures_done();
    erased(&app, "after a restart");
}

/// Removed with its video anyway while its work is slow to stop (longer
/// than Remove waits for it, `WORK_STOPPING`), a site's VOD an edit uses is
/// erased once that work has stopped, the edit's piece of it a hole, the
/// erasure beside the encodes
/// (`KEEPS_ONLY`; vods.rs `Sweeper`: "Each is queued as it's removed").
#[test]
fn removed_with_its_video_anyway_a_vod_whose_work_is_slow_to_stop_is_erased_once_it_has() {
    let app = TestApp::new();
    let vod = a_site_vod(&app).id;
    let (edit, _) = an_edit(&app, vod, 10.0, 20.0);
    let (work, waits) = (Gate::new(), Gate::new());
    app.busy_till(vod, &work);
    app.holds_work_waits(&waits);
    let removing = removing_anyway(&app, vod);
    wait_runs_out(&app, &waits, &Gate::opened());
    assert_eq!(removing.recv().unwrap(), Ok(None));
    assert_eq!(listed(&app), Vec::<i64>::new());
    assert_ne!(app.state().sweeper.listed(), (None, vec![]), "its erasure done before its work stopped");
    work.open();
    app.erasures_done();
    assert!(app.db().is_gone(vod).unwrap(), "kept as a source, its video with it ({KEEPS_ONLY})");
    assert_eq!(pieces(&app, edit)[0]["hole"], json!(true), "the edit's piece still plays");
}

/// Removed with its video anyway, its work slow to stop, then added back by
/// its link before its erasure has begun (another erasure ahead of it), a
/// VOD is left as it is now: not gone, and what it's transcribed since is
/// kept (vods.rs `erase_unused`: "Added back meanwhile, it's left as it is").
#[test]
fn removed_with_its_video_anyway_and_added_back_before_its_erasure_a_vod_is_left_as_it_is() {
    let app = TestApp::new();
    let ahead = app.add_site_vod("twitch", "2901646294", "Another talk", 60.0);
    app.says(ahead.id, 12.0, "First");
    let gate = Gate::new();
    app.holds_erasures(&gate);
    remove(&app, ahead.id);
    gate.reached();
    let vod = a_site_vod(&app);
    app.says(vod.id, 12.0, "The Eagle has landed");
    an_edit(&app, vod.id, 10.0, 20.0);
    let (work, waits) = (Gate::new(), Gate::new());
    app.busy_till(vod.id, &work);
    app.holds_work_waits(&waits);
    let removing = removing_anyway(&app, vod.id);
    wait_runs_out(&app, &waits, &Gate::opened());
    assert_eq!(removing.recv().unwrap(), Ok(None));
    // What's erased as it's added back (`add_with`) isn't held.
    app.holds_erasures(&Gate::opened());
    app.invoke("add_vod", json!({ "url": vod.info.url })).unwrap();
    assert_eq!(listed(&app), [vod.id]);
    app.says(vod.id, 30.0, "Said since");
    gate.open();
    app.erasures_done();
    assert_eq!(listed(&app), [vod.id]);
    assert!(!app.db().is_gone(vod.id).unwrap(), "added back, then erased by the Remove before it");
    assert_eq!(transcript(&app, vod.id), ["Said since"]);
}

/// Removed with its video anyway, its work slower to stop than Remove and
/// then its erasure wait for it (`WORK_STOPPING` each), a VOD an edit uses
/// is erased at the next start, its files too (`KEEPS_ONLY`; vods.rs
/// `Sweeper::run`: "those removed with their videos whose erasure didn't
/// finish").
#[test]
fn removed_with_its_video_anyway_a_vod_whose_work_outlasts_both_waits_is_erased_at_the_next_start() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    an_edit(&app, vod.id, 10.0, 20.0);
    let paths = app.paths();
    let files = [paths.source_audio(vod.id, "m4a"), paths.source_video(vod.id, "mp4"), paths.source_info(vod.id)];
    for file in &files {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, b"made").unwrap();
    }
    app.db().set_media_path(vod.id, Some(&files[1].to_string_lossy())).unwrap();
    let (work, waits, erasure_waits) = (Gate::new(), Gate::new(), Gate::new());
    app.busy_till(vod.id, &work);
    app.holds_work_waits(&waits);
    let removing = removing_anyway(&app, vod.id);
    wait_runs_out(&app, &waits, &erasure_waits);
    assert_eq!(removing.recv().unwrap(), Ok(None));
    wait_runs_out(&app, &erasure_waits, &Gate::opened());
    app.erasures_done();
    let left = || files.iter().filter(|f| f.exists()).cloned().collect::<Vec<PathBuf>>();
    let app = TestApp::on(app.quit());
    app.erasures_done();
    assert!(app.db().is_gone(vod.id).unwrap());
    assert_eq!(left(), Vec::<PathBuf>::new(), "the video it was removed with stays");
}

/// Removed with its video anyway, its work slow to stop, and VODscribe quit
/// before its erasure has begun (another ahead of it), a VOD an edit uses
/// is erased at the next start (`KEEPS_ONLY`; vods.rs `delete_vod`: "it's
/// still erased if the app quits first").
#[test]
fn removed_with_its_video_anyway_then_quit_before_its_erasure_a_vod_is_erased_at_the_next_start() {
    let app = TestApp::new();
    let ahead = app.add_site_vod("twitch", "2901646294", "Another talk", 60.0);
    app.says(ahead.id, 12.0, "First");
    let gate = Gate::new();
    app.holds_erasures(&gate);
    remove(&app, ahead.id);
    gate.reached();
    let vod = a_site_vod(&app);
    app.says(vod.id, 12.0, "The Eagle has landed");
    an_edit(&app, vod.id, 10.0, 20.0);
    let (work, waits) = (Gate::new(), Gate::new());
    app.busy_till(vod.id, &work);
    app.holds_work_waits(&waits);
    let removing = removing_anyway(&app, vod.id);
    wait_runs_out(&app, &waits, &Gate::opened());
    assert_eq!(removing.recv().unwrap(), Ok(None));
    let app = TestApp::on(app.quit());
    app.erasures_done();
    assert!(app.db().is_gone(vod.id).unwrap(), "removed with its video, kept whole");
    assert_eq!(transcript(&app, vod.id), Vec::<String>::new());
}

/// A VOD removed with its video anyway while an edit used it, added back,
/// transcribed anew and then removed again keeping its video, while
/// transcribed, keeps its new transcript for the edit, as Remove does
/// (`a_vod_used_by_an_edit_is_kept_as_a_source_until_nothing_uses_it`;
/// worker.rs `forget_if_erased`: "the VOD not gone as it began").
#[test]
fn a_vod_added_back_after_its_video_was_deleted_keeps_its_new_transcript_when_removed_again() {
    let app = transcribing();
    app.hears(&[(10.0, "The Eagle has landed."), (200.0, "Later on.")]);
    let vod = app.file("Ten minutes.mp4", 10.0);
    an_edit(&app, vod, 300.0, 360.0);
    let answer = app.invoke("delete_vod", json!({ "id": vod, "deleteVideo": true, "anyway": true })).unwrap();
    assert_eq!(answer, Value::Null);
    app.erasures_done();
    assert!(app.db().is_gone(vod).unwrap());
    let info = app.db().vod(vod).unwrap().unwrap().info;
    app.db().add_vod(&info).unwrap();
    assert_eq!(listed(&app), [vod]);
    app.asked(vod, 0.0, Some(60.0));
    app.settled(vod);
    let before = app.lines(vod);
    assert!(!before.is_empty(), "transcribed anew");
    let gate = Gate::new();
    app.worker().holds(&gate);
    app.asked(vod, 180.0, Some(240.0));
    gate.reached();
    remove(&app, vod);
    gate.open();
    app.settled(vod);
    app.erasures_done();
    let after = app.lines(vod);
    assert!(after.starts_with(&before), "a plain Remove keeps the transcript of a VOD an edit uses");
}

/// Removed with its video anyway while an edit uses it, then added back by
/// its link, a VOD is one like any other again: not gone, so the edit's
/// piece of it plays again (its footage downloaded again as needed) and its
/// video can be kept, with nothing left of the transcript it was removed
/// with (as one nothing used is added anew: vods.rs `add_to_library`).
#[test]
fn a_vod_removed_with_its_video_and_added_back_is_a_vod_like_any_other_again() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    app.says(vod.id, 12.0, "The Eagle has landed");
    let (edit, _) = an_edit(&app, vod.id, 10.0, 20.0);
    let answer = app.invoke("delete_vod", json!({ "id": vod.id, "deleteVideo": true, "anyway": true })).unwrap();
    assert_eq!(answer, Value::Null);
    app.erasures_done();
    app.invoke("add_vod", json!({ "url": vod.info.url })).unwrap();
    assert_eq!(listed(&app), [vod.id]);
    assert_eq!(pieces(&app, edit)[0]["hole"], json!(false), "added back, the edit's piece of it a hole still");
    assert!(!app.db().is_gone(vod.id).unwrap(), "added back, still gone");
    assert_eq!(transcript(&app, vod.id), Vec::<String>::new());
    keep_video(&app, vod.id);
}

/// The site serves VOD `vod`'s chat replay: three messages.
fn serves_its_chat(app: &TestApp, vod: &Vod) {
    let lines = [10.0, 20.0, 30.0].iter().map(|&at| yt_dlp::chat_line(at, "@ada", "hi")).collect();
    app.yt_dlp.serves_chat(&vod.info.url, lines);
}

/// Whether VOD `id`'s chat is fetched: all three messages of it.
fn has_its_chat(app: &TestApp, id: i64) -> bool {
    app.db().vod(id).unwrap().is_some_and(|v| v.chat == ChatStatus::Done) && app.db().chat(id).unwrap().len() == 3
}

/// Remove on VOD `id`'s row with its video deleted anyway, whatever edits
/// use of it, waited out.
fn remove_with_video_anyway(app: &TestApp, id: i64) {
    let answer = app.invoke("delete_vod", json!({ "id": id, "deleteVideo": true, "anyway": true })).unwrap();
    assert_eq!(answer, Value::Null);
    app.erasures_done();
}

/// Removed with its video anyway while an edit uses it, then added back by
/// its link, a VOD has its chat fetched again, as one added anew does
/// (`a_vod_removed_with_its_video_and_added_back_is_a_vod_like_any_other_again`;
/// vods.rs `add_vod`).
#[test]
fn a_vod_removed_with_its_video_and_added_back_has_its_chat_fetched_again() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    serves_its_chat(&app, &vod);
    app.fetches_chats();
    eventually("its chat fetched", || has_its_chat(&app, vod.id));
    an_edit(&app, vod.id, 10.0, 20.0);
    remove_with_video_anyway(&app, vod.id);
    app.invoke("add_vod", json!({ "url": vod.info.url })).unwrap();
    eventually("its chat fetched again", || has_its_chat(&app, vod.id));
}

/// Removed with its video while an edit uses it, then added back before its
/// chat and transcript are erased, a VOD has them erased a part at a time,
/// the library free in between, before it's in the list again (vods.rs
/// `add_with`: "a busy chat would hold the library for seconds, longer than a
/// transcription's writes wait").
#[test]
fn a_vod_added_back_before_its_erasure_is_erased_a_part_at_a_time() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    app.says(vod.id, 12.0, "Said before");
    an_edit(&app, vod.id, 10.0, 20.0);
    // As its removal leaves it till its erasure begins.
    app.db().remove_entry(vod.id).unwrap();
    app.db().set_gone(vod.id).unwrap();
    let between = Gate::new();
    app.holds_erasures(&between);
    let (handle, link) = (app.handle().clone(), vod.info.url.clone());
    let adding = std::thread::spawn(move || tauri::async_runtime::block_on(add_vod(handle, link, None)));
    between.reached();
    assert_eq!(app.db().erase_left(vod.id).unwrap(), 0, "its line isn't erased");
    assert_eq!(listed(&app), Vec::<i64>::new(), "in the list with what it had still going");
    between.open();
    let added = adding.join().unwrap().unwrap();
    assert!(added.created);
    assert_eq!((added.vod.id, listed(&app)), (vod.id, vec![vod.id]));
    assert_eq!(transcript(&app, vod.id), Vec::<String>::new());
}

/// Removed with its video anyway while an edit uses it, a request of its
/// chat's fetch still out, then added back by its link before that's
/// answered, a VOD has all of its chat, from Twitch and from Kick: the fetch
/// stopped leaves nothing of how far it had got, which the next would carry
/// on from, without what was erased (core db.rs `LibraryChat`: "added back
/// since, the VOD awaits a chat again, but another fetch's").
#[test]
fn a_vod_added_back_while_its_stopped_chat_fetch_ends_has_all_its_chat() {
    const LENGTH: u32 = 700;
    let begun = 1_760_000_000.0;
    for site in ["twitch", "kick"] {
        let app = TestApp::new();
        let page = Gate::new();
        // First dropped: the app's end waits for the fetch held there.
        let _opened = OpenedAtEnd(page.clone());
        // Each page before the one held is in: enough to be saved.
        let holds = |held: usize| {
            let page = page.clone();
            move |n: usize| {
                if n == held {
                    page.wait();
                }
                false
            }
        };
        let vod = if site == "twitch" {
            let said = (0..LENGTH).map(|n| sites::twitch_comment(f64::from(n), "ada", "hi")).collect();
            app.net.twitch_comments("9500003", &TwitchChat::of(said).failing(holds(6)));
            app.add_site_vod(site, "9500003", "A stream", f64::from(LENGTH))
        } else {
            let id = "01a0e9a8-a9e0-797e-9646-000009500003";
            let said = (0..LENGTH).map(|n| sites::kick_message(begun + f64::from(n), "ada", "hi")).collect();
            let kick = KickVod::new(id, 9_500_003, f64::from(LENGTH)).started(begun).chat(said);
            app.net.kick_vod(&kick.failing(holds(21)));
            app.add_site_vod(site, id, "A stream", f64::from(LENGTH))
        };
        an_edit(&app, vod.id, 10.0, 20.0);
        app.fetches_chats();
        page.reached();
        eventually("what came before saved", || app.db().chat_count(vod.id).unwrap() > 0);
        remove_with_video_anyway(&app, vod.id);
        app.invoke("add_vod", json!({ "url": vod.info.url })).unwrap();
        assert_eq!(listed(&app), [vod.id], "{site}");
        page.open();
        eventually("its chat fetched again", || app.db().vod(vod.id).unwrap().unwrap().chat == ChatStatus::Done);
        let times: Vec<f64> = app.db().chat(vod.id).unwrap().iter().map(|m| m.time.round()).collect();
        assert_eq!(times, (0..LENGTH).map(f64::from).collect::<Vec<_>>(), "{site}: not all of its chat");
    }
}

/// Opens its gate as it's dropped, though its test failed.
struct OpenedAtEnd(Gate);

impl Drop for OpenedAtEnd {
    fn drop(&mut self) {
        self.0.open();
    }
}

/// Removed with its video anyway while an edit uses it, then added back by
/// its link, a VOD has its picture again, fetched from its site as when it
/// was added (`a_vod_removed_with_its_video_and_added_back_is_a_vod_like_any_other_again`;
/// thumbnails.rs `cache_thumbnail`), not the name of the one its erasure
/// deleted (vods.rs `erase_source`: "Erases VOD `id`'s files, footage and
/// pictures").
#[test]
fn a_vod_removed_with_its_video_and_added_back_has_its_picture_again() {
    let app = TestApp::new();
    app.net.public("pictures.example");
    app.net.serves("https://pictures.example/talk.png", b"\x89PNG\r\n\x1a\n".to_vec());
    let link = "https://www.youtube.com/watch?v=noa29qsTc4g";
    let mut details = yt_dlp::details("youtube", "noa29qsTc4g", link, "A talk", 60.0);
    details["thumbnail"] = "https://pictures.example/talk.png".into();
    app.yt_dlp.serves(details);
    let id = app.invoke("add_vod", json!({ "url": link })).unwrap()["vod"]["id"].as_i64().unwrap();
    app.threads_done();
    let picture = |app: &TestApp| app.db().vod(id).unwrap().unwrap().thumb.filter(|name| !name.is_empty());
    let first = picture(&app).expect("its picture fetched");
    an_edit(&app, id, 10.0, 20.0);
    remove_with_video_anyway(&app, id);
    assert!(app.invoke("thumbnail", json!({ "name": first })).is_err(), "its picture kept by its erasure");
    app.invoke("add_vod", json!({ "url": link })).unwrap();
    app.threads_done();
    let name = picture(&app).expect("no picture named");
    assert!(app.invoke("thumbnail", json!({ "name": name })).is_ok(), "the picture named is gone");
}

/// Removed with its video anyway while an edit uses it, then added back by
/// its link, a VOD is offered its VODscription again once the file host is
/// found to have one, as one added anew is
/// (`a_vod_removed_with_its_video_and_added_back_is_a_vod_like_any_other_again`;
/// vods.rs `add_vod`, `look_up_added`).
#[test]
fn a_vod_removed_with_its_video_and_added_back_is_offered_its_vodscription_again() {
    let app = TestApp::new();
    // The file host is asked about one VOD at a time in the whole process,
    // by its id (annotations.rs `ASKING`): this test's is numbered apart.
    for i in 0..4 {
        app.add_video_file(&format!("Before {i}.mp4"), 60.0);
    }
    let link = "https://www.youtube.com/watch?v=readded0001";
    app.yt_dlp.serves(yt_dlp::details("youtube", "readded0001", link, "A stream", 600.0));
    app.net.replies("https://dl.vodscribe.com/annotations/youtube/readded0001.json", |asked| {
        (asked.method == "HEAD").then(|| vodscribe_core::testkit::Reply::status(200).with_header("ETag", "\"v1\""))
    });
    let id = app.invoke("add_vod", json!({ "url": link })).unwrap()["vod"]["id"].as_i64().unwrap();
    app.threads_done();
    assert_eq!(app.heard("annotations-found"), [json!(id)]);
    an_edit(&app, id, 10.0, 20.0);
    remove_with_video_anyway(&app, id);
    app.invoke("add_vod", json!({ "url": link })).unwrap();
    app.threads_done();
    assert_eq!(app.heard("annotations-found"), [json!(id), json!(id)], "not offered again once added back");
}

/// The link of a VOD just removed, added again, waits for what's left of the
/// VOD to be cleared away: canceled meanwhile, its site already asked, it
/// isn't added (vods.rs `add_to_library`: "unless `cancel` is set by the time
/// what was left of it is cleared away"; CHANGELOG.md, 0.3.0: "Links and files
/// being added show in the library right away, with a spinner, and ✕ cancels
/// one.").
#[test]
fn an_add_canceled_while_the_vod_removed_before_is_cleared_away_is_not_added() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    app.says(vod.id, 12.0, "The Eagle has landed");
    let between = Gate::new();
    app.holds_erasures(&between);
    remove(&app, vod.id);
    between.reached();
    let (handle, link) = (app.handle().clone(), vod.info.url.clone());
    let adding = std::thread::spawn(move || tauri::async_runtime::block_on(add_vod(handle, link, Some(3))));
    eventually("the add asks the erasure to end", || !app.state().sweeper.erases(vod.id));
    app.invoke("cancel_add", json!({ "ticket": 3 })).unwrap();
    between.open();
    assert_eq!(adding.join().unwrap().err().as_deref(), Some("canceled"));
    assert_eq!(listed(&app), Vec::<i64>::new());
}

/// A VOD an older version added back after it was removed with its video
/// while an edit used it is listed and still gone, as 0.7.3 left it (its
/// `add_vod` listed it again, leaving it gone): from the next start it's a
/// VOD like any other, the edit's piece of it playing again and its chat
/// fetched again (lib.rs `tidy_at_start`; core sources.rs
/// `clear_listed_gone`).
#[test]
fn a_vod_an_older_version_added_back_still_gone_plays_in_edits_from_the_next_start() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    serves_its_chat(&app, &vod);
    app.fetches_chats();
    eventually("its chat fetched", || has_its_chat(&app, vod.id));
    let (edit, _) = an_edit(&app, vod.id, 10.0, 20.0);
    // What 0.7.3's erasure left of it, listed again.
    app.db().clear_chat(vod.id).unwrap();
    app.db().set_gone(vod.id).unwrap();
    assert_eq!(pieces(&app, edit)[0]["hole"], json!(true));
    let app = TestApp::on(app.quit());
    serves_its_chat(&app, &vod);
    app.fetches_chats();
    assert_eq!(listed(&app), [vod.id]);
    assert_eq!(pieces(&app, edit)[0]["hole"], json!(false), "a gap in the edit still");
    eventually("its chat fetched again", || has_its_chat(&app, vod.id));
}

/// Removed with its video anyway, its work slow to stop, then added back
/// while its erasure waits for that work, a VOD's new transcription isn't
/// paused by the erasure: it's left as it is (vods.rs `erase_unused`:
/// "Added back meanwhile, work begun on it since isn't paused").
#[test]
fn a_vod_added_back_while_its_erasure_waits_is_transcribed_unpaused() {
    let app = transcribing();
    app.hears(&[(10.0, "The Eagle has landed.")]);
    let vod = app.file("Ten minutes.mp4", 10.0);
    an_edit(&app, vod, 300.0, 360.0);
    let file = app.db().vod(vod).unwrap().unwrap().source_path.unwrap();
    let (work, waits, erasure_waits) = (Gate::new(), Gate::new(), Gate::new());
    app.busy_till(vod, &work);
    app.holds_work_waits(&waits);
    let removing = removing_anyway(&app, vod);
    wait_runs_out(&app, &waits, &erasure_waits);
    assert_eq!(removing.recv().unwrap(), Ok(None));
    // Its chat and transcript erased: the erasure waits for the work.
    erasure_waits.reached();
    app.invoke("add_files", json!({ "paths": [file] })).unwrap();
    assert_eq!(listed(&app), [vod]);
    let gate = Gate::new();
    app.worker().holds(&gate);
    app.asked(vod, 0.0, Some(180.0));
    app.held(vod, &gate);
    // The erasure looks again, and ends.
    erasure_waits.open();
    app.erasures_done();
    let statuses: Vec<Status> = app.requests(vod).iter().map(|s| s.status).collect();
    assert_eq!(statuses, [Status::Transcribing], "paused by the erasure of the VOD before it was added back");
    gate.open();
    app.settled(vod);
    app.erasures_done();
    assert!(!app.db().is_gone(vod).unwrap());
    assert_eq!(app.lines(vod), lines(&[(10.0, "The Eagle has landed.")]));
}

/// A VOD whose video is kept is removed with it anyway while an edit uses it
/// (its work slow to stop), and `brought_back` before its erasure has begun:
/// after a restart it's in the list, not gone, with no video behind that it
/// doesn't know of.
fn keeps_no_unknown_video(brought_back: impl FnOnce(&TestApp, &Vod)) {
    let app = TestApp::new();
    let ahead = app.add_site_vod("twitch", "2901646294", "Another talk", 60.0);
    app.says(ahead.id, 12.0, "First");
    let vod = a_site_vod(&app);
    an_edit(&app, vod.id, 10.0, 20.0);
    keep_video(&app, vod.id);
    let video = PathBuf::from(app.db().playable_path(vod.id).unwrap().unwrap());
    let gate = Gate::new();
    app.holds_erasures(&gate);
    remove(&app, ahead.id);
    gate.reached();
    let (work, waits) = (Gate::new(), Gate::new());
    app.busy_till(vod.id, &work);
    app.holds_work_waits(&waits);
    let removing = removing_anyway(&app, vod.id);
    wait_runs_out(&app, &waits, &Gate::opened());
    assert_eq!(removing.recv().unwrap(), Ok(None));
    brought_back(&app, &vod);
    gate.open();
    app.erasures_done();
    let app = TestApp::on(app.quit());
    app.erasures_done();
    let row = app.db().vod(vod.id).unwrap().unwrap();
    assert!(row.listed && !app.db().is_gone(vod.id).unwrap());
    assert!(row.media || !video.exists(), "its video file stays, the VOD not knowing it");
}

/// A site VOD whose video is kept, removed with its video anyway (its work
/// slow to stop) and added back before its erasure has begun, leaves no
/// video behind that it doesn't know of, now or after a restart: what its
/// erasure would have deleted goes as it's added back (vods.rs
/// `add_to_library`).
#[test]
fn a_vod_added_back_before_its_erasure_keeps_no_video_it_does_not_know_of() {
    keeps_no_unknown_video(|app, vod| {
        app.invoke("add_vod", json!({ "url": vod.info.url })).unwrap();
    });
}

/// As `a_vod_added_back_before_its_erasure_keeps_no_video_it_does_not_know_of`,
/// brought back by an import (vods.rs `add_with`).
#[test]
fn a_vod_brought_back_by_an_import_before_its_erasure_keeps_no_video_it_does_not_know_of() {
    keeps_no_unknown_video(|app, vod| {
        let dir = vodscribe_core::testkit::TempDir::new("removing-import");
        let file = dir.join("talk.json");
        let source = json!({ "platform": "youtube", "id": vod.info.platform_id, "title": "A talk", "duration": 60.0 });
        let vodscription = json!({
            "format": "vodscribe-annotations", "version": 1, "source": source, "transcript": { "segments": [] },
            "chapters": [], "highlights": [], "cast": [], "activity": []
        });
        std::fs::write(&file, vodscription.to_string()).unwrap();
        app.invoke("import_annotations_file", json!({ "path": file })).unwrap();
    });
}

/// Removed with its video anyway while an edit uses it, its work slower to
/// stop than Remove waits for it, and added back by its link while Remove
/// waits, a VOD is one like any other again, now and after a restart:
/// listed, not gone, the edit's piece of it playing (vods.rs
/// `add_with`: "One removed with its video while clips use it has its
/// files deleted first, and is listed again, not gone"; vods.rs
/// `erase_unused`: "Added back meanwhile, it's left as it is").
#[test]
fn a_vod_added_back_while_remove_waits_for_work_that_outlasts_the_wait_is_a_vod_like_any_other() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    app.says(vod.id, 12.0, "The Eagle has landed");
    let (edit, _) = an_edit(&app, vod.id, 10.0, 20.0);
    let (work, waits) = (Gate::new(), Gate::new());
    app.busy_till(vod.id, &work);
    app.holds_work_waits(&waits);
    let removing = removing_anyway(&app, vod.id);
    waits.reached();
    app.invoke("add_vod", json!({ "url": vod.info.url })).unwrap();
    assert_eq!(listed(&app), [vod.id]);
    wait_runs_out(&app, &waits, &Gate::opened());
    assert_eq!(removing.recv().unwrap(), Ok(None));
    work.open();
    app.erasures_done();
    let like_any_other = |app: &TestApp, when: &str| {
        assert_eq!(listed(app), [vod.id], "{when}");
        assert!(!app.db().is_gone(vod.id).unwrap(), "{when}: listed, and gone for good");
        assert_eq!(pieces(app, edit)[0]["hole"], json!(false), "{when}: the edit's piece of it a hole");
    };
    like_any_other(&app, "added back");
    let app = TestApp::on(app.quit());
    app.erasures_done();
    like_any_other(&app, "after a restart");
}

/// Removed with its video anyway while an edit uses it, and added back by
/// its link while Remove waits for its work, which then stops in time, a VOD
/// is left as it is by the Remove: not gone, and what it's transcribed
/// since is kept (vods.rs `add_with`: "is listed again, not gone, new
/// to the library as one added anew is"; vods.rs `erase_unused`: "Added back
/// meanwhile, it's left as it is").
#[test]
fn a_vod_added_back_while_remove_waits_for_work_that_stops_in_time_is_left_as_it_is() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    app.says(vod.id, 12.0, "The Eagle has landed");
    let (edit, _) = an_edit(&app, vod.id, 10.0, 20.0);
    let (work, waits) = (Gate::new(), Gate::new());
    app.busy_till(vod.id, &work);
    app.holds_work_waits(&waits);
    let removing = removing_anyway(&app, vod.id);
    waits.reached();
    app.invoke("add_vod", json!({ "url": vod.info.url })).unwrap();
    assert_eq!(listed(&app), [vod.id]);
    app.says(vod.id, 30.0, "Said since");
    work.open();
    waits.open();
    assert_eq!(removing.recv().unwrap(), Ok(None));
    app.erasures_done();
    assert_eq!(listed(&app), [vod.id]);
    assert!(!app.db().is_gone(vod.id).unwrap(), "added back, then erased by the Remove before it");
    assert_eq!(pieces(&app, edit)[0]["hole"], json!(false));
    assert_eq!(transcript(&app, vod.id), ["Said since"]);
}

/// Removed with its video anyway while an edit uses it, and VODscribe quit
/// while Remove waits for its work, a VOD is erased at the next start, its
/// files too (`KEEPS_ONLY`; vods.rs `delete_vod`: "so it's still erased if
/// the app quits first"; vods.rs `Sweeper::run`: "those removed with their
/// videos whose erasure didn't finish").
#[test]
fn quit_while_remove_waits_for_its_work_a_vod_removed_with_its_video_is_erased_at_the_next_start() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    app.says(vod.id, 12.0, "The Eagle has landed");
    an_edit(&app, vod.id, 10.0, 20.0);
    let paths = app.paths();
    let files = [paths.source_audio(vod.id, "m4a"), paths.source_video(vod.id, "mp4"), paths.source_info(vod.id)];
    for file in &files {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, b"made").unwrap();
    }
    app.db().set_media_path(vod.id, Some(&files[1].to_string_lossy())).unwrap();
    let (work, waits) = (Gate::new(), Gate::new());
    app.busy_till(vod.id, &work);
    app.holds_work_waits(&waits);
    let _removing = removing_anyway(&app, vod.id);
    waits.reached();
    // Its work outlasts the wait, the app quitting meanwhile.
    app.clock().advance(WORK_STOPPING + Duration::from_millis(1));
    let app = TestApp::on(app.quit());
    app.erasures_done();
    assert!(app.db().is_gone(vod.id).unwrap(), "removed with its video, kept whole");
    assert_eq!(transcript(&app, vod.id), Vec::<String>::new());
    let left: Vec<PathBuf> = files.iter().filter(|f| f.exists()).cloned().collect();
    assert_eq!(left, Vec::<PathBuf>::new(), "the video it was removed with stays");
}

/// Removed with its video anyway while an edit uses it, and added back by
/// its link while Remove waits for its work, a VOD stays in the page's list:
/// the page doesn't hear it was removed, and hears it as it is now, listed,
/// whether its work outlasts Remove's wait or stops in time (vods.rs
/// `delete_vod`: "Added back meanwhile, it's left as it is"; App.svelte, the
/// `vodRemoved` it's told drops the row).
#[test]
fn a_vod_added_back_while_remove_waits_for_its_work_stays_in_the_pages_list() {
    for outlasts in [true, false] {
        let app = TestApp::new();
        let vod = a_site_vod(&app);
        an_edit(&app, vod.id, 10.0, 20.0);
        let (work, waits) = (Gate::new(), Gate::new());
        app.busy_till(vod.id, &work);
        app.holds_work_waits(&waits);
        let removing = removing_anyway(&app, vod.id);
        waits.reached();
        app.invoke("add_vod", json!({ "url": vod.info.url })).unwrap();
        let before = app.heard("vod").len();
        if outlasts {
            wait_runs_out(&app, &waits, &Gate::opened());
        } else {
            work.open();
            waits.open();
        }
        assert_eq!(removing.recv().unwrap(), Ok(None));
        let case = if outlasts { "its work outlasting the wait" } else { "its work stopping in time" };
        assert_eq!(app.heard("vod-removed"), Vec::<Value>::new(), "{case}: the page drops its row");
        let since = app.heard("vod").split_off(before);
        let shown = since.iter().rfind(|v| v["id"] == json!(vod.id));
        assert_eq!(shown.map(|v| &v["listed"]), Some(&json!(true)), "{case}: the page isn't shown it again");
    }
}

/// Removing a VOD ends the transcription started from it and not one started
/// from an edit that uses it, running as it's removed or waiting (decided
/// for 0.8: a transcription belongs to the entry it was started from; vods.rs
/// `delete_vod`: "One started from an edit that uses it goes on").
#[test]
fn removing_a_vod_leaves_the_transcription_started_from_an_edit() {
    let app = transcribing();
    app.hears(&[(10.0, "The Eagle has landed."), (330.0, "Said in the edit.")]);
    let vod = app.file("Ten minutes.mp4", 10.0);
    let edit = app.edit_of(&[(vod, 0.0, 180.0), (vod, 300.0, 360.0)]);
    let gate = Gate::new();
    app.worker().holds(&gate);
    app.invoke("transcribe_edit", json!({ "id": edit })).unwrap();
    app.held(vod, &gate);
    let vods = app.asked(vod, 400.0, Some(460.0));
    remove(&app, vod);
    eventually(ENDS, || app.requests(vod).iter().all(|s| s.id != vods));
    gate.open();
    app.settled(vod);
    assert_eq!(app.lines(vod), lines(&[(10.0, "The Eagle has landed."), (330.0, "Said in the edit.")]));
    let done = [(0.0, Some(180.0), Status::Done), (300.0, Some(360.0), Status::Done)];
    assert_eq!(app.stretches(vod), done);
}

/// Removed with its video, a VOD's stretch an edit uses is kept with the
/// transcription the edit asked for of it, which goes on (vods.rs
/// `delete_vod`: "what an edit asked of a stretch realized, it has asked of
/// that").
#[test]
fn removing_a_vod_with_its_video_carries_the_edits_transcription_to_the_stretch_kept() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let (edit, _) = an_edit(&app, vod.id, 20.0, 30.0);
    // No test installs the transcriber: the request waits.
    app.invoke("transcribe_edit", json!({ "id": edit })).unwrap();
    assert_eq!(remove_with_video(&app, vod.id), Value::Null);
    let kept = pieces(&app, edit)[0]["vod_id"].as_i64().unwrap();
    assert_ne!(kept, vod.id);
    let asked: Vec<_> = app.requests(kept).iter().map(|s| (s.start, s.end, s.asked_by)).collect();
    assert_eq!(asked, [(0.0, Some(10.0), Some(edit))]);
    app.erasures_done();
    assert_eq!(app.requests(vod.id), []);
}

/// When only some of the stretches edits use can be kept, the VOD stays, and
/// what an edit asked of one that was is transcribed there without waiting
/// for other work (vods.rs `delete_vod`: "For what edits asked of the
/// stretches realized, though one failed").
#[test]
fn a_kept_stretchs_transcription_starts_though_another_couldnt_be_kept() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let edit = app.edit_of(&[(vod.id, 5.0, 10.0), (vod.id, 45.0, 55.0)]);
    // The first piece's, waiting for the transcriber, which no test installs.
    app.invoke("transcribe_edit", json!({ "id": edit, "vodId": vod.id, "start": 5.0, "end": 10.0 })).unwrap();
    let [asked] = app.requests(vod.id).try_into().unwrap();
    app.ready(asked.id);
    let first = Gate::new();
    app.yt_dlp.holds(&first);
    let removing = removing_with_video(&app, vod.id);
    first.reached();
    // The first piece's footage comes, the second's doesn't.
    app.yt_dlp.refuses(&vod.info.url);
    first.open();
    assert!(removing.join().unwrap().unwrap().is_some(), "no reason given");
    let kept = pieces(&app, edit)[0]["vod_id"].as_i64().unwrap();
    assert_ne!(kept, vod.id, "the first wasn't kept");
    assert_eq!(pieces(&app, edit)[1]["vod_id"], json!(vod.id));
    let [carried] = app.requests(kept).try_into().unwrap();
    app.ready(carried.id);
}

/// A removed VOD's video, downloaded partway to transcribe all of it, goes
/// though a transcription started from an edit still waits (worker.rs
/// `cancel`: "The partly downloaded video goes with the last request for all
/// of the VOD, though one for a stretch (an edit's) is left").
#[test]
fn a_removed_vods_partial_video_goes_though_an_edits_transcription_waits() {
    let app = TestApp::new();
    let vod = app.add_site_vod("rumble", "r", "Day 3", 60.0);
    let edit = app.edit_of(&[(vod.id, 10.0, 20.0)]);
    let halfway = Gate::new();
    app.yt_dlp.holds_at(0.5, &halfway);
    {
        // The edit's asked first, then the VOD's, ahead of it.
        let state = app.state();
        let (_held, _) = state.worker.hold_starts();
        app.invoke("transcribe_edit", json!({ "id": edit })).unwrap();
        let whole = app.asked(vod.id, 0.0, None);
        app.db().keep_place_first(Queue::Transcribe, whole);
    }
    halfway.reached();
    let part = pipeline::partial_download(&app.paths(), &app.vod(vod.id)).expect("half of it written");
    assert!(part.starts_with(app.paths().vod_home(vod.id).media()), "not its video: {}", part.display());
    remove(&app, vod.id);
    eventually("its part file gone", || !part.exists());
    let left: Vec<_> = app.requests(vod.id).iter().map(|s| s.asked_by).collect();
    assert_eq!(left, [Some(edit)]);
}

/// A transcription started from an edit of a removed VOD waits again after a
/// quit, the edit's still; one whose edit is gone is ended (vods.rs
/// `end_unlisted_requests`: "the requests left whose entry is gone ... are
/// ended").
#[test]
fn an_edits_transcription_of_a_removed_vod_carries_on_after_a_quit() {
    let app = TestApp::new();
    let vod = app.file("Ten minutes.mp4", 10.0);
    let edit = app.edit_of(&[(vod, 300.0, 360.0)]);
    let deleted = app.edit_of(&[(vod, 100.0, 160.0)]);
    for id in [edit, deleted] {
        app.invoke("transcribe_edit", json!({ "id": id })).unwrap();
    }
    remove(&app, vod);
    // As a quit between the edit's deletion and its requests' leaves it.
    app.db().delete_edit(deleted).unwrap();
    let app = TestApp::on(app.quit());
    let left: Vec<_> = app.requests(vod).iter().map(|s| (s.start, s.end, s.asked_by)).collect();
    assert_eq!(left, [(300.0, Some(360.0), Some(edit))]);
}
