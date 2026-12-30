//! What the index of an MP4 or MOV file says of seeking in it (`early`).
//!
//! ffmpeg goes to a time in one by when its frames are decoded, not by when
//! they're shown: to the last keyframe decoded by then, less the time the
//! file's first frame waits to be shown. A keyframe can wait longer than the
//! first did: the frames shown just before it are then decoded after it, as
//! they refer to it and to those before it (an open GOP: x265's default, an
//! option of x264's, usual in MPEG-2), or the picture stood still before it, and
//! it waits as long as that did. Asked for a time in that wait, ffmpeg starts
//! from the keyframe, from which what shows then can't be decoded, and the first
//! frame out is the keyframe: one from later, by seconds after a long still.
//! (Matroska's index has when its keyframes are shown.)

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::Path;

/// The times in file `path` for which ffmpeg starts from a keyframe that shows
/// only later: for each such keyframe, from when ffmpeg goes to it until it
/// shows, in seconds from the file's start. Empty if there are none, as in most
/// files. None if the file has no picture, or isn't an MP4 or MOV file, or has
/// more of an index than any real one (`MOST_READ`).
///
/// A fragmented file has the times of its frames in the fragments, all through
/// it, and they aren't looked at: none.
pub fn early(path: &Path) -> Option<Vec<Range<f64>>> {
    let file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let mut boxes = Boxes { file: BufReader::with_capacity(BUFFER as usize, file), left: MOST_READ };
    let index = boxes.find(0..len, b"moov")?;
    let movie = boxes.ticks(index.clone(), b"mvhd")?;
    // The file starts where the first of its tracks does.
    let (mut start, mut early) = (f64::INFINITY, None);
    let mut rest = index;
    while let Some(track) = boxes.find(rest.clone(), b"trak") {
        rest.start = track.end;
        if let Some((starts, waits)) = boxes.track(track, movie) {
            start = start.min(starts);
            early = early.or(waits);
        }
    }
    let early: Vec<Range<f64>> = early?;
    Some(early.into_iter().map(|times| times.start - start..times.end - start).collect())
}

/// How much later than it's gone to a keyframe shows, in seconds, for the times
/// between to count: ones written to the millisecond are up to two off.
const LEAST: f64 = 0.003;

/// The most bytes read of a file. Ten hours at 60 frames a second have 17 MB
/// of what's read here, and as much again where no two follow each other at the
/// same distance. A file can be made to say that it has gigabytes, which
/// would take as much memory, or millions of boxes, which would take minutes.
const MOST_READ: u64 = 64 << 20;

/// The bytes read at a time, so also for each box, however small.
const BUFFER: u64 = 8 << 10;

/// An MP4 file, which is boxes in boxes: each its size and its name, four
/// bytes both, and then what it holds. A box is told here by where what it
/// holds is in the file.
struct Boxes {
    file: BufReader<File>,
    /// What may still be read of `MOST_READ`.
    left: u64,
}

impl Boxes {
    /// When `track` starts, in seconds, and if it's a picture its `early`, not
    /// yet counted from the file's start; None if it's neither that nor sound.
    /// `movie` is how many ticks a second the edit list's lengths are in.
    fn track(&mut self, track: Range<u64>, movie: f64) -> Option<(f64, Option<Vec<Range<f64>>>)> {
        let media = self.find(track.clone(), b"mdia")?;
        let handler = self.find(media.clone(), b"hdlr")?;
        self.at(handler.start + 8)?;
        let kind = self.bytes::<4>()?;
        if ![b"vide", b"soun"].contains(&&kind) {
            return None;
        }
        // The first edit with something in it: when it starts, and from which
        // of the track's own times.
        let edit = self.edit(track).map(|(after, from)| (after / movie, from));
        if kind == *b"soun" {
            return Some((edit.map_or(0.0, |(after, _)| after), None));
        }
        let ticks = self.ticks(media.clone(), b"mdhd")?;
        let info = self.find(media, b"minf")?;
        let tables = self.find(info, b"stbl")?;

        // How many ticks after it's decoded each frame is shown, in runs of
        // frames. Without it each is shown as it's decoded.
        let Some(waits) = self.find(tables.clone(), b"ctts") else {
            return Some((edit.map_or(0.0, |(after, _)| after), Some(Vec::new())));
        };
        // The keyframes, by number, from 1; `stps` has QuickTime's of an open
        // GOP. Without either every frame is one.
        let mut keyframes = Vec::new();
        for name in [b"stss", b"stps"] {
            if let Some(table) = self.find(tables.clone(), name) {
                keyframes.extend(self.rows::<1>(table)?.map(|[number]| u64::from(number)));
            }
        }
        keyframes.sort_unstable();
        // When each of them is decoded, in ticks from the first frame, by how
        // long each frame lasts, in runs of frames.
        let lasts = self.find(tables, b"stts")?;
        let mut decoded = Vec::with_capacity(keyframes.len());
        let (mut past, mut time) = (1, 0.0);
        for [frames, each] in self.rows::<2>(lasts)? {
            let (frames, each) = (u64::from(frames), f64::from(each));
            while let Some(&number) = keyframes.get(decoded.len()).filter(|number| **number < past + frames) {
                decoded.push(time + (number as f64 - past as f64) * each);
            }
            past += frames;
            time += frames as f64 * each;
        }
        let mut keyframes = keyframes.into_iter().zip(decoded).peekable();
        let (mut first, mut past, mut early) = (None, 1, Vec::new());
        for [frames, wait] in self.rows::<2>(waits)? {
            // (Below 0 in version 1, and in some files of version 0.)
            let wait = f64::from(wait as i32);
            let first = *first.get_or_insert(wait);
            // Without an edit list the track starts at its own 0. Where one
            // starts the picture at its first frame, as nearly every file's
            // does, ffmpeg takes that one's wait off all; not where it starts
            // later, as in a file cut without encoding.
            let (after, from) = edit.unwrap_or((0.0, 0.0));
            let off = if edit.is_some() && from == first { first } else { 0.0 };
            past += u64::from(frames);
            while let Some((_, decoded)) = keyframes.next_if(|(number, _)| *number < past) {
                let shown = after + (decoded + wait - from) / ticks;
                let waits = (wait - off) / ticks;
                if waits > LEAST {
                    early.push(shown - waits..shown);
                }
            }
        }
        let starts = edit.map_or(first.unwrap_or(0.0) / ticks, |(after, _)| after);
        Some((starts, Some(early)))
    }

