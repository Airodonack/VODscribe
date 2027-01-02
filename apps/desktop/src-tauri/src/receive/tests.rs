//! The specs of `receive.rs`: files dropped on the window with no path on
//! this computer, received into the library. Each drop is the system's
//! drop target's as the kit plays it (`TestApp::drop_files`), its bytes
//! given by the test; what's seen is what the page is told ("received",
//! the drag's events), the jobs list (`list_jobs`, `cancel_job`), the
//! library and the folders files are received into. Each test is named for
//! what it says the app does and cites where that's said.
//!
//! Every read of something the page must have been told waits for it
//! (`told`): the page's events are sent from the receiving threads.
//!
//! Elsewhere: the start's tidying of a quit's part files, the folders an
//! archive manager saved into and a file it can't add (tests/start.rs
//! `at_start_files_a_quit_left_being_received_go`), a file received whole
//! added at the next start (`a_file_received_whole_and_not_yet_added_is_added_at_the_next_start`),
//! links where files are received (`a_link_where_files_are_received_leaves_the_users_file_alone`,
//! `a_linked_folder_where_files_are_received_leaves_the_users_files_alone`);
//! the add itself (vods/tests/adding.rs `a_file_of_the_apps_own_data_is_added_only_if_it_was_received`,
//! `a_second_file_received_under_the_same_name_is_a_new_vod`); and a drop
//! given nothing on Linux (testkit/tests.rs `a_drop_given_nothing_is_told_to_the_page`).

use std::path::Path;

use serde_json::{Value, json};
use vodscribe_core::db::Vod;
use vodscribe_core::testkit::{Disk, Gate, Media, PowerCut, eventually, library};

use crate::testkit::{Folder, Giving, TestApp};

/// What the page has heard of `event`, once it has heard it `n` times:
/// each is waited for, never read before it's sent.
fn heard(app: &TestApp, event: &str, n: usize) -> Vec<Value> {
    eventually(&format!("the page heard {event} {n} times"), || app.heard(event).len() >= n);
    let heard = app.heard(event);
    assert_eq!(heard.len(), n, "heard {event} more than expected: {heard:?}");
    heard
}

/// What the page has been told of files received ("received"), once it has
/// been told `n` things.
fn told(app: &TestApp, n: usize) -> Vec<Value> {
    heard(app, "received", n)
}

/// The page is told file `name` failed, saying `why`.
fn failed(name: &str, why: &str) -> Value {
    json!({ "kind": "failed", "name": name, "why": why })
}

/// The names in the folder files are received into, sorted, without the
/// app's note there (`Paths::received_incoming_note`); none if it isn't there.
fn incoming(app: &TestApp) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(app.paths().received_incoming())
        .map(|dir| dir.map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    names.retain(|name| !app.paths().received_incoming_note().ends_with(name));
    names.sort();
    names
}

/// The jobs list, as the page asks for it.
fn jobs(app: &TestApp) -> Value {
    app.invoke("list_jobs", json!({})).unwrap()
}

/// What the jobs list calls each job, in order.
fn labels(app: &TestApp) -> Vec<Value> {
    jobs(app).as_array().unwrap().iter().map(|job| job["label"].clone()).collect()
}

/// The VOD the page was told to open (`told` the `n`th thing).
fn opened(app: &TestApp, n: usize) -> Vod {
    let told = told(app, n).remove(n - 1);
    assert_eq!(told["kind"], "open", "{told}");
    app.db().vod(told["vod"].as_i64().unwrap()).unwrap().expect("the VOD it opens")
}

/// The length of the video VOD `vod` plays, read from its file.
fn length(vod: &Vod) -> Option<f64> {
    Media::read(Path::new(vod.source_path.as_deref().expect("its file"))).map(|m| m.duration)
}

/// `file` given whole: all of `bytes`, then its end.
fn give_whole(mut file: Giving, bytes: &[u8]) {
    file.give(bytes).unwrap();
    file.whole();
}

/// A drag of files with no path on this computer is told to the page as it
/// comes over, by their names, and its drop with none: "a drag of virtual
/// files comes with their names for paths (the page shows it's welcome),
/// and its drop without them (they come in as jobs)" (receive.rs
/// `Window::heard`). One offering none the window takes is refused as it
/// comes over, and the page hears nothing of it (drop_target `Target::takes`).
#[test]
fn a_drag_of_files_with_no_path_comes_over_by_name_and_drops_with_none() {
    let app = TestApp::new();
    let given = app.drop_files(&[("Day 3.mp4", None), ("notes.txt", None)]);
    assert_eq!(given.len(), 1, "the text file was taken");
    assert_eq!(heard(&app, "tauri://drag-enter", 1)[0]["paths"], json!(["Day 3.mp4"]));
    assert_eq!(heard(&app, "tauri://drag-drop", 1)[0]["paths"], json!([]));
    assert!(app.drop_files(&[("notes.txt", None)]).is_empty(), "a drag of none it takes was taken");
    assert_eq!(app.heard("tauri://drag-enter").len(), 1, "the page heard a drag of none it takes");
}

/// Only video and audio files are received, each under its name made safe
/// for a file, its extension in lower case: "The name a file received as
/// `name` is written under (as a file it would be added from: one of the
/// media extensions), else None" (receive.rs `file_name`). The jobs list
/// shows each by that name.
#[test]
fn only_video_and_audio_files_are_received_their_names_made_safe() {
    let app = TestApp::new();
    let names = ["Clip [1].MP4", "a:b.mkv", "Talk.MP3", "notes.txt", "noext", ".mp4"];
    let given = app.drop_files(&names.map(|name| (name, None)));
    assert_eq!(given.len(), 4, "{:?}", given.iter().map(Giving::name).collect::<Vec<_>>());
    assert_eq!(labels(&app), [json!("Clip (1).mp4"), json!("a b.mkv"), json!("Talk.mp3"), json!("Clip.mp4")]);
}

