//! The specs of deleting everything: first what must stay, then what goes,
//! then what a start finds after the app was killed on the way. Every path
//! is in the test's own temporary folder.

use super::*;
use crate::fetch::VodInfo;
use crate::testkit::{Library, Media, PowerCut, TempDir};

/// Writes `text` at `path`, its folder made if need be.
fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn size(path: &Path) -> u64 {
    std::fs::metadata(path).unwrap().len()
}

/// A library with a site's VOD and a file on this computer in it.
fn library() -> Library {
    let lib = Library::new();
    lib.add_site_vod("twitch", "2901646294", "Day 3", 600.0);
    lib.add_file("Holiday.mp4", &Media::video(60.0));
    lib
}

/// Clip `n` of the library's first VOD, made: its id and its file.
fn made_clip(lib: &Library) -> (i64, PathBuf) {
    let vod = lib.db.listed_vods().unwrap().into_iter().find(|v| v.source_path.is_none()).unwrap();
    let clip = lib.db.add_clip(vod.id, 10.0, 20.0, "", true).unwrap();
    let file = lib.db.next_clip_file(clip.id, "mp4").unwrap();
    // (Each its own length: on Windows two alike may look like one, `file_id`.)
    write(&file, &"c".repeat(100 + clip.id as usize));
    let status = crate::db::ClipStatus::Ready;
    assert!(lib.db.set_clip_file(clip.id, 10.0, 20.0, status, Some(&file.to_string_lossy()), None).unwrap());
    (clip.id, file)
}

/// Asked for of the library `db` at `paths`, the app quit (which closes it)
/// and started again, the new library opened.
fn erase(paths: &Paths, db: Db) -> Outcome {
    ask(paths, &db).unwrap();
    drop(db);
    start(paths).unwrap().0
}

/// A start on `paths`, its web view cleared: what it says of what was asked,
/// if anything, and the library it opened.
fn start(paths: &Paths) -> Option<(Outcome, Db)> {
    let (resumed, db) = started(paths);
    let outcome = resumed?.outcome()?;
    assert!(!outcome.is_all() || !paths.erasing().exists(), "still asked");
    Some((outcome, db))
}

/// `start`, for what the app does with it while it runs.
fn started(paths: &Paths) -> (Option<Resumed>, Db) {
    // (As a start has them: no library has told them its homes yet.)
    let paths = &Paths { old_clips: paths.old_clips.clone(), ..Paths::split(&paths.root, &paths.local) };
    let mut resumed = resume(paths);
    paths.ensure().unwrap();
    let db = Db::open_in(paths).unwrap();
    if let Some(resumed) = &mut resumed {
        resumed.finish(paths, &db).unwrap();
        resumed.web_cleared(paths, true);
    }
    (resumed, db)
}

const GONE: Outcome =
    Outcome { deleted: true, begun: true, note: None, left: Vec::new(), stays: Vec::new(), web: false };

/// What `outcome` says stays, each with how many files it is.
fn said(outcome: &Outcome) -> Vec<(Why, String, usize)> {
    outcome.stays.iter().map(|s| (s.why, s.path.clone(), s.files)).collect()
}

fn shown(path: &Path) -> String {
    crate::tools::shown(path)
}

/// Writes each of `files`, five bytes long, changed at a time of its own: on
/// Windows two alike may look like one, `file_id`.
fn write_each(files: &[PathBuf]) {
    for (n, file) in files.iter().enumerate() {
        write(file, "12345");
        let at = SystemTime::now() - Duration::from_secs(n as u64);
        std::fs::File::options().write(true).open(file).unwrap().set_modified(at).unwrap();
    }
}

/// `video`, VOD `vod`'s, under the name a drag out gives it: that name.
fn named(lib: &Library, vod: i64, video: &Path) -> PathBuf {
    let name = lib.paths.given_names(vod).join("Day 3.mp4");
    std::fs::create_dir_all(name.parent().unwrap()).unwrap();
    std::fs::hard_link(video, &name).unwrap();
    name
}

/// The file at `path` added to the library as it is (`local::probe`).
fn added(db: &Db, path: &Path) {
    let path = real(path).to_string_lossy().into_owned();
    let info = VodInfo {
        platform: crate::local::PLATFORM.into(),
        platform_id: path.clone(),
        url: path.clone(),
        title: "Mine".into(),
        channel: None,
        channel_login: None,
        channel_url: None,
        duration: Some(60.0),
        thumbnail: None,
        published: None,
        started_at: None,
    };
    let (vod, _) = db.add_vod(&info).unwrap();
    db.set_source_path(vod.id, &path).unwrap();
}

/// VOD 1's video as downloaded, recorded.
fn downloaded(lib: &Library) -> PathBuf {
    let video = lib.paths.source_video(1, "mp4");
    write(&video, "12345");
    lib.db.set_media_path(1, Some(&video.to_string_lossy())).unwrap();
    video
}

// What stays.

/// "A video added from this computer stays" (erase.rs), one the library also
/// has as its own too; and it isn't said to stay in the app's folders.
#[test]
fn a_video_added_from_this_computer_stays() {
    let lib = library();
    let mine = lib.files.join("Holiday.mp4");
    let listed = list(&lib.paths, &lib.db).unwrap();
    assert_eq!((listed.added, listed.videos), (1, 0));
    assert_eq!((listed.blocked, listed.others), (vec![], vec![]));
    let mut asked = Erasure::of(&lib.paths, &lib.db).unwrap();
    let inside = lib.paths.source_video(1, "mp4");
    write(&inside, "the user's");
    asked.videos.insert(inside.clone());
    asked.spared.push(inside.clone());
    asked.write(&lib.paths).unwrap();
    drop(lib.db);
    let (outcome, _) = start(&lib.paths).unwrap();
    assert_eq!(said(&outcome), [(Why::Added, shown(&inside), 1)]);
    assert!(mine.is_file() && inside.is_file());
}

/// "One inside the app's own folders has to be moved out first" (erase.rs
/// `blocked`), wherever in them: the list says which, and nothing is asked.
#[test]
fn a_video_added_inside_the_apps_folders_has_to_be_moved_out_first() {
    let lib = library();
    let shared = lib.paths.shared();
    let own = lib.paths.vod_home(1).media();
    let places = [lib.paths.root.clone(), shared.media(), shared.clips(), lib.paths.work(), own];
    let mut inside = Vec::new();
    for (n, folder) in places.iter().enumerate() {
        let file = folder.join(format!("{}.mp4", 70 + n));
        write(&file, "the user's");
        added(&lib.db, &file);
        inside.push(file);
    }
    let blocked = list(&lib.paths, &lib.db).unwrap().blocked;
    assert_eq!(blocked.len(), inside.len());
    for file in &inside {
        assert!(blocked.iter().any(|b| b.contains(&shown(&real(file)))), "{} isn't named", file.display());
    }
    assert!(ask(&lib.paths, &lib.db).is_err());
    assert!(!lib.paths.erasing().exists());
    for (n, file) in inside.iter().enumerate() {
        std::fs::rename(file, lib.files.join(format!("moved-{n}.mp4"))).unwrap();
    }
    assert_eq!(erase(&lib.paths, lib.db), GONE);
    for n in 0..inside.len() {
        assert!(lib.files.join(format!("moved-{n}.mp4")).is_file());
    }
}

/// "which files they are, as a folder may be there twice" (erase.rs
/// `Spared`): a video added by another path to one in the app's folders is
/// known for the same file, and stays. It isn't said to be in them. (Two
/// names of one file, as a test can't mount a folder twice.)
#[test]
fn a_video_added_by_another_path_stays() {
    let lib = library();
    let file = downloaded(&lib);
    let other = lib.files.join("Same.mp4");
    std::fs::hard_link(&file, &other).unwrap();
    added(&lib.db, &other);
    let listed = list(&lib.paths, &lib.db).unwrap();
    assert_eq!((listed.blocked, listed.added, listed.videos), (vec![], 2, 0));
    assert_eq!(said(&erase(&lib.paths, lib.db)), [(Why::Added, shown(&file), 1)]);
    assert!(file.is_file() && other.is_file());
}

/// "What stays is said before it's confirmed (`list`) and after" (erase.rs):
/// so is a clip's file that is also a video added from this computer, as
/// 0.7.1's clips, linked into the clips folder, are where the user added one
/// from the Videos folder.
#[test]
fn a_clips_file_the_user_added_too_is_said_before_as_after() {
    let lib = library();
    let (_, clip) = made_clip(&lib);
    let original = lib.files.join("Best of.mp4");
    std::fs::hard_link(&clip, &original).unwrap();
    added(&lib.db, &original);
    let listed = list(&lib.paths, &lib.db).unwrap();
    assert_eq!((listed.blocked, listed.made), (vec![], 0));
    let outcome = erase(&lib.paths, lib.db);
    assert_eq!(said(&outcome), [(Why::Added, shown(&clip), 1)]);
    assert_eq!(listed.others, outcome.stays);
    assert!(clip.is_file() && original.is_file());
}

