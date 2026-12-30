//! The specs of `mp4::early`: which times near a keyframe ffmpeg's seek in an
//! MP4 file gets wrong. The files are built here byte by byte, only of what
//! it reads; tests/open_gop.rs has files that ffmpeg writes.

use super::*;
use crate::testkit::TempDir;

/// A box named `name` with `body` in it.
fn boxed(name: &str, body: &[u8]) -> Vec<u8> {
    [&(body.len() as u32 + 8).to_be_bytes()[..], name.as_bytes(), body].concat()
}

/// A table named `name`: its version and flags, how many rows, the rows.
fn table(name: &str, version: u8, rows: &[&[i32]]) -> Vec<u8> {
    let mut body = vec![version, 0, 0, 0];
    body.extend((rows.len() as u32).to_be_bytes());
    body.extend(rows.concat().into_iter().flat_map(i32::to_be_bytes));
    boxed(name, &body)
}

/// A header's start: a version and two times, then that it's 600 ticks a second.
fn header() -> Vec<u8> {
    [&[0; 12][..], &600u32.to_be_bytes()].concat()
}

/// A track of `handler`'s kind at 600 ticks a second, with what's in its
/// tables of frames, and an edit list of these rows (each a length, where it
/// starts and its speed), or none.
fn track(handler: &str, edits: &[&[i32]], tables: &[u8]) -> Vec<u8> {
    let kind = [&[0; 8][..], handler.as_bytes(), &[0; 12]].concat();
    let media = [
        boxed("mdhd", &header()),
        boxed("hdlr", &kind),
        boxed("minf", &[boxed("vmhd", &[0; 12]), boxed("stbl", tables)].concat()),
    ];
    let edits = if edits.is_empty() { Vec::new() } else { boxed("edts", &table("elst", 0, edits)) };
    boxed("trak", &[boxed("tkhd", &[0; 84]), edits, boxed("mdia", &media.concat())].concat())
}

/// An edit list that starts the picture at its first frame, which waits 40
/// ticks, as nearly every file's does.
const FIRST: &[&[i32]] = &[&[6000, 40, 0x1_0000]];

/// A file of `tracks`, its index before the frames.
fn file(tracks: &[Vec<u8>]) -> Vec<u8> {
    let index = [boxed("mvhd", &header()), tracks.concat()].concat();
    [boxed("ftyp", b"isom\0\0\x02\0isom"), boxed("moov", &index), boxed("mdat", &[7; 64])].concat()
}

/// How long each frame of a picture at 30 a second lasts: 20 ticks.
fn lasts() -> Vec<u8> {
    table("stts", 0, &[&[30, 20]])
}

/// The tables of such a picture with a keyframe every ten frames, decoded at
/// 0, 200 and 400 ticks: the first two wait 40 ticks to be shown, the third
/// `wait`.
fn picture(wait: i32) -> Vec<u8> {
    let waits: [&[i32]; 6] = [&[1, 40], &[9, 20], &[1, 40], &[9, 20], &[1, wait], &[9, 0]];
    [lasts(), table("ctts", 0, &waits), table("stss", 0, &[&[1], &[11], &[21]])].concat()
}

/// A file whose last keyframe ffmpeg goes to at 0.667 s, and which shows
/// `ticks` (of 600 a second) later.
pub(crate) fn waiting(ticks: i32) -> Vec<u8> {
    file(&[track("vide", FIRST, &picture(40 + ticks))])
}

/// A file with an open GOP: six frames, 0.2 s, are decoded after its last
/// keyframe and shown before it.
pub(crate) fn open_gop() -> Vec<u8> {
    waiting(120)
}

/// `early` of a file of these bytes, each from and to in whole milliseconds.
fn early_of(bytes: &[u8]) -> Option<Vec<(i64, i64)>> {
    let dir = TempDir::new("mp4");
    std::fs::write(dir.join("a.mp4"), bytes).unwrap();
    in_ms(early(&dir.join("a.mp4")))
}

fn in_ms(early: Option<Vec<Range<f64>>>) -> Option<Vec<(i64, i64)>> {
    let ms = |time: f64| (time * 1000.0).round() as i64;
    Some(early?.into_iter().map(|times| (ms(times.start), ms(times.end))).collect())
}

/// The one keyframe's times that `open_gop` has.
fn open() -> Option<Vec<(i64, i64)>> {
    Some(vec![(667, 867)])
}

/// None at all.
fn none() -> Option<Vec<(i64, i64)>> {
    Some(Vec::new())
}

