//! The specs of files on this computer: the public functions of `local.rs`
//! with the kit's fake ffmpeg, and the readers of ffmpeg's details (what a
//! real ffmpeg prints is a parser's spec, so those take its text). The tests
//! that run the real ffmpeg are the fake's check against it; they skip where
//! ffmpeg isn't installed.

use super::*;
use crate::testkit::media::Video;
use crate::testkit::tools::{At, Run, fake, hold_at, limit_for};
use crate::testkit::{Ffmpeg, Gate, Media, eventually, real};
use std::fs;

/// A folder of its own with the fake ffmpeg in it.
struct Computer {
    dir: crate::TempDir,
    ffmpeg: Ffmpeg,
}

impl Computer {
    fn new(name: &str) -> Self {
        let dir = crate::TempDir::new(name);
        let ffmpeg = Ffmpeg::at(dir.join("bin/ffmpeg"));
        Computer { dir, ffmpeg }
    }

    fn ffmpeg(&self) -> &Path {
        self.ffmpeg.path()
    }

    /// A fake media file of `media` named `name` in the folder.
    fn file(&self, name: &str, media: &Media) -> PathBuf {
        let path = self.dir.join(name);
        media.write(&path);
        path
    }

    fn probe(&self, path: &Path) -> Result<VodInfo> {
        probe(self.ffmpeg(), path, &AtomicBool::new(false))
    }
}

fn refusal(result: Result<VodInfo>) -> String {
    result.expect_err("refused").to_string()
}

// ------------------------------------------------------------- files cut off

/// A part of an MP4 named `name`: its length, its name, `len` bytes.
fn mp4_part(name: &[u8; 4], len: u32) -> Vec<u8> {
    [&(len + 8).to_be_bytes()[..], name, &vec![7; len as usize]].concat()
}

/// `ends_early`: "An MP4 or MOV says how long each of its parts is": a copy cut off in any of them ends
/// early, and one cut between two doesn't show it.
#[test]
fn an_mp4_cut_off_within_a_part_ends_early() {
    let dir = crate::TempDir::new("ends-early-mp4");
    let path = dir.join("a.mp4");
    // (The third part's length is written as a long one: 1, then eight bytes.)
    let long = [&1u32.to_be_bytes()[..], b"mdat", &116u64.to_be_bytes(), &[7; 100]].concat();
    let whole = [mp4_part(b"ftyp", 16), mp4_part(b"moov", 40), long].concat();
    let ends = [24, 72, 188];
    assert_eq!(whole.len(), ends[2]);
    for len in 9..=whole.len() {
        fs::write(&path, &whole[..len]).unwrap();
        assert_eq!(ends_early(&path).unwrap(), !ends.contains(&len), "{len} bytes of {}", whole.len());
    }
}

/// `ends_early`: "one of more than `MOST_PARTS` isn't read on: false", though it's cut off at its end. One
/// of as many is.
#[test]
fn an_mp4_of_too_many_parts_isnt_read_to_its_end() {
    let dir = crate::TempDir::new("ends-early-parts");
    let path = dir.join("a.mp4");
    // (The first part is the ftyp, the last one cut off.)
    for (parts, early) in [(MOST_PARTS, true), (MOST_PARTS + 1, false)] {
        let mut file = mp4_part(b"ftyp", 16);
        file.extend(mp4_part(b"free", 0).repeat(parts - 2));
        file.extend(&mp4_part(b"mdat", 100)[..50]);
        fs::write(&path, file).unwrap();
        assert_eq!(ends_early(&path).unwrap(), early, "{parts} parts");
    }
}

/// `ends_early`: "an MKV or WebM how long all after its header is".
#[test]
fn an_mkv_cut_off_ends_early() {
    let dir = crate::TempDir::new("ends-early-mkv");
    let path = dir.join("a.mkv");
    // A header of 3 bytes, its length in one byte, then a segment of 200, its length in eight.
    let whole = [&EBML[..], &[0x83, 1, 2, 3], &SEGMENT, &[0x01, 0, 0, 0, 0, 0, 0, 200], &[7; 200]].concat();
    fs::write(&path, &whole).unwrap();
    assert!(!ends_early(&path).unwrap());
    for len in [20, 100, whole.len() - 1] {
        fs::write(&path, &whole[..len]).unwrap();
        assert!(ends_early(&path).unwrap(), "{len} bytes of {}", whole.len());
    }
}

/// `ends_early`: "Any other isn't asked, and one whose recorder never wrote its lengths doesn't know:
/// false."
#[test]
fn a_file_that_doesnt_know_its_length_never_ends_early() {
    let dir = crate::TempDir::new("ends-early-unknown");
    let live = [&EBML[..], &[0x80], &SEGMENT, &[0x01, 255, 255, 255, 255, 255, 255, 255], &[7; 9]].concat();
    let to_the_end = [mp4_part(b"ftyp", 16), vec![0; 4], b"mdat".to_vec(), vec![7; 90]].concat();
    let followed = [mp4_part(b"ftyp", 16), vec![0xff; 40]].concat();
    for (name, bytes) in
        [("a.webm", live), ("a.mp4", to_the_end), ("b.mp4", followed), ("a.ts", vec![0x47; 188]), ("empty.mp4", vec![])]
    {
        let path = dir.join(name);
        fs::write(&path, bytes).unwrap();
        assert!(!ends_early(&path).unwrap(), "{name}");
    }
    assert!(ends_early(&dir.join("not there.mp4")).is_err());
}

// ------------------------------------------------------------ media types

/// "The file types VODscribe adds and plays, by extension, with the media
/// type the player is told" (core local.rs, `MEDIA_TYPES`). The picker's and
/// the media server's list is this one, so it's pinned as it is.
#[test]
fn the_file_types_added_and_played_are_these_with_their_media_types() {
    let want = [
        ("mp4", "video/mp4"),
        ("m4v", "video/mp4"),
        ("mkv", "video/x-matroska"),
        ("webm", "video/webm"),
        ("mov", "video/quicktime"),
        ("avi", "video/x-msvideo"),
        ("ts", "video/mp2t"),
        ("flv", "video/x-flv"),
        ("mp3", "audio/mpeg"),
        ("m4a", "audio/mp4"),
        ("aac", "audio/mp4"),
        ("wav", "audio/wav"),
        ("flac", "audio/flac"),
        ("ogg", "audio/ogg"),
        ("opus", "audio/ogg"),
    ];
    assert_eq!(MEDIA_TYPES, want);
    for (ext, mime) in want {
        assert_eq!(media_type(Path::new(&format!("/v/a.{ext}"))), Some(mime), "{ext}");
        assert!(is_media(Path::new(&format!("/v/a.{ext}"))), "{ext}");
    }
}

/// "The media type of `path` by its extension" (core local.rs, `media_type`):
/// whatever its case, and with a Windows path's folders.
#[test]
fn an_extension_is_read_in_any_case_and_with_either_kind_of_path() {
    assert_eq!(media_type(Path::new("/v/a.MP4")), Some("video/mp4"));
    assert_eq!(media_type(Path::new("/v/a.Mkv")), Some("video/x-matroska"));
    assert_eq!(media_type(Path::new("C:\\v\\b.mkv")), Some("video/x-matroska"));
}

/// "Anything else is refused, so a program can't be added (and later
/// "opened", which would run it)" (core local.rs, `MEDIA_TYPES`).
#[test]
fn a_program_or_a_file_with_no_type_isnt_media() {
    for name in ["/v/clip.mp4.exe", "/v/run.sh", "/v/x", "/v/clip.mp4.", "/v/readme.txt", "/v/a.mp5"] {
        assert_eq!(media_type(Path::new(name)), None, "{name}");
        assert!(!is_media(Path::new(name)), "{name}");
    }
}

// ----------------------------------------------------------------- adding

/// "Network shares and device paths (\\server\share, \\?\UNC\, \\.\): opening
/// one can make Windows sign in to someone else's server" (core local.rs,
/// `is_remote`), so `probe` refuses them before it asks ffmpeg anything: no
/// ffmpeg is there to ask.
#[test]
fn a_file_on_another_computer_is_refused_before_anything_opens_it() {
    let nowhere = Path::new("/nonexistent/ffmpeg");
    for path in
        ["\\\\attacker\\share\\a.mp4", "//host/share/a.mp4", "\\\\?\\UNC\\host\\share\\a.mp4", "\\\\.\\pipe\\a.mp4"]
    {
        let message = refusal(probe(nowhere, Path::new(path), &AtomicBool::new(false)));
        assert!(message.contains("is on another computer. Copy it to this one first."), "{path}: {message}");
    }
    // A plain path, Windows' drive letters too, is on this computer.
    assert!(!is_remote(Path::new("/home/a.mp4")) && !is_remote(Path::new("C:\\a.mp4")));
}

/// Such a path is refused however it's spelled: "Windows reads either slash in
/// each place (\/server/share), and \??\ as \\?\" (core local.rs, `is_remote`).
#[test]
fn a_file_on_another_computer_is_refused_whichever_slashes_its_path_has() {
    let nowhere = Path::new("/nonexistent/ffmpeg");
    for path in [
        r"\/attacker\share\a.mp4",
        r"/\attacker\share\a.mp4",
        r"/\attacker/share/a.mp4",
        r"\/?\UNC\host\share\a.mp4",
        "//?/UNC/host/share/a.mp4",
        r"/\.\UNC\host\share\a.mp4",
        r"\??\UNC\host\share\a.mp4",
    ] {
        let message = refusal(probe(nowhere, Path::new(path), &AtomicBool::new(false)));
        assert!(message.contains("is on another computer. Copy it to this one first."), "{path}: {message}");
    }
    // One slash first is this computer's, whatever comes after it.
    for path in [r"\a.mp4", "/a//b.mp4", r"C:\a\\b.mp4", "C:/a.mp4", r"a\\b.mp4", "/?.mp4", "a.mp4", ""] {
        assert!(!is_remote(Path::new(path)), "{path}");
    }
}

/// "Anything else is refused, so a program can't be added" (core local.rs,
/// `MEDIA_TYPES`): a real video under a program's extension is refused, said
/// plainly.
#[test]
fn a_program_is_refused_though_it_holds_a_video() {
    let pc = Computer::new("local-program");
    let program = pc.file("clip.mp4.exe", &Media::video(2.0));
    let message = refusal(pc.probe(&program));
    assert!(message.contains("clip.mp4.exe isn't a video or audio file VODscribe can use."), "{message}");
}

/// "so a program can't be added" (core local.rs, `MEDIA_TYPES`): a link named
/// like a video that leads to a program is the program.
#[cfg(unix)]
#[test]
fn a_link_named_like_a_video_that_leads_to_a_program_is_refused() {
    let pc = Computer::new("local-link-to-program");
    let program = pc.file("tool.exe", &Media::video(2.0));
    let link = pc.dir.join("clip.mp4");
    std::os::unix::fs::symlink(&program, &link).unwrap();
    let message = refusal(pc.probe(&link));
    assert!(message.contains("tool.exe isn't a video or audio file VODscribe can use."), "{message}");
}

/// A file that isn't where it was said to be can't be opened (core local.rs,
/// `probe`).
#[test]
fn a_file_that_isnt_there_cant_be_opened() {
    let pc = Computer::new("local-missing");
    let message = refusal(pc.probe(&pc.dir.join("gone.mp4")));
    assert!(message.contains("gone.mp4 can't be opened."), "{message}");
}

/// A file on a drive that doesn't answer is given up on, not waited for, and
/// added once the drive does (core local.rs, `probe`: "Given up … on a drive
/// that doesn't answer"): a network share whose server is gone.
#[test]
fn a_file_whose_drive_doesnt_answer_is_refused_till_it_does() {
    let pc = Computer::new("local-silent");
    let path = pc.file("a.mp4", &Media::video(3.0));
    let answers = Gate::new();
    hold_at(At::Look, &path, &answers);
    let message = refusal(pc.probe(&path));
    assert!(message.contains("a.mp4 can't be opened: its drive isn't answering."), "{message}");
    answers.open();
    eventually("the drive answers again", || pc.probe(&path).is_ok());
}

/// Nor is one ffmpeg doesn't get to the end of (core local.rs, `READING`): its
/// drive stopped answering once the file was found.
#[test]
fn a_file_ffmpeg_never_finishes_reading_is_given_up_on() {
    let pc = Computer::new("local-unread");
    let path = pc.file("a.mp4", &Media::video(3.0));
    pc.ffmpeg.holds_details(&Gate::new());
    limit_for(pc.ffmpeg(), Duration::from_millis(100));
    let message = refusal(pc.probe(&path));
    assert!(message.contains("a.mp4 took too long to read."), "{message}");
}

