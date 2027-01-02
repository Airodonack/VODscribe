//! Everything VODscribe does that isn't UI: fetching VOD audio with yt-dlp,
//! decoding it with ffmpeg, transcribing it with Parakeet (via sherpa-onnx)
//! and indexing the transcript in SQLite for phrase search.

pub mod annotations;
pub mod annotations_filter;
pub mod asked;
#[cfg(feature = "asr")]
pub mod asr;
pub mod audio;
pub mod cache;
pub mod chat;
pub mod choices;
pub mod clipboard;
pub mod clips;
pub mod db;
pub mod deps;
pub mod edits;
pub mod emotes;
pub mod erase;
pub mod fetch;
pub mod footage;
pub mod fresh;
pub mod given;
pub mod gone;
pub mod gpu;
pub mod homes;
pub mod joined;
pub mod kept;
pub mod kick;
pub mod layers;
pub mod library;
pub mod local;
pub mod looks;
pub mod mkv;
pub mod model;
pub mod mp4;
pub mod net;
pub mod newer;
pub mod peaks;
pub mod pipeline;
pub mod playable;
pub mod query;
pub mod render;
pub mod search;
pub mod searcher;
pub mod settings;
pub mod sources;
pub mod stretches;
#[cfg(any(test, feature = "testkit"))]
pub mod testkit;
pub mod thumbs;
pub mod time;
pub mod tools;
pub mod transcript;
pub mod trash;
pub mod twitch;
pub mod word_emotes;
pub mod youtube;

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

/// Removes folder `dir` and all in it; one that isn't there is no error.
pub(crate) fn remove_folder(dir: &std::path::Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        r => r,
    }
}

/// How long `place_folder` goes on trying: a virus scanner looks at files
/// just written for a second or so each.
const HELD: std::time::Duration = std::time::Duration::from_secs(10);

/// Puts folder `from`, whole, in the place of `to`, deleting what's there.
/// Windows doesn't move a folder ("Access is denied") while any program has a
/// file in it open, as a virus scanner does with files just written: it's
/// tried again for as long as `HELD`, or till `cancel`, which leaves `from`
/// as it is.
pub(crate) fn place_folder(from: &Path, to: &Path, cancel: &std::sync::atomic::AtomicBool) -> anyhow::Result<()> {
    let until = std::time::Instant::now() + HELD;
    loop {
        // (Each time: a file held in the one there keeps that from going.)
        let _ = std::fs::remove_dir_all(to);
        let Err(e) = std::fs::rename(from, to) else { return Ok(()) };
        if !is_held(&e) || std::time::Instant::now() >= until {
            return Err(e.into());
        }
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(Canceled.into());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// Whether `e`, of a folder that couldn't be moved, may be for a file in it
/// (or in the one in its place) that a program has open: Windows' access
/// denied, sharing violation, folder not empty and already there.
fn is_held(e: &std::io::Error) -> bool {
    cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32 | 145 | 183))
}

/// Where a download is, as the app shows it.
#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct Progress<'a> {
    /// "Downloading <name>", then "<name> matches its SHA-256".
    pub step: &'a str,
    /// Bytes so far across the whole install, for a bar that only moves
    /// forward, and the install's size if known.
    pub done: u64,
    pub total: Option<u64>,
    /// Bytes of the file under way, and its size if known.
    pub file_done: u64,
    pub file_size: Option<u64>,
    /// Which of the install's files this is, from 1, out of how many. Shown as
    /// "(2 of 5)", so a run of small downloads doesn't look like one repeating.
    pub part: usize,
    pub parts: usize,
}

impl<'a> Progress<'a> {
    /// A step of a single-file install with no bytes to count yet, such as
    /// checking a signature.
    pub fn step(step: &'a str) -> Self {
        Progress { step, done: 0, total: None, file_done: 0, file_size: None, part: 1, parts: 1 }
    }

    /// A file of `size` bytes (if known) with `n` of them done, as the whole of
    /// a single-file install. Place it in a bigger one with `within`.
    pub fn file(step: &'a str, n: u64, size: Option<u64>) -> Self {
        Progress { step, done: n, total: size, file_done: n, file_size: size, part: 1, parts: 1 }
    }

