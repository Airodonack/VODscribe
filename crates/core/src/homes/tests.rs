//! The specs of `homes.rs`: how a home is named, which one a row gets, and
//! which there are on disk for a tidy or an erasure to go through.

use super::*;
use crate::TempDir;
use crate::db::Db;
use crate::edits::tests::info;

/// A new library's paths, in a folder of the test's own.
fn library(name: &str) -> (TempDir, Paths) {
    let dir = TempDir::new(name);
    let paths = Paths::new(dir.join("data"));
    paths.ensure().unwrap();
    (dir, paths)
}

fn write(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b"x").unwrap();
}

/// `home`'s folder in `paths`' library, as its row would have it.
fn folder(paths: &Paths, home: &Home) -> String {
    let names = home.0.strip_prefix(&paths.local).unwrap().iter().map(|name| name.to_str().unwrap());
    names.collect::<Vec<_>>().join("/")
}

/// A VOD's folder is its site's name and the id the site gave it, as they
/// are where every system can have a file of that name (homes.rs's module
/// doc and `source_folder`); one that's no site's goes by its row.
#[test]
fn a_vods_folder_is_its_site_and_the_sites_id() {
    let kick = "0f1a2b3c-4d5e-6f70-8192-a3b4c5d6e7f8";
    for (platform, id, folder) in [
        ("twitch", "v2901646294", "sources/twitch.tv/v2901646294".to_owned()),
        ("youtube", "noa29qstc4g", "sources/youtube.com/noa29qstc4g".to_owned()),
        ("kick", kick, format!("sources/kick.com/{kick}")),
        ("rumble", "v1", "sources/rumble/v1".to_owned()),
        ("local", "/home/me/Private talk.mp4", "sources/local/7".to_owned()),
        ("realized", "3:0-10:7", "sources/local/7".to_owned()),
    ] {
        assert_eq!(source_folder(7, platform, id), folder, "{platform}'s {id}");
    }
}

/// Two ids that differ only by the case of a letter, as YouTube's may, have
/// folders that differ by more, for disks that don't regard case
/// (`folder_name`).
#[test]
fn ids_that_differ_by_case_alone_have_folders_of_their_own() {
    let names = ["noa29qsTc4g", "noa29qstc4g", "NOA29QSTC4G"].map(|id| folder_name(id, LONGEST_ID));
    let kept: HashSet<String> = names.iter().map(|name| name.to_lowercase()).collect();
    assert_eq!(kept.len(), 3, "{names:?}");
    assert!(names.iter().all(|name| name.starts_with("noa29qstc4g")), "the id is told from it: {names:?}");
}

/// Whatever a site calls itself or a VOD, the folder is one every system can
/// have, in the library's own (`is_home` reads it as one), of a length the
/// longest path allows for, and no other's (`folder_name`).
#[test]
fn any_site_and_id_make_a_folder_every_system_can_have() {
    let long = "a".repeat(300);
    let ids = [
        "",
        ".",
        "..",
        "../../x",
        "/etc",
        "a/b",
        r"a\b",
        "a:b",
        "a.",
        "a ",
        ".hidden",
        "con",
        "CON",
        "con.x",
        "nul",
        "com1",
        "lpt9",
        "aux",
        "канал",
        "🎥",
        "a\0b",
        "a.12345678",
        long.as_str(),
    ];
    let mut seen = HashSet::new();
    for id in ids {
        let name = folder_name(id, LONGEST_ID);
        assert!(name.len() <= LONGEST_ID, "{id:?} is {name}");
        let stem = name.split('.').next().unwrap();
        assert!(!is_device(stem), "{id:?} is {name}, a device on Windows");
        assert!(seen.insert(name.clone()), "{id:?} is another's, {name}");
        for folder in [source_folder(7, "rumble", id), source_folder(7, id, "v1")] {
            assert_eq!(is_home(folder.clone()), Some(folder.clone()), "{folder} wouldn't be read back");
        }
    }
    // A site named as one of the app's own folders doesn't get it.
    for site in ["twitch.tv", "youtube.com", "kick.com"] {
        assert!(!source_folder(7, site, "x").starts_with(&format!("sources/{site}/")), "{site}");
    }
}

/// A row naming anything but a home (a library from someone else, its rows
/// crafted) has its files in the shared one: nothing built from it is
/// outside the library, or in another of its folders (`is_home`).
#[test]
fn a_row_naming_a_folder_that_is_no_home_has_the_shared_one() {
    let (_dir, paths) = library("homes-crafted");
    for folder in [
        "",
        "/etc",
        "..",
        "sources",
        "sources/x",
        "sources/a/b/c",
        "sources/../..",
        "sources/../media",
        "sources/a/..",
        "edits/..",
        "edits/../x",
        "edits",
        "work/a",
        "trash/1",
        r"sources\a\b",
        r"sources/a\..\../b",
        "sources/A/b",
        "sources/c:/x",
        "sources//x",
        "sources/a/b/",
        "//server/share",
        "sources/a/.b",
    ] {
        paths.set_vod_home(1, Some(folder.into()));
        paths.set_clip_home(1, Some(folder.into()));
        assert_eq!((paths.vod_home(1), paths.clip_home(1)), (paths.shared(), paths.shared()), "{folder:?}");
    }
}

