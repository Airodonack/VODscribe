//! Chat replays: what viewers wrote during a stream, at each message's time in
//! the VOD. Kick's and Twitch's come from the sites' own web APIs (yt-dlp no
//! longer fetches Twitch's, and doesn't know Kick's), YouTube's from yt-dlp.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::fetch::VodInfo;
use crate::kick;
use crate::tools::YtDlp;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ChatMessage {
    /// Seconds into the VOD.
    pub time: f64,
    pub author: String,
    /// The author's name color, as `#rrggbb`, if the site gives one.
    pub color: Option<String>,
    pub parts: Vec<ChatPart>,
    #[serde(default)]
    pub kind: Kind,
    /// For a Twitch sub, its tier (Prime counts as 1); for a gift, how many
    /// subs; for a tip, how many bits or KICKs. A Super Chat's amount is in its
    /// text instead, in whatever currency it was.
    #[serde(default)]
    pub amount: Option<f64>,
    /// When the event happened, if not when the message was sent: a Kick resub
    /// celebration can be shared long after the sub (see `resubs_announced`).
    #[serde(default)]
    pub event_time: Option<f64>,
    /// When it was sent, in Unix seconds, where the site says: Twitch's
    /// `createdAt`, Kick's `created_at`, YouTube's `timestampUsec`. Only
    /// while a fetch runs, not saved with the message: what it's for is the
    /// VOD's start (`vod_start`).
    #[serde(skip)]
    pub at: Option<f64>,
}

/// The fewest messages with a time of their own that `vod_start` goes by.
pub const START_MESSAGES: usize = 20;

/// When a VOD started, in Unix seconds, from its messages' `start`s: their
/// median, so a few odd ones (a site's clock, a message held back) don't move
/// it. None with fewer than `START_MESSAGES` of them.
pub fn vod_start(starts: &[f64]) -> Option<f64> {
    if starts.len() < START_MESSAGES {
        return None;
    }
    let mut sorted = starts.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() / 2;
    Some(if sorted.len() % 2 == 1 { sorted[mid] } else { (sorted[mid - 1] + sorted[mid]) / 2.0 })
}

/// What a chat message is: someone writing, or an event the site posts in
/// chat. Recognized from how each site words them (see `twitch_event`,
/// `kick_event` and `parse_youtube_line`).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Message,
    /// A subscription or YouTube membership, new or renewed.
    Sub,
    /// Subs or memberships given to others.
    Gift,
    /// Bits (Twitch), KICKs (Kick), a Super Chat or Super Sticker (YouTube).
    Tip,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Message => "message",
            Kind::Sub => "sub",
            Kind::Gift => "gift",
            Kind::Tip => "tip",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "sub" => Kind::Sub,
            "gift" => Kind::Gift,
            "tip" => Kind::Tip,
            _ => Kind::Message,
        }
    }
}

/// A run of a message: text, or an emote shown as an image.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ChatPart {
    Text {
        text: String,
    },
    /// `url` is the image on the emote provider's CDN (see `emotes`); `name`
    /// is what it reads as, which search matches.
    Emote {
        name: String,
        url: String,
    },
}

impl ChatMessage {
    /// When the VOD started, by this message: when it was sent less how far
    /// into the VOD it is.
    pub fn start(&self) -> Option<f64> {
        Some(self.at? - self.time).filter(|s| s.is_finite())
    }

    /// The message as plain text, emotes by name, for the search index.
    pub fn text(&self) -> String {
        let mut out = String::new();
        let mut after_emote = false;
        for part in &self.parts {
            let (s, emote) = match part {
                ChatPart::Text { text } => (text.as_str(), false),
                ChatPart::Emote { name, .. } => (name.as_str(), true),
            };
            // Emotes are words of their own, even when sent back to back.
            let joined = out.is_empty() || out.ends_with(char::is_whitespace) || s.starts_with(char::is_whitespace);
            if (emote || after_emote) && !joined {
                out.push(' ');
            }
            out.push_str(s);
            after_emote = emote;
        }
        out.trim().to_string()
    }
}

/// Where a VOD's chat goes as it's fetched, a batch at a time, so it can be
/// shown while the rest arrives, and where the fetch has got to, so one that's
/// interrupted (quitting, a network error) carries on from there.
pub trait ChatStore {
    /// Where an interrupted fetch got to, if one did: each slice's position,
    /// as `save` was last given them (see `in_slices`).
    fn resume(&mut self) -> Result<Option<Vec<f64>>>;
    /// Forgets every saved message and position, to start over.
    fn clear(&mut self) -> Result<()>;
    /// Forgets the saved messages from `from` up to `to` (seconds into the VOD).
    fn drop_range(&mut self, from: f64, to: f64) -> Result<()>;
    /// Saves `messages` and that the fetch's slices have reached `positions`, together.
    fn save(&mut self, messages: &[ChatMessage], positions: &[f64]) -> Result<()>;
    /// The saved messages of `kind`, as (id, message), in time order.
    fn of_kind(&mut self, kind: Kind) -> Result<Vec<(i64, ChatMessage)>>;
    /// Makes these saved messages plain messages.
    fn demote(&mut self, ids: &[i64]) -> Result<()>;
}

