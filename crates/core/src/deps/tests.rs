use super::*;

mod renew;

/// The program is the archive's entry ending in its path, and no other
/// (deps.rs `is_member`: "`member` exactly, or a path ending in it";
/// `Dep::member`).
#[test]
fn finds_the_program_in_its_archive() {
    assert!(is_member("ffmpeg-n9.0-linux64-gpl-9.0/bin/ffmpeg", "/bin/ffmpeg"));
    assert!(!is_member("ffmpeg-n9.0-linux64-gpl-9.0/bin/ffprobe", "/bin/ffmpeg"));
    assert!(!is_member("ffmpeg-n9.0/doc/bin/ffmpeg.html", "/bin/ffmpeg"));
    assert!(is_member("ffmpeg", "ffmpeg"));
    assert!(!is_member("sub/ffmpeg", "ffmpeg"));
    assert!(is_member("x\\bin\\ffmpeg.exe", "/bin/ffmpeg.exe"));
}

/// Setup can download ffmpeg and Deno on every platform VODscribe is
/// built for (setup.rs `SetupStatus::can_install_tools`; deps.rs `ffmpeg`,
/// `deno`).
#[test]
fn every_platform_we_build_for_has_both() {
    // Whatever this machine is, it's one we ship for.
    assert!(ffmpeg().is_some() && deno().is_some());
}

/// Downloads and unpacks the real ffmpeg and Deno for this machine into
/// $VODSCRIBE_TEST_BIN_DIR: `cargo test -p vodscribe-core -- --ignored`.
#[test]
#[ignore]
fn installs_the_pinned_programs() {
    let _for_real = crate::testkit::net::for_real();
    let dir = PathBuf::from(std::env::var("VODSCRIBE_TEST_BIN_DIR").expect("set VODSCRIBE_TEST_BIN_DIR"));
    let never = AtomicBool::new(false);
    for dep in [ffmpeg().unwrap(), deno().unwrap()] {
        let path = install(&dep, &dir, &never, |_| {}).unwrap();
        let out = std::process::Command::new(&path)
            .arg(if dep.name == "deno" { "--version" } else { "-version" })
            .output()
            .unwrap();
        assert!(out.status.success(), "{} doesn't run", dep.name);
        assert!(!is_behind(&dep, &dir), "{} isn't known as the one pinned", dep.name);
        let of_it = |file: &String| file.starts_with(dep.name);
        let left: Vec<String> = files_in(&dir).into_iter().filter(of_it).collect();
        assert_eq!(left, [format!("{}{EXE}", dep.name), format!("{}.json", dep.name)], "nothing else is left behind");
    }
}

// Downloading and unpacking a program, from a host of the tests' own.

use std::io::Write;

use crate::testkit::tools::{Fake, Run, fake};
use crate::testkit::{Gate, Net};

/// A program `name` the tests' own host serves as `archive` (bytes), with
/// its program at `member`; pinned to `pinned`'s size and SHA-256.
fn dep(name: &'static str, archive: Archive, member: &'static str, pinned: &[u8], net: &Net, bytes: &[u8]) -> Dep {
    use sha2::{Digest, Sha256};
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let url: &'static str = format!("https://programs.example/{n}/{name}.download").leak();
    net.public("programs.example");
    net.serves(url, bytes.to_vec());
    Dep {
        name,
        label: "FFmpeg 9.9",
        url,
        size: pinned.len() as u64,
        sha256: net::hex(&Sha256::digest(pinned)).leak(),
        archive,
        member,
    }
}

/// A zip of `entries` (path, bytes), as a release's archive.
fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (path, bytes) in entries {
        zip.start_file(*path, stored).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// A tar of `entries`.
fn tar_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut tar = tar::Builder::new(Vec::new());
    for (path, bytes) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append_data(&mut header, path, *bytes).unwrap();
    }
    tar.into_inner().unwrap()
}

/// `bytes` as an .xz of one block.
fn xz_of(bytes: &[u8]) -> Vec<u8> {
    let mut xz = Vec::new();
    lzma_rs::xz_compress(&mut io::Cursor::new(bytes), &mut xz).unwrap();
    xz
}

