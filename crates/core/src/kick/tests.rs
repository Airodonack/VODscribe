//! The specs of `kick.rs`: its parsers of Kick's links and answers (a
//! parser, so the function is the spec), what's refused before Kick is
//! asked, and `resolve`, `clip`, `variants`, `chat_origin` and
//! `clip_chat_origin` against Kick's API as the kit's network answers it
//! (`KickVod`, `KickClip`).

use super::*;
use crate::testkit::sites::{KickClip, KickVod};
use crate::testkit::{Net, Reply, eventually};

/// When the VODs here started, in Unix seconds: 2026-09-28T21:30:00Z.
const STARTED: f64 = 1790631000.0;

/// Kick VOD `n` of these tests', an hour long, on channel `8_000_000 + n`.
fn a_kick_vod(n: u64) -> KickVod {
    KickVod::new(&format!("01a0e9a8-a9e0-797e-9647-{n:012x}"), 8_000_000 + n, 3600.0)
}

/// Its playback answer for a VOD of these tests' is `status` with `body`.
fn playback_answers(net: &Net, vod: u64, status: u16, body: Value) {
    let url = format!("https://web.kick.com/api/v1/stream/01a0e9a8-a9e0-797e-9647-{vod:012x}/playback");
    net.replies(&url, move |_| Some(Reply { status, ..Reply::json(&body) }));
}

/// A `kick.com/<channel>/videos/<id>` link gives its channel's slug and
/// the video's id, and nothing else is one (kick.rs `parse_vod_url`: "Returns (channel
/// slug, video id) for a `kick.com/<channel>/videos/<id>` URL").
#[test]
fn a_kick_vod_link_gives_its_channel_and_video_id() {
    let id = "01a0b0d6-75c0-75a7-8050-a72ab4dc9e0f";
    let want = Some(("barky".to_string(), id.to_string()));
    assert_eq!(parse_vod_url(&format!("https://kick.com/barky/videos/{id}")), want);
    assert_eq!(parse_vod_url(&format!("https://www.kick.com/barky/videos/{id}?t=120")), want);
    assert_eq!(parse_vod_url(&format!("kick.com/barky/videos/{id}/")), want);
    assert_eq!(parse_vod_url("https://kick.com/barky/videos"), None);
    assert_eq!(parse_vod_url(&format!("https://kick.com/barky/clips/{id}")), None);
    assert_eq!(parse_vod_url(&format!("https://notkick.com/barky/videos/{id}")), None);
    assert_eq!(parse_vod_url(&format!("https://kick.com/barky/videos/{id}/more")), None);
    assert_eq!(parse_vod_url("https://kick.com/barky/videos/123"), None, "not a Kick VOD's id");
}

/// A link that isn't a Kick VOD's is neither resolved nor listed, so Kick
/// isn't asked about it (kick.rs `resolve`: "Resolves a Kick VOD"; kick.rs `variants`:
/// "Lists a VOD's quality levels").
#[test]
fn a_link_that_is_not_a_kick_vods_is_not_looked_up() {
    for url in ["https://kick.com/barky", "https://www.twitch.tv/videos/2901646294", "kick.com/barky/clips/x"] {
        assert!(resolve(url).is_err(), "{url}");
        assert!(variants(url).is_err(), "{url}");
    }
}

/// A Kick VOD's details are as Kick's playback answer gives them: its
/// title, its series as the channel, its slug as the channel's login and
/// no page, its length, its link, and its poster (kick.rs `resolve`: "Resolves a
/// Kick VOD to its metadata and a (short-lived, signed) HLS manifest URL";
/// pipeline.rs `channel_by_api`: "Kick (`kick::resolve`, `kick::clip`): the login,
/// its slug, and no page").
#[test]
fn a_kick_vods_details_are_as_kick_gives_them() {
    let json = json!({
        "playback_url": {
            "vod": "https://web.kick.com/api/v1/stream/manifest.m3u8?init=x",
            "thumbnail": "https://stream.kick.com/3c81249a5ce0/ivs/v1/196233775518/SvN6unb8Sp4d/2026/9/17/19/27/UiUoaT51vf1v/media/thumbnails/thumbnail-sheet-{index}.webp"
        },
        "video_session": { "video_title": "Day 9", "video_series": "Barky", "video_duration": 36602 }
    });
    let (info, manifest) = parse_playback(&json, "barky", "abc").unwrap();
    assert_eq!((info.platform.as_str(), info.platform_id.as_str()), ("kick", "abc"));
    assert_eq!(info.title, "Day 9");
    assert_eq!(info.channel.as_deref(), Some("Barky"));
    assert_eq!((info.channel_login.as_deref(), info.channel_url), (Some("barky"), None));
    assert_eq!(info.duration, Some(36602.0));
    assert_eq!(info.url, "https://kick.com/barky/videos/abc");
    assert_eq!(
        info.thumbnail.as_deref(),
        Some("https://images.kick.com/video_thumbnails/SvN6unb8Sp4d/UiUoaT51vf1v/360.webp")
    );
    assert_eq!(manifest, "https://web.kick.com/api/v1/stream/manifest.m3u8?init=x");
}

