//! The specs of setting aside a library that won't open, and of the start
//! after it; and of leaving alone one marked for a newer version. Each test
//! is named for what it says the app does and cites where that's said.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::json;
use tauri::Manager;
use vodscribe_core::Paths;
use vodscribe_core::db::Db;
use vodscribe_core::model::CPU_MODEL;
use vodscribe_core::testkit::{Disk, Stalled, TempDir, library};

use crate::AppState;
use crate::testkit::{Folder, TestApp, install_model};

/// A library that won't open, as the recovery screen finds it, with the
/// files `of` it names written in its folders.
fn broken_library(name: &str, of: impl Fn(&Paths) -> Vec<PathBuf>) -> (TempDir, Paths, Vec<PathBuf>) {
    let dir = TempDir::new(name);
    let paths = Paths::new(dir.join("data"));
    paths.ensure().unwrap();
    std::fs::write(paths.db(), b"not a database").unwrap();
    assert!(Db::open_in(&paths).is_err());
    let files = of(&paths);
    for file in &files {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, b"kept").unwrap();
    }
    (dir, paths, files)
}

/// "Start a new library" (`set_library_aside`), then the next start's
/// tidying on the new, empty library, as `start_library` and the clips'
/// queue run it; returns the set-aside library's layout.
fn set_aside_and_start(paths: &Paths) -> Paths {
    let aside = vodscribe_core::db::set_aside(paths).unwrap();
    paths.ensure().unwrap();
    let fresh = Db::open_in(paths).unwrap();
    let folders = paths.folders();
    crate::tidy_at_start(paths, &folders, &fresh);
    crate::clips::tidy_at_start(paths, &folders, &fresh).unwrap();
    Paths::new(aside)
}

/// Checks each of `files` is in the set-aside library `aside`, where moving
/// its folders back finds it, and gone from the new one at `paths`, where a
/// VOD or clip given the same id would write over it.
fn kept_aside(paths: &Paths, aside: &Paths, files: &[PathBuf]) {
    for file in files {
        let moved = aside.local.join(file.strip_prefix(&paths.local).unwrap());
        let left = file.exists();
        assert!(
            moved.is_file(),
            "{} wasn't kept in the set-aside library (left in the new one: {left})",
            file.display()
        );
        assert!(!file.exists(), "{} was left in the new library", file.display());
    }
}

/// Starting a new library "sets the old one aside, never deleting it"
/// (recovery.rs; the screen says "Nothing has been deleted"): its VODs'
/// kept videos, a site's that the site may have taken down since, and the
/// files it received from other apps' drops are kept at the next start, in
/// the folder of its VOD's own where it has one.
#[test]
fn a_library_set_aside_keeps_its_videos_at_the_next_start() {
    let (_dir, paths, files) = broken_library("aside-videos", |p| {
        let own = p.sources().join("rumble").join("v2").join("media");
        vec![p.source_video(1, "mp4"), p.source_received(1, "mp4"), own.join("2.mp4")]
    });
    let aside = set_aside_and_start(&paths);
    kept_aside(&paths, &aside, &files);
}

/// The same for its VODs' loudness over time, read from audio that may be
/// gone since (`Home::peaks`).
#[test]
fn a_library_set_aside_keeps_its_loudness_at_the_next_start() {
    let (_dir, paths, files) = broken_library("aside-peaks", |p| vec![p.shared().peaks().join("1.peaks")]);
    let aside = set_aside_and_start(&paths);
    kept_aside(&paths, &aside, &files);
}

/// The same for its clips' and edits' files, the names they were handed
/// out by, and the lists of those it couldn't delete or was replacing: a new library's clip 1
/// would write over the old one's.
#[test]
fn a_library_set_aside_keeps_its_clips_at_the_next_start() {
    let (_dir, paths, files) = broken_library("aside-clips", |p| {
        vec![p.clip_file(1, "mp4"), p.clip_names(1).join("Day 3 clip.mp4"), p.leftovers(), p.replaced()]
    });
    let aside = set_aside_and_start(&paths);
    kept_aside(&paths, &aside, &files);
}

