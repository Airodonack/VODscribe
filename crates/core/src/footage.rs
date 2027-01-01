//! Footage: where the picture and sound of a stretch of a VOD come from, for
//! a VOD from a site and edits as they play (the app's own player), edits as
//! they're rendered (`edits::render_pieces`), and clips cut from sites.
//! First the VOD's own file, where it plays from one here (a file on this
//! computer, or its video downloaded); then a section downloaded for clips
//! and edits into its footage folder (`section`), a little longer than asked,
//! so a piece grown a little needs no new download; then the file of any clip
//! on its clip bar whose first piece covers the stretch: last, as it's encoded
//! already, maybe at a lower quality than what's made of it now. Sections are
//! named for the VOD and the stretch they hold. Those edits use of a downloaded
//! video that's deleted are kept as sections too, copied from it (`keep`).
//! One still downloading (`Growing`) plays as far as it's in.

use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail};

use crate::db::{CLIP_COLUMNS, CLIP_JOIN, Clip, Db, Vod, clip_from_row};
use crate::edits::spans;
use crate::looks::{self, Seen};
use crate::{local, tools};

/// How much more of the VOD a section holds than asked, either side.
pub const MARGIN: f64 = 30.0;

/// How far into a section its picture can take to start: a section is copied,
/// not encoded again, so it has none until its first keyframe. (One from the
/// VOD's start has one there.)
pub const KEYFRAME_GAP: f64 = 10.0;

/// Leeway in matching a stretch to footage's ends: a millisecond.
pub const EPSILON: f64 = 0.001;

/// How far behind the end of what's whole of a section downloading its
/// footage is used: its last frames may need ones after them to show.
const BEHIND: f64 = 1.0;

/// A file holding a stretch of a VOD: `offset` is the VOD's time at the file's 0.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub path: PathBuf,
    pub offset: f64,
    /// A section's name (`section_stem`). It holds the same while it
    /// downloads and after, so what's made of it is known by that, not by the file.
    pub section: Option<String>,
}

/// A section of VOD `vod_id` (`from`..`to`) downloading into `path`, whole
/// up to `whole` (the VOD's time), as `mkv::written` reads it.
#[derive(Debug, Clone)]
pub struct Growing {
    pub vod_id: i64,
    pub from: f64,
    pub to: f64,
    pub path: PathBuf,
    pub whole: f64,
}

impl Growing {
    /// How far its footage can be used: a little behind what's whole.
    pub fn usable(&self) -> f64 {
        (self.whole - BEHIND).min(self.to)
    }

    /// The footage of `start`..`end` of VOD `vod_id` in it, if that's in already.
    pub fn find(&self, vod_id: i64, start: f64, end: f64) -> Option<Source> {
        self.reach(vod_id, start, end).filter(|(_, until)| *until >= end - EPSILON).map(|(source, _)| source)
    }

    /// The footage of VOD `vod_id` from `start` in it, and how far towards
    /// `end` it's in already (the VOD's time), if some is.
    pub fn reach(&self, vod_id: i64, start: f64, end: f64) -> Option<(Source, f64)> {
        let until = self.usable().min(end);
        (vod_id == self.vod_id && picture_from(self.from) <= start + EPSILON && until > start + EPSILON).then(|| {
            let source = Source {
                path: self.path.clone(),
                offset: self.from,
                section: Some(section_stem(vod_id, self.from, self.to)),
            };
            (source, until)
        })
    }
}

/// Where a section from `from` has its picture from (`KEYFRAME_GAP`).
fn picture_from(from: f64) -> f64 {
    if from > 0.0 { from + KEYFRAME_GAP } else { 0.0 }
}

/// The footage of VOD `vod_id` here (`find` and `cover` look in it).
enum Here {
    /// Its own file (`own_file`).
    Own(PathBuf),
    /// Else each section, then each clip's file that begins with it, those of
    /// the higher quality first: from where it can play to where it ends (the
    /// VOD's time), and what it is.
    Files(Vec<(f64, f64, Source)>),
}

