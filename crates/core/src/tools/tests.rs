use super::*;

/// Whether the launcher's child writes into `dir`, which had `had` files
/// (within `testkit::WAIT`). Not a fixed wait: macOS checks a program the
/// first time it runs, and on the Mac runner a script just written took
/// about 750 ms to start.
#[cfg(unix)]
fn writes(dir: &Path, had: usize) -> bool {
    let until = std::time::Instant::now() + crate::testkit::WAIT;
    while std::fs::read_dir(dir).unwrap().count() <= had {
        if std::time::Instant::now() > until {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    true
}

/// What quitting stops: a tracked launcher and its child, and nothing
/// that isn't tracked (CHANGELOG.md, 0.4.0 Fixes: "Quitting left downloads
/// and transcription running."; tools.rs `stop_tracked`).
#[cfg(unix)]
#[test]
fn stop_tracked_stops_what_quitting_would_leave_running() {
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::TempDir::new("stop-tracked");
    let script = dir.join("launcher");
    std::fs::write(&script, "#!/bin/sh\n(i=0; while true; do i=$((i+1)); : > \"$1/f$i\"; sleep 0.05; done) &\nwait\n")
        .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (tracked_out, other_out) = (dir.join("tracked"), dir.join("other"));
    std::fs::create_dir_all(&tracked_out).unwrap();
    std::fs::create_dir_all(&other_out).unwrap();
    let mut child = command(&script).arg(&tracked_out).spawn().unwrap();
    let guard = track(&child);
    let mut other = command(&script).arg(&other_out).spawn().unwrap();
    assert!(writes(&tracked_out, 0) && writes(&other_out, 0), "they were writing");
    let id = child.id();
    stop_in(&TRACKED, |tracked| tracked == id, false);
    let _ = child.wait();
    let written = std::fs::read_dir(&tracked_out).unwrap().count();
    // A fixed wait, as nothing must come: what's stopped is gone by now, so a
    // slow computer can only hide a child that ran on, never fail this.
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(std::fs::read_dir(&tracked_out).unwrap().count(), written, "it and its child stopped");
    let before = std::fs::read_dir(&other_out).unwrap().count();
    assert!(writes(&other_out, before), "what isn't tracked runs on");
    kill_tree(&mut other);
    drop(guard);
}

/// A process started as the app quits: spawned before `stop_tracked`
/// ran and tracked after it (or started by a job after it). It stops
/// too, rather than running on after the app.
#[cfg(unix)]
#[test]
fn what_is_tracked_once_quitting_began_stops_too() {
    static REGISTRY: std::sync::Mutex<Registry> = std::sync::Mutex::new(Registry::new());
    let mut child = command(Path::new("/bin/sh")).args(["-c", "sleep 30"]).spawn().unwrap();
    stop_in(&REGISTRY, |_| true, true);
    let guard = track_in(&REGISTRY, &child);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let stopped = loop {
        match child.try_wait().unwrap() {
            Some(_) => break true,
            None if std::time::Instant::now() > until => break false,
            None => std::thread::sleep(std::time::Duration::from_millis(20)),
        }
    };
    if !stopped {
        kill_tree(&mut child);
    }
    drop(guard);
    assert!(stopped, "it ran on after quitting began");
}

/// A process its owner doesn't wait for as the app quits (the player's
/// decoder, held by a player that's never dropped): once stopped it's a
/// zombie till then, which mustn't hold the quit up.
#[cfg(unix)]
#[test]
fn quitting_doesnt_wait_for_a_stopped_process_no_one_waits_for() {
    static REGISTRY: std::sync::Mutex<Registry> = std::sync::Mutex::new(Registry::new());
    let mut child = command(Path::new("/bin/sh")).args(["-c", "sleep 30"]).spawn().unwrap();
    let guard = track_in(&REGISTRY, &child);
    let began = std::time::Instant::now();
    stop_in(&REGISTRY, |_| true, true);
    let took = began.elapsed();
    let _ = child.wait();
    drop(guard);
    assert!(took < std::time::Duration::from_millis(500), "the quit waited {took:?} for it");
}

/// On Windows what's tracked ends with the app however that ends (tools.rs
/// `track`): at once, with nothing of `stop_tracked` run, as an update's
/// installer ends it. An encode doesn't run on with its file held, which the
/// same encode at the next start would fail on.
#[cfg(windows)]
#[test]
fn what_is_tracked_ends_with_an_app_that_ends_at_once() {
    use std::os::windows::fs::OpenOptionsExt;
    use std::time::{Duration, Instant};
    // This test runs itself twice more: as the app, which starts the encode
    // and ends, and as the encode, which holds its file till it's ended.
    const NAME: &str = "tools::tests::what_is_tracked_ends_with_an_app_that_ends_at_once";
    const ROLE: &str = "VODSCRIBE_TEST_ROLE";
    const FILE: &str = "VODSCRIBE_TEST_FILE";
    let run = |role: &str, file: &Path| {
        let mut run = command(&std::env::current_exe().unwrap());
        run.args(["--exact", NAME]).env(ROLE, role).env(FILE, file);
        run.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        run
    };
    // As ffmpeg has the file it writes: no one else may open it meanwhile.
    let hold = |file: &Path| std::fs::File::options().write(true).share_mode(0).open(file);
    let until = |done: &dyn Fn() -> bool| {
        let end = Instant::now() + Duration::from_secs(20);
        while !done() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        done()
    };
    let (role, file) = (std::env::var(ROLE).unwrap_or_default(), std::env::var_os(FILE).map(PathBuf::from));
    match (role.as_str(), file) {
        ("encode", Some(file)) => {
            let held = std::cell::OnceCell::new();
            assert!(until(&|| held.get().is_some() || hold(&file).is_ok_and(|f| held.set(f).is_ok())));
            std::thread::sleep(Duration::from_secs(60));
        }
        ("app", Some(file)) => {
            let encode = run("encode", &file).spawn().unwrap();
            let _tracked = track(&encode);
            let begun = until(&|| hold(&file).is_err());
            std::process::exit(if begun { 0 } else { 1 });
        }
        _ => {
            let dir = crate::TempDir::new("ends-at-once");
            let file = dir.join("1.mp4.part");
            std::fs::write(&file, b"").unwrap();
            assert!(run("app", &file).status().unwrap().success(), "the encode didn't begin");
            assert!(until(&|| hold(&file).is_ok()), "the encode ran on after the app");
        }
    }
}

/// Like the managed yt-dlp: a launcher whose child does the work. Once
/// stopped, nothing more is written (tools.rs `kill_tree`: "Stops `child`
/// and everything it started").
#[cfg(unix)]
#[test]
fn kill_tree_stops_the_child_too() {
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::TempDir::new("kill-tree");
    let script = dir.join("launcher");
    // The child writes a new file every 50 ms; the launcher waits on it.
    std::fs::write(&script, "#!/bin/sh\n(i=0; while true; do i=$((i+1)); : > \"$1/f$i\"; sleep 0.05; done) &\nwait\n")
        .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let mut child = command(&script).arg(&out).spawn().unwrap();
    assert!(writes(&out, 0), "the child was writing");
    kill_tree(&mut child);
    let written = std::fs::read_dir(&out).unwrap().count();
    // A fixed wait, as in `stop_tracked_stops_what_quitting_would_leave_running`.
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), written, "nothing written once stopped");
}