/// "What stays is said before it's confirmed (`list`) and after" (erase.rs):
/// a folder that can't be looked in stays with what's in it, one of the
/// app's or one further down, and it's said to.
#[cfg(unix)]
#[test]
fn a_folder_that_cant_be_looked_in_is_said_to_stay() {
    use std::os::unix::fs::PermissionsExt;
    let lib = library();
    let folders = [lib.paths.work(), lib.paths.shared().storyboards().join("1")];
    for folder in &folders {
        write(&folder.join("1.m4a"), "sound");
    }
    let mode = |mode| {
        for folder in &folders {
            std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).unwrap();
        }
    };
    mode(0o000);
    let listed = list(&lib.paths, &lib.db).unwrap().others;
    ask(&lib.paths, &lib.db).unwrap();
    drop(lib.db);
    let outcome = start(&lib.paths).map(|(outcome, _)| outcome);
    mode(0o755);
    let after = outcome.unwrap().stays;
    for folder in &folders {
        let said = |all: &[Staying]| all.iter().any(|s| s.path == shown(folder) && s.files == 1);
        assert!(said(&listed), "not before: {listed:?}");
        assert!(said(&after), "not after: {after:?}");
        assert!(folder.join("1.m4a").is_file());
    }
}

/// A video the library has on another computer isn't looked at (erase.rs
/// `may_be_inside`): neither for the list nor for the deleting. (On Unix a
/// path starting with two slashes is a network path to the app, but leads to
/// a file of this computer's: here one in the app's own folder, which it
/// would be said to be in if it were looked at.)
#[cfg(unix)]
#[test]
fn a_video_on_another_computer_isnt_looked_at() {
    let lib = library();
    let file = lib.paths.shared().media().join("Holiday.mp4");
    write(&file, "the user's");
    let id = lib.db.listed_vods().unwrap().into_iter().find(|v| v.source_path.is_some()).unwrap().id;
    lib.db.set_source_path(id, &format!("/{}", real(&file).display())).unwrap();
    let listed = list(&lib.paths, &lib.db).unwrap();
    assert_eq!((listed.blocked, listed.added), (vec![], 1), "it was looked at");
    let outcome = erase(&lib.paths, lib.db);
    assert_eq!(said(&outcome), [(Why::Other, shown(&file), 1)], "it was looked at");
    assert!(file.is_file());
}

/// "Any other file stays" (erase.rs): in the data folder, which Settings
/// opens, and in the app's own folders, those all VODs share and those one
/// has of its own (`homes`), though named much as the app names
/// its files there, or as a download's whole file, for a VOD whose video
/// isn't here nor on its way. Those in the app's folders are named, before
/// and after, and so are copies of the library ("a copy of the library this
/// version doesn't make"), but not the web view's own database, which it has
/// open.
#[test]
fn a_file_the_app_didnt_name_stays() {
    for own in [false, true] {
        a_file_the_app_didnt_name_stays_in(own);
    }
}

fn a_file_the_app_didnt_name_stays_in(own: bool) {
    let lib = library();
    let (clip, _) = made_clip(&lib);
    let home = if own { lib.paths.vod_home(1) } else { lib.paths.shared() };
    let (media, footage) = (home.media(), home.footage());
    let beside = ["notes.txt", "hsts-storage.sqlite", "My videos/1.mp4"].map(|name| lib.paths.root.join(name));
    let copies = ["library copy.sqlite", "library-backup-2026-12-24.sqlite", "library-v47.sqlite-journal"]
        .map(|name| lib.paths.root.join(name));
    let inside = [
        media.join("1.mp4"),
        media.join("Holiday.mp4"),
        media.join("Holiday [2019].mp4"),
        media.join("1.f1.mp4"),
        media.join("1.temp.mp4"),
        media.join("1.1080p.f399.mp4"),
        media.join("1. My talk.mp4.part"),
        media.join("Trip").join("01.mp4"),
        media.join("Trip").join("2024.05.01.mp4"),
        media.join("received").join("Old [7].mov"),
        media.join("received").join("incoming").join("Talk.mp4.part"),
        lib.paths.received_incoming().join("Talk.mp4"),
        home.thumbs().join("mine.mp4"),
        home.storyboards().join("x").join("mine.mp4"),
        footage.join("mine.mp4"),
        footage.join("1-12-2024.mkv"),
        lib.paths.work().join("01.mp4"),
        lib.paths.models().join("mine.onnx"),
        lib.paths.bin().join("mine"),
        home.clips().join("Best of.mp4"),
    ];
    let project = lib.paths.clip_names(clip).join("my project.drp");
    beside.iter().chain(&copies).chain(&inside).chain([&project]).for_each(|f| write(f, "the user's"));
    let others = list(&lib.paths, &lib.db).unwrap().others;
    assert_eq!(others.iter().map(|s| s.files).sum::<usize>(), copies.len() + inside.len(), "{others:?}");
    let outcome = erase(&lib.paths, lib.db);
    assert!(outcome.deleted && !outcome.is_all());
    for file in beside.iter().chain(&copies).chain(&inside).chain([&project]) {
        assert!(file.is_file(), "{} went", file.display());
    }
    for (why, path, files) in [
        (Why::Copy, copies[0].clone(), 1),
        (Why::Copy, copies[1].clone(), 1),
        (Why::Copy, copies[2].clone(), 1),
        (Why::Other, media.clone(), 7),
        (Why::Other, media.join("Trip"), 2),
        (Why::Other, lib.paths.bin().join("mine"), 1),
        (Why::Given, project, 1),
    ] {
        assert!(said(&outcome).contains(&(why, shown(&path), files)), "{} isn't named", path.display());
    }
}

/// Files being received go where the app noted the folder as its own
/// (`Paths::received_incoming_note`); elsewhere, and where they arrived till
/// 0.7.3, only the one a VOD has.
#[test]
fn files_arriving_go_where_the_folder_is_the_apps() {
    let lib = library();
    let (arriving, before) = (lib.paths.received_incoming(), lib.paths.received_incoming_before());
    let mut info = lib.db.vod(1).unwrap().unwrap().info;
    info.platform = crate::local::PLATFORM.into();
    info.url = before.join("Day 4.mp4").to_string_lossy().into_owned();
    write(Path::new(&info.url), "received");
    lib.db.add_received(&info).unwrap();
    let gone = [
        before.join("Day 4.mp4"),
        arriving.join("Day 5.mp4"),
        arriving.join("Day 6.mp4.part"),
        lib.paths.received_incoming_note(),
    ];
    gone.iter().for_each(|f| write(f, "received"));
    let mine = before.join("Talk.mp4");
    write(&mine, "the user's");
    let outcome = erase(&lib.paths, lib.db);
    assert_eq!(said(&outcome), [(Why::Other, shown(&mine), 1)]);
    assert!(gone.iter().all(|f| !f.exists()) && mine.is_file());
}

/// A received VOD's file found again elsewhere on this computer
/// (`Db::set_source_path`) is the user's.
#[test]
fn a_received_vods_file_found_elsewhere_stays() {
    let lib = library();
    let mut info = lib.db.vod(1).unwrap().unwrap().info;
    info.platform = crate::local::PLATFORM.into();
    info.url = lib.paths.received_incoming().join("Day 4.mp4").to_string_lossy().into_owned();
    let vod = lib.db.add_received(&info).unwrap();
    let mine = lib.files.join("Day 4.mp4");
    write(&mine, "the user's");
    lib.db.set_source_path(vod.id, &mine.to_string_lossy()).unwrap();
    assert_eq!(list(&lib.paths, &lib.db).unwrap().added, 2);
    assert_eq!(erase(&lib.paths, lib.db), GONE);
    assert!(mine.is_file());
}

/// "Symbolic links aren't followed" (erase.rs): one to a file and one to a
/// folder in the app's folders stay, with what they lead to, and are named
/// before and after.
#[cfg(unix)]
#[test]
fn nothing_goes_through_a_link() {
    use std::os::unix::fs::symlink;
    let lib = library();
    let own = lib.files.join("mine");
    for file in ["1.mp4", "deep/1.peaks"] {
        write(&own.join(file), "the user's");
    }
    let shared = lib.paths.shared();
    std::fs::create_dir_all(shared.clips()).unwrap();
    std::fs::create_dir_all(shared.peaks()).unwrap();
    let links = [shared.clips().join("1.mp4"), shared.peaks().join("deep")];
    symlink(own.join("1.mp4"), &links[0]).unwrap();
    symlink(own.join("deep"), &links[1]).unwrap();
    let named: Vec<String> = links.iter().map(|l| shown(l)).collect();
    let listed = list(&lib.paths, &lib.db).unwrap().others;
    assert_eq!(
        listed.iter().map(|s| (s.why, s.path.clone())).collect::<Vec<_>>(),
        named.iter().map(|l| (Why::Link, l.clone())).collect::<Vec<_>>()
    );
    let outcome = erase(&lib.paths, lib.db);
    assert_eq!(outcome.stays, listed);
    assert!(own.join("1.mp4").is_file() && own.join("deep/1.peaks").is_file(), "a file went through a link");
    assert!(links.iter().all(|l| is_link(l)), "a link went");
}

