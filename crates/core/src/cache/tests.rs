//! The specs of `cache.rs`: the copies versions before 0.7.5 left are
//! deleted by the names the app gave them, and nothing else is.

use std::path::PathBuf;

use super::*;
use crate::TempDir;

/// A library's folders, the settings in a folder of their own as on Windows.
fn library(dir: &TempDir) -> Paths {
    let paths = Paths::split(dir.join("roaming"), dir.join("local"));
    paths.ensure().unwrap();
    paths
}

fn write(path: PathBuf) -> PathBuf {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"x").unwrap();
    path
}

/// Names 0.7.3 wrote in `emotes/`: an image is the start of its link's
/// SHA-256 in hex (`emotes::get`).
const IMAGES: [&str; 3] = [
    "0123456789abcdef0123456789abcdef.webp",
    "fedcba9876543210fedcba9876543210.gif",
    "0123456789abcdef0123456789abcdef.part",
];

/// Names 0.7.3 wrote in `emotes/words/` (`word_emotes::for_vod`).
const LISTS: [&str; 7] = [
    "twitch-video-v2901646294.channel.json",
    "kick-video-0d3e6c1c-8f3b-4a53.channel.json",
    "twitch-video-v2901646294.channel.part",
    "twitch-1234.bttv.json",
    "kick-77.7tv.json",
    "global-twitch.ffz.json",
    "global-kick.7tv.part",
];

/// What's fetched again goes from where versions before 0.7.5 kept it, and
/// so do its folders (`remove_old`: "Deletes the copies of what's in
/// `Paths::cache` now").
#[test]
fn the_copies_from_before_go_with_their_folders() {
    let dir = TempDir::new("cache-before");
    let paths = library(&dir);
    let emotes = paths.local.join("emotes");
    let mut old: Vec<PathBuf> = IMAGES.iter().map(|name| write(emotes.join(name))).collect();
    old.extend(LISTS.iter().map(|name| write(emotes.join("words").join(name))));
    old.push(write(paths.local.join("annotations-filter.bin")));
    old.push(write(paths.local.join("annotations-filter.etag")));
    old.push(write(paths.root.join("playable.json")));
    let now = [
        write(paths.playable()),
        write(paths.annotations_filter()),
        write(paths.emotes().join(IMAGES[0])),
        write(paths.cache_word_emotes().join(LISTS[0])),
    ];

    remove_old(&paths);
    for file in old {
        assert!(!file.exists(), "{file:?} is left");
    }
    assert!(!emotes.exists(), "its folder is left");
    for file in now {
        assert!(file.is_file(), "{file:?}, where it's kept now, went");
    }
    // Again, with nothing there: no harm.
    remove_old(&paths);
}

/// "Only files by the very names the app gave them … so a file the user put
/// there stays, and so does its folder" (`remove_old`).
#[test]
fn a_file_the_app_did_not_name_stays_with_its_folder() {
    let dir = TempDir::new("cache-user-file");
    let paths = library(&dir);
    let emotes = paths.local.join("emotes");
    let theirs = [
        "kekw.webp",
        // (Not one of ours in capitals: that's the same file on macOS and Windows.)
        "FEDCBA9876543210FEDCBA9876543210.webp",
        "0123456789abcdef0123456789abcdef.webp.bak",
        "0123456789abcdef0123456789abcdef.svg",
        "0123456789abcdef.webp",
    ]
    .map(|name| write(emotes.join(name)));
    let lists = [
        "notes.json",
        "twitch-video-.channel.json",
        "youtube-video-abc.channel.json",
        "twitch-abc.bttv.json",
        "twitch-1234.mine.json",
        "global-youtube.7tv.json",
        "twitch-1234.bttv.txt",
    ]
    .map(|name| write(emotes.join("words").join(name)));
    let ours = write(emotes.join(IMAGES[0]));
    let library = [write(paths.root.join("playable.json.bak")), write(paths.db()), write(paths.settings())];

    remove_old(&paths);
    assert!(!ours.exists(), "the app's own file among them is left");
    for file in theirs.iter().chain(&lists).chain(&library) {
        assert!(file.is_file(), "{file:?} went");
    }
}

/// "in folders that aren't links" (`remove_old`): a library brought from
/// elsewhere may hold one, and what's in it is the user's.
#[cfg(unix)]
#[test]
fn nothing_goes_through_a_link() {
    let dir = TempDir::new("cache-links");
    let paths = library(&dir);
    let elsewhere = dir.join("elsewhere");
    let theirs = [write(elsewhere.join(IMAGES[0])), write(elsewhere.join("words").join(LISTS[0]))];
    let emotes = paths.local.join("emotes");
    std::os::unix::fs::symlink(&elsewhere, &emotes).unwrap();
    remove_old(&paths);
    assert!(theirs.iter().all(|f| f.is_file()), "deleted through a link");

    std::fs::remove_file(&emotes).unwrap();
    std::fs::create_dir(&emotes).unwrap();
    std::os::unix::fs::symlink(elsewhere.join("words"), emotes.join("words")).unwrap();
    remove_old(&paths);
    assert!(theirs.iter().all(|f| f.is_file()), "deleted through a link");
}

/// The names the app's writers give today are the ones it knows as its own
/// (`emotes::is_ours`, `word_emotes::is_ours`), so a new kind of name can't
/// be left behind.
#[test]
fn every_provider_and_image_type_is_known() {
    for provider in crate::word_emotes::PROVIDER_IDS {
        assert!(crate::word_emotes::is_ours(&format!("twitch-1.{provider}.json")), "{provider}'s lists");
        assert!(crate::word_emotes::is_ours(&format!("global-kick.{provider}.json")), "{provider}'s global list");
    }
    for ext in crate::thumbs::IMAGE_EXTS {
        assert!(crate::emotes::is_ours(&format!("{}.{ext}", "a1".repeat(16))), "a .{ext} image");
    }
}
