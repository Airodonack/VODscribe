//! The specs of peaks.rs: a VOD's loudness over time, ten levels a second,
//! read from a file here, saved whole, put at its place by a section's
//! stretch, and tidied.

use super::*;
use crate::testkit::{Ffmpeg, Media, real};

/// Ten levels a second, each the loudness (RMS) of its tenth of a second on
/// a log scale from 60 dB below full scale (0) to full scale (255) (peaks.rs,
/// module doc: "one byte per tenth of a second"; `Levels::flush`: "its
/// loudness (RMS) on a log scale … as loudness is heard").
#[test]
fn loudness_is_a_level_for_each_tenth_of_a_second() {
    let mut levels = Levels::default();
    // Silence, then a full-scale square wave, then a 60 dB quieter one,
    // fed in uneven pieces, then half a window.
    let mut samples = vec![0.0; Levels::WINDOW];
    samples.extend((0..Levels::WINDOW).map(|i| if i % 2 == 0 { 1.0 } else { -1.0 }));
    samples.extend((0..Levels::WINDOW).map(|i| if i % 2 == 0 { 0.001 } else { -0.001 }));
    samples.extend((0..Levels::WINDOW / 2).map(|_| 0.1));
    for piece in samples.chunks(777) {
        levels.push(piece);
    }
    assert_eq!(levels.finish(), [0, 255, 0, 170], "-20 dB is two thirds of the way up");
}

/// A stretch transcribed from a section of its own adds that section's
/// levels at their place, zeros where nothing was read (peaks.rs, module
/// doc: "A stretch transcribed from a section of its own adds that
/// section's levels at their place (`merge`), with zeros where nothing was
/// read"; 0.7.4 Fixes: "A request paused or failed after its audio came
/// showed levels only up to where it stopped").
#[test]
fn a_sections_levels_go_at_their_place_among_the_saved_ones() {
    assert_eq!(merged(Vec::new(), 0.3, &[7, 8]), [0, 0, 0, 7, 8], "zeros before");
    assert_eq!(merged(vec![1, 2, 3, 4, 5, 6], 0.2, &[7, 8]), [1, 2, 7, 8, 5, 6], "over what was there");
    assert_eq!(merged(vec![1, 2, 3], 0.2, &[7, 8]), [1, 2, 7, 8], "on past its end");
    let dir = crate::TempDir::new("peaks-merge");
    merge(&dir, 3, 1.0, &[9]).unwrap();
    merge(&dir, 3, 0.0, &[4]).unwrap();
    assert_eq!(load(&dir, 3).unwrap(), [4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 9]);
}

/// Saved again, a VOD's levels are the new ones, whole, with nothing
/// written aside left (peaks.rs `save`: "Written aside and renamed, so a
/// reader never sees half a file, even with two writers at once").
#[test]
fn a_saved_loudness_replaces_the_one_before_whole() {
    let dir = crate::TempDir::new("peaks-save");
    save(&dir, 3, &[1, 2, 3]).unwrap();
    save(&dir, 4, &[4]).unwrap();
    save(&dir, 3, &[5, 6]).unwrap();
    assert_eq!(load(&dir, 3).unwrap(), [5, 6]);
    assert_eq!(load(&dir, 4).unwrap(), [4], "another VOD's is its own");
    let mut left: Vec<_> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    left.sort();
    assert_eq!(left, ["3.peaks", "4.peaks"], "no file written aside is left");
}

/// Two writers at once each leave a whole file, one or the other's, never a
/// mix or half (peaks.rs `put`: "even with two writers at once").
#[test]
fn two_writers_at_once_leave_a_whole_file() {
    let dir = crate::TempDir::new("peaks-two");
    let (a, b) = (vec![1u8; 50_000], vec![2u8; 70_000]);
    std::thread::scope(|scope| {
        for _ in 0..20 {
            scope.spawn(|| save(&dir, 3, &a).unwrap());
            scope.spawn(|| save(&dir, 3, &b).unwrap());
        }
    });
    let saved = load(&dir, 3).unwrap();
    assert!(saved == a || saved == b, "{} bytes, a mix", saved.len());
}

