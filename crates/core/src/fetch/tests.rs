//! The specs of `fetch.rs`'s reading of a site's details (`parse_info`,
//! `channel_page`: a parser, so the function is the spec) and of a refused
//! download (`is_refused`, and `download_or_reprobe` on the fake yt-dlp).
//! The tests after them are the rest of `fetch.rs`'s, as they were.

use super::*;
use crate::testkit::{Ffmpeg, Library, Media, PowerCut, TempDir, eventually, yt_dlp};
use serde_json::json;
use std::fs;

/// What `parse_info` reads of yt-dlp's details `json`.
fn info(json: Value) -> VodInfo {
    parse_info(&json).unwrap()
}

/// A VOD's upload date is the day it was published, written YYYY-MM-DD
/// (fetch.rs `VodInfo::published`: "YYYY-MM-DD").
#[test]
fn an_upload_date_is_the_day_it_was_published() {
    let vod =
        info(json!({ "id": "abc", "extractor_key": "TwitchVod", "webpage_url": "https://www.twitch.tv/videos/abc",
        "upload_date": "20260102" }));
    assert_eq!(vod.published.as_deref(), Some("2026-01-02"));
}

/// An upload date of eight characters that aren't eight digits is no date,
/// and no crash (CHANGELOG.md, 0.3.0 Fixes: "A rare crash on an unusual
/// upload date."; fetch.rs `parse_info`: "Digits only: slicing at byte positions would
/// panic inside a multi-byte character").
#[test]
fn an_unusual_upload_date_is_no_date_and_no_crash() {
    for date in ["202é102", "2026-1-2", "2026012", "202601022"] {
        let vod = info(json!({ "id": "abc", "webpage_url": "https://www.twitch.tv/videos/abc", "upload_date": date }));
        assert_eq!(vod.published, None, "{date}");
    }
}

/// A VOD's site is youtube, twitch or kick, or yt-dlp's extractor's name
/// for any other (fetch.rs `VodInfo::platform`: ""youtube", "twitch", "kick", or yt-dlp's
/// extractor name for other sites").
#[test]
fn a_vods_site_is_youtube_twitch_kick_or_yt_dlps_extractor() {
    let site = |extractor: &str| {
        info(json!({ "id": "a", "extractor_key": extractor, "webpage_url": "https://example.com/a" })).platform
    };
    assert_eq!(site("Youtube"), "youtube");
    assert_eq!(site("TwitchVod"), "twitch");
    assert_eq!(site("TwitchClips"), "twitch");
    assert_eq!(site("Kick"), "kick");
    assert_eq!(site("KickVOD"), "kick");
    // How its name is written (in lower case, today) no source says.
    assert!(site("Dailymotion").eq_ignore_ascii_case("Dailymotion"));
    // Sites of their own, though their names start as Kick's and YouTube's do.
    for other in ["KickStarter", "Kicker", "YoutubeWebArchive"] {
        assert!(site(other).eq_ignore_ascii_case(other), "{other}: {}", site(other));
        assert!(crate::pipeline::keeps_video(&site(other)), "{other}: kept to play here");
    }
}

/// A Twitch clip goes by its slug, not the number of its own yt-dlp gives
/// it, which Twitch's VOD look-ups would take for a VOD's (fetch.rs `parse_info`: "it
/// goes by its slug instead"; CHANGELOG.md, 0.3.0: "Twitch clips play, and
/// show the chat from the broadcast they were cut from").
#[test]
fn a_twitch_clip_goes_by_its_slug() {
    let clip = info(json!({
        "id": "1431111279", "display_id": "CoweringRudeDiamondMikeHogu-somPr5Um-WHGc4ga",
        "extractor_key": "TwitchClips", "webpage_url": "https://www.twitch.tv/crelly/clip/CoweringRudeDiamondMikeHogu-somPr5Um-WHGc4ga"
    }));
    assert_eq!(
        (clip.platform.as_str(), clip.platform_id.as_str()),
        ("twitch", "CoweringRudeDiamondMikeHogu-somPr5Um-WHGc4ga")
    );
    assert!(crate::twitch::is_clip(&clip.platform_id));
    // A VOD keeps its own id.
    let vod = info(json!({ "id": "v2901646294", "display_id": "x", "extractor_key": "TwitchVod",
        "webpage_url": "https://www.twitch.tv/videos/2901646294" }));
    assert_eq!(vod.platform_id, "v2901646294");
}

/// Every Twitch channel keeps its login beside its name, which can differ,
/// so its streamer's picture is found by it (CHANGELOG.md, 0.7.2 Fixes:
/// "Every Twitch channel shows its picture."; fetch.rs `VodInfo::channel_login`: "The channel's
/// login (Twitch's, Kick's slug) or handle, as the site gives it, beside
/// `channel`, its display name, which can differ").
#[test]
fn every_twitch_channel_keeps_its_login_beside_its_name() {
    let vod = info(json!({ "id": "v1", "extractor_key": "TwitchVod", "webpage_url": "https://www.twitch.tv/videos/1",
        "uploader": "마를로", "uploader_id": "marlowe" }));
    assert_eq!((vod.channel.as_deref(), vod.channel_login.as_deref()), (Some("마를로"), Some("marlowe")));
    let kick =
        info(json!({ "id": "k1", "extractor_key": "KickVOD", "webpage_url": "https://kick.com/ada_plays/videos/k1",
        "channel": "Ada Plays", "uploader": "Ada Plays", "uploader_id": "ada_plays" }));
    assert_eq!((kick.channel.as_deref(), kick.channel_login.as_deref()), (Some("Ada Plays"), Some("ada_plays")));
    let none = info(json!({ "id": "v2", "extractor_key": "TwitchVod", "webpage_url": "https://www.twitch.tv/videos/2",
        "uploader": "someone" }));
    assert_eq!((none.channel.as_deref(), none.channel_login), (Some("someone"), None));
}

/// A Twitch clip's uploader is whoever clipped it, so neither their login
/// nor their page is taken for the channel's (fetch.rs `parse_info`: "The uploader's
/// login and page are the channel's only when the uploader is the channel:
/// a Twitch clip's uploader is whoever clipped it").
#[test]
fn a_twitch_clips_clipper_is_not_taken_for_its_channel() {
    let clip = info(json!({ "id": "1", "display_id": "Slug", "extractor_key": "TwitchClips",
        "webpage_url": "https://www.twitch.tv/ea/clip/Slug", "channel": "EA", "uploader": "stereotype_",
        "uploader_id": "43566419", "uploader_url": "https://www.twitch.tv/stereotype_" }));
    assert_eq!(clip.channel.as_deref(), Some("EA"));
    assert_eq!((clip.channel_login, clip.channel_url), (None, None));
}