/// A link beside the library, one in place of a file of the app's too, is
/// named and stays, and so does what it leads to.
#[cfg(unix)]
#[test]
fn a_link_beside_the_library_is_named() {
    let lib = library();
    let mine = lib.files.join("mine.json");
    write(&mine, "the user's");
    std::os::unix::fs::symlink(&mine, lib.paths.settings()).unwrap();
    assert_eq!(said(&erase(&lib.paths, lib.db)), [(Why::Link, shown(&lib.paths.settings()), 1)]);
    assert!(mine.is_file() && is_link(&lib.paths.settings()));
}

/// A link "in place of a folder of the app's is refused" (erase.rs
/// `blocked`), naming it; one put there since it was asked isn't gone
/// through, and is named after.
#[cfg(unix)]
#[test]
fn a_folder_that_is_a_link_is_named() {
    use std::os::unix::fs::symlink;
    // The folder all VODs share, and one a VOD has of its own.
    for (since, shared) in [(false, true), (false, false), (true, true), (true, false)] {
        let lib = library();
        let own = lib.files.join("mine");
        write(&own.join("1.mp4"), "the user's");
        let media = if shared { lib.paths.shared().media() } else { lib.paths.vod_home(1).media() };
        std::fs::create_dir_all(&media).unwrap();
        let link = || {
            std::fs::remove_dir(&media).unwrap();
            symlink(&own, &media).unwrap();
        };
        if !since {
            link();
            let blocked = list(&lib.paths, &lib.db).unwrap().blocked;
            assert!(blocked.len() == 1 && blocked[0].starts_with(&shown(&media)), "{blocked:?}");
            assert!(ask(&lib.paths, &lib.db).is_err());
            assert!(start(&lib.paths).is_none());
        } else {
            ask(&lib.paths, &lib.db).unwrap();
            drop(lib.db);
            link();
            assert_eq!(said(&start(&lib.paths).unwrap().0), [(Why::Link, shown(&media), 1)]);
        }
        assert!(own.join("1.mp4").is_file(), "a file went through the link (since: {since})");
    }
}

/// So is one anywhere on the way to a VOD's own files (homes.rs
/// `Folders::links`), or one in place of the folder of all of them.
#[cfg(unix)]
#[test]
fn a_link_anywhere_on_the_way_to_a_vods_files_is_named() {
    for level in ["sources", "sources/twitch.tv", "sources/twitch.tv/2901646294", "edits", "edits/7"] {
        let lib = library();
        let video = downloaded(&lib);
        write(&lib.paths.edits().join("7/clips/notes.txt"), "the user's");
        let (folder, away) = (lib.paths.local.join(level), lib.files.join("away"));
        std::fs::rename(&folder, &away).unwrap();
        std::os::unix::fs::symlink(&away, &folder).unwrap();
        let blocked = list(&lib.paths, &lib.db).unwrap().blocked;
        assert!(blocked.len() == 1 && blocked[0].starts_with(&shown(&folder)), "{level}: {blocked:?}");
        assert!(ask(&lib.paths, &lib.db).is_err(), "{level}");
        assert!(start(&lib.paths).is_none() && video.is_file(), "{level}");
    }
}

/// "Each is asked again just before its file is deleted" (erase.rs
/// `Guard`): a folder swapped for a link to one of the user's after its
/// files were listed.
#[cfg(unix)]
#[test]
fn a_folder_swapped_for_a_link_while_deleting_isnt_gone_through() {
    let lib = library();
    let video = downloaded(&lib);
    let own = lib.files.join("mine");
    write(&own.join("1.mp4"), "the user's");
    let asked = Erasure::of(&lib.paths, &lib.db).unwrap();
    let found = asked.find(&lib.paths);
    assert!(found.goes.iter().any(|f| f.path == video));
    let media = lib.paths.vod_home(1).media();
    std::fs::rename(&media, lib.files.join("away")).unwrap();
    std::os::unix::fs::symlink(&own, &media).unwrap();
    let left = Guard::new(&lib.paths, &asked.spared).delete_all(found.goes);
    assert_eq!(left.iter().map(|(f, _)| &f.path).collect::<Vec<_>>(), [&video]);
    assert!(own.join("1.mp4").is_file(), "it went through the link");
}

/// A library a newer version used isn't half deleted (erase.rs `blocked`):
/// it's refused, saying what to do.
#[test]
fn a_library_a_newer_version_used_is_refused() {
    let lib = library();
    let newer = crate::db::MIGRATIONS.len() + 1;
    lib.db.conn.execute_batch(&format!("PRAGMA user_version = {newer};")).unwrap();
    assert!(ask(&lib.paths, &lib.db).unwrap_err().to_string().contains("Update VODscribe first"));
    assert!(resume(&lib.paths).is_none());
}

/// A library whose own file is a link to one elsewhere isn't deleted: it's
/// refused, and nothing goes.
#[cfg(unix)]
#[test]
fn a_library_that_is_a_link_is_refused() {
    let lib = library();
    let elsewhere = lib.files.join("library.sqlite");
    std::fs::rename(lib.paths.db(), &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, lib.paths.db()).unwrap();
    assert!(ask(&lib.paths, &lib.db).is_err());
    assert!(resume(&lib.paths).is_none());
    assert!(elsewhere.is_file());
}

/// A library kept on another disk, its whole folder a link there
/// (`Paths::linked_folders`: "the library's own folder may be reached through
/// a link"), goes as any other does, and what else is on that disk stays.
#[cfg(unix)]
#[test]
fn a_library_kept_on_another_disk_goes() {
    let lib = library();
    let video = downloaded(&lib);
    let (_, clip) = made_clip(&lib);
    let disk = lib.files.join("disk");
    let (there, users) = (disk.join("app.vodscribe"), disk.join("mine.mp4"));
    write(&users, "the user's");
    std::fs::rename(&lib.paths.local, &there).unwrap();
    std::os::unix::fs::symlink(&there, &lib.paths.local).unwrap();
    assert!(video.is_file() && clip.is_file());
    assert_eq!(list(&lib.paths, &lib.db).unwrap().blocked, Vec::<String>::new());
    assert_eq!(erase(&lib.paths, lib.db), GONE);
    assert!(!video.exists() && !clip.exists() && users.is_file());
    // The next library is there too.
    assert!(!there.join("sources").exists() && there.join("library.sqlite").is_file());
    assert!(is_link(&lib.paths.local));
}

/// "A clip's file another app was given stays, as when its clip is deleted"
/// (erase.rs; `Db::hand_out_clip`, `Db::hand_out_clip_file`): the name it
/// was given by, or the clip's own file where that's what it was given.
#[test]
fn a_clips_file_another_app_was_given_stays() {
    let lib = library();
    let (named, own) = made_clip(&lib);
    let name = lib.paths.clip_names(named).join("Day 3 clip.mp4");
    std::fs::create_dir_all(name.parent().unwrap()).unwrap();
    std::fs::hard_link(&own, &name).unwrap();
    lib.db.hand_out_clip(named).unwrap();
    let (itself, given) = made_clip(&lib);
    lib.db.hand_out_clip_file(itself).unwrap();
    let listed = list(&lib.paths, &lib.db).unwrap();
    // The first clip's own file goes, but its bytes stay, under that name.
    let bytes = size(&name) + size(&given);
    assert_eq!((listed.given, listed.given_bytes, listed.made), (2, bytes, 0));
    let outcome = erase(&lib.paths, lib.db);
    assert_eq!(said(&outcome), [(Why::Given, shown(&lib.paths.sources()), 2)]);
    assert!(name.is_file(), "the name another app was given went");
    assert!(given.is_file(), "the file another app was given went");
    assert!(!own.exists(), "the clip's own file stayed");
}

/// A clip deleted before left the file another app was given, which no clip
/// has: "any file in the clips folder the library doesn't say is its own to
/// delete" stays (erase.rs).
#[test]
fn a_file_a_deleted_clip_left_another_app_stays() {
    let lib = library();
    let (clip, own) = made_clip(&lib);
    let name = lib.paths.clip_names(clip).join("Day 3 clip.mp4");
    write(&name, "given");
    lib.db.delete_clip(clip).unwrap();
    let outcome = erase(&lib.paths, lib.db);
    assert_eq!(said(&outcome), [(Why::Given, shown(&lib.paths.sources()), 2)]);
    assert!(name.is_file() && own.is_file());
}

