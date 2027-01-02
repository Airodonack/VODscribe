//! Ogg files of several streams one after another, as a web radio's recording
//! is, a stream for each song (`local::is_joined`). ffmpeg reads one on from a
//! stream to the next, but its clock doesn't: each joint can be some
//! milliseconds off, a stream of another sample rate runs fast or slow, and a
//! seek loses every stream but one. So each stream is read as a file of its
//! own here (ffmpeg's `subfile`), and where it is on the file's clock comes
//! from the samples its pages count (`links`). Every read goes by that one
//! clock, and one from hours in starts in the stream that's there.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs::File;
use std::io::{BufReader, ErrorKind, Read, Seek};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, mpsc};
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::audio::{SAY_TIMES, Sound, say_times};
use crate::{local, tools};

/// One of a file's streams: its bytes there, and from when to when it plays,
/// in seconds on the file's clock. Each begins as the one before it ends.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub bytes: Range<u64>,
    pub from: f64,
    pub to: f64,
}

/// The most streams, and the most seconds in all, a file is believed to have:
/// each stream takes an ffmpeg of its own, and where its sound ends short of
/// what its pages say, there's silence. One that says more is read as any file.
const MOST_LINKS: usize = 10_000;
const MOST_SECONDS: f64 = 1000.0 * 3600.0;

/// How many seconds before the time asked a stream is read from, what's before
/// it dropped: where ffmpeg's seek lands in a Vorbis stream, its times can be
/// some 20 ms off till the next page, a second or less on.
pub const BEFORE: f64 = 2.0;

/// What's known of each file, as it was then, so that not each jump in one
/// reads all of it.
static KNOWN: LazyLock<Mutex<HashMap<Version, Known>>> = LazyLock::new(Default::default);
type Version = (PathBuf, local::Version);

enum Known {
    Found(Found),
    /// It's being read, and these are told.
    Reading(Vec<mpsc::Sender<Told>>),
}

/// None: it's not a file read by its streams.
type Found = Option<Arc<Vec<Link>>>;
type Told = Result<Found, Arc<std::io::Error>>;

/// The streams of `path`, in order; None if it isn't a joined Ogg, or is one
/// that `scan` doesn't take or `ffmpeg` can't read by its parts: it's then to
/// be read from its start, as one file. Its pages are all gone through
/// the first time (half a second for 200 MB, but on a slow drive as
/// long as copying it takes). An error once `cancel` is set (`Canceled`), and
/// if that takes longer than `limit`.
pub fn links(ffmpeg: &Path, path: &Path, limit: Duration, cancel: &AtomicBool) -> Result<Found> {
    if !local::is_joined(path) || !tools::reads_parts(ffmpeg) {
        return Ok(None);
    }
    let file = path.to_path_buf();
    once((file.clone(), local::version(path)), limit, cancel, move || scan(File::open(file)?))
}

