//! The specs of thumbs.rs: a site's image fetched once when a VOD is added
//! and kept, so showing the library doesn't tell the platforms' servers
//! what's in it. The network is the kit's (`testkit::net`); each test's
//! image has a host of its own.

use super::*;
use crate::testkit::net::{Net, Reply};

/// A JPEG's first bytes, which is all `image_ext` looks at.
const JPEG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3];

/// A link on a host no other test uses, which `net` says is public.
fn link(net: &Net, name: &str) -> String {
    let host = format!("thumbs-{name}-{}.example", std::process::id());
    net.public(&host);
    format!("https://{host}/thumb.jpg")
}

fn kept(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map(|d| d.map(|e| e.unwrap().file_name().into_string().unwrap()).collect())
        .unwrap_or_default();
    names.sort();
    names
}

/// An image is fetched into the thumbnails' folder as `<id>-<stamp>.<ext>`,
/// its kind read from its bytes, not from the link (thumbs.rs `fetch`:
/// "Downloads the image at `url` into `dir` as `<id>-<stamp>.<ext>`").
#[test]
fn a_sites_image_is_kept_under_the_vods_id_and_its_kind() {
    let net = Net::new();
    let url = link(&net, "kept");
    net.serves(&url, JPEG);
    let dir = crate::TempDir::new("thumbs-kept");
    let name = fetch(&url, &dir, 12).unwrap().unwrap();
    assert!(name.starts_with("12-") && name.ends_with(".jpg"), "{name}");
    assert!(mime(&name).is_some(), "served as a thumbnail");
    assert_eq!(fs::read(dir.join(&name)).unwrap(), JPEG);
    assert_eq!(kept(&dir), [name], "no part file is left");
}

/// Fetched again, a VOD's image is a file of its own beside the old one,
/// which goes only once the library names the new (thumbs.rs `save`: "What
/// the VOD had stays"): a fetch cut short, or a full disk, leaves the old.
#[test]
fn an_image_fetched_again_leaves_the_old_one_in_place() {
    let net = Net::new();
    let url = link(&net, "fresh");
    net.serves(&url, JPEG);
    let dir = crate::TempDir::new("thumbs-fresh");
    fs::write(dir.join("12-5.png"), b"the old one").unwrap();
    let new = fetch(&url, &dir, 12).unwrap().unwrap();
    assert_eq!(kept(&dir), [new, "12-5.png".into()]);
    assert_eq!(fs::read(dir.join("12-5.png")).unwrap(), b"the old one");
}

/// A link to the local network is never followed (0.3.0: "VODscribe won't
/// follow links to this computer or your local network."; thumbs.rs `fetch`:
/// "The site said where the image is; it must be out on the internet"): no
/// image, and nothing to try again.
#[test]
fn a_link_to_the_local_network_gives_no_image() {
    let net = Net::new();
    let host = format!("thumbs-router-{}.example", std::process::id());
    net.local(&host);
    net.serves(&format!("https://{host}/"), JPEG);
    let dir = crate::TempDir::new("thumbs-local");
    assert_eq!(fetch(&format!("https://{host}/thumb.jpg"), &dir, 1).unwrap(), None);
    assert!(kept(&dir).is_empty());
}

/// An image a site links to over http is asked for over https, as everything
/// is: asked for as linked it was refused before it was sent, and again at each
/// try, and the VOD had no picture (thumbs.rs `fetch`: "nearly every server of
/// an http link has it").
#[test]
fn an_image_linked_over_http_is_fetched_over_https() {
    let net = Net::new();
    let url = link(&net, "http");
    net.serves(&url, JPEG);
    let dir = crate::TempDir::new("thumbs-http");
    let name = fetch(&url.replace("https://", "http://"), &dir, 7).unwrap().expect("no picture");
    assert_eq!(kept(&dir), [name]);
}

/// A link that isn't a web link gives no image (thumbs.rs `fetch`, through
/// `net::public_url`: "VODscribe only follows web links").
#[test]
fn a_link_that_is_not_a_web_link_gives_no_image() {
    let dir = crate::TempDir::new("thumbs-file");
    assert_eq!(fetch("file:///etc/hostname", &dir, 1).unwrap(), None);
    assert!(kept(&dir).is_empty());
}