/// "A VOD's video another app was given" stays (erase.rs), kept or received:
/// the name it was given under, the app's own going, or the file itself. All
/// it's then known by is what's said to stay.
#[test]
fn a_video_another_app_was_given_stays() {
    let lib = library();
    let own = downloaded(&lib);
    let name = named(&lib, 1, &own);
    lib.db.give_video(1, &name).unwrap();
    let itself = lib.add_site_vod("vimeo", "2", "A talk", 60.0).id;
    let kept = lib.paths.source_video(itself, "mp4");
    write(&kept, "123456");
    lib.db.set_media_path(itself, Some(&kept.to_string_lossy())).unwrap();
    lib.db.give_video(itself, &kept).unwrap();
    let mut info = lib.db.vod(1).unwrap().unwrap().info;
    info.platform = crate::local::PLATFORM.into();
    info.url = lib.paths.received_incoming().join("Day 4.mp4").to_string_lossy().into_owned();
    let dropped = lib.db.add_received(&info).unwrap().id;
    let received = lib.paths.source_received(dropped, "mp4");
    write(&received, "1234567");
    lib.db.set_received(dropped, &received.to_string_lossy()).unwrap();
    lib.db.give_video(dropped, &received).unwrap();
    let listed = list(&lib.paths, &lib.db).unwrap();
    // The first one's own file goes, but its bytes stay, under that name.
    assert_eq!((listed.given, listed.given_bytes, listed.videos), (3, 5 + 6 + 7, 0));
    assert_eq!(listed.others, vec![]);
    let outcome = erase(&lib.paths, lib.db);
    assert_eq!(said(&outcome), [(Why::Given, shown(&lib.paths.sources()), 3)]);
    assert!(name.is_file(), "the name another app was given went");
    assert!(kept.is_file() && received.is_file(), "the file another app was given went");
    assert!(!own.exists(), "the app's own file stayed");
    assert!(Erasure::read(&lib.paths).unwrap().given.is_empty(), "the videos are still named one by one");
}

/// Dragged out and called off, a video's name goes with it, and the folders
/// it was in: it counts once.
#[test]
fn a_videos_name_no_other_app_took_goes() {
    let lib = library();
    let video = downloaded(&lib);
    let name = named(&lib, 1, &video);
    let listed = list(&lib.paths, &lib.db).unwrap();
    assert_eq!((listed.videos, listed.given, listed.others), (size(&video), 0, vec![]));
    assert_eq!(erase(&lib.paths, lib.db), GONE);
    assert!(!name.exists() && !video.exists());
    assert!(!lib.paths.sources().exists(), "its folders stayed, empty");
}

/// "0.7.1's clip folder isn't the app's own" (erase.rs): the clips there
/// stay, one the library reads from there too, and the page is told.
#[test]
fn clips_in_the_videos_folder_stay() {
    let lib = library();
    let old = lib.files.join("VODscribe");
    let paths = lib.paths.clone().with_old_clips(&old);
    let (clip, file) = made_clip(&lib);
    let there = old.join("Day 3.mp4");
    write(&there, "made by 0.7.1");
    let sql = "UPDATE renders SET file_ext = NULL, make = NULL, file_path = ?2 WHERE clip_id = ?1";
    lib.db.conn.execute(sql, rusqlite::params![clip, there.to_string_lossy()]).unwrap();
    assert!(list(&paths, &lib.db).unwrap().old_clips);
    assert_eq!(said(&erase(&paths, lib.db)), [(Why::Old, shown(&old), 1)]);
    assert!(there.is_file());
    // (Which make it is isn't known, so it's one still being recorded.)
    assert!(!file.exists());
}

/// What was asked names files only to be compared with those found in the
/// app's folders: a file listed there from elsewhere isn't deleted.
#[test]
fn what_was_asked_cant_name_a_file_elsewhere() {
    let lib = library();
    let mine = lib.files.join("mine.mp4");
    write(&mine, "the user's");
    let mut asked = Erasure::of(&lib.paths, &lib.db).unwrap();
    asked.clips.insert(mine.clone());
    asked.videos.insert(mine.clone());
    asked.clips.insert(lib.paths.shared().clips().join("..").join("..").join("files").join("mine.mp4"));
    asked.write(&lib.paths).unwrap();
    drop(lib.db);
    assert_eq!(start(&lib.paths).unwrap().0, GONE);
    assert!(mine.is_file());
}

/// "a copy of them elsewhere, with this file in it, is another library"
/// (erase.rs `Erasure::root`): nothing of it goes, and it's asked no more.
#[test]
fn a_copy_of_the_folder_isnt_what_was_asked() {
    let lib = library();
    ask(&lib.paths, &lib.db).unwrap();
    let copy = Paths::new(lib.files.join("copy"));
    copy.ensure().unwrap();
    std::fs::copy(lib.paths.erasing(), copy.erasing()).unwrap();
    write(&copy.db(), "another library");
    assert!(resume(&copy).is_none());
    assert!(copy.db().is_file());
    assert!(!copy.erasing().exists());
}

/// "it has changed since it was asked": nothing goes, the user is told, and
/// the start after doesn't delete it either (erase.rs).
#[test]
fn a_library_used_since_it_was_asked_stays() {
    let lib = library();
    ask(&lib.paths, &lib.db).unwrap();
    drop(lib.db);
    let later = SystemTime::now() + QUITTING + Duration::from_secs(5);
    std::fs::File::options().write(true).open(lib.paths.db()).unwrap().set_modified(later).unwrap();
    let (outcome, db) = start(&lib.paths).unwrap();
    assert!(!outcome.deleted);
    assert!(outcome.note.unwrap().contains("changed since you asked"));
    assert_eq!(db.listed_vods().unwrap().len(), 2);
    assert!(start(&lib.paths).is_none(), "asked again");
}

/// "it was asked too long ago" (erase.rs `EXPIRES`): the restart never came,
/// or the folder was put back from a backup. Nothing goes, then or later.
#[test]
fn asked_too_long_ago_nothing_goes() {
    let lib = library();
    ask(&lib.paths, &lib.db).unwrap();
    drop(lib.db);
    let mut asked = Erasure::read(&lib.paths).unwrap();
    asked.at -= EXPIRES.as_millis() as u64 + 1000;
    asked.write(&lib.paths).unwrap();
    let (outcome, db) = start(&lib.paths).unwrap();
    assert!(!outcome.deleted && outcome.note.unwrap().contains("soon enough"));
    assert_eq!(db.listed_vods().unwrap().len(), 2);
    assert!(start(&lib.paths).is_none(), "asked still");
}

/// "one asked of a version with others isn't this one's to go on with"
/// (erase.rs `LAYOUT`): nothing goes, and it's said.
#[test]
fn asked_of_a_version_with_other_folders_nothing_goes() {
    let lib = library();
    let video = downloaded(&lib);
    ask(&lib.paths, &lib.db).unwrap();
    let mut asked: serde_json::Value = serde_json::from_slice(&std::fs::read(lib.paths.erasing()).unwrap()).unwrap();
    asked["layout"] = (LAYOUT + 1).into();
    asked["step"] = "moving".into();
    write(&lib.paths.erasing(), &asked.to_string());
    drop(lib.db);
    let (outcome, db) = start(&lib.paths).unwrap();
    assert!(!outcome.deleted && outcome.note.unwrap().contains("Another version"));
    assert_eq!(db.listed_vods().unwrap().len(), 2);
    assert!(video.is_file());
}

/// "Where the request can't be deleted ... a file beside it says so"
/// (erase.rs `withdraw`): no start deletes anything, though the request is
/// there still. Asked again, it's done. (A folder in its place can't be
/// deleted as a file is on any system.)
#[test]
fn a_request_that_cant_be_deleted_is_taken_back_all_the_same() {
    let lib = library();
    let video = downloaded(&lib);
    ask(&lib.paths, &lib.db).unwrap();
    drop(lib.db);
    let (at, away) = (lib.paths.erasing(), lib.files.join("away.json"));
    std::fs::rename(&at, &away).unwrap();
    std::fs::create_dir(&at).unwrap();
    withdraw(&lib.paths).unwrap();
    std::fs::remove_dir(&at).unwrap();
    std::fs::rename(&away, &at).unwrap();
    assert!(start(&lib.paths).is_none());
    assert!(video.is_file(), "it was done");
    assert!(!at.exists() && !withdrawn(&lib.paths).exists(), "the request stayed");
    assert_eq!(erase(&lib.paths, Db::open_in(&lib.paths).unwrap()), GONE);
}

/// The same with the request open in another app, as a virus scanner may
/// have a file just written.
#[cfg(windows)]
#[test]
fn a_request_another_app_has_open_is_taken_back() {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    let lib = library();
    ask(&lib.paths, &lib.db).unwrap();
    let open = std::fs::File::options().read(true).share_mode(FILE_SHARE_READ).open(lib.paths.erasing()).unwrap();
    withdraw(&lib.paths).unwrap();
    assert!(lib.paths.erasing().exists(), "it could be deleted");
    drop((open, lib.db));
    let (resumed, db) = started(&lib.paths);
    assert!(resumed.is_none());
    assert_eq!(db.listed_vods().unwrap().len(), 2);
}