/// What `read` finds of `file`, which is read once however many ask: those who
/// ask as it's read wait for that. Giving up ends the waiting alone. The
/// reading goes on, so a jump after one given up doesn't begin it again.
fn once(
    file: Version,
    limit: Duration,
    cancel: &AtomicBool,
    read: impl FnOnce() -> std::io::Result<Option<Vec<Link>>> + Send + 'static,
) -> Result<Found> {
    let path = file.0.clone();
    let (tx, rx) = mpsc::channel();
    {
        let mut known = KNOWN.lock().unwrap();
        match known.get_mut(&file) {
            Some(Known::Found(found)) => return Ok(found.clone()),
            Some(Known::Reading(waiting)) => waiting.push(tx),
            None => {
                // On a thread of its own: a drive that's gone can hold a read for ever.
                let reading = file.clone();
                std::thread::Builder::new().name("ogg streams".into()).spawn(move || {
                    // (Or those who wait would for ever.)
                    let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(read));
                    let found = found.unwrap_or_else(|_| Err(ErrorKind::Other.into()));
                    let told: Told = found.map(|found| found.map(Arc::new)).map_err(Arc::new);
                    let mut known = KNOWN.lock().unwrap();
                    let was = match &told {
                        Ok(found) => known.insert(reading, Known::Found(found.clone())),
                        Err(_) => known.remove(&reading),
                    };
                    if let Some(Known::Reading(waiting)) = was {
                        // (One that gave up isn't there to hear.)
                        waiting.iter().for_each(|asked| drop(asked.send(told.clone())));
                    }
                })?;
                // What the file was before is of no more use.
                known.retain(|(of, _), known| *of != path || matches!(known, Known::Reading(_)));
                known.insert(file, Known::Reading(vec![tx]));
            }
        }
    }
    let mut left = limit;
    loop {
        match rx.recv_timeout(tools::STOP_POLL.min(left)) {
            Ok(told) => return told.with_context(|| format!("read {}", tools::shown(&path))),
            Err(mpsc::RecvTimeoutError::Disconnected) => bail!("reading {} stopped", tools::shown(&path)),
            Err(mpsc::RecvTimeoutError::Timeout) => left = left.saturating_sub(tools::STOP_POLL),
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(crate::Canceled.into());
        }
        if left.is_zero() {
            bail!("{} took too long to read.", tools::shown(&path));
        }
    }
}

/// How long a file of `links` is, in seconds.
pub fn length(links: &[Link]) -> f64 {
    links.last().map_or(0.0, |link| link.to)
}

/// What a page begins with: its mark, and the format's one version.
pub(crate) const MARK: &[u8] = b"OggS\0";

/// The bytes of a page before the sizes of its parts.
const HEADER: usize = 27;

/// The most bytes a page takes.
pub(crate) const PAGE: usize = HEADER + 255 + 255 * 255;

/// One page of an Ogg file, whole.
pub(crate) struct Page<'a> {
    bytes: &'a [u8],
    /// The sizes of its parts: a packet ends in each that's under 255.
    parts: &'a [u8],
}

impl<'a> Page<'a> {
    /// The page `bytes` start with; None if that's not all there, or its
    /// checksum isn't right.
    pub(crate) fn at(bytes: &'a [u8]) -> Option<Page<'a>> {
        let bytes = bytes.get(..page_size(bytes))?;
        let parts = bytes.get(HEADER..HEADER + usize::from(bytes[26]))?;
        let sum = u32::from_le_bytes(bytes[22..26].try_into().ok()?);
        (bytes.starts_with(MARK) && checksum(bytes) == sum).then_some(Page { bytes, parts })
    }

    pub(crate) fn size(&self) -> usize {
        self.bytes.len()
    }

    /// It goes on with the packet the page before ended in.
    fn goes_on(&self) -> bool {
        self.bytes[5] & 1 != 0
    }

    /// It's its stream's first.
    pub(crate) fn begins(&self) -> bool {
        self.bytes[5] & 2 != 0
    }

    /// It's its stream's last.
    fn ends(&self) -> bool {
        self.bytes[5] & 4 != 0
    }

    /// How many samples its stream has up to the end of its last whole packet;
    /// -1 if none ends in it.
    fn counts(&self) -> i64 {
        i64::from_le_bytes(self.bytes[6..14].try_into().unwrap())
    }

    /// Its stream's number.
    pub(crate) fn stream(&self) -> [u8; 4] {
        self.bytes[14..18].try_into().unwrap()
    }

    /// Its own number: one more for each page of its stream.
    pub(crate) fn number(&self) -> u32 {
        u32::from_le_bytes(self.bytes[18..22].try_into().unwrap())
    }

    /// What it has of each packet: its bytes here, and whether it ends here.
    fn packets(&self) -> impl Iterator<Item = (&'a [u8], bool)> {
        let mut rest = self.body();
        self.parts.chunk_by(|part, _| *part == 255).map(move |parts| {
            let (packet, after) = rest.split_at(parts.iter().map(|part| usize::from(*part)).sum());
            rest = after;
            (packet, parts.last() != Some(&255))
        })
    }

    fn body(&self) -> &'a [u8] {
        &self.bytes[HEADER + self.parts.len()..]
    }
}