/// A VOD Kick gives no https manifest for (a subscriber-only one) isn't
/// resolved (kick.rs `resolve`: "and a (short-lived, signed) HLS manifest URL";
/// kick.rs `parse_playback`: "Subscriber-only VODs can't be added.").
#[test]
fn a_kick_vod_kick_wont_play_is_not_resolved() {
    for vod in [json!(""), json!("http://web.kick.com/api/v1/stream/manifest.m3u8"), json!(null)] {
        let json = json!({ "playback_url": { "vod": vod }, "video_session": { "video_title": "Day 9" } });
        assert!(parse_playback(&json, "barky", "abc").is_err(), "{vod}");
    }
}

/// A VOD's poster is derived from the thumbnail sheet the playback API
/// gives, and nothing else is taken for one (kick.rs `poster_url`: "The VOD's poster
/// image, derived from the thumbnail sprite-sheet URL the playback API
/// returns").
#[test]
fn a_kick_vods_poster_is_derived_from_its_thumbnail_sheet() {
    let sheet = "https://stream.kick.com/3c81249a5ce0/ivs/v1/196233775518/SvN6unb8Sp4d/2026/9/17/19/27/UiUoaT51vf1v/media/thumbnails/thumbnail-sheet-{index}.webp";
    assert_eq!(
        poster_url(sheet).as_deref(),
        Some("https://images.kick.com/video_thumbnails/SvN6unb8Sp4d/UiUoaT51vf1v/360.webp")
    );
    assert_eq!(poster_url("https://stream.kick.com/x/other/path.webp"), None);
    assert_eq!(poster_url("https://stream.kick.com/x/ivs/v1/1/ch/nomedia.webp"), None);
    assert_eq!(poster_url("https://stream.kick.com/x/ivs/v1/1//2026/key/media/t.webp"), None, "no channel key");
    assert_eq!(poster_url("https://stream.kick.com/x/ivs/v1/1/ch/media/t.webp"), None, "no video key");
    assert_eq!(poster_url("https://stream.kick.com/x/ivs/v1/1/ch/2026//media/t.webp"), None, "an empty video key");
}

/// A master playlist lists each quality with its height and its own
/// playlist, which the page plays (kick.rs `Variant`: "One quality level of a
/// VOD's HLS stream"; kick.rs `variants`: "the per-quality playlists and segments
/// do, so the UI can play those directly").
#[test]
fn a_master_playlist_lists_each_quality_with_its_height_and_playlist() {
    let text = "#EXTM3U\n#EXT-X-STREAM-INF:CODECS=\"avc1.4D401F,mp4a.40.2\",VIDEO=\"720p60\",RESOLUTION=1280x720,FRAME-RATE=60.0,BANDWIDTH=3487142\nhttps://cdn/1.m3u8\n#EXT-X-STREAM-INF:VIDEO=\"160p30\",RESOLUTION=284x160,BANDWIDTH=230000\nhttps://cdn/4.m3u8\n";
    let v = parse_master(text);
    assert_eq!(v.len(), 2);
    assert_eq!((v[0].name.as_str(), v[0].height, v[0].url.as_str()), ("720p60", 720, "https://cdn/1.m3u8"));
    assert_eq!((v[1].name.as_str(), v[1].height, v[1].url.as_str()), ("160p30", 160, "https://cdn/4.m3u8"));
}