/// tools.rs `send_lines`: "Bytes that aren't UTF-8 (a program writing in
/// Windows' code page) are replaced rather than ending the stream."
#[test]
fn lines_survive_bytes_that_arent_utf8() {
    // "C:\\Users\\Jürgen" as Windows-1252 writes it, then a normal line.
    let input: &[u8] = b"C:\\Users\\J\xfcrgen\\a.m4a\r\nnext\n";
    let (tx, rx) = std::sync::mpsc::channel();
    send_lines(input, tx).join().unwrap();
    let lines: Vec<String> = rx.iter().collect();
    assert_eq!(lines, ["C:\\Users\\J\u{fffd}rgen\\a.m4a", "next"]);
}

/// A program's errors are kept where a byte of them isn't UTF-8 (a file's
/// name in Latin-1, a message in Windows' code page): the message said
/// nothing of why (tools.rs `drain`: "replaced, as in `send_lines`").
#[test]
fn errors_survive_bytes_that_arent_utf8() {
    let errors: &[u8] = b"/videos/J\xfcrgen.mp4: No space left on device\n";
    assert_eq!(drain(errors).join().unwrap(), "/videos/J\u{fffd}rgen.mp4: No space left on device\n");
}

/// A tool's error lines, as a message gives them: the last that aren't
/// blank, the home folder written `~` (tools.rs `last_lines`; CHANGELOG.md,
/// 0.4.0 Fixes: "Error messages showed your home folder's full path.").
#[test]
fn keeps_the_last_non_blank_lines() {
    assert_eq!(last_lines("a\nb\n\nc\n  \n", 2), "b\nc");
    assert_eq!(last_lines("", 3), "");
    let home = std::env::home_dir().unwrap().display().to_string();
    let error = format!("{home}/Videos/a.mp4.part: No space left on device");
    assert_eq!(last_lines(&error, 1), format!("~{}Videos/a.mp4.part: No space left on device", "/"));
}

/// A file ffmpeg couldn't read to its end is told from one that's damaged,
/// which is read as far as it goes, and from one read whole (tools.rs
/// `cut_off`: "any counts but the one for a damaged file").
#[test]
fn a_read_that_failed_is_told_from_a_damaged_files_end() {
    let fails = [
        "[in#0/matroska,webm @ 0x55] [error] Error during demuxing: Input/output error\n",
        "[aac @ 0x55] a line of another\n[in#0/mpegts @ 0x55] Error during demuxing: I/O error\r\n",
        "[in#0/mpegts @ 0000] Error during demuxing: Permission denied\n",
        "/media/usb/talk.wav: Input/output error\n",
    ];
    assert!(fails.iter().all(|said| cut_off(said)));
    let reads = [
        "",
        "[in#0/avi @ 0x55] Error during demuxing: Invalid data found when processing input\r\n",
        "[aist#0:1/aac @ 0x55] Error submitting packet to decoder: Invalid data found when processing input\n",
    ];
    assert!(!reads.iter().any(|said| cut_off(said)));
}

/// Another path that has the home folder's text in it is told as it is: a
/// neighbour's folder, a copy on another disk (tools.rs `hide_home`: "where a
/// path begins with it, not in another's").
#[test]
fn only_a_path_that_begins_with_the_home_folder_is_shortened() {
    let home = std::env::home_dir().unwrap().display().to_string();
    let home = home.trim_end_matches(['/', '\\']);
    for other in [
        format!("{home}a/a.mp4: Invalid data"),
        format!("{home}-old/a.mp4: Invalid data"),
        format!("{home}.bak/a.mp4: Invalid data"),
        format!("/mnt/backup{home}/a.mp4: Invalid data"),
    ] {
        assert_eq!(hide_home(&other), other);
    }
    for (said, told) in [
        (format!("'{home}/a.mp4' and {home}/b.mp4"), "'~/a.mp4' and ~/b.mp4"),
        (format!("file:{home}/a.mp4, file://{home}/a.mp4"), "file:~/a.mp4, file://~/a.mp4"),
        (format!("Can't write in {home}."), "Can't write in ~."),
        (format!("{home}: Permission denied"), "~: Permission denied"),
        (format!("/mnt/backup{home}/a.mp4 to {home}/a.mp4"), format!("/mnt/backup{home}/a.mp4 to ~/a.mp4").as_str()),
    ] {
        assert_eq!(hide_home(&said), told);
    }
}