/// "neither could be done, and a start may still do what was asked"
/// (erase.rs `withdraw`): the user is told, and which file to delete.
#[cfg(unix)]
#[test]
fn a_request_that_cant_be_taken_back_is_said() {
    let lib = library();
    ask(&lib.paths, &lib.db).unwrap();
    drop(lib.db);
    let mut asked = Erasure::read(&lib.paths).unwrap();
    asked.at -= EXPIRES.as_millis() as u64 + 1000;
    asked.write(&lib.paths).unwrap();
    read_only(&lib.paths.local, true);
    let outcome = resume(&lib.paths).unwrap().outcome().unwrap();
    read_only(&lib.paths.local, false);
    assert!(!outcome.deleted && !outcome.begun);
    let note = outcome.note.unwrap();
    assert!(note.contains("may still delete your data") && note.contains(&shown(&lib.paths.erasing())), "{note}");
    assert!(lib.paths.db().is_file());
}

/// Taken back (the app couldn't stop its writes), the next start deletes nothing.
#[test]
fn asked_and_withdrawn_nothing_goes() {
    let lib = library();
    ask(&lib.paths, &lib.db).unwrap();
    withdraw(&lib.paths).unwrap();
    assert!(start(&lib.paths).is_none());
    assert_eq!(lib.db.listed_vods().unwrap().len(), 2);
}

/// Not asked, a start deletes nothing.
#[test]
fn not_asked_nothing_goes() {
    let lib = library();
    let (_, clip) = made_clip(&lib);
    list(&lib.paths, &lib.db).unwrap();
    assert!(start(&lib.paths).is_none());
    assert!(clip.is_file());
}

// What goes.

/// Every kind of file the app keeps at `paths`, written, for the library
/// `db` whose VOD 1 is a site's: in the folder it has of its own, an edit's,
/// and the one all shared before 0.7.5.
fn everything(paths: &Paths, db: &Db) -> Vec<PathBuf> {
    let video = paths.source_video(1, "mp4");
    db.set_media_path(1, Some(&video.to_string_lossy())).unwrap();
    let mut info = db.vod(1).unwrap().unwrap().info;
    info.platform = crate::local::PLATFORM.into();
    info.url = paths.received_incoming().join("Day 4.mp4").to_string_lossy().into_owned();
    let vod = db.add_received(&info).unwrap();
    let received = paths.source_received(vod.id, "mp4");
    db.set_received(vod.id, &received.to_string_lossy()).unwrap();
    let clip = db.add_clip(1, 1.0, 2.0, "", true).unwrap().id;
    let edit = db.add_edit("Best of").unwrap().id;
    let (own, shared) = (paths.vod_home(1), paths.shared());
    let files = vec![
        paths.settings(),
        paths.settings().with_extension("tmp"),
        paths.root.join("settings-broken-2026-11-08.json"),
        paths.root.join("layers-broken-2026-12-24-2.json"),
        paths.root.join("choices-broken-2026-12-24.json"),
        paths.choices(),
        paths.playable(),
        paths.layers(),
        paths.root.join("library-v40.sqlite"),
        paths.replaced(),
        paths.replaced().with_extension("json.part"),
        paths.bin().join("yt-dlp.new"),
        paths.bin().join("ffmpeg.download.part"),
        paths.bin().join("ffmpeg.json"),
        paths.bin().join("deno.turned-down"),
        crate::tools::yt_dlp_cache(&paths.bin()).join("youtube-sigfuncs").join("abc-main-104.json"),
        crate::model::staging_dir(&paths.models(), &crate::model::CPU_MODEL).join("encoder.int8.part"),
        paths.model_dir().join("tokens.txt"),
        paths.gpu_pack().join("lib").join("cuda.so"),
        crate::gpu::staging_dir(&paths.gpu_pack()).join("pack.part"),
        paths.source_thumb("1-1700000000000.jpg"),
        own.peaks().join("1.peaks"),
        own.peaks().join("1.peaks.of"),
        paths.source_storyboard(1, Path::new("/videos/Day 3.mp4")),
        paths.emotes().join("0123456789abcdef0123456789abcdef.webp"),
        paths.cache_word_emotes().join("twitch-video-2901646294.channel.json"),
        paths.source_audio(1, "m4a.part"),
        paths.source_info(1),
        paths.source_video_info(1),
        paths.source_footage_info(1),
        paths.temp_probe(1700000000000),
        paths.temp_chat(1).with_extension("live_chat.json"),
        video,
        own.media().join("1.f399.mp4.part"),
        shared.media().join("1.f399.mp4.part"),
        shared.peaks().join("1.peaks"),
        received,
        paths.received_incoming_note(),
        crate::model::asked_mark(&paths.models()),
        crate::model::turned_down_mark(&paths.models()),
        paths.received_incoming().join("Day 5.mp4.part"),
        paths.source_footage(1, "1-0-60000"),
        paths.clip_thumb(clip),
        paths.clip_thumb(edit),
        paths.trashed(1).join("0"),
        own.clips().join(format!(".{clip}-2.mp4.part")),
        paths.clip_home(edit).clips().join(format!(".{edit}-1.mp4.part")),
        paths.annotations_filter(),
        paths.annotations_filter().with_extension("etag"),
        paths.root.join("library-kept-v41.sqlite"),
        paths.bin().join("yt-dlp.old"),
        // Where versions before 0.7.5 keep what's in the cache folder now.
        paths.local.join("emotes").join("fedcba9876543210fedcba9876543210.gif"),
        paths.local.join("emotes").join("words").join("global-kick.7tv.json"),
        paths.local.join("annotations-filter.bin"),
        paths.root.join("playable.json"),
    ];
    write_each(&files);
    // The video under a name of its own too, which no other app took.
    let name = paths.given_names(1).join("Day 3.mp4");
    std::fs::create_dir_all(name.parent().unwrap()).unwrap();
    std::fs::hard_link(paths.source_video(1, "mp4"), &name).unwrap();
    files.into_iter().chain([name]).collect()
}

/// All that the app made goes, and the folders it's in: the library starts
/// empty, on one folder and on two apart, as on Windows.
#[test]
fn everything_the_app_made_goes() {
    for split in [false, true] {
        let dir = TempDir::new("erase");
        let paths =
            if split { Paths::split(dir.join("roaming"), dir.join("local")) } else { Paths::new(dir.join("data")) };
        paths.ensure().unwrap();
        let db = Db::open_in(&paths).unwrap();
        crate::testkit::library::add_site_vod(&db, "twitch", "2901646294", "Day 3", 600.0);
        let files = everything(&paths, &db);
        let listed = list(&paths, &db).unwrap();
        assert_eq!((listed.videos, listed.tools), (40, 60), "split: {split}");
        assert_eq!((listed.added, listed.others), (0, vec![]), "split: {split}");
        ask(&paths, &db).unwrap();
        drop(db);
        // (The web view is cleared later.)
        assert_eq!(resume(&paths).unwrap().outcome(), Some(Outcome { web: true, ..GONE }));
        for file in files {
            assert!(!file.exists(), "{} stayed (split: {split})", file.display());
        }
        let left: Vec<PathBuf> = [&paths.root, &paths.local].into_iter().flat_map(|d| entries(d)).collect();
        assert!(left.iter().all(|p| *p == paths.erasing()), "left: {left:?}");
        let (outcome, db) = start(&paths).unwrap();
        assert_eq!(outcome, GONE);
        assert!(db.listed_vods().unwrap().is_empty());
    }
}

/// A kept video the app was deleting (`VideoLeft::Deleting`) goes, and so do
/// the whole files a download has on their way, at whatever height
/// (`VideoLeft::Downloading`), one made after it was asked too, as the app
/// quit. In the video's own place, the file goes only once the download is
/// to put one there: "one that doesn't may be someone's own, put there since
/// the download began" (erase.rs `find`).
#[test]
fn a_video_being_deleted_or_downloading_goes() {
    let lib = library();
    let deleting = downloaded(&lib);
    lib.db.set_media_path(1, None).unwrap();
    let on_its_way = lib.add_site_vod("twitch", "2901646295", "Day 4", 600.0).id;
    lib.db.claim_video(on_its_way, None).unwrap();
    let put_there = lib.add_site_vod("twitch", "2901646296", "Day 5", 600.0).id;
    lib.db.claim_video(put_there, Some("mp4")).unwrap();
    let file = |vod: i64, ext: &str| lib.paths.source_video(vod, ext);
    let mut goes = vec![deleting, file(put_there, "mp4")];
    for vod in [on_its_way, put_there] {
        goes.extend(["1080p.mp4", "720p.temp.mp4", "1080p.f399.mp4"].map(|ext| file(vod, ext)));
    }
    let mine = [file(on_its_way, "mp4"), file(on_its_way, "temp.mp4"), file(put_there, "webm")];
    write_each(&[&goes[..], &mine].concat());
    let listed = list(&lib.paths, &lib.db).unwrap();
    assert_eq!((listed.videos, listed.others.iter().map(|s| s.files).sum::<usize>()), (40, mine.len()));
    ask(&lib.paths, &lib.db).unwrap();
    drop(lib.db);
    let late = lib.paths.source_video(on_its_way, "1080p.f251.webm");
    write(&late, "12345");
    goes.push(late);
    let stay = [(Why::Other, shown(&lib.paths.vod_home(on_its_way).media()), 2), (Why::Other, shown(&mine[2]), 1)];
    assert_eq!(said(&start(&lib.paths).unwrap().0), stay);
    for file in &goes {
        assert!(!file.exists(), "{} stayed", file.display());
    }
    for file in &mine {
        assert!(file.is_file(), "{} went", file.display());
    }
}

