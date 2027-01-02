//! Whether VODscribe's own ffmpeg or Deno is the build this version is pinned
//! to, and downloading that one if it isn't. Which build is there is kept
//! beside it as it's installed (`Record`), so a start looks at two small
//! files: it neither hashes over 100 MB nor runs the program.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::{Dep, DoesntRun, archive_of, install_now, its_turn, managed_path};
use crate::{Progress, fresh, net, tools};

/// The VODscribe that runs.
const RUNNING: &str = env!("CARGO_PKG_VERSION");

/// Which build a program in the app's folder is, as it was installed.
#[derive(Serialize, Deserialize, Debug)]
struct Record {
    /// Its archive's SHA-256, as it was pinned.
    sha256: String,
    /// The program's own size: a file of another size there isn't the one
    /// this tells of.
    size: u64,
    /// The VODscribe that installed it.
    version: String,
}

fn record_of(bin_dir: &Path, name: &str) -> PathBuf {
    bin_dir.join(format!("{name}.json"))
}

/// Keeps that `new` is `dep`'s program, before it takes its place: cut off
/// between the two, the one still there is of another size, and is known for
/// no build this tells of.
pub(super) fn record(dep: &Dep, bin_dir: &Path, new: &Path) -> Result<()> {
    let record =
        Record { sha256: dep.sha256.into(), size: new.symlink_metadata()?.len(), version: RUNNING.to_string() };
    let file = record_of(bin_dir, dep.name);
    fresh::write(&file, serde_json::to_vec(&record)?)?;
    crate::db::flush_file(&file)
}

/// What versions before 0.7.5 installed, which kept no record: the SHA-256 of
/// its archive, and the program's own size. All of them, from 0.1.1 on, had
/// the same builds. Not to be changed as the pins move.
pub(super) fn before_records(name: &str) -> Option<(&'static str, u64)> {
    Some(match (name, std::env::consts::OS, std::env::consts::ARCH) {
        ("ffmpeg", "linux", "x86_64") => {
            ("182c1b509720e939bb47bfb47dc29cc0c298640401128e3dce8627d10707eb5a", 145_852_304)
        }
        ("ffmpeg", "linux", "aarch64") => {
            ("e2dd447c8a47849c5812d87e54a47b20ae0f3603d38989440f4a5fe1af8755b1", 107_850_064)
        }
        ("ffmpeg", "windows", "x86_64") => {
            ("ec9db2cda1f5894ab95446076ad8bf49379db4b53c02e778ad3b49adf91fec83", 144_862_208)
        }
        ("ffmpeg", "macos", "aarch64") => {
            ("c8ed4c4e6978a03c485edbfe4e0a5dc2380f8a30bba5150531b31b094492d924", 66_332_880)
        }
        ("ffmpeg", "macos", "x86_64") => {
            ("7c6b4125b191cbf773832dc51f424cf2b6bb7da43007d1e066f95909e47cacd4", 94_769_296)
        }
        ("deno", "linux", "x86_64") => ("c6527f24f4b16031d3ae4fa9f658d5f11534c8d84ce7dc8502420280919c3490", 95_830_104),
        ("deno", "linux", "aarch64") => {
            ("c832298b1ad4422481334855f6003e0f54145762c5a134f20a489511d2f65bbf", 84_971_392)
        }
        ("deno", "windows", "x86_64") => {
            ("a0c3101b4158d1dfb7d6a78a7bf0f3de80c96bb423c152beec8beb22786f2238", 97_462_048)
        }
        ("deno", "macos", "aarch64") => {
            ("5cd46d6268f6f78f5d88bdc7159d20bd44cdaa4b3303474839f87ec6fe7ae25c", 80_982_000)
        }
        ("deno", "macos", "x86_64") => ("95daaff11c116a52ad54785e7914c8e9c9cdcaba793c5ed929c74ca2d8e6259a", 97_829_808),
        _ => return None,
    })
}

/// Whether the app has its own copy of `dep`'s program, and it's another build
/// than the one pinned: one an older version was pinned to, or one nothing
/// says what it is (cut short, or put there by hand). Not if this pin was
/// turned down (`turn_down`), nor one a newer VODscribe installed: going back
/// to this one doesn't put the older build back. A link there is somebody's
/// own doing, and leads to a program that isn't the app's.
pub fn is_behind(dep: &Dep, bin_dir: &Path) -> bool {
    let own = managed_path(bin_dir, dep.name);
    let Ok(there) = own.symlink_metadata() else { return false };
    if !there.is_file() || turned_down(dep, bin_dir) {
        return false;
    }
    let kept: Option<Record> =
        fs::read(record_of(bin_dir, dep.name)).ok().and_then(|kept| serde_json::from_slice(&kept).ok());
    if let Some(kept) = kept.filter(|kept| kept.size == there.len()) {
        return kept.sha256 != dep.sha256 && !is_newer(&kept.version, RUNNING);
    }
    // A test's fake, an empty file, stands for the build pinned.
    #[cfg(any(test, feature = "testkit"))]
    if there.len() == 0 {
        return false;
    }
    !before_records(dep.name).is_some_and(|(sha256, size)| sha256 == dep.sha256 && size == there.len())
}