/// Each VOD and edit added has a folder of its own, and a clip's files are
/// where those of what it's on the bar of are, also when it's deleted and
/// brought back (homes.rs's module doc; edits.rs, `new_clip_as`).
#[test]
fn a_clip_is_in_the_folder_of_what_it_is_on_the_bar_of() {
    let (_dir, paths) = library("homes-rows");
    let db = Db::open_in(&paths).unwrap();
    let vod = db.add_vod(&info("abc")).unwrap().0.id;
    let edit = db.add_edit("e").unwrap().id;
    let homes = |id| folder(&paths, &paths.clip_home(id));
    assert_eq!(folder(&paths, &paths.vod_home(vod)), "sources/youtube.com/abc");
    assert_eq!(homes(edit), format!("edits/{edit}"));
    assert_eq!(homes(db.vod_clip(vod).unwrap().unwrap()), "sources/youtube.com/abc");

    let clip = db.add_clip(vod, 1.0, 2.0, "c", true).unwrap().id;
    assert_eq!(homes(clip), "sources/youtube.com/abc");
    let made = db.edit_state(clip).unwrap().unwrap();
    db.delete_clip(clip).unwrap();
    assert_eq!(homes(clip), "sources/youtube.com/abc", "what's left of its files is found");
    let bar = db.vod_clip(vod).unwrap().unwrap();
    assert_eq!(db.bring_back_bar_clip(bar, Some(clip), &made).unwrap(), clip);
    assert_eq!(homes(clip), "sources/youtube.com/abc");

    let kept = db.add_realized(vod, 1.0, 5.0).unwrap();
    assert_eq!(folder(&paths, &paths.vod_home(kept)), format!("sources/local/{kept}"));

    // As the next start reads them, and another connection's paths.
    let again = Paths::new(&paths.local);
    drop(db);
    drop(Db::open_in(&again).unwrap());
    for id in [clip, edit, bar] {
        assert_eq!(again.clip_home(id), paths.clip_home(id));
    }
    for id in [vod, kept] {
        assert_eq!(again.vod_home(id), paths.vod_home(id));
    }
}

/// An edit isn't given the id of a folder that's there already, which may
/// hold the files of one made before the library was put back as it was
/// earlier: its own would be written over them (edits.rs, `new_clip_as`).
#[test]
fn a_new_edit_has_no_folder_that_is_there_already() {
    let (_dir, paths) = library("homes-taken");
    let db = Db::open_in(&paths).unwrap();
    let next = db.next_clip_id().unwrap();
    let theirs = [next, next + 1].map(|id| paths.edits().join(format!("{id}/clips/{id}-1.mp4")));
    theirs.iter().for_each(|file| write(file));
    assert_eq!(db.add_edit("e").unwrap().id, next + 2);
    assert_eq!(db.add_edit("f").unwrap().id, next + 3);
}

/// Nor is a VOD that isn't a site's, whose folder is named for its row too:
/// it would have the picture of the one before (db.rs `Db::id_for_vod`). A
/// site's VOD has the folder of its own that's there, whatever its row.
#[test]
fn a_new_file_has_no_folder_that_is_there_already() {
    let (_dir, paths) = library("homes-taken-local");
    let db = Db::open_in(&paths).unwrap();
    let next = db.next_vod_id().unwrap();
    write(&paths.sources().join(format!("local/{next}/thumbs/{next}-1.jpg")));
    write(&paths.sources().join(format!("twitch.tv/v1/thumbs/{next}-1.jpg")));
    let info = |platform: &str, id: &str| crate::fetch::VodInfo {
        platform: platform.into(),
        platform_id: id.into(),
        ..crate::edits::tests::info(id)
    };
    assert_eq!(db.add_vod(&info(crate::local::PLATFORM, "/videos/Day 3.mp4")).unwrap().0.id, next + 1);
    assert_eq!(db.add_vod(&info("twitch", "v1")).unwrap().0.id, next + 2);
}

/// A picture's name says which VOD's it is, so it's looked for in that VOD's
/// home (`Paths::source_thumb`), a name that isn't one in the shared one.
#[test]
fn a_picture_is_found_by_its_name_in_its_vods_home() {
    let (_dir, paths) = library("homes-picture");
    paths.set_vod_home(12, Some("sources/twitch.tv/v1".into()));
    assert_eq!(paths.source_thumb("12.jpg"), paths.vod_home(12).thumbs().join("12.jpg"));
    assert_eq!(paths.source_thumb("1.jpg"), paths.shared().thumbs().join("1.jpg"));
}

