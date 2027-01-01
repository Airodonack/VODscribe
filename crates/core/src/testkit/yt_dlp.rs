//! A fake yt-dlp that answers as yt-dlp does to what the app asks of it: a
//! VOD's details (`-J`, from what the test says the site serves), its
//! downloads (`fetch::download`: the audio, the whole video, or a section of
//! it), written as fake media files (`Media`) cut from the VOD's link, their
//! picture no taller than the format asked for (`-f`, "height<=480"), and
//! its version (`--version`, `tools::update_yt_dlp`). A YouTube video's chat
//! replay (`--write-subs --sub-langs live_chat`, `chat::fetch`) is written a
//! line at a time to its part file, as yt-dlp writes it, then renamed into
//! place; a video the site serves no chat of has none, and nothing is written.
//!
//! A download is written as it comes, a quarter at a time, to a part file
//! beside it (`<file>.part`), as yt-dlp writes, and renamed into place once
//! whole, so one stopped or held partway leaves its part file with what was
//! in. Its size is its bitrate (`tbr` in the details) over its length, else
//! 4000 bytes. It says how far it is after each quarter; for a section,
//! which yt-dlp hands to ffmpeg, the app also gauges that from the part
//! file's growth against the bitrate it prints first. A part
//! file left from before is carried on from where it ends (a section's is
//! started over), and a file already whole isn't downloaded again, as
//! yt-dlp does. It fails as yt-dlp does for
//! a link the site doesn't serve, and on request for one it refuses; or
//! holds partway at a `Gate`. A video can really run longer than its details
//! say (`runs`), as sites' do, which give whole seconds. The network can go
//! (`loses_network`), or one link be out of reach (`cant_reach`): then it says
//! so of both a look-up and a download. Or the ffmpeg it hands sections to
//! alone can't connect (`shuts_out_ffmpeg`).
//!
//! A link served in pieces (HLS, `serves_pieces`) is written a line a piece,
//! `piece 7`, so a test can tell what's missing. Pieces the site doesn't give
//! (`loses_pieces`) are left out, or it gives up at the first, as it's asked;
//! then with the pieces after it beside, and its place noted ahead of what's
//! in, both as yt-dlp leaves them (`fetch::pieces`). A section that breaks
//! off (`cuts_sections`) ends well all the same, ffmpeg saying so if it's
//! asked to speak (`fetch::section`), and its file tells how far it goes.
//!
//! A section is written as ffmpeg is told (`ffmpeg_o:`): without its picture
//! (`-vn`), and in Matroska from the keyframe before its start, unless what's
//! before is dropped (`-ss 0`).

use std::collections::{HashMap, VecDeque};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use super::media::Media;
use super::tools::{self, Fake, Gate, Run};

/// The fake yt-dlp at a path, faked until it's dropped.
pub struct YtDlp {
    fake: Fake,
    site: Arc<Mutex<Site>>,
}

/// What the fake site serves, and what its downloads do.
#[derive(Clone)]
struct Site {
    /// Each link's details, as yt-dlp's `-J` gives them.
    serves: HashMap<String, Value>,
    /// Each channel's or playlist's link, with its videos' links.
    lists: HashMap<String, Vec<String>>,
    /// Each link's chat replay, as the lines of yt-dlp's `live_chat.json`.
    chats: HashMap<String, Vec<String>>,
    /// Each chat replay's download waits here once its first line is written.
    chat_hold: Option<Gate>,
    /// Each chat replay's download is given up on after this many lines.
    chat_ends: Option<usize>,
    /// Links whose downloads the site refuses (403).
    refuses: Vec<String>,
    /// Links served in pieces: how many each has, and the ones it loses.
    pieces: HashMap<String, (u32, Vec<Loss>)>,
    /// What the next sections come in as: how long (0: with an error), what
    /// ffmpeg says.
    cuts: Arc<Mutex<VecDeque<(f64, String)>>>,
    /// How long links' videos really are, where their details say otherwise.
    runs: HashMap<String, f64>,
    /// The disk is full: no download can be written.
    disk_full: bool,
    /// Each download waits here once this far in (0 to 1), before it says so.
    hold: Option<(f64, Gate)>,
    /// Each look-up of a link's details (`-J`) waits here before it answers.
    details_hold: Option<Gate>,
    /// What `--version` says.
    version: String,
    /// There's no network; or there is, and these links are out of reach.
    no_network: bool,
    out_of_reach: Vec<String>,
    /// Connections fail for a few seconds in each download.
    drops_out: bool,
    /// For how many sections more ffmpeg can't connect.
    ffmpeg_shut_out: Arc<Mutex<u32>>,
    /// How often it found no way to a site.
    turned_away: Arc<AtomicUsize>,
}

