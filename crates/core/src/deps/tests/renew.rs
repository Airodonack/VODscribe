//! VODscribe's own ffmpeg or Deno, of another build than the one pinned: told
//! from it by what was kept as it was installed, and replaced by it, once
//! that's whole and runs here (renew.rs).

use std::sync::atomic::Ordering::Relaxed;

use super::*;
use crate::testkit::eventually;

/// An app's folder with an ffmpeg in it of another build than `dep`, which
/// the tests' own host serves.
struct Older {
    dep: Dep,
    net: Net,
    dir: crate::TempDir,
}

impl Older {
    fn new() -> Self {
        let net = Net::new();
        let bytes = zip_of(RELEASE);
        let dep = dep("ffmpeg", Archive::Zip, "/bin/ffmpeg", &bytes, &net, &bytes);
        let older = Older { dep, net, dir: crate::TempDir::new("deps-older") };
        fs::create_dir_all(older.bin()).unwrap();
        older.has("the one before", "0.7.5");
        older
    }

    fn bin(&self) -> PathBuf {
        self.dir.join("bin")
    }

    fn own(&self) -> PathBuf {
        managed_path(&self.bin(), "ffmpeg")
    }

    /// Puts `program` there, an older pin's that VODscribe `version` installed.
    fn has(&self, program: &str, version: &str) {
        fs::write(self.own(), program).unwrap();
        self.noted(&"0".repeat(64), program.len(), version);
    }

    /// What's kept of the one there.
    fn noted(&self, sha256: &str, size: usize, version: &str) {
        let record = serde_json::json!({ "sha256": sha256, "size": size, "version": version });
        fs::write(self.bin().join("ffmpeg.json"), record.to_string()).unwrap();
    }

    fn is_behind(&self) -> bool {
        is_behind(&self.dep, &self.bin())
    }

    fn renew(&self) -> Result<()> {
        renew(&self.dep, &self.bin(), &AtomicBool::new(false), |_| {})
    }

    /// The ffmpeg there, as what would run it finds it.
    fn runs_now(&self) -> String {
        fs::read_to_string(tools::find_ffmpeg(&self.bin()).unwrap()).unwrap()
    }
}

/// The newer build takes the older one's place once it's whole and has run
/// here, and is known for the one pinned from then on, so nothing downloads
/// again (renew.rs `renew`: "till then the one there is what runs").
#[test]
fn a_newer_build_replaces_the_one_before_once_it_runs_here() {
    let app = Older::new();
    let _runs = runs(&app.bin());
    let asked = app.net.records(app.dep.url);
    let coming = Gate::new();
    app.net.holds_partway(app.dep.url, app.dep.size / 2, &coming);
    assert!(app.is_behind());
    std::thread::scope(|s| {
        let renewing = s.spawn(|| app.renew());
        coming.reached();
        assert_eq!(app.runs_now(), "the one before");
        coming.open();
        renewing.join().unwrap().unwrap();
    });
    assert_eq!(app.runs_now(), "the program");
    assert_eq!(files_in(&app.bin()), installed());
    assert!(!app.is_behind());
    app.renew().unwrap();
    assert_eq!(asked.requests().len(), 1);
}

/// The build pinned isn't downloaded again where it is already, by what was
/// kept as it was installed, whatever version of VODscribe did; and one that
/// was replaced by hand, or cut short, isn't taken for it (renew.rs
/// `Record::size`: "a file of another size there isn't the one this tells
/// of").
#[test]
fn the_build_pinned_is_known_by_what_was_kept_of_it() {
    let app = Older::new();
    for version in ["0.7.5", "0.9.0"] {
        app.noted(app.dep.sha256, "the one before".len(), version);
        assert!(!app.is_behind(), "{version}");
    }
    fs::write(app.own(), "cut sho").unwrap();
    assert!(app.is_behind());
    fs::write(app.bin().join("ffmpeg.json"), "{").unwrap();
    assert!(app.is_behind());
}

