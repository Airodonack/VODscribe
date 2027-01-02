//! The player's clock: what time it is in the timeline, and which frame
//! shows. Playing, the time follows the sound as it's played out (`sound`),
//! or the computer's clock from where play began when there's no sound;
//! paused, it stands. A thread decodes frames from the time asked
//! (`decode`), stretch by stretch of the timeline (`timeline`), waits for
//! each one's moment and shows it; another decodes the sound and keeps the
//! output fed. The next stretch's decoder is started a little before the
//! current one ends, so a join costs no wait. A seek starts both over
//! from the new time, so a paused seek shows the frame there; play after
//! a pause runs on with the decoders it had. Time is kept in seconds but every seek lands on a frame of
//! the file's rate there, so a step is exactly one frame.
//!
//! Besides the decoder playing, a second one previews: the exact frame at a
//! time the timeline's pointer rests on or moves slowly over
//! (`Player::preview`), and half a second on from it. A seek to a moment it
//! holds (play where the pointer was) takes that decoder over rather than
//! starting another (`adopt`): the picture is there at once. The one that
//! was playing becomes the preview decoder, with the frames it holds.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::TryRecvError;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::Serialize;
use vodscribe_core::local::Picture;

use crate::decode::{self, Audio, Frame, Info, Stream, Video};
use crate::sound::{self, Output};
use crate::timeline::{Stretch, Timeline};

/// What the player does when a frame is due, or the file ends, if anything's told to be.
pub type OnFrame = Box<dyn Fn(Event) + Send + 'static>;

/// What the player's thread tells of (`Player::on_frame`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A frame is due, and is the one `Player::frame` gives now.
    Frame,
    /// The timeline played to its end: paused there.
    Ended,
    /// Playing, the time began to move: the sound began playing out
    /// (`Player::running`). From the sound's thread.
    Running,
    /// Paused, a seek has no frame to come (past the file's last, say), so
    /// there's no `Frame` to tell that it's done with (`Player::settling`).
    Settled,
    /// The footage isn't here where it is, sought there or played into: the
    /// time stands till it comes (`Player::set_waits_for_footage`).
    Waiting,
}

/// The sound's clock: sample pairs played out since the time was set.
struct Sound {
    played: Arc<sound::Played>,
    rate: u32,
    /// Let out to the output; until it is, the count stands at zero.
    live: bool,
}

struct State {
    playing: bool,
    /// The time, when paused; when playing, the time at `since` (or when
    /// the sound's count began).
    at: f64,
    since: Instant,
    /// Counted up at every seek and play, so the decoders start over.
    epoch: u64,
    /// Played to the end.
    ended: bool,
    /// The sound playing out, while it is: the time follows it. Until it
    /// does, where there's an output, a count standing at zero: the time
    /// waits for the sound rather than running ahead of it.
    sound: Option<Sound>,
    /// There's a sound output (the sound thread says so once it has one).
    output: bool,
    /// How many seconds of the timeline a second of play is.
    speed: f64,
    /// The picture has the first frame from where this epoch began, or has
    /// nothing to show there: until it does, the time stands and the sound
    /// waits, so picture and sound start together.
    ready: bool,
    /// What the last seek asked for, where the file there isn't read yet or
    /// its footage isn't here, until the picture is ready: where its frames
    /// are isn't known, so it lands once that is (`Inner::land`).
    asked: Option<f64>,
}

impl State {
    fn time(&self, duration: f64) -> f64 {
        if !self.playing || !self.ready {
            return self.at;
        }
        let run = match &self.sound {
            Some(s) => s.played.seconds(s.rate),
            None => self.since.elapsed().as_secs_f64(),
        };
        (self.at + run * self.speed).min(duration)
    }

    /// Whether the time moves: playing, and not waiting for the picture or
    /// the sound.
    fn running(&self) -> bool {
        self.playing && self.ready && self.sound.as_ref().is_none_or(|s| s.live)
    }

    /// Starts over from `at` (a seek): the decoders will, and the time runs
    /// from here once the picture has its frame and the sound plays again.
    fn restart(&mut self, at: f64) {
        self.at = at;
        self.epoch += 1;
        self.ready = false;
        self.resume();
    }

    /// Runs on from where it stands (play after a pause): the picture keeps
    /// its decoder and the frame it holds; the sound starts again from here.
    fn resume(&mut self) {
        self.since = Instant::now();
        self.sound = self.output.then(|| Sound { played: Arc::default(), rate: 1, live: false });
    }
}

/// How far past the frame previewed the preview decoder reads on, in seconds.
const PREVIEW_AHEAD: f64 = 0.5;
/// How far from the frames the preview decoder holds, in seconds, a frame
/// asked for counts as the pointer moving on from them: past them, it's read
/// on to; before them, the new decoder starts further back.
const PREVIEW_NEAR: f64 = 1.0;
/// The most a decoder holds of frames read, in bytes: a second of 1080p at
/// 30 fps, fewer frames of larger video.
const HOLD_BYTES: usize = 96 << 20;
/// How much of what it's shown the playing decoder keeps, in seconds: what
/// it held when it's taken over plays, so it needn't keep more, and the
/// rest would only weigh on playing. The preview decoder keeps all it can.
const PLAYED_KEPT: f64 = 0.5;

/// A decoder: one ffmpeg reading a stretch's file from a frame on, and the
/// frames read from it, held.
struct Decoder {
    stretch: Stretch,
    picture: Picture,
    stream: Stream<Arc<Frame>>,
    /// Frames read, in order: those before `next` given out already (kept
    /// to preview from), the rest still to come. Previewing, `next` is the
    /// one last looked at.
    frames: VecDeque<Arc<Frame>>,
    next: usize,
    /// Bytes of `frames`.
    bytes: usize,
    /// Read ahead (by `fill`) to this pts in the file.
    until: f64,
    /// How many seconds of the frames given out it keeps, behind the last.
    kept: f64,
}

impl Decoder {
    /// Decoding `stretch`'s file, of `picture`, from `file_time`.
    fn start(ffmpeg: &Path, stretch: &Stretch, picture: Picture, file_time: f64) -> Option<Decoder> {
        let path = &stretch.source.as_ref()?.path;
        let stream = Video::new(ffmpeg, path, picture).from(file_time).ok()?;
        Some(Decoder::new(stretch.clone(), picture, stream))
    }

    fn new(stretch: Stretch, picture: Picture, stream: Stream<Arc<Frame>>) -> Decoder {
        Decoder {
            stretch,
            picture,
            stream,
            frames: VecDeque::new(),
            next: 0,
            bytes: 0,
            until: f64::NEG_INFINITY,
            kept: PLAYED_KEPT,
        }
    }

    /// The next frame: one held, or the next out of ffmpeg, waited for as
    /// long as it's `wanted`.
    fn recv(&mut self, wanted: impl Fn() -> bool) -> Option<Arc<Frame>> {
        if let Some(frame) = self.frames.get(self.next).cloned() {
            self.next += 1;
            self.trim();
            return Some(frame);
        }
        let frame = self.stream.recv_while(wanted)?;
        self.hold(frame.clone());
        self.next = self.frames.len();
        self.trim();
        Some(frame)
    }

    fn hold(&mut self, frame: Arc<Frame>) {
        self.bytes += frame.yuv.len();
        self.frames.push_back(frame);
        self.trim();
    }

    /// Lets go of the frames given out longest ago: those more than `kept`
    /// seconds behind the last given out, and any while over `HOLD_BYTES`.
    fn trim(&mut self) {
        let last = self.next.checked_sub(1).map(|i| self.frames[i].pts);
        while self.next > 0 {
            let old = self.frames[0].pts < last.unwrap_or(f64::NEG_INFINITY) - self.kept - 1e-6;
            if !old && self.bytes <= HOLD_BYTES {
                break;
            }
            let gone = self.frames.pop_front().expect("one given out");
            self.bytes -= gone.yuv.len();
            self.next -= 1;
        }
    }