/// A Kick VOD is resolved, as Kick's playback answer gives it, to its
/// details and its manifest (kick.rs `resolve`: "Resolves a Kick VOD to its
/// metadata and a (short-lived, signed) HLS manifest URL").
#[test]
fn a_kick_vod_resolves_to_its_details_and_manifest() {
    let net = Net::new();
    let vod = a_kick_vod(1);
    net.kick_vod(&vod);
    let (info, manifest) = resolve(&vod.url()).unwrap();
    assert_eq!((info.platform.as_str(), info.url.as_str()), ("kick", vod.url().as_str()));
    assert_eq!((info.title.as_str(), info.channel.as_deref()), ("A stream", Some("Barky")));
    assert_eq!((info.channel_login.as_deref(), info.duration), (Some("barky"), Some(3600.0)));
    assert_eq!(manifest, vod.master());
}

/// A VOD Kick says doesn't exist, and one Kick fails to answer for, aren't
/// resolved, saying which (kick.rs `resolve`: "Kick says this VOD doesn't
/// exist. It may have been deleted or made private.", "Kick isn't
/// responding right now ({status} {kind}). Try again later.").
#[test]
fn a_kick_vod_kick_does_not_have_or_does_not_answer_for_is_not_resolved() {
    let net = Net::new();
    playback_answers(&net, 2, 404, json!({}));
    playback_answers(&net, 3, 503, json!({ "data": { "type": "unavailable" } }));
    let gone = resolve(&a_kick_vod(2).url()).unwrap_err();
    assert_eq!(format!("{gone:#}"), "Kick says this VOD doesn't exist. It may have been deleted or made private.");
    let down = resolve(&a_kick_vod(3).url()).unwrap_err();
    assert_eq!(format!("{down:#}"), "Kick isn't responding right now (503 unavailable). Try again later.");
}

/// A web page that answers in Kick's place (a network's sign-in page) says
/// nothing of the VOD: it isn't said to be for subscribers, adding it says to
/// try again, and its chat's start is asked for again rather than guessed
/// (kick.rs `playback`: "or something else answers in its place";
/// `playlist_start`: "A web page in its place says nothing of the time").
#[test]
fn a_web_page_in_kicks_place_says_nothing_of_the_vod() {
    let page = "<!DOCTYPE html><title>Sign in to this network</title>";
    let why = |e: anyhow::Error| {
        assert!(e.chain().any(|c| c.is::<Transient>()), "not asked again: {e:#}");
        format!("{e:#}")
    };
    let net = Net::new();
    let vod = a_kick_vod(20).started(STARTED);
    net.serves(&format!("https://web.kick.com/api/v1/stream/{}/playback", parse_vod_url(&vod.url()).unwrap().1), page);
    assert_eq!(why(resolve(&vod.url()).unwrap_err()), "Kick's answer couldn't be read. Try again later.");
    for (n, its) in [(21, "master"), (22, "playlist")] {
        let vod = a_kick_vod(n).started(STARTED);
        net.serves(&if its == "master" { vod.master() } else { vod.playlist("1080p60") }, page).kick_vod(&vod);
        let origin = chat_origin(&parse_vod_url(&vod.url()).unwrap().1);
        assert_eq!(why(origin.expect_err(its)), "Kick didn't say when this VOD started.", "{its}");
    }
}

/// A VOD Kick starts to answer for and then says nothing more of isn't
/// waited on for good: it isn't resolved, and why is said (net.rs `ask`:
/// "An error once nothing has come for `STALL_TIMEOUT`").
#[test]
fn a_kick_vod_kick_goes_quiet_over_is_not_resolved() {
    let net = Net::new();
    let vod = a_kick_vod(9);
    net.kick_vod(&vod);
    net.goes_quiet("https://web.kick.com/api/v1/stream/01a0e9a8-a9e0-797e-9647-000000000009/", |_| true);
    let resolving = std::thread::spawn(move || resolve(&vod.url()));
    eventually("it's given up on", || resolving.is_finished());
    assert_eq!(format!("{:#}", resolving.join().unwrap().unwrap_err()), crate::fetch::NO_CONNECTION);
}

