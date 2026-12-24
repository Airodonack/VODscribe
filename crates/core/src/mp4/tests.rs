//! The specs of `mp4::lead`: which times near a keyframe ffmpeg's seek in an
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

/// A track of `handler`'s kind at 600 ticks a second, with what's in its
/// tables of frames, and an edit list or not.
fn track(handler: &str, edits: bool, tables: &[u8]) -> Vec<u8> {
    let mut header = vec![0; 12];
    header.extend(600u32.to_be_bytes());
    let kind = [&[0; 8][..], handler.as_bytes(), &[0; 12]].concat();
    let media = [
        boxed("mdhd", &header),
        boxed("hdlr", &kind),
        boxed("minf", &[boxed("vmhd", &[0; 12]), boxed("stbl", tables)].concat()),
    ];
    let edits = if edits { boxed("edts", &table("elst", 0, &[&[6000, 40, 0x1_0000]])) } else { Vec::new() };
    boxed("trak", &[boxed("tkhd", &[0; 84]), edits, boxed("mdia", &media.concat())].concat())
}

/// A file of `tracks`, its index before the frames.
fn file(tracks: &[Vec<u8>]) -> Vec<u8> {
    let index = [boxed("mvhd", &[0; 100]), tracks.concat()].concat();
    [boxed("ftyp", b"isom\0\0\x02\0isom"), boxed("moov", &index), boxed("mdat", &[7; 64])].concat()
}

/// The tables of a picture at 30 frames a second, 20 ticks each, with a
/// keyframe every ten frames: the first two wait 40 ticks to be shown, the
/// third `wait`.
fn picture(wait: i32) -> Vec<u8> {
    let waits: [&[i32]; 6] = [&[1, 40], &[9, 20], &[1, 40], &[9, 20], &[1, wait], &[9, 0]];
    [table("ctts", 0, &waits), table("stss", 0, &[&[1], &[11], &[21]])].concat()
}

/// A file whose last keyframe can be `ticks` (of 600 a second) after a time
/// from which ffmpeg starts there.
pub(crate) fn leading(ticks: i32) -> Vec<u8> {
    file(&[track("vide", true, &picture(40 + ticks))])
}

/// A file with an open GOP: six frames, 0.2 s, are decoded after its last
/// keyframe and shown before it.
pub(crate) fn open_gop() -> Vec<u8> {
    leading(120)
}

/// `lead` of a file of these bytes.
fn lead_of(bytes: &[u8]) -> Option<f64> {
    let dir = TempDir::new("mp4");
    std::fs::write(dir.join("a.mp4"), bytes).unwrap();
    lead(&dir.join("a.mp4"))
}

/// "the last keyframe decoded by then, less the time the file's first frame
/// waits to be shown. A keyframe can wait longer than the first did" (mp4.rs's
/// module doc): the most any does, in seconds; and where none does, as in a
/// file of closed GOPs, nothing.
#[test]
fn a_file_leads_by_as_long_as_a_keyframe_waits_beyond_the_first() {
    assert_eq!(lead_of(&open_gop()), Some(0.2), "an open GOP");
    assert_eq!(lead_of(&file(&[track("vide", true, &picture(40))])), Some(0.0), "closed GOPs");
    assert_eq!(lead_of(&file(&[track("vide", true, &picture(20))])), Some(0.0), "a shorter wait is no lead");
    // No B-frames: each frame is shown as it's decoded.
    assert_eq!(lead_of(&file(&[track("vide", true, &table("stss", 0, &[&[1], &[11]]))])), Some(0.0));
    // Only keyframes: no table of them.
    assert_eq!(lead_of(&file(&[track("vide", true, &table("ctts", 0, &[&[20, 40]]))])), Some(0.0));
}

/// "ffmpeg takes the first frame's off where an edit list starts the picture
/// at that frame" (mp4.rs, `Boxes::lead`): without one, all of a keyframe's
/// wait counts, closed GOPs' too. Waits below 0, which need no edit list, are
/// already without the first's.
#[test]
fn without_an_edit_list_all_of_a_keyframes_wait_counts() {
    assert_eq!(lead_of(&file(&[track("vide", false, &picture(160))])), Some(160.0 / 600.0));
    assert_eq!(lead_of(&file(&[track("vide", false, &picture(40))])), Some(40.0 / 600.0));
    let waits: [&[i32]; 4] = [&[1, 0], &[9, -20], &[1, 120], &[9, -40]];
    let tables = [table("ctts", 1, &waits), table("stss", 0, &[&[1], &[11]])].concat();
    assert_eq!(lead_of(&file(&[track("vide", false, &tables)])), Some(0.2));
}