    /// Decoding `stretch`'s file from before `file_time`, for the pointer
    /// moving back: half of what it may hold, at most half a second, and not
    /// from before the stretch. Those frames are held for the next previews,
    /// each of which would else start a decoder of its own.
    fn start_before(ffmpeg: &Path, stretch: &Stretch, picture: Picture, file_time: f64) -> Option<Decoder> {
        let (width, height) = decode::within(picture.width, picture.height, decode::MAX_SIDE);
        let (cw, ch) = decode::chroma(width, height);
        let size = width as usize * height as usize + 2 * cw as usize * ch as usize;
        let room = (HOLD_BYTES / size.max(1) / 2) as f64;
        let before = ((file_time - stretch.from) * picture.fps + 1e-6).floor();
        let frames = room.min((PREVIEW_AHEAD * picture.fps).floor()).min(before).max(0.0);
        Decoder::start(ffmpeg, stretch, picture, file_time - frames / picture.fps)
    }

    /// How far `file_time` is from the frames held, in seconds: past the
    /// last, or (negative) before the first. None if this doesn't decode
    /// `stretch` at `picture`'s rate and size, or holds none.
    fn away(&self, stretch: &Stretch, picture: Picture, file_time: f64) -> Option<f64> {
        if self.stretch != *stretch || self.picture != picture {
            return None;
        }
        let (first, last) = (self.frames.front()?.pts, self.frames.back()?.pts);
        Some((file_time - last).max(0.0) + (file_time - first).min(0.0))
    }

    /// Reads on to the frame at `file_time`, waiting for ffmpeg as long as
    /// it's `wanted`, and which of those held it is; None if the file ends
    /// before it. Those before it make way for it where there's no room.
    fn read_to(&mut self, file_time: f64, wanted: impl Fn() -> bool) -> Option<usize> {
        let half = 0.5 / self.picture.fps;
        while self.frames.back().is_none_or(|f| f.pts < file_time - half) {
            let frame = self.stream.recv_while(&wanted)?;
            self.next = self.frames.len();
            self.hold(frame);
        }
        Some(self.frames.len() - 1)
    }

    /// Gives the frame held at `at` for a preview, and is to read on from
    /// there.
    fn look(&mut self, at: usize) -> Arc<Frame> {
        let frame = self.frames[at].clone();
        self.next = at;
        self.until = self.until.max(frame.pts + PREVIEW_AHEAD);
        frame
    }

    /// Reads on what ffmpeg has decoded, up to `until` (within
    /// `HOLD_BYTES`); whether it's to read more when there's more. With no
    /// room for another, the frames furthest behind `next` make way (`hold`)
    /// while more are held before it than from it on: the pointer moving on
    /// finds its next frames read, and moving back a little, those before.
    fn fill(&mut self) -> bool {
        loop {
            let reached = self.frames.back().is_some_and(|f| f.pts >= self.until - 1e-6);
            let full = self.bytes + self.frames.back().map_or(0, |f| f.yuv.len()) > HOLD_BYTES;
            if reached || (full && self.next <= self.frames.len() / 2) {
                return false;
            }
            match self.stream.try_recv() {
                Ok(frame) => self.hold(frame),
                Err(TryRecvError::Empty) => return true,
                // The file ended.
                Err(TryRecvError::Disconnected) => return false,
            }
        }
    }

    /// Which of the frames held is the one at `file_time`, if this decodes
    /// `stretch` at `picture`'s rate and size.
    fn holds(&self, stretch: &Stretch, picture: Picture, file_time: f64) -> Option<usize> {
        if self.stretch != *stretch || self.picture != picture {
            return None;
        }
        let half = 0.5 / picture.fps;
        self.frames.iter().position(|f| (f.pts - file_time).abs() < half)
    }
}

/// What `Player::preview` gives: the frame at a time, where in the
/// timeline it is, and whether it's exactly the one showing there (else the
/// first ffmpeg gave, the file not reaching the time).
pub struct Preview {
    pub frame: Arc<Frame>,
    pub time: f64,
    pub exact: bool,
}

/// Where the last frame of `duration` seconds at `fps` shows (what's over a
/// whole number of frames by a hundredth of one is a length rounded up).
fn last_frame(duration: f64, fps: f64) -> f64 {
    (((duration * fps - 0.01).ceil() - 1.0) / fps).max(0.0)
}

/// Where a seek to `time` lands: on the frame showing there, at `fps`, the
/// last one from there to the end of `duration`; but not back out of a stretch
/// with footage that starts at `start`, off the frame grid, into the gap
/// before it.
fn snap(time: f64, fps: f64, duration: f64, start: Option<f64>) -> f64 {
    let time = time.max(0.0);
    let snapped = ((time * fps + 1e-6).floor() / fps).min(last_frame(duration, fps));
    match start {
        Some(start) if snapped < start && time >= start => start,
        _ => snapped,
    }
}

/// How long a file that couldn't be read stays so before it's tried again
/// (its drive may be waking).
const UNREAD: Duration = Duration::from_secs(2);

/// What a file was found to hold (None: it couldn't be read), and when.
struct Probed {
    info: Option<Info>,
    at: Instant,
}

impl Probed {
    fn new(info: Option<Info>) -> Probed {
        Probed { info, at: Instant::now() }
    }
}

struct Inner {
    ffmpeg: PathBuf,
    /// The preview decoder (`Player::preview`), and what wakes its thread to read on.
    preview: Mutex<Option<Decoder>>,
    preview_wake: Condvar,
    /// Held by a preview from start to end, so previews come one at a time
    /// (the next may use the decoder the last one started), while `preview`
    /// itself is let go of during a decode, which closing mustn't wait for.
    previewing: Mutex<()>,
    /// What plays, and how many times it was changed (counted under its lock).
    timeline: Mutex<Timeline>,
    changes: AtomicU64,
    /// What each file holds, as probed when first needed (`Inner::info`).
    sources: Mutex<HashMap<PathBuf, Probed>>,
    /// The loudness asked for, 0 to 1, as bits of an f32 (the output's own, once there is one).
    volume: Mutex<Arc<AtomicU32>>,
    state: Mutex<State>,
    wake: Condvar,
    frame: Mutex<Option<Arc<Frame>>>,
    /// Where in the timeline the frame showing is (none: no frame shows).
    shown: Mutex<Option<f64>>,
    on_frame: Mutex<Option<OnFrame>>,
    quit: AtomicBool,
    /// Frames shown, and dropped for being late (for measuring).
    shown_count: AtomicU64,
    dropped: AtomicU64,
    /// Where the footage isn't here, the time stands until it is (a VOD from
    /// a site, fetched as it plays), rather than passing it in black (an edit).
    waits_for_footage: AtomicBool,
    /// The playing decoder is in place (its ffmpeg started), and when a
    /// frame last showed: for telling a stall's cause (`Player::diagnosis`).
    decoding: AtomicBool,
    last_shown: Mutex<Option<Instant>>,
}

impl Inner {
    fn duration(&self) -> f64 {
        self.timeline.lock().unwrap().duration()
    }

    fn time(&self) -> f64 {
        self.state.lock().unwrap().time(self.duration())
    }

    /// What plays, and the count of its changes.
    fn planned(&self) -> (Timeline, u64) {
        let timeline = self.timeline.lock().unwrap();
        (timeline.clone(), self.changes.load(Ordering::Acquire))
    }

    /// Whether epoch `epoch` still is: no seek since, nor the player closed.
    fn is_now(&self, epoch: u64) -> bool {
        self.state.lock().unwrap().epoch == epoch && !self.quit.load(Ordering::Acquire)
    }

    /// What `path` holds, probing it the first time, however long its drive
    /// takes: for the threads (what the app's own asks is answered from what's
    /// known: `picture_at`).
    fn info(&self, path: &Path) -> Option<Info> {
        if let Some(probed) = self.sources.lock().unwrap().get(path)
            && (probed.info.is_some() || probed.at.elapsed() < UNREAD)
        {
            return probed.info.clone();
        }
        let info = decode::probe(&self.ffmpeg, path).ok();
        self.sources.lock().unwrap().insert(path.to_path_buf(), Probed::new(info.clone()));
        info
    }

    /// The file playing at `time`, if there's one.
    fn file_at(&self, time: f64) -> Option<PathBuf> {
        Some(self.timeline.lock().unwrap().at(time)?.source.as_ref()?.path.clone())
    }

    /// The picture of the file playing at `time`, if there's one and it's been read.
    fn picture_at(&self, time: f64) -> Option<Picture> {
        let path = self.file_at(time)?;
        self.sources.lock().unwrap().get(&path)?.info.as_ref()?.picture
    }