/// A Kick VOD's qualities are those its master playlist lists, each with
/// its own playlist, and a VOD whose playlist lists none can't be played
/// (kick.rs `variants`: "Lists a VOD's quality levels, for playback",
/// "Kick didn't offer a way to play this VOD.").
#[test]
fn a_kick_vods_qualities_are_those_its_master_playlist_lists() {
    let net = Net::new();
    let vod = a_kick_vod(4);
    net.kick_vod(&vod);
    let listed: Vec<_> = variants(&vod.url()).unwrap().into_iter().map(|v| (v.name, v.height, v.url)).collect();
    assert_eq!(
        listed,
        [("1080p60".into(), 1080, vod.playlist("1080p60")), ("360p30".into(), 360, vod.playlist("360p30"))]
    );
    let none = a_kick_vod(5);
    net.serves(&none.master(), "#EXTM3U\n");
    net.kick_vod(&none);
    assert_eq!(format!("{:#}", variants(&none.url()).unwrap_err()), "Kick didn't offer a way to play this VOD.");
}

/// A VOD's chat is in its channel's history, from when its playlist's first
/// segment was, or failing that the time in its id, for as long as it is,
/// which Kick doesn't say while its stream runs (kick.rs `chat_origin`:
/// "Finds VOD `id`'s channel, start time and length. The start is the
/// wall-clock time the media playlist gives its first segment; failing that,
/// the time in the VOD's id (a UUIDv7, made when the stream started)").
#[test]
fn a_kick_vods_chat_is_its_channels_from_when_it_started() {
    let net = Net::new();
    let vod = a_kick_vod(6).started(STARTED);
    net.kick_vod(&vod);
    let (_, id) = parse_vod_url(&vod.url()).unwrap();
    assert_eq!(chat_origin(&id).unwrap(), ChatOrigin { channel: 8_000_006, start: STARTED, duration: Some(3600.0) });
    let undated = a_kick_vod(7).live();
    net.kick_vod(&undated);
    let (_, id) = parse_vod_url(&undated.url()).unwrap();
    // 01a0e9a8-a9e0 is 2026-09-28T20:15:40Z.
    assert_eq!(chat_origin(&id).unwrap(), ChatOrigin { channel: 8_000_007, start: 1790626540.0, duration: None });
    playback_answers(&net, 8, 500, json!({}));
    let (_, id) = parse_vod_url(&a_kick_vod(8).url()).unwrap();
    assert_eq!(
        format!("{:#}", chat_origin(&id).unwrap_err()),
        "Kick isn't responding right now (500). Try again later."
    );
}

/// The time in a VOD's id does when Kick refuses its playlist for good, but
/// not when the playlist can't be had for a moment, which is asked again
/// (kick.rs `chat_origin`: "A playlist that can't be had for a moment is an
/// error worth asking again (`Transient`), not a playlist with no time").
#[test]
fn a_kick_vods_start_is_its_ids_only_when_its_playlist_never_comes() {
    let net = Net::new();
    let origin = |n: u64, status: u16| {
        let vod = a_kick_vod(n).started(STARTED);
        net.answers(&vod.playlist("1080p60"), status).kick_vod(&vod);
        chat_origin(&parse_vod_url(&vod.url()).unwrap().1)
    };
    for (n, status) in [(10, 403), (11, 404)] {
        let from_id = ChatOrigin { channel: 8_000_000 + n, start: 1790626540.0, duration: Some(3600.0) };
        assert_eq!(origin(n, status).unwrap(), from_id, "{status}");
    }
    for (n, status) in [(12, 429), (13, 503)] {
        let e = origin(n, status).unwrap_err();
        assert_eq!(format!("{e:#}"), "Kick didn't say when this VOD started.", "{status}");
    }
}

/// A chat whose VOD Kick no longer has says so, as adding it does (kick.rs
/// `playback`: "Kick says this VOD doesn't exist. It may have been deleted
/// or made private.").
#[test]
fn a_deleted_kick_vods_chat_says_it_is_deleted() {
    let net = Net::new();
    playback_answers(&net, 14, 404, json!({}));
    let gone = chat_origin(&parse_vod_url(&a_kick_vod(14).url()).unwrap().1).unwrap_err();
    assert_eq!(format!("{gone:#}"), "Kick says this VOD doesn't exist. It may have been deleted or made private.");
}

