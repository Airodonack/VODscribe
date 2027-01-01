use super::*;
use crate::Paths;
use crate::db::ClipStatus;
use crate::edits::tests::info;
use crate::testkit::old_column;
use std::fs;

thread_local! {
    /// Hard links fail, as from another disk (`hard_link`).
    pub(super) static NO_LINKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The format 0.7.1 kept its library in, before `MIGRATE_BUILT_PATHS`.
const FORMAT_071: usize = 36;

/// `db`, its files settled as the app does at start.
fn settled(db: Db) -> Db {
    settle(&db).unwrap();
    db
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn text(path: impl AsRef<Path>) -> String {
    String::from_utf8(fs::read(path).unwrap()).unwrap()
}

/// A path as another way of writing it would give it: in capitals on
/// Windows and macOS, whose filesystems don't regard case, with
/// backslashes on Windows.
fn written_otherwise(path: &Path) -> String {
    let s = path.to_string_lossy();
    if cfg!(windows) {
        s.to_uppercase().replace('/', "\\")
    } else if cfg!(target_os = "macos") {
        s.to_uppercase()
    } else {
        s.into_owned()
    }
}

fn copy_folder(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_folder(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// An empty library in a folder of its own, with 0.7.1's clip folder
/// beside it (`root/Videos/VODscribe`).
fn new_library(name: &str) -> (crate::TempDir, Paths) {
    let root = crate::TempDir::new(name);
    let paths = Paths::new(root.join("lib")).with_old_clips(root.join("Videos/VODscribe"));
    paths.ensure().unwrap();
    (root, paths)
}

/// A VOD added to the library `paths` and the library left as 0.7.1 keeps
/// one: the columns added since dropped (no VOD or edit has a folder of its
/// own). Rows are added in `add`, which is given the database before the
/// drop, and its answer given back.
fn as_071<T>(paths: &Paths, add: impl FnOnce(&Db) -> T) -> T {
    let db = settled(Db::open_in(paths).unwrap());
    let added = add(&db);
    drop(db);
    crate::testkit::back_to(&paths.db(), FORMAT_071);
    paths.forget_homes();
    added
}

fn vod_in(db: &Db, name: &str) -> i64 {
    db.add_vod(&info(name)).unwrap().0.id
}

/// A VOD a drop added, its file recorded where it arrived, `path`.
fn dropped_at(db: &Db, path: &Path) -> i64 {
    let (platform, url) = (crate::local::PLATFORM.into(), path.to_string_lossy().into_owned());
    db.add_received(&crate::fetch::VodInfo { platform, url, ..info("dropped") }).unwrap().id
}

/// Records each clip's (or edit's) file, made, as 0.7.1 did, in the library
/// at `paths` as it left it (`as_071`).
fn recorded_071(paths: &Paths, files: &[(i64, &PathBuf)]) {
    let conn = rusqlite::Connection::open(paths.db()).unwrap();
    for (id, file) in files {
        let sql = "UPDATE renders SET file_path = ?2, status = 'ready' WHERE clip_id = ?1";
        assert_eq!(conn.execute(sql, params![id, file.to_string_lossy()]).unwrap(), 1);
    }
}

/// A kept video recorded where 0.7.1 put it, in the library's folder for
/// them: renamed to where it's built, whatever case the path was written in.
/// (0.7.2 Fixes: "A moved library finds its files."; `library.rs`'s module
/// doc.)
#[test]
fn a_kept_video_recorded_before_072_goes_where_it_is_built() {
    let (_root, paths) = new_library("settle-video");
    let video = paths.shared().media().join("A talk [000001].mp4");
    write(&video, b"video");
    let vod = as_071(&paths, |db| {
        let vod = vod_in(db, "kept");
        let sql = "UPDATE vods SET media_path = ?2 WHERE id = ?1";
        db.conn.execute(sql, params![vod, written_otherwise(&video)]).unwrap();
        vod
    });
    let db = settled(Db::open_in(&paths).unwrap());
    assert_eq!(db.media_path(vod).unwrap(), Some(crate::db::shown(&paths.source_video(vod, "mp4"))));
    assert_eq!(text(paths.source_video(vod, "mp4")), "video");
}

/// A VOD's downloaded audio recorded where 0.7.1 put it: its extension
/// recorded, its path the one it's built at (0.7.2 Fixes: "A moved library
/// finds its files."; `library.rs`'s module doc).
#[test]
fn a_vods_audio_recorded_before_072_goes_where_it_is_built() {
    let (_root, paths) = new_library("settle-audio");
    let vod = as_071(&paths, |db| vod_in(db, "downloaded"));
    let audio = paths.work().join(format!("{vod}.webm"));
    write(&audio, b"audio");
    let sql = "UPDATE vods SET audio_path = ?2 WHERE id = ?1";
    rusqlite::Connection::open(paths.db()).unwrap().execute(sql, params![vod, audio.to_string_lossy()]).unwrap();
    let db = settled(Db::open_in(&paths).unwrap());
    assert_eq!(db.audio_path(vod).unwrap(), Some(crate::db::shown(&paths.source_audio(vod, "webm"))));
    assert_eq!(text(paths.source_audio(vod, "webm")), "audio");
}

/// A file received from another app's drop, recorded where 0.7.1 put it
/// (0.7.2 Fixes: "A moved library finds its files."; `library.rs`'s module
/// doc): it's the library's own, so it moves to where it's built, and stays
/// the VOD's received file and its audio.
#[test]
fn a_received_file_recorded_before_072_goes_where_it_is_built() {
    let (_root, paths) = new_library("settle-received");
    let dropped = paths.shared().received().join("from a zip.mkv");
    write(&dropped, b"dropped");
    let vod = as_071(&paths, |db| {
        let vod = vod_in(db, "received");
        let sql = "UPDATE vods SET source_path = ?2, audio_path = ?2 WHERE id = ?1";
        db.conn.execute(sql, params![vod, dropped.to_string_lossy()]).unwrap();
        vod
    });
    let db = settled(Db::open_in(&paths).unwrap());
    let moved = db.vod(vod).unwrap().unwrap();
    assert!(moved.received);
    assert_eq!(moved.source_path, Some(crate::db::shown(&paths.source_received(vod, "mkv"))));
    assert_eq!(text(moved.source_path.clone().unwrap()), "dropped");
    assert_eq!(db.audio_path(vod).unwrap(), moved.source_path);
}

/// A received file still where it arrived, its place taken by a file of
/// someone's own, stays there, that file untouched, start after start; it
/// goes to its place once that's free (`library.rs`'s module doc: it "waits
/// there as long as another file is in its place"). So it does where files
/// arrived till 0.7.3.
#[test]
fn a_received_file_still_where_it_arrived_goes_over_no_other_file() {
    for before in [false, true] {
        let (_root, paths) = new_library("settle-arrived");
        let mut db = settled(Db::open_in(&paths).unwrap());
        let vod = vod_in(&db, "v");
        let incoming = if before { paths.received_incoming_before() } else { paths.received_incoming() };
        let (arrived, place) = (incoming.join("Day 6.mp4"), paths.source_received(vod, "mp4"));
        write(&arrived, b"dropped");
        write(&place, b"someone's own");
        db.set_source_path(vod, &arrived.to_string_lossy()).unwrap();
        for _ in 0..2 {
            db = settled(db);
            assert_eq!(text(&place), "someone's own", "written over");
            assert_eq!(text(&arrived), "dropped");
            assert_eq!(db.vod(vod).unwrap().unwrap().source_path, Some(crate::db::shown(&arrived)));
        }
        fs::remove_file(&place).unwrap();
        let db = settled(db);
        assert_eq!(text(&place), "dropped");
        assert_eq!(db.vod(vod).unwrap().unwrap().source_path, Some(crate::db::shown(&place)));
    }
}

/// A received file moved to its place, the app killed before its row said so,
/// is still its VOD's, whatever the name it arrived by: that of another VOD's
/// received file (a second "1.mp4" dropped, the first VOD 1's), or of a file
/// of the user's beside them. Neither is touched (`library.rs`'s module doc:
/// "gone from one of these folders, it isn't one of its name in another").
#[test]
fn a_received_file_moved_before_a_crash_is_known_and_the_one_of_its_name_is_not_taken() {
    for users in [false, true] {
        let (_root, paths) = new_library("settle-received-name");
        let db = settled(Db::open_in(&paths).unwrap());
        let first = vod_in(&db, "first");
        let kept = paths.source_received(first, "mp4");
        write(&kept, b"the first");
        db.set_received(first, &crate::db::shown(&kept)).unwrap();
        let mine = paths.shared().received().join("Day 6.mp4");
        write(&mine, b"the user's own");
        let name = if users { "Day 6.mp4".to_string() } else { format!("{first}.mp4") };
        let second = dropped_at(&db, &paths.received_incoming().join(name));
        fs::create_dir_all(paths.received_incoming()).unwrap();
        // Moved, then the crash.
        let moved = paths.source_received(second, "mp4");
        write(&moved, b"the second");
        let db = settled(db);
        let (first, second) = (db.vod(first).unwrap().unwrap(), db.vod(second).unwrap().unwrap());
        assert_eq!(text(&moved), "the second", "written over (by the user's: {users})");
        assert_eq!((second.source_path, second.received), (Some(crate::db::shown(&moved)), true));
        assert_eq!((text(first.source_path.unwrap()), text(&mine)), ("the first".into(), "the user's own".into()));
    }
}

/// A section of a VOD (a transcribed stretch's audio) recorded where 0.7.1
/// put it, in the work folder (0.7.2 Fixes: "A moved library finds its
/// files."; `library.rs`'s module doc).
#[test]
fn a_section_recorded_before_072_goes_where_it_is_built() {
    let (_root, paths) = new_library("settle-section");
    let (vod, stretch) = as_071(&paths, |db| {
        let vod = vod_in(db, "downloaded");
        (vod, db.request(vod, 10.0, Some(20.0)).unwrap().id)
    });
    let section = paths.work().join(format!("{vod}.s{stretch}.mka"));
    write(&section, b"section");
    let sql = "UPDATE stretches SET audio = ?2 WHERE id = ?1";
    rusqlite::Connection::open(paths.db()).unwrap().execute(sql, params![stretch, section.to_string_lossy()]).unwrap();
    let db = settled(Db::open_in(&paths).unwrap());
    let moved = db.stretch(stretch).unwrap().unwrap().audio;
    assert_eq!(moved, Some(crate::db::shown(&paths.source_section(vod, stretch, "mka"))));
    assert_eq!(text(moved.unwrap()), "section");
}

/// A clip's and an edit's file, as 0.7.1 made them in the Videos folder,
/// named for their titles: each is its file at the id's name in the
/// library, and still ready (0.7.2 Fixes: "A moved library finds its
/// files."; `library.rs`'s module doc).
#[test]
fn a_clips_or_edits_file_recorded_before_072_goes_where_it_is_built() {
    let (root, paths) = new_library("settle-clip-edit");
    let (clip, edit) = as_071(&paths, |db| {
        let vod = vod_in(db, "clipped");
        (db.add_clip(vod, 1.0, 2.0, "c", true).unwrap().id, db.add_edit("e").unwrap().id)
    });
    let made = root.join("Videos/VODscribe/Channel/2026-10-15 A talk 00h00m01.000s-00h00m02.000s.mp4");
    let rendered = root.join("Videos/VODscribe/e.m4a");
    write(&made, b"clip");
    write(&rendered, b"edit");
    let conn = rusqlite::Connection::open(paths.db()).unwrap();
    for (id, file) in [(clip, &made), (edit, &rendered)] {
        let sql = "UPDATE renders SET file_path = ?2, status = 'ready' WHERE clip_id = ?1";
        conn.execute(sql, params![id, file.to_string_lossy()]).unwrap();
    }
    drop(conn);
    let db = settled(Db::open_in(&paths).unwrap());
    let c = db.clip(clip).unwrap().unwrap();
    assert_eq!(
        (c.status, c.file_path.clone()),
        (ClipStatus::Ready, Some(crate::db::shown(&paths.clip_file(clip, "mp4"))))
    );
    assert_eq!(text(c.file_path.unwrap()), "clip");
    let e = db.edit(edit, crate::edits::tests::at_first()).unwrap().unwrap();
    assert_eq!(e.file_path, Some(crate::db::shown(&paths.clip_file(edit, "m4a"))));
    assert_eq!(text(e.file_path.unwrap()), "edit");
}

/// An edit titled with a number, its file deleted from the Videos folder
/// (this computer's, or the one the library came from), takes no other clip's
/// file for its own, though that's named for the number: `5.mp4` is clip 5's
/// (`library.rs`'s module doc: "a name the library gives is that id's alone").
#[test]
fn an_edit_titled_with_a_number_does_not_take_that_clips_file() {
    for moved in [false, true] {
        let (root, paths) = new_library("settle-numbered");
        let (clip, edit) = as_071(&paths, |db| {
            let vod = vod_in(db, "clipped");
            (db.add_clip(vod, 1.0, 2.0, "c", true).unwrap().id, db.add_edit("a number").unwrap().id)
        });
        let made = root.join("Videos/VODscribe/Channel/c.mp4");
        write(&made, b"clip");
        fs::create_dir_all(root.join("Videos/VODscribe/Edits")).unwrap();
        let videos = root.join(if moved { "old home/Videos" } else { "Videos" });
        let gone = videos.join(format!("VODscribe/Edits/{clip}.mp4"));
        recorded_071(&paths, &[(clip, &made), (edit, &gone)]);
        let mut db = Db::open_in(&paths).unwrap();
        // Its row is as it was, so at each start.
        for _ in 0..2 {
            db = settled(db);
            let file = db.clip(clip).unwrap().unwrap().file_path.unwrap();
            assert!(Path::new(&file).is_file(), "clip {clip}'s file taken (moved: {moved})");
            assert_eq!(text(file), "clip");
            assert!(!paths.clip_file(edit, "mp4").exists(), "the edit has another's (moved: {moved})");
        }
    }
}

/// Without a Videos folder 0.7.1 made clips in the library's own clips
/// folder, named for their titles, and one titled "1" is where clip 1's file
/// goes: that's written over no other clip's, but goes beside it, as clip 1's
/// next make. So whichever comes first, and for two titled with each other's
/// number (`library.rs`'s module doc: "nothing is put over a file that isn't
/// known to be the row's").
#[test]
fn a_clip_whose_place_is_anothers_file_goes_beside_it() {
    let root = crate::TempDir::new("settle-no-videos");
    let paths = Paths::new(root.join("lib"));
    paths.ensure().unwrap();
    let ids = as_071(&paths, |db| {
        let vod = vod_in(db, "clipped");
        [1.0, 2.0, 3.0, 4.0].map(|at| db.add_clip(vod, at, at + 1.0, "c", true).unwrap().id)
    });
    let named = |name: String| paths.shared().clips().join(name);
    let files = [
        named("Channel/first.mp4".into()),
        named(format!("{}.mp4", ids[0])),
        named(format!("{}.mp4", ids[3])),
        named(format!("{}.mp4", ids[2])),
    ];
    // (Each its own length: two alike are taken for one file, `same_file`.)
    let made = |id: i64| "clip".repeat(id as usize);
    for (&id, file) in ids.iter().zip(&files) {
        write(file, made(id).as_bytes());
    }
    recorded_071(&paths, &ids.into_iter().zip(&files).collect::<Vec<_>>());
    let mut db = Db::open_in(&paths).unwrap();
    for _ in 0..2 {
        db = settled(db);
        for id in ids {
            let clip = db.clip(id).unwrap().unwrap();
            assert_eq!(clip.status, ClipStatus::Ready);
            assert_eq!(text(clip.file_path.unwrap()), made(id), "clip {id}'s");
        }
    }
}

/// The same, the app killed once clip 1's file was moved beside the other,
/// its row not yet changed but for which make it is: found there.
#[test]
fn a_clip_put_beside_anothers_file_before_a_crash_is_found() {
    let root = crate::TempDir::new("settle-beside-crash");
    let paths = Paths::new(root.join("lib"));
    paths.ensure().unwrap();
    let (first, other) = as_071(&paths, |db| {
        let vod = vod_in(db, "clipped");
        (db.add_clip(vod, 1.0, 2.0, "c", true).unwrap().id, db.add_clip(vod, 3.0, 4.0, "d", true).unwrap().id)
    });
    let (moved_from, titled) = (paths.shared().clips().join("Channel/first.mp4"), paths.clip_file(first, "mp4"));
    fs::create_dir_all(moved_from.parent().unwrap()).unwrap();
    write(&titled, b"the other's");
    write(&paths.clip_make(first, 1, "mp4"), b"the first's");
    recorded_071(&paths, &[(first, &moved_from), (other, &titled)]);
    let db = Db::open_in(&paths).unwrap();
    db.conn.execute("UPDATE renders SET make = 1 WHERE clip_id = ?1", [first]).unwrap();
    let db = settled(db);
    let file = |id| text(db.clip(id).unwrap().unwrap().file_path.unwrap());
    assert_eq!((file(first), file(other)), ("the first's".into(), "the other's".into()));
}

/// A kept video 0.7.1 recorded goes over no file in its place that its row
/// doesn't say is its own: both stay as they are, start after start, till the
/// place is free (`library.rs`'s module doc: "nothing is put over a file that
/// isn't known to be the row's").
#[test]
fn a_kept_video_goes_over_no_file_that_is_not_its_vods() {
    let (_root, paths) = new_library("settle-video-taken");
    let vod = as_071(&paths, |db| vod_in(db, "kept"));
    let video = paths.shared().media().join(format!("A talk [{vod:06}].mp4"));
    let place = paths.source_video(vod, "mp4");
    write(&video, b"video");
    write(&place, b"someone's own");
    let sql = "UPDATE vods SET media_path = ?2 WHERE id = ?1";
    rusqlite::Connection::open(paths.db()).unwrap().execute(sql, params![vod, video.to_string_lossy()]).unwrap();
    let mut db = Db::open_in(&paths).unwrap();
    for _ in 0..2 {
        db = settled(db);
        assert_eq!((text(&place), text(&video)), ("someone's own".into(), "video".into()));
        assert_eq!(db.media_path(vod).unwrap(), None, "someone's own taken for its video");
    }
    fs::remove_file(&place).unwrap();
    let db = settled(db);
    assert_eq!(db.media_path(vod).unwrap(), Some(crate::db::shown(&place)));
    assert_eq!(text(&place), "video");
}

/// The old columns keep the full path of each file where it's built, so
/// 0.7.1, opened on this library, finds it (`library.rs`'s module doc).
#[test]
fn a_settled_rows_old_column_names_its_new_place_for_071() {
    let (root, paths) = new_library("settle-old-columns");
    let (vod, stretch, clip) = as_071(&paths, |db| {
        let vod = vod_in(db, "v");
        (vod, db.request(vod, 10.0, Some(20.0)).unwrap().id, db.add_clip(vod, 1.0, 2.0, "c", true).unwrap().id)
    });
    let video = paths.shared().media().join(format!("Talk [{vod:06}].mp4"));
    let section = paths.work().join(format!("{vod}.s{stretch}.mka"));
    let made = root.join("Videos/VODscribe/Channel/c.mp4");
    for file in [&video, &section, &made] {
        write(file, b"x");
    }
    let conn = rusqlite::Connection::open(paths.db()).unwrap();
    conn.execute("UPDATE vods SET media_path = ?2 WHERE id = ?1", params![vod, video.to_string_lossy()]).unwrap();
    conn.execute("UPDATE stretches SET audio = ?2 WHERE id = ?1", params![stretch, section.to_string_lossy()]).unwrap();
    let sql = "UPDATE renders SET file_path = ?2, status = 'ready' WHERE clip_id = ?1";
    conn.execute(sql, params![clip, made.to_string_lossy()]).unwrap();
    drop(conn);
    drop(settled(Db::open_in(&paths).unwrap()));
    let shown = |p: PathBuf| Some(crate::db::shown(&p));
    assert_eq!(old_column(&paths, "vods", "media_path", vod), shown(paths.source_video(vod, "mp4")));
    assert_eq!(old_column(&paths, "stretches", "audio", stretch), shown(paths.source_section(vod, stretch, "mka")));
    assert_eq!(old_column(&paths, "renders", "file_path", clip), shown(paths.clip_file(clip, "mp4")));
}

/// What 0.7.1 records or forgets after it's gone back to is taken in at the
/// next start: a kept video it recorded under its own name is moved again,
/// recorded where it went, and a clip file it deleted is forgotten; a row
/// done before stays as it is (`library.rs`'s module doc).
#[test]
fn a_file_071_recorded_after_going_back_is_moved_again() {
    let (_root, paths) = new_library("settle-back");
    let (a, b, clip) = {
        let db = settled(Db::open_in(&paths).unwrap());
        let a = vod_in(&db, "a");
        let b = vod_in(&db, "b");
        let video = paths.source_video(a, "mp4");
        write(&video, b"video");
        db.set_media_path(a, Some(&crate::db::shown(&video))).unwrap();
        let clip = db.add_clip(a, 1.0, 2.0, "c", true).unwrap().id;
        let file = paths.clip_file(clip, "mp4");
        write(&file, b"clip");
        db.set_clip_file(clip, 1.0, 2.0, ClipStatus::Ready, Some(&crate::db::shown(&file)), None).unwrap();
        (a, b, clip)
    };
    let media = |id| old_column(&paths, "vods", "media_path", id);
    let done = media(a);
    // 0.7.1 at work: a video kept for b under its own name, and the clip's file deleted.
    let kept = paths.shared().media().join(format!("B [{b:06}].webm"));
    write(&kept, b"b video");
    {
        let conn = rusqlite::Connection::open(paths.db()).unwrap();
        conn.execute("UPDATE vods SET media_path = ?2 WHERE id = ?1", params![b, crate::db::shown(&kept)]).unwrap();
        conn.execute("UPDATE renders SET file_path = NULL WHERE clip_id = ?1", [clip]).unwrap();
    }
    let db = settled(Db::open_in(&paths).unwrap());
    assert_eq!(db.media_path(b).unwrap(), Some(crate::db::shown(&paths.source_video(b, "webm"))));
    assert_eq!(media(b), db.media_path(b).unwrap(), "recorded where it went, for 0.7.1 too");
    assert_eq!(text(paths.source_video(b, "webm")), "b video");
    assert_eq!(db.clip(clip).unwrap().unwrap().file_path, None, "forgotten, as 0.7.1 forgot it");
    assert_eq!(db.media_path(a).unwrap(), done, "a done row stays as it is");
}

/// A crash between a file's move and its row's change leaves the file
/// moved and the row as it was: the next start finishes it (`library.rs`'s
/// module doc).
#[test]
fn a_move_cut_short_is_finished_at_the_next_start() {
    let (_root, paths) = new_library("settle-crash");
    let id = as_071(&paths, |db| vod_in(db, "x"));
    let old = paths.shared().media().join("Old name [000001].mp4");
    rusqlite::Connection::open(paths.db())
        .unwrap()
        .execute("UPDATE vods SET media_path = ?2 WHERE id = ?1", params![id, crate::db::shown(&old)])
        .unwrap();
    // Moved, then the crash.
    write(&paths.source_video(id, "mp4"), b"video");
    let db = settled(Db::open_in(&paths).unwrap());
    assert_eq!(db.media_path(id).unwrap(), Some(crate::db::shown(&paths.source_video(id, "mp4"))));
    // And opening again changes nothing.
    drop(db);
    let db = settled(Db::open_in(&paths).unwrap());
    assert_eq!(db.media_path(id).unwrap(), Some(crate::db::shown(&paths.source_video(id, "mp4"))));
}

/// A link a crash cut short (`<id>.settling`) goes at the next start
/// (library.rs, `remove_leftovers`), in a folder of its clip's own as the
/// start comes to its row again (`place`), the file it was of gone since.
#[test]
fn a_link_a_crash_cut_short_goes_at_the_next_start() {
    let (_root, paths) = new_library("settling");
    let db = settled(Db::open_in(&paths).unwrap());
    let edit = db.add_edit("e").unwrap().id;
    let gone = paths.shared().clips().join("Best of.mp4");
    let sql = "UPDATE renders SET file_path = ?2, status = 'ready' WHERE clip_id = ?1";
    db.conn.execute(sql, params![edit, gone.to_string_lossy()]).unwrap();
    let own = paths.clip_file(edit, "settling");
    let left = [paths.shared().clips().join("7.settling"), paths.shared().media().join("3.settling"), own];
    for file in &left {
        write(file, b"half");
    }
    drop(settled(db));
    for file in &left {
        assert!(!file.exists(), "{} left", file.display());
    }
}

/// A file in the library's own folders is renamed to where it goes (the
/// same disk): moved, not copied (`library.rs`'s module doc).
#[test]
fn a_file_inside_the_library_is_renamed() {
    let (_root, paths) = new_library("settle-rename");
    let vod = as_071(&paths, |db| vod_in(db, "kept"));
    let old = paths.shared().media().join(format!("Old [{vod:06}].mp4"));
    write(&old, b"video");
    #[cfg(unix)]
    let inode = std::os::unix::fs::MetadataExt::ino(&fs::metadata(&old).unwrap());
    let sql = "UPDATE vods SET media_path = ?2 WHERE id = ?1";
    rusqlite::Connection::open(paths.db()).unwrap().execute(sql, params![vod, old.to_string_lossy()]).unwrap();
    drop(settled(Db::open_in(&paths).unwrap()));
    let to = paths.source_video(vod, "mp4");
    assert_eq!(text(&to), "video");
    assert!(!old.exists(), "the old name is gone");
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::MetadataExt::ino(&fs::metadata(&to).unwrap()), inode, "the same file, not a copy");
}

/// A clip 0.7.1 made in its folder (the Videos folder) is linked, the same
/// file under a second name, and the original stays for whoever uses it, an
/// editor's project (`library.rs`'s module doc).
#[test]
fn a_clip_in_071s_folder_is_linked_and_the_original_stays_for_its_editor() {
    let (root, paths) = new_library("settle-link");
    let clip = as_071(&paths, |db| {
        let vod = vod_in(db, "v");
        db.add_clip(vod, 1.0, 2.0, "c", true).unwrap().id
    });
    let made = root.join("Videos/VODscribe/Channel/2026-10-15 A talk 00h00m01.000s-00h00m02.000s.mp4");
    write(&made, b"clip");
    let sql = "UPDATE renders SET file_path = ?2, status = 'ready' WHERE clip_id = ?1";
    rusqlite::Connection::open(paths.db()).unwrap().execute(sql, params![clip, made.to_string_lossy()]).unwrap();
    drop(settled(Db::open_in(&paths).unwrap()));
    let linked = paths.clip_file(clip, "mp4");
    assert_eq!(text(&linked), "clip");
    assert_eq!(text(&made), "clip", "the original stays");
    // The same file: a change through one shows in the other.
    fs::write(&made, b"changed").unwrap();
    assert_eq!(text(&linked), "changed", "a link, not a copy");
}

/// A clip 0.7.1 made in the Videos folder on another disk can't be
/// linked in: copying them all would hold up the first start, so the
/// row stays as 0.7.1 wrote it and the clip is read from there; the
/// file stays when the clip goes (`own_file` in the app) (`library.rs`'s
/// module doc).
#[test]
fn a_clip_on_another_disk_is_read_where_071_made_it() {
    let (root, paths) = new_library("settle-other-disk");
    let made = root.join("Videos/VODscribe/Channel/2026-10-15 A talk 00h00m01.000s-00h00m02.000s.mp4");
    write(&made, b"clip");
    let clip = as_071(&paths, |db| {
        let vod = vod_in(db, "v");
        db.add_clip(vod, 1.0, 2.0, "c", true).unwrap().id
    });
    let sql = "UPDATE renders SET file_path = ?2, status = 'ready' WHERE clip_id = ?1";
    rusqlite::Connection::open(paths.db()).unwrap().execute(sql, params![clip, crate::db::shown(&made)]).unwrap();
    NO_LINKS.set(true);
    let db = settled(Db::open_in(&paths).unwrap());
    NO_LINKS.set(false);
    let c = db.clip(clip).unwrap().unwrap();
    assert_eq!((c.status, c.file_path), (ClipStatus::Ready, Some(crate::db::shown(&made))));
    assert!(!paths.clip_file(clip, "mp4").exists(), "not copied");
    // On the same disk, at a later start, it's linked in.
    drop(db);
    let db = settled(Db::open_in(&paths).unwrap());
    let c = db.clip(clip).unwrap().unwrap();
    assert_eq!(c.file_path, Some(crate::db::shown(&paths.clip_file(clip, "mp4"))));
    assert_eq!((text(c.file_path.unwrap()), text(&made)), ("clip".into(), "clip".into()));
}

/// 0.7.1, gone back to, makes a clip that was handed out again: its new
/// file in the Videos folder, the old one left at clips/<id>.mp4 for the
/// app that took it. Forward again, the clip is its new file (`library.rs`'s
/// module doc).
#[test]
fn a_clip_made_again_by_071_is_its_new_file() {
    let (root, paths) = new_library("settle-stale");
    let clip = {
        let db = settled(Db::open_in(&paths).unwrap());
        let vod = vod_in(&db, "v");
        let clip = db.add_clip(vod, 1.0, 2.0, "c", true).unwrap().id;
        let file = paths.clip_file(clip, "mp4");
        write(&file, b"before the resize");
        db.set_clip_file(clip, 1.0, 2.0, ClipStatus::Ready, Some(&crate::db::shown(&file)), None).unwrap();
        db.hand_out_clip(clip).unwrap();
        clip
    };
    // 0.7.1: resized, made again under its title in the Videos folder;
    // handed out, the old file stays, and the mark is cleared.
    let new = root.join("Videos/VODscribe/Channel/2026-11-06 c 00h00m01.000s-00h00m03.000s.mp4");
    write(&new, b"after the resize");
    {
        let conn = rusqlite::Connection::open(paths.db()).unwrap();
        conn.execute(
            "UPDATE renders SET file_path = ?2, handed_out = 0, status = 'ready' WHERE clip_id = ?1",
            params![clip, crate::db::shown(&new)],
        )
        .unwrap();
    }
    let db = settled(Db::open_in(&paths).unwrap());
    let c = db.clip(clip).unwrap().unwrap();
    assert_eq!(text(c.file_path.unwrap()), "after the resize");
    assert_eq!(text(&new), "after the resize", "the original stays");
}

/// The point of it all: a library copied to another folder (another
/// computer's, a renamed home folder) finds every file of its own, those
/// recorded by 0.7.1 too, though the folder they were in is gone
/// (`library.rs`'s module doc).
#[test]
fn a_library_copied_elsewhere_finds_its_files_in_its_own_folders() {
    let root = crate::TempDir::new("moved");
    let before = Paths::new(root.join("before"));
    before.ensure().unwrap();
    let (vod, old_vod, clip, edit) = {
        let db = settled(Db::open_in(&before).unwrap());
        let vod = vod_in(&db, "new");
        let old_vod = vod_in(&db, "old");
        let video = before.source_video(vod, "mp4");
        write(&video, b"video");
        db.set_media_path(vod, Some(&crate::db::shown(&video))).unwrap();
        let clip = db.add_clip(vod, 1.0, 2.0, "c", true).unwrap();
        let file = before.clip_file(clip.id, "mp4");
        write(&file, b"clip");
        db.set_clip_file(clip.id, 1.0, 2.0, ClipStatus::Ready, Some(&crate::db::shown(&file)), None).unwrap();
        let edit = db.add_edit("e").unwrap().id;
        let render = before.clip_file(edit, "m4a");
        write(&render, b"edit");
        db.set_edit_render(edit, ClipStatus::Ready, Some(&crate::db::shown(&render)), None, None).unwrap();
        // One as 0.7.1 recorded it, its path in the folder that goes
        // (left by a 0.7.1 run on a library 0.7.2 had opened).
        let old = before.shared().media().join(format!("Old [{old_vod:06}].webm"));
        write(&old, b"old video");
        db.conn
            .execute("UPDATE vods SET media_path = ?2 WHERE id = ?1", params![old_vod, crate::db::shown(&old)])
            .unwrap();
        (vod, old_vod, clip.id, edit)
    };
    let after = Paths::new(root.join("after"));
    copy_folder(&before.root, &after.root);
    fs::remove_dir_all(&before.root).unwrap();

    let db = settled(Db::open_in(&after).unwrap());
    let there = |p: Option<String>| p.filter(|p| Path::new(p).is_file()).map(text);
    assert_eq!(there(db.media_path(vod).unwrap()).as_deref(), Some("video"));
    assert_eq!(there(db.playable_path(vod).unwrap()).as_deref(), Some("video"));
    assert_eq!(there(db.media_path(old_vod).unwrap()).as_deref(), Some("old video"));
    assert_eq!(there(db.clip(clip).unwrap().unwrap().file_path).as_deref(), Some("clip"));
    assert_eq!(
        there(db.edit(edit, crate::edits::tests::at_first()).unwrap().unwrap().file_path).as_deref(),
        Some("edit")
    );
}

/// A moved library whose VODs have folders of their own, files of the same
/// names in its shared folders, which someone put there: each row's file is
/// the one in its own folder, and theirs stay as they are (`library.rs`'s
/// module doc: "one of its name in the shared folder is someone else's").
#[test]
fn a_moved_librarys_files_are_not_replaced_by_others_of_their_names() {
    let root = crate::TempDir::new("moved-names");
    let before = Paths::new(root.join("before"));
    before.ensure().unwrap();
    let (vod, dropped, clip) = {
        let db = settled(Db::open_in(&before).unwrap());
        let (vod, dropped) = (vod_in(&db, "v"), vod_in(&db, "dropped"));
        let clip = db.add_clip(vod, 1.0, 2.0, "c", true).unwrap().id;
        let files =
            [before.source_video(vod, "mp4"), before.source_received(dropped, "mp4"), before.clip_file(clip, "mp4")];
        files.iter().for_each(|file| write(file, b"its own"));
        let [video, received, cut] = files.map(|file| crate::db::shown(&file));
        db.set_media_path(vod, Some(&video)).unwrap();
        db.set_received(dropped, &received).unwrap();
        db.set_clip_file(clip, 1.0, 2.0, ClipStatus::Ready, Some(&cut), None).unwrap();
        (vod, dropped, clip)
    };
    let after = Paths::new(root.join("after"));
    copy_folder(&before.root, &after.root);
    fs::remove_dir_all(&before.root).unwrap();
    let shared = after.shared();
    let theirs = [(shared.media(), vod), (shared.received(), dropped), (shared.clips(), clip)]
        .map(|(folder, id)| folder.join(format!("{id}.mp4")));
    theirs.iter().for_each(|file| write(file, b"someone's"));

    let db = settled(Db::open_in(&after).unwrap());
    let own = [after.source_video(vod, "mp4"), after.source_received(dropped, "mp4"), after.clip_file(clip, "mp4")];
    let named =
        [db.media_path(vod).unwrap(), db.playable_path(dropped).unwrap(), db.clip(clip).unwrap().unwrap().file_path];
    assert_eq!(named, own.clone().map(|file| Some(crate::db::shown(&file))));
    for (own, theirs) in own.iter().zip(&theirs) {
        assert_eq!(text(own), "its own", "{}", own.display());
        assert_eq!(text(theirs), "someone's", "{}", theirs.display());
    }
}

/// A 0.7.1 library copied, the original kept: its kept video is the
/// copy's own file, not a link to the original's beside its own
/// (`library.rs`'s module doc).
#[test]
fn a_copied_library_takes_its_own_copy_over_the_others() {
    let root = crate::TempDir::new("settle-copied");
    let before = Paths::new(root.join("before"));
    before.ensure().unwrap();
    let vod = as_071(&before, |db| vod_in(db, "v"));
    let old = before.shared().media().join(format!("Title [{vod:06}].mp4"));
    write(&old, b"video");
    let sql = "UPDATE vods SET media_path = ?2 WHERE id = ?1";
    rusqlite::Connection::open(before.db()).unwrap().execute(sql, params![vod, crate::db::shown(&old)]).unwrap();
    let after = Paths::new(root.join("after"));
    copy_folder(&before.root, &after.root);
    let db = settled(Db::open_in(&after).unwrap());
    assert_eq!(text(db.media_path(vod).unwrap().unwrap()), "video");
    let left = after.shared().media().join(format!("Title [{vod:06}].mp4"));
    assert!(!left.exists(), "the copy's own file left behind, a second copy of the video");
    assert!(old.exists(), "the original's untouched");
}

/// A clip whose file was deleted outside the app before the upgrade reads
/// as gone, not as Ready with no file: the clip bar lets it go, as before
/// (`forget_gone_clips`); a file found nowhere is forgotten (`library.rs`'s
/// module doc).
#[test]
fn a_file_found_nowhere_is_forgotten_and_a_clip_is_left_to_be_seen_gone() {
    let (root, paths) = new_library("settle-gone");
    let lost = crate::db::shown(&root.join("Videos/VODscribe/lost.mp4"));
    let (vod, clip) = as_071(&paths, |db| {
        let vod = vod_in(db, "v");
        (vod, db.add_clip(vod, 1.0, 2.0, "c", true).unwrap().id)
    });
    fs::create_dir_all(root.join("Videos/VODscribe")).unwrap();
    let conn = rusqlite::Connection::open(paths.db()).unwrap();
    conn.execute("UPDATE renders SET file_path = ?2, status = 'ready' WHERE clip_id = ?1", params![clip, lost])
        .unwrap();
    // A kept video in the library's folder, but not there.
    let missing = paths.shared().media().join(format!("Missing [{vod:06}].mp4"));
    conn.execute("UPDATE vods SET media_path = ?2 WHERE id = ?1", params![vod, crate::db::shown(&missing)]).unwrap();
    drop(conn);
    let db = settled(Db::open_in(&paths).unwrap());
    assert_eq!(db.media_path(vod).unwrap(), None, "forgotten");
    assert_eq!(old_column(&paths, "vods", "media_path", vod), None, "0.7.1's column too");
    let c = db.clip(clip).unwrap().unwrap();
    assert!(
        !(c.status == ClipStatus::Ready && c.file_path.is_none()),
        "Ready with no file: never made again, and forget_gone_clips skips it"
    );
    let file = c.file_path.unwrap();
    assert!(!Path::new(&file).exists() && Path::new(&file).parent().unwrap().is_dir(), "{file}: gone, as the bar sees");
}

/// A row naming a file without an extension, which the app never writes, is
/// left as it was wherever that is ("nothing is lost for a version that knows
/// the path", `library.rs`'s module doc).
#[test]
fn a_row_naming_a_file_with_no_extension_is_left_as_it_was() {
    let (root, paths) = new_library("settle-no-extension");
    let vod = as_071(&paths, |db| vod_in(db, "v"));
    let elsewhere = root.join("Documents/talk");
    write(&elsewhere, b"someone's own");
    let recorded = elsewhere.to_string_lossy();
    let sql = "UPDATE vods SET media_path = ?2 WHERE id = ?1";
    rusqlite::Connection::open(paths.db()).unwrap().execute(sql, params![vod, recorded]).unwrap();
    let db = settled(Db::open_in(&paths).unwrap());
    assert_eq!(db.media_path(vod).unwrap(), None);
    assert_eq!(old_column(&paths, "vods", "media_path", vod).as_deref(), Some(&*recorded));
    assert_eq!(text(&elsewhere), "someone's own");
}

/// A library reached through a link (macOS's temporary folder is under
/// /var, a link to /private/var; a home folder moved and linked back) is
/// still the library's folder for a file that isn't there: found nowhere,
/// it's forgotten in 0.7.1's column too, as in any library (`library.rs`'s
/// module doc).
#[cfg(unix)]
#[test]
fn a_file_found_nowhere_in_a_library_under_a_link_is_forgotten_in_both_columns() {
    let root = crate::TempDir::new("settle-gone-link");
    fs::create_dir_all(root.join("real")).unwrap();
    std::os::unix::fs::symlink(root.join("real"), root.join("link")).unwrap();
    let paths = Paths::new(root.join("link/lib"));
    paths.ensure().unwrap();
    let vod = as_071(&paths, |db| vod_in(db, "v"));
    let missing = paths.shared().media().join(format!("Missing [{vod:06}].mp4"));
    let sql = "UPDATE vods SET media_path = ?2 WHERE id = ?1";
    rusqlite::Connection::open(paths.db()).unwrap().execute(sql, params![vod, crate::db::shown(&missing)]).unwrap();
    let db = settled(Db::open_in(&paths).unwrap());
    assert_eq!(db.media_path(vod).unwrap(), None, "forgotten");
    assert_eq!(old_column(&paths, "vods", "media_path", vod), None, "0.7.1's column too");
}

/// A kept video whose folder is a link to a disk that's away, or can't be
/// looked in, isn't known to be gone: its row is left as it was, and it's put
/// in its place by a start that can look there (`library.rs`'s module doc).
/// (A folder that is a link, its disk there, is the user's, and isn't taken
/// from: nor is the row forgotten then.)
#[cfg(unix)]
#[test]
fn a_file_whose_folder_cannot_be_looked_in_is_not_forgotten() {
    use std::os::unix::fs::PermissionsExt;
    for away in [true, false] {
        let (root, paths) = new_library("settle-away");
        let vod = as_071(&paths, |db| vod_in(db, "v"));
        let (media, elsewhere) = (paths.shared().media(), root.join("disk/media"));
        let video = media.join(format!("A talk [{vod:06}].mp4"));
        write(&video, b"video");
        let sql = "UPDATE vods SET media_path = ?2 WHERE id = ?1";
        let recorded = video.to_string_lossy();
        rusqlite::Connection::open(paths.db()).unwrap().execute(sql, params![vod, recorded]).unwrap();
        let mode = |mode| fs::set_permissions(&media, fs::Permissions::from_mode(mode)).unwrap();
        if away {
            fs::create_dir_all(root.join("disk")).unwrap();
            fs::rename(&media, root.join("away")).unwrap();
            std::os::unix::fs::symlink(&elsewhere, &media).unwrap();
        } else {
            mode(0o000);
        }
        let db = Db::open_in(&paths).unwrap();
        let settled_then = settle(&db);
        if !away {
            mode(0o755);
        }
        settled_then.unwrap();
        assert_eq!(
            old_column(&paths, "vods", "media_path", vod).as_deref(),
            Some(&*recorded),
            "forgotten (away: {away})"
        );
        if away {
            fs::remove_file(&media).unwrap();
            fs::rename(root.join("away"), &media).unwrap();
        }
        let db = settled(db);
        assert_eq!(db.media_path(vod).unwrap(), Some(crate::db::shown(&paths.source_video(vod, "mp4"))));
        assert_eq!(text(paths.source_video(vod, "mp4")), "video");
    }
}

/// settle takes files only from the library's own folders and 0.7.1's
/// clip folder: a row naming another file of the user's, or a network
/// path (never looked at), is left as it was, the file where it is
/// ("nothing of the user's is brought into the library", `library.rs`'s
/// module doc).
#[test]
fn a_row_naming_another_folder_is_left_its_path_never_looked_at() {
    let (root, paths) = new_library("settle-elsewhere");
    let private = root.join("Documents/taxes.pdf");
    write(&private, b"private");
    let (vod, clip, stretch) = as_071(&paths, |db| {
        let vod = vod_in(db, "v");
        (vod, db.add_clip(vod, 1.0, 2.0, "c", true).unwrap().id, db.request(vod, 10.0, Some(20.0)).unwrap().id)
    });
    let conn = rusqlite::Connection::open(paths.db()).unwrap();
    let sql = "UPDATE vods SET media_path = ?2, audio_path = ?3 WHERE id = ?1";
    conn.execute(sql, params![vod, crate::db::shown(&private), r"\\server\share\a.m4a"]).unwrap();
    let sql = "UPDATE renders SET file_path = ?2, status = 'ready' WHERE clip_id = ?1";
    conn.execute(sql, params![clip, "//server/share/c.mp4"]).unwrap();
    conn.execute("UPDATE stretches SET audio = ?2 WHERE id = ?1", params![stretch, r"\\?\UNC\server\share\s.mka"])
        .unwrap();
    drop(conn);
    let db = settled(Db::open_in(&paths).unwrap());
    assert!(!paths.source_video(vod, "pdf").exists(), "the user's file brought into the library");
    assert_eq!(db.media_path(vod).unwrap(), None);
    assert_eq!(text(&private), "private");
    let old = |sql: &str, id: i64| -> Option<String> { db.conn.query_row(sql, [id], |r| r.get(0)).unwrap() };
    assert_eq!(old("SELECT media_path FROM vods WHERE id = ?1", vod), Some(crate::db::shown(&private)), "kept");
    assert_eq!(old("SELECT audio_path FROM vods WHERE id = ?1", vod).as_deref(), Some(r"\\server\share\a.m4a"));
    assert_eq!(old("SELECT file_path FROM renders WHERE clip_id = ?1", clip).as_deref(), Some("//server/share/c.mp4"));
    assert_eq!(
        old("SELECT audio FROM stretches WHERE id = ?1", stretch).as_deref(),
        Some(r"\\?\UNC\server\share\s.mka")
    );
}

/// A library from someone else, a VOD's picture in it crafted to name a file
/// outside the pictures' folder: read as none, while the names the app gives
/// them (`thumbs.rs`), and "" for a VOD that has none, are read as they are.
#[test]
fn a_crafted_picture_name_is_read_as_no_picture() {
    let (_root, paths) = new_library("crafted-thumb");
    let db = settled(Db::open_in(&paths).unwrap());
    let vod = vod_in(&db, "v");
    let read = |name: &str| {
        db.set_thumb(vod, name).unwrap();
        db.vod(vod).unwrap().unwrap().thumb
    };
    for name in ["../victim.jpg", r"..\victim.jpg", "/victim.jpg", "7-1.jpg/../../victim.jpg", "7-1.txt", "victim.jpg"]
    {
        assert_eq!(read(name), None, "{name}");
    }
    for name in ["7-1700000000000.jpg", "7-5.png", "7.jpg", ""] {
        assert_eq!(read(name).as_deref(), Some(name));
    }
}

/// A library from someone else, its extension columns crafted to name
/// a file outside it (`clips/<id>./../../../victim.txt`): read as no file,
/// or as one where the library builds it, so deleting the clip or the
/// VOD's files deletes nothing of the user's ("nothing of the user's is
/// brought into the library", `library.rs`'s module doc).
#[test]
fn a_crafted_extension_never_names_a_file_outside_the_library() {
    let (root, paths) = new_library("crafted-ext");
    let victim = root.join("victim.txt");
    write(&victim, b"the user's own");
    // From the work folder, and from a folder of the VOD's own.
    let (ext, far) = ("/../../../victim.txt", "/../../../../../../victim.txt");
    let (vod, clip, stretch) = {
        let db = settled(Db::open_in(&paths).unwrap());
        let vod = vod_in(&db, "v");
        let clip = db.add_clip(vod, 1.0, 2.0, "c", true).unwrap().id;
        let stretch = db.request(vod, 10.0, Some(20.0)).unwrap().id;
        // Each old column set to the path its crafted extension builds,
        // so settle takes the row for done.
        let built = |p: PathBuf| crate::db::shown(&p);
        let sql = "UPDATE renders SET file_ext = ?2, file_path = ?3, status = 'ready' WHERE clip_id = ?1";
        db.conn.execute(sql, params![clip, far, built(paths.clip_file(clip, far))]).unwrap();
        db.conn
            .execute(
                "UPDATE vods SET video_ext = ?2, media_path = ?3, audio_ext = ?4, audio_path = ?5 WHERE id = ?1",
                params![vod, far, built(paths.source_video(vod, far)), ext, built(paths.source_audio(vod, ext))],
            )
            .unwrap();
        let sql = "UPDATE stretches SET audio_ext = ?2, audio = ?3 WHERE id = ?1";
        db.conn.execute(sql, params![stretch, ext, built(paths.source_section(vod, stretch, ext))]).unwrap();
        (vod, clip, stretch)
    };
    // The crafted library's folders come with it: "<id>." in each.
    for dir in [paths.clip_home(clip).clips(), paths.vod_home(vod).media(), paths.work()] {
        fs::create_dir_all(dir.join(format!("{clip}."))).unwrap();
        fs::create_dir_all(dir.join(format!("{vod}."))).unwrap();
    }
    fs::create_dir_all(paths.work().join(format!("{vod}.s{stretch}."))).unwrap();
    let db = settled(Db::open_in(&paths).unwrap());
    let named = [
        db.clip(clip).unwrap().unwrap().file_path,
        db.media_path(vod).unwrap(),
        db.audio_path(vod).unwrap(),
        db.playable_path(vod).unwrap(),
        db.stretch(stretch).unwrap().unwrap().audio,
    ];
    for file in named.into_iter().flatten() {
        let real = fs::canonicalize(&file).ok();
        assert!(real != fs::canonicalize(&victim).ok(), "{file} is the user's file outside the library");
        // What deleting the clip or the VOD's files does with it.
        let _ = fs::remove_file(&file);
    }
    assert_eq!(text(&victim), "the user's own");
}

/// A VOD's file on this computer outside the library stays where it is,
/// its path kept: the user's own (`library.rs`'s module doc).
#[test]
fn a_vods_own_file_outside_the_library_stays_where_it_is() {
    let (root, paths) = new_library("settle-own");
    let song = root.join("Music/song.mp3");
    write(&song, b"song");
    let vod = as_071(&paths, |db| vod_in(db, "own"));
    let sql = "UPDATE vods SET source_path = ?2 WHERE id = ?1";
    rusqlite::Connection::open(paths.db()).unwrap().execute(sql, params![vod, song.to_string_lossy()]).unwrap();
    let db = settled(Db::open_in(&paths).unwrap());
    let own = db.vod(vod).unwrap().unwrap();
    assert_eq!((own.source_path, own.received), (Some(song.to_string_lossy().into_owned()), false));
    assert_eq!(text(&song), "song");
    assert!(!paths.source_received(vod, "mp3").exists(), "brought in as a received file");
}

/// 0.7.1 recorded a VOD's own file, or its kept video, as its audio too.
/// Such an audio isn't a file of its own to move: the row forgets it (the
/// audio is known from the file) and the file is left where it is
/// (library.rs, `own_files` and `step`).
#[test]
fn a_vods_audio_that_is_its_own_file_or_kept_video_is_left() {
    let (root, paths) = new_library("settle-audio-own");
    let (own, kept) = as_071(&paths, |db| (vod_in(db, "own"), vod_in(db, "kept")));
    let song = root.join("Music/song.mp3");
    let video = paths.shared().media().join(format!("Talk [{kept:06}].mp4"));
    write(&song, b"song");
    write(&video, b"video");
    let conn = rusqlite::Connection::open(paths.db()).unwrap();
    let sql = "UPDATE vods SET source_path = ?2, audio_path = ?2 WHERE id = ?1";
    conn.execute(sql, params![own, song.to_string_lossy()]).unwrap();
    let sql = "UPDATE vods SET media_path = ?2, audio_path = ?2 WHERE id = ?1";
    conn.execute(sql, params![kept, video.to_string_lossy()]).unwrap();
    drop(conn);
    let db = settled(Db::open_in(&paths).unwrap());
    let audio = |id| {
        db.conn.query_row("SELECT audio_path FROM vods WHERE id = ?1", [id], |r| r.get::<_, Option<String>>(0)).unwrap()
    };
    assert_eq!((audio(own), audio(kept)), (None, None), "no audio of its own recorded");
    assert_eq!(db.audio_path(own).unwrap(), Some(song.to_string_lossy().into_owned()), "known from its file");
    assert_eq!(db.audio_path(kept).unwrap(), Some(crate::db::shown(&paths.source_video(kept, "mp4"))));
    assert_eq!(text(&song), "song");
    assert_eq!(text(paths.source_video(kept, "mp4")), "video");
    assert!(fs::read_dir(paths.work()).unwrap().next().is_none(), "nothing put in the audio folder");
}

/// A file received from a drop in a library that has moved: its row names
/// the folder it was in, which isn't here, and the file is known by the
/// name of that folder (`media/received`) and its name, found in this
/// library's own (library.rs, `received`).
#[test]
fn a_received_file_of_a_moved_library_is_known_by_its_folders_name() {
    let (root, paths) = new_library("settle-received-moved");
    let vod = as_071(&paths, |db| vod_in(db, "received"));
    write(&paths.shared().received().join("from a zip.mkv"), b"dropped");
    let gone = root.join("old home/lib/media/received/from a zip.mkv");
    let sql = "UPDATE vods SET source_path = ?2 WHERE id = ?1";
    rusqlite::Connection::open(paths.db()).unwrap().execute(sql, params![vod, gone.to_string_lossy()]).unwrap();
    let db = settled(Db::open_in(&paths).unwrap());
    let moved = db.vod(vod).unwrap().unwrap();
    assert!(moved.received, "still a received file, not the user's own");
    assert_eq!(moved.source_path, Some(crate::db::shown(&paths.source_received(vod, "mkv"))));
    assert_eq!(text(paths.source_received(vod, "mkv")), "dropped");
}

/// A library moved while a received file was still where it arrived, there
/// or where files arrived till 0.7.3: the file is found in the same folder
/// of this library and is its VOD's still, moved to its place, or waiting
/// where it is while that's taken (library.rs `waiting_here`).
#[test]
fn a_received_file_still_where_it_arrived_is_found_in_a_moved_library() {
    for folder in ["arriving", "incoming"] {
        for taken in [false, true] {
            let (root, paths) = new_library("settle-waiting-moved");
            let db = settled(Db::open_in(&paths).unwrap());
            let here = paths.shared().received().join(folder).join("Day 6.mp4");
            write(&here, b"dropped");
            let gone = root.join("old home/lib/media/received").join(folder).join("Day 6.mp4");
            let vod = dropped_at(&db, &gone);
            let place = paths.source_received(vod, "mp4");
            if taken {
                write(&place, b"someone's own");
            }
            let db = settled(db);
            let kept = if taken { &here } else { &place };
            let path = db.vod(vod).unwrap().unwrap().source_path;
            assert_eq!(path, Some(crate::db::shown(kept)), "{folder}, its place taken: {taken}");
            assert_eq!(text(kept), "dropped", "{folder}, its place taken: {taken}");
        }
    }
}

/// A file dropped since under the same name isn't a moved library's VOD's,
/// whose own didn't come with it: neither is touched (library.rs
/// `waiting_here`: "only a file no newer than it").
#[test]
fn a_file_received_since_is_not_taken_for_a_moved_librarys() {
    let (root, paths) = new_library("settle-received-since");
    let db = settled(Db::open_in(&paths).unwrap());
    let gone = root.join("old home/lib/media/received/arriving/Day 6.mp4");
    let vod = dropped_at(&db, &gone);
    let since = paths.received_incoming().join("Day 6.mp4");
    write(&since, b"another");
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
    fs::File::options().write(true).open(&since).unwrap().set_modified(later).unwrap();
    let db = settled(db);
    assert_eq!(text(&since), "another");
    assert_eq!(db.vod(vod).unwrap().unwrap().source_path, Some(gone.to_string_lossy().into_owned()));
}

/// A video of the user's on another computer, in a folder named like the one
/// for received files, stays theirs, its path never looked at: a file of its
/// name in this library's own isn't taken for it ("a network path ... its
/// path never looked at", `library.rs`'s module doc). (On Unix a path
/// starting with two slashes is a folder of this computer's, but it's a
/// network path to the app: `local::is_remote`.)
#[test]
fn a_network_path_is_not_looked_at_for_a_received_file() {
    for server in [r"\\server\share\", "//server/share/"] {
        let (_root, paths) = new_library("settle-received-network");
        let db = settled(Db::open_in(&paths).unwrap());
        let vod = vod_in(&db, "theirs");
        let here = paths.shared().received().join("Day 6.mkv");
        write(&here, b"another");
        let theirs = format!("{server}media/received/Day 6.mkv");
        db.set_source_path(vod, &theirs).unwrap();
        let db = settled(db);
        let vod = db.vod(vod).unwrap().unwrap();
        assert_eq!((vod.source_path, vod.received), (Some(theirs), false));
        assert_eq!(text(&here), "another");
    }
}

/// A folder no file goes into or out of, as a full disk refuses one, or
/// Windows one that's open: let go of with this, so the test's can go.
#[cfg(unix)]
struct Refusing(PathBuf);

#[cfg(unix)]
impl Refusing {
    fn new(folder: PathBuf) -> Self {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();
        Refusing(folder)
    }
}

#[cfg(unix)]
impl Drop for Refusing {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
    }
}

/// A row whose file can't be moved (a disk full) is left to the next start,
/// and said: `settle` fails saying how many, the other rows are still
/// done, and the next start moves it (library.rs, `settle`). A folder that
/// refuses new names is the disk that refuses.
#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_moved_is_left_to_the_next_start_and_said() {
    let (_root, paths) = new_library("settle-refused");
    let (vod, stretch) = as_071(&paths, |db| {
        let vod = vod_in(db, "v");
        (vod, db.request(vod, 10.0, Some(20.0)).unwrap().id)
    });
    let video = paths.shared().media().join(format!("Old [{vod:06}].mp4"));
    let section = paths.work().join(format!("{vod}.s{stretch}.mka"));
    write(&video, b"video");
    write(&section, b"section");
    let conn = rusqlite::Connection::open(paths.db()).unwrap();
    conn.execute("UPDATE vods SET media_path = ?2 WHERE id = ?1", params![vod, video.to_string_lossy()]).unwrap();
    conn.execute("UPDATE stretches SET audio = ?2 WHERE id = ?1", params![stretch, section.to_string_lossy()]).unwrap();
    drop(conn);
    let db = Db::open_in(&paths).unwrap();
    let refusing = Refusing::new(paths.shared().media());
    let said = settle(&db).unwrap_err().to_string();
    assert_eq!(said, "1 not moved, left for the next start");
    assert_eq!(text(&video), "video", "left where it was");
    let recorded = old_column(&paths, "vods", "media_path", vod);
    assert_eq!(recorded, Some(video.to_string_lossy().into_owned()));
    assert_eq!(text(paths.source_section(vod, stretch, "mka")), "section", "the other row was done");
    drop(refusing);
    settle(&db).unwrap();
    assert_eq!(text(paths.source_video(vod, "mp4")), "video");
    assert_eq!(db.media_path(vod).unwrap(), Some(crate::db::shown(&paths.source_video(vod, "mp4"))));
}

/// Paths are inside a folder by whole names, as the filesystem compares
/// them: not by their start, not in any case on Windows and macOS, and a
/// network path (`\\server\share`, `//server/share`) is in no local folder
/// (library.rs, `named_inside` and `inside`).
#[test]
fn inside_is_by_whole_names_and_without_case_on_windows_and_macos_and_a_network_path_is_in_no_folder() {
    let root = crate::TempDir::new("inside");
    let (lib, lib2) = (root.join("lib"), root.join("lib2"));
    write(&lib.join("a.mp4"), b"");
    write(&lib2.join("a.mp4"), b"");
    assert!(inside(&lib.join("a.mp4"), &lib));
    assert!(!inside(&lib2.join("a.mp4"), &lib), "a sibling whose name starts the same");
    assert!(!inside(&lib, &lib), "the folder itself");
    assert!(!named_inside(&lib, &lib), "the folder itself, as written");
    assert!(!named_inside(&lib2.join("a.mp4"), &lib), "a sibling whose name starts the same, as written");
    assert!(named_inside(&lib.join("a.mp4"), &lib));
    let capitals = cfg!(any(windows, target_os = "macos")) || written_otherwise(&lib) == lib.to_string_lossy();
    assert_eq!(inside(Path::new(&written_otherwise(&lib.join("a.mp4"))), &lib), capitals);
    assert_eq!(named_inside(Path::new(&written_otherwise(&lib.join("a.mp4"))), &lib), capitals);
    for network in [r"\\server\share\a.mp4", "//server/share/a.mp4", r"\\?\UNC\server\share\a.mp4"] {
        assert!(!named_inside(Path::new(network), &lib), "{network}");
        assert!(!may_take(Path::new(network), &lib), "{network}");
    }
    let server = Path::new("//server/share");
    assert!(!may_take(&server.join("a.mp4"), &server.join("..")), "a network folder isn't a local one");
    assert!(may_take(&lib.join("a.mp4"), &lib));
    assert!(!may_take(&lib2.join("a.mp4"), &lib));
}

/// The rule of what the app may take or delete is looked at on disk too:
/// a link inside the folder to a file elsewhere isn't the app's to take
/// (the doc comment of `may_take` in library.rs).
#[cfg(unix)]
#[test]
fn a_link_inside_the_folder_to_a_file_elsewhere_is_not_the_apps_to_take() {
    let root = crate::TempDir::new("may-take-link");
    let (lib, elsewhere) = (root.join("lib"), root.join("elsewhere"));
    write(&lib.join("a.mp4"), b"");
    write(&elsewhere.join("b.mp4"), b"");
    std::os::unix::fs::symlink(elsewhere.join("b.mp4"), lib.join("link.mp4")).unwrap();
    assert!(may_take(&lib.join("a.mp4"), &lib));
    assert!(!may_take(&lib.join("link.mp4"), &lib));
}

/// A path with `.` or `..` in it isn't taken, though it would come to a
/// file inside the folder: it's written as inside only by whole names
/// (the doc comment of `named_inside` in library.rs).
#[test]
fn a_path_with_dots_in_it_is_not_the_apps_to_take() {
    let root = crate::TempDir::new("may-take-dots");
    let lib = root.join("lib");
    write(&lib.join("a.mp4"), b"");
    assert!(!may_take(&lib.join("sub/../a.mp4"), &lib));
}

/// A row done already (its old column is the path its extension builds) is
/// left as it is, though its file has since gone: settle forgets only what
/// 0.7.1 recorded and couldn't find (`library.rs`'s module doc).
#[test]
fn a_row_already_done_is_left_as_it_is_when_its_file_has_gone() {
    let (_root, paths) = new_library("settle-done");
    let vod = {
        let db = settled(Db::open_in(&paths).unwrap());
        let vod = vod_in(&db, "v");
        let video = paths.source_video(vod, "mp4");
        write(&video, b"video");
        db.set_media_path(vod, Some(&crate::db::shown(&video))).unwrap();
        vod
    };
    fs::remove_file(paths.source_video(vod, "mp4")).unwrap();
    drop(settled(Db::open_in(&paths).unwrap()));
    let built = Some(crate::db::shown(&paths.source_video(vod, "mp4")));
    assert_eq!(old_column(&paths, "vods", "media_path", vod), built);
    assert_eq!(old_column(&paths, "vods", "video_ext", vod).as_deref(), Some("mp4"));
}

/// A link in the library's folder to a file elsewhere is never taken into
/// the library, even when a row names a file of that name: "nothing of the
/// user's is brought into the library" (`library.rs`'s module doc).
#[cfg(unix)]
#[test]
fn a_link_in_the_library_to_the_users_file_is_not_taken_in() {
    let (root, paths) = new_library("settle-link-in");
    let vod = as_071(&paths, |db| vod_in(db, "v"));
    let private = root.join("Documents/talk.mp4");
    write(&private, b"private");
    fs::create_dir_all(paths.shared().media()).unwrap();
    std::os::unix::fs::symlink(&private, paths.shared().media().join("Talk.mp4")).unwrap();
    // A row from a library that has moved: its folder isn't here.
    let named = root.join("old home/lib/media/Talk.mp4");
    let sql = "UPDATE vods SET media_path = ?2 WHERE id = ?1";
    rusqlite::Connection::open(paths.db()).unwrap().execute(sql, params![vod, named.to_string_lossy()]).unwrap();
    drop(settled(Db::open_in(&paths).unwrap()));
    assert_eq!(text(&private), "private", "the user's file stays where it is");
    assert!(!paths.source_video(vod, "mp4").exists(), "brought into the library");
    assert_eq!(
        old_column(&paths, "vods", "media_path", vod),
        Some(named.to_string_lossy().into_owned()),
        "its row as it was"
    );
}

/// A received file named by one path spelled two ways, the folder files are
/// received into a link to the one they're kept in, is one file: it stays
/// (library.rs `one_name`: "Nothing if `old` isn't where files arrive";
/// `arrived`: "nor is that folder one, to a folder of the user's").
#[cfg(unix)]
#[test]
fn a_received_file_whose_two_paths_are_one_name_stays() {
    let (_root, paths) = new_library("settle-one-name");
    let db = settled(Db::open_in(&paths).unwrap());
    let vod = vod_in(&db, "v");
    // As one received before 0.7.5 has it: no folder of its own.
    db.conn.execute("UPDATE vods SET folder = NULL WHERE id = ?1", [vod]).unwrap();
    paths.set_vod_home(vod, None);
    let kept = paths.source_received(vod, "mp4");
    write(&kept, b"dropped");
    let _ = fs::remove_dir_all(paths.received_incoming());
    std::os::unix::fs::symlink(paths.shared().received(), paths.received_incoming()).unwrap();
    let named = paths.received_incoming().join(kept.file_name().unwrap());
    db.set_source_path(vod, &named.to_string_lossy()).unwrap();
    let db = settled(db);
    assert_eq!(text(&kept), "dropped");
    assert_eq!(db.vod(vod).unwrap().unwrap().source_path, Some(crate::db::shown(&kept)));
}

/// A file of the user's own that only looks like a moved library's received
/// one stays where it is, its path kept: it isn't in a `media/received`
/// folder, or is still there, though the library has a received file of
/// the same name (`library.rs`'s module doc and `received`).
#[test]
fn a_file_outside_the_library_named_like_a_received_one_stays_where_it_is() {
    let (root, paths) = new_library("settle-not-received");
    let ours = ["a.mkv", "b.mkv", "c.mkv"];
    for name in ours {
        write(&paths.shared().received().join(name), b"ours");
    }
    let wrong_parent = root.join("home/lib/media/other/a.mkv");
    let wrong_grandparent = root.join("home/lib/data/received/b.mkv");
    let still_there = root.join("home/lib/media/received/c.mkv");
    write(&still_there, b"theirs");
    let outside = [&wrong_parent, &wrong_grandparent, &still_there];
    let vods = as_071(&paths, |db| ours.map(|name| vod_in(db, name)));
    let conn = rusqlite::Connection::open(paths.db()).unwrap();
    for (vod, path) in vods.iter().zip(outside) {
        let sql = "UPDATE vods SET source_path = ?2 WHERE id = ?1";
        conn.execute(sql, params![vod, path.to_string_lossy()]).unwrap();
    }
    drop(conn);
    let db = settled(Db::open_in(&paths).unwrap());
    for (vod, path) in vods.iter().zip(outside) {
        let v = db.vod(*vod).unwrap().unwrap();
        assert_eq!((v.source_path, v.received), (Some(path.to_string_lossy().into_owned()), false), "{path:?}");
    }
    for name in ours {
        assert_eq!(text(paths.shared().received().join(name)), "ours", "{name} taken as another's");
    }
    assert_eq!(text(&still_there), "theirs");
}

/// A VOD with a folder of its own and a clip of it, once 0.7.3 was opened on
/// their library: it moves the video and the clip to the shared folders,
/// where it builds them, and records them there. Their ids, and the two
/// files, each holding the name of the column it's recorded in.
fn moved_in_073(paths: &Paths) -> (i64, i64, [PathBuf; 2]) {
    let (vod, clip) = {
        let db = settled(Db::open_in(paths).unwrap());
        let vod = vod_in(&db, "v");
        let clip = db.add_clip(vod, 1.0, 2.0, "c", true).unwrap().id;
        db.set_media_path(vod, Some(&crate::db::shown(&paths.source_video(vod, "mp4")))).unwrap();
        let file = crate::db::shown(&paths.clip_file(clip, "mp4"));
        db.set_clip_file(clip, 1.0, 2.0, ClipStatus::Ready, Some(&file), None).unwrap();
        (vod, clip)
    };
    assert_ne!(paths.vod_home(vod), paths.shared());
    let files = [paths.shared().media().join(format!("{vod}.mp4")), paths.shared().clips().join(format!("{clip}.mp4"))];
    let conn = rusqlite::Connection::open(paths.db()).unwrap();
    let sql = ["UPDATE vods SET media_path = ?2 WHERE id = ?1", "UPDATE renders SET file_path = ?2 WHERE clip_id = ?1"];
    for ((file, sql), (id, column)) in files.iter().zip(sql).zip([(vod, "media_path"), (clip, "file_path")]) {
        write(file, column.as_bytes());
        conn.execute(sql, params![id, crate::db::shown(file)]).unwrap();
    }
    (vod, clip, files)
}

/// The files `moved_in_073` moved, back in the VOD's own folder.
fn are_back(db: &Db, paths: &Paths, (vod, clip, theirs): &(i64, i64, [PathBuf; 2])) {
    let ours = [paths.source_video(*vod, "mp4"), paths.clip_file(*clip, "mp4")];
    assert_eq!(ours.each_ref().map(text), ["media_path", "file_path"]);
    assert!(theirs.iter().all(|file| !file.exists()), "left in the shared folders");
    let ours = ours.map(|file| Some(crate::db::shown(&file)));
    assert_eq!([db.media_path(*vod).unwrap(), db.clip(*clip).unwrap().unwrap().file_path], ours);
    let recorded = [("vods", "media_path", *vod), ("renders", "file_path", *clip)];
    assert_eq!(recorded.map(|(table, column, id)| old_column(paths, table, column, id)), ours);
}

/// 0.7.3, opened on this library (it knows nothing of `vods.folder`, nor of
/// the mark that keeps later versions out), moves a VOD's video and clip to
/// the shared folders; the next start here has them back in the VOD's own
/// folder. A received file it leaves, taking it for the user's own
/// (`library.rs`'s module doc).
#[test]
fn a_vods_files_073_moved_to_the_shared_folders_come_back_to_its_own() {
    let (_root, paths) = new_library("settle-from-073");
    let moved = moved_in_073(&paths);
    let db = settled(Db::open_in(&paths).unwrap());
    are_back(&db, &paths, &moved);
}

/// Those that can't be moved back yet (another program has them open) are
/// where 0.7.3 left them, for the player and the clip bar too, which would
/// let go of a clip whose file it takes for gone; the next start moves them
/// (db.rs `moved_or_built`).
#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_moved_back_is_where_073_left_it() {
    let (_root, paths) = new_library("settle-from-073-refused");
    let moved = moved_in_073(&paths);
    let (vod, clip, theirs) = &moved;
    let db = Db::open_in(&paths).unwrap();
    let refusing = [paths.shared().media(), paths.shared().clips()].map(Refusing::new);
    assert!(settle(&db).is_err(), "moved after all");
    let named =
        [db.media_path(*vod).unwrap(), db.playable_path(*vod).unwrap(), db.clip(*clip).unwrap().unwrap().file_path];
    let [video, cut] = theirs.each_ref().map(|file| Some(crate::db::shown(file)));
    assert_eq!(named, [video.clone(), video, cut]);
    drop(refusing);
    are_back(&settled(db), &paths, &moved);
}

