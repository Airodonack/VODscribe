//! The specs of what's downloaded to transcribe a stretch (`audio_for`,
//! through `fetch::download_or_reprobe` on the kit's fake yt-dlp), of a
//! download so far (`partial_download`) and of the work files cleared after
//! (`remove_work_files`, `remove_section`). The tests after them are the
//! rest of `pipeline.rs`'s, as they were.

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::Instant;

use super::*;
use crate::db::ClipStatus;
use crate::fetch::VodInfo;
use crate::playable::Playable;
use crate::testkit::{Ffmpeg, Gate, Library, Media, TempDir, Theirs, WAIT, real, said, yt_dlp};

/// A library whose site's VODs are served by the fake yt-dlp, with the fake
/// ffmpeg reading what a download holds.
struct Site {
    lib: Library,
    fake: crate::testkit::YtDlp,
    yt_dlp: YtDlp,
    ffmpeg: Ffmpeg,
    _bin: TempDir,
}

impl Site {
    fn new() -> Self {
        let bin = TempDir::new("pipeline-bin");
        let fake = crate::testkit::YtDlp::at(bin.join("yt-dlp"));
        let ffmpeg = Ffmpeg::at(bin.join("ffmpeg"));
        let yt_dlp = YtDlp { path: fake.path().into(), js_runtime: None, cache: None };
        Site { lib: Library::new(), fake, yt_dlp, ffmpeg, _bin: bin }
    }

    /// A VOD of `platform` with `id`, 600 s long, in the library and served
    /// by the site, its details with `more` (a bitrate, `tbr`).
    fn vod_with(&self, platform: &str, id: &str, more: serde_json::Value) -> Vod {
        let vod = self.lib.add_site_vod(platform, id, "A talk", 600.0);
        let mut details = yt_dlp::details(platform, id, &vod.info.url, "A talk", 600.0);
        details.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        self.fake.serves(details);
        vod
    }

    fn vod(&self, platform: &str, id: &str) -> Vod {
        self.vod_with(platform, id, serde_json::json!({}))
    }

    /// `audio_for` the stretch `start`..`end` of `vod`, offered `video` to
    /// keep as the worker offers it, with each fraction it reported.
    fn find(
        &mut self,
        vod: &Vod,
        start: f64,
        end: Option<f64>,
        video: Option<&Playable>,
    ) -> (Result<Source>, Vec<f64>) {
        let stretch = self.lib.db.request(vod.id, start, end).unwrap();
        let tools = Tools { yt_dlp: Some(&self.yt_dlp), ffmpeg: self.ffmpeg.path(), ffmpeg_coming: &|_| {} };
        let mut seen = Vec::new();
        let no = AtomicBool::new(false);
        let video = video.map(|p| (p, 1080));
        let found = audio_for(&mut self.lib.db, vod, &stretch, &tools, &self.lib.paths, video, &no, |s, f| {
            assert_eq!(s, Status::Downloading);
            seen.push(f);
        });
        (found, seen)
    }

    /// `find`, on a thread of the scope, stopped when `cancel` is set; its
    /// fractions sent to `seen`.
    fn find_on<'s>(
        &'s mut self,
        scope: &'s std::thread::Scope<'s, '_>,
        vod: &'s Vod,
        stretch: Stretch,
        cancel: &'s AtomicBool,
        seen: mpsc::Sender<f64>,
    ) -> std::thread::ScopedJoinHandle<'s, Result<Source>> {
        let Site { lib, yt_dlp, ffmpeg, .. } = self;
        let Library { db, paths, .. } = lib;
        scope.spawn(move || {
            let tools = Tools { yt_dlp: Some(yt_dlp), ffmpeg: ffmpeg.path(), ffmpeg_coming: &|_| {} };
            audio_for(db, vod, &stretch, &tools, paths, None, cancel, |_, f| {
                let _ = seen.send(f);
            })
        })
    }

    /// A section of `vod` from `from` to `to`, fetched before for an edit,
    /// holding `media`: its path.
    fn footage(&self, vod: &Vod, (from, to): (f64, f64), mut media: Media) -> PathBuf {
        media.container = "matroska".into();
        let name = crate::footage::section_stem(vod.id, from, to);
        let path = self.lib.paths.source_footage(vod.id, &name);
        media.write(&path);
        path
    }

    fn work(&self) -> PathBuf {
        self.lib.paths.work()
    }

    /// The files in the work folder, by name, sorted.
    fn work_files(&self) -> Vec<String> {
        names(&self.work())
    }
}

