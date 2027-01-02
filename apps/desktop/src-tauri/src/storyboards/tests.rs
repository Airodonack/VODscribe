//! The storyboards' specs (storyboards.rs): a video deleted while its
//! storyboard is made, the start's sweep beside the queue, the files'
//! names, and an edit's moments found in its pieces' footage.

use super::*;

use serde_json::{Value, json};
use vodscribe_core::db::Db;
use vodscribe_core::testkit::{Gate, Media, WAIT, eventually, media};

use crate::testkit::TestApp;

/// "Delete video" just after the video was kept, its storyboard being
/// made: the batch reading the file (ffmpeg holding it open) ends before
/// the file is deleted, so it is, rather than left behind untracked.
#[test]
fn a_video_deleted_while_its_storyboard_is_made_is_deleted() {
    use std::sync::atomic::AtomicU64;
    use std::sync::{Arc, mpsc};
    static N: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "vodscribe-sb-delete-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let paths = vodscribe_core::Paths::new(&root);
    paths.ensure().unwrap();
    let db = Db::open_in(&paths).unwrap();
    let id = vodscribe_core::testkit::library::add_site_vod(&db, "youtube", "x", "t", 60.0).id;
    let kept = paths.source_video(id, "mp4");
    std::fs::create_dir_all(kept.parent().unwrap()).unwrap();
    std::fs::write(&kept, b"video").unwrap();
    db.set_media_path(id, Some(&kept.to_string_lossy())).unwrap();
    let db = crate::library::Library::new(db);
    let videos = crate::videos::Videos::new();

    // The storyboard's job: a batch reads the file till it's stopped,
    // and says whether the file was deleted under it meanwhile.
    let storyboards = Arc::new(Storyboards::new());
    let (reading, is_reading) = mpsc::channel();
    let (ended, has_ended) = mpsc::channel();
    let file = kept.clone();
    storyboards
        .jobs
        .run("storyboards-test", move |_, stop| {
            let held = crate::open_as_ffmpeg(&file);
            reading.send(()).unwrap();
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(10));
            }
            let deleted_under_it = !file.exists();
            drop(held);
            ended.send(deleted_under_it).unwrap();
        })
        .unwrap();
    storyboards.push(id);
    is_reading.recv_timeout(WAIT).unwrap();

    let remove = |paths: &vodscribe_core::Paths, id| crate::vods::remove_kept(&storyboards, &db, paths, id);
    crate::vods::delete_kept_video(&db, &videos, &paths, id, &Default::default(), remove).unwrap();
    // Then `forget_gone`, as delete_video does.
    storyboards.stop(id);
    let deleted_under_it = has_ended.recv_timeout(WAIT).unwrap();
    let left = kept.exists();
    let _ = std::fs::remove_dir_all(&root);
    assert!(!deleted_under_it, "deleted while its storyboard's ffmpeg read it");
    assert!(!left, "left behind, its record gone");
    assert_eq!(db.lock().unwrap().media_path(id).unwrap(), None);
}

/// VOD `vod`'s storyboard of its own file, once the storyboards' queue has
/// made it (on the fake ffmpeg, which decodes a storyboard's keyframes): the
/// VOD opened, as the page tells the app (`set_view`), its storyboards are
/// made next.
fn made_board(app: &TestApp, vod: &vodscribe_core::db::Vod) -> PathBuf {
    app.invoke("set_view", serde_json::json!({ "view": { "kind": "vod", "id": vod.id } })).unwrap();
    let source = PathBuf::from(vod.source_path.clone().unwrap());
    let board = app.paths().source_storyboard(vod.id, &source);
    eventually(&format!("VOD {}'s storyboard made", vod.id), || made(&board, &source));
    board
}

/// A VOD added while the startup sweep runs keeps its storyboard
/// (storyboards.rs `sweep`: "deletes from `dirs` the storyboards of VODs and
/// files no longer here"; this VOD is here). The sweep is held once it has
/// read the library, before it goes through the storyboards.
#[test]
fn a_vod_added_during_the_startup_sweep_keeps_its_storyboard() {
    let app = TestApp::new();
    let first = app.add_video_file("Day 1.mp4", 60.0);
    let control = made_board(&app, &first);
    let folder = app.quit();
    let read = Gate::new();
    folder.holds_sweeps(&read);
    let app = TestApp::on(folder);
    read.reached();
    // Added, and its storyboard made, after the sweep read the library: the
    // sweep goes by the VOD its name says and what the library has now.
    let added = app.add_video_file("Day 2.mp4", 60.0);
    let board = made_board(&app, &added);
    read.open();
    app.state().storyboards.swept();

    assert!(control.exists(), "the storyboard of a VOD in the library when the sweep began was deleted");
    assert!(board.exists(), "the storyboard of VOD {}, added during the sweep, was deleted", added.id);
}

/// A storyboard's header being written aside (`.sb-new`, then renamed)
/// while the startup sweep runs is left to be written: the sweep runs
/// beside the storyboards' queue. One a quit or crash left is gone at
/// the next start.
#[test]
fn a_storyboard_begun_during_the_startup_sweep_is_left_to_be_made() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 1.mp4", 60.0);
    // Made, so the sweep asks the queue for nothing of it.
    let aside = made_board(&app, &vod).with_extension("sb-new");
    let folder = app.quit();
    let read = Gate::new();
    folder.holds_sweeps(&read);
    let app = TestApp::on(folder);
    read.reached();
    // As the queue begins a header, beside the sweep: what it holds isn't read.
    std::fs::create_dir_all(aside.parent().unwrap()).unwrap();
    std::fs::write(&aside, b"half a header").unwrap();
    read.open();
    app.state().storyboards.swept();
    assert!(aside.exists(), "a header being written was deleted under the queue");

    let app = TestApp::on(app.quit());
    assert!(!aside.exists(), "a header a quit left was kept");
    drop(app);
}

#[test]
fn a_files_storyboard_is_named_by_its_vod_and_path() {
    let paths = vodscribe_core::Paths::new("/data");
    let file = |p: &str| paths.source_storyboard(7, Path::new(p));
    let a = file("/videos/a.mp4");
    assert_eq!(a, file("/videos/a.mp4"), "the same each time");
    assert_ne!(a, file("/videos/b.mp4"));
    let name = a.file_name().unwrap().to_str().unwrap();
    assert_eq!(vod_of(name), Some(7));
    // FNV-1a's own check value: the name mustn't change between versions.
    assert_eq!(paths.source_storyboard(7, Path::new("a")), paths.shared().storyboards().join("7-af63dc4c8601ec8c.sb"));
    assert_eq!(vod_of("7-1.peaks"), None);
    assert_eq!(vod_of("2024-game.sb"), None, "a file of another program's");
}

fn piece(id: i64, vod_id: i64, start: f64, end: f64) -> vodscribe_core::edits::EditPiece {
    vodscribe_core::edits::EditPiece {
        id,
        edit_id: 1,
        vod_id,
        start,
        end,
        title: String::new(),
        vod_title: String::new(),
        kept_from: None,
        hole: false,
        group: None,
    }
}