/// One canceled while its drive is waited for is let go of then, and the other
/// files of its folder go in (core local.rs, `probe`: "Given up once `cancel`
/// is set"; looks.rs: "only what was waited for to the end is silent").
#[test]
fn a_file_canceled_while_its_drive_is_waited_for_leaves_its_folder_be() {
    let pc = Computer::new("local-canceled");
    let [path, beside] = ["a.mp4", "b.mp4"].map(|name| pc.file(name, &Media::video(3.0)));
    let (answers, cancel) = (Gate::new(), AtomicBool::new(false));
    hold_at(At::Look, &path, &answers);
    std::thread::scope(|s| {
        let adding = s.spawn(|| probe(pc.ffmpeg(), &path, &cancel));
        answers.reached();
        cancel.store(true, Ordering::Relaxed);
        assert!(adding.join().unwrap().expect_err("canceled").is::<crate::Canceled>());
    });
    assert!(pc.probe(&beside).is_ok());
}

/// Only files are added: a folder named like a video isn't one (core
/// local.rs, `probe`).
#[test]
fn a_folder_named_like_a_video_isnt_a_file() {
    let pc = Computer::new("local-folder");
    let folder = pc.dir.join("Season 1.mkv");
    fs::create_dir(&folder).unwrap();
    let message = refusal(pc.probe(&folder));
    assert!(message.contains("Season 1.mkv isn't a file."), "{message}");
}

/// A file ffmpeg can't read isn't added as silence (CHANGELOG.md, 0.4.0
/// Fixes: "A file ffmpeg can't read passed as silent instead of failing.").
#[test]
fn a_file_ffmpeg_cannot_read_is_refused_not_added_as_silence() {
    let pc = Computer::new("local-unreadable");
    let broken = pc.dir.join("broken.mp4");
    fs::write(&broken, b"not a video at all").unwrap();
    let message = refusal(pc.probe(&broken));
    let says = "broken.mp4 can't be read. It may be damaged, or still being recorded or copied.";
    assert!(message.contains(says), "{message}");
}

/// A file ffmpeg couldn't open is said to be so, with why, not that there's
/// nothing in it (core local.rs, `nothing_found`: "it couldn't be read, with
/// why").
#[test]
fn a_file_that_cant_be_opened_just_now_says_why() {
    let pc = Computer::new("local-not-opened");
    let video = pc.file("clip.mp4", &Media::video(2.0));
    for (says, message) in [
        ("[in#0 @ 0x55] Error opening input: Permission denied\n", "clip.mp4 can't be opened: Permission denied."),
        ("/videos/clip.mp4: Input/output error\n", "clip.mp4 can't be opened: Input/output error."),
        ("", "clip.mp4 can't be opened."),
    ] {
        let ffmpeg = crate::testkit::tools::fake(pc.dir.join("ill/ffmpeg"), move |run| {
            run.err(says);
            1
        });
        let refused = probe(ffmpeg.path(), &video, &AtomicBool::new(false)).expect_err("refused");
        assert_eq!(refused.to_string(), message);
        assert!(why_nothing(ffmpeg.path(), &video).unwrap().ends_with(message), "the player's words");
    }
}

/// An ffmpeg that can't open a file, and says of it what it says on every
/// system of one it may not read, and on Windows of one that's in use too.
fn denied(pc: &Computer) -> crate::testkit::tools::Fake {
    crate::testkit::tools::fake(pc.dir.join("denied/ffmpeg"), |run| {
        run.err("Error opening input files: Permission denied\n");
        1
    })
}

/// A file its permissions don't let VODscribe open, or in a folder they don't
/// let it into, is said to be so, with what to do (core local.rs, `refused`),
/// and added once they do.
#[cfg(unix)]
#[test]
fn a_file_without_permission_says_to_check_its_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let pc = Computer::new("local-denied");
    let video = pc.file("clip.mp4", &Media::video(2.0));
    let allow = |path: &Path, mode| fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    allow(&video, 0o000);
    if fs::File::open(&video).is_ok() {
        allow(&video, 0o644);
        return; // Root may open anything.
    }
    let ffmpeg = denied(&pc);
    let told = refusal(probe(ffmpeg.path(), &video, &AtomicBool::new(false)));
    assert_eq!(told, "VODscribe isn't allowed to open clip.mp4. Check the file's permissions, then add it again.");
    let told = why_nothing(ffmpeg.path(), &video).unwrap();
    assert!(told.ends_with("clip.mp4. Check the file's permissions, then play it again."), "the player's: {told}");
    allow(&video, 0o644);
    allow(&pc.dir, 0o000);
    let told = probe(ffmpeg.path(), &video, &AtomicBool::new(false)).map(|_| ()).map_err(|e| format!("{e:#}"));
    allow(&pc.dir, 0o755);
    let told = told.expect_err("refused");
    assert!(told.ends_with("clip.mp4. Check the file's permissions, then add it again."), "its folder's: {told}");
    assert!(pc.probe(&video).is_ok());
}

/// A file another program holds for itself, which ffmpeg says of as of one
/// without permission (core local.rs, `refused`), is added once it's let go.
#[cfg(windows)]
#[test]
fn a_file_another_program_holds_says_to_close_it_there() {
    use std::os::windows::fs::OpenOptionsExt;
    let pc = Computer::new("local-held");
    let video = pc.file("clip.mp4", &Media::video(2.0));
    let held = fs::OpenOptions::new().read(true).share_mode(0).open(&video).unwrap();
    let ffmpeg = denied(&pc);
    let told = refusal(probe(ffmpeg.path(), &video, &AtomicBool::new(false)));
    assert_eq!(told, "Another program is using clip.mp4. Close it there, then add it again.");
    drop(held);
    assert!(pc.probe(&video).is_ok());
}

/// What each system's refusals are, by its own error numbers (core local.rs,
/// `refused`): macOS' privacy settings say "Operation not permitted", a
/// file's permissions "Permission denied". Any other is left in its words.
#[test]
fn a_refusal_is_told_by_the_systems_error() {
    let told = |code| refused("a.mp4", &std::io::Error::from_raw_os_error(code), "add it again");
    let permissions = "VODscribe isn't allowed to open a.mp4. Check the file's permissions, then add it again.";
    #[cfg(target_os = "macos")]
    {
        let privacy = "macOS isn't letting VODscribe open a.mp4. \
                       Allow it in System Settings › Privacy & Security, then add it again.";
        assert_eq!(told(1).as_deref(), Some(privacy));
    }
    #[cfg(windows)]
    for code in [32, 33] {
        let held = "Another program is using a.mp4. Close it there, then add it again.";
        assert_eq!(told(code).as_deref(), Some(held), "{code}");
    }
    let (access, input) = if cfg!(windows) { (5, 1117) } else { (13, 5) };
    assert_eq!(told(access).as_deref(), Some(permissions));
    assert_eq!(told(input), None, "an input/output error");
}

/// A file whose name came with letters no text has, so that it isn't there by
/// that name, is said to be misnamed (core local.rs, `misnamed`); one that
/// really has U+FFFD in its name is added.
#[test]
fn a_file_whose_name_is_no_text_is_to_be_renamed() {
    let pc = Computer::new("local-misnamed");
    let message = refusal(pc.probe(&pc.dir.join("caf\u{fffd}.mp4")));
    let says = "has letters in its name VODscribe can't read. Rename it, then add it again.";
    assert!(message.ends_with(says), "{message}");
    let message = refusal(pc.probe(&pc.dir.join("gone.mp4")));
    assert!(message.contains("gone.mp4 can't be opened."), "{message}");
    assert!(pc.probe(&pc.file("caf\u{fffd}.mp4", &Media::video(2.0))).is_ok());
}

/// "refusing anything with neither a picture nor sound" (core local.rs,
/// `probe`), a file ffmpeg reads and finds nothing in too.
#[test]
fn a_file_with_neither_picture_nor_sound_is_refused() {
    let pc = Computer::new("local-empty");
    let nothing = Media { video: None, audio: None, ..Media::video(5.0) };
    let message = refusal(pc.probe(&pc.file("nothing.mp4", &nothing)));
    assert!(message.contains("nothing.mp4 has no picture and no sound."), "{message}");
}

/// A file is refused as one that can't be read "whenever it's tried" (core
/// local.rs, `Unreadable`) only when that's so: it's no media, or ffmpeg read
/// it and found nothing. Not when it's gone or a folder, nor when ffmpeg can't
/// be run, or can't read the file as things are.
#[test]
fn only_a_file_no_try_would_read_is_unreadable() {
    let pc = Computer::new("local-unreadable-ever");
    let unreadable = |ffmpeg: &Path, path: &Path| {
        probe(ffmpeg, path, &AtomicBool::new(false)).expect_err("refused").is::<Unreadable>()
    };
    let video = pc.file("clip.mp4", &Media::video(2.0));
    let broken = pc.dir.join("broken.mp4");
    fs::write(&broken, b"not a video at all").unwrap();
    let nothing = pc.file("nothing.mp4", &Media { video: None, audio: None, ..Media::video(5.0) });
    let program = pc.file("clip.mp4.exe", &Media::video(2.0));
    for never in [&broken, &nothing, &program] {
        assert!(unreadable(pc.ffmpeg(), never), "{}", never.display());
    }
    let folder = pc.dir.join("Season 1.mkv");
    fs::create_dir(&folder).unwrap();
    for now in [&pc.dir.join("gone.mp4"), &folder] {
        assert!(!unreadable(pc.ffmpeg(), now), "{}", now.display());
    }
    assert!(!unreadable(&pc.dir.join("no-ffmpeg"), &video), "no ffmpeg to run");
    for says in ["", "[in#0 @ 0x55] Error opening input: Permission denied\n", "Killed\n"] {
        let ffmpeg = crate::testkit::tools::fake(pc.dir.join("ill/ffmpeg"), move |run| {
            run.err(says);
            1
        });
        assert!(!unreadable(ffmpeg.path(), &video), "an ffmpeg that says {says:?}");
    }
}

/// A look before transcribing finds no stream "only in a file ffmpeg read"
/// (core local.rs, `codecs_until`): "An ffmpeg that can't start, can't open
/// the file just now or is stopped partway, as a quit stops it, is an error".
#[test]
fn a_look_that_failed_is_not_a_file_with_nothing_in_it() {
    let pc = Computer::new("local-look");
    let look = |ffmpeg: &Path, path: &Path| {
        codecs_until(ffmpeg, path, &AtomicBool::new(false)).map(|s| (s.video.is_some(), s.audio.is_some()))
    };
    let video = pc.file("clip.mp4", &Media::video(2.0));
    let mute = pc.file("mute.mp4", &Media { audio: None, ..Media::video(2.0) });
    let nothing = pc.file("nothing.mp4", &Media { video: None, audio: None, ..Media::video(2.0) });
    let broken = pc.dir.join("broken.mp4");
    fs::write(&broken, b"not a video at all").unwrap();
    for (file, has) in
        [(&video, (true, true)), (&mute, (true, false)), (&nothing, (false, false)), (&broken, (false, false))]
    {
        assert_eq!(look(pc.ffmpeg(), file).unwrap(), has, "{}", file.display());
    }
    assert!(look(&pc.dir.join("no-ffmpeg"), &video).is_err(), "no ffmpeg to run");
    for says in [
        "",
        "ffmpeg: error while loading shared libraries: libavdevice.so.61",
        "Error opening input: Permission denied",
    ] {
        pc.ffmpeg.refuses(says);
        let error = look(pc.ffmpeg(), &video).expect_err(says).to_string();
        assert!(error.contains("clip.mp4 couldn't be read: ") && error.ends_with(says), "{error}");
    }
}

/// "a video without sound is kept to play and edit, with nothing to
/// transcribe" (core local.rs, `probe`); CHANGELOG.md, 0.4.0: "Videos without
/// sound can be added."
#[test]
fn a_video_without_sound_is_added() {
    let pc = Computer::new("local-mute");
    let mute = Media { audio: None, ..Media::video(12.5) };
    let info = pc.probe(&pc.file("mute.mp4", &mute)).unwrap();
    assert_eq!((info.platform.as_str(), info.title.as_str(), info.duration), (PLATFORM, "mute", Some(12.5)));
}

/// "Audio alone (a podcast, a song, an audio file) plays in a slim bar"
/// (CHANGELOG.md, 0.3.0): so it's added, with its length.
#[test]
fn an_audio_file_is_added() {
    let pc = Computer::new("local-audio");
    let info = pc.probe(&pc.file("song.m4a", &Media::sound(200.0))).unwrap();
    assert_eq!((info.platform.as_str(), info.title.as_str(), info.duration), (PLATFORM, "song", Some(200.0)));
}