/// A .tar.xz of `entries`, as BtbN's Linux builds are.
fn tar_xz_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    xz_of(&tar_of(entries))
}

/// `tar_xz_of`, in blocks that each unpack to `block` bytes, as BtbN's are:
/// the decoder hands them out whole, so an archive of one can't end partway
/// through its program. The end of the .xz (its index and footer) is left
/// out: every block has been handed out by then.
fn tar_xz_in_blocks(entries: &[(&str, &[u8])], block: usize) -> Vec<u8> {
    /// The length of an .xz's header, and of its footer.
    const ENDS: usize = 12;
    let mut blocks = Vec::new();
    for piece in tar_of(entries).chunks(block) {
        let xz = xz_of(piece);
        let (rest, footer) = xz.split_at(xz.len() - ENDS);
        let index = 4 * (u32::from_le_bytes(footer[4..8].try_into().unwrap()) as usize + 1);
        let from = if blocks.is_empty() { 0 } else { ENDS };
        blocks.extend_from_slice(&rest[from..rest.len() - index]);
    }
    blocks
}

/// A release's archive: its program, the one beside it and its docs.
const RELEASE: &[(&str, &[u8])] = &[
    ("ffmpeg-9.9/bin/ffmpeg", b"the program"),
    ("ffmpeg-9.9/bin/ffprobe", b"another"),
    ("ffmpeg-9.9/doc/ffmpeg.html", b"<p>docs</p>"),
];

/// ffmpeg, once unpacked beside its place in `bin`, answers `answer` when
/// it's run there (deps.rs `try_out`): the tests' archives hold no program
/// that runs.
fn answers(bin: &Path, answer: impl Fn(&mut Run) -> i32 + Send + Sync + 'static) -> Fake {
    fake(managed_path(bin, "ffmpeg").with_extension("new"), answer)
}

/// `answers`, as an ffmpeg that runs here does.
fn runs(bin: &Path) -> Fake {
    answers(bin, |run| {
        run.out("ffmpeg version 9.9 Copyright (c) 2000-2026 the FFmpeg developers\n");
        if run.args() == ["-version"] { 0 } else { 1 }
    })
}

/// What's in `bin` once ffmpeg is installed: it, and which build it is
/// (renew.rs `Record`).
fn installed() -> [String; 2] {
    [format!("ffmpeg{EXE}"), "ffmpeg.json".into()]
}

