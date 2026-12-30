//! The specs of `pieces.rs`: where a download that comes in pieces is
//! carried on from, given what yt-dlp left, which its own note of the place
//! can be ahead of. `fetch/tests.rs` has the downloads themselves.

use super::*;
use crate::testkit::{TempDir, yt_dlp::piece};

/// A download stopped or given up on: what `<file>.part` holds, the place
/// noted, and the pieces beside it.
struct Left {
    dir: TempDir,
}

impl Left {
    fn new(part: &str, noted: &str, beside: impl IntoIterator<Item = u32>) -> Self {
        let left = Left { dir: TempDir::new("pieces") };
        fs::write(left.at(".part"), part).unwrap();
        fs::write(left.at(".ytdl"), noted).unwrap();
        for n in beside {
            fs::write(left.at(&format!(".part-Frag{n}")), piece(n)).unwrap();
        }
        left
    }

    fn at(&self, end: &str) -> PathBuf {
        self.dir.join(format!("12.mp4{end}"))
    }

    fn stem(&self) -> PathBuf {
        self.dir.join("12")
    }

    /// How many pieces it's carried on from: none if it starts again.
    fn place(&self) -> Option<u32> {
        coming(&self.stem()).first().and_then(Coming::place)
    }
}

/// yt-dlp's note of a place.
fn noted(place: u32) -> String {
    json!({ "downloader": { "current_fragment": { "index": place }, "extra_state": {} } }).to_string()
}

fn joined(pieces: impl IntoIterator<Item = u32>) -> String {
    pieces.into_iter().map(piece).collect()
}

/// What yt-dlp says as it gives up on a piece answered with `error`.
fn gives_up(error: &str, at: u32) -> Vec<String> {
    vec![
        format!("ERROR: \r[download] Got error: {error}. Giving up after 10 retries"),
        format!("ERROR: fragment {at} not found, unable to continue"),
    ]
}

const GONE: &str = "HTTP Error 404: Not Found";

/// A download stopped partway goes on after the last piece in the file,
/// wherever its note says it is (pieces.rs, the module's doc: "carried on
/// from there, the pieces between would be missing").
#[test]
fn a_stopped_download_goes_on_after_the_last_piece_in() {
    // The note right; ahead of the file; and ahead or at the piece just
    // appended, whose own file is still there.
    for (part, note, beside, place) in
        [(6, 6, 7..=14, 6), (6, 17, 7..=20, 6), (6, 7, 7..=9, 6), (6, 6, 6..=13, 6), (6, 10, 6..=13, 6)]
    {
        let left = Left::new(&joined(1..=part), &noted(note), beside.clone());
        settle(&left.stem()).unwrap();
        assert_eq!(left.place(), Some(place), "{part} in, noted {note}, beside {beside:?}");
    }
    // Stopped as it wrote the note, a piece just in.
    let left = Left::new(&joined(1..=6), "", 6..=13);
    settle(&left.stem()).unwrap();
    assert_eq!(left.place(), Some(6));
    // As it wrote it, and nothing tells where: left to yt-dlp, which starts again.
    let left = Left::new(&joined(1..=6), "", 8..=13);
    settle(&left.stem()).unwrap();
    assert_eq!(left.place(), None);
}

/// A piece long in whose own file couldn't be deleted (Windows, while
/// another program reads it) doesn't take the download back to it.
#[test]
fn a_piece_left_from_long_ago_does_not_take_it_back() {
    let left = Left::new(&joined(1..=40), &noted(40), [3, 41, 42]);
    settle(&left.stem()).unwrap();
    assert_eq!(left.place(), Some(40));
}

/// Only its own files are looked at: not another VOD's, nor its other
/// height's download.
#[test]
fn another_download_s_pieces_are_not_its_own() {
    let left = Left::new(&joined(1..=6), &noted(6), []);
    for name in ["123.mp4.part-Frag2", "12.f137.mp4.part-Frag2"] {
        fs::write(left.dir.join(name), piece(2)).unwrap();
    }
    settle(&left.stem()).unwrap();
    assert_eq!(left.place(), Some(6));
}

