//! Copying a file where something may be already, and may be stopped
//! (`copy_unless`).

use super::*;
use crate::testkit::{TempDir, Theirs};

/// A copy is the whole file, whatever its length, in place of what was there,
/// and never through a link there (fresh.rs: "never one opened there").
#[test]
fn a_copy_is_the_whole_file_in_place_of_what_was_there() {
    let dir = TempDir::new("fresh-copy");
    let (from, to) = (dir.join("from"), dir.join("to"));
    for length in [0, 5, BLOCK as usize, 2 * BLOCK as usize + 5] {
        let bytes: Vec<u8> = (0..length).map(|i| (i % 251) as u8).collect();
        fs::write(&from, &bytes).unwrap();
        fs::write(&to, b"what was there before").unwrap();
        assert!(copy_unless(&from, &to, || false).unwrap());
        assert!(fs::read(&to).unwrap() == bytes, "{length} bytes not copied as they are");
    }
    fs::remove_file(&to).unwrap();
    let theirs = Theirs::new();
    if theirs.linked_at(&to) {
        assert!(copy_unless(&from, &to, || false).unwrap());
        theirs.untouched();
        assert!(!to.is_symlink());
    }
}

/// A copy told to stop ends within a block (`BLOCK`), and says it did; one
/// that fails says why.
#[test]
fn a_copy_told_to_stop_ends_within_a_block() {
    let dir = TempDir::new("fresh-stopped");
    let (from, to) = (dir.join("from"), dir.join("to"));
    fs::write(&from, vec![1; 3 * BLOCK as usize]).unwrap();
    let asked = std::cell::Cell::new(0);
    let second = || asked.replace(asked.get() + 1) == 1;
    let whole = copy_unless(&from, &to, second).unwrap();
    // (A disk that clones has it all before it's asked again.)
    let written = fs::metadata(&to).unwrap().len();
    assert!((!whole && written == BLOCK) || (cfg!(target_os = "macos") && whole), "{whole}, {written} bytes");
    assert!(!copy_unless(&from, &to, || true).unwrap());
    assert!(copy_unless(&dir.join("none"), &to, || false).is_err());
}