/// How many bytes the page that `bytes` start with takes, as far as they say:
/// without all of its header, that header's; `PAGE` at most.
fn page_size(bytes: &[u8]) -> usize {
    let parts = HEADER + bytes.get(26).map_or(0, |parts| usize::from(*parts));
    parts + bytes.get(HEADER..parts).map_or(0, |parts| parts.iter().map(|part| usize::from(*part)).sum())
}

/// The checksum of a page (a CRC of 32 bits), which is made with its own place
/// in it, bytes 22 to 25, at 0.
fn checksum(page: &[u8]) -> u32 {
    const OF_A_BYTE: [u32; 256] = {
        let mut sums = [0; 256];
        let mut byte = 0;
        while byte < 256 {
            let mut sum = (byte as u32) << 24;
            let mut bit = 0;
            while bit < 8 {
                sum = (sum << 1) ^ if sum >> 31 == 1 { 0x04c1_1db7 } else { 0 };
                bit += 1;
            }
            sums[byte] = sum;
            byte += 1;
        }
        sums
    };
    let add = |sum: u32, byte: &u8| (sum << 8) ^ OF_A_BYTE[usize::from((sum >> 24) as u8 ^ byte)];
    let sum = page[..22].iter().fold(0, add);
    page[26..].iter().fold([0; 4].iter().fold(sum, add), add)
}

/// What a stream's first packet says of its sound.
struct Kind {
    rate: u32,
    /// Samples counted that aren't heard (Opus').
    skip: u16,
    /// How many packets after it are headers too.
    headers: u32,
    packets: Packets,
}

/// How many samples a packet holds.
enum Packets {
    /// Each the same.
    Same(u32),
    /// As each says itself.
    Opus,
    /// Half of its block, one of these two sizes, and half of the one before.
    Vorbis([u32; 2]),
}

impl Kind {
    /// None if the packet is of a kind not known here, or says what no sound is.
    fn of(head: &[u8]) -> Option<Kind> {
        let long = |at: usize| Some(u32::from_le_bytes(head.get(at..at + 4)?.try_into().ok()?));
        let short = |at: usize| Some(u16::from_be_bytes(head.get(at..at + 2)?.try_into().ok()?));
        // (A FLAC's are one more than it says.)
        let mut channels = 1;
        let kind = if head.starts_with(b"\x01vorbis\0\0\0\0") {
            // (The sizes are powers of two.)
            let sizes = [head.get(28)? & 15, head.get(28)? >> 4];
            let known = sizes[0] <= sizes[1] && sizes.iter().all(|size| (6..=13).contains(size));
            let packets = Packets::Vorbis(known.then(|| sizes.map(|size| 1 << size))?);
            channels = u32::from(*head.get(11)?);
            Kind { rate: long(12)?, skip: 0, headers: 2, packets }
        } else if head.starts_with(b"OpusHead") {
            // (A version of 16 or more is another format.)
            channels = if *head.get(8)? < 16 { u32::from(*head.get(9)?) } else { 0 };
            Kind { rate: 48_000, skip: short(10)?.swap_bytes(), headers: 1, packets: Packets::Opus }
        } else if head.starts_with(b"\x7fFLAC") && head.get(9..)?.starts_with(b"fLaC") {
            let rate = u32::from_be_bytes([0, *head.get(27)?, *head.get(28)?, *head.get(29)?]) >> 4;
            // (Its least and its most, 0 where it doesn't say.)
            let samples = short(17).filter(|least| *least > 0 && short(19) == Some(*least))?;
            let headers = short(7).filter(|headers| *headers > 0)?;
            Kind { rate, skip: 0, headers: headers.into(), packets: Packets::Same(samples.into()) }
        } else if head.starts_with(b"Speex   ") {
            // A frame is of 20 ms, and a packet of a few. (One of more than
            // 16 kHz an ffmpeg before 9 plays at half its speed, so half of it
            // would be cut off: read from its start, all of it is there.)
            let (frame, frames, rate) = (long(56)?, long(64)?, long(36)?);
            if !(1..=4096).contains(&frame) || !(1..=255).contains(&frames) || long(68)? != 0 || rate > 16_000 {
                return None;
            }
            channels = long(48)?;
            Kind { rate, skip: 0, headers: 1, packets: Packets::Same(frame.checked_mul(frames)?) }
        } else {
            return None;
        };
        (channels > 0 && (1000..=1_000_000).contains(&kind.rate)).then_some(kind)
    }
}

