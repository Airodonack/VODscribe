//! The sites' own APIs as a test's network answers them (`Net`), for what a
//! test needs of a site beyond yt-dlp's details: what each says, in the
//! shape the site gives it, for one video of the test's own, so tests on
//! the same site's host don't meet.
//!
//! - Twitch's GraphQL API: a VOD's comments, paged as Twitch pages them, and
//!   its cheermotes (`TwitchChat`, `Net::twitch_comments`), and a clip
//!   (`Net::twitch_clip`), and what it muted of a VOD (`Net::twitch_muted`).
//! - Kick's API: a VOD's playback answer, the playlists it names, its
//!   channel's list of VODs, and that channel's chat history, paged back as
//!   Kick pages it (`KickVod`, `Net::kick_vod`); and a clip, with or without
//!   what places it in its stream (`KickClip`, `Net::kick_clip`).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};

use super::net::{Net, Reply, Request};

/// The GraphQL request `request` is, if it's about video `id`: its query.
fn about(request: &Request, id: &str) -> Option<String> {
    let body = request.json()?;
    (body.pointer("/variables/id").and_then(Value::as_str) == Some(id))
        .then(|| body["query"].as_str().unwrap_or_default().to_string())
}

/// A comment as Twitch's GraphQL API gives it: `at` seconds into the VOD,
/// by `author`, saying `text`, with no colour and no emotes. Set its
/// `createdAt`, `message.userColor` or `message.fragments` as Twitch would.
pub fn twitch_comment(at: f64, author: &str, text: &str) -> Value {
    json!({
        "contentOffsetSeconds": at,
        "commenter": { "displayName": author },
        "message": { "userColor": null, "fragments": [{ "text": text, "emote": null }] },
    })
}

/// How far into the VOD Twitch comment `comment` was said, in seconds.
fn said_at(comment: &Value) -> f64 {
    comment["contentOffsetSeconds"].as_f64().unwrap_or(0.0)
}

/// What Twitch answers for a comments page it won't give, as it did on
/// 2026-10-24 for the test VOD (67 s long) from 69 s on.
pub fn twitch_service_error() -> Value {
    json!({ "errors": [{ "message": "service error", "path": ["video", "comments"] }],
        "data": { "video": { "comments": null } },
        "extensions": { "durationMilliseconds": 41, "requestID": "01M5Q9JGMYCF91S411PH3FN0ES" } })
}

/// A VOD's chat as Twitch's GraphQL API serves it (`Net::twitch_comments`):
/// its comments (`twitch_comment`), a page from an offset holding the next
/// 100 from that second on and saying whether there are more; and its
/// answer to the ask for the cheermotes. Each comment is given an id, unless
/// it has one. A clone's pages are counted with its own (`pages_asked`), so
/// the one a test keeps counts those asked of the one served.
#[derive(Clone)]
pub struct TwitchChat {
    comments: Arc<Vec<Value>>,
    /// The answer to the cheermotes' ask; None: it fails (500).
    cheermotes: Option<Value>,
    /// Pages from more than a second past this are refused (`twitch_service_error`).
    length: Option<f64>,
    /// Every page says there are more, even past the last comment.
    says_more: bool,
    /// Whether the nth comments page asked (from 0) is refused instead.
    fails: Arc<dyn Fn(usize) -> bool + Send + Sync>,
    asked: Arc<AtomicUsize>,
}

impl TwitchChat {
    /// The chat of `comments`, in any order: served by when each was said,
    /// those of one moment as given. The channel has no cheermotes but the
    /// built-in ones.
    pub fn of(mut comments: Vec<Value>) -> Self {
        comments.sort_by(|a, b| said_at(a).total_cmp(&said_at(b)));
        TwitchChat {
            comments: Arc::new(comments),
            cheermotes: Some(json!({ "data": { "cheerConfig": { "groups": [] }, "video": null } })),
            length: None,
            says_more: false,
            fails: Arc::new(|_| false),
            asked: Arc::default(),
        }
    }