/// Whether `vod` is a stretch kept of a VOD removed with its video
/// (`Db::add_realized`). Its own file is all the footage there is of it: its
/// link is the whole VOD's, whose times aren't its own.
pub fn is_kept(vod: &Vod) -> bool {
    vod.info.platform == "realized"
}

/// Whether VOD `vod_id`'s footage is gone for good: it was deleted without
/// keeping what clips use (`Db::set_gone`), or it's a file on this computer
/// that isn't where it was (deleted or moved outside the app), as a kept
/// stretch's own can be (`is_kept`). Only when that's sure
/// (`gone::is_gone`): a drive that's away (unmounted, unplugged, not
/// answering: `looks::at`) loses nothing.
pub fn lost(db: &Db, vod_id: i64) -> bool {
    if db.is_gone(vod_id).unwrap_or(false) {
        return true;
    }
    let Some(vod) = db.vod(vod_id).ok().flatten() else { return false };
    let only = if is_kept(&vod) {
        match db.media_path(vod_id) {
            // Deleted with all downloaded videos, which 0.7.3 didn't leave it out of.
            Ok(None) => return true,
            path => path.ok().flatten(),
        }
    } else {
        vod.source_path
    };
    only.is_some_and(|path| {
        let path = Path::new(&path);
        looks::at(path) != Seen::Away && crate::gone::is_gone(db.files(), path)
    })
}

/// `vod`'s own file, if it's there (`looks::at`): a file's, or its kept video. It has all of it.
pub fn own_file(db: &Db, vod: &Vod) -> Result<Option<PathBuf>> {
    let own = vod.source_path.clone().or(db.media_path(vod.id)?);
    Ok(own.map(PathBuf::from).filter(|p| looks::at(p) == Seen::File))
}

/// Where VOD `vod_id`'s footage is here; none if the VOD is gone.
fn here(db: &Db, dir: &Path, vod_id: i64) -> Result<Option<Here>> {
    let Some(vod) = db.vod(vod_id)? else { return Ok(None) };
    if let Some(path) = own_file(db, &vod)? {
        return Ok(Some(Here::Own(path)));
    }
    let mut files: Vec<(f64, f64, Source)> = Vec::new();
    // (A section named for it, fetched till 0.7.3, is of other moments.)
    if is_kept(&vod) {
        return Ok(Some(Here::Files(files)));
    }
    for (path, from, to) in sections(dir, vod_id) {
        files.push((
            picture_from(from),
            to,
            Source { path, offset: from, section: Some(section_stem(vod_id, from, to)) },
        ));
    }
    let mut clips = clips_beginning_with(db, vod_id)?;
    // (Before what a clip was made as was recorded, its quality isn't known.)
    clips.sort_by_key(|clip| Reverse(clip.encoding.map(|e| e.quality)));
    for clip in clips {
        // Its first piece is what's at the file's 0, if long enough to play.
        if let Some((from, to)) = spans(clip.start, clip.end).pop()
            && let Some(path) = clip.file_path.map(PathBuf::from).filter(|p| p.is_file())
        {
            files.push((from, to, Source { path, offset: from, section: None }));
        }
    }
    Ok(Some(Here::Files(files)))
}

/// The clips on VOD `vod_id`'s clip bar that are made and begin with a piece
/// of it: a clip can begin with another VOD's piece. Not one deleted and held
/// for an undo (`Db::hold_clip`), whose file goes with that: its stretch
/// clipped again is downloaded again. `Db::clips` without their lengths, which
/// take reading a changed clip's pieces.
fn clips_beginning_with(db: &Db, vod_id: i64) -> Result<Vec<Clip>> {
    let sql = format!(
        "SELECT {CLIP_COLUMNS} FROM clips c {CLIP_JOIN}
         WHERE c.bar_of = (SELECT id FROM clips WHERE whole_of = ?1) AND i.vod_id = ?1 AND r.status = 'ready'
           AND c.id NOT IN (SELECT id FROM temp.held_clips)
         ORDER BY c.bar_position, c.id"
    );
    let mut stmt = db.conn.prepare(&sql)?;
    Ok(stmt.query_map([vod_id], |r| clip_from_row(r, db.files()))?.collect::<rusqlite::Result<_>>()?)
}