    /// This file as part `part` of `parts` in an install of `total` bytes,
    /// after `before` bytes of the files ahead of it.
    pub fn within(self, before: u64, total: Option<u64>, part: usize, parts: usize) -> Self {
        Progress { done: before + self.file_done, total, part, parts, ..self }
    }
}

/// The error a job ends with when it was told to stop (pause, cancel, delete).
/// Check for it with `is_canceled` rather than by its message.
#[derive(Debug)]
pub struct Canceled;

impl std::fmt::Display for Canceled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("canceled")
    }
}

impl std::error::Error for Canceled {}

/// Whether `e` is, or was caused by, `Canceled`, including inside an I/O error.
pub fn is_canceled(e: &anyhow::Error) -> bool {
    e.chain().any(|c| {
        c.is::<Canceled>()
            || c.downcast_ref::<std::io::Error>()
                .and_then(|io| io.get_ref())
                .is_some_and(|inner| inner.is::<Canceled>())
    })
}

/// Layout of the app's data. The library and settings live in `root`; what can be
/// downloaded again (tools, models, the GPU pack, audio) lives in `local`, which is
/// the same directory except on Windows, where `root` roams and `local` doesn't.
/// Each VOD's and each edit's files are in a folder of their own (`homes`),
/// which its row names: the library opened with these paths (`Db::open_in`)
/// tells them, and their clones, its rows' folders.
#[derive(Clone, Debug)]
pub struct Paths {
    pub root: PathBuf,
    pub local: PathBuf,
    /// Where 0.7.1 made clips and edits (VODscribe in the Videos folder),
    /// if known: the one folder outside the library `library::settle`
    /// takes files from, and where a clip's file it couldn't link in is
    /// read from (`db::clip_file_of`).
    pub old_clips: Option<PathBuf>,
    /// The folders its rows name, the same for every clone.
    homes: Arc<RwLock<homes::Homes>>,
}

/// Bytes in `path`: a file's, or everything under a folder (not following links).
fn size_on_disk(path: &std::path::Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return 0 };
    if !meta.is_dir() {
        return meta.len();
    }
    std::fs::read_dir(path).map_or(0, |entries| entries.flatten().map(|e| size_on_disk(&e.path())).sum())
}

