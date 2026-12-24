//! What the index of an MP4 or MOV file says of seeking in it (`lead`).
//!
//! ffmpeg goes to a time in one by when its frames are decoded, not by when
//! they're shown: to the last keyframe decoded by then, less the time the
//! file's first frame waits to be shown. A keyframe can wait longer than the
//! first did: the frames shown just before it are then decoded after it, as
//! they refer to it and to those before it (an open GOP: x265's default, an
//! option of x264's, usual in MPEG-2), or the frame rate varies. Asked for one
//! of those frames, ffmpeg starts from the keyframe, from which it can't be
//! decoded, and the first frame out is the keyframe: one from later.
//! (Matroska's index has when its keyframes are shown.)

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::Path;

/// How long before one of its keyframes a time in file `path` can be for which
/// ffmpeg starts from that keyframe: seconds, the most there is, 0 if there's
/// none. None if the file has no picture, or isn't an MP4 or MOV file, or has
/// more of an index than any real one (`MOST_READ`).
///
/// A fragmented file has the times of its frames in the fragments, all through
/// it, and they aren't looked at: 0.
pub fn lead(path: &Path) -> Option<f64> {
    let file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let mut boxes = Boxes { file: BufReader::with_capacity(BUFFER as usize, file), left: MOST_READ };
    let mut rest = boxes.find(0..len, b"moov")?;
    loop {
        let track = boxes.find(rest.clone(), b"trak")?;
        rest.start = track.end;
        if let Some(lead) = boxes.lead(track) {
            return Some(lead);
        }
    }
}

/// The most bytes read of a file. Ten hours at 60 frames a second have 17 MB
/// of what's read here. A file can be made to say that it has gigabytes, which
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
    /// `lead` of a file whose picture is `track`; None if that's no picture.
    fn lead(&mut self, track: Range<u64>) -> Option<f64> {
        let media = self.find(track.clone(), b"mdia")?;
        let handler = self.find(media.clone(), b"hdlr")?;
        self.at(handler.start + 8)?;
        if self.bytes::<4>()? != *b"vide" {
            return None;
        }
        // Ticks a second: after two times, of eight bytes each in version 1.
        let header = self.find(media.clone(), b"mdhd")?;
        self.at(header.start)?;
        let [version, ..] = self.bytes::<4>()?;
        self.at(header.start + if version == 1 { 20 } else { 12 })?;
        let ticks = self.number().filter(|ticks| *ticks > 0)?;
        let info = self.find(media, b"minf")?;
        let tables = self.find(info, b"stbl")?;

        // How many ticks after it's decoded each frame is shown, in runs of
        // frames. Without it each is shown as it's decoded.
        let Some(waits) = self.find(tables.clone(), b"ctts") else { return Some(0.0) };
        // The keyframes, by number, from 1; `stps` has QuickTime's of an open
        // GOP. Without either every frame is one.
        let mut keyframes = Vec::new();
        for name in [b"stss", b"stps"] {
            if let Some(table) = self.find(tables.clone(), name) {
                keyframes.extend(self.rows::<1>(table)?.map(|[number]| number));
            }
        }
        keyframes.sort_unstable();
        let mut keyframes = keyframes.into_iter().map(u64::from).peekable();
        let (mut first, mut longest, mut past) = (None, None, 1);
        for [frames, wait] in self.rows::<2>(waits)? {
            // (Below 0 in version 1, and in some files of version 0.)
            let wait = i64::from(wait as i32);
            first.get_or_insert(wait);
            past += u64::from(frames);
            while keyframes.next_if(|number| *number < past).is_some() {
                longest = longest.max(Some(wait));
            }
        }
        // ffmpeg takes the first frame's off where an edit list starts the
        // picture at that frame, as nearly every file's does. (One can start
        // it later, in a file cut without encoding, and ffmpeg then takes off
        // something else: that isn't looked at, and some of the file's frames
        // still come late.)
        let edits = self.find(track, b"edts").and_then(|edits| self.find(edits, b"elst"));
        let off = first.filter(|_| edits.is_some()).unwrap_or(0);
        Some(longest.map_or(0.0, |longest| (longest - off).max(0) as f64 / f64::from(ticks)))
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
