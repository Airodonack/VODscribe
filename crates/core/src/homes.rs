//! Where a VOD's and an edit's files are: each has a folder of its own, its
//! home, named for the VOD's site and the site's own id
//! (`sources/twitch.tv/v2901646294`) or for the edit's row (`edits/12`). A
//! clip's files are in the home of what it's on the clip bar of.
//!
//! ```text
//! sources/<site>/<id>/       a VOD (sources/local/<row id>/ for a file)
//! edits/<edit>/              an edit and its clip bar's clips
//!     media/                 a VOD's kept video; received/ a file dropped from another app;
//!                            given/ the names it's dragged into others under
//!     thumbs/ peaks/ storyboards/ footage/
//!     clips/ clip-thumbs/    clips' and edits' files, and their pictures
//! ```
//!
//! Until 0.7.5 all VODs and edits shared one home, the library's own folder,
//! and those added before still do: their files are never moved. Which home a
//! row has is kept on the row (`vods.folder`, `clips.folder`; none is the
//! shared one), written once, as it's added, and read into `Homes` as the
//! library opens. So a file is in one place, known from its row: it's never
//! looked for in two (but where 0.7.3 moved it: `db::moved_or_built`), and
//! how a home is named can change without moving any.
//! A home has the same folders whichever it is, and its files the same names,
//! which hold their row's id: whose a file is can be told from its name alone.
//!
//! A version from before 0.7.5 knows nothing of `folder`: it leaves it none on
//! the rows it adds, and has their files in the shared home, as they are here.
//! What it leaves in the home of a VOD removed there goes at the next start
//! (`library::finish_removed`).

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::Paths;
use crate::cache::real_folder;
use crate::library::{name_of, named_inside};

/// A folder holding files of VODs, clips and edits: one folder in it for
/// each kind. What a file is named in there is `Paths`' to say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Home(PathBuf);

impl Home {
    /// The videos kept from sites other than YouTube, Twitch and Kick, to play
    /// here (`pipeline::keeps_video`), as `<vod id>.<ext>`. Not a cache: a VOD's
    /// stays until it's deleted, or removed from the VOD. Beside the work dir,
    /// never in it, so clearing a VOD's work files after transcribing can't
    /// take its video.
    pub fn media(&self) -> PathBuf {
        self.0.join("media")
    }

    /// Files dropped from another app (`Paths::source_received`).
    pub fn received(&self) -> PathBuf {
        self.0.join("media").join("received")
    }

    /// VODs' videos under the names they're handed out by, each VOD's in a
    /// folder of its own (`Paths::given_names`): among the kept videos, so on
    /// their disk, as a hard link is (`given`).
    pub fn given(&self) -> PathBuf {
        self.0.join("media").join("given")
    }

    /// Local copies of VOD thumbnails. They could be fetched again, but they belong
    /// with the library, so Clear downloads (`Paths::cache_dirs`) leaves them.
    pub fn thumbs(&self) -> PathBuf {
        self.0.join("thumbs")
    }

    /// A VOD's loudness over time (`peaks`). Read from audio that may be
    /// gone since, so not a cache.
    pub fn peaks(&self) -> PathBuf {
        self.0.join("peaks")
    }

    /// Small frames of each file here, for the timeline's thumbnail and a
    /// file's picture (crates/player `storyboard`). Made again if gone, but
    /// slowly, so not a cache either.
    pub fn storyboards(&self) -> PathBuf {
        self.0.join("storyboards")
    }

    /// Stretches of VODs downloaded for clips and edits (`footage`).
    pub fn footage(&self) -> PathBuf {
        self.0.join("footage")
    }

    /// Clips' and edits' files, and the names they're handed out by.
    pub fn clips(&self) -> PathBuf {
        self.0.join("clips")
    }

    /// Clips' first frames (`Paths::clip_thumb`).
    pub fn clip_thumbs(&self) -> PathBuf {
        self.0.join("clip-thumbs")
    }

    /// Every folder a home may have, one inside another first.
    fn folders(&self) -> [PathBuf; 9] {
        [
            self.received(),
            self.given(),
            self.media(),
            self.thumbs(),
            self.peaks(),
            self.storyboards(),
            self.footage(),
            self.clips(),
            self.clip_thumbs(),
        ]
    }

