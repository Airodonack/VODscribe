//! The specs of `footage.rs`: the video fetched from sites for clips and
//! edits, kept only while an edit uses it, what Settings › Storage says it
//! takes and deletes at once (`footage_bytes`, `clear_footage`), the
//! queue's word to the page on each fetch, a fetch stopped by a removal, a
//! clip waiting behind one, what the start fetches again, a VOD's frame
//! from its footage (`vod_frame`), a video on a drive that doesn't answer,
//! and a site asked about a VOD ahead of its download (`look_ahead`).
//!
//! A section's last use is the file's own date, which the app's tidying
//! reads against the system clock (core footage.rs `tidy`), so a test sets
//! it back (`footage::used_at`) rather than waits; the start's storyboards'
//! sweep, which reads the sections, is held meanwhile (`holds_sweeps`).
//! Waiting: the tidying every ten minutes with nothing fetched, timed on
//! the real clock (`TIDY_EVERY`), till the app's clock covers it.
//!
//! Stated elsewhere, cited here and not repeated: a clip of a site's VOD
//! is cut from a section downloaded for it, and one made a little longer
//! needs no new download (clips/tests/making.rs
//! `a_clip_of_a_site_s_vod_is_cut_from_a_section_downloaded_for_it`,
//! `a_clip_made_a_little_longer_needs_no_new_download`); footage a quit
//! left downloading goes at the start and is downloaded again
//! (tests/start.rs `at_start_footage_a_quit_left_downloading_goes`,
//! `footage_a_quit_stopped_downloading_is_downloaded_at_the_next_start`);
//! an edit's footage not here is fetched and its plan asked again
//! (player/tests.rs
//! `an_edits_footage_not_here_is_fetched_and_its_plan_asked_again_as_it_comes`);
//! a removed VOD's footage is erased with it (vods/tests/removing.rs
//! `an_erasure_erases_the_vods_files_footage_and_pictures`).

use super::*;

use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use std::time::SystemTime;

use serde_json::{Value, json};
use vodscribe_core::db::{ClipStatus, Vod};
use vodscribe_core::testkit::library::beside;
use vodscribe_core::testkit::tools::{At, hold_at};
use vodscribe_core::testkit::{Gate, Media, Reply, Theirs, eventually, yt_dlp};

use crate::testkit::{Folder, TestApp};

/// Ten minutes of a VOD from Twitch; the fake site serves it.
fn a_site_vod(app: &TestApp) -> Vod {
    app.add_site_vod("twitch", "2901646294", "Day 3", 600.0)
}

/// Section `from`..`to` of VOD `vod` in its footage's folder in `paths`, as
/// the footage queue leaves one, last used `unused_for` ago.
fn section(paths: &vodscribe_core::Paths, vod: i64, (from, to): (f64, f64), unused_for: Duration) -> PathBuf {
    let path = paths.source_footage(vod, &footage::section_stem(vod, from, to));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut media = Media::video(to - from);
    media.container = "matroska".into();
    media.write(&path);
    footage::used_at(&path, SystemTime::now() - unused_for);
    path
}

/// An hour and `minutes` more, or less if negative.
fn hour_and(minutes: i64) -> Duration {
    Duration::from_secs((3600 + minutes * 60) as u64)
}

/// Starts the app on `folder` with its storyboards' sweep held, so nothing
/// reads the sections (a read is a use) while the start tidies; the gate
/// lets the sweep go.
fn start_tidying(folder: Folder) -> (TestApp, Gate) {
    let sweep = Gate::new();
    folder.holds_sweeps(&sweep);
    (TestApp::on(folder), sweep)
}

/// What Settings › Storage says fetched video takes.
fn footage_bytes(app: &TestApp) -> u64 {
    app.invoke("footage_bytes", json!({})).unwrap().as_u64().unwrap()
}

/// Delete fetched video, in Settings › Storage.
fn clear_footage(app: &TestApp) {
    app.invoke("clear_footage", json!({})).unwrap();
}

/// The sections of VOD `vod` in its footage's folder, from and to.
fn sections_of(app: &TestApp, vod: i64) -> Vec<(f64, f64)> {
    footage::sections(&app.paths().vod_home(vod).footage(), vod).into_iter().map(|(_, from, to)| (from, to)).collect()
}

/// The page's open of edit `id` at its start, paused.
fn open_edit(app: &TestApp, id: i64) {
    app.invoke("player_open_edit", json!({ "id": id, "at": 0.0, "play": false })).unwrap();
}

/// The page's plan of edit `id`, the one open, asked for as its pieces or its footage change.
fn plan_edit(app: &TestApp, id: i64) {
    app.invoke("player_plan", json!({ "id": id })).unwrap();
}

/// The `footage` events the page heard for VOD `vod`.
fn fetched(app: &TestApp, vod: i64) -> Vec<Value> {
    app.heard("footage").into_iter().filter(|f| f["vod_id"] == vod).collect()
}

/// The last `footage-progress` event the page heard for VOD `vod`.
fn last_progress(app: &TestApp, vod: i64) -> Value {
    app.heard("footage-progress").into_iter().rfind(|p| p["vod_id"] == vod).expect("no progress heard")
}

/// Waits till the footage queue has taken all that's asked of it so far: it
/// takes what's asked in turn, so once a fetch of VOD `other`'s footage
/// asked now is over, all before it is too.
fn queue_through(app: &TestApp, other: i64) {
    open_edit(app, app.edit_of(&[(other, 10.0, 20.0)]));
    eventually("the other VOD's footage fetched", || !fetched(app, other).is_empty());
}

/// The files of VOD `vod`'s footage downloads in the work folder.
fn work_files_of(app: &TestApp, vod: i64) -> Vec<std::ffi::OsString> {
    let prefix = format!("footage-{vod}-");
    let Ok(entries) = std::fs::read_dir(app.paths().work()) else { return Vec::new() };
    entries.flatten().map(|e| e.file_name()).filter(|n| n.to_string_lossy().starts_with(&prefix)).collect()
}

/// The frame the page asks for of VOD `vod` at `at`, 320 wide.
fn vod_frame(app: &TestApp, vod: i64, at: f64) -> Vec<u8> {
    app.invoke_bytes("vod_frame", json!({ "vodId": vod, "at": at, "width": 320 })).unwrap()
}

/// Whether `bytes` are a JPEG: its start and end markers.
fn is_jpeg(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xff, 0xd8]) && bytes.ends_with(&[0xff, 0xd9])
}

/// Settings › Storage › Fetched video shows how much it takes: every file
/// of footage, whichever VOD's, and nothing before any is fetched (CHANGELOG.md,
/// 0.5.0: "Settings → Storage → Fetched video shows how much it takes";
/// footage.rs `footage_bytes`: "How many bytes the footage kept takes").
#[test]
fn fetched_video_shows_how_much_it_takes() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    assert_eq!(footage_bytes(&app), 0, "nothing fetched yet");
    let other = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0);
    for (id, from, to, bytes) in [(vod.id, 0.0, 60.0, 1000), (other.id, 300.0, 400.0, 2500)] {
        let file = app.paths().source_footage(id, &footage::section_stem(id, from, to));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, vec![0u8; bytes]).unwrap();
    }
    assert_eq!(footage_bytes(&app), 3500);
}

/// Delete fetched video deletes at once, however recently used, all the
/// sections no edit uses, and keeps those an edit's piece plays from; what
/// it takes then is what's kept (CHANGELOG.md, 0.5.0: "Settings → Storage →
/// Fetched video ... deletes what edits don't use at once"; footage.rs
/// `clear_footage`: "Deletes the footage kept, but what edits use").
#[test]
fn delete_fetched_video_deletes_at_once_what_edits_dont_use() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let other = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0);
    app.edit_of(&[(vod.id, 100.0, 130.0)]);
    let paths = app.paths();
    let used = section(&paths, vod.id, (70.0, 160.0), Duration::ZERO);
    section(&paths, vod.id, (300.0, 400.0), Duration::ZERO);
    // Ending where the piece starts, starting where it ends: none of it plays.
    section(&paths, vod.id, (40.0, 100.0), Duration::ZERO);
    section(&paths, vod.id, (130.0, 200.0), Duration::ZERO);
    section(&paths, other.id, (0.0, 60.0), Duration::ZERO);
    clear_footage(&app);
    assert_eq!(sections_of(&app, vod.id), [(70.0, 160.0)], "the edit's kept, the rest gone");
    assert_eq!(sections_of(&app, other.id), [], "another VOD's section was kept");
    assert_eq!(footage_bytes(&app), std::fs::metadata(&used).unwrap().len(), "takes what's kept");
}

/// Delete fetched video leaves what clips are made from: the footage of the
/// one being made and of the one waiting, so they're made though the site no
/// longer has the VOD; once they are, it goes (footage.rs `tidy`: "Not those
/// a clip being made, or waiting to be, is made from").
#[test]
fn delete_fetched_video_leaves_what_clips_are_made_from_till_they_are() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let paths = app.paths();
    section(&paths, vod.id, (70.0, 160.0), Duration::ZERO);
    section(&paths, vod.id, (300.0, 400.0), Duration::ZERO);
    section(&paths, vod.id, (500.0, 560.0), Duration::ZERO);
    let halfway = Gate::new();
    app.ffmpeg.holds_at(0.5, &halfway);
    let making = app.add_clip(vod.id, "1:40", "1:50").unwrap();
    let waiting = app.add_clip(vod.id, "5:20", "5:30").unwrap();
    halfway.reached();
    app.yt_dlp.refuses(&vod.info.url);
    clear_footage(&app);
    let mut left = sections_of(&app, vod.id);
    left.sort_by(|a, b| a.0.total_cmp(&b.0));
    halfway.open();
    for clip in [making, waiting] {
        let clip = app.made(clip.id);
        assert_eq!((clip.status, clip.error.as_deref()), (ClipStatus::Ready, None), "clip at {}", clip.start);
    }
    assert_eq!(left, [(70.0, 160.0), (300.0, 400.0)], "the clips' kept, the rest gone");
    clear_footage(&app);
    assert_eq!(sections_of(&app, vod.id), [], "kept once its clips were made");
}