/// The footage of `start`..`end` of VOD `vod_id`, if there is some here: the
/// first file that has all of it, in `Here`'s order.
pub fn find(db: &Db, dir: &Path, vod_id: i64, start: f64, end: f64) -> Result<Option<Source>> {
    let files = match here(db, dir, vod_id)? {
        None => return Ok(None),
        Some(Here::Own(path)) => return Ok(Some(Source { path, offset: 0.0, section: None })),
        Some(Here::Files(files)) => files,
    };
    let found = files.into_iter().find(|(from, to, _)| *from <= start + EPSILON && *to >= end - EPSILON);
    let found = found.map(|(_, _, source)| source);
    // Used now, for tidying.
    if let Some(source) = found.as_ref().filter(|s| s.section.is_some()) {
        touch(&source.path);
    }
    Ok(found)
}

/// A stretch (from, to: the VOD's time) and the file it plays from.
pub type Covered = (f64, f64, Source);

/// Where the footage of `start`..`end` of VOD `vod_id` is here, in order:
/// each stretch (from, to: the VOD's time) and the file it plays from, the
/// one reaching furthest at each point (the VOD's own file, a section, a
/// clip's, or `growing`, the section downloading, as far as it's in): of
/// those reaching as far, the first of them.
/// What none of them holds is left out: there the player waits.
pub fn cover(
    db: &Db,
    dir: &Path,
    vod_id: i64,
    start: f64,
    end: f64,
    growing: Option<&Growing>,
) -> Result<Vec<Covered>> {
    Ok(here(db, dir, vod_id)?.map(|here| covered(&here, vod_id, start, end, growing)).unwrap_or_default())
}

/// `cover`, for many stretches asked one after another, as an edit's pieces
/// are: what's here of a VOD is looked for once, not for each of them. A bar
/// can have thousands of clips, each with a file to look for on the disk.
/// `dir` says which folder a VOD's footage is in.
pub fn covering<'a>(
    db: &'a Db,
    dir: impl Fn(i64) -> PathBuf + 'a,
    growing: Option<Growing>,
) -> impl Fn(i64, f64, f64) -> Result<Vec<Covered>> + 'a {
    let known: RefCell<HashMap<i64, Option<Here>>> = RefCell::default();
    move |vod_id, start, end| {
        let mut known = known.borrow_mut();
        let here = match known.entry(vod_id) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => e.insert(here(db, &dir(vod_id), vod_id)?),
        };
        Ok(here.as_ref().map(|here| covered(here, vod_id, start, end, growing.as_ref())).unwrap_or_default())
    }
}

/// `cover`, of what's `here` of the VOD.
fn covered(here: &Here, vod_id: i64, start: f64, end: f64, growing: Option<&Growing>) -> Vec<Covered> {
    let files = match here {
        Here::Own(path) => return vec![(start, end, Source { path: path.clone(), offset: 0.0, section: None })],
        Here::Files(files) => files,
    };
    let growing = growing.filter(|g| g.vod_id == vod_id).map(|g| {
        let section = Some(section_stem(vod_id, g.from, g.to));
        (picture_from(g.from), g.usable(), Source { path: g.path.clone(), offset: g.from, section })
    });
    let files = || files.iter().chain(&growing);
    let mut out: Vec<Covered> = Vec::new();
    let mut at = start;
    while at < end - EPSILON {
        let here = files()
            .rev()
            .filter(|(from, to, _)| *from <= at + EPSILON && *to > at + EPSILON)
            .max_by(|a, b| a.1.total_cmp(&b.1));
        match here {
            Some((_, to, source)) => {
                let to = to.min(end);
                // Used now, for tidying.
                if source.section.is_some() && source.path.is_file() {
                    touch(&source.path);
                }
                out.push((at, to, source.clone()));
                at = to;
            }
            // Nothing here: on from where the next file starts, if any does.
            None => match files().map(|(from, _, _)| *from).filter(|from| *from > at).min_by(f64::total_cmp) {
                Some(next) if next < end => at = next,
                _ => break,
            },
        }
    }
    out
}