    /// Epoch `epoch` began where a seek went before the file there was read
    /// (`State::asked`), which has been now: it starts over from the frame
    /// showing at the time asked, if that's not where it is. Whether it does.
    fn land(&self, epoch: u64) -> bool {
        let s = self.state.lock().unwrap();
        let Some(asked) = s.asked.filter(|_| s.epoch == epoch) else { return false };
        drop(s);
        let time = self.snap(asked);
        let mut s = self.state.lock().unwrap();
        if s.epoch != epoch || time == s.at {
            return false;
        }
        s.restart(time);
        self.wake.notify_all();
        true
    }

    /// Whether `time` is where the footage isn't here, and is waited for.
    fn waits_at(&self, time: f64) -> bool {
        self.waits_for_footage.load(Ordering::Acquire)
            && self.timeline.lock().unwrap().at(time).is_some_and(|stretch| stretch.source.is_none())
    }

    /// Where a seek to `time` lands (`Player::snap`).
    fn snap(&self, time: f64) -> f64 {
        let fps = self.picture_at(time).map_or(DEFAULT_FPS, |p| p.fps);
        let start = self.timeline.lock().unwrap().at(time.max(0.0)).filter(|s| s.source.is_some()).map(|s| s.at);
        snap(time, fps, self.duration(), start)
    }

    /// Goes to the frame showing at `time` (`Player::seek`).
    fn seek(&self, time: f64) {
        let known = self.picture_at(time).is_some();
        let asked = time.clamp(0.0, self.duration());
        let time = self.snap(time);
        let mut s = self.state.lock().unwrap();
        s.ended = false;
        s.restart(time);
        s.asked = (!known).then_some(asked);
        self.wake.notify_all();
    }

    /// The preview decoder, if it holds the frame at `file_time` of
    /// `stretch` (at `picture`): taken to play from that frame on.
    fn adopt(&self, stretch: &Stretch, picture: Picture, file_time: f64) -> Option<Decoder> {
        let mut slot = self.preview.lock().unwrap();
        let at = slot.as_ref()?.holds(stretch, picture, file_time)?;
        let mut decoder = slot.take()?;
        // Those before it count as given out: kept, to preview from later.
        decoder.next = at;
        decoder.until = f64::NEG_INFINITY;
        decoder.kept = PLAYED_KEPT;
        decoder.trim();
        Some(decoder)
    }

    /// `decoder`, played from till now, previews from here on with what it
    /// holds, unless a preview was asked for meanwhile.
    fn keep_for_preview(&self, mut decoder: Decoder) {
        let mut slot = self.preview.lock().unwrap();
        if slot.is_none() {
            decoder.until = f64::NEG_INFINITY;
            decoder.kept = f64::INFINITY;
            *slot = Some(decoder);
        }
    }
}

/// A timeline, playing or paused at a time.
pub struct Player {
    inner: Arc<Inner>,
    /// The thread that decodes and shows frames (`run`): it ends only when
    /// the player closes, or if it panics.
    thread: std::thread::JoinHandle<()>,
}

/// Where no file's rate is known: a seek lands on a step of this.
const DEFAULT_FPS: f64 = 30.0;

impl Player {
    /// Opens `path` alone, paused at its start. One of sound alone plays with
    /// no frame showing (`sound_only_at`).
    pub fn open_file(ffmpeg: &Path, path: &Path) -> Result<Player> {
        Player::open_file_at(ffmpeg, path, 0.0)
    }

    /// The same at the frame showing at `at`, none before it shown.
    pub fn open_file_at(ffmpeg: &Path, path: &Path, at: f64) -> Result<Player> {
        Player::open_file_until(ffmpeg, path, at, None, &AtomicBool::new(false))
    }

    /// `open_file_at`, given up once `cancel` is set while the file is read.
    /// It's `known` to be that long, for where that can't be found in time
    /// (`decode::probe_until`).
    pub fn open_file_until(
        ffmpeg: &Path,
        path: &Path,
        at: f64,
        known: Option<f64>,
        cancel: &AtomicBool,
    ) -> Result<Player> {
        let info = decode::probe_until(ffmpeg, path, known, cancel)?;
        let duration = info.duration.context("the file's length isn't known")?;
        let known = HashMap::from([(path.to_path_buf(), Probed::new(Some(info)))]);
        Player::start(ffmpeg, Timeline::file(path, duration), known, at)
    }

    /// Opens `timeline`, paused at its start: the file there is read first,
    /// so its frame rate is known.
    pub fn open(ffmpeg: &Path, timeline: Timeline) -> Result<Player> {
        Player::open_at(ffmpeg, timeline, 0.0)
    }

    /// The same at the frame showing at `at`, none before it shown.
    pub fn open_at(ffmpeg: &Path, timeline: Timeline, at: f64) -> Result<Player> {
        Player::start(ffmpeg, timeline, HashMap::new(), at)
    }

    /// The same, what some files hold `known` already.
    fn start(ffmpeg: &Path, timeline: Timeline, known: HashMap<PathBuf, Probed>, at: f64) -> Result<Player> {
        let inner = Arc::new(Inner {
            ffmpeg: ffmpeg.to_path_buf(),
            preview: Mutex::new(None),
            preview_wake: Condvar::new(),
            previewing: Mutex::new(()),
            timeline: Mutex::new(timeline),
            changes: AtomicU64::new(0),
            sources: Mutex::new(known),
            volume: Mutex::new(Arc::new(AtomicU32::new(1f32.to_bits()))),
            state: Mutex::new(State {
                playing: false,
                at: 0.0,
                since: Instant::now(),
                epoch: 0,
                ended: false,
                sound: None,
                output: false,
                speed: 1.0,
                ready: false,
                asked: None,
            }),
            wake: Condvar::new(),
            frame: Mutex::new(None),
            shown: Mutex::new(None),
            on_frame: Mutex::new(None),
            quit: AtomicBool::new(false),
            shown_count: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            waits_for_footage: AtomicBool::new(false),
            decoding: AtomicBool::new(false),
            last_shown: Mutex::new(None),
        });
        if let Some(path) = inner.file_at(at) {
            inner.info(&path);
        }
        inner.seek(at);
        let shared = inner.clone();
        let thread = std::thread::Builder::new().name("player".into()).spawn(move || run(&shared))?;
        let shared = inner.clone();
        std::thread::Builder::new().name("sound".into()).spawn(move || run_sound(&shared))?;
        let shared = inner.clone();
        std::thread::Builder::new().name("preview".into()).spawn(move || run_preview(&shared))?;
        Ok(Player { inner, thread })
    }

    /// Plays `timeline` instead, from the same time: without a break where
    /// what's under the playhead is the same (the picture's thread takes the
    /// new one up at the next stretch; the sound's, which queues ahead of the
    /// time and may be past it, at once: `take_up`).
    pub fn set_timeline(&self, timeline: Timeline) {
        let mut s = self.inner.state.lock().unwrap();
        let time = s.time(self.inner.duration());
        let mut held = self.inner.timeline.lock().unwrap();
        // Unchanged under the playhead, or only played further: no break.
        let same = match (held.at(time), timeline.at(time)) {
            (Some(old), Some(new)) => old.continued_by(new),
            (None, None) => true,
            _ => false,
        };
        *held = timeline;
        self.inner.changes.fetch_add(1, Ordering::AcqRel);
        let duration = held.duration();
        drop(held);
        // Ended, a timeline that now goes further plays on from the end,
        // rather than from the start again.
        let longer = s.ended && duration > time + 1e-6;
        if !same || longer {
            s.ended = false;
            // Cut short of where it is: on the last frame left.
            s.restart(if time < duration { time } else { self.inner.snap(duration) });
        }
        // Nothing left to play (its last piece taken out): paused.
        if duration <= 0.0 && s.playing {
            s.at = 0.0;
            s.asked = None;
            s.playing = false;
            s.sound = None;
        }
        self.inner.wake.notify_all();
    }

    pub fn timeline(&self) -> Timeline {
        self.inner.timeline.lock().unwrap().clone()
    }

    pub fn duration(&self) -> f64 {
        self.inner.duration()
    }

    /// The frame rate of what plays at `time` (the file's there), if known: a
    /// file not read yet isn't waited for.
    pub fn fps_at(&self, time: f64) -> Option<f64> {
        self.inner.picture_at(time).map(|p| p.fps)
    }

