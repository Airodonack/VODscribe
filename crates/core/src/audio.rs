use std::collections::VecDeque;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::{footage, joined, local, tools};

pub const SAMPLE_RATE: usize = 16_000;

/// Raw samples don't say when they're heard. Where a file has no sound for a
/// while (a recording whose sound starts after its picture, a download with a
/// part missing), all that comes after would be heard that much early. With
/// this filter, and told `say_times`, ffmpeg says on its stderr, before it
/// gives a frame of sound, the frame's time (as an error) and its length in
/// microseconds (as a fatal one), for `Sound` to tell where the silence goes.
/// The sound goes through as it is. (Not ffmpeg's own filling,
/// `aresample=async=1:first_pts=0`: it holds the whole silence in memory,
/// 1.5 GB for an hour's, and fills from the start again each time the sound
/// changes format.)
pub const SAY_TIMES: &str = "asetpts='PTS+0*(print(T,16)+print(S/SR*1000000,8))'";

/// Has ffmpeg log so that `Sound` can read it: how grave each line is, a line
/// the same as the one before too, and no colours, which it's asked for in
/// some terminals.
pub fn say_times(cmd: &mut Command) {
    cmd.args(["-loglevel", "repeat+level+warning"]).env("AV_LOG_FORCE_NOCOLOR", "1");
}

/// For the sound of `path` from `from` seconds, where that's its start or
/// before its picture, or it's an Ogg file of several streams that isn't read
/// one by one (`joined::links`): the filter to begin with, the file being read from its
/// start, with no seek. None where it's sought. ffmpeg seeks by the picture:
/// from before its first keyframe it goes to that, and the sound till then is
/// lost ("-ss 0" too; and of FLV the first second or two, wherever its picture
/// starts). (A VOD's section is always sought: its times count from where it
/// was cut, `local::seek`, and it's used only from where it has its picture.)
pub fn from_the_start(ffmpeg: &Path, path: &Path, from: f64) -> Option<String> {
    if footage::is_footage(path) {
        return None;
    }
    if from <= 0.0 {
        return Some(String::new());
    }
    let before = from < local::LATE_PICTURE && from < local::picture_starts(ffmpeg, path);
    (before || local::is_joined(path)).then(|| format!("atrim=start={from:.6},asetpts=PTS-{from:.6}/TB,"))
}

/// Times this much off are taken as they come: ordinary files' sound starts a
/// few hundredths of a second off their picture's, and times are rounded.
const LEAST_SILENCE: f64 = 0.1;

/// How many seconds of sound have to say the same before a silence is
/// believed: in a damaged file one time alone can be wrong, by hours.
const BELIEVED: f64 = 0.5;

/// How long ffmpeg's word on samples it has given is waited for. It says it
/// before it gives them, so that it hasn't come by now means it won't.
const PATIENCE: Duration = Duration::from_secs(2);

/// How many seconds of sound off a frame ffmpeg can say that it moved the
/// times from there on: it says it as it reads, with a number of frames still
/// to give, which last 0.75 s at 48 kHz and twice that at 16.
const NEAR: f64 = 2.0;

/// A silence before the first sound that's shorter than this is taken as it
/// comes. Of a longer one it's asked whether the reading began inside a jump
/// in the file's times.
const LATE: f64 = 1.0;

/// How much of a stretch without sound (its start and end, in seconds from
/// where the file is read from) is a jump in the file's times.
type Jumped<'a> = Box<dyn Fn(f64, f64) -> f64 + Send + 'a>;

/// A frame of sound ffmpeg has told of, in seconds of sound since it began.
#[derive(Clone, Copy)]
struct Frame {
    from: f64,
    to: f64,
    /// How far its time is ahead of `from`: the silence missing before it.
    ahead: f64,
}