/// Installs the latest release into $VODSCRIBE_TEST_BIN_DIR, then again (a no-op).
#[test]
#[ignore]
fn installs_verified_yt_dlp() {
    let _for_real = crate::testkit::net::for_real();
    let dir = PathBuf::from(std::env::var("VODSCRIBE_TEST_BIN_DIR").expect("set VODSCRIBE_TEST_BIN_DIR"));
    let (path, changed) = install_yt_dlp(&dir, &AtomicBool::new(false), |_| {}).unwrap();
    assert!(changed && path.is_file());
    assert!(!install_yt_dlp(&dir, &AtomicBool::new(false), |_| {}).unwrap().1);
    assert!(update_yt_dlp(&dir, |_| {}).unwrap().contains("is up to date"));
}

/// The release published 2026.08.19: its checksum list and signature. A
/// list changed after it was signed is refused, as is one with no entry
/// for this computer's yt-dlp (tools.rs `install_yt_dlp`: "verified
/// against the release's checksum list, which must carry the yt-dlp
/// signing key's signature").
#[test]
fn verifies_signed_checksums() {
    let sums = include_bytes!("../../tests/data/yt-dlp-SHA2-256SUMS");
    let sig = include_bytes!("../../tests/data/yt-dlp-SHA2-256SUMS.sig");
    let hash = signed_sha256(sums, sig, "yt-dlp_linux").unwrap();
    assert_eq!(hash, "58162f9bfdc27458ea47bfcb311cf47028f17d8154a8bf7d689861d46399230a");
    let mut tampered = sums.to_vec();
    tampered[0] ^= 1;
    assert!(signed_sha256(&tampered, sig, "yt-dlp_linux").is_err());
    assert!(signed_sha256(sums, sig, "yt-dlp_nonexistent").is_err());
}

/// CHANGELOG.md, 0.4.0 Fixes: "Error messages showed your home folder's
/// full path." (tools.rs `shown`).
#[test]
fn paths_in_messages_hide_the_home_folder() {
    let home = std::env::home_dir().unwrap();
    assert_eq!(shown(&home), "~");
    assert_eq!(
        shown(home.join("Videos").join("a.mp4")),
        Path::new("~").join("Videos").join("a.mp4").display().to_string()
    );
    let elsewhere = if cfg!(windows) { Path::new(r"D:\clips\a.mp4") } else { Path::new("/mnt/clips/a.mp4") };
    assert_eq!(shown(elsewhere), elsewhere.display().to_string());
}

/// tools.rs `encoder_names`: "after its line of dashes, an encoder a line,
/// its flags and then its name. None without that line."
#[test]
fn reads_ffmpegs_list_of_encoders() {
    let listed = "Encoders:\n V..... = Video\n A..... = Audio\n ------\n \
        V....D libx264              libx264 H.264 / AVC (codec h264)\n \
        VFS... prores_ks            Apple ProRes (iCodec Pro) (codec prores)\n \
        A....D aac                  AAC (Advanced Audio Coding)\n";
    let names: Vec<_> = encoder_names(listed).unwrap().into_iter().collect();
    assert_eq!(names, ["aac", "libx264", "prores_ks"]);
    assert_eq!(encoder_names("Unrecognized option 'encoders'.\n"), None, "not a list");
}

/// tools.rs `has_subfile`: "a name a line after "Input:", up to "Output:"."
#[test]
fn reads_whether_ffmpeg_reads_parts_of_a_file() {
    let listed = |read: &str, write: &str| format!("Supported file protocols:\nInput:\n{read}Output:\n{write}");
    assert!(has_subfile(&listed("  file\n  subfile\n", "  file\n")));
    assert!(has_subfile(&listed("  file\n  subfile\n", "").replace('\n', "\r\n")));
    assert!(!has_subfile(&listed("  file\n", "  subfile\n")));
    assert!(!has_subfile("Unrecognized option 'protocols'.\n"));
}

/// tools.rs `reads_parts`: "one that can't say is taken to".
#[test]
fn an_ffmpeg_that_cannot_say_is_taken_to_read_parts() {
    let dir = crate::TempDir::new("tools-no-answer");
    let path = dir.join("ffmpeg");
    fs::write(&path, "not a program").unwrap();
    assert!(reads_parts(&path));
}