/// Whether version `a` of VODscribe is newer than `b`. A development build
/// (`0.7.5+dev`) counts as the version it's to be.
fn is_newer(a: &str, b: &str) -> bool {
    let numbers = |v: &str| -> Vec<u32> {
        v.split('+').next().unwrap_or_default().split('.').map_while(|n| n.parse().ok()).collect()
    };
    numbers(a) > numbers(b)
}

/// Downloads the build of `dep` that's pinned and puts it in place of the one
/// there, if that's still another (`is_behind`): till then the one there is
/// what runs. One that doesn't run on this computer is turned down, so it
/// isn't downloaded at every start. Stopped, what came stays for the next
/// (`install`), but once it's turned down, or if the disk is full: nothing
/// waits for it, and everything else needs the room.
pub fn renew(dep: &Dep, bin_dir: &Path, cancel: &AtomicBool, on_progress: impl FnMut(Progress)) -> Result<()> {
    let _turn = its_turn(dep.name, cancel)?;
    if !is_behind(dep, bin_dir) {
        return Ok(());
    }
    let renewed = install_now(dep, bin_dir, cancel, on_progress);
    if let Err(e) = &renewed {
        // (Stopped by a quit as it was tried, it said nothing of itself.)
        if !crate::is_canceled(e)
            && e.is::<DoesntRun>()
            && !tools::is_quitting(&managed_path(bin_dir, dep.name))
            && let Err(e) = turn_down(dep, bin_dir)
        {
            eprintln!("{} doesn't run here, and isn't marked so: {e}", dep.label);
        }
        if turned_down(dep, bin_dir) || is_full(e) {
            discard(bin_dir, dep.name);
        }
    }
    renewed.map(|_| ())
}

/// Whether `e` is that the disk has no room.
fn is_full(e: &anyhow::Error) -> bool {
    e.chain().filter_map(|e| e.downcast_ref()).any(crate::is_full)
}

fn turned_down_mark(bin_dir: &Path, name: &str) -> PathBuf {
    bin_dir.join(format!("{name}.turned-down"))
}

/// Keeps that `dep`'s build isn't to take the place of the one there: its
/// download was canceled, or it doesn't run here. Till another is pinned, or
/// Repair deletes them all.
pub fn turn_down(dep: &Dep, bin_dir: &Path) -> std::io::Result<()> {
    fresh::write(&turned_down_mark(bin_dir, dep.name), dep.sha256)
}

fn turned_down(dep: &Dep, bin_dir: &Path) -> bool {
    fs::read(turned_down_mark(bin_dir, dep.name)).is_ok_and(|sha256| sha256 == dep.sha256.as_bytes())
}

/// Forgets that, as the program is installed after all (setup, where there
/// was none).
pub(super) fn forget_turned_down(dep: &Dep, bin_dir: &Path) {
    let _ = fresh::remove(&turned_down_mark(bin_dir, dep.name));
}

/// Deletes what came of `name`'s download.
fn discard(bin_dir: &Path, name: &str) {
    let archive = archive_of(name, bin_dir);
    let _ = fresh::remove(&net::part_of(&archive));
    let _ = fresh::remove(&archive);
}

/// Deletes what came of a build that was turned down, if the app was quit
/// before it went. For a start (`deps::tidy`).
pub(super) fn tidy(bin_dir: &Path, name: &str) {
    if managed_path(bin_dir, name).is_file() && turned_down_mark(bin_dir, name).is_file() {
        discard(bin_dir, name);
    }
}

/// The programs kept as they are for now (`keep`), one for each that asked.
static KEPT: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn kept() -> MutexGuard<'static, Vec<PathBuf>> {
    KEPT.lock().unwrap_or_else(|e| e.into_inner())
}

/// Keeps `program` from being replaced by another build while what this
/// returns is held: for work that runs it several times and joins what they
/// made, which one build has to have made all of.
pub(crate) fn keep(program: &Path) -> Kept {
    kept().push(program.to_path_buf());
    Kept(program.to_path_buf())
}

/// Whether anything keeps `program` as it is (`keep`).
#[cfg(test)]
pub(crate) fn is_kept(program: &Path) -> bool {
    kept().iter().any(|one| one == program)
}

/// A program kept as it is (`keep`), till this is dropped.
pub(crate) struct Kept(PathBuf);

impl Drop for Kept {
    fn drop(&mut self) {
        let mut kept = kept();
        if let Some(at) = kept.iter().position(|program| *program == self.0) {
            kept.swap_remove(at);
        }
    }
}

/// Waits till nothing keeps `program` as it is (`keep`), and holds off what
/// would, till what it returns is dropped. An error if `cancel` is set
/// meanwhile.
pub(super) fn free_to_replace(program: &Path, cancel: &AtomicBool) -> Result<MutexGuard<'static, Vec<PathBuf>>> {
    loop {
        let kept = kept();
        if !kept.iter().any(|one| one == program) {
            return Ok(kept);
        }
        drop(kept);
        if cancel.load(Ordering::Relaxed) {
            return Err(crate::Canceled.into());
        }
        std::thread::sleep(tools::STOP_POLL);
    }
}