#[test]
fn finds_when_a_vod_starts() {
    // 01a0e9a8-a9e0 is 2026-09-28T20:15:40Z; the playlist's first segment is 3 s earlier.
    assert_eq!(uuid_v7_time("01a0e9a8-a9e0-797e-9646-df39aa9989ee"), Some(1790626540.0));
    assert_eq!(uuid_v7_time("01a0e9a8-a9e0-497e-9646-df39aa9989ee"), None, "not a UUIDv7");
    let playlist = "#EXTM3U\n#EXT-X-TWITCH-TOTAL-SECS:40415.302\n#EXT-X-PROGRAM-DATE-TIME:2026-09-28T20:15:37.046Z\n\
                    #EXTINF:10.000,\n0.ts\n#EXT-X-PROGRAM-DATE-TIME:2026-09-28T20:15:47.046Z\n";
    assert_eq!(first_program_date(playlist), Some(1790626537.046));
    assert_eq!(first_program_date("#EXTM3U\n"), None);
}

// Clips.

/// Clip `n` of these tests', 30 s long, on channel `8_000_000 + n`, made
/// 100 s after `STARTED`.
fn a_kick_clip(n: u64) -> KickClip {
    KickClip::new(&format!("clip_01KITTESTS{n:04}"), 8_000_000 + n, 30.0, STARTED + 100.0)
}

/// The id in clip `clip`'s link.
fn clip_id(clip: &KickClip) -> String {
    parse_clip_url(&clip.url()).unwrap().1
}

/// Both forms of a clip's link give its channel's slug and its id, with
/// "www." or not, whatever else the address has, and nothing else is one
/// (kick.rs `parse_clip_url`: "Returns (channel slug, clip id) for a clip's
/// link").
#[test]
fn a_kick_clips_link_gives_its_channel_and_id() {
    let id = "clip_01J8RGZRKHXHXXKJEHGRM932A5";
    let want = Some(("barky".to_string(), id.to_string()));
    for link in [
        format!("https://kick.com/barky/clips/{id}"),
        format!("https://www.kick.com/barky/clips/{id}"),
        format!("http://kick.com/barky/clips/{id}/"),
        format!("kick.com/barky/clips/{id}?sort=view&range=all#top"),
        format!("https://kick.com/barky?clip={id}"),
        format!("https://www.kick.com/barky/?a=b&clip={id}&c=d#x"),
        format!("https://kick.com/barky/clips?sort=date&clip={id}"),
    ] {
        assert_eq!(parse_clip_url(&link), want, "{link}");
        assert_eq!(parse_vod_url(&link), None, "{link}");
    }
    let vod = "01a0b0d6-75c0-75a7-8050-a72ab4dc9e0f";
    for link in [
        "https://kick.com/barky".to_string(),
        "https://kick.com/barky/clips".to_string(),
        "https://kick.com/barky?clip=".to_string(),
        "https://kick.com/barky?clip=01J8RGZRKH".to_string(),
        format!("https://kick.com/barky#?clip={id}"),
        format!("https://kick.com/barky?eclip={id}"),
        format!("https://kick.com/barky/videos/{vod}"),
        format!("https://kick.com/barky/videos/{vod}?clip={id}"),
        format!("https://kick.com/barky/clips/{id}/more"),
        format!("https://kick.com/barky/clips/{id}%2F..%2Fx"),
        format!("https://notkick.com/barky/clips/{id}"),
        format!("https://kick.com.example/barky/clips/{id}"),
    ] {
        assert_eq!(parse_clip_url(&link), None, "{link}");
    }
}

/// A clip is told from a VOD by its id (kick.rs `is_clip`: "Whether
/// `platform_id` (a Kick item's id in the library) is a clip's rather than a
/// VOD's").
#[test]
fn a_kick_clip_is_told_from_a_vod_by_its_id() {
    assert!(is_clip("clip_01J8RGZRKHXHXXKJEHGRM932A5"));
    assert!(!is_clip("01a0b0d6-75c0-75a7-8050-a72ab4dc9e0f") && !is_clip(""));
}