/// A kept video that can't be moved back is still the VOD's once its row has
/// let go of it, deleted or its VOD removed: it's deleted where 0.7.3 left it
/// as soon as it can be, at whichever start that is (db.rs
/// `VideoLeft::Moved`).
#[cfg(unix)]
#[test]
fn a_video_that_cannot_be_moved_back_is_deleted_where_073_left_it() {
    let forget: [fn(&Db, i64); 2] =
        [|db, vod| db.set_media_path(vod, None).unwrap(), |db, vod| db.set_gone(vod).unwrap()];
    for forget in forget {
        let (_root, paths) = new_library("settle-from-073-deleted");
        let (vod, _, [video, _]) = moved_in_073(&paths);
        let db = Db::open_in(&paths).unwrap();
        let refusing = Refusing::new(paths.shared().media());
        assert!(settle(&db).is_err(), "moved after all");
        for _ in 0..2 {
            // Again, as an erasure begun again does.
            forget(&db, vod);
            assert!(crate::pipeline::remove_media(&db, &paths, vod).unwrap(), "said to be gone");
        }
        assert_eq!(text(&video), "media_path");
        drop(refusing);
        let db = settled(db);
        assert_eq!(db.media_path(vod).unwrap(), None, "it has it again");
        assert!(!crate::pipeline::remove_media(&db, &paths, vod).unwrap());
        assert!(!video.exists(), "left in the shared folder");
        assert!(!paths.source_video(vod, "mp4").exists(), "moved to its own");
        assert_eq!(db.video_left(vod).unwrap(), None);
    }
}

