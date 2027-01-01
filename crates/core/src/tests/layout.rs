//! The library's layout: where `Paths` puts each file, and what clearing the cache keeps.

use super::*;
use crate::testkit::{Library, old_column};

#[test]
fn clearing_the_cache_keeps_the_library_and_settings() {
    let dir = TempDir::new("cache");
    let paths = Paths::new(dir.join("data"));
    paths.ensure().unwrap();
    for dir in paths.cache_dirs() {
        std::fs::create_dir_all(dir.join("nested")).unwrap();
        std::fs::write(dir.join("nested/file"), b"12345").unwrap();
    }
    std::fs::write(paths.db(), b"library").unwrap();
    std::fs::write(paths.settings(), b"{}").unwrap();
    assert_eq!(paths.cache_size(), 5 * paths.cache_dirs().len() as u64);

    paths.clear_cache().unwrap();
    assert_eq!(paths.cache_size(), 0);
    let empty = |d: &PathBuf| std::fs::read_dir(d).map_or(true, |mut e| e.next().is_none());
    assert!(paths.cache_dirs().iter().all(empty), "cache dirs are gone or empty");
    assert_eq!(std::fs::read(paths.db()).unwrap(), b"library");
    assert_eq!(std::fs::read(paths.settings()).unwrap(), b"{}");
}

/// Repair stops at a folder it can't delete, naming it, and the tools' is
/// first (lib.rs `cache_dirs`: "a program that runs can't be deleted on
/// Windows, and then all the rest is still there"): the speech model stays,
/// a download of hundreds of megabytes. Here the folder lets nothing in it
/// be deleted.
#[cfg(unix)]
#[test]
fn clearing_the_cache_with_a_tool_in_use_keeps_the_speech_model() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("cache-in-use");
    let paths = Paths::new(dir.join("data"));
    paths.ensure().unwrap();
    let model = paths.models().join("speech").join("encoder.onnx");
    std::fs::create_dir_all(model.parent().unwrap()).unwrap();
    std::fs::write(&model, b"model").unwrap();
    std::fs::write(paths.bin().join("ffmpeg"), b"running").unwrap();
    let mode = |mode| std::fs::set_permissions(paths.bin(), std::fs::Permissions::from_mode(mode)).unwrap();
    mode(0o555);
    let cleared = paths.clear_cache();
    mode(0o755);
    let said = cleared.expect_err("the tools can't be deleted").to_string();
    assert!(said.contains(&crate::tools::shown(paths.bin())), "the folder isn't named: {said}");
    assert!(model.is_file(), "the speech model went");
}

/// Past the tools, a folder that can't be deleted is named and the others go
/// all the same, those the app always needs there again (lib.rs
/// `clear_cache`). Here the models' lets nothing in it be deleted.
#[cfg(unix)]
#[test]
fn clearing_the_cache_goes_on_past_a_folder_that_cant_be_deleted() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("cache-past");
    let paths = Paths::new(dir.join("data"));
    paths.ensure().unwrap();
    for dir in paths.cache_dirs() {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("file"), b"12345").unwrap();
    }
    let mode = |mode| std::fs::set_permissions(paths.models(), std::fs::Permissions::from_mode(mode)).unwrap();
    mode(0o555);
    let cleared = paths.clear_cache();
    mode(0o755);
    let said = cleared.expect_err("the models can't be deleted").to_string();
    assert!(said.contains(&crate::tools::shown(paths.models())), "the folder isn't named: {said}");
    assert_eq!(paths.cache_size(), 5, "more than the models is left");
    assert!(paths.bin().is_dir() && paths.work().is_dir(), "not made again");
}