/// An ffmpeg that doesn't list its encoders in time is stopped and taken
/// as unable to say, holding up no other ffmpeg meanwhile; what it said
/// (nothing) isn't kept, so it's asked again.
#[cfg(unix)]
#[test]
fn an_ffmpeg_slow_to_list_its_encoders_holds_up_no_other_and_is_asked_again() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};
    let dir = std::env::temp_dir().join(format!("vodscribe-encoders-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let script = |name: &str, body: &str| {
        let path = dir.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    };
    let list = "echo ' ------'; echo ' V....D libx264  libx264 H.264'";
    let (begun, quick) = (dir.join("begun"), dir.join("quick"));
    let slow = script(
        "ffmpeg-slow",
        &format!("if [ -f '{}' ]; then {list}; exit 0; fi\ntouch '{}'\nsleep 30", quick.display(), begun.display()),
    );
    let other = script("ffmpeg-other", list);
    let asked = std::thread::spawn({
        let slow = slow.clone();
        move || (encoders_within(&slow, Duration::from_secs(2)), Instant::now())
    });
    let waited = Instant::now();
    while !begun.exists() {
        assert!(waited.elapsed() < Duration::from_secs(5), "the slow one never began");
        std::thread::sleep(Duration::from_millis(10));
    }
    let other_asked = Instant::now();
    assert!(encoders_within(&other, Duration::from_secs(2)).is_some_and(|l| l.contains("libx264")));
    assert!(other_asked.elapsed() < Duration::from_secs(1), "waited {:?} on the slow one", other_asked.elapsed());
    let (answer, ended) = asked.join().unwrap();
    assert_eq!(answer, None, "stopped, it can't say");
    assert!(ended - waited < Duration::from_secs(5), "not stopped at its time: {:?}", ended - waited);
    fs::write(&quick, "").unwrap();
    assert!(encoders_within(&slow, Duration::from_secs(2)).is_some(), "asked again, the same file");
    let _ = fs::remove_dir_all(&dir);
}