/// So is one 0.7.1 kept, which that named for its title.
#[cfg(unix)]
#[test]
fn a_video_that_cannot_be_moved_is_deleted_under_the_name_071_gave_it() {
    let (_root, paths) = new_library("settle-071-deleted");
    let vod = as_071(&paths, |db| vod_in(db, "v"));
    let video = paths.shared().media().join(format!("Old [{vod:06}].mp4"));
    write(&video, b"kept");
    let sql = "UPDATE vods SET media_path = ?2 WHERE id = ?1";
    rusqlite::Connection::open(paths.db()).unwrap().execute(sql, params![vod, crate::db::shown(&video)]).unwrap();
    let db = Db::open_in(&paths).unwrap();
    let refusing = Refusing::new(paths.shared().media());
    assert!(settle(&db).is_err(), "moved after all");
    db.set_gone(vod).unwrap();
    drop(refusing);
    assert!(!crate::pipeline::remove_media(&db, &paths, vod).unwrap());
    assert!(!video.exists(), "left in the shared folder");
}

/// Downloaded again, a VOD's video takes the place of one still being
/// deleted, wherever that is: while it can't be deleted the download is
/// refused, or nothing would know of it any more (pipeline.rs `claim_media`).
#[cfg(unix)]
#[test]
fn a_video_kept_again_waits_for_the_one_073_left() {
    let (_root, paths) = new_library("settle-from-073-again");
    let (vod, _, [video, _]) = moved_in_073(&paths);
    let db = Db::open_in(&paths).unwrap();
    let refusing = Refusing::new(paths.shared().media());
    assert!(settle(&db).is_err(), "moved after all");
    db.set_media_path(vod, None).unwrap();
    assert!(crate::pipeline::claim_media(&db, &paths, vod, None).is_err());
    assert!(db.video_left(vod).unwrap().is_some(), "forgotten");
    drop(refusing);
    crate::pipeline::claim_media(&db, &paths, vod, None).unwrap();
    assert!(!video.exists(), "left in the shared folder");
}