/// How many samples the Opus packet that starts with `head` holds (RFC 6716,
/// section 3.1).
fn of_opus(head: &[u8]) -> Option<u32> {
    let first = *head.first()?;
    let frame = match first >> 3 {
        kind @ 0..12 => [480, 960, 1920, 2880][usize::from(kind % 4)],
        kind @ 12..16 => [480, 960][usize::from(kind % 2)],
        kind => [120, 240, 480, 960][usize::from(kind % 4)],
    };
    let frames = match first % 4 {
        0 => 1,
        3 => u32::from(head.get(1)? % 64),
        _ => 2,
    };
    Some(frame * frames).filter(|samples| (1..=5760).contains(samples))
}

/// A stream being gone through.
struct Open {
    at: u64,
    stream: [u8; 4],
    kind: Kind,
    /// Its last page's number, and whether that says it's the last.
    number: u32,
    ended: bool,
    /// How many headers are still to come.
    headers: u32,
    /// The first bytes of a packet that goes on in the next page.
    unfinished: Option<Vec<u8>>,
    /// The size of the last block (`Packets::Vorbis`).
    block: Option<u32>,
    /// What it counted before its first sound: recorded from partway in, it
    /// counts from where it was. And whether that's `sure`: of a Vorbis stream
    /// it's worked out from how its packets usually say their size, which is
    /// right if it is for a page whose samples are known.
    start: i64,
    sure: bool,
    /// What its last page with sound counts up to, and whether that's all that
    /// its packets hold: only at its end are there fewer.
    last: Option<(i64, bool)>,
}

impl Open {
    /// The stream `page`, at byte `at`, begins; None if it isn't one known here.
    fn new(page: &Page, at: u64) -> Option<Open> {
        let mut packets = page.packets();
        let (head, whole) = packets.next()?;
        let alone = whole && packets.next().is_none() && !page.goes_on() && !page.ends() && page.counts() == 0;
        let kind = Kind::of(head).filter(|_| alone)?;
        Some(Open {
            at,
            stream: page.stream(),
            number: page.number(),
            ended: false,
            headers: kind.headers,
            unfinished: None,
            block: None,
            start: 0,
            sure: true,
            last: None,
            kind,
        })
    }

    /// Takes in its next page; None if it isn't just what comes next.
    fn go_on(&mut self, page: &Page) -> Option<()> {
        // (One recorded from partway in has the numbers from there on, after
        // its headers.)
        let next = self.number.checked_add(1)?;
        let in_turn = page.number() == next || self.headers == 0 && self.last.is_none() && page.number() > next;
        if page.stream() != self.stream || self.ended || !in_turn || page.goes_on() != self.unfinished.is_some() {
            return None;
        }
        (self.number, self.ended) = (page.number(), page.ends());
        let (mut ending, mut headers, mut samples) = (0u32, 0u32, 0i64);
        for (packet, ends) in page.packets() {
            let mut head = self.unfinished.take().unwrap_or_default();
            head.extend(packet.iter().take(2 - head.len().min(2)));
            if !ends {
                self.unfinished = Some(head);
                continue;
            }
            ending += 1;
            if self.headers > 0 {
                (self.headers, headers) = (self.headers - 1, headers + 1);
            } else {
                samples += i64::from(self.samples(&head)?);
            }
        }
        let counts = page.counts();
        if ending == headers {
            // No sound ends in it. (Nor any packet: -1.)
            return (counts == if ending == 0 { -1 } else { 0 }).then_some(());
        }
        if headers > 0 || counts < 0 {
            return None;
        }
        let held = match self.last {
            // (It can begin with a little that isn't to be heard, of 20 ms at most.)
            None => {
                let little = i64::from(self.kind.rate / 50);
                if !page.ends() && samples.checked_sub(counts)? > little {
                    return None;
                }
                self.start = counts.checked_sub(samples)?.max(0);
                self.sure = self.start == 0;
                samples
            }
            // One that holds less was its end.
            Some((last, all)) => counts.checked_sub(last).filter(|held| all && (0..=samples).contains(held))?,
        };
        self.sure |= self.last.is_some() && samples > 0 && held == samples;
        self.last = Some((counts, held == samples));
        Some(())
    }

