//! The specs of `looks.rs`: what a look at a path finds, and one a drive
//! doesn't answer.

use super::*;

use std::time::Instant;

use crate::testkit::tools::{At, hold_at};
use crate::testkit::{Gate, TempDir, eventually};

/// A file there, one deleted from a folder that's there, and one whose drive
/// is away are told apart (looks.rs `Seen`): a video on a drive unplugged
/// isn't lost.
#[test]
fn a_file_deleted_is_gone_and_one_on_a_drive_unplugged_is_away() {
    let dir = TempDir::new("looks");
    let file = dir.join("Day 1.mp4");
    std::fs::write(&file, b"video").unwrap();
    assert_eq!(at(&file), Seen::File);
    std::fs::remove_file(&file).unwrap();
    assert_eq!(at(&file), Seen::Gone);
    assert_eq!(at(&dir.join("Unplugged").join("Day 1.mp4")), Seen::Away);
}

/// A drive that doesn't answer is waited for once and then taken for away,
/// with all in that folder, till it answers; files elsewhere are found
/// meanwhile (looks.rs: "waited for only so long").
#[test]
fn a_drive_that_doesnt_answer_is_away_till_it_does() {
    let dir = TempDir::new("looks");
    let (share, here) = (dir.join("share"), dir.join("here"));
    let files = [share.join("Day 1.mp4"), share.join("Day 2.mp4"), here.join("Day 3.mp4")];
    for file in &files {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, b"video").unwrap();
    }
    let answers = Gate::new();
    for file in &files[..2] {
        hold_at(At::Look, file, &answers);
    }
    assert_eq!(at(&files[0]), Seen::Away);
    let asked = Instant::now();
    assert_eq!([at(&files[0]), at(&files[1])], [Seen::Away; 2]);
    assert!(asked.elapsed() < crate::testkit::tools::HELD_PATIENCE, "waited for again");
    assert_eq!(at(&files[2]), Seen::File);
    answers.open();
    eventually("the drive answers again", || at(&files[0]) == Seen::File && at(&files[1]) == Seen::File);
}