/// Fetches a VOD's chat into `store`, carrying on from where an interrupted
/// fetch got to. False when the site has no chat replay for it (a file on this
/// computer, another site, a clip the site doesn't say the place of, or a
/// YouTube video that wasn't a livestream).
/// Reports a 0..1 fraction while it pages through. A YouTube chat downloads
/// to `stem` (`Paths::temp_chat`) and an extension.
pub fn fetch(
    info: &VodInfo,
    yt_dlp: Option<&YtDlp>,
    stem: &Path,
    store: &mut dyn ChatStore,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(f64),
) -> Result<bool> {
    match info.platform.as_str() {
        "kick" => return fetch_kick(info, store, cancel, &mut on_progress),
        "twitch" => {
            if !fetch_twitch_from(info, store, cancel, &mut on_progress, &twitch_gql)? {
                return Ok(false);
            }
        }
        "youtube" => {
            let yt_dlp = yt_dlp.context(crate::fetch::NO_YT_DLP)?;
            if !fetch_youtube(info, yt_dlp, stem, store, cancel, &mut on_progress)? {
                return Ok(false);
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// A `ChatStore` in memory, for the developer CLI and tests.
#[derive(Default, Debug)]
pub struct MemoryChat {
    pub messages: Vec<ChatMessage>,
    pub positions: Option<Vec<f64>>,
}

impl ChatStore for MemoryChat {
    fn resume(&mut self) -> Result<Option<Vec<f64>>> {
        Ok(self.positions.clone())
    }

    fn clear(&mut self) -> Result<()> {
        self.messages.clear();
        self.positions = None;
        Ok(())
    }

    fn drop_range(&mut self, from: f64, to: f64) -> Result<()> {
        self.messages.retain(|m| m.time < from || m.time >= to);
        Ok(())
    }

    fn save(&mut self, messages: &[ChatMessage], positions: &[f64]) -> Result<()> {
        self.messages.extend_from_slice(messages);
        self.positions = Some(positions.to_vec());
        Ok(())
    }

    fn of_kind(&mut self, kind: Kind) -> Result<Vec<(i64, ChatMessage)>> {
        let mut found: Vec<_> = self
            .messages
            .iter()
            .enumerate()
            .filter(|(_, m)| m.kind == kind)
            .map(|(i, m)| (i as i64, m.clone()))
            .collect();
        found.sort_by(|a, b| a.1.time.total_cmp(&b.1.time));
        Ok(found)
    }

    fn demote(&mut self, ids: &[i64]) -> Result<()> {
        for &id in ids {
            self.messages[id as usize].kind = Kind::Message;
        }
        Ok(())
    }
}

/// Collects messages and saves them every so often, rather than page by page.
struct Batch {
    messages: Vec<ChatMessage>,
    since: std::time::Instant,
}

impl Batch {
    const SIZE: usize = 500;
    const EVERY: Duration = Duration::from_secs(1);

    fn new() -> Self {
        Batch { messages: Vec::new(), since: std::time::Instant::now() }
    }

    /// Saves what's collected if there's enough or it's been a while (or `now`),
    /// with `positions`, which must be where the fetch carries on after them.
    fn save(&mut self, store: &mut dyn ChatStore, positions: &[f64], now: bool) -> Result<()> {
        if now || self.messages.len() >= Self::SIZE || self.since.elapsed() >= Self::EVERY {
            store.save(&self.messages, positions)?;
            self.messages.clear();
            self.since = std::time::Instant::now();
        }
        Ok(())
    }
}

// Kick's and Twitch's chats come a page at a time, one request after another:
// a busy six-hour chat is thousands of pages. So a long VOD's chat is fetched
// in slices of its time at once, each paging through its own stretch.

/// At most this many slices at once, each this long at least.
const SLICES: usize = 4;
const MIN_SLICE: f64 = 600.0;

/// More than a VOD's length grows by (seconds) once its video is in (`Db::lengthen`).
const GROWN: f64 = 60.0;

/// How many slices a `duration`-second VOD's chat is fetched in.
fn slices_for(duration: f64) -> usize {
    ((duration / MIN_SLICE) as usize).clamp(1, SLICES)
}

/// A slice's position once it's done: past every other, in the direction it reads.
const DONE_FORWARD: f64 = f64::MAX;
const DONE_BACKWARD: f64 = f64::MIN;

/// What a slice's fetch hands over: messages, and where it has got to. Every
/// message it has fetched up to that position is in this or an earlier one.
struct Fetched {
    slice: usize,
    messages: Vec<ChatMessage>,
    position: f64,
    /// How much of its stretch is done, 0..1.
    progress: f64,
}

/// Runs `fetch_slice(slice, from, stop, send)` for each slice at once, each on
/// its own thread from its position in `positions`, and saves what they send to
/// `store` in batches with every slice's position, so a fetch interrupted
/// anywhere carries on from where each slice got to. A slice failing (or
/// `cancel`) stops the others; what arrived is saved either way.
fn in_slices(
    store: &mut dyn ChatStore,
    mut positions: Vec<f64>,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(f64),
    fetch_slice: impl Fn(usize, f64, &AtomicBool, &dyn Fn(Fetched)) -> Result<()> + Sync,
) -> Result<()> {
    let n = positions.len();
    let stop = AtomicBool::new(false);
    let (tx, rx) = std::sync::mpsc::channel::<Fetched>();
    // A slice done before (a fetch carried on) sends nothing more.
    let mut progress: Vec<f64> =
        positions.iter().map(|&p| if p == DONE_FORWARD || p == DONE_BACKWARD { 1.0 } else { 0.0 }).collect();
    let mut batch = Batch::new();
    let results = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..n)
            .map(|i| {
                let (tx, from, stop, fetch_slice) = (tx.clone(), positions[i], &stop, &fetch_slice);
                scope.spawn(move || {
                    let result = fetch_slice(i, from, stop, &|f| {
                        let _ = tx.send(f);
                    });
                    if result.is_err() {
                        stop.store(true, Ordering::Relaxed);
                    }
                    result
                })
            })
            .collect();
        drop(tx);
        let mut saved = Ok(());
        loop {
            match rx.recv_timeout(crate::tools::STOP_POLL) {
                Ok(f) => {
                    positions[f.slice] = f.position;
                    progress[f.slice] = f.progress;
                    batch.messages.extend(f.messages);
                    on_progress(progress.iter().sum::<f64>() / n as f64);
                    if saved.is_ok() {
                        saved = batch.save(store, &positions, false);
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
            if cancel.load(Ordering::Relaxed) || saved.is_err() {
                stop.store(true, Ordering::Relaxed);
            }
        }
        let mut results: Vec<Result<()>> = threads
            .into_iter()
            .map(|t| t.join().unwrap_or_else(|_| Err(anyhow::anyhow!("a chat fetch crashed"))))
            .collect();
        results.push(saved.and_then(|()| batch.save(store, &positions, true)));
        results
    });
    if cancel.load(Ordering::Relaxed) {
        return Err(crate::Canceled.into());
    }
    // The slice that failed, rather than the ones it stopped.
    let mut errors: Vec<_> = results.into_iter().filter_map(Result::err).collect();
    match errors.iter().position(|e| !crate::is_canceled(e)) {
        Some(i) => Err(errors.swap_remove(i)),
        None => errors.pop().map_or(Ok(()), Err),
    }
}

/// An error worth asking again for: the site out of sorts for a moment. Twitch
/// answers a page of a long VOD's chat with "service error" now and then, and
/// the next ask is fine.
#[derive(Debug)]
pub(crate) struct Transient(pub String);

impl std::fmt::Display for Transient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Transient {}

fn is_transient(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.is::<Transient>())
}

/// How long what failed for a moment (`Transient`), a page or what's asked
/// before them, waits before each ask again: five tries over about half a
/// minute, then the fetch stops (and keeps what it saved). None in tests,
/// which fail pages on purpose.
const PAGE_RETRIES: &[Duration] = if cfg!(test) {
    &[Duration::ZERO; 4]
} else {
    &[Duration::from_secs(2), Duration::from_secs(4), Duration::from_secs(8), Duration::from_secs(16)]
};

/// `ask`'s answer, asked again after each of `PAGE_RETRIES` while it fails for a moment.
fn retrying<T>(stop: &AtomicBool, mut ask: impl FnMut() -> Result<T>) -> Result<T> {
    let mut waits = PAGE_RETRIES.iter();
    loop {
        match ask() {
            Err(e) if is_transient(&e) => {
                let Some(&wait) = waits.next() else { return Err(e) };
                eprintln!("chat: {e:#}; asking again in {} s", wait.as_secs());
                let until = std::time::Instant::now() + wait;
                loop {
                    if stop.load(Ordering::Relaxed) {
                        return Err(crate::Canceled.into());
                    }
                    let left = until.saturating_duration_since(std::time::Instant::now());
                    if left.is_zero() {
                        break;
                    }
                    std::thread::sleep(left.min(crate::tools::STOP_POLL));
                }
            }
            answer => return answer,
        }
    }
}

/// Kick and Twitch API pages are a few tens of KB.
const PAGE_MAX_BYTES: u64 = 4 << 20;
/// How long to wait before asking again after the site says to slow down.
const RATE_LIMIT_WAIT: Duration = Duration::from_secs(5);
/// Until when every request waits, after one was told to slow down: slices
/// fetched at once back off together.
static SLOW_DOWN: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// GETs or POSTs JSON, waiting and retrying a few times when rate limited.
/// `cancel` ends it, whether it waits its turn or for the site.
pub(crate) fn api(
    url: &str,
    body: Option<&Value>,
    headers: &[(&'static str, &'static str)],
    cancel: &AtomicBool,
) -> Result<Value> {
    for attempt in 0.. {
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(crate::Canceled.into());
            }
            let until = *SLOW_DOWN.lock().unwrap();
            match until.map(|t| t.saturating_duration_since(std::time::Instant::now())) {
                Some(wait) if !wait.is_zero() => std::thread::sleep(wait.min(crate::tools::STOP_POLL)),
                _ => break,
            }
        }
        let (asked, json, headers) = (url.to_string(), body.map(Value::to_string), headers.to_vec());
        let answer =
            crate::net::unless_canceled(cancel, move || crate::net::ask(&asked, json, &headers, PAGE_MAX_BYTES));
        // The network or the site failing for a moment is asked again (`retrying`).
        let (status, text) = match answer {
            Err(e) if !crate::is_canceled(&e) => {
                return Err(Transient(format!("contact {}: {e:#}", host(url))).into());
            }
            answer => answer?,
        };
        if status == 429 && attempt < 5 {
            *SLOW_DOWN.lock().unwrap() = Some(std::time::Instant::now() + RATE_LIMIT_WAIT);
            continue;
        }
        if status == 429 || status >= 500 {
            return Err(Transient(format!("{} answered {status} when asked for the chat.", host(url))).into());
        }
        if status != 200 {
            bail!("{} answered {status} when asked for the chat.", host(url));
        }
        return serde_json::from_str(&text).map_err(|_| unreadable(host(url)));
    }
    unreachable!()
}

/// What `site` answered isn't a page of chat (a web page in its place, or one without its list of messages): worth
/// asking again, and never the chat's end, which is a page whose list is empty.
fn unreadable(site: &str) -> anyhow::Error {
    Transient(format!("{site} answered with something else when asked for the chat.")).into()
}

/// Who answers at `url`, as the user knows them: the site, not its server's name ("Twitch", for gql.twitch.tv).
fn host(url: &str) -> &str {
    match url.split("://").nth(1).and_then(|r| r.split('/').next()).unwrap_or(url) {
        host if host.ends_with(".twitch.tv") => "Twitch",
        host if host.ends_with(".kick.com") => "Kick",
        host => host,
    }
}

// Kick: the channel's chat history, read backward from the VOD's end in pages
// of 25. The history is the whole channel's, so the VOD's span is worked out
// from when it started (see `kick::chat_origin`) and its length, and a clip's
// the same way (`kick::clip_chat_origin`).

// Each slice pages back from its end, saved as it goes, a whole second at a
// time, with the end of the second it hasn't all of as its position: a page
// holds only messages older than its cursor, so carrying on from it repeats
// none.

/// A Kick history page: (Unix time, id, message with time 0, and for a
/// celebration, when its sub happened), and the cursor for the page before it.
type KickPage = (Vec<(f64, String, ChatMessage, Option<f64>)>, Option<i64>);

/// False when there's no chat replay: a clip Kick doesn't say the place of.
fn fetch_kick(
    info: &VodInfo,
    store: &mut dyn ChatStore,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(f64),
) -> Result<bool> {
    let is_clip = kick::is_clip(&info.platform_id);
    let origin = retrying(cancel, || {
        let id = info.platform_id.clone();
        crate::net::unless_canceled(cancel, move || {
            if is_clip { kick::clip_chat_origin(&id) } else { kick::chat_origin(&id).map(Some) }
        })
    })?;
    let Some(origin) = origin else { return Ok(false) };
    // A VOD 0.7.3 added while its stream still ran, or past its channel's 30
    // newest, has no length of its own (`fetch::look_up`).
    let duration = info.duration.filter(|d| *d > 0.0).or(origin.duration);
    let Some(duration) = duration else {
        anyhow::ensure!(is_clip, "Kick didn't say how long this VOD is.");
        return Ok(false);
    };
    let page = |cursor: i64, stop: &AtomicBool| {
        let url = format!("https://web.kick.com/api/v1/chat/{}/history?cursor={cursor}", origin.channel);
        parse_kick_page(&api(&url, None, &[], stop)?)
    };
    kick_into(store, origin.start, duration, slices_for(duration), page, cancel, on_progress)?;
    let announced = resubs_announced(&store.of_kind(Kind::Sub)?);
    store.demote(&announced)?;
    Ok(true)
}

/// Pages back through Kick's history into `store` in `slices` (see
/// `fetch_kick`); `page` gets the page before a cursor. Apart, so the live
/// measure of the slices (`chat_slices_live`) can choose how many.
fn kick_into(
    store: &mut dyn ChatStore,
    start: f64,
    duration: f64,
    slices: usize,
    page: impl Fn(i64, &AtomicBool) -> Result<KickPage> + Sync,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(f64),
) -> Result<()> {
    let end = start + duration;
    // Slice i covers [from, to) in Unix time, in whole seconds: Kick says only
    // the second a message was sent in, but pages by the moment. The last one
    // includes the end.
    let mut meet: Vec<f64> = (0..slices).map(|i| (start + duration * i as f64 / slices as f64).floor()).collect();
    meet.push(end);
    let positions = match store.resume()? {
        Some(mut p) if p.len() == slices => {
            // The VOD may be longer than when they began (`Db::lengthen`), so
            // that the slices met earlier than they do now: a slice that isn't
            // done goes on to `GROWN` below where it ended, and what the one
            // before it kept from there on comes again. So does what that one
            // kept of a second the slice began partway through, before 0.7.4.
            for i in (0..slices).rev() {
                p[i] = p[i].min(meet[i + 1] * 1e6);
                if p[i] != DONE_BACKWARD {
                    if i > 0 {
                        meet[i] -= GROWN;
                    }
                    store.drop_range(meet[i] - start, (p[i] / 1e6).floor() - start)?;
                }
            }
            p
        }
        _ => {
            store.clear()?;
            meet[1..].iter().map(|to| to * 1e6).collect()
        }
    };
    in_slices(store, positions, cancel, on_progress, |slice, from, stop, send| {
        if from == DONE_BACKWARD {
            return Ok(());
        }
        let (lo, hi) = (meet[slice], meet[slice + 1]);
        let last = slice + 1 == slices;
        let mut cursor = from as i64;
        let mut seen = HashSet::new();
        // The oldest second's messages, newest first and each with when it was
        // sent, held until the page before brings the rest of that second.
        let mut held: Vec<(f64, ChatMessage)> = Vec::new();
        loop {
            let (messages, next) = retrying(stop, || page(cursor, stop))?;
            for (at, id, msg, subbed_at) in messages {
                if at >= lo && (at < hi || last && at <= end) && seen.insert(id) {
                    held.push((at, ChatMessage { event_time: subbed_at.map(|t| t - start), ..msg }));
                }
            }
            // Stop at the slice's start, or when the history runs out or stops moving back. Where it has got to is its
            // cursor's to say: one message with an older time than those around it says nothing of the rest.
            match next {
                Some(next) if next < cursor && next as f64 / 1e6 >= lo => {
                    let oldest = (next as f64 / 1e6).floor();
                    let progress = ((hi - oldest) / (hi - lo)).clamp(0.0, 1.0);
                    let (now, later) = held.into_iter().partition(|(at, _)| at.floor() > oldest);
                    held = later;
                    let held_to = held.iter().fold(next as f64, |to, (at, _)| to.max((at.floor() + 1.0) * 1e6));
                    let position = held_to.min(hi * 1e6);
                    send(Fetched { slice, messages: in_their_seconds(now, start, end), position, progress });
                    cursor = next;
                }
                _ => {
                    let messages = in_their_seconds(held, start, end);
                    send(Fetched { slice, messages, position: DONE_BACKWARD, progress: 1.0 });
                    return Ok(());
                }
            }
        }
    })
}

/// Kick's messages, newest first and each with when it was sent, at their
/// times in a VOD from `start` to `end` (Unix seconds). Kick says only the
/// second, in the order they were sent: those of one second are put at even
/// steps through it (what of it is in the VOD), so that their times say the
/// order too.
fn in_their_seconds(mut sent: Vec<(f64, ChatMessage)>, start: f64, end: f64) -> Vec<ChatMessage> {
    for second in sent.chunk_by_mut(|(a, _), (b, _)| a == b) {
        let (from, to) = (second[0].0.max(start), (second[0].0.floor() + 1.0).min(end));
        let step = (to - from) / second.len() as f64;
        for (i, (_, msg)) in second.iter_mut().rev().enumerate() {
            let at = from + step * i as f64;
            (msg.time, msg.at) = (at - start, Some(at));
        }
    }
    sent.into_iter().map(|(_, msg)| msg).collect()
}

/// A history page (see `KickPage`).
fn parse_kick_page(page: &Value) -> Result<KickPage> {
    // No messages may be written as null, as many servers write an empty list.
    let messages = match page.pointer("/data/messages") {
        Some(Value::Array(messages)) => messages.as_slice(),
        Some(Value::Null) => &[],
        _ => return Err(unreadable("Kick")),
    };
    let mut out = Vec::new();
    for m in messages {
        let s = |p: &str| m.pointer(p).and_then(Value::as_str);
        let (Some(id), Some(at), Some(content)) = (s("/id"), s("/created_at").and_then(parse_time), s("/content"))
        else {
            continue;
        };
        let author = s("/sender/username").unwrap_or("?");
        let metadata = s("/metadata").and_then(|m| serde_json::from_str::<Value>(m).ok());
        let celebration = metadata.as_ref().and_then(|m| m.pointer("/celebration/type")?.as_str());
        let subbed_at = metadata.as_ref().and_then(|m| parse_time(m.pointer("/celebration/created_at")?.as_str()?));
        let (kind, amount) = kick_event(author, content, celebration);
        let msg = ChatMessage {
            time: 0.0,
            author: author.to_string(),
            color: s("/sender/identity/color").filter(|c| is_color(c)).map(str::to_string),
            parts: kick_parts(content),
            kind,
            amount,
            event_time: None,
            at: None,
        };
        out.push((at, id.to_string(), msg, subbed_at.filter(|_| kind == Kind::Sub)));
    }
    // Text today; a number would do. One that's neither isn't the history's end.
    let next = match page.pointer("/data/cursor") {
        None | Some(Value::Null) => None,
        Some(Value::String(none)) if none.is_empty() => None,
        Some(c) => {
            let cursor = c.as_str().and_then(|s| s.parse().ok()).or_else(|| c.as_i64());
            Some(cursor.ok_or_else(|| unreadable("Kick"))?)
        }
    };
    Ok((out, next))
}

/// What a Kick message is. Events come as KickBot's announcements, when the
/// channel has them on ("@name has subbed for 15 months!", "@name just gifted
/// 1,000 KICKs!"), and as a resubscriber's own message, marked as a celebration.
fn kick_event(author: &str, content: &str, celebration: Option<&str>) -> (Kind, Option<f64>) {
    if celebration == Some("subscription_renewed") {
        return (Kind::Sub, None);
    }
    if !author.eq_ignore_ascii_case("KickBot") {
        return (Kind::Message, None);
    }
    let after = |marker: &str| content.split_once(marker).map(|(_, rest)| leading_number(rest));
    if let Some(Some(n)) = after(" just gifted ").filter(|_| content.contains(" KICKs")) {
        return (Kind::Tip, Some(n));
    }
    if let Some(n) = after(" gifted ").filter(|_| content.contains(" sub")) {
        return (Kind::Gift, n.or(Some(1.0)));
    }
    if content.contains(" has subbed") || content.contains(" just subscribed") || content.contains(" has subscribed") {
        return (Kind::Sub, None);
    }
    (Kind::Message, None)
}

/// The number at the start of `text`, allowing thousands separators ("1,000").
fn leading_number(text: &str) -> Option<f64> {
    let digits: String = text.chars().take_while(|c| c.is_ascii_digit() || *c == ',').filter(|c| *c != ',').collect();
    digits.parse().ok()
}

/// A resub can show twice on Kick: KickBot's announcement when it happens, and
/// the subscriber's celebration message, which they may send much later (its
/// `event_time` is when the sub happened). Of `subs`, the celebrations KickBot
/// announced, which should stay in chat as plain messages.
pub fn resubs_announced(subs: &[(i64, ChatMessage)]) -> Vec<i64> {
    let announced: Vec<(String, f64)> = subs
        .iter()
        .filter(|(_, m)| m.author.eq_ignore_ascii_case("KickBot"))
        .map(|(_, m)| (m.text().to_lowercase(), m.time))
        .collect();
    subs.iter()
        .filter_map(|(id, m)| {
            let subbed_at = m.event_time?;
            let who = format!("@{} ", m.author.to_lowercase());
            announced.iter().any(|(text, at)| (at - subbed_at).abs() < 120.0 && text.contains(&who)).then_some(*id)
        })
        .collect()
}

/// Splits Kick's `[emote:<id>:<name>]` codes out of a message. What only
/// begins like one is text, and what comes after it is looked through still.
fn kick_parts(content: &str) -> Vec<ChatPart> {
    const OPEN: &str = "[emote:";
    let mut parts = Vec::new();
    let mut rest = content;
    while let Some(at) = rest.find(OPEN) {
        let code = &rest[at + OPEN.len()..];
        let emote = code.find(['[', ']']).filter(|&close| code[close..].starts_with(']')).and_then(|close| {
            let (id, name) = code[..close].split_once(':')?;
            (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).then_some((id, name, close))
        });
        let Some((id, name, close)) = emote else {
            push_text(&mut parts, &rest[..at + OPEN.len()]);
            rest = code;
            continue;
        };
        push_text(&mut parts, &rest[..at]);
        parts.push(ChatPart::Emote {
            name: name.to_string(),
            url: format!("https://files.kick.com/emotes/{id}/fullsize"),
        });
        rest = &code[close + 1..];
    }
    push_text(&mut parts, rest);
    parts
}

/// `text` without its Unicode tag characters, which chatters add invisibly to
/// get around duplicate-message filters, but for those of a flag: England's,
/// Scotland's and Wales's are a black flag, tags that say whose, and a tag
/// that ends them.
fn without_tags(text: &str) -> String {
    const BLACK_FLAG: char = '\u{1F3F4}';
    const END_OF_TAGS: char = '\u{E007F}';
    let tag = |c: &char| ('\u{E0000}'..='\u{E007F}').contains(c);
    let mut kept = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if tag(&c) {
            continue;
        }
        kept.push(c);
        if c == BLACK_FLAG {
            let tags: String = std::iter::from_fn(|| chars.next_if(tag)).collect();
            if let Some((whose, _)) = tags.split_once(END_OF_TAGS).filter(|(whose, _)| !whose.is_empty()) {
                kept.push_str(whose);
                kept.push(END_OF_TAGS);
            }
        }
    }
    kept
}