/// So does one 0.7.3 moved to the shared folder, which couldn't be moved back
/// before it was let go of (`VideoLeft::Moved`).
#[test]
fn a_video_being_deleted_where_073_left_it_goes() {
    let lib = library();
    let video = lib.paths.shared().media().join("1.mp4");
    write(&video, "12345");
    let sql = "UPDATE vods SET video_ext = 'mp4', media_path = ?1 WHERE id = 1";
    lib.db.conn.execute(sql, [video.to_string_lossy()]).unwrap();
    lib.db.set_media_path(1, None).unwrap();
    assert_eq!(list(&lib.paths, &lib.db).unwrap().videos, 5);
    assert_eq!(erase(&lib.paths, lib.db), GONE);
    assert!(!video.exists(), "left in the shared folder");
}

/// The clips' and edits' files go, those a crash left unrecorded too, and
/// the names no other app took.
#[test]
fn clips_no_other_app_was_given_go() {
    let lib = library();
    let (clip, own) = made_clip(&lib);
    let name = lib.paths.clip_names(clip).join("Day 3 clip.mp4");
    std::fs::create_dir_all(name.parent().unwrap()).unwrap();
    std::fs::hard_link(&own, &name).unwrap();
    let unrecorded = lib.db.next_clip_file(clip, "mov").unwrap();
    write(&unrecorded, "made again");
    let listed = list(&lib.paths, &lib.db).unwrap();
    assert_eq!((listed.clips, listed.given), (1, 0));
    assert_eq!(listed.made, size(&own) + size(&unrecorded), "the clip's file once, and the one made again");
    assert_eq!(erase(&lib.paths, lib.db), GONE);
    assert!(!own.exists() && !name.exists() && !unrecorded.exists());
    assert!(!lib.paths.sources().exists());
}

/// A clip's file that a new one replaced, kept for an undo and so in no clip
/// any more, goes too: it's in the app's list of those (`Paths::replaced`;
/// desktop files.rs `ForUndo`). One listed that's another file since stays,
/// as does one that isn't named as a file of its clip is, and one that was
/// given to another app as the new one was about to replace it. An entry this
/// version can't read, a newer one's, loses the list that one alone.
#[test]
fn a_clips_file_kept_for_an_undo_goes() {
    let lib = library();
    let (clip, own) = made_clip(&lib);
    let (itself, given) = made_clip(&lib);
    lib.db.hand_out_clip_file(itself).unwrap();
    let kept = lib.paths.clip_make(clip, 90, "mp4");
    let since = lib.paths.clip_make(clip, 91, "mp4");
    let other = lib.paths.clip_home(clip).clips().join("mine too.mp4");
    for file in [&kept, &since, &other] {
        write(file, &file.to_string_lossy().repeat(9));
    }
    let listed = [(clip, &kept), (clip, &since), (clip, &other), (itself, &given)].map(|(clip, file)| {
        let modified = std::fs::metadata(file).unwrap().modified().unwrap();
        let replaced = serde_json::json!({ "path": file, "size": size(file), "modified": modified });
        serde_json::json!({ "clip": clip, "names": false, "replaced": replaced, "by": null })
    });
    let newer = serde_json::json!({ "gone": kept });
    write(&lib.paths.replaced(), &serde_json::to_string(&[&[newer][..], &listed[..]].concat()).unwrap());
    write(&since, "another file");
    let asked = list(&lib.paths, &lib.db).unwrap();
    assert_eq!(asked.made, size(&own) + size(&kept));
    erase(&lib.paths, lib.db);
    assert!(!own.exists() && !kept.exists(), "kept for good, in no clip and no list");
    assert!(since.is_file() && other.is_file() && given.is_file(), "a file the app can't tell is its own went");
}

/// The GPU add-on's libraries have other names, links the app makes: those
/// go too, and the folder with them, not what a link there leads to.
#[cfg(unix)]
#[test]
fn the_gpu_addons_links_go() {
    use std::os::unix::fs::symlink;
    let lib = library();
    let dir = lib.paths.gpu_pack().join("lib");
    write(&dir.join("libonnxruntime.so.1"), "12345");
    symlink("libonnxruntime.so.1", dir.join("libonnxruntime.so")).unwrap();
    let mine = lib.files.join("mine.so");
    write(&mine, "the user's");
    symlink(&mine, dir.join("other.so")).unwrap();
    assert_eq!(erase(&lib.paths, lib.db), GONE);
    assert!(!lib.paths.gpu_pack().exists() && mine.is_file());
}

/// "A library set aside as it wouldn't open can't be asked: its videos,
/// clips and work files stay" (erase.rs; `db::set_aside`), and are named, as
/// one may be a video added to it, or have been given to another app. Its
/// own file and pictures go.
#[test]
fn of_a_library_set_aside_what_may_be_the_users_stays() {
    let lib = library();
    let aside = lib.paths.aside("library-broken-2026-11-08-2");
    let gone = [
        aside.db(),
        aside.shared().media().join("1.mp4.part"),
        aside.shared().peaks().join("1.peaks"),
        aside.sources().join("twitch.tv/v1/peaks/1.peaks"),
        aside.leftovers(),
        aside.replaced(),
    ];
    gone.iter().for_each(|f| write(f, "12345"));
    let edit = aside.edits().join("4").join("clips").join("4-1.mp4");
    let given = [aside.clip_make(3, 2, "mp4"), aside.clip_names(3).join("Day 3 clip.mp4"), edit.clone()];
    let own = aside.sources().join("twitch.tv/v1/media/1.mp4");
    let videos = [aside.source_video(71, "mp4"), aside.source_audio(2, "m4a"), own];
    given.iter().chain(&videos).for_each(|f| write(f, "perhaps the user's"));
    let users = lib.paths.root.join("library-broken-notes").join("library.sqlite");
    write(&users, "the user's");
    let listed = list(&lib.paths, &lib.db).unwrap();
    assert_eq!((listed.aside, listed.aside_bytes, listed.given), (1, 30, 3));
    let outcome = erase(&lib.paths, lib.db);
    let stay = [
        (Why::Given, shown(&aside.shared().clips()), 2),
        (Why::Given, shown(&edit), 1),
        (Why::Aside, shown(&aside.local), 3),
    ];
    assert_eq!(said(&outcome), stay);
    assert!(gone.iter().all(|f| !f.exists()));
    assert!(given.iter().chain(&videos).chain([&users]).all(|f| f.is_file()));
}

/// "What's in a newer version's folder [...] stays: this version can't tell
/// a file of the user's there from the app's" (erase.rs;
/// `Paths::newer_folders`). It's named, in one line however many files are in
/// it, or with the library set aside that it went with. An empty one goes.
#[test]
fn whats_in_a_newer_versions_folder_stays() {
    let lib = library();
    let aside = lib.paths.aside("library-broken-2026-12-24");
    write(&aside.db(), "not a database");
    let [texts] = lib.paths.newer_folders();
    let [kept] = aside.newer_folders();
    let other = lib.paths.aside("library-broken-2026-12-25");
    write(&other.db(), "not a database");
    let [emptied] = other.newer_folders();
    let files: Vec<PathBuf> =
        [&texts, &kept].into_iter().flat_map(|folder| ["1/1.txt", "2/2.txt"].map(|name| folder.join(name))).collect();
    files.iter().for_each(|f| write(f, "perhaps the user's"));
    std::fs::create_dir_all(&emptied).unwrap();
    let listed = list(&lib.paths, &lib.db).unwrap().others;
    let outcome = erase(&lib.paths, lib.db);
    let stay = [(Why::Aside, &aside.local), (Why::Other, &texts)];
    assert_eq!(said(&outcome), stay.map(|(why, folder)| (why, shown(folder), 2)));
    assert_eq!(outcome.stays, listed, "it's said before it's confirmed too");
    assert!(files.iter().all(|f| f.is_file()), "a file went");
    assert!(!emptied.exists() && !aside.db().exists());
}

