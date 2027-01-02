//! Kick VODs and clips, asked of Kick's own API. In mid-2026 Kick moved VODs
//! to new ids and a new API, and only yt-dlp's later releases read them. They
//! know a VOD's title, channel and length only from the list of its channel's
//! 30 newest, and never its picture: an add asks for what's lacking
//! (`fetch::look_up`). Where yt-dlp can't read the link, this resolves the
//! metadata and an HLS manifest instead, which yt-dlp downloads as a plain HLS
//! stream (`fetch::probe`). VODs are played (`variants`), and their chat is
//! found (`chat_origin`), through it too.
//!
//! A clip is a stretch of a stream, kept as a video of its own, with an id of
//! its own (`clip_01J8…`). Kick moved those too, in December 2026, so yt-dlp
//! isn't asked about them at all (`clip`). Its chat is its channel's over that
//! stretch, if what Kick says places it (`clip_chat_origin`).

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::chat::Transient;
use crate::fetch::VodInfo;

/// Returns (channel slug, video id) for a `kick.com/<channel>/videos/<id>` URL.
pub fn parse_vod_url(url: &str) -> Option<(String, String)> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    let path = rest.strip_prefix("kick.com/")?;
    let path = path.split(['?', '#']).next()?;
    let mut parts = path.split('/').filter(|p| !p.is_empty());
    let (slug, videos, id) = (parts.next()?, parts.next()?, parts.next()?);
    (videos == "videos" && is_vod_id(id) && parts.next().is_none()).then(|| (slug.to_string(), id.to_lowercase()))
}

/// Whether `id` has the shape of a VOD's, a UUID. It goes into the paths of what Kick is asked.
fn is_vod_id(id: &str) -> bool {
    id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// Whether `platform_id` (a Kick item's id in the library) is a clip's rather
/// than a VOD's. The page's `isKickClip` (platform.ts) is the same rule.
pub fn is_clip(platform_id: &str) -> bool {
    platform_id.starts_with("clip_")
}

/// Returns (channel slug, clip id) for a clip's link: its own page
/// (`kick.com/<channel>/clips/<id>`), or its channel's with the clip open
/// over it (`kick.com/<channel>?clip=<id>`).
pub fn parse_clip_url(url: &str) -> Option<(String, String)> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = rest.strip_prefix("www.").unwrap_or(rest).split('#').next()?;
    let (page, query) = rest.split_once('?').unwrap_or((rest, ""));
    let mut parts = page.strip_prefix("kick.com/")?.split('/').filter(|p| !p.is_empty());
    let (slug, clips, id) = (parts.next()?, parts.next(), parts.next());
    let id = id.or_else(|| query.split('&').find_map(|kv| kv.strip_prefix("clip=")))?;
    // They go into the paths of what Kick is asked.
    let word = |s: &str| s.len() <= 100 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
    let whole = clips.is_none_or(|clips| clips == "clips") && parts.next().is_none();
    (whole && word(slug) && word(id) && is_clip(id)).then(|| (slug.to_string(), id.to_string()))
}

/// Resolves a Kick VOD to its metadata and a (short-lived, signed) HLS manifest URL.
pub fn resolve(url: &str) -> Result<(VodInfo, String)> {
    let (slug, id, json) = answer(url)?;
    parse_playback(&json, &slug, &id)
}

/// `resolve`, for a VOD to add: not one whose stream is still running, which
/// has no length yet and only what's been streamed so far. With its picture,
/// which Kick gives only in its channel's list; without, if that can't be had.
pub fn finished(url: &str) -> Result<(VodInfo, String)> {
    let (slug, id, json) = answer(url)?;
    if json.pointer("/video_session/video_stream_status").and_then(Value::as_str) == Some("live") {
        bail!(crate::fetch::STILL_LIVE);
    }
    let (mut info, manifest) = parse_playback(&json, &slug, &id)?;
    if let Some(channel) = channel_id(&json) {
        match picture(channel, &id) {
            Ok(picture) => info.thumbnail = picture.or(info.thumbnail),
            Err(e) => eprintln!("Kick VOD {id}'s picture: {e:#}"),
        }
    }
    Ok((info, manifest))
}