/// A channel's page is kept as the site gives it, from the VOD's own site
/// only, YouTube's handle's page before its channel id's (fetch.rs `VodInfo::channel_url`: "The
/// channel's page, as the site gives it (yt-dlp's `uploader_url` or
/// `channel_url`): https on the VOD's own site only"; fetch.rs `parse_info`: "The
/// uploader's page first: YouTube's goes by the handle (/@name), its
/// channel_url by the channel's id"; CHANGELOG.md, 0.7.2: "The channel over
/// the player links to its page on every site.").
#[test]
fn a_channels_page_is_kept_from_its_own_site_only() {
    let page = |json: Value| info(json).channel_url;
    let yt = json!({ "id": "noa29qsTc4g", "extractor_key": "Youtube",
        "webpage_url": "https://www.youtube.com/watch?v=noa29qsTc4g", "channel": "Quill", "uploader": "Quill",
        "uploader_id": "@quill", "uploader_url": "https://www.youtube.com/@quill",
        "channel_id": "UCabcdefghijklmnopqrstuv", "channel_url": "https://www.youtube.com/channel/UCabcdefghijklmnopqrstuv" });
    assert_eq!(page(yt).as_deref(), Some("https://www.youtube.com/@quill"));
    let id_only = json!({ "id": "v", "extractor_key": "Youtube", "webpage_url": "https://www.youtube.com/watch?v=v",
        "channel_url": "https://www.youtube.com/channel/UCabcdefghijklmnopqrstuv" });
    assert_eq!(page(id_only).as_deref(), Some("https://www.youtube.com/channel/UCabcdefghijklmnopqrstuv"));
    // Another site, on its own host.
    let other = json!({ "id": "x9", "extractor_key": "Dailymotion", "webpage_url": "https://www.dailymotion.com/video/x9",
        "uploader": "Quill", "uploader_url": "https://www.dailymotion.com/quill" });
    assert_eq!(page(other).as_deref(), Some("https://www.dailymotion.com/quill"));
    // Elsewhere, not https, or none: no page.
    let elsewhere = json!({ "id": "x9", "extractor_key": "Dailymotion", "webpage_url": "https://www.dailymotion.com/video/x9",
        "uploader_url": "https://dailymotion.com.example/quill", "channel_url": "http://www.dailymotion.com/quill" });
    assert_eq!(page(elsewhere), None);
    let none = json!({ "id": "v2", "extractor_key": "TwitchVod", "webpage_url": "https://www.twitch.tv/videos/2" });
    assert_eq!(page(none), None);
}

/// A channel's page is an https link with a plain host on the VOD's own
/// site, with or without "www." or "m.", and nothing else is (fetch.rs `channel_page`:
/// "an https link with a plain host (no user, no port) on the VOD's own
/// site (its host, or one under it, either without "www." or "m."). None
/// for anything else").
#[test]
fn a_channels_page_must_be_https_on_the_vods_site() {
    let vod = "https://www.youtube.com/watch?v=noa29qsTc4g";
    for ok in [
        "https://www.youtube.com/@quill",
        "https://youtube.com/@quill",
        "https://m.youtube.com/channel/UC1",
        "https://music.youtube.com/@q",
    ] {
        assert_eq!(channel_page(ok, vod).as_deref(), Some(ok), "{ok}");
    }
    let phone = "https://m.youtube.com/watch?v=noa29qsTc4g";
    assert_eq!(
        channel_page("https://www.youtube.com/@quill", phone).as_deref(),
        Some("https://www.youtube.com/@quill")
    );
    for refused in [
        "http://www.youtube.com/@quill",
        "https://www.youtube.com.example/@quill",
        "https://evil.example/www.youtube.com",
        "https://notyoutube.com/@quill",
        "https://user@www.youtube.com/@quill",
        "https://www.youtube.com:8443/@quill",
        "https://www..youtube.com/@quill",
        "https://www.youtube.com/@quill name",
        "https://www.youtube.com\\@evil.example/",
        "javascript:alert(1)",
        "",
    ] {
        assert_eq!(channel_page(refused, vod), None, "{refused}");
    }
    // A VOD with no plain https host of its own has no page to match.
    assert_eq!(channel_page("https://www.youtube.com/@quill", "file:///a.mp4"), None);
    assert_eq!(channel_page("https://localhost/x", "https://localhost/v"), None, "a bare name isn't a site");
}

/// When a VOD started is the site's word for a Twitch VOD (its
/// `timestamp`) and a YouTube livestream (its `release_timestamp`) only, in
/// UTC to the second; not a clip's, an uploaded video's or another site's
/// (fetch.rs `started_by_site`: "Not a clip's (when it was clipped), an uploaded video's
/// or another site's: those say when it was put up, not recorded";
/// fetch.rs `VodInfo::started_at`: "as an RFC 3339 time in UTC to the second"; CHANGELOG.md,
/// 0.7.0: "Names link to a stream's same moment.").
#[test]
fn a_vods_start_is_the_sites_word_for_twitch_vods_and_youtube_livestreams_only() {
    let started = |json: Value| info(json).started_at;
    let vod = json!({ "id": "v1", "extractor_key": "TwitchVod", "webpage_url": "https://www.twitch.tv/videos/1",
        "timestamp": 1790631005 });
    assert_eq!(started(vod).as_deref(), Some("2026-09-28T21:30:05Z"));
    let clip = json!({ "id": "1", "display_id": "Slug", "extractor_key": "TwitchClips",
        "webpage_url": "https://www.twitch.tv/x/clip/Slug", "timestamp": 1790631005 });
    assert_eq!(started(clip), None, "when it was clipped");
    let youtube = |live: &str| {
        json!({ "id": "abc", "extractor_key": "Youtube", "webpage_url": "https://www.youtube.com/watch?v=abc",
            "timestamp": 1790640000, "release_timestamp": 1790631005, "live_status": live })
    };
    assert_eq!(started(youtube("was_live")).as_deref(), Some("2026-09-28T21:30:05Z"));
    assert_eq!(started(youtube("post_live")).as_deref(), Some("2026-09-28T21:30:05Z"), "just ended");
    assert_eq!(started(youtube("not_live")), None, "when it was uploaded");
    for (extractor, url) in
        [("Kick", "https://kick.com/ada/videos/x9"), ("Dailymotion", "https://www.dailymotion.com/video/x9")]
    {
        let other = json!({ "id": "x9", "extractor_key": extractor, "webpage_url": url,
            "timestamp": 1790631005, "release_timestamp": 1790631005, "live_status": "was_live" });
        assert_eq!(started(other), None, "{extractor}: when it was put up");
    }
}

/// A download refused with a 403 reads as refused, through whatever
/// context it's given (fetch.rs `is_refused`: "Whether `e` is the media being
/// refused (`REFUSED`), which a new probe may fix").
#[test]
fn a_403_reads_as_refused_through_context() {
    let e = anyhow::anyhow!("{}", clean_error("ERROR: [youtube] abc: HTTP Error 403: Forbidden")).context("download");
    assert!(is_refused(&e));
    assert!(!is_refused(&anyhow::anyhow!("{}", clean_error("ERROR: [youtube] abc: HTTP Error 404: Not Found"))));
}

/// A site that couldn't be reached reads as that through whatever context
/// it's given, whatever language the system gives its reason in, and one
/// that answered doesn't (fetch.rs `is_offline`: "Whether `e` is a site that
/// couldn't be reached").
#[test]
fn a_site_out_of_reach_is_told_from_one_that_refuses() {
    let read = |said: &str| is_offline(&anyhow::anyhow!("{}", clean_error(said)).context("download"));
    let unresolved = "Failed to resolve 'www.youtube.com' ([Errno -3] Temporary failure in name resolution)";
    let refused =
        "Failed to establish a new connection: [WinError 10061] Es konnte keine Verbindung hergestellt werden";
    assert!(read(&format!("ERROR: [youtube] abc: Unable to download API page: {unresolved}")));
    assert!(read(&format!("ERROR: [download] Got error: {refused}. Giving up after 10 retries")));
    assert!(!read("ERROR: [youtube] abc: HTTP Error 403: Forbidden"));
    assert!(!read("ERROR: [youtube] abc: Private video. Sign in"));
}

