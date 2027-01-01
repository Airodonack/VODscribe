//! Twitch clips, and a VOD's channel. A clip is a stretch of a broadcast,
//! kept as a video of its own: its id is its slug (`CoweringRudeDiamond…`),
//! where a VOD's is a number. Its chat is the broadcast's over that stretch,
//! while Twitch still has the broadcast; its video needs a token Twitch
//! signs for each viewing. A VOD's channel comes from the same API in a
//! fraction of the time yt-dlp takes (`vod_channel`), and so does which of
//! it Twitch has muted (`muted`).

use std::sync::atomic::AtomicBool;

use anyhow::{Context, Result};
use serde_json::{Value, json};

use crate::chat::{TWITCH_CLIENT_ID, TWITCH_GQL, Transient, api};

/// Whether `platform_id` (a Twitch item's id in the library) is a clip's slug
/// rather than a VOD's number (which yt-dlp may give as `v123`). The page's
/// `isTwitchClip` (platform.ts) is the same rule.
pub fn is_clip(platform_id: &str) -> bool {
    let id = platform_id.strip_prefix('v').unwrap_or(platform_id);
    !id.is_empty() && !id.bytes().all(|b| b.is_ascii_digit())
}

/// Where a clip came from.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    /// The broadcast's VOD and where in it the clip starts, while Twitch keeps it.
    pub source: Option<(String, f64)>,
    /// How long it is, in seconds, if Twitch says.
    pub duration: Option<f64>,
    /// The channel's id.
    pub broadcaster: Option<String>,
}

fn ask(query: &str, slug: &str) -> Result<Value> {
    let body = json!({ "query": query, "variables": { "slug": slug } });
    let json = api(TWITCH_GQL, Some(&body), &[("Client-ID", TWITCH_CLIENT_ID)], &AtomicBool::new(false))?;
    if let Some(clip) = json.pointer("/data/clip").filter(|c| !c.is_null()) {
        return Ok(clip.clone());
    }
    // "service error", now and then, says nothing of the clip.
    if let Some(e) = json.pointer("/errors/0/message").and_then(Value::as_str) {
        return Err(Transient(format!("Twitch wouldn't say which clip this is: {e}")).into());
    }
    anyhow::bail!("Twitch doesn't know this clip.")
}

/// What Twitch says of clip `slug`.
pub fn clip(slug: &str) -> Result<Clip> {
    let c = ask(
        "query($slug: ID!) { clip(slug: $slug) { durationSeconds videoOffsetSeconds video { id } broadcaster { id } } }",
        slug,
    )?;
    Ok(parse_clip(&c))
}

fn parse_clip(c: &Value) -> Clip {
    let video = c.pointer("/video/id").and_then(Value::as_str).map(str::to_string);
    let offset = c.get("videoOffsetSeconds").and_then(Value::as_f64);
    Clip {
        source: video.zip(offset),
        duration: c.get("durationSeconds").and_then(Value::as_f64).filter(|d| *d > 0.0),
        broadcaster: c.pointer("/broadcaster/id").and_then(Value::as_str).map(str::to_string),
    }
}

/// VOD `id`'s channel's login (yt-dlp's `uploader_id`), as Twitch's GraphQL
/// API names it. `id` is the VOD's number, with or without yt-dlp's "v". An
/// error when Twitch doesn't know the VOD or names no channel, or answers
/// for another VOD.
pub fn vod_channel(id: &str, cancel: &AtomicBool) -> Result<String> {
    let number = vod_number(id)?;
    let body = json!({
        "query": "query($id: ID!) { video(id: $id) { id owner { login } } }",
        "variables": { "id": number },
    });
    parse_vod_channel(&api(TWITCH_GQL, Some(&body), &[("Client-ID", TWITCH_CLIENT_ID)], cancel)?, number)
}

/// VOD `id`'s number, as Twitch's API takes it (yt-dlp may give it with a "v").
fn vod_number(id: &str) -> Result<&str> {
    let number = id.strip_prefix('v').unwrap_or(id);
    anyhow::ensure!(!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()), "not a Twitch VOD's id");
    Ok(number)
}