/// The sound an ffmpeg given `SAY_TIMES` and `say_times` writes, as s16le,
/// with silence where its file has none, so each sample is in its place.
/// Where it says nothing that can be read, the samples as they come.
pub struct Sound<'a> {
    stdout: Box<dyn Read + Send>,
    lines: Receiver<String>,
    channels: usize,
    /// Samples (of each channel) ffmpeg gives for a second of the file.
    rate: f64,
    /// The most samples (of each channel) read or given at a time.
    most: usize,
    /// Bytes read and not given yet; whether that's the last of them.
    held: Vec<u8>,
    ended: bool,
    /// Samples (of each channel) given; how many can be before the next
    /// silence, as far as is known; how long that silence is.
    given: u64,
    until: u64,
    silence: usize,
    /// The frames told of whose place isn't settled; the seconds of sound
    /// told of in all; the time said last; whether nothing more will be.
    frames: VecDeque<Frame>,
    told: f64,
    time: f64,
    over: bool,
    /// How far the file's time is ahead of the sound: the silence there has
    /// been, and what the file's clock has slipped by.
    ahead: f64,
    /// By how much ffmpeg moved the times that follow, and what it had told
    /// of by then.
    moved: Vec<(f64, f64)>,
    /// By how much it has moved them in all, the last it said.
    offset: f64,
    /// Asked of a stretch without sound as long as a jump is (`reading`).
    jumped: Option<Jumped<'a>>,
    /// Whether its last line with a level was a warning, as the lines after
    /// it are then too.
    warning: bool,
    errors: String,
}