/// "the last keyframe decoded by then, less the time the file's first frame
/// waits to be shown. A keyframe can wait longer than the first did" (mp4.rs's
/// module doc): from when it's decoded till it shows, those are the times; and
/// where none waits longer, as in a file of closed GOPs, there are none.
#[test]
fn a_keyframe_that_waits_longer_than_the_first_is_gone_to_early() {
    assert_eq!(early_of(&open_gop()), open(), "an open GOP");
    assert_eq!(early_of(&waiting(4 * 600)), Some(vec![(667, 4667)]), "after a still of four seconds");
    assert_eq!(early_of(&file(&[track("vide", FIRST, &picture(40))])), none(), "closed GOPs");
    assert_eq!(early_of(&file(&[track("vide", FIRST, &picture(20))])), none(), "a shorter wait");
    // No B-frames: each frame is shown as it's decoded.
    let plain = [lasts(), table("stss", 0, &[&[1], &[11]])].concat();
    assert_eq!(early_of(&file(&[track("vide", FIRST, &plain)])), none());
    // Only keyframes: no table of them.
    let all = [lasts(), table("ctts", 0, &[&[30, 40]])].concat();
    assert_eq!(early_of(&file(&[track("vide", FIRST, &all)])), none());
}

/// "When each of them is decoded, in ticks from the first frame, by how long
/// each frame lasts" (mp4.rs, `Boxes::track`), which in a file of a varying
/// frame rate is each frame its own.
#[test]
fn the_frames_before_a_keyframe_say_when_its_gone_to() {
    // Ten frames of 20 ticks, one that stands for 3000, and on.
    let lasts = table("stts", 0, &[&[10, 20], &[1, 3000], &[19, 20]]);
    let waits = table("ctts", 0, &[&[11, 40], &[1, 3040], &[18, 40]]);
    let tables = [lasts, waits, table("stss", 0, &[&[1], &[12]])].concat();
    assert_eq!(early_of(&file(&[track("vide", FIRST, &tables)])), Some(vec![(5333, 10333)]));
}

/// "Without an edit list the track starts at its own 0" (mp4.rs,
/// `Boxes::track`), and all of a keyframe's wait counts, closed GOPs' too.
/// Waits below 0, which need no edit list, are already without the first's.
#[test]
fn without_an_edit_list_all_of_a_keyframes_wait_counts() {
    // The file starts at its first frame, 40 ticks on.
    let every = |last| Some(vec![(-67, 0), (267, 333), last]);
    assert_eq!(early_of(&file(&[track("vide", &[], &picture(160))])), every((600, 867)));
    assert_eq!(early_of(&file(&[track("vide", &[], &picture(40))])), every((600, 667)));
    let waits: [&[i32]; 4] = [&[1, 0], &[9, -20], &[1, 120], &[19, -40]];
    let tables = [lasts(), table("ctts", 1, &waits), table("stss", 0, &[&[1], &[11]])].concat();
    assert_eq!(early_of(&file(&[track("vide", &[], &tables)])), Some(vec![(333, 533)]));
}

/// "not where it starts later, as in a file cut without encoding" (mp4.rs,
/// `Boxes::track`): all of a keyframe's wait counts there too. And the times
/// are the file's: its start is where the cut is.
#[test]
fn an_edit_list_that_starts_past_the_first_frame_is_followed() {
    let cut: &[&[i32]] = &[&[6000, 340, 0x1_0000]];
    // The keyframe at 200 shows at 240, before the cut.
    assert_eq!(
        early_of(&file(&[track("vide", cut, &picture(160))])),
        Some(vec![(-567, -500), (-233, -167), (100, 367)])
    );
}

/// "The file starts where the first of its tracks does" (mp4.rs, `early`): a
/// picture that an empty edit starts a second after the sound is a second later
/// by the file's time, and one alone isn't.
#[test]
fn a_videothat_starts_late_is_timed_from_the_files_start() {
    let late: &[&[i32]] = &[&[600, -1, 0x1_0000], &[6000, 40, 0x1_0000]];
    let picture = track("vide", late, &picture(160));
    let sound = track("soun", &[], &table("stts", 0, &[&[100, 1024]]));
    assert_eq!(early_of(&file(&[picture.clone(), sound])), Some(vec![(1667, 1867)]));
    assert_eq!(early_of(&file(&[picture])), open());
}

/// "`stps` has QuickTime's of an open GOP" (mp4.rs, `Boxes::track`): MPEG-2 in
/// a MOV has all its keyframes but the first there.
#[test]
fn quicktimes_partial_keyframes_count_as_well() {
    let waits: [&[i32]; 3] = [&[10, 40], &[1, 100], &[19, 0]];
    let keyframes = [table("stss", 0, &[&[1]]), table("stps", 0, &[&[11]])].concat();
    let tables = [lasts(), table("ctts", 0, &waits), keyframes].concat();
    assert_eq!(early_of(&file(&[track("vide", FIRST, &tables)])), Some(vec![(333, 433)]));
}