/// "The file's absolute path is its id, so adding it twice finds the first
/// one" (core local.rs, `probe`): the same file by a path that climbs out and
/// back, or by a link, has the same id, and the id is the path itself.
#[test]
fn a_file_is_known_by_its_absolute_path_however_it_is_reached() {
    let pc = Computer::new("local-id");
    let path = pc.file("Day 3.mp4", &Media::video(60.0));
    let first = pc.probe(&path).unwrap();
    let canonical = dunce::canonicalize(&path).unwrap().to_string_lossy().into_owned();
    assert_eq!((first.platform_id.as_str(), first.url.as_str()), (canonical.as_str(), canonical.as_str()));

    fs::create_dir(pc.dir.join("sub")).unwrap();
    let roundabout = pc.dir.join("sub/../Day 3.mp4");
    assert_eq!(pc.probe(&roundabout).unwrap().platform_id, first.platform_id);
    #[cfg(unix)]
    {
        let link = pc.dir.join("alias.mp4");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert_eq!(pc.probe(&link).unwrap().platform_id, first.platform_id);
    }
}

/// A file's title is its name without the extension (core local.rs, `probe`:
/// `title`), the dots inside it kept.
#[test]
fn a_files_title_is_its_name_without_the_extension() {
    let pc = Computer::new("local-title");
    let info = pc.probe(&pc.file("Day 3.final cut.mp4", &Media::video(3.0))).unwrap();
    assert_eq!(info.title, "Day 3.final cut");
}

/// A file has no channel, thumbnail or date of its own: what a site gives a
/// VOD, it lacks (core local.rs, `probe`).
#[test]
fn a_file_has_no_channel_picture_or_date() {
    let pc = Computer::new("local-bare");
    let info = pc.probe(&pc.file("a.mp4", &Media::video(3.0))).unwrap();
    assert_eq!(
        (info.channel, info.channel_login, info.channel_url, info.thumbnail, info.published, info.started_at),
        (None, None, None, None, None, None)
    );
}

/// "the app reads them but never copies, moves or deletes them" (core
/// local.rs, module doc): every reader leaves the file and its folder as they
/// were.
#[test]
fn the_app_reads_a_file_but_never_changes_it() {
    let pc = Computer::new("local-untouched");
    let folder = pc.dir.join("videos");
    let path = pc.file("videos/a.mp4", &Media::video(30.0));
    let before = (fs::read(&path).unwrap(), fs::metadata(&path).unwrap().modified().unwrap());
    pc.probe(&path).unwrap();
    codecs(pc.ffmpeg(), &path).unwrap();
    frame_rate(pc.ffmpeg(), &path).unwrap();
    media(pc.ffmpeg(), &path).unwrap();
    frame(pc.ffmpeg(), &path, 1.0, 80).unwrap();
    let after = (fs::read(&path).unwrap(), fs::metadata(&path).unwrap().modified().unwrap());
    assert_eq!(before, after);
    let names: Vec<_> = fs::read_dir(&folder).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names, ["a.mp4"], "nothing copied beside it");
}

// ---------------------------------------------------------------- lengths

/// A recording whose header doesn't say how long it is, as a browser's or one
/// whose program was killed, is as long as it goes on (core local.rs,
/// `length`: "for a Matroska file whose header doesn't say, by where it
/// ends"), counted from its first timestamp, the app's 0.
#[test]
fn a_recording_that_doesnt_say_its_length_is_as_long_as_it_goes_on() {
    let pc = Computer::new("local-no-length");
    let path = pc.file("Recording.webm", &Media { no_length: true, ..Media::video(3723.5) });
    assert_eq!(pc.probe(&path).unwrap().duration, Some(3723.5));
    assert_eq!(media(pc.ffmpeg(), &path).unwrap().duration, Some(3723.5));
    let details = |start: &str| format!("  Duration: N/A, start: {start}, bitrate: N/A\n");
    let said = |details: &str, path: &Path| {
        length_said(pc.ffmpeg(), path, details, "", None, &AtomicBool::new(false)).unwrap()
    };
    assert_eq!(said(&details("3600.000000"), &path), Some(123.5));
    assert_eq!(said(&details("-0.500000"), &path), Some(3724.0));
    assert_eq!(said("  Duration: N/A, bitrate: N/A\n", &path), Some(3723.5), "no start either");
    // None to find: not Matroska.
    assert_eq!(said(&details("0.000000"), &pc.file("a.flac", &Media::sound(3.0))), None);
}

/// A sound file that doesn't say how long it is, is as long as its sound
/// (core local.rs, `length_said`: "for sound alone whose length ffmpeg doesn't
/// know …, by how much there is"): one whose bitrate falls or rises after its start, which
/// ffmpeg's guess (`GUESSED`) takes for shorter or longer, and a FLAC sent down
/// a pipe, which it gives no length. So is one made anew under the same name.
#[test]
fn a_sound_file_that_doesnt_say_its_length_is_as_long_as_its_sound() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("local-sound-length");
    // Ten seconds of noise, which takes many bits, and twenty of a quiet tone, which takes few.
    let sounds = "anoisesrc=d=10:r=44100:a=0.5[noise];sine=d=20:r=44100[tone];";
    let (falls, rises) = ("[noise][tone]concat=v=0:a=1", "[tone][noise]concat=v=0:a=1");
    let make = |name: &str, order: &str, args: &[&str]| {
        let mut cmd = std::process::Command::new(&ffmpeg);
        cmd.args(["-v", "error", "-filter_complex", &format!("{sounds}{order}")]).args(args).arg("pipe:1");
        let made = cmd.stdin(Stdio::null()).output().unwrap();
        let path = dir.join(name);
        fs::write(&path, &made.stdout).unwrap();
        made.status.success().then_some(path)
    };
    let lame = ["-c:a", "libmp3lame", "-q:a", "4", "-write_xing", "0", "-f", "mp3"];
    let mut tried = 0;
    for (name, order, args) in [
        ("a.mp3", falls, &lame[..]),
        ("a.mp3", rises, &lame[..]),
        ("b.aac", falls, &["-c:a", "aac", "-q:a", "1", "-f", "adts"][..]),
        ("c.flac", falls, &["-c:a", "flac", "-f", "flac"][..]),
    ] {
        // (An ffmpeg without LAME can't make the MP3s.)
        let Some(path) = make(name, order, args) else { continue };
        for length in [length(&ffmpeg, &path), probe(&ffmpeg, &path, &AtomicBool::new(false)).unwrap().duration] {
            let length = length.unwrap_or_else(|| panic!("{name}: no length"));
            assert!((length - 30.0).abs() < 0.15, "{name}: {length} s of 30");
        }
        tried += 1;
    }
    assert!(tried >= 2, "only {tried} files could be made");
}

/// What the real `ffmpeg` makes with `args`, sent down a pipe to `path`, as a
/// recorder that can't go back to write a length does.
fn piped(ffmpeg: &Path, args: &[&str], path: &Path) {
    let mut cmd = std::process::Command::new(ffmpeg);
    let made = cmd.args(["-v", "error"]).args(args).arg("pipe:1").stdin(Stdio::null()).output().unwrap();
    assert!(made.status.success(), "{}: {}", path.display(), String::from_utf8_lossy(&made.stderr));
    fs::write(path, made.stdout).unwrap();
}

/// A tone of `seconds`, as `args` for `piped` up to its encoder.
fn tone(seconds: u32) -> [String; 4] {
    ["-f".into(), "lavfi".into(), "-i".into(), format!("sine=d={seconds}:r=48000")]
}

/// Tones of 30 and 12 seconds made with `encoder`, one file's bytes after the
/// other's, at `path`.
fn two_joined(ffmpeg: &Path, encoder: &[&str], path: &Path) {
    let both = [30, 12].map(|seconds| {
        let tone = tone(seconds);
        let args: Vec<&str> = tone.iter().map(String::as_str).chain(encoder.iter().copied()).collect();
        piped(ffmpeg, &args, path);
        fs::read(path).unwrap()
    });
    fs::write(path, both.concat()).unwrap();
}

/// An MP3 at `path`, ten seconds of noise and twenty of a tone, that doesn't
/// say its length: ffmpeg guesses some 18 s of its 30.
fn uncounted_mp3(ffmpeg: &Path, path: &Path) {
    let sounds = "anoisesrc=d=10:r=44100:a=0.5[n];sine=d=20:r=44100[t];[n][t]concat=v=0:a=1";
    let lame = ["-c:a", "libmp3lame", "-q:a", "4", "-write_xing", "0", "-f", "mp3"];
    piped(ffmpeg, &[&["-filter_complex", sounds][..], &lame].concat(), path);
}

/// The real `ffmpeg`, faked in `dir` by itself, but that `counting` is asked
/// with each run that counts a file's sound (`counted`) and what it says on
/// stderr: false ends it there.
fn watched(
    ffmpeg: &Path,
    dir: &Path,
    counting: impl Fn(&Run, &[u8]) -> bool + Send + Sync + 'static,
) -> crate::testkit::tools::Fake {
    let ffmpeg = ffmpeg.to_path_buf();
    fake(dir.join("bin/ffmpeg"), move |run| {
        let out = std::process::Command::new(&ffmpeg).args(run.args()).stdin(Stdio::null()).output().unwrap();
        if run.has("-progress") && !counting(run, &out.stderr) {
            return 255;
        }
        run.err(&String::from_utf8_lossy(&out.stderr));
        run.out_bytes(&out.stdout);
        out.status.code().unwrap_or(1)
    })
}

/// A web radio's recording, several Ogg streams one after another, is as long
/// as all of them (core local.rs, `unsure`: ffmpeg takes its length "from its
/// last page, which … counts from the start of the last"). So are two
/// MPEG-TS files of sound joined, two .aac files, and two MP3s.
#[test]
fn a_recording_of_several_streams_is_as_long_as_all_of_them() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("local-joined");
    for (name, encoder) in [
        ("vorbis.ogg", &["-c:a", "libvorbis", "-f", "ogg"][..]),
        ("opus.opus", &["-c:a", "libopus", "-f", "ogg"]),
        ("flac.ogg", &["-c:a", "flac", "-f", "ogg"]),
        ("joined.ts", &["-c:a", "aac", "-f", "mpegts"]),
        ("joined.aac", &["-c:a", "aac", "-f", "adts"]),
        ("joined.mp3", &["-c:a", "libmp3lame", "-f", "mp3"]),
    ] {
        let path = dir.join(name);
        two_joined(&ffmpeg, encoder, &path);
        let said = length(&ffmpeg, &path).unwrap();
        assert!((said - 42.0).abs() < 0.2, "{name}: {said} s of 42");
    }
}

/// An Ogg file is joined where another stream begins or goes on in it, and not
/// where it's one, or no Ogg (core local.rs, `is_joined`).
#[test]
fn an_ogg_of_several_streams_is_joined() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("local-is-joined");
    let vorbis = ["-c:a", "libvorbis", "-f", "ogg"];
    for name in ["both.ogg", "both.OGG"] {
        two_joined(&ffmpeg, &vorbis, &dir.join(name));
        assert!(is_joined(&dir.join(name)), "{name}");
    }
    let one = dir.join("one.ogg");
    let tone = tone(2);
    let args: Vec<&str> = tone.iter().map(String::as_str).chain(vorbis).collect();
    piped(&ffmpeg, &args, &one);
    assert!(!is_joined(&one), "one stream");
    fs::write(dir.join("cut.ogg"), &fs::read(&one).unwrap()[..40]).unwrap();
    fs::write(dir.join("empty.ogg"), b"").unwrap();
    for name in ["cut.ogg", "empty.ogg", "gone.ogg"] {
        assert!(!is_joined(&dir.join(name)), "{name}");
    }
}

/// A radio's jingle sent first and last, the same file, is one stream by its
/// number, and the song between is there all the same (core local.rs, `joined`:
/// "or its number isn't past those before it"); so is the jingle sent twice.
#[test]
fn an_ogg_that_ends_in_the_stream_it_began_with_is_as_long_as_all_of_it() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("local-jingles");
    for encoder in ["libvorbis", "libopus", "flac"] {
        let [jingle, song] = [6, 20].map(|seconds| {
            let (tone, path) = (tone(seconds), dir.join("one.ogg"));
            let args = tone.iter().map(String::as_str).chain(["-c:a", encoder, "-f", "ogg"]);
            piped(&ffmpeg, &args.collect::<Vec<_>>(), &path);
            fs::read(path).unwrap()
        });
        let path = dir.join(format!("{encoder}.ogg"));
        for (order, length) in [
            (&[&jingle, &song, &jingle][..], 32.0),
            (&[&jingle, &song, &jingle, &song, &jingle], 58.0),
            (&[&song, &jingle, &song], 46.0),
            (&[&jingle, &jingle], 12.0),
            (&[&jingle, &jingle, &jingle], 18.0),
        ] {
            let _ = fs::remove_file(&path);
            fs::write(&path, order.iter().flat_map(|one| one.iter().copied()).collect::<Vec<_>>()).unwrap();
            assert!(is_joined(&path), "{encoder}, {length} s: one stream");
            let said = super::length(&ffmpeg, &path).unwrap();
            // (ffmpeg counts up to a second more for each time Opus follows itself.)
            let more = if encoder == "libopus" && length < 20.0 { 2.0 } else { 0.2 };
            assert!(said > length - 0.2 && said < length + more, "{encoder}: {said} s of {length}");
        }
    }
}