/// Pieces of a link the site doesn't give.
#[derive(Clone)]
struct Loss {
    pieces: RangeInclusive<u32>,
    /// For how many downloads more.
    goes: Arc<Mutex<u32>>,
    /// What yt-dlp says it got instead.
    error: String,
}

impl Default for Site {
    fn default() -> Self {
        Site {
            serves: HashMap::new(),
            lists: HashMap::new(),
            chats: HashMap::new(),
            refuses: Vec::new(),
            pieces: HashMap::new(),
            cuts: Arc::default(),
            runs: HashMap::new(),
            disk_full: false,
            hold: None,
            chat_hold: None,
            chat_ends: None,
            details_hold: None,
            version: VERSION.into(),
            no_network: false,
            out_of_reach: Vec::new(),
            drops_out: false,
            ffmpeg_shut_out: Arc::default(),
            turned_away: Arc::default(),
        }
    }
}

/// The version a fake yt-dlp says it is till told otherwise (`is_version`).
pub const VERSION: &str = "2025.10.22";

impl YtDlp {
    /// Fakes yt-dlp at `path`.
    pub fn at(path: impl Into<PathBuf>) -> Self {
        let site = Arc::new(Mutex::new(Site::default()));
        let served = site.clone();
        let fake = tools::fake(path, move |run| {
            let site = served.lock().unwrap().clone();
            answer(run, &site)
        });
        YtDlp { fake, site }
    }

    /// Fakes the yt-dlp the app manages in `bin_dir` (`Paths::bin`).
    pub fn in_bin(bin_dir: &Path) -> Self {
        Self::at(crate::tools::managed_yt_dlp(bin_dir))
    }

    /// Ends its runs, now and to come (`Fake::end`).
    pub fn end(&self) {
        self.fake.end();
    }

    pub fn path(&self) -> &Path {
        self.fake.path()
    }

    /// The site serves `info` (yt-dlp's details, `details`) at its
    /// `webpage_url`.
    pub fn serves(&self, info: Value) {
        let url = info["webpage_url"].as_str().expect("details with a webpage_url").to_string();
        self.site.lock().unwrap().serves.insert(url, info);
    }

    /// The site has a channel or playlist at `url`, of the videos at `links`:
    /// asked for its details, each of theirs is looked up first, unless none
    /// are wanted (`--playlist-items 0`), and one not served is private.
    pub fn serves_list(&self, url: &str, links: &[&str]) {
        let links = links.iter().map(|link| link.to_string()).collect();
        self.site.lock().unwrap().lists.insert(url.into(), links);
    }

    /// The site has a chat replay for video `url`: `lines`, each a moment's
    /// messages as yt-dlp's `live_chat.json` has them (`chat_line`).
    pub fn serves_chat(&self, url: &str, lines: Vec<String>) {
        self.site.lock().unwrap().chats.insert(url.into(), lines);
    }

    /// Each chat replay's download from now waits at `gate` once its first
    /// line is written, as a long chat takes its time.
    pub fn holds_chat(&self, gate: &Gate) {
        self.site.lock().unwrap().chat_hold = Some(gate.clone());
    }

    /// Each chat replay's download from now gets `lines` lines and then a
    /// page that isn't the chat's: yt-dlp gives up without a word, leaving
    /// its part files, and says it's done.
    pub fn gives_up_on_chat(&self, lines: usize) {
        self.site.lock().unwrap().chat_ends = Some(lines);
    }

    /// From now no download can be written, the disk being full.
    pub fn fills_the_disk(&self) {
        self.site.lock().unwrap().disk_full = true;
    }

    /// The disk has room again.
    pub fn finds_room(&self) {
        self.site.lock().unwrap().disk_full = false;
    }