/// What's in `bin`, by name.
fn files_in(bin: &Path) -> Vec<String> {
    let mut names: Vec<String> =
        fs::read_dir(bin).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

/// A download that matches its pin leaves only its program in the app's
/// folder, ready to run: neither the archive nor the rest of it (deps.rs:
/// "only the program itself is unpacked from its archive"; `install`:
/// "Nothing is left behind").
#[test]
fn a_download_matching_its_pin_leaves_only_its_program() {
    let net = Net::new();
    for (archive, bytes) in [(Archive::Zip, zip_of(RELEASE)), (Archive::TarXz, tar_xz_of(RELEASE))] {
        let dep = dep("ffmpeg", archive, "/bin/ffmpeg", &bytes, &net, &bytes);
        let dir = crate::TempDir::new("deps-install");
        let bin = dir.join("bin");
        let _runs = runs(&bin);
        let path = install(&dep, &bin, &AtomicBool::new(false), |_| {}).unwrap();
        assert_eq!(path, managed_path(&bin, "ffmpeg"));
        assert_eq!(fs::read(&path).unwrap(), b"the program", "{archive:?}");
        assert_eq!(files_in(&bin), installed(), "{archive:?}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o755, "it can run");
        }
    }
}

/// A download that isn't the file it's pinned to is refused: nothing of
/// it is kept, and the copy there before stays (deps.rs: "Each download
/// is pinned by size and SHA-256, so a replaced file is refused"; net.rs
/// `download_resumable`).
#[test]
fn a_download_unlike_its_pin_is_refused_and_the_copy_before_stays() {
    let net = Net::new();
    let pinned = zip_of(RELEASE);
    let replaced: Vec<u8> = pinned.iter().map(|byte| byte ^ 1).collect();
    let dep = dep("ffmpeg", Archive::Zip, "/bin/ffmpeg", &pinned, &net, &replaced);
    let dir = crate::TempDir::new("deps-replaced");
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(managed_path(&bin, "ffmpeg"), b"the copy before").unwrap();
    let error = format!("{:#}", install(&dep, &bin, &AtomicBool::new(false), |_| {}).unwrap_err());
    assert!(error.contains("A download was damaged or changed on the way, so VODscribe threw it away. Try again."));
    assert_eq!(fs::read(managed_path(&bin, "ffmpeg")).unwrap(), b"the copy before");
    assert_eq!(files_in(&bin), [format!("ffmpeg{EXE}")]);
}

/// A newer download replaces the copy before (deps.rs `install_executable`:
/// "replacing any older copy in one step").
#[test]
fn a_new_download_replaces_the_copy_before() {
    let net = Net::new();
    let bytes = zip_of(RELEASE);
    let dep = dep("ffmpeg", Archive::Zip, "/bin/ffmpeg", &bytes, &net, &bytes);
    let dir = crate::TempDir::new("deps-replace");
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(managed_path(&bin, "ffmpeg"), b"the copy before").unwrap();
    let _runs = runs(&bin);
    install(&dep, &bin, &AtomicBool::new(false), |_| {}).unwrap();
    assert_eq!(fs::read(managed_path(&bin, "ffmpeg")).unwrap(), b"the program");
    assert_eq!(files_in(&bin), installed());
}

/// A power cut just after a program was downloaded leaves it whole (deps.rs
/// `install_executable`: "It's flushed to the disk first").
#[test]
fn a_program_downloaded_just_before_a_power_cut_is_whole_after_it() {
    let (lib, net) = (crate::testkit::Library::new(), Net::new());
    let bytes = zip_of(RELEASE);
    let dep = dep("ffmpeg", Archive::Zip, "/bin/ffmpeg", &bytes, &net, &bytes);
    let _runs = runs(&lib.paths.bin());
    let cut = crate::testkit::PowerCut::coming(&lib.paths);
    let ffmpeg = install(&dep, &lib.paths.bin(), &AtomicBool::new(false), |_| {}).unwrap();
    cut.reaches_renamed(&ffmpeg.with_extension("new"), &ffmpeg);
    assert_eq!(fs::read(&ffmpeg).unwrap(), b"the program");
}

/// An archive without its program where it should be says so, leaving
/// nothing (deps.rs `unpack`: "wasn't where expected in its download").
#[test]
fn an_archive_without_its_program_says_so() {
    let net = Net::new();
    for (archive, bytes) in [
        (Archive::Zip, zip_of(&[("ffmpeg-9.9/doc/bin/ffmpeg.html", b"<p>docs</p>")])),
        (Archive::TarXz, tar_xz_of(&[("ffmpeg-9.9/bin/ffprobe", b"another")])),
    ] {
        let dep = dep("ffmpeg", archive, "/bin/ffmpeg", &bytes, &net, &bytes);
        let dir = crate::TempDir::new("deps-missing");
        let bin = dir.join("bin");
        let error = install(&dep, &bin, &AtomicBool::new(false), |_| {}).unwrap_err().to_string();
        assert_eq!(error, "ffmpeg wasn't where expected in its download");
        assert_eq!(files_in(&bin), Vec::<String>::new(), "{archive:?}");
    }
}

/// Its progress counts the download's bytes against its exact size, then
/// says it matches as it unpacks (CHANGELOG.md, 0.1.2: "Download sizes are
/// exact."; deps.rs `install`; lib.rs `Progress::step`: "\"Downloading
/// <name>\", then \"<name> matches its SHA-256\"").
#[test]
fn its_progress_counts_its_exact_size_then_says_it_matches() {
    let net = Net::new();
    let bytes = zip_of(RELEASE);
    let dep = dep("ffmpeg", Archive::Zip, "/bin/ffmpeg", &bytes, &net, &bytes);
    let dir = crate::TempDir::new("deps-progress");
    let bin = dir.join("bin");
    let _runs = runs(&bin);
    let mut seen = Vec::new();
    install(&dep, &bin, &AtomicBool::new(false), |p| {
        seen.push((p.step.to_string(), p.done, p.total, p.file_size, p.part, p.parts))
    })
    .unwrap();
    let size = bytes.len() as u64;
    let (last, downloading) = seen.split_last().unwrap();
    assert_eq!(*last, ("FFmpeg 9.9 matches its SHA‑256 · unpacking".to_string(), size, Some(size), Some(size), 1, 1));
    assert!(!downloading.is_empty());
    for (step, done, total, file_size, part, parts) in downloading {
        assert_eq!(
            (step.as_str(), *total, *file_size, *part, *parts),
            ("Downloading FFmpeg 9.9", Some(size), Some(size), 1, 1)
        );
        assert!(*done <= size);
    }
    assert_eq!(downloading.last().unwrap().1, size, "all of it came");
}

/// A canceled install leaves only what it downloaded, whether canceled as it
/// downloads or as it unpacks, and the next asks for none of that again. It
/// ends as canceled, not failed (CHANGELOG.md, 0.1.3: "Setup and the GPU
/// add-on downloads have a Cancel button."; deps.rs `install_now`: "A cancel
/// during the unpack surfaces as a short read; report it as the cancel it
/// was. Its download stays, for the next.").
#[test]
fn a_canceled_install_leaves_only_what_it_downloaded() {
    let net = Net::new();
    let bytes = tar_xz_of(RELEASE);
    let dep = dep("ffmpeg", Archive::TarXz, "/bin/ffmpeg", &bytes, &net, &bytes);
    for (when, left) in [("Downloading", "ffmpeg.download.part"), ("unpacking", "ffmpeg.download")] {
        let dir = crate::TempDir::new("deps-cancel");
        let bin = dir.join("bin");
        let asked = net.records(dep.url);
        let cancel = AtomicBool::new(false);
        let result = install(&dep, &bin, &cancel, |p| {
            if p.step.contains(when) {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        });
        let error = result.expect_err(when);
        assert!(crate::is_canceled(&error), "{when}: {error:#}");
        assert_eq!(files_in(&bin), [left], "{when}");
        let _runs = runs(&bin);
        install(&dep, &bin, &AtomicBool::new(false), |_| {}).unwrap();
        assert_eq!(files_in(&bin), installed(), "{when}");
        assert_eq!(asked.requests().len(), 1, "{when}");
    }
}

/// A cancel while the program itself is being unpacked installs none of it:
/// it was cut off there, taken for whole and installed, and every file added
/// then failed until Repair (CHANGELOG.md, 0.1.3: "Setup and the GPU add-on
/// downloads have a Cancel button."; deps.rs `write_whole`: "all of it, or an
/// error"). The cancel comes once the program has begun, wherever it's got to
/// by then; all of it, installed before the cancel came, is right too.
#[test]
fn a_cancel_partway_through_the_program_installs_none_of_it() {
    use std::sync::atomic::Ordering::Relaxed;
    let net = Net::new();
    let program: Vec<u8> = (0..16u32 << 20).map(|i| (i >> 8) as u8).collect();
    let bytes = tar_xz_in_blocks(&[("ffmpeg-9.9/bin/ffmpeg", &program)], 1 << 20);
    let dep = dep("ffmpeg", Archive::TarXz, "/bin/ffmpeg", &bytes, &net, &bytes);
    let dir = crate::TempDir::new("deps-cancel-partway");
    let bin = dir.join("bin");
    let runs = runs(&bin);
    let new = runs.path();
    let (cancel, ended) = (AtomicBool::new(false), AtomicBool::new(false));
    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            while !ended.load(Relaxed) && fs::metadata(new).map_or(0, |m| m.len()) == 0 {
                std::thread::yield_now();
            }
            cancel.store(true, Relaxed);
        });
        let result = install(&dep, &bin, &cancel, |_| {});
        ended.store(true, Relaxed);
        result
    });
    match result {
        Ok(path) => assert!(fs::read(path).unwrap() == program, "a piece of the program is installed"),
        Err(error) => {
            assert!(crate::is_canceled(&error), "{error:#}");
            assert_eq!(files_in(&bin), ["ffmpeg.download"]);
        }
    }
}