/// The section to download for `start`..`end` of a VOD `duration` seconds
/// long (if known): `MARGIN` more either side, within the VOD. To the
/// millisecond, as its file is cut and named: a seek in one downloading, if
/// it were said to start a little earlier or later, could be a frame off.
pub fn section(start: f64, end: f64, duration: Option<f64>) -> (f64, f64) {
    let to = end + MARGIN;
    let to = duration.map_or(to, |d| to.min(d));
    let millis = |seconds: f64| (seconds * 1000.0).round() / 1000.0;
    (millis((start - MARGIN).max(0.0)), millis(to))
}

/// How much sooner than asked a section kept (`keep`) may end: a file's
/// length is told by its last frame, and a site gives a VOD's to the second.
const SHORT: f64 = 1.0;

/// Keeps `stretches` (from, to: in seconds) of VOD `vod_id`, `duration` long
/// if known, before its downloaded video, `video`, is deleted: each is
/// copied as it is into a section in `dir`, as one downloaded has it, unless
/// one there holds it already. Those whose sections would meet share one.
/// They're on the disk itself once this is done; an error (a full disk)
/// leaves those made before it. A quit partway leaves only what the next
/// start deletes (`delete_left_aside`).
pub fn keep(
    ffmpeg: &Path,
    video: &Path,
    dir: &Path,
    vod_id: i64,
    stretches: &[(f64, f64)],
    duration: Option<f64>,
) -> Result<()> {
    let held = sections(dir, vod_id);
    let to_the_end = duration.unwrap_or(f64::INFINITY);
    let mut lacking: Vec<(f64, f64)> = stretches.iter().map(|&(start, end)| (start, end.min(to_the_end))).collect();
    lacking.retain(|&(start, end)| {
        !held.iter().any(|&(_, from, to)| picture_from(from) <= start + EPSILON && to >= end - EPSILON)
    });
    if lacking.is_empty() {
        return Ok(());
    }
    let media = local::media(ffmpeg, video)?;
    let length = media.duration.context("ffmpeg couldn't read the downloaded video.")?;
    lacking.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut joined: Vec<(f64, f64)> = Vec::new();
    // (What the video doesn't have can't be kept from it.)
    for (start, end) in lacking.into_iter().filter(|(start, _)| *start < length) {
        let end = end.min(length);
        match joined.last_mut() {
            Some(last) if start - last.1 <= 2.0 * MARGIN => last.1 = last.1.max(end),
            _ => joined.push((start, end)),
        }
    }
    fs::create_dir_all(dir)?;
    for stretch in joined {
        keep_one(ffmpeg, video, dir, vod_id, stretch, (duration.unwrap_or(length), media.picture.is_some()))?;
    }
    Ok(())
}

/// Copies `start`..`end` of `video` into a section (`keep`): VOD `vod_id`'s,
/// `duration` long, `pictured` if it has a picture.
fn keep_one(
    ffmpeg: &Path,
    video: &Path,
    dir: &Path,
    vod_id: i64,
    (start, end): (f64, f64),
    (duration, pictured): (f64, bool),
) -> Result<()> {
    // How much further back than `section` it's read from.
    let mut back = 0.0;
    loop {
        let (from, to) = section(start - back, end, Some(duration));
        let stem = section_stem(vod_id, from, to);
        let part = dir.join(format!("{stem}.{ASIDE}"));
        copy(ffmpeg, video, &part, (from, to))?;
        let whole = local::media(ffmpeg, &part)?.duration.is_some_and(|length| from + length >= end - SHORT);
        let shows =
            !pictured || first_picture(ffmpeg, &part)?.is_some_and(|at| from == 0.0 || from + at <= start + EPSILON);
        if whole && shows {
            let kept = dir.join(format!("{stem}.mkv"));
            crate::db::flush_file(&part)?;
            fs::rename(&part, &kept)?;
            // Its name too.
            return crate::db::flush_file(&kept);
        }
        fs::remove_file(&part)?;
        if from == 0.0 {
            bail!("ffmpeg couldn't copy it from the downloaded video.");
        }
        // The video's keyframes are further apart than most.
        back = 4.0 * back + 3.0 * MARGIN;
    }
}