    /// Removes its folders and itself, those that are empty.
    fn remove_empty(&self) {
        for folder in self.folders().iter().chain([&self.0]).filter(|folder| real_folder(folder)) {
            let _ = std::fs::remove_dir(folder);
        }
    }
}

/// The folders in `dir`, and the links in it; neither if `dir` isn't a
/// folder itself.
fn folders_in(dir: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let (mut folders, mut links) = (Vec::new(), Vec::new());
    let entries = real_folder(dir).then(|| std::fs::read_dir(dir).ok()).flatten();
    for entry in entries.into_iter().flatten().flatten() {
        // (An entry's type is its own: a link's isn't its target's.)
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => folders.push(entry.path()),
            Ok(kind) if kind.is_symlink() => links.push(entry.path()),
            _ => {}
        }
    }
    (folders, links)
}

/// Whether what's at `path` is a link itself.
pub(crate) fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// The folders there are on the disk in every home, the shared one's first
/// (`Paths::folders`): for tidying, which looks for the files no row names,
/// and for what's asked with no library open. Listed once for all that a
/// start tidies, as a library may have thousands of homes, most of them with
/// few of a home's folders.
#[derive(Debug)]
pub struct Folders {
    /// Each home, with the names of the folders in it; none for the shared
    /// one, which is the library's own folder and has others.
    homes: Vec<(Home, Option<Vec<OsString>>)>,
    /// The folders the homes are in, each before the one it's in.
    around: Vec<PathBuf>,
    links: Vec<PathBuf>,
}

impl Folders {
    /// Each home's folder of one kind (`Home::media`, say), where it has one.
    pub fn of(&self, kind: fn(&Home) -> PathBuf) -> Vec<PathBuf> {
        let there = |(home, names): &(Home, Option<Vec<OsString>>)| {
            let dir = kind(home);
            let first = dir.strip_prefix(&home.0).ok()?.iter().next()?;
            names.as_ref().is_none_or(|names| names.iter().any(|name| name == first)).then_some(dir)
        };
        self.homes.iter().filter_map(there).collect()
    }

    /// The links there are in place of the folders homes are in, of a home, or
    /// of a folder in one (a library from someone else may hold some). What
    /// they lead to is the user's: a home with one has no folder in `of`.
    pub fn links(&self) -> &[PathBuf] {
        &self.links
    }

    /// Every folder of a home of its own, the home, and those they're in,
    /// each before the one it's in.
    pub(crate) fn own(&self) -> Vec<PathBuf> {
        let homes = self.homes.iter().filter(|(_, names)| names.is_some());
        let mut own: Vec<PathBuf> =
            homes.flat_map(|(home, _)| home.folders().into_iter().chain([home.0.clone()])).collect();
        own.extend(self.around.iter().cloned());
        own
    }
}

/// The rows whose home isn't the shared one: each VOD's and each clip's
/// folder by its id, as its row has it (`folder`). A row deleted since stays:
/// its id is never given again, and what's left of its files is found by it.
#[derive(Debug, Default)]
pub(crate) struct Homes {
    vods: HashMap<i64, String>,
    clips: HashMap<i64, String>,
}

impl Paths {
    /// Every home there is on the disk (`Folders`), whether a row has it or
    /// not. One with a link where a folder of its own would be, or reached
    /// through one, is left out, and the link is among `Folders::links`.
    pub fn folders(&self) -> Folders {
        let mut homes = vec![(self.shared(), None)];
        let mut links: Vec<PathBuf> = [self.sources(), self.edits()].into_iter().filter(|dir| is_link(dir)).collect();
        let (sites, linked) = folders_in(&self.sources());
        links.extend(linked);
        for dir in sites.iter().chain([&self.edits()]) {
            let (found, linked) = folders_in(dir);
            links.extend(linked);
            for home in found {
                let (folders, mut linked) = folders_in(&home);
                let names = folders.iter().filter_map(|dir| dir.file_name()).map(OsString::from).collect();
                let home = Home(home);
                // (A link by another name is nothing the app goes through.)
                linked.retain(|link| home.folders().contains(link));
                let among_videos = [home.received(), home.given()].into_iter().filter(|dir| is_link(dir));
                linked.extend(among_videos.filter(|_| folders.contains(&home.media())));
                if linked.is_empty() {
                    homes.push((home, Some(names)));
                }
                links.extend(linked);
            }
        }
        let mut around = sites;
        around.extend([self.sources(), self.edits()].into_iter().filter(|dir| real_folder(dir)));
        Folders { homes, around, links }
    }