/// Appends text to a message (`without_tags`).
fn push_text(parts: &mut Vec<ChatPart>, text: &str) {
    let text = without_tags(text);
    if text.is_empty() {
        return;
    }
    match parts.last_mut() {
        Some(ChatPart::Text { text: last }) => last.push_str(&text),
        _ => parts.push(ChatPart::Text { text }),
    }
}

// Twitch: the GraphQL API its website uses, with the website's public client
// id. Paging with the cursors it returns fails an integrity check that only a
// browser passes, so this asks for the comments from each next second instead.

pub(crate) const TWITCH_GQL: &str = "https://gql.twitch.tv/gql";
pub(crate) const TWITCH_CLIENT_ID: &str = "kimne78kx3ncx6brgo4mv6wki5h1ko";
const TWITCH_QUERY: &str = "query($id: ID!, $offset: Int) { video(id: $id) { comments(contentOffsetSeconds: $offset) {
    edges { node { id contentOffsetSeconds createdAt commenter { displayName }
        message { userColor fragments { text emote { emoteID } } } } }
    pageInfo { hasNextPage } } } }";

// Each slice pages forward from its start, saved as it goes with the next
// offset as its position. The next page starts at that second again, so
// carrying on drops what was saved from it first.

/// A Twitch comments page: (id, message), and whether there are more.
type TwitchPage = (Vec<(String, ChatMessage)>, bool);