/// A piece whose times can't be read keeps all of its VOD's footage, since
/// it may use any of it, and another VOD's goes as ever (core edits.rs
/// `Db::piece_ranges`: "a piece whose times can't be read is all of its
/// VOD").
#[test]
fn a_piece_that_cant_be_read_keeps_its_vods_footage_only() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let other = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0);
    app.edit_of(&[(vod.id, 100.0, 130.0)]);
    section(&app.paths(), vod.id, (70.0, 160.0), Duration::ZERO);
    section(&app.paths(), other.id, (0.0, 60.0), Duration::ZERO);
    let beside = vodscribe_core::testkit::library::beside(&app.paths().db());
    beside
        .execute(
            "UPDATE items SET start = 'later' WHERE vod_id = ?1 AND kind = 'piece'
               AND clip_id IN (SELECT id FROM clips WHERE whole_of IS NULL)",
            [vod.id],
        )
        .unwrap();
    clear_footage(&app);
    assert_eq!(sections_of(&app, vod.id), [(70.0, 160.0)], "the edit's footage was deleted");
    assert_eq!(sections_of(&app, other.id), [], "another VOD's was kept");
}

/// A library that can't say what edits use (as one a later version changed)
/// has none of its footage deleted, as what an edit uses may be the only copy
/// left, and Delete fetched video says so (footage.rs `clear_footage`: "an
/// error if the library can't say what that is, and nothing's deleted").
#[test]
fn a_library_that_cant_say_what_edits_use_loses_no_footage_and_says_so() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    app.edit_of(&[(vod.id, 100.0, 130.0)]);
    section(&app.paths(), vod.id, (70.0, 160.0), Duration::ZERO);
    let beside = vodscribe_core::testkit::library::beside(&app.paths().db());
    beside.execute_batch("ALTER TABLE items RENAME COLUMN start TO begins").unwrap();
    let answer = app.invoke("clear_footage", json!({}));
    assert_eq!(sections_of(&app, vod.id), [(70.0, 160.0)], "the edit's footage was deleted");
    assert!(answer.is_err_and(|e| e.as_str().is_some_and(|e| e.contains("wasn't deleted"))), "nothing said");
}

/// The section a wanted video is to be kept from stays, though its download
/// hasn't begun again since a quit (footage.rs `tidy`: "nor those of a VOD
/// whose video is wanted, which may be about to be kept from one").
#[test]
fn the_footage_of_a_vod_whose_video_is_wanted_stays() {
    let app = TestApp::new();
    let vod = app.add_site_vod("rumble", "r1", "A talk", 60.0);
    section(&app.paths(), vod.id, (0.0, 60.0), Duration::ZERO);
    app.db().set_video_wanted(vod.id, Some(720)).unwrap();
    clear_footage(&app);
    assert_eq!(sections_of(&app, vod.id), [(0.0, 60.0)], "the section was deleted");
    app.db().set_video_wanted(vod.id, None).unwrap();
    clear_footage(&app);
    assert_eq!(sections_of(&app, vod.id), []);
}

/// What a tidying cut short by a quit had still to delete goes at the start,
/// and nothing else in the folder does, however like it it's named
/// (core footage.rs `delete_left_aside`: "plain files named exactly as they
/// name a section's, and nothing else").
#[test]
fn at_the_start_what_a_tidying_left_goes_and_nothing_else() {
    let app = TestApp::new();
    let folder = app.quit();
    let dir = folder.paths().shared().footage();
    std::fs::create_dir_all(&dir).unwrap();
    let left = dir.join(format!("{}.part.gone", footage::section_stem(7, 0.0, 60.0)));
    let others = ["holiday.part.gone", "7-0-60000.part.gone.txt", "7-0-060000.part.gone", "notes.txt"]
        .map(|name| dir.join(name));
    for path in others.iter().chain([&left]) {
        std::fs::write(path, b"x").unwrap();
    }
    let app = TestApp::on(folder);
    eventually("what was left gone", || !left.exists());
    clear_footage(&app);
    let gone: Vec<_> = others.iter().filter(|p| !p.exists()).collect();
    assert!(gone.is_empty(), "not the app's to delete: {gone:?}");
}

/// Fetched video deleted is fetched again when a clip needs it (CHANGELOG.md,
/// 0.5.0: "and fetched again if a clip needs it later").
#[test]
fn fetched_video_deleted_is_fetched_again_when_a_clip_needs_it() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    app.make_clip(vod.id, "1:00", "1:10");
    assert!(!sections_of(&app, vod.id).is_empty(), "the clip's footage wasn't fetched");
    clear_footage(&app);
    assert_eq!(sections_of(&app, vod.id), [], "Delete fetched video kept it");
    let clip = app.make_clip(vod.id, "0:55", "1:15");
    let media = app.clip_media(&clip);
    assert_eq!(media.cut_from.as_ref().map(|(url, _)| url.as_str()), Some(vod.info.url.as_str()), "{media:?}");
    let sections = sections_of(&app, vod.id);
    assert!(sections.iter().any(|&(from, to)| from <= 55.0 && to >= 75.0), "not fetched again: {sections:?}");
}

/// A section no edit uses goes about an hour after its last use, and one
/// used within the hour stays (CHANGELOG.md, 0.5.0: "Video fetched from
/// Kick, Twitch and YouTube for clips and edits is kept only while an edit
/// uses it: the rest is deleted about an hour after its last use";
/// footage.rs's module doc: "Sections no edit uses go about an hour after
/// their last use"). Here at the start's tidying (`Footage::run`: "first,
/// tidies the folder").
#[test]
fn a_section_no_edit_uses_goes_an_hour_after_its_last_use() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let folder = app.quit();
    let paths = folder.paths();
    let over = section(&paths, vod.id, (0.0, 60.0), hour_and(5));
    let within = section(&paths, vod.id, (300.0, 360.0), hour_and(-5));
    let (_app, sweep) = start_tidying(folder);
    eventually("the section unused for over an hour gone", || !over.exists());
    sweep.open();
    assert!(within.exists(), "a section used within the hour went");
}

/// Fetched video an edit uses is kept however long ago it was used, and
/// once no edit uses it, it goes as the rest does (CHANGELOG.md, 0.5.0:
/// "is kept only while an edit uses it"; footage.rs `UNUSED_FOR`: "it's
/// kept only as long as a clip or an edit's work needs it").
#[test]
fn fetched_video_is_kept_only_while_an_edit_uses_it() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let edit = app.edit_of(&[(vod.id, 100.0, 130.0)]);
    let folder = app.quit();
    let paths = folder.paths();
    let used = section(&paths, vod.id, (70.0, 160.0), Duration::from_secs(30 * 86_400));
    let unused = section(&paths, vod.id, (300.0, 360.0), Duration::from_secs(30 * 86_400));
    let (app, sweep) = start_tidying(folder);
    eventually("the section no edit uses gone", || !unused.exists());
    sweep.open();
    assert!(used.exists(), "a section an edit uses went");

    app.invoke("delete_edit", json!({ "id": edit })).unwrap();
    let folder = app.quit();
    // An hour and more on: the sweep's look at it was its last use.
    footage::used_at(&used, SystemTime::now() - hour_and(5));
    let (_app, sweep) = start_tidying(folder);
    eventually("the section no edit uses any more gone", || !used.exists());
    sweep.open();
}

/// What's done with goes after each fetch, not only at the start: a section
/// unused for over an hour, put there after one fetch, is gone once the next
/// ends (footage.rs `Footage::run`: "What's done with goes, after each";
/// `TIDY_EVERY`: "besides after each fetch").
#[test]
fn what_is_done_with_goes_after_each_fetch() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let first = app.edit_of(&[(vod.id, 10.0, 20.0)]);
    let second = app.edit_of(&[(vod.id, 300.0, 310.0)]);
    let (app, sweep) = start_tidying(app.quit());
    app.with_screen();
    open_edit(&app, first);
    // The queue tidies first, then fetches: past this, its start's tidying is done.
    eventually("the first edit's footage fetched", || !fetched(&app, vod.id).is_empty());
    let old = section(&app.paths(), vod.id, (500.0, 560.0), hour_and(5));
    open_edit(&app, second);
    eventually("the second edit's footage fetched", || fetched(&app, vod.id).len() >= 2);
    let gone = !old.exists();
    sweep.open();
    assert!(gone, "a section unused for over an hour is there after a fetch");
}

/// Once a fetch is in, the page's last word on it is that all of its
/// section plays (footage.rs `ensure_as`: "The page's last word on it: all
/// of it plays now, or none of it does"), and the queue tells the page it's
/// in, with no error (footage.rs's module doc: "telling the page how far
/// each is (`footage-progress`) and when it's in (`footage`)").
#[test]
fn a_fetch_in_tells_the_page_all_of_its_section_plays() {
    let app = TestApp::new();
    app.with_screen();
    let vod = a_site_vod(&app);
    // 0:10-0:20 of the VOD: its section is 0:00-0:50 (`footage::MARGIN`).
    open_edit(&app, app.edit_of(&[(vod.id, 10.0, 20.0)]));
    eventually("its footage fetched", || !fetched(&app, vod.id).is_empty());
    assert_eq!(fetched(&app, vod.id)[0]["error"], Value::Null);
    let last = last_progress(&app, vod.id);
    assert_eq!((last["progress"].as_f64(), last["usable"].as_f64()), (Some(1.0), Some(50.0)), "{last}");
}