    /// The site refuses downloads of `url` from now (HTTP 403), its details
    /// still served.
    pub fn refuses(&self, url: &str) {
        self.site.lock().unwrap().refuses.push(url.into());
    }

    /// The site serves `url` in `count` pieces.
    pub fn serves_pieces(&self, url: &str, count: u32) {
        self.site.lock().unwrap().pieces.insert(url.into(), (count, Vec::new()));
    }

    /// The next `goes` downloads of `url` (`serves_pieces`) can't get
    /// `pieces`, yt-dlp saying `error` (`HTTP Error 404: Not Found`).
    pub fn loses_pieces(&self, url: &str, pieces: RangeInclusive<u32>, goes: u32, error: &str) {
        let loss = Loss { pieces, goes: Arc::new(Mutex::new(goes)), error: error.into() };
        self.site.lock().unwrap().pieces.get_mut(url).expect("served in pieces").1.push(loss);
    }

    /// The next section, in the order of `cuts_sections`, ends with an error
    /// once ffmpeg said `says`, as one that breaks off in the middle of a
    /// frame of sound does.
    pub fn breaks_sections(&self, says: &str) {
        self.cuts_sections(0.0, says);
    }

    /// The next section downloaded, after any this was said of before, is
    /// `long` seconds long at most, ffmpeg saying `says` of it, a line each
    /// as its https reader does (`Stream ends prematurely at 10, should be 30`).
    /// That its connection timed out it says only if it has a limit
    /// (`-rw_timeout`), and else waits for good.
    pub fn cuts_sections(&self, long: f64, says: &str) {
        self.site.lock().unwrap().cuts.lock().unwrap().push_back((long, says.into()));
    }

    /// The video at `url` really is `seconds` long, whatever its details say.
    pub fn runs(&self, url: &str, seconds: f64) {
        self.site.lock().unwrap().runs.insert(url.into(), seconds);
    }

    /// Each download from now waits at `gate` once it's begun, its first
    /// quarter written, before it says how far it is (`holds_at(0.25, …)`).
    pub fn holds(&self, gate: &Gate) {
        self.holds_at(0.25, gate);
    }

    /// Each download from now waits at `gate` once `at` (0 to 1) of it is
    /// written to its part file (to the quarter it's in), before it says
    /// so, until the gate opens or the app stops it.
    pub fn holds_at(&self, at: f64, gate: &Gate) {
        self.site.lock().unwrap().hold = Some((at, gate.clone()));
    }

    /// Each look-up of a link's details from now (`-J`: an add, a refresh)
    /// waits at `gate` before it answers, as a slow site does.
    pub fn holds_details(&self, gate: &Gate) {
        self.site.lock().unwrap().details_hold = Some(gate.clone());
    }

    /// From now it says it's `version` (`--version`), as after an update.
    pub fn is_version(&self, version: &str) {
        self.site.lock().unwrap().version = version.into();
    }

    /// From now there's no network: nothing is looked up or downloaded.
    pub fn loses_network(&self) {
        self.site.lock().unwrap().no_network = true;
    }

    /// The network is back.
    pub fn finds_network(&self) {
        self.site.lock().unwrap().no_network = false;
    }

    /// From now there's no way to `url` alone, whatever the network does.
    pub fn cant_reach(&self, url: &str) {
        self.site.lock().unwrap().out_of_reach.push(url.into());
    }

    /// From now connections fail for a few seconds in each download: one
    /// whose tries again don't wait (`--retry-sleep`) uses them all up.
    pub fn drops_out(&self) {
        self.site.lock().unwrap().drops_out = true;
    }

    /// The ffmpeg fetching the next `goes` sections can't connect, though
    /// yt-dlp can: as when the network's gone for a moment, or, for all of
    /// them (`u32::MAX`), when a firewall lets only yt-dlp through.
    pub fn shuts_out_ffmpeg(&self, goes: u32) {
        *self.site.lock().unwrap().ffmpeg_shut_out.lock().unwrap() = goes;
    }

    /// How many look-ups and downloads found no way to their site.
    pub fn turned_away(&self) -> usize {
        self.site.lock().unwrap().turned_away.load(Ordering::Relaxed)
    }
}