/// Every file of the library's is where `Paths` builds it: no code outside
/// this module joins a folder of the library's to a name by hand, from
/// `Paths`, a `Home` or a folder handed in by its name (`work_dir`, `media`),
/// or finds one beside another (`with_file_name("media")`).
#[test]
fn only_paths_joins_the_librarys_folders() {
    let folders = [
        "root",
        "local",
        "work()",
        "media()",
        "thumbs()",
        "peaks()",
        "storyboards()",
        "emotes()",
        "cache()",
        "trash()",
        "received()",
        "clips()",
        "clip_thumbs()",
        "footage()",
        "sources()",
        "edits()",
        "bin()",
        "models()",
        "gpu_pack()",
    ];
    // Folders holding the library's own files, as a variable or
    // parameter names them when it's handed one.
    let handed = [
        "home",
        "work",
        "media",
        "received",
        "clips",
        "clip_thumbs",
        "footage",
        "thumbs",
        "peaks",
        "storyboards",
        "emotes",
    ];
    let by_hand = |line: &str| {
        folders.iter().any(|f| line.contains(&format!(".{f}.join(")))
            || handed.iter().any(|f| {
                line.contains(&format!("with_file_name(\"{f}\")"))
                    || ["", "_dir"].iter().any(|end| {
                        let join = format!("{f}{end}.join(");
                        line.match_indices(&join)
                            .any(|(at, _)| !line[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_' || c == '.'))
                    })
            })
    };
    let ours = |path: &Path| ["lib.rs", "homes.rs"].iter().any(|n| path.ends_with(format!("crates/core/src/{n}")));
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut found = Vec::new();
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(repo.join("crates"))
        .unwrap()
        .flatten()
        .map(|e| e.path().join("src"))
        .chain([repo.join("apps/desktop/src-tauri/src")])
        .collect();
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            // Tests make folders of their own as they like, in files of
            // their own (`clips/tests.rs`, or anywhere in `clips/tests/`
            // for one in parts) or a module's `mod tests`.
            let within = path.strip_prefix(&repo).unwrap();
            let tests = path.file_name().is_some_and(|n| n == "tests.rs")
                || within.components().any(|part| part.as_os_str() == "tests");
            if path.extension().is_none_or(|e| e != "rs") || ours(&path) || tests {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let code = text.split("\nmod tests {").next().unwrap_or_default();
            for (n, line) in code.lines().enumerate() {
                if by_hand(line) {
                    found.push(format!("{}:{}: {}", path.display(), n + 1, line.trim()));
                }
            }
        }
    }
    assert!(found.is_empty(), "joined by hand, not built by Paths:\n{}", found.join("\n"));
}

/// A library split as it is on Windows, where `root` roams and `local`
/// doesn't, in folders that need not exist.
fn split() -> Paths {
    Paths::split("/lib/roaming", "/lib/local")
}

/// The library and settings are in `root`; what downloads again is in
/// `local`, which is `root` again unless the two are given apart
/// (`Paths::root`, `Paths::local`: "the same directory except on Windows,
/// where `root` roams and `local` doesn't").
#[test]
fn the_library_and_settings_are_in_root_and_what_downloads_again_in_local() {
    let apart = split();
    for (what, at) in [
        ("the library", apart.db()),
        ("the settings", apart.settings()),
        ("the choices", apart.choices()),
        ("the layers", apart.layers()),
    ] {
        assert!(at.starts_with(&apart.root), "{what} is in root: {at:?}");
    }
    for (what, at) in [
        ("tools", apart.bin()),
        ("models", apart.models()),
        ("the GPU pack", apart.gpu_pack()),
        ("downloads under way", apart.work()),
        ("kept videos", apart.shared().media()),
        ("pictures", apart.shared().thumbs()),
        ("loudness", apart.shared().peaks()),
        ("storyboards", apart.shared().storyboards()),
        ("emote images", apart.emotes()),
        ("what plays", apart.playable()),
        ("clips", apart.shared().clips()),
        ("footage", apart.shared().footage()),
        ("VODs' own folders", apart.sources()),
        ("edits' own folders", apart.edits()),
    ] {
        assert!(at.starts_with(&apart.local), "{what} is in local: {at:?}");
    }
    assert_eq!(apart.old_clips, None);
    let with = apart.clone().with_old_clips("/videos/VODscribe");
    assert_eq!(with.old_clips.as_deref(), Some(Path::new("/videos/VODscribe")));
    assert_eq!((&with.root, &with.local), (&apart.root, &apart.local));
    let one = Paths::new("/lib/one");
    assert_eq!((&one.root, &one.local), (&PathBuf::from("/lib/one"), &PathBuf::from("/lib/one")));
    assert_eq!(one.db(), Path::new("/lib/one/library.sqlite"));
    assert_eq!(one.work(), Path::new("/lib/one/work"));
}

/// What yt-dlp keeps for itself is counted with the downloads and cleared
/// with them (tools.rs `yt_dlp_cache`: "so Repair (`Paths::clear_cache`)
/// clears it with them").
#[test]
fn repair_clears_what_yt_dlp_keeps() {
    let root = crate::TempDir::new("yt-dlp-kept");
    let paths = Paths::new(&*root);
    let kept = crate::tools::yt_dlp_cache(&paths.bin()).join("youtube-sigfuncs");
    std::fs::create_dir_all(&kept).unwrap();
    std::fs::write(kept.join("abc-main-104.json"), b"1234567").unwrap();
    assert_eq!(paths.cache_size(), 7);
    paths.clear_cache().unwrap();
    assert!(!crate::tools::yt_dlp_cache(&paths.bin()).exists());
}

/// A look-up that writes yt-dlp's cache just as Repair deletes the folder
/// doesn't fail it: what it wrote goes too (lib.rs `deleted`: "asked again if
/// something was put in it meanwhile"). The first try finds the folder
/// emptied and written to again, as the system has it then.
#[test]
fn a_look_up_writing_its_cache_meanwhile_does_not_fail_repair() {
    let root = crate::TempDir::new("yt-dlp-writing");
    let cache = crate::tools::yt_dlp_cache(&Paths::new(&*root).bin());
    let mut tries = 0;
    let done = crate::deleted(|| {
        tries += 1;
        if tries > 1 {
            return std::fs::remove_dir_all(&cache);
        }
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join("late.json"), b"{}").unwrap();
        std::fs::remove_dir(&cache)
    });
    assert!(done.is_ok(), "{done:?}");
    assert!(!cache.exists());
}