#[test]
fn an_edits_moment_is_found_in_its_pieces_footage() {
    use vodscribe_core::footage::Source;
    // A clip of 1-3 s of VOD 7 (its own file), then 10-12 s of VOD 8
    // (a section from 9 s), then 0-2 s of VOD 9 (downloading, read
    // through the media server), then 5-6 s of VOD 10 (none here).
    let pieces = [piece(1, 7, 1.0, 3.0), piece(2, 8, 10.0, 12.0), piece(3, 9, 0.0, 2.0), piece(4, 10, 5.0, 6.0)];
    let timeline = Timeline::of(&pieces, |vod, a, b| match vod {
        7 => vec![(a, b, Source { path: "/v/7.mp4".into(), offset: 0.0, section: None })],
        8 => vec![(a, b, Source { path: "/f/8-9000-20000.mkv".into(), offset: 9.0, section: Some("s".into()) })],
        9 => vec![(a, b, Source { path: "http://127.0.0.1:5/footage/9".into(), offset: 0.0, section: None })],
        _ => vec![],
    });
    let vods: HashMap<i64, i64> = pieces.iter().map(|p| (p.id, p.vod_id)).collect();
    let own = locate(&timeline, &vods, 0.5).unwrap();
    assert_eq!((own.vod_id, own.path.as_path(), own.file_time), (7, Path::new("/v/7.mp4"), 1.5));
    // Its storyboard's frame at 1 s of the file shows at 0 s of the edit.
    assert_eq!(1.0 + own.offset, 0.0);
    let section = locate(&timeline, &vods, 2.5).unwrap();
    assert_eq!((section.vod_id, section.file_time), (8, 1.5), "VOD 10.5 s, 1.5 s into the section");
    assert_eq!(1.0 + section.offset, 2.0, "the section's 1 s (VOD 10 s) is the edit's 2 s");
    assert_eq!(locate(&timeline, &vods, 4.5), None, "downloading: none");
    assert_eq!(locate(&timeline, &vods, 6.5), None, "not here: none");
}

/// The storyboard of `source`, one of VOD `vod`'s files, once it's made.
fn board_of(app: &TestApp, vod: i64, source: &Path) -> PathBuf {
    let board = app.paths().source_storyboard(vod, source);
    eventually(&format!("the storyboard of {} made", source.display()), || made(&board, source));
    board
}

/// What `storyboard_frame` gives for `doc` at `time`: the time it shows at
/// and the picture's time in its file (a fake picture says it), or None for
/// nothing.
fn shown(app: &TestApp, doc: Value, time: f64, within: f64) -> Option<(f64, f64)> {
    let bytes = app.invoke_bytes("storyboard_frame", json!({ "doc": doc, "time": time, "within": within })).unwrap();
    if bytes.is_empty() {
        return None;
    }
    let at = f64::from_le_bytes(bytes[..8].try_into().unwrap());
    Some((at, media::storyboard_time(&bytes[8..]).expect("a storyboard's picture")))
}

/// How many slots the player crate's storyboard makes in a batch.
const FIRST_BATCH: usize = 8;

fn vod_doc(id: i64) -> Value {
    json!({ "kind": "vod", "id": id })
}

/// The timeline's picture at a time is the keyframe at or before it that
/// the storyboard holds: in a file with a keyframe each second and a slot each
/// two, 7.4 s shows 6 s (0.6.0: "The timeline
/// shows a picture of each moment"; storyboards.rs `storyboard_frame`: "the
/// keyframe at or before it"), told with the time it shows at.
#[test]
fn the_timelines_picture_is_the_keyframe_at_or_before_the_pointer() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 1.mp4", 60.0);
    made_board(&app, &vod);
    assert_eq!(shown(&app, vod_doc(vod.id), 7.4, 0.0), Some((6.0, 6.0)));
    assert_eq!(shown(&app, vod_doc(vod.id), 0.2, 0.0), Some((0.0, 0.0)));
    assert_eq!(shown(&app, vod_doc(vod.id), 59.9, 0.0), Some((58.0, 58.0)), "the last slot");
}

/// A VOD with no storyboard yet shows nothing, and the storyboard is asked
/// for first, so the picture comes (storyboards.rs `frame_at`: "A storyboard
/// missing or unfinished is asked for first"; 0.6.0: "The pictures are made
/// in the background").
#[test]
fn a_vod_without_its_storyboard_shows_nothing_and_has_it_made() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 1.mp4", 60.0);
    let source = PathBuf::from(vod.source_path.clone().unwrap());
    assert_eq!(shown(&app, vod_doc(vod.id), 7.4, 0.0), None);
    board_of(&app, vod.id, &source);
    assert_eq!(shown(&app, vod_doc(vod.id), 7.4, 0.0), Some((6.0, 6.0)));
}

/// Footage with no file here (a site's video not downloaded) shows nothing
/// (storyboards.rs `find`: "if that's a file here (not footage downloading,
/// read through the media server)").
#[test]
fn a_vod_with_no_file_here_shows_no_picture() {
    let app = TestApp::new();
    let vod = app.add_site_vod("youtube", "x", "Their stream", 60.0);
    assert_eq!(shown(&app, vod_doc(vod.id), 7.4, 0.0), None);
}

/// A file changed since its storyboard was made has it made again, and shows
/// nothing meanwhile rather than the old file's pictures (storyboards.rs
/// `frame_at`: "Of the file as it was: made again").
#[test]
fn a_file_changed_since_has_its_storyboard_made_again() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 1.mp4", 60.0);
    let source = PathBuf::from(vod.source_path.clone().unwrap());
    let board = made_board(&app, &vod);
    assert_eq!(Storyboard::open(&board).unwrap().layout.slots, 30);
    // Replaced by a longer video (a different size, whatever the clock's grain).
    Media::video(100.0).write(&source);
    assert_eq!(shown(&app, vod_doc(vod.id), 7.4, 0.0), None, "the old file's picture isn't shown");
    eventually("made again", || made(&board, &source));
    assert_eq!(Storyboard::open(&board).unwrap().layout.slots, 50);
    assert_eq!(shown(&app, vod_doc(vod.id), 80.2, 0.0), Some((80.0, 80.0)));
}

/// An edit's timeline shows each piece's footage at the edit's own time: a
/// piece of 10 to 20 s of a VOD shows the frame there at 0 to 10 s (0.6.0:
/// "Pointing at the timeline of a video on this computer (a file, a kept
/// video, an edit's pieces) … shows a small … picture of that moment";
/// storyboards.rs `storyboard_frame`: "in its own time").
#[test]
fn an_edits_timeline_shows_its_pieces_footage_at_the_edits_time() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 1.mp4", 60.0);
    made_board(&app, &vod);
    let other = app.add_video_file("Day 2.mp4", 60.0);
    made_board(&app, &other);
    let edit = app.edit_of(&[(vod.id, 10.0, 20.0), (other.id, 30.0, 35.0)]);
    let doc = json!({ "kind": "edit", "id": edit });
    assert_eq!(shown(&app, doc.clone(), 2.5, 0.0), Some((2.0, 12.0)), "the first piece, 12 s in");
    assert_eq!(shown(&app, doc.clone(), 12.5, 0.0), Some((12.0, 32.0)), "the second piece, 32 s in");
}

