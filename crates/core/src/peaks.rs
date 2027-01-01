//! A VOD's loudness over time, drawn as a waveform under the player. Read
//! once from the audio while it's on this computer (VODs from sites with
//! their own players don't keep it after transcribing), and saved as
//! `<vod id>.peaks`: one byte per tenth of a second, so ten hours is 360 KB.
//! A stretch transcribed from a section of its own adds that section's
//! levels at their place (`merge`), with zeros where nothing was read. A
//! file that plays here is read again if it came or changed since (`are_of`):
//! what it was as it was read is noted beside its levels, `<vod id>.peaks.of`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;

use crate::audio::{self, SAMPLE_RATE};

/// Levels per second of audio.
pub const RATE: usize = 10;

/// The quietest level drawn above zero, in dB below full scale.
const FLOOR_DB: f32 = 60.0;

/// One level per `1 / RATE` seconds of samples fed in.
#[derive(Default)]
struct Levels {
    out: Vec<u8>,
    sum: f64,
    count: usize,
}

impl Levels {
    const WINDOW: usize = SAMPLE_RATE / RATE;

    fn push(&mut self, samples: &[f32]) {
        for &s in samples {
            self.sum += (s as f64) * (s as f64);
            self.count += 1;
            if self.count == Self::WINDOW {
                self.flush();
            }
        }
    }

    /// The window so far as one level: its loudness (RMS) on a log scale from
    /// `FLOOR_DB` below full scale (0) to full scale (255), as loudness is heard.
    fn flush(&mut self) {
        if self.count == 0 {
            return;
        }
        let rms = (self.sum / self.count as f64).sqrt() as f32;
        let db = 20.0 * rms.max(1e-9).log10();
        self.out.push(((db + FLOOR_DB) / FLOOR_DB * 255.0).clamp(0.0, 255.0).round() as u8);
        (self.sum, self.count) = (0.0, 0);
    }

    fn finish(mut self) -> Vec<u8> {
        self.flush();
        self.out
    }
}

/// Reads `input`'s levels with ffmpeg: none for a video without sound
/// (saved as such, so it isn't read again each time).
pub fn read(ffmpeg: &Path, input: &Path, cancel: &AtomicBool) -> Result<Vec<u8>> {
    let streams = crate::local::codecs(ffmpeg, input)?;
    if streams.audio.is_none() && streams.video.is_some() {
        return Ok(Vec::new());
    }
    let mut levels = Levels::default();
    audio::decode(ffmpeg, input, 0.0, None, cancel, |samples| {
        levels.push(samples);
        Ok(())
    })?;
    Ok(levels.finish())
}

pub fn path(dir: &Path, vod_id: i64) -> PathBuf {
    dir.join(format!("{vod_id}.peaks"))
}

/// Where the file VOD `vod_id`'s levels are of is noted (`note`).
fn note_path(dir: &Path, vod_id: i64) -> PathBuf {
    dir.join(format!("{vod_id}.peaks.of"))
}

/// Saves VOD `vod_id`'s levels in `dir`, of no file noted (`save_of`).
pub fn save(dir: &Path, vod_id: i64, levels: &[u8]) -> Result<()> {
    crate::fresh::remove(&note_path(dir, vod_id))?;
    put(dir, vod_id, &path(dir, vod_id), levels)
}

/// Saves VOD `vod_id`'s levels, read from a file whose `mark_of` was `mark`
/// before they were: changed as it was read, it's read again.
pub fn save_of(dir: &Path, vod_id: i64, levels: &[u8], mark: Option<&str>) -> Result<()> {
    save(dir, vod_id, levels)?;
    mark.map_or(Ok(()), |mark| note(dir, vod_id, mark))
}

/// Notes that VOD `vod_id`'s saved levels are of the file whose `mark_of` is `mark`.
pub fn note(dir: &Path, vod_id: i64, mark: &str) -> Result<()> {
    put(dir, vod_id, &note_path(dir, vod_id), mark.as_bytes())
}

/// Writes `bytes` to `to`, a file of VOD `vod_id`'s in `dir`. Written aside
/// and renamed, so a reader never sees half a file, even with two writers at
/// once.
fn put(dir: &Path, vod_id: i64, to: &Path, bytes: &[u8]) -> Result<()> {
    fs::create_dir_all(dir)?;
    static WRITES: AtomicU64 = AtomicU64::new(0);
    let tag = format!("{}-{}", std::process::id(), WRITES.fetch_add(1, Ordering::Relaxed));
    let tmp = dir.join(format!("{vod_id}.peaks.{tag}.tmp"));
    crate::fresh::write(&tmp, bytes)?;
    fs::rename(&tmp, to).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })?;
    Ok(())
}

