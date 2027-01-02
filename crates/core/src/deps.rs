//! Programs VODscribe downloads for the user, during setup or once one's
//! needed (`install_missing`): ffmpeg (reads audio and video) and Deno (a
//! JavaScript runtime yt-dlp needs for some YouTube VODs). Each download is
//! pinned by size and SHA-256, so a replaced file is refused, and only the
//! program itself is unpacked from its archive. It's put in place once it's
//! whole and has run here, in one step. A later version pinned to another
//! build replaces the one there (`renew`).

use std::fs::{self, File};
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, TryLockError};

use anyhow::{Context, Result, bail};

use crate::fresh::{self, create_fresh};
#[cfg(any(test, feature = "testkit"))]
use crate::testkit::tools as tools_kit;
use crate::{Progress, net, tools};

mod renew;
#[cfg(test)]
pub(crate) use renew::is_kept;
pub(crate) use renew::keep;
pub use renew::{is_behind, renew, turn_down};

const EXE: &str = std::env::consts::EXE_SUFFIX;

#[derive(Clone, Copy, Debug)]
pub enum Archive {
    Zip,
    TarXz,
}

/// A program to download: where from, how to check it, and where it is inside the archive.
#[derive(Debug)]
pub struct Dep {
    /// File name in the app's bin dir, without the platform's exe suffix.
    pub name: &'static str,
    /// The exact program and version, for progress.
    pub label: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
    pub archive: Archive,
    /// The program's path inside the archive ends with this.
    pub member: &'static str,
}

/// FFmpeg 9.0 builds: BtbN's for Linux and Windows (a month-end build, which
/// BtbN keeps for about two years) and Martin Riedl's signed builds for macOS.
pub fn ffmpeg() -> Option<Dep> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Dep {
            name: "ffmpeg",
            label: "FFmpeg 9.0.1",
            url: "https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-08-31-13-27/ffmpeg-n9.0.1-11-ge47273f4d9-linux64-gpl-9.0.tar.xz",
            size: 126600656,
            sha256: "182c1b509720e939bb47bfb47dc29cc0c298640401128e3dce8627d10707eb5a",
            archive: Archive::TarXz,
            member: "/bin/ffmpeg",
        },
        ("linux", "aarch64") => Dep {
            name: "ffmpeg",
            label: "FFmpeg 9.0.1",
            url: "https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-08-31-13-27/ffmpeg-n9.0.1-11-ge47273f4d9-linuxarm64-gpl-9.0.tar.xz",
            size: 108761296,
            sha256: "e2dd447c8a47849c5812d87e54a47b20ae0f3603d38989440f4a5fe1af8755b1",
            archive: Archive::TarXz,
            member: "/bin/ffmpeg",
        },
        ("windows", "x86_64") => Dep {
            name: "ffmpeg",
            label: "FFmpeg 9.0.1",
            url: "https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-08-31-13-27/ffmpeg-n9.0.1-11-ge47273f4d9-win64-gpl-9.0.zip",
            size: 169202846,
            sha256: "ec9db2cda1f5894ab95446076ad8bf49379db4b53c02e778ad3b49adf91fec83",
            archive: Archive::Zip,
            member: "/bin/ffmpeg.exe",
        },
        ("macos", "aarch64") => Dep {
            name: "ffmpeg",
            label: "FFmpeg 9.0.2",
            url: "https://ffmpeg.martin-riedl.de/download/macos/arm64/1789931890_9.0.2/ffmpeg.zip",
            size: 28395699,
            sha256: "c8ed4c4e6978a03c485edbfe4e0a5dc2380f8a30bba5150531b31b094492d924",
            archive: Archive::Zip,
            member: "ffmpeg",
        },
        ("macos", "x86_64") => Dep {
            name: "ffmpeg",
            label: "FFmpeg 9.0.2",
            url: "https://ffmpeg.martin-riedl.de/download/macos/amd64/1789931006_9.0.2/ffmpeg.zip",
            size: 33816391,
            sha256: "7c6b4125b191cbf773832dc51f424cf2b6bb7da43007d1e066f95909e47cacd4",
            archive: Archive::Zip,
            member: "ffmpeg",
        },
        _ => return None,
    })
}