/// A section downloaded for an edit's piece has a storyboard of its own, as a
/// file added has, and the VOD's moments in it show (e2e edit-footage-thumbnail:
/// "the section has its own storyboard, as a file added has, and hovering the
/// piece shows its frames"; storyboards.rs, module doc: "a fetched section").
#[test]
fn a_footage_section_has_its_own_storyboard_and_shows_its_vods_moments() {
    let app = TestApp::new();
    let vod = app.add_site_vod("youtube", "x", "Their stream", 120.0);
    let section = app.paths().source_footage(vod.id, &vodscribe_core::footage::section_stem(vod.id, 9.0, 39.0));
    Media { container: "matroska".into(), ..Media::video(30.0) }.write(&section);
    app.invoke("set_view", json!({ "view": vod_doc(vod.id) })).unwrap();
    board_of(&app, vod.id, &section);
    // 25.5 s of the VOD is 16.5 s into the section (it has its picture from 10 s in): the slot at 16 s, the VOD's 25 s.
    assert_eq!(shown(&app, vod_doc(vod.id), 25.5, 0.0), Some((25.0, 16.0)));
}

/// A section that comes in while the VOD's other storyboards are made, and is
/// pointed at then, has its own made after them, with no need to point again
/// (storyboards.rs `Storyboards::push`: "Asked for while its job runs,
/// they're gone through again after it").
#[test]
fn a_storyboard_asked_for_while_the_vods_others_are_made_is_made_after_them() {
    let app = TestApp::new();
    let vod = app.add_site_vod("youtube", "x", "Their stream", 120.0);
    let section = |from: f64, to: f64| {
        let name = vodscribe_core::footage::section_stem(vod.id, from, to);
        let path = app.paths().source_footage(vod.id, &name);
        Media { container: "matroska".into(), ..Media::video(to - from) }.write(&path);
        path
    };
    let first = section(9.0, 39.0);
    let reading = Gate::new();
    app.ffmpeg.holds_details(&reading);
    app.invoke("set_view", json!({ "view": vod_doc(vod.id) })).unwrap();
    reading.reached();
    let second = section(60.0, 90.0);
    assert_eq!(shown(&app, vod_doc(vod.id), 75.0, 0.0), None, "made already");
    reading.open();
    board_of(&app, vod.id, &first);
    board_of(&app, vod.id, &second);
}

/// A clip's file has a storyboard of its own too (storyboards.rs, module
/// doc: "of the footage on this computer: a file added, a video kept, a
/// fetched section, a clip's file").
#[test]
fn a_clips_file_has_its_own_storyboard() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 1.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    app.invoke("set_view", json!({ "view": vod_doc(vod.id) })).unwrap();
    let file = PathBuf::from(clip.file_path.clone().unwrap());
    let board = board_of(&app, vod.id, &file);
    assert_eq!(Storyboard::open(&board).unwrap().layout.duration, 10.0, "the clip's own ten seconds");
}

/// Removing a VOD deletes its storyboards, once it's erased (storyboards.rs
/// `to_erase`: "VOD `id`'s storyboards, to go with it (it's erased)"; the
/// VOD's id first in each name, "so all of a VOD's go with it").
#[test]
fn a_removed_vods_storyboards_are_deleted_and_the_others_stay() {
    let app = TestApp::new();
    let (gone, kept) = (app.add_video_file("Day 1.mp4", 60.0), app.add_video_file("Day 2.mp4", 60.0));
    let (gone_board, kept_board) = (made_board(&app, &gone), made_board(&app, &kept));
    app.invoke("delete_vod", json!({ "id": gone.id })).unwrap();
    app.erasures_done();
    assert!(!gone_board.exists(), "the removed VOD's storyboard was kept");
    assert!(kept_board.exists(), "another VOD's storyboard was deleted");
}

/// Removing a VOD with its video while its storyboard is made waits for the
/// ffmpeg reading the video to end, then deletes it: on Windows it can't be
/// deleted under it, and stayed till the next start (vods.rs `delete_vod`:
/// "Its storyboard's ffmpeg lets go of its video first").
#[test]
fn a_vod_removed_with_its_video_while_its_storyboard_is_made_waits_for_it() {
    let app = TestApp::new();
    let vod = app.add_site_vod("youtube", "x", "Their stream", 120.0);
    let kept = app.paths().source_video(vod.id, "mp4");
    Media::video(120.0).write(&kept);
    app.db().set_media_path(vod.id, Some(&kept.to_string_lossy())).unwrap();
    let reading = Gate::new();
    app.ffmpeg.holds_details(&reading);
    app.state().storyboards.push(vod.id);
    reading.reached();
    let handle = app.handle().clone();
    let removing = std::thread::spawn(move || {
        let state = handle.state::<AppState>();
        tauri::async_runtime::block_on(crate::vods::delete_vod(handle.clone(), state, vod.id, Some(true), None))
    });
    // Longer than it takes to be deleted under the one reading it.
    let until = std::time::Instant::now() + Duration::from_millis(300);
    while kept.exists() && std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    let deleted_under_it = !kept.exists();
    reading.open();
    assert_eq!(removing.join().unwrap(), Ok(None));
    assert!(!deleted_under_it, "deleted while its storyboard's ffmpeg read it");
    assert!(!kept.exists(), "its video stays");
}

/// Deleting a VOD's storyboards reads no other VOD's (storyboards.rs
/// `delete`: "which it opens only if it must"). The other's is a pipe
/// nothing writes to, so opening it waits for good.
#[cfg(unix)]
#[test]
fn a_removed_vods_storyboards_are_deleted_without_reading_the_others() {
    let dir = vodscribe_core::testkit::TempDir::new("storyboards-unread");
    let [gone, other] = [1, 2].map(|id| dir.join(format!("{id}-0123456789abcdef.sb")));
    std::fs::write(&gone, b"pictures").unwrap();
    assert!(std::process::Command::new("mkfifo").arg(&other).status().unwrap().success());
    let (done, deleted) = std::sync::mpsc::channel();
    let folder = dir.to_path_buf();
    std::thread::spawn(move || {
        delete(&folder, |vod, _| vod == 1);
        done.send(()).unwrap();
    });
    assert!(deleted.recv_timeout(WAIT).is_ok(), "it reads the other VOD's");
    assert!(!gone.exists());
}