impl Paths {
    /// Everything in one directory.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self::split(root.clone(), root)
    }

    pub fn split(root: impl Into<PathBuf>, local: impl Into<PathBuf>) -> Self {
        let (root, local) = (root.into(), local.into());
        tools::keeps_files_in(&local);
        Self { root, local, old_clips: None, homes: Default::default() }
    }

    /// These paths, with 0.7.1's clip folder at `dir` (`old_clips`).
    pub fn with_old_clips(self, dir: impl Into<PathBuf>) -> Self {
        Self { old_clips: Some(dir.into()), ..self }
    }

    pub fn db(&self) -> PathBuf {
        self.root.join("library.sqlite")
    }

    /// The library's file while everything is being deleted (`erase`): moved
    /// here in one step, it's no library any more.
    pub fn db_erasing(&self) -> PathBuf {
        self.root.join("library-erasing.sqlite")
    }

    /// That everything was asked to be deleted, and how far that's come
    /// (`erase`): there only from when it's confirmed till it's done.
    pub fn erasing(&self) -> PathBuf {
        self.local.join("erasing.json")
    }

    pub fn bin(&self) -> PathBuf {
        self.local.join("bin")
    }

    pub fn models(&self) -> PathBuf {
        self.local.join("models")
    }

    pub fn settings(&self) -> PathBuf {
        self.root.join("settings.json")
    }

    /// The page's small choices (see `choices`).
    pub fn choices(&self) -> PathBuf {
        self.root.join("choices.json")
    }

    /// What can be fetched, or found out, again: safe to delete while the
    /// app is closed, and nothing for a backup to keep. Until 0.7.5 each was
    /// somewhere of its own (`cache::remove_old`).
    pub fn cache(&self) -> PathBuf {
        self.local.join("cache")
    }

    /// Where versions before 0.7.5 kept what's in `cache` now: the folder of
    /// the emotes' lists, that of their images, which it's in, and the
    /// files (`cache::remove_old`).
    pub(crate) fn before_cache(&self) -> ([PathBuf; 2], [PathBuf; 5]) {
        let images = self.local.join("emotes");
        let filter = self.local.join("annotations-filter.bin");
        let plays = self.root.join("playable.json");
        let files =
            [filter.with_extension("etag"), filter.with_extension("part"), filter, plays.with_extension("tmp"), plays];
        ([images.join("words"), images], files)
    }

    /// What this computer's webview plays (`playable::Playable`): asked
    /// again at each start, and wrong on any other computer.
    pub fn playable(&self) -> PathBuf {
        self.cache().join("playable.json")
    }

    /// Timeline layers (see `layers`).
    pub fn layers(&self) -> PathBuf {
        self.root.join("layers.json")
    }

    pub fn gpu_pack(&self) -> PathBuf {
        self.local.join("gpu")
    }

    /// VODs' own folders, each site's in one (`homes`).
    pub fn sources(&self) -> PathBuf {
        self.local.join("sources")
    }

    /// Edits' own folders (`homes`).
    pub fn edits(&self) -> PathBuf {
        self.local.join("edits")
    }

    /// Chat emote images (see `emotes`).
    pub fn emotes(&self) -> PathBuf {
        self.cache().join("emotes")
    }

    /// Scratch space for in-flight downloads, every VOD's: nothing in it is
    /// kept once what it's for is done.
    pub fn work(&self) -> PathBuf {
        self.local.join("work")
    }

    // The library's own files, one function per kind, each built from its
    // row's id, the folder its row names (`homes`), and an extension, where
    // what's made decides it. Nothing in the library stores where a file is
    // on this computer: a copy of the library opened from another folder, or
    // on another computer, finds them all. (`source_`: a VOD's files;
    // `clip_`: a clip's or an edit's; `temp_`: emptied at every start.)

    /// What VOD `vod_id`'s kept video is named, before its extension
    /// (`pipeline::keeps_video`); what downloads of it write starts the same
    /// (`source_video_part_stem`). The name a user sees is given only where
    /// it's handed out. Videos kept from 0.4.0 to 0.7.1 were named
    /// `<title> [<id>]`, and are renamed at the start (`library::settle`). A
    /// name alone doesn't say a file is the VOD's (`pipeline::own_media`).
    pub fn source_video_stem(&self, vod_id: i64) -> PathBuf {
        self.vod_home(vod_id).media().join(vod_id.to_string())
    }

    /// Where VOD `vod_id`'s whole video, at most `height` tall, downloads to,
    /// before its extension; its part files start the same. Whole, it's
    /// renamed to `source_video` (`pipeline::place_video`). The height is in
    /// the name because yt-dlp carries on a part file of that name, whatever
    /// it holds: a part of another height, or of none in its name (a version
    /// before 0.7.4's), isn't carried on.
    pub fn source_video_part_stem(&self, vod_id: i64, height: u32) -> PathBuf {
        with_ext(self.source_video_stem(vod_id), &format!("{height}p"))
    }

    /// All of VOD `vod_id`'s video, at most `height` tall, here and not in
    /// its place yet (`pipeline::place_video`).
    pub fn source_video_part(&self, vod_id: i64, height: u32, ext: &str) -> PathBuf {
        with_ext(self.source_video_part_stem(vod_id, height), ext)
    }

    /// VOD `vod_id`'s kept video, once it's here (`Db::set_video`).
    pub fn source_video(&self, vod_id: i64, ext: &str) -> PathBuf {
        with_ext(self.source_video_stem(vod_id), ext)
    }

    /// A kept video that isn't in its place, by the name it has in the shared
    /// folder (`VideoLeft::Moved`).
    pub(crate) fn source_video_moved(&self, name: &str) -> PathBuf {
        self.shared().media().join(name)
    }

    /// Where VOD `vod_id`'s whole audio downloads to, before its extension.
    pub fn source_audio_stem(&self, vod_id: i64) -> PathBuf {
        self.work().join(vod_id.to_string())
    }

    /// VOD `vod_id`'s whole audio, downloaded to transcribe it.
    pub fn source_audio(&self, vod_id: i64, ext: &str) -> PathBuf {
        with_ext(self.source_audio_stem(vod_id), ext)
    }

    /// Where request `stretch_id`'s section of VOD `vod_id`'s audio downloads
    /// to, before its extension.
    pub fn source_section_stem(&self, vod_id: i64, stretch_id: i64) -> PathBuf {
        self.work().join(format!("{vod_id}.s{stretch_id}"))
    }

    /// Where request `stretch_id`'s section of VOD `vod_id`'s audio is copied
    /// from the video fetched of it, before it's known to be whole; `part` is
    /// it as ffmpeg writes it. Both go with the section
    /// (`pipeline::remove_section`), and neither is taken for a download's
    /// part or its finished file (`fetch::part_files`).
    pub fn source_section_from_footage(&self, vod_id: i64, stretch_id: i64, part: bool) -> PathBuf {
        let part = if part { "-part" } else { "" };
        self.work().join(format!("{vod_id}.s{stretch_id}-footage{part}.mka"))
    }

    /// Request `stretch_id`'s section of VOD `vod_id`'s audio.
    pub fn source_section(&self, vod_id: i64, stretch_id: i64, ext: &str) -> PathBuf {
        with_ext(self.source_section_stem(vod_id, stretch_id), ext)
    }

    /// Where files dropped from another app are written, as `<name>.part`,
    /// and wait to be added, before they have a VOD (desktop receive.rs): a
    /// folder of their own, so a name one comes with ("1.mp4") is never the
    /// one a VOD's file is kept under (`source_received`). It was "incoming"
    /// till 0.7.3 (`received_incoming_before`): that folder may be there
    /// already with anything in it, and nothing says the app made it.
    pub fn received_incoming(&self) -> PathBuf {
        self.shared().received().join("arriving")
    }

    /// Where they were written and waited till 0.7.3: a VOD's file may be
    /// there still, by its row. Nothing else in it is known to be the app's.
    pub(crate) fn received_incoming_before(&self) -> PathBuf {
        self.shared().received().join("incoming")
    }

    /// The empty file in `received_incoming` which says the app made that
    /// folder (desktop receive.rs `make_incoming`): without it, what's there
    /// is someone else's.
    pub fn received_incoming_note(&self) -> PathBuf {
        self.received_incoming().join(".vodscribe")
    }

    /// VOD `vod_id`'s file, received from another app's drop: the app's own
    /// copy, which it plays as a file on this computer.
    pub fn source_received(&self, vod_id: i64, ext: &str) -> PathBuf {
        with_ext(self.vod_home(vod_id).received().join(vod_id.to_string()), ext)
    }

    /// Section `name` (`footage::section_stem`) of VOD `vod_id`, downloaded
    /// for clips and edits.
    pub fn source_footage(&self, vod_id: i64, name: &str) -> PathBuf {
        self.vod_home(vod_id).footage().join(format!("{name}.mkv"))
    }

    /// `source_footage` as it's moved into place.
    pub fn source_footage_part(&self, vod_id: i64, name: &str) -> PathBuf {
        self.source_footage(vod_id, name).with_extension("part.mkv")
    }

    /// VOD `vod_id`'s folder of the names its video is handed out under
    /// (`given`): its own, as two VODs may have one title.
    pub fn given_names(&self, vod_id: i64) -> PathBuf {
        self.vod_home(vod_id).given().join(vod_id.to_string())
    }

    /// A VOD's picture, `name` as `Vod::thumb` has it, which begins with the
    /// VOD's id (`thumbs::vod_of`).
    pub fn source_thumb(&self, name: &str) -> PathBuf {
        thumbs::vod_of(name).map_or_else(|| self.shared(), |id| self.vod_home(id)).thumbs().join(name)
    }

    /// The storyboard of `file`, one of VOD `vod_id`'s files, named for its
    /// path. (Its header holds the path too, so one of a file that moved is
    /// made again: a cache, slow to make, but never wrong.)
    pub fn source_storyboard(&self, vod_id: i64, file: &Path) -> PathBuf {
        let name = format!("{vod_id}-{:016x}.sb", fnv1a(file.to_string_lossy().as_bytes()));
        self.vod_home(vod_id).storyboards().join(name)
    }

    /// Clip `clip_id`'s file as made before 0.7.3, when a clip had one file,
    /// made again in place; since then each make gets a file of its own
    /// (`clip_make`). A clip made before then keeps it until it's made again.
    /// Edits are clips (the listed ones), so an edit's render is here too.
    pub fn clip_file(&self, clip_id: i64, ext: &str) -> PathBuf {
        with_ext(self.clip_names(clip_id), ext)
    }

    /// Clip `clip_id`'s file of its `make`th make (`Db::next_clip_file`), cut
    /// or rendered: every make writes a file of its own, so none rewrites the
    /// one before, which another app may have been given (`Db::hand_out_clip_file`)
    /// or something may be reading. Make 0 is the one file a clip had before
    /// (`clip_file`).
    pub fn clip_make(&self, clip_id: i64, make: i64, ext: &str) -> PathBuf {
        if make == 0 {
            return self.clip_file(clip_id, ext);
        }
        with_ext(self.clip_home(clip_id).clips().join(format!("{clip_id}-{make}")), ext)
    }

    /// Whether `file` is named as a make of clip `clip_id` is (`clip_make`).
    pub fn is_clip_make(clip_id: i64, file: &Path) -> bool {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let stem = name.split_once('.').map_or(&*name, |(stem, _)| stem);
        let (clip, make) = stem.split_once('-').map_or((stem, None), |(clip, make)| (clip, Some(make)));
        clip == clip_id.to_string() && make.is_none_or(|make| make.parse::<u32>().is_ok())
    }

    /// The file of clip `clip_id` named as `file` is, wherever that was: the
    /// library may have moved, or its folder be spelled another way, since.
    /// If the clip is gone, and no row says which home it had, it's in the one
    /// `file` was in (`clip_home_as`).
    pub fn clip_moved(&self, clip_id: i64, file: &Path) -> PathBuf {
        self.clip_home_as(clip_id, file).clips().join(file.file_name().unwrap_or_default())
    }

    /// Where clip `clip_id`'s file is handed out under the names it's known
    /// by (dragged to another app, copied, shown in its folder): beside its
    /// own, and gone with it.
    pub fn clip_names(&self, clip_id: i64) -> PathBuf {
        self.clip_home(clip_id).clips().join(clip_id.to_string())
    }

    /// The files the app couldn't delete as it last ran (Windows had them
    /// open), to try again at the next start: beside the folders they're in,
    /// on this computer.
    pub fn leftovers(&self) -> PathBuf {
        self.local.join("leftovers.json")
    }

    /// The clips' files being replaced by new ones, for the next start to
    /// settle if the app is killed meanwhile (desktop files.rs). Beside
    /// `leftovers` rather than in it: a version before 0.7.4 can't read a
    /// list with one of these, and would lose the whole of it.
    pub fn replaced(&self) -> PathBuf {
        self.local.join("replaced.json")
    }

    /// The copies the app is writing into folders of the user's, for Dolphin
    /// (dragndrop-source's `linux::keep_copies_in`), and on a Mac the empty
    /// files where dropped clips will go (`macos::keep_placeholders_in`):
    /// what's listed at a start was cut short, and goes.
    pub fn copies_out(&self) -> PathBuf {
        self.local.join("copies-out")
    }

    /// Removed VODs' files, on their way out (`trash`).
    pub fn trash(&self) -> PathBuf {
        self.local.join("trash")
    }

    /// Those of VOD `vod_id`.
    pub(crate) fn trashed(&self, vod_id: i64) -> PathBuf {
        self.trash().join(vod_id.to_string())
    }

    /// Clip `clip_id`'s first frame, shown while it's dragged out.
    pub fn clip_thumb(&self, clip_id: i64) -> PathBuf {
        self.clip_home(clip_id).clip_thumbs().join(format!("{clip_id}.png"))
    }

    /// What VOD `vod_id`'s site said of it, for its audio (`pipeline::fresh_info`).
    pub fn source_info(&self, vod_id: i64) -> PathBuf {
        self.work().join(format!("{vod_id}.info.json"))
    }

    /// What VOD `vod_id`'s site said of it, for its video kept whole.
    pub fn source_video_info(&self, vod_id: i64) -> PathBuf {
        self.work().join(format!("video-{vod_id}.info.json"))
    }

    /// What VOD `vod_id`'s site said of it, for its footage's sections.
    pub fn source_footage_info(&self, vod_id: i64) -> PathBuf {
        self.work().join(format!("footage-{vod_id}.info.json"))
    }

    /// Where footage section `name` (`footage::section_stem`) downloads to,
    /// before its extension, till it's whole (`source_footage`).
    pub fn source_footage_download(&self, name: &str) -> PathBuf {
        self.work().join(format!("footage-{name}"))
    }

    /// Emote images matched to words in chat (`word_emotes`).
    pub fn cache_word_emotes(&self) -> PathBuf {
        self.emotes().join("words")
    }

    /// Where VOD `vod_id`'s YouTube chat downloads to, before its extension
    /// (`chat::fetch`). Not named `<id>.…`: `pipeline::remove_work_files`
    /// clears those when a transcription ends, which may be while the chat
    /// is still downloading.
    pub fn temp_chat(&self, vod_id: i64) -> PathBuf {
        self.work().join(format!("chat-{vod_id}"))
    }

    /// What a site said of a link looked up (`n` makes it unique), before
    /// it's a VOD of the library's.
    pub fn temp_probe(&self, n: u128) -> PathBuf {
        self.work().join(format!("probe-{n}.json"))
    }

    /// What a site's player is fed from here (the embed takeover).
    pub fn temp_embed(&self) -> PathBuf {
        self.local.join("embed")
    }

    /// Edits' preview segments from before edits played in the app's own
    /// player: nothing reads them now.
    pub fn temp_preview(&self) -> PathBuf {
        self.local.join("preview")
    }

    /// The last filter of published annotations fetched (`annotations_filter`),
    /// with its ETag beside it in a file of the same name ending `.etag`, so the
    /// next check asks only whether it changed.
    pub fn annotations_filter(&self) -> PathBuf {
        self.cache().join("annotations-filter.bin")
    }

    pub fn model_dir(&self) -> PathBuf {
        model::model_dir(&self.models(), &model::CPU_MODEL)
    }

    pub fn gpu_model_dir(&self) -> PathBuf {
        model::model_dir(&self.models(), &model::GPU_MODEL)
    }

    /// Everything that can be downloaded again: models, tools, the GPU pack,
    /// emote images and in-flight downloads. The library and settings are not cache.
    /// The tools come first, for `clear_cache`: a program that runs can't be
    /// deleted on Windows, and then all the rest is still there.
    pub fn cache_dirs(&self) -> [PathBuf; 6] {
        let gpu = self.gpu_pack();
        [self.bin(), self.models(), gpu::staging_dir(&gpu), gpu, self.emotes(), self.work()]
    }

    /// The library's own folders and files besides its database, named for
    /// its rows' ids or listing its files: a new library, whose ids start
    /// again at 1, starts without them (`db::set_aside`). Not emote images,
    /// which no row names. A newer version's go too: one that can't be read
    /// can't say it's a newer version's.
    pub fn library_files(&self) -> [PathBuf; 14] {
        let shared = self.shared();
        let [clip_texts] = self.newer_folders();
        [
            self.sources(),
            self.edits(),
            shared.media(),
            shared.thumbs(),
            shared.peaks(),
            shared.storyboards(),
            shared.footage(),
            shared.clips(),
            clip_texts,
            self.leftovers(),
            self.replaced(),
            shared.clip_thumbs(),
            self.trash(),
            self.work(),
        ]
    }

    /// The folder a newer version's library has besides these: its clips'
    /// texts. This version puts nothing in it and doesn't know the names
    /// there, so it never deletes what it holds: it goes with its library
    /// when it's set aside (`library_files`), and `erase` says what's in it.
    pub fn newer_folders(&self) -> [PathBuf; 1] {
        ["clip-texts"].map(|name| self.local.join(name))
    }

    /// Which of the folders the app writes and deletes the library's videos
    /// and clips in are links to a folder elsewhere, those all VODs and edits
    /// share (`shared`) and any of a home of their own (`homes::Folders::links`):
    /// a junction on Windows too, which `symlink_metadata` reports as a link,
    /// and one that leads nowhere (its disk away). Through one, what's
    /// written or deleted by a name the library builds would be in that
    /// folder. Only these folders themselves: the library's own folder may be
    /// reached through a link (a home folder moved and linked back). None in a
    /// folder that is itself listed.
    pub fn linked_folders(&self) -> Vec<PathBuf> {
        let shared = self.shared();
        let mut linked: Vec<PathBuf> = Vec::new();
        for dir in [shared.media(), shared.received(), shared.clips()] {
            if !linked.iter().any(|l| dir.starts_with(l)) && homes::is_link(&dir) {
                linked.push(dir);
            }
        }
        let mut in_homes = self.folders().links().to_vec();
        in_homes.sort();
        linked.extend(in_homes);
        linked
    }

    /// The layout of this library set aside as `name` (`db::set_aside`): a
    /// folder of that name in each of its folders, laid out as a library.
    pub fn aside(&self, name: &str) -> Paths {
        Paths::split(self.root.join(name), self.local.join(name))
    }

    /// Bytes used by `cache_dirs`.
    pub fn cache_size(&self) -> u64 {
        self.cache_dirs().iter().map(|d| size_on_disk(d)).sum()
    }

    /// Bytes used by the videos downloaded (`homes::Home::media`), those
    /// deleted that another app was given among them: what Delete all
    /// downloaded videos deletes or says it leaves. Not the files received
    /// from other apps (`homes::Home::received`). Each counts once, whatever
    /// names it has (`given`).
    pub fn media_size(&self) -> u64 {
        let folders = self.folders();
        let size = |kind| -> u64 { folders.of(kind).iter().map(|dir| size_on_disk(dir)).sum() };
        let received = size(homes::Home::received) + given::counted_twice(self, &folders);
        size(homes::Home::media).saturating_sub(received)
    }

    /// Deletes `cache_dirs`, and makes those the app always needs again, empty.
    /// With a tool in use nothing else is touched (`clear_tools`); past the
    /// tools, one that can't be deleted keeps none of the others. The error
    /// names the first.
    pub fn clear_cache(&self) -> std::io::Result<()> {
        self.clear_tools()?;
        let failed = self.cache_dirs().iter().filter_map(|dir| clear(dir).err()).collect::<Vec<_>>();
        self.ensure()?;
        failed.into_iter().next().map_or(Ok(()), Err)
    }

    /// Deletes the tools, the first of `cache_dirs`.
    pub fn clear_tools(&self) -> std::io::Result<()> {
        clear(&self.bin())
    }

    /// Whether the disk the library is on is full: tried, by writing a little
    /// beside it.
    pub(crate) fn no_room(&self) -> bool {
        try_writing(&self.root, 1 << 20).is_err_and(|e| is_full(&e))
    }

    /// Makes the folders the app always needs. An error names the one that
    /// can't be had.
    pub fn ensure(&self) -> std::io::Result<()> {
        let made = |dir: PathBuf| std::fs::create_dir_all(&dir).map_err(|e| not_had(&dir, &e));
        [self.root.clone(), self.local.clone()].into_iter().try_for_each(made)?;
        // The library is private to this user: other accounts can't list or
        // read it. Before the folders in it, which couldn't be made or seen in
        // one that this user had lost the permissions of.
        #[cfg(unix)]
        for dir in [&self.root, &self.local] {
            use std::os::unix::fs::PermissionsExt;
            keep_private(dir, |dir| std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)))?;
        }
        [self.bin(), self.models(), self.work(), self.cache()].into_iter().try_for_each(made)
    }
}