impl<'a> Sound<'a> {
    /// Of the ffmpeg these are the ends of, which gives `rate` samples of each
    /// of `channels` for a second of its file; `most` of them at a time.
    pub fn new(
        stdout: impl Read + Send + 'static,
        stderr: impl Read + Send + 'static,
        channels: usize,
        rate: f64,
        most: usize,
    ) -> Sound<'a> {
        let (tx, lines) = mpsc::channel();
        tools::send_lines(stderr, tx);
        Sound {
            stdout: Box::new(stdout),
            lines,
            channels,
            rate,
            most,
            held: Vec::new(),
            ended: false,
            given: 0,
            until: 0,
            silence: 0,
            frames: VecDeque::new(),
            told: 0.0,
            time: f64::NAN,
            over: false,
            ahead: 0.0,
            moved: Vec::new(),
            offset: 0.0,
            jumped: None,
            warning: false,
            errors: String::new(),
        }
    }

    /// The same, of an ffmpeg given `local::steady`, that reads `path` from
    /// `from` seconds: where an MPEG-TS file's sound stops for long, it's
    /// looked for whether the picture went on, or the file's times jumped
    /// (`local::jumped`). `cancel` ends the looking.
    pub fn reading(mut self, ffmpeg: &'a Path, path: &'a Path, from: f64, cancel: &'a AtomicBool) -> Sound<'a> {
        if local::seeks_late(path) {
            self.jumped =
                Some(Box::new(move |start, end| local::jumped(ffmpeg, path, from + start, from + end, cancel)));
        }
        self
    }

    /// The next samples, silence among them; None at the end.
    pub fn read(&mut self) -> std::io::Result<Option<Vec<i16>>> {
        let size = 2 * self.channels;
        loop {
            while self.silence == 0 && self.settle() {}
            let held = self.held.len() / size;
            let ready = (self.until - self.given).min(held.min(self.most) as u64) as usize;
            if ready > 0 {
                let samples = self.held[..ready * size].as_chunks::<2>().0;
                let pcm = samples.iter().map(|b| i16::from_le_bytes(*b)).collect();
                self.held.drain(..ready * size);
                self.given += ready as u64;
                return Ok(Some(pcm));
            }
            if self.given == self.until && self.silence > 0 {
                let quiet = self.silence.min(self.most);
                self.silence -= quiet;
                return Ok(Some(vec![0; quiet * self.channels]));
            }
            // Read on, whatever is held till more is said: ffmpeg says no more
            // while it waits for room in a full pipe.
            if !self.ended {
                let from = self.held.len();
                self.held.resize(from + self.most * size, 0);
                let got = self.stdout.read(&mut self.held[from..]);
                self.held.truncate(from + got.as_ref().unwrap_or(&0));
                self.ended = got? == 0;
            } else if held == 0 {
                return Ok(None);
            }
            self.listen();
        }
    }

    /// What else ffmpeg has said, its errors, since this was last asked.
    pub fn errors(&mut self) -> String {
        std::mem::take(&mut self.errors)
    }

    /// Reads what ffmpeg says to its end, for `errors`.
    pub fn finish(&mut self) {
        while let Ok(line) = self.lines.recv_timeout(PATIENCE) {
            self.hear(&line);
        }
    }

    /// `seconds` of ffmpeg's sound, in samples.
    fn samples(&self, seconds: f64) -> u64 {
        (seconds * self.rate).round() as u64
    }

    /// Hears what ffmpeg says of the samples read. A few can be more than it
    /// tells of (atempo gives some milliseconds over at a file's end): those
    /// aren't waited for.
    fn listen(&mut self) {
        let read = self.given + (self.held.len() / (2 * self.channels)) as u64;
        while !self.over && (self.ended || self.samples(self.told) < read) {
            let wait = self.ended || self.samples(self.told + LEAST_SILENCE) < read;
            match self.lines.recv_timeout(if wait { PATIENCE } else { Duration::ZERO }) {
                Ok(line) => self.hear(&line),
                Err(RecvTimeoutError::Timeout) if !wait => return,
                // It has said all it will.
                Err(_) => self.over = true,
            }
        }
    }

    /// Takes in a line of ffmpeg's: a frame's time or length, that it has
    /// moved the times to come, or an error.
    fn hear(&mut self, line: &str) {
        // Some versions say first who's speaking: "[Eval @ 0x7f3e] [error] 0.021333".
        let level = ["[error] ", "[fatal] ", "[warning] "].into_iter().find(|level| line.contains(level));
        let (who, said) = level.and_then(|level| line.split_once(level)).unwrap_or(("", line));
        self.warning = level.map_or(self.warning, |level| level == "[warning] ");
        match (level, said.trim().parse::<f64>()) {
            (Some("[error] "), Ok(time)) => self.time = time,
            (Some("[fatal] "), Ok(length)) => {
                let to = self.told + (length / 1e6).max(0.0);
                self.frames.push_back(Frame { from: self.told, to, ahead: self.time - self.told });
                self.told = to;
            }
            _ if self.warning => {
                if let Some((by, offset)) = moved(said) {
                    self.offset = offset;
                    let next = self.frames.front().map_or(self.told, |frame| frame.from);
                    self.moved.retain(|(_, at)| next - at < NEAR);
                    self.moved.push((by, self.told));
                }
            }
            _ => self.errors += &format!("{who}{said}\n"),
        }
    }

    /// Puts the first frame that isn't yet in its place, after the sound
    /// before it or after a silence (`silence`), if enough has been said to
    /// tell; whether it has.
    fn settle(&mut self) -> bool {
        let Some(&frame) = self.frames.front() else {
            // With nothing more to be said, the rest goes as it comes.
            let rest = self.over && self.until < u64::MAX;
            if rest {
                self.until = u64::MAX;
            }
            return rest;
        };
        let off = frame.ahead - self.ahead;
        if off.is_finite() && off.abs() > LEAST_SILENCE {
            // The least that every time for a while from here is off by, the same way.
            let (mut by, mut believed) = (off.abs(), self.over);
            for next in self.frames.iter().skip(1) {
                by = by.min((next.ahead - self.ahead) * off.signum());
                if next.from - frame.from > BELIEVED {
                    believed = true;
                    break;
                }
            }
            if by > LEAST_SILENCE {
                if believed {
                    if off > 0.0 && !self.has_moved(frame.from, by) {
                        let silence = by - self.jumped(frame.from, by);
                        self.silence = (silence * self.rate).round() as usize;
                    }
                    self.ahead += by * off.signum();
                }
                return believed;
            }
            // A time after it is back in step: its own is wrong.
        } else if off.is_finite() {
            // A clock that slips is followed, with nothing put in: a silence
            // each time it came to a tenth of a second would be heard.
            self.ahead = frame.ahead;
        }
        self.until = self.samples(frame.to);
        self.frames.pop_front();
        true
    }

    /// How much of the `by` seconds without sound before the frame `from` is a
    /// jump in the file's times, to be taken out.
    fn jumped(&self, from: f64, by: f64) -> f64 {
        let long = by > local::JUMP || (from == 0.0 && by > LATE);
        let Some(jumped) = self.jumped.as_ref().filter(|_| long) else { return 0.0 };
        let start = from + self.ahead - self.offset;
        jumped(start, start + by)
    }

    /// Whether it was ffmpeg that moved the times on by `by` at the frame
    /// `from`, so that nothing is missing there. In an MPEG-TS file it takes a
    /// time that goes back for a clock that starts again, and goes on from the
    /// one before: after one that's wrong, all the rest are as late as it.
    fn has_moved(&mut self, from: f64, by: f64) -> bool {
        let here = |(moved, at): &(f64, f64)| (at - from).abs() < NEAR && (moved - by).abs() < LEAST_SILENCE;
        let found = self.moved.iter().position(here);
        found.map(|n| self.moved.remove(n)).is_some()
    }
}