/// An archive that ends before its program does installs nothing, and the
/// copy there before stays (deps.rs `write_whole`: "all of it, or an error").
#[test]
fn a_program_cut_short_in_its_archive_is_not_installed() {
    let net = Net::new();
    let whole = tar_xz_in_blocks(&[("ffmpeg-9.9/bin/ffmpeg", &[7; 1 << 20])], 128 << 10);
    let cut = &whole[..whole.len() / 2];
    let dep = dep("ffmpeg", Archive::TarXz, "/bin/ffmpeg", cut, &net, cut);
    let dir = crate::TempDir::new("deps-cut-short");
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(managed_path(&bin, "ffmpeg"), b"the copy before").unwrap();
    let error = install(&dep, &bin, &AtomicBool::new(false), |_| {}).unwrap_err().to_string();
    assert_eq!(error, "A download couldn't be unpacked. Try again.");
    assert_eq!(fs::read(managed_path(&bin, "ffmpeg")).unwrap(), b"the copy before");
    assert_eq!(files_in(&bin), [format!("ffmpeg{EXE}")]);
}

/// A program that doesn't run on this computer isn't installed, says why,
/// and the copy there before stays: nothing it can't run ever takes the place
/// of what it can (deps.rs `try_out`).
#[test]
fn a_program_that_doesnt_run_here_is_not_installed() {
    let net = Net::new();
    let bytes = zip_of(RELEASE);
    let dep = dep("ffmpeg", Archive::Zip, "/bin/ffmpeg", &bytes, &net, &bytes);
    let dir = crate::TempDir::new("deps-doesnt-run");
    let bin = dir.join("bin");
    let _fails = answers(&bin, |run| {
        run.err("ffmpeg: /lib/libc.so.6: version `GLIBC_2.38' not found\n");
        1
    });
    fs::write(managed_path(&bin, "ffmpeg"), b"the copy before").unwrap();
    let error = format!("{:#}", install(&dep, &bin, &AtomicBool::new(false), |_| {}).unwrap_err());
    let said = "FFmpeg 9.9 doesn't run on this computer, so it wasn't installed: \
                ffmpeg: /lib/libc.so.6: version `GLIBC_2.38' not found";
    assert_eq!(error, said);
    assert_eq!(fs::read(managed_path(&bin, "ffmpeg")).unwrap(), b"the copy before");
    assert_eq!(files_in(&bin), [format!("ffmpeg{EXE}")]);
}