/// Asks Twitch's GraphQL API, as its website does.
fn twitch_gql(body: &Value, stop: &AtomicBool) -> Result<Value> {
    api(TWITCH_GQL, Some(body), &[("Client-ID", TWITCH_CLIENT_ID)], stop)
}

/// What answers a Twitch GraphQL request (`body`): Twitch itself, or in the
/// app's end-to-end tests a chat from a file.
pub type TwitchAsk<'a> = dyn Fn(&Value, &AtomicBool) -> Result<Value> + Sync + 'a;

/// Fetches a Twitch VOD's chat into `store` as `fetch` does, with `ask`
/// answering its requests (but a clip's own, which go to Twitch). False when
/// there's no chat replay: a clip whose broadcast Twitch no longer has.
pub fn fetch_twitch_from(
    info: &VodInfo,
    store: &mut dyn ChatStore,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(f64),
    ask: &TwitchAsk,
) -> Result<bool> {
    // A clip's chat is its broadcast's over the clip's stretch, at the clip's times.
    let (id, span) = if crate::twitch::is_clip(&info.platform_id) {
        let clip = retrying(cancel, || {
            let slug = info.platform_id.clone();
            crate::net::unless_canceled(cancel, move || crate::twitch::clip(&slug))
        })?;
        let Some((video, offset)) = clip.source else { return Ok(false) };
        let duration = clip.duration.or(info.duration.filter(|d| *d > 0.0));
        let duration = duration.context("Twitch didn't say how long this clip is.")?;
        (video, Span { start: offset, duration: Some(duration), end: Some(offset + duration) })
    } else {
        let duration = info.duration.filter(|d| *d > 0.0);
        (info.platform_id.trim_start_matches('v').to_string(), Span { start: 0.0, duration, end: None })
    };
    let cheermotes = Cheermotes::for_video(&id, cancel, ask);
    let page = |offset: i64, stop: &AtomicBool| {
        let body = json!({ "query": TWITCH_QUERY, "variables": { "id": id, "offset": offset } });
        parse_twitch_page(&ask(&body, stop)?, &cheermotes)
    };
    let slices = span.duration.map_or(1, slices_for);
    twitch_into(store, span, slices, page, cancel, on_progress)?;
    count_gift_bombs_once(store)?;
    Ok(true)
}

