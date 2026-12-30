//! The specs of `looks.rs`: what a look at a path finds, and one a drive
//! doesn't answer.

use super::*;

use std::time::Instant;

use crate::testkit::tools::{At, HURRY, hold_at};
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
    assert!(asked.elapsed() < PATIENCE / HURRY, "waited for again");
    assert_eq!(at(&files[2]), Seen::File);
    answers.open();
    eventually("the drive answers again", || at(&files[0]) == Seen::File && at(&files[1]) == Seen::File);
}

/// A file being added is waited for longer than an edit's footage, also while
/// another folder doesn't answer (looks.rs `PATIENCE_ADDING`: "a network
/// drive's disks can take half a minute to wake"), and then it's there.
#[test]
fn a_file_being_added_has_time_for_its_drive_to_wake() {
    let dir = TempDir::new("looks");
    let files = ["dead", "asleep", "dead too"].map(|folder| dir.join(folder).join("Day 1.mp4"));
    let gates = files.each_ref().map(|file| {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, b"video").unwrap();
        let gate = Gate::new();
        hold_at(At::Look, file, &gate);
        gate
    });
    let [dead, asleep, dead_too] = &files;
    assert_eq!(at(dead), Seen::Away);
    std::thread::scope(|s| {
        let added = s.spawn(|| answers(asleep, &AtomicBool::new(false)));
        gates[1].reached();
        // Looked at after it, and given up on before it.
        assert_eq!(at(dead_too), Seen::Away);
        gates[1].open();
        assert!(added.join().unwrap(), "given up on");
    });
    gates.iter().for_each(Gate::open);
}

/// A link to a drive that doesn't answer is away by itself: the files beside
/// it are found (looks.rs `SILENT`: "Of a link the path alone").
#[cfg(unix)]
#[test]
fn a_link_to_a_drive_that_doesnt_answer_leaves_its_folder_be() {
    let dir = TempDir::new("looks");
    let (link, beside) = (dir.join("Day 1.mp4"), dir.join("Day 2.mp4"));
    std::fs::write(&beside, b"video").unwrap();
    std::os::unix::fs::symlink(&beside, &link).unwrap();
    let gate = Gate::new();
    hold_at(At::Look, &link, &gate);
    assert_eq!(at(&link), Seen::Away);
    assert_eq!(at(&beside), Seen::File);
    let asked = Instant::now();
    assert_eq!(at(&link), Seen::Away);
    assert!(asked.elapsed() < PATIENCE / HURRY, "waited for again");
    gate.open();
    eventually("the drive answers again", || at(&link) == Seen::File);
}