/// A download that fills the disk fails as anything else the disk has no
/// room for, whatever language the system says it in, and one the site
/// fails doesn't (fetch.rs `failed`: "the system's own error if the disk is
/// full, which the download can wait out").
#[test]
fn a_download_that_fills_the_disk_is_told_from_one_the_site_fails() {
    use crate::db::{Unsaved, unsaved};
    let site = Site::new("fetch-disk-full");
    probe(&site.yt_dlp, site.url, &site.info, &AtomicBool::new(false)).unwrap();
    site.fake.fills_the_disk();
    let e = site.download().unwrap_err();
    assert_eq!(unsaved(&e), Some(Unsaved::Full), "{e:#}");
    let read = |said: &str| unsaved(&failed(&["[download] Resuming".into(), said.into()]).context("download"));
    assert_eq!(
        read("ERROR: [WinError 112] Es steht nicht genug Speicherplatz auf dem Datenträger zur Verfügung"),
        Some(Unsaved::Full)
    );
    assert_eq!(read("WARNING: Unable to write cache: [Errno 28] No space left on device"), None);
    assert_eq!(read("ERROR: [youtube] abc: HTTP Error 403: Forbidden"), None);
}

/// The test video's link on a fake yt-dlp, its details looked up, and
/// where its download goes.
struct Site {
    fake: crate::testkit::YtDlp,
    yt_dlp: YtDlp,
    url: &'static str,
    info: PathBuf,
    out: PathBuf,
    _dir: TempDir,
}

impl Site {
    fn new(name: &str) -> Self {
        let dir = TempDir::new(name);
        let fake = crate::testkit::YtDlp::at(dir.join("bin/yt-dlp"));
        let url = "https://www.youtube.com/watch?v=noa29qsTc4g";
        fake.serves(yt_dlp::details("youtube", "noa29qsTc4g", url, "The test video", 70.0));
        let yt_dlp = YtDlp { path: fake.path().into(), js_runtime: None, cache: None };
        let (info, out) = (dir.join("info.json"), dir.join("audio"));
        Site { fake, yt_dlp, url, info, out, _dir: dir }
    }

    fn download(&self) -> Result<PathBuf> {
        download_or_reprobe(
            &self.yt_dlp,
            self.url,
            &self.info,
            &self.out,
            Wanted::Audio,
            &AtomicBool::new(false),
            |_| {},
        )
    }
}

/// A few seconds without a network don't fail a download: yt-dlp is told to
/// wait before it asks again (fetch.rs `RETRY_SLEEP`: "told nothing it asks
/// them all at once, so a few seconds without a network failed a download").
#[test]
fn a_download_holds_through_a_moment_without_a_network() {
    let site = Site::new("fetch-drops-out");
    probe(&site.yt_dlp, site.url, &site.info, &AtomicBool::new(false)).unwrap();
    site.fake.drops_out();
    let file = site.download().unwrap();
    assert_eq!(Media::read(&file).unwrap().cut_from, Some((site.url.to_string(), 0.0)));
}

/// A download the site refused is tried again from a fresh look-up before
/// it's reported: the details looked up before are of a session the site
/// has soured on (here, a link of their own it refuses), and the new
/// look-up's download comes in (CHANGELOG.md, 0.1.3: "A YouTube download
/// that the site refused is tried again from a fresh lookup before it's
/// reported"; fetch.rs `download_or_reprobe`: "probing `url` again (into
/// `info_path`) and trying once more if the site refuses").
#[test]
fn a_download_the_site_refused_is_tried_again_from_a_fresh_lookup() {
    let site = Site::new("fetch-reprobe");
    let soured = format!("{}&session=soured", site.url);
    let looked_up = yt_dlp::details("youtube", "noa29qsTc4g", &soured, "The test video", 70.0);
    fs::write(&site.info, looked_up.to_string()).unwrap();
    site.fake.refuses(&soured);
    let file = site.download().unwrap();
    assert_eq!(Media::read(&file).unwrap().cut_from, Some((site.url.to_string(), 0.0)));
}

/// A section's too, though it's ffmpeg the site refused, not yt-dlp; and one
/// refused by the new look-up's link as well says so (fetch.rs `REFUSED`).
#[test]
fn a_section_the_site_refused_is_tried_again_from_a_fresh_lookup() {
    let site = Site::new("fetch-section-reprobe");
    let soured = format!("{}&session=soured", site.url);
    site.fake.refuses(&soured);
    let ffmpeg = Ffmpeg::at(site.out.with_file_name("ffmpeg"));
    let ask = || {
        let looked_up = yt_dlp::details("youtube", "noa29qsTc4g", &soured, "The test video", 70.0);
        fs::write(&site.info, looked_up.to_string()).unwrap();
        let (start, end) = (10.0, 40.0);
        let wanted = Wanted::Section {
            selector: "b",
            ffmpeg: ffmpeg.path(),
            start,
            end,
            to_end: false,
            matroska: true,
            sound_only: false,
        };
        let no = AtomicBool::new(false);
        download_or_reprobe(&site.yt_dlp, site.url, &site.info, &site.out, wanted, &no, |_| {})
    };
    let file = ask().unwrap();
    assert_eq!(Media::read(&file).unwrap().cut_from, Some((site.url.to_string(), 10.0)));
    fs::remove_file(file).unwrap();
    site.fake.refuses(site.url);
    assert_eq!(ask().unwrap_err().to_string(), REFUSED);
}

/// The test video served in 24 pieces, as Twitch and Kick serve theirs, its
/// details looked up.
fn in_pieces(name: &str) -> Site {
    let site = Site::new(name);
    probe(&site.yt_dlp, site.url, &site.info, &AtomicBool::new(false)).unwrap();
    site.fake.serves_pieces(site.url, 24);
    site
}

/// A file with `pieces` in it, as the fake yt-dlp joins them.
fn joined(pieces: impl IntoIterator<Item = u32>) -> String {
    pieces.into_iter().map(yt_dlp::piece).collect()
}

/// A piece the site refuses for a moment is asked for again, so nothing's
/// missing from the middle of the file, whose length wouldn't show it
/// (fetch.rs `download`: "Returns the path of the downloaded file, which is
/// all of it").
#[test]
fn a_piece_refused_for_a_moment_is_not_left_out() {
    for error in ["HTTP Error 404: Not Found", "HTTP Error 503: Service Unavailable"] {
        let site = in_pieces("fetch-piece");
        site.fake.loses_pieces(site.url, 7..=7, 1, error);
        assert_eq!(fs::read_to_string(site.download().unwrap()).unwrap(), joined(1..=24), "{error}");
    }
}

/// A download whose site stops answering partway fails, and carries on from
/// there when asked again: what was in by then isn't taken for all of it
/// (fetch.rs `download`: "a whole download that comes in pieces fails at the
/// first it can't get" and "An interrupted download resumes").
#[test]
fn a_download_cut_off_partway_fails_and_is_carried_on() {
    let dropped = "('Connection aborted.', RemoteDisconnected('Remote end closed connection without response'))";
    for (error, says) in [
        (dropped, "Couldn't connect. Check your internet connection and try again."),
        ("HTTP Error 503: Service Unavailable", "The site is having problems right now. Try again later."),
        ("HTTP Error 429: Too Many Requests", "The site is limiting downloads right now. Try again in a little while."),
    ] {
        let site = in_pieces("fetch-cut");
        site.fake.loses_pieces(site.url, 12..=24, 1, error);
        assert_eq!(site.download().unwrap_err().to_string(), says);
        let part = site.out.with_file_name("audio.m4a.part");
        assert_eq!(fs::read_to_string(&part).unwrap(), joined(1..=11), "what's in stays, to carry on from");
        // Asked again, it goes on from there: the pieces in aren't fetched anew.
        fs::write(&part, format!("carried on\n{}", joined(2..=11))).unwrap();
        let file = fs::read_to_string(site.download().unwrap()).unwrap();
        assert_eq!(file, format!("carried on\n{}", joined(2..=24)), "{error}");
    }
}