impl Site {
    /// Whether ffmpeg can't connect for this section (`YtDlp::shuts_out_ffmpeg`).
    fn shuts_out(&self) -> bool {
        let mut goes = self.ffmpeg_shut_out.lock().unwrap();
        let shut_out = *goes > 0;
        *goes = goes.saturating_sub(1);
        shut_out
    }

    /// Whether there's no way to `url`, said as yt-dlp does and counted.
    fn turns_away(&self, run: &mut Run, url: &str) -> bool {
        let away = self.no_network || self.out_of_reach.iter().any(|link| link == url);
        if away {
            self.turned_away.fetch_add(1, Ordering::Relaxed);
            let why = "Failed to resolve 'www.youtube.com' ([Errno -3] Temporary failure in name resolution)";
            run.err(&format!("ERROR: [youtube] x: Unable to download API page: {why}\n"));
        }
        away
    }
}

/// yt-dlp's details of a VOD of `platform` (youtube, twitch, kick) with
/// `id`, at `url`, titled `title`, `duration` seconds long; add to them
/// (`channel`, `upload_date`…) as the site would; `vcodec` "none" for one of
/// sound alone, whose video comes without a picture.
pub fn details(platform: &str, id: &str, url: &str, title: &str, duration: f64) -> Value {
    let extractor = match platform {
        "youtube" => "Youtube",
        "twitch" => "TwitchVod",
        "kick" => "Kick",
        other => other,
    };
    json!({
        "id": id,
        "title": title,
        "duration": duration,
        "webpage_url": url,
        "extractor_key": extractor,
    })
}

/// A line of a YouTube chat replay (`YtDlp::serves_chat`): `author` says
/// `text` `at` seconds into the video.
pub fn chat_line(at: f64, author: &str, text: &str) -> String {
    let message = json!({ "liveChatTextMessageRenderer": {
        "authorName": { "simpleText": author },
        "message": { "runs": [{ "text": text }] },
    } });
    chat_item(at, message)
}

/// A line of a YouTube chat replay (`YtDlp::serves_chat`) that adds `item`
/// (a `liveChatPaidMessageRenderer`, a membership…) `at` seconds into the
/// video, to the millisecond.
pub fn chat_item(at: f64, item: Value) -> String {
    json!({ "replayChatItemAction": {
        "videoOffsetTimeMsec": format!("{}", (at * 1000.0).round() as i64),
        "actions": [{ "addChatItemAction": { "item": item } }],
    } })
    .to_string()
}

/// What a download's part file holds till it's whole: no media yet, as
/// many bytes as are in.
const BEING_WRITTEN: &[u8] = b"FAKE MEDIA (being downloaded)\n";

/// How long before a section's start the keyframe before it is.
const KEYFRAME_BEFORE: f64 = 3.3;

/// A download's size where its details give no bitrate (`tbr`).
const SIZE: u64 = 4000;