/// The same for the copies of its file kept from before an upgrade
/// (`library-v<N>.sqlite`), often the way back from an upgrade that broke
/// it: the new library's first open deletes those over 30 days old. So does
/// the one a newer version kept for good, which is of that library
/// (`library-kept-v<N>.sqlite`).
#[test]
fn a_library_set_aside_keeps_its_copies_from_before_an_upgrade() {
    let (_dir, paths, files) = broken_library("aside-copies", |p| {
        ["library-v40.sqlite", "library-kept-v41.sqlite"].map(|name| p.root.join(name)).to_vec()
    });
    let month_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(31 * 24 * 3600);
    std::fs::File::options().write(true).open(&files[0]).unwrap().set_modified(month_ago).unwrap();
    let aside = set_aside_and_start(&paths);
    kept_aside(&paths, &aside, &files);
}

/// The same for what else the start, or the queues after it, tidy by the
/// library's rows: its VODs' pictures, their storyboards, the footage its
/// edits use, its clips' first frames and its downloads under way.
#[test]
fn a_library_set_aside_keeps_its_pictures_and_footage_at_the_next_start() {
    let (_dir, paths, files) = broken_library("aside-rest", |p| {
        vec![
            p.source_thumb("1-1700000000000.jpg"),
            p.source_storyboard(1, Path::new("/videos/Day 3.mp4")),
            p.source_footage(1, &vodscribe_core::footage::section_stem(1, 0.0, 60.0)),
            p.clip_thumb(1),
            p.source_audio(1, "m4a.part"),
        ]
    });
    let aside = set_aside_and_start(&paths);
    kept_aside(&paths, &aside, &files);
}

/// What the recovery screen says went wrong, if it's what the app started on.
fn problem(app: &TestApp) -> Option<String> {
    app.invoke("library_problem", json!({})).unwrap()["error"].as_str().map(str::to_string)
}

/// The app started on `folder` is on the recovery screen, which says what's
/// `wrong`, not the library's file, and `error` of it: nothing runs on the
/// library, and it can't be set aside.
#[track_caller]
fn starts_saying(folder: Folder, wrong: &str, error: &str) -> TestApp {
    let app = TestApp::on(folder);
    let said = app.invoke("library_problem", json!({})).unwrap();
    assert_eq!(said["wrong"], json!(wrong), "{said}");
    assert!(said["error"].as_str().unwrap().contains(error), "{said}");
    assert!(app.handle().try_state::<AppState>().is_none(), "the app runs on it");
    assert!(app.invoke("set_library_aside", json!({})).is_err(), "it can be set aside");
    assert!(app.paths().db().is_file(), "the library was moved");
    app
}

/// With no library open, nothing is under way: the page asks for the jobs
/// before an update, offered here too (job_list.rs `list_jobs`: "there's none
/// under way then").
#[test]
fn with_no_library_open_there_are_no_jobs() {
    let folder = Folder::new();
    std::fs::create_dir_all(&folder.paths().root).unwrap();
    std::fs::write(folder.paths().db(), b"not a database").unwrap();
    let app = TestApp::on(folder);
    assert!(problem(&app).is_some());
    assert_eq!(app.invoke("list_jobs", json!({})), Ok(json!([])));
}

/// The app started again on what `app` quit on runs on its library, the VOD
/// in it there.
#[track_caller]
fn starts_again(app: TestApp) {
    let app = TestApp::on(app.quit());
    assert_eq!(problem(&app), None);
    assert_eq!(app.db().vods().unwrap().len(), 1);
}

