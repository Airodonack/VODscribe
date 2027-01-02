//! Decoding, by the ffmpeg the app ships: one process per stream (for a
//! joined Ogg's sound, one after another: `joined`), writing
//! raw frames or samples down a pipe, read on a thread of its own into a
//! short queue. A seek is a new process (ffmpeg's `-ss` before the input
//! decodes from the keyframe before, and of what's before the time asked all
//! but the last is dropped, so the first frame out is the one showing there,
//! however long the picture has stood still). Frames come at the
//! file's own rate, each stamped with its time in the file; nothing here
//! knows about edits or the clock.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TryRecvError};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use vodscribe_core::local::{self, Colour, Matrix, Picture};
use vodscribe_core::{audio, joined, tools};

use crate::say::say;

/// A file's picture, sound and length, as ffmpeg reads it.
#[derive(Debug, Clone)]
pub struct Info {
    pub picture: Option<Picture>,
    pub audio: bool,
    pub duration: Option<f64>,
}

/// What `path` holds, with `ffmpeg`.
pub fn probe(ffmpeg: &Path, path: &Path) -> Result<Info> {
    probe_until(ffmpeg, path, None, &AtomicBool::new(false))
}

/// `probe`, given up once `cancel` is set, of a file `known` to be that long
/// (`local::media_until`).
pub fn probe_until(ffmpeg: &Path, path: &Path, known: Option<f64>, cancel: &AtomicBool) -> Result<Info> {
    let media = local::media_until(ffmpeg, path, known, cancel)?;
    if media.picture.is_none() && !media.audio {
        bail!(local::why_nothing(ffmpeg, path)?);
    }
    Ok(Info { picture: media.picture, audio: media.audio, duration: media.duration })
}

/// One decoded picture: `width` by `height` pixels of planar 8-bit YUV
/// 4:2:0, as ffmpeg's decoders give most video. The GPU turns it into RGB
/// (compose.rs); `Frame::to_rgb` does on the CPU, for what needs RGB.
pub struct Frame {
    /// Its own number, unlike any other frame's this run: what's drawn is told apart by it.
    pub id: u64,
    /// Seconds into the file at which it shows.
    pub pts: f64,
    pub width: u32,
    pub height: u32,
    /// The Y plane (`width` by `height`), then the Cb and the Cr planes
    /// (each `Frame::chroma` in size: a value for each two by two pixels).
    pub yuv: Vec<u8>,
    pub colour: Colour,
}

/// How `Frame::to_rgb` lays out a pixel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// R, G, B.
    Rgb,
    /// B, G, R and a byte unused (a DIB's, and a CGImage's little-endian 32 bits).
    Bgrx,
}

impl Frame {
    /// The size of each chroma plane: half each side, rounded up.
    pub fn chroma(&self) -> (u32, u32) {
        chroma(self.width, self.height)
    }

    /// The Y, Cb and Cr planes.
    pub fn planes(&self) -> (&[u8], &[u8], &[u8]) {
        let luma = self.width as usize * self.height as usize;
        let (cw, ch) = self.chroma();
        let (y, rest) = self.yuv.split_at(luma);
        let (u, v) = rest.split_at(cw as usize * ch as usize);
        (y, u, v)
    }

    /// The picture as RGB, laid out as `layout` says, into `out`. For what
    /// can't take YUV: the page's copy of the frame (player_still,
    /// player_frame), and the screens that draw without a GPU (macOS's
    /// images, Windows' GDI). In fixed point, each chroma pair used as it is
    /// for its two by two pixels (the GPU blends between pairs, so the
    /// edges of colours can differ a little).
    pub fn to_rgb(&self, layout: Layout, out: &mut Vec<u8>) {
        match layout {
            Layout::Rgb => self.convert::<3>([0, 1, 2], out),
            Layout::Bgrx => self.convert::<4>([2, 1, 0], out),
        }
    }

