//! Local copies of chat emote images, fetched the first time one is shown and
//! kept, so a busy chat doesn't fetch the same image over and over. Only the
//! emote providers' CDNs are fetched from: the UI asks for emotes by URL, and
//! this mustn't become a way to fetch anything else.

use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use anyhow::{Result, bail};
use sha2::{Digest, Sha256};

use crate::net;

/// The hosts emote images come from: the platforms' own (see
/// `chat::ChatPart::Emote`) and the word emote providers' (`word_emotes`). A
/// new provider adds its CDN here.
const HOSTS: &[&str] = &[
    "files.kick.com",
    "static-cdn.jtvnw.net",
    "yt3.ggpht.com",
    "cdn.7tv.app",
    "cdn.betterttv.net",
    "cdn.frankerfacez.com",
];

/// Larger than any real emote, animated ones included.
const MAX_BYTES: u64 = 4 << 20;

/// Whether `url` is an https URL on one of the emote CDNs.
pub fn allowed(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    HOSTS.contains(&host)
}

/// The image at `url` and its MIME type, from `dir` if it was fetched before.
pub fn get(url: &str, dir: &Path) -> Result<(Vec<u8>, &'static str)> {
    if !allowed(url) {
        bail!("Not an emote.");
    }
    let stem = net::hex(&Sha256::digest(url.as_bytes())[..16]);
    for ext in crate::thumbs::IMAGE_EXTS {
        // (A power cut just after it was kept can leave a file with nothing in it.)
        if let Ok(bytes) = fs::read(dir.join(format!("{stem}.{ext}")))
            && crate::thumbs::image_ext(&bytes).is_some()
        {
            return Ok((bytes, crate::thumbs::ext_mime(ext)));
        }
    }
    let bytes = net::get_bytes(url, MAX_BYTES, &AtomicBool::new(false))?;
    let Some(ext) = crate::thumbs::image_ext(&bytes) else { bail!("That emote isn't an image.") };
    // One at a time: the same emote, in two messages that came together, has
    // one `part`, and what the other had yet to write was kept as the image.
    static KEEPING: Mutex<()> = Mutex::new(());
    let _turn = KEEPING.lock().unwrap_or_else(|e| e.into_inner());
    let part = dir.join(format!("{stem}.part"));
    let kept = fs::create_dir_all(dir)
        .and_then(|()| crate::fresh::write(&part, &bytes))
        .and_then(|()| fs::rename(&part, dir.join(format!("{stem}.{ext}"))));
    // Not kept (the disk is full) it's fetched again, not a reason to go without.
    if let Err(e) = kept {
        eprintln!("{}: {e}", part.display());
        let _ = fs::remove_file(&part);
    }
    Ok((bytes, crate::thumbs::ext_mime(ext)))
}

/// Whether `name` is one `get` gives a file: an image's, or its part's.
pub(crate) fn is_ours(name: &str) -> bool {
    let Some((stem, ext)) = name.split_once('.') else { return false };
    let hash = stem.len() == 32 && stem.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    hash && (ext == "part" || crate::thumbs::IMAGE_EXTS.contains(&ext))
}

#[cfg(test)]
mod tests;