/// Addresses the site takes back partway are looked up again, and the
/// download goes on from where it was (fetch.rs `download_or_reprobe`:
/// "probing `url` again (into `info_path`) and trying once more if the site
/// refuses").
#[test]
fn a_download_whose_addresses_ran_out_goes_on_with_new_ones() {
    let site = in_pieces("fetch-ran-out");
    site.fake.loses_pieces(site.url, 12..=24, 1, "HTTP Error 403: Forbidden");
    assert_eq!(fs::read_to_string(site.download().unwrap()).unwrap(), joined(1..=24));
}

/// A piece refused as the addresses run out is got with new ones, not taken
/// for one the site hasn't got (fetch.rs `download_with`: "A piece refused
/// then may be one whose address has run out, so it isn't gone past"). Those
/// it refuses with new ones too are (pieces.rs `Lacking`: "some answer so for
/// one they haven't got").
#[test]
fn a_piece_refused_as_the_addresses_ran_out_is_got_with_new_ones() {
    let refused = "HTTP Error 403: Forbidden";
    let site = in_pieces("fetch-piece-ran-out");
    // What was looked up first: 7 asked for once more just as they run out, 8 to 13 in before.
    let old = format!("{}&session=soured", site.url);
    fs::write(&site.info, yt_dlp::details("youtube", "noa29qsTc4g", &old, "The test video", 70.0).to_string()).unwrap();
    site.fake.serves_pieces(&old, 24);
    site.fake.loses_pieces(&old, 7..=7, 99, refused);
    site.fake.loses_pieces(&old, 14..=24, 99, refused);
    assert_eq!(fs::read_to_string(site.download().unwrap()).unwrap(), joined(1..=24));
    let site = in_pieces("fetch-refused-lacking");
    for pieces in [9..=11, 24..=24] {
        site.fake.loses_pieces(site.url, pieces, 99, refused);
    }
    let all_there_is = (1..=23).filter(|n| !(9..=11).contains(n));
    assert_eq!(fs::read_to_string(site.download().unwrap()).unwrap(), joined(all_there_is));
}

/// Pieces the site doesn't have, though it gives the ones after them, don't
/// keep the rest from coming in, nor does the last one (fetch.rs `download`:
/// "unless that's one the site hasn't got"). Without its first, nothing does.
#[test]
fn pieces_the_site_has_not_got_are_gone_past() {
    let gone = "HTTP Error 404: Not Found";
    let site = in_pieces("fetch-lacking");
    for pieces in [3..=3, 9..=11, 24..=24] {
        site.fake.loses_pieces(site.url, pieces, 99, gone);
    }
    let all_there_is = (1..=23).filter(|n| *n != 3 && !(9..=11).contains(n));
    assert_eq!(fs::read_to_string(site.download().unwrap()).unwrap(), joined(all_there_is));
    let site = in_pieces("fetch-lacking-first");
    site.fake.loses_pieces(site.url, 1..=1, 99, gone);
    assert!(site.download().is_err());
}

/// Seconds 10 to 40 of the test video, as an edit asks for a stretch.
fn ten_to_forty(ffmpeg: &Path) -> Wanted<'_> {
    let (start, end) = (10.0, 40.0);
    Wanted::Section { selector: "b", ffmpeg, start, end, to_end: false, matroska: true, sound_only: false }
}

/// Those, downloaded as they were looked up just now.
fn section(site: &Site) -> Result<PathBuf> {
    let ffmpeg = Ffmpeg::at(site.out.with_file_name("ffmpeg"));
    let wanted = ten_to_forty(ffmpeg.path());
    probe(&site.yt_dlp, site.url, &site.info, &AtomicBool::new(false))?;
    download(&site.yt_dlp, &site.info, &site.out, wanted, &AtomicBool::new(false), |_| {})
}

/// What ffmpeg says of a connection closed partway through a piece.
const CLOSED: &str = "Stream ends prematurely at 200000, should be 513052";

/// A section whose download breaks off partway isn't taken as whole, though
/// ffmpeg and yt-dlp end well: it's downloaded again (fetch.rs `download`:
/// "a section that comes in with some missing").
#[test]
fn a_section_that_breaks_off_partway_is_downloaded_again() {
    let site = Site::new("fetch-section-cut");
    site.fake.cuts_sections(12.0, CLOSED);
    assert_eq!(Media::read(&section(&site).unwrap()).unwrap().duration, 30.0);
}

/// One whose connection breaks in the middle of a frame of sound, which
/// ffmpeg ends at with an error, is downloaded again too; broken off so each
/// time, it fails and says so (section.rs `Heard::cut_off`: "ffmpeg can end
/// with an error then").
#[test]
fn a_section_that_breaks_off_with_an_error_is_downloaded_again() {
    let site = Site::new("fetch-section-frame");
    for breaks in ["IO error: Connection reset by peer", CLOSED] {
        site.fake.breaks_sections(breaks);
        assert_eq!(Media::read(&section(&site).unwrap()).unwrap().duration, 30.0, "{breaks}");
        fs::remove_file(site.out.with_extension("mkv")).unwrap();
        site.fake.breaks_sections(breaks);
        site.fake.breaks_sections(breaks);
        assert_eq!(section(&site).unwrap_err().to_string(), CUT_OFF, "{breaks}");
    }
}

/// One whose connection broke with a piece coming in, no use however it ends,
/// is stopped there, not downloaded to its end first (section.rs
/// `Heard::broke_off`: "so this section won't be used, however much more
/// comes").
#[test]
fn a_section_is_stopped_where_its_connection_broke() {
    let site = std::sync::Arc::new(Site::new("fetch-section-stopped"));
    let rest = crate::testkit::Gate::new();
    site.fake.cuts_sections(30.0, "IO error: Connection reset by peer");
    site.fake.holds(&rest);
    let asked = site.clone();
    let downloading = std::thread::spawn(move || Media::read(&section(&asked).unwrap()).unwrap().duration);
    rest.reached();
    // The rest of the first never comes; the next isn't held.
    site.fake.holds(&crate::testkit::Gate::opened());
    eventually("it's in", || downloading.is_finished());
    assert_eq!(downloading.join().unwrap(), 30.0);
}

/// One that breaks off each time fails, leaving nothing that would be used
/// as it is the next time (fetch.rs `download`: "then fails").
#[test]
fn a_section_that_breaks_off_each_time_fails() {
    let site = Site::new("fetch-section-cuts");
    site.fake.cuts_sections(12.0, "IO error: Connection timed out");
    site.fake.cuts_sections(12.0, "IO error: Connection timed out");
    assert_eq!(section(&site).unwrap_err().to_string(), CUT_OFF);
    let left: Vec<_> = fs::read_dir(site.out.parent().unwrap()).unwrap().flatten().map(|e| e.file_name()).collect();
    assert!(!left.iter().any(|name| name.to_string_lossy().starts_with("audio.")), "{left:?}");
    assert_eq!(Media::read(&section(&site).unwrap()).unwrap().duration, 30.0, "asked again, with the site well");
}

/// One the site answers partway with an error, each time, says which
/// (fetch.rs `friendly`), and 403 has it looked up again.
#[test]
fn a_section_refused_partway_says_so() {
    let site = Site::new("fetch-section-refused");
    let lines = |of: &str| format!("HTTP error {of}\nSegment 6 of playlist 0 failed too many times, skipping");
    for (error, says) in [
        ("403 Forbidden", REFUSED),
        ("503 Service Unavailable", "The site is having problems right now. Try again later."),
    ] {
        site.fake.cuts_sections(12.0, &lines(error));
        site.fake.cuts_sections(18.0, &format!("{}\nStream ends prematurely at 1, should be 2", lines(error)));
        assert_eq!(section(&site).unwrap_err().to_string(), says);
    }
}