/// Levels saved with no file noted are a file's while it hasn't changed
/// since: not once it's newer, but still if it's gone, or dated ahead of the
/// clock, which would have it read at every look (peaks.rs `are_of`: "go by
/// the dates: not once the file has changed since, unless it's dated ahead of
/// the clock"; "A file that can't be looked at says nothing against them").
#[test]
fn saved_levels_are_a_files_until_it_changes() {
    let dir = crate::TempDir::new("peaks-of");
    let file = dir.join("kept.mp4");
    fs::write(&file, b"video").unwrap();
    assert!(!are_of(&dir, 3, &file), "none saved");
    save(&dir, 3, &[1, 2, 3]).unwrap();
    let dated =
        |path: &Path, at: SystemTime| fs::File::options().write(true).open(path).unwrap().set_modified(at).unwrap();
    let minute = std::time::Duration::from_secs(60);
    let saved = SystemTime::now() - minute * 10;
    dated(&path(&dir, 3), saved);
    let of_a_file_from = |at| {
        dated(&file, at);
        are_of(&dir, 3, &file)
    };
    assert!(of_a_file_from(saved - minute), "there before them");
    assert!(of_a_file_from(saved), "as they were saved");
    assert!(!of_a_file_from(saved + minute), "changed since");
    assert!(of_a_file_from(SystemTime::now() + minute * 60), "from the future");
    fs::remove_file(&file).unwrap();
    assert!(are_of(&dir, 3, &file), "gone");
}

/// Levels noted as a file's aren't another's put in its place, though it's an
/// older one, or as long: only that file's, as it was then (peaks.rs
/// `mark_of`: "What tells `file` from another in its place, whatever its
/// date, and from itself since it changed").
#[test]
fn levels_noted_as_a_files_arent_anothers_in_its_place() {
    let dir = crate::TempDir::new("peaks-noted");
    let file = dir.join("kept.mp4");
    let minute = std::time::Duration::from_secs(60);
    let then = SystemTime::now() - minute * 10;
    let holds = |bytes: &[u8], at: SystemTime| {
        fs::write(&file, bytes).unwrap();
        fs::File::options().write(true).open(&file).unwrap().set_modified(at).unwrap();
        are_of(&dir, 3, &file)
    };
    assert!(!holds(b"video", then), "none saved");
    save_of(&dir, 3, &[1, 2, 3], mark_of(&file).as_deref()).unwrap();
    assert!(holds(b"video", then), "as it was read");
    assert!(!holds(b"another", then), "of the same date");
    assert!(!holds(b"other", then - minute), "older, as long");
    assert!(holds(b"video", then), "put back");
    fs::remove_file(&file).unwrap();
    assert!(are_of(&dir, 3, &file), "gone");
}

/// A stretch's levels put among a VOD's leave no file noted: they came from
/// its download, not that file (peaks.rs `save`: "of no file noted").
#[test]
fn levels_with_a_stretchs_among_them_are_noted_as_no_files() {
    let dir = crate::TempDir::new("peaks-unnoted");
    save(&dir, 3, &[1]).unwrap();
    assert_eq!(noted(&dir, 3), None);
    save_of(&dir, 3, &[1], Some("5 1")).unwrap();
    assert!(noted(&dir, 3).is_some());
    merge(&dir, 3, 0.0, &[2]).unwrap();
    assert_eq!(noted(&dir, 3), None);
}

/// Removing a VOD deletes its levels, and the note of what they're of
/// (peaks.rs `remove`).
#[test]
fn a_removed_vods_loudness_is_deleted() {
    let dir = crate::TempDir::new("peaks-remove");
    save_of(&dir, 3, &[1, 2, 3], Some("5 1")).unwrap();
    save(&dir, 4, &[4]).unwrap();
    remove(&dir, 3);
    assert_eq!((load(&dir, 3), noted(&dir, 3)), (None, None));
    assert_eq!(load(&dir, 4).unwrap(), [4]);
}