/// VOD `id`'s picture, from the list of its channel's VODs; None if it isn't
/// among them (the list has the 30 newest).
fn picture(channel: u64, id: &str) -> Result<Option<String>> {
    let url = format!("https://web.kick.com/api/v1/channels/{channel}/videos");
    let list = crate::net::get_bytes(&url, API_MAX_BYTES, &std::sync::atomic::AtomicBool::new(false))?;
    let list: Value = serde_json::from_slice(&list).context("read Kick's list of the channel's VODs")?;
    let mut vods = list.get("data").and_then(Value::as_array).into_iter().flatten();
    let vod = vods.find(|vod| vod.get("id").and_then(Value::as_str) == Some(id));
    let src = vod.and_then(|vod| vod.pointer("/thumbnail/src")).and_then(Value::as_str);
    Ok(src.filter(|src| src.starts_with("https://")).map(str::to_string))
}

/// What Kick answers for the VOD at `url`: the slug and id in the link, and
/// its playback answer.
fn answer(url: &str) -> Result<(String, String, Value)> {
    let (slug, id) = parse_vod_url(url).context("not a Kick VOD link")?;
    let json = playback(&id)?;
    Ok((slug, id, json))
}

/// Kick's API responses and master playlists are a few KB.
const API_MAX_BYTES: u64 = 1 << 20;
/// A day-long VOD's media playlist is about 1 MB.
const PLAYLIST_MAX_BYTES: u64 = 16 << 20;

/// Where a VOD's chat is in its channel's history.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChatOrigin {
    /// The channel's id, which its chat history is under.
    pub channel: u64,
    /// When the VOD starts, in Unix seconds.
    pub start: f64,
    /// How long the VOD is, in seconds, if Kick says.
    pub duration: Option<f64>,
}

/// Finds VOD `id`'s channel, start time and length. The start is the
/// wall-clock time the media playlist gives its first segment; failing that,
/// the time in the VOD's id (a UUIDv7, made when the stream started), a few
/// seconds later. A playlist that can't be had for a moment is an error worth
/// asking again (`Transient`), not a playlist with no time: the id's would put
/// the whole chat those seconds early, for good.
pub fn chat_origin(id: &str) -> Result<ChatOrigin> {
    let json = playback(id)?;
    let channel = channel_id(&json).context("Kick didn't say which channel this VOD is from.")?;
    let manifest = json.pointer("/playback_url/vod").and_then(Value::as_str).filter(|s| s.starts_with("https://"));
    let start = match manifest.map(playlist_start) {
        None => None,
        Some(Ok(start)) => start,
        Some(Err(e)) => {
            eprintln!("Kick VOD {id}'s start time: {e:#}");
            if !crate::net::is_client_error(&e) {
                return Err(Transient(NO_START.into()).into());
            }
            None
        }
    };
    let start = start.or_else(|| uuid_v7_time(id)).context(NO_START)?;
    Ok(ChatOrigin { channel, start, duration: length(&json) })
}

/// The number of a VOD's channel, in its playback answer.
fn channel_id(playback: &Value) -> Option<u64> {
    let id = playback.pointer("/video_session/creator_id")?;
    id.as_str().and_then(|s| s.parse().ok()).or(id.as_u64())
}

/// A VOD's length in seconds, in its playback answer: 0 there while its
/// stream is still running, which is none yet.
fn length(playback: &Value) -> Option<f64> {
    playback.pointer("/video_session/video_duration").and_then(Value::as_f64).filter(|d| *d > 0.0)
}

const NO_START: &str = "Kick didn't say when this VOD started.";

/// The time of the first segment in the media playlist at `url`, or if it's a
/// master playlist, in its first quality's.
fn playlist_start(url: &str) -> Result<Option<f64>> {
    let never = std::sync::atomic::AtomicBool::new(false);
    let playlist = |url: &str, max_bytes: u64| {
        let text = String::from_utf8_lossy(&crate::net::get_bytes(url, max_bytes, &never)?).into_owned();
        // A web page in its place says nothing of the time.
        anyhow::ensure!(text.starts_with("#EXTM3U"), "{url} isn't a playlist");
        Ok(text)
    };
    let first = playlist(url, API_MAX_BYTES)?;
    let Some(variant) = parse_master(&first).into_iter().next() else { return Ok(first_program_date(&first)) };
    Ok(first_program_date(&playlist(&variant.url, PLAYLIST_MAX_BYTES)?))
}

/// When a media playlist's first segment was: the first time it gives, less
/// the segments before the one that's of.
fn first_program_date(playlist: &str) -> Option<f64> {
    let (mut before, mut length) = (0.0, 0.0);
    for line in playlist.lines() {
        if let Some(at) = line.strip_prefix("#EXT-X-PROGRAM-DATE-TIME:") {
            return crate::chat::parse_time(at).map(|at| at - before);
        } else if let Some(of_next) = line.strip_prefix("#EXTINF:") {
            length = of_next.split(',').next().and_then(|s| s.trim().parse::<f64>().ok()).unwrap_or(0.0);
        } else if !line.is_empty() && !line.starts_with('#') {
            // A segment, which the lines before it are of.
            before += length;
        }
    }
    None
}