/// The names of the files in `dir`, sorted; none if it isn't there.
fn names(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut names: Vec<String> = entries.map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

/// The names of the videos kept in `lib`, whichever VOD's folder they're in.
fn kept_videos(lib: &Library) -> Vec<String> {
    lib.paths.folders().of(Home::media).iter().flat_map(|dir| names(dir)).collect()
}

/// A stretch is downloaded as a section of its own, for it alone, its 0 at
/// its start, in Matroska (pipeline.rs `audio_for`: "a section of the VOD
/// for the stretch alone"; `Source::Section`: "A section downloaded for
/// the stretch alone, its 0 at `start`"; fetch.rs `Wanted::Section`: "in
/// Matroska, which can be read while it's written").
#[test]
fn a_stretch_is_downloaded_as_a_section_of_its_own_its_0_at_its_start() {
    let mut site = Site::new();
    let vod = site.vod("twitch", "2901646294");
    let (found, _) = site.find(&vod, 100.0, Some(130.0), None);
    let Source::Section { path, start, .. } = found.unwrap() else { panic!("not a section") };
    assert_eq!((start, path.parent()), (100.0, Some(site.work().as_path())));
    let media = Media::read(&path).unwrap();
    assert_eq!(media.cut_from, Some((vod.info.url.clone(), 100.0)));
    assert_eq!((media.duration, media.container.as_str()), (30.0, "matroska"));
    assert!(!site.lib.paths.source_audio(vod.id, "m4a").exists(), "not the whole audio");
}

/// A stretch isn't read from its site with an ffmpeg that checks no
/// certificates, as versions before 9 do: VODscribe downloads its own for it,
/// and where that can't be had, the whole audio comes in, through yt-dlp
/// alone (tools.rs `ffmpeg_for_links`; pipeline.rs `audio_for`: "when the
/// section fails for any reason but a stop").
#[test]
fn a_stretch_is_not_read_from_its_site_with_an_ffmpeg_that_checks_no_certificates() {
    let mut site = Site::new();
    let vod = site.vod("twitch", "2901646294");
    let net = crate::testkit::Net::new();
    net.serves(crate::deps::ffmpeg().unwrap().url, b"not ffmpeg".to_vec());
    site.ffmpeg.trusts_anyone();
    let (found, _) = site.find(&vod, 100.0, Some(130.0), None);
    assert_eq!(found.unwrap(), Source::Whole { path: site.lib.paths.source_audio(vod.id, "m4a"), downloaded: true });
}

/// Footage already here of a stretch gives its sound, and nothing is
/// downloaded (here, with no video downloader at all): a section fetched for
/// an edit, its 0 at 40 s, copied from its 60 s on into the stretch's own
/// file (pipeline.rs `audio_for`: "the sound of footage already here that
/// has all of the stretch"; `footage_section`: "as the worker hears it (16
/// kHz, mono), lossless, in Matroska, its 0 at `start`").
#[test]
fn a_stretch_whose_footage_is_here_takes_its_sound_from_it() {
    let mut site = Site::new();
    let vod = site.vod("twitch", "2901646294");
    let footage = site.footage(&vod, (40.0, 200.0), Media::video(160.0));
    let stretch = site.lib.db.request(vod.id, 100.0, Some(130.0)).unwrap();
    let tools = Tools { yt_dlp: None, ffmpeg: site.ffmpeg.path(), ffmpeg_coming: &|_| {} };
    let no = AtomicBool::new(false);
    let mut seen = Vec::new();
    let found = audio_for(&mut site.lib.db, &vod, &stretch, &tools, &site.lib.paths, None, &no, |_, f| seen.push(f));
    let path = site.lib.paths.source_section(vod.id, stretch.id, "mka");
    assert_eq!(found.unwrap(), Source::Section { path: path.clone(), start: 100.0, downloaded: false });
    let media = Media::read(&path).unwrap();
    assert_eq!(media.cut_from, Some((footage.to_string_lossy().into_owned(), 60.0)));
    assert_eq!((media.duration, media.audio.as_deref(), media.video), (30.0, Some("flac"), None));
    assert_eq!(seen.last(), Some(&1.0));
    let runs = site.ffmpeg.runs();
    let made = runs.iter().find(|run| run.contains(&"-ss".to_string())).unwrap().join(" ");
    assert!(made.contains("-ac 1 -ar 16000"), "{made}");
    // The stretch's own: the footage tidied away changes nothing, and it
    // goes as a section downloaded does.
    fs::remove_file(footage).unwrap();
    assert!(path.is_file());
    remove_section(&site.lib.paths, vod.id, stretch.id);
    assert_eq!(names(&site.work()), Vec::<String>::new());
}

/// A clip's file is footage of its range, so a stretch within one takes its
/// sound from there (footage.rs `Here`: "then each clip's file that begins
/// with it").
#[test]
fn a_stretch_within_a_clip_takes_its_sound_from_the_clips_file() {
    let mut site = Site::new();
    let vod = site.vod("youtube", "noa29qsTc4g");
    let clip = site.lib.db.add_clip(vod.id, 90.0, 150.0, "c", true).unwrap();
    let file = site.lib.db.files().clip_file(clip.id, "mp4");
    Media::video(60.0).write(&file);
    let shown = file.to_string_lossy().into_owned();
    site.lib.db.set_clip_file(clip.id, 90.0, 150.0, ClipStatus::Ready, Some(&shown), None).unwrap();
    let (found, _) = site.find(&vod, 100.0, Some(130.0), None);
    let Source::Section { path, start, .. } = found.unwrap() else { panic!("not a section") };
    assert_eq!(start, 100.0);
    assert_eq!(Media::read(&path).unwrap().cut_from, Some((shown, 10.0)));
}

/// Footage with only some of a stretch, or none of its sound, or that
/// ffmpeg can't read to the end, isn't used: the stretch downloads as
/// before, and nothing half made is left (pipeline.rs `audio_for`: "the
/// first way that works").
#[test]
fn footage_that_cannot_give_all_of_a_stretchs_sound_leaves_it_to_a_download() {
    let silent = Media { audio: None, ..Media::video(160.0) };
    let cases = [("ends inside it", (40.0, 120.0), Media::video(80.0)), ("has no sound", (40.0, 200.0), silent)];
    for (what, range, media) in cases {
        let mut site = Site::new();
        let vod = site.vod("twitch", "2901646294");
        site.footage(&vod, range, media);
        let (found, _) = site.find(&vod, 100.0, Some(130.0), None);
        let Source::Section { path, .. } = found.unwrap() else { panic!("{what}: not a section") };
        assert_eq!(Media::read(&path).unwrap().cut_from, Some((vod.info.url.clone(), 100.0)), "{what}");
    }
    let mut site = Site::new();
    let vod = site.vod("twitch", "2901646294");
    site.footage(&vod, (40.0, 200.0), Media::video(160.0));
    site.ffmpeg.fails_at(0.5, "Invalid data found when processing input");
    let (found, _) = site.find(&vod, 100.0, Some(130.0), None);
    let Source::Section { path, .. } = found.unwrap() else { panic!("broken off: not a section") };
    assert_eq!(Media::read(&path).unwrap().cut_from, Some((vod.info.url.clone(), 100.0)));
    assert!(!site.work_files().iter().any(|n| n.contains("-footage")), "{:?}", site.work_files());
}

/// Footage can be shorter than its name says (its site gave less). One that
/// ends inside the stretch, or before it, would leave the rest without lines
/// and nothing to say so: the stretch downloads instead, and again at the
/// next try, the footage still there (pipeline.rs `footage_section`: "An
/// error when the footage ends before `end`, whatever its name says").
#[test]
fn footage_shorter_than_its_name_leaves_the_stretch_to_a_download() {
    // Named 40 s to 200 s, its sound ending 70 s in (1:50) or 30 s in (1:10).
    for (what, holds) in [("ends inside it", 70.0), ("ends before it", 30.0)] {
        let mut site = Site::new();
        let vod = site.vod("twitch", "2901646294");
        let footage = site.footage(&vod, (40.0, 200.0), Media::video(holds));
        let stretch = site.lib.db.request(vod.id, 100.0, Some(130.0)).unwrap();
        for time in ["at first", "tried again"] {
            let tools = Tools { yt_dlp: Some(&site.yt_dlp), ffmpeg: site.ffmpeg.path(), ffmpeg_coming: &|_| {} };
            let no = AtomicBool::new(false);
            let found = audio_for(&mut site.lib.db, &vod, &stretch, &tools, &site.lib.paths, None, &no, |_, _| {});
            let Source::Section { path, downloaded, .. } = found.unwrap() else { panic!("{what}: not a section") };
            assert!(downloaded, "{what}, {time}");
            let media = Media::read(&path).unwrap();
            assert_eq!(media.cut_from, Some((vod.info.url.clone(), 100.0)), "{what}, {time}");
            assert_eq!(media.duration, 30.0, "{what}, {time}");
            assert!(!site.work_files().iter().any(|n| n.contains("-footage")), "{:?}", site.work_files());
            assert!(footage.is_file(), "the edit's footage stays");
            remove_section(&site.lib.paths, vod.id, stretch.id);
        }
    }
}

/// Sound a little shorter than its stretch is all of it: a video's sound can
/// end a moment before its picture (pipeline.rs `SHORT_BY`).
#[test]
fn footage_whose_sound_ends_a_moment_early_is_used() {
    let mut site = Site::new();
    let vod = site.vod("twitch", "2901646294");
    let footage = site.footage(&vod, (40.0, 130.0), Media::video(89.5));
    let (found, _) = site.find(&vod, 100.0, Some(130.0), None);
    let Source::Section { path, downloaded, .. } = found.unwrap() else { panic!("not a section") };
    assert!(!downloaded);
    let cut_from = Media::read(&path).unwrap().cut_from;
    assert_eq!(cut_from, Some((footage.to_string_lossy().into_owned(), 60.0)));
}

/// A stretch to its VOD's end downloads though footage here reaches the end
/// its site gives (pipeline.rs `audio_for`: "its site may have more than
/// footage here").
#[test]
fn a_stretch_to_the_end_does_not_take_its_sound_from_footage() {
    let mut site = Site::new();
    let vod = site.vod("twitch", "2901646294");
    let end = vod.info.duration.unwrap();
    site.footage(&vod, (end - 200.0, end), Media::video(200.0));
    let (found, _) = site.find(&vod, end - 100.0, None, None);
    let Source::Section { downloaded, .. } = found.unwrap() else { panic!("not a section") };
    assert!(downloaded);
}

/// A stop while a stretch's sound is copied out of footage stops there:
/// nothing downloads instead, and nothing half made is left (pipeline.rs
/// `audio_for`; tools.rs `encode`: "once done, `part` becomes `out`").
#[test]
fn a_stop_while_the_sound_is_copied_from_footage_downloads_nothing() {
    let mut site = Site::new();
    let vod = site.vod("twitch", "2901646294");
    site.footage(&vod, (40.0, 200.0), Media::video(160.0));
    let half = Gate::new();
    site.ffmpeg.holds_at(0.5, &half);
    let stretch = site.lib.db.request(vod.id, 100.0, Some(130.0)).unwrap();
    let cancel = AtomicBool::new(false);
    let (seen, _heard) = mpsc::channel();
    let work = site.work();
    let found = std::thread::scope(|s| {
        let finding = site.find_on(s, &vod, stretch, &cancel, seen);
        half.reached();
        cancel.store(true, Ordering::Relaxed);
        half.open();
        finding.join().unwrap()
    });
    assert!(found.is_err_and(|e| crate::is_canceled(&e)));
    assert_eq!(names(&work), Vec::<String>::new());
}

/// A stretch whose edge cuts through a line downloads from that line's
/// start, as it's transcribed again whole (pipeline.rs `audio_for`: "Lines
/// it would cut through are transcribed again whole.").
#[test]
fn a_stretch_cutting_through_a_line_downloads_from_the_lines_start() {
    let mut site = Site::new();
    let vod = site.vod("twitch", "2901646294");
    site.lib.says(vod.id, said(98.0, "a line said over the edge")); // 98 to 101
    let (found, _) = site.find(&vod, 100.0, Some(130.0), None);
    let Source::Section { path, start, .. } = found.unwrap() else { panic!("not a section") };
    assert_eq!(start, 98.0);
    assert_eq!(Media::read(&path).unwrap().cut_from, Some((vod.info.url.clone(), 98.0)));
}

/// A stretch from the playhead to the end is downloaded as a section to
/// the VOD's end (CHANGELOG.md, 0.6.0: "Hold Transcribe to start at the
/// playhead. Pick 5 minutes, 15 minutes, an hour, to the end, or the whole
/// VOD"; pipeline.rs `audio_for`: "a section of the VOD for the stretch
/// alone").
#[test]
fn a_stretch_to_the_end_is_downloaded_as_a_section_to_the_vods_end() {
    let mut site = Site::new();
    let vod = site.vod("youtube", "noa29qsTc4g");
    let (found, _) = site.find(&vod, 300.0, None, None);
    let Source::Section { path, start, .. } = found.unwrap() else { panic!("not a section") };
    assert_eq!(start, 300.0);
    assert_eq!(Media::read(&path).unwrap().duration, 300.0);
}

/// A stretch to the end has all there is to its VOD's end, where the length
/// its site gave falls short of it, as the whole seconds sites give do
/// (pipeline.rs `audio_for`: "One to the VOD's end runs to where its sound
/// does"); one to a time before it ends there.
#[test]
fn a_stretch_to_the_end_has_all_a_vod_longer_than_its_site_says_has() {
    let mut site = Site::new();
    let vod = site.vod("twitch", "2901646294");
    site.fake.runs(&vod.info.url, 601.1);
    for (end, long) in [(None, 301.1), (Some(330.0), 30.0)] {
        let (found, _) = site.find(&vod, 300.0, end, None);
        let Source::Section { path, .. } = found.unwrap() else { panic!("not a section") };
        let has = Media::read(&path).unwrap().duration;
        assert!((has - long).abs() < 1e-6, "to {end:?}: {has} s");
    }
}

/// A request for all of a VOD downloads its whole audio straight away
/// (pipeline.rs `audio_for`: "A request for all of it goes straight here.";
/// fetch.rs `Wanted::Audio`).
#[test]
fn a_request_for_all_of_a_vod_downloads_its_whole_audio() {
    let mut site = Site::new();
    let vod = site.vod("youtube", "noa29qsTc4g");
    let (found, _) = site.find(&vod, 0.0, None, None);
    let path = site.lib.paths.source_audio(vod.id, "m4a");
    assert_eq!(found.unwrap(), Source::Whole { path: path.clone(), downloaded: true });
    let mut whole = Media::sound(600.0);
    whole.cut_from = Some((vod.info.url.clone(), 0.0));
    assert_eq!(Media::read(&path), Some(whole));
}

/// The VOD's whole audio, already here for another request, serves a
/// stretch with nothing downloaded (here, with no video downloader at all)
/// (pipeline.rs `audio_for`: "the VOD's whole audio, already in the work
/// dir for another request").
#[test]
fn the_whole_audio_already_here_serves_the_vods_other_stretches() {
    let mut site = Site::new();
    let vod = site.vod("youtube", "noa29qsTc4g");
    let Source::Whole { path, .. } = site.find(&vod, 0.0, None, None).0.unwrap() else { panic!("not whole") };
    // As the worker records it once downloaded.
    site.lib.db.set_audio_path(vod.id, Some(&path.to_string_lossy())).unwrap();
    let stretch = site.lib.db.request(vod.id, 300.0, Some(310.0)).unwrap();
    let tools = Tools { yt_dlp: None, ffmpeg: site.ffmpeg.path(), ffmpeg_coming: &|_| {} };
    let no = AtomicBool::new(false);
    let found = audio_for(&mut site.lib.db, &vod, &stretch, &tools, &site.lib.paths, None, &no, |_, _| {});
    assert_eq!(found.unwrap(), Source::Whole { path, downloaded: false });
}

/// A stretch of a site's VOD with no video downloader installed says so
/// (fetch.rs `NO_YT_DLP`: "The message when yt-dlp is needed and missing";
/// pipeline.rs `Tools::yt_dlp`: "Not needed for local files.").
#[test]
fn without_the_video_downloader_a_sites_stretch_says_it_is_not_installed() {
    let mut site = Site::new();
    let vod = site.vod("youtube", "noa29qsTc4g");
    let stretch = site.lib.db.request(vod.id, 100.0, Some(130.0)).unwrap();
    let tools = Tools { yt_dlp: None, ffmpeg: site.ffmpeg.path(), ffmpeg_coming: &|_| {} };
    let no = AtomicBool::new(false);
    let found = audio_for(&mut site.lib.db, &vod, &stretch, &tools, &site.lib.paths, None, &no, |_, _| {});
    assert_eq!(found.unwrap_err().to_string(), fetch::NO_YT_DLP);
}

/// A stop while a stretch's section downloads stops it, and the whole
/// audio isn't downloaded instead (pipeline.rs `audio_for`: "when the
/// section fails for any reason but a stop").
#[test]
fn a_stop_while_a_section_downloads_downloads_nothing_else() {
    let mut site = Site::new();
    let vod = site.vod("twitch", "2901646294");
    let begun = Gate::new();
    site.fake.holds(&begun);
    let stretch = site.lib.db.request(vod.id, 100.0, Some(130.0)).unwrap();
    let cancel = AtomicBool::new(false);
    let (seen, _) = mpsc::channel();
    let work = site.work();
    let found = std::thread::scope(|s| {
        let finding = site.find_on(s, &vod, stretch, &cancel, seen);
        begun.reached();
        cancel.store(true, Ordering::Relaxed);
        finding.join().unwrap()
    });
    assert!(found.is_err_and(|e| crate::is_canceled(&e)));
    let whole = format!("{}.m4a", vod.id);
    assert!(!names(&work).iter().any(|n| n.starts_with(&whole)), "{:?}", names(&work));
}

/// With its site out of reach a stretch isn't tried again as the whole audio,
/// ten hours for a minute if the network is back by then (pipeline.rs
/// `audio_for`: "when the section fails for any reason but a stop or a site
/// that can't be reached").
#[test]
fn a_stretch_whose_site_cant_be_reached_downloads_nothing_else() {
    let mut site = Site::new();
    let vod = site.vod("twitch", "2901646294");
    site.fake.loses_network();
    let (found, _) = site.find(&vod, 100.0, Some(130.0), None);
    assert_eq!(found.unwrap_err().to_string(), "Couldn't connect. Check your internet connection and try again.");
    // Its details, and once more to tell whether it's the site.
    assert_eq!(site.fake.turned_away(), 2, "it was tried again as the whole audio");
}

/// A connection that drops as a stretch downloads, and is back a moment
/// later, costs it nothing but a second try: not ten hours for a minute
/// (pipeline.rs `audio_for`: "if it's there the section is tried once more, as
/// the connection may only have dropped").
#[test]
fn a_stretch_whose_connection_drops_for_a_moment_is_still_a_section() {
    let mut site = Site::new();
    let vod = site.vod("twitch", "2901646294");
    site.fake.shuts_out_ffmpeg(1);
    let (found, _) = site.find(&vod, 100.0, Some(130.0), None);
    let Source::Section { path, start, .. } = found.unwrap() else { panic!("not a section") };
    assert_eq!((start, Media::read(&path).unwrap().duration), (100.0, 30.0));
}

/// Where only ffmpeg is kept off the network (a firewall that asks for each
/// program, a proxy only yt-dlp uses), a stretch doesn't wait for a site
/// that's there all along: its VOD's whole audio comes in, through yt-dlp
/// (pipeline.rs `audio_for`: "ffmpeg fetches it, which may be kept off the
/// network where yt-dlp isn't").
#[test]
fn a_stretch_ffmpeg_alone_cant_connect_for_comes_from_the_whole_audio() {
    let mut site = Site::new();
    let vod = site.vod("twitch", "2901646294");
    site.fake.shuts_out_ffmpeg(u32::MAX);
    let (found, _) = site.find(&vod, 100.0, Some(130.0), None);
    assert_eq!(found.unwrap(), Source::Whole { path: site.lib.paths.source_audio(vod.id, "m4a"), downloaded: true });
}

/// Nor where the system's ffmpeg is an old one and what's out of reach is
/// where VODscribe's own comes from, as on a network that blocks GitHub
/// (pipeline.rs `audio_for`: "VODscribe's own ffmpeg comes from elsewhere").
#[test]
fn a_stretch_whose_ffmpeg_cant_be_downloaded_comes_from_the_whole_audio() {
    let mut site = Site::new();
    let vod = site.vod("twitch", "2901646294");
    let net = crate::testkit::Net::new();
    net.cant_reach(crate::deps::ffmpeg().unwrap().url);
    site.ffmpeg.trusts_anyone();
    let (found, _) = site.find(&vod, 100.0, Some(130.0), None);
    assert_eq!(found.unwrap(), Source::Whole { path: site.lib.paths.source_audio(vod.id, "m4a"), downloaded: true });
}

/// A stretch's section downloaded before its start moved (widened to a line
/// written since, `Db::snap_stretch`) isn't taken for the new one, whose
/// words would come that much early (pipeline.rs `audio_for`: "A section
/// downloaded before is of the stretch as it was").
#[test]
fn a_section_of_a_stretch_since_widened_is_downloaded_again() {
    let mut site = Site::new();
    let vod = site.vod("twitch", "2901646294");
    let cut_at = |found: Result<Source>| {
        let Source::Section { path, start, .. } = found.unwrap() else { panic!("not a section") };
        (start, Media::read(&path).unwrap().cut_from.unwrap().1)
    };
    let (found, _) = site.find(&vod, 100.0, Some(130.0), None);
    assert_eq!(cut_at(found), (100.0, 100.0));
    site.lib.db.insert_segments(vod.id, &[line("Said across its start.", 98.0, 102.0)]).unwrap();
    // The same request, still waiting (`Db::request`).
    let (found, _) = site.find(&vod, 100.0, Some(130.0), None);
    assert_eq!(cut_at(found), (98.0, 98.0));
}

/// Has `vod`'s details looked up `minutes` ago, whole: the link they name, of
/// the session they came from.
fn looked_up_ago(site: &Site, vod: &Vod, minutes: u64) -> String {
    looked_up_at(site, vod, SystemTime::now() - Duration::from_secs(minutes * 60))
}

/// `looked_up_ago`, at the time `then`.
fn looked_up_at(site: &Site, vod: &Vod, then: SystemTime) -> String {
    let session = format!("{}&session=earlier", vod.info.url);
    let looked_up = yt_dlp::details("youtube", &vod.info.platform_id, &session, "A talk", 600.0);
    let info = site.lib.paths.source_info(vod.id);
    fs::write(&info, looked_up.to_string()).unwrap();
    fs::File::options().write(true).open(&info).unwrap().set_modified(then).unwrap();
    session
}

/// A download's details looked up over half an hour ago are looked up
/// again before it starts: here the old ones name a link of the session they
/// came from, and the new look-up's download comes in (pipeline.rs `INFO_MAX_AGE`: "Stream URLs in
/// a saved info JSON expire …, so a download that starts later than this
/// probes the VOD again").
#[test]
fn details_looked_up_over_half_an_hour_ago_are_looked_up_again() {
    let mut site = Site::new();
    let vod = site.vod("youtube", "noa29qsTc4g");
    looked_up_ago(&site, &vod, 31);
    let Source::Whole { path, .. } = site.find(&vod, 0.0, None, None).0.unwrap() else { panic!("not whole") };
    assert_eq!(Media::read(&path).unwrap().cut_from, Some((vod.info.url.clone(), 0.0)));
}

/// Details looked up while the computer's clock was a day ahead aren't taken
/// for new ones till that day comes: they're looked up again (pipeline.rs
/// `fresh_info`: "from a time still to come").
#[test]
fn details_looked_up_while_the_clock_was_ahead_are_looked_up_again() {
    let mut site = Site::new();
    let vod = site.vod("youtube", "noa29qsTc4g");
    looked_up_at(&site, &vod, SystemTime::now() + Duration::from_secs(24 * 60 * 60));
    let Source::Whole { path, .. } = site.find(&vod, 0.0, None, None).0.unwrap() else { panic!("not whole") };
    assert_eq!(Media::read(&path).unwrap().cut_from, Some((vod.info.url.clone(), 0.0)));
}

/// A download's details looked up less than half an hour ago are used as
/// they are, not looked up again: here they name a link of the session
/// they came from (pipeline.rs `INFO_MAX_AGE`: "a download that starts
/// later than this probes the VOD again"; fetch.rs `probe`: "so the later
/// download reuses it instead of resolving the URL a second time").
#[test]
fn details_looked_up_minutes_ago_are_used_as_they_are() {
    let mut site = Site::new();
    let vod = site.vod("youtube", "noa29qsTc4g");
    let session = looked_up_ago(&site, &vod, 29);
    let Source::Whole { path, .. } = site.find(&vod, 0.0, None, None).0.unwrap() else { panic!("not whole") };
    assert_eq!(Media::read(&path).unwrap().cut_from, Some((session, 0.0)));
}

/// Details cut short as they were written, as a full disk cuts them, aren't
/// used, however new: they're looked up again, and the download comes in at
/// the first try (pipeline.rs `fresh_info`: "one a full disk cut short would
/// fail each try again till it's old").
#[test]
fn details_cut_short_are_looked_up_again() {
    let mut site = Site::new();
    let vod = site.vod("youtube", "noa29qsTc4g");
    let session = format!("{}&session=earlier", vod.info.url);
    let looked_up = yt_dlp::details("youtube", "noa29qsTc4g", &session, "A talk", 600.0).to_string();
    fs::write(site.lib.paths.source_info(vod.id), &looked_up.as_bytes()[..looked_up.len() / 2]).unwrap();
    let Source::Whole { path, .. } = site.find(&vod, 0.0, None, None).0.unwrap() else { panic!("not whole") };
    assert_eq!(Media::read(&path).unwrap().cut_from, Some((vod.info.url.clone(), 0.0)));
}

/// A link where a download's details are kept isn't taken for ones looked
/// up just now: they're looked up, in place of the link, and the download
/// comes in at the first try (pipeline.rs `fresh_info`: "probed again first if it's older than its URLs last, … or a link").
#[test]
fn a_link_where_details_are_kept_is_looked_up_again() {
    let mut site = Site::new();
    let vod = site.vod("youtube", "noa29qsTc4g");
    let theirs = Theirs::new();
    if !theirs.linked_at(&site.lib.paths.source_info(vod.id)) {
        return;
    }
    let Source::Whole { path, .. } = site.find(&vod, 0.0, None, None).0.unwrap() else { panic!("not whole") };
    assert_eq!(Media::read(&path).unwrap().cut_from, Some((vod.info.url.clone(), 0.0)));
    theirs.untouched();
}

/// A VOD's whole audio stopped partway carries on from what's in when it's
/// asked again, rather than starting over: its progress goes on from where
/// it stopped (pipeline.rs `download`: "Downloads a VOD's whole audio,
/// resuming a partial download"; fetch.rs `download`: "An interrupted
/// download resumes … when called again with the same `out_stem`").
#[test]
fn a_whole_audio_stopped_partway_carries_on_from_where_it_stopped() {
    let mut site = Site::new();
    let vod = site.vod("youtube", "noa29qsTc4g");
    let halfway = Gate::new();
    site.fake.holds_at(0.5, &halfway);
    let stretch = site.lib.db.request(vod.id, 0.0, None).unwrap();
    let cancel = AtomicBool::new(false);
    let (seen, _) = mpsc::channel();
    let stopped = std::thread::scope(|s| {
        let finding = site.find_on(s, &vod, stretch, &cancel, seen);
        halfway.reached();
        cancel.store(true, Ordering::Relaxed);
        finding.join().unwrap()
    });
    assert!(stopped.is_err_and(|e| crate::is_canceled(&e)));
    site.fake.holds_at(0.5, &Gate::opened());
    let (found, seen) = site.find(&vod, 0.0, None, None);
    assert_eq!(found.unwrap(), Source::Whole { path: site.lib.paths.source_audio(vod.id, "m4a"), downloaded: true });
    assert_eq!(seen, [0.0, 0.75, 1.0], "on from the half that was in");
}

/// A VOD's whole audio already downloaded in full, not yet recorded (as
/// after a quit just as it ended), is used as it is, not downloaded again
/// (fetch.rs `download`: "a finished one is reused, when called again with
/// the same `out_stem`").
#[test]
fn a_whole_audio_downloaded_in_full_is_not_downloaded_again() {
    let mut site = Site::new();
    let vod = site.vod("youtube", "noa29qsTc4g");
    let first = site.find(&vod, 0.0, None, None).0.unwrap();
    let (again, seen) = site.find(&vod, 0.0, None, None);
    assert_eq!(again.unwrap(), first);
    assert_eq!(seen, [0.0], "nothing downloaded");
}

/// One that's shorter than its VOD isn't: till 0.7.3 a download whose site
/// stopped answering partway could end so (fetch.rs `drop_short`).
#[test]
fn a_short_whole_audio_left_from_before_is_downloaded_again() {
    let mut site = Site::new();
    let vod = site.vod("youtube", "noa29qsTc4g");
    let path = site.lib.paths.source_audio(vod.id, "m4a");
    Media::sound(300.0).write(&path);
    let (found, _) = site.find(&vod, 0.0, None, None);
    assert_eq!(found.unwrap(), Source::Whole { path: path.clone(), downloaded: true });
    assert_eq!(Media::read(&path).unwrap().duration, 600.0);
}

/// A stretch being downloaded says so, from nothing in, and how far its
/// download is as it comes (CHANGELOG.md, 0.6.0: "a part waiting or being
/// transcribed says how far it is"; pipeline.rs `audio_for`'s `report`).
#[test]
fn a_stretch_being_downloaded_says_so_and_how_far_it_is() {
    let mut site = Site::new();
    let vod = site.vod("youtube", "noa29qsTc4g");
    let begun = Gate::new();
    site.fake.holds(&begun);
    let stretch = site.lib.db.request(vod.id, 0.0, None).unwrap();
    let id = stretch.id;
    let other = Db::open_in(&site.lib.paths).unwrap();
    let cancel = AtomicBool::new(false);
    let (tx, seen) = mpsc::channel();
    let found = std::thread::scope(|s| {
        let finding = site.find_on(s, &vod, stretch, &cancel, tx);
        begun.reached();
        let asked = other.stretch(id).unwrap().unwrap();
        // Let go before asserting, so a failure fails rather than waits.
        begun.open();
        (asked, finding.join().unwrap())
    });
    let (asked, found) = found;
    assert_eq!((asked.status, asked.progress), (Status::Downloading, 0.0));
    assert!(found.is_ok());
    assert_eq!(seen.try_iter().collect::<Vec<_>>(), [0.0, 0.25, 0.5, 0.75, 1.0]);
}

/// A section's progress is gauged from its part file's growth against the
/// size its bitrate makes of its length, as yt-dlp says nothing of a
/// section ffmpeg downloads till it's done (fetch.rs `download`: "its
/// progress is gauged from the part files' growth against the size the
/// stream's bitrate makes of its length").
#[test]
fn a_sections_progress_is_gauged_from_its_part_file() {
    let mut site = Site::new();
    let vod = site.vod_with("twitch", "2901646294", serde_json::json!({ "tbr": 128.0 }));
    let halfway = Gate::new();
    site.fake.holds_at(0.5, &halfway);
    let stretch = site.lib.db.request(vod.id, 100.0, Some(130.0)).unwrap();
    let cancel = AtomicBool::new(false);
    let (tx, seen) = mpsc::channel();
    let found = std::thread::scope(|s| {
        let finding = site.find_on(s, &vod, stretch, &cancel, tx);
        halfway.reached();
        // Half of it is in, and the fake hasn't said so yet. Let go before
        // asserting, so a failure fails rather than waits.
        let until = Instant::now() + WAIT;
        let gauged = std::iter::from_fn(|| seen.recv_timeout(until.saturating_duration_since(Instant::now())).ok())
            .any(|f| f == 0.5);
        halfway.open();
        (gauged, finding.join().unwrap())
    });
    let (gauged, found) = found;
    assert!(gauged, "half of the section gauged while it was held");
    assert!(matches!(found, Ok(Source::Section { .. })));
}

/// A download under way is its part file as it is, and once it's finished
/// there's none (pipeline.rs `partial_download`: "The file VOD `vod`'s
/// download is being written to, as it is … None when no download has
/// begun, or it has finished"; CHANGELOG.md, 0.7.1 Fixes: "Show in folder
/// works during a download.").
#[test]
fn a_download_under_way_is_its_part_file_and_none_once_finished() {
    let mut site = Site::new();
    let vod = site.vod("youtube", "noa29qsTc4g");
    let halfway = Gate::new();
    site.fake.holds_at(0.5, &halfway);
    let stretch = site.lib.db.request(vod.id, 0.0, None).unwrap();
    let cancel = AtomicBool::new(false);
    let (tx, _) = mpsc::channel();
    let paths = site.lib.paths.clone();
    let part = paths.work().join(format!("{}.m4a.part", vod.id));
    let found = std::thread::scope(|s| {
        let finding = site.find_on(s, &vod, stretch, &cancel, tx);
        halfway.reached();
        let partial = partial_download(&paths, &vod);
        halfway.open();
        assert_eq!(partial, Some(part.clone()));
        finding.join().unwrap()
    });
    assert!(found.is_ok());
    assert_eq!(partial_download(&paths, &vod), None);
}

/// What downloads of a video left at other heights (lib.rs
/// `Paths::source_video_part_stem`) goes when it's kept, whole files with the
/// parts, as after a quit with the picture in and the sound still coming
/// (pipeline.rs `remove_parts`: "a whole file but that one is no longer known
/// to be the VOD's"). A file of someone's own put there meanwhile and another
/// VOD's stay, and one with a height in its name put there since is no
/// download's.
#[test]
fn what_downloads_at_other_heights_left_goes_when_a_video_is_kept() {
    let mut site = Site::new();
    let vod = site.vod("rumble", "v1");
    let (paths, id) = (site.lib.paths.clone(), vod.id);
    let media = paths.vod_home(id).media();
    fs::create_dir_all(&media).unwrap();
    claim_media(&site.lib.db, &paths, id, None).unwrap();
    let left = ["480p.f137.mp4", "480p.f140.m4a.part", "720p.mp4", "720p.temp.mp4", "720p.mp4.ytdl", "mp4.part"];
    let theirs = [". My talk.mp4", ".final.mp4", ".720p.final.mp4", "0.720p.mp4.part"].map(|end| format!("{id}{end}"));
    for name in left.iter().map(|end| format!("{id}.{end}")).chain(theirs.clone()) {
        fs::write(media.join(name), b"x").unwrap();
    }
    let (found, _) = site.find(&vod, 0.0, None, Some(&Playable::default()));
    let video = paths.source_video(id, "mp4");
    assert_eq!(found.unwrap(), Source::Whole { path: video.clone(), downloaded: true });
    let mut stay = theirs.to_vec();
    stay.push(format!("{id}.mp4"));
    stay.sort();
    assert_eq!(names(&media), stay);
    fs::write(media.join(format!("{id}.480p.mp4")), b"a wedding").unwrap();
    assert_eq!(own_media(&site.lib.db, &paths, id).unwrap(), [video]);
}

/// A download so far is its part file, whatever height its name says
/// (pipeline.rs `partial_download`: "the kept video's at whatever height").
#[test]
fn a_download_so_far_is_found_at_whatever_height() {
    let site = Site::new();
    let vod = site.vod("rumble", "v1");
    let paths = &site.lib.paths;
    let media = paths.vod_home(vod.id).media();
    fs::create_dir_all(&media).unwrap();
    let part = media.join(format!("{}.720p.mp4.part", vod.id));
    fs::write(&part, b"x").unwrap();
    assert_eq!(partial_download(paths, &vod), Some(part));
}

/// All of a VOD from a site without its own player downloads its video,
/// kept to play here when it plays on this computer (pipeline.rs
/// `download`: "or, with `video`, its video to keep (sites without their
/// own player)"; CHANGELOG.md, 0.3.0: "Their video, or audio, is kept on
/// your computer to play in VODscribe, in a format your computer plays").
#[test]
fn all_of_a_vod_from_a_site_without_its_own_player_keeps_its_video() {
    let mut site = Site::new();
    let vod = site.vod("rumble", "v1");
    let (found, _) = site.find(&vod, 0.0, None, Some(&Playable::default()));
    let path = site.lib.paths.source_video(vod.id, "mp4");
    assert_eq!(found.unwrap(), Source::Whole { path: path.clone(), downloaded: true });
    assert!(Media::read(&path).unwrap().video.is_some());
    assert_eq!(site.lib.db.media_path(vod.id).unwrap(), Some(path.to_string_lossy().into_owned()));
}

/// A VOD whose video is downloaded to transcribe all of it is as long as
/// that video, where its site said less (db.rs `lengthen`).
#[test]
fn a_vod_is_as_long_as_the_video_kept_of_it() {
    let mut site = Site::new();
    let vod = site.vod("rumble", "v1");
    site.fake.runs(&vod.info.url, 600.6);
    site.find(&vod, 0.0, None, Some(&Playable::default())).0.unwrap();
    assert_eq!(site.lib.db.vod(vod.id).unwrap().unwrap().info.duration, Some(600.6));
}

/// A video downloaded that doesn't play on this computer isn't kept: it's
/// transcribed from the work folder and goes with the work files (pipeline.rs
/// `download`: "Kept to play only if what arrived plays here … Otherwise
/// it's still transcribed, from the work dir, and goes with the rest of the
/// work files after").
#[test]
fn a_video_downloaded_that_does_not_play_here_is_not_kept() {
    let mut site = Site::new();
    let vod = site.vod("rumble", "v1");
    let plays_nothing = Playable { video: Vec::new(), audio: Vec::new() };
    let (found, _) = site.find(&vod, 0.0, None, Some(&plays_nothing));
    let path = site.lib.paths.source_audio(vod.id, "mp4");
    assert_eq!(found.unwrap(), Source::Whole { path: path.clone(), downloaded: true });
    assert_eq!(site.lib.db.media_path(vod.id).unwrap(), None);
    assert_eq!(kept_videos(&site.lib), Vec::<String>::new());
    remove_work_files(&site.work(), vod.id);
    assert!(!path.exists(), "gone with the work files");
}

/// A stretch of a VOD from a site without its own player downloads its
/// section's sound, never the video, even offered one to keep (worker.rs
/// `cancel`: "A stretch's own section never downloads the video: a
/// download there is "Keep video"'s, or Play's").
#[test]
fn a_stretch_of_a_site_without_its_own_player_never_downloads_the_video() {
    let mut site = Site::new();
    let vod = site.vod("rumble", "v1");
    let (found, _) = site.find(&vod, 100.0, Some(130.0), Some(&Playable::default()));
    let Ok(Source::Section { path, start: 100.0, .. }) = found else { panic!("not its section: {found:?}") };
    assert!(Media::read(&path).unwrap().video.is_none(), "its sound alone");
    assert_eq!(site.lib.db.media_path(vod.id).unwrap(), None);
    assert_eq!(kept_videos(&site.lib), Vec::<String>::new());
}

/// All of a VOD from YouTube, Twitch or Kick, whose own players play it,
/// downloads its audio alone, never its video, even offered one to keep
/// (pipeline.rs `keeps_video`: "any site but those with embeds of their
/// own"; `download`: "its video to keep (sites without their own player)").
#[test]
fn all_of_a_vod_from_a_site_with_its_own_player_downloads_its_audio_alone() {
    let mut site = Site::new();
    for (platform, id) in [("youtube", "noa29qsTc4g"), ("twitch", "2901646294"), ("kick", "k1")] {
        let vod = site.vod(platform, id);
        let (found, _) = site.find(&vod, 0.0, None, Some(&Playable::default()));
        let path = site.lib.paths.source_audio(vod.id, "m4a");
        assert_eq!(found.unwrap(), Source::Whole { path, downloaded: true }, "{platform}");
        assert_eq!(site.lib.db.media_path(vod.id).unwrap(), None, "{platform}");
    }
    assert_eq!(kept_videos(&site.lib), Vec::<String>::new());
}

/// A VOD's work files all go once it's done with, its details, its whole
/// audio, its sections and what was left of a download stopped partway, and no
/// other VOD's (pipeline.rs `work_files`: "Everything in `Paths::work`
/// belonging to VOD `vod_id`: its info JSON, the audio, and any partial
/// download fragments"; CHANGELOG.md, 0.3.0 Fixes: "Stopping or removing a
/// download could leave partial files behind.").
#[test]
fn a_vods_work_files_all_go_and_no_other_vods() {
    let mut site = Site::new();
    let (vod, other) = (site.vod("youtube", "noa29qsTc4g"), site.vod("twitch", "2901646294"));
    site.find(&vod, 0.0, None, None).0.unwrap();
    site.find(&vod, 100.0, Some(130.0), None).0.unwrap();
    site.find(&other, 0.0, None, None).0.unwrap();
    let begun = Gate::new();
    site.fake.holds(&begun);
    let stretch = site.lib.db.request(vod.id, 200.0, Some(230.0)).unwrap();
    let cancel = AtomicBool::new(false);
    let (tx, _) = mpsc::channel();
    let stopped = std::thread::scope(|s| {
        let finding = site.find_on(s, &vod, stretch, &cancel, tx);
        begun.reached();
        cancel.store(true, Ordering::Relaxed);
        finding.join().unwrap()
    });
    assert!(stopped.is_err());
    let mine = site.work_files().into_iter().filter(|n| n.starts_with(&format!("{}.", vod.id))).count();
    assert_eq!(mine, 4, "details, whole audio, a section, a part: {:?}", site.work_files());
    remove_work_files(&site.work(), vod.id);
    let others = [format!("{}.info.json", other.id), format!("{}.m4a", other.id)];
    assert_eq!(site.work_files(), others);
}

/// A request's own section goes when it's done with, finished or part of
/// one, and nothing else of its VOD (pipeline.rs `remove_section`:
/// "Deletes request `stretch_id`'s section of audio, and any part of one";
/// worker.rs `cancel`: "Its section of audio goes").
#[test]
fn a_requests_section_goes_and_nothing_else_of_its_vod() {
    let mut site = Site::new();
    let vod = site.vod("youtube", "noa29qsTc4g");
    let Source::Section { path: done, .. } = site.find(&vod, 100.0, Some(130.0), None).0.unwrap() else {
        panic!("not a section")
    };
    // The request `find` made, asked for again: the same one.
    let finished = site.lib.db.request(vod.id, 100.0, Some(130.0)).unwrap();
    site.find(&vod, 0.0, None, None).0.unwrap();
    let begun = Gate::new();
    site.fake.holds(&begun);
    let stopped = site.lib.db.request(vod.id, 200.0, Some(230.0)).unwrap();
    let cancel = AtomicBool::new(false);
    let (tx, _) = mpsc::channel();
    std::thread::scope(|s| {
        let finding = site.find_on(s, &vod, stopped.clone(), &cancel, tx);
        begun.reached();
        cancel.store(true, Ordering::Relaxed);
        assert!(finding.join().unwrap().is_err());
    });
    let before = site.work_files();
    remove_section(&site.lib.paths, vod.id, finished.id);
    assert!(!done.exists());
    let less_one: Vec<_> =
        before.iter().filter(|n| **n != done.file_name().unwrap().to_string_lossy()).cloned().collect();
    assert_eq!(site.work_files(), less_one);
    remove_section(&site.lib.paths, vod.id, stopped.id);
    let left = [format!("{}.info.json", vod.id), format!("{}.m4a", vod.id)];
    assert_eq!(site.work_files(), left, "the details and the whole audio stay");
}

/// A YouTube chat still downloading in the work folder isn't cleared with
/// a VOD's work files when its transcription ends first (lib.rs
/// `Paths::temp_chat`: "Not named `<id>.…`: `pipeline::remove_work_files`
/// clears those when a transcription ends, which may be while the chat is
/// still downloading"; CHANGELOG.md, 0.3.0 Fixes: "A YouTube chat could fail
/// when its transcription finished first.").
#[test]
fn a_youtube_chat_still_downloading_is_not_cleared_with_the_work_files() {
    let mut site = Site::new();
    let vod = site.vod("youtube", "noa29qsTc4g");
    site.find(&vod, 0.0, None, None).0.unwrap();
    let chat = PathBuf::from(format!("{}.live_chat.json.part", site.lib.paths.temp_chat(vod.id).display()));
    fs::write(&chat, "{}\n").unwrap();
    remove_work_files(&site.work(), vod.id);
    assert!(chat.is_file());
}

/// A VOD's video is kept for any site but those whose own players play it,
/// and never for a file on this computer (pipeline.rs `keeps_video`: "any
/// site but those with embeds of their own (and files on this computer,
/// played in place)").
#[test]
fn videos_are_kept_for_sites_without_players_of_their_own() {
    for platform in SITE_PLAYERS {
        assert!(!keeps_video(platform), "{platform}");
    }
    assert!(!keeps_video(crate::local::PLATFORM), "files are played in place");
    assert!(keeps_video("rumble") && keeps_video("dailymotion"));
}

/// The page keeps its own copies of these (it can't ask for them before
/// drawing): they must say what the app does.
#[test]
fn the_page_agrees_on_site_players_and_the_default_height() {
    let page = include_str!("../../../../apps/desktop/src/lib/platform.ts");
    let players = SITE_PLAYERS.map(|p| format!("{p:?}")).join(", ");
    assert!(page.contains(&format!("[{players}].includes(vod.platform)")), "hasSitePlayer lists {players}");
    let height = crate::settings::DEFAULT_VIDEO_HEIGHT;
    assert!(page.contains(&format!("export const DEFAULT_HEIGHT = {height};")), "DEFAULT_HEIGHT is {height}");
}

/// A download's pieces go by their name, not another's that only starts
/// the same (pipeline.rs `remove_work_prefix`: "not another's whose name
/// only starts the same").
#[test]
fn work_files_go_by_their_prefix_only() {
    let dir = crate::TempDir::new("prefix");
    for name in ["clip-12.info.json", "clip-12-1000-2000.mp4.part", "clip-123.info.json", "clip-12x"] {
        fs::write(dir.join(name), b"").unwrap();
    }
    remove_work_prefix(&dir, "clip-12");
    let mut left: Vec<_> =
        fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    left.sort();
    assert_eq!(left, ["clip-123.info.json", "clip-12x"]);
}

/// A video without sound is done at once, with no lines: no worker runs
/// (the one given doesn't exist). Skipped where ffmpeg isn't installed.
#[test]
fn a_video_without_sound_is_done_without_transcribing() {
    let Some(ffmpeg) = real::ffmpeg() else { return };
    let dir = crate::TempDir::new("silent");
    let file = dir.join("silent.mp4");
    let made = std::process::Command::new(&ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=d=1:s=160x90"])
        .arg(&file)
        .status()
        .unwrap();
    assert!(made.success());
    let mut db = Db::open(Path::new(":memory:")).unwrap();
    let (vod, _) = db.add_vod(&crate::local::probe(&ffmpeg, &file, &AtomicBool::new(false)).unwrap()).unwrap();
    let stretch = db.request(vod.id, 0.0, None).unwrap();
    let none = WorkerSpec {
        program: dir.join("no-such-worker"),
        model_id: "none",
        model_dir: dir.join("none"),
        provider: "cpu",
        batch: 1,
        lib_dirs: Vec::new(),
    };
    let transcription = Transcription { worker: none, fallback: None };
    let mut seen = Vec::new();
    let (cancel, mut notice) = (AtomicBool::new(false), |_: String| {});
    let mut report = |s, _| seen.push(s);
    let audio = Audio { path: file, offset: 0.0 };
    transcribe(&mut db, &vod, &stretch, &ffmpeg, &audio, &transcription, &cancel, &mut report, &mut notice).unwrap();
    assert_eq!(seen, [Status::Done]);
    let vod = db.vod(vod.id).unwrap().unwrap();
    assert_eq!((vod.status, vod.transcribed), (Status::Done, crate::stretches::Transcribed::All));
    assert_eq!(db.transcribed_until(vod.id).unwrap(), 0.0, "no lines");
}

#[test]
fn fills_in_a_channel_from_the_info_kept() {
    let root = crate::TempDir::new("fill-channels");
    let paths = Paths::new(root.to_path_buf());
    fs::create_dir_all(paths.work()).unwrap();
    let db = Db::open(Path::new(":memory:")).unwrap();
    let add = |id: &str| {
        let info = VodInfo { platform: "youtube".into(), ..crate::edits::tests::info(id) };
        db.add_vod(&info).unwrap().0
    };
    let (kept, other, none) = (add("aaa"), add("bbb"), add("ccc"));
    let info = |id: &str| {
        serde_json::json!({ "id": id, "extractor_key": "Youtube", "webpage_url": format!("https://www.youtube.com/watch?v={id}"),
            "uploader_id": "@quill", "uploader_url": "https://www.youtube.com/@quill" })
        .to_string()
    };
    fs::write(paths.source_info(kept.id), info("aaa")).unwrap();
    // Another video's info under this VOD's name isn't its.
    fs::write(paths.source_info(other.id), info("zzz")).unwrap();
    fill_channels(&db, &paths, &db.vods().unwrap());
    let channel = |id: i64| {
        let info = db.vod(id).unwrap().unwrap().info;
        (info.channel_login, info.channel_url)
    };
    assert_eq!(channel(kept.id), (Some("@quill".into()), Some("https://www.youtube.com/@quill".into())));
    assert_eq!(channel(other.id), (None, None));
    assert_eq!(channel(none.id), (None, None), "nothing kept, nothing known");
}

/// Refresh details takes the channel's login and page from what the
/// site says now (a stand-in yt-dlp answering with `answer` beside it),
/// only for the VOD's own video, and only what's named; the VOD's own
/// info JSON, which the pipeline reads, stays as it was, and nothing of
/// the look-up is left in the work folder.
#[test]
fn refreshing_details_takes_the_channel_the_site_names() {
    let root = crate::TempDir::new("refresh-details");
    let paths = Paths::new(root.join("data"));
    fs::create_dir_all(paths.work()).unwrap();
    let answer = root.join("answer.json");
    let path = root.join("yt-dlp");
    fs::write(&path, format!("#!/bin/sh\ncat '{}' || exit 1\n", answer.display())).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    let yt_dlp = YtDlp { path, js_runtime: None, cache: None };
    let db = std::sync::Mutex::new(Db::open(Path::new(":memory:")).unwrap());
    let info = VodInfo {
        platform: "youtube".into(),
        url: "https://www.youtube.com/watch?v=aaa".into(),
        title: "As added".into(),
        ..crate::edits::tests::info("aaa")
    };
    let vod = db.lock().unwrap().add_vod(&info).unwrap().0;
    // What the pipeline found when it was added, and reads for a download.
    fs::write(paths.source_info(vod.id), b"{\"kept\":true}").unwrap();
    let say = |id: &str, channel: serde_json::Value| {
        let mut json = serde_json::json!({ "id": id, "extractor_key": "Youtube", "title": "Renamed since",
            "webpage_url": format!("https://www.youtube.com/watch?v={id}"), "duration": 99.0 });
        json.as_object_mut().unwrap().extend(channel.as_object().unwrap().clone());
        fs::write(&answer, json.to_string()).unwrap();
    };
    let no = AtomicBool::new(false);
    let refresh = || refresh_details(&db, &yt_dlp, &paths, vod.id, &no);
    let channel = || {
        let info = db.lock().unwrap().vod(vod.id).unwrap().unwrap().info;
        (info.channel_login, info.channel_url)
    };

    // Nothing named, nothing guessed: what's kept stays as it is.
    say("aaa", serde_json::json!({ "channel": "Quill" }));
    refresh().unwrap();
    assert_eq!(channel(), (None, None));

    // Another video's info isn't this VOD's.
    say("zzz", serde_json::json!({ "uploader_id": "@other", "uploader_url": "https://www.youtube.com/@other" }));
    assert!(refresh().unwrap_err().to_string().contains("another video"));
    assert_eq!(channel(), (None, None));

    // Its own: the channel's login and page, and nothing else of it.
    say("aaa", serde_json::json!({ "uploader_id": "@quill", "uploader_url": "https://www.youtube.com/@quill" }));
    let refreshed = refresh().unwrap();
    assert_eq!(
        (refreshed.info.channel_login.as_deref(), refreshed.info.channel_url.as_deref()),
        (Some("@quill"), Some("https://www.youtube.com/@quill"))
    );
    assert_eq!((refreshed.info.title.as_str(), refreshed.info.duration), ("As added", info.duration));

    // A page off the VOD's site isn't one; the login named still is. And
    // what the site no longer names stays.
    say("aaa", serde_json::json!({ "uploader_id": "@quill2", "uploader_url": "https://evil.example/@quill" }));
    refresh().unwrap();
    assert_eq!(channel(), (Some("@quill2".into()), Some("https://www.youtube.com/@quill".into())));

    // The site can't be asked: an error, and nothing changes.
    fs::remove_file(&answer).unwrap();
    assert!(refresh().is_err());
    assert_eq!(channel(), (Some("@quill2".into()), Some("https://www.youtube.com/@quill".into())));

    assert_eq!(fs::read(paths.source_info(vod.id)).unwrap(), b"{\"kept\":true}");
    let left: Vec<_> = fs::read_dir(paths.work()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left, [paths.source_info(vod.id).file_name().unwrap()], "nothing of the look-ups left");

    // A file on this computer has no site to ask.
    let file = VodInfo { platform: crate::local::PLATFORM.into(), ..crate::edits::tests::info("f") };
    let file = db.lock().unwrap().add_vod(&file).unwrap().0;
    assert!(refresh_details(&db, &yt_dlp, &paths, file.id, &no).is_err());
}

/// What downloads left of VODs no longer in the library goes at the start,
/// in the library's own folder and in those VODs have of their own, and
/// nothing else (pipeline.rs `tidy_media`: "Files of VODs still there stay,
/// as a paused download carries on from its parts", "A whole video stays",
/// "So does a file with an id the library never gave a VOD"). A VOD's own
/// files go with it, whole or not (`remove_media`).
#[test]
fn tidies_media_of_vods_gone() {
    let lib = Library::new();
    let paths = lib.paths.clone();
    let media = paths.shared().media();
    fs::create_dir_all(&media).unwrap();
    let ids = ["one", "two", "three", "four"].map(|id| lib.add_site_vod("vimeo", id, "A talk", 60.0).id);
    assert_eq!(ids, [1, 2, 3, 4]);
    let kept = [
        "3.mp4",
        "3.f1.mp4.part",
        "A title [4].mp4.part-Frag7.part",
        "29.mp4",
        "29.particle",
        "029.mp4.part",
        "Gone [30].m4a",
        "Gone [30].mp4.part",
        "33.mp4.part",
        "0.mp4.part",
        "29. My talk.mp4.part",
        "29.720p.mp4",
        "29.720p.f137.mp4",
        ".29.mp4.ytdl",
        "-5.mp4.part",
        "notes.txt",
        "77",
    ];
    let gone = [
        ".29.mp4.part",
        "29.mp4.part-Frag65.part",
        "29.mp4.part-Frag65",
        "29.f137.mp4.part",
        "30.mp4.ytdl",
        "29.720p.mp4.part",
        "29.720p.f137.mp4.part-Frag65",
        "30.720p.mp4.ytdl",
    ];
    for name in kept.iter().chain(&gone) {
        fs::write(media.join(name), b"x").unwrap();
    }
    // Folders stay, even named as a VOD's file would be.
    fs::create_dir_all(media.join("31.mp4")).unwrap();
    fs::create_dir_all(media.join("Folder [32]")).unwrap();
    fs::create_dir_all(media.join("31.mp4.part")).unwrap();
    // The folder of a VOD added again since, and one whose VOD is gone.
    let own = |id: &str| paths.sources().join("vimeo").join(id).join("media");
    for (folder, names) in [("three", ["3.mp4.part", "30.mp4.part"]), ("five", ["30.mp4", "30.mp4.ytdl"])] {
        fs::create_dir_all(own(folder)).unwrap();
        names.iter().for_each(|name| fs::write(own(folder).join(name), b"x").unwrap());
    }
    tidy_media(&paths.folders(), &lib.db.vods().unwrap(), 33);
    assert_eq!([names(&own("three")), names(&own("five"))], [["3.mp4.part"], ["30.mp4"]]);
    let mut left: Vec<String> =
        fs::read_dir(&media).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    left.sort();
    let mut stay: Vec<&str> = kept.iter().copied().chain(["31.mp4", "31.mp4.part", "Folder [32]"]).collect();
    stay.sort();
    assert_eq!(left, stay);
    for name in kept.iter().filter(|name| !["3.mp4", "77", "notes.txt"].contains(name)) {
        fs::remove_file(media.join(name)).unwrap();
    }
    fs::write(media.join("3.f1.mp4.part"), b"x").unwrap();
    // And a VOD's own go: the video its row says it has, and its parts by
    // their names, in the shared folder too, where an older version makes
    // them; not a file only named for it, nor another's with its digits.
    let video = paths.source_video(3, "mp4");
    fs::write(&video, b"x").unwrap();
    lib.db.set_media_path(3, Some(&video.to_string_lossy())).unwrap();
    fs::write(media.join("Version 3.1 [3].f137.mp4"), b"x").unwrap();
    fs::write(media.join("Other [34].mp4"), b"x").unwrap();
    assert!(!remove_media(&lib.db, &paths, 3).unwrap(), "some of it left");
    assert_eq!(names(&own("three")), Vec::<String>::new());
    let mut left: Vec<String> =
        fs::read_dir(&media).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    left.sort();
    let stay = [
        "3.mp4",
        "31.mp4",
        "31.mp4.part",
        "77",
        "Folder [32]",
        "Other [34].mp4",
        "Version 3.1 [3].f137.mp4",
        "notes.txt",
    ];
    assert_eq!(left, stay);
}

/// A version from before 0.7.5 moves a VOD's video to the folder all shared,
/// and records it there: till it's moved back (library.rs `settle`), it's
/// the VOD's to delete there (pipeline.rs `own_media`), and no other whole
/// file there is.
#[test]
fn a_video_an_older_version_moved_is_still_its_vods() {
    let lib = Library::new();
    let (db, paths) = (&lib.db, &lib.paths);
    let vod = lib.add_site_vod("vimeo", "one", "A talk", 60.0).id;
    let moved = paths.shared().media().join(format!("{vod}.mp4"));
    fs::create_dir_all(paths.shared().media()).unwrap();
    fs::write(&moved, b"x").unwrap();
    db.set_media_path(vod, Some(&paths.source_video(vod, "mp4").to_string_lossy())).unwrap();
    assert_eq!(own_media(db, paths, vod).unwrap(), Vec::<PathBuf>::new(), "someone's own");
    db.conn
        .execute("UPDATE vods SET media_path = ?2 WHERE id = ?1", rusqlite::params![vod, moved.to_string_lossy()])
        .unwrap();
    assert_eq!(own_media(db, paths, vod).unwrap(), [moved]);
}

/// A VOD's files among the kept videos are those its row knows and a
/// download's parts, and no others (pipeline.rs `own_media`): not a whole
/// video with its number, a link, a folder, or a file a VOD was added from.
#[test]
fn a_vods_own_videos_are_those_its_row_knows() {
    let lib = Library::new();
    let (db, paths) = (&lib.db, &lib.paths);
    let vod = lib.add_site_vod("vimeo", "one", "A talk", 60.0).id;
    let media = paths.vod_home(vod).media();
    fs::create_dir_all(media.join(format!("{vod}.m4v"))).unwrap();
    let file = |name: String| {
        fs::write(media.join(&name), b"x").unwrap();
        media.join(name)
    };
    let mp4 = file(format!("{vod}.mp4"));
    let tall = file(format!("{vod}.720p.mp4"));
    let tall_stream = file(format!("{vod}.720p.f137.mp4"));
    let parts = [file(format!(".{vod}.mp4.part")), file(format!("{vod}.f251.webm.part"))];
    let others = ["{}.txt", "{}.final.mp4", "0{}.mp4", "{}. My talk.mp4", "My talk [{}].mp4", "{}0.mp4"];
    // Whole, and named as what an older version's download left.
    let old = ["{}.webm", "{}.f137.mp4", "{}.temp.mp4"];
    for name in others.iter().chain(&old).chain(&["{}.720p.final.mp4", "{}.tall.mp4", "{}.p.mp4"]) {
        file(name.replace("{}", &vod.to_string()));
    }
    let own = |db: &Db| {
        let mut own = own_media(db, paths, vod).unwrap();
        own.sort();
        own
    };
    let with_parts = |whole: &[&PathBuf]| {
        let mut all: Vec<PathBuf> = whole.iter().map(|p| p.to_path_buf()).chain(parts.clone()).collect();
        all.sort();
        all
    };
    assert_eq!(own(db), with_parts(&[]), "no video of its own");
    db.set_media_path(vod, Some(&mp4.to_string_lossy())).unwrap();
    assert_eq!(own(db), with_parts(&[&mp4]), "the one it has");
    db.set_media_path(vod, None).unwrap();
    assert_eq!(own(db), with_parts(&[&mp4]), "the one it had");
    db.claim_video(vod, None).unwrap();
    assert_eq!(own(db), with_parts(&[&tall, &tall_stream]), "what its download makes");
    db.claim_video(vod, Some("mp4")).unwrap();
    assert_eq!(own(db), with_parts(&[&mp4, &tall, &tall_stream]), "what it puts in its place");
    // The same file, had another VOD been added from it (the folder a link to one of the user's).
    crate::testkit::library::add_file(db, &media, &format!("{vod}.720p.mp4"), &Media::video(10.0));
    assert_eq!(own(db), with_parts(&[&mp4, &tall_stream]), "a VOD was added from the other");
    db.release_video(vod).unwrap();
    assert_eq!(own(db), with_parts(&[]));
}

/// The row knows the video a VOD had from the moment it says it has none
/// till the file's gone (db.rs `VideoLeft`), however it's let go: deleted,
/// or its VOD removed (sources.rs `set_gone`).
#[test]
fn a_vod_knows_the_video_it_had_till_its_deleted() {
    let lib = Library::new();
    let (db, paths) = (&lib.db, &lib.paths);
    let forget: [fn(&Db, i64); 2] = [|db, id| db.set_media_path(id, None).unwrap(), |db, id| db.set_gone(id).unwrap()];
    for (n, forget) in forget.into_iter().enumerate() {
        let vod = lib.add_site_vod("vimeo", &n.to_string(), "A talk", 60.0).id;
        let video = paths.source_video(vod, "webm");
        fs::create_dir_all(video.parent().unwrap()).unwrap();
        fs::write(&video, b"x").unwrap();
        db.set_media_path(vod, Some(&video.to_string_lossy())).unwrap();
        for _ in 0..2 {
            // Again, as an erasure begun again does.
            forget(db, vod);
            assert_eq!(db.media_path(vod).unwrap(), None);
            assert_eq!(db.video_left(vod).unwrap(), Some(VideoLeft::Deleting("webm".into())));
        }
        assert!(!remove_media(db, paths, vod).unwrap());
        assert!(!video.exists());
        assert_eq!(db.video_left(vod).unwrap(), None);
    }
}

/// A download is refused a name that something of the user's has in the kept
/// videos' folder (pipeline.rs `claim_media`), whatever it is and at any
/// height, and goes on with what it left itself.
#[test]
fn a_download_is_refused_a_name_that_is_taken() {
    let mut site = Site::new();
    let vod = site.vod("rumble", "v1");
    let media = site.lib.paths.vod_home(vod.id).media();
    fs::create_dir_all(&media).unwrap();
    // `find` downloads at 1080.
    for end in ["webm", "1080p.mp4", "480p.mp4", "1080p.f137.mp4"] {
        let name = format!("{}.{end}", vod.id);
        let video = media.join(&name);
        fs::write(&video, b"a wedding").unwrap();
        let (found, _) = site.find(&vod, 0.0, None, Some(&Playable::default()));
        let refused = format!("{:#}", found.unwrap_err());
        assert!(refused.contains(&name), "{refused}");
        assert_eq!(fs::read(&video).unwrap(), b"a wedding");
        assert_eq!(site.lib.db.video_left(vod.id).unwrap(), None);
        fs::remove_file(&video).unwrap();
    }
    // A folder too, in any case: `71.MP4` is `71.mp4` on Windows and macOS.
    for end in ["MP4", "720P.MP4"] {
        let folder = media.join(format!("{}.{end}", vod.id));
        fs::create_dir(&folder).unwrap();
        assert!(claim_media(&site.lib.db, &site.lib.paths, vod.id, None).is_err(), "{end}");
        fs::remove_dir(&folder).unwrap();
    }
    // What it left itself on its way, once claimed, is in no one's way.
    let (db, paths) = (&site.lib.db, &site.lib.paths);
    claim_media(db, paths, vod.id, None).unwrap();
    for end in ["1080p.mp4", "480p.f137.mp4"] {
        fs::write(media.join(format!("{}.{end}", vod.id)), b"x").unwrap();
    }
    claim_media(db, paths, vod.id, None).unwrap();
    // A file in its place is, put there since.
    fs::write(paths.source_video(vod.id, "mp4"), b"a wedding").unwrap();
    assert!(claim_media(db, paths, vod.id, None).is_err());
    assert!(!remove_media(db, paths, vod.id).unwrap());
    assert_eq!(names(&media), [format!("{}.mp4", vod.id)]);
}

/// A stream's name without a height is in no download's way (pipeline.rs
/// `downloaded`: "no download reads or writes one, so nothing of the app's
/// touches it"): the video is downloaded beside such files and deleted
/// without them.
#[test]
fn a_stream_with_no_height_in_its_name_is_left_alone() {
    let mut site = Site::new();
    let vod = site.vod("rumble", "v1");
    let media = site.lib.paths.vod_home(vod.id).media();
    fs::create_dir_all(&media).unwrap();
    let left = ["f1.mp4", "f137.mp4", "f251.webm", "temp.mp4"].map(|end| format!("{}.{end}", vod.id));
    left.iter().for_each(|name| fs::write(media.join(name), b"a wedding").unwrap());
    let (found, _) = site.find(&vod, 0.0, None, Some(&Playable::default()));
    let video = site.lib.paths.source_video(vod.id, "mp4");
    assert_eq!(found.unwrap(), Source::Whole { path: video.clone(), downloaded: true });
    assert_eq!(own_media(&site.lib.db, &site.lib.paths, vod.id).unwrap(), [video]);
    assert!(!remove_media(&site.lib.db, &site.lib.paths, vod.id).unwrap());
    assert_eq!(names(&media), left);
    assert!(left.iter().all(|name| fs::read(media.join(name)).unwrap() == b"a wedding"), "written to");
}

/// A video downloaded isn't put over a file that's there (pipeline.rs
/// `place_video`: "it's someone's own, and a rename would replace it"): it
/// waits where it is, the VOD's still, and goes there once that's moved.
/// Killed once it's there and before it's recorded, it's the VOD's too, and
/// the next download makes it again (`claim_media`: "goes, as this one goes
/// there").
#[test]
fn a_video_is_never_put_over_a_file_that_is_there() {
    let lib = Library::new();
    let (db, paths) = (&lib.db, &lib.paths);
    let vod = lib.add_site_vod("vimeo", "one", "A talk", 60.0).id;
    let media = paths.vod_home(vod).media();
    fs::create_dir_all(&media).unwrap();
    claim_media(db, paths, vod, None).unwrap();
    let (whole, kept) = (paths.source_video_part(vod, 720, "mp4"), paths.source_video(vod, "mp4"));
    fs::write(&whole, b"a talk").unwrap();
    fs::write(&kept, b"a wedding").unwrap();
    let refused = format!("{:#}", place_video(db, paths, vod, &whole).unwrap_err());
    assert!(refused.contains(&format!("{vod}.mp4")), "{refused}");
    assert_eq!(fs::read(&kept).unwrap(), b"a wedding");
    assert_eq!(own_media(db, paths, vod).unwrap(), std::slice::from_ref(&whole));
    fs::remove_file(&kept).unwrap();
    assert_eq!(place_video(db, paths, vod, &whole).unwrap(), kept);
    assert_eq!(fs::read(&kept).unwrap(), b"a talk");
    assert_eq!(own_media(db, paths, vod).unwrap(), [kept]);
    claim_media(db, paths, vod, None).unwrap();
    assert_eq!(names(&media), Vec::<String>::new());
}

/// At the start (pipeline.rs `finish_media`): a video being deleted is, one
/// kept again since by an older version stays and is the VOD's own again,
/// and one downloaded and not recorded stays only for a download or a
/// transcription still asked for. A file of someone's own put in a video's
/// place since stays, whether its download is asked for or not.
#[test]
fn the_start_finishes_what_was_left_of_kept_videos() {
    let lib = Library::new();
    let (db, paths) = (&lib.db, &lib.paths);
    let ids = ["deleting", "again", "asked", "transcribed", "stopped", "placed"]
        .map(|name| lib.add_site_vod("vimeo", name, "A talk", 60.0).id);
    let [deleting, again, asked, transcribed, stopped, placed] = ids;
    let video = |id: i64| paths.source_video(id, "mp4");
    let whole = |id: i64| paths.source_video_part(id, 720, "mp4");
    for id in ids {
        fs::create_dir_all(paths.vod_home(id).media()).unwrap();
        fs::write(video(id), b"x").unwrap();
    }
    for id in [deleting, again] {
        db.set_media_path(id, Some(&video(id).to_string_lossy())).unwrap();
        db.set_media_path(id, None).unwrap();
    }
    // As 0.7.3 records one: it doesn't know the other column.
    db.conn.execute("UPDATE vods SET video_ext = 'mp4' WHERE id = ?1", [again]).unwrap();
    // (Their `video` someone's own.)
    for id in [asked, transcribed, stopped] {
        db.claim_video(id, None).unwrap();
        fs::write(whole(id), b"x").unwrap();
    }
    db.claim_video(placed, Some("mp4")).unwrap();
    db.set_video_wanted(asked, Some(720)).unwrap();
    db.request(transcribed, 0.0, None).unwrap();
    finish_media(db, paths).unwrap();
    let there = ids.map(|id| video(id).is_file());
    assert_eq!(there, [false, true, true, true, true, false]);
    assert_eq!([asked, transcribed, stopped].map(|id| whole(id).is_file()), [true, true, false]);
    let left = ids.map(|id| db.video_left(id).unwrap());
    let downloading = Some(VideoLeft::Downloading(None));
    assert_eq!(left, [None, None, downloading.clone(), downloading, None, None]);
}

/// A VOD whose kept video's file is gone downloads it again to be transcribed,
/// and a quit partway leaves what's in for the next start to carry on, not as
/// someone else's file in its way (pipeline.rs `finish_media`: "Its file gone,
/// it's one downloaded again").
#[test]
fn a_video_downloaded_again_as_its_file_was_gone_carries_on_after_a_quit() {
    let lib = Library::new();
    let (db, paths) = (&lib.db, &lib.paths);
    let vod = lib.add_site_vod("vimeo", "one", "A talk", 60.0).id;
    fs::create_dir_all(paths.vod_home(vod).media()).unwrap();
    db.set_media_path(vod, Some(&paths.source_video(vod, "mp4").to_string_lossy())).unwrap();
    db.request(vod, 0.0, None).unwrap();
    claim_media(db, paths, vod, None).unwrap();
    let whole = paths.source_video_part(vod, 720, "mp4");
    fs::write(&whole, b"x").unwrap();
    finish_media(db, paths).unwrap();
    claim_media(db, paths, vod, None).unwrap();
    assert!(whole.is_file(), "downloaded from its start again");
}

/// A missing video that's back before the one downloaded in its place is in
/// stays the VOD's, as that one comes in or at the next start, and the new one
/// goes (pipeline.rs `place_video`: "it's kept, and `file` goes with what else
/// is left"; `finish_media`: "one that was missing as it was asked again, and
/// is back").
#[test]
fn a_missing_video_back_before_another_is_in_stays() {
    let lib = Library::new();
    let (db, paths) = (&lib.db, &lib.paths);
    let vod = lib.add_site_vod("vimeo", "one", "A talk", 60.0).id;
    fs::create_dir_all(paths.vod_home(vod).media()).unwrap();
    let (kept, whole) = (paths.source_video(vod, "mp4"), paths.source_video_part(vod, 720, "mp4"));
    let recorded = || db.set_media_path(vod, Some(&kept.to_string_lossy())).unwrap();
    recorded();
    for at_a_start in [false, true] {
        db.set_video_wanted(vod, Some(720)).unwrap();
        assert_eq!(db.wanted_videos().unwrap(), [(vod, 720)], "a start wouldn't carry it on");
        claim_media(db, paths, vod, None).unwrap();
        fs::write(&whole, b"again").unwrap();
        fs::write(&kept, b"a talk").unwrap();
        if at_a_start {
            finish_media(db, paths).unwrap();
        } else {
            assert_eq!(place_video(db, paths, vod, &whole).unwrap(), kept);
            remove_parts(db, paths, vod, &kept).unwrap();
            recorded();
        }
        assert_eq!(names(&paths.vod_home(vod).media()), [format!("{vod}.mp4")]);
        assert_eq!(fs::read(&kept).unwrap(), b"a talk");
        assert_eq!(db.video_left(vod).unwrap(), None);
        fs::remove_file(&kept).unwrap();
    }
}

/// A missing video forgotten as it downloads again (Delete all videos) leaves
/// what that download made known as the VOD's, to delete (db.rs
/// `set_media_path`: "what a download of it under way makes stays known as
/// its").
#[test]
fn a_missing_video_forgotten_as_it_downloads_again_leaves_nothing_unknown() {
    let lib = Library::new();
    let (db, paths) = (&lib.db, &lib.paths);
    let vod = lib.add_site_vod("vimeo", "one", "A talk", 60.0).id;
    fs::create_dir_all(paths.vod_home(vod).media()).unwrap();
    db.set_media_path(vod, Some(&paths.source_video(vod, "mp4").to_string_lossy())).unwrap();
    claim_media(db, paths, vod, None).unwrap();
    fs::write(paths.source_video_part(vod, 720, "mp4"), b"again").unwrap();
    db.set_media_path(vod, None).unwrap();
    assert!(!remove_media(db, paths, vod).unwrap());
    assert_eq!(names(&paths.vod_home(vod).media()), Vec::<String>::new());
    assert_eq!(db.video_left(vod).unwrap(), None);
}

/// A VOD isn't given an id that a file in either folder its video may be in,
/// or among the work files, has for a name (db.rs `Db::id_for_vod`): its download
/// would take a file of the user's for its video, finished, and a stretch
/// kept of a VOD removed would replace it. It gets one of its own, and the
/// file stays as it is.
#[test]
fn a_vod_is_not_given_the_number_a_file_there_is_named_with() {
    let mut site = Site::new();
    let (media, work) = (site.lib.paths.shared().media(), site.lib.paths.work());
    fs::create_dir_all(&media).unwrap();
    fs::create_dir_all(&work).unwrap();
    // The first of a new library.
    let next = 1;
    let theirs = media.join(format!("{next}.mp4"));
    fs::write(&theirs, b"a wedding").unwrap();
    // These have no VOD's name, so they hold none back.
    fs::write(media.join(format!("My talk [{}].mp4", next + 4)), b"x").unwrap();
    fs::write(media.join(format!("0{}.mp4", next + 4)), b"x").unwrap();
    fs::write(media.join(format!(".{}.mp4.part", next + 1)), b"x").unwrap();
    fs::write(work.join(format!("{}.m4a.part", next + 2)), b"x").unwrap();
    // The VOD's own folder is there, from before a copy of the library was put back.
    let before = site.lib.paths.sources().join("rumble/v1/media").join(format!("{}.mp4", next + 3));
    fs::create_dir_all(before.parent().unwrap()).unwrap();
    fs::write(&before, b"as it was").unwrap();
    let vod = site.vod("rumble", "v1");
    let (found, _) = site.find(&vod, 0.0, None, Some(&Playable::default()));
    found.unwrap();
    assert_eq!(vod.id, next + 4);
    assert_eq!(fs::read(&theirs).unwrap(), b"a wedding", "the user's file was taken for the VOD's video");
    assert_eq!(fs::read(&before).unwrap(), b"as it was");
    let video = site.lib.paths.source_video(vod.id, "mp4");
    assert_eq!(site.lib.db.media_path(vod.id).unwrap(), Some(video.to_string_lossy().into_owned()));
    assert!(video.is_file());
    // Nor is a stretch of a VOD kept as it's removed.
    fs::write(media.join(format!("{}.mp4", vod.id + 1)), b"a wedding").unwrap();
    assert_eq!(site.lib.db.add_realized(vod.id, 10.0, 20.0).unwrap(), vod.id + 2);
}

/// What was downloaded for VODs not in the library goes from the work and
/// footage folders, and nothing else there: not a file named otherwise, a
/// folder, a VOD's own, or one a VOD was added from (pipeline.rs
/// `tidy_downloads`: "Only files named exactly as the app names them").
#[test]
fn tidies_only_downloads_of_vods_not_in_the_library() {
    let lib = Library::new();
    let (work, footage) = (lib.paths.work(), lib.paths.shared().footage());
    let own = lib.paths.sources().join("vimeo/two/footage");
    for dir in [&work, &footage, &own] {
        fs::create_dir_all(dir).unwrap();
    }
    let vod = lib.add_site_vod("vimeo", "one", "A talk", 60.0).id;
    let theirs = crate::testkit::library::add_file(&lib.db, &work, "70.mp4", &Media::video(60.0));
    assert_eq!((vod, theirs.id), (1, 2));
    let gone = [
        "71.info.json",
        "video-71.info.json",
        "71.m4a",
        "71.m4a.part",
        "71.temp.m4a",
        "71.mp4.part-Frag65.part",
        "71.mp4.part-Frag65",
        "71.mp4.ytdl",
        "71.s5.mkv",
        "71.s5.webm.part",
        "71.s5.temp.m4a",
    ];
    let stay = [
        "1.info.json",
        "1.m4a.part",
        "video-1.info.json",
        "71",
        "71.txt",
        "071.m4a",
        "-71.m4a",
        "71.notes.m4a",
        "71.final.mp4",
        "71.f1 race.mp4",
        "71.final2.mp4",
        "71.m4a.txt",
        "71.m4a.part.txt",
        "71.m4a.part.gone",
        "71.s5.notes.m4a",
        "71.s5.final.mkv",
        "71.s05.mkv",
        "71.mp4.part-Fragment",
        "71.mp4.part-Frag65.txt",
        "71.json",
        "video-71.mp4",
        "My talk [71].mp4",
        "probe-71.json",
    ];
    for name in gone.iter().chain(&stay) {
        fs::write(work.join(name), b"x").unwrap();
    }
    fs::create_dir_all(work.join("72.m4a")).unwrap();
    let sections = ["71-60000-120000.mkv", "71-60000-120000.part.mkv", "71-0-60000.part.gone"];
    let others = [
        "1-60000-120000.mkv",
        "2024-10-15.mkv",
        "24-12-2024.mkv",
        "3-0-2.mkv",
        "71-060000-120000.mkv",
        "71-60000-120000 copy.mkv",
        "71-60000-120000.final.mkv",
        "71-60000-120000.mkv.txt",
        "71-60000-120000.part.gone.txt",
    ];
    for name in sections.iter().chain(&others) {
        fs::write(footage.join(name), b"x").unwrap();
        fs::write(own.join(name), b"x").unwrap();
    }
    tidy_downloads(&lib.paths, &lib.paths.folders(), &lib.db.vods().unwrap());
    let left = |dir: &Path| {
        let mut names: Vec<String> =
            fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    };
    let mut kept: Vec<&str> = stay.iter().copied().chain(["70.mp4", "72.m4a"]).collect();
    kept.sort();
    assert_eq!(left(&work), kept);
    assert_eq!([left(&footage), left(&own)], [others, others]);
}

/// The start's tidying looks at a VOD's own file only where one about to go
/// has its name: "another may be on a drive that's slow or away" (pipeline.rs
/// `added_from`), and the window waits for it. Shown by VODs whose files,
/// elsewhere and named otherwise, are links to those about to go: looked at,
/// each would keep the one it leads to. (The app names no link in a row:
/// `local::probe` follows them.)
#[cfg(unix)]
#[test]
fn tidying_looks_at_no_vods_own_file_elsewhere() {
    let lib = Library::new();
    let elsewhere = crate::TempDir::new("elsewhere");
    let left = [
        lib.paths.shared().media().join("29.mp4.part"),
        lib.paths.work().join("71.m4a"),
        lib.paths.shared().footage().join("71-60000-120000.mkv"),
    ];
    for (n, file) in left.iter().enumerate() {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, b"x").unwrap();
        let theirs = elsewhere.join(format!("talk {n}.mp4"));
        std::os::unix::fs::symlink(file, &theirs).unwrap();
        let vod = lib.add_site_vod("vimeo", &n.to_string(), "A talk", 60.0);
        lib.db.set_source_path(vod.id, &theirs.to_string_lossy()).unwrap();
    }
    let vods = lib.db.vods().unwrap();
    let folders = lib.paths.folders();
    tidy_media(&folders, &vods, 33);
    tidy_downloads(&lib.paths, &folders, &vods);
    for file in &left {
        assert!(!file.exists(), "every VOD's file was looked at for {}", file.display());
    }
}

/// A VOD's download so far is the biggest of its part files, and only a
/// download begun and not finished is looked for (pipeline.rs
/// `partial_download`, `file_on_disk`, `mark_partial`; CHANGELOG.md, 0.7.1
/// Fixes: "Show in folder works during a download.").
#[test]
fn a_download_so_far_is_its_biggest_part_file() {
    let root = crate::TempDir::new("partial");
    let paths = Paths::new(root.to_path_buf());
    let work = paths.work();
    let db = Db::open_in(&paths).unwrap();
    let info = |id: &str| VodInfo {
        platform: "youtube".into(),
        platform_id: id.into(),
        url: format!("https://www.youtube.com/watch?v={id}"),
        title: "A talk".into(),
        channel: None,
        channel_login: None,
        channel_url: None,
        duration: Some(60.0),
        thumbnail: None,
        published: None,
        started_at: None,
    };
    let (vod, _) = db.add_vod(&info("one")).unwrap();
    let (other, _) = db.add_vod(&info("two")).unwrap();
    let media = paths.vod_home(vod.id).media();
    fs::create_dir_all(&media).unwrap();
    let stretch = db.request(vod.id, 0.0, None).unwrap();
    db.set_stretch_status(stretch.id, Status::Paused, 0.3, None).unwrap();
    let listed = |db: &Db, id: i64| {
        let mut vod = db.vod(id).unwrap().unwrap();
        mark_partial(&paths, &mut vod);
        vod
    };

    // Nothing begun: no file, nothing to show.
    assert_eq!(file_on_disk(&db, &paths, vod.id).unwrap(), None);
    assert!(!listed(&db, vod.id).partial);

    // The audio's parts in the work dir and a kept video's in media: the
    // biggest, as it is; another VOD's (its id a prefix of none) aren't.
    let id = vod.id;
    fs::create_dir_all(&work).unwrap();
    fs::write(work.join(format!("{id}.f140.m4a.part")), [0; 10]).unwrap();
    fs::write(media.join(format!("{id}.f137.mp4.part")), [0; 30]).unwrap();
    fs::write(work.join(format!("{id}.info.json")), [0; 99]).unwrap();
    fs::write(work.join(format!("{id}0.m4a.part")), [0; 99]).unwrap();
    fs::write(work.join(format!("{}.m4a.part", other.id)), [0; 99]).unwrap();
    let shown = media.join(format!("{id}.f137.mp4.part"));
    assert_eq!(file_on_disk(&db, &paths, id).unwrap(), Some(shown));
    assert!(listed(&db, id).partial);
    fs::write(work.join(format!("{id}.f251.webm.part")), [0; 50]).unwrap();
    assert_eq!(file_on_disk(&db, &paths, id).unwrap(), Some(work.join(format!("{id}.f251.webm.part"))));

    // Not asked for (the other VOD), its parts aren't looked for in the list.
    assert!(!listed(&db, other.id).partial);

    // Kept, it's the kept file, and the list doesn't call it partial.
    let kept = media.join(format!("{id}.mp4"));
    fs::write(&kept, b"x").unwrap();
    db.set_media_path(id, Some(&kept.to_string_lossy())).unwrap();
    assert_eq!(file_on_disk(&db, &paths, id).unwrap(), Some(kept));
    assert!(!listed(&db, id).partial);
}

/// A list's downloads so far are those each of its VODs has by itself, the
/// folders read once for all of them (pipeline.rs `mark_partials`).
#[test]
fn a_lists_downloads_so_far_are_each_of_its_vods_own() {
    let root = crate::TempDir::new("partials");
    let paths = Paths::new(root.to_path_buf());
    let work = paths.work();
    fs::create_dir_all(&work).unwrap();
    let db = Db::open_in(&paths).unwrap();
    let info = crate::edits::tests::info;
    let vods: Vec<i64> = (0..12).map(|i| db.add_vod(&info(&format!("v{i}"))).unwrap().0.id).collect();
    for &id in &vods[..10] {
        let stretch = db.request(id, 0.0, None).unwrap();
        db.set_stretch_status(stretch.id, Status::Paused, 0.3, None).unwrap();
    }
    let [video, audio, whole, folder, padded, kept, .., unasked, _] = vods[..] else { unreachable!() };
    let media = |id: i64| {
        let media = paths.vod_home(id).media();
        fs::create_dir_all(&media).unwrap();
        media
    };
    let parts = [
        (video, format!("{video}.720p.f137.mp4.part")),
        (whole, format!("{whole}.mp4")),
        (padded, format!("0{padded}.mp4.part")),
    ];
    for (id, name) in parts {
        fs::write(media(id).join(name), b"x").unwrap();
    }
    for name in [format!("{audio}.m4a.part"), format!("{unasked}.m4a.part"), format!("{kept}.m4a.part")] {
        fs::write(work.join(name), b"x").unwrap();
    }
    fs::write(work.join(format!("video-{whole}.info.json.part")), b"x").unwrap();
    fs::create_dir(work.join(format!("{folder}.part"))).unwrap();
    let file = media(kept).join(format!("{kept}.mp4"));
    fs::write(&file, b"x").unwrap();
    db.set_media_path(kept, Some(&file.to_string_lossy())).unwrap();

    let mut list = db.vods().unwrap();
    mark_partials(&paths, &mut list);
    let partial = |list: &[Vod]| list.iter().filter(|v| v.partial).map(|v| v.id).collect::<Vec<_>>();
    assert_eq!(partial(&list), [audio, video]);
    let mut one_by_one = db.vods().unwrap();
    one_by_one.iter_mut().for_each(|vod| mark_partial(&paths, vod));
    assert_eq!(partial(&one_by_one), partial(&list));
}

/// A work or media file's name says whose it is (pipeline.rs `owner`: "`<id>.…`
/// … or `<title> [<id>]` followed by its extension or a download's part
/// suffixes").
#[test]
fn files_say_whose_they_are() {
    assert_eq!(owner("12.info.json"), Some(12));
    assert_eq!(owner("12.m4a.part"), Some(12));
    assert_eq!(owner("Version 1.2 [7].mp4"), Some(7), "not the 1 of 1.2");
    assert_eq!(owner("Day 3 [7].f399.mp4.part"), Some(7));
    assert_eq!(owner("Talk (3) [7]"), Some(7));
    assert_eq!(owner("Talk [000007].mp4"), Some(7), "padded");
    assert_eq!(owner("2024.10.15 Stream [000007].mp4"), Some(7), "not 2024");
    assert_eq!(owner("12. Intro [000007].f399.mp4.part"), Some(7), "not 12");
    assert_eq!(owner("clip-12-1000-5000.mp4"), None);
    assert_eq!(owner("video-12.info.json"), None);
    assert_eq!(owner("notes.txt"), None);
    assert_eq!(owner("A [b] [x].mp4"), None);
}

/// A file on this computer is transcribed where it is, and every path that
/// cleans up after a VOD leaves it alone (pipeline.rs `audio_for`: "a file
/// on this computer, or the VOD's kept video, read in place").
#[test]
fn local_files_survive_every_cleanup() {
    let root = crate::TempDir::new("local");
    let paths = crate::Paths::new(root.join("data"));
    paths.ensure().unwrap();
    let mine = root.join("mine");
    fs::create_dir_all(&mine).unwrap();
    let source = mine.join("1.mp4");
    fs::write(&source, b"the user's video").unwrap();

    let mut db = Db::open_in(&paths).unwrap();
    let info = VodInfo {
        platform: crate::local::PLATFORM.into(),
        platform_id: source.to_string_lossy().into_owned(),
        url: source.to_string_lossy().into_owned(),
        title: "1".into(),
        channel: None,
        channel_login: None,
        channel_url: None,
        duration: Some(1.0),
        thumbnail: None,
        published: None,
        started_at: None,
    };
    let vod = db.add_vod(&info).unwrap().0;
    db.set_source_path(vod.id, &source.to_string_lossy()).unwrap();
    let vod = db.vod(vod.id).unwrap().unwrap();
    let stretch = db.request(vod.id, 0.0, None).unwrap();

    let yt_dlp = YtDlp { path: "/nonexistent/yt-dlp".into(), js_runtime: None, cache: None };
    let tools = Tools { yt_dlp: Some(&yt_dlp), ffmpeg: Path::new("/nonexistent/ffmpeg"), ffmpeg_coming: &|_| {} };
    let no = AtomicBool::new(false);
    let found = audio_for(&mut db, &vod, &stretch, &tools, &paths, None, &no, |_, _| {}).unwrap();
    assert_eq!(found, Source::Whole { path: source.clone(), downloaded: false }, "transcribed in place");
    db.set_audio_path(vod.id, Some(&source.to_string_lossy())).unwrap();

    remove_work_files(&paths.work(), vod.id);
    paths.clear_cache().unwrap();
    db.forget_downloads().unwrap();
    db.delete_vod(vod.id).unwrap();
    assert_eq!(fs::read(&source).unwrap(), b"the user's video");

    fs::remove_file(&source).unwrap();
    assert!(audio_for(&mut db, &vod, &stretch, &tools, &paths, None, &no, |_, _| {}).is_err());
}

/// A VOD whose video is kept is transcribed from that file, with nothing
/// downloaded (the tools here don't exist), until the file is gone
/// (pipeline.rs `audio_for`: "A VOD whose video is kept … transcribed from
/// that video, once it's here").
#[test]
fn a_kept_video_is_used_rather_than_downloaded_again() {
    let root = crate::TempDir::new("kept");
    let paths = crate::Paths::new(root.join("data"));
    paths.ensure().unwrap();
    let mut db = Db::open_in(&paths).unwrap();
    let info = VodInfo {
        platform: "rumble".into(),
        platform_id: "v1".into(),
        url: "https://rumble.com/v1-x.html".into(),
        title: "x".into(),
        channel: None,
        channel_login: None,
        channel_url: None,
        duration: Some(1.0),
        thumbnail: None,
        published: None,
        started_at: None,
    };
    let vod = db.add_vod(&info).unwrap().0;
    let stretch = db.request(vod.id, 0.0, None).unwrap();
    let kept = paths.source_video(vod.id, "mp4");
    fs::create_dir_all(kept.parent().unwrap()).unwrap();
    fs::write(&kept, b"video").unwrap();
    db.set_media_path(vod.id, Some(&kept.to_string_lossy())).unwrap();
    let yt_dlp = YtDlp { path: "/nonexistent/yt-dlp".into(), js_runtime: None, cache: None };
    let tools = Tools { yt_dlp: Some(&yt_dlp), ffmpeg: Path::new("/nonexistent/ffmpeg"), ffmpeg_coming: &|_| {} };
    let no = AtomicBool::new(false);
    let found = audio_for(&mut db, &vod, &stretch, &tools, &paths, None, &no, |_, _| {}).unwrap();
    assert_eq!(found, Source::Whole { path: kept.clone(), downloaded: false });
    fs::remove_file(&kept).unwrap();
    assert!(audio_for(&mut db, &vod, &stretch, &tools, &paths, None, &no, |_, _| {}).is_err(), "downloads again");
}

/// A "yt-dlp" that fails every section asked of it, as a site ffmpeg can't
/// seek in does, and downloads anything else whole (a file saying so).
/// The kit's fake has no site that serves a VOD but not its sections.
fn failing_sections(dir: &Path) -> YtDlp {
    let path = dir.join("yt-dlp-no-sections");
    let script = "#!/bin/sh\nprev=\nfor a in \"$@\"; do\n  case \"$a\" in --download-sections) echo 'ERROR: no' >&2; exit 1;; esac\n  \
                  [ \"$prev\" = -o ] && out=$a\n  prev=$a\ndone\nfile=$(echo \"$out\" | sed 's/%(ext)s/m4a/')\n\
                  echo audio > \"$file\"\necho \"[vodscribe-file]$file\"\n";
    fs::write(&path, script).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    YtDlp { path, js_runtime: None, cache: None }
}

/// A library with a VOD of `platform` 600 s long, its details looked up a moment
/// ago (so not looked up again), and a stretch of it asked for.
fn asked_for_a_stretch(platform: &str) -> (Library, Vod, Stretch) {
    let lib = Library::new();
    let vod = lib.add_site_vod(platform, "v1", "A talk", 600.0);
    fs::write(lib.paths.source_info(vod.id), b"{}").unwrap();
    let stretch = lib.db.request(vod.id, 100.0, Some(130.0)).unwrap();
    (lib, vod, stretch)
}

/// A stretch whose section fails downloads the VOD's whole audio instead
/// (pipeline.rs `audio_for`: "the VOD's whole audio, downloaded as for a
/// request for all of it, when the section fails for any reason but a
/// stop").
#[test]
fn a_stretch_whose_section_fails_downloads_the_whole_audio_instead() {
    let (mut lib, vod, stretch) = asked_for_a_stretch("twitch");
    let dir = TempDir::new("no-sections");
    let yt_dlp = failing_sections(&dir);
    let ffmpeg = Ffmpeg::at(dir.join("ffmpeg"));
    let tools = Tools { yt_dlp: Some(&yt_dlp), ffmpeg: ffmpeg.path(), ffmpeg_coming: &|_| {} };
    let no = AtomicBool::new(false);
    let found = audio_for(&mut lib.db, &vod, &stretch, &tools, &lib.paths, None, &no, |_, _| {}).unwrap();
    assert_eq!(found, Source::Whole { path: lib.paths.source_audio(vod.id, "m4a"), downloaded: true });
}

/// A stretch of a site without its own player whose section fails gets
/// the whole audio, never the video, even offered one to keep (pipeline.rs
/// `audio_for`: "the VOD's whole audio, downloaded as for a request for
/// all of it"; worker.rs `cancel`: "A stretch's own section never
/// downloads the video").
#[test]
fn a_stretch_whose_section_fails_never_downloads_the_video() {
    let (mut lib, vod, stretch) = asked_for_a_stretch("rumble");
    let dir = TempDir::new("no-sections-video");
    let yt_dlp = failing_sections(&dir);
    let ffmpeg = Ffmpeg::at(dir.join("ffmpeg"));
    let tools = Tools { yt_dlp: Some(&yt_dlp), ffmpeg: ffmpeg.path(), ffmpeg_coming: &|_| {} };
    let no = AtomicBool::new(false);
    let playable = Playable::default();
    let video = Some((&playable, 1080));
    let found = audio_for(&mut lib.db, &vod, &stretch, &tools, &lib.paths, video, &no, |_, _| {}).unwrap();
    assert_eq!(found, Source::Whole { path: lib.paths.source_audio(vod.id, "m4a"), downloaded: true });
    assert_eq!(lib.db.media_path(vod.id).unwrap(), None);
}

/// Nor does one to the VOD's end that a line widens to all of the VOD: it
/// began without its turn at the video's file, which Play's download may be
/// writing (pipeline.rs `audio_for`: "one that's widened to all of it here
/// downloads its sound alone").
#[test]
fn a_stretch_widened_to_all_of_its_vod_never_downloads_the_video() {
    let mut site = Site::new();
    let vod = site.vod("rumble", "v1");
    site.lib.db.insert_segments(vod.id, &[line("Said from the start.", 0.0, 5.0)]).unwrap();
    let playable = Playable::default();
    let (found, _) = site.find(&vod, 3.0, None, Some(&playable));
    let sound = site.lib.paths.source_audio(vod.id, "m4a");
    assert_eq!(found.unwrap(), Source::Whole { path: sound, downloaded: true });
    assert_eq!(site.lib.db.media_path(vod.id).unwrap(), None);
    assert_eq!(
        names(&site.lib.paths.vod_home(vod.id).media()),
        Vec::<String>::new(),
        "written where Play's download writes"
    );
}

/// A stretch of the Twitch test VOD (67 s long) downloads as a section
/// of its own, sound alone, its 0 at the stretch's start. `VODSCRIBE_BIN`
/// is a folder with yt-dlp (and ffmpeg, or one on PATH).
#[test]
#[ignore = "network"]
fn a_twitch_stretch_downloads_as_a_section_live() {
    let _for_real = crate::testkit::net::for_real();
    let bin = std::env::var("VODSCRIBE_BIN").expect("VODSCRIBE_BIN: the folder with yt-dlp");
    let yt_dlp = tools::find_yt_dlp(Path::new(&bin)).expect("yt-dlp");
    let ffmpeg = tools::find_ffmpeg(Path::new(&bin)).expect("ffmpeg");
    let root = crate::TempDir::new("section-live");
    let paths = crate::Paths::new(root.join("data"));
    paths.ensure().unwrap();
    let work = paths.work();
    fs::create_dir_all(&work).unwrap();
    let mut db = Db::open_in(&paths).unwrap();
    let no = AtomicBool::new(false);
    let probe = root.join("probe.json");
    let info = fetch::probe(&yt_dlp, "https://www.twitch.tv/videos/2901646294", &probe, &no).unwrap();
    let vod = db.add_vod(&info).unwrap().0;
    fs::rename(&probe, paths.source_info(vod.id)).unwrap();
    let stretch = db.request(vod.id, 30.0, Some(50.0)).unwrap();
    let tools = Tools { yt_dlp: Some(&yt_dlp), ffmpeg: &ffmpeg, ffmpeg_coming: &|_| {} };
    let started = Instant::now();
    let found = audio_for(&mut db, &vod, &stretch, &tools, &paths, None, &no, |_, _| {}).unwrap();
    let Source::Section { path, start, .. } = found else { panic!("not a section: {found:?}") };
    eprintln!("{} in {:?}", path.display(), started.elapsed());
    assert_eq!(start, 30.0);
    let streams = crate::local::codecs(&ffmpeg, &path).unwrap();
    assert!(streams.audio.is_some() && streams.video.is_none(), "{streams:?}");
    let mut samples = 0;
    crate::audio::decode(&ffmpeg, &path, 0.0, None, &no, |s| {
        samples += s.len();
        Ok(())
    })
    .unwrap();
    let secs = samples as f64 / crate::audio::SAMPLE_RATE as f64;
    eprintln!("{secs:.2} s of audio");
    assert!((secs - 20.0).abs() < 1.5, "{secs} s");
}

/// The worker is told that a file is the person's own, where it is, and of a
/// site's nothing (pipeline.rs `run_worker`: "allows less for what a site
/// sent"): it has no library to tell by.
#[test]
fn the_worker_is_told_which_files_are_a_persons_own() {
    let mut lib = Library::new();
    let site = lib.add_site_vod("youtube", "x", "A talk", 60.0);
    let own = lib.add_site_vod("local", "/music/memo.wav", "Memo", 60.0);
    lib.db.set_source_path(own.id, "/music/memo.wav").unwrap();
    let own = lib.db.vod(own.id).unwrap().unwrap();
    let dir = crate::TempDir::new("worker-own-file");
    let spec = fake_worker(&dir, &[batch(60.0, &[])], 0);
    let downloaded = lib.paths.source_audio(site.id, "wav");
    for (vod, path, told) in [
        (&own, PathBuf::from("/music/memo.wav"), true),
        (&own, lib.paths.source_received(own.id, "wav"), true),
        (&own, downloaded.clone(), false),
        (&site, downloaded, false),
        (&site, PathBuf::from("/elsewhere/2.wav"), false),
    ] {
        let ask = lib.db.request(vod.id, 0.0, None).unwrap();
        let audio = Audio { path: path.clone(), offset: 0.0 };
        let no = AtomicBool::new(false);
        run_worker(&mut lib.db, vod, ask.id, &spec, Path::new("ffmpeg"), &audio, &no, &mut |_, _| {}).unwrap();
        let args = fs::read_to_string(dir.join("args")).unwrap();
        assert_eq!(args.contains(" --own-file "), told, "{}: {args}", path.display());
    }
}

#[test]
fn a_stop_kills_a_quiet_worker_promptly() {
    // A "worker" that prints nothing for 30 s.
    let dir = crate::TempDir::new("stop");
    let program = dir.join("worker.sh");
    fs::write(&program, "#!/bin/sh\nsleep 30\n").unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();

    let mut db = Db::open(Path::new(":memory:")).unwrap();
    let info = VodInfo {
        platform: "youtube".into(),
        platform_id: "x".into(),
        url: "u".into(),
        title: "t".into(),
        channel: None,
        channel_login: None,
        channel_url: None,
        duration: Some(60.0),
        thumbnail: None,
        published: None,
        started_at: None,
    };
    let (vod, _) = db.add_vod(&info).unwrap();
    let stretch = db.request(vod.id, 0.0, None).unwrap();
    let spec = WorkerSpec {
        program,
        model_id: "m",
        model_dir: dir.to_path_buf(),
        provider: "cpu",
        batch: 1,
        lib_dirs: Vec::new(),
    };

    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        flag.store(true, Ordering::Relaxed);
    });
    let started = Instant::now();
    let result = run_worker(
        &mut db,
        &vod,
        stretch.id,
        &spec,
        Path::new("ffmpeg"),
        &Audio { path: "audio".into(), offset: 0.0 },
        &cancel,
        &mut |_, _| {},
    );
    assert!(result.is_err());
    assert!(started.elapsed() < std::time::Duration::from_secs(2), "took {:?}", started.elapsed());
}