/// An image the site no longer has (a 4xx) is no image, not an error to try
/// again (thumbs.rs `fetch`: "`None` when there's no usable image there
/// (gone, or not an image); an error only for failures worth retrying").
#[test]
fn an_image_the_site_no_longer_has_gives_none() {
    let net = Net::new();
    let url = link(&net, "gone");
    net.answers(&url, 404);
    let dir = crate::TempDir::new("thumbs-gone");
    assert_eq!(fetch(&url, &dir, 1).unwrap(), None);
}

/// One taken down for good (410) is none either.
#[test]
fn an_image_taken_down_for_good_gives_none() {
    let net = Net::new();
    let url = link(&net, "taken-down");
    net.answers(&url, 410);
    let dir = crate::TempDir::new("thumbs-taken-down");
    assert_eq!(fetch(&url, &dir, 1).unwrap(), None);
}

/// An image the site refuses now (a limit, a network's sign-in, an address
/// that ran out) isn't one it doesn't have: it's tried again (thumbs.rs
/// `fetch`: "an error only for failures worth retrying").
#[test]
fn an_image_refused_is_an_error_to_try_again() {
    for status in [401, 403, 407] {
        let net = Net::new();
        let url = link(&net, &format!("refused-{status}"));
        net.answers(&url, status);
        let dir = crate::TempDir::new("thumbs-refused");
        assert!(fetch(&url, &dir, 1).is_err(), "{status}");
    }
}

/// A server error is a failure worth trying again (thumbs.rs `fetch`: "an
/// error only for failures worth retrying (network, server errors, …)").
#[test]
fn a_server_error_is_an_error_to_try_again() {
    let net = Net::new();
    let url = link(&net, "error");
    net.answers(&url, 503);
    let dir = crate::TempDir::new("thumbs-error");
    assert!(fetch(&url, &dir, 1).is_err());
    assert!(kept(&dir).is_empty());
}

/// Being told to slow down (429) is a failure worth trying again too, not an
/// image that's gone (net.rs `is_client_error`: "as opposed to a failure
/// worth retrying, which being told to slow down is too").
#[test]
fn being_told_to_slow_down_is_an_error_to_try_again() {
    let net = Net::new();
    let url = link(&net, "busy");
    net.answers(&url, 429);
    let dir = crate::TempDir::new("thumbs-busy");
    assert!(fetch(&url, &dir, 1).is_err());
}

/// A name that can't be looked up now (offline) is an error to try again,
/// not an image that's gone (thumbs.rs `fetch`: "an error only for failures
/// worth retrying (network, server errors, …)").
#[test]
fn a_name_that_does_not_resolve_is_an_error_to_try_again() {
    let dir = crate::TempDir::new("thumbs-offline");
    // `.invalid` never resolves, online or not.
    let error = fetch("https://thumbs-offline.invalid/thumb.jpg", &dir, 1).unwrap_err();
    assert!(!net::is_client_error(&error), "{error:#}");
    assert!(kept(&dir).is_empty());
}

/// A thumbnail link that is no link at all (no scheme) can never be fetched,
/// so it's no image, not a failure to try again at each launch for a week
/// (thumbs.rs `fetch`: "`None` when there's no usable image there …; an error
/// only for failures worth retrying (network, server errors, …)").
#[test]
fn a_thumbnail_link_that_is_no_link_gives_none() {
    let dir = crate::TempDir::new("thumbs-nolink");
    assert_eq!(fetch("not a link", &dir, 1).unwrap(), None);
}

/// What isn't an image is no image (thumbs.rs `fetch`: "`None` when there's
/// no usable image there (gone, or not an image)").
#[test]
fn a_page_that_is_not_an_image_gives_none() {
    let net = Net::new();
    let url = link(&net, "page");
    net.replies(&url, |_| Some(Reply::body("<html>sorry</html>")));
    let dir = crate::TempDir::new("thumbs-page");
    assert_eq!(fetch(&url, &dir, 1).unwrap(), None);
    assert!(kept(&dir).is_empty());
}