/// Each kind of file is where its kind and its row's id build it: nothing
/// stores a path, so a library copied to another folder finds them all
/// (db.rs `MIGRATE_BUILT_PATHS`: "each is built from its kind and its row's
/// id (`Paths`)"). Decided for 0.7.2: paths aren't stored but built in code.
/// A place that changes is a migration, so the places are pinned here: a VOD
/// or clip whose row names no folder has its files in the library's own, and
/// one whose row does (`homes`) has them in that, laid out the same.
#[test]
fn each_kind_of_file_has_its_place_built_from_its_rows_id() {
    let p = split();
    p.know_homes(vec![(12, None), (13, Some("sources/twitch.tv/v13".into()))], vec![(8, Some("edits/8".into()))]);
    let local = |at: PathBuf| at.strip_prefix(&p.local).unwrap().to_path_buf();
    let table = [
        ("kept video", local(p.source_video(12, "mp4")), "media/12.mp4"),
        ("kept video's parts, any", local(p.source_video_stem(12)), "media/12"),
        ("kept video's parts, at a height", local(p.source_video_part_stem(12, 720)), "media/12.720p"),
        ("kept video, not in its place yet", local(p.source_video_part(12, 720, "mp4")), "media/12.720p.mp4"),
        ("whole audio", local(p.source_audio(12, "m4a")), "work/12.m4a"),
        ("a section", local(p.source_section(12, 3, "m4a")), "work/12.s3.m4a"),
        ("a received file", local(p.source_received(12, "mkv")), "media/received/12.mkv"),
        ("files being received", local(p.received_incoming()), "media/received/arriving"),
        ("a clip's file, make 0", local(p.clip_make(7, 0, "mp4")), "clips/7.mp4"),
        ("a clip's file, make 2", local(p.clip_make(7, 2, "mp4")), "clips/7-2.mp4"),
        ("a clip's names", local(p.clip_names(7)), "clips/7"),
        ("a clip's picture", local(p.clip_thumb(7)), "clip-thumbs/7.png"),
        ("footage", local(p.source_footage(12, "12-0-1000")), "footage/12-0-1000.mkv"),
        ("footage's parts", local(p.source_footage_part(12, "12-0-1000")), "footage/12-0-1000.part.mkv"),
        ("a VOD's picture", local(p.source_thumb("12.jpg")), "thumbs/12.jpg"),
        ("kept video, own folder", local(p.source_video(13, "mp4")), "sources/twitch.tv/v13/media/13.mp4"),
        (
            "received file, own folder",
            local(p.source_received(13, "mkv")),
            "sources/twitch.tv/v13/media/received/13.mkv",
        ),
        ("picture, own folder", local(p.source_thumb("13.jpg")), "sources/twitch.tv/v13/thumbs/13.jpg"),
        ("footage, own folder", local(p.source_footage(13, "13-0-1")), "sources/twitch.tv/v13/footage/13-0-1.mkv"),
        ("whole audio, own folder", local(p.source_audio(13, "m4a")), "work/13.m4a"),
        ("an edit's file, own folder", local(p.clip_make(8, 1, "mp4")), "edits/8/clips/8-1.mp4"),
        ("an edit's picture, own folder", local(p.clip_thumb(8)), "edits/8/clip-thumbs/8.png"),
        ("a VOD's info, for its audio", local(p.source_info(12)), "work/12.info.json"),
        ("a VOD's info, for its video", local(p.source_video_info(12)), "work/video-12.info.json"),
        ("a VOD's info, for its footage", local(p.source_footage_info(12)), "work/footage-12.info.json"),
        ("the leftovers list", local(p.leftovers()), "leftovers.json"),
        ("the list of files being replaced", local(p.replaced()), "replaced.json"),
        ("the copies being written for Dolphin", local(p.copies_out()), "copies-out"),
        ("a removed VOD's files", local(p.trashed(12)), "trash/12"),
        ("a footage section's download", local(p.source_footage_download("12-1000")), "work/footage-12-1000"),
        ("emote images", local(p.emotes()), "cache/emotes"),
        ("emotes matched to words", local(p.cache_word_emotes()), "cache/emotes/words"),
        ("what this computer plays", local(p.playable()), "cache/playable.json"),
        ("a link's look-up", local(p.temp_probe(5)), "work/probe-5.json"),
        ("what a site's player is fed from", local(p.temp_embed()), "embed"),
        ("edits' old preview segments", local(p.temp_preview()), "preview"),
        ("the published filter", local(p.annotations_filter()), "cache/annotations-filter.bin"),
        ("the model", local(p.model_dir()), "models/parakeet-tdt-0.6b-v3-int8wo"),
        ("the GPU model", local(p.gpu_model_dir()), "models/parakeet-tdt-0.6b-v3-fp16"),
    ];
    for (kind, built, expected) in table {
        assert_eq!(built, Path::new(expected), "{kind}");
    }
    assert_eq!(p.db().strip_prefix(&p.root).unwrap(), Path::new("library.sqlite"));
    assert_eq!(p.settings().strip_prefix(&p.root).unwrap(), Path::new("settings.json"));
}

/// Every make of a clip writes a file of its own, so none rewrites the one
/// another app may have been given; make 0 is the one file a clip had
/// before (lib.rs, `clip_make`: "Make 0 is the one file a clip had
/// before").
#[test]
fn every_make_of_a_clip_writes_a_file_of_its_own_and_make_0_is_the_one_from_before() {
    let p = split();
    assert_eq!(p.clip_make(7, 0, "mp4"), p.clip_file(7, "mp4"));
    let makes: Vec<PathBuf> = (0..4).map(|make| p.clip_make(7, make, "mp4")).collect();
    for (i, a) in makes.iter().enumerate() {
        for b in &makes[i + 1..] {
            assert_ne!(a, b, "each make has a file of its own");
        }
    }
    assert_ne!(p.clip_make(7, 1, "mp4"), p.clip_make(71, 0, "mp4"), "a make of clip 7 isn't clip 71's file");
    assert_ne!(p.clip_make(7, 1, "mp4"), p.clip_make(7, 1, "mkv"), "the extension is part of the name");
}