/// A cancel while the program is being tried ends as canceled at once, and
/// installs nothing (CHANGELOG.md, 0.1.3: "Setup and the GPU add-on downloads
/// have a Cancel button."; deps.rs `try_out`).
#[test]
fn a_cancel_while_the_program_is_tried_installs_nothing() {
    let net = Net::new();
    let bytes = zip_of(RELEASE);
    let dep = dep("ffmpeg", Archive::Zip, "/bin/ffmpeg", &bytes, &net, &bytes);
    let dir = crate::TempDir::new("deps-cancel-tried");
    let bin = dir.join("bin");
    let tried = Gate::new();
    let _held = answers(&bin, {
        let tried = tried.clone();
        move |run| i32::from(!run.hold(&tried))
    });
    let cancel = AtomicBool::new(false);
    let error = std::thread::scope(|scope| {
        let installing = scope.spawn(|| install(&dep, &bin, &cancel, |_| {}));
        tried.reached();
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        installing.join().unwrap().unwrap_err()
    });
    assert!(crate::is_canceled(&error), "{error:#}");
    assert_eq!(files_in(&bin), ["ffmpeg.download"]);
}

/// Windows refuses to replace a program that runs, so yt-dlp couldn't be
/// updated while anything downloaded. The one running is moved aside and runs
/// on, and goes once it has ended (deps.rs `install_executable`: "it's moved
/// aside then"; `tidy`). With another running in its place by then, a third is
/// placed where Windows can delete the first as it runs, as its newer versions
/// may, and else once the first has ended (`replace_running`).
#[cfg(windows)]
#[test]
fn a_program_is_replaced_while_it_runs() {
    let dir = crate::TempDir::new("deps-running");
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let dest = managed_path(&bin, "yt-dlp");
    let new = dest.with_extension("new");
    // A program that runs till its input ends.
    let windows = std::env::var_os("SystemRoot").unwrap();
    let program = Path::new(&windows).join(r"System32\cmd.exe");
    let run = || {
        std::process::Command::new(&dest)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap()
    };
    fs::copy(&program, &dest).unwrap();
    let mut first = run();
    fs::copy(&program, &new).unwrap();
    install_executable(&new, &dest).unwrap();
    let mut second = run();
    fs::write(&new, b"the third").unwrap();
    let placed = install_executable(&new, &dest);
    assert_eq!(fs::read(&dest).unwrap() == b"the third", placed.is_ok(), "{placed:?}");
    if let Err(e) = placed {
        assert!(format!("{e:#}").contains("an older copy of it is still in use"), "{e:#}");
    }
    assert!(first.try_wait().unwrap().is_none(), "the first was stopped");
    drop(first.stdin.take());
    first.wait().unwrap();
    crate::testkit::eventually("the third in place", || {
        fs::read(&dest).unwrap() == b"the third" || install_executable(&new, &dest).is_ok()
    });
    assert!(second.try_wait().unwrap().is_none(), "the second was stopped");
    drop(second.stdin.take());
    second.wait().unwrap();
    crate::testkit::eventually("the old ones gone", || {
        tidy(&bin);
        files_in(&bin) == ["yt-dlp.exe"]
    });
    assert_eq!(fs::read(&dest).unwrap(), b"the third");
}