    /// Whether what plays at `time` is known to be sound alone: no picture
    /// is coming. Not of a stretch whose file isn't here, nor of one that
    /// couldn't be read.
    pub fn sound_only_at(&self, time: f64) -> bool {
        let source = self.inner.timeline.lock().unwrap().at(time).and_then(|s| s.source.clone());
        let info = source.and_then(|s| self.inner.info(&s.path));
        info.is_some_and(|i| i.audio && i.picture.is_none())
    }

    /// The frame rate where the playhead is, if known.
    pub fn fps(&self) -> Option<f64> {
        self.fps_at(self.time())
    }

    /// Told what to do when a frame is due (shown by `frame`) or the
    /// timeline ends, from the player's thread.
    pub fn on_frame(&self, f: OnFrame) {
        *self.inner.on_frame.lock().unwrap() = Some(f);
    }

    /// The frame showing now.
    pub fn frame(&self) -> Option<Arc<Frame>> {
        self.inner.frame.lock().unwrap().clone()
    }

    /// Where in the timeline the frame showing is: where the picture really
    /// is, which the time runs ahead of between frames, and stands apart
    /// from while a seek finds its frame. None while no frame shows.
    pub fn shown(&self) -> Option<f64> {
        *self.inner.shown.lock().unwrap()
    }

    pub fn time(&self) -> f64 {
        self.inner.time()
    }

    pub fn playing(&self) -> bool {
        self.inner.state.lock().unwrap().playing
    }

    /// Whether the time moves: playing, and the sound (where there's an
    /// output) playing out. After play or a seek while playing the time
    /// stands until the sound starts (`Event::Running` tells when).
    pub fn running(&self) -> bool {
        self.inner.state.lock().unwrap().running()
    }

    /// Whether the picture of the last seek is still to come: the frame
    /// showing (`shown`) is from before it.
    pub fn settling(&self) -> bool {
        !self.inner.state.lock().unwrap().ready
    }

    pub fn play(&self) {
        let fps = self.fps().unwrap_or(DEFAULT_FPS);
        let mut s = self.inner.state.lock().unwrap();
        let duration = self.inner.duration();
        // Nothing to play (an edit with no pieces): it stays paused.
        if s.playing || duration <= 0.0 {
            return;
        }
        s.playing = true;
        // Sought to the end, it stands on the last frame (or waits for it).
        let at_end = s.asked.unwrap_or(s.at) >= last_frame(duration, fps) - 1e-6;
        if s.ended || at_end && !self.inner.waits_at(s.at) {
            // From the start again: the decoders start over.
            s.ended = false;
            s.asked = None;
            s.restart(0.0);
        } else {
            s.resume();
        }
        self.inner.wake.notify_all();
    }

    pub fn pause(&self) {
        let mut s = self.inner.state.lock().unwrap();
        if !s.playing {
            return;
        }
        s.at = s.time(self.inner.duration());
        s.playing = false;
        s.sound = None;
        self.inner.wake.notify_all();
    }

    pub fn toggle(&self) {
        if self.playing() { self.pause() } else { self.play() }
    }

    /// Where a seek to `time` lands: the start of the frame showing there.
    /// Not back out of the footage `time` is in, into a gap before it: a
    /// site's footage can start off the frame grid (Twitch's, where its
    /// first frame shows, 0.067 s in its millisecond times, just past the
    /// grid's 0.0667), and in the gap the player waits for footage.
    pub fn snap(&self, time: f64) -> f64 {
        self.inner.snap(time)
    }

    /// Goes to the frame showing at `time`. Its file not read yet, which isn't
    /// waited for, or not here, it goes where that would be at the usual
    /// frame rate, and lands on the frame once the file is read.
    pub fn seek(&self, time: f64) {
        self.inner.seek(time);
    }

    /// The frame a seek to `time` would show, without seeking (`Previewer::preview`).
    pub fn preview(&self, time: f64) -> Option<Preview> {
        self.previewer().preview(time)
    }

    /// What previews this player's frames, apart from it: so the app can
    /// wait for a frame without holding the player meanwhile.
    pub fn previewer(&self) -> Previewer {
        Previewer { inner: self.inner.clone() }
    }

    /// Moves `frames` frames (back, if negative), pausing.
    pub fn step(&self, frames: i64) {
        self.pause();
        let at = self.time();
        let fps = self.fps_at(at).unwrap_or(DEFAULT_FPS);
        self.seek(at + frames as f64 / fps);
    }

    /// Whether there's a sound output (so the time follows the sound).
    pub fn has_sound(&self) -> bool {
        self.inner.state.lock().unwrap().output
    }

    /// Frames shown, and dropped for being late, since the player was opened.
    pub fn counts(&self) -> (u64, u64) {
        (self.inner.shown_count.load(Ordering::Relaxed), self.inner.dropped.load(Ordering::Relaxed))
    }

    /// How many seconds of the timeline a second of play is.
    pub fn speed(&self) -> f64 {
        self.inner.state.lock().unwrap().speed
    }

    /// Plays `speed` times as fast (within 0.25 to 4), the sound at the
    /// same pitch. Playing, it starts over from the time now, as a seek
    /// does: the sound's decoder is made for one speed.
    pub fn set_speed(&self, speed: f64) {
        let speed = speed.clamp(0.25, 4.0);
        let mut s = self.inner.state.lock().unwrap();
        if s.speed == speed {
            return;
        }
        if s.playing {
            let at = s.time(self.inner.duration());
            s.speed = speed;
            s.restart(at);
        } else {
            s.speed = speed;
        }
        self.inner.wake.notify_all();
    }

    /// The loudness, 0 to 1.
    pub fn volume(&self) -> f32 {
        f32::from_bits(self.inner.volume.lock().unwrap().load(Ordering::Acquire))
    }

    /// Whether the time stands where the footage isn't here, until it is
    /// (`set_timeline` with it there plays on), rather than passing it.
    pub fn set_waits_for_footage(&self, waits: bool) {
        self.inner.waits_for_footage.store(waits, Ordering::Release);
        // Started over where it is, as a seek does: the threads may have
        // looked at what's under the playhead already (they start as it
        // opens), and marked it ready to run past footage that isn't here.
        let mut s = self.inner.state.lock().unwrap();
        let time = s.time(self.inner.duration());
        s.restart(time);
        drop(s);
        self.inner.wake.notify_all();
    }

    /// Whether the time is to stand where the footage isn't here (`set_waits_for_footage`).
    pub fn waits_for_footage(&self) -> bool {
        self.inner.waits_for_footage.load(Ordering::Acquire)
    }

    /// Whether the time stands where it is for footage not here yet.
    pub fn waiting_for_footage(&self) -> bool {
        let s = self.inner.state.lock().unwrap();
        s.playing && self.inner.waits_at(s.time(self.inner.duration()))
    }

    pub fn set_volume(&self, volume: f32) {
        self.inner.volume.lock().unwrap().store(volume.clamp(0.0, 1.0).to_bits(), Ordering::Release);
    }

    /// What the player's threads are at, for telling why it stalls (the
    /// end-to-end tests' page dump). Never waits long on a lock: one held
    /// by a stuck thread is reported as such (`state` None).
    pub fn diagnosis(&self) -> Diagnosis {
        let inner = &self.inner;
        let duration = within(&inner.timeline).map(|t| t.duration());
        let state = within(&inner.state).map(|s| StateSeen {
            epoch: s.epoch,
            playing: s.playing,
            ready: s.ready,
            ended: s.ended,
            time: duration.map(|d| s.time(d)),
            speed: s.speed,
            sound_output: s.output,
        });
        let frame = within(&inner.frame);
        Diagnosis {
            state,
            duration,
            shown: within(&inner.shown).and_then(|s| *s),
            frame_pts: frame.as_ref().and_then(|f| f.as_ref().map(|f| f.pts)),
            frame_known: frame.is_some(),
            last_frame_ms_ago: within(&inner.last_shown).and_then(|at| at.map(|at| at.elapsed().as_millis() as u64)),
            decoding: inner.decoding.load(Ordering::Acquire),
            thread_alive: !self.thread.is_finished(),
            shown_count: inner.shown_count.load(Ordering::Relaxed),
            dropped: inner.dropped.load(Ordering::Relaxed),
        }
    }
}