/// An ffmpeg that fails as it lists its encoders can't say, whatever it
/// wrote first, and is asked again.
#[cfg(unix)]
#[test]
fn an_ffmpeg_that_fails_listing_its_encoders_cant_say_and_is_asked_again() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;
    let dir = std::env::temp_dir().join(format!("vodscribe-encoders-failed-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let (ran, path) = (dir.join("ran"), dir.join("ffmpeg"));
    let body = format!("echo x >> '{}'\necho ' ------'; echo ' V....D libx264  libx264 H.264'\nexit 1", ran.display());
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(encoders_within(&path, Duration::from_secs(5)), None);
    assert_eq!(encoders_within(&path, Duration::from_secs(5)), None);
    assert_eq!(fs::read_to_string(&ran).unwrap().lines().count(), 2, "asked again");
    let _ = fs::remove_dir_all(&dir);
}

// Finding the programs, and installing yt-dlp.

use crate::testkit::tools::{Fake, Run, fake, path_for};
use crate::testkit::{Gate, Net};

/// A program `name` in `dir` that a PATH lookup takes: an executable file.
fn program(dir: &Path, name: &str) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    let path = dir.join(format!("{name}{EXE}"));
    fs::write(&path, b"").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

/// A computer in `dir`: the app's own programs in `bin`, and the system's
/// on a PATH of `system` alone.
fn computer(dir: &Path) -> (PathBuf, PathBuf) {
    let (bin, system) = (dir.join("bin"), dir.join("system"));
    fs::create_dir_all(&bin).unwrap();
    path_for(&bin, std::slice::from_ref(&system));
    (bin, system)
}

/// The yt-dlp VODscribe downloaded is used over one the system has, and
/// the system's when it has none of its own (tools.rs `find_yt_dlp`:
/// "Prefers the managed yt-dlp; a system install is often too stale for
/// YouTube.").
#[test]
fn its_own_yt_dlp_is_used_before_the_systems() {
    let dir = crate::TempDir::new("find-yt-dlp");
    let (bin, system) = computer(&dir);
    assert!(find_yt_dlp(&bin).is_none(), "neither");
    let systems = program(&system, "yt-dlp");
    assert_eq!(find_yt_dlp(&bin).unwrap().path, systems);
    let own = program(&bin, "yt-dlp");
    assert_eq!(own, managed_yt_dlp(&bin));
    assert_eq!(find_yt_dlp(&bin).unwrap().path, own);
}

/// VODscribe's own ffmpeg, else the system's, and which it is (tools.rs
/// `find_ffmpeg`: "VODscribe's own ffmpeg in `bin_dir`, else the system's
/// on PATH"; `own_ffmpeg`).
#[test]
fn its_own_ffmpeg_is_used_before_the_systems_and_said_to_be_its_own() {
    let dir = crate::TempDir::new("find-ffmpeg");
    let (bin, system) = computer(&dir);
    assert_eq!(find_ffmpeg(&bin), None);
    let systems = program(&system, "ffmpeg");
    assert_eq!(find_ffmpeg(&bin), Some(systems.clone()));
    assert!(!own_ffmpeg(&bin, &systems));
    let own = program(&bin, "ffmpeg");
    assert_eq!(find_ffmpeg(&bin), Some(own.clone()));
    assert!(own_ffmpeg(&bin, &own));
}

/// An ffmpeg or yt-dlp installed as a snap doesn't count: it's shut out of
/// the library's folder, so setup said it had one and nothing worked (tools.rs
/// `is_snap`: "It can't open anything in a hidden folder of the user's").
/// Another, further along the PATH, does.
#[cfg(target_os = "linux")]
#[test]
fn a_snaps_ffmpeg_and_yt_dlp_are_passed_over() {
    let dir = crate::TempDir::new("find-snap");
    let (bin, snaps, system) = (dir.join("bin"), dir.join("snap/bin"), dir.join("usr/bin"));
    let snap = program(&system, "snap");
    fs::create_dir_all(&snaps).unwrap();
    for name in ["ffmpeg", "yt-dlp"] {
        std::os::unix::fs::symlink(&snap, snaps.join(name)).unwrap();
    }
    path_for(&bin, &[snaps, system.clone()]);
    assert_eq!(find_ffmpeg(&bin), None);
    assert!(find_yt_dlp(&bin).is_none());
    let (ffmpeg, yt_dlp) = (program(&system, "ffmpeg"), program(&system, "yt-dlp"));
    assert_eq!(find_ffmpeg(&bin), Some(ffmpeg));
    assert_eq!(find_yt_dlp(&bin).unwrap().path, yt_dlp);
}

/// A program `name` in `dir` a PATH lookup takes (`program`), which says it's
/// `version`.
fn runtime(dir: &Path, name: &str, version: &'static str) -> Fake {
    fake(program(dir, name), move |run| {
        run.out(&format!("{version}\n"));
        if run.args() == ["--version"] { 0 } else { 1 }
    })
}

/// Whether an ffmpeg checks who it reads https from is by its own word, as
/// versions 9.0.1 and 7.1.6 give it, and one built without https (tools.rs
/// `verifies_tls`).
#[test]
fn an_ffmpeg_says_itself_whether_it_checks_certificates() {
    let help = |verify: &str| {
        format!(
            "tls AVOptions:\n  -ca_file           <string>     ED......... Certificate Authority database file\n\
             {verify}  -listen            <int>        ED......... Listen for incoming connections (from 0 to 1) (default 0)\n"
        )
    };
    let nine = "  -tls_verify        <boolean>    ED......... Verify the peer certificate (default true)\n";
    let seven = "  -tls_verify        <int>        ED......... Verify the peer certificate (from 0 to 1) (default 0)\n";
    assert!(verifies_tls(&help(nine)));
    assert!(!verifies_tls(&help(seven)));
    assert!(!verifies_tls(&help("")) && !verifies_tls("Unknown protocol 'tls'.\n"));
}

/// A site's streams are read by the system's ffmpeg only if it checks who it
/// reads from, which versions before 9 don't; else by VODscribe's own,
/// downloaded if it isn't here (tools.rs `ffmpeg_for_links`).
#[test]
fn a_sites_streams_are_read_by_an_ffmpeg_that_checks_certificates() {
    let dir = crate::TempDir::new("ffmpeg-for-links");
    let (bin, system) = computer(&dir);
    let systems = crate::testkit::Ffmpeg::at(system.join(format!("ffmpeg{EXE}")));
    let net = Net::new();
    net.serves(crate::deps::ffmpeg().unwrap().url, b"not ffmpeg".to_vec());
    let for_links = || ffmpeg_for_links(&bin, systems.path(), &AtomicBool::new(false), &|_| {});
    assert_eq!(for_links().unwrap(), systems.path());
    systems.trusts_anyone();
    // Its own is asked for, and held to its pin.
    let error = format!("{:#}", for_links().unwrap_err());
    assert!(error.contains("A download ended before it was whole"), "{error}");
    let own = program(&bin, "ffmpeg");
    assert_eq!(for_links().unwrap(), own);
}

/// yt-dlp is given a JavaScript runtime for YouTube: Deno, else Node, else
/// Bun, VODscribe's own before the system's (tools.rs `find_js_runtime`:
/// "yt-dlp solves YouTube's JavaScript challenges with an external
/// runtime"; `YtDlp`, "plus the JavaScript runtime it needs for YouTube").
#[test]
fn yt_dlp_gets_deno_then_node_then_bun_its_own_first() {
    let dir = crate::TempDir::new("find-js");
    let (bin, system) = computer(&dir);
    program(&bin, "yt-dlp");
    assert_eq!(find_js_runtime(&bin), None);
    let bun = runtime(&system, "bun", "1.3.1");
    assert_eq!(find_js_runtime(&bin), Some(("bun", bun.path().into())));
    let node = runtime(&system, "node", "v24.21.0");
    assert_eq!(find_js_runtime(&bin), Some(("node", node.path().into())));
    let deno = runtime(&system, "deno", "deno 2.9.7 (stable, release, x86_64-unknown-linux-gnu)");
    assert_eq!(find_js_runtime(&bin), Some(("deno", deno.path().into())));
    let own = program(&bin, "deno");
    assert_eq!(find_yt_dlp(&bin).unwrap().js_runtime, Some(("deno", own)));
}

/// A runtime too old for yt-dlp doesn't count, as it would leave it unused:
/// Debian's and Ubuntu's Node kept setup from downloading Deno, and YouTube
/// VODs that need one failed (tools.rs `JS_RUNTIMES`: "each with the oldest
/// version it takes"). Nor does one that can't say its version.
#[test]
fn a_javascript_runtime_too_old_for_yt_dlp_does_not_count() {
    for (name, version, counts) in [
        ("deno", "deno 2.2.12 (stable, release, x86_64-unknown-linux-gnu)", false),
        ("deno", "deno 2.3.0 (stable, release, x86_64-unknown-linux-gnu)", true),
        ("node", "v18.19.0", false),
        ("node", "v20.19.2", false),
        ("node", "v22.0.0", true),
        ("bun", "1.2.9", false),
        ("bun", "1.2.11", true),
        ("node", "", false),
    ] {
        let dir = crate::TempDir::new("find-js-old");
        let (bin, system) = computer(&dir);
        let runtime = runtime(&system, name, version);
        let found = counts.then(|| (name, runtime.path().to_path_buf()));
        assert_eq!(find_js_runtime(&bin), found, "{name} {version:?}");
    }
}

/// Past an old one, a newer one further along the PATH is found, or the next
/// kind of runtime (tools.rs `find_js_runtime`: "or one on PATH that isn't too
/// old for it").
#[test]
fn a_newer_javascript_runtime_is_found_past_an_old_one() {
    let dir = crate::TempDir::new("find-js-newer");
    let (bin, system, theirs) = (dir.join("bin"), dir.join("system"), dir.join("theirs"));
    path_for(&bin, &[system.clone(), theirs.clone()]);
    let _old = runtime(&system, "node", "v20.19.2");
    let bun = runtime(&theirs, "bun", "1.3.1");
    assert_eq!(find_js_runtime(&bin), Some(("bun", bun.path().into())));
    let node = runtime(&theirs, "node", "v24.21.0");
    assert_eq!(find_js_runtime(&bin), Some(("node", node.path().into())));
}

/// A runtime on the PATH is run for its version once, not at each download,
/// whatever it answers (tools.rs `known_version`: "asked once for the file
/// that's there").
#[test]
fn a_javascript_runtime_is_asked_its_version_once() {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    let dir = crate::TempDir::new("find-js-once");
    let (bin, system) = computer(&dir);
    let runs = std::sync::Arc::new(AtomicUsize::new(0));
    let _node = fake(program(&system, "node"), {
        let runs = runs.clone();
        move |_| {
            runs.fetch_add(1, Relaxed);
            1
        }
    });
    for _ in 0..3 {
        assert_eq!(find_js_runtime(&bin), None);
    }
    assert_eq!(runs.load(Relaxed), 1);
}

/// Whether there's a yt-dlp is told without a run of the computer's
/// programs: the queue asks with its lock held (tools.rs `yt_dlp_path`: "It
/// runs nothing").
#[test]
fn looking_for_yt_dlp_runs_nothing() {
    use std::sync::atomic::Ordering::Relaxed;
    let dir = crate::TempDir::new("find-yt-dlp-quiet");
    let (bin, system) = computer(&dir);
    let yt_dlp = program(&system, "yt-dlp");
    let ran = std::sync::Arc::new(AtomicBool::new(false));
    let _node = fake(program(&system, "node"), {
        let ran = ran.clone();
        move |_| {
            ran.store(true, Relaxed);
            1
        }
    });
    assert_eq!(yt_dlp_path(&bin), Some(yt_dlp));
    assert!(!ran.load(Relaxed));
}

/// yt-dlp reads no configuration or plugins from this computer and only
/// sites it knows by name, and is told the JavaScript runtime it has
/// (tools.rs `YtDlp::command`: "Only sites yt-dlp knows by name";
/// `command_any_extractor`: "A yt-dlp.conf … could add --exec, browser
/// cookies or output paths outside the work dir", "Nor plugins"). The
/// generic extractor is only for a link the app got from a site's own API.
#[test]
fn yt_dlp_reads_no_config_or_plugins_and_only_sites_it_knows() {
    let yt_dlp = YtDlp {
        path: PathBuf::from("/opt/yt-dlp"),
        js_runtime: Some(("deno", PathBuf::from("/opt/deno"))),
        cache: None,
    };
    let args = |cmd: Command| cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>();
    let pasted = args(yt_dlp.command());
    let has = |args: &[String], pair: &[&str]| args.windows(pair.len()).any(|w| w == pair);
    for given in [&pasted, &args(yt_dlp.command_any_extractor())] {
        assert!(given.contains(&"--ignore-config".to_string()) && given.contains(&"--no-plugin-dirs".to_string()));
        assert!(has(given, &["--js-runtimes", &format!("deno:{}", Path::new("/opt/deno").display())]));
    }
    assert!(has(&pasted, &["--use-extractors", "default,-generic"]), "{pasted:?}");
    assert!(!args(yt_dlp.command_any_extractor()).contains(&"--use-extractors".to_string()));
}

/// yt-dlp keeps its cache in a folder of the app's in every run, VODscribe's
/// own yt-dlp and the system's (tools.rs `yt_dlp_cache`: "a folder with the programs, so
/// Repair … clears it with them").
#[test]
fn yt_dlp_keeps_its_cache_in_the_apps_folder_in_every_run() {
    let dir = crate::TempDir::new("yt-dlp-cache");
    let (bin, system) = computer(&dir);
    let kept_in = |yt_dlp: &YtDlp| {
        [yt_dlp.command(), yt_dlp.command_any_extractor()].map(|cmd| {
            let args: Vec<_> = cmd.get_args().map(PathBuf::from).collect();
            let at = args.iter().position(|a| a == Path::new("--cache-dir")).expect("its own place");
            args[at + 1].clone()
        })
    };
    let ours = yt_dlp_cache(&bin);
    assert!(ours.starts_with(&bin));
    let systems = program(&system, "yt-dlp");
    let found = find_yt_dlp(&bin).unwrap();
    assert_eq!((&found.path, kept_in(&found)), (&systems, [ours.clone(), ours.clone()]));
    let own = program(&bin, "yt-dlp");
    let found = find_yt_dlp(&bin).unwrap();
    assert_eq!((&found.path, kept_in(&found)), (&own, [ours.clone(), ours]));
}

/// A helper program missing beside the app says so (tools.rs `sidecar`).
#[test]
fn a_missing_helper_program_says_it_is_missing() {
    let error = sidecar("vodscribe-no-such-helper").unwrap_err().to_string();
    assert!(error.ends_with("is missing"), "{error}");
    assert!(error.contains("vodscribe-no-such-helper"), "{error}");
}

/// A cancel ends ffmpeg while it says nothing, as when it moves a long
/// video's index to its start: Cancel seemed dead till that was done (tools.rs
/// `encode`: "It can say nothing for seconds"). It comes as the last line it
/// said is read: with one still to read, the cancel was seen there.
#[test]
fn a_cancel_ends_ffmpeg_while_it_says_nothing() {
    use std::sync::atomic::Ordering::Relaxed;
    let dir = crate::TempDir::new("encode-silent");
    let (part, out) = (dir.join("clip.part"), dir.join("clip.mp4"));
    let silent = Gate::new();
    let ffmpeg = fake(dir.join("ffmpeg"), {
        let silent = silent.clone();
        move |run| {
            run.out("progress=continue\nout_time_us=1000000\n");
            i32::from(!run.hold(&silent))
        }
    });
    let cancel = AtomicBool::new(false);
    let (tx, ended) = std::sync::mpsc::channel();
    let encoded = std::thread::scope(|scope| {
        scope.spawn(|| {
            let read = |_| cancel.store(true, Relaxed);
            tx.send(encode(command(ffmpeg.path()), &part, &out, 1.0, &cancel, read, "the clip"))
        });
        let encoded = ended.recv_timeout(crate::testkit::WAIT);
        // One not canceled goes on from here, for the test to end.
        silent.open();
        encoded
    });
    let error = encoded.expect("it waited for ffmpeg to say something").unwrap_err();
    assert!(crate::is_canceled(&error), "{error:#}");
    assert!(!out.exists());
}

/// ffmpeg reads files, and the app's own media server over HTTP, and
/// nothing else (tools.rs `ffmpeg_allow_for`: "for an `input` that may be
/// the app's own media server rather than a file (`served`): then HTTP
/// over TCP instead of files"; `served`).
#[test]
fn ffmpeg_reads_files_and_only_the_apps_own_server_over_http() {
    let allowed = |input: &str| {
        let mut cmd = Command::new("ffmpeg");
        ffmpeg_allow_for(&mut cmd, FFMPEG_AUDIO, Path::new(input));
        let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        let at = args.iter().position(|a| a == "-protocol_whitelist").unwrap();
        args[at + 1].clone()
    };
    assert_eq!(allowed("/home/ada/Videos/Day 3.mp4"), "file");
    assert_eq!(allowed("http://127.0.0.1:41000/media/3"), "http,tcp");
    assert_eq!(allowed("http://example.com/media/3"), "file", "another server is no file it may read");
}

/// The decoders only older recorders' files need are for a person's own files,
/// one dropped from another app among them, and never for what a site sent,
/// wherever the library has it or while it's still downloading (tools.rs
/// `sound_decoders`).
#[test]
fn older_recorders_sound_is_decoded_in_a_persons_own_files_alone() {
    let dir = crate::TempDir::new("tools-own-decoders");
    let paths = crate::Paths::split(dir.join("data"), dir.join("local"));
    let old = |file: &Path| {
        let allowed = [sound_decoders(file), decoders(file)];
        let has = allowed
            .map(|list| ["adpcm_ms", "adpcm_ima_wav", "gsm_ms", "speex"].map(|d| list.split(',').any(|a| a == d)));
        assert!(has.iter().flatten().all(|h| *h == has[0][0]), "{}: {has:?}", file.display());
        has[0][0]
    };
    let own = [dir.join("Music/memo.wav"), paths.source_received(3, "wav"), paths.received_incoming().join("memo.wav")];
    for file in own {
        assert!(old(&file), "{}", file.display());
    }
    let sites = [
        paths.source_audio(3, "wav"),
        paths.source_section(3, 1, "wav"),
        paths.source_video(3, "wav"),
        paths.source_video_part(3, 720, "wav"),
        paths.source_footage(3, "3.0-10"),
        "http://127.0.0.1:41000/media/3".into(),
    ];
    for file in sites {
        assert!(!old(&file), "{}", file.display());
    }
}

/// Behind a proxy, ffmpeg asks the app's own media server itself, not the
/// proxy, which can't reach it and would be given its link (tools.rs
/// `ffmpeg_allow_for`: "never through the network's proxy"). A file's input
/// has no such option, so ffmpeg would refuse it.
#[test]
fn ffmpeg_reads_the_apps_own_server_past_a_proxy() {
    let proxy = |input: &str| {
        let mut cmd = Command::new("ffmpeg");
        ffmpeg_allow_for(&mut cmd, FFMPEG_AUDIO, Path::new(input));
        let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        args.iter().position(|a| a == "-http_proxy").map(|at| args[at + 1].clone())
    };
    assert_eq!(proxy("http://127.0.0.1:41000/media/3").as_deref(), Some(""));
    assert_eq!(proxy("/home/ada/Videos/Day 3.mp4"), None);
}

/// The release yt-dlp's own site serves: its checksum list, signature and
/// this computer's build. The tests that serve it take turns, since its
/// links are the same for each; the fake's for as long as the `Net` is kept.
struct Release {
    net: Net,
    _turn: std::sync::MutexGuard<'static, ()>,
}

impl Release {
    fn new() -> Self {
        static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let net = Net::new();
        net.public("github.com");
        Release { net, _turn: turn }
    }

    /// The 2026.08.19 release's list and signature, `sums` changed by
    /// `change` first; and `build` as this computer's yt-dlp.
    fn serves(&self, change: impl FnOnce(&mut Vec<u8>), build: &[u8]) {
        let mut sums = include_bytes!("../../tests/data/yt-dlp-SHA2-256SUMS").to_vec();
        change(&mut sums);
        self.net.serves(&format!("{YT_DLP_RELEASE}/SHA2-256SUMS"), sums);
        self.net.serves(
            &format!("{YT_DLP_RELEASE}/SHA2-256SUMS.sig"),
            &include_bytes!("../../tests/data/yt-dlp-SHA2-256SUMS.sig")[..],
        );
        self.net.serves(&format!("{YT_DLP_RELEASE}/{}", yt_dlp_asset().unwrap()), build);
    }
}

/// What's in `bin`, by name.
fn files_in(bin: &Path) -> Vec<String> {
    let mut names: Vec<String> =
        fs::read_dir(bin).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

/// A checksum list changed after it was signed installs nothing: the
/// yt-dlp there before stays, and it says why (tools.rs `install_yt_dlp`;
/// `signed_sha256`: "The video downloader couldn't be checked, so it
/// wasn't installed. Try again later.").
#[test]
fn a_checksum_list_not_as_signed_installs_nothing() {
    let release = Release::new();
    release.serves(|sums| sums[0] ^= 1, b"a yt-dlp");
    let dir = crate::TempDir::new("yt-dlp-unsigned");
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(managed_yt_dlp(&bin), b"the yt-dlp before").unwrap();
    let error = format!("{:#}", install_yt_dlp(&bin, &AtomicBool::new(false), |_| {}).unwrap_err());
    assert!(
        error.contains("The video downloader couldn't be checked, so it wasn't installed. Try again later."),
        "{error}"
    );
    assert_eq!(fs::read(managed_yt_dlp(&bin)).unwrap(), b"the yt-dlp before");
    assert_eq!(files_in(&bin), [format!("yt-dlp{EXE}")]);
}

/// A yt-dlp whose bytes aren't those its signed list gives is thrown away,
/// and the one before stays (tools.rs `install_yt_dlp`: "verified against
/// the release's checksum list"; net.rs `download_verified`: "Nothing
/// appears at `dest` unless it matches").
#[test]
fn a_yt_dlp_unlike_its_signed_checksum_is_thrown_away() {
    let release = Release::new();
    release.serves(|_| {}, b"not the yt-dlp that was signed");
    let dir = crate::TempDir::new("yt-dlp-changed");
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(managed_yt_dlp(&bin), b"the yt-dlp before").unwrap();
    let error = format!("{:#}", install_yt_dlp(&bin, &AtomicBool::new(false), |_| {}).unwrap_err());
    assert!(error.contains("A download was damaged or changed on the way, so VODscribe threw it away."), "{error}");
    assert_eq!(fs::read(managed_yt_dlp(&bin)).unwrap(), b"the yt-dlp before");
    assert_eq!(files_in(&bin), [format!("yt-dlp{EXE}")], "nothing half downloaded is left");
}

/// The yt-dlp just downloaded into `bin`, beside its place, which answers
/// `answer` when it's run there.
fn downloaded(bin: &Path, answer: impl Fn(&mut Run) -> i32 + Send + Sync + 'static) -> Fake {
    let new = fake(managed_yt_dlp(bin).with_extension("new"), answer);
    fs::write(new.path(), b"the new yt-dlp").unwrap();
    new
}

/// A new yt-dlp that runs here takes the place of the one before; one that
/// doesn't (a system too old for it) doesn't, and says why (tools.rs
/// `replace_yt_dlp`: "which stays if the new one doesn't run here").
#[test]
fn a_new_yt_dlp_is_installed_once_it_has_run_here() {
    let dir = crate::TempDir::new("yt-dlp-runs");
    let bin = dir.join("bin");
    let before = managed_yt_dlp(&bin);
    let fails = downloaded(&bin, |run| {
        run.err("[1234] Failed to load Python shared library\n");
        255
    });
    fs::write(&before, b"the yt-dlp before").unwrap();
    let error = format!("{:#}", replace_yt_dlp(fails.path(), &before, &AtomicBool::new(false)).unwrap_err());
    let said = "The video downloader doesn't run on this computer, so it wasn't installed: \
                [1234] Failed to load Python shared library";
    assert_eq!(error, said);
    assert_eq!(fs::read(&before).unwrap(), b"the yt-dlp before");
    let runs = downloaded(&bin, |run| {
        run.out("2026.12.12\n");
        0
    });
    assert!(replace_yt_dlp(runs.path(), &before, &AtomicBool::new(false)).unwrap());
    assert_eq!(fs::read(&before).unwrap(), b"the new yt-dlp");
}

/// A yt-dlp older than the one there isn't installed, though its release
/// signed it: "the signed list doesn't say which release it's of, so an old
/// one, with a hole closed since, could be passed off as the latest" (tools.rs
/// `replace_yt_dlp`). A newer one is, and so is any where the one there can't
/// say its version.
#[test]
fn an_older_yt_dlp_never_takes_a_newer_ones_place() {
    let dir = crate::TempDir::new("yt-dlp-older");
    let bin = dir.join("bin");
    for (had, new, replaced) in [
        ("2026.12.12", "2026.08.19", false),
        ("2026.08.19", "2026.12.12", true),
        ("2026.08.19", "2026.08.19.232817", true),
        ("", "2026.08.19", true),
    ] {
        let says = |said: &'static str| {
            move |run: &mut Run| {
                run.out(&format!("{said}\n"));
                0
            }
        };
        let before = fake(managed_yt_dlp(&bin), says(had));
        let new = downloaded(&bin, says(new));
        let took = replace_yt_dlp(new.path(), before.path(), &AtomicBool::new(false)).unwrap();
        assert_eq!(took, replaced, "over {had:?}");
        let there = fs::read(before.path()).unwrap();
        assert_eq!(there == b"the new yt-dlp", replaced, "over {had:?}");
    }
}

/// tools.rs `version_numbers`: "`2026.12.12`, `v20.19.2`, `deno 2.9.7
/// (stable, …)`. They compare as versions do."
#[test]
fn reads_the_version_a_program_says() {
    let read = |said| version_numbers(said).unwrap_or_default();
    assert_eq!(read("2026.08.19"), [2026, 8, 19]);
    assert_eq!(read("v20.19.2"), [20, 19, 2]);
    assert_eq!(read("deno 2.9.7 (stable, release, x86_64-unknown-linux-gnu)"), [2, 9, 7]);
    assert_eq!(read("2.0.0-rc.1"), [2, 0, 0], "a release candidate, as yt-dlp reads it");
    assert_eq!(version_numbers("node: command not found"), None);
    assert!(read("v22.0.0") > read("v9.11.2"), "by number, not as text");
}