    /// The home shared by the VODs and edits added before 0.7.5: the
    /// library's own folder.
    pub fn shared(&self) -> Home {
        Home(self.local.clone())
    }

    /// Where VOD `vod_id`'s files are.
    pub fn vod_home(&self, vod_id: i64) -> Home {
        self.home(self.homes.read().unwrap().vods.get(&vod_id))
    }

    /// Where clip (or edit) `clip_id`'s files are.
    pub fn clip_home(&self, clip_id: i64) -> Home {
        self.home(self.homes.read().unwrap().clips.get(&clip_id))
    }

    /// Where clip `clip_id`'s files are; if no row says, as the clip is gone,
    /// the home `file`, one it had, is named to be in, whichever library's
    /// folder that is in.
    pub(crate) fn clip_home_as(&self, clip_id: i64, file: &Path) -> Home {
        let named = || {
            let mut names = file.components().rev().skip(1).map(|c| c.as_os_str().to_str());
            let mut next = || names.next().flatten();
            let ("clips", id, around) = (next()?, next()?, next()?) else { return None };
            is_home(match around {
                "edits" => format!("edits/{id}"),
                site => (next()? == "sources").then(|| format!("sources/{site}/{id}"))?,
            })
        };
        let known = self.homes.read().unwrap().clips.get(&clip_id).cloned();
        self.home(known.or_else(named).as_ref())
    }

    /// Where the files of a VOD added as row `vod_id`, `platform`'s
    /// `platform_id`, would be (`source_folder`).
    pub(crate) fn source_home(&self, vod_id: i64, platform: &str, platform_id: &str) -> Home {
        self.home(Some(&source_folder(vod_id, platform, platform_id)))
    }

    /// Whether something is where the files of a VOD added as row `vod_id`
    /// would go, if that's named for the row (`source_folder`): a site's is
    /// the same whichever row has it.
    pub(crate) fn has_row_folder(&self, vod_id: i64, platform: &str, platform_id: &str) -> bool {
        let folder = source_folder(vod_id, platform, platform_id);
        folder == local_folder(vod_id) && std::fs::symlink_metadata(self.home(Some(&folder)).0).is_ok()
    }

    /// Whether something is where the files of an edit added as row `clip_id`
    /// would go (`edit_folder`).
    pub(crate) fn has_edit_folder(&self, clip_id: i64) -> bool {
        std::fs::symlink_metadata(self.home(Some(&edit_folder(clip_id))).0).is_ok()
    }

    fn home(&self, folder: Option<&String>) -> Home {
        let Some(folder) = folder else { return self.shared() };
        Home(folder.split('/').fold(self.local.clone(), |path, name| path.join(name)))
    }

    /// The home `folder` names, as a row has it, if it's one of its own; None
    /// too if it's reached through a link, or has one among its folders.
    pub(crate) fn own_home(&self, folder: &str) -> Option<Home> {
        let home = self.home(Some(&is_home(folder.to_owned())?));
        let around = home.0.ancestors().skip(1).take_while(|dir| *dir != self.local);
        let linked = around.chain([home.0.as_path()]).any(is_link) || home.folders().iter().any(|dir| is_link(dir));
        (!linked).then_some(home)
    }

    /// The homes files of VOD `vod_id` may be left in, for erasing it: its
    /// own, and the shared one, where a version from before 0.7.5, opened on
    /// this library since, puts what it makes. (By their names they're this
    /// VOD's in either.)
    pub fn homes_left(&self, vod_id: i64) -> Vec<Home> {
        let (own, shared) = (self.vod_home(vod_id), self.shared());
        if own == shared { vec![own] } else { vec![own, shared] }
    }

    /// Where clip `clip_id`'s file may have been handed out under the names
    /// it's known by (`Paths::clip_names`): in its home, and in the shared
    /// one, where a version from before 0.7.5 makes them.
    pub fn clip_names_left(&self, clip_id: i64) -> Vec<PathBuf> {
        let (own, shared) = (self.clip_home(clip_id), self.shared());
        let homes = if own == shared { vec![own] } else { vec![own, shared] };
        homes.iter().map(|home| home.clips().join(clip_id.to_string())).collect()
    }