/// One whose connection goes quiet partway doesn't wait for it for good, with
/// all other footage waiting behind it (section.rs `OPTIONS`: "to wait at most
/// half a minute"): it's downloaded again.
#[test]
fn a_section_whose_connection_goes_quiet_is_downloaded_again() {
    let site = Site::new("fetch-section-quiet");
    site.fake.cuts_sections(12.0, "IO error: Connection timed out");
    let downloading = std::thread::spawn(move || Media::read(&section(&site).unwrap()).unwrap().duration);
    eventually("it's in", || downloading.is_finished());
    assert_eq!(downloading.join().unwrap(), 30.0);
}

/// One that lacks the same piece again is as the site has it, and is used:
/// it isn't downloaded over and over (fetch.rs `download`: "unless that's how
/// the site has it").
#[test]
fn a_section_lacking_what_the_site_has_not_got_is_used() {
    let site = Site::new("fetch-section-lacking");
    let skips = "Failed to open segment 6 of playlist 0\nSegment 6 of playlist 0 failed too many times, skipping";
    site.fake.cuts_sections(30.0, skips);
    site.fake.cuts_sections(30.0, skips);
    site.fake.cuts_sections(1.0, "never got to");
    assert_eq!(Media::read(&section(&site).unwrap()).unwrap().duration, 30.0);
}

/// So is one that ends early because the site hasn't got the VOD's last
/// piece, and says so (section.rs `Missing::is_the_sites`: "the site must have
/// said there's none").
#[test]
fn a_section_whose_last_piece_the_site_has_not_got_is_used() {
    let site = Site::new("fetch-section-last");
    let gone = "HTTP error 404 Not Found\nFailed to open segment 23 of playlist 0\n\
                Segment 23 of playlist 0 failed too many times, skipping";
    site.fake.cuts_sections(20.0, gone);
    site.fake.cuts_sections(20.0, gone);
    assert_eq!(Media::read(&section(&site).unwrap()).unwrap().duration, 20.0);
}

/// So is one whose last piece the site refuses, as some do for one they
/// haven't got (section.rs `Heard::refused`), but only with addresses looked
/// up just now: with those from a while ago they may have run out, and the
/// piece is got with new ones (`Missing::is_the_sites`: "that says so only
/// with addresses looked up just now").
#[test]
fn a_section_whose_last_piece_the_site_refuses_is_used_once_looked_up_again() {
    let site = Site::new("fetch-section-last-refused");
    let old = format!("{}&session=soured", site.url);
    let refused = "HTTP error 403 Forbidden\nFailed to open segment 23 of playlist 0\n\
                   Segment 23 of playlist 0 failed too many times, skipping";
    let ffmpeg = Ffmpeg::at(site.out.with_file_name("ffmpeg"));
    for (goes, long) in [(4, 20.0), (2, 30.0)] {
        let looked_up = yt_dlp::details("youtube", "noa29qsTc4g", &old, "The test video", 70.0);
        fs::write(&site.info, looked_up.to_string()).unwrap();
        (0..goes).for_each(|_| site.fake.cuts_sections(20.0, refused));
        let (wanted, no) = (ten_to_forty(ffmpeg.path()), AtomicBool::new(false));
        let file = download_or_reprobe(&site.yt_dlp, site.url, &site.info, &site.out, wanted, &no, |_| {}).unwrap();
        let media = Media::read(&file).unwrap();
        assert_eq!(
            (media.duration, media.cut_from),
            (long, Some((site.url.to_string(), 10.0))),
            "refused {goes} times"
        );
        fs::remove_file(file).unwrap();
    }
}

/// A link among a download's files, or where its details are kept (a library
/// brought from elsewhere can hold one), is taken away, never written
/// through, while a part left by an earlier try stays to be carried on from
/// (fetch.rs `download`: "A link among its files is taken away first, never
/// written through."; fresh.rs, `write` and `clear_links`).
#[test]
fn a_link_among_a_download_s_files_is_not_written_through() {
    let site = Site::new("fetch-link");
    let theirs = crate::testkit::Theirs::new();
    let beside = |name: &str| site.out.with_file_name(name);
    let links = [site.info.clone(), beside("audio.m4a.part"), beside("audio.m4a.part-Frag1"), beside("audio.webm")];
    for at in &links {
        if !theirs.linked_at(at) {
            return;
        }
    }
    // Not this download's: another's file, which only begins as its do.
    assert!(theirs.linked_at(&beside("audiobook.m4a")));
    fs::write(beside("audio.f251.webm.part"), b"half").unwrap();
    probe(&site.yt_dlp, site.url, &site.info, &AtomicBool::new(false)).unwrap();
    theirs.untouched();
    let file = site.download().unwrap();
    theirs.untouched();
    assert!(Media::read(&file).is_some() && !file.is_symlink());
    assert!(links.iter().all(|at| !at.is_symlink()), "a link was left for yt-dlp to write through");
    assert!(beside("audiobook.m4a").is_symlink(), "another's file went");
    assert_eq!(fs::read(beside("audio.f251.webm.part")).unwrap(), b"half", "the part to carry on from");
}

/// A download is on the disk whole by the time it's said to be there, so a
/// power cut soon after leaves it so (fetch.rs `download_or_reprobe`: "The
/// file is on the disk itself, whole").
#[test]
fn a_finished_download_is_whole_after_a_power_cut() {
    let library = Library::new();
    let site = Site { out: library.paths.work().join("audio"), ..Site::new("fetch-power-cut") };
    probe(&site.yt_dlp, site.url, &site.info, &AtomicBool::new(false)).unwrap();
    let cut = PowerCut::coming(&library.paths);
    let file = site.download().unwrap();
    cut.reaches(&file);
    assert!(Media::read(&file).is_some(), "said to be there, but not on the disk");
}

/// A download the site refuses again is reported as refused, saying an
/// update of the video downloader often fixes it (fetch.rs `REFUSED`:
/// "yt-dlp got an HTTP 403 for the media", and "Updating the video
/// downloader in Settings often fixes this.").
#[test]
fn a_download_refused_again_is_reported_as_refused() {
    let site = Site::new("fetch-refused");
    probe(&site.yt_dlp, site.url, &site.info, &AtomicBool::new(false)).unwrap();
    site.fake.refuses(site.url);
    let e = site.download().unwrap_err();
    assert!(is_refused(&e));
    assert_eq!(e.to_string(), REFUSED);
}

/// A section isn't downloaded with an ffmpeg that takes any server for the
/// site it asked, as versions before 9 do, and why is said (fetch.rs
/// `download`: "yt-dlp checks who it reads from; the ffmpeg it hands a
/// section to may not"). VODscribe's own is taken unasked (tools.rs
/// `may_read_links`: "VODscribe's own, which checks who it reads from, and
/// isn't asked").
#[test]
fn a_section_is_not_downloaded_with_an_ffmpeg_that_checks_no_certificates() {
    let site = Site::new("fetch-unchecked");
    probe(&site.yt_dlp, site.url, &site.info, &AtomicBool::new(false)).unwrap();
    let bin = site.out.parent().unwrap();
    let ffmpeg = Ffmpeg::at(crate::deps::managed_path(bin, "ffmpeg"));
    let download = |yt_dlp: &YtDlp| {
        let wanted = Wanted::Section {
            selector: "b",
            ffmpeg: ffmpeg.path(),
            start: 10.0,
            end: 40.0,
            to_end: false,
            matroska: true,
            sound_only: false,
        };
        download(yt_dlp, &site.info, &site.out, wanted, &AtomicBool::new(false), |_| {})
    };
    assert_eq!(Media::read(&download(&site.yt_dlp).unwrap()).unwrap().duration, 30.0);
    ffmpeg.trusts_anyone();
    let error = download(&site.yt_dlp).unwrap_err().to_string();
    assert!(error.contains("doesn't check that video comes from the site it asked"), "{error}");
    let beside_it = YtDlp { cache: Some(tools::yt_dlp_cache(bin)), ..site.yt_dlp.clone() };
    assert!(download(&beside_it).is_ok(), "VODscribe's own was asked");
}