/// A "worker" that writes its arguments to `args` beside it, prints
/// `lines` (whatever it's asked), then waits `then` seconds.
fn fake_worker(dir: &Path, lines: &[String], then: u32) -> WorkerSpec {
    let program = dir.join(format!("worker-{}.sh", lines.len()));
    let mut script = format!("#!/bin/sh\necho \"$@\" > '{}'\n", dir.join("args").display());
    for line in lines {
        script += &format!("echo '{line}'\n");
    }
    script += &format!("sleep {then}\n");
    fs::write(&program, script).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    WorkerSpec {
        program,
        model_id: crate::model::CPU_MODEL.id,
        model_dir: dir.to_path_buf(),
        provider: "cpu",
        batch: 1,
        lib_dirs: Vec::new(),
    }
}

/// A worker's batch: the audio transcribed up to `end`, and `words` as (text, start).
fn batch(end: f64, words: &[(&str, f64)]) -> String {
    let words: Vec<Word> =
        words.iter().map(|&(text, start)| Word { text: text.into(), start, end: start + 0.3 }).collect();
    serde_json::json!({ "end": end, "words": words }).to_string()
}

fn texts(db: &Db, vod: i64) -> Vec<String> {
    db.segments(vod).unwrap().into_iter().map(|s| s.text).collect()
}