    /// The first edit of `track`'s list that isn't empty, if it has a list: how
    /// long the empty ones before it are, in the movie's ticks, and where in
    /// the track's own times it starts, in the track's.
    fn edit(&mut self, track: Range<u64>) -> Option<(f64, f64)> {
        let edits = self.find(track, b"edts")?;
        let list = self.find(edits, b"elst")?;
        self.at(list.start)?;
        let [version, ..] = self.bytes::<4>()?;
        // The length, the start and the speed; the first two are of eight
        // bytes each in version 1.
        let eight = |high: u32, low: u32| (u64::from(high) << 32 | u64::from(low)) as i64;
        let rows: Vec<(i64, i64)> = if version == 1 {
            self.rows::<5>(list)?.map(|[a, b, c, d, _]| (eight(a, b), eight(c, d))).collect()
        } else {
            self.rows::<3>(list)?.map(|[length, start, _]| (i64::from(length), i64::from(start as i32))).collect()
        };
        let mut after = 0.0;
        for (length, start) in rows {
            if start >= 0 {
                return Some((after, start as f64));
            }
            after += length as f64;
        }
        None
    }

    /// How many ticks a second the times under the header `name` in `within`
    /// are counted in: it's after two times, of eight bytes each in version 1.
    fn ticks(&mut self, within: Range<u64>, name: &[u8; 4]) -> Option<f64> {
        let header = self.find(within, name)?;
        self.at(header.start)?;
        let [version, ..] = self.bytes::<4>()?;
        self.at(header.start + if version == 1 { 20 } else { 12 })?;
        self.number().filter(|ticks| *ticks > 0).map(f64::from)
    }

    /// The first box of this name in `within`.
    fn find(&mut self, within: Range<u64>, name: &[u8; 4]) -> Option<Range<u64>> {
        let mut start = within.start;
        while start + 8 <= within.end {
            self.spend(BUFFER)?;
            self.at(start)?;
            let (size, named) = (self.number()?, self.bytes::<4>()?);
            let (head, size) = match size {
                // To the end; or too long for four bytes, and in eight more.
                0 => (8, within.end - start),
                1 => (16, u64::from_be_bytes(self.bytes()?)),
                size => (8, u64::from(size)),
            };
            let end = start.checked_add(size).filter(|_| size >= head)?;
            if named == *name {
                return Some(start + head..end.min(within.end));
            }
            start = end;
        }
        None
    }

    /// The rows of `table`, of `N` numbers each: after its version, and how
    /// many there are.
    fn rows<const N: usize>(&mut self, table: Range<u64>) -> Option<impl Iterator<Item = [u32; N]>> {
        self.spend(table.end.saturating_sub(table.start))?;
        self.at(table.start + 4)?;
        let rows = u64::from(self.number()?).min(table.end.saturating_sub(table.start + 8) / (4 * N as u64));
        Some((0..rows).map_while(move |_| {
            let mut row = [0; N];
            for number in &mut row {
                *number = self.number()?;
            }
            Some(row)
        }))
    }

    /// Takes `bytes` off what may still be read; None if it's more.
    fn spend(&mut self, bytes: u64) -> Option<()> {
        self.left = self.left.checked_sub(bytes)?;
        Some(())
    }

    /// Goes to `place` in the file, to read from there.
    fn at(&mut self, place: u64) -> Option<()> {
        self.file.seek(SeekFrom::Start(place)).ok().map(|_| ())
    }

    fn number(&mut self) -> Option<u32> {
        self.bytes().map(u32::from_be_bytes)
    }

    fn bytes<const N: usize>(&mut self) -> Option<[u8; N]> {
        let mut bytes = [0; N];
        self.file.read_exact(&mut bytes).ok()?;
        Some(bytes)
    }
}

#[cfg(test)]
pub(crate) mod tests;
