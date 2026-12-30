//! The specs of `section.rs`: what's missing of a section, from the lines
//! ffmpeg says (as versions 5.1 to 9.0 say them) and how far its file goes.
//! `fetch/tests.rs` has the downloads themselves.

use super::*;
use crate::testkit::{Media, TempDir};

/// What ffmpeg said, a line each.
fn heard(lines: &[&str]) -> Heard {
    let mut heard = Heard::default();
    lines.iter().for_each(|line| heard.hear(said(line).unwrap_or(line)));
    heard
}

/// What's missing of 200 s in a file that isn't Matroska, so by the words alone.
fn by_words(lines: &[&str]) -> Option<Missing> {
    heard(lines).missing(Path::new("nowhere.mkv"), 200.0)
}

/// What's missing of `length` seconds in a file whose last frame is at `last`.
fn by_length(last: u32, length: f64, lines: &[&str]) -> Option<Missing> {
    let dir = TempDir::new("section");
    let file = dir.join("section.mkv");
    std::fs::write(&file, Media::matroska_to(f64::from(last))).unwrap();
    assert_eq!(crate::mkv::written(&file), Some(f64::from(last)));
    heard(lines).missing(&file, length)
}

const CLOSED: &str = "[https @ 0x7f522c001200] Stream ends prematurely at 200000, should be 513052";
const RESET: &str = "[tls @ 0x7f96ac001180] IO error: Connection reset by peer";
const SKIPS: &str = "[in#0/hls @ 0x558156010880] Segment 6 of playlist 0 failed too many times, skipping";

/// A piece skipped, one cut off and a connection that broke are each some
/// missing, whatever the file's length (section.rs's module doc: "or as
/// long as it should be with a hole in it").
#[test]
fn what_ffmpeg_goes_past_is_missing() {
    for line in [
        CLOSED,
        RESET,
        SKIPS,
        "[tls @ 0x7efc88004380] IO error: Connection timed out",
        "[hls @ 0x55a425be6540] Failed to open an initialization section in playlist 0",
    ] {
        assert!(by_words(&[line]).is_some(), "{line}");
        assert!(by_length(200, 200.0, &[line]).is_some(), "{line}");
    }
    // On Windows, which doesn't say why.
    assert!(by_words(&["[tls @ 0x7efc88004380] Unable to read from socket"]).is_some());
    // Before 6.1: once for the piece opened ahead, again as it's gone past.
    let fails = "[hls @ 0x55a425be6540] Failed to open segment 6 of playlist 0";
    assert!(by_words(&[fails, fails]).is_some());
}

/// What it also says where nothing's lost isn't: a piece that couldn't be
/// opened ahead and then could, frames damaged in the stream itself, a stream
/// joined from two (section.rs `Heard::hear`).
#[test]
fn what_it_got_over_is_not() {
    let fine = [
        "[https @ 0x7f2f74001200] HTTP error 503 Service Unavailable",
        "[hls @ 0x55a425be6540] Failed to open segment 6 of playlist 0",
        "[hls @ 0x55a425be6540] Failed to open segment 9 of playlist 0",
        "[tls @ 0x7f4440004380] IO error: End of file",
        "[tls @ 0x7f4440004380] IO error: Broken pipe",
        "[in#0/hls @ 0x561d1ca7b840] corrupt input packet in stream 1",
        "    Last message repeated 2 times",
        "[vist#0:0/h264 @ 0x5648c3d37500] timestamp discontinuity (stream id=0): -59999999, new offset= 59999999",
    ];
    assert!(by_words(&fine).is_none());
    assert!(by_length(200, 200.0, &fine).is_none());
}