fn line(text: &str, start: f64, end: f64) -> crate::transcript::Segment {
    crate::transcript::Segment { start, end, text: text.into(), words: Vec::new() }
}

/// A stretch widens to the lines its edges cut through, and its lines
/// replace the old ones as they come: stopped part-way, the old lines
/// beyond where it got stay; ended, it's done as far as it got.
#[test]
fn a_stretch_snaps_to_lines_and_replaces_them_as_it_goes() {
    let dir = crate::TempDir::new("replace");
    let mut db = Db::open(Path::new(":memory:")).unwrap();
    let info = VodInfo {
        platform: "youtube".into(),
        platform_id: "x".into(),
        url: "u".into(),
        title: "t".into(),
        channel: None,
        channel_login: None,
        channel_url: None,
        duration: Some(60.0),
        thumbnail: None,
        published: None,
        started_at: None,
    };
    let (vod, _) = db.add_vod(&info).unwrap();
    let old = [line("old a", 0.0, 5.0), line("old b", 8.0, 12.0), line("old c", 20.0, 25.0), line("old d", 40.0, 45.0)];
    db.insert_segments(vod.id, &old).unwrap();
    let whole = db.request(vod.id, 0.0, None).unwrap().id;
    db.set_stretch_model(whole, Some(crate::model::CPU_MODEL.id)).unwrap();
    db.finish_stretch(whole).unwrap();

    // 10-22 cuts through "old b" and "old c": it's 8-25.
    let ask = db.request(vod.id, 10.0, Some(22.0)).unwrap().id;
    let snapped = db.snap_stretch(ask).unwrap();
    assert_eq!((snapped.start, snapped.end), (8.0, Some(25.0)));
    db.set_stretch_model(ask, Some(crate::model::CPU_MODEL.id)).unwrap();
    // One batch to 16 s, a line and two words held back; then it's stopped.
    let first = batch(16.0, &[("New", 9.0), ("first", 9.3), ("line.", 9.6), ("And", 14.0), ("more", 14.5)]);
    let spec = fake_worker(&dir, &[first], 30);
    // Stopped once that batch is in, not after a fixed wait: a script just
    // written may take most of a second to start on macOS.
    let cancel = AtomicBool::new(false);
    let audio = Audio { path: "audio".into(), offset: 0.0 };
    let stopped = run_worker(&mut db, &vod, ask, &spec, Path::new("ffmpeg"), &audio, &cancel, &mut |_, done| {
        if done > 0.0 {
            cancel.store(true, Ordering::Relaxed);
        }
    });
    assert!(stopped.is_err());
    let args = fs::read_to_string(dir.join("args")).unwrap();
    assert!(args.contains("--exit-on-stdin-close"), "{args}");
    assert_eq!(args.trim().split(' ').skip(9).collect::<Vec<_>>(), ["--start", "8.000", "--end", "25.000", "audio"]);
    // "old b" went with the first batch; "old c", beyond it, stays; the
    // words held back are written at the stop.
    assert_eq!(texts(&db, vod.id), ["old a", "New first line.", "And more", "old c", "old d"]);
    assert_eq!(db.stretch(ask).unwrap().unwrap().reached, Some(16.0));
    // Ended there: done to 16 s, one with the rest by the same model.
    db.end_request(ask).unwrap();
    let done: Vec<_> = db.stretches(vod.id).unwrap().into_iter().map(|s| (s.start, s.end, s.status)).collect();
    assert_eq!(done, [(0.0, None, Status::Done)]);

    // Again, to the end of it: what it wrote before is replaced too.
    let again = db.request(vod.id, 8.0, Some(25.0)).unwrap().id;
    db.snap_stretch(again).unwrap();
    let spec = fake_worker(&dir, &[batch(25.0, &[("Said", 10.0), ("over", 10.5), ("again.", 11.0)])], 0);
    let no = AtomicBool::new(false);
    let replaced = run_worker(&mut db, &vod, again, &spec, Path::new("ffmpeg"), &audio, &no, &mut |_, _| {}).unwrap();
    assert_eq!(replaced, 3);
    assert_eq!(texts(&db, vod.id), ["old a", "Said over again.", "old d"]);
}

