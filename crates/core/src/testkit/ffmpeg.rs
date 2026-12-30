//! A fake ffmpeg that answers as ffmpeg does to what the app asks of it:
//! a file's details (`local::probe`), a cut or a render (`clips::cut`,
//! `render`, through `tools::encode`, its progress included), a still
//! frame, a thumbnail, when a stretch's picture and sound come. It reads and writes fake media files (`Media`):
//! a cut of `-ss` 10 and `-t` 10 from a 60-second file is a 10-second file
//! that says it's 10 s on of that one. It fails as ffmpeg does where the
//! app could meet it: a file that isn't there or isn't media, a stream map
//! that matches nothing, an encoder this build lacks (and its list of
//! encoders, `-encoders`, says so). Its https reader checks certificates, by
//! its own word, unless told otherwise (`trusts_anyone`). On request it fails
//! partway, or holds partway (a still once its input is read, a file's
//! details) at a `Gate`. A file it makes is there from the run's start, as
//! ffmpeg's is, but isn't media till the run's end; what it's made with
//! (`-crf`, `-profile:v`, `-pix_fmt`, `-tag:v`) is kept in it. It keeps what
//! each run was asked (`runs`).
//!
//! It decodes too, as the player and the storyboards ask (crates/player
//! decode.rs, storyboard.rs): raw frames of the size and rate asked from the
//! time asked to the file's end, each frame saying its number
//! (`media::numbered_frame`); the sound as silence, at the rate and channels
//! asked, to its stdout like any output to `pipe:1`; and a
//! storyboard's keyframes, one each second of the file, as pictures naming
//! their time (`media::storyboard_time`). It lists a file's packets
//! (`local::read_from`). These go as fast as the app reads them, and the
//! failures and holds asked for (`fails_at`, `holds_at`) are for the files
//! it makes, not these.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::{audio, local};

use super::media::{self, Media, Video};
use super::tools::{self, Fake, Gate, Run};

/// The fake ffmpeg at a path, faked until it's dropped.
pub struct Ffmpeg {
    fake: Fake,
    plan: Arc<Mutex<Plan>>,
    /// Each run's arguments, in order.
    runs: Arc<Mutex<Vec<Vec<String>>>>,
}

/// What a run that writes a file does, besides its work.
#[derive(Clone, Default)]
struct Plan {
    /// Ends at once, saying this.
    refuse: Option<String>,
    /// Fails once this far through (0 to 1), saying this.
    fail: Option<(f64, String)>,
    /// Can't read its source past this far through (0 to 1).
    cut_off: Option<f64>,
    /// Waits at the gate once this far through.
    hold: Option<(f64, Gate)>,
    /// Encoders it doesn't have (libx265, dnxhd…).
    lacks: Vec<String>,
    /// Its list of encoders waits at this gate.
    list_hold: Option<Gate>,
    /// A still waits at this gate, its input read.
    still_hold: Option<Gate>,
    /// A file's details wait at this gate, the file read.
    details_hold: Option<Gate>,
    /// A decode for the player waits at this gate before its first frame.
    decode_hold: Option<Gate>,
    /// Its https reader checks no certificates (`trusts_anyone`).
    trusts_anyone: bool,
    /// A run reading footage still downloading waits at this gate.
    served_hold: Option<Gate>,
    /// The player's frames come at most this many a second.
    decode_rate: Option<f64>,
}

impl Ffmpeg {
    /// Fakes ffmpeg at `path`.
    pub fn at(path: impl Into<PathBuf>) -> Self {
        let plan = Arc::new(Mutex::new(Plan::default()));
        let runs = Arc::new(Mutex::new(Vec::new()));
        let (planned, ran) = (plan.clone(), runs.clone());
        let fake = tools::fake(path, move |run| {
            ran.lock().unwrap().push(run.args());
            let plan = planned.lock().unwrap().clone();
            answer(run, &plan)
        });
        Ffmpeg { fake, plan, runs }
    }

    /// Fakes the ffmpeg the app finds in `bin_dir` (`Paths::bin`), as it
    /// finds the one it downloaded.
    pub fn in_bin(bin_dir: &Path) -> Self {
        Self::at(crate::deps::managed_path(bin_dir, "ffmpeg"))
    }