/// A clip's details are as Kick gives them: its own title, length and
/// picture, its channel and not who made it, the day it was made, no start,
/// and its own page (kick.rs `clip`: "The details of the clip at `url`, and
/// where its video is for now").
#[test]
fn a_kick_clips_details_are_as_kick_gives_them() {
    let net = Net::new();
    let clip_ = a_kick_clip(1);
    net.kick_clip(&clip_);
    let id = clip_id(&clip_);
    let (info, video) = clip(&format!("https://www.kick.com/barky?clip={id}")).unwrap();
    assert_eq!((info.platform.as_str(), info.platform_id.as_str()), ("kick", id.as_str()));
    assert_eq!((info.title.as_str(), info.channel.as_deref()), ("A clip", Some("Barky")));
    assert_eq!((info.channel_login.as_deref(), info.channel_url), (Some("barky"), None));
    assert_eq!((info.duration, info.url), (Some(30.0), clip_.url()));
    assert_eq!(info.thumbnail, Some(clip_.picture()));
    assert_eq!((info.published.as_deref(), info.started_at), (Some("2026-09-28"), None));
    assert_eq!(video, clip_.playlist());
}

/// A clip's video is at whichever of the addresses Kick gives, a playlist
/// first; with none there's nothing to play, which is for subscribers only if
/// Kick says it is (kick.rs `clip_video`: "a playlist, if any of the addresses
/// it can have is one").
#[test]
fn a_kick_clips_video_is_where_kick_says() {
    let of = |clip: &KickClip| parse_clip(&clip.data(), "barky", "clip_x").map(|(_, video)| video);
    let whole = "https://clips.kick.com/test/clip.mp4";
    let signed = "https://clips.kick.com/test/a.m3u8?sig=x";
    assert_eq!(of(&a_kick_clip(2).saying("playback_url", json!(signed))).unwrap(), signed);
    assert_eq!(of(&a_kick_clip(2).saying("clip_url", json!(whole))).unwrap(), a_kick_clip(2).playlist());
    let only = a_kick_clip(2).saying("clip_url", json!(whole)).without("video_url");
    assert_eq!(of(&only).unwrap(), whole);
    let none = a_kick_clip(2).saying("clip_url", json!("")).saying("video_url", json!("http://clips.kick.com/a.m3u8"));
    assert_eq!(format!("{:#}", of(&none).unwrap_err()), "Kick didn't offer a way to play this clip.");
    let subscribers = none.saying("status", json!("sub_only"));
    assert_eq!(
        format!("{:#}", of(&subscribers).unwrap_err()),
        "That clip is only for subscribers, so VODscribe can't get it."
    );
}

/// A clip that's gone, and one Kick fails to answer for, say so as a VOD
/// does; an answer that isn't a clip's is asked again (kick.rs `clip_answer`:
/// "the errors are `playback`'s").
#[test]
fn a_kick_clip_kick_does_not_have_or_does_not_answer_for_says_so() {
    let net = Net::new();
    let said = |n: u64, status: u16, body: Value| {
        let asked = a_kick_clip(n);
        let url = format!("https://web.kick.com/api/v1/clips/{}", clip_id(&asked));
        net.replies(&url, move |_| Some(Reply { status, ..Reply::json(&body) }));
        let e = clip(&asked.url()).unwrap_err();
        (format!("{e:#}"), e.chain().any(|c| c.is::<Transient>()))
    };
    let gone = json!({ "data": { "details": "Resource not found", "type": "NOT_FOUND" } });
    assert_eq!(said(3, 404, gone), ("Kick says this clip doesn't exist. It may have been deleted.".into(), false));
    let down = json!({ "data": { "type": "unavailable" } });
    assert_eq!(
        said(4, 503, down),
        ("Kick isn't responding right now (503 unavailable). Try again later.".into(), true)
    );
    assert_eq!(
        said(5, 200, json!({ "message": "oops" })),
        ("Kick's answer couldn't be read. Try again later.".into(), true)
    );
}