/// Copies `from`..`to` seconds of `video`, nothing encoded again, into a
/// Matroska file at `out` whose 0 is `from`, as yt-dlp has ffmpeg make a
/// section (`fetch::Wanted::Section`): read from the keyframe before, and
/// what's before its 0 dropped.
fn copy(ffmpeg: &Path, video: &Path, out: &Path, (from, to): (f64, f64)) -> Result<()> {
    let mut cmd = tools::command(ffmpeg);
    cmd.args(["-hide_banner", "-nostdin", "-loglevel", "error"]);
    // Told to seek to the start, ffmpeg drops the first keyframe, which is
    // decoded a little before 0.
    if from > 0.0 {
        cmd.args(local::seek(video, from));
    }
    tools::ffmpeg_allow_for(&mut cmd, &format!("{},{}", tools::FFMPEG_AUDIO, tools::FFMPEG_PICTURE), video)
        .arg("-i")
        .arg(video);
    cmd.args(["-map", "0:v:0?", "-map", "0:a:0?", "-c", "copy", "-t", &format!("{:.3}", to - from), "-ss", "0"]);
    cmd.args(["-f", "matroska", "-y"]).arg(out);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    // Never through a link there.
    crate::fresh::remove(out)?;
    let mut child = tools::spawn(&mut cmd).context("start ffmpeg")?;
    let _tracked = child.track();
    let errors = tools::drain(child.stderr.take().context("ffmpeg's errors")?);
    let status = child.wait()?;
    let errors = errors.join().unwrap_or_default();
    if !status.success() {
        let _ = fs::remove_file(out);
        bail!("ffmpeg couldn't copy it from the downloaded video: {}", tools::last_lines(errors.trim(), 1));
    }
    Ok(())
}