/// A file is known for a make of its clip by its name, and no other clip's
/// is: what decides whether a file a crash left replaced may be deleted
/// (lib.rs, `is_clip_make`: "named as a make of clip `clip_id` is").
#[test]
fn a_clips_makes_are_known_by_name_and_no_other_clips_are() {
    let p = split();
    for make in [0, 1, 12] {
        assert!(Paths::is_clip_make(7, &p.clip_make(7, make, "mp4")), "make {make}");
        assert!(!Paths::is_clip_make(7, &p.clip_make(71, make, "mp4")), "clip 71's make {make}");
    }
    for other in ["17.mp4", "7 talk.mp4", "7-cut.mp4", "7-.mp4", "-7.mp4", ""] {
        assert!(!Paths::is_clip_make(7, Path::new(other)), "{other}");
    }
}

/// A clip's names are handed out beside its own file, and go with it
/// (lib.rs, `clip_names`: "beside its own, and gone with it"): in the
/// clips folder, named for its id, as every file of the clip is.
#[test]
fn a_clips_names_are_beside_its_own_file_and_go_with_it() {
    let p = split();
    let names = p.clip_names(7);
    assert_eq!(names.parent(), p.clip_file(7, "mp4").parent());
    assert_eq!(names.file_name(), p.clip_file(7, "mp4").file_stem());
    assert_eq!(names.parent(), p.clip_make(7, 3, "mp4").parent());
    assert_ne!(names, p.clip_names(71), "a clip's names aren't another's");
}

/// A stem's own dots, as in `12.s3`, are kept before the extension
/// (lib.rs, `with_ext`: "a stem's own dots, as in `12.s3`, kept").
#[test]
fn a_stems_own_dots_are_kept() {
    let p = split();
    assert_eq!(p.source_section(12, 3, "m4a").file_name().unwrap(), "12.s3.m4a");
    assert_eq!(p.source_section(12, 3, "tar.gz").file_name().unwrap(), "12.s3.tar.gz");
    assert_eq!(p.source_section_stem(12, 3).file_name().unwrap(), "12.s3");
}

/// A file's storyboard has the same name in every version and on every
/// system, so one made by a run is found by the next (lib.rs, `fnv1a`:
/// "the same for the same bytes in every version and on every system, as
/// file names kept from one run to the next must be"). A fixed path gives
/// a fixed name: the vector is FNV-1a (64 bit) of the path's bytes.
#[test]
fn a_files_storyboard_name_is_the_same_in_every_version_and_on_every_system() {
    let p = split();
    let name = |vod: i64, file: &str| p.source_storyboard(vod, Path::new(file)).file_name().unwrap().to_owned();
    assert_eq!(name(3, "/x/media/1.mp4"), "3-2344e9f05baf2984.sb");
    assert_eq!(name(3, "/x/media/1.mp4"), name(3, "/x/media/1.mp4"));
    assert_ne!(name(3, "/x/media/1.mp4"), name(3, "/x/media/2.mp4"));
    assert_ne!(name(3, "/x/media/1.mp4"), name(4, "/x/media/1.mp4"));
    assert_eq!(p.source_storyboard(3, Path::new("/x/media/1.mp4")).parent().unwrap(), p.vod_home(3).storyboards());
}