/// A clip on the clip bar of site VOD `vod`, made, that begins with 1:40 to
/// 2:10 of another VOD, a file here.
fn clip_beginning_with_another(app: &TestApp, vod: &Vod) {
    let other = app.add_video_file("Other.mp4", 600.0);
    let clip = app.make_clip(vod.id, "0:10", "0:20");
    let range =
        json!({ "editId": clip.id, "vodId": other.id, "start": 100.0, "end": 130.0, "title": "Other", "index": 0 });
    app.invoke("add_range_to_edit", range).unwrap();
    let clip = app.made(clip.id);
    assert_eq!((clip.status, clip.vod_id, clip.start), (ClipStatus::Ready, other.id, 100.0), "{:?}", clip.error);
}

/// The player waits for a VOD's own footage where a clip on its bar begins
/// with the same moments of another VOD, rather than play that one's (core
/// footage.rs `clips_beginning_with`: "a clip can begin with another VOD's piece").
#[test]
fn the_player_never_plays_another_vods_footage_from_a_clip_on_the_bar() {
    let app = TestApp::new();
    app.with_screen();
    let vod = a_site_vod(&app);
    clip_beginning_with_another(&app, &vod);
    let edit = app.edit_of(&[(vod.id, 110.0, 120.0)]);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    open_edit(&app, edit);
    let plan = app.invoke("player_plan", json!({ "id": edit })).unwrap();
    begun.open();
    assert_eq!(plan[0]["footage"], false, "the other VOD's: {plan}");
    eventually("its own footage fetched", || !fetched(&app, vod.id).is_empty());
    assert_eq!(fetched(&app, vod.id)[0]["error"], Value::Null);
}

/// An edit's piece is rendered from its own VOD, fetched for it, where a
/// clip on that VOD's bar begins with the same moments of another VOD (core
/// footage.rs `clips_beginning_with`: "a clip can begin with another VOD's piece").
#[test]
fn a_render_never_takes_another_vods_footage_from_a_clip_on_the_bar() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    clip_beginning_with_another(&app, &vod);
    let edit = app.edit_of(&[(vod.id, 110.0, 120.0)]);
    app.invoke("render_edit_now", json!({ "id": edit })).unwrap();
    let video = app.clip_media(&app.made(edit));
    assert_eq!(video.cut_from.map(|(from, _)| from), Some(vod.info.url), "not of its piece's VOD");
}

/// A link where a VOD's details are kept for its fetches isn't taken for
/// ones asked just now: the site is asked, the answer kept in place of the
/// link, and the fetch comes in at the first try (footage.rs `ensure_as`:
/// "A download it no longer serves asks again (`download_or_reprobe`), and
/// so does a link there").
#[test]
fn a_link_where_a_vods_details_are_kept_fails_no_fetch() {
    let app = TestApp::new();
    app.with_screen();
    let vod = a_site_vod(&app);
    let info = app.paths().source_footage_info(vod.id);
    let theirs = Theirs::new();
    if !theirs.linked_at(&info) {
        return;
    }
    open_edit(&app, app.edit_of(&[(vod.id, 10.0, 20.0)]));
    eventually("its footage fetched", || !fetched(&app, vod.id).is_empty());
    assert_eq!(fetched(&app, vod.id)[0]["error"], Value::Null);
    theirs.untouched();
    assert!(!info.is_symlink(), "still a link");
}

/// A fetch that fails tells the page why, and its last word is that none of
/// it plays (footage.rs `Fetched`'s `error`: "Why it couldn't be fetched,
/// if it couldn't"; `ensure_as`: "all of it plays now, or none of it does").
#[test]
fn a_fetch_that_fails_tells_the_page_why_and_that_none_of_it_plays() {
    let app = TestApp::new();
    app.with_screen();
    let vod = a_site_vod(&app);
    app.yt_dlp.refuses(&vod.info.url);
    open_edit(&app, app.edit_of(&[(vod.id, 10.0, 20.0)]));
    eventually("its fetch ended", || !fetched(&app, vod.id).is_empty());
    let error = fetched(&app, vod.id)[0]["error"].clone();
    assert!(error.as_str().is_some_and(|e| !e.is_empty()), "no reason given: {error}");
    let last = last_progress(&app, vod.id);
    assert_eq!((last["progress"].as_f64(), last["usable"].clone()), (Some(0.0), Value::Null), "{last}");
}

/// Footage a site doesn't give is asked of it once each time its edit is
/// opened: not again for the plans the page asks for meanwhile, nor for the
/// one at the news that it failed (footage.rs `Footage::refused`: "not asked
/// for again by that edit (`ask_for`) till it's opened again").
#[test]
fn footage_that_fails_is_tried_once_each_time_its_edit_is_opened() {
    let app = TestApp::new();
    app.with_screen();
    let vod = a_site_vod(&app);
    let other = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0);
    app.yt_dlp.refuses(&vod.info.url);
    let trying = Gate::new();
    app.yt_dlp.holds_details(&trying);
    let edit = app.edit_of(&[(vod.id, 10.0, 20.0)]);
    open_edit(&app, edit);
    trying.reached();
    plan_edit(&app, edit);
    trying.open();
    eventually("its fetch ended", || !fetched(&app, vod.id).is_empty());
    plan_edit(&app, edit);
    queue_through(&app, other.id);
    let heard = fetched(&app, vod.id);
    assert_eq!(heard.len(), 1, "tried again while it was open: {heard:?}");
    assert!(heard[0]["error"].is_string(), "it didn't fail: {heard:?}");
    open_edit(&app, edit);
    eventually("tried again as it's opened again", || fetched(&app, vod.id).len() == 2);
}

/// Footage that failed is asked for again when its edit, still open, is
/// opened again or the user says to try again (player.rs `retry_footage`):
/// the player that has it open isn't opened anew.
#[test]
fn footage_that_failed_is_tried_again_when_the_open_edit_is_asked_to() {
    let app = TestApp::new();
    app.with_screen();
    let vod = a_site_vod(&app);
    app.yt_dlp.refuses(&vod.info.url);
    let edit = app.edit_of(&[(vod.id, 10.0, 20.0)]);
    open_edit(&app, edit);
    eventually("its fetch ended", || fetched(&app, vod.id).len() == 1);
    app.invoke("retry_footage", json!({ "id": edit })).unwrap();
    eventually("tried again", || fetched(&app, vod.id).len() == 2);
}

/// Time goes on by `seconds`, and the queue looks whether it's time to try.
fn later(app: &TestApp, seconds: u64) {
    app.clock().advance(Duration::from_secs(seconds));
    let state = app.state();
    let _waiting = state.footage.waiting.lock().unwrap();
    state.footage.wake.notify_one();
}

/// Without a network an edit's footage isn't given up: it's tried now and
/// then, and comes in by itself once there is one (footage.rs `Away`:
/// "What's to come from it still waits, with its places, rather than fail
/// for a reason that isn't its own").
#[test]
fn without_a_network_footage_waits_and_comes_in_by_itself() {
    let app = TestApp::new();
    app.with_screen();
    let vod = a_site_vod(&app);
    app.yt_dlp.loses_network();
    let edit = app.edit_of(&[(vod.id, 10.0, 20.0)]);
    open_edit(&app, edit);
    eventually("it's tried", || fetched(&app, vod.id).len() == 1);
    let why = fetched(&app, vod.id)[0]["error"].clone();
    assert!(why.as_str().is_some_and(|e| e.starts_with("Couldn't connect.")), "{why}");
    // As the page does at its news: that asks for nothing more.
    plan_edit(&app, edit);
    assert!(app.db().asked(Queue::Footage).unwrap().contains(&edit), "a quit now would lose its place");
    later(&app, 5);
    eventually("it's tried again", || fetched(&app, vod.id).len() == 2);
    app.yt_dlp.finds_network();
    later(&app, 10);
    eventually("it's in", || fetched(&app, vod.id).len() == 3);
    assert_eq!(fetched(&app, vod.id)[2]["error"], Value::Null);
    assert_eq!(sections_of(&app, vod.id).len(), 1);
}

/// The user's word has it tried at once, not once the wait is up (footage.rs
/// `Footage::opened`: "what waits for the network is tried at once").
#[test]
fn footage_that_waits_for_a_network_is_tried_at_once_when_asked() {
    let app = TestApp::new();
    app.with_screen();
    let vod = a_site_vod(&app);
    app.yt_dlp.loses_network();
    let edit = app.edit_of(&[(vod.id, 10.0, 20.0)]);
    open_edit(&app, edit);
    eventually("it's tried", || fetched(&app, vod.id).len() == 1);
    app.yt_dlp.finds_network();
    app.invoke("retry_footage", json!({ "id": edit })).unwrap();
    // (Said twice where the queue took it before the edit asked for it too.)
    eventually("it's in", || fetched(&app, vod.id).len() >= 2);
    assert_eq!(fetched(&app, vod.id)[1]["error"], Value::Null);
}