/// Giving up at a piece, it goes on from before that piece, though the note
/// is ahead by those after it.
#[test]
fn it_goes_on_from_the_piece_it_gave_up_at() {
    let left = Left::new(&joined(1..=6), &noted(17), 8..=20);
    let lacking = gave_up(&left.stem(), &gives_up(GONE, 7), Some(24)).unwrap().unwrap();
    assert_eq!((left.place(), lacking.at().1, lacking.to), (Some(6), 6, 7));
    lacking.go_past().unwrap();
    assert_eq!(left.place(), Some(7));
}

/// The piece isn't always named: yt-dlp may look in vain for a file of a
/// piece instead. The place is right then if no piece just after it is
/// beside; else it can't be told, and it starts again.
#[test]
fn a_piece_not_named_is_the_one_after_the_place() {
    let log = [
        format!("ERROR: \r[download] Got error: {GONE}. Giving up after 10 retries"),
        "ERROR: Unable to download video: [Errno 2] No such file or directory: '12.mp4.part-Frag4'".into(),
    ];
    let left = Left::new(&joined(1..=23), &noted(23), []);
    assert_eq!(gave_up(&left.stem(), &log, Some(24)).unwrap().unwrap().to, 24);
    let left = Left::new(&joined(1..=6), &noted(8), 8..=20);
    assert!(gave_up(&left.stem(), &log, Some(24)).unwrap().is_none());
    assert!(!left.at(".part").exists() && !left.at(".ytdl").exists(), "starts again");
}

/// Where yt-dlp lost a piece it had, or the disk was full, what's in can't
/// be told, so it starts again; the pieces beside stay for it to use.
#[test]
fn a_download_that_lost_count_starts_again() {
    for words in ["ValueError: write to closed file", "ERROR: unable to write data: [Errno 28] No space left on device"]
    {
        let left = Left::new(&joined(1..=2), &noted(7), 4..=9);
        assert!(gave_up(&left.stem(), &[words.to_string()], Some(24)).unwrap().is_none());
        assert!(!left.at(".part").exists() && !left.at(".ytdl").exists(), "{words}");
        assert!(left.at(".part-Frag4").exists());
    }
}

/// A download that fails for something else, as without a connection, loses
/// nothing of what's in.
#[test]
fn a_failure_of_another_kind_takes_nothing_away() {
    let left = Left::new(&joined(1..=6), &noted(6), 7..=9);
    let log = "ERROR: Unable to download m3u8: <urlopen error [Errno -3] Temporary failure in name resolution>";
    assert!(gave_up(&left.stem(), &[log.to_string()], None).unwrap().is_none());
    assert_eq!((left.place(), fs::read_to_string(left.at(".part")).unwrap()), (Some(6), joined(1..=6)));
}

/// A piece isn't the site's lack where the connection was lost, the site
/// said it's asked too much, or nothing after it came.
#[test]
fn a_piece_is_lacking_only_where_the_site_says_so_and_gives_later_ones() {
    let lacking = |error: &str, at: u32, beside: std::ops::RangeInclusive<u32>| {
        let left = Left::new(&joined(1..at), &noted(at - 1), beside);
        gave_up(&left.stem(), &gives_up(error, at), Some(24)).unwrap().is_some()
    };
    assert!(lacking(GONE, 7, 8..=14));
    assert!(lacking("HTTP Error 403: Forbidden", 7, 9..=14));
    assert!(!lacking("('Connection aborted.', ConnectionResetError(104, 'Connection reset by peer'))", 7, 8..=14));
    assert!(!lacking("HTTP Error 429: Too Many Requests", 7, 8..=14));
    #[allow(clippy::reversed_empty_ranges)]
    let none = 1..=0;
    assert!(!lacking(GONE, 7, none.clone()));
    assert!(lacking(GONE, 24, none.clone()), "the VOD's last");
    assert!(lacking("HTTP Error 403: Forbidden", 24, none.clone()), "refused, as some say it");
    assert!(!lacking("HTTP Error 503: Service Unavailable", 24, none));
    assert!(!lacking(GONE, 1, 2..=8), "its first");
}

/// One the site refuses may only have lost its address, unlike one it says
/// isn't there (pieces.rs `Lacking::refused`).
#[test]
fn a_refused_piece_is_told_from_one_that_is_not_there() {
    let refused = |error: &str| {
        let left = Left::new(&joined(1..7), &noted(6), 8..=14);
        gave_up(&left.stem(), &gives_up(error, 7), Some(24)).unwrap().unwrap().refused
    };
    assert!(refused("HTTP Error 403: Forbidden"));
    assert!(!refused(GONE));
}