    /// Ends its runs, now and to come (`Fake::end`).
    pub fn end(&self) {
        self.fake.end();
    }

    /// Where it is.
    pub fn path(&self) -> &Path {
        self.fake.path()
    }

    /// Each file it makes from now fails `at` (0 to 1) of the way, as
    /// ffmpeg does when a source breaks off: what it wrote is left as it
    /// was, `message` goes to its errors, and it exits with 1.
    pub fn fails_at(&self, at: f64, message: &str) {
        self.plan.lock().unwrap().fail = Some((at, message.into()));
    }

    /// Each run from now ends at once, saying only `message`: as one that
    /// misses a library, or can't open its file just then, does.
    pub fn refuses(&self, message: &str) {
        self.plan.lock().unwrap().refuse = Some(message.into());
    }

    /// Each file it makes from now is made of the first `part` (0 to 1) of
    /// what's asked, as when a drive goes away: it says the rest couldn't be
    /// read, and exits with 0.
    pub fn cuts_off_at(&self, part: f64) {
        self.plan.lock().unwrap().cut_off = Some(part);
    }

    /// Each file it makes from now waits `at` (0 to 1) of the way until
    /// `gate` opens, or the app stops it.
    pub fn holds_at(&self, at: f64, gate: &Gate) {
        self.plan.lock().unwrap().hold = Some((at, gate.clone()));
    }

    /// From now it lacks `encoder` (libx265, dnxhd, prores_ks), as a build
    /// without it does.
    pub fn lacks(&self, encoder: &str) {
        self.plan.lock().unwrap().lacks.push(encoder.into());
    }

    /// From now its list of encoders (`-encoders`) waits until `gate`
    /// opens, or the app stops it, as a first run under a virus scan waits.
    pub fn holds_list(&self, gate: &Gate) {
        self.plan.lock().unwrap().list_hold = Some(gate.clone());
    }

    /// Each still it makes from now (a clip's picture) waits, its input
    /// read, until `gate` opens, or the app stops it: as ffmpeg has the
    /// file open while it decodes the frame.
    pub fn holds_stills(&self, gate: &Gate) {
        self.plan.lock().unwrap().still_hold = Some(gate.clone());
    }

    /// Each time it's asked a file's details from now (`local::probe`, the
    /// player's probe before it opens a file), it waits, the file read,
    /// until `gate` opens, or the app stops it: a probe of a slow disk.
    pub fn holds_details(&self, gate: &Gate) {
        self.plan.lock().unwrap().details_hold = Some(gate.clone());
    }

    /// Each decode for the player it's asked for from now (its playing, a
    /// preview's) waits, the file open, before its first frame, until
    /// `gate` opens, or the player stops it: a long run of frames to
    /// decode before the one asked for.
    pub fn holds_decodes(&self, gate: &Gate) {
        self.plan.lock().unwrap().decode_hold = Some(gate.clone());
    }

    /// From now it's a version before 9, whose https reader takes any server
    /// for the one it asked, and says so (`-h protocol=tls`).
    pub fn trusts_anyone(&self) {
        self.plan.lock().unwrap().trusts_anyone = true;
        self.updated();
    }

    /// Each run from now that reads footage still downloading, by its URL
    /// (`tools::served`), waits, having asked for it, until `gate` opens, or
    /// the app stops it. It fails after: this one reads no URL.
    pub fn holds_served(&self, gate: &Gate) {
        self.plan.lock().unwrap().served_hold = Some(gate.clone());
    }

    /// Each decode of a picture for the player it's asked for from now gives
    /// at most `fps` frames a second, as on a computer too slow for the video.
    pub fn decodes_at(&self, fps: f64) {
        self.plan.lock().unwrap().decode_rate = Some(fps);
    }

    /// From now it works as it should: no failure, refusal, hold or missing
    /// encoder.
    pub fn works(&self) {
        *self.plan.lock().unwrap() = Plan::default();
    }

    /// Its file replaced by another ffmpeg's, as an update or another
    /// download does: the app sees a new ffmpeg at the same path.
    pub fn updated(&self) {
        let was = std::fs::read(self.path()).unwrap();
        std::fs::write(self.path(), [was.as_slice(), b"updated\n"].concat()).unwrap();
    }