/// By how many seconds ffmpeg says it moves on the times of all that follows,
/// and by how many it now has in all:
/// "timestamp discontinuity (stream id=257): -1500000, new offset= 1500000".
fn moved(said: &str) -> Option<(f64, f64)> {
    let (_, rest) = said.strip_prefix("timestamp discontinuity")?.split_once("): ")?;
    let (back, offset) = rest.split_once(", new offset=")?;
    let (back, offset): (f64, f64) = (back.parse().ok()?, offset.trim().parse().ok()?);
    (back < 0.0).then_some((-back / 1e6, offset / 1e6))
}

/// Decodes any media file to 16 kHz mono with ffmpeg, from `start` seconds
/// to `end` (None: its end), streaming samples to `on_samples` so a
/// multi-hour VOD never has to fit in memory. Where the file has no sound (it
/// starts late, a part is missing), silence, so each sample is in its place
/// (`Sound`). An Ogg of several streams is read one by one (`joined`). A stretch of no length (a transcription stopped as it reached
/// its end, then resumed) has none. A file that can't be read to its end
/// (`tools::cut_off`) is an error once the samples before that are given.
pub fn decode(
    ffmpeg: &Path,
    input: &Path,
    start: f64,
    end: Option<f64>,
    cancel: &AtomicBool,
    mut on_samples: impl FnMut(&[f32]) -> Result<()>,
) -> Result<()> {
    // In milliseconds, as ffmpeg is told it: it takes "-t 0.000" as no limit,
    // and would decode to the file's end.
    let length = end.map(|end| ((end - start) * 1000.0).round());
    if length.is_some_and(|ms| ms < 1.0) {
        return Ok(());
    }
    if let Some(links) = joined::links(ffmpeg, input, Duration::MAX, cancel)? {
        let (rate, most) = (SAMPLE_RATE as u32, 1 << 15);
        let reading = joined::Reading { ffmpeg, path: input, rate, channels: 1, speed: 1.0, tempo: None, most };
        let to = length.map_or(f64::INFINITY, |ms| start + ms / 1000.0).min(joined::length(&links));
        let as_floats = |pcm: Vec<i16>| pcm.iter().map(|s| *s as f32 / 32768.0).collect::<Vec<_>>();
        return reading.read(&links, (start, to), cancel, |_| {}, |pcm| on_samples(&as_floats(pcm)));
    }
    let mut cmd = tools::command(ffmpeg);
    cmd.args(local::steady(input));
    // The picture's decoders too: without them ffmpeg doesn't learn when some
    // files' picture starts, and takes the sound's start for the file's.
    tools::ffmpeg_allow(&mut cmd, &tools::decoders(input)).args(["-nostdin", "-hide_banner"]);
    say_times(&mut cmd);
    let trim = from_the_start(ffmpeg, input, start);
    if trim.is_none() && start > 0.0 {
        cmd.args(["-ss", &format!("{start:.3}")]);
    }
    // As long as the stretch asked for, read from the input. Of an MPEG-TS file
    // that's counted here: past a jump in its times ffmpeg would end it there.
    let most =
        length.filter(|_| local::seeks_late(input)).map(|ms| (ms / 1000.0 * SAMPLE_RATE as f64).round() as usize);
    if let Some(ms) = length.filter(|_| most.is_none()) {
        let before = if trim.is_some() { start } else { 0.0 };
        cmd.args(["-t", &format!("{:.3}", before + ms / 1000.0)]);
    }
    let filters = trim.unwrap_or_default() + SAY_TIMES;
    // Named, not left to ffmpeg to choose: it takes another track than the
    // player's (`local::SOUND`), and no sound at all if it hasn't found its
    // rate, as where that starts far into an MPEG-TS file.
    cmd.arg("-i")
        .arg(input)
        .args(local::picture_beside(ffmpeg, input))
        .args(["-map", local::SOUND])
        .args(["-vn", "-af", &filters, "-ac", "1", "-ar", &SAMPLE_RATE.to_string(), "-f", "s16le", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = tools::spawn(&mut cmd).context("start ffmpeg")?;
    let _tracked = child.track();

    let (stdout, stderr) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let sound = Sound::new(stdout, stderr, 1, SAMPLE_RATE as f64, 1 << 15);
    let mut sound = sound.reading(ffmpeg, input, start, cancel);
    let mut samples = Vec::new();
    let mut left = most.unwrap_or(usize::MAX);
    let result = (|| -> Result<()> {
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(crate::Canceled.into());
            }
            let Some(mut pcm) = (if left > 0 { sound.read()? } else { None }) else { return Ok(()) };
            pcm.truncate(left);
            left -= pcm.len();
            samples.clear();
            samples.extend(pcm.iter().map(|s| *s as f32 / 32768.0));
            on_samples(&samples)?;
        }
    })();

    let enough = left == 0;
    if result.is_err() || enough {
        child.kill_tree();
    }
    let status = child.wait()?;
    result?;
    sound.finish();
    let said = sound.errors();
    if !status.success() && !enough {
        bail!("ffmpeg failed: {}", said.trim());
    }
    if tools::cut_off(&said) {
        eprintln!("ffmpeg: {}", tools::last_lines(&said, 3));
        bail!("The file couldn't be read to its end. Check the drive it's on, then try again.");
    }
    Ok(())
}

