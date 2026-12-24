//! The specs of `downloaded`, what an install wouldn't download again, and
//! of a removal ended partway. The pack is the kit's (`testkit::Addon`),
//! laid out as an install leaves it.

use super::*;
use crate::testkit::{Addon, TempDir};

/// A pack folder with the kit's pack for it, and the sizes of its files.
fn pack(name: &str) -> (TempDir, PathBuf, Addon, Vec<u64>) {
    let dir = TempDir::new(name);
    let pack = dir.join("gpu");
    let addon = Addon::at(&pack);
    let sizes = addon.files().iter().map(|(_, bytes)| bytes.len() as u64).collect();
    (dir, pack, addon, sizes)
}

/// Staging with part 1 unpacked, a library of it there and listed.
fn staged(pack: &Path) -> PathBuf {
    let staging = staging_dir(pack);
    let libs = lib_dir(&staging);
    fs::create_dir_all(&libs).unwrap();
    fs::write(libs.join("libonnxruntime.so"), b"a library").unwrap();
    let part = Unpacked::of(1, &libs, vec!["libonnxruntime.so".into()]).unwrap();
    record_unpacked(&staging, &[part]).unwrap();
    staging
}

/// Before an install, nothing; after one stopped, its unpacked parts at the
/// size they were downloaded, and the bytes it has of the others, whole or
/// not; once installed, everything (`downloaded`).
#[test]
fn what_is_downloaded_is_what_an_install_has() {
    let (_dir, pack, addon, sizes) = pack("gpu-downloaded");
    assert_eq!(downloaded(&pack), 0);
    let staging = staged(&pack);
    assert_eq!(downloaded(&pack), sizes[0]);
    fs::write(archive_of(&staging, 2), &addon.files()[1].1).unwrap();
    fs::write(net::part_of(&archive_of(&staging, 3)), &addon.files()[2].1[..300]).unwrap();
    assert_eq!(downloaded(&pack), sizes[0] + sizes[1] + 300);
    // A listed part's archive, which a quit can leave, isn't counted twice.
    fs::write(archive_of(&staging, 1), &addon.files()[0].1).unwrap();
    assert_eq!(downloaded(&pack), sizes[0] + sizes[1] + 300);
    fs::remove_dir_all(&staging).unwrap();
    fs::create_dir_all(&pack).unwrap();
    fs::write(marker(&pack), PACK_VERSION).unwrap();
    assert_eq!(downloaded(&pack), download_size(&pack));
}

/// What the next install would start over isn't counted: a file longer than
/// it should be, a part whose library is gone, and staging of another pack
/// version (`downloaded`: "None of a staging folder it would start over";
/// net.rs `had_of`: "none of a file longer than it should be").
#[test]
fn what_would_start_over_is_not_counted() {
    let (_dir, pack, addon, sizes) = pack("gpu-downloaded-over");
    let staging = staged(&pack);
    let mut long = addon.files()[1].1.clone();
    long.push(0);
    fs::write(net::part_of(&archive_of(&staging, 2)), long).unwrap();
    assert_eq!(downloaded(&pack), sizes[0]);
    fs::write(net::part_of(&archive_of(&staging, 3)), &addon.files()[2].1[..300]).unwrap();
    fs::remove_file(lib_dir(&staging).join("libonnxruntime.so")).unwrap();
    assert_eq!(downloaded(&pack), 300);
    fs::write(done_list(&staging), "1\n").unwrap();
    assert_eq!(downloaded(&pack), 0);
}

/// A removal that can't finish doesn't leave a pack that counts as
/// installed with its libraries gone (`uninstall`: "Its marker goes first").
/// Here a library can't be deleted: its folder allows no changes (root can
/// all the same, and then the pack is gone whole).
#[cfg(unix)]
#[test]
fn a_removal_ended_partway_leaves_nothing_installed() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, pack, _addon, _) = pack("gpu-removal-partway");
    let libs = lib_dir(&pack);
    fs::create_dir_all(&libs).unwrap();
    fs::write(libs.join("libcudart.so.12"), b"a library").unwrap();
    fs::write(marker(&pack), PACK_VERSION).unwrap();
    fs::set_permissions(&libs, fs::Permissions::from_mode(0o500)).unwrap();
    let _ = uninstall(&pack);
    let counts = is_installed(&pack);
    if libs.exists() {
        fs::set_permissions(&libs, fs::Permissions::from_mode(0o700)).unwrap();
    }
    assert!(!counts, "installed, its libraries maybe gone");
}

/// Removing a pack whose folder is a link takes the link away and leaves
/// the folder it's to as it was (`uninstall`: "Of a folder that's a link
/// only the link goes").
#[cfg(unix)]
#[test]
fn removing_a_linked_pack_leaves_the_folder_it_is_to() {
    let (dir, pack, _addon, _) = pack("gpu-removal-linked");
    let theirs = dir.join("theirs");
    fs::create_dir_all(&theirs).unwrap();
    fs::write(theirs.join("installed"), b"precious").unwrap();
    std::os::unix::fs::symlink(&theirs, &pack).unwrap();
    uninstall(&pack).unwrap();
    assert!(fs::symlink_metadata(&pack).is_err(), "the link was kept");
    assert_eq!(fs::read(theirs.join("installed")).unwrap(), b"precious");
}