/// What `Player::diagnosis` reports.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Diagnosis {
    /// The clock's state; None if its lock couldn't be had (a thread holds it).
    pub state: Option<StateSeen>,
    /// The timeline's length; None if its lock couldn't be had.
    pub duration: Option<f64>,
    /// Where in the timeline the frame showing is.
    pub shown: Option<f64>,
    /// The pts (in its file) of the frame showing, if one is.
    pub frame_pts: Option<f64>,
    /// Whether `frame_pts` could be read (its lock had).
    pub frame_known: bool,
    /// How long since a frame last showed, if one has.
    pub last_frame_ms_ago: Option<u64>,
    /// The playing decoder is in place: its ffmpeg started and not run out.
    pub decoding: bool,
    /// The player's thread runs (it ends with the player, or a panic).
    pub thread_alive: bool,
    /// Frames shown, and dropped for being late, since it opened.
    pub shown_count: u64,
    pub dropped: u64,
}

/// The clock's state, as `Player::diagnosis` saw it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StateSeen {
    /// Counted up at every seek and play from the end (`State::epoch`).
    pub epoch: u64,
    pub playing: bool,
    /// The picture has its first frame of this epoch (until then the time stands).
    pub ready: bool,
    pub ended: bool,
    pub time: Option<f64>,
    pub speed: f64,
    /// There's a sound output, so the time follows the sound.
    pub sound_output: bool,
}

/// `mutex`'s guard, if it's had within a moment (a poisoned one too): for
/// looking without waiting on a thread that's stuck holding it.
fn within<T>(mutex: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    let end = Instant::now() + Duration::from_millis(200);
    loop {
        match mutex.try_lock() {
            Ok(guard) => return Some(guard),
            Err(TryLockError::Poisoned(poisoned)) => return Some(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) if Instant::now() < end => std::thread::sleep(Duration::from_millis(5)),
            Err(TryLockError::WouldBlock) => return None,
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // Under the state's lock, so no thread between reading `quit` and
        // waiting misses the wake.
        let s = self.inner.state.lock().unwrap();
        self.inner.quit.store(true, Ordering::Release);
        self.inner.wake.notify_all();
        drop(s);
        // And the preview's thread, under its lock likewise.
        let _p = self.inner.preview.lock().unwrap();
        self.inner.preview_wake.notify_all();
    }
}

/// Previews a player's frames (`Player::previewer`).
pub struct Previewer {
    inner: Arc<Inner>,
}

impl Previewer {
    /// The frame a seek to `time` would show, without seeking: from the
    /// preview decoder if it holds it or is about to read it, else from a new
    /// one started there, or a little before where the pointer is moving back
    /// (it then reads on half a second, for the next times asked, and for
    /// play from one of them to take over). None where nothing plays at
    /// `time`, ffmpeg gives nothing, or the player is closed.
    pub fn preview(&self, time: f64) -> Option<Preview> {
        if self.inner.quit.load(Ordering::Acquire) {
            return None;
        }
        // Its file read, if it hasn't been: where its frames are is known then.
        self.inner.info(&self.inner.file_at(time)?)?;
        let time = self.inner.snap(time);
        let stretch = self.inner.timeline.lock().unwrap().at(time)?.clone();
        let source = stretch.source.as_ref()?;
        let picture = self.inner.info(&source.path)?.picture?;
        let file_time = stretch.file_time(time);
        let _one_at_a_time = self.inner.previewing.lock().unwrap();
        let mut slot = self.inner.preview.lock().unwrap();
        if let Some(decoder) = slot.as_mut()
            && let Some(at) = decoder.holds(&stretch, picture, file_time)
        {
            let frame = decoder.look(at);
            self.inner.preview_wake.notify_all();
            return Some(Preview { time: stretch.time(frame.pts), frame, exact: true });
        }
        // Reading on, or a new one's start and first frames, takes as long as
        // ffmpeg takes (a long GOP's worth of decoding), so it's done without
        // the slot held: closing the player takes it, and closes on the app's
        // main thread.
        let there = slot.take();
        drop(slot);
        let away = there.as_ref().and_then(|d| d.away(&stretch, picture, file_time));
        let mut decoder = match (there, away) {
            (Some(there), Some(away)) if away > 0.0 && away <= PREVIEW_NEAR => there,
            (there, away) => {
                // The one there stops before another starts.
                drop(there);
                let back = away.is_some_and(|away| (-PREVIEW_NEAR..0.0).contains(&away));
                let start = if back { Decoder::start_before } else { Decoder::start };
                let mut decoder = start(&self.inner.ffmpeg, &stretch, picture, file_time)?;
                decoder.kept = f64::INFINITY;
                decoder
            }
        };
        let wanted = || !self.inner.quit.load(Ordering::Acquire);
        let preview = decoder.read_to(file_time, wanted).map(|at| {
            let frame = decoder.look(at);
            let exact = (frame.pts - file_time).abs() < 0.5 / picture.fps;
            Preview { time: stretch.time(frame.pts), frame, exact }
        });
        if decoder.frames.is_empty() {
            return None;
        }
        let mut slot = self.inner.preview.lock().unwrap();
        // Closed meanwhile: its thread no longer clears the slot, so this
        // one stops here. Else it takes the place of one the player's thread
        // left there meanwhile (`keep_for_preview`): the preview asked for
        // wins, as when it held the slot throughout.
        let gone = if self.inner.quit.load(Ordering::Acquire) { Some(decoder) } else { slot.replace(decoder) };
        self.inner.preview_wake.notify_all();
        drop(slot);
        drop(gone);
        preview
    }
}

/// The preview decoder's thread: reads on what it's decoded, up to half a
/// second past the frame last previewed, so the next frames are at hand.
fn run_preview(inner: &Inner) {
    let mut slot = inner.preview.lock().unwrap();
    loop {
        if inner.quit.load(Ordering::Acquire) {
            // Its ffmpeg stops now, not when the last of the player goes.
            *slot = None;
            return;
        }
        if slot.as_mut().is_some_and(Decoder::fill) {
            // More to read, not decoded yet.
            drop(slot);
            std::thread::sleep(Duration::from_millis(5));
            slot = inner.preview.lock().unwrap();
        } else {
            slot = inner.preview_wake.wait(slot).unwrap();
        }
    }
}

/// How late a frame may be and still show, rather than be dropped for the
/// next, in seconds of the clock.
const LATE: f64 = 0.5;
/// How long the picture stands for frames that late: a late one is better
/// than none, while the sound plays on.
const STILL: Duration = Duration::from_millis(100);
/// How far behind the time a decoder's frames may fall, in seconds of the
/// clock, before one is started ahead of the time in its place: it decodes no
/// faster than it plays, and won't catch up.
const BEHIND: f64 = 1.0;
/// How far ahead that one starts, in seconds of the clock: as long as one took
/// to give its first frame, and at least and at most this.
const LEAD: (f64, f64) = (0.5, 10.0);
/// A moment this near has come, in seconds of the clock: a frame's time comes
/// back from the file's a hair off the one asked.
const NEAR: f64 = 1e-4;
/// How long before a stretch ends the next one's decoder is started.
const PREFETCH: f64 = 1.0;

/// What a thread walks the timeline with: where it is, and what's next.
struct Walk {
    epoch: u64,
    /// The speed, as it was when this epoch began (a change starts a new one).
    speed: f64,
    timeline: Timeline,
    /// The count of the timeline's changes when it was taken up.
    changes: u64,
    /// The stretch being played, by index.
    index: usize,
    /// Where in it to start (the time asked, the first time; then its start).
    from: f64,
}

impl Walk {
    /// Where the player is now: the stretch under its time, from there.
    fn start(inner: &Inner) -> Option<Walk> {
        let s = inner.state.lock().unwrap();
        let (timeline, changes) = inner.planned();
        let from = s.time(timeline.duration());
        let index = timeline.index_at(from)?;
        Some(Walk { epoch: s.epoch, speed: s.speed, timeline, changes, index, from })
    }

    fn stretch(&self) -> &Stretch {
        &self.timeline.stretches()[self.index]
    }

    /// On to the next stretch, with the timeline as it is now; None at the end.
    fn advance(&mut self, inner: &Inner) -> Option<()> {
        let end = self.stretch().end();
        (self.timeline, self.changes) = inner.planned();
        self.on_from(end)
    }

    /// On to what plays from `end`, where a stretch ends; None at the timeline's end.
    fn on_from(&mut self, end: f64) -> Option<()> {
        self.index = self.timeline.index_at(end)?;
        if self.stretch().end() <= end + 1e-6 {
            return None;
        }
        self.from = self.stretch().at.max(end);
        Some(())
    }

    /// `next`'s stream, if it was readied for the stretch now being
    /// played, from where it plays: a timeline planned again since may
    /// have changed what comes after.
    fn readied<T>(&self, next: Option<(Stretch, T)>) -> Option<T> {
        next.filter(|(stretch, _)| stretch == self.stretch() && stretch.at == self.from).map(|(_, stream)| stream)
    }
}

/// Waits until the time passes `until` or the player is paused, seeks or
/// quits; whether it's still this epoch.
fn wait_until(inner: &Inner, epoch: u64, until: f64) -> bool {
    let mut s = inner.state.lock().unwrap();
    loop {
        if s.epoch != epoch || inner.quit.load(Ordering::Acquire) {
            return false;
        }
        if !s.playing {
            s = inner.wake.wait(s).unwrap();
            continue;
        }
        let wait = (until - s.time(inner.duration())) / s.speed;
        if wait <= NEAR {
            return true;
        }
        s = inner.wake.wait_timeout(s, Duration::from_secs_f64(wait.min(0.01))).unwrap().0;
    }
}

/// The picture is ready for epoch `epoch` (its first frame is in hand, to be
/// shown next, or there's none to show: `frame`): the time may run, and
/// without a sound output it runs from now (told as `Event::Running`).
/// Paused with no frame to come, that's told (`Event::Settled`).
fn mark_ready(inner: &Inner, epoch: u64, frame: bool) {
    let mut s = inner.state.lock().unwrap();
    if s.epoch != epoch || s.ready {
        return;
    }
    s.ready = true;
    s.asked = None;
    let by_clock = s.sound.is_none();
    if by_clock {
        s.since = Instant::now();
    }
    let event = match s.playing {
        true => by_clock.then_some(Event::Running),
        false => (!frame).then_some(Event::Settled),
    };
    drop(s);
    inner.wake.notify_all();
    if let Some(event) = event
        && let Some(f) = inner.on_frame.lock().unwrap().as_ref()
    {
        f(event);
    }
}

/// The player's thread: decodes from the time, shows each frame at its moment.
fn run(inner: &Inner) {
    // The decoder playing, kept past a seek: if the one previewing is taken
    // over there, this one previews in its place.
    let mut current: Option<Decoder> = None;
    'start: loop {
        if inner.quit.load(Ordering::Acquire) {
            return;
        }
        let Some(mut walk) = Walk::start(inner) else {
            // Nothing to play (an edit emptied): no frame shows. Then wait
            // for a timeline, or to quit.
            show_nothing(inner);
            let empty = |_: &mut State| {
                let none = inner.timeline.lock().unwrap().stretches().is_empty();
                none && !inner.quit.load(Ordering::Acquire)
            };
            let s = inner.state.lock().unwrap();
            drop(inner.wake.wait_while(s, empty).unwrap());
            continue;
        };
        let epoch = walk.epoch;
        let mut first = true;
        let mut next: Option<(Stretch, Stream<Arc<Frame>>)> = None;
        // The picture fell too far behind, and was taken on ahead of the time
        // (`BEHIND`); how long a decoder has taken to give its first frame.
        let (mut skipped, mut lead) = (false, LEAD.0);
        let reached = loop {
            let stretch = walk.stretch().clone();
            let picture = stretch.source.as_ref().and_then(|s| inner.info(&s.path)?.picture);
            if first && inner.land(epoch) {
                continue 'start;
            }
            if stretch.source.is_none() && inner.waits_for_footage.load(Ordering::Acquire) {
                wait_for_footage(inner, &walk, first);
                continue 'start;
            }
            let Some(picture) = picture else {
                // No footage, or no picture: black while the time passes it.
                show_nothing(inner);
                mark_ready(inner, epoch, false);
                next = None;
                if !wait_until(inner, epoch, stretch.end()) {
                    continue 'start;
                }
                if walk.advance(inner).is_none() {
                    break stretch.end();
                }
                first = false;
                continue;
            };
            let readied = if skipped { None } else { walk.readied(next.take()).filter(|_| !first) };
            let asked = Instant::now();
            let (decoder, adopted) = decoder_for(inner, &walk, picture, readied);
            let old = std::mem::replace(&mut current, decoder);
            inner.decoding.store(current.is_some(), Ordering::Release);
            if let Some(old) = old.filter(|_| adopted) {
                inner.keep_for_preview(old);
            }
            let Some(decoder) = current.as_mut() else {
                // ffmpeg wouldn't start: nothing to show till the next seek.
                mark_ready(inner, epoch, false);
                wait_until(inner, epoch, f64::INFINITY);
                continue 'start;
            };
            // Whether it has given a frame, and how late the next ones may be
            // (as late as its first and `BEHIND`, or it would never show one).
            let (mut given, mut most) = (false, BEHIND);
            let mut behind = false;
            while let Some(frame) = decoder.recv(|| inner.is_now(epoch)) {
                if !given {
                    lead = lead.max(asked.elapsed().as_secs_f64()).min(LEAD.1);
                }
                let time = stretch.time(frame.pts);
                let past = time >= stretch.end() - 1e-6;
                if first {
                    mark_ready(inner, epoch, !past);
                }
                if past {
                    break;
                }
                prefetch(inner, stretch.end(), time.max(inner.time()), &mut next, |s| picture_of(inner, s));
                match moment(inner, epoch, time, first, skipped && !given) {
                    Moment::Gone => continue 'start,
                    Moment::Due(late) => {
                        if !given {
                            most += late;
                        }
                        let still = inner.last_shown.lock().unwrap().is_none_or(|at| at.elapsed() >= STILL);
                        behind = late > most;
                        if behind || late > LATE && !still {
                            inner.dropped.fetch_add(1, Ordering::Relaxed);
                        } else {
                            show(inner, frame, time);
                        }
                    }
                    Moment::Early => behind = true,
                }
                (first, given) = (false, true);
                if behind {
                    break;
                }
            }
            // None there (sound longer than the picture, a file cut short):
            // the file's last one, if that's not far back, stands for them.
            let none = decoder.frames.is_empty();
            let last = if none { last_before(inner, epoch, &stretch, picture, walk.from) } else { None };
            if !inner.is_now(epoch) {
                // Sought while it waited for a frame: a decoder that hasn't
                // given one stops now, rather than decode on beside the next.
                if current.as_ref().is_some_and(|d| d.frames.is_empty()) {
                    current = None;
                    inner.decoding.store(false, Ordering::Release);
                }
                continue 'start;
            }
            current = None;
            inner.decoding.store(false, Ordering::Release);
            if behind {
                let from = ahead(inner, lead);
                skipped = from < stretch.end() - 1e-6;
                if skipped {
                    walk.from = from.max(stretch.at);
                    continue;
                }
                // It would start past the stretch's end: the next one's goes on.
                prefetch(inner, stretch.end(), stretch.end(), &mut next, |s| picture_of(inner, s));
            }
            skipped = false;
            if none && last.is_none() {
                show_nothing(inner);
            }
            mark_ready(inner, epoch, last.is_some());
            if let Some(last) = last {
                show(inner, last, walk.from);
            }
            // The file ran out before the stretch's end: the time passes the rest.
            if !wait_until(inner, epoch, stretch.end()) {
                continue 'start;
            }
            if walk.advance(inner).is_none() {
                break stretch.end();
            }
            first = false;
        };
        end(inner, epoch, reached);
    }
}