/// When the first picture of `path` is, in its own seconds: a section's can
/// be seconds in, at its first keyframe. None if it has no picture.
fn first_picture(ffmpeg: &Path, path: &Path) -> Result<Option<f64>> {
    let mut cmd = tools::command(ffmpeg);
    cmd.args(["-hide_banner", "-nostdin", "-loglevel", "error", "-copyts"]);
    tools::ffmpeg_allow_for(&mut cmd, &format!("{},{}", tools::FFMPEG_AUDIO, tools::FFMPEG_PICTURE), path)
        .arg("-i")
        .arg(path)
        .args(["-map", "0:v:0", "-c", "copy", "-frames:v", "1", "-f", "framecrc", "pipe:1"])
        .stdin(Stdio::null());
    let out = tools::output(&mut cmd).context("run ffmpeg")?;
    if !out.status.success() {
        bail!("ffmpeg couldn't read the copy: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(first_packet(&String::from_utf8_lossy(&out.stdout)))
}

/// The time, in seconds, of the first packet ffmpeg's framecrc lists: after
/// "#tb 0: 1/1000", its ticks a second, a line for each packet, "0, <decoded
/// at>, <shown at>, <length>, <bytes>, <checksum>".
fn first_packet(listed: &str) -> Option<f64> {
    let (num, den) = listed.lines().find_map(|l| l.strip_prefix("#tb 0: "))?.split_once('/')?;
    let tick = num.trim().parse::<f64>().ok()? / den.trim().parse::<f64>().ok()?;
    let packet = listed.lines().find(|l| !l.starts_with('#'))?;
    Some(packet.split(',').nth(2)?.trim().parse::<f64>().ok()? * tick)
}

/// What a section of VOD `vod_id` from `from` to `to` seconds is named, without its extension.
pub fn section_stem(vod_id: i64, from: f64, to: f64) -> String {
    format!("{vod_id}-{}-{}", (from * 1000.0).round() as i64, (to * 1000.0).round() as i64)
}

/// The VOD and stretch (from, to) a file named as a section holds (`section_stem`).
pub fn section_of(path: &Path) -> Option<(i64, f64, f64)> {
    let name = path.file_name()?.to_str()?;
    let mut parts = name.split('.').next()?.splitn(3, '-');
    let vod_id = parts.next()?.parse().ok()?;
    let (from, to) = (parts.next()?.parse::<i64>().ok()?, parts.next()?.parse::<i64>().ok()?);
    Some((vod_id, from as f64 / 1000.0, to as f64 / 1000.0))
}

/// Whether a file is named exactly as the app names a section's: a VOD and
/// a stretch of a second at least as `section_stem` writes them, which starts
/// the VOD or has `MARGIN` before what was asked for. A version reads as a few
/// milliseconds (`3-0-2.mkv`), and a date as that (`2024-10-15.mp4`) or as
/// seconds (`24-12-2024.mp4`), from after the start. By the name alone:
/// `is_footage` asks where the file is too.
pub fn is_section(path: &Path) -> bool {
    let stem = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.split('.').next());
    section_of(path).is_some_and(|(vod_id, from, to)| {
        let least = if from == 0.0 { 1.0 } else { MARGIN - EPSILON };
        to - from >= least && stem == Some(section_stem(vod_id, from, to).as_str())
    })
}

/// Whether `path` is a section the app downloaded: named as one
/// (`is_section`), and a Matroska file in a footage folder
/// (`Paths::source_footage`), or one still downloading, at the URL the app's
/// own server has it at (`/<token>/footage/<name>`, with no extension). A
/// file of the user's can be named like one (`3-0-600000.mkv`).
pub fn is_footage(path: &Path) -> bool {
    let folder = path.parent().and_then(Path::file_name);
    folder.is_some_and(|name| name == "footage") && path.extension().is_none_or(|e| e == "mkv") && is_section(path)
}

/// The VOD that file `name` of the footage folder is a section of, if the app
/// named all of it: as a section (`is_section`), then only `.mkv`,
/// `.part.mkv` (being moved into place) or what `tidy` puts there (`ASIDE`).
pub fn section_for(name: &str) -> Option<i64> {
    let (_, rest) = name.split_once('.')?;
    let path = Path::new(name);
    let (vod_id, _, _) = section_of(path).filter(|_| is_section(path))?;
    let named = vod_id > 0 && ["mkv", MOVING, ASIDE].contains(&rest);
    named.then_some(vod_id)
}

/// The VOD and stretch of a section's file in the footage folder: named as
/// one (`is_section`), and `.mkv`, not one still being moved into place
/// (`….part.mkv`).
fn kept_section(path: &Path) -> Option<(i64, f64, f64)> {
    let stem = path.file_name()?.to_str()?.strip_suffix(".mkv")?;
    section_of(path).filter(|_| !stem.contains('.') && is_section(path))
}

/// VOD `vod_id`'s sections in `dir`: each file, and what it holds, from and to.
pub fn sections(dir: &Path, vod_id: i64) -> Vec<(PathBuf, f64, f64)> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    entries
        .flatten()
        .filter(|e| e.path().is_file())
        .filter_map(|e| {
            let (id, from, to) = kept_section(&e.path())?;
            (id == vod_id).then(|| (e.path(), from, to))
        })
        .collect()
}