    /// Twitch answers the ask for the cheermotes with `answer`
    /// (`cheerConfig` and the channel's `cheerGroups`).
    pub fn listing(mut self, answer: Value) -> Self {
        self.cheermotes = Some(answer);
        self
    }

    /// Twitch fails the ask for the cheermotes (500).
    pub fn listing_none(mut self) -> Self {
        self.cheermotes = None;
        self
    }

    /// The VOD is `seconds` long: Twitch refuses the pages from more than a
    /// second past its end, as it does (`twitch_service_error`).
    pub fn ending_at(mut self, seconds: f64) -> Self {
        self.length = Some(seconds);
        self
    }

    /// Every page says there are more, even the empty ones past the last
    /// comment, as Twitch's sometimes do.
    pub fn always_saying_more(mut self) -> Self {
        self.says_more = true;
        self
    }

    /// The nth comments page asked for (from 0) is refused when `fails(n)`,
    /// as Twitch refuses one now and then (`twitch_service_error`).
    pub fn failing(mut self, fails: impl Fn(usize) -> bool + Send + Sync + 'static) -> Self {
        self.fails = Arc::new(fails);
        self
    }

    /// How many comments pages have been asked for so far, refused ones
    /// included.
    pub fn pages_asked(&self) -> usize {
        self.asked.load(Ordering::Relaxed)
    }

    /// The answer to `query` (a comments page from `offset`, or the
    /// cheermotes) for VOD `id`.
    fn answer(&self, id: &str, query: &str, offset: f64) -> Option<Reply> {
        if query.contains("cheerConfig") {
            return Some(self.cheermotes.as_ref().map_or_else(|| Reply::status(500), Reply::json));
        }
        if !query.contains("comments(") {
            return None;
        }
        let n = self.asked.fetch_add(1, Ordering::Relaxed);
        if (self.fails)(n) || self.length.is_some_and(|l| offset > l + 1.0) {
            return Some(Reply::json(&twitch_service_error()));
        }
        let from: Vec<Value> = self
            .comments
            .iter()
            .enumerate()
            .filter(|(_, c)| said_at(c).floor() >= offset)
            .map(|(i, c)| {
                let mut node = c.clone();
                if node.get("id").is_none() {
                    node["id"] = json!(format!("{id}-{i}"));
                }
                json!({ "node": node })
            })
            .collect();
        let more = self.says_more || from.len() > 100;
        let edges: Vec<Value> = from.into_iter().take(100).collect();
        Some(Reply::json(&json!({ "data": { "video": {
            "comments": { "edges": edges, "pageInfo": { "hasNextPage": more } },
        } } })))
    }
}

/// A Kick VOD as Kick's API serves it (`Net::kick_vod`): its playback answer,
/// naming its channel, its length and a master playlist of two qualities,
/// whose playlists say when it started; its channel's list of VODs, with it
/// alone, which names its picture; and its channel's chat history
/// (`kick_message`), paged back from a cursor 25 at a time, newest first.
/// Its pages are counted from the first each time it's served.
#[derive(Clone)]
pub struct KickVod {
    id: String,
    channel: u64,
    duration: f64,
    started: Option<f64>,
    live: bool,
    listed: bool,
    history: Arc<Vec<Value>>,
    /// Whether the nth history page asked (from 0) fails instead (500).
    fails: Arc<dyn Fn(usize) -> bool + Send + Sync>,
}

impl KickVod {
    /// VOD `id` (Kick's, a UUID), `duration` seconds long, on the channel
    /// numbered `channel` (its chat history's), with no chat; its
    /// playlists say no time, so its start is the time in its id.
    pub fn new(id: &str, channel: u64, duration: f64) -> Self {
        KickVod {
            id: id.into(),
            channel,
            duration,
            started: None,
            live: false,
            listed: true,
            history: Arc::default(),
            fails: Arc::new(|_| false),
        }
    }

    /// Its link, as its page is: on the channel `barky`.
    pub fn url(&self) -> String {
        format!("https://kick.com/barky/videos/{}", self.id)
    }