/// A library set aside by a version before 0.7.3 goes: its file alone, beside
/// the library's (`library-broken-<date>.sqlite`).
#[test]
fn a_library_file_set_aside_by_an_older_version_goes() {
    let lib = library();
    let aside = lib.paths.root.join("library-broken-2026-10-20.sqlite");
    let files = [aside.clone(), beside(&aside, "-wal")];
    files.iter().for_each(|f| write(f, "12345"));
    let listed = list(&lib.paths, &lib.db).unwrap();
    assert_eq!((listed.aside, listed.aside_bytes), (1, 10));
    assert_eq!(erase(&lib.paths, lib.db), GONE);
    assert!(files.iter().all(|f| !f.exists()));
}

/// An id is never used again: the new library's start after the old one's,
/// so no file of its clips is written over one that stayed.
#[test]
fn the_new_librarys_ids_start_after_the_old_ones() {
    let lib = library();
    let (clip, _) = made_clip(&lib);
    let last = lib.db.listed_vods().unwrap().iter().map(|v| v.id).max().unwrap();
    ask(&lib.paths, &lib.db).unwrap();
    drop(lib.db);
    let (_, db) = start(&lib.paths).unwrap();
    let vod = crate::testkit::library::add_site_vod(&db, "twitch", "2901646294", "Day 3", 600.0);
    assert!(vod.id > last, "VOD {} after {last}", vod.id);
    assert!(db.add_clip(vod.id, 1.0, 2.0, "", true).unwrap().id > clip);
}

// Killed on the way.

/// Killed as soon as it was asked, before the app had quit: the next start
/// does it.
#[test]
fn killed_once_asked_the_next_start_does_it() {
    let lib = library();
    let files = everything(&lib.paths, &lib.db);
    ask(&lib.paths, &lib.db).unwrap();
    drop(lib.db);
    assert!(files.iter().all(|f| f.is_file()), "deleted before the restart");
    assert_eq!(start(&lib.paths).unwrap().0, GONE);
    assert!(files.iter().all(|f| !f.exists()));
}

/// Killed once the library's file was moved, with that written or not yet,
/// some files gone and some not: the next start goes on, and what was to
/// stay stays, though the library that said so is gone.
#[test]
fn killed_partway_the_next_start_goes_on() {
    for written in [false, true] {
        let lib = library();
        let files = everything(&lib.paths, &lib.db);
        let (clip, given) = made_clip(&lib);
        lib.db.hand_out_clip_file(clip).unwrap();
        let mine = lib.paths.shared().media().join("70.mp4");
        write(&mine, "the user's");
        ask(&lib.paths, &lib.db).unwrap();
        drop(lib.db);
        std::fs::rename(lib.paths.db(), lib.paths.db_erasing()).unwrap();
        if written {
            let mut asked = Erasure::read(&lib.paths).unwrap();
            asked.step = Step::Deleting;
            asked.write(&lib.paths).unwrap();
            std::fs::remove_file(lib.paths.db_erasing()).unwrap();
        }
        // (The note of what's arriving goes last: "The note last", erase.rs.)
        let note = lib.paths.received_incoming_note();
        files.iter().step_by(2).filter(|f| **f != note).for_each(|f| std::fs::remove_file(f).unwrap());
        let (outcome, _) = start(&lib.paths).unwrap();
        let stay = [(Why::Given, shown(&given), 1), (Why::Other, shown(&mine), 1)];
        assert!(outcome.deleted && outcome.left.is_empty());
        assert_eq!(said(&outcome), stay, "written: {written}");
        assert!(files.iter().all(|f| !f.exists()), "written: {written}");
        assert!(!lib.paths.db_erasing().exists());
        assert!(given.is_file(), "the file another app was given went (written: {written})");
        assert!(mine.is_file(), "the user's video went (written: {written})");
    }
}

/// Killed once all was gone, the new library made and perhaps used: the
/// next start deletes nothing more.
#[test]
fn killed_once_all_is_gone_nothing_more_goes() {
    let lib = library();
    ask(&lib.paths, &lib.db).unwrap();
    drop(lib.db);
    resume(&lib.paths).unwrap();
    lib.paths.ensure().unwrap();
    let db = Db::open_in(&lib.paths).unwrap();
    crate::testkit::library::add_site_vod(&db, "twitch", "2901646294", "Day 3", 600.0);
    let video = lib.paths.source_video(1, "mp4");
    write(&video, "new");
    let (outcome, db) = start(&lib.paths).unwrap();
    assert_eq!(outcome, GONE);
    assert_eq!(db.listed_vods().unwrap().len(), 1);
    assert!(video.is_file());
    assert!(start(&lib.paths).is_none());
}

/// Killed partway, then a version that doesn't know of this started a new
/// library: its files have the names the old one's had, so nothing more
/// goes, and the user is told, once.
#[test]
fn a_library_started_since_by_an_older_version_stays() {
    let lib = library();
    ask(&lib.paths, &lib.db).unwrap();
    drop(lib.db);
    std::fs::rename(lib.paths.db(), lib.paths.db_erasing()).unwrap();
    let db = Db::open_in(&lib.paths).unwrap();
    crate::testkit::library::add_site_vod(&db, "twitch", "2901646294", "Day 3", 600.0);
    let video = lib.paths.source_video(1, "mp4");
    write(&video, "new");
    drop(db);
    // Killed again before it opened the library: that one's still not the old one.
    assert!(resume(&lib.paths).unwrap().outcome().unwrap().note.is_some());
    let (outcome, db) = start(&lib.paths).unwrap();
    assert!(!outcome.deleted && outcome.begun && outcome.note.is_some());
    assert!(db.listed_vods().unwrap().len() == 1 && video.is_file());
    assert!(!lib.paths.db_erasing().exists(), "the old library stayed");
    assert!(start(&lib.paths).is_none());
}

/// Killed with the new library made and that all was gone not written (the
/// disk refused it): the new library's ids start after the old one's all the
/// same.
#[test]
fn the_new_ids_start_after_the_old_ones_though_it_wasnt_noted_as_done() {
    let lib = library();
    let (clip, _) = made_clip(&lib);
    ask(&lib.paths, &lib.db).unwrap();
    let asked = lib.files.join("asked.json");
    std::fs::copy(lib.paths.erasing(), &asked).unwrap();
    drop(lib.db);
    resume(&lib.paths).unwrap();
    std::fs::copy(&asked, lib.paths.erasing()).unwrap();
    let mut asked = Erasure::read(&lib.paths).unwrap();
    asked.step = Step::Deleting;
    asked.write(&lib.paths).unwrap();
    lib.paths.ensure().unwrap();
    drop(Db::open_in(&lib.paths).unwrap());
    let (outcome, db) = start(&lib.paths).unwrap();
    assert!(!outcome.deleted && outcome.begun);
    let vod = crate::testkit::library::add_site_vod(&db, "twitch", "2901646294", "Day 3", 600.0);
    assert!(db.add_clip(vod.id, 1.0, 2.0, "", true).unwrap().id > clip);
}

/// "On the disk before anything says it's done" (erase.rs `finish`): a power
/// cut right after undoes nothing of where the new library's ids start, with
/// the request over and gone, or there still as something stayed.
#[test]
fn a_power_cut_doesnt_undo_where_the_new_ids_start() {
    for stays in [false, true] {
        let lib = library();
        let (clip, _) = made_clip(&lib);
        if stays {
            write(&lib.paths.shared().media().join("Holiday.mp4"), "the user's");
        }
        ask(&lib.paths, &lib.db).unwrap();
        drop(lib.db);
        let mut resumed = resume(&lib.paths).unwrap();
        lib.paths.ensure().unwrap();
        let db = Db::open_in(&lib.paths).unwrap();
        let cut = PowerCut::coming(&lib.paths);
        resumed.finish(&lib.paths, &db).unwrap();
        resumed.web_cleared(&lib.paths, true);
        drop(db);
        cut.strikes();
        assert_eq!(lib.paths.erasing().exists(), stays);
        let (_, db) = started(&lib.paths);
        let vod = crate::testkit::library::add_site_vod(&db, "twitch", "2901646294", "Day 3", 600.0);
        assert!(db.add_clip(vod.id, 1.0, 2.0, "", true).unwrap().id > clip, "stays: {stays}");
    }
}