/// "When the library won't open (a damaged file, say), the app still starts,
/// on a screen that says so ... starting a new library sets the old one
/// aside" (recovery.rs): one damaged past its first pages too, which opening
/// it doesn't read, whether in the requests the queues take up or in its
/// VODs, the list the app shows.
#[test]
fn a_library_damaged_past_its_first_pages_starts_on_the_recovery_screen() {
    for table in ["stretches", "vods"] {
        let folder = quit_with_a_vod();
        vodscribe_core::testkit::damaged(&folder.paths().db(), table);
        let app = TestApp::on(folder);
        let problem_said = problem(&app).unwrap_or_default();
        assert!(problem_said.contains("library.sqlite"), "{table}: the file isn't named: {problem_said}");
        assert!(problem_said.contains("malformed"), "{table}: what's wrong isn't said: {problem_said}");
        assert!(app.handle().try_state::<AppState>().is_none(), "{table}: the app runs on it");
        let aside = app.invoke("set_library_aside", json!({})).unwrap();
        let aside = app.paths().root.join(aside.as_str().unwrap());
        assert!(aside.join("library.sqlite").is_file(), "{table}: it isn't in {}", aside.display());
        let app = TestApp::on(app.quit());
        assert_eq!(problem(&app), None, "{table}: the new library");
        assert_eq!(app.db().vods().unwrap().len(), 0, "{table}: the new library isn't empty");
    }
}

/// The folder of an app that quit with a VOD in its library, its models'
/// folder moved to a drive that's away since: a link to nothing. With where
/// the drive would be.
#[cfg(unix)]
fn quit_with_its_models_away() -> (Folder, PathBuf) {
    let folder = quit_with_a_vod();
    let paths = folder.paths();
    let drive = paths.root.with_file_name("drive");
    std::fs::remove_dir_all(paths.models()).unwrap();
    std::os::unix::fs::symlink(&drive, paths.models()).unwrap();
    (folder, drive)
}

/// "So too for all else that keeps the app from running on its library: the
/// disk is full ... offers only to try again: the library is well"
/// (recovery.rs): the start after one that ran out of room, which can't
/// write what the start before left unfinished. There's room again, and it
/// opens.
#[test]
fn a_full_disk_starts_on_the_recovery_screen_saying_so_till_theres_room() {
    let folder = quit_with_a_vod();
    let paths = folder.paths();
    library::disk_is(&paths, Some(Disk::Full));
    let app = starts_saying(folder, "full", "disk is full");
    library::disk_is(&paths, None);
    starts_again(app);
}

/// The same (recovery.rs: "another program is using the file"): one that
/// writes to it for longer than a start waits, five seconds, as there's no
/// window till then (lib.rs `open_to_run`: "waited for only a moment").
#[test]
fn a_library_another_program_holds_starts_on_the_recovery_screen_till_its_let_go() {
    let folder = quit_with_a_vod();
    let other = Stalled::at(&folder.paths());
    let app = starts_saying(folder, "busy", "locked");
    let waited = other.waited_in_all();
    assert!(waited < Duration::from_secs(6), "no window for {waited:?}");
    drop(other);
    starts_again(app);
}

/// The same (recovery.rs: "a folder of the app's is on a drive that's
/// away"): the screen names the folder and where it leads, and once the
/// drive is back the app opens.
#[cfg(unix)]
#[test]
fn a_folder_on_a_drive_thats_away_starts_on_the_recovery_screen_till_its_back() {
    let (folder, drive) = quit_with_its_models_away();
    let shown = vodscribe_core::tools::shown;
    let error = format!("{} leads to {}, which isn't there", shown(&folder.paths().models()), shown(&drive));
    let app = starts_saying(folder, "other", &error);
    std::fs::create_dir(&drive).unwrap();
    starts_again(app);
}

/// The window that says so opens too: the web view, which makes its files'
/// folder as it starts, has another than the app's own then (`web_folder`),
/// and only then.
#[cfg(target_os = "linux")]
#[test]
fn the_window_needs_none_of_the_folders_that_are_away() {
    let (folder, drive) = quit_with_its_models_away();
    let app = TestApp::on(folder);
    assert!(super::web_folder(app.handle()).is_some_and(|f| !f.starts_with(&app.paths().local)));
    std::fs::create_dir(&drive).unwrap();
    let app = TestApp::on(app.quit());
    assert_eq!(super::web_folder(app.handle()), None);
}