/// A Mac's "._" file, kept beside each video in its zips, isn't received
/// with it, and a video whose own name begins with a dot is received without
/// the dot, which would hide it (receive.rs `file_name`: "A Mac's "._"
/// files, kept beside each file in its zips, only look like videos; any
/// other loses its leading dots, which would hide it").
#[test]
fn a_macs_hidden_twin_of_a_video_is_left_and_a_dotted_name_loses_its_dot() {
    let app = TestApp::new();
    let given = app.drop_files(&["Day 3.mp4", "._Day 3.mp4", ".day4.mp4"].map(|name| (name, None)));
    assert_eq!(given.iter().map(Giving::name).collect::<Vec<_>>(), ["Day 3.mp4", ".day4.mp4"]);
    assert_eq!(labels(&app), [json!("Day 3.mp4"), json!("day4.mp4")]);
}

/// A path no text holds: on Linux any bytes, as an old zip's names are; on
/// Windows half of a letter that takes two. (A Mac's disks keep none.)
#[cfg(any(windows, target_os = "linux"))]
fn not_text(stem: &str) -> std::path::PathBuf {
    #[cfg(unix)]
    let name = <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"caf\xe9.mp4").to_owned();
    #[cfg(windows)]
    let name = {
        let wide: Vec<u16> = "caf".encode_utf16().chain([0xd800]).chain(".mp4".encode_utf16()).collect();
        <std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(&wide)
    };
    Path::new(stem).join(name)
}

/// A file dropped whose name is no text is said, and those dropped with it
/// are added (receive.rs `readable`: "One of them, and the page heard
/// nothing of the whole drop").
#[cfg(any(windows, target_os = "linux"))]
#[test]
fn a_dropped_file_whose_name_is_no_text_is_said_and_the_others_come_in() {
    let app = TestApp::new();
    let dir = app.paths().root.clone();
    app.drop_paths(&[dir.join("Day 3.mp4"), not_text(dir.to_str().unwrap())]);
    for event in ["tauri://drag-enter", "tauri://drag-drop"] {
        assert_eq!(heard(&app, event, 1)[0]["paths"], json!([dir.join("Day 3.mp4")]), "{event}");
    }
    let why = "Its name has letters VODscribe can't read. Rename the file, then drop it again.";
    assert_eq!(told(&app, 1), [failed("caf\u{fffd}.mp4", why)]);
}