    /// The folder of clips' files that `file`, wherever it is, is named to be
    /// in, if that's one of this library's homes'.
    pub fn clips_with(&self, file: &Path) -> Option<PathBuf> {
        self.folder_with(file, Home::clips)
    }

    /// The folder of VODs' videos' names (`Home::given`) that `file` is named
    /// to be in, as `clips_with`.
    pub(crate) fn given_with(&self, file: &Path) -> Option<PathBuf> {
        self.folder_with(file, Home::given)
    }

    /// The folder of its `kind` in this library's homes that `file` is named
    /// to be in, if any (`library::named_inside`: in any case on Windows and
    /// macOS).
    fn folder_with(&self, file: &Path, kind: fn(&Home) -> PathBuf) -> Option<PathBuf> {
        let shared = kind(&self.shared());
        if named_inside(file, &shared) {
            return Some(shared);
        }
        if !named_inside(file, &self.local) {
            return None;
        }
        let mut names = file.components().skip(self.local.components().count()).map(|c| name_of(c.as_os_str()));
        let folder = match names.next()?.as_str() {
            "sources" => format!("sources/{}/{}", names.next()?, names.next()?),
            "edits" => format!("edits/{}", names.next()?),
            _ => return None,
        };
        let dir = kind(&self.home(Some(&is_home(folder)?)));
        named_inside(file, &dir).then_some(dir)
    }

    /// Removes the folders of VOD `vod_id`'s home that hold nothing, and the
    /// home (its name tells what VOD it was), once the VOD is erased. Only
    /// with the library held, so it isn't being added again; and not while
    /// another row has that home (the VOD added again as this one's erased).
    pub fn remove_emptied(&self, vod_id: i64) {
        let folder = {
            let homes = self.homes.read().unwrap();
            let Some(folder) = homes.vods.get(&vod_id) else { return };
            if homes.vods.iter().any(|(id, theirs)| *id != vod_id && theirs == folder) {
                return;
            }
            folder.clone()
        };
        self.home(Some(&folder)).remove_empty();
    }

    /// At start, before anything is made: removes those of `folders`' homes
    /// that hold nothing and are no row's, left by VODs and edits erased, and
    /// the folders they were in if that leaves them empty.
    pub fn remove_empty_homes(&self, folders: &Folders) {
        let rows: HashSet<PathBuf> = {
            let homes = self.homes.read().unwrap();
            homes.vods.values().chain(homes.clips.values()).map(|folder| self.home(Some(folder)).0).collect()
        };
        let own = folders.homes.iter().filter(|(_, names)| names.is_some()).map(|(home, _)| home);
        for home in own.filter(|home| !rows.contains(&home.0)) {
            home.remove_empty();
        }
        for dir in &folders.around {
            let _ = std::fs::remove_dir(dir);
        }
    }

    /// Takes the homes the library's rows have, as it's opened: each VOD's id
    /// and folder, each clip's. An id with no row there stays as it is: it's
    /// another connection's, being added, or erased.
    pub(crate) fn know_homes(&self, vods: Vec<(i64, Option<String>)>, clips: Vec<(i64, Option<String>)>) {
        let mut homes = self.homes.write().unwrap();
        for (id, folder) in vods {
            set(&mut homes.vods, id, folder);
        }
        for (id, folder) in clips {
            set(&mut homes.clips, id, folder);
        }
    }

    /// VOD `vod_id`, just added, has its files in `folder` (none: the shared home).
    pub(crate) fn set_vod_home(&self, vod_id: i64, folder: Option<String>) {
        set(&mut self.homes.write().unwrap().vods, vod_id, folder);
    }

    /// Clip `clip_id`, just added, has its files in `folder`, as `set_vod_home`.
    pub(crate) fn set_clip_home(&self, clip_id: i64, folder: Option<String>) {
        set(&mut self.homes.write().unwrap().clips, clip_id, folder);
    }

    /// Forgets every home: the library is set aside, and the next one's ids
    /// start again at 1.
    pub(crate) fn forget_homes(&self) {
        *self.homes.write().unwrap() = Homes::default();
    }
}