fn answer(run: &mut Run, site: &Site) -> i32 {
    let args = run.args();
    if run.has("--version") {
        run.out(&format!("{}\n", site.version));
        return 0;
    }
    if run.has("-J") {
        if let Some(gate) = &site.details_hold
            && !run.hold(gate)
        {
            return 255;
        }
        let url = args.last().cloned().unwrap_or_default();
        if site.turns_away(run, &url) {
            return 1;
        }
        if let Some(links) = site.lists.get(&url) {
            let wanted = if run.after("--playlist-items").as_deref() == Some("0") { 0 } else { links.len() };
            let videos: Vec<&Value> = links[..wanted].iter().filter_map(|link| site.serves.get(link)).collect();
            run.out(&format!("{}\n", json!({ "_type": "playlist", "webpage_url": url, "entries": videos })));
            if videos.len() == wanted {
                return 0;
            }
            run.err("ERROR: [youtube] x: Private video. Sign in if you've been granted access to this video\n");
            return 1;
        }
        return match site.serves.get(&url) {
            Some(info) => {
                run.out(&format!("{info}\n"));
                0
            }
            None => {
                run.err(&format!("ERROR: Unsupported URL: {url}\n"));
                1
            }
        };
    }
    if run.has("--write-subs") && run.after("--sub-langs").as_deref() == Some("live_chat") {
        return write_chat(run, site);
    }
    let Some(info_path) = run.after("--load-info-json") else {
        run.err("ERROR: fake yt-dlp: nothing it knows was asked\n");
        return 2;
    };
    let Some(info) = std::fs::read(&info_path).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else {
        run.err(&format!("ERROR: Cannot read {info_path}\n"));
        return 1;
    };
    let url = info["webpage_url"].as_str().unwrap_or_default().to_string();
    let said = info["duration"].as_f64().unwrap_or(0.0);
    let runs = site.runs.get(&url).copied();
    if site.refuses.contains(&url) && run.has("--download-sections") {
        // ffmpeg fetches a section: yt-dlp doesn't know why it failed.
        if speaks(&args) {
            run.err("[https @ 0x55e8b99705c0] HTTP error 403 Forbidden\n");
            run.err("[in#0 @ 0x55e8b99705c0] Error opening input: Server returned 403 Forbidden (access denied)\n");
            run.err(&format!("Error opening input file {url}&signature=1.\n"));
        }
        run.err("ERROR: ffmpeg exited with code 8\n");
        return 1;
    }
    if site.disk_full {
        // A section ffmpeg writes: yt-dlp doesn't know why it failed.
        let section = run.has("--download-sections");
        let why = if section {
            "ffmpeg exited with code 228"
        } else {
            "unable to write data: [Errno 28] No space left on device"
        };
        run.err(&format!("ERROR: {why}\n"));
        return 1;
    }
    if site.refuses.contains(&url) {
        run.err(&format!("ERROR: [{}] {}: HTTP Error 403: Forbidden\n", info["extractor_key"], info["id"]));
        return 1;
    }
    if site.turns_away(run, &url) {
        return 1;
    }
    if run.has("--download-sections") && site.shuts_out() {
        if speaks(&args) {
            run.err("[tcp @ 0x55e8b99705c0] Failed to resolve hostname d1.example: Name or service not known\n");
        }
        run.err("ERROR: ffmpeg exited with code 1\n");
        return 1;
    }
    let waits = args.windows(2).any(|w| w[0] == "--retry-sleep" && w[1].starts_with("http:"));
    if site.drops_out && !waits {
        let why = "Failed to establish a new connection: [Errno 111] Connection refused";
        run.err(&format!("ERROR: [download] Got error: {why}. Giving up after 10 retries\n"));
        return 1;
    }
    // What's downloaded: a section, the audio alone, or the whole video.
    let section = run.after("--download-sections").and_then(|s| {
        let (from, to) = s.strip_prefix('*')?.split_once('-')?;
        Some((from.parse::<f64>().ok()?, to.parse::<f64>().ok()?))
    });
    let audio = run.has("--fixup") && run.after("--fixup").as_deref() == Some("never");
    let written = args.iter().find_map(|a| a.strip_prefix("ffmpeg_o:")).filter(|_| section.is_some()).unwrap_or("");
    let matroska = written.contains("-f matroska");
    let (mut from, mut to) = section.unwrap_or((0.0, runs.unwrap_or(said)));
    if let Some(runs) = runs.filter(|_| section.is_some()) {
        // yt-dlp ends a section where the details say the video ends; ffmpeg
        // goes by the length it's told last (`-t`), and on to the video's end.
        to = told_length(&args).map_or(to.min(said), |long| from + long).min(runs);
    }
    let in_pieces = site.pieces.get(&url).filter(|_| section.is_none()).cloned();
    if matroska && !written.contains("-ss 0") {
        from = (from - KEYFRAME_BEFORE).max(0.0);
    }
    // A site's VOD of sound alone (a podcast) says it has no picture.
    let sound_alone = audio || info["vcodec"] == "none" || written.contains("-vn");
    let mut media = if sound_alone { Media::sound(to - from) } else { Media::video(to - from) };
    media.cut_from = Some((url, from));
    if let (Some(video), Some(most)) = (&mut media.video, run.after("-f").as_deref().and_then(tallest))
        && video.height > most
    {
        // As sites have them, its sides even: 854x480, 1280x720.
        video.width = (video.width * most / video.height).next_multiple_of(2);
        video.height = most;
    }
    let ext = match (audio, matroska) {
        (true, _) => "m4a",
        (false, true) => "mkv",
        (false, false) => "mp4",
    };
    if matroska {
        media.container = "matroska".into();
    }
    let template = run.after("-o").unwrap_or_default();
    let file = template.replace("%(ext)s", ext);
    // Whole already: "has already been downloaded".
    if Path::new(&file).is_file() {
        run.out(&format!("[vodscribe-file]{file}\n"));
        return 0;
    }
    if let Some((count, losses)) = in_pieces {
        return write_pieces(run, &file, count, &losses);
    }
    // Its bitrate once it's chosen, as `--print before_dl:` asks, and its size.
    let tbr = info["tbr"].as_f64().filter(|r| *r > 0.0);
    for print in args.iter().filter_map(|a| a.strip_prefix("before_dl:")) {
        let rate = tbr.map_or("NA".to_string(), |r| r.to_string());
        run.out(&format!("{}\n", print.replace("%(tbr)s", &rate)));
    }
    let cut = section.and_then(|_| site.cuts.lock().unwrap().pop_front());
    if let Some((long, says)) = &cut {
        let long = *long;
        media.duration = media.duration.min(long);
        if says.contains("timed out") && !args.iter().any(|a| a.contains("-rw_timeout ")) {
            run.hold(&Gate::new());
            return 255;
        }
        if speaks(&args) {
            for line in says.lines() {
                run.err(&format!("[https @ 0x55e8b99705c0] {line}\n"));
            }
        }
        if long <= 0.0 {
            run.err("ERROR: ffmpeg exited with code 183\n");
            return 1;
        }
    }
    let size = tbr.map_or(SIZE, |r| (r * 125.0 * (to - from)) as u64).max(BEING_WRITTEN.len() as u64);
    let part = PathBuf::from(format!("{file}.part"));
    if let Some(dir) = part.parent() {
        std::fs::create_dir_all(dir).unwrap();
    }
    // Carried on from where a download stopped before; a section, which
    // ffmpeg writes, starts over.
    let had = match section {
        None => std::fs::metadata(&part).map_or(0, |m| m.len()),
        Some(_) => 0,
    };
    let mut held = false;
    for quarter in [0.25, 0.5, 0.75, 1.0] {
        let bytes = (size as f64 * quarter) as u64;
        if bytes <= had {
            continue;
        }
        write_part(&part, bytes);
        if !held
            && let Some((at, gate)) = &site.hold
            && *at <= quarter
        {
            held = true;
            if !run.hold(gate) {
                return 255;
            }
        }
        if run.stopped() {
            return 255;
        }
        run.out(&format!("[vodscribe] {bytes} {size} NA NA NA\n"));
    }
    media.write(&part);
    if cut.is_some() && matroska {
        std::fs::write(&part, [Media::matroska_to(media.duration), media.to_bytes()].concat()).unwrap();
    }
    if let Err(e) = std::fs::rename(&part, &file) {
        run.err(&format!("ERROR: Unable to rename file: {e}\n"));
        return 1;
    }
    run.out(&format!("[vodscribe-file]{file}\n"));
    0
}