/// Where the copy moved aside before still runs and can't be deleted, the one
/// in its place stays, and the error says why (deps.rs `replace_running`:
/// "the one at `dest` stays").
#[test]
fn a_program_stays_while_an_older_copy_is_in_use() {
    let dir = crate::TempDir::new("deps-in-use");
    let bin = dir.join("bin");
    let dest = managed_path(&bin, "yt-dlp");
    // Stands in for one that runs: a folder can't be deleted as a file either.
    let aside = dest.with_extension(ASIDE);
    fs::create_dir_all(&aside).unwrap();
    fs::write(&dest, b"the one before").unwrap();
    let new = dest.with_extension("new");
    fs::write(&new, b"the new one").unwrap();
    let error = replace_running(&new, &dest).unwrap_err();
    assert_eq!(error.to_string(), "an older copy of it is still in use; try again once what uses it has ended");
    assert_eq!(fs::read(&dest).unwrap(), b"the one before");
    fs::remove_dir(&aside).unwrap();
    replace_running(&new, &dest).unwrap();
    assert_eq!(fs::read(&dest).unwrap(), b"the new one");
}

/// A program moved aside for a new one is put back if the new one can't
/// follow, so there's always one (deps.rs `replace_running`).
#[test]
fn a_program_moved_aside_is_put_back_if_the_new_one_cant_follow() {
    let dir = crate::TempDir::new("deps-put-back");
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let dest = managed_path(&bin, "yt-dlp");
    fs::write(&dest, b"the one before").unwrap();
    let new = dest.with_extension("new");
    replace_running(&new, &dest).unwrap_err();
    assert_eq!(fs::read(&dest).unwrap(), b"the one before");
    fs::write(&new, b"the new one").unwrap();
    replace_running(&new, &dest).unwrap();
    assert_eq!(fs::read(&dest).unwrap(), b"the new one");
    assert_eq!(files_in(&bin), [format!("yt-dlp{EXE}")]);
}