    /// The arguments of each run so far, in order.
    pub fn runs(&self) -> Vec<Vec<String>> {
        self.runs.lock().unwrap().clone()
    }
}

/// An input: its path, where it's read from (`-ss` before it), and whether
/// it's a list of files to read one after another (`-f concat`).
struct Input {
    path: String,
    seek: f64,
    list: bool,
}

/// ffmpeg's answer to `run`.
fn answer(run: &mut Run, plan: &Plan) -> i32 {
    if let Some(message) = &plan.refuse {
        run.err(message);
        return 127;
    }
    if run.after("-h").as_deref() == Some("protocol=tls") {
        run.out("tls AVOptions:\n  -ca_file           <string>     ED......... Certificate Authority database file\n");
        run.out(match plan.trusts_anyone {
            true => {
                "  -tls_verify        <int>        ED......... Verify the peer certificate (from 0 to 1) (default 0)\n"
            }
            false => "  -tls_verify        <boolean>    ED......... Verify the peer certificate (default true)\n",
        });
        return 0;
    }
    if run.has("-encoders") {
        if let Some(gate) = &plan.list_hold
            && !run.hold(gate)
        {
            return 255;
        }
        let listed =
            ENCODERS.lines().filter(|l| !plan.lacks.iter().any(|e| l.split_whitespace().nth(1) == Some(e.as_str())));
        run.out(&listed.map(|l| format!("{l}\n")).collect::<String>());
        return 0;
    }
    // What's asked for only to tell when a file starts, and not kept.
    run.leave_out(&local::PICTURE_BESIDE);
    run.leave_out(&local::SOUND_BESIDE);
    let args = run.args();
    let mut inputs: Vec<Input> = Vec::new();
    // An -ss before an input is where that input is read from; one after
    // the last is the output's: a cut drops that much more (`skip`).
    let (mut seek, mut format) = (0.0, None);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-ss" => seek = number(args.get(i + 1)),
            "-f" => format = args.get(i + 1).cloned(),
            // A render's chapters, which are no media.
            "-i" if format.as_deref() == Some("ffmetadata") => {}
            "-i" => {
                let list = format.as_deref() == Some("concat");
                inputs.push(Input { path: args.get(i + 1).cloned().unwrap_or_default(), seek, list });
            }
            _ => {
                i += 1;
                continue;
            }
        }
        if args[i] == "-i" {
            (seek, format) = (0.0, None);
        }
        i += 2;
    }
    let skip = seek;
    if let Some(gate) = &plan.served_hold
        && inputs.iter().any(|i| crate::tools::served(Path::new(&i.path)))
        && !run.hold(gate)
    {
        return 255;
    }
    let mut read = Vec::new();
    for input in &inputs {
        match if input.list { joined(Path::new(&input.path)) } else { Media::read(Path::new(&input.path)) } {
            Some(media) => read.push(media),
            None if !Path::new(&input.path).exists() => {
                run.err(&format!("{}: No such file or directory\n", input.path));
                return 1;
            }
            None => {
                run.err(&format!("{}: Invalid data found when processing input\n", input.path));
                return 1;
            }
        }
    }
    let Some(first) = read.first() else {
        run.err("Output file does not contain any stream\n");
        return 1;
    };
    // Asked nothing of it: its details, and an error for no output.
    let last = args.last().cloned().unwrap_or_default();
    if inputs.last().is_some_and(|i| i.path == last) {
        if let Some(gate) = &plan.details_hold
            && !run.hold(gate)
        {
            return 255;
        }
        let decoders = run.after("-codec_whitelist");
        let decoded = decoders.is_none_or(|allowed| allowed.split(',').any(|d| d == "h264"));
        let details = first.details(&inputs[0].path, decoded);
        run.err(&details);
        return 1;
    }
    for flag in ["-c:v", "-c:a"] {
        if let Some(encoder) = run.after(flag).filter(|e| plan.lacks.contains(e)) {
            run.err(&format!("Unknown encoder '{encoder}'\n"));
            return 1;
        }
    }
    // What's mapped: the first input's picture and sound unless told otherwise.
    let maps: Vec<String> = args.windows(2).filter(|w| w[0] == "-map").map(|w| w[1].clone()).collect();
    let wants = |kind: &str| maps.is_empty() || maps.iter().any(|m| m.starts_with(&format!("0:{kind}")));
    for map in &maps {
        let has = match map.trim_end_matches('?') {
            // (A render's part has what its graph gave, which isn't read: below.)
            _ if inputs[0].list => true,
            m if m.starts_with("0:v") => first.video.is_some(),
            m if m.starts_with("0:a") => first.audio.is_some(),
            _ => true,
        };
        if !has && !map.ends_with('?') {
            run.err(&format!("Stream map '{map}' matches no streams.\n"));
            return 1;
        }
    }
    let picture = !run.has("-vn") && wants("v") && first.video.is_some();
    let sound = wants("a") && first.audio.is_some();

    // Asked when a stretch's first picture and first sound come
    // (`clips::cut`): with its start, as a fake file has both to its end.
    let looks = args.iter().any(|a| a.contains("print(t,"));
    let asked = args.iter().filter(|_| looks).find_map(|a| a.split_once("trim=start=")?.1.split(':').next());
    if let Some(start) = asked.and_then(|start| start.parse::<f64>().ok()) {
        for (there, level) in [(picture, "error"), (sound, "fatal")] {
            if there && inputs[0].seek + start < first.duration {
                run.err(&format!("[Eval @ 0x55d0c8a0] [{level}] {start:.6}\n"));
            }
        }
        return 0;
    }

    // Decoded, for the player (decode.rs) and the storyboards.
    let to_pipe = last == "pipe:1";
    if let Some(gate) = &plan.decode_hold
        && to_pipe
        && matches!(run.after("-f").as_deref(), Some("rawvideo" | "s16le"))
        && !run.hold(gate)
    {
        return 255;
    }
    match run.after("-f").as_deref() {
        Some("rawvideo") if to_pipe && picture => return decode_video(run, first, inputs[0].seek, plan.decode_rate),
        Some("s16le") if to_pipe && sound => return decode_sound(run, first, inputs[0].seek),
        Some("framecrc") if to_pipe => return packets(run, first, inputs[0].seek),
        Some("image2pipe") if to_pipe && run.has("-filter_complex") && first.video.is_some() => {
            let seeks: Vec<f64> = inputs.iter().map(|i| i.seek).collect();
            return storyboard(run, first, &seeks);
        }
        // When its first packet is (`footage::keep`): every fake file has a
        // keyframe at its 0.
        Some("framecrc") if to_pipe && picture => {
            run.out("#tb 0: 1/1000\n0,          0,          0,       33,     1024, 0x00000000\n");
            return 0;
        }
        _ => {}
    }

    // A still: a JPEG to stdout, or one frame as a PNG.
    if run.after("-frames:v").as_deref() == Some("1") {
        if first.video.is_none() {
            run.err("Output file does not contain any stream\n");
            return 1;
        }
        if let Some(gate) = &plan.still_hold
            && !run.hold(gate)
        {
            return 255;
        }
        if last == "pipe:1" {
            run.out_bytes(JPEG);
        } else {
            std::fs::write(&last, PNG).unwrap();
        }
        return 0;
    }

    // Nothing to send down its stdout, as ffmpeg finds a sound decode of a
    // file with none. (A render's maps name its graph's outputs, which
    // aren't read here, so a file it writes may say neither.)
    if to_pipe && !picture && !sound {
        run.err("Output file does not contain any stream\n");
        return 1;
    }
    let available = (first.duration - inputs[0].seek - skip).max(0.0);
    let asked = run.after("-t").map_or(available, |t| number(Some(&t)).min(available));
    let duration = asked * plan.cut_off.unwrap_or(1.0);
    if plan.cut_off.is_some() {
        run.err("[in#0/mov,mp4,m4a,3gp,3g2,mj2 @ 0x55d0c8a0] Error during demuxing: Input/output error\n");
    }
    let codec = |flag: &str, was: Option<&str>| match run.after(flag).as_deref() {
        None | Some("copy") => was.map(str::to_string),
        Some("libx264") => Some("h264".into()),
        Some("libx265") => Some("hevc".into()),
        Some("prores_ks") => Some("prores".into()),
        Some(other) => Some(other.to_string()),
    };
    // Encoded again, its picture is as the options asked; copied, as it was.
    let encoded = run.after("-c:v").is_some_and(|c| c != "copy");
    let asked = |flag: &str, was: &Option<String>| if encoded { run.after(flag) } else { was.clone() };
    let video = first.video.as_ref().filter(|_| picture).map(|v| Video {
        codec: codec("-c:v", Some(&v.codec)).unwrap_or_default(),
        // Made even, as the app's scale asks.
        width: v.width / 2 * 2,
        height: v.height / 2 * 2,
        fps: v.fps,
        crf: asked("-crf", &v.crf),
        profile: asked("-profile:v", &v.profile),
        pix_fmt: asked("-pix_fmt", &v.pix_fmt),
        tag: asked("-tag:v", &v.tag),
    });
    let audio = if sound { codec("-c:a", first.audio.as_deref()) } else { None };
    let cut_from = match &first.cut_from {
        Some((source, start)) => (source.clone(), start + inputs[0].seek + skip),
        None => (inputs[0].path.clone(), inputs[0].seek + skip),
    };
    let container = run.after("-f").unwrap_or_else(|| "mp4".into());
    let made = Media { duration, video, audio, container, cut_from: Some(cut_from), no_length: false };

    let progress = run.after("-progress").as_deref() == Some("pipe:1");
    let us = |fraction: f64| (duration * fraction * 1e6).round() as u64;
    // Its output is there from the start, not yet media, as ffmpeg's is
    // while it writes: a run stopped or failed partway leaves it. One to
    // its stdout (`pipe:1`) is no file.
    if !to_pipe {
        if let Some(dir) = Path::new(&last).parent() {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(&last, BEING_WRITTEN).unwrap();
    }
    let mut before = 0.0;
    for step in [0.25, 0.5, 0.75, 1.0] {
        // Due in this step: past the one before (or at the very start).
        let due = |at: f64| at <= step && (at > before || before == 0.0);
        if let Some((_, gate)) = plan.hold.as_ref().filter(|(at, _)| due(*at))
            && !run.hold(gate)
        {
            return 255;
        }
        if let Some((_, message)) = plan.fail.as_ref().filter(|(at, _)| due(*at)) {
            // What was written so far stays, as ffmpeg leaves it.
            run.err(&format!("{message}\n"));
            return 1;
        }
        if run.stopped() {
            return 255;
        }
        if progress && step < 1.0 {
            run.out(&format!("out_time_us={}\nprogress=continue\n", us(step)));
        }
        before = step;
    }
    if to_pipe {
        run.out_bytes(&made.to_bytes());
    } else {
        made.write(Path::new(&last));
    }
    if progress {
        run.out(&format!("out_time_us={}\nprogress=end\n", us(1.0)));
    }
    0
}

