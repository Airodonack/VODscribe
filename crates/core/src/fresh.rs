//! Writing a file where something may be already. The library's folder can
//! have come from elsewhere, holding a link under a name the app is about
//! to write to (`clips/.5-1.mp4.part`); written to, it would overwrite the
//! file it leads to, one of the user's outside the library.
//!
//! What the app writes itself is a new file, never one opened there
//! (`create_fresh`, `write`). A program is given a name to write to, which
//! it opens itself: a link there is taken away just before it starts
//! (`clear_link`, `clear_links`), or any file there if the program never
//! carries on from one (`remove`). That leaves the moment between the two,
//! which only something running on this computer could use, not a folder
//! that came with a link in it.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;

/// Takes away what's at `path`: a link itself, never what it leads to.
/// Nothing there is no error; a folder is. A hard link looks like any other
/// file, so only this keeps a program from writing through one.
pub fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        // Windows takes away a link to a folder as it does a folder.
        Err(_) if cfg!(windows) && path.is_symlink() => fs::remove_dir(path),
        removed => removed,
    }
}

/// Creates `path` afresh, so an earlier entry can't redirect the write elsewhere.
pub fn create_fresh(path: &Path) -> io::Result<File> {
    remove(path)?;
    fs::OpenOptions::new().write(true).create_new(true).open(path)
}

/// Writes `bytes` to a new file at `path`, in place of what's there
/// (`create_fresh`).
pub fn write(path: &Path, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    let mut file = create_fresh(path)?;
    #[cfg(any(test, feature = "testkit"))]
    crate::testkit::tools::held_at(crate::testkit::tools::At::FileMade, path);
    file.write_all(bytes.as_ref())
}

/// Takes away what's at `path` if it's neither a file nor a folder: a link,
/// above all. For a program about to write there, which would write through
/// it; a file stays, for a download to carry on from.
pub fn clear_link(path: &Path) -> io::Result<()> {
    let odd = fs::symlink_metadata(path).is_ok_and(|m| !m.is_file() && !m.is_dir());
    if odd { remove(path) } else { Ok(()) }
}

/// Takes away each link among the files a download to `stem` writes
/// (`clear_link`): yt-dlp picks their names itself, `<stem>.` and then a
/// format, `.part`, `.ytdl`… Its part files stay, for it to carry on from.
pub fn clear_links(stem: &Path) -> io::Result<()> {
    let (Some(dir), Some(stem)) = (stem.parent(), stem.file_name()) else { return Ok(()) };
    let entries = match fs::read_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    // In any case: on Windows and macOS `CHAT-5.` is `chat-5.` too.
    let begins = format!("{}.", stem.to_string_lossy()).to_lowercase();
    for entry in entries {
        let entry = entry?;
        if entry.file_name().to_string_lossy().to_lowercase().starts_with(&begins) {
            clear_link(&entry.path())?;
        }
    }
    Ok(())
}

/// Copies file `from` to `to`, never through a link there. The folder it goes
/// in is made here if it isn't there, so no caller has to know whether it is:
/// a VOD's or an edit's own (`homes`) has none for clips till one is made.
pub fn copy(from: &Path, to: &Path) -> io::Result<u64> {
    make_folder_of(to)?;
    clear_link(to)?;
    fs::copy(from, to)
}

fn make_folder_of(file: &Path) -> io::Result<()> {
    file.parent().map_or(Ok(()), fs::create_dir_all)
}

/// How much is copied before `copy_unless` looks again: a second's worth on a
/// slow disk.
const BLOCK: u64 = 4 << 20;

/// Copies file `from` to a new file at `to`, in place of what's there
/// (`create_fresh`), unless `stop` says so meanwhile: false then. What's
/// written by then, or as it fails, is the caller's to delete. Its folder is
/// made, as `copy` does.
pub fn copy_unless(from: &Path, to: &Path, stop: impl Fn() -> bool) -> io::Result<bool> {
    let stopped = || {
        #[cfg(any(test, feature = "testkit"))]
        crate::testkit::tools::held_at(crate::testkit::tools::At::Copying, to);
        stop()
    };
    make_folder_of(to)?;
    remove(to)?;
    // All of it at once, taking no space, where the disk can.
    #[cfg(target_os = "macos")]
    if stopped() {
        return Ok(false);
    } else if cloned(from, to) {
        return Ok(true);
    }
    let (mut source, mut copy) = (File::open(from)?, create_fresh(to)?);
    loop {
        if stopped() {
            return Ok(false);
        }
        if io::copy(&mut Read::by_ref(&mut source).take(BLOCK), &mut copy)? == 0 {
            return Ok(true);
        }
    }
}

/// Whether `to`, where nothing is, is now APFS's clone of file `from`.
#[cfg(target_os = "macos")]
fn cloned(from: &Path, to: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let path = |path: &Path| std::ffi::CString::new(path.as_os_str().as_bytes());
    let (Ok(from), Ok(to)) = (path(from), path(to)) else { return false };
    // SAFETY: two NUL-terminated paths that outlive the call.
    unsafe { libc::clonefile(from.as_ptr(), to.as_ptr(), 0) == 0 }
}

/// Whether what's at `path` is another account's of this computer: a link is
/// whose made it, wherever it leads. Nothing there is nobody's.
#[cfg(unix)]
pub fn another_accounts(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: it only asks, and can't fail.
    let own = unsafe { libc::geteuid() };
    fs::symlink_metadata(path).is_ok_and(|there| there.uid() != own)
}

#[cfg(test)]
mod tests;