/// The stretch of a broadcast to fetch the chat of: from `start` (seconds into
/// it, which becomes 0 in what's saved), `duration` long if known, up to `end`
/// (or on past the end, for a whole VOD).
#[derive(Clone, Copy)]
struct Span {
    start: f64,
    duration: Option<f64>,
    end: Option<f64>,
}

/// Makes the lines of each saved gift bomb plain messages (see `GiftBombs`).
/// After the fetch, as a bomb's lines can fall in the slice after its own.
fn count_gift_bombs_once(store: &mut dyn ChatStore) -> Result<()> {
    let mut bombs = GiftBombs::default();
    let lines: Vec<i64> = store
        .of_kind(Kind::Gift)?
        .into_iter()
        .filter_map(|(id, mut msg)| {
            bombs.count_once(&mut msg);
            (msg.kind != Kind::Gift).then_some(id)
        })
        .collect();
    store.demote(&lines)
}

/// Pages through Twitch's comments into `store` in `slices` (see
/// `fetch_twitch_from`); `page` gets the page from an offset. Apart, so the
/// live measure of the slices (`chat_slices_live`) can choose how many.
fn twitch_into(
    store: &mut dyn ChatStore,
    span: Span,
    slices: usize,
    page: impl Fn(i64, &AtomicBool) -> Result<TwitchPage> + Sync,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(f64),
) -> Result<()> {
    // Slice i covers [from, to) in whole seconds of the broadcast; the last
    // one runs on to the span's end, or past the VOD's.
    let Span { start, duration, end } = span;
    let bounds = |i: usize| {
        let at = |i: usize| start + duration.map_or(0.0, |d| (d * i as f64 / slices as f64).floor());
        (at(i), if i + 1 == slices { end.unwrap_or(f64::INFINITY) } else { at(i + 1) })
    };
    let positions = match store.resume()? {
        Some(mut p) if p.len() == slices => {
            // The VOD may be longer than when they began (`Db::lengthen`), and
            // the slices meet later: one that isn't done goes on to where it
            // ends now, and the next starts there.
            let mut to = start;
            for (i, from) in p.iter_mut().enumerate() {
                *from = from.max(to);
                if *from != DONE_FORWARD {
                    to = bounds(i).1;
                    store.drop_range(*from - start, to - start)?;
                }
            }
            p
        }
        _ => {
            store.clear()?;
            (0..slices).map(|i| bounds(i).0).collect()
        }
    };
    in_slices(store, positions, cancel, on_progress, |slice, from, stop, send| {
        if from == DONE_FORWARD {
            return Ok(());
        }
        let (lo, hi) = bounds(slice);
        // Twitch answers "service error" for the comments from more than a
        // second past a VOD's end, and a page can say there's more there: the
        // chat runs on a little past the end. So a slice stops at the VOD's
        // end, whatever the page says.
        let vod_end = duration.map_or(f64::INFINITY, |d| start + d);
        let mut offset = from as i64;
        let mut seen = HashSet::new();
        // The newest second's messages, held until the page after brings the rest of that second.
        let mut held: Vec<ChatMessage> = Vec::new();
        loop {
            let (messages, more) = retrying(stop, || page(offset, stop))?;
            let empty = messages.is_empty();
            let last = messages.last().map_or(offset, |(_, m)| m.time as i64);
            // A page that ends in the second it started from may not have held all
            // of that second's messages; that's rare, and moving on keeps this finite.
            let next = if last > offset { last } else { offset + 1 };
            for (id, msg) in messages {
                if msg.time >= from && msg.time < hi && seen.insert(id) {
                    held.push(ChatMessage { time: msg.time - start, ..msg });
                }
            }
            let progress = duration.map_or(0.0, |d| ((last as f64 - lo) / (hi.min(start + d) - lo)).clamp(0.0, 1.0));
            // A page with nothing on it has nothing after it either.
            if !more || empty || next as f64 >= hi || next as f64 > vod_end {
                send(Fetched { slice, messages: held, position: DONE_FORWARD, progress: 1.0 });
                return Ok(());
            }
            // Saved now only if before the next page's second, which that page brings again.
            let (now, later) = held.into_iter().partition(|m| ((m.time + start) as i64) < next);
            held = later;
            send(Fetched { slice, messages: now, position: next as f64, progress });
            offset = next;
        }
    })
}