/// Deletes folder `dir`; an error names it.
fn clear(dir: &std::path::Path) -> std::io::Result<()> {
    deleted(|| std::fs::remove_dir_all(dir)).map_err(|e| {
        std::io::Error::new(e.kind(), format!("The folder {} couldn't be deleted: {e}", tools::shown(dir)))
    })
}

/// Makes folder `dir` private to this user, by `chmod`. Where that's refused
/// (the folder is another account's, or its drive keeps no such thing) it's
/// used as it is, if it can be written in.
#[cfg(unix)]
fn keep_private(dir: &std::path::Path, chmod: impl Fn(&std::path::Path) -> std::io::Result<()>) -> std::io::Result<()> {
    if let Err(e) = chmod(dir) {
        try_writing(dir, 0).map_err(|_| not_had(dir, &e))?;
        eprintln!("{} couldn't be made private to this user: {e}", dir.display());
    }
    Ok(())
}

/// Writes a file of `size` bytes in folder `dir`, and deletes it: whether
/// the folder can be written in, and has that much room.
fn try_writing(dir: &std::path::Path, size: usize) -> std::io::Result<()> {
    let file = dir.join("room.tmp");
    let written = fresh::write(&file, vec![0; size]);
    let _ = fresh::remove(&file);
    written
}