    /// How many samples the packet that starts with `head` gives.
    fn samples(&mut self, head: &[u8]) -> Option<u32> {
        match self.kind.packets {
            Packets::Same(samples) => Some(samples),
            Packets::Opus => of_opus(head),
            Packets::Vorbis(sizes) => {
                // (Its first bit says it's sound, and the next which size.)
                let first = head.first().filter(|first| **first % 2 == 0)?;
                let block = sizes[usize::from(first / 2 % 2)];
                let before = self.block.replace(block);
                Some(before.map_or(0, |before| before / 4 + block / 4))
            }
        }
    }

    /// How long it is; None without sound, or if that can't be told.
    fn seconds(&self) -> Option<f64> {
        let samples = self.last?.0.checked_sub(self.start)?.checked_sub(self.kind.skip.into())?;
        (samples > 0 && self.sure).then(|| samples as f64 / f64::from(self.kind.rate))
    }
}

/// Reads on into `held`, of which `len` bytes are read, up to `to` or the
/// file's end; how many are then.
fn fill(file: &mut impl Read, held: &mut [u8], mut len: usize, to: usize) -> std::io::Result<usize> {
    while len < to {
        match file.read(&mut held[len..to]) {
            Ok(0) => break,
            Ok(read) => len += read,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(len)
}

/// The streams of `file`, an Ogg, by its pages. Anyone can send one, so it's
/// taken only where all of it is just as it should be: whole pages from its
/// first byte to its last, each checksum right, one stream at a time, none of
/// a number there was before, each page following on the one before it, and
/// counting as many samples as its packets hold. Anything else is None.
/// Reading it from its start is slower, but every song is heard.
///
/// But for a recorder that lost its connection and went on: its stream stops
/// inside a page, and there the next one begins. Its sound goes up to the last
/// whole page, as ffmpeg's does. (Counted from its start, `local::counted`,
/// such a file's length would be wrong where the rates differ.) And for a
/// recording that was stopped while it was written, as most are: it ends
/// inside a page, and its sound too goes up to the last whole one.
fn scan(file: impl Read + Seek) -> std::io::Result<Option<Vec<Link>>> {
    let mut file = BufReader::with_capacity(1 << 20, file);
    let (mut links, mut open, mut seen) = (Vec::<Link>::new(), None::<Open>, HashSet::new());
    // Ends `open` at byte `end`; None if the file isn't to be read by its streams.
    let close = |links: &mut Vec<Link>, open: Open, end: u64| {
        let (from, seconds) = (length(links), open.seconds()?);
        links.push(Link { bytes: open.at..end, from, to: from + seconds });
        (links.len() <= MOST_LINKS && from + seconds <= MOST_SECONDS).then_some(())
    };
    // Room for a page, and for the one that begins inside it.
    let mut held = vec![0; 2 * PAGE];
    // Where the page is.
    let mut at = 0u64;
    loop {
        let mut len = 0;
        // (Its header, then its parts' sizes, then those: each says how much more there is.)
        loop {
            let to = page_size(&held[..len]);
            len = fill(&mut file, &mut held, len, to)?;
            if len < to || to == page_size(&held[..len]) {
                break;
            }
        }
        if len == 0 {
            break;
        }
        let Some(page) = Page::at(&held[..len]) else {
            // Broken off, if the next stream begins inside it.
            let (size, read) = (page_size(&held[..len]), fill(&mut file, &mut held, len, 2 * PAGE)?);
            let next = (1..size.min(read)).find(|n| held[*n..read].starts_with(MARK));
            let next = next.filter(|n| Page::at(&held[*n..read]).is_some_and(|page| page.begins()));
            // Or stopped, if the file ends inside it with no other page's start in what's left.
            let part = held[..read].starts_with(MARK) || MARK.starts_with(&held[..read]);
            let stopped = read < size && !(1..read).any(|n| held[n..read].starts_with(MARK));
            let Some(broken) = open.take().filter(|_| part) else { return Ok(None) };
            if close(&mut links, broken, at).is_none() {
                return Ok(None);
            }
            let Some(next) = next else { return Ok((stopped && links.len() > 1).then_some(links)) };
            file.seek_relative(next as i64 - read as i64)?;
            at += next as u64;
            continue;
        };
        let taken = if page.begins() {
            let ended =
                open.take().is_none_or(|open| open.unfinished.is_none() && close(&mut links, open, at).is_some());
            open = Open::new(&page, at).filter(|_| ended && seen.insert(page.stream()));
            open.is_some()
        } else {
            open.as_mut().is_some_and(|open| open.go_on(&page).is_some())
        };
        if !taken {
            return Ok(None);
        }
        at += len as u64;
    }
    let whole = open.is_some_and(|open| open.unfinished.is_none() && close(&mut links, open, at).is_some());
    Ok((whole && links.len() > 1).then_some(links))
}

/// Limits the next input of `cmd`, a stream of `path` (`input`), as
/// `tools::ffmpeg_allow` does.
pub fn allow<'a>(cmd: &'a mut Command, path: &Path) -> &'a mut Command {
    let decoders = tools::sound_decoders(path);
    cmd.args(["-format_whitelist", "ogg", "-codec_whitelist", &decoders, "-protocol_whitelist", "file,subfile"])
}