/// Looked for or run in the moment it's replaced, a program isn't missing:
/// "ffmpeg wasn't found" came of it, or the system's own (deps.rs `is_there`:
/// "looked for again once that's done").
#[test]
fn a_program_looked_for_while_its_replaced_is_found() {
    let dir = crate::TempDir::new("deps-looked-for");
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    crate::testkit::tools::path_for(&bin, &[]);
    let dest = managed_path(&bin, "ffmpeg");
    fs::write(&dest, b"the one before").unwrap();
    let new = dest.with_extension("new");
    fs::write(&new, b"the new one").unwrap();
    let away = Gate::new();
    crate::testkit::tools::hold_at(crate::testkit::tools::At::Replacing, &dest, &away);
    std::thread::scope(|scope| {
        let replacing = scope.spawn(|| replace_running(&new, &dest));
        away.reached();
        let (said, found) = std::sync::mpsc::channel();
        scope.spawn({
            let bin = &bin;
            move || said.send(tools::find_ffmpeg(bin)).unwrap()
        });
        // (Run as the copy it is, no program: refused for that, not as missing.)
        let run = scope.spawn(|| tools::output(&mut tools::command(&dest)).unwrap_err().kind());
        let early = found.recv_timeout(std::time::Duration::from_millis(100));
        away.open();
        assert!(early.is_err(), "looked for while it was away: {early:?}");
        assert_eq!(found.recv().unwrap(), Some(dest.clone()));
        assert_ne!(run.join().unwrap(), io::ErrorKind::NotFound);
        replacing.join().unwrap().unwrap();
    });
    fs::remove_file(&dest).unwrap();
    assert_eq!(tools::find_ffmpeg(&bin), None, "gone for good");
}

/// Killed once the program was moved aside and before the new one took its
/// place, the app has it again at the next start: it was deleted there, and
/// setup asked for it anew (deps.rs `tidy`: "the only copy left, and is put
/// back").
#[test]
fn a_program_a_kill_left_aside_is_put_back_at_the_start() {
    let dir = crate::TempDir::new("deps-left-aside");
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let program = managed_path(&bin, "yt-dlp");
    fs::write(program.with_extension(ASIDE), b"the one before").unwrap();
    tidy(&bin);
    assert_eq!(fs::read(&program).unwrap(), b"the one before");
    assert_eq!(files_in(&bin), [format!("yt-dlp{EXE}")]);
}

/// A link where a program's download or the program itself is written (a
/// library brought from elsewhere can hold one) is taken away, never written
/// through (fresh.rs, `create_fresh`: "so an earlier entry can't redirect the
/// write elsewhere").
#[test]
fn a_link_where_a_program_is_written_is_not_written_through() {
    let net = Net::new();
    for (archive, bytes) in [(Archive::Zip, zip_of(RELEASE)), (Archive::TarXz, tar_xz_of(RELEASE))] {
        let dep = dep("ffmpeg", archive, "/bin/ffmpeg", &bytes, &net, &bytes);
        let dir = crate::TempDir::new("deps-link");
        let bin = dir.join("bin");
        let theirs = crate::testkit::Theirs::new();
        let runs = runs(&bin);
        let new = runs.path();
        // The link in place of the fake's own file.
        fs::remove_file(new).unwrap();
        if !theirs.linked_at(&bin.join("ffmpeg.download.part")) || !theirs.linked_at(new) {
            return;
        }
        let program = install(&dep, &bin, &AtomicBool::new(false), |_| {}).unwrap();
        theirs.untouched();
        assert!(!program.is_symlink());
        assert_eq!(fs::read(&program).unwrap(), b"the program");
    }
}

/// What needs a program now hears how far its download is, from before any of
/// it is in till it's over, and nothing of one that's here (deps.rs
/// `install_missing`).
#[test]
fn what_needs_a_program_now_hears_how_far_it_is_till_it_is_here() {
    let net = Net::new();
    let bytes = zip_of(RELEASE);
    let dep = dep("ffmpeg", Archive::Zip, "/bin/ffmpeg", &bytes, &net, &bytes);
    let dir = crate::TempDir::new("deps-coming");
    let bin = dir.join("bin");
    let _it_runs = runs(&bin);
    let told = std::cell::RefCell::new(Vec::new());
    let needed = || {
        install_missing(&dep, &bin, &AtomicBool::new(false), &|far| told.borrow_mut().push(far)).unwrap();
        told.take()
    };
    let coming = needed();
    assert_eq!((coming[0], coming[coming.len() - 1]), (Some(0.0), None), "{coming:?}");
    assert!(coming.contains(&Some(1.0)) && coming.iter().filter(|far| far.is_none()).count() == 1, "{coming:?}");
    assert_eq!(needed(), [], "it's here");
}