/// Deleting a VOD's kept video deletes the storyboard of that file (the
/// video's gone), and a storyboard of its other files stays (storyboards.rs
/// `forget_gone`: "Deletes VOD `id`'s storyboards of files no longer here
/// (its kept video deleted) … what's still here of it is made on").
#[test]
fn a_deleted_kept_video_takes_its_storyboard_and_the_others_stay() {
    let app = TestApp::new();
    let vod = app.add_site_vod("youtube", "x", "Their stream", 120.0);
    let kept = app.paths().source_video(vod.id, "mp4");
    Media::video(120.0).write(&kept);
    app.db().set_media_path(vod.id, Some(&kept.to_string_lossy())).unwrap();
    let section = app.paths().source_footage(vod.id, &vodscribe_core::footage::section_stem(vod.id, 9.0, 39.0));
    Media { container: "matroska".into(), ..Media::video(30.0) }.write(&section);
    app.invoke("set_view", json!({ "view": vod_doc(vod.id) })).unwrap();
    let (video_board, section_board) = (board_of(&app, vod.id, &kept), board_of(&app, vod.id, &section));
    app.invoke("delete_video", json!({ "id": vod.id })).unwrap();
    assert!(!video_board.exists(), "the deleted video's storyboard was kept");
    assert!(section_board.exists(), "the section's storyboard was deleted");
}

/// At the start, a storyboard of a file that's gone is deleted, but not one
/// of a file on a drive that's away, whether its folder went with it or is
/// left empty (storyboards.rs `sweep`: "deletes from `dirs` the storyboards of
/// VODs and files no longer here (a section tidied away, a clip's file
/// deleted; not those on a drive that's away: `gone::is_gone`)").
#[test]
fn at_the_start_a_storyboard_of_a_file_gone_goes_but_not_one_on_a_drive_that_is_away() {
    let app = TestApp::new();
    let [deleted, beside, away, emptied] =
        ["deleted/Day 1.mp4", "deleted/Day 2.mp4", "away/Day 3.mp4", "emptied/Day 4.mp4"]
            .map(|name| app.add_video_file(name, 60.0));
    let [deleted_board, beside_board, away_board, emptied_board] =
        [&deleted, &beside, &away, &emptied].map(|vod| made_board(&app, vod));
    let folder = app.quit();
    let source = |vod: &vodscribe_core::db::Vod| PathBuf::from(vod.source_path.clone().unwrap());
    std::fs::remove_file(source(&deleted)).unwrap();
    std::fs::remove_dir_all(source(&away).parent().unwrap()).unwrap();
    std::fs::remove_file(source(&emptied)).unwrap();
    let app = TestApp::on(folder);
    app.state().storyboards.swept();
    assert!(!deleted_board.exists(), "the storyboard of a file that's gone was kept");
    assert!(beside_board.exists(), "the storyboard of a file that's here was deleted");
    assert!(away_board.exists(), "the storyboard of a file on a drive that's away was deleted");
    assert!(emptied_board.exists(), "the storyboard of a file whose folder is left empty was deleted");
    drop(app);
}

/// While a VOD's files are looked at, which takes as long as a drive that's
/// away takes to answer, the library is free for all else (storyboards.rs
/// `files_of`: "They're looked at without the library held"). The start's
/// sweep looks at every VOD's.
#[test]
fn the_library_is_free_while_a_vods_files_are_looked_at() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 1.mp4", 60.0);
    let looks = Gate::new();
    app.holds_file_looks(&looks);
    app.state().storyboards.push(vod.id);
    looks.reached();
    crate::testkit::checked_then(
        || eventually("the library is free", || app.state().db.try_lock().is_ok()),
        || looks.open(),
    );
}

/// At the start, the storyboards missing, and those of files changed since,
/// are asked for and made, without the VOD being opened (storyboards.rs
/// `sweep`: "asks for those missing, of files changed since, or unfinished";
/// `Storyboards::run`: "asks it for what a quit (or a crash) left unmade").
#[test]
fn at_the_start_the_storyboards_missing_or_of_files_changed_since_are_made() {
    let app = TestApp::new();
    let (changed, missing) = (app.add_video_file("Day 1.mp4", 60.0), app.add_video_file("Day 2.mp4", 60.0));
    let board = made_board(&app, &changed);
    let folder = app.quit();
    let source = PathBuf::from(changed.source_path.clone().unwrap());
    Media::video(100.0).write(&source);
    let app = TestApp::on(folder);
    let missing_source = PathBuf::from(missing.source_path.clone().unwrap());
    eventually("the changed file's storyboard made again", || made(&board, &source));
    assert_eq!(Storyboard::open(&board).unwrap().layout.slots, 50);
    board_of(&app, missing.id, &missing_source);
}

/// At the start, a storyboard an earlier version made is looked at once, its
/// file turned by nothing, and kept as it is (storyboards.rs `sweep`: "and
/// those of an older version (looked at once, and made again if their
/// pictures were left on their side or given the wrong times)").
#[test]
fn at_the_start_a_storyboard_an_earlier_version_made_is_looked_at_and_kept() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 1.mp4", 60.0);
    let board = made_board(&app, &vod);
    let folder = app.quit();
    // Its version, after the four bytes that say what it is: 1, as 0.7.3's.
    let mut bytes = std::fs::read(&board).unwrap();
    let now = bytes.clone();
    bytes[4] = 1;
    std::fs::write(&board, &bytes).unwrap();
    assert!(Storyboard::open(&board).unwrap().older());
    let app = TestApp::on(folder);
    eventually("it's looked at", || Storyboard::open(&board).is_ok_and(|b| !b.older()));
    assert_eq!(std::fs::read(&board).unwrap(), now, "its pictures kept");
    drop(app);
}

/// An edit that's opened has the storyboards of its pieces' footage made
/// (storyboards.rs `opened`: "its footage's storyboards are made next (an
/// edit's in the order of its pieces)").
#[test]
fn an_opened_edits_footage_has_its_storyboards_made() {
    let app = TestApp::new();
    let (a, b) = (app.add_video_file("Day 1.mp4", 60.0), app.add_video_file("Day 2.mp4", 60.0));
    let edit = app.edit_of(&[(a.id, 10.0, 20.0), (b.id, 30.0, 35.0)]);
    app.invoke("set_view", json!({ "view": { "kind": "edit", "id": edit } })).unwrap();
    for vod in [&a, &b] {
        board_of(&app, vod.id, Path::new(vod.source_path.as_deref().unwrap()));
    }
}

/// An edit is opened while a write has the library, for as long as the disk
/// takes, or while a long read has the connection reads go through (a search
/// of the chats): the page tells the app on the window's thread, which waits
/// for neither (storyboards.rs `opened`: "On a thread of its own").
#[test]
fn an_edit_opened_while_the_library_is_written_to_or_read_doesnt_wait_for_it() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 1.mp4", 60.0);
    let edit = app.edit_of(&[(vod.id, 10.0, 20.0)]);
    let state = app.state();
    let (writing, reading) = (state.db.lock().unwrap(), state.reads.lock().unwrap());
    let (handle, (tx, opened)) = (app.handle().clone(), std::sync::mpsc::channel());
    let opening = std::thread::spawn(move || {
        crate::history::set_view(handle, Some(Doc::Edit(edit)));
        let _ = tx.send(());
    });
    let answered = opened.recv_timeout(WAIT);
    drop((writing, reading));
    opening.join().unwrap();
    assert_eq!(answered, Ok(()), "it waited for the library");
    // Its footage's are made once it can be read.
    board_of(&app, vod.id, Path::new(vod.source_path.as_deref().unwrap()));
}