    /// Its master playlist's link, as its playback answer gives it.
    pub fn master(&self) -> String {
        format!("https://stream.kick.com/test/{}/master.m3u8", self.id)
    }

    /// The link of its playlist of `quality` (`1080p60`, `360p30`).
    pub fn playlist(&self, quality: &str) -> String {
        format!("https://stream.kick.com/test/{}/{quality}/playlist.m3u8", self.id)
    }

    /// Its picture's link, as its channel's list gives it.
    pub fn picture(&self) -> String {
        format!("https://web.kick.com/api/v1/videos/{}/thumbnails/60000.jpeg?cwt=test", self.id)
    }

    /// Its stream is still running: Kick says so, and gives no length yet.
    pub fn live(mut self) -> Self {
        self.live = true;
        self
    }

    /// Its channel has 30 newer VODs, all its list has, so it isn't there.
    pub fn unlisted(mut self) -> Self {
        self.listed = false;
        self
    }

    /// Its playlists' first segment was at `at` (Unix seconds), when it
    /// started.
    pub fn started(mut self, at: f64) -> Self {
        self.started = Some(at);
        self
    }

    /// Its channel's chat history is `messages` (`kick_message`), in any
    /// order; each is given an id, unless it has one.
    pub fn chat(mut self, messages: Vec<Value>) -> Self {
        self.history = Arc::new(messages);
        self
    }

    /// The nth history page asked for (from 0, since it was served) fails
    /// when `fails(n)` (500), as a site does for a moment.
    pub fn failing(mut self, fails: impl Fn(usize) -> bool + Send + Sync + 'static) -> Self {
        self.fails = Arc::new(fails);
        self
    }

    /// The history page before `cursor` (microseconds), the `n`th asked for.
    fn page(&self, n: usize, cursor: i64) -> Reply {
        if (self.fails)(n) {
            return Reply::status(500);
        }
        // The moment, which Kick pages by though it says only the second.
        let sent = |m: &mut Value| match m.as_object_mut().and_then(|m| m.remove(SENT)).and_then(|at| at.as_i64()) {
            Some(at) => at,
            None => (m["created_at"].as_str().and_then(crate::chat::parse_time).unwrap_or(0.0) * 1e6).round() as i64,
        };
        let mut older: Vec<(i64, Value)> = self
            .history
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let mut m = m.clone();
                if m.get("id").is_none() {
                    m["id"] = json!(format!("{}-{i}", self.channel));
                }
                (sent(&mut m), m)
            })
            .filter(|(at, _)| *at < cursor)
            .collect();
        older.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        older.truncate(25);
        let next = older.last().map(|(at, _)| at.to_string());
        let messages: Vec<Value> = older.into_iter().map(|(_, m)| m).collect();
        Reply::json(&json!({ "data": { "messages": messages, "cursor": next } }))
    }
}

/// A Kick clip as Kick's API serves it (`Net::kick_clip`): its answer, in the
/// shape yt-dlp reads, and the playlist of its video. What places it in its
/// stream is there only if a test says so (`dated`, `from_vod`), as it isn't
/// known what Kick says since December 2026. Its chat is in its channel's
/// history, which a `KickVod` of that channel serves.
#[derive(Clone)]
pub struct KickClip {
    id: String,
    playlist_at: Option<f64>,
    data: Value,
}

impl KickClip {
    /// Clip `id` (`clip_…`), `duration` seconds long, of the channel numbered
    /// `channel`, made at `made` (Unix seconds).
    pub fn new(id: &str, channel: u64, duration: f64, made: f64) -> Self {
        let mut clip = KickClip { id: id.into(), playlist_at: None, data: Value::Null };
        clip.data = json!({
            "id": id,
            "title": "A clip",
            "channel": { "id": channel, "username": "Barky", "slug": "barky" },
            "creator": { "id": 77, "username": "Ada", "slug": "ada" },
            "category": { "name": "Just Chatting" },
            "livestream_id": "129336888",
            "duration": duration,
            "created_at": crate::db::utc_time(made),
            "is_mature": false,
            "thumbnail_url": clip.picture(),
            "clip_url": clip.playlist(),
            "video_url": clip.playlist(),
        });
        clip
    }

