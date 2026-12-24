//! The specs of `mkv::written`: how far a Matroska file, whole or still being
//! written, can be read, at once or look after look (`Reading`); and of
//! `mkv::length`: where one ends whose header doesn't say. The files are
//! built here byte by byte, as ffmpeg lays them out and as a browser does; a
//! test of each checks files ffmpeg itself writes, where it's installed.

use super::*;
use crate::testkit::real;

/// An element: its ID's bytes, its size (as short a number as holds it), its body.
fn el(id: &[u8], body: &[u8]) -> Vec<u8> {
    let mut out = id.to_vec();
    match body.len() {
        n if n < 0x7F => out.push(0x80 | n as u8),
        n if n < 0x3FFF => out.extend([0x40 | (n >> 8) as u8, n as u8]),
        n => {
            out.push(0x01);
            out.extend(&(n as u64).to_be_bytes()[1..]);
        }
    }
    out.extend_from_slice(body);
    out
}

/// A frame of `track` at `offset` (in the file's ticks) from its cluster's time.
fn frame(track: u8, offset: i16) -> Vec<u8> {
    let mut body = vec![0x80 | track];
    body.extend(offset.to_be_bytes());
    body.extend([0x80, 0xAA]);
    body
}

/// A cluster at `at` ticks with these frames, as SimpleBlocks.
fn cluster(at: u32, frames: &[(u8, i16)]) -> Vec<u8> {
    let mut body = el(&[0xE7], &at.to_be_bytes());
    for &(track, offset) in frames {
        body.extend(el(&[0xA3], &frame(track, offset)));
    }
    el(&[0x1F, 0x43, 0xB6, 0x75], &body)
}

/// The segment's info, its ticks `scale` nanoseconds each.
fn info(scale: u32) -> Vec<u8> {
    el(&[0x15, 0x49, 0xA9, 0x66], &el(&[0x2A, 0xD7, 0xB1], &scale.to_be_bytes()))
}

/// The EBML header a Matroska file starts with.
fn header() -> Vec<u8> {
    el(&[0x1A, 0x45, 0xDF, 0xA3], &el(&[0x42, 0x82], b"matroska"))
}