/// A data folder that lost its permissions, though it's the user's own, gets
/// them back before the start reads what's in it (lib.rs `open_at_start`):
/// the library opens, and the choices kept there aren't taken for none, which
/// the next one kept would write over them.
#[cfg(unix)]
#[test]
fn a_data_folder_that_lost_its_permissions_opens_with_all_thats_in_it() {
    use std::os::unix::fs::PermissionsExt;
    for lost in [0o500, 0o000] {
        let app = TestApp::new();
        app.add_video_file("Day 3.mp4", 60.0);
        app.invoke("keep_choice", json!({ "key": "volume", "value": "0.5" })).unwrap();
        let folder = app.quit();
        let paths = folder.paths();
        let mode = |mode| std::fs::set_permissions(&paths.root, std::fs::Permissions::from_mode(mode)).unwrap();
        mode(lost);
        // Not `TestApp::on`, which reads the folder first, for its fakes.
        let app = tauri::test::mock_app();
        let db = crate::open_at_start(app.handle(), &paths);
        // For the folder to be deleted, whatever it has.
        mode(0o700);
        let vods = db.map(|db| db.vods().unwrap().len());
        assert_eq!(vods, Some(1), "{lost:04o}: the library didn't open");
        let kept = crate::choices::kept_choices(app.state());
        assert_eq!(kept.get("volume").map(String::as_str), Some("0.5"), "{lost:04o}: {kept:?}");
    }
}

// A library marked for a newer version.

/// The folder of an app that quit with one VOD in its library.
fn quit_with_a_vod() -> Folder {
    let app = TestApp::new();
    app.add_video_file("Day 3.mp4", 60.0);
    app.quit()
}

/// Writes in the library's folders what every start removes: what an edit
/// played left, what a download left of a VOD no longer there (id 9, given
/// before: `SOMEDAY`), and a copy from before an upgrade 40 days ago.
fn left_to_tidy(paths: &Paths) -> [PathBuf; 3] {
    let copy = paths.root.join("library-v20.sqlite");
    let left = [paths.temp_embed().join("1").join("1-3.mp4"), paths.shared().media().join("9.mp4.part"), copy];
    for file in &left {
        write_left(file);
    }
    let old = SystemTime::now() - Duration::from_secs(40 * 24 * 3600);
    std::fs::File::options().write(true).open(&left[2]).unwrap().set_modified(old).unwrap();
    left
}

/// Writes `file`, its folder made.
fn write_left(file: &Path) {
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, b"left").unwrap();
}

/// What a newer version changed: a table this one doesn't know, a row in it,
/// and the ids given since. (The table has a name no version will give one.)
const SOMEDAY: &str = "CREATE TABLE from_a_newer_version (what TEXT);
    INSERT INTO from_a_newer_version VALUES ('something new'); UPDATE vod_ids SET next = 99;";

/// The library's file and what's kept beside it, by name, with what each
/// holds: not what SQLite needs while it reads one (`-shm`, and a `-wal`
/// with nothing in it).
fn library_files(paths: &Paths) -> Vec<(String, Vec<u8>)> {
    let entries = std::fs::read_dir(&paths.root).unwrap().map(|e| e.unwrap());
    let mut files: Vec<(String, Vec<u8>)> = entries
        .filter(|e| e.path().is_file())
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .filter(|(name, _)| name.starts_with("library") && !name.ends_with("-shm"))
        .map(|(name, path)| (name, std::fs::read(path).unwrap()))
        .filter(|(_, holds)| !holds.is_empty())
        .collect();
    files.sort();
    files
}