/// So does the user's word given while a try is under way, if that fails: the
/// next begins at once (footage.rs `Footage::unreached`: "The user's word
/// given during the try (`told`) counts after it"; the clock stands still).
#[test]
fn a_word_during_a_try_without_a_network_has_the_next_at_once() {
    let app = TestApp::new();
    app.with_screen();
    let vod = a_site_vod(&app);
    app.yt_dlp.loses_network();
    let trying = Gate::new();
    app.yt_dlp.holds_details(&trying);
    let edit = app.edit_of(&[(vod.id, 10.0, 20.0)]);
    open_edit(&app, edit);
    trying.reached();
    app.invoke("retry_footage", json!({ "id": edit })).unwrap();
    trying.open();
    eventually("it's tried again", || fetched(&app, vod.id).len() == 2);
    app.yt_dlp.finds_network();
    app.invoke("retry_footage", json!({ "id": edit })).unwrap();
    eventually("it's in", || fetched(&app, vod.id).len() >= 3);
    let failed: Vec<bool> = fetched(&app, vod.id).iter().take(3).map(|f| f["error"].is_string()).collect();
    assert_eq!(failed, [true, true, false]);
}

/// A site that can't be reached is left alone twice as long after each try,
/// to five minutes (footage.rs `FIRST_AWAY`), each stretch of it tried in
/// turn, while another site's goes on; what a removal stopped meanwhile isn't
/// tried again (`Footage::unreached`: "Not if it's no longer asked for").
#[test]
fn a_site_that_cant_be_reached_is_left_alone_longer_each_time() {
    let app = TestApp::new();
    let (away, there) = (a_site_vod(&app).id, app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0).id);
    let (first, second, other): (Ask, Ask, Ask) = ((away, 0.0, 10.0), (away, 20.0, 30.0), (there, 0.0, 10.0));
    let footage = Footage::default();
    footage.ask(&app.db(), vec![first, second], 7);
    let mut now = Instant::now();
    let next = |now| footage.next(&mut footage.waiting.lock().unwrap(), now);
    let waits = [first, second, first, second, first, second, first, second].map(|turn| {
        assert_eq!(next(now), Ok(turn));
        footage.unreached(turn, now);
        let left = next(now).unwrap_err().unwrap();
        now += left;
        left.as_secs()
    });
    assert_eq!(waits, [5, 10, 20, 40, 80, 160, 300, 300]);
    footage.unreached(next(now).unwrap(), now);
    footage.ask(&app.db(), vec![other], 8);
    assert_eq!(next(now), Ok(other), "behind a site that isn't its own");
    now += Duration::from_secs(300);
    let trying = next(now).unwrap();
    footage.stop_vod(away, &[]);
    footage.unreached(trying, now);
    assert_eq!(next(now), Err(None));
}

/// A site there's no way to holds up no other site's footage: what the user
/// asks for of one that's there is tried at once (the clock stands still).
#[test]
fn a_site_that_cant_be_reached_holds_up_no_other_sites_footage() {
    let app = TestApp::new();
    app.with_screen();
    let away = a_site_vod(&app);
    let there = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0);
    app.yt_dlp.cant_reach(&away.info.url);
    open_edit(&app, app.edit_of(&[(away.id, 10.0, 20.0), (away.id, 200.0, 210.0), (away.id, 400.0, 410.0)]));
    eventually("it's tried", || !fetched(&app, away.id).is_empty());
    open_edit(&app, app.edit_of(&[(there.id, 10.0, 20.0)]));
    eventually("the footage of the site that's there is in", || !fetched(&app, there.id).is_empty());
}

/// Something that comes from a site for a clip meanwhile ends the wait for it
/// (footage.rs `Footage::reached`: "what waits for it is tried now"; the
/// clock stands still).
#[test]
fn footage_that_waits_for_its_site_comes_in_once_a_clip_has_reached_it() {
    let app = TestApp::new();
    app.with_screen();
    let vod = a_site_vod(&app);
    let other = app.add_site_vod("twitch", "2901646295", "Day 4", 600.0);
    app.yt_dlp.loses_network();
    open_edit(&app, app.edit_of(&[(vod.id, 10.0, 20.0)]));
    eventually("it's tried", || fetched(&app, vod.id).len() == 1);
    app.yt_dlp.finds_network();
    assert_eq!(app.make_clip(other.id, "0:10", "0:20").status, ClipStatus::Ready);
    eventually("it's in", || fetched(&app, vod.id).len() == 2);
    assert_eq!(fetched(&app, vod.id)[1]["error"], Value::Null);
}

/// With ffmpeg alone kept off the network its site is there: there's no
/// network to wait for, and the footage is given up till it's asked for
/// (footage.rs `Footage::run`: "one that fails then has failed, as any
/// other"). Kept off for a moment only, it comes in.
#[test]
fn footage_ffmpeg_alone_cant_connect_for_isnt_waited_for() {
    let app = TestApp::new();
    app.with_screen();
    let vod = a_site_vod(&app);
    app.yt_dlp.shuts_out_ffmpeg(u32::MAX);
    let edit = app.edit_of(&[(vod.id, 10.0, 20.0)]);
    open_edit(&app, edit);
    eventually("it's tried", || !fetched(&app, vod.id).is_empty());
    assert!(!app.db().asked(Queue::Footage).unwrap().contains(&edit), "still waits for a network that's there");
    app.yt_dlp.shuts_out_ffmpeg(1);
    app.invoke("retry_footage", json!({ "id": edit })).unwrap();
    eventually("it's tried again", || fetched(&app, vod.id).len() == 2);
    assert_eq!(fetched(&app, vod.id)[1]["error"], Value::Null);
}

/// A file on a drive that's away is looked for once each time an edit with
/// it is opened, not over and over (as above: it fails at once, with nothing
/// to wait for).
#[test]
fn a_file_on_a_drive_that_is_away_is_looked_for_once_each_time_its_edit_is_opened() {
    let app = TestApp::new();
    app.with_screen();
    let away = app.add_video_file("Away.mp4", 60.0);
    let other = a_site_vod(&app);
    let edit = app.edit_of(&[(away.id, 0.0, 10.0)]);
    std::fs::remove_dir_all(PathBuf::from(away.source_path.unwrap()).parent().unwrap()).unwrap();
    open_edit(&app, edit);
    eventually("it's looked for", || !fetched(&app, away.id).is_empty());
    plan_edit(&app, edit);
    queue_through(&app, other.id);
    let heard = fetched(&app, away.id);
    assert_eq!(heard.len(), 1, "looked for again while it was open: {heard:?}");
    assert!(heard[0]["error"].as_str().is_some_and(|e| e.contains(NOT_THERE)), "{heard:?}");
}

/// The computer's only ffmpeg is from now one of its system's that checks no
/// certificates, as those before version 9.
fn an_old_ffmpeg(app: &TestApp) -> vodscribe_core::testkit::Ffmpeg {
    std::fs::remove_file(app.ffmpeg.path()).unwrap();
    let system = app.paths().root.with_file_name("system");
    let old = vodscribe_core::testkit::Ffmpeg::at(system.join(format!("ffmpeg{}", std::env::consts::EXE_SUFFIX)));
    old.trusts_anyone();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(old.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    vodscribe_core::testkit::tools::path_for(&app.paths().bin(), std::slice::from_ref(&system));
    old
}

/// Footage isn't read from its site with an ffmpeg that checks no
/// certificates, as a system's before version 9: VODscribe downloads its own
/// for it, and where that can't be had the page hears why (footage.rs
/// `ensure_as`; core tools.rs `ffmpeg_for_links`).
#[test]
fn footage_is_not_read_from_its_site_with_an_ffmpeg_that_checks_no_certificates() {
    let app = TestApp::new();
    app.with_screen();
    let vod = a_site_vod(&app);
    let edit = app.edit_of(&[(vod.id, 10.0, 20.0)]);
    let _old = an_old_ffmpeg(&app);
    // Its own isn't to be had: the test's network has none (404).
    let asked = app.net.records(vodscribe_core::deps::ffmpeg().unwrap().url);
    open_edit(&app, edit);
    eventually("its fetch ended", || !fetched(&app, vod.id).is_empty());
    let error = fetched(&app, vod.id)[0]["error"].clone();
    assert!(error.as_str().is_some_and(|e| e.contains("Couldn't get the ffmpeg")), "{error}");
    assert!(!asked.requests().is_empty(), "VODscribe's own wasn't asked for");
}

/// While VODscribe's own ffmpeg downloads, the page hears how far it is,
/// whatever waits for it: an edit's footage, a clip, a VOD played as its video
/// comes in, a stretch to transcribe. Then it hears that's over, here as the
/// connection broke: the edit and the clip say so, the other two take their
/// way without it, and each that's asked after goes on from what the one
/// before had (setup.rs `ffmpeg_coming`; core deps.rs `install_missing`: "from
/// before its server answers …, then None once it's over, however it ended").
#[test]
fn what_waits_for_vodscribes_own_ffmpeg_hears_how_far_it_is_and_goes_on_once_it_failed() {
    let app = TestApp::new();
    app.with_screen();
    let vod = a_site_vod(&app);
    let film = app.add_site_vod("rumble", "r1", "A talk", 60.0);
    let edit = app.edit_of(&[(vod.id, 10.0, 20.0)]);
    let _old = an_old_ffmpeg(&app);
    let own = vodscribe_core::deps::ffmpeg().unwrap();
    // Each connection breaks once a 40th of it more is in.
    let piece = own.size as usize / 40;
    app.net.replies(own.url, move |request| {
        let had = request.header("Range").map_or(0, |r| r["bytes=".len()..r.len() - 1].parse().unwrap());
        Some(Reply::ranged(&vec![0; had + piece], request))
    });
    let asked = app.net.records(own.url);
    let (mut before, mut had) = (0, 0.0);
    // What the page heard since the last way, told till it's over.
    let mut told = |way: &str| {
        let since = || app.heard("ffmpeg-progress").split_off(before);
        eventually(way, || since().last() == Some(&Value::Null));
        let told = since();
        let far: Vec<f64> = told.iter().filter_map(Value::as_f64).collect();
        assert!(far.len() > 1 && far.is_sorted() && far.len() + 1 == told.len(), "{way}: {told:?}");
        let percent = |far: f64| (far * 100.0) as u32;
        assert_eq!(percent(far[0]), percent(had), "{way}: {told:?}");
        (before, had) = (before + told.len(), far[far.len() - 1]);
    };
    let why = "Couldn't get the ffmpeg that VODscribe downloads video with: A download ended before it was whole";
    open_edit(&app, edit);
    eventually("the edit's fetch over", || !fetched(&app, vod.id).is_empty());
    let error = fetched(&app, vod.id)[0]["error"].clone();
    assert!(error.as_str().is_some_and(|e| e.starts_with(why)), "{error}");
    told("an edit's footage");
    // The same stretch clipped again tries again.
    for _ in 0..2 {
        let error = app.make_clip(vod.id, "1:00", "1:10").error;
        assert!(error.as_deref().is_some_and(|e| e.starts_with(why)), "{error:?}");
        told("a clip");
    }
    app.invoke("keep_video", json!({ "id": film.id })).unwrap();
    eventually("the VOD's video kept, downloaded whole", || app.db().vod(film.id).unwrap().unwrap().media);
    told("a VOD played as it comes in");
    app.awaits_model();
    app.invoke("transcribe_stretch", json!({ "vodId": vod.id, "start": 100.0, "end": 130.0 })).unwrap();
    told("a stretch to transcribe");
    assert_eq!(asked.requests().len(), 5);
}

/// A VOD's frame at a moment comes from its footage here, a JPEG; none of
/// that moment here (past a section's end, before its first keyframe) is
/// no frame (footage.rs `vod_frame`: "The frame of VOD `vod_id` at `at`
/// seconds, a JPEG `width` wide ..., from its footage here; empty if
/// there's none of that moment yet"; core footage.rs `KEYFRAME_GAP`).
#[test]
fn a_vods_frame_comes_from_its_footage_here_or_is_none() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    assert_eq!(vod_frame(&app, vod.id, 20.0), b"", "none fetched yet");
    let paths = app.paths();
    section(&paths, vod.id, (0.0, 60.0), Duration::ZERO);
    section(&paths, vod.id, (100.0, 160.0), Duration::ZERO);
    assert!(is_jpeg(&vod_frame(&app, vod.id, 20.0)), "no frame of 0:20 from its section");
    assert!(is_jpeg(&vod_frame(&app, vod.id, 130.0)), "no frame of 2:10 from its section");
    assert_eq!(vod_frame(&app, vod.id, 80.0), b"", "1:20 isn't here");
    assert_eq!(vod_frame(&app, vod.id, 105.0), b"", "before the section's first keyframe");
}