/// A connection kept for the next piece that the server resets before it's
/// asked for loses nothing: it's asked for on another. One that broke as a
/// piece came in does, though asking on it fails the same way (section.rs
/// `Heard::hear`: "Unless that connection broke before").
#[test]
fn a_connection_reset_between_pieces_loses_nothing() {
    let asks = |why: &str| {
        format!(
            "[in#0/hls @ 0x5621d928ab80] keepalive request failed for 'https://example.com/a007.ts' \
             with error: '{why}' when opening url, retrying with new connection"
        )
    };
    let (reset, timeout) = (asks("Connection reset by peer"), asks("Connection timed out"));
    let between: [&str; 3] =
        [RESET, "[https @ 0x7f2d9c001340] Error reading HTTP response: Connection reset by peer", &reset];
    assert!(by_words(&between).is_none());
    // Two at once, for the picture and the sound.
    assert!(by_words(&[RESET, RESET, &reset, &reset]).is_none());
    // As a piece came in: GnuTLS, OpenSSL, and one that went quiet.
    assert!(by_words(&[RESET, &asks("Input/output error")]).is_some());
    assert!(by_words(&[RESET, "[tls @ 0x7f96ac001180] IO error: Broken pipe", &asks("Broken pipe")]).is_some());
    let quiet = "[tls @ 0x7f468401f680] IO error: Connection timed out";
    assert!(by_words(&[quiet, "    Last message repeated 1 times", &timeout]).is_some());
    // Windows: reading, then asking.
    let (reads, asked) = ("Unable to read from socket", "Writing encrypted data to socket failed");
    assert!(by_words(&[reads, asked, &asks("Error number -10054 occurred")]).is_some());
    assert!(by_words(&[asked, &asks("Error number -10054 occurred")]).is_none());
}

/// What came in broke off where a connection did with a piece coming in, not
/// where it couldn't be made (section.rs `Heard::cut_off`).
#[test]
fn a_connection_that_could_not_be_made_cut_nothing_off() {
    let opening = "[in#0 @ 0x562675812e00] Error opening input: Connection reset by peer";
    assert!(heard(&[RESET]).cut_off());
    assert!(heard(&[CLOSED]).cut_off());
    assert!(!heard(&[SKIPS]).cut_off());
    assert!(!heard(&[RESET, opening]).cut_off(), "reset as it said hello");
    assert!(
        !heard(&["[tcp @ 0x7f365803d700] Failed to resolve hostname example.com: Name or service not known"]).cut_off()
    );
}

/// Only ffmpeg's lines are its own: yt-dlp's begin otherwise.
#[test]
fn only_ffmpegs_lines_are_its_own() {
    assert_eq!(said(RESET), Some("IO error: Connection reset by peer"));
    // One of its own that begins otherwise has the stream's address in it.
    assert!(said("Error opening input file https://example.com/a.m3u8?sig=1.").is_some());
    for line in ["ERROR: [youtube] abc: HTTP Error 403: Forbidden", "[download] 100% of 3.00MiB", "[vodscribe] 1 2 3"] {
        assert_eq!(said(line), None, "{line}");
    }
}

/// A section that ends well before it should is short, and one that ends a
/// little before, as the last frame does, isn't (fetch.rs `is_short`).
#[test]
fn a_section_that_ends_early_is_short() {
    assert!(by_length(112, 200.0, &[]).is_some());
    assert!(by_length(27, 30.0, &[]).is_none());
    assert!(by_length(10_750, 10_800.0, &[]).is_none(), "three hours, its site's length a little long");
}

/// The same missing again is how the site has it: its end comes early, or a
/// piece in the middle isn't there. A download that broke off isn't, however
/// often it does (section.rs `Missing::is_the_sites`).
#[test]
fn the_same_missing_again_is_the_sites() {
    let with = |fresh: bool, (then, before): (u32, &[&str]), (last, lines): (u32, &[&str])| {
        let missing = by_length(last, 200.0, lines).unwrap();
        missing.is_the_sites(&by_length(then, 200.0, before).unwrap(), fresh)
    };
    let the_sites = |before: (u32, &[&str]), now: (u32, &[&str])| with(true, before, now);
    assert!(the_sites((112, &[]), (112, &[])), "it ends there");
    assert!(the_sites((200, &[SKIPS]), (200, &[SKIPS])), "it hasn't got the piece");
    assert!(!the_sites((112, &[]), (150, &[])), "it broke off, elsewhere");
    assert!(!the_sites((200, &[SKIPS]), (200, &[CLOSED])), "another piece");
    assert!(!the_sites((112, &[CLOSED]), (112, &[CLOSED])), "cut off at the same byte, as by a proxy");
    let (gone, busy) = ("HTTP error 404 Not Found", "HTTP error 503 Service Unavailable");
    assert!(the_sites((190, &[gone, SKIPS]), (190, &[gone, SKIPS])), "it hasn't got its last piece");
    assert!(!the_sites((112, &[busy, SKIPS]), (112, &[busy, SKIPS])), "it doesn't give the rest now");
    assert!(!the_sites((112, &[gone, busy, SKIPS]), (112, &[gone, busy, SKIPS])), "nor all of it");
    assert!(!the_sites((112, &[SKIPS]), (112, &[SKIPS])), "it doesn't say");
    let refused = "HTTP error 403 Forbidden";
    assert!(the_sites((190, &[refused, SKIPS]), (190, &[refused, SKIPS])), "it says so of what it hasn't got");
    assert!(!with(false, (190, &[refused, SKIPS]), (190, &[refused, SKIPS])), "or its address ran out");
    assert!(with(false, (190, &[gone, SKIPS]), (190, &[gone, SKIPS])), "404 says so by any address");
    assert!(!the_sites((112, &[refused, busy, SKIPS]), (112, &[refused, busy, SKIPS])), "nor all of it refused");
    assert!(!the_sites((200, &[RESET]), (200, &[RESET])), "a connection that keeps breaking");
}