/// The EBML header, then a segment of `children` whose size isn't written
/// yet, as while ffmpeg is still writing it.
fn being_written(children: &[Vec<u8>]) -> Vec<u8> {
    let mut file = header();
    file.extend([0x18, 0x53, 0x80, 0x67, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
    file.extend(children.concat());
    file
}

/// The same, finished: the segment's size written.
fn finished(children: &[Vec<u8>]) -> Vec<u8> {
    let mut file = header();
    file.extend(el(&[0x18, 0x53, 0x80, 0x67], &children.concat()));
    file
}

/// What `written` reads of a file holding `bytes`.
fn read(bytes: &[u8]) -> Option<f64> {
    let dir = crate::TempDir::new("mkv");
    let path = dir.join("section.mkv.part");
    std::fs::write(&path, bytes).unwrap();
    written(&path)
}

/// A whole file reads to the last frame in it (mkv.rs `written`: "How far
/// into Matroska file `path` (in its seconds) each of its tracks is whole …
/// to the last frame of each in the clusters written whole").
#[test]
fn a_whole_file_reads_to_its_last_frame() {
    let file = finished(&[info(1_000_000), cluster(0, &[(1, 0), (1, 500)]), cluster(1000, &[(1, 0), (1, 750)])]);
    assert_eq!(read(&file), Some(1.75));
}

/// A file cut off partway through a cluster reads to the last frame of the
/// cluster before (mkv.rs's module doc: "ffmpeg writes a cluster at a time, each with
/// its size, so what's there of one can be read, up to its last whole
/// cluster, while the rest comes in").
#[test]
fn a_file_still_being_written_reads_to_its_last_whole_cluster() {
    let whole = [info(1_000_000), cluster(0, &[(1, 0), (1, 500)]), cluster(1000, &[(1, 0), (1, 500)])];
    let mut file = being_written(&whole);
    let last = cluster(2000, &[(1, 0), (1, 500)]);
    file.extend(&last[..last.len() - 3]);
    assert_eq!(read(&file), Some(1.5));
    file.extend(&last[last.len() - 3..]);
    assert_eq!(read(&file), Some(2.5), "once the cluster is in, it counts");
}

/// With a picture and a sound track, the file is whole as far as the one
/// that's furthest behind (mkv.rs `written`: "each of its tracks is whole,
/// the least of them").
#[test]
fn a_file_is_whole_only_as_far_as_its_track_furthest_behind() {
    let file = being_written(&[
        info(1_000_000),
        cluster(0, &[(1, 0), (2, 0), (1, 1000)]),
        cluster(2000, &[(1, 0), (1, 900), (2, -500)]),
    ]);
    assert_eq!(read(&file), Some(1.5), "track 2's last frame, at 2000 - 500");
}

/// Times are the file's own seconds, by the timestamp scale its info gives
/// (mkv.rs `written`: "in its seconds").
#[test]
fn times_are_in_seconds_by_the_files_own_timestamp_scale() {
    // Ticks of a tenth of a millisecond: 20,000 of them are 2 s.
    let file = being_written(&[info(100_000), cluster(0, &[(1, 0)]), cluster(20_000, &[(1, 5_000)])]);
    assert_eq!(read(&file), Some(2.5));
}

/// A file whose info gives no scale counts in milliseconds, Matroska's
/// default (mkv.rs `written`: "in its seconds"; RFC 9559, TimestampScale's
/// default 1000000).
#[test]
fn a_file_with_no_timestamp_scale_counts_in_milliseconds() {
    let file = being_written(&[cluster(0, &[(1, 0)]), cluster(3000, &[(1, 250)])]);
    assert_eq!(read(&file), Some(3.25));
}

/// A frame in a BlockGroup is a frame as a SimpleBlock is (mkv.rs `written`:
/// "to the last frame of each in the clusters written whole").
#[test]
fn frames_in_block_groups_count_as_frames() {
    let mut body = el(&[0xE7], &1000u32.to_be_bytes());
    body.extend(el(&[0xA3], &frame(1, 0)));
    body.extend(el(&[0xA0], &[el(&[0xA1], &frame(1, 800)), el(&[0x9B], &[0x10])].concat()));
    let grouped = el(&[0x1F, 0x43, 0xB6, 0x75], &body);
    let file = being_written(&[info(1_000_000), cluster(0, &[(1, 0)]), grouped.clone()]);
    assert_eq!(read(&file), Some(1.8));
    let file = being_written(&[info(1_000_000), grouped, cluster(2000, &[(1, 0)])]);
    assert_eq!(read(&file), Some(2.0), "and the clusters after it count too");
}

/// A finished file, its segment's size written, reads as far as that
/// segment goes, and nothing after it counts (mkv.rs `written`'s comment: "Its size is
/// written once it's done, if ever.").
#[test]
fn a_finished_file_reads_its_segment_and_nothing_after_it() {
    let mut file = finished(&[info(1_000_000), cluster(0, &[(1, 0)]), cluster(1000, &[(1, 500)])]);
    assert_eq!(read(&file), Some(1.5));
    file.extend(cluster(5000, &[(1, 0)]));
    assert_eq!(read(&file), Some(1.5), "a cluster past the segment's end isn't the segment's");
}

/// Sizes and numbers written at their longest, 8 bytes, as ffmpeg leaves
/// a size it fills in once it's known, read as the shortest do, an empty
/// element included (mkv.rs `written`: "How far into Matroska file `path`";
/// RFC 9559: an element's size is a variable-size integer of 1 to 8 bytes,
/// an unsigned integer up to 8 bytes long).
#[test]
fn sizes_and_numbers_written_at_their_longest_read_alike() {
    // An element whose size takes 8 bytes.
    let long = |id: &[u8], body: &[u8]| {
        let mut out = id.to_vec();
        out.push(0x01);
        out.extend(&(body.len() as u64).to_be_bytes()[1..]);
        out.extend_from_slice(body);
        out
    };
    let mut body = long(&[0xE7], &1000u64.to_be_bytes());
    body.extend(long(&[0xA3], &frame(1, 250)));
    let late = long(&[0x1F, 0x43, 0xB6, 0x75], &body);
    let void = long(&[0xEC], &[]);
    let file = finished(&[void, info(1_000_000), cluster(0, &[(1, 0)]), late]);
    assert_eq!(read(&file), Some(1.25));
}

/// A file that isn't Matroska, or isn't there, reads as nothing (mkv.rs
/// `written`: "None if it isn't Matroska").
#[test]
fn what_isnt_matroska_reads_as_nothing() {
    assert_eq!(read(b"not matroska at all"), None);
    assert_eq!(read(b""), None);
    // An EBML file, but not a Matroska segment after its header.
    let mut other = header();
    other.extend(el(&[0x1F, 0x43, 0xB6, 0x75], &cluster(0, &[(1, 0)])));
    assert_eq!(read(&other), None);
    let dir = crate::TempDir::new("mkv-none");
    assert_eq!(written(&dir.join("missing.mkv")), None);
}

/// A file with no whole cluster yet reads as nothing, not as 0 (mkv.rs
/// `written`: "None if it … has no whole cluster yet").
#[test]
fn a_file_with_no_whole_cluster_yet_reads_as_nothing() {
    assert_eq!(read(&being_written(&[info(1_000_000)])), None);
    let first = cluster(0, &[(1, 0), (1, 500)]);
    let mut file = being_written(&[info(1_000_000)]);
    file.extend(&first[..first.len() - 1]);
    assert_eq!(read(&file), None);
}

/// Clusters before one with a malformed child (here a child of unknown
/// size, which only some masters may have) still count (mkv.rs `written`'s comment:
/// "Something malformed in it: what came before still counts.").
#[test]
fn a_malformed_cluster_keeps_what_came_before() {
    // A third cluster whose child says its size is unknown (all ones).
    let mut bad = el(&[0xE7], &2000u16.to_be_bytes());
    bad.extend([0xA3, 0xFF, 0x81, 0, 0, 0x80]);
    let bad = el(&[0x1F, 0x43, 0xB6, 0x75], &bad);
    let file = being_written(&[info(1_000_000), cluster(0, &[(1, 0)]), cluster(1000, &[(1, 0)]), bad]);
    assert_eq!(read(&file), Some(1.0));
}

/// Looked at again and again as it's written, a file reads on from the last
/// whole cluster of the look before, as far as one look at all of it says:
/// what was read isn't read again (mkv.rs `Reading`: "each look at how far
/// it's whole (`written`) reads on from the last whole cluster of the look
/// before"). Here the clusters read are gone from the file by the next look.
#[test]
fn a_file_being_written_is_read_on_from_the_look_before() {
    let dir = crate::TempDir::new("mkv-looks");
    let path = dir.join("section.mkv.part");
    let mut reading = Reading::default();
    // Its sound (2) a little behind, its ticks a tenth of a millisecond.
    let first = cluster(0, &[(1, 0), (2, 0), (1, 5000), (2, 4000)]);
    let second = cluster(10_000, &[(1, 0), (2, 0), (1, 5000), (2, 4000)]);
    let third = cluster(20_000, &[(1, 0), (1, 5000)]);
    let mut file = being_written(&[info(100_000), first.clone(), second]);
    let (half, rest) = third.split_at(third.len() - 3);
    file.extend(half);
    std::fs::write(&path, &file).unwrap();
    assert_eq!(reading.written(&path), Some(1.4), "to the sound's last frame, 10,000 + 4,000 ticks");
    assert_eq!(reading.written(&path), Some(1.4), "nothing more in");

    let was = being_written(&[info(100_000)]).len();
    file[was..was + first.len()].fill(0);
    file.extend(rest);
    file.extend(cluster(30_000, &[(2, 0), (1, 0)]));
    std::fs::write(&path, &file).unwrap();
    assert_eq!(written(&path), None, "from its start, nothing can be read");
    assert_eq!(reading.written(&path), Some(3.0), "it goes on from where it had got to");
}

/// A file begun again (a download the site refused partway, tried once
/// more) is read from its start, whether it's shorter than what was read of
/// the one before or past it already (mkv.rs `Reading::written`: "Without
/// that cluster where it was, the file was begun again").
#[test]
fn a_file_begun_again_is_read_from_its_start() {
    let dir = crate::TempDir::new("mkv-again");
    let path = dir.join("section.mkv.part");
    let mut reading = Reading::default();
    let mut look = |children: &[Vec<u8>]| {
        std::fs::write(&path, being_written(children)).unwrap();
        reading.written(&path)
    };
    let clusters = |frames: &[(u8, i16)]| (0..5).map(|n| cluster(n * 1000, frames)).collect::<Vec<_>>();
    assert_eq!(look(&clusters(&[(1, 0), (2, 0)])), Some(4.0));
    assert_eq!(look(&[]), None, "just begun");
    assert_eq!(look(&clusters(&[(1, 0), (2, 0)])), Some(4.0));
    assert_eq!(look(&[info(100_000), cluster(0, &[(1, 0), (1, 5000)])]), Some(0.5), "shorter, its ticks its own");
    // Longer than what was read: of one track, its clusters elsewhere.
    assert_eq!(look(&clusters(&[(1, 0), (2, 0)])), Some(4.0));
    let one_track: Vec<_> = (0..20).map(|n| cluster(n * 100, &[(1, 0)])).collect();
    assert_eq!(look(&one_track), Some(1.9));
}

/// A file ffmpeg writes as footage sections are written reads to its end
/// when whole and to a last whole cluster when cut short, as the built files
/// above do (mkv.rs's module doc). Skipped where ffmpeg isn't installed.
#[test]
fn a_file_ffmpeg_writes_reads_as_far_as_is_whole() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("mkv");
    let whole = dir.join("whole.mkv");
    let ok = std::process::Command::new(&ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=size=160x90:rate=30:duration=20"])
        .args(["-f", "lavfi", "-i", "sine=duration=20", "-c:v", "libx264", "-g", "30", "-c:a", "aac"])
        .args(["-cluster_time_limit", "1000", "-f", "matroska"])
        .arg(&whole)
        .status();
    assert!(ok.unwrap().success());
    let all = written(&whole).unwrap();
    assert!((19.8..=20.0).contains(&all), "{all}");

    let bytes = std::fs::read(&whole).unwrap();
    let half = dir.join("half.mkv");
    std::fs::write(&half, &bytes[..bytes.len() / 2]).unwrap();
    let some = written(&half).unwrap();
    assert!((6.0..14.0).contains(&some), "{some}");

    std::fs::write(&half, &bytes[..200]).unwrap();
    assert_eq!(written(&half), None, "no cluster yet");
}

/// A cluster as a browser records it, of no known size: it ends where the
/// next begins, or the file does.
fn endless(at: u32, frames: &[(u8, i16)]) -> Vec<u8> {
    let mut out = vec![0x1F, 0x43, 0xB6, 0x75, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
    out.extend(el(&[0xE7], &at.to_be_bytes()));
    for &(track, offset) in frames {
        out.extend(el(&[0xA3], &frame(track, offset)));
    }
    out
}

/// What `length` reads of a file holding `bytes`.
fn ends(bytes: &[u8]) -> Option<f64> {
    let dir = crate::TempDir::new("mkv-length");
    let path = dir.join("recording.webm");
    std::fs::write(&path, bytes).unwrap();
    length(&path)
}

/// A browser's recording ends at its latest frame, whichever track's, and by
/// its own scale (mkv.rs `length`: "When the last frame of Matroska file
/// `path` is, in its seconds").
#[test]
fn a_browsers_recording_ends_at_its_latest_frame() {
    let clusters = [endless(0, &[(1, 0), (2, 3)]), endless(5000, &[(1, 0), (2, 660), (1, 640), (2, 620)])];
    assert_eq!(ends(&being_written(&[&[info(1_000_000)][..], &clusters].concat())), Some(5.66));
    assert_eq!(ends(&being_written(&[&[info(100_000)][..], &clusters].concat())), Some(0.566));
    assert_eq!(ends(&being_written(&clusters)), Some(5.66), "no scale: milliseconds");
}

/// A recording whose program was killed ends at the last frame there: in the
/// cluster cut off, or in the one before if it holds none yet (mkv.rs
/// `length`: "to its last cluster with a frame in it").
#[test]
fn a_recording_cut_off_ends_at_the_last_frame_there() {
    let mut file = being_written(&[info(1_000_000), cluster(0, &[(1, 0)]), cluster(1000, &[(1, 0), (1, 500)])]);
    assert_eq!(ends(&file), Some(1.5));
    let last = cluster(2000, &[(1, 0), (1, 250), (1, 500)]);
    file.extend(&last[..11]);
    assert_eq!(ends(&file), Some(1.5), "its time, and no frame yet");
    // A frame is 7 bytes: the second is there, the third isn't.
    file.extend(&last[11..last.len() - 7]);
    assert_eq!(ends(&file), Some(2.25));
}

/// The bytes a cluster begins with, by chance in a picture's, are no cluster
/// (mkv.rs `length`: "no frame follows them").
#[test]
fn a_clusters_first_bytes_in_a_picture_are_no_cluster() {
    let mut last = endless(3000, &[(1, 0)]);
    let mut picture = frame(1, 40);
    picture.extend([0x1F, 0x43, 0xB6, 0x75, 0x00, 0x00, 0xA3, 0x12, 0x1F, 0x43, 0xB6, 0x75]);
    last.extend(el(&[0xA3], &picture));
    assert_eq!(ends(&being_written(&[info(1_000_000), endless(0, &[(1, 0)]), last])), Some(3.04));
}

/// The last cluster is found however far back it begins, and where the parts
/// the file is read in meet (mkv.rs `length`: "With what an ID begun in it
/// needs of the part after it").
#[test]
fn the_last_cluster_is_found_where_two_parts_read_meet() {
    let before = [info(1_000_000), endless(0, &[(1, 0)])];
    // A frame that ends the file, sized so that the cluster begins this many
    // bytes before the last MiB: its four first bytes in one part, the other, or both.
    for early in 0..6 {
        let mut last = endless(7000, &[]);
        let mut picture = frame(1, 5);
        // The block's ID and its size (8 bytes) before it.
        picture.resize((1 << 20) + early - last.len() - 9, 0);
        last.extend(el(&[0xA3], &picture));
        assert_eq!(last.len(), (1 << 20) + early);
        assert_eq!(ends(&being_written(&[&before[..], &[last]].concat())), Some(7.005), "{early} bytes before");
    }
}

/// A file that isn't Matroska, isn't there, or holds no frame, ends nowhere
/// (mkv.rs `length`: "None if it isn't Matroska, or holds no frame").
#[test]
fn what_holds_no_frame_ends_nowhere() {
    assert_eq!(ends(b"not matroska at all"), None);
    assert_eq!(ends(b""), None);
    assert_eq!(ends(&being_written(&[info(1_000_000)])), None);
    assert_eq!(ends(&being_written(&[info(1_000_000), endless(2000, &[])])), None);
    let dir = crate::TempDir::new("mkv-length-none");
    assert_eq!(length(&dir.join("missing.mkv")), None);
}

/// A file ffmpeg writes where it can't go back to its header (down a pipe, as
/// it's left when killed) ends where it does, as long as its header doesn't
/// say (mkv.rs's module doc). Skipped where ffmpeg isn't installed.
#[test]
fn a_file_ffmpeg_couldnt_finish_ends_where_it_does() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("mkv-piped");
    let piped = dir.join("piped.mkv");
    let ok = std::process::Command::new(&ffmpeg)
        .args(["-v", "error", "-f", "lavfi", "-i", "testsrc2=size=160x90:rate=30:duration=20"])
        .args(["-f", "lavfi", "-i", "sine=duration=20", "-c:v", "mpeg4", "-c:a", "aac", "-f", "matroska", "pipe:1"])
        .stdout(File::create(&piped).unwrap())
        .status();
    assert!(ok.unwrap().success());
    let said = std::process::Command::new(&ffmpeg).arg("-i").arg(&piped).output().unwrap().stderr;
    assert!(String::from_utf8_lossy(&said).contains("Duration: N/A"), "its header says how long it is");
    let all = length(&piped).unwrap();
    assert!((19.9..=20.1).contains(&all), "{all}");
    let bytes = std::fs::read(&piped).unwrap();
    std::fs::write(&piped, &bytes[..bytes.len() / 2]).unwrap();
    let half = length(&piped).unwrap();
    assert!((6.0..14.0).contains(&half), "{half}");
}