/// Each writer that records a file puts its full path beside the
/// extension, in the column 0.7.1 reads (db.rs `MIGRATE_BUILT_PATHS`, version
/// 39: "The old columns still get the full path written beside the
/// extension, for 0.7.1 opened on this library"; `library.rs`'s module doc:
/// "The app's writers keep both columns the same way"). Decided for 0.7.2:
/// the old columns stay filled with the new full path.
#[test]
fn the_old_columns_get_the_full_path_beside_the_extension_for_071() {
    let lib = Library::new();
    let (db, p) = (&lib.db, &lib.paths);
    let vod = lib.add_site_vod("youtube", "abc", "A stream", 600.0).id;
    let full = |at: PathBuf| at.to_string_lossy().into_owned();

    let video = full(p.source_video(vod, "mp4"));
    db.set_media_path(vod, Some(&video)).unwrap();
    assert_eq!(old_column(p, "vods", "media_path", vod), Some(video), "a kept video");
    assert_eq!(old_column(p, "vods", "video_ext", vod).as_deref(), Some("mp4"));

    let audio = full(p.source_audio(vod, "m4a"));
    db.set_audio_path(vod, Some(&audio)).unwrap();
    assert_eq!(old_column(p, "vods", "audio_path", vod), Some(audio), "whole audio");
    assert_eq!(old_column(p, "vods", "audio_ext", vod).as_deref(), Some("m4a"));

    let received = lib.add_site_vod("youtube", "def", "Dropped", 60.0).id;
    let kept = full(p.source_received(received, "mkv"));
    db.set_received(received, &kept).unwrap();
    assert_eq!(old_column(p, "vods", "source_path", received), Some(kept), "a received file");
    assert_eq!(old_column(p, "vods", "received_ext", received).as_deref(), Some("mkv"));

    let section = db.request(vod, 10.0, Some(20.0)).unwrap().id;
    let at = full(p.source_section(vod, section, "m4a"));
    db.set_stretch_audio(section, Some(&at)).unwrap();
    assert_eq!(old_column(p, "stretches", "audio", section), Some(at), "a section");
    assert_eq!(old_column(p, "stretches", "audio_ext", section).as_deref(), Some("m4a"));

    let clip = db.add_clip(vod, 10.0, 20.0, "Clip", true).unwrap();
    let file = full(p.clip_make(clip.id, 0, "mp4"));
    assert!(db.set_clip_file(clip.id, 10.0, 20.0, crate::db::ClipStatus::Ready, Some(&file), None).unwrap());
    assert_eq!(old_column(p, "renders", "file_path", clip.id), Some(file), "a clip's file");
    assert_eq!(old_column(p, "renders", "file_ext", clip.id).as_deref(), Some("mp4"));
    let again = full(p.clip_make(clip.id, 1, "mp4"));
    assert!(db.set_clip_file(clip.id, 10.0, 20.0, crate::db::ClipStatus::Ready, Some(&again), None).unwrap());
    assert_eq!(old_column(p, "renders", "file_path", clip.id), Some(again), "a clip's second make");

    let edit = db.add_edit("Edit").unwrap().id;
    let rendered = full(p.clip_make(edit, 0, "mp4"));
    db.set_edit_render(edit, crate::db::ClipStatus::Ready, Some(&rendered), None, None).unwrap();
    assert_eq!(old_column(p, "renders", "file_path", edit), Some(rendered), "an edit's file");
    assert_eq!(old_column(p, "renders", "file_ext", edit).as_deref(), Some("mp4"));
}

/// Only a VOD's file on this computer, outside the library, keeps its path
/// (db.rs's migration 39: "Only a VOD's file on this computer, outside the
/// library, keeps its path (`source_path`)"; library.rs: "A VOD's file on
/// this computer (`source_path`) outside the library stays where it is, its
/// path kept: the user's own").
#[test]
fn a_vods_own_file_outside_the_library_keeps_its_path() {
    let lib = Library::new();
    let vod = lib.add_file("Day 3.mp4", &crate::testkit::Media::video(60.0));
    let path = vod.source_path.clone().unwrap();
    assert!(!Path::new(&path).starts_with(&lib.paths.root), "{path} is outside the library");
    assert_eq!(old_column(&lib.paths, "vods", "source_path", vod.id), Some(path.clone()));
    assert_eq!(old_column(&lib.paths, "vods", "received_ext", vod.id), None, "it isn't the library's copy");
    assert_eq!(lib.db.playable_path(vod.id).unwrap(), Some(path));
}

/// Files being received wait in `arriving` under part names, so a name one
/// comes with ("1.mp4") is never the one a VOD's file is kept under
/// (lib.rs, `received_incoming`: "so a name one comes with (\"1.mp4\") is
/// never the one a VOD's file is kept under"; "are written, as `<name>.part`,
/// and wait to be added").
#[test]
fn files_being_received_wait_in_a_folder_of_their_own_under_part_names() {
    let p = split();
    let waiting = p.received_incoming();
    assert_eq!(waiting.parent().unwrap(), p.shared().received(), "a folder of its own in received");
    assert_ne!(waiting.join("1.mp4"), p.source_received(1, "mp4"), "the name it comes with isn't its place");
    assert_ne!(waiting.join("1.mp4.part"), p.source_received(1, "mp4"));
    assert_ne!(waiting.join("1.mp4").parent(), p.source_received(1, "mp4").parent());
    assert!(p.source_received(1, "mp4").starts_with(p.vod_home(1).received()));
}

/// The videos downloaded are counted apart from the cache and from the
/// files received from other apps, which Delete all downloaded videos
/// leaves (lib.rs, `media_size`: "Bytes used by the videos downloaded").
#[test]
fn the_kept_videos_are_counted_apart_from_the_cache() {
    let dir = TempDir::new("media-size");
    let paths = Paths::split(dir.join("roaming"), dir.join("local"));
    paths.ensure().unwrap();
    paths.set_vod_home(3, Some("sources/twitch.tv/v3".into()));
    std::fs::create_dir_all(paths.shared().received()).unwrap();
    std::fs::create_dir_all(paths.vod_home(3).media()).unwrap();
    std::fs::create_dir_all(paths.vod_home(3).thumbs()).unwrap();
    std::fs::write(paths.source_video(1, "mp4"), b"12345").unwrap();
    std::fs::write(paths.source_received(2, "mkv"), b"123").unwrap();
    std::fs::write(paths.source_video(3, "mp4"), b"12").unwrap();
    std::fs::write(paths.source_thumb("3.jpg"), b"picture").unwrap();
    std::fs::write(paths.work().join("1.m4a"), b"1234567").unwrap();
    assert_eq!(paths.media_size(), 7);
    assert_eq!(paths.cache_size(), 7);
}