/// A file's frame comes from the file itself (footage.rs `vod_frame`: "from
/// its footage here"; core footage.rs's module doc: "First the VOD's own
/// file, where it plays from one here (a file on this computer ...)").
#[test]
fn a_files_frame_comes_from_the_file() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    assert!(is_jpeg(&vod_frame(&app, vod.id, 30.0)));
}

/// An edit whose video is on a drive that doesn't answer opens after a
/// moment, the video taken for away, and the app quits (core looks.rs:
/// "Here it's waited for only so long"): neither waits till it answers.
#[test]
fn a_drive_that_doesnt_answer_holds_up_neither_an_edit_nor_the_quit() {
    let app = TestApp::new();
    let vod = app.add_video_file("Day 3.mp4", 60.0);
    let edit = app.edit_of(&[(vod.id, 10.0, 20.0)]);
    let answers = Gate::new();
    hold_at(At::Look, Path::new(&vod.source_path.unwrap()), &answers);
    let handle = app.handle().clone();
    let opening =
        std::thread::spawn(move || tauri::async_runtime::block_on(crate::edits::get_edit(handle, edit)).is_ok());
    // The drive's asked, and the library held till it answers.
    answers.reached();
    let handle = app.handle().clone();
    let quitting = std::thread::spawn(move || crate::quit(&handle));
    crate::testkit::checked_then(
        || {
            eventually("the edit is open", || opening.is_finished());
            eventually("the app has quit", || quitting.is_finished());
        },
        || answers.open(),
    );
    assert!(opening.join().unwrap(), "the edit didn't open");
    quitting.join().unwrap();
}

/// The page hears how far a fetch is while it downloads, not only once it's
/// over (footage.rs's module doc: "telling the page how far each is
/// (`footage-progress`)"; `Fetching`'s `progress`: "a guess from what's
/// downloaded").
#[test]
fn the_page_hears_how_far_a_fetch_is_as_it_downloads() {
    let app = TestApp::new();
    app.with_screen();
    let vod = a_site_vod(&app);
    let halfway = Gate::new();
    app.yt_dlp.holds_at(0.5, &halfway);
    open_edit(&app, app.edit_of(&[(vod.id, 10.0, 20.0)]));
    halfway.reached();
    let partway = |p: &Value| p["vod_id"] == vod.id && p["progress"].as_f64().is_some_and(|p| p > 0.0 && p < 1.0);
    eventually("how far it is heard", || app.heard("footage-progress").iter().any(partway));
    halfway.open();
    eventually("its footage fetched", || !fetched(&app, vod.id).is_empty());
}

/// "Keep video" on a VOD of ten minutes from a site without its own player,
/// whose video comes as one section that plays as it's in (videos.rs
/// `stream_then_keep`), its download held at `begun`; the VOD, and its part file.
fn a_video_coming_as_a_section(app: &TestApp, begun: &Gate) -> (Vod, PathBuf) {
    let vod = app.add_site_vod("rumble", "r1", "A talk", 600.0);
    app.yt_dlp.holds(begun);
    app.invoke("keep_video", json!({ "id": vod.id })).unwrap();
    begun.reached();
    let part = part_file(&app.paths().work(), &format!("footage-{}", footage::section_stem(vod.id, 0.0, 600.0)));
    (vod, part.expect("its part file"))
}

/// A cluster of a Matroska file, as ffmpeg writes one whole: a frame of
/// track 1 at second `at`.
fn cluster(at: u32) -> Vec<u8> {
    let mut cluster = vec![0x1f, 0x43, 0xb6, 0x75, 0x8c, 0xe7, 0x84];
    cluster.extend((at * 1000).to_be_bytes());
    cluster.extend([0xa3, 0x84, 0x81, 0, 0, 0x80]);
    cluster
}

/// A Matroska file still being written, a cluster in it at each of `seconds`.
fn being_written(seconds: &[u32]) -> Vec<u8> {
    let mut file = vec![0x1a, 0x45, 0xdf, 0xa3, 0x80, 0x18, 0x53, 0x80, 0x67, 0x01];
    file.extend([0xff; 7]);
    file.extend(seconds.iter().flat_map(|&at| cluster(at)));
    file
}

/// How far a section being downloaded can play is read on from the look
/// before, not from the file's start again: a long VOD's file is many GB,
/// looked at twice a second (core mkv.rs `Reading`: "each look at how far
/// it's whole (`written`) reads on from the last whole cluster of the look
/// before"). Here the first cluster is gone from the file once it's read.
#[test]
fn how_far_a_download_can_play_is_read_on_from_the_look_before() {
    let app = TestApp::new();
    let begun = Gate::new();
    let (vod, part) = a_video_coming_as_a_section(&app, &begun);
    std::fs::write(&part, being_written(&[0, 100, 200])).unwrap();
    let plays_to = |to: f64| app.heard("footage-progress").iter().any(|p| p["vod_id"] == vod.id && p["usable"] == to);
    eventually("what's in plays", || plays_to(199.0));
    // In place, as a download writes: a file begun again is read from its start.
    let mut file = std::fs::File::options().write(true).open(&part).unwrap();
    file.seek(SeekFrom::Start(being_written(&[]).len() as u64)).unwrap();
    file.write_all(&vec![0; cluster(0).len()]).unwrap();
    file.seek(SeekFrom::End(0)).unwrap();
    file.write_all(&cluster(300)).unwrap();
    eventually("what came since plays", || plays_to(299.0));
    begun.open();
}

/// A clip of a VOD whose video is downloading is cut once its stretch is in,
/// not once all of the video is (footage.rs `ensure_once_in`: "behind
/// another download it waits only till its footage is in of that one";
/// CHANGELOG.md, 0.7.4 Fixes: "Clips no longer wait for nothing."). The fake
/// ffmpeg reads no URL, which footage still downloading is read through
/// (`served`), so what it's asked is looked at, not the clip.
#[test]
fn a_clip_of_a_video_downloading_is_cut_once_its_stretch_is_in() {
    let app = TestApp::new();
    let begun = Gate::new();
    let (vod, part) = a_video_coming_as_a_section(&app, &begun);
    let clip = app.add_clip(vod.id, "1:40", "1:50").unwrap();
    eventually("the clip being made", || app.clip(clip.id).is_some_and(|c| c.status == ClipStatus::Cutting));
    let cut = || app.ffmpeg.runs().iter().flatten().any(|arg| arg.starts_with("http://127.0.0.1:"));
    let to = |second: f64| app.heard("footage-progress").iter().any(|p| p["usable"] == second);
    std::fs::write(&part, being_written(&[0, 50, 105])).unwrap();
    eventually("some of its stretch in", || to(104.0));
    assert!(!cut(), "cut before all of its stretch was in");
    std::fs::write(&part, being_written(&[0, 50, 105, 180])).unwrap();
    // The download still held.
    eventually("the clip cut from what's in", cut);
    begun.open();
}