/// A clip plays from its own video: a playlist of it alone as it is, one of
/// qualities from those, and a file from that (kick.rs `variants`: "A clip
/// with no levels to choose from has one, its video as it is, of no height").
#[test]
fn a_kick_clip_plays_from_its_own_video() {
    let net = Net::new();
    let listed =
        |clip: &KickClip| variants(&clip.url()).unwrap().into_iter().map(|v| (v.height, v.url)).collect::<Vec<_>>();
    let alone = a_kick_clip(6);
    net.kick_clip(&alone);
    assert_eq!(listed(&alone), [(0, alone.playlist())]);

    let qualities = a_kick_clip(7);
    let master = "#EXTM3U\n#EXT-X-STREAM-INF:RESOLUTION=1280x720\nhttps://clips.kick.com/test/7/720.m3u8\n";
    net.serves(&qualities.playlist(), master).kick_clip(&qualities);
    assert_eq!(listed(&qualities), [(720, "https://clips.kick.com/test/7/720.m3u8".to_string())]);

    let whole = "https://clips.kick.com/test/8/clip.mp4";
    let file = a_kick_clip(8).saying("clip_url", json!(whole)).without("video_url");
    net.kick_clip(&file);
    assert_eq!(listed(&file), [(0, whole.to_string())]);

    let page = a_kick_clip(9);
    net.serves(&page.playlist(), "<!DOCTYPE html>").kick_clip(&page);
    assert_eq!(format!("{:#}", variants(&page.url()).unwrap_err()), "Kick didn't offer a way to play this clip.");
}

/// A clip's chat is its channel's from the time its playlist gives, or from
/// its place in its stream's VOD (kick.rs `clip_chat_origin`: "the start is
/// the time its playlist gives its first segment; failing that, its place in
/// the stream's VOD").
#[test]
fn a_kick_clips_chat_is_its_channels_from_when_it_was() {
    let net = Net::new();
    let dated = a_kick_clip(30).dated(STARTED + 40.25);
    net.kick_clip(&dated);
    let origin = clip_chat_origin(&clip_id(&dated)).unwrap();
    assert_eq!(origin, Some(ChatOrigin { channel: 8_000_030, start: STARTED + 40.25, duration: Some(30.0) }));

    let vod = a_kick_vod(31).started(STARTED);
    let placed = a_kick_clip(31).without("channel").from_vod(&vod, 40.0);
    net.kick_vod(&vod).kick_clip(&placed);
    let origin = clip_chat_origin(&clip_id(&placed)).unwrap();
    assert_eq!(origin, Some(ChatOrigin { channel: 8_000_031, start: STARTED + 40.0, duration: Some(30.0) }));
}

/// A clip Kick doesn't say the place of, or says one that can't be right, has
/// no chat, and that's no error: when it was made is never taken for when it
/// was (kick.rs `clip_chat_origin`: "chat at a wrong time is worse than
/// none"; `ClipFrom::made`: "a bound on when it starts, never its start").
#[test]
fn a_kick_clip_of_no_known_place_has_no_chat() {
    let net = Net::new();
    let vod = a_kick_vod(40).started(STARTED);
    net.kick_vod(&vod);
    let gone = a_kick_vod(41);
    playback_answers(&net, 41, 404, json!({}));
    for (what, clip) in [
        ("neither told", a_kick_clip(50)),
        ("a time of the file's own, as it was made", a_kick_clip(51).dated(STARTED + 100.0)),
        ("a time long before", a_kick_clip(52).dated(0.0)),
        ("no day it was made, to check the time by", a_kick_clip(53).dated(STARTED).without("created_at")),
        ("no channel", a_kick_clip(54).dated(STARTED).without("channel")),
        ("a VOD, and not where in it", a_kick_clip(55).from_vod(&vod, 0.0).without("vod_starts_at")),
        ("a place past the VOD's end", a_kick_clip(56).from_vod(&vod, 40_000.0)),
        ("a place after it was made", a_kick_clip(57).from_vod(&vod, 90.0)),
        ("a VOD that's gone", a_kick_clip(58).from_vod(&gone, 40.0)),
        ("a VOD's id that isn't one", a_kick_clip(59).from_vod(&vod, 40.0).saying("vod", json!({ "id": "../x" }))),
    ] {
        net.kick_clip(&clip);
        assert_eq!(clip_chat_origin(&clip_id(&clip)).expect(what), None, "{what}");
    }
}