/// How far back a file's last frame is looked for, in seconds: near first.
const BACK: [f64; 2] = [1.0, 8.0];

/// The last frame of `stretch`'s file (of `picture`) before `time` in the
/// timeline, from where on it has none; within the stretch, and `BACK`. None
/// too once it's no longer epoch `epoch`.
fn last_before(inner: &Inner, epoch: u64, stretch: &Stretch, picture: Picture, time: f64) -> Option<Arc<Frame>> {
    let source = stretch.source.as_ref()?;
    for back in BACK {
        let from = (time - back).max(stretch.at);
        let mut stream = Video::new(&inner.ffmpeg, &source.path, picture).from(stretch.file_time(from)).ok()?;
        let mut last = None;
        while let Some(frame) = stream.recv_while(|| inner.is_now(epoch)) {
            last = Some(frame);
        }
        if last.is_some() || from <= stretch.at || !inner.is_now(epoch) {
            return last;
        }
    }
    None
}

/// Where a decoder that has fallen behind the time is to go on: `lead` seconds
/// of the clock ahead of it, for its first frame to come in time; paused, the
/// time itself, whose frame is to show.
fn ahead(inner: &Inner, lead: f64) -> f64 {
    let s = inner.state.lock().unwrap();
    let time = s.time(inner.duration());
    let on = if s.playing { lead * s.speed } else { 0.0 };
    drop(s);
    inner.snap(time + on)
}