/// A connection that broke with a piece coming in is known for that a moment
/// later, and one reset between pieces never is (section.rs `MOMENT`).
#[test]
fn a_section_breaks_off_once_ffmpeg_does_not_take_it_back() {
    let start = Instant::now();
    let at = |millis: u64| start + Duration::from_millis(millis);
    let mut heard = Heard::default();
    assert!(!heard.broke_off(at(0)));
    heard.hear("IO error: Connection reset by peer");
    assert!(!heard.broke_off(at(100)), "it may say more");
    heard.hear(
        "keepalive request failed for 'https://example.com/a007.ts' with error: 'Connection reset by peer' when \
         opening url, retrying with new connection",
    );
    assert!(!heard.broke_off(at(10_000)), "it was between pieces");
    heard.hear("IO error: Connection reset by peer");
    assert!(!heard.broke_off(at(10_100)), "another, as new");
    assert!(heard.broke_off(at(12_100)));
}

/// A download that only fails to get more is given up on after a minute;
/// one that still comes in isn't, nor one that has nothing to say of the
/// site (section.rs `Coming::stalls`: "whether it's been failing to get more
/// for too long").
#[test]
fn a_download_failing_for_a_minute_with_nothing_more_in_stalls() {
    let start = Instant::now();
    let at = |seconds: u64| start + Duration::from_secs(seconds);
    let quiet = "IO error: Connection timed out";
    let mut coming = Coming::new(start);
    assert!(!coming.stalls(quiet, at(300), || 5_000), "it had come in till then");
    assert!(!coming.stalls("Connection to tcp://example.com:443 failed: Connection timed out", at(330), || 5_000));
    assert!(!coming.stalls("corrupt input packet in stream 1", at(400), || 5_000));
    assert!(!coming.stalls(quiet, at(405), || 9_000), "more came in");
    assert!(!coming.stalls("Failed to open segment 7 of playlist 0", at(435), || 9_000));
    assert!(coming.stalls("Failed to open segment 8 of playlist 0", at(465), || 9_000));
}

/// What a section failed for is the last thing said of the site or the
/// connection, not of a piece (section.rs `Heard::why`).
#[test]
fn why_it_failed_is_the_last_said_of_the_site() {
    let why = |lines: &[&str]| heard(lines).why;
    let refused = "[https @ 0x56522339ecc0] HTTP error 403 Forbidden";
    let opening = "[in#0 @ 0x56522339e0c0] Error opening input: Server returned 403 Forbidden (access denied)";
    assert_eq!(why(&[refused, opening]).as_deref(), Some("HTTP error 403 Forbidden"));
    let gone = "[tcp @ 0x7f365803d700] Connection to tcp://example.com:443 failed: Connection timed out";
    assert_eq!(why(&[refused, gone, SKIPS]).as_deref(), gone.split_once("] ").map(|(_, said)| said));
    assert_eq!(why(&[SKIPS]), None);
    // Of a connection it lost nothing by, nothing.
    let asks = "[in#0/hls @ 0x5621d928ab80] keepalive request failed for 'https://example.com/a007.ts' with error: \
                'Connection reset by peer' when opening url, retrying with new connection";
    assert_eq!(why(&[RESET, asks]), None);
}