fn parse_twitch_page(page: &Value, cheermotes: &Cheermotes) -> Result<(Vec<(String, ChatMessage)>, bool)> {
    // "service error", now and then, on one page of a long VOD's chat.
    if let Some(err) = page.pointer("/errors/0/message").and_then(Value::as_str) {
        return Err(Transient(format!("Twitch wouldn't give the chat: {err}")).into());
    }
    let video = page.pointer("/data/video").ok_or_else(|| unreadable("Twitch"))?;
    if video.is_null() {
        bail!("Twitch says this VOD doesn't exist. It may have been deleted.");
    }
    let edges = video.pointer("/comments/edges").and_then(Value::as_array).ok_or_else(|| unreadable("Twitch"))?;
    let more = video.pointer("/comments/pageInfo/hasNextPage").and_then(Value::as_bool);
    let more = more.ok_or_else(|| unreadable("Twitch"))?;
    let mut out = Vec::new();
    for edge in edges {
        let n = &edge["node"];
        let (Some(id), Some(time)) = (n["id"].as_str(), n["contentOffsetSeconds"].as_f64()) else { continue };
        let mut parts = Vec::new();
        for f in n.pointer("/message/fragments").and_then(Value::as_array).into_iter().flatten() {
            let text = f["text"].as_str().unwrap_or_default();
            match f.pointer("/emote/emoteID").and_then(Value::as_str).filter(|id| is_emote_id(id)) {
                Some(emote) => parts.push(ChatPart::Emote {
                    name: text.to_string(),
                    url: format!("https://static-cdn.jtvnw.net/emoticons/v2/{emote}/default/dark/1.0"),
                }),
                None => push_text(&mut parts, text),
            }
        }
        let mut msg = ChatMessage {
            time,
            author: n.pointer("/commenter/displayName").and_then(Value::as_str).unwrap_or("?").to_string(),
            color: n.pointer("/message/userColor").and_then(Value::as_str).filter(|c| is_color(c)).map(str::to_string),
            parts,
            kind: Kind::Message,
            amount: None,
            event_time: None,
            at: n["createdAt"].as_str().and_then(parse_time),
        };
        (msg.kind, msg.amount) = twitch_event(&msg, cheermotes);
        out.push((id.to_string(), msg));
    }
    Ok((out, more))
}

/// Twitch's cheermotes as of October 2026, and retired ones old VODs have:
/// a cheer is one of these and a number of bits ("Cheer100"). Many emotes
/// also end in digits (Squid1, MercyWing1), so only these count. A fetch adds
/// Twitch's current list (`Cheermotes::for_video`); a channel's custom
/// cheermotes keep the "Cheer" name, with the channel's own images.
const CHEERMOTES: &[&str] = &[
    "cheer",
    "pridecheer",
    "doodlecheer",
    "biblethump",
    "cheerwhal",
    "corgo",
    "scoops",
    "uni",
    "showlove",
    "party",
    "seemsgood",
    "pride",
    "kappa",
    "frankerz",
    "heyguys",
    "dansgame",
    "elegiggle",
    "trihard",
    "kreygasm",
    "4head",
    "swiftrage",
    "notlikethis",
    "failfish",
    "vohiyo",
    "pjsalt",
    "mrdestructoid",
    "bday",
    "ripcheer",
    "shamrock",
    "bitboss",
    "streamlabs",
    "muxy",
    "holidaycheer",
    "goal",
    "anon",
    "charity",
];

/// The most bits one cheermote cheers. More after a cheermote's name is a
/// word someone wrote.
const MOST_BITS: f64 = 100_000.0;

/// The cheermote names (lowercase) that make a word bits.
pub(crate) struct Cheermotes(std::collections::HashSet<String>);

impl Cheermotes {
    pub(crate) fn builtin() -> Self {
        Cheermotes(CHEERMOTES.iter().map(|c| c.to_string()).collect())
    }

    /// The built-in names, and the ones Twitch lists now: everyone's, and
    /// those of video `id`'s channel (a charity drive's, say). Twitch adds new
    /// ones from time to time; without an answer, the built-in ones do.
    fn for_video(id: &str, cancel: &AtomicBool, ask: &TwitchAsk) -> Self {
        let mut names = Self::builtin();
        let query = "query($id: ID!) { cheerConfig { groups { nodes { prefix } } }
            video(id: $id) { owner { cheer { cheerGroups { nodes { prefix } } } } } }";
        let body = json!({ "query": query, "variables": { "id": id } });
        match ask(&body, cancel) {
            Ok(json) => names.0.extend(cheer_prefixes(&json)),
            Err(e) => eprintln!("Twitch's cheermotes: {e:#}; using the built-in list"),
        }
        names
    }

    fn has(&self, name: &str) -> bool {
        self.0.contains(&name.to_lowercase())
    }
}

/// Every cheermote prefix in a `cheerConfig`/`cheerGroups` answer, lowercase.
fn cheer_prefixes(json: &Value) -> Vec<String> {
    let groups = [json.pointer("/data/cheerConfig/groups"), json.pointer("/data/video/owner/cheer/cheerGroups")];
    groups
        .into_iter()
        .flatten()
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(|g| g.get("nodes")?.as_array())
        .flatten()
        .filter_map(|n| n.get("prefix")?.as_str())
        .filter(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric()))
        .map(str::to_lowercase)
        .collect()
}

/// What Twitch comment `msg` is. Subs and gifts are posted in the
/// subscriber's name and start with it ("name subscribed at Tier 1. …", "name
/// is gifting 5 Tier 1 Subs to …"); cheers are cheermotes in the text, which
/// Twitch doesn't give as emotes: one it does ("goal1") is a channel's own.
fn twitch_event(msg: &ChatMessage, cheermotes: &Cheermotes) -> (Kind, Option<f64>) {
    let text = msg.text();
    if let Some((first, rest)) = text.split_once(' ')
        && first.eq_ignore_ascii_case(&msg.author)
    {
        if let Some(tier) = rest.strip_prefix("subscribed at Tier ") {
            return (Kind::Sub, leading_number(tier).or(Some(1.0)));
        }
        if rest.starts_with("subscribed with Prime") {
            return (Kind::Sub, Some(1.0));
        }
        if let Some(gifting) = rest.strip_prefix("is gifting ") {
            return (Kind::Gift, leading_number(gifting).or(Some(1.0)));
        }
        if rest.starts_with("gifted a Tier ") {
            return (Kind::Gift, Some(1.0));
        }
    }
    let written = msg.parts.iter().filter_map(|part| match part {
        ChatPart::Text { text } => Some(text.as_str()),
        ChatPart::Emote { .. } => None,
    });
    let bits: f64 = written
        .flat_map(str::split_whitespace)
        .filter_map(|word| {
            // (A name can have a digit too: "4Head100".)
            let name = word.trim_end_matches(|c: char| c.is_ascii_digit());
            cheermotes.has(name).then(|| word[name.len()..].parse::<f64>().ok()).flatten()
        })
        .filter(|&bits| bits <= MOST_BITS)
        .sum();
    if bits > 0.0 { (Kind::Tip, Some(bits)) } else { (Kind::Message, None) }
}