/// An edit left for a VOD before its pieces could be read doesn't put its
/// footage ahead of that VOD's (storyboards.rs `opened`: "another is open by
/// then").
#[test]
fn an_edit_left_before_it_was_read_doesnt_go_first() {
    let app = TestApp::new();
    let (reading, vods, _) = one_under_way_two_waiting(&app);
    let edit = app.edit_of(&[(vods[1].id, 10.0, 20.0)]);
    app.invoke("set_view", json!({ "view": vod_doc(vods[2].id) })).unwrap();
    let state = app.state();
    let long = state.reads.lock().unwrap();
    let handle = app.handle().clone();
    let opening = std::thread::spawn(move || crate::history::set_view(handle, Some(Doc::Edit(edit))));
    eventually("the edit open", || {
        let mut open = false;
        crate::history::while_open(app.handle(), Doc::Edit(edit), || open = true);
        open
    });
    app.invoke("set_view", json!({ "view": vod_doc(vods[2].id) })).unwrap();
    drop(long);
    opening.join().unwrap();
    app.threads_done();
    assert_eq!(state.storyboards.jobs.snapshot().1, vec![vods[2].id, vods[1].id]);
    reading.open();
}

/// Three VODs whose storyboards are asked for, the first under way and held
/// as its file is read (the fake ffmpeg's details), the other two waiting:
/// the queue's state at the moment a VOD is let go of or removed. Gives the
/// gate, the three VODs and their files.
fn one_under_way_two_waiting(app: &TestApp) -> (Gate, [vodscribe_core::db::Vod; 3], [PathBuf; 3]) {
    let reading = Gate::new();
    app.ffmpeg.holds_details(&reading);
    let vods = [
        app.add_video_file("Day 1.mp4", 60.0),
        app.add_video_file("Day 2.mp4", 60.0),
        app.add_video_file("Day 3.mp4", 60.0),
    ];
    let files = [0, 1, 2].map(|i| PathBuf::from(vods[i].source_path.clone().unwrap()));
    for (i, vod) in vods.iter().enumerate() {
        app.invoke("set_view", json!({ "view": vod_doc(vod.id) })).unwrap();
        if i == 0 {
            reading.reached();
        }
    }
    (reading, vods, files)
}

/// The queue has nothing under way or waiting.
fn storyboards_idle(app: &TestApp) -> bool {
    app.state().storyboards.jobs.snapshot() == (None, Vec::new())
}

/// How many slots of the storyboard of `source`, VOD `vod`'s file, are made
/// (none if there's no file).
fn slots_made(app: &TestApp, vod: i64, source: &Path) -> usize {
    Storyboard::open(&app.paths().source_storyboard(vod, source)).map_or(0, |b| b.made())
}

/// A VOD removed has the storyboard waiting for it taken out of the queue, and
/// the others go on (storyboards.rs `to_erase`: "once what's making them is
/// told to stop").
#[test]
fn removing_a_vod_takes_its_waiting_storyboard_out_and_the_others_go_on() {
    let app = TestApp::new();
    let (reading, vods, files) = one_under_way_two_waiting(&app);
    // The waiting queue is the last VOD opened, then the one before it.
    to_erase(app.handle(), vods[1].id);
    reading.open();
    eventually("the queue is done", || storyboards_idle(&app));
    assert!(made(&app.paths().source_storyboard(vods[0].id, &files[0]), &files[0]), "the one under way");
    assert!(made(&app.paths().source_storyboard(vods[2].id, &files[2]), &files[2]), "the one waiting that stays");
    assert_eq!(slots_made(&app, vods[1].id, &files[1]), 0, "the removed VOD's storyboard was made");
}

/// A VOD removed while its storyboard is made has the making stopped (the
/// same doc: "told to stop"), so no more of it is made.
#[test]
fn removing_a_vod_stops_the_storyboard_being_made_of_it() {
    let app = TestApp::new();
    let (reading, vods, files) = one_under_way_two_waiting(&app);
    to_erase(app.handle(), vods[0].id);
    reading.open();
    eventually("the queue is done", || storyboards_idle(&app));
    assert_eq!(slots_made(&app, vods[0].id, &files[0]), 0, "the removed VOD's storyboard went on");
    assert!(made(&app.paths().source_storyboard(vods[1].id, &files[1]), &files[1]));
    assert!(made(&app.paths().source_storyboard(vods[2].id, &files[2]), &files[2]));
}

/// A deletion waits for the storyboard being made of its VOD to let go of the
/// files, and takes out the one waiting (storyboards.rs `let_go`: "Stops
/// making VOD `id`'s storyboards, and waits (a while at most) for the batch
/// under way to end: its ffmpeg lets go of the VOD's files").
#[test]
fn letting_go_of_a_vod_waits_for_the_batch_under_way_and_takes_out_the_waiting() {
    let app = TestApp::new();
    let (reading, vods, files) = one_under_way_two_waiting(&app);
    // A waiting one: nothing to wait for.
    app.state().storyboards.let_go(vods[1].id);
    // The one under way: let go of once its batch ends.
    let letting = {
        let handle = app.handle().clone();
        let id = vods[0].id;
        std::thread::spawn(move || handle.state::<AppState>().storyboards.let_go(id))
    };
    let id = vods[0].id;
    eventually("the stop is asked", || !app.state().storyboards.jobs.is_wanted(|&j| j == id));
    reading.open();
    letting.join().unwrap();
    assert!(app.state().storyboards.jobs.snapshot().0 != Some(vods[0].id), "its batch is over");
    eventually("the queue is done", || storyboards_idle(&app));
    assert_eq!(slots_made(&app, vods[0].id, &files[0]), 0, "stopped at its first batch");
    assert_eq!(slots_made(&app, vods[1].id, &files[1]), 0, "the waiting one was taken out");
    assert!(made(&app.paths().source_storyboard(vods[2].id, &files[2]), &files[2]), "another VOD's goes on");
}
/// A site's picture isn't replaced, nor made, by the storyboard of the video
/// kept for it: only a file added has its library picture from its
/// storyboard (storyboards.rs, module doc: "A file's library picture is a
/// frame of its storyboard"; `make`: "its own file's picture (a file added)").
#[test]
fn a_site_vods_picture_is_left_alone_by_the_storyboard_of_its_kept_video() {
    let app = TestApp::new();
    // One with its picture from the site, its kept video sound alone; one
    // with none yet (its fetch failed), its kept video a picture; one with
    // none yet, its kept video sound alone.
    let (with, without, bare) = (
        app.add_site_vod("peertube", "with", "Their stream", 60.0),
        app.add_site_vod("peertube", "without", "Their other stream", 60.0),
        app.add_site_vod("peertube", "bare", "Their third stream", 60.0),
    );
    let name = format!("{}-5.jpg", with.id);
    std::fs::create_dir_all(app.paths().vod_home(with.id).thumbs()).unwrap();
    std::fs::write(app.paths().source_thumb(&name), b"the site's picture").unwrap();
    app.db().set_thumb(with.id, &name).unwrap();
    let keep = |vod: &vodscribe_core::db::Vod, media: &Media| {
        let kept = app.paths().source_video(vod.id, "mp4");
        media.write(&kept);
        app.db().set_media_path(vod.id, Some(&kept.to_string_lossy())).unwrap();
        kept
    };
    let (sound, picture) = (keep(&with, &Media::sound(60.0)), keep(&without, &Media::video(60.0)));
    keep(&bare, &Media::sound(60.0));
    for vod in [&with, &without, &bare] {
        app.invoke("set_view", json!({ "view": vod_doc(vod.id) })).unwrap();
        eventually("the queue is done", || storyboards_idle(&app));
    }
    assert!(!app.paths().source_storyboard(with.id, &sound).exists(), "a sound file has no storyboard");
    assert!(made(&app.paths().source_storyboard(without.id, &picture), &picture), "the video's was made");
    assert_eq!(app.db().vod(with.id).unwrap().unwrap().thumb.as_deref(), Some(name.as_str()), "the site's picture");
    assert_eq!(app.db().vod(without.id).unwrap().unwrap().thumb, None, "no picture made of a kept video");
    assert_eq!(app.db().vod(bare.id).unwrap().unwrap().thumb, None, "no picture said to be none for a kept sound");
}

