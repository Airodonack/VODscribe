//! The specs of `place_folder`: a folder whose files another program holds
//! open for a moment is put in its place once they're let go. Only Windows
//! refuses the move meanwhile, so only there do those with a held file show
//! anything; they run everywhere.

use std::fs::File;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::*;

/// A folder to put in place, with a library in it: the two folders, and the library.
fn folders(name: &str) -> (TempDir, PathBuf, PathBuf, PathBuf) {
    let dir = TempDir::new(name);
    let (from, to) = (dir.join("pack.partial"), dir.join("pack"));
    std::fs::create_dir_all(from.join("lib")).unwrap();
    let library = from.join("lib").join("big.dll");
    std::fs::write(&library, b"library").unwrap();
    (dir, from, to, library)
}

/// Lets go of `file` after a second.
fn let_go_soon(file: File) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(1));
        drop(file);
    })
}

#[test]
fn a_folder_takes_the_place_of_the_one_there() {
    let (_dir, from, to, _) = folders("placed");
    std::fs::create_dir_all(&to).unwrap();
    std::fs::write(to.join("old"), b"old").unwrap();
    place_folder(&from, &to, &AtomicBool::new(false)).unwrap();
    assert_eq!(std::fs::read(to.join("lib").join("big.dll")).unwrap(), b"library");
    assert!(!to.join("old").exists() && !from.exists());
}

/// "it's tried again for as long as `HELD`": a file of the folder's, and one
/// of the folder it replaces.
#[test]
fn a_folder_with_a_file_held_open_is_placed_once_its_let_go() {
    let (_dir, from, to, library) = folders("placed-held");
    let held = let_go_soon(File::open(library).unwrap());
    place_folder(&from, &to, &AtomicBool::new(false)).unwrap();
    assert!(to.join("lib").join("big.dll").is_file() && !from.exists());
    held.join().unwrap();

    let (_dir, from, to, _) = folders("placed-onto-held");
    std::fs::create_dir_all(&to).unwrap();
    std::fs::write(to.join("old.dll"), b"old").unwrap();
    let held = let_go_soon(File::open(to.join("old.dll")).unwrap());
    place_folder(&from, &to, &AtomicBool::new(false)).unwrap();
    assert!(to.join("lib").join("big.dll").is_file() && !to.join("old.dll").exists());
    held.join().unwrap();
}

/// "or till `cancel`, which leaves `from` as it is".
#[test]
fn a_cancel_ends_the_wait_for_a_held_file() {
    let (_dir, from, to, library) = folders("placed-canceled");
    let held = File::open(&library).unwrap();
    let (begun, cancel) = (Instant::now(), AtomicBool::new(false));
    let placed = std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(Duration::from_millis(500));
            cancel.store(true, Ordering::Relaxed);
        });
        place_folder(&from, &to, &cancel)
    });
    assert!(begun.elapsed() < Duration::from_secs(5), "a cancel waited {:?}", begun.elapsed());
    // (Only Windows had anything to wait for.)
    if cfg!(windows) {
        assert!(is_canceled(&placed.unwrap_err()));
        assert!(library.is_file() && !to.exists());
        drop(held);
        place_folder(&from, &to, &AtomicBool::new(false)).unwrap();
    }
    assert!(to.join("lib").join("big.dll").is_file());
}

/// A folder that isn't there won't be in a moment: said at once.
#[test]
fn a_folder_that_cant_be_placed_for_another_reason_says_so_at_once() {
    let (_dir, from, to, _) = folders("placed-missing");
    std::fs::remove_dir_all(&from).unwrap();
    let begun = Instant::now();
    let e = place_folder(&from, &to, &AtomicBool::new(false)).unwrap_err();
    assert_eq!(e.downcast_ref::<std::io::Error>().map(|e| e.kind()), Some(std::io::ErrorKind::NotFound));
    assert!(begun.elapsed() < Duration::from_secs(5));
}