/// Whether `e` is that there's no room: on the disk, or in what the user may
/// have of it.
fn is_full(e: &std::io::Error) -> bool {
    matches!(e.kind(), std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded)
}

/// `e`, which kept folder `dir` from being made or made private, naming it.
/// Making one that's a link to nothing, or is in one, fails as if a file
/// were there: then it names the link and where it leads, a drive that's
/// away, say.
fn not_had(dir: &std::path::Path, e: &std::io::Error) -> std::io::Error {
    let said =
        leads_nowhere(dir).unwrap_or_else(|| format!("The folder {} can't be made or used: {e}", tools::shown(dir)));
    std::io::Error::new(e.kind(), said)
}

/// Which link leads to nothing, and where, if `path` is one or is in one: to
/// a drive that's away, say.
fn leads_nowhere(path: &std::path::Path) -> Option<String> {
    let link = path.ancestors().find(|at| at.is_symlink() && matches!(at.try_exists(), Ok(false)))?;
    let to = std::fs::read_link(link).ok()?;
    Some(format!("{} leads to {}, which isn't there", tools::shown(link), tools::shown(to)))
}

/// Deletes a folder with all in it by `delete`, asked again if something was
/// put in it meanwhile: a look-up or a chat, which Repair doesn't stop, may
/// be writing yt-dlp's cache (`tools::yt_dlp_cache`). Each run writes a file
/// or two there, so a few times is enough. On Windows a program just stopped
/// (the player's ffmpeg) is asked again too, a moment later: it can't be
/// deleted till it has ended. One that isn't there is deleted.
fn deleted(mut delete: impl FnMut() -> std::io::Result<()>) -> std::io::Result<()> {
    for _ in 0..9 {
        match delete() {
            Err(e) if e.kind() == std::io::ErrorKind::DirectoryNotEmpty => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) if cfg!(windows) => std::thread::sleep(std::time::Duration::from_millis(250)),
            done => return done,
        }
    }
    delete()
}

/// `stem` with `.ext` after it (a stem's own dots, as in `12.s3`, kept).
fn with_ext(stem: PathBuf, ext: &str) -> PathBuf {
    let mut name = stem.into_os_string();
    name.push(".");
    name.push(ext);
    name.into()
}

/// FNV-1a: the same for the same bytes in every version and on every
/// system, as file names kept from one run to the next must be.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3))
}

/// The tests' temporary folders (`testkit::TempDir`), as the tests here
/// name them.
#[cfg(test)]
pub(crate) use testkit::TempDir;

#[cfg(test)]
mod tests;