/// A clip's playlist or VOD that can't be had for a moment is asked again,
/// not taken for one that doesn't say; refused for good, it is (kick.rs
/// `clip_chat_origin`: "Errors as `chat_origin`").
#[test]
fn a_kick_clips_place_that_cannot_be_had_for_a_moment_is_asked_again() {
    let net = Net::new();
    let transient = |clip: &KickClip| {
        let e = clip_chat_origin(&clip_id(clip)).unwrap_err();
        assert!(e.chain().any(|c| c.is::<Transient>()), "not asked again: {e:#}");
        format!("{e:#}")
    };
    let away = a_kick_clip(70).dated(STARTED);
    net.answers(&away.playlist(), 503).kick_clip(&away);
    assert_eq!(transient(&away), "Kick didn't say when this clip started.");
    let vod = a_kick_vod(71);
    playback_answers(&net, 71, 503, json!({}));
    let clip = a_kick_clip(71).from_vod(&vod, 40.0);
    net.kick_clip(&clip);
    assert_eq!(transient(&clip), "Kick isn't responding right now (503). Try again later.");
    let refused = a_kick_clip(72).dated(STARTED);
    net.answers(&refused.playlist(), 403).kick_clip(&refused);
    assert_eq!(clip_chat_origin(&clip_id(&refused)).unwrap(), None);
}

/// A playlist whose first time is of a later segment started that much
/// earlier (kick.rs `first_program_date`: "the first time it gives, less the
/// segments before the one that's of").
#[test]
fn a_time_of_a_later_segment_is_taken_back_to_the_first() {
    let playlist = "#EXTM3U\n#EXTINF:4.000,\n0.ts\n#EXTINF:2.5,\n1.ts\n\
                    #EXT-X-PROGRAM-DATE-TIME:2026-09-28T20:15:37.000Z\n#EXTINF:4.000,\n2.ts\n";
    assert_eq!(first_program_date(playlist), Some(1790626537.0 - 6.5));
    // Some say a segment's length first, and then its time.
    let length_first = "#EXTM3U\n#EXTINF:4.000,\n#EXT-X-PROGRAM-DATE-TIME:2026-09-28T20:15:37.000Z\n0.ts\n";
    assert_eq!(first_program_date(length_first), Some(1790626537.0));
}

/// Asks Kick for real about a clip that may be looked up, and says what
/// decides its chat: `CLIP=<its link> cargo test -p vodscribe-core -- --ignored --nocapture kick_clip_live`.
#[test]
#[ignore = "network"]
fn kick_clip_live() {
    let _for_real = crate::testkit::net::for_real();
    let link = std::env::var("CLIP").expect("CLIP: a Kick clip's link");
    let (_, id) = parse_clip_url(&link).expect("not a Kick clip's link");
    let answer = clip_answer(&id).unwrap();
    for at in ["/created_at", "/started_at", "/livestream_id", "/vod", "/vod_starts_at", "/channel/id", "/status"] {
        eprintln!("{at}: {}", answer.pointer(at).map_or("none".into(), Value::to_string));
    }
    let (info, video) = clip(&link).unwrap();
    eprintln!("{info:?}");
    let never = std::sync::atomic::AtomicBool::new(false);
    if is_playlist(&video) {
        let playlist = crate::net::get_bytes(&video, API_MAX_BYTES, &never).unwrap();
        let playlist = String::from_utf8_lossy(&playlist).into_owned();
        eprintln!("its playlist:\n{}", playlist.lines().take(12).collect::<Vec<_>>().join("\n"));
    }
    // The page's <video> plays it only if this names its origin, or any.
    let played = variants(&link).unwrap().remove(0).url;
    let resp = crate::net::agent().get(&played).header("Origin", "tauri://localhost").call().unwrap();
    eprintln!("played from {played}\nallows: {:?}", resp.headers().get("access-control-allow-origin"));
    eprintln!("chat from: {:?}", clip_chat_origin(&id).unwrap());
    let mut store = crate::chat::MemoryChat::default();
    let found = crate::chat::fetch(&info, None, std::path::Path::new("/nowhere"), &mut store, &never, |_| {}).unwrap();
    eprintln!("chat: {found}, {} messages", store.messages.len());
    for m in store.messages.iter().take(5) {
        eprintln!("  {:.1} s  {}: {}", m.time, m.author, m.text());
    }
    let length = info.duration.unwrap();
    assert!(store.messages.iter().all(|m| (0.0..=length).contains(&m.time)), "at the clip's own times");
}