/// Clearing downloads leaves a VOD's pictures: "they belong with the
/// library, so Clear downloads (`Paths::cache_dirs`) leaves them"
/// (homes.rs, `thumbs`).
#[test]
fn clearing_downloads_keeps_the_vods_pictures() {
    let dir = TempDir::new("keeps-pictures");
    let paths = Paths::split(dir.join("roaming"), dir.join("local"));
    paths.ensure().unwrap();
    let picture = paths.source_thumb("12.jpg");
    std::fs::create_dir_all(picture.parent().unwrap()).unwrap();
    std::fs::write(&picture, b"picture").unwrap();
    assert!(!paths.cache_dirs().iter().any(|d| picture.starts_with(d)));
    paths.clear_cache().unwrap();
    assert_eq!(std::fs::read(&picture).unwrap(), b"picture");
}

/// Loudness and storyboards aren't cache: loudness is "read from audio that
/// may be gone since" and a storyboard is "made again if gone, but slowly,
/// so not a cache either" (homes.rs, `peaks` and `storyboards`).
#[test]
fn loudness_and_storyboards_are_not_cache() {
    let dir = TempDir::new("not-cache");
    let paths = Paths::split(dir.join("roaming"), dir.join("local"));
    paths.ensure().unwrap();
    let home = paths.shared();
    for folder in [home.peaks(), home.storyboards()] {
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("12"), b"123").unwrap();
    }
    assert_eq!(paths.cache_size(), 0, "they aren't counted as cache");
    paths.clear_cache().unwrap();
    assert_eq!(std::fs::read(home.peaks().join("12")).unwrap(), b"123");
    assert_eq!(std::fs::read(home.storyboards().join("12")).unwrap(), b"123");
}

/// After a clear, the folders the app always needs are there, empty:
/// "The ones the app always needs are recreated empty" (lib.rs,
/// `clear_cache`).
#[test]
fn the_folders_the_app_always_needs_are_there_again_after_a_clear() {
    let dir = TempDir::new("recreated");
    let paths = Paths::split(dir.join("roaming"), dir.join("local"));
    paths.ensure().unwrap();
    for folder in [paths.bin(), paths.models(), paths.work()] {
        std::fs::write(folder.join("file"), b"x").unwrap();
    }
    paths.clear_cache().unwrap();
    for folder in [paths.root.clone(), paths.local.clone(), paths.bin(), paths.models(), paths.work()] {
        assert!(folder.is_dir(), "{folder:?} is there");
    }
    for folder in [paths.bin(), paths.models(), paths.work()] {
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0, "{folder:?} is empty");
    }

    // A clear where nothing was downloaded yet (a folder not there) is no failure.
    let fresh = Paths::split(dir.join("fresh-roaming"), dir.join("fresh-local"));
    fresh.clear_cache().unwrap();
    assert!(fresh.bin().is_dir() && fresh.models().is_dir() && fresh.work().is_dir());
}

/// A library set aside is laid out as a library, in a folder of its name
/// beside each of the two folders (lib.rs, `aside`: "a folder of that name
/// in each of its folders, laid out as a library").
#[test]
fn a_library_set_aside_is_laid_out_as_a_library_in_a_folder_of_its_name() {
    let p = split();
    let aside = p.aside("library-broken-2026-11-11");
    assert_eq!(aside.root, Path::new("/lib/roaming/library-broken-2026-11-11"));
    assert_eq!(aside.local, Path::new("/lib/local/library-broken-2026-11-11"));
    assert_eq!(aside.db(), Path::new("/lib/roaming/library-broken-2026-11-11/library.sqlite"));
    assert_eq!(aside.clip_file(7, "mp4"), Path::new("/lib/local/library-broken-2026-11-11/clips/7.mp4"));
    for (mine, theirs) in p.library_files().iter().zip(aside.library_files()) {
        let name = mine.strip_prefix(&p.local).unwrap();
        assert_eq!(theirs, aside.local.join(name), "{name:?} is laid out as in a library");
    }
}

/// A new library, whose ids start again at 1, starts without the old one's
/// folders (lib.rs, `library_files`: "a new library, whose ids start again
/// at 1, starts without them"; CHANGELOG.md, 0.7.3 Fixes: "Starting over
/// keeps your videos.").
#[test]
fn a_new_library_starts_without_the_old_ones_folders() {
    let dir = TempDir::new("starts-over");
    let paths = Paths::split(dir.join("roaming"), dir.join("local"));
    paths.ensure().unwrap();
    std::fs::write(paths.db(), b"not a database").unwrap();
    let kept = paths.library_files();
    for folder in &kept {
        if [paths.leftovers(), paths.replaced()].contains(folder) {
            std::fs::write(folder, b"[]").unwrap();
        } else {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(folder.join("1.file"), b"old").unwrap();
        }
    }
    std::fs::create_dir_all(paths.emotes()).unwrap();
    std::fs::write(paths.emotes().join("1.png"), b"emote").unwrap();

    let aside = crate::db::set_aside(&paths).unwrap();
    let old = paths.aside(&aside.file_name().unwrap().to_string_lossy());
    for folder in kept.iter().filter(|f| **f != paths.work()) {
        assert!(!folder.exists(), "{folder:?} isn't in the new library");
    }
    assert!(paths.emotes().join("1.png").exists(), "emote images, which no row names, stay");
    assert!(!paths.work().join("1.file").exists(), "its downloads under way go too");
    assert_eq!(std::fs::read(old.shared().media().join("1.file")).unwrap(), b"old");
    assert_eq!(std::fs::read(old.db()).unwrap(), b"not a database");
}