/// Whether the ffmpeg fetching a section is told by `args` to say what goes
/// wrong (yt-dlp has it say nothing otherwise).
fn speaks(args: &[String]) -> bool {
    args.iter().any(|a| a.starts_with("ffmpeg_i:") && a.contains("-loglevel warning"))
}

/// The length the arguments for the ffmpeg fetching a section tell it.
fn told_length(args: &[String]) -> Option<f64> {
    let given = args.iter().find_map(|a| a.strip_prefix("ffmpeg_i:"))?;
    given.rsplit_once(" -t ")?.1.split_whitespace().next()?.parse().ok()
}

/// The tallest picture format selection `format` asks for first
/// ("bv*[height<=480]+ba/…"), if it says.
fn tallest(format: &str) -> Option<u32> {
    let (_, rest) = format.split_once("height<=")?;
    let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
    rest[..digits].parse().ok()
}

/// The part file at `part`, `bytes` long: no media yet.
fn write_part(part: &Path, bytes: u64) {
    let filler: Vec<u8> = BEING_WRITTEN.iter().copied().cycle().take(bytes as usize).collect();
    std::fs::write(part, filler).unwrap();
}

/// Piece `n` of a link served in pieces, as its file has it.
pub fn piece(n: u32) -> String {
    format!("piece {n}\n")
}