/// VOD `vod_id`'s sections in `dir`, to go with it (it's removed): downloaded
/// or not, or taken out of use (`tidy`). Files named as its sections are
/// (`section_for`), never a link or anything else.
pub fn files(dir: &Path, vod_id: i64) -> Vec<PathBuf> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    let its_own = |entry: &fs::DirEntry| {
        entry.file_name().to_str().and_then(section_for) == Some(vod_id) && entry.file_type().is_ok_and(|t| t.is_file())
    };
    entries.filter(its_own).map(|e| e.path()).collect()
}

/// Takes out of use the sections in `dir` not used for `max_age` (`touch`), then the
/// least recently used until they take at most `max_bytes` (the app passes no
/// limit, or 0 to remove all at once); never those `kept` says to keep (footage
/// an edit uses: its site may not have the VOD any more), nor a file that isn't
/// a section (`kept_section`), which the app didn't put there. Each is only
/// renamed (`<stem>.part.gone`, which nothing looks for), quick however big it
/// is; returns them, for the caller to delete. One that can't be renamed (open
/// on Windows) stays as it is.
pub fn tidy(dir: &Path, max_age: Duration, max_bytes: u64, kept: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut gone = Vec::new();
    let mut set_aside = |path: &Path| {
        let aside = path.with_extension(ASIDE);
        if fs::rename(path, &aside).is_ok() {
            gone.push(aside);
        }
    };
    let mut files: Vec<(PathBuf, SystemTime, u64)> = entries
        .flatten()
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            // Not a part file: one being moved into place.
            (meta.is_file() && kept_section(&e.path()).is_some() && !kept(&e.path()))
                .then(|| (e.path(), meta.accessed().unwrap_or(SystemTime::UNIX_EPOCH), meta.len()))
        })
        .collect();
    let now = SystemTime::now();
    files.retain(|(path, used, _)| {
        let old = now.duration_since(*used).unwrap_or_default() > max_age;
        if old {
            set_aside(path);
        }
        !old
    });
    files.sort_by_key(|(_, used, _)| std::cmp::Reverse(*used));
    let mut total = 0;
    for (path, _, size) in files {
        total += size;
        if total > max_bytes {
            set_aside(&path);
        }
    }
    gone
}

/// What a section `tidy` takes out of use has after its stem, and one being
/// copied (`keep`).
const ASIDE: &str = "part.gone";

/// What a section being moved into place has after its stem (the desktop's
/// footage.rs `ensure_as`).
const MOVING: &str = "part.mkv";

/// Deletes the sections in `dir` that `tidy` took out of use, or `keep` was
/// copying, and a quit or a crash left there: plain files named exactly as
/// they name a section's, and nothing else.
pub fn delete_left_aside(dir: &Path) {
    delete_left(dir, ASIDE);
}

/// Deletes the sections in `dir` a quit or a crash left on their way into
/// place, perhaps copied in part: nothing looks for them, and one needed is
/// downloaded again. As `delete_left_aside` does, and only at the start,
/// before any section is moved.
pub fn delete_left_moving(dir: &Path) {
    delete_left(dir, MOVING);
}

/// Deletes the plain files in `dir` named exactly as a section with `end`
/// after its stem.
fn delete_left(dir: &Path, end: &str) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let named = section_of(&entry.path()).is_some_and(|(vod_id, from, to)| {
            let name = format!("{}.{end}", section_stem(vod_id, from, to));
            entry.file_name().to_str().is_some_and(|n| n == name)
        });
        // (Not a link: `file_type` doesn't follow one.)
        if named && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Marks `path` used now, so `tidy` keeps it: its access time, not its
/// modification time, which says what's in it (a storyboard is made of the
/// file as it was changed last, and made again if it changes).
pub fn touch(path: &Path) {
    used_at(path, SystemTime::now());
}

/// Marks `path` last used at `when`.
pub fn used_at(path: &Path, when: SystemTime) {
    if let Ok(f) = fs::File::options().append(true).open(path) {
        let _ = f.set_times(fs::FileTimes::new().set_accessed(when));
    }
}

#[cfg(test)]
mod tests;