pub struct Chunk {
    /// Offset of the first sample from the start of the audio, in seconds.
    pub start: f64,
    pub samples: Vec<f32>,
}

/// Splits a sample stream into chunks of `min..=max` seconds, cutting at the
/// quietest 20 ms frame in that window so words are rarely split in half.
pub struct Chunker {
    buf: Vec<f32>,
    consumed: usize,
    min: usize,
    max: usize,
}

const FRAME: usize = SAMPLE_RATE / 50;

impl Chunker {
    /// `offset` is the time of the first sample pushed, for audio decoded from partway in.
    pub fn new(min_secs: f64, max_secs: f64, offset: f64) -> Self {
        let min = (min_secs * SAMPLE_RATE as f64) as usize;
        let max = (max_secs * SAMPLE_RATE as f64) as usize;
        assert!(min + FRAME <= max);
        let consumed = (offset * SAMPLE_RATE as f64).round() as usize;
        Self { buf: Vec::with_capacity(max * 2), consumed, min, max }
    }

    pub fn push(&mut self, samples: &[f32]) -> Vec<Chunk> {
        self.buf.extend_from_slice(samples);
        let mut out = Vec::new();
        while self.buf.len() >= self.max {
            let cut = self.quietest_cut();
            out.push(self.take(cut));
        }
        out
    }

    /// Flushes the remainder. Fragments under 0.1 s are dropped.
    pub fn finish(mut self) -> Option<Chunk> {
        let len = self.buf.len();
        (len >= SAMPLE_RATE / 10).then(|| self.take(len))
    }

    fn quietest_cut(&self) -> usize {
        let mut best = (f32::MAX, self.max);
        let mut at = self.min;
        while at + FRAME <= self.max {
            let energy: f32 = self.buf[at..at + FRAME].iter().map(|s| s * s).sum();
            if energy < best.0 {
                best = (energy, at + FRAME / 2);
            }
            at += FRAME;
        }
        best.1
    }

    fn take(&mut self, n: usize) -> Chunk {
        let samples: Vec<f32> = self.buf.drain(..n).collect();
        let start = self.consumed as f64 / SAMPLE_RATE as f64;
        self.consumed += n;
        Chunk { start, samples }
    }
}

#[cfg(test)]
mod tests;