/// A Twitch gift bomb ("X is gifting 5 Tier 1 Subs to …") can be followed by a
/// line for each sub ("X gifted a Tier 1 sub to Y!"). Those are the same
/// gift: they stay in chat as messages rather than counting again.
#[derive(Default)]
struct GiftBombs {
    /// Each gifter's subs still to be announced one by one, and when they gave them.
    left: std::collections::HashMap<String, (f64, f64)>,
}

impl GiftBombs {
    /// How long after a bomb its lines can still arrive.
    const WITHIN: f64 = 300.0;

    fn count_once(&mut self, msg: &mut ChatMessage) {
        if msg.kind != Kind::Gift {
            return;
        }
        let who = msg.author.to_lowercase();
        if msg.text().contains(" is gifting ") {
            // The last one's lines may still be to come, among this one's.
            let owed =
                self.left.get(&who).filter(|(_, at)| msg.time - at <= Self::WITHIN).map_or(0.0, |(left, _)| *left);
            self.left.insert(who, (owed + msg.amount.unwrap_or(1.0), msg.time));
        } else if let Some((left, at)) = self.left.get_mut(&who)
            && *left >= 1.0
            && msg.time - *at <= Self::WITHIN
        {
            *left -= 1.0;
            msg.kind = Kind::Message;
            msg.amount = None;
        }
    }
}

/// Twitch emote ids are letters, digits and `_`: `25`, `emotesv2_3a2f…`, and
/// `25_SG` for one modified (in sunglasses). Nothing else goes in a link.
fn is_emote_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

// YouTube: yt-dlp saves a past livestream's chat as a "live_chat" subtitle,
// one JSON action per line.