/// Tidying goes through every home on disk, those no row names too, but not
/// into one that's a link, is under one, or has one among its folders
/// (`Paths::folders`): the files there would be the user's. Each such link is
/// told of (`Folders::links`), and no home behind one is a row's to have files
/// deleted in (`Paths::own_home`).
#[test]
fn every_home_on_disk_is_tidied_but_no_link_is_followed() {
    let (dir, paths) = library("homes-all");
    let ours = ["edits/4", "sources/local/3", "sources/twitch.tv/v1"];
    let homes = ours.map(|home| paths.home(Some(&home.into())));
    for home in &homes {
        std::fs::create_dir_all(home.media()).unwrap();
    }
    write(&paths.sources().join("a file"));
    write(&paths.sources().join("twitch.tv/another"));
    let theirs = dir.join("theirs");
    std::fs::create_dir_all(theirs.join("x/media")).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&theirs, paths.sources().join("rumble")).unwrap();
        std::os::unix::fs::symlink(theirs.join("x"), paths.edits().join("5")).unwrap();
        std::fs::create_dir_all(paths.edits().join("6")).unwrap();
        std::os::unix::fs::symlink(theirs.join("x/media"), paths.edits().join("6/media")).unwrap();
        std::fs::create_dir_all(paths.edits().join("7/media")).unwrap();
        std::os::unix::fs::symlink(theirs.join("x"), paths.edits().join("7/media/received")).unwrap();
        std::fs::create_dir_all(paths.edits().join("8/media")).unwrap();
        std::os::unix::fs::symlink(theirs.join("x"), paths.edits().join("8/media/given")).unwrap();
        // One by a name the app has no folder of is nothing it goes through.
        std::os::unix::fs::symlink(&theirs, paths.edits().join("4/mine")).unwrap();
        let mut links = paths.folders().links().to_vec();
        links.sort();
        let names = ["edits/5", "edits/6/media", "edits/7/media/received", "edits/8/media/given", "sources/rumble"];
        assert_eq!(links, names.map(|name| paths.local.join(name)));
        for home in ["edits/5", "edits/6", "edits/7", "edits/8", "sources/rumble/x"] {
            assert_eq!(paths.own_home(home), None, "{home}");
        }
    }
    let mut found = paths.folders().of(Home::media);
    assert_eq!(found.remove(0), paths.shared().media());
    found.sort();
    assert_eq!(found, homes.each_ref().map(Home::media));
    assert_eq!(paths.folders().of(Home::footage), [paths.shared().footage()], "folders that aren't there");
    assert_eq!(ours.map(|home| paths.own_home(home)), homes.map(Some));
    assert_eq!(paths.own_home("media"), None, "the shared home's own folders");
}

/// A link where all VODs', or all edits', folders are is no way into the
/// user's either (`Paths::folders`, as above).
#[cfg(unix)]
#[test]
fn a_link_where_all_the_homes_are_is_not_followed() {
    let (dir, paths) = library("homes-linked");
    let theirs = dir.join("theirs");
    std::fs::create_dir_all(theirs.join("4/media")).unwrap();
    let _ = std::fs::remove_dir(paths.edits());
    std::os::unix::fs::symlink(&theirs, paths.edits()).unwrap();
    assert_eq!(paths.folders().of(Home::media), [paths.shared().media()]);
    assert_eq!(paths.folders().links(), [paths.edits()]);
    assert_eq!(paths.own_home("edits/4"), None);
}

/// A file a clip had is the app's to delete in any home's clips folder, and
/// nowhere else (`Paths::clips_with`).
#[test]
fn a_clips_file_is_known_by_the_home_it_is_in() {
    let (_dir, paths) = library("homes-clips");
    let named = |path: &str| paths.clips_with(&paths.local.join(path));
    assert_eq!(named("clips/7.mp4"), Some(paths.shared().clips()));
    assert_eq!(named("clips/7/Title.mp4"), Some(paths.shared().clips()), "its names too");
    assert_eq!(named("edits/7/clips/7.mp4"), Some(paths.edits().join("7/clips")));
    assert_eq!(named("sources/twitch.tv/v1/clips/8.mp4"), Some(paths.sources().join("twitch.tv/v1/clips")));
    for other in ["media/7.mp4", "edits/7/media/7.mp4", "edits/clips/7.mp4", "sources/../clips/7.mp4", "library.sqlite"]
    {
        assert_eq!(named(other), None, "{other}");
    }
    assert_eq!(paths.clips_with(Path::new("/elsewhere/clips/7.mp4")), None);
    // In any case where the disk doesn't regard it, as a list of files may have it.
    let any_case = cfg!(any(windows, target_os = "macos"));
    for (file, clips) in
        [("CLIPS/7.mp4", paths.shared().clips()), ("Edits/7/Clips/7.mp4", paths.edits().join("7/clips"))]
    {
        assert_eq!(named(file), any_case.then_some(clips), "{file}");
    }
}