/// The folders of VODs and edits, and a newer version's, go with their
/// library when it's set aside (lib.rs, `library_files`; `newer_folders`: "it
/// goes with its library when it's set aside"), whole, so the videos and texts
/// in them stay with the one library that knows them. Not what can be fetched
/// again.
#[test]
fn a_library_set_aside_takes_its_folders_along() {
    let dir = TempDir::new("newer-aside");
    let paths = Paths::split(dir.join("roaming"), dir.join("local"));
    paths.ensure().unwrap();
    std::fs::write(paths.db(), b"not a database").unwrap();
    let write = |name: &str| {
        let file = paths.local.join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, name).unwrap();
    };
    let library = ["sources/twitch.tv/v2901646294/1.mp4", "edits/12/clips/3.mp4", "clip-texts/3.txt", "trash/2/2.mp4"];
    let fetched = "cache/emotes/0123456789abcdef0123456789abcdef.webp";
    library.into_iter().chain([fetched]).for_each(write);

    let aside = crate::db::set_aside(&paths).unwrap();
    let old = paths.aside(&aside.file_name().unwrap().to_string_lossy());
    for name in library {
        assert_eq!(std::fs::read_to_string(old.local.join(name)).unwrap(), name);
        let folder = name.split('/').next().unwrap();
        assert!(!paths.local.join(folder).exists(), "{folder} isn't in the new library");
    }
    assert!(paths.local.join(fetched).exists(), "what's fetched again, which no row names, stays");
}

/// The library is private to this user: other accounts can't list or read
/// it (lib.rs, `ensure`: "The library is private to this user", 0700).
#[cfg(unix)]
#[test]
fn the_library_is_private_to_this_user() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("private");
    let paths = Paths::split(dir.join("roaming"), dir.join("local"));
    paths.ensure().unwrap();
    for folder in [&paths.root, &paths.local] {
        assert_eq!(std::fs::metadata(folder).unwrap().permissions().mode() & 0o777, 0o700, "{folder:?}");
    }
}

/// A library's folder that lost its permissions has them again once the
/// folders are made (lib.rs `ensure`), what's in it there and in reach.
#[cfg(unix)]
#[test]
fn a_folder_that_lost_its_permissions_gets_them_back() {
    use std::os::unix::fs::PermissionsExt;
    for lost in [0o500, 0o600, 0o000] {
        let dir = TempDir::new("lost");
        let paths = Paths::new(dir.join("data"));
        paths.ensure().unwrap();
        std::fs::write(paths.db(), b"a library").unwrap();
        std::fs::set_permissions(&paths.root, std::fs::Permissions::from_mode(lost)).unwrap();
        let had = paths.ensure();
        let mode = std::fs::metadata(&paths.root).unwrap().permissions().mode() & 0o777;
        // For the folder to be deleted, whatever it has.
        std::fs::set_permissions(&paths.root, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!((had.map_err(|e| e.to_string()), mode), (Ok(()), 0o700), "{lost:04o}");
        assert_eq!(std::fs::read(paths.db()).unwrap(), b"a library", "{lost:04o}");
    }
}

/// A folder that can't be made private, as another account's can't, is used
/// as it is if it can be written in (lib.rs `keep_private`), nothing left in
/// it; one that can't, as on a drive that may only be read, can't be had.
#[cfg(unix)]
#[test]
fn a_folder_that_cant_be_made_private_is_used_if_it_can_be_written_in() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("not-private");
    let refused = |_: &std::path::Path| Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
    crate::keep_private(&dir, refused).unwrap();
    assert_eq!(std::fs::read_dir(&*dir).unwrap().count(), 0);
    let mode = |mode| std::fs::set_permissions(&*dir, std::fs::Permissions::from_mode(mode)).unwrap();
    mode(0o500);
    let had = crate::keep_private(&dir, refused);
    mode(0o700);
    let said = had.expect_err("it can't be written in").to_string();
    assert!(said.contains(&crate::tools::shown(&*dir)), "the folder isn't named: {said}");
}

/// A folder that can't be had is named (lib.rs `ensure`), and so is where
/// it leads if it's a link to nothing, as to a drive that's away: the one
/// asked for, or one it's in.
#[cfg(unix)]
#[test]
fn a_folder_on_a_drive_thats_away_is_named_with_where_it_leads() {
    let dir = TempDir::new("away");
    let paths = Paths::new(dir.join("data"));
    let drive = dir.join("drive");
    std::os::unix::fs::symlink(&drive, &paths.root).unwrap();
    let said = |link: &std::path::Path| {
        format!("{} leads to {}, which isn't there", crate::tools::shown(link), crate::tools::shown(&drive))
    };
    assert_eq!(paths.ensure().unwrap_err().to_string(), said(&paths.root));
    std::fs::remove_file(&paths.root).unwrap();
    std::fs::create_dir(&paths.root).unwrap();
    std::os::unix::fs::symlink(&drive, paths.bin()).unwrap();
    assert_eq!(paths.ensure().unwrap_err().to_string(), said(&paths.bin()));
    std::fs::create_dir(&drive).unwrap();
    paths.ensure().unwrap();
}