/// An Ogg of one stream, or of some that play at once, isn't joined, however
/// long it is and whatever its pages hold (core local.rs, `joined`: "the pages
/// of each are numbered from there on").
#[test]
fn an_ogg_of_one_song_is_never_joined() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("local-one-song");
    let noise = ["-f", "lavfi", "-i", "anoisesrc=d=40:r=48000:a=0.4"];
    for (name, args) in [
        ("vorbis", &["-c:a", "libvorbis", "-q:a", "9"][..]),
        ("opus", &["-c:a", "libopus", "-b:a", "200k"]),
        ("small-pages", &["-c:a", "libopus", "-page_duration", "20000"]),
        ("flac", &["-c:a", "flac"]),
        ("large-pages", &["-c:a", "flac", "-page_duration", "9000000"]),
        ("at-once", &["-map", "0:a", "-map", "0:a", "-c:a:0", "libvorbis", "-c:a:1", "libopus"]),
    ] {
        let path = dir.join(format!("{name}.ogg"));
        piped(&ffmpeg, &[&noise[..], args, &["-f", "ogg"]].concat(), &path);
        assert!(!is_joined(&path), "{name}");
    }
}

/// A limit: two FLACs without a length, joined, are as long as the last of
/// them. Each packet says its place in its own, and only decoding would tell
/// (core local.rs, `counted`: "undecoded").
#[test]
fn two_flacs_joined_are_as_long_as_the_last() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("local-joined-flac");
    let path = dir.join("both.flac");
    two_joined(&ffmpeg, &["-c:a", "flac", "-f", "flac"], &path);
    let said = length(&ffmpeg, &path).unwrap();
    assert!((said - 12.0).abs() < 0.2, "{said} s, of 30 and 12");
}

/// An MP3 cut short is as long as what's left of it, not as its header says
/// (core local.rs, `GUESSED`: "cut short, it played on in silence").
#[test]
fn an_mp3_cut_short_is_as_long_as_what_is_left() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("local-mp3-cut");
    let path = dir.join("cut.mp3");
    let made = std::process::Command::new(&ffmpeg)
        .args(["-v", "error"])
        .args(tone(30))
        .args(["-c:a", "libmp3lame", "-b:a", "128k"])
        .arg(&path)
        .status();
    assert!(made.unwrap().success());
    let whole = fs::read(&path).unwrap();
    fs::write(&path, &whole[..whole.len() / 3]).unwrap();
    let said = length(&ffmpeg, &path).unwrap();
    assert!((said - 10.0).abs() < 0.3, "{said} s of 10");
}

/// What ffmpeg complains of as it counts isn't kept in memory: of a FLAC whose
/// numbers start again it's several times the file's size (core local.rs,
/// `counted`: "Quiet"). Its length is read all the same.
#[test]
fn a_damaged_files_count_says_nothing() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("local-quiet");
    let path = dir.join("again.flac");
    let small = ["-f", "lavfi", "-i", "anullsrc=r=8000:cl=mono", "-t", "20", "-c:a", "flac", "-frame_size", "16"];
    piped(&ffmpeg, &[&small[..], &["-f", "flac"]].concat(), &path);
    let one = fs::read(&path).unwrap();
    let frames = one.windows(2).position(|w| w == [0xff, 0xf8]).unwrap();
    fs::write(&path, [&one, &one[frames..]].concat()).unwrap();
    let said = std::sync::Arc::new(Mutex::new(None));
    let heard = said.clone();
    let watched = watched(&ffmpeg, &dir, move |_, stderr| {
        *heard.lock().unwrap() = Some(stderr.len());
        true
    });
    let length = length(watched.path(), &path).unwrap();
    assert!((length - 20.0).abs() < 0.2, "{length} s");
    assert_eq!(*said.lock().unwrap(), Some(0), "bytes of complaints in the app's memory");
}

/// A count that fails leaves ffmpeg's own length (core local.rs, `counted`:
/// "None if it can't be read").
#[test]
fn a_count_that_fails_leaves_ffmpegs_length() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("local-count-fails");
    let path = dir.join("a.mp3");
    uncounted_mp3(&ffmpeg, &path);
    let watched = watched(&ffmpeg, &dir, |_, _| false);
    let guess = length(watched.path(), &path).unwrap();
    assert!(guess < 25.0, "{guess} s, not ffmpeg's guess");
    assert_eq!(counted_length(&path), None, "a guess taken for the file's own");
}

/// A file known to be as long as it is keeps that length where it can't be
/// counted in time, not ffmpeg's guess (core local.rs, `length_said`: "`known`
/// taken then").
#[test]
fn a_length_known_before_stands_in_for_a_count_given_up() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("local-length-known");
    let path = dir.join("a.mp3");
    uncounted_mp3(&ffmpeg, &path);
    let failing = watched(&ffmpeg, &dir, |_, _| false);
    let (known, no) = (Some(30.04), AtomicBool::new(false));
    assert_eq!(media_until(failing.path(), &path, known, &no).unwrap().duration, known);
    let counted = media_until(&ffmpeg, &path, Some(12.0), &no).unwrap().duration.unwrap();
    assert!((counted - 30.0).abs() < 0.15, "{counted} s: what's known taken over the count");
}

/// An Ogg of one stream, whose length is right as ffmpeg says it, isn't read
/// through for it (core local.rs, `unsure`: "one stream after another
/// (`is_joined`)").
#[test]
fn an_ogg_of_one_stream_is_not_counted() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("local-one-ogg");
    let path = dir.join("song.ogg");
    let tone = tone(30);
    let args: Vec<&str> = tone.iter().map(String::as_str).chain(["-c:a", "libvorbis", "-f", "ogg"]).collect();
    piped(&ffmpeg, &args, &path);
    let counts = std::sync::Arc::new(AtomicBool::new(false));
    let seen = counts.clone();
    let watched = watched(&ffmpeg, &dir, move |_, _| {
        seen.store(true, Ordering::Relaxed);
        true
    });
    let length = length(watched.path(), &path).unwrap();
    assert!((length - 30.0).abs() < 0.05, "{length} s of 30");
    assert!(!counts.load(Ordering::Relaxed), "all of it was read for its length");
}

/// An add canceled while the file is counted is canceled, not done with
/// ffmpeg's guess (core local.rs, `probe`: "Given up once `cancel` is set
/// (`Canceled`)").
#[test]
fn an_add_canceled_while_its_sound_is_counted_is_canceled() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("local-count-canceled");
    let path = dir.join("a.mp3");
    uncounted_mp3(&ffmpeg, &path);
    let (gate, cancel) = (Gate::new(), AtomicBool::new(false));
    let held = gate.clone();
    let watched = watched(&ffmpeg, &dir, move |run, _| run.hold(&held));
    std::thread::scope(|s| {
        let adding = s.spawn(|| probe(watched.path(), &path, &cancel));
        gate.reached();
        cancel.store(true, Ordering::Relaxed);
        let added = adding.join().unwrap().map(|info| info.duration);
        assert!(added.as_ref().is_err_and(crate::is_canceled), "{added:?}");
    });
}

/// A file on a slow drive is opened with ffmpeg's guess after ten seconds,
/// its count given up (core local.rs, `COUNTING`), and the guess isn't taken
/// for the file's own length (`counted_length`).
#[test]
fn a_file_slow_to_count_is_opened_after_ten_seconds() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("local-count-slow");
    let path = dir.join("a.mp3");
    uncounted_mp3(&ffmpeg, &path);
    let gate = Gate::new();
    let held = gate.clone();
    let watched = watched(&ffmpeg, &dir, move |run, _| run.hold(&held));
    std::thread::scope(|s| {
        let opening = s.spawn(|| length(watched.path(), &path).unwrap());
        gate.reached();
        // (Counted after all, were it still waited for.)
        for _ in 0..200 {
            if opening.is_finished() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        gate.open();
        let said = opening.join().unwrap();
        assert!(said < 25.0, "{said} s: waited for all of the count");
    });
    assert_eq!(counted_length(&path), None, "a guess taken for the file's own");
}

/// A file's length is "as ffmpeg reads it": its details' "Duration" in
/// hours, minutes and seconds, or none where ffmpeg says N/A (core local.rs,
/// `Media::duration`, `probe`).
#[test]
fn a_files_length_is_read_from_its_details() {
    let line = |d: &str| format!("  Duration: {d}, start: 0.000000, bitrate: 1 kb/s\n  Stream #0:0: Audio: aac\n");
    assert_eq!(parse_streams(&line("01:02:03.50")).duration, Some(3723.5));
    assert_eq!(parse_streams(&line("00:00:00.04")).duration, Some(0.04));
    assert_eq!(parse_streams(&line("N/A")).duration, None);
    assert_eq!(parse_streams("  Stream #0:0: Audio: aac\n").duration, None, "no line at all");
}

/// A file's length as `probe` and `media` give it (core local.rs, `probe`,
/// `Media::duration`).
#[test]
fn a_files_length_comes_with_what_it_holds() {
    let pc = Computer::new("local-length");
    let path = pc.file("a.mp4", &Media::video(3723.5));
    assert_eq!(pc.probe(&path).unwrap().duration, Some(3723.5));
    assert_eq!(media(pc.ffmpeg(), &path).unwrap().duration, Some(3723.5));
}

/// "(cover art, an "attached pic", isn't video)" (core local.rs, `probe`'s
/// readers, `Streams::picture`): a song with a cover has sound and no
/// picture, and a file of only a cover has neither, so it's refused.
#[test]
fn cover_art_is_not_a_picture() {
    let song = "  Stream #0:0: Audio: mp3, 44100 Hz, stereo, fltp, 320 kb/s
  Stream #0:1: Video: mjpeg (Baseline), yuvj420p(pc, bt470bg/unknown/unknown), 600x600 [SAR 1:1 DAR 1:1], 90k tbr, 90k tbn (attached pic)";
    let streams = parse_streams(song);
    assert!(streams.audio && !streams.picture);
    let cover = "  Stream #0:0: Video: mjpeg (Baseline), yuvj420p(pc), 600x600, 90k tbr, 90k tbn (attached pic)";
    let streams = parse_streams(cover);
    assert!(!streams.audio && !streams.picture);
}

// ----------------------------------------------- a stream beside another

/// Of a picture and sound read apart, the one ffmpeg found too little of to
/// copy isn't asked for beside the other, which it would refuse to start on
/// (core local.rs, `can_copy`). The lines are its own, of files with no
/// packet of the picture, or none of the sound where it looks.
#[test]
fn a_stream_ffmpeg_cannot_copy_is_not_asked_for_beside_the_other() {
    let of = |picture: &str, sound: &str| {
        let copies = can_copy(&format!(
            "  Stream #0:0[0x100]: Video: h264 ([27][0][0][0] / 0x001B), {picture}, 90k tbn
  Stream #0:1[0x101]: Audio: aac ([15][0][0][0] / 0x000F), {sound}"
        ));
        (copies.picture, copies.sound)
    };
    let picture = "yuv420p(progressive), 64x36 [SAR 1:1 DAR 16:9], 30 fps, 30 tbr";
    assert_eq!(of(picture, "48000 Hz, mono, fltp, 17 kb/s"), (true, true));
    assert_eq!(of("none, 90k tbr", "48000 Hz, mono, fltp, 17 kb/s"), (false, true));
    assert_eq!(of(picture, "0 channels"), (true, false));
}

/// Only an MPEG-TS file has its other stream asked for, and it's looked into
/// once for all its seeks, till it changes (core local.rs, `COPIES`: "so that
/// not each seek in one reads it again").
#[test]
fn an_mpeg_ts_file_is_looked_into_once_till_it_changes() {
    let pc = Computer::new("local-beside");
    let mp4 = pc.file("a.mp4", &Media::video(5.0));
    assert!(picture_beside(pc.ffmpeg(), &mp4).is_empty() && sound_beside(pc.ffmpeg(), &mp4).is_empty());
    assert_eq!(pc.ffmpeg.runs().len(), 0);
    let ts = pc.file("a.ts", &Media::video(5.0));
    for _ in 0..2 {
        assert_eq!(picture_beside(pc.ffmpeg(), &ts), PICTURE_BESIDE);
        assert_eq!(sound_beside(pc.ffmpeg(), &ts), SOUND_BESIDE);
    }
    assert_eq!(pc.ffmpeg.runs().len(), 1);
    Media { audio: None, ..Media::video(5.0) }.write(&ts);
    assert_eq!(picture_beside(pc.ffmpeg(), &ts), PICTURE_BESIDE);
    assert!(sound_beside(pc.ffmpeg(), &ts).is_empty());
}