/// A file ffmpeg can't read is reported and passed over: the VOD's other
/// files still have their storyboards made (storyboards.rs `make`: "each job
/// making those of the VOD's files that aren't made yet").
#[test]
fn a_file_that_cannot_be_read_does_not_stop_the_storyboards_of_the_vods_others() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 1.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let own = PathBuf::from(vod.source_path.clone().unwrap());
    std::fs::write(&own, b"not a video at all").unwrap();
    app.invoke("set_view", json!({ "view": vod_doc(vod.id) })).unwrap();
    let file = PathBuf::from(clip.file_path.clone().unwrap());
    board_of(&app, vod.id, &file);
    assert_eq!(slots_made(&app, vod.id, &own), 0);
}

/// A storyboard stopped isn't gone on with at the VOD's next file: one let go
/// of has made no more (storyboards.rs `make`: a canceled making ends the
/// job).
#[test]
fn a_stopped_storyboard_is_not_followed_by_the_vods_next_file() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 1.mp4", 60.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let reading = Gate::new();
    app.ffmpeg.holds_details(&reading);
    app.invoke("set_view", json!({ "view": vod_doc(vod.id) })).unwrap();
    reading.reached();
    let letting = {
        let handle = app.handle().clone();
        let id = vod.id;
        std::thread::spawn(move || handle.state::<AppState>().storyboards.let_go(id))
    };
    let id = vod.id;
    eventually("the stop is asked", || !app.state().storyboards.jobs.is_wanted(|&j| j == id));
    reading.open();
    letting.join().unwrap();
    eventually("the queue is done", || storyboards_idle(&app));
    let file = PathBuf::from(clip.file_path.clone().unwrap());
    assert_eq!(slots_made(&app, vod.id, &file), 0, "the clip's storyboard was gone on with");
    assert!(!app.paths().source_storyboard(vod.id, &file).exists(), "not even begun");
}

/// A VOD's picture, once taken, isn't taken again when its storyboard is
/// asked for again, and one known to have none (an empty name) stays so
/// (storyboards.rs `has_picture`: "Whether VOD `id` has its picture (or is
/// known to have none)"; `make`: "its picture is taken again only if it's
/// missing").
#[test]
fn a_picture_there_or_known_to_be_none_is_not_taken_again() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 1.mp4", 60.0);
    let source = PathBuf::from(vod.source_path.clone().unwrap());
    made_board(&app, &vod);
    eventually("the picture is taken", || app.db().vod(vod.id).unwrap().unwrap().thumb.is_some_and(|t| !t.is_empty()));
    let first = app.db().vod(vod.id).unwrap().unwrap().thumb.unwrap();
    let ask_again = || {
        app.state().storyboards.push(vod.id);
        eventually("the queue is done", || storyboards_idle(&app));
    };
    ask_again();
    assert_eq!(app.db().vod(vod.id).unwrap().unwrap().thumb.as_deref(), Some(first.as_str()), "taken again");
    // Known to have none: left so.
    app.db().set_thumb(vod.id, "").unwrap();
    ask_again();
    assert_eq!(app.db().vod(vod.id).unwrap().unwrap().thumb.as_deref(), Some(""), "a picture made for one with none");
    assert!(made(&app.paths().source_storyboard(vod.id, &source), &source));
    // Gone: taken again.
    app.db().set_thumb(vod.id, "9-9.jpg").unwrap();
    ask_again();
    let again = app.db().vod(vod.id).unwrap().unwrap().thumb.unwrap();
    assert!(app.paths().source_thumb(&again).is_file(), "{again}");
}

/// A file of sound alone isn't read for a picture again once it's known to
/// have none: not as the pointer moves over its timeline, nor at the next
/// start, where one in a video's file type is read once (storyboards.rs `make`:
/// "read once to know it").
#[test]
fn a_sound_file_is_not_read_for_a_picture_again() {
    let app = TestApp::new();
    let names = ["Podcast.m4a", "Call.mp4"];
    let vods = names.map(|name| app.add_file(name, &Media::sound(60.0)).id);
    for &vod in &vods {
        app.state().storyboards.push(vod);
        eventually("it's said it has none", || app.db().vod(vod).unwrap().unwrap().thumb.is_some());
    }
    let point = |app: &TestApp| {
        for &vod in &vods {
            for time in [5.0, 15.0, 25.0] {
                assert_eq!(shown(app, vod_doc(vod), time, 0.0), None);
                eventually("the queue is done", || storyboards_idle(app));
            }
        }
    };
    let reads = |app: &TestApp| {
        names.map(|name| app.ffmpeg.runs().iter().filter(|run| run.iter().any(|a| a.ends_with(name))).count())
    };
    eventually("the queue is done", || storyboards_idle(&app));
    let before = reads(&app);
    point(&app);
    assert_eq!(reads(&app), before, "read as the pointer moved");
    let app = TestApp::on(app.quit());
    app.state().storyboards.swept();
    eventually("the start's queue is done", || storyboards_idle(&app));
    point(&app);
    assert_eq!(reads(&app), [0, 1], "read since the next start");
}