/// The Unix time in a UUIDv7's first 48 bits (milliseconds).
pub(crate) fn uuid_v7_time(id: &str) -> Option<f64> {
    let hex: String = id.chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 || hex.as_bytes()[12] != b'7' {
        return None;
    }
    Some(u64::from_str_radix(&hex[..12], 16).ok()? as f64 / 1000.0)
}

/// The playback endpoint's answer for VOD `id`. An error is one worth asking
/// again (`Transient`) when Kick is out of sorts or can't be reached, or
/// something else answers in its place.
fn playback(id: &str) -> Result<Value> {
    let body = json!({
        "video_player": { "player": {} },
        "video_session": {},
        "user_session": { "non_personalised_ads": true },
    });
    let url = format!("https://web.kick.com/api/v1/stream/{id}/playback");
    ask(&url, Some(body), "Kick says this VOD doesn't exist. It may have been deleted or made private.")
}

/// What Kick's API answers at `url`, POSTed `body` (or a GET, without), which
/// is `gone` when Kick has nothing there. The errors are `playback`'s.
fn ask(url: &str, body: Option<Value>, gone: &'static str) -> Result<Value> {
    let (status, text) = crate::net::ask(url, body.map(|body| body.to_string()), &[], API_MAX_BYTES)
        .map_err(|e| Transient(format!("{e:#}")))?;
    let json = serde_json::from_str::<Value>(&text);
    if status == 200 {
        // A web page, say, from a network that wants a sign-in first: nothing of the VOD.
        return json.map_err(|_| Transient(UNREADABLE.into()).into());
    }
    let json = json.unwrap_or_default();
    if status == 404 {
        bail!(gone);
    }
    let kind = json.pointer("/data/type").and_then(Value::as_str).map(|kind| format!(" {kind}")).unwrap_or_default();
    let why = format!("Kick isn't responding right now ({status}{kind}). Try again later.");
    if status == 429 || status >= 500 { Err(Transient(why).into()) } else { bail!(why) }
}

const UNREADABLE: &str = "Kick's answer couldn't be read. Try again later.";

/// What Kick says of clip `id`; the errors are `playback`'s.
fn clip_answer(id: &str) -> Result<Value> {
    let url = format!("https://web.kick.com/api/v1/clips/{id}");
    let mut json = ask(&url, None, "Kick says this clip doesn't exist. It may have been deleted.")?;
    match json.get_mut("data").map(Value::take) {
        Some(clip @ Value::Object(_)) => Ok(clip),
        _ => Err(Transient(UNREADABLE.into()).into()),
    }
}

/// The details of the clip at `url`, and where its video is for now: an HLS
/// playlist, mostly.
pub fn clip(url: &str) -> Result<(VodInfo, String)> {
    let (slug, id) = parse_clip_url(url).context("not a Kick clip link")?;
    parse_clip(&clip_answer(&id)?, &slug, &id)
}

fn parse_clip(clip: &Value, slug: &str, id: &str) -> Result<(VodInfo, String)> {
    let text = |at: &str| clip.pointer(at).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let video = clip_video(clip).with_context(|| {
        // As a VOD's own answer says it's for subscribers.
        let subscribers = text("/status") == Some("sub_only");
        if subscribers { "That clip is only for subscribers, so VODscribe can't get it." } else { NO_CLIP_VIDEO }
    })?;
    let info = VodInfo {
        platform: "kick".into(),
        platform_id: id.to_string(),
        url: format!("https://kick.com/{slug}/clips/{id}"),
        title: text("/title").unwrap_or("Untitled").to_string(),
        channel: Some(text("/channel/username").unwrap_or(slug).to_string()),
        channel_login: Some(slug.to_string()),
        channel_url: None,
        duration: clip_length(clip),
        thumbnail: text("/thumbnail_url").filter(|s| s.starts_with("https://")).map(str::to_string),
        // When it was made, as a Twitch clip's.
        published: text("/created_at")
            .and_then(crate::chat::parse_time)
            .map(|t| crate::db::utc_time(t)[..10].to_string()),
        started_at: None,
    };
    Ok((info, video.to_string()))
}

const NO_CLIP_VIDEO: &str = "Kick didn't offer a way to play this clip.";