/// Near its start an ordinary file's sound is sought, not read from the start:
/// ffmpeg is asked where its picture starts, once till the file changes (core
/// local.rs, `STARTS`: "so that not each seek in one asks again"). From the
/// start itself there's nothing to ask.
#[test]
fn where_a_files_picture_starts_is_asked_once_till_it_changes() {
    let pc = Computer::new("local-picture-starts");
    let file = pc.file("a.mp4", &Media::video(60.0));
    let from = |at| crate::audio::from_the_start(pc.ffmpeg(), &file, at);
    assert_eq!(from(0.0).as_deref(), Some(""));
    assert_eq!(from(LATE_PICTURE), None);
    assert_eq!(pc.ffmpeg.runs().len(), 0);
    for at in [0.5, 5.0, 9.9] {
        assert_eq!(from(at), None, "from {at}");
    }
    assert_eq!(pc.ffmpeg.runs().len(), 1);
    // (Of another length too: written so soon it can have the same time.)
    pc.file("a.mp4", &Media { audio: None, ..Media::video(60.0) });
    assert_eq!(from(5.0), None);
    assert_eq!(pc.ffmpeg.runs().len(), 2);
}

/// An ffmpeg the system ended, or that couldn't be started, hasn't said where
/// the picture starts, nor what it can copy: asked again, it does, not "none"
/// till the file changes (core local.rs `ended`).
#[test]
fn what_an_ffmpeg_that_crashed_didnt_say_is_asked_again() {
    let dir = crate::TempDir::new("local-crashed");
    let file = dir.join("a.ts");
    Media::video(60.0).write(&file);
    let program = dir.join("bin/ffmpeg");
    assert_eq!(picture_starts(&program, &file), LATE_PICTURE, "none there");
    let crashing = crate::testkit::tools::fake(&program, |run| run.crashes());
    assert_eq!(picture_starts(&program, &file), LATE_PICTURE);
    assert_eq!(copies(&program, &file), Copies::default());
    drop(crashing);
    let works = Ffmpeg::at(&program);
    assert_eq!(picture_starts(works.path(), &file), 0.0);
    assert_eq!(copies(works.path(), &file), Copies { picture: true, sound: true });
}

/// A file's picture starts at its first keyframe, "`LATE_PICTURE` where ffmpeg
/// finds none by then, as in a file of sound alone" (core local.rs,
/// `picture_starts`), its cover being no picture. Made with ffmpeg.
#[test]
fn a_picture_starts_at_its_first_keyframe() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("local-picture-late");
    let starts = |name: &str, args: &[&str]| {
        let path = dir.join(name);
        let made = std::process::Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=duration=14"])
            .args(["-f", "lavfi", "-i", "color=black:s=64x36:r=30:d=14"])
            .args(args)
            .arg(&path)
            .status();
        assert!(made.is_ok_and(|s| s.success()), "{name}");
        picture_starts(&ffmpeg, &path)
    };
    let video = ["-c:v", "mpeg4", "-c:a", "aac", "-vf"];
    let late = |at| [&video[..], &[at]].concat();
    for name in ["late.mp4", "late.mkv", "late.ts"] {
        let at = starts(name, &late("trim=start=3.5"));
        assert!((at - 3.5).abs() < 0.05, "{name}: {at}");
    }
    assert!(starts("ordinary.mp4", &late("null")) < 0.05);
    for name in ["later.mp4", "later.mkv", "later.ts"] {
        assert_eq!(starts(name, &late("trim=start=12")), LATE_PICTURE, "{name}");
    }
    // Half a second of sound, and then nothing till the picture: however fast
    // ffmpeg reads, that's the last sound it has seen ("an MPEG-TS file's
    // picture that's over `JUMP` after the last sound seen is pulled back").
    let hush = [&late("trim=start=12")[..], &["-af", "aselect=lt(t\\,0.5)+gte(t\\,12)"]].concat();
    assert_eq!(starts("hush.ts", &hush), LATE_PICTURE);
    let cover = ["-map", "0:a", "-map", "1:v", "-frames:v", "1", "-c:v", "mjpeg", "-disposition:v", "attached_pic"];
    assert_eq!(starts("cover.mp3", &cover), LATE_PICTURE);
}

// ----------------------------------------------------------------- codecs

/// "The codecs of `path`'s first video and audio streams, as ffmpeg names
/// them" (core local.rs, `codecs`), as the fake ffmpeg is asked.
#[test]
fn a_files_codecs_are_its_pictures_and_sounds_as_ffmpeg_names_them() {
    let pc = Computer::new("local-codecs");
    let film = pc.file("film.mp4", &Media::video(3.0));
    let streams = codecs(pc.ffmpeg(), &film).unwrap();
    assert_eq!((streams.video.as_deref(), streams.audio.as_deref()), (Some("h264"), Some("aac")));
    let mut vp9 = Media::video(3.0);
    vp9.video = Some(Video { codec: "vp9".into(), ..vp9.video.clone().unwrap() });
    vp9.audio = Some("opus".into());
    let streams = codecs(pc.ffmpeg(), &pc.file("film.webm", &vp9)).unwrap();
    assert_eq!((streams.video.as_deref(), streams.audio.as_deref()), (Some("vp9"), Some("opus")));
}

/// A file of sound alone, or of a picture alone, has no codec of the other
/// kind (core local.rs, `codecs`).
#[test]
fn a_file_of_sound_alone_has_no_video_codec_and_a_mute_one_no_audio_codec() {
    let pc = Computer::new("local-codecs-alone");
    let song = codecs(pc.ffmpeg(), &pc.file("song.m4a", &Media::sound(3.0))).unwrap();
    assert_eq!((song.video, song.audio.as_deref()), (None, Some("aac")));
    let mute = codecs(pc.ffmpeg(), &pc.file("mute.mp4", &Media { audio: None, ..Media::video(3.0) })).unwrap();
    assert_eq!((mute.video.as_deref(), mute.audio), (Some("h264"), None));
}

/// "(cover art, an "attached pic", isn't video)" (core local.rs, `codecs`).
#[test]
fn cover_art_has_no_video_codec() {
    let song = "  Stream #0:0: Audio: mp3, 44100 Hz, stereo, fltp, 128 kb/s
  Stream #0:1: Video: mjpeg (Baseline), yuvj420p, 600x600, 90k tbr, 90k tbn (attached pic)
";
    let streams = parse_codecs(song);
    assert_eq!((streams.video, streams.audio.as_deref()), (None, Some("mp3")));
}

/// "The codecs of `path`'s first video and audio streams" (core local.rs,
/// `codecs`): a second stream of a kind isn't asked, and a codec's name ends
/// at the space, comma or bracket after it.
#[test]
fn a_files_codec_is_that_of_its_first_stream_of_a_kind_named_to_its_end() {
    let details = "  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p, 320x240, 25 fps
  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706D), 44100 Hz, stereo, fltp
  Stream #0:2: Video: hevc, yuv420p, 320x240, 25 fps
  Stream #0:3: Audio: opus, 48000 Hz, stereo, fltp
";
    let streams = parse_codecs(details);
    assert_eq!((streams.video.as_deref(), streams.audio.as_deref()), (Some("h264"), Some("aac")));
    let bare = parse_codecs("  Stream #0:0: Video: vp9, yuv420p(tv), 64x64\n  Stream #0:1: Audio: vorbis, 44100 Hz\n");
    assert_eq!((bare.video.as_deref(), bare.audio.as_deref()), (Some("vp9"), Some("vorbis")));
    let none = parse_codecs("Input #0, wav, from 'a.wav':\n  Duration: 00:00:01.00\n");
    assert_eq!((none.video, none.audio), (None, None));
}

// ------------------------------------------------------------- frame rate

/// "The frame rate of `path`'s first video stream, as ffmpeg reads it; None
/// for sound alone" (core local.rs, `frame_rate`).
#[test]
fn a_videos_frame_rate_is_read_and_sound_alone_has_none() {
    let pc = Computer::new("local-rate");
    let mut film = Media::video(3.0);
    film.video.as_mut().unwrap().fps = 25.0;
    assert_eq!(frame_rate(pc.ffmpeg(), &pc.file("film.mp4", &film)).unwrap(), Some(25.0));
    assert_eq!(frame_rate(pc.ffmpeg(), &pc.file("song.m4a", &Media::sound(3.0))).unwrap(), None);
}

/// "The exact rate behind ffmpeg's two decimals: 23.98, 29.97 and 59.94 are
/// 24000/1001, 30000/1001 and 60000/1001" (core local.rs, `exact_rate`);
/// CHANGELOG.md, 0.5.0 Fixes: "Videos at 23.976, 29.97 or 59.94 frames a
/// second showed one frame twice every few minutes, and stepping frame by
/// frame drifted."
#[test]
fn a_rate_ffmpeg_shows_as_two_decimals_is_read_as_the_exact_one() {
    let rate = |shown: &str| parse_frame_rate(&format!("  Stream #0:0: Video: h264, yuv420p, 1280x720, {shown} fps"));
    assert_eq!(rate("23.98"), Some(24000.0 / 1001.0));
    assert_eq!(rate("29.97"), Some(30000.0 / 1001.0));
    assert_eq!(rate("59.94"), Some(60000.0 / 1001.0));
    assert_eq!(rate("119.88"), Some(120000.0 / 1001.0));
    assert_eq!(rate("23.976"), Some(24000.0 / 1001.0), "ffmpeg's own three decimals");
    assert_eq!(rate("239.76"), Some(240000.0 / 1001.0));
    assert_eq!(rate("299.7"), Some(300000.0 / 1001.0), "a fast camera's");
}

/// A rate that isn't one of those is kept as it's shown (core local.rs,
/// `exact_rate`: only "23.98, 29.97 and 59.94" are the 1001 rates).
#[test]
fn a_rate_that_isnt_a_1001_one_is_kept_as_shown() {
    let rate = |shown: &str| parse_frame_rate(&format!("  Stream #0:0: Video: h264, yuv420p, 1280x720, {shown} fps"));
    for shown in [12.5, 24.0, 25.0, 30.0, 50.0, 60.0, 29.5, 15.0, 144.0] {
        assert_eq!(rate(&shown.to_string()), Some(shown), "{shown}");
    }
}

/// "Rates ffmpeg shows as "120k" are a timebase, not a picture rate: unknown"
/// (core local.rs, `parse_frame_rate`); neither is none or zero one. The line
/// with "1k" is ffmpeg 7.1's of a WebM recorded at about 30 frames a second,
/// their times uneven, as browsers record a screen.
#[test]
fn a_timebase_or_a_zero_is_not_a_frame_rate() {
    let line = |shown: &str| format!("  Stream #0:0: Video: h264, yuv420p, 1280x720, {shown} fps");
    assert_eq!(parse_frame_rate(&line("120k")), None);
    let recorded = "  Stream #0:0: Video: vp8, yuv420p(tv, progressive), 160x120, SAR 1:1 DAR 4:3, \
                    1k fps, 1k tbr, 1k tbn\n";
    assert_eq!(parse_frame_rate(recorded), None, "about 30 a second");
    assert_eq!(parse_frame_rate(&line("0")), None);
    assert_eq!(parse_frame_rate("  Stream #0:0: Video: h264, yuv420p, 1280x720, 3000 kb/s\n"), None, "no rate shown");
}

/// "The frame rate of `path`'s first video stream" (core local.rs,
/// `frame_rate`): found whatever streams come before it, a sound's included.
#[test]
fn a_frame_rate_is_found_after_a_sound_that_comes_first() {
    let details = "  Stream #0:0: Audio: aac (LC), 48000 Hz, stereo, fltp, 128 kb/s
  Stream #0:1: Video: h264 (High), yuv420p(tv, bt709), 1280x720, 25 fps, 25 tbr, 1k tbn
";
    assert_eq!(parse_frame_rate(details), Some(25.0));
}

/// "(cover art, an "attached pic", isn't video)" (core local.rs,
/// `codecs`): its rate isn't a rate of the file's picture either.
#[test]
fn cover_art_has_no_frame_rate() {
    let song = "  Stream #0:0: Audio: mp3, 44100 Hz, stereo, fltp, 128 kb/s
  Stream #0:1: Video: mjpeg (Baseline), yuvj420p, 600x600, 25 fps, 90k tbr, 90k tbn (attached pic)
";
    assert_eq!(parse_frame_rate(song), None);
}

// ------------------------------------------------------------ what's in it