/// A file whose sound ends before what's asked for does (a damaged one, or a
/// video kept only in part) takes no old line after it: nothing was heard to
/// put in its place (pipeline.rs `run_worker`: "the old lines there stay").
#[test]
fn old_lines_past_where_the_sound_ends_stay() {
    let dir = crate::TempDir::new("sound-ends");
    let mut lib = Library::new();
    let vod = lib.add_site_vod("youtube", "x", "A talk", 600.0);
    lib.db.insert_segments(vod.id, &[line("old a", 10.0, 15.0), line("old b", 400.0, 405.0)]).unwrap();
    let audio = Audio { path: "audio".into(), offset: 0.0 };
    let no = AtomicBool::new(false);
    for end in [None, Some(600.0)] {
        let ask = lib.db.request(vod.id, 0.0, end).unwrap().id;
        let spec = fake_worker(&dir, &[batch(300.0, &[("New", 10.0), ("a.", 10.5)])], 0);
        run_worker(&mut lib.db, &vod, ask, &spec, Path::new("ffmpeg"), &audio, &no, &mut |_, _| {}).unwrap();
        assert_eq!(texts(&lib.db, vod.id), ["New a.", "old b"], "to {end:?}");
    }
}

/// A write the library refuses while the graphics card transcribes (another
/// held it for longer than a write waits) isn't the card's problem: the card
/// goes on from where it had got, with no word of a problem with it
/// (`is_librarys`).
#[test]
fn a_write_the_library_refuses_is_not_the_graphics_cards_problem() {
    let dir = crate::TempDir::new("refused-write");
    let ffmpeg = dir.join("ffmpeg.sh");
    fs::write(&ffmpeg, "#!/bin/sh\necho '  Stream #0:0: Audio: aac (LC)' >&2\n").unwrap();
    fs::set_permissions(&ffmpeg, fs::Permissions::from_mode(0o755)).unwrap();
    let mut db = Db::open(Path::new(":memory:")).unwrap();
    let info = VodInfo {
        platform: "youtube".into(),
        platform_id: "x".into(),
        url: "u".into(),
        title: "t".into(),
        channel: None,
        channel_login: None,
        channel_url: None,
        duration: Some(60.0),
        thumbnail: None,
        published: None,
        started_at: None,
    };
    let (vod, _) = db.add_vod(&info).unwrap();
    let ask = db.request(vod.id, 0.0, None).unwrap();
    // The first of its lines isn't kept, those after are.
    let (written, seen) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let writes = written.clone();
    db.conn
        .update_hook(Some(move |_: rusqlite::hooks::Action, _: &str, table: &str, _: i64| {
            writes.fetch_or(table == "segments", Ordering::Relaxed);
        }))
        .unwrap();
    db.conn.commit_hook(Some(move || written.load(Ordering::Relaxed) && !seen.swap(true, Ordering::Relaxed))).unwrap();
    let card = fake_worker(&dir, &[batch(60.0, &[("The", 2.0), ("card.", 2.5)])], 0);
    let processor = fake_worker(&dir, &[batch(60.0, &[("The", 2.0), ("processor.", 2.5)]), batch(60.0, &[])], 0);
    let transcription = Transcription { worker: card, fallback: Some(processor) };
    let audio = Audio { path: "audio".into(), offset: 0.0 };
    let (no, mut told) = (AtomicBool::new(false), Vec::new());
    let mut notice = |said: String| told.push(said);
    transcribe(&mut db, &vod, &ask, &ffmpeg, &audio, &transcription, &no, &mut |_, _| {}, &mut notice).unwrap();
    assert_eq!(texts(&db, vod.id), ["The card."]);
    assert_eq!(told, Vec::<String>::new());
}