/// "`stps` has QuickTime's of an open GOP" (mp4.rs, `Boxes::lead`): MPEG-2 in
/// a MOV has all its keyframes but the first there.
#[test]
fn quicktimes_partial_keyframes_count_as_well() {
    let waits: [&[i32]; 3] = [&[10, 20], &[1, 80], &[9, 0]];
    let tables = [table("ctts", 0, &waits), table("stss", 0, &[&[1]]), table("stps", 0, &[&[11]])].concat();
    assert_eq!(lead_of(&file(&[track("vide", true, &tables)])), Some(0.1));
}

/// The picture's track is found after the sound's, the index after the frames,
/// and both kinds of a box's size and of a track's header are read ("four bytes
/// both", "or too long for four bytes, and in eight more"; "of eight bytes each
/// in version 1").
#[test]
fn the_pictures_index_is_found_wherever_it_is() {
    let sound = track("soun", true, &table("stts", 0, &[&[100, 1024]]));
    assert_eq!(lead_of(&file(&[sound.clone(), track("vide", true, &picture(160))])), Some(0.2));
    assert_eq!(lead_of(&file(&[sound])), None, "no picture");

    // The frames first, in a box of the long kind; the index to the end.
    let index = boxed("moov", &track("vide", true, &picture(160)));
    let frames = [&1u32.to_be_bytes()[..], b"mdat", &80u64.to_be_bytes(), &[7; 64]].concat();
    assert_eq!(lead_of(&[&frames[..], &0u32.to_be_bytes(), &index[4..]].concat()), Some(0.2));

    let mut header = vec![1; 20];
    header.extend(600u32.to_be_bytes());
    let tables = boxed("minf", &boxed("stbl", &picture(160)));
    let kind = boxed("hdlr", &[&[0; 8][..], b"vide", &[0; 12]].concat());
    let media = boxed("mdia", &[boxed("mdhd", &header), kind, tables].concat());
    assert_eq!(
        lead_of(&file(&[boxed("trak", &[media, boxed("edts", &table("elst", 0, &[&[1]]))].concat())])),
        Some(0.2)
    );
}

/// "None if the file has no picture, or isn't an MP4 or MOV file", and 0 of "a
/// fragmented file" (mp4.rs, `lead`). A damaged one ends the reading, wherever
/// it's cut short and whatever its sizes say.
#[test]
fn a_file_that_isnt_one_or_is_damaged_has_no_lead_to_tell() {
    assert_eq!(lead_of(b""), None);
    assert_eq!(lead_of(&[0x1A, 0x45, 0xDF, 0xA3, 0xA3, 0x42, 0x86, 0x81, 1, 0x42, 0xF7]), None, "Matroska");
    assert_eq!(lead(Path::new("/nonexistent/a.mp4")), None);
    assert_eq!(lead_of(&file(&[track("vide", true, &table("stts", 0, &[]))])), Some(0.0), "fragmented");

    let whole = open_gop();
    let index = whole.len() - 72;
    for cut in 0..index {
        let lead = lead_of(&whole[..cut]);
        assert!(lead.is_none_or(|lead| lead <= 0.2), "cut at {cut}: {lead:?}");
    }
    // Every size and count, and all else, said to be far too much and nothing.
    for at in 0..index {
        for byte in [0x00, 0xFF] {
            let mut damaged = whole.clone();
            damaged[at] = byte;
            lead_of(&damaged);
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
    assert_eq!(lead_of(&[empty.repeat(20), open_gop()].concat()), Some(0.2));
    assert_eq!(lead_of(&[empty.repeat(20_000), open_gop()].concat()), None, "20,000 boxes");

    let endless = |name: &str, body: &[u8]| [&[0; 4], name.as_bytes(), body].concat();
    let waits: [&[i32]; 3] = [&[10, 40], &[1, 160], &[9, 0]];
    let keyframes = [&[0; 4], &u32::MAX.to_be_bytes()[..], &1u32.to_be_bytes(), &11u32.to_be_bytes()].concat();
    let tables = [table("ctts", 0, &waits), endless("stss", &keyframes)].concat();
    let header = [&[0; 12], &600u32.to_be_bytes()[..]].concat();
    let kind = [&[0; 8][..], b"vide", &[0; 12]].concat();
    let info = endless("minf", &endless("stbl", &tables));
    let media = endless("mdia", &[boxed("mdhd", &header), boxed("hdlr", &kind), info].concat());
    let edits = boxed("edts", &table("elst", 0, &[&[6000, 40, 0x1_0000]]));
    let index = endless("moov", &endless("trak", &[edits, media].concat()));

    let dir = TempDir::new("mp4-endless");
    let path = dir.join("a.mp4");
    std::fs::write(&path, index).unwrap();
    let long = |megabytes: u64| {
        std::fs::File::options().write(true).open(&path).unwrap().set_len(megabytes << 20).unwrap();
        lead(&path)
    };
    assert_eq!(long(1), Some(0.2), "a table of 1 MB");
    assert_eq!(long(80), None, "one of 80 MB");
}