    fn convert<const N: usize>(&self, [r, g, b]: [usize; 3], out: &mut Vec<u8>) {
        let (w, h) = (self.width as usize, self.height as usize);
        out.resize(w * h * N, 0);
        let (ys, us, vs) = self.planes();
        let cw = self.chroma().0 as usize;
        // Each row of the matrix in 16.16 fixed point, for values of 0-255.
        let m = rgb_matrix(self.colour).map(|row| row.map(|c| (c * 65536.0).round() as i32));
        let luma = m[0][0];
        let offsets = m.map(|row| row[3] * 255 + 32768);
        // The chroma's share of each colour, for one row of chroma.
        let mut shares = vec![[0i32; 3]; cw];
        for y in 0..h {
            if y % 2 == 0 {
                let row = y / 2 * cw;
                for (share, (&u, &v)) in shares.iter_mut().zip(us[row..row + cw].iter().zip(&vs[row..row + cw])) {
                    let (u, v) = (u as i32, v as i32);
                    *share = [0, 1, 2].map(|i| m[i][1] * u + m[i][2] * v + offsets[i]);
                }
            }
            let line = &ys[y * w..(y + 1) * w];
            for (x, (px, &yv)) in
                out[y * w * N..(y + 1) * w * N].as_chunks_mut::<N>().0.iter_mut().zip(line).enumerate()
            {
                let (l, s) = (luma * yv as i32, &shares[x / 2]);
                px[r] = ((l + s[0]) >> 16).clamp(0, 255) as u8;
                px[g] = ((l + s[1]) >> 16).clamp(0, 255) as u8;
                px[b] = ((l + s[2]) >> 16).clamp(0, 255) as u8;
            }
        }
    }
}

/// The size of a chroma plane of a 4:2:0 picture `width` by `height`.
pub fn chroma(width: u32, height: u32) -> (u32, u32) {
    (width.div_ceil(2), height.div_ceil(2))
}

/// The matrix taking (Y, Cb, Cr, 1), each value 0 to 1 as stored (8-bit
/// over 255), to R, G and B 0 to 1: a row for each. The shader and
/// `Frame::to_rgb` both convert with it.
pub fn rgb_matrix(colour: Colour) -> [[f32; 4]; 3] {
    let (kr, kb) = match colour.matrix {
        Matrix::Bt601 => (0.299, 0.114),
        Matrix::Bt709 => (0.2126, 0.0722),
        Matrix::Bt2020 => (0.2627, 0.0593),
    };
    let kg = 1.0 - kr - kb;
    // Luma and chroma scaled to 0-1 and ±0.5 from the values stored: the
    // whole of 0-255, or video's 16-235 (luma) and 16-240 (chroma).
    let (ly, lo, cs) = if colour.full_range { (1.0, 0.0, 1.0) } else { (255.0 / 219.0, -16.0 / 219.0, 255.0 / 224.0) };
    let mid = 128.0 / 255.0;
    // R = Y' + (2 - 2Kr) Cr; B = Y' + (2 - 2Kb) Cb; G from the two and Y'.
    let (rv, bu) = (2.0 * (1.0 - kr), 2.0 * (1.0 - kb));
    let (gu, gv) = (-kb * bu / kg, -kr * rv / kg);
    let row = |u: f64, v: f64| [ly as f32, (u * cs) as f32, (v * cs) as f32, (lo - (u + v) * cs * mid) as f32];
    [row(0.0, rv), row(gu, gv), row(bu, 0.0)]
}

/// Samples: interleaved stereo 16-bit, from `pts` (seconds into the file) on.
pub struct Samples {
    pub pts: f64,
    pub pcm: Vec<i16>,
}

pub const CHANNELS: usize = 2;

/// Frames kept decoded ahead of being taken.
const AHEAD: usize = 4;

/// Frame numbers given out (`Frame::id`).
static FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Video decoders started (`Video::from`) since the program began.
#[cfg(feature = "counts")]
static VIDEO_STARTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How many video decoders (ffmpeg processes) have been started: for tests
/// that a frame was played from one already running rather than a new one.
#[cfg(feature = "counts")]
pub fn video_starts() -> u64 {
    VIDEO_STARTS.load(std::sync::atomic::Ordering::Relaxed)
}

/// A stream of frames or samples from an ffmpeg process.
pub struct Stream<T> {
    /// Started by `tools::spawn`, so a test's fake ffmpeg answers in a test
    /// build. None where `_reader` starts them, one after another (`joined`).
    child: Option<tools::Child>,
    frames: Receiver<T>,
    _reader: JoinHandle<()>,
    /// Stopped with the app (`tools::stop_tracked`); untracked once `child` is
    /// waited for. None for a test's fake, which quitting needn't stop.
    _tracked: Option<tools::Tracked>,
    /// Set once this is let go of, for what else `_reader` may be waiting for.
    gone: Arc<AtomicBool>,
}