/// What yt-dlp is given to download `wanted` with.
fn given(wanted: Wanted) -> Vec<String> {
    let dir = TempDir::new("fetch-given");
    let (tx, given) = mpsc::channel();
    let fake = crate::testkit::tools::fake(dir.join("yt-dlp"), move |run| {
        let _ = tx.send(run.args());
        1
    });
    let yt_dlp = YtDlp { path: fake.path().into(), js_runtime: None, cache: None };
    let ended = download(&yt_dlp, &dir.join("info"), &dir.join("out"), wanted, &AtomicBool::new(false), |_| {});
    assert!(ended.is_err(), "it exits with 1");
    given.recv().unwrap()
}

/// The protocols the ffmpeg that yt-dlp downloads `wanted` with may read, if
/// it's told.
fn may_read(wanted: Wanted) -> Option<String> {
    let args = given(wanted);
    let ffmpegs = args.windows(2).find(|a| a[0] == "--downloader-args" && a[1].starts_with("ffmpeg_i:"))?;
    ffmpegs[1].split(' ').skip_while(|a| !a.ends_with("-protocol_whitelist")).nth(1).map(str::to_string)
}

/// The ffmpeg that reads what a site sends may use none of the decoders only
/// a person's own files have (fetch.rs `ffmpeg_reading_files`, tools.rs
/// `FFMPEG_AUDIO`: "of what a site sends").
#[test]
fn a_sites_download_is_read_without_older_recorders_decoders() {
    let dir = TempDir::new("fetch-decoders");
    let fake = Ffmpeg::at(dir.join("ffmpeg"));
    let ffmpeg = fake.path();
    let section = Wanted::Section {
        selector: "b",
        ffmpeg,
        start: 10.0,
        end: 40.0,
        to_end: false,
        matroska: true,
        sound_only: false,
    };
    for wanted in [Wanted::Audio, Wanted::Video { selector: "b", ffmpeg }, section] {
        let args = given(wanted);
        let told: Vec<&String> = args.iter().filter(|a| a.contains("-codec_whitelist")).collect();
        assert!(!told.is_empty(), "{args:?}");
        for told in told {
            for decoder in ["adpcm", "gsm", "speex"] {
                assert!(!told.contains(decoder), "{decoder}: {told}");
            }
        }
    }
}

/// The ffmpeg yt-dlp hands a stream to (some encrypted HLS is, though it's
/// told to fetch HLS itself) follows a playlist to no file here and to no
/// address over plain http (`crypto` opens what it wraps by the same list).
/// It fetches nothing at all if it checks no certificates, or for the sound
/// alone, where it's any yt-dlp finds (fetch.rs `ffmpeg_reading_links`,
/// `ffmpeg_reading_files`).
#[test]
fn the_ffmpeg_yt_dlp_downloads_with_reads_only_https() {
    let dir = TempDir::new("fetch-may-read-ffmpeg");
    let ffmpeg = Ffmpeg::at(dir.join("ffmpeg"));
    let section = Wanted::Section {
        selector: "b",
        ffmpeg: ffmpeg.path(),
        start: 10.0,
        end: 40.0,
        to_end: false,
        matroska: true,
        sound_only: false,
    };
    let video = Wanted::Video { selector: "b", ffmpeg: ffmpeg.path() };
    assert_eq!(may_read(section).as_deref(), Some("https,tls,tcp,crypto"));
    assert_eq!(may_read(video).as_deref(), Some("https,tls,tcp,crypto"));
    assert_eq!(may_read(Wanted::Audio).as_deref(), Some("file"));
    ffmpeg.trusts_anyone();
    assert_eq!(may_read(video).as_deref(), Some("file"));
}

/// A section's 0 is its start: what ffmpeg read before it, from the keyframe
/// before, is dropped. But one from the VOD's start drops nothing, which would
/// cost it its first picture; and one for its sound has no picture (fetch.rs
/// `download`: "so the file's 0 wouldn't be `start`", "From the VOD's start
/// there's nothing before to drop", "Sound only: the picture isn't written").
#[test]
fn a_section_is_written_from_its_start_and_for_its_sound_without_the_picture() {
    let dir = TempDir::new("fetch-written");
    let ffmpeg = Ffmpeg::at(dir.join("ffmpeg"));
    for (start, sound_only, told) in [
        (10.0, true, "ffmpeg_o:-ss 0 -f matroska -vn"),
        (10.0, false, "ffmpeg_o:-ss 0 -f matroska"),
        (0.0, true, "ffmpeg_o:-f matroska -vn"),
        (0.0, false, "ffmpeg_o:-f matroska"),
    ] {
        let wanted = Wanted::Section {
            selector: "b",
            ffmpeg: ffmpeg.path(),
            start,
            end: 40.0,
            to_end: false,
            matroska: true,
            sound_only,
        };
        let args = given(wanted);
        assert_eq!(args.iter().find(|a| a.starts_with("ffmpeg_o:")).map(String::as_str), Some(told), "from {start}");
    }
}

/// Behind a proxy, ffmpeg reaches a section's https stream with a protocol of
/// its own, which it's allowed there and nowhere else (fetch.rs
/// `section_protocols`: "That only there: a playlist can name it too").
#[test]
fn a_section_is_read_through_a_proxy_only_where_there_is_one() {
    assert_eq!(section_protocols(Some("http://proxy.example:3128".as_ref())), "https,tls,tcp,crypto,httpproxy");
    assert_eq!(section_protocols(Some("".as_ref())), "https,tls,tcp,crypto");
    assert_eq!(section_protocols(None), "https,tls,tcp,crypto");
}

/// A stream ffmpeg downloads goes through the proxy yt-dlp's own downloads
/// do, or isn't downloaded: never past one ffmpeg can't use (fetch.rs
/// `stream_proxy`).
#[test]
fn a_section_never_goes_past_the_computers_proxy() {
    /// The proxy found with the environment `set`, and what ffmpeg is given
    /// as `http_proxy` and `no_proxy`.
    fn ask(set: &[(&str, &str)]) -> (Result<Option<OsString>>, [Option<String>; 2]) {
        let mut cmd = Command::new("yt-dlp");
        let var = |name: &str| set.iter().find(|(n, _)| *n == name).map(|(_, v)| v.into());
        let proxy = stream_proxy(&mut cmd, var);
        let given = |name: &str| cmd.get_envs().find(|(n, _)| *n == name)?.1?.to_str().map(str::to_string);
        (proxy, ["http_proxy", "no_proxy"].map(given))
    }
    let through = |set: &[(&str, &str)]| {
        let (proxy, given) = ask(set);
        assert_eq!(proxy.unwrap(), given[0].as_ref().map(OsString::from), "{set:?}");
        given
    };
    let http = "http://proxy.example:3128";
    assert_eq!(through(&[]), [None, None]);
    for name in ["https_proxy", "HTTPS_PROXY", "http_proxy", "HTTP_PROXY", "all_proxy", "ALL_PROXY"] {
        assert_eq!(through(&[(name, http)])[0].as_deref(), Some(http), "{name}");
    }
    assert_eq!(through(&[("https_proxy", "proxy.example:3128")])[0].as_deref(), Some(http), "a proxy without a scheme");
    // Several, as proxy tools set them: the one for https.
    let all =
        [("all_proxy", "socks5://proxy.example:1080"), ("https_proxy", http), ("http_proxy", "http://other.example")];
    assert_eq!(through(&all)[0].as_deref(), Some(http));
    // None for https: the one for http, as yt-dlp does.
    let two = [("ALL_PROXY", "socks5://proxy.example:1080"), ("HTTP_PROXY", http)];
    assert_eq!(through(&two)[0].as_deref(), Some(http));
    assert_eq!(through(&[("https_proxy", ""), ("HTTPS_PROXY", http)])[0], None, "taken away again");
    // Sites reached without it.
    let some = through(&[("https_proxy", http), ("NO_PROXY", "intranet.example")]);
    assert_eq!(some.map(|v| v.unwrap()), [http, "intranet.example"]);
    assert_eq!(through(&[("ALL_PROXY", "socks5://proxy.example:1080"), ("NO_PROXY", "*")]), [None, Some("*".into())]);
    for other in ["socks5://proxy.example:1080", "https://proxy.example:3128"] {
        let (proxy, given) = ask(&[("ALL_PROXY", other)]);
        assert_eq!(proxy.unwrap_err().to_string(), PROXY_NOT_HTTP);
        assert_eq!(given[0], None);
    }
}