/// A disk that fills up while it transcribes isn't tried again at once, the
/// model loaded a second time to end the same way: it's the queue's to begin
/// again later (`transcribe`).
#[test]
fn a_disk_that_fills_midway_ends_the_run_without_another() {
    let dir = crate::TempDir::new("filled-midway");
    let ffmpeg = dir.join("ffmpeg.sh");
    fs::write(&ffmpeg, "#!/bin/sh\necho '  Stream #0:0: Audio: aac (LC)' >&2\n").unwrap();
    fs::set_permissions(&ffmpeg, fs::Permissions::from_mode(0o755)).unwrap();
    let mut lib = Library::new();
    let vod = lib.add_site_vod("youtube", "x", "A talk", 60.0);
    let ask = lib.db.request(vod.id, 0.0, None).unwrap();
    // No room for a line of 200 KB; a status still fits where the last was.
    let pages: i64 = lib.db.conn.query_row("PRAGMA page_count", [], |r| r.get(0)).unwrap();
    lib.db.conn.execute_batch(&format!("PRAGMA max_page_count = {pages}")).unwrap();
    let long = "long".repeat(50_000) + ".";
    let worker = fake_worker(&dir, &[batch(60.0, &[(&long, 2.0)])], 0);
    // It notes each time it's started.
    let started = dir.join("started");
    let script = fs::read_to_string(&worker.program).unwrap();
    fs::write(&worker.program, script + &format!("echo again >> '{}'\n", started.display())).unwrap();
    let transcription = Transcription { worker, fallback: None };
    let audio = Audio { path: "audio".into(), offset: 0.0 };
    let no = AtomicBool::new(false);
    let (mut report, mut notice) = (|_, _| {}, |_| {});
    let e = transcribe(&mut lib.db, &vod, &ask, &ffmpeg, &audio, &transcription, &no, &mut report, &mut notice);
    let e = e.unwrap_err();
    assert_eq!(crate::db::unsaved(&e), Some(crate::db::Unsaved::Full), "{e:#}");
    assert_eq!(fs::read_to_string(&started).unwrap().lines().count(), 1, "started again");
}