/// Versions before 0.7.5 kept no record: what they installed is known by its
/// size, so nothing downloads for them while the pins are the same, and it
/// does once they've moved (renew.rs `before_records`).
#[test]
fn a_build_from_before_records_is_known_by_its_size() {
    let dir = crate::TempDir::new("deps-before-records");
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    for name in ["ffmpeg", "deno"] {
        let (sha256, size) = crate::deps::renew::before_records(name).unwrap();
        let program = File::create(managed_path(&bin, name)).unwrap();
        // (No bytes of it are written.)
        program.set_len(size).unwrap();
        let pinned = |sha256| Dep { name, label: "", url: "", size: 0, sha256, archive: Archive::Zip, member: "" };
        assert!(!is_behind(&pinned(sha256), &bin), "{name}");
        assert!(is_behind(&pinned("another build's"), &bin), "{name}");
        program.set_len(size - 1).unwrap();
        assert!(is_behind(&pinned(sha256), &bin), "{name}, cut short");
    }
}

/// An older VODscribe leaves the build a newer one installed: the two
/// would replace each other's at each start (renew.rs `is_behind`: "going back
/// to this one doesn't put the older build back").
#[test]
fn a_build_a_newer_version_installed_stays() {
    let app = Older::new();
    app.has("a later one", "99.1.0");
    assert!(!app.is_behind());
    app.renew().unwrap();
    assert_eq!(app.runs_now(), "a later one");
    // This very version's, as it's developed.
    app.has("the one before", env!("CARGO_PKG_VERSION"));
    assert!(app.is_behind());
}

/// Nothing is downloaded beside the computer's own ffmpeg, nor in place of a
/// link somebody put in the app's folder to it (renew.rs `is_behind`: "leads
/// to a program that isn't the app's").
#[test]
fn the_computers_own_programs_are_left_alone() {
    let app = Older::new();
    let asked = app.net.records(app.dep.url);
    fs::remove_file(app.own()).unwrap();
    let system = app.dir.join("system");
    fs::create_dir_all(&system).unwrap();
    let theirs = managed_path(&system, "ffmpeg");
    fs::write(&theirs, "the system's").unwrap();
    crate::testkit::tools::path_for(&app.bin(), std::slice::from_ref(&system));
    assert!(!app.is_behind());
    app.renew().unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&theirs, app.own()).unwrap();
        assert!(!app.is_behind());
        app.renew().unwrap();
        assert!(app.own().is_symlink());
    }
    assert_eq!(fs::read_to_string(&theirs).unwrap(), "the system's");
    assert_eq!(asked.requests().len(), 0);
}

/// Canceled, what came of it goes, the one before stays, and it isn't asked
/// for again till another is pinned, or Repair empties the folder (renew.rs
/// `turn_down`).
#[test]
fn a_canceled_build_isnt_asked_for_again_till_another_is_pinned() {
    let app = Older::new();
    let _runs = runs(&app.bin());
    let (cancel, partway) = (AtomicBool::new(false), Gate::new());
    app.net.holds_partway(app.dep.url, app.dep.size / 2, &partway);
    std::thread::scope(|s| {
        let renewing = s.spawn(|| renew(&app.dep, &app.bin(), &cancel, |_| {}));
        partway.reached();
        // (As the app does: marked first, so a quit right then doesn't forget it.)
        turn_down(&app.dep, &app.bin()).unwrap();
        cancel.store(true, Relaxed);
        assert!(crate::is_canceled(&renewing.join().unwrap().unwrap_err()));
    });
    assert_eq!(app.runs_now(), "the one before");
    assert!(!app.bin().join("ffmpeg.download.part").exists());
    assert!(!app.is_behind());
    let next = Dep { sha256: "another build's", label: "", url: "", member: "", ..app.dep };
    assert!(is_behind(&next, &app.bin()));
}