/// The start's tidying deletes the levels of VODs no longer in the library
/// (a VOD deleted while a download was writing one, say) and any left
/// half-written, and nothing else (peaks.rs `tidy`: "Removes the levels in
/// `dir` of VODs not in `library` …, and any left half-written. Any other
/// file there, or a link, isn't the app's and stays").
#[test]
fn tidying_deletes_the_loudness_of_vods_gone_and_what_was_left_half_written() {
    let dir = crate::TempDir::new("peaks-tidy");
    save_of(&dir, 3, &[1], Some("5 1")).unwrap();
    save_of(&dir, 4, &[4], Some("5 1")).unwrap();
    fs::write(dir.join("3.peaks.123.tmp"), b"half").unwrap();
    fs::write(dir.join("notes.txt"), b"x").unwrap();
    tidy(&dir, &[3]);
    let mut left: Vec<_> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    left.sort();
    assert_eq!(left, ["3.peaks", "3.peaks.of", "notes.txt"]);
}

/// A file with sound is read ten levels a second, to the end (peaks.rs
/// `read`: "Reads `input`'s levels with ffmpeg"). The fake ffmpeg's sound is
/// silence, so each level is the quietest.
#[test]
fn a_file_with_sound_is_read_a_level_for_each_tenth_of_a_second() {
    let dir = crate::TempDir::new("peaks-read-fake");
    let ffmpeg = Ffmpeg::at(dir.join("bin/ffmpeg"));
    let file = dir.join("a.m4a");
    Media::sound(2.5).write(&file);
    let levels = read(ffmpeg.path(), &file, &AtomicBool::new(false)).unwrap();
    assert_eq!(levels, vec![0u8; 25]);
}

/// A video without sound has no levels, rather than failing (peaks.rs
/// `read`: "none for a video without sound (saved as such, so it isn't read
/// again each time)").
#[test]
fn a_video_without_sound_has_no_levels() {
    let dir = crate::TempDir::new("peaks-silent");
    let ffmpeg = Ffmpeg::at(dir.join("bin/ffmpeg"));
    let file = dir.join("silent.mp4");
    Media { audio: None, ..Media::video(3.0) }.write(&file);
    assert_eq!(read(ffmpeg.path(), &file, &AtomicBool::new(false)).unwrap(), Vec::<u8>::new());
}

/// A file that isn't there fails, as no levels would pass for silence
/// (peaks.rs `read`).
#[test]
fn a_file_that_is_not_there_fails() {
    let dir = crate::TempDir::new("peaks-gone");
    let ffmpeg = Ffmpeg::at(dir.join("bin/ffmpeg"));
    assert!(read(ffmpeg.path(), &dir.join("gone.mkv"), &AtomicBool::new(false)).is_err());
}

/// Loudness is read from a real file as it sounds: two seconds of tone loud,
/// then a second of silence quiet. Skipped where ffmpeg isn't installed
/// (peaks.rs, module doc: "Read once from the audio while it's on this
/// computer").
#[test]
fn a_real_file_is_loud_where_it_sounds_and_quiet_where_it_does_not() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("peaks-read");
    let file = dir.join("a.m4a");
    let ok = std::process::Command::new(&ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=440:duration=2"])
        .args(["-af", "apad=pad_dur=1", "-c:a", "aac"])
        .arg(&file)
        .status()
        .unwrap();
    assert!(ok.success());
    let levels = read(&ffmpeg, &file, &AtomicBool::new(false)).unwrap();
    assert!((29..=31).contains(&levels.len()), "{}", levels.len());
    assert!(levels[5..15].iter().all(|&l| l > 150), "{levels:?}");
    assert!(levels[24..28].iter().all(|&l| l < 20), "{levels:?}");
}