impl<T: Send + 'static> Stream<T> {
    /// The next frame out, or None once the file (or ffmpeg) ends.
    pub fn recv(&mut self) -> Option<T> {
        self.frames.recv().ok()
    }

    /// The same, but waited for only as long as it's `wanted`, looked at every
    /// few milliseconds: None too once it isn't.
    pub fn recv_while(&mut self, wanted: impl Fn() -> bool) -> Option<T> {
        loop {
            match self.frames.recv_timeout(Duration::from_millis(10)) {
                Ok(frame) => return Some(frame),
                Err(RecvTimeoutError::Timeout) if wanted() => {}
                Err(_) => return None,
            }
        }
    }

    /// The next frame if one is decoded already: `Empty` if not yet,
    /// `Disconnected` once the file (or ffmpeg) ended.
    pub fn try_recv(&mut self) -> Result<T, TryRecvError> {
        self.frames.try_recv()
    }
}

impl<T> Drop for Stream<T> {
    fn drop(&mut self) {
        self.gone.store(true, Ordering::Relaxed);
        if let Some(child) = &mut self.child {
            child.kill_tree();
        }
    }
}

/// ffmpeg reading `path` from `from` seconds (None: with no seek), the stream
/// `map`ped, writing to its stdout as `output` says; `read` turns what comes
/// down the pipe into frames until it ends. A picture `turned` by a display
/// matrix (a phone's upright video) comes out turned, before `output`'s
/// filters. `read` has its stderr too, and is to read it: ffmpeg waits when
/// that's full.
fn start<T: Send + 'static>(
    ffmpeg: &Path,
    path: &Path,
    from: impl Into<Option<f64>>,
    turned: bool,
    map: &str,
    output: &[&str],
    read: impl FnOnce(Box<dyn Read + Send>, Option<Box<dyn Read + Send>>, SyncSender<T>) + Send + 'static,
) -> Result<Stream<T>> {
    let mut cmd = tools::command(ffmpeg);
    let beside = if map.starts_with("0:a") {
        audio::say_times(cmd.args(local::steady(path)));
        local::picture_beside(ffmpeg, path)
    } else {
        cmd.args(["-loglevel", "error"]).args(local::from_keyframe(path));
        local::sound_beside(ffmpeg, path)
    };
    tools::ffmpeg_allow_for(&mut cmd, &tools::decoders(path), path)
        .args(["-hide_banner", "-nostdin"])
        // Turned only where the probe said so: the frame size is the probe's.
        .args((!turned).then_some("-noautorotate"))
        .args(from.into().map(|from| local::seek(path, from.max(0.0))).into_iter().flatten())
        .arg("-i")
        .arg(path)
        .args(beside)
        .args(["-map", map])
        .args(output)
        .arg("pipe:1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = tools::spawn(&mut cmd).with_context(|| format!("run {}", tools::shown(ffmpeg)))?;
    let stdout = child.stdout.take().context("ffmpeg's output")?;
    let stderr = child.stderr.take();
    let (tx, frames) = mpsc::sync_channel(AHEAD);
    let reader = std::thread::Builder::new().name("decode".into()).spawn(move || read(stdout, stderr, tx))?;
    let tracked = child.track();
    Ok(Stream { child: Some(child), frames, _reader: reader, _tracked: tracked, gone: Arc::default() })
}

/// Has each line an ffmpeg writes on its `stderr` said (`say`), till it ends.
fn pass_on(stderr: impl Read + Send + 'static) {
    let read = move || {
        let (mut lines, mut line) = (BufReader::new(stderr), Vec::new());
        while lines.read_until(b'\n', &mut line).is_ok_and(|read| read > 0) {
            say(std::mem::take(&mut line));
        }
    };
    // Without the thread ffmpeg's stderr is closed, and it decodes on.
    std::thread::Builder::new().name("ffmpeg says".into()).spawn(read).ok();
}

/// The largest frame side the player decodes to: a GPU texture can be no
/// larger than 8192 (wgpu's default limit), and a frame 4096 across is
/// already more than a screen shows.
pub const MAX_SIDE: u32 = 4096;

/// `width` by `height` scaled down, keeping its shape, so neither side is
/// over `max` (and both are even, for ffmpeg's scaler); as it is if neither is.
pub fn within(width: u32, height: u32, max: u32) -> (u32, u32) {
    if width <= max && height <= max {
        return (width, height);
    }
    let k = max as f64 / width.max(height) as f64;
    let side = |n: u32| (((n as f64 * k / 2.0).round() as u32) * 2).clamp(2, max);
    (side(width), side(height))
}

/// A file's frames, decoded by `ffmpeg`.
pub struct Video {
    ffmpeg: PathBuf,
    path: PathBuf,
    picture: Picture,
}

impl Video {
    pub fn new(ffmpeg: &Path, path: &Path, picture: Picture) -> Video {
        Video { ffmpeg: ffmpeg.into(), path: path.into(), picture }
    }

    /// The frame showing at `from` seconds and every one after, at the
    /// file's rate (`Picture::fps`). ffmpeg is told that rate: left to
    /// itself it makes a variable-rate file constant at the stream's nominal
    /// rate, which can differ from the average the probe reads, and the
    /// frames would be stamped at the wrong speed.
    /// Frames are scaled to the probe's size, or down to `MAX_SIDE` where
    /// that's larger, so each is the size read (even where the stream's
    /// size changes partway). They come as YUV 4:2:0 whatever the stream's
    /// format (most video is that already; others, ffmpeg converts), half
    /// the bytes of RGB, and the conversion to RGB is the GPU's.
    pub fn from(&self, from: f64) -> Result<Stream<Arc<Frame>>> {
        let Picture { width, height, turned, fps, colour } = self.picture;
        let (width, height) = within(width, height, MAX_SIDE);
        let rate = format!("{fps}");
        // The range said outright, as the probe read it: ffmpeg keeps a YUV
        // stream's as it is, but turns RGB (a PNG's, said to be full) into
        // limited unless told. The matrix is left be: a YUV stream's own, or
        // for RGB ffmpeg's BT.601, which is what `Colour` reads either as.
        let range = if colour.full_range { "pc" } else { "tv" };
        let scale = format!("scale={width}:{height}:out_range={range}");
        // The frames before `from` are read too, and the last of them held
        // where none comes at `from` (`local::showing_from`), but for a leeway:
        // one that comes just before `from` is the one asked for. A phone's come
        // a few milliseconds off an even rate, and a time on a frame's own is
        // off it where a file is read from further back (`local::read_back`; a
        // Flash video near its start, `local::seek_to`).
        // The leeway is half a frame, but outside MPEG-TS at most 8 ms: `fps`
        // is the average, and where frames come faster than that for a while,
        // half of one has whole frames in it that had ended by `from`.
        let seek = local::seek_to(&self.path, from - local::read_back(&self.path, from));
        let at = from - seek;
        let leeway = if local::seeks_late(&self.path) { 0.5 / fps } else { (0.5 / fps).min(0.008) };
        let showing = local::showing_from(at - leeway, at);
        // (Scaled last, so only what's shown is.)
        let filters = format!("{showing},fps={rate}:start_time=0,{scale}");
        let output = ["-vf", &filters, "-fps_mode", "cfr", "-r", &rate, "-f", "rawvideo", "-pix_fmt", "yuv420p"];
        #[cfg(feature = "counts")]
        VIDEO_STARTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        start(&self.ffmpeg, &self.path, seek, turned, "0:v:0", &output, move |mut out, stderr, tx| {
            if let Some(stderr) = stderr {
                pass_on(stderr);
            }
            let (cw, ch) = chroma(width, height);
            let size = width as usize * height as usize + 2 * cw as usize * ch as usize;
            let mut n = 0u64;
            loop {
                let mut yuv = vec![0u8; size];
                if out.read_exact(&mut yuv).is_err() {
                    return;
                }
                let id = FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let frame = Frame { id, pts: from + n as f64 / fps, width, height, yuv, colour };
                if tx.send(Arc::new(frame)).is_err() {
                    return;
                }
                n += 1;
            }
        })
    }
}

/// A file's sound, decoded by `ffmpeg`.
pub struct Audio {
    ffmpeg: PathBuf,
    path: PathBuf,
}

/// Samples in one chunk.
const CHUNK: usize = 1024;

/// ffmpeg's filter playing sound `speed` times as fast: atempo takes 0.5 to
/// 100, so slower is two or more halvings and the rest.
fn tempo(speed: f64) -> String {
    let mut parts = Vec::new();
    let mut left = speed;
    while left < 0.5 {
        parts.push("atempo=0.5".to_string());
        left /= 0.5;
    }
    parts.push(format!("atempo={left}"));
    parts.join(",")
}

impl Audio {
    pub fn new(ffmpeg: &Path, path: &Path) -> Audio {
        Audio { ffmpeg: ffmpeg.into(), path: path.into() }
    }

    /// The sound from `from` seconds on, in chunks, at `rate` samples a
    /// second, played `speed` times as fast at the same pitch (ffmpeg's
    /// atempo): each second of it is `speed` seconds of the file. Where the
    /// file has none (it starts late, a part is missing), silence.
    pub fn from(&self, from: f64, rate: u32, speed: f64) -> Result<Stream<Samples>> {
        if local::is_joined(&self.path) { self.joined(from, rate, speed) } else { self.whole(from, rate, speed) }
    }

    /// `from`, of an Ogg of several streams (`joined`), which are found first:
    /// on the thread that reads them, as that can take a while on a slow drive.
    fn joined(&self, from: f64, rate: u32, speed: f64) -> Result<Stream<Samples>> {
        let gone = Arc::<AtomicBool>::default();
        let (tx, frames) = mpsc::sync_channel(AHEAD);
        let (audio, given_up) = (Audio::new(&self.ffmpeg, &self.path), gone.clone());
        let read = move || -> Result<()> {
            let Some(links) = joined::links(&audio.ffmpeg, &audio.path, Duration::MAX, &given_up)? else {
                // It isn't to be read by them.
                let mut whole = audio.whole(from, rate, speed)?;
                while let Some(samples) = whole.recv_while(|| !given_up.load(Ordering::Relaxed)) {
                    tx.send(samples)?;
                }
                return Ok(());
            };
            let (ffmpeg, path, tempo) = (&audio.ffmpeg, &audio.path, (speed != 1.0).then(|| tempo(speed)));
            let reading = joined::Reading { ffmpeg, path, rate, channels: CHANNELS, speed, tempo, most: CHUNK };
            let mut done = 0u64;
            reading.read(&links, (from, joined::length(&links)), &given_up, say, |pcm| {
                let pts = from + done as f64 / rate as f64 * speed;
                done += (pcm.len() / CHANNELS) as u64;
                Ok(tx.send(Samples { pts, pcm })?)
            })
        };
        let given_up = gone.clone();
        let reader = std::thread::Builder::new().name("decode".into()).spawn(move || {
            if let Err(e) = read()
                && !given_up.load(Ordering::Relaxed)
            {
                say(format!("{e:#}\n"));
            }
        })?;
        Ok(Stream { child: None, frames, _reader: reader, _tracked: None, gone })
    }

    /// `from`, by one ffmpeg that reads the file through.
    fn whole(&self, from: f64, rate: u32, speed: f64) -> Result<Stream<Samples>> {
        let rate_ = rate.to_string();
        let trim = audio::from_the_start(&self.ffmpeg, &self.path, from);
        let seek = trim.is_none().then_some(from);
        let mut filters = trim.unwrap_or_default() + audio::SAY_TIMES;
        if speed != 1.0 {
            filters += &format!(",{}", tempo(speed));
        }
        let output = ["-f", "s16le", "-ac", "2", "-ar", &rate_, "-af", &filters];
        let gone = Arc::<AtomicBool>::default();
        let (ffmpeg, path, given_up) = (self.ffmpeg.clone(), self.path.clone(), gone.clone());
        let mut stream =
            start(&self.ffmpeg, &self.path, seek, false, local::SOUND, &output, move |out, stderr, tx| {
                let Some(stderr) = stderr else { return };
                let sound = audio::Sound::new(out, stderr, CHANNELS, rate as f64 / speed, CHUNK);
                let mut sound = sound.reading(&ffmpeg, &path, from, &given_up);
                let mut done = 0u64;
                while let Ok(Some(pcm)) = sound.read() {
                    let pts = from + done as f64 / rate as f64 * speed;
                    done += (pcm.len() / CHANNELS) as u64;
                    if tx.send(Samples { pts, pcm }).is_err() {
                        return;
                    }
                    say(sound.errors());
                }
                // The end is told before the last of what ffmpeg says is waited for.
                drop(tx);
                sound.finish();
                say(sound.errors());
            })?;
        stream.gone = gone;
        Ok(stream)
    }
}

#[cfg(test)]
mod tests;
