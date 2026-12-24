//! Keeping a whole download that comes in pieces (HLS, DASH) free of holes.
//!
//! yt-dlp fetches eight pieces at once, each to a file of its own
//! (`<file>.part-Frag7`), and appends them in order to `<file>.part`. Where
//! it is, it notes in `<file>.ytdl`, to carry on from. Two things of it can't
//! be relied on:
//!
//! - Asked nothing, it leaves out the pieces it can't get, says nothing of
//!   them and ends well. So it's asked to give up at the first instead
//!   (`GIVE_UP`).
//! - The place it notes is also counted up as pieces after it come in, so it
//!   can be ahead of what `<file>.part` holds, whether it gave up or was
//!   stopped: carried on from there, the pieces between would be missing,
//!   and nothing would say so. So the place is put right by the pieces still
//!   beside, before yt-dlp goes on from it (`settle`) and after it gave up
//!   (`gave_up`).
//!
//! What can't be told apart is downloaded from its start again.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::tools::shown;

/// yt-dlp's options to stop at a piece it can't get, tried ten times with a
/// second between: a site that refuses for a moment gives it by then. Without
/// the pauses it also trips over itself as it stops, and loses its count of
/// what's in (`Failed::lost_count`) nearly each time.
pub(super) const GIVE_UP: [&str; 3] = ["--abort-on-unavailable-fragments", "--retry-sleep", "fragment:1"];

/// A file coming in in pieces.
struct Coming {
    /// `<file>.part`: the pieces before its place, in order.
    part: PathBuf,
    /// `<file>.ytdl`: its place, how many pieces that is.
    notes: PathBuf,
    /// The pieces in files of their own, by number (from 1), and whether each
    /// is all there.
    beside: BTreeMap<u32, (PathBuf, bool)>,
}

/// The files of the download to `out_stem` that are coming in in pieces.
fn coming(out_stem: &Path) -> Vec<Coming> {
    let (Some(dir), Some(stem)) = (out_stem.parent(), out_stem.file_name().and_then(|n| n.to_str())) else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let names: Vec<String> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| name.strip_prefix(stem).is_some_and(|rest| rest.starts_with('.')))
        .collect();
    let files = names.iter().filter_map(|name| name.strip_suffix(".ytdl"));
    files
        .map(|file| {
            let piece = |name: &String| {
                let number = name.strip_prefix(file)?.strip_prefix(".part-Frag")?;
                let whole = number.strip_suffix(".part");
                Some((whole.unwrap_or(number).parse().ok()?, (dir.join(name), whole.is_none())))
            };
            Coming {
                part: dir.join(format!("{file}.part")),
                notes: dir.join(format!("{file}.ytdl")),
                beside: names.iter().filter_map(piece).collect(),
            }
        })
        .collect()
}

impl Coming {
    /// The place noted; None if the note can't be read (yt-dlp was stopped as
    /// it wrote it), from which it would start again.
    fn place(&self) -> Option<u32> {
        let notes: serde_json::Value = serde_json::from_slice(&fs::read(&self.notes).ok()?).ok()?;
        u32::try_from(notes["downloader"]["current_fragment"]["index"].as_u64()?).ok()
    }

    /// Notes that `place` pieces are in.
    fn set_place(&self, place: u32) -> std::io::Result<()> {
        if place == 0 {
            return self.start_over();
        }
        let notes = json!({ "downloader": { "current_fragment": { "index": place }, "extra_state": {} } });
        crate::fresh::write(&self.notes, notes.to_string())
    }

    /// Has yt-dlp start from the first piece again. Those beside are whole,
    /// or carried on from, so they stay for it to use.
    fn start_over(&self) -> std::io::Result<()> {
        // In this order: it starts again too from a place with nothing in.
        crate::fresh::remove(&self.part)?;
        crate::fresh::remove(&self.notes)
    }

    /// How many pieces are beside it whole, from number `first` on.
    fn whole_from(&self, first: u32) -> usize {
        self.beside.range(first..).filter(|(_, (_, whole))| *whole).count()
    }

    /// Whether `piece` is what `.part` ends with: appended already, and only
    /// its own file not deleted yet.
    fn ends_with(&self, piece: &Path) -> bool {
        let same = || -> std::io::Result<bool> {
            let (mut part, piece) = (File::open(&self.part)?, fs::read(piece)?);
            if piece.is_empty() || part.metadata()?.len() < piece.len() as u64 {
                return Ok(false);
            }
            part.seek(SeekFrom::End(-(piece.len() as i64)))?;
            let mut end = vec![0; piece.len()];
            part.read_exact(&mut end)?;
            Ok(end == piece)
        };
        same().unwrap_or(false)
    }
}