/// Words held back for the next line, then a batch with none (silence):
/// the old lines there went with it, so a run that fails then (the GPU
/// running out, say, before the processor takes over) carries on from
/// the held words, not past them, or they'd never be written.
#[test]
fn a_failed_run_resumes_from_the_words_it_held_back() {
    let dir = crate::TempDir::new("held-back");
    let mut db = Db::open(Path::new(":memory:")).unwrap();
    let info = VodInfo {
        platform: "youtube".into(),
        platform_id: "x".into(),
        url: "u".into(),
        title: "t".into(),
        channel: None,
        channel_login: None,
        channel_url: None,
        duration: Some(60.0),
        thumbnail: None,
        published: None,
        started_at: None,
    };
    let (vod, _) = db.add_vod(&info).unwrap();
    db.insert_segments(vod.id, &[line("old a", 0.0, 5.0), line("old b", 15.0, 17.0)]).unwrap();
    let ask = db.request(vod.id, 0.0, None).unwrap().id;
    db.set_stretch_model(ask, Some(crate::model::CPU_MODEL.id)).unwrap();
    let program = dir.join("failing-worker.sh");
    let script = format!(
        "#!/bin/sh\necho '{}'\necho '{}'\necho 'out of memory' >&2\nexit 1\n",
        batch(20.0, &[("A", 2.0), ("line.", 2.5), ("Held", 15.0), ("back", 15.5)]),
        batch(30.0, &[])
    );
    fs::write(&program, script).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    let spec = WorkerSpec { program, ..fake_worker(&dir, &[], 0) };
    let audio = Audio { path: "audio".into(), offset: 0.0 };
    let no = AtomicBool::new(false);
    assert!(run_worker(&mut db, &vod, ask, &spec, Path::new("ffmpeg"), &audio, &no, &mut |_, _| {}).is_err());
    assert_eq!(texts(&db, vod.id), ["A line."], "\"old b\" went with the first batch");
    assert_eq!(db.stretch(ask).unwrap().unwrap().reached, Some(15.0), "from the words held back");
}