/// A file of someone's with a VOD's or a clip's name in the shared folder,
/// which 0.7.3 took for the row's own, as it looks nowhere else (a library
/// moved, then opened there first), doesn't replace the one in the row's own
/// folder, and stays where it is (`library.rs`, `settle_file`).
#[test]
fn a_file_073_took_for_a_rows_own_does_not_replace_it() {
    let (_root, paths) = new_library("settle-from-073-theirs");
    let (vod, clip, theirs) = moved_in_073(&paths);
    let own = [paths.source_video(vod, "mp4"), paths.clip_file(clip, "mp4")];
    own.iter().for_each(|file| write(file, b"its own"));
    let db = settled(Db::open_in(&paths).unwrap());
    assert_eq!(own.each_ref().map(text), ["its own"; 2]);
    assert_eq!(theirs.each_ref().map(text), ["media_path", "file_path"]);
    let named = [db.media_path(vod).unwrap(), db.clip(clip).unwrap().unwrap().file_path];
    assert_eq!(named, own.map(|file| Some(crate::db::shown(&file))));
}

/// A VOD received from another app's drop, with its picture, in a folder of
/// its own; then deleted from the library as 0.7.3 does it: its row goes,
/// and its files are looked for in the shared folders alone. Its id, and the
/// two files.
fn removed_in_073(paths: &Paths) -> (i64, [PathBuf; 2]) {
    let (vod, files) = {
        let db = settled(Db::open_in(paths).unwrap());
        let vod = vod_in(&db, "v");
        let received = paths.source_received(vod, "mp4");
        db.set_received(vod, &crate::db::shown(&received)).unwrap();
        (vod, [received, paths.vod_home(vod).thumbs().join(format!("{vod}-5.jpg"))])
    };
    assert_ne!(paths.vod_home(vod), paths.shared());
    files.iter().for_each(|file| write(file, b"its"));
    let conn = rusqlite::Connection::open(paths.db()).unwrap();
    conn.execute("DELETE FROM vods WHERE id = ?1", [vod]).unwrap();
    // The next start knows the homes of the rows there are.
    paths.forget_homes();
    (vod, files)
}

