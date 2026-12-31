//! A list kept in a file of yours, for the next start to clean up what the
//! end of the program cut short: entries of any bytes but nul.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

use crate::trace;

/// The entries the list at `store` holds; none if there's no list.
pub(crate) fn read(store: &Path) -> Vec<Vec<u8>> {
    let bytes = fs::read(store).unwrap_or_default();
    bytes.split(|b| *b == 0).filter(|entry| !entry.is_empty()).map(<[u8]>::to_vec).collect()
}

/// Writes the list, whole or not at all: each entry, then a nul; none, no
/// file. (Not flushed to the disk: what's listed long enough to matter
/// outlasts that.)
pub(crate) fn write(store: &Path, entries: impl IntoIterator<Item = Vec<u8>>) {
    let mut new = store.to_path_buf().into_os_string();
    new.push(".new");
    // One a kill left, or a link (your folder may have come from
    // elsewhere): a new file each time, never written through one.
    let saved = remove(Path::new(&new)).and_then(|()| {
        let bytes: Vec<u8> = entries.into_iter().flat_map(|entry| [entry, vec![0]].concat()).collect();
        if bytes.is_empty() {
            return remove(store);
        }
        File::create_new(&new)?.write_all(&bytes)?;
        fs::rename(&new, store)
    });
    if let Err(e) = saved {
        trace(&format!("the list {} couldn't be written: {e}", store.display()));
    }
}

/// Deletes the file at `path`; nothing there is no error.
fn remove(path: &Path) -> io::Result<()> {
    fs::remove_file(path).or_else(|e| if e.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
}