/// Where a clip's video is, in Kick's answer: a playlist, if any of the
/// addresses it can have is one.
fn clip_video(clip: &Value) -> Option<&str> {
    let all = ["playback_url", "clip_url", "video_url"];
    let found = || all.iter().filter_map(|k| clip.get(k)?.as_str()).filter(|url| url.starts_with("https://"));
    found().find(|url| is_playlist(url)).or_else(|| found().next())
}

/// Whether `url` is an HLS playlist's, by its name.
fn is_playlist(url: &str) -> bool {
    url.split(['?', '#']).next().is_some_and(|path| path.to_ascii_lowercase().ends_with(".m3u8"))
}

fn clip_length(clip: &Value) -> Option<f64> {
    clip.get("duration").and_then(Value::as_f64).filter(|d| *d > 0.0)
}

/// What Kick's answer says of where a clip is from. Everything its chat's
/// place is worked out from is read here. In January 2027, no answer for a
/// real clip had been seen: `vod` and `vod_starts_at` are from Kick's API
/// before December 2026, so each may be missing.
struct ClipFrom {
    /// The channel's id, which its chat history is under.
    channel: Option<u64>,
    /// When somebody made the clip, which is after what's in it happened: a
    /// bound on when it starts, never its start.
    made: Option<f64>,
    length: Option<f64>,
    /// The stream's VOD, and how far into it the clip starts, in seconds.
    vod: Option<(String, f64)>,
}

impl ClipFrom {
    fn read(clip: &Value) -> Self {
        let number = |at: &str| {
            let value = clip.pointer(at)?;
            value.as_f64().or_else(|| value.as_str()?.trim().parse().ok()).filter(|n: &f64| n.is_finite() && *n >= 0.0)
        };
        let id = clip.pointer("/vod/id").and_then(Value::as_str).filter(|id| is_vod_id(id)).map(str::to_lowercase);
        ClipFrom {
            channel: number("/channel/id").or_else(|| number("/channel_id")).map(|n| n as u64).filter(|n| *n > 0),
            made: clip.get("created_at").and_then(Value::as_str).and_then(crate::chat::parse_time),
            length: clip_length(clip),
            vod: id.zip(number("/vod_starts_at")),
        }
    }

    /// Whether the clip can start at `start`: it was made after it ended, if
    /// by no more than a year. A time that's the clip's own file's says no.
    fn can_start(&self, start: f64) -> bool {
        // Kick may say only the second it was made in.
        let end = start + self.length.unwrap_or(0.0) - 2.0;
        self.made.is_some_and(|made| end <= made && start >= made - 366.0 * 86400.0)
    }
}

/// Finds clip `id`'s channel, start time and length, for its chat: the start
/// is the time its playlist gives its first segment; failing that, its place
/// in the stream's VOD. None when Kick says neither, or nothing that can be
/// right: chat at a wrong time is worse than none. What it said goes to the
/// log. Errors as `chat_origin`.
pub fn clip_chat_origin(id: &str) -> Result<Option<ChatOrigin>> {
    let clip = clip_answer(id)?;
    let from = ClipFrom::read(&clip);
    let fields = clip.as_object().into_iter().flatten().map(|(key, _)| key.as_str()).collect::<Vec<_>>().join(", ");
    eprintln!(
        "Kick clip {id}: channel {:?}, made {:?}, {:?} s long, in VOD {:?}; its answer has {fields}",
        from.channel, from.made, from.length, from.vod
    );
    let by_playlist = match clip_video(&clip).filter(|url| is_playlist(url)).map(playlist_start) {
        None => None,
        Some(Ok(start)) => start,
        Some(Err(e)) => {
            eprintln!("Kick clip {id}'s start time: {e:#}");
            if !crate::net::is_client_error(&e) {
                return Err(Transient("Kick didn't say when this clip started.".into()).into());
            }
            None
        }
    };
    eprintln!("Kick clip {id}: its playlist starts at {by_playlist:?}");
    if let Some((channel, start)) = from.channel.zip(by_playlist.filter(|start| from.can_start(*start))) {
        return Ok(Some(ChatOrigin { channel, start, duration: from.length }));
    }
    let Some((vod, at)) = &from.vod else { return Ok(None) };
    let vod = match chat_origin(vod) {
        Err(e) if e.chain().any(|c| c.is::<Transient>()) => return Err(e),
        // Gone, mostly.
        Err(e) => {
            eprintln!("Kick clip {id}'s VOD {vod}: {e:#}");
            return Ok(None);
        }
        Ok(vod) => vod,
    };
    eprintln!("Kick clip {id}: its VOD is {vod:?}");
    let start = vod.start + at;
    // Past the VOD's end, it's in some other unit than seconds.
    let inside = vod.duration.is_none_or(|length| *at < length);
    Ok((inside && from.can_start(start)).then_some(ChatOrigin { start, duration: from.length, ..vod }))
}