/// The picture's track is found after the sound's, the index after the frames,
/// and both kinds of a box's size, of a track's header and of an edit list are
/// read ("four bytes both", "or too long for four bytes, and in eight more";
/// "of eight bytes each in version 1").
#[test]
fn the_pictures_index_is_found_wherever_it_is() {
    let sound = track("soun", FIRST, &table("stts", 0, &[&[100, 1024]]));
    let video = track("vide", FIRST, &picture(160));
    assert_eq!(early_of(&file(&[sound.clone(), video.clone()])), open());
    assert_eq!(early_of(&file(&[sound])), None, "no picture");

    // The frames first, in a box of the long kind; the index to the end.
    let movie = boxed("mvhd", &header());
    let index = boxed("moov", &[movie, video].concat());
    let frames = [&1u32.to_be_bytes()[..], b"mdat", &80u64.to_be_bytes(), &[7; 64]].concat();
    assert_eq!(early_of(&[&frames[..], &0u32.to_be_bytes(), &index[4..]].concat()), open());

    let long = [&[1; 20][..], &600u32.to_be_bytes()].concat();
    let tables = boxed("minf", &boxed("stbl", &picture(160)));
    let kind = boxed("hdlr", &[&[0; 8][..], b"vide", &[0; 12]].concat());
    let media = boxed("mdia", &[boxed("mdhd", &long), kind, tables].concat());
    let edits = boxed("edts", &table("elst", 1, &[&[0, 600, -1, -1, 0x1_0000], &[0, 6000, 0, 40, 0x1_0000]]));
    let track = boxed("trak", &[media, edits].concat());
    assert_eq!(early_of(&boxed("moov", &[boxed("mvhd", &long), track].concat())), open());
}

/// "None if the file has no picture, or isn't an MP4 or MOV file", and none in
/// "a fragmented file" (mp4.rs, `early`). A damaged one ends the reading,
/// wherever it's cut short and whatever its sizes say.
#[test]
fn a_file_that_isnt_one_or_is_damaged_has_nothing_to_tell() {
    assert_eq!(early_of(b""), None);
    assert_eq!(early_of(&[0x1A, 0x45, 0xDF, 0xA3, 0xA3, 0x42, 0x86, 0x81, 1, 0x42, 0xF7]), None, "Matroska");
    assert_eq!(early(Path::new("/nonexistent/a.mp4")), None);
    assert_eq!(early_of(&file(&[track("vide", FIRST, &table("stts", 0, &[]))])), none(), "fragmented");

    let whole = open_gop();
    let index = whole.len() - 72;
    for cut in 0..index {
        let early = early_of(&whole[..cut]);
        assert!(early.as_ref().is_none_or(|early| early.len() <= 1), "cut at {cut}: {early:?}");
    }
    // Every size and count, and all else, said to be far too much and nothing.
    for at in 0..index {
        for byte in [0x00, 0xFF] {
            let mut damaged = whole.clone();
            damaged[at] = byte;
            early_of(&damaged);
        }
    }
}

/// "The most bytes read of a file" (mp4.rs, `MOST_READ`), whatever it says it
/// has: "millions of boxes, which would take minutes", or "gigabytes, which
/// would take as much memory". Its boxes are here said to go on to its end, as
/// a size of 0 says, and it's as long as it's made.
#[test]
fn a_file_made_to_be_read_for_ever_isnt() {
    let empty = boxed("free", &[]);
    assert_eq!(early_of(&[empty.repeat(20), open_gop()].concat()), open());
    assert_eq!(early_of(&[empty.repeat(20_000), open_gop()].concat()), None, "20,000 boxes");

    let endless = |name: &str, body: &[u8]| [&[0; 4], name.as_bytes(), body].concat();
    let waits: [&[i32]; 3] = [&[10, 40], &[1, 160], &[19, 0]];
    let keyframes = [&[0; 4], &u32::MAX.to_be_bytes()[..], &1u32.to_be_bytes(), &11u32.to_be_bytes()].concat();
    let tables = [lasts(), table("ctts", 0, &waits), endless("stss", &keyframes)].concat();
    let kind = [&[0; 8][..], b"vide", &[0; 12]].concat();
    let info = endless("minf", &endless("stbl", &tables));
    let media = endless("mdia", &[boxed("mdhd", &header()), boxed("hdlr", &kind), info].concat());
    let edits = boxed("edts", &table("elst", 0, FIRST));
    let track = endless("trak", &[edits, media].concat());
    let index = endless("moov", &[boxed("mvhd", &header()), track].concat());

    let dir = TempDir::new("mp4-endless");
    let path = dir.join("a.mp4");
    std::fs::write(&path, index).unwrap();
    let long = |megabytes: u64| {
        std::fs::File::options().write(true).open(&path).unwrap().set_len(megabytes << 20).unwrap();
        in_ms(early(&path))
    };
    assert_eq!(long(1), Some(vec![(333, 533)]), "a table of 1 MB");
    assert_eq!(long(80), None, "one of 80 MB");
}
