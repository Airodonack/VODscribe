//! The library's small files are never written through a link: a library
//! brought from elsewhere can hold one, to a file of the user's outside it,
//! where the app writes a file aside before it's renamed into place
//! (fresh.rs, `write`). The other writers' specs are beside them (clips.rs,
//! render.rs, fetch.rs, chat.rs, deps.rs, db.rs…).

use super::*;
use crate::testkit::{TempDir, Theirs};

/// The settings, the page's choices, the layers and what this computer
/// plays, each saved with a link where it's written aside: the link goes,
/// and what was saved is there.
#[test]
fn a_link_where_a_small_file_is_written_aside_is_not_written_through() {
    let dir = TempDir::new("links-small");
    let paths = Paths::new(dir.to_path_buf());
    type Save = fn(&Path);
    let saves: [(PathBuf, Save); 4] = [
        (paths.settings(), |at| settings::Settings::default().save(at).unwrap()),
        (paths.choices(), |at| choices::keep(at, &mut Default::default(), "vodscribe.volume", "0.4").unwrap()),
        (paths.layers(), |at| layers::save(at, &layers::load(at).unwrap()).unwrap()),
        (paths.playable(), |at| playable::Playable::default().save(at).unwrap()),
    ];
    for (at, save) in saves {
        let theirs = Theirs::new();
        if !theirs.linked_at(&at.with_extension("tmp")) {
            return;
        }
        save(&at);
        theirs.untouched();
        assert!(at.is_file() && !at.is_symlink(), "{} isn't a file of its own", at.display());
    }
}

/// A VOD's loudness is written aside under a name that says the process and
/// how many it has written, which a link could still have been left at.
#[test]
fn a_link_where_a_vod_s_loudness_is_written_aside_is_not_written_through() {
    let dir = TempDir::new("links-peaks");
    let theirs = Theirs::new();
    // More than this run of the tests writes.
    for n in 0..2000 {
        if !theirs.linked_at(&dir.join(format!("3.peaks.{}-{n}.tmp", std::process::id()))) {
            return;
        }
    }
    peaks::save(&dir, 3, &[1, 2, 3]).unwrap();
    theirs.untouched();
    assert!(!peaks::path(&dir, 3).is_symlink());
}
