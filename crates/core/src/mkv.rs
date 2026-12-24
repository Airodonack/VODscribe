//! How far a Matroska file still being written holds whole (`written`).
//! Footage sections download as Matroska (`fetch::Wanted::Section`), which
//! ffmpeg writes a cluster at a time, each with its size, so what's there of
//! one can be read, up to its last whole cluster, while the rest comes in.
//! And where one ends whose header doesn't say (`length`).

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

const EBML: u32 = 0x1A45_DFA3;
const SEGMENT: u32 = 0x1853_8067;
const INFO: u32 = 0x1549_A966;
const TIMESTAMP_SCALE: u32 = 0x2A_D7B1;
const CLUSTER: u32 = 0x1F43_B675;
const CLUSTER_TIMESTAMP: u32 = 0xE7;
const SIMPLE_BLOCK: u32 = 0xA3;
const BLOCK_GROUP: u32 = 0xA0;
const BLOCK: u32 = 0xA1;

/// How far into Matroska file `path` (in its seconds) each of its tracks is
/// whole, the least of them: to the last frame of each in the clusters written
/// whole. None if it isn't Matroska, or has no whole cluster yet.
pub fn written(path: &Path) -> Option<f64> {
    Reading::default().written(path)
}

/// What's been read of a Matroska file still being written: each look at how
/// far it's whole (`written`) reads on from the last whole cluster of the
/// look before. A long VOD's file is many GB, looked at twice a second for
/// as long as it downloads.
#[derive(Default)]
pub struct Reading {
    /// The last whole cluster read: where it is, and its size.
    cluster: Option<(u64, u64)>,
    /// The file's timestamp scale, if its info gave one.
    scale: Option<u64>,
    /// Each track's latest frame, in the file's ticks.
    last: HashMap<u64, i64>,
}

impl Reading {
    /// `written` of the file at `path`, as it is now.
    pub fn written(&mut self, path: &Path) -> Option<f64> {
        let file = File::open(path).ok()?;
        let len = file.metadata().ok()?.len();
        let mut r = Reader { inner: BufReader::with_capacity(64 << 10, file), pos: 0, len };
        let (id, size) = r.header()?;
        if id != EBML {
            return None;
        }
        r.skip(size?)?;
        let (id, size) = r.header()?;
        if id != SEGMENT {
            return None;
        }
        // Its size is written once it's done, if ever.
        let end = size.map_or(len, |s| (r.pos + s).min(len));
        let start = r.pos;
        // Without that cluster where it was, the file was begun again.
        if !self.cluster.is_some_and(|(at, size)| r.past_cluster(at, size).is_some()) {
            *self = Reading::default();
            r.to(start)?;
        }
        while r.pos < end {
            let at = r.pos;
            let Some((id, Some(size))) = r.header() else { break };
            let child_end = r.pos + size;
            if child_end > len {
                break;
            }
            // Something malformed in it: what came before still counts.
            let read = match id {
                INFO => r.info(child_end, &mut self.scale),
                CLUSTER => r.cluster(child_end, &mut self.last),
                _ => Some(()),
            };
            if read.and_then(|()| r.to(child_end)).is_none() {
                break;
            }
            if id == CLUSTER {
                self.cluster = Some((at, size));
            }
        }
        let least = self.last.values().min()?;
        Some(*least as f64 * self.scale.unwrap_or(1_000_000) as f64 / 1e9)
    }
}

struct Reader {
    inner: BufReader<File>,
    pos: u64,
    len: u64,
}

impl Reader {
    fn byte(&mut self) -> Option<u8> {
        let mut b = [0];
        self.inner.read_exact(&mut b).ok()?;
        self.pos += 1;
        Some(b[0])
    }

    /// A variable-length number: its length is told by its first byte's
    /// leading zeros. An element's ID keeps that marker; a size doesn't.
    fn varint(&mut self, keep_marker: bool) -> Option<(u64, u32)> {
        let first = self.byte()?;
        let length = first.leading_zeros() + 1;
        if length > 8 {
            return None;
        }
        let mut value = if keep_marker { first as u64 } else { (first as u64) & (0xFF >> length) };
        for _ in 1..length {
            value = (value << 8) | self.byte()? as u64;
        }
        Some((value, length))
    }

    /// An element's ID and size (None where it's unknown: all ones).
    fn header(&mut self) -> Option<(u32, Option<u64>)> {
        if self.pos >= self.len {
            return None;
        }
        let (id, _) = self.varint(true)?;
        let (size, length) = self.varint(false)?;
        let unknown = size == (1u64 << (7 * length)) - 1;
        Some((id as u32, (!unknown).then_some(size)))
    }

    fn uint(&mut self, size: u64) -> Option<u64> {
        if size > 8 {
            return None;
        }
        let mut value = 0;
        for _ in 0..size {
            value = (value << 8) | self.byte()? as u64;
        }
        Some(value)
    }