/// `existing` levels with `levels` written over them from `at` seconds,
/// zeros filling any gap between.
fn merged(mut existing: Vec<u8>, at: f64, levels: &[u8]) -> Vec<u8> {
    let from = (at.max(0.0) * RATE as f64).round() as usize;
    let to = from + levels.len();
    if existing.len() < to {
        existing.resize(to, 0);
    }
    existing[from..to].copy_from_slice(levels);
    existing
}

/// Saves `levels`, read from a section of VOD `vod_id` from `at` seconds,
/// at their place among its saved levels.
pub fn merge(dir: &Path, vod_id: i64, at: f64, levels: &[u8]) -> Result<()> {
    save(dir, vod_id, &merged(load(dir, vod_id).unwrap_or_default(), at, levels))
}

/// VOD `vod_id`'s saved levels, if any.
pub fn load(dir: &Path, vod_id: i64) -> Option<Vec<u8>> {
    fs::read(path(dir, vod_id)).ok()
}

/// What tells `file` from another in its place, whatever its date, and from
/// itself since it changed: its size, and when it last did. None if it can't
/// be looked at.
pub fn mark_of(file: &Path) -> Option<String> {
    let meta = fs::metadata(file).ok()?;
    let changed = meta.modified().ok().and_then(|at| at.duration_since(UNIX_EPOCH).ok());
    Some(format!("{} {}", meta.len(), changed.map_or(0, |d| d.as_nanos())))
}

/// Whether VOD `vod_id`'s saved levels are of `file`, which it plays from, as
/// the file is now. Levels from before its video was kept can be only some
/// stretches', and a file replaced sounds unlike them. A file that can't be
/// looked at says nothing against them.
///
/// Those of no file noted (a transcription's audio, or saved up to 0.7.3) go
/// by the dates: not once the file has changed since, unless it's dated
/// ahead of the clock.
pub fn are_of(dir: &Path, vod_id: i64, file: &Path) -> bool {
    let changed = |path: &Path| fs::metadata(path).and_then(|m| m.modified());
    let Ok(saved) = changed(&path(dir, vod_id)) else { return false };
    let Some(mark) = mark_of(file) else { return true };
    match fs::read_to_string(note_path(dir, vod_id)) {
        Ok(noted) => noted == mark,
        Err(_) => !changed(file).is_ok_and(|at| at > saved && at <= SystemTime::now()),
    }
}

/// How long ago the file VOD `vod_id`'s levels are of was noted, by the
/// clock (either way: it may have been set back since); None if none is.
pub fn noted(dir: &Path, vod_id: i64) -> Option<Duration> {
    let at = fs::metadata(note_path(dir, vod_id)).and_then(|m| m.modified()).ok()?;
    Some(at.elapsed().unwrap_or_else(|ahead| ahead.duration()))
}

/// Where VOD `vod_id`'s levels are, and the note of what they're of, to go
/// with it (it's erased).
pub fn files(dir: &Path, vod_id: i64) -> [PathBuf; 2] {
    [path(dir, vod_id), note_path(dir, vod_id)]
}

/// The VOD a file named `name` holds the levels of, or the note beside them,
/// and whether it's whole (`path`, `note_path`) or being written (`put`);
/// None for a file `put` didn't make.
fn levels_of(name: &str) -> Option<(i64, bool)> {
    let (id, rest) = name.split_once(".peaks")?;
    let whole = rest.is_empty() || rest == ".of";
    if !whole && !(rest.starts_with('.') && rest.ends_with(".tmp")) {
        return None;
    }
    let id = id.parse::<i64>().ok().filter(|n| n.to_string() == id)?;
    Some((id, whole))
}

/// Removes the levels in `dir` of VODs not in `library` (deleted while a
/// download was writing one, say), and any left half-written. Any other
/// file there, or a link, isn't the app's and stays; so does all of it where
/// the folder itself is a link, to one of the user's.
pub fn tidy(dir: &Path, library: &[i64]) {
    if dir.is_symlink() {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let Some((id, whole)) = levels_of(&entry.file_name().to_string_lossy()) else { continue };
        if !(whole && library.contains(&id)) && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests;