/// A clip being cut from a video still downloading is made though that
/// download is stopped meanwhile, from a section of its own (footage.rs
/// `went`: "Whatever ffmpeg made of it is to be made again").
#[test]
fn a_clip_of_a_video_whose_download_stops_as_its_cut_is_made() {
    let app = TestApp::new();
    let (vod, cutting) = a_cut_from_a_video_coming(&app, |vod| {
        app.add_clip(vod, "1:40", "1:50").unwrap();
    });
    stopped_while_cutting(&app, vod.id, &cutting);
    let clip = app.db().clips(vod.id).unwrap()[0].id;
    let clip = app.made(clip);
    assert_eq!((clip.status, clip.error.as_deref()), (ClipStatus::Ready, None));
}

/// Removed with its video, a VOD has what an edit uses of it kept though the
/// download that's cut from stops meanwhile, here a clip's as it's canceled
/// (vods.rs `realize`: "Cut from a download that went meanwhile: made again").
#[test]
fn what_an_edit_uses_is_kept_though_the_download_its_cut_from_stops() {
    let app = TestApp::new();
    let vod = app.add_site_vod("rumble", "r1", "A talk", 600.0);
    app.edit_of(&[(vod.id, 110.0, 120.0)]);
    let (begun, cutting) = (Gate::new(), Gate::new());
    app.ffmpeg.holds_served(&cutting);
    app.yt_dlp.holds(&begun);
    let clip = app.add_clip(vod.id, "1:40", "3:20").unwrap();
    begun.reached();
    let part = work_files_of(&app, vod.id).into_iter().find(|name| name.to_string_lossy().ends_with(".part"));
    let part = app.paths().work().join(part.expect("its part file"));
    std::fs::write(&part, being_written(&[0, 50, 95])).unwrap();
    let (handle, id) = (app.handle().clone(), vod.id);
    let removal = std::thread::spawn(move || {
        tauri::async_runtime::block_on(crate::vods::delete_vod(handle.clone(), handle.state(), id, Some(true), None))
    });
    cutting.reached();
    // What's fetched after it isn't held.
    app.yt_dlp.holds(&Gate::opened());
    app.invoke("cancel_job", json!({ "kind": "clip", "id": clip.id })).unwrap();
    eventually("what was in of it gone", || work_files_of(&app, vod.id).is_empty());
    cutting.open();
    assert_eq!(removal.join().unwrap(), Ok(None), "why it couldn't be removed");
}

/// A VOD's video coming as a section, held with three minutes of it in, and
/// what `asks` of the VOD being cut from that: the VOD, and the gate its cut waits at.
fn a_cut_from_a_video_coming(app: &TestApp, asks: impl FnOnce(i64)) -> (Vod, Gate) {
    let cutting = Gate::new();
    app.ffmpeg.holds_served(&cutting);
    let (vod, part) = a_video_coming_as_a_section(app, &Gate::new());
    std::fs::write(&part, being_written(&[0, 50, 105, 180])).unwrap();
    asks(vod.id);
    cutting.reached();
    (vod, cutting)
}

/// VOD `id`'s video download stopped, with the cut from it at `cutting`,
/// which goes on once what was in of it is gone. Later downloads aren't held.
fn stopped_while_cutting(app: &TestApp, id: i64, cutting: &Gate) {
    app.yt_dlp.holds(&Gate::opened());
    app.invoke("stop_video", json!({ "id": id })).unwrap();
    eventually("what was in of it gone", || work_files_of(app, id).is_empty());
    cutting.open();
}

/// Removing a VOD stops its footage downloading and what of it waits, and
/// that's no failure; what was downloaded of it goes (footage.rs
/// `Footage::stop_vod`: "Stops fetching VOD `vod_id`'s footage (it's being
/// removed): what's waiting, and the download under way"; `Footage::run`:
/// "Stopped (the VOD removed) is no failure"; `ensure_as`: "Whatever was
/// downloaded goes, done or not"; CHANGELOG.md, 0.4.0 Fixes: "Removing a
/// VOD, or deleting its downloaded video, didn't stop what was still using
/// it.").
#[test]
fn removing_a_vod_stops_its_footage_downloading_and_waiting() {
    let app = TestApp::new();
    app.with_screen();
    let vod = a_site_vod(&app);
    let other = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0);
    // Two stretches far apart: one downloading, one waiting its turn.
    let edit = app.edit_of(&[(vod.id, 10.0, 20.0), (vod.id, 300.0, 310.0)]);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    open_edit(&app, edit);
    begun.reached();
    app.invoke("delete_edit", json!({ "id": edit })).unwrap();
    app.invoke("delete_vod", json!({ "id": vod.id })).unwrap();
    begun.open();
    queue_through(&app, other.id);
    let heard = fetched(&app, vod.id);
    assert_eq!(heard.len(), 1, "what waited was fetched too: {heard:?}");
    assert_eq!(heard[0]["error"], Value::Null, "stopped is no failure");
    let left = work_files_of(&app, vod.id);
    assert!(left.is_empty(), "what was downloaded stayed: {left:?}");
}

/// Repair stops an edit's footage downloading, and what of it waits, rather
/// than wait for it: nothing in the app shows it or stops it, and a yt-dlp
/// that hangs, as this one does, would keep Repair from putting it right
/// (setup.rs `clear_cache`; footage.rs `Footage::let_go`). It's no failure,
/// so the edit asks for it again.
#[test]
fn repair_stops_an_edits_footage_downloading_and_waiting() {
    let app = TestApp::new();
    app.with_screen();
    let vod = a_site_vod(&app);
    let edit = app.edit_of(&[(vod.id, 10.0, 20.0), (vod.id, 300.0, 310.0)]);
    let hung = Gate::new();
    app.yt_dlp.holds(&hung);
    open_edit(&app, edit);
    hung.reached();
    app.invoke("clear_cache", json!({})).unwrap();
    assert!(!app.yt_dlp.path().is_file(), "the tools are still there");
    eventually("the page told", || !fetched(&app, vod.id).is_empty());
    let heard = fetched(&app, vod.id);
    assert_eq!(heard.len(), 1, "what waited was fetched too: {heard:?}");
    assert_eq!(heard[0]["error"], Value::Null, "stopped is no failure");
    let left = work_files_of(&app, vod.id);
    assert!(left.is_empty(), "what was downloaded stayed: {left:?}");
}

/// Removing a VOD leaves the footage an edit still uses downloading, what of
/// it is under way and what waits; what only a deleted edit asked for stops
/// (footage.rs `Footage::stop_vod`: "A stretch with some of `used` in it ...
/// carries on"; vods.rs `delete_vod`: "what they show of it carries on
/// downloading: its footage").
#[test]
fn removing_a_vod_leaves_the_footage_an_edit_still_uses_downloading() {
    let app = TestApp::new();
    app.with_screen();
    let vod = a_site_vod(&app);
    let other = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0);
    let kept = app.edit_of(&[(vod.id, 10.0, 20.0), (vod.id, 300.0, 310.0)]);
    let deleted = app.edit_of(&[(vod.id, 450.0, 460.0)]);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    open_edit(&app, kept);
    begun.reached();
    open_edit(&app, deleted);
    app.invoke("delete_edit", json!({ "id": deleted })).unwrap();
    app.invoke("delete_vod", json!({ "id": vod.id })).unwrap();
    begun.open();
    queue_through(&app, other.id);
    let heard = fetched(&app, vod.id);
    assert!(heard.iter().all(|f| f["error"].is_null()), "a fetch failed: {heard:?}");
    let sections = sections_of(&app, vod.id);
    let here = |from: f64, to: f64| sections.iter().any(|&(a, b)| a <= from && b >= to);
    assert!(here(10.0, 20.0), "the download under way stopped: {sections:?}");
    assert!(here(300.0, 310.0), "what waited wasn't fetched: {sections:?}");
    assert!(!here(450.0, 460.0), "what nothing uses was fetched: {sections:?}");
}

/// Removing a VOD with its video, without what edits use of it kept
/// (`anyway`), stops all its footage downloading, an edit's too: its pieces
/// are holes from then on (vods.rs `delete_vod`: "With `anyway` too, it's
/// erased without that: the pieces other clips have of it are holes").
#[test]
fn removing_a_vod_with_its_video_anyway_stops_an_edits_footage_too() {
    let app = TestApp::new();
    app.with_screen();
    let vod = a_site_vod(&app);
    let other = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    open_edit(&app, app.edit_of(&[(vod.id, 10.0, 20.0), (vod.id, 300.0, 310.0)]));
    begun.reached();
    app.invoke("delete_vod", json!({ "id": vod.id, "deleteVideo": true, "anyway": true })).unwrap();
    begun.open();
    queue_through(&app, other.id);
    let heard = fetched(&app, vod.id);
    assert_eq!(heard.len(), 1, "what waited was fetched too: {heard:?}");
    assert_eq!(heard[0]["error"], Value::Null, "stopped is no failure");
    assert_eq!(sections_of(&app, vod.id), [], "its footage is here");
}

/// A clip whose footage another download is fetching waits behind it and is
/// made once it's in (footage.rs `ensure_as`: "behind another download (the
/// queue's, for an edit playing). Stoppable.").
#[test]
fn a_clip_behind_the_queues_download_is_made_once_it_is_in() {
    let app = TestApp::new();
    app.with_screen();
    let vod = a_site_vod(&app);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    open_edit(&app, app.edit_of(&[(vod.id, 10.0, 20.0)]));
    begun.reached();
    let clip = app.add_clip(vod.id, "0:12", "0:18").unwrap();
    eventually("the clip being made", || app.clip(clip.id).is_some_and(|c| c.status == ClipStatus::Cutting));
    begun.open();
    let clip = app.made(clip.id);
    assert_eq!((clip.status, clip.error.as_deref()), (ClipStatus::Ready, None));
}