/// Quit as it downloads, what came stays, and the next start goes on from
/// there; but not of one canceled just before, whose leftovers go then (renew.rs
/// `tidy`).
#[test]
fn a_quit_keeps_what_came_but_of_a_canceled_build() {
    let app = Older::new();
    let _runs = runs(&app.bin());
    let (quit, partway) = (AtomicBool::new(false), Gate::new());
    let half = app.dep.size / 2;
    app.net.holds_partway(app.dep.url, half, &partway);
    let asked = app.net.records(app.dep.url);
    std::thread::scope(|s| {
        let renewing = s.spawn(|| renew(&app.dep, &app.bin(), &quit, |_| {}));
        partway.reached();
        eventually("half of it in", || {
            fs::metadata(app.bin().join("ffmpeg.download.part")).is_ok_and(|m| m.len() == half)
        });
        quit.store(true, Relaxed);
        renewing.join().unwrap().unwrap_err();
    });
    tidy(&app.bin());
    assert!(app.is_behind() && app.bin().join("ffmpeg.download.part").exists());
    app.net.let_go();
    app.renew().unwrap();
    assert_eq!(asked.requests()[1].header("Range"), Some(format!("bytes={half}-").as_str()));
    assert_eq!(app.runs_now(), "the program");

    app.has("the one before", "0.7.5");
    turn_down(&app.dep, &app.bin()).unwrap();
    fs::write(app.bin().join("ffmpeg.download.part"), "some").unwrap();
    tidy(&app.bin());
    assert!(!app.bin().join("ffmpeg.download.part").exists());
}

/// Without a connection, or where what came isn't what's pinned, the one
/// before stays, and the next start tries again (renew.rs `renew`).
#[test]
fn a_download_that_fails_leaves_the_one_before_and_is_tried_again() {
    let mut app = Older::new();
    let _runs = runs(&app.bin());
    let (served, sha256) = (app.dep.url, app.dep.sha256);
    app.dep.url = "https://programs.example/away/ffmpeg.download";
    app.net.cant_reach(app.dep.url);
    assert!(!net::is_damaged(&app.renew().unwrap_err()));
    assert_eq!(app.runs_now(), "the one before");
    assert!(app.is_behind());

    (app.dep.url, app.dep.sha256) = (served, "what comes isn't this");
    assert!(net::is_damaged(&app.renew().unwrap_err()));
    assert_eq!(app.runs_now(), "the one before");
    assert!(app.is_behind());

    app.dep.sha256 = sha256;
    app.renew().unwrap();
    assert_eq!(app.runs_now(), "the program");
}

/// On a full disk what came goes at once: nothing waits for it, and
/// everything else needs the room (renew.rs `renew`).
#[test]
fn a_full_disk_has_what_came_deleted() {
    let app = Older::new();
    let _runs = runs(&app.bin());
    app.net.breaks_partway(app.dep.url, app.dep.size / 2, io::ErrorKind::StorageFull, 1);
    app.renew().unwrap_err();
    assert_eq!(app.runs_now(), "the one before");
    assert!(!app.bin().join("ffmpeg.download.part").exists());
    assert!(app.is_behind());
}

/// A build that doesn't run on this computer never takes the place of one
/// that does, and isn't downloaded at every start (renew.rs `renew`: "turned
/// down").
#[test]
fn a_build_that_doesnt_run_here_is_turned_down() {
    let app = Older::new();
    let _fails = answers(&app.bin(), |run| {
        run.err("ffmpeg: /lib/libc.so.6: version `GLIBC_2.38' not found\n");
        1
    });
    let asked = app.net.records(app.dep.url);
    assert!(app.renew().unwrap_err().is::<DoesntRun>());
    assert_eq!(app.runs_now(), "the one before");
    assert!(!app.is_behind());
    app.renew().unwrap();
    assert_eq!(asked.requests().len(), 1);
}