/// Killed before the user was told of what's left, or before the web view
/// was cleared: the next start says the same, and clears it (erase.rs
/// `Step::Clearing`), and goes on saying what's left till it's seen.
#[test]
fn whats_left_is_said_till_its_seen() {
    let lib = library();
    let mine = lib.paths.shared().media().join("Holiday.mp4");
    write(&mine, "the user's");
    ask(&lib.paths, &lib.db).unwrap();
    drop(lib.db);
    let told = [(Why::Other, shown(&mine), 1)];
    // Killed once all was gone.
    assert_eq!(said(&resume(&lib.paths).unwrap().outcome().unwrap()), told);
    // Killed once the new library was open.
    let mut resumed = resume(&lib.paths).unwrap();
    lib.paths.ensure().unwrap();
    resumed.finish(&lib.paths, &Db::open_in(&lib.paths).unwrap()).unwrap();
    assert!(resumed.clears_web());
    // The web view couldn't be cleared: that's said, and it's asked again.
    let mut resumed = resume(&lib.paths).unwrap();
    resumed.web_cleared(&lib.paths, false);
    assert!(resumed.outcome().unwrap().web);
    resumed.seen(&lib.paths);
    let (resumed, db) = started(&lib.paths);
    let mut resumed = resumed.unwrap();
    assert!(!resumed.clears_web());
    assert_eq!(said(&resumed.outcome().unwrap()), told);
    assert_eq!(resumed.folder_of(&shown(&mine)), Some(lib.paths.shared().media()));
    assert_eq!(resumed.folder_of(&shown(&lib.files)), None, "a path it didn't say");
    drop(db);
    // Quit without a look; then seen.
    assert_eq!(said(&start(&lib.paths).unwrap().0), told);
    resumed.seen(&lib.paths);
    assert_eq!(resumed.outcome(), None);
    assert!(start(&lib.paths).is_none());
    assert!(mine.is_file());
}

/// What's left is said by a version after too, whose folders are others
/// (erase.rs `read`); and the file it's kept in no longer names the user's
/// own videos.
#[test]
fn whats_left_is_said_by_a_later_version() {
    let lib = library();
    let mine = lib.paths.shared().media().join("mine.mp4");
    write(&mine, "the user's");
    let outcome = erase(&lib.paths, lib.db);
    let mut asked: serde_json::Value = serde_json::from_slice(&std::fs::read(lib.paths.erasing()).unwrap()).unwrap();
    assert!(!asked.to_string().contains("Holiday.mp4"), "{asked}");
    asked["layout"] = (LAYOUT - 1).into();
    // (Nor did it know of videos given to other apps.)
    asked.as_object_mut().unwrap().remove("given").expect("given");
    write(&lib.paths.erasing(), &asked.to_string());
    assert_eq!(start(&lib.paths).unwrap().0, outcome);
    assert_eq!(said(&outcome), [(Why::Other, shown(&mine), 1)]);
}

/// The user having seen to what was left, there's nothing more to say of it.
#[test]
fn whats_left_and_gone_since_isnt_said() {
    let lib = library();
    let mine = lib.paths.shared().media().join("Holiday.mp4");
    write(&mine, "the user's");
    assert!(!erase(&lib.paths, lib.db).is_all());
    std::fs::remove_file(&mine).unwrap();
    assert_eq!(start(&lib.paths).unwrap().0, GONE);
}

/// VOD 1's video, which can't be deleted: its folder is read-only, as a file
/// another app has open can't be on Windows.
#[cfg(unix)]
fn undeletable(lib: &Library) -> PathBuf {
    let video = downloaded(lib);
    read_only(video.parent().unwrap(), true);
    video
}

#[cfg(unix)]
fn read_only(dir: &Path, on: bool) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(if on { 0o555 } else { 0o755 })).unwrap();
}

/// A file that couldn't be deleted is named, with why, and tried again at
/// each start, seen or not, and when asked (`Resumed::try_again`).
#[cfg(unix)]
#[test]
fn a_file_that_couldnt_be_deleted_is_tried_again() {
    for seen in [false, true] {
        let lib = library();
        let video = undeletable(&lib);
        ask(&lib.paths, &lib.db).unwrap();
        drop(lib.db);
        let (resumed, db) = started(&lib.paths);
        let mut resumed = resumed.unwrap();
        let left = resumed.outcome().unwrap().left;
        assert!(left.len() == 1 && left[0].path == shown(&video) && !left[0].error.is_empty(), "{left:?}");
        resumed.try_again(&lib.paths, &db);
        assert!(video.is_file() && resumed.outcome().unwrap().left.len() == 1);
        if seen {
            resumed.seen(&lib.paths);
        }
        read_only(video.parent().unwrap(), false);
        if seen {
            drop(db);
            assert!(start(&lib.paths).is_none(), "said again");
        } else {
            resumed.try_again(&lib.paths, &db);
            assert_eq!(resumed.outcome(), Some(GONE));
        }
        assert!(!video.exists(), "seen: {seen}");
        assert!(!lib.paths.erasing().exists(), "seen: {seen}");
    }
}

/// Asked for again and taken back, what an earlier time couldn't delete is
/// tried still (erase.rs `withdraw`: "noted again as it was"): the app
/// couldn't stop its writes, it didn't start again soon enough, or the
/// request couldn't be written (here, as a folder is in the way).
#[cfg(unix)]
#[test]
fn a_file_an_earlier_time_couldnt_delete_is_tried_after_a_request_taken_back() {
    for why in ["busy", "too late", "not written"] {
        let lib = library();
        let video = undeletable(&lib);
        ask(&lib.paths, &lib.db).unwrap();
        drop(lib.db);
        let (resumed, db) = started(&lib.paths);
        resumed.unwrap().seen(&lib.paths);
        let part = part_of(&lib.paths.erasing());
        if why == "not written" {
            std::fs::create_dir(&part).unwrap();
        }
        assert_eq!(ask(&lib.paths, &db).is_err(), why == "not written");
        if why == "busy" {
            withdraw(&lib.paths).unwrap();
        }
        drop(db);
        if why == "too late" {
            let mut asked = Erasure::read(&lib.paths).unwrap();
            asked.at -= EXPIRES.as_millis() as u64 + 1000;
            asked.write(&lib.paths).unwrap();
            assert!(!start(&lib.paths).unwrap().0.begun);
        }
        let _ = std::fs::remove_dir(&part);
        assert!(video.is_file());
        read_only(video.parent().unwrap(), false);
        assert!(start(&lib.paths).is_none(), "{why}: said again");
        assert!(!video.exists(), "{why}: forgotten");
        assert!(!lib.paths.erasing().exists(), "{why}");
    }
}

/// "one changed or replaced since is another file, and stays" (erase.rs
/// `Left`); and "may have one as a video of the user's by now: that one
/// stays" (`Erasure::delete_left`).
#[cfg(unix)]
#[test]
fn a_file_that_couldnt_be_deleted_and_is_the_users_since_stays() {
    for replaced in [false, true] {
        let lib = library();
        let video = undeletable(&lib);
        ask(&lib.paths, &lib.db).unwrap();
        drop(lib.db);
        let (_, db) = started(&lib.paths);
        read_only(video.parent().unwrap(), false);
        if replaced {
            write(&video, "the user's own, since");
        } else {
            added(&db, &video);
        }
        drop(db);
        started(&lib.paths);
        assert!(video.is_file(), "replaced: {replaced}");
    }
}

/// The old library put back since, from a copy the user made: what couldn't
/// be deleted then "may be its own again" (erase.rs `delete_left`), and stays.
/// Nor is anything said, that all was deleted above all, whether a file was
/// left then or one of the user's stayed.
#[cfg(unix)]
#[test]
fn whats_left_of_a_library_put_back_stays() {
    for left in [true, false] {
        let lib = library();
        let video = downloaded(&lib);
        let media = lib.paths.vod_home(1).media();
        let mine = media.join("Holiday.mp4");
        write(&mine, "the user's");
        read_only(&media, left);
        ask(&lib.paths, &lib.db).unwrap();
        drop(lib.db);
        let copy = lib.files.join("library.sqlite");
        std::fs::copy(lib.paths.db(), &copy).unwrap();
        let outcome = start(&lib.paths).unwrap().0;
        assert_eq!((outcome.left.len(), outcome.stays.len()), (usize::from(left), 1));
        std::fs::copy(&copy, lib.paths.db()).unwrap();
        read_only(&media, false);
        let (resumed, db) = started(&lib.paths);
        assert_eq!(resumed.unwrap().outcome(), None, "left: {left}");
        assert_eq!(db.listed_vods().unwrap().len(), 2);
        assert!(video.is_file() == left && mine.is_file(), "left: {left}");
        drop(db);
        assert!(!lib.paths.erasing().exists() && start(&lib.paths).is_none(), "said later (left: {left})");
    }
}

/// "waits for the app it was asked of to be gone" (erase.rs `CLOSING`).
#[cfg(unix)]
#[test]
fn a_start_waits_for_the_app_it_was_asked_of() {
    let mut app = std::process::Command::new("cat").stdin(std::process::Stdio::piped()).spawn().unwrap();
    let id = app.id();
    // It ends as nothing is left to read, and is gone once it's waited for.
    let quits = std::thread::spawn(move || {
        drop(app.stdin.take());
        app.wait().unwrap();
    });
    wait_for_end(id);
    // SAFETY: signal 0 isn't sent.
    assert_ne!(unsafe { libc::kill(id as libc::pid_t, 0) }, 0, "it's there still");
    quits.join().unwrap();
}