/// A download failing for anything but a refusal is reported as it is,
/// with no new look-up (fetch.rs `download_or_reprobe`: "trying once more if the site
/// refuses"). Here the details looked up before can't be read.
#[test]
fn a_download_failing_otherwise_is_reported_without_a_new_lookup() {
    let site = Site::new("fetch-not-refused");
    fs::write(&site.info, "not yt-dlp's details").unwrap();
    let e = site.download().unwrap_err();
    assert!(!is_refused(&e), "{e:#}");
    assert_eq!(fs::read_to_string(&site.info).unwrap(), "not yt-dlp's details", "looked up again");
}

/// A link the video downloader doesn't know is said so in plain words, and
/// nothing is kept of it (e2e add-link-error.mjs: "A link VODscribe can't
/// use: an error under the box, and nothing added."; fetch.rs `clean_error`: "a
/// plain sentence for the common failures").
#[test]
fn a_link_the_video_downloader_does_not_know_says_so() {
    let site = Site::new("fetch-unknown-link");
    let e = probe(&site.yt_dlp, "https://example.com/not-a-vod", &site.info, &AtomicBool::new(false)).unwrap_err();
    assert_eq!(
        e.to_string(),
        "VODscribe can't use that link: it isn't a site the video downloader knows. Paste a link to a video page."
    );
    assert!(!site.info.exists());
}

#[test]
fn info_parsing() {
    assert!(parse_info(&json!({"_type": "playlist"})).is_err());
}

#[test]
fn finds_the_finished_download_without_its_printed_path() {
    let dir = crate::TempDir::new("finished");
    let stem = dir.join("12");
    for name in ["12.info.json", "12.m4a.part", "123.m4a", "12.f251.webm"] {
        std::fs::write(dir.join(name), b"x").unwrap();
    }
    assert_eq!(finished_file(&stem), None, "nothing finished yet");
    std::fs::write(dir.join("12.m4a"), b"x").unwrap();
    assert_eq!(finished_file(&stem), Some(dir.join("12.m4a")));
    std::fs::write(dir.join("12.webm"), b"x").unwrap();
    assert_eq!(finished_file(&stem), None, "two candidates: don't guess");
}

/// A download that lost a piece says it was cut off, not that a file of the app's is missing; one that failed once for
/// each of its pieces says so once (what yt-dlp 2026.08.19 said of a playlist whose later pieces got a 404, then of one
/// whose server closed each connection).
#[test]
fn a_download_that_lost_its_pieces_says_so_once() {
    let missing = "ERROR: Unable to download video: [Errno 2] No such file or directory: '/tmp/work/71.mp4.part-Frag9'";
    assert_eq!(clean_error(missing), CUT_OFF);
    let piece = "ERROR: [download] Got error: ('Connection aborted.', RemoteDisconnected('Remote end closed \
                 connection without response')). Giving up after 10 retries\n";
    assert_eq!(clean_error(&format!("{}{missing}", piece.repeat(450))), NO_CONNECTION);
    let odd = "ERROR: [download] Got error: Something odd. Giving up after 10 retries\n";
    assert_eq!(
        clean_error(&odd.repeat(450)),
        "Couldn't get this video: Got error: Something odd. Giving up after 10 retries"
    );
}

#[test]
fn errors_read_as_plain_sentences() {
    assert_eq!(
        clean_error("[info] x\nERROR: [youtube] abc123: Video unavailable\nmore"),
        "That video isn't available. It may have been deleted or made private."
    );
    assert_eq!(clean_error("ERROR: [youtube] abc: Private video. Sign in"), "That video is private.");
    let hint = " Use --cookies-from-browser or --cookies for the authentication.";
    assert_eq!(
        clean_error(&format!("ERROR: [youtube] abc: Private video. Sign in if you've been granted access.{hint}")),
        "That video is private."
    );
    assert!(
        clean_error(&format!("ERROR: [youtube] abc: Sign in to confirm your age.{hint}")).contains("age-restricted")
    );
    assert_eq!(
        clean_error("ERROR: [twitch:vod] v12: Something odd happened"),
        "Couldn't get this video: Something odd happened"
    );
    assert_eq!(clean_error("one\ntwo\nthree\nfour\n"), "Couldn't get this video: two\nthree\nfour");
    // A video id containing "404" isn't a 404, and the format error still reads
    // right, whichever was asked for: the sound, the picture or both.
    assert_eq!(
        clean_error("ERROR: [twitch:vod] v2404123: Requested format is not available"),
        "The site has no form of that video VODscribe can download."
    );
    // A chat's download isn't the video's (chat.rs).
    assert_eq!(clean_error_of("chat", "ERROR: [youtube] x: Something odd"), "Couldn't get this chat: Something odd");
    assert!(clean_error("ERROR: [youtube] x: HTTP Error 503: Service Unavailable").contains("having problems"));
    assert!(
        clean_error("ERROR: [youtube] x: Unable to download webpage: HTTP Error 429: Too Many Requests")
            .contains("limiting")
    );
    assert!(clean_error("ERROR: [youtube] x: HTTP Error 403: Forbidden").contains("refused"));
    assert!(clean_error("ERROR: No suitable extractor found for URL https://example.com/").contains("isn't a site"));
    assert!(
        clean_error("ERROR: [vimeo] 76979871: The web client only works when logged-in. Use --cookies, …")
            .contains("signed in")
    );
    assert!(clean_error("yt-dlp: error: no such option: --no-plugin-dirs").contains("out of date"));
    assert!(
        clean_error("ERROR: [youtube] x: Sign in to confirm you're not a bot. Use --cookies-from-browser")
            .contains("not a bot")
    );
    // Only a leading tag is stripped.
    assert_eq!(
        clean_error("ERROR: unable to open for writing: [Errno 28] No space left on device"),
        "Couldn't get this video: unable to open for writing: [Errno 28] No space left on device"
    );
}

#[test]
fn progress_parsing() {
    assert_eq!(parse_progress(" 50 100 NA NA NA"), Some(0.5));
    assert_eq!(parse_progress(" 50 NA 200 NA NA"), Some(0.25));
    assert_eq!(parse_progress(" 50 NA NA 3 12"), Some(0.25));
    assert_eq!(parse_progress(" NA NA NA NA NA"), None);
}

/// A link's lookup stops when canceled, promptly, while yt-dlp hasn't
/// answered (fetch.rs `probe`: "`cancel` stops it (yt-dlp can take a while
/// to look a link up)").
#[test]
fn a_lookup_stops_when_canceled() {
    let dir = TempDir::new("probe-cancel");
    let fake = crate::testkit::YtDlp::at(dir.join("yt-dlp"));
    let looking = crate::testkit::Gate::new();
    fake.holds_details(&looking);
    let yt_dlp = YtDlp { path: fake.path().into(), js_runtime: None, cache: None };
    let cancel = AtomicBool::new(false);
    std::thread::scope(|s| {
        let probing = s.spawn(|| probe(&yt_dlp, "https://example.com/v/1", &dir.join("info.json"), &cancel));
        looking.reached();
        let canceled = std::time::Instant::now();
        cancel.store(true, Ordering::Relaxed);
        let result = probing.join().unwrap();
        assert!(result.is_err_and(|e| crate::is_canceled(&e)));
        assert!(canceled.elapsed() < std::time::Duration::from_secs(1), "{:?} after the cancel", canceled.elapsed());
    });
}