/// A library marked for a newer version starts the app on a screen that says
/// so, "before anything opens it. Nothing there opens or changes it"
/// (recovery.rs), however often the app starts: its files stay byte for
/// byte, and nothing in its folders is tidied, a video or a received file no
/// VOD has and a speech model of another version's among them. It's no
/// library that won't open: it can't be set aside.
#[test]
fn a_library_marked_for_a_newer_version_is_left_as_it_is() {
    let folder = quit_with_a_vod();
    let paths = folder.paths();
    std::fs::copy(paths.db(), paths.root.join("library-v21.sqlite")).unwrap();
    vodscribe_core::testkit::newer_only(&paths.db(), SOMEDAY);
    let mut left = left_to_tidy(&paths).to_vec();
    let theirs = [
        paths.shared().media().join("9.mp4"),
        paths.source_received(9, "mp4"),
        paths.received_incoming().join("Day 4.mp4.part"),
        paths.models().join("someday").join("encoder.onnx"),
    ];
    for file in &theirs {
        write_left(file);
    }
    left.extend(theirs);
    // Models other versions use go only once this one's is there.
    install_model(&paths.model_dir(), &CPU_MODEL);
    let before = library_files(&paths);
    let mut app = TestApp::on(folder);
    for _ in 0..2 {
        assert_eq!(app.invoke("newer_library", json!({})).unwrap(), json!({ "copy": "library-v21.sqlite" }));
        assert!(app.handle().try_state::<AppState>().is_none(), "the app runs on it");
        assert!(app.invoke("library_problem", json!({})).unwrap().is_null());
        assert!(app.invoke("set_library_aside", json!({})).is_err());
        assert!(library_files(&paths) == before, "the library changed");
        for file in &left {
            assert_eq!(std::fs::read(file).ok().as_deref(), Some(&b"left"[..]), "{}", file.display());
        }
        app = TestApp::on(app.quit());
    }
}

/// With its library left closed, the app still says where its updates come
/// from (setup.rs `updates_from`), which the screen asks instead of offering
/// the site's downloads (packaging/README.md: "sends people there too").
#[test]
fn a_library_left_closed_still_says_where_updates_come_from() {
    let folder = quit_with_a_vod();
    vodscribe_core::testkit::newer_only(&folder.paths().db(), SOMEDAY);
    let app = TestApp::on(folder);
    assert!(app.handle().try_state::<AppState>().is_none(), "the app runs on it");
    assert!(app.invoke("updates_from", json!({})).unwrap().is_null());
    app.ships("updates-from", "the AUR");
    assert_eq!(app.invoke("updates_from", json!({})).unwrap(), json!("the AUR"));
}

/// The library's file is shown in the file manager (recovery.rs
/// `show_library`), asked for off the window's thread, the one a command
/// that isn't async runs on: a file manager slow to answer held the window
/// still.
#[test]
fn a_library_left_closed_is_shown_without_holding_the_window() {
    let folder = quit_with_a_vod();
    let library = folder.paths().db();
    vodscribe_core::testkit::newer_only(&library, SOMEDAY);
    let app = TestApp::on(folder);
    app.invoke("show_library", json!({})).unwrap();
    assert_eq!(app.desktop().shown(), [library]);
    assert_ne!(app.desktop().shown_on(), Some(std::thread::current().id()), "the window waits for it");
}

/// A library a newer version changed and didn't mark opens "as it is"
/// (crates/core newer.rs), as one of this version's does, what's left in its
/// folders tidied.
#[test]
fn a_newer_library_without_a_mark_opens() {
    let folder = quit_with_a_vod();
    vodscribe_core::testkit::newer(&folder.paths().db(), SOMEDAY);
    let left = left_to_tidy(&folder.paths());
    let app = TestApp::on(folder);
    assert!(app.invoke("newer_library", json!({})).unwrap().is_null());
    assert_eq!(app.db().vods().unwrap().len(), 1);
    for file in &left {
        assert!(!file.exists(), "{} isn't what a start tidies", file.display());
    }
}