/// A clip waiting behind another download can be canceled meanwhile, and
/// says so without waiting for that download (footage.rs `ensure_as`:
/// "Behind another download ..., stoppable"; CHANGELOG.md, 0.7.1: "A
/// canceled clip or edit says so.").
#[test]
fn a_clip_behind_the_queues_download_can_be_canceled_meanwhile() {
    let app = TestApp::new();
    app.with_screen();
    let vod = a_site_vod(&app);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    open_edit(&app, app.edit_of(&[(vod.id, 10.0, 20.0)]));
    begun.reached();
    let clip = app.add_clip(vod.id, "0:12", "0:18").unwrap();
    eventually("the clip being made", || app.clip(clip.id).is_some_and(|c| c.status == ClipStatus::Cutting));
    app.invoke("cancel_job", json!({ "kind": "clip", "id": clip.id })).unwrap();
    // The queue's download still held.
    let clip = app.made(clip.id);
    begun.open();
    assert_eq!((clip.status, clip.error.as_deref()), (ClipStatus::Error, Some(crate::clips::CANCELED)));
}

/// A clip canceled while its footage downloads leaves nothing of that
/// download behind (footage.rs `ensure_as`: "Whatever was downloaded goes,
/// done or not; unless the app is quitting").
#[test]
fn a_download_stopped_partway_leaves_nothing_behind() {
    let app = TestApp::new();
    let vod = a_site_vod(&app);
    let halfway = Gate::new();
    app.yt_dlp.holds_at(0.5, &halfway);
    let clip = app.add_clip(vod.id, "1:00", "1:10").unwrap();
    halfway.reached();
    assert!(!work_files_of(&app, vod.id).is_empty(), "nothing of it downloading");
    app.invoke("cancel_job", json!({ "kind": "clip", "id": clip.id })).unwrap();
    halfway.open();
    assert_eq!(app.made(clip.id).error.as_deref(), Some(crate::clips::CANCELED));
    assert_eq!(work_files_of(&app, vod.id), Vec::<std::ffi::OsString>::new(), "what was downloaded stayed");
}

/// At the first start after an older version, which kept no order, the
/// edits with a piece in a section its quit left downloading have their
/// footage asked for again; an edit whose piece only meets that section's
/// end doesn't (footage.rs `left_unfinished`: "the footage lacking of each
/// edit with a piece in a section that was downloading (`left`), which a
/// version before the asked order left"; CHANGELOG.md, 0.7.4: "Unfinished
/// work resumes after a restart.").
#[test]
fn after_an_older_versions_quit_only_edits_in_the_section_left_downloading_fetch_again() {
    let app = TestApp::new();
    app.with_screen();
    let vod = a_site_vod(&app);
    let other = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0);
    // 1:00-1:30: its section is 0:30-2:00 (`footage::MARGIN`).
    let left = app.edit_of(&[(vod.id, 60.0, 90.0)]);
    // From where that section ends.
    app.edit_of(&[(vod.id, 120.0, 150.0)]);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    open_edit(&app, left);
    begun.reached();
    let folder = app.quit();
    // As an older version left it: the edit it was asked for isn't said.
    let conn = beside(&folder.paths().db());
    assert_eq!(conn.execute("DELETE FROM asked WHERE queue = 'footage'", []).unwrap(), 1);
    drop(conn);
    let app = TestApp::on(folder);
    app.with_screen();
    eventually("the left section downloaded again", || !fetched(&app, vod.id).is_empty());
    queue_through(&app, other.id);
    let froms: Vec<f64> = app
        .heard("footage-progress")
        .iter()
        .filter(|p| p["vod_id"] == vod.id)
        .filter_map(|p| p["from"].as_f64())
        .collect();
    assert!(froms.iter().all(|&from| from == 30.0), "another section of it fetched: {froms:?}");
}

/// One stretch of an edit's footage failing doesn't lose the edit's place
/// for the others: one still waiting when the app quits is fetched at the
/// next start (footage.rs `Footage::over`: "it keeps it while another of its
/// stretches waits"). The one under way at the quit is no longer the edit's,
/// so nothing but its place has the edit's footage asked for again.
#[test]
fn footage_waiting_at_a_quit_is_fetched_at_the_next_start_though_another_of_its_edit_failed() {
    let app = TestApp::new();
    app.with_screen();
    let refused = a_site_vod(&app);
    let held = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0);
    let waiting = app.add_site_vod("kick", "k1", "Day 4", 600.0);
    app.yt_dlp.refuses(&refused.info.url);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    let edit = app.edit_of(&[(refused.id, 10.0, 20.0), (held.id, 10.0, 20.0), (waiting.id, 10.0, 20.0)]);
    open_edit(&app, edit);
    eventually("the first fetch ended", || !fetched(&app, refused.id).is_empty());
    assert!(fetched(&app, refused.id)[0]["error"].is_string(), "the first fetch didn't fail");
    begun.reached();
    {
        let db = app.db();
        let piece = db.edit_pieces(edit).unwrap().into_iter().find(|p| p.vod_id == held.id).unwrap();
        db.remove_piece(piece.id).unwrap();
    }
    let app = TestApp::on(app.quit());
    eventually("the footage that waited fetched", || !fetched(&app, waiting.id).is_empty());
    assert_eq!(fetched(&app, waiting.id)[0]["error"], Value::Null);
}

/// Once the last of an edit's fetches is over, one of them having failed,
/// its place goes: what failed isn't asked for again at each start
/// (footage.rs `Footage::over`: "loses it with the last if any of them
/// failed").
#[test]
fn an_edit_with_a_failed_fetch_loses_its_place_once_the_rest_are_in() {
    let app = TestApp::new();
    app.with_screen();
    let refused = a_site_vod(&app);
    let other = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0);
    app.yt_dlp.refuses(&refused.info.url);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    let edit = app.edit_of(&[(refused.id, 10.0, 20.0), (other.id, 10.0, 20.0)]);
    open_edit(&app, edit);
    begun.reached();
    assert!(app.db().is_asked(Queue::Footage, edit).unwrap(), "its place gone with one still downloading");
    begun.open();
    eventually("the other's footage fetched", || !fetched(&app, other.id).is_empty());
    assert!(!app.db().is_asked(Queue::Footage, edit).unwrap(), "asked for again at the next start");
}

/// So does it where the rest is no longer to come, its VOD removed (footage.rs
/// `Footage::stop_vod`: "The edits with none left to come and one that failed
/// before: their places go").
#[test]
fn an_edit_with_a_failed_fetch_loses_its_place_as_the_rest_is_removed() {
    let app = TestApp::new();
    app.with_screen();
    let refused = a_site_vod(&app);
    let other = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0);
    app.yt_dlp.refuses(&refused.info.url);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    let edit = app.edit_of(&[(refused.id, 10.0, 20.0), (other.id, 10.0, 20.0)]);
    open_edit(&app, edit);
    begun.reached();
    assert!(app.db().is_asked(Queue::Footage, edit).unwrap(), "its place gone with one still downloading");
    let gone = json!({ "id": other.id, "deleteVideo": true, "anyway": true });
    app.invoke("delete_vod", gone).unwrap();
    let asked = app.db().is_asked(Queue::Footage, edit).unwrap();
    begun.open();
    assert!(!asked, "what failed is asked for again at the next start");
}

/// An edit that needs footage already waiting for another edit has a place
/// of its own: the other edit deleted, then a quit, it's still fetched at
/// the next start (footage.rs `Footage::ask`: "whether any was new: not
/// waiting, or not asked for this edit").
#[test]
fn footage_waiting_for_two_edits_is_fetched_at_the_next_start_though_the_first_is_deleted() {
    let app = TestApp::new();
    app.with_screen();
    let vod = a_site_vod(&app);
    let held = app.add_site_vod("youtube", "noa29qsTc4g", "A talk", 600.0);
    let begun = Gate::new();
    app.yt_dlp.holds(&begun);
    open_edit(&app, app.edit_of(&[(held.id, 10.0, 20.0)]));
    begun.reached();
    let first = app.edit_of(&[(vod.id, 10.0, 20.0)]);
    open_edit(&app, first);
    open_edit(&app, app.edit_of(&[(vod.id, 10.0, 20.0)]));
    app.invoke("delete_edit", json!({ "id": first })).unwrap();
    let app = TestApp::on(app.quit());
    eventually("the footage the second edit needs fetched", || !fetched(&app, vod.id).is_empty());
    assert_eq!(fetched(&app, vod.id)[0]["error"], Value::Null);
}

/// A section done with (its VOD's video kept from it) while the player
/// still reads it, as it does for a moment after `player::refile`, or the
/// preview's decoder longer: deleted, or else gone at the next tidying
/// (footage.rs `drop_section`: "Then it's dated as unused for long, so the
/// next tidying (within `TIDY_EVERY`) deletes it").
#[test]
fn a_section_still_read_goes_at_the_next_tidying_if_not_now() {
    let dir = std::env::temp_dir().join(format!("vodscribe-drop-section-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{}.mkv", footage::section_stem(7, 0.0, 60.0)));
    std::fs::write(&path, b"section").unwrap();
    let held = crate::open_as_ffmpeg(&path);
    drop_section(&path);
    let left = path.is_file();
    // The player lets go; then the next tidying, as `tidy` does it.
    drop(held);
    footage::tidy(&dir, UNUSED_FOR, u64::MAX, |_| false);
    let still = path.is_file();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!still, "left after the next tidying (deleted now: {})", !left);
}