/// `walk`'s stretch has no footage here yet, and the time waits for it: it
/// stands at the stretch's start (begun again there if it ran into it) till
/// a timeline with the footage, or a seek, starts over. `first`: it began
/// there, so it stands already, which is told (`Event::Waiting`).
fn wait_for_footage(inner: &Inner, walk: &Walk, first: bool) {
    *inner.shown.lock().unwrap() = None;
    if first {
        if let Some(f) = inner.on_frame.lock().unwrap().as_ref() {
            f(Event::Waiting);
        }
        wait_until(inner, walk.epoch, f64::INFINITY);
        return;
    }
    let mut s = inner.state.lock().unwrap();
    if s.epoch == walk.epoch {
        s.restart(walk.from.max(walk.stretch().at));
        inner.wake.notify_all();
    }
}

/// The decoder of `walk`'s stretch (its file of `picture`) from where it
/// plays, and whether it was the preview's: the one `readied` for it, else
/// the preview decoder if it holds the frame there, else a new one (None:
/// ffmpeg wouldn't start).
fn decoder_for(
    inner: &Inner,
    walk: &Walk,
    picture: Picture,
    readied: Option<Stream<Arc<Frame>>>,
) -> (Option<Decoder>, bool) {
    let stretch = walk.stretch();
    if let Some(stream) = readied {
        return (Some(Decoder::new(stretch.clone(), picture, stream)), false);
    }
    let file_time = stretch.file_time(walk.from);
    match inner.adopt(stretch, picture, file_time) {
        Some(decoder) => (Some(decoder), true),
        None => (Decoder::start(&inner.ffmpeg, stretch, picture, file_time), false),
    }
}

/// Readies `next`, the stream of the stretch after one that ends at `end`,
/// once `time` is within `PREFETCH` of that, so the join costs no wait: as
/// `start` starts it, with the stretch it's for (`Walk::readied`). Another
/// in its place where the timeline has another there now.
fn prefetch<T>(
    inner: &Inner,
    end: f64,
    time: f64,
    next: &mut Option<(Stretch, T)>,
    start: impl FnOnce(&Stretch) -> Option<T>,
) {
    if end - time > PREFETCH {
        return;
    }
    let coming = inner.timeline.lock().unwrap().starting(end).cloned();
    if next.as_ref().map(|(stretch, _)| stretch) != coming.as_ref() {
        *next = coming.and_then(|coming| start(&coming).map(|stream| (coming, stream)));
    }
}

/// `stretch`'s pictures from its start, if it has any here.
fn picture_of(inner: &Inner, stretch: &Stretch) -> Option<Stream<Arc<Frame>>> {
    let source = stretch.source.as_ref()?;
    let picture = inner.info(&source.path)?.picture?;
    Video::new(&inner.ffmpeg, &source.path, picture).from(stretch.from).ok()
}

/// No frame shows, nor the last one still: there's nothing to play, or no
/// picture where it plays.
fn show_nothing(inner: &Inner) {
    *inner.shown.lock().unwrap() = None;
    if inner.frame.lock().unwrap().take().is_some()
        && let Some(f) = inner.on_frame.lock().unwrap().as_ref()
    {
        f(Event::Frame);
    }
}

/// What comes of a frame waiting for its moment (`moment`).
enum Moment {
    /// It has come, this many seconds of the clock ago.
    Due(f64),
    /// It isn't to come: paused before it, where the frames up to it were
    /// skipped.
    Early,
    /// A seek, a new timeline or quitting came first.
    Gone,
}

/// Waits for the moment of the frame due at `time` in epoch `epoch`: when
/// the time reaches it; at once if paused and it's the `first` (the frame at
/// the time). Paused, those due by then still show as they're decoded, so the
/// picture comes to be the one at the time; with those before this one
/// `skipped`, it can't.
fn moment(inner: &Inner, epoch: u64, time: f64, first: bool, skipped: bool) -> Moment {
    let mut s = inner.state.lock().unwrap();
    loop {
        if s.epoch != epoch || inner.quit.load(Ordering::Acquire) {
            return Moment::Gone;
        }
        let wait = (time - s.time(inner.duration())) / s.speed;
        if wait <= NEAR || first && !s.playing {
            return Moment::Due((-wait).max(0.0));
        }
        if !s.playing {
            if skipped {
                return Moment::Early;
            }
            s = inner.wake.wait(s).unwrap();
            continue;
        }
        // The sound's clock isn't signalled, so looked at often.
        s = inner.wake.wait_timeout(s, Duration::from_secs_f64(wait.min(0.01))).unwrap().0;
    }
}

/// Shows `frame`, the one at `time`.
fn show(inner: &Inner, frame: Arc<Frame>, time: f64) {
    inner.shown_count.fetch_add(1, Ordering::Relaxed);
    *inner.last_shown.lock().unwrap() = Some(Instant::now());
    *inner.frame.lock().unwrap() = Some(frame);
    *inner.shown.lock().unwrap() = Some(time);
    if let Some(f) = inner.on_frame.lock().unwrap().as_ref() {
        f(Event::Frame);
    }
}

/// The timeline of epoch `epoch` ended, at `reached`: the time stays at its
/// end, paused, until a seek, a new timeline or quitting. Made longer just
/// then, it plays on from there.
fn end(inner: &Inner, epoch: u64, reached: f64) {
    let mut s = inner.state.lock().unwrap();
    if s.epoch != epoch {
        return;
    }
    let duration = inner.duration();
    if duration > reached + 1e-6 {
        s.restart(reached);
        inner.wake.notify_all();
        return;
    }
    s.at = duration;
    s.playing = false;
    s.sound = None;
    s.ended = true;
    drop(s);
    // The sound thread waits while playing: it lets its output go.
    inner.wake.notify_all();
    if let Some(f) = inner.on_frame.lock().unwrap().as_ref() {
        f(Event::Ended);
    }
    s = inner.state.lock().unwrap();
    while s.epoch == epoch && !inner.quit.load(Ordering::Acquire) {
        s = inner.wake.wait(s).unwrap();
    }
}

/// Sound queued before it's let out, so it doesn't run dry at once.
const START: f64 = 0.1;

/// How long the output stream runs on, silent, once nothing plays, before
/// it's paused: longer than the sound a device holds handed to it.
const SETTLE: Duration = Duration::from_millis(200);

/// `stretch`'s sound from the timeline's `time` on, from its own file or its
/// source's: `rate` samples a second at `speed`. None where there's none here.
fn sound_of(inner: &Inner, stretch: &Stretch, time: f64, rate: u32, speed: f64) -> Option<Stream<decode::Samples>> {
    let source = stretch.source.as_ref().map(|s| &s.path);
    let path = stretch.sound.as_ref().map(|s| &s.path).or(source)?;
    inner.info(path).filter(|info| info.audio)?;
    Audio::new(&inner.ffmpeg, path).from(stretch.sound_time(time), rate, speed).ok()
}

/// How far an epoch's sound is queued: in sample pairs from where it began,
/// so what each stretch's end is rounded by doesn't add up over the joins.
struct Queued {
    from: f64,
    /// Seconds of the timeline a pair plays.
    pair: f64,
    pairs: i64,
}

impl Queued {
    /// How many pairs more till the timeline's `end` (less than none: it's
    /// queued past it).
    fn left(&self, end: f64) -> i64 {
        ((end - self.from) / self.pair).round() as i64 - self.pairs
    }

    fn time(&self) -> f64 {
        self.from + self.pairs as f64 * self.pair
    }
}

/// Takes the timeline up as it is now, changed while a stretch's sound was
/// `queued` to its `end` or part of the way: what's queued beyond where it
/// plays the same is taken back, and what plays there now comes next. Until
/// when the stretch goes on.
fn take_up(inner: &Inner, out: &Output, walk: &mut Walk, queued: &mut Queued, end: f64) -> f64 {
    let (timeline, changes) = inner.planned();
    let end = end.min(walk.timeline.same_until(&timeline, inner.time()));
    (walk.timeline, walk.changes) = (timeline, changes);
    let past = usize::try_from(-queued.left(end)).unwrap_or_default();
    queued.pairs -= out.take_back(past) as i64;
    end
}