fn parse_playback(json: &Value, slug: &str, id: &str) -> Result<(VodInfo, String)> {
    let session = |k: &str| json.pointer(&format!("/video_session/{k}"));
    let text = |k: &str| session(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    let manifest = json
        .pointer("/playback_url/vod")
        .and_then(Value::as_str)
        .filter(|s| s.starts_with("https://"))
        .context("Kick won't let VODscribe play this VOD. Subscriber-only VODs can't be added.")?;
    let info = VodInfo {
        platform: "kick".into(),
        platform_id: id.to_string(),
        url: format!("https://kick.com/{slug}/videos/{id}"),
        title: text("video_title").unwrap_or_else(|| "Untitled".into()),
        channel: text("video_series").or_else(|| Some(slug.to_string())),
        channel_login: Some(slug.to_string()),
        channel_url: None,
        duration: length(json),
        thumbnail: json.pointer("/playback_url/thumbnail").and_then(Value::as_str).and_then(poster_url),
        published: uuid_v7_time(id).map(|t| crate::db::utc_time(t)[..10].to_string()),
        started_at: None,
    };
    Ok((info, manifest.to_string()))
}

/// The VOD's poster image, derived from the thumbnail sprite-sheet URL the
/// playback API returns. The sheet lives at
/// `.../ivs/v1/<account>/<channel key>/<date parts>/<video key>/media/thumbnails/...`
/// and Kick serves the poster at
/// `images.kick.com/video_thumbnails/<channel key>/<video key>/<height>.webp`.
pub fn poster_url(sheet: &str) -> Option<String> {
    let (_, rest) = sheet.split_once("/ivs/v1/")?;
    let mut parts = rest.split('/');
    let _account = parts.next()?;
    let channel_key = parts.next()?;
    let parts: Vec<&str> = parts.collect();
    let media = parts.iter().position(|p| *p == "media")?;
    let video_key = parts[..media].last()?;
    (!channel_key.is_empty() && !video_key.is_empty())
        .then(|| format!("https://images.kick.com/video_thumbnails/{channel_key}/{video_key}/360.webp"))
}

/// One quality level of a VOD's HLS stream, or a clip's whole video.
#[derive(serde::Serialize, Clone, Debug, PartialEq)]
pub struct Variant {
    pub name: String,
    pub height: u32,
    pub url: String,
}

/// Lists a VOD's quality levels, for playback, or a clip's. Kick's API and
/// master playlist don't allow cross-origin requests from the packaged app,
/// but the per-quality playlists and segments do, so the UI can play those
/// directly. A clip with no levels to choose from has one, its video as it
/// is, of no height.
pub fn variants(url: &str) -> Result<Vec<Variant>> {
    let is_clip = parse_clip_url(url).is_some();
    let (_, video) = if is_clip { clip(url)? } else { resolve(url)? };
    let whole = |url: String| vec![Variant { name: "source".into(), height: 0, url }];
    if is_clip && !is_playlist(&video) {
        return Ok(whole(video));
    }
    let never = std::sync::atomic::AtomicBool::new(false);
    let text = crate::net::get_bytes(&video, API_MAX_BYTES, &never)?;
    let text = String::from_utf8_lossy(&text);
    let variants = parse_master(&text);
    if !variants.is_empty() {
        return Ok(variants);
    }
    if !is_clip {
        bail!("Kick didn't offer a way to play this VOD.");
    }
    // A web page in its place plays nothing.
    anyhow::ensure!(text.starts_with("#EXTM3U"), NO_CLIP_VIDEO);
    Ok(whole(video))
}

fn parse_master(text: &str) -> Vec<Variant> {
    let mut out = Vec::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let Some(attrs) = line.strip_prefix("#EXT-X-STREAM-INF:") else { continue };
        let Some(url) = lines.next().filter(|u| u.starts_with("https://")) else { continue };
        let attr =
            |key: &str| attrs.split(',').find_map(|kv| kv.strip_prefix(key)).map(|v| v.trim_matches('"').to_string());
        let height = attr("RESOLUTION=").and_then(|r| r.split('x').nth(1)?.parse().ok()).unwrap_or(0);
        let name = attr("VIDEO=").unwrap_or_else(|| format!("{height}p"));
        out.push(Variant { name, height, url: url.to_string() });
    }
    out
}

#[cfg(test)]
mod tests;