/// `first`'s frames from `seek`, as the player's decoder asks (`-f rawvideo
/// -pix_fmt yuv420p`): each scaled to the size its `-vf` scales to, at the
/// rate `-r` says, from the one showing at `seek` (or, where it's read from
/// further back, the first from the time its filters hold what's before,
/// `local::showing_from`) to the file's end; `slowly`, at most that many a
/// second.
fn decode_video(run: &mut Run, first: &Media, seek: f64, slowly: Option<f64>) -> i32 {
    let video = first.video.as_ref().expect("a picture, as mapped");
    let filters = run.after("-vf").unwrap_or_default();
    let filter = |name: &str| filters.split(',').find_map(|f| f.strip_prefix(name)).map(str::to_string);
    let (width, height) = filter("scale=")
        .and_then(|s| {
            let mut sides = s.split(':').map(|n| n.parse::<u32>().ok());
            Some((sides.next()??, sides.next()??))
        })
        .unwrap_or((video.width, video.height));
    let fps = run.after("-r").and_then(|r| r.parse::<f64>().ok()).unwrap_or(video.fps);
    // The frame showing at the time sought; read from before the time asked,
    // the first at or after it.
    // The app writes `-ss` to the microsecond, so a frame's own time (307/30
    // is 10.233333) can fall a little short of it: ffmpeg starts on that
    // frame still, as its times are the stream's ticks, so a few
    // microseconds short count as on it.
    let held = filters.split_once("if(lt(T,").and_then(|(_, rest)| rest.split(')').next()?.parse::<f64>().ok());
    let from = match held {
        Some(before) if before > 0.0 => ((seek + before) * fps - 1e-6).ceil(),
        _ => (seek * fps + fps * 1e-5).floor(),
    };
    let frames = (first.duration * fps - 1e-6).ceil();
    for n in from.max(0.0) as u64..frames.max(0.0) as u64 {
        if let Some(fps) = slowly {
            std::thread::sleep(std::time::Duration::from_secs_f64(1.0 / fps));
        }
        if run.stopped() {
            return 255;
        }
        run.out_bytes(&media::numbered_frame(n, width, height));
    }
    0
}