/// Has yt-dlp save the chat, reading it into `store` as yt-dlp writes it (a
/// long, busy stream's is hundreds of megabytes, and takes many minutes), and
/// reporting how far into the VOD it has got. False when the video has no
/// chat replay. There's nothing to carry on from, so a fetch starts over.
/// `cancel` stops yt-dlp and the reading.
fn fetch_youtube(
    info: &VodInfo,
    yt_dlp: &YtDlp,
    stem: &Path,
    store: &mut dyn ChatStore,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(f64),
) -> Result<bool> {
    if let Some(dir) = stem.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut file = stem.as_os_str().to_owned();
    file.push(".live_chat.json");
    let file = PathBuf::from(file);
    let part = file.with_extension("json.part");
    // yt-dlp's pieces too (`….json.part-Frag1`), which it leaves when it gives up.
    let remove = || {
        let (Some(dir), Some(name)) = (file.parent(), file.file_name()) else { return };
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().starts_with(&*name.to_string_lossy()) {
                let _ = fs::remove_file(entry.path());
            }
        }
    };
    remove();
    let mut cmd = yt_dlp.command();
    cmd.args(["--skip-download", "--write-subs", "--sub-langs", "live_chat", "--no-playlist", "--no-warnings", "-o"])
        .arg(stem)
        .arg("--")
        .arg(&info.url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    // yt-dlp's fragments too (`….json.part-Frag1`), never through a link there.
    crate::fresh::clear_links(stem)?;
    let mut child = crate::tools::spawn(&mut cmd).context("start yt-dlp")?;
    let _tracked = child.track();
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let stderr = crate::tools::send_lines(child.stderr.take().unwrap(), tx);
    let mut log = Vec::new();
    let mut tail = Tail::default();
    let mut batch = Batch::new();
    let duration = info.duration.filter(|d| *d > 0.0);
    // Until a line is read, the store keeps the last fetch's chat.
    let mut started = false;
    // Each line holds a moment's messages; the first one starts the chat afresh.
    let mut read = |tail: &mut Tail, last: bool| -> Result<()> {
        tail.read(&[&part, &file], last, |line| {
            if !std::mem::replace(&mut started, true) {
                store.clear()?;
            }
            parse_youtube_line(line, &mut batch.messages);
            if let (Some(d), Some(m)) = (duration, batch.messages.last()) {
                on_progress((m.time / d).clamp(0.0, 0.999));
            }
            batch.save(store, &[], false)
        })
    };
    let result = (|| -> Result<()> {
        loop {
            // Wake regularly so a stop takes effect even while yt-dlp is quiet.
            let ended = match rx.recv_timeout(crate::tools::STOP_POLL) {
                Ok(line) => {
                    log.push(line);
                    false
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => false,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => true,
            };
            // Also as yt-dlp ends: what it wrote isn't read after a stop.
            if cancel.load(Ordering::Relaxed) {
                child.kill_tree();
                return Err(crate::Canceled.into());
            }
            if ended {
                break;
            }
            // The store may end the fetch too (`LibraryChat`).
            if let Err(e) = read(&mut tail, false) {
                child.kill_tree();
                return Err(e);
            }
        }
        let _ = stderr.join();
        if !child.wait()?.success() {
            bail!("{}", crate::fetch::clean_error_of("chat", &log.join("\n")));
        }
        // yt-dlp says it's done though YouTube gave it another page than the
        // chat's (a consent page, say), or no more of it: only a whole chat
        // gets its own name.
        if part.exists() {
            bail!("YouTube didn't give the whole chat.");
        }
        read(&mut tail, true)
    })();
    remove();
    result?;
    // No file: the video has no chat replay (it wasn't a livestream).
    if !tail.opened() {
        return Ok(false);
    }
    // An empty chat replay: nothing read, but it's done.
    if !started {
        store.clear()?;
    }
    batch.save(store, &[], true)?;
    Ok(true)
}

/// Reads a file another program is still writing, a whole line at a time.
#[derive(Default)]
struct Tail {
    file: Option<fs::File>,
    /// The start of a line not finished yet.
    rest: Vec<u8>,
}

impl Tail {
    fn opened(&self) -> bool {
        self.file.is_some()
    }

    /// Hands each line written since the last call to `each`; with `last`, also
    /// the final one with no newline. Opens the first of `paths` that exists,
    /// and keeps reading that file after it's renamed (yt-dlp's `.part`).
    fn read(&mut self, paths: &[&Path], last: bool, mut each: impl FnMut(&str) -> Result<()>) -> Result<()> {
        use std::io::Read;
        if self.file.is_none() {
            self.file = paths.iter().find_map(|p| fs::File::open(p).ok());
        }
        let Some(file) = &mut self.file else { return Ok(()) };
        file.read_to_end(&mut self.rest)?;
        let mut start = 0;
        while let Some(n) = self.rest[start..].iter().position(|&b| b == b'\n') {
            each(&String::from_utf8_lossy(&self.rest[start..start + n]))?;
            start += n + 1;
        }
        self.rest.drain(..start);
        if last && !self.rest.is_empty() {
            each(&String::from_utf8_lossy(&std::mem::take(&mut self.rest)))?;
        }
        Ok(())
    }
}

/// Adds the chat messages in one line of yt-dlp's `live_chat.json` to `out`.
fn parse_youtube_line(line: &str, out: &mut Vec<ChatMessage>) {
    let Ok(v) = serde_json::from_str::<Value>(line) else { return };
    let Some(replay) = v.get("replayChatItemAction") else { return };
    let Some(ms) = replay["videoOffsetTimeMsec"].as_str().and_then(|s| s.parse::<f64>().ok()) else { return };
    for action in replay["actions"].as_array().into_iter().flatten() {
        let item = &action["addChatItemAction"]["item"];
        // Which kind of item, where its text is, and anything to say before that.
        let (kind, r, runs, lead) = if let Some(r) = item.get("liveChatTextMessageRenderer") {
            (Kind::Message, r, r.pointer("/message/runs"), None)
        } else if let Some(r) = item.get("liveChatPaidMessageRenderer") {
            (Kind::Tip, r, r.pointer("/message/runs"), simple_text(r, "/purchaseAmountText"))
        } else if let Some(r) = item.get("liveChatPaidStickerRenderer") {
            let amount = simple_text(r, "/purchaseAmountText").unwrap_or_default();
            (Kind::Tip, r, None, Some(format!("{amount} Super Sticker").trim().to_string()))
        } else if let Some(r) = item.get("liveChatMembershipItemRenderer") {
            // "Member for 6 months" for a milestone, "Welcome to …!" for a new
            // member, who has only that: under a milestone it's their level's name.
            (
                Kind::Sub,
                r,
                r.pointer("/message/runs"),
                runs_text(r, "/headerPrimaryText").or_else(|| runs_text(r, "/headerSubtext")),
            )
        } else if let Some(r) = item
            .pointer("/liveChatSponsorshipsGiftPurchaseAnnouncementRenderer/header/liveChatSponsorshipsHeaderRenderer")
        {
            (Kind::Gift, r, None, runs_text(r, "/primaryText"))
        } else {
            continue;
        };
        // Said in the waiting room, before the video: YouTube puts it at 0,
        // and only the time it shows with it says so ("-12:34"; a gift has
        // none). Left out, as what was said before a Twitch or Kick VOD is.
        if simple_text(r, "/timestampText").is_some_and(|shown| shown.starts_with('-')) {
            continue;
        }
        let mut parts = Vec::new();
        if let Some(lead) = lead.filter(|l| !l.is_empty()) {
            push_text(&mut parts, &lead);
            if runs.is_some() {
                push_text(&mut parts, " ");
            }
        }
        for run in runs.and_then(Value::as_array).into_iter().flatten() {
            if let Some(text) = run["text"].as_str() {
                push_text(&mut parts, text);
            } else if let Some(emoji) = run.get("emoji") {
                let text = |path: &str| emoji.pointer(path).and_then(Value::as_str).filter(|t| !t.is_empty());
                if emoji["isCustomEmoji"].as_bool() != Some(true) {
                    // A standard emoji is its own character.
                    push_text(&mut parts, text("/emojiId").unwrap_or_default());
                    continue;
                }
                // A channel's own has an id no one reads.
                let name = text("/shortcuts/0").or_else(|| text("/image/accessibility/accessibilityData/label"));
                let name = name.unwrap_or("emoji");
                match text("/image/thumbnails/0/url").filter(|url| url.starts_with("https://")) {
                    Some(url) => parts.push(ChatPart::Emote { name: name.to_string(), url: url.to_string() }),
                    None => push_text(&mut parts, name),
                }
            }
        }
        if parts.is_empty() {
            continue;
        }
        let mut msg = ChatMessage {
            time: ms / 1000.0,
            author: simple_text(r, "/authorName").unwrap_or_else(|| "?".into()),
            color: None,
            parts,
            kind,
            amount: None,
            event_time: None,
            at: r["timestampUsec"].as_str().and_then(|s| s.parse::<f64>().ok()).map(|us| us / 1e6),
        };
        // "Sent 5 … gift memberships": how many.
        if kind == Kind::Gift {
            msg.amount = msg.text().split_whitespace().find_map(leading_number).or(Some(1.0));
        }
        out.push(msg);
    }
}

/// YouTube's `{ "simpleText": … }` at `path` in `r`.
fn simple_text(r: &Value, path: &str) -> Option<String> {
    r.pointer(path)?.get("simpleText")?.as_str().map(str::to_string)
}

/// YouTube's `{ "runs": [{ "text": … }, …] }` (or a simpleText) at `path` in `r`, joined.
fn runs_text(r: &Value, path: &str) -> Option<String> {
    let v = r.pointer(path)?;
    if let Some(s) = v.get("simpleText").and_then(Value::as_str) {
        return Some(s.to_string());
    }
    let runs = v.get("runs")?.as_array()?;
    Some(runs.iter().filter_map(|r| r["text"].as_str()).collect())
}

fn is_color(c: &str) -> bool {
    c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// Unix seconds for an RFC 3339 time such as `2026-09-28T21:59:54Z`,
/// `2026-09-28T21:33:22+00:00` or `2026-09-28T20:15:37.046Z`; None for
/// anything else, a day or an hour there isn't among it. A leap second
/// (`23:59:60`) is the second after. The page's `readTime` (annotations.ts)
/// is the same rule.
pub(crate) fn parse_time(s: &str) -> Option<f64> {
    // Digits alone: `parse` takes a sign too.
    let number = |t: &str| t.bytes().all(|b| b.is_ascii_digit()).then(|| t.parse::<i64>().ok())?;
    let num = |r: std::ops::Range<usize>| number(s.get(r)?);
    let (year, month, day) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (hour, min, sec) = (num(11..13)?, num(14..16)?, num(17..19)?);
    let marks = [(4, b'-'), (7, b'-'), (10, b'T'), (13, b':'), (16, b':')];
    if marks.iter().any(|&(at, mark)| s.as_bytes()[at] != mark) {
        return None;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let last = match month {
        2 => 28 + i64::from(leap),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if !(1..=12).contains(&month) || !(1..=last).contains(&day) || hour > 23 || min > 59 || sec > 60 {
        return None;
    }
    let mut rest = s.get(19..)?;
    let mut frac = 0.0;
    if let Some(digits) = rest.strip_prefix('.') {
        let n = digits.bytes().take_while(u8::is_ascii_digit).count();
        if n == 0 {
            return None;
        }
        frac = format!("0.{}", &digits[..n]).parse().ok()?;
        rest = &digits[n..];
    }
    let offset = match rest {
        "Z" => 0,
        _ => {
            let sign = match rest.get(..1)? {
                "+" => 1,
                "-" => -1,
                _ => return None,
            };
            let (h, m) = rest.get(1..)?.split_once(':')?;
            if h.len() != 2 || m.len() != 2 {
                return None;
            }
            let (h, m) = (number(h)?, number(m)?);
            // Within a day.
            if h > 23 || m > 59 {
                return None;
            }
            sign * (h * 3600 + m * 60)
        }
    };
    // Days since 1970-01-01 (Howard Hinnant's days_from_civil).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some((days * 86400 + hour * 3600 + min * 60 + sec - offset) as f64 + frac)
}

#[cfg(test)]
mod tests;