/// Deno 2.9.7, from Deno's own GitHub releases.
pub fn deno() -> Option<Dep> {
    let (url, size, sha256) = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => (
            "https://github.com/denoland/deno/releases/download/v2.9.7/deno-x86_64-unknown-linux-gnu.zip",
            41596794,
            "c6527f24f4b16031d3ae4fa9f658d5f11534c8d84ce7dc8502420280919c3490",
        ),
        ("linux", "aarch64") => (
            "https://github.com/denoland/deno/releases/download/v2.9.7/deno-aarch64-unknown-linux-gnu.zip",
            39821318,
            "c832298b1ad4422481334855f6003e0f54145762c5a134f20a489511d2f65bbf",
        ),
        ("windows", "x86_64") => (
            "https://github.com/denoland/deno/releases/download/v2.9.7/deno-x86_64-pc-windows-msvc.zip",
            42630221,
            "a0c3101b4158d1dfb7d6a78a7bf0f3de80c96bb423c152beec8beb22786f2238",
        ),
        ("macos", "aarch64") => (
            "https://github.com/denoland/deno/releases/download/v2.9.7/deno-aarch64-apple-darwin.zip",
            38469316,
            "5cd46d6268f6f78f5d88bdc7159d20bd44cdaa4b3303474839f87ec6fe7ae25c",
        ),
        ("macos", "x86_64") => (
            "https://github.com/denoland/deno/releases/download/v2.9.7/deno-x86_64-apple-darwin.zip",
            42295422,
            "95daaff11c116a52ad54785e7914c8e9c9cdcaba793c5ed929c74ca2d8e6259a",
        ),
        _ => return None,
    };
    Some(Dep {
        name: "deno",
        label: "Deno 2.9.7",
        url,
        size,
        sha256,
        archive: Archive::Zip,
        member: if cfg!(windows) { "deno.exe" } else { "deno" },
    })
}

/// Where the app keeps its own copy of program `name` (`ffmpeg`, `deno`).
pub fn managed_path(bin_dir: &Path, name: &str) -> PathBuf {
    bin_dir.join(format!("{name}{EXE}"))
}

/// What a program that doesn't run on this computer is refused with
/// (`try_out`): its name, for the message.
#[derive(Debug)]
pub struct DoesntRun(String);

impl std::fmt::Display for DoesntRun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} doesn't run on this computer, so it wasn't installed", self.0)
    }
}

/// Makes the downloaded program at `new` executable and runs it for its
/// version (`version_flag` asks it), which it returns. One that doesn't run
/// here (this system is too old for it, or something on it stops it) is an
/// error naming it as `what` (`DoesntRun`), and isn't to take the place of a
/// copy that does.
pub fn try_out(new: &Path, what: &str, version_flag: &str, cancel: &AtomicBool) -> Result<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(new, fs::Permissions::from_mode(0o755))?;
    }
    tools::version(new, version_flag, tools::FIRST_RUN_TIMEOUT, cancel).with_context(|| DoesntRun(what.to_string()))
}

/// Moves the program at `new`, which runs here (`try_out`), to `dest`,
/// replacing any older copy in one step. It's flushed to the disk first: from
/// then on whatever is there is taken for the program. Windows refuses the
/// move while the older one runs (yt-dlp, downloading something): it's moved
/// aside then.
pub fn install_executable(new: &Path, dest: &Path) -> Result<()> {
    crate::db::flush_file(new)?;
    let placed = match fs::rename(new, dest) {
        Err(_) if cfg!(windows) && dest.is_file() => replace_running(new, dest),
        placed => placed.map_err(Into::into),
    };
    placed.with_context(|| format!("install {}", tools::shown(dest)))
}

/// Moves `new` to `dest`, the older copy there moved aside first, which
/// Windows allows of a program that runs, and which runs on. It's put back if
/// the new one can't follow. Where it's still running, it's deleted by the
/// next one replaced so, or at a start (`tidy`). Till it has ended, a Windows
/// that can't delete a program that runs has no room for another aside, and
/// the one at `dest` stays.
fn replace_running(new: &Path, dest: &Path) -> Result<()> {
    let aside = dest.with_extension(ASIDE);
    fresh::remove(&aside).context("an older copy of it is still in use; try again once what uses it has ended")?;
    let _away = REPLACING.lock().unwrap_or_else(|e| e.into_inner());
    fs::rename(dest, &aside)?;
    #[cfg(any(test, feature = "testkit"))]
    tools_kit::held_at(tools_kit::At::Replacing, dest);
    if let Err(e) = fs::rename(new, dest) {
        let _ = fs::rename(&aside, dest);
        return Err(e.into());
    }
    let _ = fs::remove_file(&aside);
    Ok(())
}