/// One of two that need a program is stopped halfway through its download:
/// the other goes on from there, and hears so from the first. It began at
/// nothing (deps.rs `install_missing`; net.rs `download_resumable`: "Stopped
/// or failed on the way, what it has stays, for the next try"). What a
/// version before left of a download goes.
#[test]
fn a_download_stopped_halfway_goes_on_for_the_next_that_needs_it() {
    let net = Net::new();
    let bytes = zip_of(RELEASE);
    let dep = dep("ffmpeg", Archive::Zip, "/bin/ffmpeg", &bytes, &net, &bytes);
    let dir = crate::TempDir::new("deps-halfway");
    let bin = dir.join("bin");
    let _it_runs = runs(&bin);
    fs::write(bin.join("ffmpeg.part"), "a version before's").unwrap();
    let (half, partway) = (dep.size / 2, Gate::new());
    let asked = net.records(dep.url);
    net.holds_partway(dep.url, half, &partway);
    let halfway = half as f64 / dep.size as f64;
    let (clip_hears, stretch_hears) = (Mutex::new(Vec::new()), Mutex::new(Vec::new()));
    let (stopped, never) = (AtomicBool::new(false), AtomicBool::new(false));
    std::thread::scope(|s| {
        let clip = s.spawn(|| install_missing(&dep, &bin, &stopped, &|far| clip_hears.lock().unwrap().push(far)));
        partway.reached();
        crate::testkit::eventually("half of it in", || clip_hears.lock().unwrap().last() == Some(&Some(halfway)));
        let stretch = s.spawn(|| install_missing(&dep, &bin, &never, &|far| stretch_hears.lock().unwrap().push(far)));
        stopped.store(true, Ordering::Relaxed);
        assert!(crate::is_canceled(&clip.join().unwrap().unwrap_err()));
        net.let_go();
        assert_eq!(stretch.join().unwrap().unwrap(), managed_path(&bin, "ffmpeg"));
    });
    let ranges: Vec<Option<String>> = asked.requests().iter().map(|r| r.header("Range").map(String::from)).collect();
    assert_eq!(ranges, [None, Some(format!("bytes={half}-"))]);
    let heard = stretch_hears.into_inner().unwrap();
    assert_eq!((heard[0], heard[heard.len() - 1]), (Some(halfway), None), "{heard:?}");
    assert!(heard.iter().flatten().is_sorted(), "{heard:?}");
    assert_eq!(files_in(&bin), installed());
}

/// A program needed by several at once (setup, a transcription and a clip) is
/// downloaded once, and one stopped as it waits for it ends (deps.rs
/// `its_turn`; `install_missing`: "only if it isn't there once it's this
/// one's turn").
#[test]
fn a_program_needed_twice_at_once_is_downloaded_once() {
    let net = Net::new();
    let bytes = zip_of(RELEASE);
    let dep = dep("ffmpeg", Archive::Zip, "/bin/ffmpeg", &bytes, &net, &bytes);
    let dir = crate::TempDir::new("deps-missing");
    let bin = dir.join("bin");
    let _it_runs = runs(&bin);
    let (asked, coming) = (net.records(dep.url), crate::testkit::Gate::new());
    net.holds(dep.url, &coming);
    std::thread::scope(|s| {
        let setup = s.spawn(|| install(&dep, &bin, &AtomicBool::new(false), |_| {}));
        coming.reached();
        let needed = || s.spawn(|| install_missing(&dep, &bin, &AtomicBool::new(false), &|_| {}));
        let (transcription, clip) = (needed(), needed());
        let stopped = install_missing(&dep, &bin, &AtomicBool::new(true), &|_| {}).unwrap_err();
        assert!(crate::is_canceled(&stopped), "{stopped:#}");
        coming.open();
        for needed in [setup, transcription, clip] {
            assert_eq!(needed.join().unwrap().unwrap(), managed_path(&bin, "ffmpeg"));
        }
    });
    assert_eq!(asked.requests().len(), 1);
}