/// (An id an insert rolled back had may be another row's now, with another
/// home or none, so what was kept for it is replaced.)
fn set(homes: &mut HashMap<i64, String>, id: i64, folder: Option<String>) {
    match folder.and_then(is_home) {
        Some(folder) => homes.insert(id, folder),
        None => homes.remove(&id),
    };
}

/// `folder`, a row's, if it's a home as `source_folder` and `edit_folder`
/// name them, or a later version may: anything else is read as none, so no
/// path built from it can leave the library's folders.
///
/// So a version that names homes in a way this doesn't read has to mark the
/// library as one this isn't to open (`newer`, "The mark"): here, its rows'
/// files would be looked for, and new ones made, in the shared home.
fn is_home(folder: String) -> Option<String> {
    let safe = |name: &&str| {
        let ours = |c: char| matches!(c, 'a'..='z' | '0'..='9' | '-' | '_' | '.');
        !name.is_empty() && !name.starts_with('.') && !name.ends_with('.') && name.chars().all(ours)
    };
    let names: Vec<&str> = folder.split('/').collect();
    let named = match names[..] {
        ["sources", site, id] => safe(&site) && safe(&id),
        ["edits", id] => safe(&id),
        _ => false,
    };
    named.then_some(folder)
}

/// The longest a site's and a VOD's folder names are, so a file in there
/// stays well within Windows' 260 characters, which many of the editors a
/// clip is dragged to keep to. (Kick's ids are 36 long.)
const LONGEST_SITE: usize = 16;
const LONGEST_ID: usize = 36;

/// The home a new VOD gets, its row `vod_id`, `platform`'s `platform_id`. The
/// site's name is never the pasted link's (m.twitch.tv, youtu.be). A VOD that
/// isn't a site's (a file on this computer, one received, a stretch kept from
/// a VOD since removed) goes by its row's id: its `platform_id` is a path, or
/// names other rows.
pub(crate) fn source_folder(vod_id: i64, platform: &str, platform_id: &str) -> String {
    let site = match platform {
        "twitch" => "twitch.tv".into(),
        "youtube" => "youtube.com".into(),
        "kick" => "kick.com".into(),
        crate::local::PLATFORM | "realized" => return local_folder(vod_id),
        // yt-dlp's name for it. (None is one of the above: those have a dot,
        // which `folder_name` gives only before eight digits; or, `local`,
        // is the app's own.)
        other => folder_name(other, LONGEST_SITE),
    };
    format!("sources/{site}/{}", folder_name(platform_id, LONGEST_ID))
}

/// The home of a VOD that isn't a site's, its row `vod_id`.
fn local_folder(vod_id: i64) -> String {
    format!("sources/local/{vod_id}")
}

/// The home a new edit gets, its row `clip_id`.
pub(crate) fn edit_folder(clip_id: i64) -> String {
    format!("edits/{clip_id}")
}

/// `name`, a site's or an id a site gave, as a folder's name: itself if it's
/// short, in lower case and safe on every system, else what of it is, with
/// a dot and the start of its SHA-256, which tells apart names that only
/// differ in what was changed, as YouTube's ids may by case alone, on disks
/// that don't regard it. (A dot is never in a name left as it is, so the two
/// kinds can't meet.)
fn folder_name(name: &str, longest: usize) -> String {
    let safe = |c: char| matches!(c, 'a'..='z' | '0'..='9' | '-' | '_');
    if !name.is_empty() && name.len() <= longest && name.chars().all(safe) && !is_device(name) {
        return name.to_owned();
    }
    let hash = crate::net::hex(&Sha256::digest(name.as_bytes())[..4]);
    let kept = name.chars().map(|c| c.to_ascii_lowercase()).map(|c| if safe(c) { c } else { '_' });
    let mut kept: String = kept.take(longest - hash.len() - 1).collect();
    // (Windows reads `con.1234` as the device too.)
    if kept.is_empty() || is_device(&kept) {
        kept.insert(0, '_');
    }
    format!("{kept}.{hash}")
}

/// Whether Windows takes `name` (in lower case) for a device, not a file.
fn is_device(name: &str) -> bool {
    matches!(name, "con" | "prn" | "aux" | "nul")
        || ["com", "lpt"]
            .iter()
            .any(|p| name.strip_prefix(p).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit()))
}

#[cfg(test)]
mod tests;