/// Puts right the place each file of the download to `out_stem` is carried on
/// from: never past the first piece still beside it.
pub(super) fn settle(out_stem: &Path) -> std::io::Result<()> {
    for file in coming(out_stem) {
        let noted = file.place();
        for (&next, (piece, whole)) in &file.beside {
            let appended = *whole && file.ends_with(piece);
            let place = match noted {
                // Stopped as it noted the place: just after a piece went in,
                // or it can't be told, and yt-dlp starts again by itself.
                None if appended => next,
                None => break,
                Some(place) if place < next => break,
                // It's ahead by the pieces that came in since at most. More,
                // and this piece is one long in, which couldn't be deleted.
                Some(place) if place as usize >= next as usize + file.whole_from(next) => continue,
                Some(_) => {
                    if appended {
                        next
                    } else {
                        next - 1
                    }
                }
            };
            if noted != Some(place) {
                file.set_place(place)?;
            }
            break;
        }
    }
    Ok(())
}

/// What yt-dlp's `log` says of a download it failed at, by its pieces.
struct Failed {
    /// The piece it gave up at, where it names it.
    at: Option<u32>,
    /// It lost its own bookkeeping of one: what's in can't be told.
    lost_count: bool,
    /// It looked for a piece's file in vain, its other way of giving up.
    not_beside: bool,
    /// Every piece it gave up on, the site answered for itself, with
    /// something other than "too many requests".
    answered: bool,
    /// The same, that it isn't there.
    gone: bool,
    /// It refused one (403).
    refused: bool,
}

impl Failed {
    fn read(log: &[String]) -> Self {
        let has = |words: &str| log.iter().any(|l| l.contains(words));
        let tries: Vec<&String> = log.iter().filter(|l| l.contains("Giving up after")).collect();
        let every = |test: &dyn Fn(&str) -> bool| !tries.is_empty() && tries.iter().all(|l| test(l));
        Failed {
            at: log.iter().find_map(|l| {
                let (_, rest) = l.split_once("fragment ")?;
                rest.strip_suffix(" not found, unable to continue")?.parse().ok()
            }),
            // Written to once it had closed the file, or to a full disk.
            lost_count: has("write to closed file") || has("[Errno 28]"),
            not_beside: has("[Errno 2]") && has(".part-Frag"),
            answered: every(&|l| l.contains("HTTP Error ") && !l.contains("HTTP Error 429")),
            gone: every(&|l| l.contains("HTTP Error 404") || l.contains("HTTP Error 410")),
            refused: tries.iter().any(|l| l.contains("HTTP Error 403")),
        }
    }
}

/// A piece yt-dlp couldn't get where it could get others after it, or the
/// VOD's last: the site may not have it, now or ever.
pub(super) struct Lacking {
    file: Coming,
    /// How many pieces are in before it.
    place: u32,
    /// The last piece lacking with it.
    to: u32,
    /// The site refused it (403): some answer so for one they haven't got,
    /// and all do once the pieces' addresses have run out.
    pub refused: bool,
}

impl Lacking {
    /// Which file lacks it, and where: the same each time it's the same piece.
    pub fn at(&self) -> (PathBuf, u32) {
        (self.file.part.clone(), self.place)
    }

    /// Goes on without it.
    pub fn go_past(&self) -> std::io::Result<()> {
        eprintln!("the site hasn't got pieces {} to {} of {}", self.place + 1, self.to, shown(&self.file.part));
        self.file.set_place(self.to)
    }
}

/// After yt-dlp gave up on the download to `out_stem` (saying `log`), puts
/// its place right: before the piece it couldn't get, for a later try to
/// carry on from. Returns that piece if it's one the site may not have, of
/// `total`.
pub(super) fn gave_up(out_stem: &Path, log: &[String], total: Option<u32>) -> std::io::Result<Option<Lacking>> {
    let failed = Failed::read(log);
    for file in coming(out_stem) {
        let next = file.beside.first_key_value().map(|(n, _)| *n);
        let noted = file.place();
        let place = match failed.at {
            _ if failed.lost_count => None,
            Some(at) => at.checked_sub(1),
            // Not named: it's the one after the place, so the next beside is
            // at least two on. Else the place is ahead, by how much can't be told.
            None if failed.not_beside => noted.filter(|p| next.is_none_or(|n| p + 2 <= n)),
            // Something else: nothing of its pieces is known to be wrong
            // (`settle` looks before it goes on).
            None => return Ok(None),
        };
        let Some(place) = place else {
            eprintln!("yt-dlp lost its place in {}, so it's downloaded again", shown(&file.part));
            file.start_over()?;
            continue;
        };
        if noted != Some(place) {
            file.set_place(place)?;
        }
        let after = file.beside.iter().find(|(n, (_, whole))| **n > place + 1 && *whole).map(|(n, _)| n - 1);
        // Refused, it's gone past only by new addresses (`Lacking::refused`).
        let last = total.filter(|t| *t == place + 1 && (failed.gone || failed.refused));
        // yt-dlp takes a place with nothing before it for a mistake, and
        // starts again: a VOD's first piece can't be gone past.
        if let Some(to) = after.filter(|_| failed.answered).or(last).filter(|_| place > 0) {
            return Ok(Some(Lacking { file, place, to, refused: failed.refused }));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests;
