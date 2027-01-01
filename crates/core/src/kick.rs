//! Kick VODs, asked of Kick's own API. In mid-2026 Kick moved VODs to new ids
//! and a new API, and only yt-dlp's later releases read them. They know a
//! VOD's title, channel and length only from the list of its channel's 30
//! newest, and never its picture: an add asks for what's lacking
//! (`fetch::look_up`). Where yt-dlp can't read the link, this resolves the
//! metadata and an HLS manifest instead, which yt-dlp downloads as a plain HLS
//! stream (`fetch::probe`). VODs are played (`variants`), and their chat is
//! found (`chat_origin`), through it too.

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
    let valid_id = id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    (videos == "videos" && valid_id && parts.next().is_none()).then(|| (slug.to_string(), id.to_lowercase()))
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

/// The time of the first segment in the first quality's media playlist.
fn playlist_start(master_url: &str) -> Result<Option<f64>> {
    let never = std::sync::atomic::AtomicBool::new(false);
    let playlist = |url: &str, max_bytes: u64| {
        let text = String::from_utf8_lossy(&crate::net::get_bytes(url, max_bytes, &never)?).into_owned();
        // A web page in its place says nothing of the time.
        anyhow::ensure!(text.starts_with("#EXTM3U"), "{url} isn't a playlist");
        Ok(text)
    };
    let Some(variant) = parse_master(&playlist(master_url, API_MAX_BYTES)?).into_iter().next() else { return Ok(None) };
    Ok(first_program_date(&playlist(&variant.url, PLAYLIST_MAX_BYTES)?))
}

fn first_program_date(playlist: &str) -> Option<f64> {
    playlist.lines().find_map(|l| l.strip_prefix("#EXT-X-PROGRAM-DATE-TIME:")).and_then(crate::chat::parse_time)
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
    let (status, text) =
        crate::net::ask(&url, Some(body.to_string()), &[], API_MAX_BYTES).map_err(|e| Transient(format!("{e:#}")))?;
    let json = serde_json::from_str::<Value>(&text);
    if status == 200 {
        // A web page, say, from a network that wants a sign-in first: nothing of the VOD.
        return json.map_err(|_| Transient("Kick's answer couldn't be read. Try again later.".into()).into());
    }
    let json = json.unwrap_or_default();
    if status == 404 {
        bail!("Kick says this VOD doesn't exist. It may have been deleted or made private.");
    }
    let kind = json.pointer("/data/type").and_then(Value::as_str).map(|kind| format!(" {kind}")).unwrap_or_default();
    let why = format!("Kick isn't responding right now ({status}{kind}). Try again later.");
    if status == 429 || status >= 500 { Err(Transient(why).into()) } else { bail!(why) }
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

/// One quality level of a VOD's HLS stream.
#[derive(serde::Serialize, Clone, Debug, PartialEq)]
pub struct Variant {
    pub name: String,
    pub height: u32,
    pub url: String,
}

/// Lists a VOD's quality levels, for playback. Kick's API and master playlist
/// don't allow cross-origin requests from the packaged app, but the
/// per-quality playlists and segments do, so the UI can play those directly.
pub fn variants(url: &str) -> Result<Vec<Variant>> {
    let (_, manifest) = resolve(url)?;
    let never = std::sync::atomic::AtomicBool::new(false);
    let text = crate::net::get_bytes(&manifest, API_MAX_BYTES, &never)?;
    let variants = parse_master(&String::from_utf8_lossy(&text));
    if variants.is_empty() {
        bail!("Kick didn't offer a way to play this VOD.");
    }
    Ok(variants)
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