/// 0.7.3, opened on this library, leaves the received file and the picture
/// of a VOD removed there, which it doesn't find in the VOD's own folder:
/// the next start here deletes them (`finish_removed`), and the folder,
/// whose name says which VOD it was. A file someone put beside them stays.
#[test]
fn what_073_leaves_of_a_vod_removed_there_goes_at_the_next_start() {
    let (_root, paths) = new_library("removed-in-073");
    let (_, files) = removed_in_073(&paths);
    let db = settled(Db::open_in(&paths).unwrap());
    finish_removed(&db).unwrap();
    for file in &files {
        assert!(!file.exists(), "{} left", file.display());
    }
    assert!(!files[0].ancestors().nth(3).unwrap().exists(), "its folder left");
    assert!(db.removed_vods().unwrap().is_empty(), "still noted");
    drop(db);

    let (_root, paths) = new_library("removed-in-073-beside");
    let (_, files) = removed_in_073(&paths);
    let theirs = files.clone().map(|file| file.with_file_name("wedding.mp4"));
    theirs.iter().for_each(|file| write(file, b"theirs"));
    finish_removed(&settled(Db::open_in(&paths).unwrap())).unwrap();
    assert!(files.iter().all(|file| !file.exists()) && theirs.iter().all(|file| text(file) == "theirs"));
}