/// A recording added when the app couldn't tell how long it is, its header
/// not saying, gets its length once its storyboard is asked for, as each start
/// does, and with it its storyboard and its picture (storyboards.rs
/// `learn_length`: "How long VOD `id`, a file, is, if its row doesn't say").
/// One of sound alone is known for that.
#[test]
fn a_recording_added_without_its_length_gets_it_with_its_picture() {
    let app = TestApp::new();
    let recorded = |media: Media| Media { no_length: true, container: "matroska".into(), ..media };
    let film = app.add_file("Recording.webm", &recorded(Media::video(60.0)));
    let call = app.add_file("Call.webm", &recorded(Media::sound(90.0)));
    let beside = vodscribe_core::testkit::library::beside(&app.paths().db());
    beside.execute_batch("UPDATE vods SET duration = NULL, thumb = ''").unwrap();
    let row = |id| app.db().vod(id).unwrap().unwrap();
    assert!(!row(film.id).audio_only && !row(call.id).audio_only, "not known yet");
    for id in [film.id, call.id] {
        app.state().storyboards.push(id);
    }
    eventually("the queue is done", || storyboards_idle(&app));
    assert_eq!((row(film.id).info.duration, row(film.id).audio_only), (Some(60.0), false));
    assert!(row(film.id).thumb.is_some_and(|name| app.paths().source_thumb(&name).is_file()), "its picture");
    assert_eq!((row(call.id).info.duration, row(call.id).audio_only), (Some(90.0), true));
    assert!(app.heard("vod").iter().any(|v: &Value| v["id"] == film.id && v["duration"] == 60.0), "the page was told");
}

/// A VOD whose video was deleted is asked for again, for what's left of it
/// (storyboards.rs `forget_gone`: "what's still here of it is made on"), the
/// queue holding it once, whatever else waits.
#[test]
fn forgetting_a_vods_gone_files_asks_for_its_storyboards_again() {
    let app = TestApp::new();
    let (reading, vods, _files) = one_under_way_two_waiting(&app);
    forget_gone(app.handle(), vods[1].id);
    let (running, waiting) = app.state().storyboards.jobs.snapshot();
    assert_eq!(running, Some(vods[0].id));
    assert_eq!(waiting.iter().filter(|&&id| id == vods[1].id).count(), 1, "asked for once: {waiting:?}");
    assert!(waiting.contains(&vods[2].id));
    reading.open();
    eventually("the queue is done", || storyboards_idle(&app));
}

/// At the start, a storyboard of a VOD that's no longer in the library goes,
/// whether or not its file is still there (storyboards.rs `sweep`: "deletes
/// from `dirs` the storyboards of VODs and files no longer here"), and
/// another's stays.
#[test]
fn at_the_start_the_storyboard_of_a_vod_not_in_the_library_goes() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 1.mp4", 60.0);
    let board = made_board(&app, &vod);
    let stray = board.with_file_name("9999-00000000deadbeef.sb");
    std::fs::copy(&board, &stray).unwrap();
    let folder = app.quit();
    let app = TestApp::on(folder);
    app.state().storyboards.swept();
    assert!(!stray.exists(), "the storyboard of a VOD not in the library was kept");
    assert!(board.exists(), "the storyboard of a VOD in the library was deleted");
    drop(app);
}

/// Footage a time is past the end of isn't shown: a section's picture is the
/// section's, from where it has its first keyframe to its end (storyboards.rs
/// `find`; footage.rs `KEYFRAME_GAP`: "a section is copied, not encoded again,
/// so it has none until its first keyframe").
#[test]
fn a_section_shows_nothing_before_its_first_keyframe_nor_past_its_end() {
    let app = TestApp::new();
    let vod = app.add_site_vod("youtube", "x", "Their stream", 120.0);
    let stem = vodscribe_core::footage::section_stem(vod.id, 9.0, 39.0);
    let section = app.paths().source_footage(vod.id, &stem);
    Media { container: "matroska".into(), ..Media::video(30.0) }.write(&section);
    app.invoke("set_view", json!({ "view": vod_doc(vod.id) })).unwrap();
    board_of(&app, vod.id, &section);
    assert_eq!(shown(&app, vod_doc(vod.id), 25.5, 0.0), Some((25.0, 16.0)), "inside");
    assert_eq!(shown(&app, vod_doc(vod.id), 38.9, 0.0), Some((37.0, 28.0)), "to the end");
    assert_eq!(shown(&app, vod_doc(vod.id), 39.0015, 0.0), None, "a moment past the end");
    assert_eq!(shown(&app, vod_doc(vod.id), 50.0, 0.0), None, "well past it");
    assert_eq!(shown(&app, vod_doc(vod.id), 12.0, 0.0), None, "before its picture starts");
}

/// An edit that's changed shows its new pieces at once, not the timeline it
/// had a moment ago (storyboards.rs `PLANNED_FOR`: "How long an edit's
/// timeline is used for its thumbnails, the edit unchanged").
#[test]
fn an_edit_changed_shows_its_new_pieces_at_once() {
    let app = TestApp::new();
    let (a, b) = (app.add_video_file("Day 1.mp4", 60.0), app.add_video_file("Day 2.mp4", 60.0));
    made_board(&app, &a);
    made_board(&app, &b);
    let edit = app.edit_of(&[(a.id, 10.0, 20.0)]);
    let doc = json!({ "kind": "edit", "id": edit });
    assert_eq!(shown(&app, doc.clone(), 2.5, 0.0), Some((2.0, 12.0)));
    let piece = app.db().edit_pieces(edit).unwrap()[0].id;
    app.db().set_piece_range(piece, 30.0, 40.0).unwrap();
    assert_eq!(shown(&app, doc, 2.5, 0.0), Some((2.0, 32.0)), "the edit's old timeline was used");
}

/// A storyboard still being made is read again as it grows, so the timeline's
/// picture comes as slots are made (storyboards.rs `frame_at`: "A storyboard
/// missing or unfinished is asked for first"; 0.6.0: "The pictures are made
/// in the background").
#[test]
fn a_storyboard_being_made_is_read_again_as_it_grows() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 1.mp4", 60.0);
    let source = PathBuf::from(vod.source_path.clone().unwrap());
    // One batch made, as a quit left it.
    let ffmpeg = vodscribe_core::tools::find_ffmpeg(&app.paths().bin()).unwrap();
    let file = app.paths().source_storyboard(vod.id, &source);
    let first = storyboard::make(&ffmpeg, &source, &file, &AtomicBool::new(false), |_| false);
    assert!(first.is_err_and(|e| vodscribe_core::is_canceled(&e)));
    // 40 s isn't in the first batch: nothing near it yet, and the rest is asked for.
    assert_eq!(shown(&app, vod_doc(vod.id), 40.2, 0.0), None);
    eventually("the rest is made", || made(&file, &source));
    eventually("the picture comes", || shown(&app, vod_doc(vod.id), 40.2, 0.0) == Some((40.0, 40.0)));
}