/// Held while a program is moved aside and its new one not there yet
/// (`replace_running`).
static REPLACING: Mutex<()> = Mutex::new(());

/// Whether `program` is there. One that isn't may be just being replaced
/// (`replace_running`): it's looked for again once that's done.
pub(crate) fn is_there(program: &Path) -> bool {
    program.is_file() || {
        drop(REPLACING.lock().unwrap_or_else(|e| e.into_inner()));
        program.is_file()
    }
}

/// What a program moved aside has for its extension (`replace_running`).
const ASIDE: &str = "old";

/// Deletes the programs in `bin_dir` that were replaced as they ran
/// (`replace_running`). One whose new one isn't there, as the app was killed
/// before it came, is the only copy left, and is put back. What's left of a
/// build that was turned down (`turn_down`) goes too. For a start, when none
/// of them runs.
pub fn tidy(bin_dir: &Path) {
    for name in ["yt-dlp", "ffmpeg", "deno"] {
        let program = managed_path(bin_dir, name);
        let aside = program.with_extension(ASIDE);
        let _ = if program.is_file() { fresh::remove(&aside) } else { fs::rename(&aside, &program) };
        renew::tidy(bin_dir, name);
    }
}

/// Where program `name` is downloaded to, before it's unpacked.
fn archive_of(name: &str, bin_dir: &Path) -> PathBuf {
    bin_dir.join(format!("{name}.download"))
}

/// Downloads and checks `dep`, then unpacks just its program into `bin_dir`,
/// if it runs here (`try_out`). Each one at a time (`its_turn`). What an
/// earlier one that was stopped, or lost its connection, had downloaded isn't
/// downloaded again (`net::download_resumable`).
pub fn install(dep: &Dep, bin_dir: &Path, cancel: &AtomicBool, on_progress: impl FnMut(Progress)) -> Result<PathBuf> {
    let _turn = its_turn(dep.name, cancel)?;
    install_now(dep, bin_dir, cancel, on_progress)
}

/// `install` for a program that's needed now and may be here already: where
/// it is, downloaded only if it isn't there once it's this one's turn. Tells
/// `coming` how far that download is (0 to 1), from before its server answers
/// and from what's here of it, then None once it's over, however it ended.
pub fn install_missing(
    dep: &Dep,
    bin_dir: &Path,
    cancel: &AtomicBool,
    coming: &dyn Fn(Option<f64>),
) -> Result<PathBuf> {
    let _turn = its_turn(dep.name, cancel)?;
    let own = managed_path(bin_dir, dep.name);
    if own.is_file() {
        return Ok(own);
    }
    let far = |done: u64| coming(Some(done as f64 / dep.size as f64));
    far(net::had_of(&archive_of(dep.name, bin_dir), dep.size));
    let installed = install_now(dep, bin_dir, cancel, |p| far(p.done));
    coming(None);
    installed
}

/// Waits till program `name` isn't being installed, and keeps others waiting
/// while what it returns is held: setup, a transcription and a clip can need
/// the same one at once, and would write the same files. An error if `cancel`
/// is set meanwhile. Not for the other program's: an ffmpeg that's needed
/// doesn't wait for a newer Deno nobody does.
fn its_turn(name: &str, cancel: &AtomicBool) -> Result<MutexGuard<'static, ()>> {
    static FFMPEG: Mutex<()> = Mutex::new(());
    static DENO: Mutex<()> = Mutex::new(());
    let one = if name == "ffmpeg" { &FFMPEG } else { &DENO };
    loop {
        match one.try_lock() {
            Ok(one) => return Ok(one),
            Err(TryLockError::Poisoned(e)) => return Ok(e.into_inner()),
            Err(TryLockError::WouldBlock) if cancel.load(Ordering::Relaxed) => return Err(crate::Canceled.into()),
            Err(TryLockError::WouldBlock) => std::thread::sleep(tools::STOP_POLL),
        }
    }
}