/// "What's in a media file, for putting it in a sequence" (core local.rs,
/// `Media`, `media`): the picture's size, rate and colour, the sound, the
/// length, as the fake ffmpeg is asked.
#[test]
fn a_file_holds_its_picture_its_sound_and_its_length() {
    let pc = Computer::new("local-holds");
    let mut film = Media::video(10.0);
    let video = film.video.as_mut().unwrap();
    (video.width, video.height, video.fps) = (1280, 720, 25.0);
    let held = media(pc.ffmpeg(), &pc.file("film.mp4", &film)).unwrap();
    let colour = Colour { matrix: Matrix::Bt709, full_range: false };
    assert_eq!(held.picture, Some(Picture { width: 1280, height: 720, turned: false, fps: 25.0, colour }));
    assert!(held.audio);
    assert_eq!(held.duration, Some(10.0));
}

/// "if it has a picture" (core local.rs, `Media::picture`): sound alone has
/// none, and a picture alone has no sound.
#[test]
fn sound_alone_holds_no_picture_and_a_mute_video_no_sound() {
    let pc = Computer::new("local-holds-alone");
    let song = media(pc.ffmpeg(), &pc.file("song.m4a", &Media::sound(4.0))).unwrap();
    assert_eq!((song.picture, song.audio), (None, true));
    let mute = media(pc.ffmpeg(), &pc.file("mute.mp4", &Media { audio: None, ..Media::video(4.0) })).unwrap();
    assert!(mute.picture.is_some() && !mute.audio);
}

/// "Its first video stream's size and frame rate" (core local.rs,
/// `Media::picture`): the size is the stream's, not another number with an x
/// in it, and its rate the exact one.
#[test]
fn a_pictures_size_is_its_streams_and_its_rate_the_exact_one() {
    let details = "  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p(tv, bt709, progressive), 1920x1080 [SAR 1:1 DAR 16:9], 5000 kb/s, 29.97 fps, 29.97 tbr, 30k tbn (default)
  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706D), 48000 Hz, stereo, fltp, 192 kb/s (default)";
    let held = parse_media(details);
    let colour = Colour { matrix: Matrix::Bt709, full_range: false };
    assert_eq!(held.picture, Some(Picture { width: 1920, height: 1080, turned: false, fps: 30000.0 / 1001.0, colour }));
    assert!(held.audio);
}

/// A picture's size is "as shown: a phone's upright video, stored on its side
/// with a display matrix saying so, is taller than wide" (core local.rs,
/// `Picture`), whichever way it's turned and however ffmpeg names the matrix
/// (7 and 9 differ); a half turn, a mirroring and a slant keep the size.
#[test]
fn a_picture_with_a_display_matrix_has_the_size_it_shows_at() {
    let held = |matrix: &str| {
        let details = format!(
            "  Stream #0:0[0x1](und): Video: hevc (Main) (hvc1 / 0x31637668), yuv420p(tv, bt709), 1920x1080, 9000 kb/s, 30 fps, 30 tbr, 600 tbn (default)
      Metadata:
        handler_name    : Core Media Video
{matrix}  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706D), 48000 Hz, stereo, fltp, 192 kb/s (default)
"
        );
        let media = parse_media(&details);
        assert!(media.audio);
        media.picture.map(|p| (p.width, p.height, p.turned))
    };
    let said =
        |name: &str, turn: &str| held(&format!("      Side data:\n        {name}: rotation of {turn} degrees\n"));
    assert_eq!(held(""), Some((1920, 1080, false)), "none");
    for name in ["displaymatrix", "Display Matrix"] {
        for turn in ["90.00", "-90.00"] {
            assert_eq!(said(name, turn), Some((1080, 1920, true)), "{name}: {turn}");
        }
        for turn in ["180.00", "-180.00", "-0.00", "45.00"] {
            assert_eq!(said(name, turn), Some((1920, 1080, true)), "{name}: {turn}");
        }
    }
}

/// Only its own display matrix turns a picture (core local.rs, `parse_media`:
/// "What's said of the stream follows it, to the next one").
#[test]
fn another_streams_display_matrix_turns_no_picture() {
    let details = "  Stream #0:0: Video: h264 (High), yuv420p(tv, bt709), 1280x720, 25 fps, 25 tbr, 1k tbn
  Stream #0:1: Video: h264 (High), yuv420p(tv, bt709), 640x360, 25 fps, 25 tbr, 1k tbn
      Side data:
        displaymatrix: rotation of 90.00 degrees
";
    let picture = parse_media(details).picture.unwrap();
    assert_eq!((picture.width, picture.height, picture.turned), (1280, 720, false));
}

/// "Its first video stream's size and frame rate" (core local.rs,
/// `Media::picture`): found whatever streams come before it, a sound's included.
#[test]
fn a_picture_is_found_after_a_sound_that_comes_first() {
    let details = "  Stream #0:0: Audio: aac (LC), 48000 Hz, stereo, fltp, 128 kb/s
  Stream #0:1: Video: h264 (High), yuv420p(tv, bt709), 1280x720, 25 fps, 25 tbr, 1k tbn
";
    let held = parse_media(details);
    let colour = Colour { matrix: Matrix::Bt709, full_range: false };
    assert_eq!(held.picture, Some(Picture { width: 1280, height: 720, turned: false, fps: 25.0, colour }));
    assert!(held.audio);
}

/// "(cover art, an "attached pic", isn't video)" (core local.rs, `codecs`):
/// a song with a cover holds sound and no picture.
#[test]
fn a_song_with_a_cover_holds_sound_and_no_picture() {
    let song = "  Stream #0:0: Audio: mp3, 44100 Hz, stereo, fltp, 320 kb/s
  Stream #0:1: Video: mjpeg (Baseline), yuvj420p(pc, bt470bg/unknown/unknown), 600x600 [SAR 1:1 DAR 1:1], 90k tbr, 90k tbn (attached pic)";
    assert_eq!(parse_media(song), super::Media { picture: None, steady: None, audio: true, duration: None });
}

/// "The rate a video stream's `line` gives as its frames' own ... where the one
/// it gives for the whole file is lower and none a file is made at", but not 120
/// (core local.rs, `steady_rate`): what ffmpeg says of a screen recording that
/// mostly stands still, of a phone's video that went from 24 frames to 30, and
/// of interlaced video.
#[test]
fn a_rate_is_steady_where_the_files_own_is_an_average() {
    let steady = |rates: &str| {
        let line =
            format!("  Stream #0:0: Video: h264 (High), yuv420p(progressive), 1080x1920, 812 kb/s, {rates}, 90k tbn");
        parse_media(&line).steady
    };
    assert_eq!(steady("4.50 fps, 30 tbr"), Some(30.0));
    assert_eq!(steady("58.27 fps, 59.94 tbr"), Some(60000.0 / 1001.0));
    assert_eq!(steady("29.70 fps, 120 tbr"), None);
    assert_eq!(steady("25 fps, 50 tbr"), None);
}

/// A cover in a Matroska section of a podcast is a stream like any other,
/// with no "(attached pic)" but no rate a video has either: it isn't the
/// file's picture, its codec or its rate (core local.rs, `is_cover`), so the
/// podcast is sound alone. A camera's Motion JPEG, which has a rate, is video.
#[test]
fn a_cover_copied_as_a_stream_is_no_picture_and_motion_jpeg_is() {
    for codec in ["mjpeg (Progressive), yuvj444p(pc, bt470bg/unknown/unknown)", "png, rgb24(pc, gbr/unknown/unknown)"] {
        let podcast = format!(
            "  Duration: 00:30:00.00, start: 0.000000, bitrate: 130 kb/s
  Stream #0:0: Audio: mp3 (mp3float), 44100 Hz, stereo, fltp, 128 kb/s (default)
  Stream #0:1: Video: {codec}, 800x800 [SAR 72:72 DAR 1:1], 30k fps, 1k tbr, 1k tbn (default)"
        );
        assert_eq!(
            parse_media(&podcast),
            super::Media { picture: None, steady: None, audio: true, duration: Some(1800.0) }
        );
        let streams = parse_codecs(&podcast);
        assert_eq!((streams.video, streams.audio.as_deref()), (None, Some("mp3")));
        assert_eq!(parse_frame_rate(&podcast), None);
        assert!(!parse_streams(&podcast).picture);
    }
    let camera = "  Stream #0:0: Video: mjpeg (Baseline) (MJPG / 0x47504A4D), yuvj422p(pc, bt470bg/unknown/unknown), 1280x720, 30 fps, 30 tbr, 30 tbn
  Stream #0:1: Audio: pcm_s16le, 48000 Hz, mono, s16, 768 kb/s";
    assert_eq!(parse_media(camera).picture.map(|p| (p.width, p.height, p.fps)), Some((1280, 720, 30.0)));
    assert_eq!(parse_codecs(camera).video.as_deref(), Some("mjpeg"));
}

// ----------------------------------------------------------------- colour

fn colour_of(format: &str) -> Colour {
    Colour::of(&format!("  Stream #0:0: Video: h264 (High) (avc1 / 0x31637661), {format}, 1920x1080, 30 fps"))
}

fn limited(matrix: Matrix) -> Colour {
    Colour { matrix, full_range: false }
}

fn full(matrix: Matrix) -> Colour {
    Colour { matrix, full_range: true }
}

/// "What a stream that declares nothing is read as: limited BT.601, as
/// ffmpeg's own conversion to RGB reads it" (core local.rs, `Colour::UNTAGGED`).
#[test]
fn a_stream_that_declares_nothing_reads_as_limited_bt601() {
    assert_eq!(Colour::UNTAGGED, limited(Matrix::Bt601));
    assert_eq!(colour_of("yuv420p"), Colour::UNTAGGED);
    assert_eq!(colour_of("yuv420p(progressive)"), Colour::UNTAGGED);
    assert_eq!(colour_of("yuv420p(tv, progressive)"), Colour::UNTAGGED);
    assert_eq!(Colour::of("  Stream #0:0: Video: h264"), Colour::UNTAGGED, "no pixel format at all");
}

/// "the matrix its stream declares" (core local.rs, `Colour`): BT.709, BT.2020
/// (either of its two forms), and BT.601 for the rest.
#[test]
fn the_matrix_a_stream_declares_is_the_one_used() {
    assert_eq!(colour_of("yuv420p(tv, bt709, progressive)"), limited(Matrix::Bt709));
    assert_eq!(colour_of("yuv420p10le(tv, bt2020nc/bt2020/smpte2084)"), limited(Matrix::Bt2020));
    assert_eq!(colour_of("yuv420p10le(tv, bt2020c/bt2020/smpte2084)"), limited(Matrix::Bt2020));
    assert_eq!(colour_of("yuv420p(tv, smpte170m/unknown/unknown, progressive)"), limited(Matrix::Bt601));
    assert_eq!(colour_of("yuv420p(tv, bt470bg/unknown/unknown)"), limited(Matrix::Bt601));
}

/// "the first of three slashed is the matrix" (core local.rs, `Colour::of`):
/// the primaries and transfer after it don't count.
#[test]
fn only_the_first_of_the_three_slashed_tags_is_the_matrix() {
    assert_eq!(colour_of("yuv420p(tv, unknown/bt709/bt709)"), Colour::UNTAGGED);
    assert_eq!(colour_of("yuv420p(tv, smpte170m/bt709/bt709)"), limited(Matrix::Bt601));
    assert_eq!(colour_of("yuv420p(tv, bt709/unknown/unknown)"), limited(Matrix::Bt709));
}

/// "whether its values take the full 0-255 (JPEG's, "pc") or the limited
/// 16-235 of video ("tv")" (core local.rs, `Colour`): a "pc" tag, or a JPEG's
/// own pixel format, is full range.
#[test]
fn a_pc_tag_or_a_jpeg_format_is_full_range_and_a_tv_tag_limited() {
    assert_eq!(colour_of("yuv420p(pc)"), full(Matrix::Bt601));
    assert_eq!(colour_of("yuvj420p(pc, bt709/unknown/unknown, progressive)"), full(Matrix::Bt709));
    assert_eq!(colour_of("yuvj420p(progressive)"), full(Matrix::Bt601), "a JPEG format is full range");
    assert_eq!(colour_of("yuvj444p"), full(Matrix::Bt601));
    assert_eq!(colour_of("yuv420p(tv, bt709)"), limited(Matrix::Bt709));
}