/// Twitch's answer about VOD `number`: its `video`.
fn answered<'a>(json: &'a Value, number: &str) -> Result<&'a Value> {
    let video = json.pointer("/data/video").filter(|v| !v.is_null()).context("Twitch doesn't know this VOD.")?;
    anyhow::ensure!(video.get("id").and_then(Value::as_str) == Some(number), "Twitch answered for another VOD.");
    Ok(video)
}

fn parse_vod_channel(json: &Value, number: &str) -> Result<String> {
    let video = answered(json, number)?;
    let login = video.pointer("/owner/login").and_then(Value::as_str).filter(|l| !l.is_empty());
    Ok(login.context("Twitch named no channel for this VOD.")?.to_string())
}

/// The stretches of VOD `id` Twitch has muted (from, to, in seconds), in
/// order: music it found claimed, some time after the broadcast. It serves
/// them as silence, in its player and in every download. None of them for a
/// VOD with no part muted. `id` as for `vod_channel`, and the same errors.
pub fn muted(id: &str, cancel: &AtomicBool) -> Result<Vec<(f64, f64)>> {
    let number = vod_number(id)?;
    let body = json!({
        "query": "query($id: ID!) { video(id: $id) { id
            muteInfo { mutedSegmentConnection { nodes { offset duration } } } } }",
        "variables": { "id": number },
    });
    parse_muted(&api(TWITCH_GQL, Some(&body), &[("Client-ID", TWITCH_CLIENT_ID)], cancel)?, number)
}

fn parse_muted(json: &Value, number: &str) -> Result<Vec<(f64, f64)>> {
    // An answer with errors may leave out what it couldn't say: not "none muted".
    let errors = json.get("errors").and_then(Value::as_array).is_some_and(|e| !e.is_empty());
    anyhow::ensure!(!errors, "Twitch couldn't say what's muted.");
    let video = answered(json, number)?;
    let nodes = video.pointer("/muteInfo/mutedSegmentConnection/nodes").and_then(Value::as_array);
    let mut found: Vec<(f64, f64)> = nodes
        .into_iter()
        .flatten()
        .filter_map(|n| Some((n.get("offset")?.as_f64()?.max(0.0), n.get("duration")?.as_f64()?)))
        .filter(|(_, length)| *length > 0.0)
        .map(|(from, length)| (from, from + length))
        .collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Twitch mutes a few minutes at a time: those end to end are one stretch.
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (from, to) in found {
        match merged.last_mut() {
            Some(last) if from <= last.1 => last.1 = last.1.max(to),
            _ => merged.push((from, to)),
        }
    }
    Ok(merged)
}

/// A URL that plays clip `slug`'s video (720p at most when offered, plenty for
/// a preview pane), signed by Twitch for a while.
pub fn clip_video(slug: &str) -> Result<String> {
    let c = ask(
        "query($slug: ID!) { clip(slug: $slug) {
            playbackAccessToken(params: { platform: \"web\", playerType: \"site\", playerBackend: \"mediaplayer\" }) {
                signature value }
            videoQualities { quality sourceURL } } }",
        slug,
    )?;
    let token = c.get("playbackAccessToken").context("Twitch didn't let this clip play.")?;
    let (Some(sig), Some(value)) = (token["signature"].as_str(), token["value"].as_str()) else {
        anyhow::bail!("Twitch didn't let this clip play.");
    };
    let qualities = c.get("videoQualities").and_then(Value::as_array).cloned().unwrap_or_default();
    let height = |q: &Value| q["quality"].as_str().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    let pick = qualities
        .iter()
        .filter(|q| height(q) <= 720)
        .max_by_key(|q| height(q))
        .or_else(|| qualities.first())
        .and_then(|q| q["sourceURL"].as_str())
        .filter(|u| u.starts_with("https://"))
        .context("Twitch didn't return a playable video for this clip.")?;
    let encode = |s: &str| {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            })
            .collect::<String>()
    };
    Ok(format!("{pick}?sig={}&token={}", encode(sig), encode(value)))
}

#[cfg(test)]
mod tests;