/// A worker that ends without a word of why is said to in the VOD's row
/// (`vods.error`) as what the user asked for ending, not as a program's
/// exit ("worker exited with signal: 9 (SIGKILL)").
#[test]
fn a_worker_that_dies_silently_is_said_as_transcribing_stopping() {
    let dir = crate::TempDir::new("silent-worker");
    let mut db = Db::open(Path::new(":memory:")).unwrap();
    let (vod, _) = db.add_vod(&crate::edits::tests::info("abc")).unwrap();
    let ask = db.request(vod.id, 0.0, None).unwrap().id;
    let program = dir.join("silent-worker.sh");
    fs::write(&program, "#!/bin/sh\nexit 3\n").unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    let spec = WorkerSpec { program, ..fake_worker(&dir, &[], 0) };
    let audio = Audio { path: "audio".into(), offset: 0.0 };
    let no = AtomicBool::new(false);
    let e = run_worker(&mut db, &vod, ask, &spec, Path::new("ffmpeg"), &audio, &no, &mut |_, _| {}).unwrap_err();
    assert_eq!(format!("{e:#}"), "Transcribing stopped unexpectedly (exit status: 3). Try again.");
}

/// A section's words are in its own time, from 0: they're moved to the
/// VOD's, and the worker is asked for the stretch in the section's.
#[test]
fn a_sections_lines_are_in_the_vods_time() {
    let dir = crate::TempDir::new("section-offset");
    let mut db = Db::open(Path::new(":memory:")).unwrap();
    let info = VodInfo {
        platform: "twitch".into(),
        platform_id: "x".into(),
        url: "u".into(),
        title: "t".into(),
        channel: None,
        channel_login: None,
        channel_url: None,
        duration: Some(600.0),
        thumbnail: None,
        published: None,
        started_at: None,
    };
    let (vod, _) = db.add_vod(&info).unwrap();
    let ask = db.request(vod.id, 100.0, Some(130.0)).unwrap().id;
    let spec = fake_worker(&dir, &[batch(30.0, &[("Hello", 1.0), ("there", 2.0), ("friend.", 3.0)])], 0);
    let audio = Audio { path: "section.mka".into(), offset: 100.0 };
    let mut seen = Vec::new();
    let no = AtomicBool::new(false);
    run_worker(&mut db, &vod, ask, &spec, Path::new("ffmpeg"), &audio, &no, &mut |_, p| seen.push(p)).unwrap();
    let args = fs::read_to_string(dir.join("args")).unwrap();
    assert!(args.contains("--start 0.000 --end 30.000 section.mka"), "{args}");
    let segments = db.segments(vod.id).unwrap();
    assert_eq!((segments[0].start, segments[0].words[2].start), (101.0, 103.0));
    assert_eq!(seen, [0.0, 1.0], "progress within the stretch");
}