    /// A block's track and time (its cluster's, `at`, and its own after it):
    /// the latest yet of its track goes in `last`.
    fn block(&mut self, at: i64, last: &mut HashMap<u64, i64>) -> Option<()> {
        let (track, _) = self.varint(false)?;
        let time = at + i16::from_be_bytes([self.byte()?, self.byte()?]) as i64;
        let latest = last.entry(track).or_insert(time);
        *latest = (*latest).max(time);
        Some(())
    }

    /// Past the cluster of `size` bytes that begins at `at`; None if there's
    /// none there.
    fn past_cluster(&mut self, at: u64, size: u64) -> Option<()> {
        self.to(at)?;
        (self.header()? == (CLUSTER, Some(size))).then_some(())?;
        self.skip(size)
    }

    /// The segment's info, to `end`: its timestamp scale goes in `scale`.
    fn info(&mut self, end: u64, scale: &mut Option<u64>) -> Option<()> {
        while self.pos < end {
            let (id, size) = self.header()?;
            let size = size?;
            if id == TIMESTAMP_SCALE {
                *scale = Some(self.uint(size)?);
            } else {
                self.skip(size)?;
            }
        }
        Some(())
    }

    /// A whole cluster, to `end`: each track's latest frame in it goes in `last`.
    fn cluster(&mut self, end: u64, last: &mut HashMap<u64, i64>) -> Option<()> {
        let mut at = 0i64;
        while self.pos < end {
            let (id, size) = self.header()?;
            let next = self.pos + size?;
            match id {
                CLUSTER_TIMESTAMP => at = self.uint(next - self.pos)? as i64,
                SIMPLE_BLOCK => self.block(at, last)?,
                BLOCK_GROUP => {
                    while self.pos < next {
                        let (id, size) = self.header()?;
                        let inner = self.pos + size?;
                        if id == BLOCK {
                            self.block(at, last)?;
                        }
                        self.to(inner)?;
                    }
                }
                _ => {}
            }
            self.to(next)?;
        }
        Some(())
    }

    fn skip(&mut self, size: u64) -> Option<()> {
        self.to(self.pos + size)
    }

    fn to(&mut self, pos: u64) -> Option<()> {
        if pos > self.len {
            return None;
        }
        if pos != self.pos {
            let by = i64::try_from(pos as i128 - self.pos as i128).ok()?;
            self.inner.seek_relative(by).ok()?;
            self.pos = pos;
        }
        Some(())
    }
}

/// How far from its end a file's last cluster is looked for (`length`): one
/// begins every few seconds, or every few MB.
const SEARCHED: u64 = 64 << 20;

/// When the last frame of Matroska file `path` is, in its seconds: how long
/// it plays, where its header doesn't say. That's written once a recording
/// ends: never by a browser, nor by a program that was killed (what .mkv is
/// recorded to for). Read from its end back, to its last cluster with a frame
/// in it, as reading all of a long recording would take minutes. None if it
/// isn't Matroska, or holds no frame.
pub fn length(path: &Path) -> Option<f64> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let mut r = Reader { inner: BufReader::with_capacity(64 << 10, File::open(path).ok()?), pos: 0, len };
    let (id, size) = r.header()?;
    if id != EBML {
        return None;
    }
    r.skip(size?)?;
    if r.header()?.0 != SEGMENT {
        return None;
    }
    // Its info comes before its clusters.
    let mut scale = None;
    let clusters = loop {
        let at = r.pos;
        let (id, size) = r.header()?;
        if id == CLUSTER {
            break at;
        }
        let end = r.pos + size?;
        if id == INFO {
            r.info(end, &mut scale)?;
        }
        r.to(end)?;
    };
    let id = CLUSTER.to_be_bytes();
    let mut end = len;
    while end > clusters && len - end < SEARCHED {
        let from = end.saturating_sub(1 << 20).max(clusters);
        // With what an ID begun in it needs of the part after it, read before.
        let mut part = vec![0; ((end + 3).min(len) - from) as usize];
        file.seek(SeekFrom::Start(from)).ok()?;
        file.read_exact(&mut part).ok()?;
        for at in (0..part.len().saturating_sub(3)).rev().filter(|&at| part[at..at + 4] == id) {
            // Its frames, up to where the file is cut off or something else
            // follows: a browser's doesn't say its size. By chance those four
            // bytes can be a picture's: no frame follows them.
            let mut last = HashMap::new();
            r.to(from + at as u64)?;
            if let Some((_, size)) = r.header() {
                let end = size.map_or(len, |size| (r.pos + size).min(len));
                let _ = r.cluster(end, &mut last);
            }
            if let Some(latest) = last.values().max() {
                return Some(*latest as f64 * scale.unwrap_or(1_000_000) as f64 / 1e9);
            }
        }
        end = from;
    }
    None
}

#[cfg(test)]
mod tests;