/// A kept video a power cut put back once its VOD was removed (the rename
/// undone, the row's deletion not) goes at the next start too, by what the
/// VOD's row said it had; one the row never said it had stays, as someone
/// may have put it there (`finish_removed`).
#[test]
fn a_removed_vods_video_back_after_a_power_cut_goes_at_the_next_start() {
    let (_root, paths) = new_library("removed-power-cut");
    let db = settled(Db::open_in(&paths).unwrap());
    let (had, never_had) = (vod_in(&db, "a"), vod_in(&db, "b"));
    let [video, theirs] = [had, never_had].map(|vod| paths.source_video(vod, "mp4"));
    db.set_media_path(had, Some(&crate::db::shown(&video))).unwrap();
    db.delete_vod(had).unwrap();
    db.delete_vod(never_had).unwrap();
    write(&video, b"back");
    write(&theirs, b"theirs");
    finish_removed(&db).unwrap();
    assert!(!video.exists(), "the removed VOD's video stayed");
    assert_eq!(text(&theirs), "theirs");
}

/// A removed VOD's file that another VOD was added from is that one's now,
/// the user's own, and stays (`pipeline::added_from`).
#[test]
fn a_removed_vods_file_another_vod_was_added_from_stays() {
    let (_root, paths) = new_library("removed-added-from");
    let (_, [received, picture]) = removed_in_073(&paths);
    let db = settled(Db::open_in(&paths).unwrap());
    let other = vod_in(&db, "other");
    db.set_source_path(other, &crate::db::shown(&received)).unwrap();
    finish_removed(&db).unwrap();
    assert_eq!(text(&received), "its");
    assert!(!picture.exists(), "its picture stayed");
}

/// Nothing is deleted through a link in place of the VOD's folder, a file of
/// the user's named as the app's is among what it leads to
/// (`finish_removed`).
#[cfg(unix)]
#[test]
fn a_removed_vods_files_are_not_deleted_through_a_link() {
    let (root, paths) = new_library("removed-link");
    let (vod, [received, _]) = removed_in_073(&paths);
    let home = received.ancestors().nth(3).unwrap().to_path_buf();
    let elsewhere = root.join("elsewhere");
    fs::rename(&home, &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &home).unwrap();
    finish_removed(&settled(Db::open_in(&paths).unwrap())).unwrap();
    assert_eq!(text(elsewhere.join("media").join("received").join(format!("{vod}.mp4"))), "its");
}