/// Quit while the newer one is being tried, which stops it, that isn't taken
/// for one that doesn't run here: the next start tries it again (renew.rs
/// `renew`: "Stopped by a quit as it was tried, it said nothing of itself").
#[test]
fn a_build_a_quit_stopped_as_it_was_tried_is_tried_again() {
    let app = Older::new();
    let tried = Gate::new();
    let _held = answers(&app.bin(), {
        let tried = tried.clone();
        move |run| i32::from(!run.hold(&tried))
    });
    std::thread::scope(|s| {
        let renewing = s.spawn(|| app.renew());
        tried.reached();
        crate::testkit::tools::stop_tracked_in(&app.dir);
        renewing.join().unwrap().unwrap_err();
    });
    crate::testkit::tools::let_go(&app.dir);
    assert_eq!(app.runs_now(), "the one before");
    assert!(app.is_behind());
}

/// What runs with the older one goes on with it to its end as the newer one
/// takes its place, and what starts after has the newer one (renew.rs `renew`;
/// `replace_running`, for Windows).
#[cfg(any(windows, target_os = "linux"))]
#[test]
fn what_runs_with_the_one_before_goes_on_with_it() {
    use std::process::{Command, Stdio};
    let app = Older::new();
    let _runs = runs(&app.bin());
    // A program that runs till its input ends.
    #[cfg(windows)]
    let program = Path::new(&std::env::var_os("SystemRoot").unwrap()).join(r"System32\cmd.exe");
    #[cfg(not(windows))]
    let program = which::which("cat").unwrap();
    fs::copy(program, app.own()).unwrap();
    // (Another test starting a program meanwhile may hold it open to write for a moment.)
    let mut running = None;
    eventually("it runs", || {
        running = Command::new(app.own()).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().ok();
        running.is_some()
    });
    let mut running = running.unwrap();
    app.renew().unwrap();
    assert_eq!(app.runs_now(), "the program");
    assert!(running.try_wait().unwrap().is_none(), "what ran was stopped");
    drop(running.stdin.take());
    assert!(running.wait().unwrap().success());
}

/// An edit made in parts is made by one ffmpeg: the newer one waits for it,
/// and can still be canceled (renew.rs `keep`; render.rs: "their picture is
/// joined as it is").
#[test]
fn a_newer_build_waits_for_an_edit_made_in_parts() {
    let app = Older::new();
    let _runs = runs(&app.bin());
    let rendering = crate::deps::keep(&app.own());
    let another = crate::deps::keep(&app.own());
    let try_it = |cancel: &AtomicBool| {
        renew(&app.dep, &app.bin(), cancel, |p| {
            if p.step.contains("unpacking") {
                cancel.store(true, Relaxed);
            }
        })
    };
    assert!(crate::is_canceled(&try_it(&AtomicBool::new(false)).unwrap_err()));
    drop(another);
    std::thread::scope(|s| {
        let renewing = s.spawn(|| app.renew());
        eventually("it has run here", || fs::read(app.bin().join("ffmpeg.new")).is_ok_and(|new| !new.is_empty()));
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert_eq!(app.runs_now(), "the one before");
        drop(rendering);
        renewing.join().unwrap().unwrap();
    });
    assert_eq!(app.runs_now(), "the program");
}

/// An ffmpeg that's needed doesn't wait for a newer Deno, which nothing
/// waits for (deps.rs `its_turn`).
#[test]
fn a_program_thats_needed_doesnt_wait_for_the_other() {
    let app = Older::new();
    let _runs = runs(&app.bin());
    fs::remove_file(app.own()).unwrap();
    let bytes = zip_of(&[("deno", b"the other")]);
    let deno = dep("deno", Archive::Zip, "deno", &bytes, &app.net, &bytes);
    fs::write(managed_path(&app.bin(), "deno"), "an older one").unwrap();
    let (stop, partway) = (AtomicBool::new(false), Gate::new());
    app.net.holds_partway(deno.url, 10, &partway);
    std::thread::scope(|s| {
        let renewing = s.spawn(|| renew(&deno, &app.bin(), &stop, |_| {}));
        partway.reached();
        install_missing(&app.dep, &app.bin(), &AtomicBool::new(false), &|_| {}).unwrap();
        stop.store(true, Relaxed);
        renewing.join().unwrap().unwrap_err();
    });
}