/// A YouTube chat downloads under a name a transcription's end doesn't
/// clear: it isn't `<id>.…`, and the chat may still be downloading when
/// the transcription ends (lib.rs, `temp_chat`: "Not named `<id>.…`:
/// `pipeline::remove_work_files` clears those when a transcription ends,
/// which may be while the chat is still downloading").
#[test]
fn a_youtube_chat_downloads_under_a_name_a_transcriptions_end_does_not_clear() {
    let dir = TempDir::new("chat-name");
    let paths = Paths::new(dir.join("data"));
    paths.ensure().unwrap();
    let chat = paths.temp_chat(5).with_extension("live_chat.json.part");
    assert_eq!(chat.parent().unwrap(), paths.work());
    let ends = [paths.source_audio(5, "m4a"), paths.source_info(5), paths.source_section(5, 2, "m4a")];
    for file in ends.iter().chain([&chat]) {
        std::fs::write(file, b"x").unwrap();
    }
    crate::pipeline::remove_work_files(&paths.work(), 5);
    for file in &ends {
        assert!(!file.exists(), "{file:?} goes at the transcription's end");
    }
    assert!(chat.exists(), "the chat is still downloading");
}

/// A link at `at` to folder `to`: a junction on Windows, which needs no
/// rights a symbolic link does.
fn link_folder(to: &Path, at: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(to, at).unwrap();
    #[cfg(windows)]
    {
        // (mklink takes a `/` in a path for a switch: each part put together again with `\`.)
        let at: PathBuf = at.components().collect();
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(at).arg(to).output().unwrap();
        assert!(made.status.success(), "{made:?}");
    }
}

/// The library's folders for videos and clips that are links are known,
/// a junction on Windows and one that leads nowhere among them; a real
/// folder, one not made yet and one inside a linked folder aren't
/// (`Paths::linked_folders`).
#[test]
fn the_librarys_folders_that_are_links_are_known() {
    let dir = TempDir::new("linked-folders");
    let paths = Paths::new(dir.join("data"));
    let shared = paths.shared();
    paths.ensure().unwrap();
    assert_eq!(paths.linked_folders(), Vec::<PathBuf>::new(), "none made yet");
    let elsewhere = dir.join("elsewhere");
    std::fs::create_dir_all(elsewhere.join("received")).unwrap();
    std::fs::create_dir_all(shared.received()).unwrap();
    std::fs::create_dir_all(shared.clips()).unwrap();
    assert_eq!(paths.linked_folders(), Vec::<PathBuf>::new(), "real folders");

    std::fs::remove_dir(shared.received()).unwrap();
    link_folder(&elsewhere, &shared.received());
    std::fs::remove_dir(shared.clips()).unwrap();
    link_folder(&elsewhere, &shared.clips());
    assert_eq!(paths.linked_folders(), [shared.received(), shared.clips()]);

    std::fs::rename(shared.media(), dir.join("before")).unwrap();
    link_folder(&elsewhere, &shared.media());
    assert_eq!(paths.linked_folders(), [shared.media(), shared.clips()], "received is in the linked folder");

    std::fs::rename(&elsewhere, dir.join("away")).unwrap();
    assert_eq!(paths.linked_folders(), [shared.media(), shared.clips()], "leading nowhere");
}

/// So are those of the folder a VOD or an edit has of its own, that folder,
/// a site's and the one all of them are in (`Paths::linked_folders`,
/// `Folders::links`), wherever each leads.
#[test]
fn links_among_the_folders_of_vods_and_edits_are_known() {
    let dir = TempDir::new("linked-homes");
    let paths = Paths::new(dir.join("data"));
    let elsewhere = dir.join("elsewhere");
    std::fs::create_dir_all(elsewhere.join("5/clips")).unwrap();
    std::fs::create_dir_all(paths.edits().join("4/clips")).unwrap();
    std::fs::create_dir_all(paths.sources().join("twitch.tv/v1")).unwrap();
    assert_eq!(paths.linked_folders(), Vec::<PathBuf>::new(), "real folders");

    let links = [paths.edits().join("5"), paths.sources().join("rumble"), paths.sources().join("twitch.tv/v1/media")];
    links.iter().for_each(|link| link_folder(&elsewhere, link));
    assert_eq!(paths.linked_folders(), links);

    std::fs::rename(paths.sources(), dir.join("before")).unwrap();
    link_folder(&dir.join("before"), &paths.sources());
    assert_eq!(paths.linked_folders(), [links[0].clone(), paths.sources()], "the others are in the linked folder");
}

/// A library whose own folder is reached through a link has none that are
/// links themselves (`Paths::linked_folders`: "may be reached through a
/// link").
#[test]
fn a_library_reached_through_a_link_has_no_linked_folders() {
    let dir = TempDir::new("linked-library");
    let real = Paths::new(dir.join("real"));
    std::fs::create_dir_all(real.shared().received()).unwrap();
    std::fs::create_dir_all(real.edits().join("4/clips")).unwrap();
    link_folder(&real.root, &dir.join("data"));
    assert_eq!(Paths::new(dir.join("data")).linked_folders(), Vec::<PathBuf>::new());
}