/// `first`'s sound from `seek`, as the player's decoder asks (`-f s16le -ac 2
/// -ar <rate>`, and an `atempo` chain to play it faster or slower) and the
/// transcription's (`-ac 1 -ar 16000`, for `-t` seconds): silence, as many
/// samples of as many channels as that much of the file takes at that speed.
/// Asked when its sound is heard (`audio::SAY_TIMES`), it says so of each
/// frame before it gives it, as ffmpeg does.
fn decode_sound(run: &mut Run, first: &Media, seek: f64) -> i32 {
    let rate = run.after("-ar").and_then(|r| r.parse::<f64>().ok()).unwrap_or(48_000.0);
    let channels = run.after("-ac").and_then(|c| c.parse::<usize>().ok()).unwrap_or(2);
    let speed: f64 = run
        .after("-af")
        .map_or(1.0, |chain| chain.split(',').filter_map(|f| f.strip_prefix("atempo=")?.parse::<f64>().ok()).product());
    let available = (first.duration - seek).max(0.0);
    let length = run.after("-t").map_or(available, |t| number(Some(&t)).min(available));
    let says = run.after("-af").is_some_and(|chain| chain.starts_with(audio::SAY_TIMES));
    let mut time = 0.0;
    let mut left = ((length / speed * rate).round() as usize) * 2 * channels;
    let chunk = [0u8; 4096];
    while left > 0 {
        if run.stopped() {
            return 255;
        }
        let n = left.min(chunk.len());
        if says {
            let frame = (n / (2 * channels)) as f64 / rate * speed;
            run.err(&format!("[Eval @ 0x1] [error] {time:.6}\n[Eval @ 0x1] [fatal] {:.6}\n", frame * 1e6));
            time += frame;
        }
        run.out_bytes(&chunk[..n]);
        left -= n;
    }
    0
}