/// What to give ffmpeg's `-i` to read the stream at `bytes` of `path` alone.
pub fn input(path: &Path, bytes: &Range<u64>) -> OsString {
    let mut input = OsString::from(format!("subfile,,start,{},end,{},,:", bytes.start, bytes.end));
    input.push(path);
    input
}

/// How the sound of a joined file is read, as s16.
pub struct Reading<'a> {
    pub ffmpeg: &'a Path,
    pub path: &'a Path,
    /// Samples a second, of each of `channels`.
    pub rate: u32,
    pub channels: usize,
    /// How many times as fast it plays, and ffmpeg's filter for it, if any.
    pub speed: f64,
    pub tempo: Option<String>,
    /// The most samples (of each channel) given at a time.
    pub most: usize,
}

impl Reading<'_> {
    /// Gives `take` the sound of `links` from `from` seconds to `to`, each
    /// stream as long as it says, silence where it has none, and `say` what
    /// ffmpeg complains of. A stream that's damaged is silent where it can't
    /// be read; an error if the file can't be (`tools::cut_off`), or none of it.
    pub fn read(
        &self,
        links: &[Link],
        (from, to): (f64, f64),
        cancel: &AtomicBool,
        mut say: impl FnMut(String),
        mut take: impl FnMut(Vec<i16>) -> Result<()>,
    ) -> Result<()> {
        // Counted from the file's start, so nothing is rounded at each joint.
        let place = |time: f64| (time * f64::from(self.rate) / self.speed).round() as u64;
        let mut at = place(from);
        let (mut heard, mut failed) = (false, None);
        for link in links.iter().filter(|link| link.to > from && link.from < to) {
            let until = place(link.to.min(to));
            let read = self.one(link, (from - link.from).max(0.0), cancel, &mut say, &mut |mut pcm| {
                let left = until.saturating_sub(at);
                pcm.truncate(usize::try_from(left).unwrap_or(usize::MAX).saturating_mul(self.channels));
                at += (pcm.len() / self.channels) as u64;
                heard |= !pcm.is_empty();
                if !pcm.is_empty() {
                    take(pcm)?;
                }
                Ok(at < until)
            })?;
            failed = failed.or(read.err());
            while at < until {
                if cancel.load(Ordering::Relaxed) {
                    return Err(crate::Canceled.into());
                }
                let quiet = (until - at).min(self.most as u64);
                at += quiet;
                take(vec![0; quiet as usize * self.channels])?;
            }
        }
        match failed {
            Some(why) if !heard => Err(why),
            _ => Ok(()),
        }
    }

    /// Gives `take` the sound of one stream, from `from` seconds into it, till
    /// it wants no more. The error within is that stream's alone.
    fn one(
        &self,
        link: &Link,
        from: f64,
        cancel: &AtomicBool,
        say: &mut impl FnMut(String),
        take: &mut impl FnMut(Vec<i16>) -> Result<bool>,
    ) -> Result<Result<()>> {
        let mut cmd = tools::command(self.ffmpeg);
        say_times(allow(&mut cmd, self.path).args(["-nostdin", "-hide_banner"]));
        let before = from.min(BEFORE);
        if from > before {
            cmd.args(["-ss", &format!("{:.6}", from - before)]);
        }
        let mut filters = SAY_TIMES.to_string();
        if before > 0.0 {
            filters = format!("atrim=start={before:.6},asetpts=PTS-{before:.6}/TB,{filters}");
        }
        if let Some(tempo) = &self.tempo {
            filters += &format!(",{tempo}");
        }
        cmd.arg("-i").arg(input(self.path, &link.bytes)).args(["-map", local::SOUND, "-vn", "-af", &filters]);
        cmd.args(["-ac", &self.channels.to_string(), "-ar", &self.rate.to_string(), "-f", "s16le", "pipe:1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = tools::spawn(&mut cmd).context("start ffmpeg")?;
        let _tracked = child.track();
        let (stdout, stderr) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
        let mut sound = Sound::new(stdout, stderr, self.channels, f64::from(self.rate) / self.speed, self.most);
        // On a thread of its own, with what ffmpeg complained of by then: a read
        // waits for as long as ffmpeg gives nothing, and it's to end at once
        // when it's let go of. Nothing more is its end.
        let (tx, heard) = mpsc::sync_channel(1);
        std::thread::Builder::new().name("joined sound".into()).spawn(move || {
            while let Some(read) = sound.read().transpose() {
                let ended = read.is_err();
                if tx.send((read, sound.errors())).is_err() || ended {
                    return;
                }
            }
            sound.finish();
            let _ = tx.send((Ok(Vec::new()), sound.errors()));
        })?;
        // (Passed on as it comes: of a damaged file it can be much.)
        let (mut cut_off, mut last) = (false, String::new());
        let mut hear = |errors: String| {
            if !errors.is_empty() {
                cut_off |= tools::cut_off(&errors);
                last = tools::last_lines(&errors, 3);
                say(errors);
            }
        };
        // Whether it was read to its end.
        let result = (|| -> Result<bool> {
            loop {
                if cancel.load(Ordering::Relaxed) {
                    return Err(crate::Canceled.into());
                }
                let (pcm, errors) = match heard.recv_timeout(tools::STOP_POLL) {
                    Ok(read) => read,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                if !take(pcm?)? {
                    return Ok(false);
                }
                hear(errors);
            }
            // (It can go on a while after its last sound.)
            while child.try_wait()?.is_none() {
                if cancel.load(Ordering::Relaxed) {
                    return Err(crate::Canceled.into());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(true)
        })();
        if !matches!(result, Ok(true)) {
            child.kill_tree();
        }
        let status = child.wait()?;
        if !result? {
            return Ok(Ok(()));
        }
        if cut_off || File::open(self.path).is_err() {
            bail!("The file couldn't be read to its end. Check the drive it's on, then try again.");
        }
        Ok(if status.success() { Ok(()) } else { Err(anyhow::anyhow!("ffmpeg failed: {last}")) })
    }
}

#[cfg(test)]
mod tests;