    /// Its link, as its page is: on the channel `barky`.
    pub fn url(&self) -> String {
        format!("https://kick.com/barky/clips/{}", self.id)
    }

    /// Its playlist's link, as its answer gives it.
    pub fn playlist(&self) -> String {
        format!("https://clips.kick.com/test/{}/playlist.m3u8", self.id)
    }

    /// Its picture's link, as its answer gives it.
    pub fn picture(&self) -> String {
        format!("https://clips.kick.com/test/{}/thumbnail.webp", self.id)
    }

    /// Its playlist says its first segment was at `at` (Unix seconds).
    pub fn dated(mut self, at: f64) -> Self {
        self.playlist_at = Some(at);
        self
    }

    /// Its answer says it's of `vod`, from `at` seconds in, as Kick's did
    /// before December 2026.
    pub fn from_vod(self, vod: &KickVod, at: f64) -> Self {
        self.saying("vod", json!({ "id": vod.id })).saying("vod_starts_at", json!(at))
    }

    /// Its answer's `field` is `value`.
    pub fn saying(mut self, field: &str, value: Value) -> Self {
        self.data[field] = value;
        self
    }

    /// What its answer says of it.
    pub fn data(&self) -> Value {
        self.data.clone()
    }

    /// Its answer has no `field`.
    pub fn without(mut self, field: &str) -> Self {
        self.data.as_object_mut().unwrap().remove(field);
        self
    }
}

/// The line a playlist says its next segment was at `at` with (Unix seconds).
fn program_date(at: f64) -> String {
    let millis = ((at - at.floor()) * 1e3).round() as i64;
    let whole = crate::db::utc_time(at.floor()).replace('Z', &format!(".{millis:03}Z"));
    format!("#EXT-X-PROGRAM-DATE-TIME:{whole}\n")
}

/// A message as Kick's chat history gives it: sent at `at` (Unix seconds,
/// of which Kick says the whole ones) by `sender`, in Kick's green.
pub fn kick_message(at: f64, sender: &str, content: &str) -> Value {
    json!({ "content": content, "created_at": crate::db::utc_time(at.floor()), SENT: (at * 1e6).round() as i64,
        "sender": { "username": sender, "identity": { "color": "#53FC18" } } })
}

/// Where a `kick_message` keeps the moment it was sent, in microseconds, for
/// `KickVod` to page by; not in what it answers.
const SENT: &str = "sent";

impl Net {
    /// Twitch's GraphQL API has VOD `id`'s chat (its number, without
    /// yt-dlp's "v"): `said`, each `(seconds, who, text)` (`TwitchChat`).
    pub fn twitch_chat(&self, id: &str, said: &[(f64, &str, &str)]) -> &Self {
        let comments = said.iter().map(|(at, who, text)| twitch_comment(*at, who, text)).collect();
        self.twitch_comments(id, &TwitchChat::of(comments))
    }

    /// Twitch's GraphQL API serves `chat` as VOD `id`'s (its number,
    /// without yt-dlp's "v"). Kept, `chat` counts the pages asked for.
    pub fn twitch_comments(&self, id: &str, chat: &TwitchChat) -> &Self {
        let (id, chat) = (id.to_string(), chat.clone());
        self.replies(crate::chat::TWITCH_GQL, move |request| {
            let query = about(request, &id)?;
            let offset = request.json()?.pointer("/variables/offset").and_then(Value::as_f64).unwrap_or(0.0);
            chat.answer(&id, &query, offset)
        })
    }