/// `first`'s packets from `seek`, for `-t` seconds, listed as
/// `-f framecrc` does (`local::read_from`): one of each of its streams every
/// tenth of a second, at times counted from `seek` or, with `-copyts`, from
/// the file's start.
fn packets(run: &mut Run, first: &Media, seek: f64) -> i32 {
    let end = run.after("-t").map_or(first.duration, |t| (seek + number(Some(&t))).min(first.duration));
    let zero = if run.has("-copyts") { 0 } else { (seek * 1000.0).round() as i64 };
    let streams = usize::from(first.video.is_some()) + usize::from(first.audio.is_some());
    let mut said: String = (0..streams).map(|s| format!("#tb {s}: 1/1000\n")).collect();
    for n in (seek * 10.0).floor() as i64..(end * 10.0).ceil() as i64 {
        let at = n * 100 - zero;
        said.extend((0..streams).map(|s| format!("{s}, {at:10}, {at:10},      100,     2110, 0x9d1c3a5e\n")));
    }
    run.out(&said);
    0
}

/// A storyboard's batch (storyboard.rs `grab`): each input sought to a
/// slot's time gives the keyframe at or before it (one each whole second of
/// the file), told by `showinfo` on stderr as the time from where that
/// input was sought, and its picture to stdout, in order of input. An MPEG-TS
/// file's inputs are sought earlier and their frames up to the slot's time
/// shown (its `trim=end=` in the graph), the last of them taken; with no
/// keyframe between, or past the file's end, the input gives none.
fn storyboard(run: &mut Run, first: &Media, seeks: &[f64]) -> i32 {
    let graph = run.after("-filter_complex").unwrap_or_default();
    let late = graph.contains("reverse");
    let filters = if late { 6 } else { 4 };
    // Each input's part of the graph, `[k:v:0]…[vk];`, in order.
    let parts: Vec<&str> = graph.split(';').collect();
    let mut said = String::new();
    let mut out = Vec::new();
    for (k, &seek) in seeks.iter().enumerate() {
        let part = parts.get(k).copied().unwrap_or_default();
        let scale = part.split(',').find_map(|f| f.strip_prefix("scale=")).unwrap_or_default();
        let mut sides = scale.split(':').map(|n| n.parse::<u32>().unwrap_or(0));
        let (width, height) = (sides.next().unwrap_or(0), sides.next().unwrap_or(0));
        // The keyframes it shows: the one it lands on, or (sought earlier)
        // each up to the slot's time.
        let keyframes: Vec<f64> = if late {
            let until = part
                .split(',')
                .find_map(|f| f.split_once("trim=end=").map(|(_, n)| n.parse::<f64>().unwrap_or(0.0)))
                .unwrap_or(0.0);
            let (a, b) = (seek.ceil() as u64, (seek + until).floor() as u64);
            (a..=b).map(|s| s as f64).filter(|&s| s <= seek + until).collect()
        } else {
            vec![(seek + 1e-6).floor()]
        };
        let keyframes: Vec<f64> = keyframes.into_iter().filter(|&s| s < first.duration).collect();
        let Some(&shown) = keyframes.last() else { continue };
        let n = filters * k + 1;
        for (i, &pts) in keyframes.iter().enumerate() {
            said += &format!("[Parsed_showinfo_{n} @ 0x0] n:{i:4} pts:{:7} pts_time:{} duration:1\n", 0, pts - seek);
        }
        out.extend(media::storyboard_jpeg(shown, width, height));
    }
    run.err(&said);
    run.out_bytes(&out);
    0
}