/// How long till an output is looked for again where the last was soon gone,
/// or there was none: at first, and at most (twice as long each time).
const AGAIN: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(30));

/// The sound's thread: plays to the computer's output until that's gone, then
/// to the one there is, looked for while playing. Without one, the player
/// keeps time by the computer's clock.
fn run_sound(inner: &Inner) {
    let mut wait = Duration::ZERO;
    loop {
        let began = Instant::now();
        if let Some(out) = Output::open() {
            {
                // The output's own gain takes over, at the loudness asked so far.
                let mut volume = inner.volume.lock().unwrap();
                out.volume().store(volume.load(Ordering::Acquire), Ordering::Release);
                *volume = out.volume();
            }
            set_output(inner, true);
            play_out(inner, &out);
            if inner.quit.load(Ordering::Acquire) {
                return;
            }
            set_output(inner, false);
        }
        if began.elapsed() > AGAIN.1 {
            wait = Duration::ZERO;
        }
        let quit = || inner.quit.load(Ordering::Acquire);
        let s = inner.state.lock().unwrap();
        let (mut s, _) = inner.wake.wait_timeout_while(s, wait, |s| s.playing && !quit()).unwrap();
        while !s.playing && !quit() {
            s = inner.wake.wait(s).unwrap();
        }
        drop(s);
        if quit() {
            return;
        }
        wait = (wait * 2).clamp(AGAIN.0, AGAIN.1);
    }
}

/// There's a sound output (`there`), or no longer: playing, the time goes on
/// from where it is, with the sound once that plays out, or by the computer's
/// clock from now (told as `Event::Running` if it stood).
fn set_output(inner: &Inner, there: bool) {
    let mut s = inner.state.lock().unwrap();
    s.output = there;
    if !s.playing {
        return;
    }
    let stood = !s.running();
    s.at = s.time(inner.duration());
    s.resume();
    let moves = stood && s.running();
    drop(s);
    inner.wake.notify_all();
    if moves && let Some(f) = inner.on_frame.lock().unwrap().as_ref() {
        f(Event::Running);
    }
}

/// Decodes the sound from the time and keeps `out` fed while playing, stretch
/// by stretch (silence where one has no sound); once it's playing out, the
/// time follows it. Until `out` is gone, or the player closes.
fn play_out(inner: &Inner, out: &Output) {
    let rate = out.rate();
    'start: loop {
        if out.lost() {
            return;
        }
        out.set_running(false);
        out.clear();
        {
            // Paused: the stream writes silence a moment, so what it was
            // given plays out rather than waiting in it for the next play,
            // then stops till then (an idle stream wakes the computer
            // every few milliseconds, and underruns when it's busy).
            let s = inner.state.lock().unwrap();
            let (mut s, _) = inner
                .wake
                .wait_timeout_while(s, SETTLE, |s| !s.playing && !inner.quit.load(Ordering::Acquire))
                .unwrap();
            if !s.playing && !inner.quit.load(Ordering::Acquire) {
                // Without the lock: a device can take its time to stop, and
                // whoever asks the player anything would wait with it (the
                // app does on its main thread).
                drop(s);
                out.pause();
                s = inner.state.lock().unwrap();
                while !s.playing && !inner.quit.load(Ordering::Acquire) {
                    s = inner.wake.wait(s).unwrap();
                }
            }
        }
        if inner.quit.load(Ordering::Acquire) {
            return;
        }
        out.resume();
        let Some(mut walk) = Walk::start(inner) else {
            // Nothing to play where it is: wait for a change (a new timeline,
            // a seek, a pause), rather than look again at once.
            let s = inner.state.lock().unwrap();
            let epoch = s.epoch;
            let _ = inner.wake.wait_timeout_while(s, Duration::from_millis(250), |s| {
                s.epoch == epoch && s.playing && !inner.quit.load(Ordering::Acquire)
            });
            continue;
        };
        let (epoch, speed) = (walk.epoch, walk.speed);
        let mut queued = Queued { from: walk.from, pair: speed / rate as f64, pairs: 0 };
        let changed = |walk: &Walk| walk.changes != inner.changes.load(Ordering::Acquire);
        let mut started = false;
        let mut next: Option<(Stretch, Stream<decode::Samples>)> = None;
        loop {
            let stretch = walk.stretch().clone();
            // Where there's no sound, silence for as long as the stretch.
            let readied = walk.readied(next.take());
            let mut stream = readied.or_else(|| sound_of(inner, &stretch, walk.from, rate, speed));
            let mut end = stretch.end();
            while queued.left(end) > 0 {
                if !still_playing(inner, out, epoch, started) {
                    continue 'start;
                }
                if changed(&walk) {
                    end = take_up(inner, out, &mut walk, &mut queued, end);
                    continue;
                }
                // Let out once a little is queued, so it doesn't run dry at
                // once, and the picture is ready to start with it (till then
                // the queue fills, and waits full).
                if !started && out.queued() >= START {
                    match let_out(inner, out, epoch, rate) {
                        None => continue 'start,
                        Some(live) => started = live,
                    }
                }
                if out.queued() >= sound::AHEAD {
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                }
                let wanted = || still_playing(inner, out, epoch, started);
                let chunk = next_chunk(stream.as_mut(), wanted, queued.left(end) as usize);
                out.push(&chunk);
                queued.pairs += (chunk.len() / 2) as i64;
                prefetch(inner, end, queued.time(), &mut next, |s| sound_of(inner, s, s.at, rate, speed));
            }
            // The timeline's sound is all queued once there's no more to go
            // on to (less of it, near the end, than is let out at): it's let
            // out once the picture is ready, and plays out, and the picture
            // ends the play; unless the timeline changes meanwhile.
            while walk.on_from(if queued.left(end) < 0 { queued.time() } else { end }).is_none() {
                if !still_playing(inner, out, epoch, started) {
                    continue 'start;
                }
                if changed(&walk) {
                    end = take_up(inner, out, &mut walk, &mut queued, end);
                    continue;
                }
                if !started {
                    match let_out(inner, out, epoch, rate) {
                        None => continue 'start,
                        Some(live) => started = live,
                    }
                }
                let s = inner.state.lock().unwrap();
                let _ = inner.wake.wait_timeout(s, Duration::from_millis(10));
            }
        }
    }
}

/// The next sound of a stretch with `left` sample pairs to its end, no more
/// than those (the rest of the file is another's): from `stream`, waited for
/// as long as it's `wanted`, or silence where the file ran out or has none.
fn next_chunk(stream: Option<&mut Stream<decode::Samples>>, wanted: impl Fn() -> bool, left: usize) -> Vec<i16> {
    match stream.and_then(|s| s.recv_while(wanted)) {
        Some(mut samples) => {
            samples.pcm.truncate(left * 2);
            samples.pcm
        }
        None => vec![0; left.min(1024) * 2],
    }
}

/// Whether the time follows `out`'s count: a pause and play since it was
/// let out set a new count, which nothing counts.
fn ours(s: &State, out: &Output) -> bool {
    s.sound.as_ref().is_some_and(|sound| Arc::ptr_eq(&sound.played, &out.played()))
}

/// Whether the sound thread plays on in epoch `epoch`: not paused, sought,
/// quit, or (once `started`) paused and played again in between; nor `out` gone.
fn still_playing(inner: &Inner, out: &Output, epoch: u64, started: bool) -> bool {
    let s = inner.state.lock().unwrap();
    let on = s.epoch == epoch && s.playing && !inner.quit.load(Ordering::Acquire) && (!started || ours(&s, out));
    drop(s);
    on && !out.lost()
}

/// Lets the sound queued out, if the picture's ready, and the time follows
/// it from now (told as `Event::Running`); whether it did, or None if it's
/// no longer epoch `epoch`, or paused.
fn let_out(inner: &Inner, out: &Output, epoch: u64, rate: u32) -> Option<bool> {
    let mut s = inner.state.lock().unwrap();
    if s.epoch != epoch || !s.playing {
        return None;
    }
    if !s.ready {
        return Some(false);
    }
    out.recount();
    s.sound = Some(Sound { played: out.played(), rate, live: true });
    out.set_running(true);
    drop(s);
    if let Some(f) = inner.on_frame.lock().unwrap().as_ref() {
        f(Event::Running);
    }
    Some(true)
}

#[cfg(test)]
mod tests;