    /// Twitch's GraphQL API knows clip `slug`: `duration` seconds long, cut
    /// from `from`, a VOD's number and where in it the clip starts, while
    /// Twitch keeps that VOD (None once it's gone).
    pub fn twitch_clip(&self, slug: &str, from: Option<(&str, f64)>, duration: f64) -> &Self {
        let slug = slug.to_string();
        let clip = json!({
            "durationSeconds": duration,
            "videoOffsetSeconds": from.map(|(_, at)| at),
            "video": from.map(|(video, _)| json!({ "id": video })),
            "broadcaster": { "id": "1000" },
        });
        self.replies(crate::chat::TWITCH_GQL, move |request| {
            let body = request.json()?;
            let query = body["query"].as_str()?;
            let ours = body.pointer("/variables/slug").and_then(Value::as_str) == Some(slug.as_str());
            (ours && query.contains("durationSeconds")).then(|| Reply::json(&json!({ "data": { "clip": clip } })))
        })
    }

    /// Twitch says it muted these of VOD `id`: where each starts and how
    /// long it is, in whole seconds, as its GraphQL API gives them.
    pub fn twitch_muted(&self, id: &str, stretches: &[(u32, u32)]) -> &Self {
        let nodes: Vec<Value> =
            stretches.iter().map(|(offset, duration)| json!({ "offset": offset, "duration": duration })).collect();
        let video = json!({ "id": id, "muteInfo": { "mutedSegmentConnection": { "nodes": nodes } } });
        let id = id.to_string();
        self.replies(crate::chat::TWITCH_GQL, move |request| {
            let ours = about(request, &id)?.contains("mutedSegmentConnection");
            ours.then(|| Reply::json(&json!({ "data": { "video": video } })))
        })
    }

    /// Kick's API serves `vod` (`KickVod`): its playback answer, its
    /// playlists, its channel's list, and its channel's chat history.
    pub fn kick_vod(&self, vod: &KickVod) -> &Self {
        let playback = json!({
            "playback_url": { "vod": vod.master() },
            "video_session": {
                "creator_id": vod.channel.to_string(),
                "video_title": "A stream",
                "video_series": "Barky",
                "video_duration": if vod.live { 0.0 } else { vod.duration },
                "video_stream_status": if vod.live { "live" } else { "vod" },
            },
        });
        self.serves(&format!("https://web.kick.com/api/v1/stream/{}/playback", vod.id), playback.to_string());
        let entry = json!({ "id": vod.id, "is_live": vod.live, "thumbnail": { "src": vod.picture(), "srcSet": "" } });
        let list = json!({ "data": if vod.listed { vec![entry] } else { Vec::new() } });
        self.serves(&format!("https://web.kick.com/api/v1/channels/{}/videos", vod.channel), list.to_string());
        let master = format!(
            "#EXTM3U\n#EXT-X-STREAM-INF:VIDEO=\"1080p60\",RESOLUTION=1920x1080,BANDWIDTH=8000000\n{}\n\
             #EXT-X-STREAM-INF:VIDEO=\"360p30\",RESOLUTION=640x360,BANDWIDTH=630000\n{}\n",
            vod.playlist("1080p60"),
            vod.playlist("360p30")
        );
        self.serves(&vod.master(), master);
        let date = vod.started.map_or(String::new(), program_date);
        for quality in ["1080p60", "360p30"] {
            self.serves(&vod.playlist(quality), format!("#EXTM3U\n{date}#EXTINF:10.000,\n0.ts\n"));
        }
        let (vod, asked) = (vod.clone(), AtomicUsize::new(0));
        let history = format!("https://web.kick.com/api/v1/chat/{}/history", vod.channel);
        self.replies(&history, move |request| {
            let cursor = request.url.split_once("cursor=")?.1.split('&').next()?.parse().ok()?;
            Some(vod.page(asked.fetch_add(1, Ordering::Relaxed), cursor))
        })
    }

    /// Kick's API serves `clip` (`KickClip`): its answer and its playlist.
    pub fn kick_clip(&self, clip: &KickClip) -> &Self {
        let answer = json!({ "message": "success", "data": clip.data });
        self.serves(&format!("https://web.kick.com/api/v1/clips/{}", clip.id), answer.to_string());
        let date = clip.playlist_at.map_or(String::new(), program_date);
        self.serves(&clip.playlist(), format!("#EXTM3U\n{date}#EXTINF:10.000,\n0.ts\n"))
    }
}