/// The storyboards wait while the player plays other footage, so playing
/// stays smooth (storyboards.rs, module doc: "the queue waits while the
/// player plays other footage (another VOD, or an edit not made of this
/// one)"): one batch is made, then the rest waits for the playing to stop.
#[test]
fn storyboards_wait_while_other_footage_plays_and_go_on_when_it_stops() {
    let app = TestApp::new();
    app.with_screen();
    let mut small = Media::video(60.0);
    let picture = small.video.as_mut().unwrap();
    (picture.width, picture.height) = (64, 36);
    let (playing, other) = (app.add_file("Playing.mp4", &small), app.add_file("Other.mp4", &small));
    app.invoke("player_open", json!({ "id": playing.id, "at": 10.0, "play": true })).unwrap();
    app.invoke("set_view", json!({ "view": vod_doc(other.id) })).unwrap();
    let source = PathBuf::from(other.source_path.clone().unwrap());
    let file = app.paths().source_storyboard(other.id, &source);
    eventually("its first batch is made", || Storyboard::open(&file).is_ok_and(|b| b.made() >= FIRST_BATCH));
    assert_eq!(Storyboard::open(&file).unwrap().made(), FIRST_BATCH, "it went on while another played");
    assert_eq!(app.state().storyboards.jobs.snapshot().0, Some(other.id), "still under way");
    app.invoke("player_pause", json!({})).unwrap();
    eventually("the rest is made", || made(&file, &source));
}

/// A VOD opened and played while another's storyboard waits for the playing
/// to stop gets its own at once, and the other's is made on after, once
/// nothing plays (storyboards.rs `wait_turn`: "that goes first, and this is
/// asked for again").
#[test]
fn what_is_playing_gets_its_storyboard_while_anothers_waits() {
    let app = TestApp::new();
    app.with_screen();
    let mut small = Media::video(60.0);
    let picture = small.video.as_mut().unwrap();
    (picture.width, picture.height) = (64, 36);
    let (playing, other) = (app.add_file("Playing.mp4", &small), app.add_file("Other.mp4", &small));
    let source = |vod: &vodscribe_core::db::Vod| PathBuf::from(vod.source_path.clone().unwrap());
    app.invoke("player_open", json!({ "id": playing.id, "at": 10.0, "play": true })).unwrap();
    app.invoke("set_view", json!({ "view": vod_doc(other.id) })).unwrap();
    eventually("the other's first batch is made", || slots_made(&app, other.id, &source(&other)) >= FIRST_BATCH);
    app.invoke("set_view", json!({ "view": vod_doc(playing.id) })).unwrap();
    let board = |vod| app.paths().source_storyboard(vod, &source(if vod == other.id { &other } else { &playing }));
    eventually("what's playing has its own", || made(&board(playing.id), &source(&playing)));
    eventually("the other's job is back", || app.state().storyboards.jobs.snapshot() == (Some(other.id), Vec::new()));
    assert_eq!(slots_made(&app, other.id, &source(&other)), FIRST_BATCH, "it went on while another played");
    app.invoke("player_pause", json!({})).unwrap();
    eventually("the rest is made", || made(&board(other.id), &source(&other)));
}

/// A file's old picture goes only once the library names the new one, as a
/// site's does (thumbnails.rs `set`: "The one it had goes only then"). The
/// library is held here, the new one written and not yet named, as a crash
/// there would leave it.
#[test]
fn a_files_old_picture_stays_until_the_library_names_the_new_one() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 1.mp4", 60.0);
    let board = made_board(&app, &vod);
    eventually("the queue is done", || storyboards_idle(&app));
    let named = || app.db().vod(vod.id).unwrap().unwrap().thumb.unwrap();
    let old = named();
    let pictures = || -> Vec<String> {
        let files = app.in_homes(|home| home.thumbs());
        let names = files.iter().map(|f| f.file_name().unwrap().to_str().unwrap().to_owned());
        names.filter(|n| n.ends_with(".jpg")).collect()
    };
    assert_eq!(pictures(), [old.as_str()]);
    let library = app.db();
    let handle = app.handle().clone();
    let taking = std::thread::spawn(move || picture(&handle, vod.id, &Storyboard::open(&board).unwrap()));
    eventually("the new picture is written", || pictures().iter().any(|n| *n != old));
    let there = pictures();
    drop(library);
    assert!(taking.join().unwrap());
    assert!(there.contains(&old), "the picture the library names is gone: {there:?}");
    assert_ne!(named(), old);
    assert_eq!(pictures(), [named()], "the old one is left beside the new");
}

/// A 60 s file with its picture, changed to one of 16 s (its storyboard a
/// single batch) while the library refused the new picture: the app, the VOD
/// and the old picture's name, the library no longer refusing.
fn a_changed_file_whose_picture_was_refused() -> (TestApp, i64, String) {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 1.mp4", 60.0);
    let board = made_board(&app, &vod);
    eventually("the queue is done", || storyboards_idle(&app));
    let old = app.db().vod(vod.id).unwrap().unwrap().thumb.unwrap();
    assert_eq!(picture_time(&app, vod.id), Some(6.0));
    let beside = vodscribe_core::testkit::library::beside(&app.paths().db());
    let refuses = "CREATE TRIGGER full BEFORE UPDATE OF thumb ON vods BEGIN SELECT RAISE(ABORT, 'full'); END";
    beside.execute_batch(refuses).unwrap();
    let source = PathBuf::from(vod.source_path.unwrap());
    Media::video(16.0).write(&source);
    app.state().storyboards.push(vod.id);
    eventually("its storyboard is made anew", || made(&board, &source) && storyboards_idle(&app));
    assert_eq!(app.db().vod(vod.id).unwrap().unwrap().thumb.as_deref(), Some(old.as_str()));
    assert_eq!(picture_time(&app, vod.id), Some(6.0), "the old one stays meanwhile");
    beside.execute_batch("DROP TRIGGER full").unwrap();
    (app, vod.id, old)
}

/// The time in its file VOD `id`'s picture is of (a fake picture says it).
fn picture_time(app: &TestApp, id: i64) -> Option<f64> {
    let name = app.db().vod(id).unwrap().unwrap().thumb?;
    vodscribe_core::testkit::media::storyboard_time(&std::fs::read(app.paths().source_thumb(&name)).ok()?)
}

/// A changed file's picture that couldn't be saved is taken at the next
/// start, though its storyboard is made and the old picture is there
/// (storyboards.rs `sweep`: "asks for … those of files whose picture is still
/// of the file as it was"). A crash before the library named it leaves the same.
#[test]
fn a_changed_files_picture_not_saved_is_taken_at_the_next_start() {
    let (app, id, old) = a_changed_file_whose_picture_was_refused();
    let app = TestApp::on(app.quit());
    app.state().storyboards.swept();
    eventually("the queue is done", || storyboards_idle(&app));
    assert_eq!(picture_time(&app, id), Some(2.0), "still the old file's picture");
    assert!(!app.paths().source_thumb(&old).exists(), "the old one is left beside the new");
}

/// So it is when the VOD is opened again (storyboards.rs `make`: "its
/// picture is taken again only if it's missing, or of the file as it was").
#[test]
fn a_changed_files_picture_not_saved_is_taken_when_it_is_opened() {
    let (app, id, old) = a_changed_file_whose_picture_was_refused();
    app.invoke("set_view", json!({ "view": vod_doc(id) })).unwrap();
    app.state().storyboards.push(id);
    eventually("the queue is done", || storyboards_idle(&app));
    assert_eq!(picture_time(&app, id), Some(2.0), "still the old file's picture");
    assert!(!app.paths().source_thumb(&old).exists(), "the old one is left beside the new");
}