/// A file listed as one a clip had is found in the clip's home, by its name
/// alone as the library may have moved; once the clip is gone, in the home its
/// path names (`Paths::clip_moved`: "it's in the one `file` was in").
#[test]
fn a_file_of_a_clip_thats_gone_is_found_in_the_home_it_was_in() {
    let (_dir, paths) = library("homes-gone-clip");
    let found = |clip: i64, was: &str| paths.clip_moved(clip, &Path::new("/moved/since").join(was));
    let own = |home: &str| paths.local.join(home).join("clips");
    assert_eq!(found(8, "edits/7/clips/8-1.mp4"), own("edits/7").join("8-1.mp4"));
    assert_eq!(found(8, "sources/twitch.tv/v1/clips/8-1.mp4"), own("sources/twitch.tv/v1").join("8-1.mp4"));
    for shared in ["clips/8-1.mp4", "edits/7/media/8-1.mp4", "edits/../clips/8-1.mp4", "Edits clips/8-1.mp4"] {
        assert_eq!(found(8, shared), paths.shared().clips().join("8-1.mp4"), "{shared}");
    }
    // As its row says, while there is one.
    paths.set_clip_home(8, Some("edits/9".into()));
    assert_eq!(found(8, "edits/7/clips/8-1.mp4"), own("edits/9").join("8-1.mp4"));
}

/// An erased VOD's folder goes once nothing is in it, as its name tells what
/// VOD it was; not while it holds a file of the user's, or another row has
/// it, the VOD having been added again (`Paths::remove_emptied`).
#[test]
fn an_erased_vods_folder_goes_unless_something_is_in_it() {
    let (_dir, paths) = library("homes-emptied");
    let home = "sources/twitch.tv/v1".to_owned();
    paths.set_vod_home(1, Some(home.clone()));
    let at = paths.vod_home(1);
    let make = || {
        for folder in at.folders() {
            std::fs::create_dir_all(folder).unwrap();
        }
    };
    make();
    paths.set_vod_home(2, Some(home));
    paths.remove_emptied(1);
    assert!(at.received().is_dir(), "the VOD added again lost its folders");

    paths.set_vod_home(2, None);
    write(&at.media().join("notes.txt"));
    paths.remove_emptied(1);
    assert!(at.media().join("notes.txt").is_file() && !at.received().exists() && !at.thumbs().exists());

    std::fs::remove_file(at.media().join("notes.txt")).unwrap();
    paths.remove_emptied(1);
    assert!(!at.0.exists(), "its folder is left");

    // The shared one is everyone's.
    std::fs::create_dir_all(paths.shared().media()).unwrap();
    paths.remove_emptied(2);
    assert!(paths.shared().media().is_dir());
}

/// A start removes the folders left empty by what was erased, those of a
/// row that's there staying (`Paths::remove_empty_homes`).
#[test]
fn a_start_removes_the_homes_left_empty() {
    let (_dir, paths) = library("homes-empty");
    paths.set_clip_home(4, Some("edits/4".into()));
    for home in ["sources/twitch.tv/v1", "sources/rumble/v2", "edits/4", "edits/5"] {
        std::fs::create_dir_all(paths.home(Some(&home.into())).clips()).unwrap();
    }
    write(&paths.sources().join("rumble/v2/clips/9.mp4"));
    paths.remove_empty_homes(&paths.folders());
    let left = |folder: &str| paths.local.join(folder).is_dir();
    assert!(!left("sources/twitch.tv") && !left("edits/5"), "an empty one left");
    assert!(left("sources/rumble/v2/clips") && left("edits/4"));
}

/// A library set aside takes its homes along: the ids of the one started in
/// its place, from 1 again, have nothing to do with them (`forget_homes`).
#[test]
fn a_library_started_over_has_none_of_the_old_ones_homes() {
    let (_dir, paths) = library("homes-aside");
    let old = {
        let db = Db::open_in(&paths).unwrap();
        let vod = db.add_vod(&info("abc")).unwrap().0.id;
        write(&paths.source_video(vod, "mp4"));
        vod
    };
    let aside = crate::db::set_aside(&paths).unwrap();
    assert!(!paths.sources().exists());
    assert!(aside.join(format!("sources/youtube.com/abc/media/{old}.mp4")).is_file(), "its video goes along");
    assert_eq!(paths.vod_home(old), paths.shared());
}