/// A Kick VOD's lookup, which goes on to Kick itself, stops when canceled
/// too, while Kick hasn't answered (fetch.rs `probe`: "`cancel` stops it").
#[test]
fn a_kick_vods_lookup_stops_when_canceled() {
    let dir = TempDir::new("probe-kick-cancel");
    let fake = crate::testkit::YtDlp::at(dir.join("yt-dlp"));
    let yt_dlp = YtDlp { path: fake.path().into(), js_runtime: None, cache: None };
    let (net, asked) = (crate::testkit::Net::new(), crate::testkit::Gate::new());
    let vod = crate::testkit::sites::KickVod::new("01a0e9a8-a9e0-797e-9648-000000000002", 7_000_002, 60.0);
    net.kick_vod(&vod).holds("https://web.kick.com/api/v1/stream/01a0e9a8-a9e0-797e-9648-000000000002/", &asked);
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let (stop, info) = (cancel.clone(), dir.join("info.json"));
    let probing = std::thread::spawn(move || probe(&yt_dlp, &vod.url(), &info, &stop));
    asked.reached();
    cancel.store(true, Ordering::Relaxed);
    crate::testkit::eventually("the lookup ends, Kick still quiet", || probing.is_finished());
    assert!(probing.join().unwrap().is_err_and(|e| crate::is_canceled(&e)));
}

/// A Kick clip is asked of Kick, and its stream of yt-dlp, which is never
/// asked about the clip's own link, as it can't read one; a stream somewhere
/// else isn't followed (fetch.rs `probe`: "A Kick clip is asked of Kick alone
/// (`kick::clip`), as yt-dlp can't read those").
#[test]
fn a_kick_clip_is_asked_of_kick_not_yt_dlp() {
    let dir = TempDir::new("probe-kick-clip");
    let fake = crate::testkit::YtDlp::at(dir.join("yt-dlp"));
    let yt_dlp = YtDlp { path: fake.path().into(), js_runtime: None, cache: None };
    let (net, info) = (crate::testkit::Net::new(), dir.join("info.json"));
    let made = 1790631000.0;
    let clip = crate::testkit::sites::KickClip::new("clip_01PROBETESTS0001", 7_100_001, 30.0, made);
    net.kick_clip(&clip);
    fake.serves(crate::testkit::yt_dlp::details("Generic", "playlist", &clip.playlist(), "playlist", 30.0));
    // As yt-dlp would answer for it if its release could: not what's used.
    fake.serves(crate::testkit::yt_dlp::details("KickClip", "clip_x", &clip.url(), "yt-dlp's", 1.0));
    let never = AtomicBool::new(false);
    let found = look_up(&yt_dlp, &clip.url(), &info, &never).unwrap();
    assert_eq!((found.platform.as_str(), found.platform_id.as_str()), ("kick", "clip_01PROBETESTS0001"));
    assert_eq!((found.title.as_str(), found.duration), ("A clip", Some(30.0)));
    let saved: Value = serde_json::from_slice(&std::fs::read(&info).unwrap()).unwrap();
    assert_eq!(saved["webpage_url"], clip.playlist().as_str(), "what's downloaded later");

    let elsewhere = crate::testkit::sites::KickClip::new("clip_01PROBETESTS0002", 7_100_002, 30.0, made);
    let elsewhere = elsewhere.saying("playback_url", "https://kick.example/a.m3u8".into());
    net.public("kick.example").kick_clip(&elsewhere);
    let refused = probe(&yt_dlp, &elsewhere.url(), &info, &never).unwrap_err();
    assert_eq!(format!("{refused:#}"), "Kick answered with a stream somewhere other than Kick.");
}

#[test]
fn kick_streams_only_from_kick() {
    assert!(is_kick_host("https://web.kick.com/api/v1/stream/manifest.m3u8?init=x"));
    assert!(is_kick_host("https://kick.com/x"));
    for bad in [
        "https://evil.com?x.kick.com/m.m3u8",
        "https://evil.com#.kick.com/",
        "https://evilkick.com/",
        "http://web.kick.com/",
        "https://kick.com@evil.com/",
        "https://web.kick.com.evil.com/",
    ] {
        assert!(!is_kick_host(bad), "{bad}");
    }
}

#[test]
#[ignore = "network"]
fn keeps_videos_live() {
    let _for_real = crate::testkit::net::for_real();
    let bin = std::env::var("VODSCRIBE_BIN").expect("VODSCRIBE_BIN: the folder with yt-dlp");
    let yt_dlp = crate::tools::find_yt_dlp(Path::new(&bin)).expect("yt-dlp");
    let ffmpeg = crate::tools::find_ffmpeg(Path::new(&bin)).expect("ffmpeg");
    let dir = crate::TempDir::new("keep-video");
    let selector = crate::playable::Playable::default().selector(480);
    for (name, url) in [
        ("dailymotion", "https://www.dailymotion.com/video/x7tgad0"),
        ("soundcloud", "https://soundcloud.com/forss/flickermood"),
        ("rumble", "https://rumble.com/v76ea7s-president-trump-announces-major-combat-operations-against-iran.html"),
    ] {
        let info = dir.join(format!("{name}.info.json"));
        probe(&yt_dlp, url, &info, &AtomicBool::new(false)).unwrap();
        let wanted = Wanted::Video { selector: &selector, ffmpeg: &ffmpeg };
        let file = download(&yt_dlp, &info, &dir.join(name), wanted, &AtomicBool::new(false), |_| {}).unwrap();
        let streams = crate::local::codecs(&ffmpeg, &file).unwrap();
        assert!(crate::playable::Playable::default().plays(&streams), "{name}: {streams:?}");
        let out = std::process::Command::new(&ffmpeg).arg("-hide_banner").arg("-i").arg(&file).output().unwrap();
        let streams: Vec<String> = String::from_utf8_lossy(&out.stderr)
            .lines()
            .filter(|l| l.contains("Stream #"))
            .map(|l| l.trim().to_string())
            .collect();
        eprintln!("{name}: {} ({} bytes)\n  {}", file.display(), file.metadata().unwrap().len(), streams.join("\n  "));
    }
}

/// A Kick VOD, through yt-dlp, or the app's own Kick lookup where yt-dlp
/// can't read it: `VODSCRIBE_BIN=<data dir>/bin cargo test -p vodscribe-core -- --ignored kick_vod_live`.
#[test]
#[ignore = "network"]
fn kick_vod_live() {
    let _for_real = crate::testkit::net::for_real();
    let bin = std::env::var("VODSCRIBE_BIN").expect("VODSCRIBE_BIN: the folder with yt-dlp");
    let yt_dlp = crate::tools::find_yt_dlp(Path::new(&bin)).expect("yt-dlp");
    let dir = crate::TempDir::new("kick-live");
    let url = std::env::var("KICK_URL")
        .unwrap_or_else(|_| "https://kick.com/geega/videos/01a0db44-6218-70fb-977c-6bbe91a018d1".into());
    let info = probe(&yt_dlp, &url, &dir.join("info.json"), &AtomicBool::new(false)).unwrap();
    eprintln!("{} · {:?} · {:?}", info.title, info.channel, info.duration);
    assert_eq!(info.platform, "kick");
}
