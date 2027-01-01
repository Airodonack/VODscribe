//! Local copies of VOD thumbnails. They're fetched once, when a VOD is added,
//! so showing the library doesn't tell the platforms' CDNs what's in it.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use anyhow::Result;

use crate::net;

/// Larger than any real thumbnail; stops a bogus URL from filling the disk.
const MAX_BYTES: u64 = 8 << 20;

/// Downloads the image at `url` into `dir` as `<id>-<stamp>.<ext>` and returns that file
/// name, beside the one VOD `id` had (`save`). `None` when there's no usable image there
/// (gone, or not an image); an error only for failures worth retrying (network, server
/// errors, a refusal that may pass: a limit, a network's sign-in, an address that ran out).
pub fn fetch(url: &str, dir: &Path, id: i64) -> Result<Option<String>> {
    // The site said where the image is; it must be out on the internet. A
    // lookup that failed (offline) is tried again later; a local one never.
    // What's fetched is the link as checked.
    let url = match net::public_url(url) {
        Err(e) if net::is_not_public(&e) => return Ok(None),
        Err(e) => return Err(e),
        Ok(url) => url,
    };
    // Only https is asked for anything (net.rs `agent`), and nearly every
    // server of an http link has it.
    let https = url.split_once("://").map(|(_, rest)| format!("https://{rest}"));
    let url = https.as_deref().unwrap_or(&url);
    let never = AtomicBool::new(false);
    let body = match net::get(url, &never) {
        Ok((body, _)) => body,
        Err(e) if matches!(net::refused_with(&e), Some(404 | 410)) => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut bytes = Vec::new();
    body.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    let Some(ext) = image_ext(&bytes).filter(|_| bytes.len() as u64 <= MAX_BYTES) else { return Ok(None) };
    Ok(Some(save(dir, id, ext, &bytes)?))
}

/// Writes image `bytes` into `dir` as VOD `id`'s, `<id>-<stamp>.<ext>`, whole
/// or not at all, and returns that file name. What the VOD had stays, for the
/// caller to delete once the library names this one. One the app was killed
/// while writing goes now: nothing names it.
pub fn save(dir: &Path, id: i64, ext: &str, bytes: &[u8]) -> Result<String> {
    fs::create_dir_all(dir)?;
    for left in these(dir, |name| half_written(name, id)) {
        let _ = fs::remove_file(left);
    }
    // A fresh name each time, so the webview never shows the picture the VOD
    // had before from its cache.
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let name = format!("{id}-{stamp}.{ext}");
    let part = dir.join(format!("{id}-{stamp}.part"));
    if let Err(e) = crate::fresh::write(&part, bytes).and_then(|()| fs::rename(&part, dir.join(&name))) {
        // What was written of it would keep a full disk full.
        let _ = fs::remove_file(&part);
        return Err(e.into());
    }
    Ok(name)
}

/// The VOD thumbnail `name` is of, if it is one's name.
pub fn vod_of(name: &str) -> Option<i64> {
    mime(name)?;
    name.split(['-', '.']).next()?.parse().ok()
}

/// VOD `id`'s thumbnails in `dir`, by their names, and any half written.
pub fn files(dir: &Path, id: i64) -> Vec<PathBuf> {
    these(dir, |name| vod_of(name) == Some(id) || half_written(name, id))
}

/// The files in `dir` whose name is one `which` picks.
fn these(dir: &Path, which: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    entries.filter(|e| which(&e.file_name().to_string_lossy())).map(|e| e.path()).collect()
}

/// Whether `name` is VOD `id`'s thumbnail being written (`save`):
/// "<id>-<stamp>.part".
fn half_written(name: &str, id: i64) -> bool {
    let stamp = name.strip_suffix(".part").and_then(|stem| stem.strip_prefix(&format!("{id}-")));
    stamp.is_some_and(digits)
}

/// The extensions `image_ext` gives, each with its MIME type in `ext_mime`.
pub(crate) const IMAGE_EXTS: [&str; 4] = ["jpg", "png", "webp", "gif"];

pub(crate) fn ext_mime(ext: &str) -> &'static str {
    match ext {
        "jpg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        _ => "image/gif",
    }
}

pub(crate) fn image_ext(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0xFF, 0xD8, 0xFF, ..] => Some("jpg"),
        [0x89, b'P', b'N', b'G', ..] => Some("png"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("webp"),
        [b'G', b'I', b'F', b'8', ..] => Some("gif"),
        _ => None,
    }
}

/// The MIME type for a thumbnail file name this module wrote, or None for
/// anything else (so the app serves nothing else as a thumbnail).
pub fn mime(name: &str) -> Option<&'static str> {
    let (stem, ext) = name.split_once('.')?;
    // "<id>-<stamp>", or "<id>" from before names were stamped.
    if !stem.split('-').all(digits) || stem.split('-').count() > 2 {
        return None;
    }
    IMAGE_EXTS.contains(&ext).then(|| ext_mime(ext))
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests;