/// A file being received is written into the folder files are received
/// into, as `<name>.part`, till it's whole: "Each is written into the kept
/// videos' folder, under `received/arriving` (`make_incoming`), as
/// `<name>.part`" (receive.rs's module doc).
#[test]
fn a_file_being_received_is_written_where_files_are_received_as_a_part_file() {
    let app = TestApp::new();
    let mut file = app.drop_files(&[("Day 3.mp4", None)]).remove(0);
    file.give(&Media::video(60.0).to_bytes()).unwrap();
    assert_eq!(incoming(&app), ["Day 3.mp4.part"]);
    let received: Vec<_> =
        std::fs::read_dir(app.paths().shared().received()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(received, ["arriving"], "written elsewhere in the kept videos' folder");
}

/// A file received whole is added as a VOD of its own, the app's own copy
/// kept in the library under its VOD's id, and the page opens it: "renamed
/// once whole and added as a file (`vods::add_received`), which moves it to
/// `received/<its VOD's id>`" (receive.rs's module doc); 0.7.2: "Drop in
/// videos from zips and apps. A video dragged from a zip in File Explorer
/// or an archive manager on Linux, or one a Mac app hands over only once
/// it's dropped, is copied into VODscribe, listed with the jobs as it
/// comes, and opens once it's in."
#[test]
fn a_file_received_whole_is_added_as_a_vod_kept_in_the_library_and_opened() {
    let app = TestApp::new();
    let file = app.drop_files(&[("Day 3.mp4", None)]).remove(0);
    give_whole(file, &Media::video(60.0).to_bytes());
    let vod = opened(&app, 1);
    assert!(vod.received && vod.listed, "{vod:?}");
    assert_eq!(vod.info.title, "Day 3");
    assert_eq!(Path::new(vod.source_path.as_deref().unwrap()), app.paths().source_received(vod.id, "mp4"));
    assert_eq!(length(&vod), Some(60.0));
    assert_eq!(incoming(&app), Vec::<String>::new(), "left where it arrived");
}

/// A power cut just after a file is received and added leaves it in the
/// library, as a VOD: it's moved to its place only once its VOD is on the disk
/// (vods.rs `add_local`), so the next start never finds it there with no VOD
/// and removes it (receive.rs `tidy`).
#[test]
fn a_file_received_is_in_the_library_after_a_power_cut() {
    let app = TestApp::new();
    let cut = PowerCut::coming(&app.paths());
    let file = app.drop_files(&[("Day 3.mp4", None)]).remove(0);
    give_whole(file, &Media::video(60.0).to_bytes());
    opened(&app, 1);
    app.threads_done();
    let folder = app.kill();
    cut.strikes();
    let next = TestApp::on(folder);
    let vods = next.db().vods().unwrap();
    let [vod] = &vods[..] else { panic!("{} VODs, not the one received", vods.len()) };
    assert_eq!((vod.info.title.as_str(), length(vod)), ("Day 3", Some(60.0)));
}

/// A power cut just after a received file's VOD is removed with its video
/// leaves the stretch an edit uses: the VOD's files go only once that stretch,
/// kept as a video of its own, is the edit's on the disk (vods.rs
/// `realize_all`). Nothing could bring it back: the file was the app's own
/// copy. The same where Remove is asked again after the disk failed it, the
/// stretch kept already: "an earlier try may have moved them and failed here".
#[test]
fn a_stretch_kept_of_a_received_file_removed_with_its_video_is_there_after_a_power_cut() {
    for tries in [1, 2] {
        let app = TestApp::new();
        let file = app.drop_files(&[("Day 3.mp4", None)]).remove(0);
        give_whole(file, &Media::video(60.0).to_bytes());
        let vod = opened(&app, 1);
        app.threads_done();
        let edit = app.edit_of(&[(vod.id, 10.0, 20.0)]);
        let cut = PowerCut::coming(&app.paths());
        let remove = || app.invoke("delete_vod", json!({ "id": vod.id, "deleteVideo": true })).unwrap();
        if tries == 2 {
            library::disk_is(&app.paths(), Some(Disk::Failing));
            assert!(remove().is_string(), "removed though the disk failed");
            library::disk_is(&app.paths(), None);
        }
        assert_eq!(remove(), Value::Null);
        let folder = app.kill();
        cut.strikes();
        let next = TestApp::on(folder);
        let pieces = next.invoke("get_edit", json!({ "id": edit })).unwrap()["pieces"].clone();
        let of = pieces[0]["vod_id"].as_i64().unwrap();
        let video = next.db().playable_path(of).unwrap().and_then(|file| Media::read(Path::new(&file)));
        let long = video.map(|v| v.duration.round());
        assert_eq!(long, Some(10.0), "tries {tries}: the edit's stretch has no video: {pieces}");
    }
}

/// A file being received is listed with the jobs as it comes, by its name,
/// and is off the list by the time the page opens it: "meanwhile it's
/// listed with the jobs ("Receiving", how far, and Cancel)" (receive.rs's
/// module doc); "Off the jobs first: nothing cancels it once it's being
/// added, and the page opens it with its job gone" (receive.rs
/// `Sink::finish`).
#[test]
fn a_file_being_received_is_listed_with_the_jobs_till_it_is_opened() {
    let app = TestApp::new();
    // Held as the page is told to open it.
    let opening = Gate::new();
    app.holds_sent("received", |_| true, &opening);
    let media = Media::video(60.0).to_bytes();
    let mut file = app.drop_files(&[("Day 3.mp4", None)]).remove(0);
    file.give(&media[..4]).unwrap();
    let listed = jobs(&app);
    let id = listed[0]["id"].clone();
    assert_eq!(
        listed,
        json!([{
            "kind": "receive",
            "id": id,
            "label": "Day 3.mp4",
            "running": true,
            "progress": null,
            "error": null, "awaited": false,
        }])
    );
    // The page hears the list's news too, as it changes.
    eventually("the page told it's listed", || app.heard("jobs").last() == Some(&listed));
    give_whole(file, &media[4..]);
    opening.reached();
    assert_eq!(jobs(&app), json!([]), "still listed as the page opened it");
    opening.open();
    opened(&app, 1);
    eventually("the page told it's off the list", || app.heard("jobs").last() == Some(&json!([])));
}

/// A drop may be of more files than the system lets the app have open: only
/// those whose bytes are coming are ("open from its first bytes till it
/// ends", receive.rs `Sink::file`). All have their names from the start.
#[cfg(target_os = "linux")]
#[test]
fn the_files_of_a_drop_are_open_only_as_their_bytes_come() {
    let app = TestApp::new();
    let names: Vec<String> = (1..=20).map(|n| format!("Clip {n}.mp4")).collect();
    let mut given = app.drop_files(&names.iter().map(|name| (name.as_str(), None)).collect::<Vec<_>>());
    assert_eq!((given.len(), incoming(&app).len()), (20, 20));
    let at = app.paths().received_incoming().canonicalize().unwrap();
    let open = || {
        let files = std::fs::read_dir("/proc/self/fd").unwrap().flatten();
        files.filter(|fd| std::fs::read_link(fd.path()).is_ok_and(|file| file.starts_with(&at))).count()
    };
    assert_eq!(open(), 0, "open before any byte came");
    given[0].give(b"FAKE").unwrap();
    assert_eq!(open(), 1);
}

/// Files that have come whole are added one at a time (receive.rs
/// `Receives::adding`); one waiting its turn is still listed, and Cancel
/// still takes it out.
#[test]
fn files_come_whole_are_added_one_at_a_time() {
    let app = TestApp::new();
    let probed = Gate::new();
    app.ffmpeg.holds_details(&probed);
    let media = Media::video(60.0).to_bytes();
    let mut given = app.drop_files(&[("Day 3.mp4", None), ("Day 4.mp4", None)]);
    let (day4, day3) = (given.pop().unwrap(), given.pop().unwrap());
    give_whole(day3, &media);
    probed.reached();
    give_whole(day4, &media);
    let listed = jobs(&app);
    app.invoke("cancel_job", json!({ "kind": "receive", "id": listed[0]["id"] })).unwrap();
    probed.open();
    app.threads_done();
    assert_eq!(listed[0]["label"], "Day 4.mp4", "not waiting: {listed}");
    assert_eq!((titles(&app), incoming(&app)), (vec!["Day 3".to_string()], vec![]));
}

/// How far a file is shows in the jobs list only when its app says how long
/// it is: "Each file being received: its id, name and how far it is (0..1;
/// None while that isn't known)" (receive.rs `Receives::listed`); never past
/// all of it.
#[test]
fn how_far_a_file_is_is_known_only_when_its_app_says_its_length() {
    let app = TestApp::new();
    let mut given = app.drop_files(&[("a.mp4", Some(10)), ("b.mp4", None), ("c.mp4", Some(0))]);
    for file in &mut given {
        file.give(b"12345").unwrap();
    }
    let along = || jobs(&app).as_array().unwrap().iter().map(|job| job["progress"].clone()).collect::<Vec<_>>();
    assert_eq!(along(), [json!(0.5), json!(null), json!(null)]);
    given[0].give(b"1234567").unwrap();
    assert_eq!(along()[0], json!(1.0), "more than its app said is all of it");
}

/// Of a drop's files, the page opens only the first to be added; each
/// drop's own first: "The page hears ("received") the first file of each
/// drop to be added, which it opens" (receive.rs's module doc).
#[test]
fn only_the_first_file_of_a_drop_to_be_added_is_opened() {
    let app = TestApp::new();
    let mut given = app.drop_files(&[("Day 3.mp4", None), ("Day 4.mp4", None)]);
    let (day4, day3) = (given.pop().unwrap(), given.pop().unwrap());
    give_whole(day4, &Media::video(40.0).to_bytes());
    assert_eq!(length(&opened(&app, 1)), Some(40.0), "not the first added");
    give_whole(day3, &Media::video(30.0).to_bytes());
    app.threads_done();
    // The next drop's first is opened: the second added of the first drop wasn't.
    let next = app.drop_files(&[("Day 5.mp4", None)]).remove(0);
    give_whole(next, &Media::video(50.0).to_bytes());
    assert_eq!(length(&opened(&app, 2)), Some(50.0), "the second added of a drop was opened");
    let titles: Vec<String> = app.db().vods().unwrap().into_iter().map(|v| v.info.title).collect();
    assert_eq!(titles.len(), 3, "{titles:?}");
}

/// Cancel in the jobs list takes a file being received off the list at
/// once, the others left; the rest of its bytes are refused, nothing of it
/// is left, and no failure is said: "Cancels receiving file `id` (the jobs'
/// Cancel): it's off the list at once, and stops at its next bytes; what
/// was written goes" (receive.rs `Receives::cancel`); "Canceled or failed,
/// nothing is left" (receive.rs's module doc).
#[test]
fn cancel_in_the_jobs_list_stops_only_its_file_and_leaves_nothing_of_it() {
    let app = TestApp::new();
    let media = Media::video(60.0).to_bytes();
    let mut given = app.drop_files(&[("Day 3.mp4", None), ("Day 4.mp4", None)]);
    for file in &mut given {
        file.give(&media[..4]).unwrap();
    }
    let (mut day4, day3) = (given.pop().unwrap(), given.pop().unwrap());
    let id = jobs(&app)[1]["id"].clone();
    app.invoke("cancel_job", json!({ "kind": "receive", "id": id })).unwrap();
    assert_eq!(labels(&app), [json!("Day 3.mp4")], "off the list at once, and only it");
    assert!(day4.give(&media[4..]).is_err(), "its next bytes were taken");
    assert_eq!(incoming(&app), ["Day 3.mp4.part"], "something of it is left");
    give_whole(day3, &media[4..]);
    opened(&app, 1);
    assert_eq!(app.db().vods().unwrap().len(), 1);
}

/// Cancel pressed once a file's last bytes are in, before it's off the list
/// to be added, cancels it: it isn't added, and nothing of it is left or said
/// ("One that has come whole goes too, while it's listed", receive.rs
/// `Receives::cancel`). The list is the test's from its last bytes to the
/// cancel, so that comes between.
#[test]
fn cancel_once_a_file_has_come_whole_leaves_nothing_of_it() {
    let app = TestApp::new();
    let file = app.drop_files(&[("Day 3.mp4", None)]).remove(0);
    let state = app.state();
    let mut list = state.receives.list.lock().unwrap();
    give_whole(file, &Media::video(60.0).to_bytes());
    // As `Receives::cancel` does it.
    list.remove(0).canceled.store(true, std::sync::atomic::Ordering::SeqCst);
    drop(list);
    app.threads_done();
    assert_eq!(app.db().vods().unwrap().len(), 0, "added though it was canceled");
    assert_eq!(incoming(&app), Vec::<String>::new());
    assert_eq!(app.heard("received"), Vec::<Value>::new());
}

/// A file its app fails to give leaves nothing, and the page is told which,
/// in one plain sentence: "Why, for one its app didn't give" (receive.rs
/// `NOT_GIVEN`); "each file that failed, which it says" (receive.rs's module
/// doc).
#[test]
fn a_file_its_app_fails_to_give_leaves_nothing_and_is_said() {
    let app = TestApp::new();
    let mut file = app.drop_files(&[("Day 4.mp4", Some(100))]).remove(0);
    file.give(b"FAKE").unwrap();
    file.fails("the archive is broken");
    assert_eq!(told(&app, 1), [failed("Day 4.mp4", "The app it came from didn't hand it over.")]);
    assert_eq!(incoming(&app), Vec::<String>::new());
    assert_eq!(jobs(&app), json!([]));
    assert_eq!(app.db().vods().unwrap().len(), 0);
}

/// A file whose app ends it before all it said of it came, as when that app
/// loses its own connection, isn't taken for whole: nothing of it is left or
/// added, and the page is told it wasn't handed over (dragndrop-target
/// lib.rs `whole`).
#[test]
fn a_file_ended_before_all_of_it_came_is_not_added() {
    let app = TestApp::new();
    let media = Media::video(60.0).to_bytes();
    let file = app.drop_files(&[("Day 4.ts", Some(media.len() as u64 + 1000))]).remove(0);
    give_whole(file, &media);
    app.threads_done();
    assert_eq!(told(&app, 1), [failed("Day 4.ts", "The app it came from didn't hand it over.")]);
    assert_eq!((app.db().vods().unwrap().len(), incoming(&app)), (0, vec![]));
}

/// A file let go of unfinished, as the window closing lets its drop go,
/// leaves nothing and is no failure to say: "Canceled from the jobs, or the
/// fetch let go of (the window closing): not a failure to tell" (receive.rs
/// `Sink::finish`).
#[test]
fn a_file_let_go_of_unfinished_leaves_nothing_and_is_not_said() {
    let app = TestApp::new();
    let mut file = app.drop_files(&[("Day 5.mp4", None)]).remove(0);
    file.give(b"FAKE").unwrap();
    drop(file);
    assert_eq!(incoming(&app), Vec::<String>::new());
    assert_eq!(jobs(&app), json!([]));
    assert_eq!(app.heard("received"), Vec::<Value>::new());
}

/// A file received whole that isn't a video VODscribe can read goes, and the
/// page is told: "Why, for one received that's no video" (receive.rs
/// `UNREADABLE`); "Canceled or failed, nothing is left" (receive.rs's module
/// doc).
#[test]
fn a_file_received_that_cannot_be_read_goes_and_is_said() {
    let app = TestApp::new();
    let file = app.drop_files(&[("Day 6.mp4", None)]).remove(0);
    give_whole(file, b"not a video");
    assert_eq!(told(&app, 1), [failed("Day 6.mp4", "It isn't a video VODscribe can read.")]);
    assert_eq!(incoming(&app), Vec::<String>::new());
    assert_eq!(jobs(&app), json!([]));
    assert_eq!(app.db().vods().unwrap().len(), 0);
}

/// The library refuses `what` from now ("INSERT ON vods"), as a full disk
/// would, till `lets`.
fn refuses(paths: &vodscribe_core::Paths, what: &str) {
    let refuses = format!("CREATE TRIGGER full BEFORE {what} BEGIN SELECT RAISE(ABORT, 'full'); END");
    library::beside(&paths.db()).execute_batch(&refuses).unwrap();
}

/// The library takes all again (`refuses`).
fn lets(paths: &vodscribe_core::Paths) {
    library::beside(&paths.db()).execute_batch("DROP TRIGGER full").unwrap();
}

/// The titles of the VODs in `app`'s library.
fn titles(app: &TestApp) -> Vec<String> {
    app.db().vods().unwrap().into_iter().map(|v| v.info.title).collect()
}

/// A video received whole that can't be added as things are (ffmpeg gone
/// meanwhile, the library's disk full) is kept, the page told that and not
/// that it's no video, and added at the first start that can: "one received
/// whole that can't be added now, though it might be another time" (receive.rs's
/// module doc); "any other that can't be added waits for the next start"
/// (receive.rs `take_up`).
#[test]
fn a_file_received_that_cannot_be_added_now_is_kept_and_added_at_a_later_start() {
    for lacks in ["ffmpeg", "room in the library"] {
        let app = TestApp::new();
        let file = app.drop_files(&[("Day 3.mp4", None)]).remove(0);
        match lacks {
            "ffmpeg" => std::fs::remove_file(app.ffmpeg.path()).unwrap(),
            _ => refuses(&app.paths(), "INSERT ON vods"),
        }
        give_whole(file, &Media::video(60.0).to_bytes());
        let why = "It couldn't be added. VODscribe tries again when it next starts.";
        assert_eq!(told(&app, 1), [failed("Day 3.mp4", why)], "no {lacks}");
        assert_eq!(incoming(&app), ["Day 3.mp4"], "no {lacks}: it went");
        assert_eq!(jobs(&app), json!([]), "no {lacks}");
        let mut folder = app.quit();
        if lacks != "ffmpeg" {
            // Nor does a start that can't add it either lose it.
            let app = TestApp::on(folder);
            assert_eq!((incoming(&app), titles(&app)), (vec!["Day 3.mp4".to_string()], vec![]), "at a start");
            folder = app.quit();
            lets(&folder.paths());
        }
        let app = TestApp::on(folder);
        assert_eq!(titles(&app), ["Day 3"], "no {lacks}: not added at a start with it");
        assert_eq!(incoming(&app), Vec::<String>::new(), "no {lacks}: left where it arrived");
    }
}

/// Without ffmpeg a drop of files with no path receives none, and the page
/// is told at once that it's missing: "Without ffmpeg, which reads them, none
/// is received" (receive.rs's module doc). On Linux an archive manager isn't
/// asked to save its files either (`Window::stage`).
#[test]
fn without_ffmpeg_a_drop_receives_nothing_and_says_so() {
    let app = TestApp::new();
    std::fs::remove_file(app.ffmpeg.path()).unwrap();
    assert!(app.drop_files(&[("Day 3.mp4", None)]).is_empty(), "it's being received");
    let missing = "ffmpeg isn't installed. VODscribe needs it to read and cut audio and video.";
    assert_eq!(told(&app, 1), [failed("Day 3.mp4", missing)]);
    assert_eq!(jobs(&app), json!([]));
    assert_eq!(incoming(&app), Vec::<String>::new());
    #[cfg(target_os = "linux")]
    {
        use crate::drop_target::Target;
        assert_eq!(crate::receive::target(app.handle(), "main").stage(), None, "an archive manager's drop taken");
        assert_eq!(told(&app, 2)[1], json!({ "kind": "failed", "name": null, "why": missing }));
    }
}

/// A file received whose VOD is in the library, though the library couldn't
/// then record where it's kept, is no failure: the page opens it, and it
/// plays, there and after the next start (vods.rs `add_local`: "From here
/// it's in the library, whatever fails: no failure to say").
#[test]
fn a_file_received_and_added_is_opened_though_its_place_cannot_be_recorded() {
    let app = TestApp::new();
    refuses(&app.paths(), "UPDATE OF received_ext ON vods WHEN NEW.received_ext IS NOT NULL");
    let file = app.drop_files(&[("Day 3.mp4", None)]).remove(0);
    give_whole(file, &Media::video(60.0).to_bytes());
    let vod = opened(&app, 1);
    assert_eq!(length(&vod), Some(60.0), "it doesn't play what its row says");
    let folder = app.quit();
    lets(&folder.paths());
    let app = TestApp::on(folder);
    let vod = app.db().vod(vod.id).unwrap().unwrap();
    assert_eq!(Path::new(vod.source_path.as_deref().unwrap()), app.paths().source_received(vod.id, "mp4"));
    assert_eq!((length(&vod), titles(&app)), (Some(60.0), vec!["Day 3".to_string()]));
}

/// A file that can't be saved where files are received is said, and isn't
/// listed with the jobs: "Why, for one that couldn't be written" (receive.rs
/// `unsaved`, said as the drop comes in: `Window::incoming`).
#[test]
fn a_file_that_cannot_be_saved_is_said_and_not_listed() {
    let app = TestApp::new();
    let at = app.paths().received_incoming();
    let _ = std::fs::remove_dir_all(&at);
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(&at, b"in the way").unwrap();
    assert!(app.drop_files(&[("Day 7.mp4", None)]).is_empty(), "it's being received");
    assert_eq!(told(&app, 1), [failed("Day 7.mp4", "It couldn't be saved.")]);
    assert_eq!(jobs(&app), json!([]));
}

/// A full disk is said as one (receive.rs `unsaved`), wherever it shows: in a
/// file's last bytes, which are kept back and written only as it ends, or
/// before an archive manager could save any.
#[cfg(target_os = "linux")]
#[test]
fn a_full_disk_is_said_as_one_at_a_files_end_and_before_its_first_byte() {
    use crate::drop_target::Target;
    let app = TestApp::new();
    let file = app.drop_files(&[("Day 3.mp4", None)]).remove(0);
    // Its part is opened at its first bytes: from here one no byte fits in.
    let part = app.paths().received_incoming().join("Day 3.mp4.part");
    std::fs::remove_file(&part).unwrap();
    std::os::unix::fs::symlink("/dev/full", &part).unwrap();
    give_whole(file, b"FAKE");
    let full = "There's no room to save it.";
    assert_eq!(told(&app, 1), [failed("Day 3.mp4", full)]);
    assert_eq!(incoming(&app), Vec::<String>::new());
    let unsaved = dragndrop_target::Error::Write(std::io::ErrorKind::StorageFull.into());
    crate::receive::target(app.handle(), "main").nothing_given(&unsaved);
    assert_eq!(told(&app, 2)[1], json!({ "kind": "failed", "name": null, "why": full }));
}

/// A drop with no file the window takes, which it learns only as an archive
/// manager on Linux has saved them (drop_target `Target::incoming`: "for it
/// to say so"), says so by the first's name; one with a video among them
/// receives that and says nothing of the rest, as on Windows.
#[test]
fn a_drop_with_no_video_among_its_files_is_said() {
    use crate::drop_target::Target;
    use dragndrop_target::fake::item;
    let app = TestApp::new();
    let target = crate::receive::target(app.handle(), "main");
    assert!(target.incoming(vec![item("notes.txt", Some(5)), item("cover.jpg", None)]).is_empty());
    let said = [failed("notes.txt", "It isn't a video or audio file VODscribe can use.")];
    assert_eq!(told(&app, 1), said);
    let received = target.incoming(vec![item("notes.txt", Some(5)), item("Day 3.mp4", None)]);
    assert_eq!(received.iter().map(|(item, _)| item.name()).collect::<Vec<_>>(), ["Day 3.mp4"]);
    assert_eq!(told(&app, 1), said, "the text file beside a video was said");
}

/// A file is received under the name its app gives, unless a file of that
/// name is there already, finished or still being written: then it's
/// numbered, "(2)", "(3)"... (receive.rs `free_name`: "`name` in `dir`, or
/// the first of "<stem> (2).<ext>", "(3)"... that isn't there, finished or
/// being written"). The jobs list still shows the name it came with.
#[test]
fn a_name_taken_finished_or_being_written_gets_a_number() {
    let app = TestApp::new();
    let waiting = app.paths().received_incoming().join("a.mp4");
    std::fs::create_dir_all(waiting.parent().unwrap()).unwrap();
    std::fs::write(&waiting, b"whole").unwrap();
    let _given = app.drop_files(&[("a.mp4", None), ("a.mp4", None)]);
    assert_eq!(incoming(&app), ["a (2).mp4.part", "a (3).mp4.part", "a.mp4"]);
    assert_eq!(labels(&app), [json!("a.mp4"), json!("a.mp4")]);
}

/// A file made whole once a file of its name has come meanwhile takes the
/// next free name, writing over nothing: "Its file, whole at `part`, under
/// the name it was written for; or, something there now, the next free
/// one" (receive.rs `Sink::keep`); "Renames `from` to `to`, unless
/// something is at `to` already" (receive.rs `rename_new`).
#[test]
fn a_file_made_whole_under_a_name_taken_meanwhile_writes_over_nothing() {
    let app = TestApp::new();
    let mut file = app.drop_files(&[("a.mp4", None)]).remove(0);
    file.give(&Media::video(60.0).to_bytes()).unwrap();
    let theirs = app.paths().received_incoming().join("a.mp4");
    std::fs::write(&theirs, b"come meanwhile").unwrap();
    file.whole();
    let vod = opened(&app, 1);
    assert_eq!(length(&vod), Some(60.0));
    assert_eq!(std::fs::read(&theirs).unwrap(), b"come meanwhile", "written over");
}

/// Two files received at once, named as VODs' files are kept ("1.mp4",
/// "2.mp4"), each keep their own bytes whichever is added first: the
/// folder files are received into is "a folder of their own, so a name one
/// comes with ("1.mp4") is never the one a VOD's file is kept under
/// (`source_received`)" (core lib.rs `Paths::received_incoming`).
#[test]
fn files_received_named_as_vods_files_take_no_other_files_place() {
    let app = TestApp::new();
    let mut given = app.drop_files(&[("1.mp4", None), ("2.mp4", None)]);
    let (two, one) = (given.pop().unwrap(), given.pop().unwrap());
    give_whole(two, &Media::video(20.0).to_bytes());
    let first = opened(&app, 1);
    give_whole(one, &Media::video(10.0).to_bytes());
    app.threads_done();
    let vods = app.db().vods().unwrap();
    let mut lengths: Vec<(String, Option<f64>)> = vods.iter().map(|v| (v.info.title.clone(), length(v))).collect();
    lengths.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(lengths, [("1".to_string(), Some(10.0)), ("2".to_string(), Some(20.0))], "a file lost");
    assert_eq!(first.info.title, "2");
}

/// While the library can't be opened (the recovery screen), a drop of files
/// with no path receives nothing: "(Not while the library can't be opened:
/// the recovery screen.)" (receive.rs `Window::incoming`).
#[test]
fn while_the_library_cannot_be_opened_a_drop_receives_nothing() {
    let folder = Folder::new();
    let paths = folder.paths();
    paths.ensure().unwrap();
    std::fs::write(paths.db(), b"not a library").unwrap();
    let app = TestApp::on(folder);
    assert!(app.drop_files(&[("Day 3.mp4", None)]).is_empty(), "it's being received");
    assert_eq!(incoming(&app), Vec::<String>::new());
    #[cfg(target_os = "linux")]
    {
        use crate::drop_target::Target;
        assert_eq!(crate::receive::target(app.handle(), "main").stage(), None, "an archive manager's drop taken");
    }
}

/// A file an archive manager was stopped on is said: "One its app was
/// stopped on is received as any other, and only said", if it looks so to the
/// drop target, or by itself (receive.rs `Window::saved`, core local.rs
/// `ends_early`). A whole one isn't.
#[cfg(target_os = "linux")]
#[test]
fn a_file_its_app_was_stopped_on_is_said_to_be_cut_short() {
    let app = TestApp::new();
    let dir = app.paths().root.join("saved");
    std::fs::create_dir(&dir).unwrap();
    // Two boxes of an MP4, 16 bytes each.
    let mp4 = [&[0, 0, 0, 16][..], b"ftypisom", &[0; 4], &[0, 0, 0, 16], b"mdat", &[7; 8]].concat();
    let (whole, short) = (dir.join("whole.mp4"), dir.join("short.mp4"));
    std::fs::write(&whole, &mp4).unwrap();
    std::fs::write(&short, &mp4[..mp4.len() - 5]).unwrap();
    app.drop_saved("Day 6.mp4", &whole, false);
    app.drop_saved("Day 7.mp4", &short, false);
    app.drop_saved("Day 8.ts", &whole, true);
    let cut = |name: &str| json!({ "kind": "cut", "name": name });
    assert_eq!(told(&app, 2), [cut("Day 7.mp4"), cut("Day 8.ts")]);
}

/// At the start a folder an archive manager saved into goes even if one in it
/// came out of its archive read-only (dragndrop-target linux.rs
/// `remove_saved`).
#[cfg(target_os = "linux")]
#[test]
fn at_start_an_archive_managers_folder_goes_with_a_read_only_one_in_it() {
    use std::os::unix::fs::PermissionsExt;
    let folder = Folder::new();
    let paths = folder.paths();
    paths.ensure().unwrap();
    let staged = paths.shared().received().join(".dragndrop-4242-1");
    let disc = staged.join("disc");
    std::fs::create_dir_all(&disc).unwrap();
    std::fs::write(disc.join("Day 5.mp4"), b"left").unwrap();
    std::fs::set_permissions(&disc, std::fs::Permissions::from_mode(0o555)).unwrap();
    let _app = TestApp::on(folder);
    assert!(!staged.exists(), "it's still there");
}

/// On Linux, the files an archive manager saves for the window are saved
/// first in the kept videos' folder of received files: "on Linux the files
/// an archive manager saves for the app (File Roller, Engrampa, Ark), first
/// into a hidden folder of `received`" (receive.rs's module doc).
#[cfg(target_os = "linux")]
#[test]
fn on_linux_an_archive_managers_files_are_saved_first_where_received_files_are_kept() {
    use crate::drop_target::Target;
    let app = TestApp::new();
    assert_eq!(crate::receive::target(app.handle(), "main").stage(), Some(app.paths().shared().received()));
}

/// At the start, where received files are kept, only the folders an archive
/// manager saved into go: a VOD's own file stays, and so does any other
/// file, whether a VOD has it or not: "Any other file where received files
/// are kept stays, whether a VOD has it or not: someone may have put it
/// there" (receive.rs `tidy`).
#[test]
fn at_start_only_an_archive_managers_folders_go_where_received_files_are_kept() {
    let app = TestApp::new();
    let file = app.drop_files(&[("Day 3.mp4", None)]).remove(0);
    give_whole(file, &Media::video(60.0).to_bytes());
    let vod = opened(&app, 1);
    let folder = app.quit();
    let received = folder.paths().shared().received();
    let staged = received.join(".dragndrop-4242-1").join("Day 5.mp4");
    let stay = [
        received.join(format!("{}.mp4", vod.id + 1)),
        received.join(".hidden.mp4"),
        received.join("Day 4.mp4.part"),
        received.join(".dragndrop-mine").join("Day 5.mp4"),
    ];
    for file in stay.iter().chain([&staged]) {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, b"left").unwrap();
    }
    let app = TestApp::on(folder);
    assert!(!staged.parent().unwrap().exists(), "the folder an archive manager saved into was kept");
    for file in &stay {
        assert!(file.is_file(), "{} went", file.display());
    }
    assert_eq!(length(&app.db().vod(vod.id).unwrap().unwrap()), Some(60.0), "a VOD's own file went");
}