/// An image larger than any real thumbnail is no image, so a bogus link
/// can't fill the disk (thumbs.rs `MAX_BYTES`: "Larger than any real
/// thumbnail; stops a bogus URL from filling the disk").
#[test]
fn an_image_over_eight_megabytes_gives_none() {
    let net = Net::new();
    let url = link(&net, "big");
    let mut big = JPEG.to_vec();
    big.resize(8 * 1024 * 1024 + 1, 0);
    net.serves(&url, big);
    let dir = crate::TempDir::new("thumbs-big");
    assert_eq!(fetch(&url, &dir, 1).unwrap(), None);
    assert!(kept(&dir).is_empty());
}

/// Only the names this module writes are served as thumbnails (thumbs.rs
/// `mime`: "so the app serves nothing else as a thumbnail").
#[test]
fn only_thumbnail_names_are_served() {
    assert_eq!(mime("12.jpg"), Some("image/jpeg"));
    assert_eq!(mime("12-5.png"), Some("image/png"));
    assert_eq!(mime("12-5.gif"), Some("image/gif"));
    assert_eq!(mime("12-1791778286978.webp"), Some("image/webp"));
    assert_eq!(mime("12-.webp"), None);
    assert_eq!(mime("12-3-4.webp"), None);
    assert_eq!(mime("3.webp"), Some("image/webp"));
    assert_eq!(mime("../library.sqlite"), None);
    assert_eq!(mime("12.part"), None);
    assert_eq!(mime(".jpg"), None);
    assert_eq!(mime("1.jpg/../x"), None);
}

/// A VOD's thumbnails, which go with it, are only its own (thumbs.rs
/// `files`: "VOD `id`'s thumbnails in `dir`, by their names"): not VOD 12's
/// for VOD 1's, nor a file that is no thumbnail.
#[test]
fn a_vods_thumbnails_are_only_its_own() {
    let dir = crate::TempDir::new("thumbs-files");
    for name in ["1.jpg", "1-5.webp", "12-5.webp", "1.part", "notes.txt"] {
        fs::write(dir.join(name), b"x").unwrap();
    }
    let mut own = files(&dir, 1);
    own.sort();
    assert_eq!(own, [dir.join("1-5.webp"), dir.join("1.jpg")]);
    assert!(files(&dir.join("missing"), 1).is_empty(), "no folder, none");
}

/// A picture that was being written when the app was killed goes once the
/// VOD's is saved again, as it is at the next start, or with the VOD
/// (thumbs.rs `save`: "One the app was killed while writing goes now";
/// `files`: "and any half written"): VOD 12's isn't VOD 1's or 2's.
#[test]
fn a_picture_half_written_when_the_app_was_killed_goes() {
    let dir = crate::TempDir::new("thumbs-killed");
    for name in ["12-5.part", "12-5.png", "1-5.part", "2-5.part", "12-mine.part"] {
        fs::write(dir.join(name), JPEG).unwrap();
    }
    let new = save(&dir, 12, "jpg", JPEG).unwrap();
    let new = new.as_str();
    assert_eq!(kept(&dir), ["1-5.part", new, "12-5.png", "12-mine.part", "2-5.part"]);
    files(&dir, 1).iter().for_each(|file| fs::remove_file(file).unwrap());
    assert_eq!(kept(&dir), [new, "12-5.png", "12-mine.part", "2-5.part"]);
}

/// An image's kind is read from its first bytes (thumbs.rs `image_ext`).
#[test]
fn an_images_kind_is_read_from_its_bytes() {
    assert_eq!(image_ext(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("jpg"));
    assert_eq!(image_ext(b"\x89PNG\r\n"), Some("png"));
    assert_eq!(image_ext(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
    assert_eq!(image_ext(b"GIF89a"), Some("gif"));
    assert_eq!(image_ext(b"<html>"), None);
}