/// "most files say how their colours are meant in the picture itself, which
/// ffmpeg reads with those alone" (core local.rs, `media`): BT.709 said there
/// is found in every container, and a picture that says nothing is untagged,
/// as the real ffmpeg prints them to the app. Skipped where it isn't
/// installed, or has no x264.
#[test]
fn the_colours_a_picture_says_are_read_from_any_container() {
    let Ok(ffmpeg) = which::which("ffmpeg") else { return };
    let dir = crate::TempDir::new("local-colours");
    let mut made = 0;
    for (said, colour) in [("colormatrix=bt709", limited(Matrix::Bt709)), ("", Colour::UNTAGGED)] {
        for ext in ["mp4", "mov", "mkv", "ts", "flv"] {
            let video = dir.join(format!("{}{made}.{ext}", said.len()));
            let ok = std::process::Command::new(&ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=c=red:d=1:s=160x90"])
                .args(["-pix_fmt", "yuv420p", "-c:v", "libx264", "-x264-params", said])
                .arg(&video)
                .status();
            if !ok.unwrap().success() {
                eprintln!("skipped: this ffmpeg lacks x264");
                return;
            }
            made += 1;
            assert_eq!(media(&ffmpeg, &video).unwrap().picture.map(|p| p.colour), Some(colour), "{ext}, {said:?}");
        }
    }
}

/// "An RGB stream (a PNG's "rgb24(pc, gbr/…)") is turned into YUV by ffmpeg
/// with BT.601" (core local.rs, `Colour::of`).
#[test]
fn an_rgb_stream_is_read_with_the_bt601_matrix() {
    assert_eq!(colour_of("rgb24(pc, gbr/unknown/unknown, progressive)").matrix, Matrix::Bt601);
    assert_eq!(colour_of("rgb24(pc, gbr/bt709/bt709)").matrix, Matrix::Bt601, "gbr isn't a matrix to use");
}

/// A stream line's fields are split at the commas not in brackets, so a
/// pixel format's own commas stay in it (core local.rs, `fields`).
#[test]
fn a_pixel_formats_own_commas_dont_split_it() {
    let line =
        "  Stream #0:0: Video: h264 (High), yuv420p(tv, bt709, progressive), 1920x1080 [SAR 1:1 DAR 16:9], 30 fps";
    let fields: Vec<&str> = fields(line).collect();
    assert_eq!(fields, ["h264 (High)", "yuv420p(tv, bt709, progressive)", "1920x1080 [SAR 1:1 DAR 16:9]", "30 fps"]);
}

// ----------------------------------------------------------------- frames

/// "The frame showing at `time` seconds into `path`, as a JPEG" (core
/// local.rs, `frame`), here from the fake ffmpeg.
#[test]
fn a_frame_comes_as_a_jpeg() {
    let pc = Computer::new("local-frame");
    let path = pc.file("film.mp4", &Media::video(60.0));
    let jpeg = frame(pc.ffmpeg(), &path, 12.0, 160).unwrap();
    assert!(jpeg.starts_with(&[0xff, 0xd8]), "a JPEG");
}

/// A frame can't be read of sound alone, or of a file ffmpeg can't read, and
/// the error says so (core local.rs, `frame`: "ffmpeg couldn't read a frame").
#[test]
fn sound_alone_and_a_broken_file_have_no_frame() {
    let pc = Computer::new("local-frame-none");
    let song = pc.file("song.m4a", &Media::sound(60.0));
    let message = frame(pc.ffmpeg(), &song, 1.0, 160).unwrap_err().to_string();
    assert!(message.starts_with("ffmpeg couldn't read a frame:"), "{message}");
    let broken = pc.dir.join("broken.mp4");
    fs::write(&broken, b"nothing").unwrap();
    let message = frame(pc.ffmpeg(), &broken, 1.0, 160).unwrap_err().to_string();
    assert!(message.starts_with("ffmpeg couldn't read a frame:"), "{message}");
}

/// The width of a JPEG, from its start-of-frame marker.
fn jpeg_width(jpeg: &[u8]) -> u16 {
    let at = jpeg.windows(2).position(|w| w[0] == 0xff && (0xc0..=0xc2).contains(&w[1])).expect("a frame header");
    u16::from_be_bytes([jpeg[at + 7], jpeg[at + 8]])
}

/// "as a JPEG `width` pixels wide" (core local.rs, `frame`), read by the real
/// ffmpeg: the fake's picture is the same whatever it's asked.
#[test]
fn a_frame_is_as_wide_as_asked() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("local-frame-width");
    let video = dir.join("clip.mp4");
    let made = std::process::Command::new(&ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc=d=2:s=160x90"])
        .arg(&video)
        .status()
        .unwrap();
    assert!(made.success());
    assert_eq!(jpeg_width(&frame(&ffmpeg, &video, 1.0, 80).unwrap()), 80);
    assert_eq!(jpeg_width(&frame(&ffmpeg, &video, 0.0, 40).unwrap()), 40);
}

/// A time past a video's end has no frame, and the error says so (core
/// local.rs, `frame`: "ffmpeg couldn't read a frame"), where ffmpeg itself
/// exits well with nothing written. The real ffmpeg: the fake gives a frame
/// at any time.
#[test]
fn a_time_past_the_end_has_no_frame() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("local-frame-past");
    let video = dir.join("clip.mp4");
    let made = std::process::Command::new(&ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc=d=2:s=160x90"])
        .arg(&video)
        .status()
        .unwrap();
    assert!(made.success());
    let message = frame(&ffmpeg, &video, 50.0, 80).unwrap_err().to_string();
    assert!(message.starts_with("ffmpeg couldn't read a frame:"), "{message}");
}

/// "`SEEK_BACK` in an MPEG-TS file, `lead` in any other" (core local.rs,
/// `read_back`), which is, "just before a keyframe with an open GOP", "a few
/// frames' time" (`lead`): only an MP4 or MOV file has an index that says so.
/// One changed since is read again.
#[test]
fn a_file_is_read_from_further_back_only_where_its_index_says() {
    let dir = crate::TempDir::new("local-lead");
    let open = crate::mp4::tests::open_gop();
    let of = |name: &str, bytes: &[u8]| {
        fs::write(dir.join(name), bytes).unwrap();
        read_back(&dir.join(name), 0.8)
    };
    for name in ["a.mp4", "a.m4v", "a.MOV"] {
        // It's gone to 0.133 s before, and "to a millisecond before" that.
        let back = of(name, &open);
        assert!((back - (0.8 - 400.0 / 600.0 + 0.001)).abs() < 1e-9, "{name}: {back}");
        assert_eq!(read_back(&dir.join(name), 0.8), back, "{name}, the second time");
    }
    assert_eq!(of("a.mkv", &open), 0.0);
    assert_eq!(of("a.ts", &open), SEEK_BACK);
    assert_eq!(of("a.mp4", b"another file"), 0.0, "changed since");
    assert_eq!(read_back(Path::new("http://127.0.0.1:4000/t/footage/7-1450-61450"), 0.8), 0.0);
}

/// "in a picture that stands still up to one, as long as it has stood" (core
/// local.rs, `lead`), and for no other time in the file: seeks elsewhere in it
/// took seconds longer, and those in the still still showed what comes after.
#[test]
fn only_a_time_in_a_long_still_is_read_from_before_it() {
    let dir = crate::TempDir::new("local-still");
    let still = dir.join("still.mp4");
    // Its last keyframe is gone to at 0.667 s, and shows at 4.667.
    fs::write(&still, crate::mp4::tests::waiting(4 * 600)).unwrap();
    let ms = |time: f64| (lead(&still, time) * 1000.0).round();
    assert_eq!([0.0, 0.5, 0.665, 4.667, 5.0].map(ms), [0.0; 5]);
    assert_eq!([0.667, 1.0, 3.0, 4.6].map(ms), [1.0, 334.0, 2334.0, 3934.0]);
}

/// "There ffmpeg is told that the seconds are the file's own" (core
/// local.rs, `seek`): a section's, kept or read through the app's server as
/// it downloads, and no other file's: not one of the user's named like a
/// section (footage.rs, `is_footage`), nor one in the footage folder that
/// isn't.
#[test]
fn only_a_section_is_sought_by_its_own_timestamps() {
    let told = |path: &str| seek(Path::new(path), 2.5) == ["-ss", "2.500000", "-seek_timestamp", "1"];
    let served = "http://127.0.0.1:4000/t/footage/7-1450-61450";
    for section in ["/data/footage/7-1450-61450.mkv", "/data/footage/7-0-600000.mkv", served] {
        assert!(told(section), "{section}");
    }
    let plain = |path: &Path| assert_eq!(seek(path, 2.5), ["-ss", "2.500000"], "{}", path.display());
    for other in ["/videos/7-0-600000.mkv", "7-0-600000.mkv", "/footage/videos/7-0-600000.mkv"] {
        plain(Path::new(other));
    }
    for other in ["clip.mkv", "2024-10-15.mkv", "7-0-600000.ts", "7-1450-61450.mp4", "07-1450-61450.mkv"] {
        plain(&Path::new("/data/footage").join(other));
    }
}

// -------------------------------------------- where a .ts file is read from

/// A packet: its stream (0 is the picture), its time, and its flags as
/// ffmpeg lists them.
type Listed = (usize, f64, &'static str);

const KEY: &str = "";
/// A keyframe with a piece of it lost.
const DAMAGED: &str = ", F=0x3";
const PLAIN: &str = ", F=0x0";

/// A picture's packets each half second, the first a keyframe and then each
/// 2 s.
fn picture(from: f64, to: f64) -> Vec<Listed> {
    let flags = |n: usize| if n.is_multiple_of(4) { KEY } else { PLAIN };
    (0..=((to - from) * 2.0) as usize).map(|n| (0, from + n as f64 / 2.0, flags(n))).collect()
}

fn sound(from: f64, to: f64) -> Vec<Listed> {
    picture(from, to).into_iter().map(|(_, at, _)| (1, at, KEY)).collect()
}

/// A picture's `n` packets at times that stand still at 14 s, a tick apart.
fn standing(n: i32) -> Vec<Listed> {
    (1..=n).map(|n| (0, 14.0 + n as f64 / 90_000.0, if n == 1 { KEY } else { PLAIN })).collect()
}

/// `packets`, each `lasts` seconds long, as ffmpeg lists them.
fn listed(packets: &[Vec<Listed>], lasts: f64) -> Vec<Packet> {
    let mut packets: Vec<Listed> = packets.concat();
    packets.sort_by(|a, b| a.1.total_cmp(&b.1));
    let ticks = |t: f64| (t * 90_000.0).round() as i64;
    let mut text = "#software: Lavf61.7.103\n#tb 0: 1/90000\n#media_type 0: video\n#tb 1: 1/90000\n".to_string();
    for &(stream, at, flags) in &packets {
        text += &format!("{stream}, {0:10}, {0:10}, {1:8},     2110, 0x9d1c3a5e{flags}\n", ticks(at), ticks(lasts));
    }
    let read = parse_packets(&text);
    assert_eq!(read.len(), packets.len());
    read
}

/// `last_jump` of `packets`, to the millisecond.
fn jump(packets: &[Vec<Listed>], start: f64) -> Option<(f64, bool)> {
    let found = last_jump(&listed(packets, 0.5), start);
    found.map(|(at, keyed)| ((at * 1000.0).round() / 1000.0, keyed))
}

/// "`CUT_BACK` before it, or only from the last jump in the file's times
/// where that's nearer" (`read_from`).
#[test]
fn a_ts_file_is_read_from_its_last_jump_on() {
    assert_eq!(jump(&[picture(8.0, 20.0)], 20.0), None);
    // Up to ten seconds on is a pause, which ffmpeg leaves in; more is a jump.
    assert_eq!(jump(&[picture(10.0, 14.0), picture(23.0, 26.0)], 26.0), None);
    assert_eq!(jump(&[picture(10.0, 14.0), picture(45.0, 46.0)], 46.0), Some((45.0, true)));
    let two = [picture(10.0, 14.0), picture(45.0, 47.0), picture(60.0, 61.0)];
    assert_eq!(jump(&two, 61.0), Some((60.0, true)));
    // A jump after the start is no matter: ffmpeg reads on across it.
    assert_eq!(jump(&two, 47.0), Some((45.0, true)));
    // A step back: times that stand still till they've caught up.
    assert_eq!(jump(&[picture(10.0, 14.0), standing(6), picture(15.0, 17.0)], 17.0), Some((14.0, true)));
    let overlap = listed(&[picture(10.0, 14.0), standing(2), picture(15.0, 17.0)], 0.02);
    assert_eq!(last_jump(&overlap, 17.0), None);
}

/// "The jump is the whole file's, or the picture's: the sound alone can stop,
/// or step back, where the picture has no keyframe" (`last_jump`).
#[test]
fn the_sound_s_own_jump_is_none_to_read_a_file_from() {
    assert_eq!(jump(&[picture(30.0, 47.0), sound(30.0, 31.0), sound(46.0, 47.0)], 47.0), None);
    let back: Vec<_> = standing(6).into_iter().map(|(_, at, _)| (1, at, KEY)).collect();
    assert_eq!(jump(&[picture(10.0, 17.0), sound(10.0, 14.0), back, sound(15.0, 17.0)], 17.0), None);
    // The picture's own is one, while the sound goes on.
    let still = [sound(30.0, 47.0), picture(30.0, 31.0), picture(46.0, 47.0)];
    assert_eq!(jump(&still, 47.0), Some((46.0, true)));
    // Both jump: from the first of the two, or the picture where it's as good
    // as with the sound.
    let before = [picture(10.0, 14.0), sound(10.0, 14.0), sound(45.0, 48.0)];
    assert_eq!(jump(&[before.concat(), picture(46.5, 48.0)], 48.0), Some((45.0, true)));
    assert_eq!(jump(&[before.concat(), picture(45.1, 48.0)], 48.0), Some((45.1, true)));
    assert_eq!(jump(&before, 46.0), Some((45.0, true)));
}

/// "Whether the picture has a keyframe since, or hasn't come back yet"
/// (`last_jump`).
#[test]
fn a_jump_s_first_keyframe_says_whether_a_file_can_be_read_from_it() {
    let until_key = [picture(10.0, 14.0), standing(6), vec![(0, 15.0, PLAIN), (0, 15.5, PLAIN)]];
    assert_eq!(jump(&until_key, 15.5), Some((14.0, false)));
    for key in [KEY, DAMAGED] {
        let keyed = [until_key.concat(), vec![(0, 16.0, key), (0, 16.5, PLAIN)]];
        assert_eq!(jump(&keyed, 16.5), Some((14.0, true)));
        assert_eq!(jump(&keyed, 15.9), Some((14.0, false)));
    }
}

/// "A `start` well inside a jump … is read from where the player reads it"
/// (`read_from`).
#[test]
fn a_time_well_inside_a_jump_is_one_a_pause_can_t_reach() {
    let read = listed(&[picture(12.0, 15.0), picture(45.0, 46.0)], 0.5);
    for (start, inside) in [(14.0, false), (24.9, false), (25.1, true), (44.9, true), (45.1, false)] {
        assert_eq!(well_inside_a_jump(&read, start), inside, "{start}");
    }
    assert!(well_inside_a_jump(&[], 60.0));
}

/// "Whether the sound stops for about `JUMP` or longer while the picture goes
/// on" (`hushed`).
#[test]
fn a_hush_is_the_sound_s_alone() {
    let hush = |packets: &[Vec<Listed>]| hushed(&listed(packets, 0.5));
    assert!(hush(&[picture(0.0, 20.0), sound(0.0, 2.0), sound(13.0, 20.0)]));
    // It needn't come back.
    assert!(hush(&[picture(0.0, 20.0), sound(0.0, 2.0)]));
    assert!(!hush(&[picture(0.0, 20.0), sound(0.0, 8.0), sound(12.0, 20.0)]));
    assert!(!hush(&[picture(0.0, 20.0), sound(0.0, 20.0)]));
    assert!(!hush(&[picture(0.0, 20.0)]), "no sound at all");
}

/// "What its picture leaves out there too. While that goes on, it's a hush"
/// (`jumped`), whatever's left out before the stretch or after it.
#[test]
fn a_jump_is_what_the_picture_leaves_out_too() {
    let out = |packets: &[Vec<Listed>], from, to| left_out(&listed(packets, 0.5), from, to);
    let both = [picture(0.0, 15.0), picture(45.0, 50.0)];
    assert_eq!(out(&both, 14.0, 45.5), Some(29.5));
    assert_eq!(out(&both, 20.0, 45.0), Some(25.0), "read from inside the jump");
    assert_eq!(out(&both, 45.0, 60.0), Some(0.0), "the jump is before it");
    assert_eq!(out(&[picture(0.0, 20.0)], 2.0, 13.0), Some(0.0));
    assert_eq!(out(&[picture(0.0, 8.0), picture(17.0, 20.0)], 2.0, 17.0), Some(0.0), "a pause");
    assert_eq!(out(&[picture(0.0, 8.0)], 2.0, 30.0), Some(21.5), "the picture has ended");
    assert_eq!(out(&[], 2.0, 13.0), None);
}

/// "Given up once `cancel` is set" (`read_from`).
#[test]
fn a_file_read_for_a_clip_can_be_given_up() {
    let here = Computer::new("local-given-up");
    let ts = here.file("vod.ts", &Media::video(60.0));
    let err = read_from(here.ffmpeg(), &ts, 20.0, 40.0, &AtomicBool::new(true)).unwrap_err();
    assert!(crate::is_canceled(&err), "{err:#}");
}

/// "Refused where the file has nothing to show there" (`read_from`).
#[test]
fn a_clip_of_nothing_is_refused_in_words() {
    let here = Computer::new("local-nothing");
    let ts = here.file("vod.ts", &Media::video(60.0));
    let never = AtomicBool::new(false);
    let from = |start, end| read_from(here.ffmpeg(), &ts, start, end, &never).unwrap().at;
    // (A clip is asked for from a moment before its start: `clips::cut`.)
    for (start, said) in [(60.5, "1:00"), (75.0, "1:15"), (74.9995, "1:15")] {
        let err = read_from(here.ffmpeg(), &ts, start, start + 2.0, &never).unwrap_err().to_string();
        assert!(err.starts_with(&format!("There's nothing to see or hear at {said} in ")), "{err}");
    }
    assert_eq!(from(59.0, 75.0), 47.0);
    assert_eq!(from(4.0, 5.0), 0.0);
}

// ------------------------------------------------------- inside a folder

/// "Whether `path` is inside `dir`, such as a file in the app's own data
/// folder" (core local.rs, `is_inside`).
#[test]
fn a_file_in_a_folder_or_below_it_is_inside() {
    let dir = crate::TempDir::new("local-inside");
    let data = dir.join("data");
    fs::create_dir_all(data.join("a/b")).unwrap();
    for name in ["x.mp4", "a/x.mp4", "a/b/x.mp4"] {
        fs::write(data.join(name), b"x").unwrap();
        assert!(is_inside(&data.join(name), &data), "{name}");
    }
}

/// A file beside the folder isn't inside it, nor is one whose folder's name
/// only starts with the folder's, nor one reached by climbing out of it
/// (core local.rs, `is_inside`).
#[test]
fn a_file_beside_a_folder_or_reached_by_climbing_out_of_it_isnt_inside() {
    let dir = crate::TempDir::new("local-outside");
    let data = dir.join("data");
    fs::create_dir_all(&data).unwrap();
    fs::create_dir_all(dir.join("data2")).unwrap();
    fs::write(dir.join("x.mp4"), b"x").unwrap();
    fs::write(dir.join("data2/x.mp4"), b"x").unwrap();
    assert!(!is_inside(&dir.join("x.mp4"), &data));
    assert!(!is_inside(&dir.join("data2/x.mp4"), &data), "a longer name isn't inside");
    assert!(!is_inside(&data.join("../x.mp4"), &data), "climbs out");
    assert!(is_inside(&dir.join("data2/../data"), &data), "comes back in");
}

/// A path or a folder that isn't there isn't inside anything (core local.rs,
/// `is_inside`).
#[test]
fn a_file_or_a_folder_that_isnt_there_is_not_inside() {
    let dir = crate::TempDir::new("local-inside-gone");
    fs::write(dir.join("x.mp4"), b"x").unwrap();
    assert!(!is_inside(&dir.join("gone.mp4"), &dir));
    assert!(!is_inside(&dir.join("x.mp4"), &dir.join("gone")));
}

/// A link out of the folder leads where it leads (core local.rs, `is_inside`:
/// the app's own data folder holds what it holds, not what it points to).
#[cfg(unix)]
#[test]
fn a_link_out_of_a_folder_isnt_inside_it() {
    let dir = crate::TempDir::new("local-inside-link");
    let data = dir.join("data");
    fs::create_dir_all(&data).unwrap();
    fs::write(dir.join("outside.mp4"), b"x").unwrap();
    std::os::unix::fs::symlink(dir.join("outside.mp4"), data.join("alias.mp4")).unwrap();
    assert!(!is_inside(&data.join("alias.mp4"), &data));
}

// ----------------------------------------------------------------- source

/// "A local VOD's file, if it's still where it was added" (core local.rs,
/// `source`).
#[test]
fn a_file_still_where_it_was_added_is_its_source() {
    let dir = crate::TempDir::new("local-source");
    let path = dir.join("a.mp4");
    fs::write(&path, b"x").unwrap();
    assert_eq!(source(path.to_str().unwrap()).unwrap(), path);
}

/// A file that has gone, or been replaced by a folder, says where it was
/// (core local.rs, `source`: "The file is no longer at …").
#[test]
fn a_file_that_went_says_where_it_was() {
    let dir = crate::TempDir::new("local-source-gone");
    let gone = dir.join("gone.mp4");
    let message = source(gone.to_str().unwrap()).unwrap_err().to_string();
    assert_eq!(message, format!("The file is no longer at {}.", tools::shown(&gone)));
    let folder = dir.join("folder.mp4");
    fs::create_dir(&folder).unwrap();
    assert!(source(folder.to_str().unwrap()).unwrap_err().to_string().starts_with("The file is no longer at"));
}

// -------------------------------------------------------------- real files

/// The real ffmpeg's details read as the fake's do: a check of the fake
/// against it. Skipped where ffmpeg isn't installed.
#[test]
fn the_real_ffmpegs_details_read_as_the_fakes_do() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("local-real");
    let make = |name: &str, args: &[&str]| {
        let out = dir.join(name);
        let ok = std::process::Command::new(&ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(args)
            .arg(&out)
            .status()
            .unwrap()
            .success();
        assert!(ok, "ffmpeg couldn't make {name}");
        out
    };
    let video =
        make("clip.mp4", &["-f", "lavfi", "-i", "testsrc=d=2:s=160x90", "-f", "lavfi", "-i", "sine=d=2", "-shortest"]);
    let silent = make("silent.mp4", &["-f", "lavfi", "-i", "testsrc=d=1:s=160x90"]);
    let song = make("song.wav", &["-f", "lavfi", "-i", "sine=d=1"]);
    let film = make("film.mkv", &["-f", "lavfi", "-i", "testsrc=d=1:s=160x90:r=24000/1001"]);

    let info = probe(&ffmpeg, &video, &AtomicBool::new(false)).unwrap();
    assert_eq!((info.platform.as_str(), info.title.as_str()), (PLATFORM, "clip"));
    assert!((info.duration.unwrap() - 2.0).abs() < 0.2, "{:?}", info.duration);
    assert!(probe(&ffmpeg, &silent, &AtomicBool::new(false)).is_ok(), "a video without sound");
    assert!(probe(&ffmpeg, &song, &AtomicBool::new(false)).is_ok(), "sound alone");
    assert_eq!(frame_rate(&ffmpeg, &video).unwrap(), Some(25.0));
    assert_eq!(frame_rate(&ffmpeg, &film).unwrap(), Some(24000.0 / 1001.0));
    assert_eq!(frame_rate(&ffmpeg, &song).unwrap(), None);
    let held = media(&ffmpeg, &video).unwrap();
    assert_eq!(held.picture.map(|p| (p.width, p.height)), Some((160, 90)));
    assert!(held.audio);
    let streams = codecs(&ffmpeg, &video).unwrap();
    assert_eq!((streams.video.as_deref(), streams.audio.as_deref()), (Some("h264"), Some("aac")));

    for whole in [&video, &silent, &film] {
        assert!(!ends_early(whole).unwrap(), "{} is whole", whole.display());
        let cut = dir.join(format!("cut {}", whole.file_name().unwrap().to_string_lossy()));
        let bytes = fs::read(whole).unwrap();
        fs::write(&cut, &bytes[..bytes.len() - 100]).unwrap();
        assert!(ends_early(&cut).unwrap(), "{} is cut", whole.display());
    }

    let broken = dir.join("broken.mp4");
    fs::write(&broken, b"not a video at all").unwrap();
    // As ffmpeg says it of each, so that no other try would read it (`Unreadable`).
    let (cut, empty) = (dir.join("cut.mkv"), dir.join("empty.ts"));
    fs::write(&cut, [0x1A, 0x45, 0xDF, 0xA3, 0xA3, 0x42]).unwrap();
    fs::write(&empty, b"").unwrap();
    for file in [&broken, &cut, &empty] {
        let refused = probe(&ffmpeg, file, &AtomicBool::new(false)).expect_err("refused");
        assert!(refused.to_string().contains("can't be read. It may be damaged"), "{refused:#}");
        assert!(refused.is::<Unreadable>(), "{} might be read another time", file.display());
        let found = codecs_until(&ffmpeg, file, &AtomicBool::new(false)).unwrap();
        assert!(found.video.is_none() && found.audio.is_none(), "{}: {found:?}", file.display());
    }
    // A file that's well, but can't be opened just now, isn't one of them.
    // (As root it can be, and is read.)
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&video, fs::Permissions::from_mode(0o0)).unwrap();
        let look = codecs_until(&ffmpeg, &video, &AtomicBool::new(false));
        assert!(look.is_err() || look.is_ok_and(|found| found.video.is_some()), "taken for one with nothing in it");
    }
}