/// A library this version can't read the VODs of keeps its received files
/// at the start; part files still go: "Removes what a crash or a quit left
/// being received ...: part files where files are received" (receive.rs
/// `tidy`).
#[test]
fn at_start_a_library_whose_vods_cannot_be_read_keeps_its_received_files() {
    let app = TestApp::new();
    let folder = app.quit();
    let paths = folder.paths();
    let (kept, part) = (paths.shared().received().join("4.mp4"), paths.received_incoming().join("Day 3.mp4.part"));
    crate::receive::make_incoming(&paths).unwrap();
    std::fs::write(&kept, b"a VOD's?").unwrap();
    std::fs::write(&part, b"left").unwrap();
    vodscribe_core::testkit::newer(&paths.db(), "ALTER TABLE vods DROP COLUMN channel_url;");
    let app = TestApp::on(folder);
    assert!(app.db().vods().is_err(), "its VODs can be read");
    assert!(kept.is_file(), "a file a VOD may have went");
    assert!(!part.exists(), "a file being received was kept");
}

/// A file received whole and not yet added waits, at a start without
/// ffmpeg, for a start with it, which adds it: "Not while ffmpeg is
/// missing, which reads it: they wait for a start with it" (receive.rs
/// `take_up`).
#[test]
fn a_file_received_whole_waits_for_a_start_with_ffmpeg_to_be_added() {
    let app = TestApp::new();
    let folder = app.quit();
    crate::receive::make_incoming(&folder.paths()).unwrap();
    let arrived = folder.paths().received_incoming().join("Day 6.mp4");
    Media::video(60.0).write(&arrived);
    let app = TestApp::on_with(folder, |fakes| std::fs::remove_file(fakes.ffmpeg.path()).unwrap());
    assert!(arrived.is_file(), "it went at a start without ffmpeg");
    assert_eq!(app.db().vods().unwrap().len(), 0);
    let app = TestApp::on(app.quit());
    let vods = app.db().vods().unwrap();
    assert_eq!(vods.iter().map(|v| v.info.title.as_str()).collect::<Vec<_>>(), ["Day 6"]);
    assert!(!arrived.exists(), "left where it arrived");
}