/// A download to `file` of a link served in `count` pieces.
fn write_pieces(run: &mut Run, file: &str, count: u32, losses: &[Loss]) -> i32 {
    let (part, notes) = (format!("{file}.part"), format!("{file}.ytdl"));
    if let Some(dir) = Path::new(file).parent() {
        std::fs::create_dir_all(dir).unwrap();
    }
    let used = |loss: &&Loss| {
        let mut goes = loss.goes.lock().unwrap();
        let left = *goes > 0;
        *goes = goes.saturating_sub(1);
        left
    };
    let losses: Vec<&Loss> = losses.iter().filter(used).collect();
    let lost = |n: u32| losses.iter().find(|loss| loss.pieces.contains(&n)).map(|loss| &loss.error);
    let beside = |n: u32| format!("{part}-Frag{n}");
    let note = |place: u32| {
        let place = json!({ "downloader": { "current_fragment": { "index": place }, "extra_state": {} } });
        std::fs::write(&notes, place.to_string()).unwrap();
    };
    // On from the place it noted, if there's anything before it.
    let noted = std::fs::read(&notes).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    let noted = noted.and_then(|n| n["downloader"]["current_fragment"]["index"].as_u64()).unwrap_or(0) as u32;
    let mut in_so_far = std::fs::read_to_string(&part).ok().filter(|_| noted > 0).unwrap_or_default();
    let from = if in_so_far.is_empty() { 0 } else { noted };
    for n in from + 1..=count {
        if let Some(error) = lost(n) {
            if !run.has("--abort-on-unavailable-fragments") {
                continue;
            }
            let after: Vec<u32> = (n + 1..=count.min(n + 7)).filter(|n| lost(*n).is_none()).collect();
            for n in &after {
                std::fs::write(beside(*n), piece(*n)).unwrap();
            }
            note(n - 1 + after.len() as u32);
            // It asks for eight at once, and says so of each it can't get.
            for error in std::iter::once(error).chain((n + 1..=count.min(n + 7)).filter_map(lost)) {
                run.err(&format!("ERROR: \r[download] Got error: {error}. Giving up after 10 retries\n"));
            }
            run.err(&format!("ERROR: fragment {n} not found, unable to continue\n"));
            return 1;
        }
        in_so_far += &piece(n);
        std::fs::write(&part, &in_so_far).unwrap();
        note(n);
        let _ = std::fs::remove_file(beside(n));
        run.out(&format!("[vodscribe] {} NA NA {n} {count}\n", in_so_far.len()));
    }
    std::fs::rename(&part, file).unwrap();
    let _ = std::fs::remove_file(&notes);
    run.out(&format!("[vodscribe-file]{file}\n"));
    0
}

/// A chat replay's download: its lines to `<-o>.live_chat.json.part` as
/// they come, renamed once whole. None at all for a video without one. One
/// given up on (`YtDlp::gives_up_on_chat`) ends as yt-dlp 2026.10.21's did
/// for a consent page: exit 0, the part file under its own name and the
/// page beside it.
fn write_chat(run: &mut Run, site: &Site) -> i32 {
    let url = run.args().last().cloned().unwrap_or_default();
    let Some(lines) = site.chats.get(&url) else {
        run.err("WARNING: There are no subtitles for the requested languages\n");
        return 0;
    };
    let file = PathBuf::from(format!("{}.live_chat.json", run.after("-o").unwrap_or_default()));
    let part = PathBuf::from(format!("{}.part", file.display()));
    let mut out = std::fs::File::create(&part).unwrap();
    for (i, line) in lines.iter().enumerate().take(site.chat_ends.unwrap_or(usize::MAX)) {
        std::io::Write::write_all(&mut out, format!("{line}\n").as_bytes()).unwrap();
        if i == 0
            && let Some(gate) = &site.chat_hold
            && !run.hold(gate)
        {
            return 255;
        }
        if run.stopped() {
            return 255;
        }
    }
    drop(out);
    if site.chat_ends.is_some() {
        std::fs::write(format!("{}-Frag0", part.display()), "<html>Before you continue</html>").unwrap();
        return 0;
    }
    if let Err(e) = std::fs::rename(&part, &file) {
        run.err(&format!("ERROR: Unable to rename file: {e}\n"));
        return 1;
    }
    0
}