/// A stretch let go of as it's asked for again is fetched for whoever asks:
/// an ask isn't let in partway, which left a download nobody waited for
/// (footage.rs `stop`: "All at once").
#[test]
fn a_stretch_let_go_of_isnt_asked_for_partway() {
    let footage = Footage::default();
    let db = Db::open(Path::new(":memory:")).unwrap();
    let stretch = (1, 0.0, 30.0);
    assert!(footage.ask(&db, vec![stretch], 7));
    let looks = std::cell::Cell::new(0);
    let stopped = footage.stop(|ask| {
        looks.set(looks.get() + 1);
        assert!(footage.waiting.try_lock().is_err(), "an ask could come in at look {}", looks.get());
        *ask == stretch
    });
    assert_eq!((stopped, looks.get()), (vec![(stretch, 7)], 2), "where it waits, and who for");
    assert!(footage.ask(&db, vec![stretch], 7), "asked for anew");
    assert_eq!(footage.waiting.lock().unwrap().len(), 1);
    assert_eq!(footage.askers.lock().unwrap().len(), 1);
}

/// Ten minutes of a VOD from a site without its own player.
fn a_talk(app: &TestApp, id: &str) -> Vod {
    app.add_site_vod("peertube", id, "A talk", 600.0)
}

/// Play pressed on VOD `id`, the note before its download still open, on a
/// thread of its own: its site asked ahead.
fn asks_ahead(app: &TestApp, id: i64) -> std::thread::JoinHandle<()> {
    let handle = app.handle().clone();
    std::thread::spawn(move || tauri::async_runtime::block_on(look_ahead(handle, id)))
}

/// Waits till VOD `id`'s video is kept.
fn kept(app: &TestApp, id: i64) {
    eventually("its video kept", || app.db().vod(id).unwrap().unwrap().media);
}

/// What VOD `vod`'s site said of it as it was added, `age` ago
/// (`Paths::source_info`).
fn said_when_added(app: &TestApp, vod: &Vod, age: Duration) {
    let info = app.paths().source_info(vod.id);
    let said = yt_dlp::details("peertube", &vod.info.platform_id, &vod.info.url, "A talk", 600.0);
    std::fs::create_dir_all(app.paths().work()).unwrap();
    std::fs::write(&info, said.to_string()).unwrap();
    std::fs::File::options().write(true).open(&info).unwrap().set_modified(SystemTime::now() - age).unwrap();
}

/// A VOD just added, played: its download begins with what its site said
/// when it was added, asking nothing again (footage.rs `known`: "or else as
/// said when it was added"). Here any look-up would never be answered.
#[test]
fn a_vod_just_added_downloads_without_asking_its_site_again() {
    let app = TestApp::new();
    let vod = a_talk(&app, "talk-1");
    said_when_added(&app, &vod, Duration::from_secs(60));
    app.yt_dlp.holds_details(&Gate::new());
    app.invoke("look_ahead", json!({ "id": vod.id })).unwrap();
    app.invoke("keep_video", json!({ "id": vod.id })).unwrap();
    kept(&app, vod.id);
}

/// What its site said when it was added serves for as long as it would kept
/// for its sections, from when it was said, not from when it's first used
/// (footage.rs `known`: "as old as it is"; `INFO_FOR`: twenty minutes).
#[test]
fn what_a_site_said_when_a_vod_was_added_gets_old() {
    let app = TestApp::new();
    let (recent, old) = (a_talk(&app, "talk-1"), a_talk(&app, "talk-2"));
    said_when_added(&app, &recent, Duration::from_secs(15 * 60));
    said_when_added(&app, &old, Duration::from_secs(25 * 60));
    let age = |vod: &Vod| {
        app.invoke("look_ahead", json!({ "id": vod.id })).unwrap();
        let info = app.paths().source_footage_info(vod.id);
        std::fs::metadata(info).unwrap().modified().unwrap().elapsed().unwrap_or_default()
    };
    assert!(age(&recent) >= Duration::from_secs(14 * 60), "as old as when it was said");
    assert!(age(&old) < Duration::from_secs(10 * 60), "asked anew");
}

/// A download its site refuses drops what it said, so the next asks afresh:
/// what it said when the VOD was added too, or it would be used again
/// (footage.rs `ensure_as`: "Failed (not stopped), the next asks the site
/// afresh").
#[test]
fn a_download_that_fails_drops_what_the_site_said_when_the_vod_was_added() {
    let app = TestApp::new();
    let vod = a_talk(&app, "talk-1");
    said_when_added(&app, &vod, Duration::from_secs(60));
    app.yt_dlp.refuses(&vod.info.url);
    let no = AtomicBool::new(false);
    ensure(app.handle(), vod.id, 0.0, 10.0, &no, &|_| {}).unwrap_err();
    assert!(!app.paths().source_info(vod.id).exists());
    assert!(!app.paths().source_footage_info(vod.id).exists());
}

/// Play pressed on a VOD from a site without its own player asks its site
/// about it while the note before the download is read, so once that's
/// answered the download begins at once, asking nothing again (footage.rs
/// `look_ahead`: "`ensure_as` finds the answer"): here any look-up after the
/// first would never be answered.
#[test]
fn a_site_asked_while_the_note_is_read_is_not_asked_again_by_the_download() {
    let app = TestApp::new();
    let vod = a_talk(&app, "talk-1");
    app.invoke("look_ahead", json!({ "id": vod.id })).unwrap();
    assert!(app.paths().source_footage_info(vod.id).is_file());
    app.yt_dlp.holds_details(&Gate::new());
    app.invoke("keep_video", json!({ "id": vod.id })).unwrap();
    kept(&app, vod.id);
}

/// The note answered while the site is still being asked: the download waits
/// for that answer rather than asking a second time (footage.rs
/// `look_ahead`: "or waits for the one under way"), and other footage
/// downloads meanwhile (`ensure_as`: "waited for here, as others download
/// meanwhile").
#[test]
fn a_download_waits_for_a_look_up_under_way_and_holds_up_no_other() {
    let app = TestApp::new();
    let (vod, other) = (a_talk(&app, "talk-1"), a_site_vod(&app));
    let asking = Gate::new();
    app.yt_dlp.holds_details(&asking);
    let asked = asks_ahead(&app, vod.id);
    asking.reached();
    app.yt_dlp.holds_details(&Gate::opened());
    app.invoke("keep_video", json!({ "id": vod.id })).unwrap();
    let no = AtomicBool::new(false);
    ensure(app.handle(), other.id, 0.0, 10.0, &no, &|_| {}).unwrap();
    assert!(!app.db().vod(vod.id).unwrap().unwrap().media, "it waits");
    // Any look-up from here on would never be answered.
    app.yt_dlp.holds_details(&Gate::new());
    asking.open();
    asked.join().unwrap();
    kept(&app, vod.id);
}

/// Another VOD's site asked meanwhile stops no look-up under way: a download
/// may be waiting for it (footage.rs `Looking::claim`).
#[test]
fn another_vods_look_up_leaves_the_one_under_way_to_its_download() {
    let app = TestApp::new();
    let (first, second) = (a_talk(&app, "talk-1"), a_talk(&app, "talk-2"));
    let asking = Gate::new();
    app.yt_dlp.holds_details(&asking);
    let asked = asks_ahead(&app, first.id);
    asking.reached();
    app.invoke("keep_video", json!({ "id": first.id })).unwrap();
    app.yt_dlp.holds_details(&Gate::opened());
    app.invoke("look_ahead", json!({ "id": second.id })).unwrap();
    assert!(app.paths().source_footage_info(second.id).is_file());
    // A second look-up for the first would never be answered.
    app.yt_dlp.holds_details(&Gate::new());
    asking.open();
    asked.join().unwrap();
    kept(&app, first.id);
}

/// A VOD removed while its site is asked stops that, and nothing of it is
/// left (footage.rs `Footage::stop_vod`: "its site being asked ahead of a
/// download (`look_ahead`) stops too").
#[test]
fn a_vod_removed_while_its_site_is_asked_leaves_nothing_of_it() {
    let app = TestApp::new();
    let vod = a_talk(&app, "talk-1");
    let asking = Gate::new();
    app.yt_dlp.holds_details(&asking);
    let asked = asks_ahead(&app, vod.id);
    asking.reached();
    app.state().footage.stop_vod(vod.id, &[]);
    asked.join().unwrap();
    assert!(!app.paths().source_footage_info(vod.id).exists());
    let left = std::fs::read_dir(app.paths().work()).unwrap().flatten();
    assert_eq!(left.filter(|e| e.file_name().to_string_lossy().starts_with("probe-")).count(), 0);
}

/// A VOD that plays in its site's own player isn't asked about, nor one
/// whose video is here or on its way (footage.rs `look_ahead`: "For a VOD
/// from a site without its own player, whose video isn't here or coming;
/// nothing for any other").
#[test]
fn only_a_vod_to_play_by_downloading_has_its_site_asked() {
    let app = TestApp::new();
    let embedded = a_site_vod(&app);
    let here = a_talk(&app, "talk-1");
    app.invoke("keep_video", json!({ "id": here.id })).unwrap();
    kept(&app, here.id);
    let coming = a_talk(&app, "talk-2");
    let halfway = Gate::new();
    app.yt_dlp.holds(&halfway);
    app.invoke("keep_video", json!({ "id": coming.id })).unwrap();
    halfway.reached();
    for vod in [embedded.id, here.id, coming.id] {
        let info = app.paths().source_footage_info(vod);
        let _ = std::fs::remove_file(&info);
        app.invoke("look_ahead", json!({ "id": vod })).unwrap();
        assert!(!info.exists());
    }
    halfway.open();
    kept(&app, coming.id);
}