/// The start looks at a VOD's own file only where one that arrived has its
/// name (receive.rs `take_up`: "the VODs' own files are looked at only for
/// those that arrived"): another may be on a drive that's away, and the
/// window waits for it. Shown by a VOD whose file, elsewhere and named
/// otherwise, is a link to one that arrived: looked at, it would be taken for
/// that VOD's and not added.
#[cfg(unix)]
#[test]
fn at_start_a_vods_own_file_elsewhere_is_not_looked_at() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let arrived = app.paths().received_incoming().join("Day 6.mp4");
    crate::receive::make_incoming(&app.paths()).unwrap();
    Media::video(60.0).write(&arrived);
    let elsewhere = vodscribe_core::testkit::TempDir::new("elsewhere");
    let theirs = elsewhere.join("talk.mp4");
    std::os::unix::fs::symlink(&arrived, &theirs).unwrap();
    app.db().set_source_path(vod.id, &theirs.to_string_lossy()).unwrap();
    let app = TestApp::on(app.quit());
    assert!(titles(&app).contains(&"Day 6".to_string()), "every VOD's file was looked at");
}

/// A link where files are received is no file received there: the start
/// neither adds it nor removes it as one that can't be added. "Only files:
/// a link there isn't one received" (receive.rs `take_up`); each entry's
/// "own type (a link's isn't its target's)" (receive.rs `entries`).
#[cfg(unix)]
#[test]
fn a_link_where_files_are_received_stays_where_it_is_at_the_start() {
    let outside = vodscribe_core::testkit::TempDir::new("outside");
    let theirs = outside.join("wedding.mp4");
    Media::video(60.0).write(&theirs);
    let folder = TestApp::new().quit();
    let link = folder.paths().received_incoming().join("Day 6.mp4");
    crate::receive::make_incoming(&folder.paths()).unwrap();
    std::os::unix::fs::symlink(&theirs, &link).unwrap();
    let app = TestApp::on(folder);
    assert!(std::fs::symlink_metadata(&link).is_ok(), "the link went");
    assert_eq!(app.db().vods().unwrap().len(), 0, "the link was added");
}