/// `install`, once it's its turn.
fn install_now(
    dep: &Dep,
    bin_dir: &Path,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(Progress),
) -> Result<PathBuf> {
    fs::create_dir_all(bin_dir)?;
    let archive = archive_of(dep.name, bin_dir);
    // Where versions before 0.7.4 downloaded it, and left what they had if
    // they quit meanwhile (`net::download_verified`'s part file).
    let _ = fs::remove_file(archive.with_extension("part"));
    let size = dep.size;
    let step = format!("Downloading {}", dep.label);
    let mut report = |step: &str, n| on_progress(Progress::file(step, n, Some(size)));
    net::download_resumable(dep.url, &archive, size, dep.sha256, cancel, |n| report(&step, n))?;
    report(&format!("{} matches its SHA‑256 · unpacking", dep.label), size);
    let dest = managed_path(bin_dir, dep.name);
    let new = dest.with_extension("new");
    let version_flag = if dep.name == "ffmpeg" { "-version" } else { "--version" };
    let result = unpack(dep, &archive, &new, cancel)
        .and_then(|()| try_out(&new, dep.label, version_flag, cancel))
        .and_then(|_| {
            // (It takes a while: before anything's kept waiting for the move.)
            crate::db::flush_file(&new)?;
            let _free = renew::free_to_replace(&dest, cancel)?;
            renew::record(dep, bin_dir, &new)?;
            install_executable(&new, &dest)
        });
    let _ = fs::remove_file(&new);
    // A cancel during the unpack surfaces as a short read; report it as the
    // cancel it was. Its download stays, for the next.
    if result.is_err() && cancel.load(Ordering::Relaxed) {
        return Err(crate::Canceled.into());
    }
    // Else nothing is left behind, whether it worked or not.
    let _ = fs::remove_file(&archive);
    result?;
    renew::forget_turned_down(dep, bin_dir);
    Ok(dest)
}

/// Writes the program from `archive` to `out`.
fn unpack(dep: &Dep, archive: &Path, out: &Path, cancel: &AtomicBool) -> Result<()> {
    let _ = fs::remove_file(out);
    let found = match dep.archive {
        Archive::Zip => {
            let mut zip = zip::ZipArchive::new(File::open(archive)?)?;
            let index = (0..zip.len()).find(|&i| {
                zip.by_index(i)
                    .is_ok_and(|f| f.is_file() && !f.is_symlink() && f.name().is_ok_and(|n| is_member(&n, dep.member)))
            });
            match index {
                Some(i) => {
                    let mut program = zip.by_index(i)?;
                    let size = program.size();
                    write_whole(&mut program, size, out)?;
                    true
                }
                None => false,
            }
        }
        // The xz decoder writes rather than reads, so it runs on its own thread
        // into a pipe the tar reader reads from; nothing is unpacked to disk but
        // the program, and reading stops as soon as it's found.
        Archive::TarXz => std::thread::scope(|scope| -> Result<bool> {
            let (reader, mut writer) = io::pipe()?;
            let input = File::open(archive)?;
            scope.spawn(move || {
                let mut input = BufReader::new(net::ProgressReader::new(input, cancel, |_| {}));
                // Fails with a broken pipe once the reader has what it needs; that's fine.
                let _ = lzma_rs::xz_decompress(&mut input, &mut writer);
            });
            let mut tar = tar::Archive::new(reader);
            for entry in tar.entries()? {
                let mut entry = entry?;
                let path = entry.path()?.to_string_lossy().into_owned();
                if entry.header().entry_type().is_file() && is_member(&path, dep.member) {
                    let size = entry.size();
                    write_whole(&mut entry, size, out)?;
                    return Ok(true);
                }
            }
            Ok(false)
        })?,
    };
    if !found {
        bail!("{} wasn't where expected in its download", dep.name);
    }
    Ok(())
}

/// Writes `program`, an archive's entry of `size` bytes, to `out`: all of it,
/// or an error. A tar's entry whose archive ends early reads as ended itself.
fn write_whole(program: &mut impl io::Read, size: u64, out: &Path) -> Result<()> {
    let written = io::copy(program, &mut create_fresh(out)?)?;
    if written != size {
        bail!("A download couldn't be unpacked. Try again.");
    }
    Ok(())
}

/// Whether archive entry `name` is the program: `member` exactly, or a path ending in it.
fn is_member(name: &str, member: &str) -> bool {
    let name = name.replace('\\', "/");
    name == member.trim_start_matches('/') || (member.starts_with('/') && name.ends_with(member))
}

#[cfg(test)]
mod tests;