/// What a file it's making holds till it's whole: no media yet.
const BEING_WRITTEN: &[u8] = b"FAKE MEDIA (being written)\n";

/// What `ffmpeg -encoders` lists, as a full build does, but shorter: the
/// encoders the app asks for, and a few beside.
const ENCODERS: &str = "Encoders:
 V..... = Video
 A..... = Audio
 S..... = Subtitle
 .F.... = Frame-level multithreading
 ..S... = Slice-level multithreading
 ...X.. = Codec is experimental
 ....B. = Supports draw_horiz_band
 .....D = Supports direct rendering method 1
 ------
 VFS..D dnxhd                VC3/DNxHD
 V....D libx264              libx264 H.264 / AVC / MPEG-4 AVC / MPEG-4 part 10 (codec h264)
 V....D libx265              libx265 H.265 / HEVC (codec hevc)
 VFS..D mjpeg                MJPEG (Motion JPEG)
 V....D png                  PNG (Portable Network Graphics) image
 VF.... prores               Apple ProRes
 VFS... prores_ks            Apple ProRes (iCodec Pro) (codec prores)
 A....D aac                  AAC (Advanced Audio Coding)
 A....D pcm_s16le            PCM signed 16-bit little-endian";

/// The files a list for ffmpeg's concat demuxer names (render.rs), as the
/// one they are together: like the first, and as long as all.
fn joined(list: &Path) -> Option<Media> {
    let list = std::fs::read_to_string(list).ok()?;
    let files = list.lines().filter_map(|l| l.strip_prefix("file '")?.strip_suffix('\''));
    let parts: Option<Vec<Media>> = files.map(|f| Media::read(Path::new(&f.replace("'\\''", "'")))).collect();
    let parts = parts?;
    Some(Media { duration: parts.iter().map(|p| p.duration).sum(), ..parts.first()?.clone() })
}

fn number(arg: Option<&String>) -> f64 {
    arg.and_then(|a| a.parse().ok()).unwrap_or(0.0)
}

/// A one-pixel PNG, as a thumbnail is.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49,
    0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0, 0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d,
    0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// The start and end of a JPEG, as a still frame's bytes begin and end.
const JPEG: &[u8] = &[0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0xff, 0xd9];
