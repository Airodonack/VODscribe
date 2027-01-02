//! A library for a test: the real SQLite file with every migration, in a
//! folder of its own (`Library`), and what a test puts in it the way the
//! app would (a file on this computer, a site's VOD, what's said in it).
//! Older libraries too: one at any format (`at_version`), one this version
//! made taken back to an older format (`back_to`), and the libraries and
//! settings files releases left (`Released`).

use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use rusqlite::{Connection, ffi};

use super::{Gate, Media, TempDir};
use crate::Paths;
use crate::db::{Db, Vod};
use crate::fetch::VodInfo;
use crate::transcript::{Segment, Word};

/// What the connections to one library this process opens share, never freed:
/// a connection reads it for as long as it's open.
#[derive(Default)]
pub(crate) struct Shared {
    /// Its writes have been stopped for good (`Db::stop_writes`: its app
    /// quit, or was killed).
    stopped: AtomicBool,
    /// It's stalled (`Stalled`): a write that waits counts each of its sleeps
    /// as what it would take, and sleeps a millisecond.
    stalled: AtomicBool,
    /// The longest a write has waited since it stalled, as counted, in
    /// milliseconds.
    waited: AtomicU64,
    /// All that was waited since then, one write after another, so counted.
    in_all: AtomicU64,
    /// A write gave up since it stalled.
    gave_up: AtomicBool,
    /// Its disk never answers (`Stalled::for_good`).
    for_good: AtomicBool,
}

thread_local! {
    /// What this thread's writes have waited since it last stalled a library
    /// (`Stalled::waited_here`), in milliseconds.
    static WAITED_HERE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// What the library at `path` has (`Shared`).
pub(crate) fn shared(path: &Path) -> &'static Shared {
    static ALL: Mutex<Vec<(PathBuf, &'static Shared)>> = Mutex::new(Vec::new());
    let mut all = ALL.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, shared)) = all.iter().find(|(at, _)| at == path) {
        return shared;
    }
    let shared: &'static Shared = Box::leak(Box::default());
    all.push((path.to_path_buf(), shared));
    shared
}

/// The library `paths` lays out has had its writes stopped (`Db::stop_writes`),
/// or takes them again: an app starts on it again.
pub fn set_stopped(paths: &Paths, now: bool) {
    shared(&paths.db()).stopped.store(now, Ordering::SeqCst);
}

impl Shared {
    /// How long a write that has waited for `slept` sleeps before it tries
    /// again, where the app's would for `sleep` (not at all: it gives up; core
    /// db.rs `Waits`). On a stalled library that's counted, and it sleeps a
    /// millisecond. Once the library's writes are stopped it's refused at
    /// once: the app's process ends as it quits, whatever its jobs wait for; a
    /// test's app waits for its jobs to end, and each of their writes waited
    /// its limit.
    pub(crate) fn waits(&self, slept: Duration, sleep: Duration) -> Duration {
        // The count stands still at `STALL` till the disk answers: the rest of
        // the limit would be counted in a third of a second, and the test that
        // ends the stall may come later than that on a busy computer.
        let on = |flag: &AtomicBool| flag.load(Ordering::SeqCst);
        if slept >= STALL && !sleep.is_zero() {
            while on(&self.stalled) && !on(&self.stopped) && !on(&self.for_good) {
                self.waited.fetch_max(slept.as_millis() as u64, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        let stalled = self.stalled.load(Ordering::SeqCst);
        if stalled {
            self.waited.fetch_max(slept.as_millis() as u64, Ordering::SeqCst);
        }
        if sleep.is_zero() || self.stopped.load(Ordering::SeqCst) {
            self.gave_up.fetch_or(stalled, Ordering::SeqCst);
            return Duration::ZERO;
        }
        if !stalled {
            return sleep;
        }
        self.in_all.fetch_add(sleep.as_millis() as u64, Ordering::SeqCst);
        WAITED_HERE.set(WAITED_HERE.get() + sleep.as_millis() as u64);
        Duration::from_millis(1)
    }
}

/// The libraries whose disk is full (`fills_up`).
static FULL: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// The disk of the library at `paths` is full for the app started on it
/// next: a few pages more fit, for a status changed or a request asked for,
/// and what's bigger is refused by SQLite itself, as on a full disk. Room is
/// made by deleting some of what's in the library (`beside`).
pub fn fills_up(paths: &Paths) {
    FULL.lock().unwrap().push(paths.db());
}

/// `conn`, a connection just opened to the library at `path`, can make it
/// only a little bigger if its disk is full (`fills_up`).
pub(crate) fn has_room(conn: &Connection, path: &Path) -> rusqlite::Result<()> {
    if FULL.lock().unwrap().iter().any(|full| full == path) {
        let pages: i64 = conn.query_row("PRAGMA page_count", [], |r| r.get(0))?;
        conn.execute_batch(&format!("PRAGMA max_page_count = {};", pages + 16))?;
    }
    Ok(())
}

/// The longest a stalled library has a write wait, as counted (`Stalled`).
const STALL: Duration = Duration::from_secs(30);

/// The disk of the library at `paths` fails every write to its log from now,
/// where each of SQLite's goes first, for the connections open to it; what's
/// there is still read. The system itself refuses them, as the log's file is
/// put in its place open for reading only, so what's said is SQLite's own
/// I/O error.
#[cfg(target_os = "linux")]
pub fn fails_writes(paths: &Paths) {
    use std::os::fd::AsRawFd;
    let log = beside_it(&paths.db(), "-wal").canonicalize().unwrap();
    let reads = std::fs::File::open(&log).unwrap();
    let opened = std::fs::read_dir("/proc/self/fd").unwrap().flatten();
    let its = opened.filter(|fd| std::fs::read_link(fd.path()).is_ok_and(|file| file == log));
    let its: Vec<i32> = its.map(|fd| fd.file_name().to_str().unwrap().parse().unwrap()).collect();
    for fd in its.into_iter().filter(|&fd| fd != reads.as_raw_fd()) {
        // SAFETY: both are open files of this process, `fd` SQLite's own,
        // which goes on using it by its number.
        assert_eq!(unsafe { libc::dup3(reads.as_raw_fd(), fd, libc::O_CLOEXEC) }, fd);
    }
}

/// A library another connection is writing to while the disk doesn't answer:
/// it has the library's write lock, and every other write waits, till this
/// is dropped. The time such a write waits is counted, not spent, up to
/// `STALL`: one that waits longer than that waits for this to be dropped.
/// But on a disk that never answers (`for_good`): there it waits its whole
/// turn out, so counted, and gives up.
pub struct Stalled {
    _other: Connection,
    library: &'static Shared,
}

impl Stalled {
    /// The library at `paths` stalls now.
    pub fn at(paths: &Paths) -> Self {
        Self::by(paths, "BEGIN IMMEDIATE", false)
    }

    /// The library at `paths` stalls now, and its disk never answers: for a
    /// test of a write that gives up, which drops this once it has.
    pub fn for_good(paths: &Paths) -> Self {
        Self::by(paths, "BEGIN IMMEDIATE", true)
    }

    /// The other connection is reading, as a search does, not writing: only
    /// what empties the library's log waits for it (`Db::empty_log`).
    pub fn reading(paths: &Paths) -> Self {
        Self::by(paths, "BEGIN; SELECT count(*) FROM vods;", false)
    }

    fn by(paths: &Paths, doing: &str, for_good: bool) -> Self {
        let other = beside(&paths.db());
        other.execute_batch(doing).unwrap();
        let library = shared(&paths.db());
        library.waited.store(0, Ordering::SeqCst);
        library.in_all.store(0, Ordering::SeqCst);
        WAITED_HERE.set(0);
        library.gave_up.store(false, Ordering::SeqCst);
        library.for_good.store(for_good, Ordering::SeqCst);
        library.stalled.store(true, Ordering::SeqCst);
        Stalled { _other: other, library }
    }

    /// The disk answers again once a write has waited for `long`. Fails the
    /// test if one gives up before.
    #[track_caller]
    pub fn answers_after(self, long: Duration) {
        assert!(long <= STALL, "no wait is counted past {STALL:?}");
        super::eventually("a write waits for the library, or gave up", || self.gave_up() || self.waited() >= long);
        assert!(!self.gave_up(), "a write gave up after {:?}", self.waited());
    }

    /// The longest a write has waited so far.
    pub fn waited(&self) -> Duration {
        Duration::from_millis(self.library.waited.load(Ordering::SeqCst))
    }

    /// All that was waited so far, one write after another.
    pub fn waited_in_all(&self) -> Duration {
        Duration::from_millis(self.library.in_all.load(Ordering::SeqCst))
    }

    /// All that this thread waited since the library stalled, so counted: what
    /// the app's other work waits meanwhile isn't this thread's.
    pub fn waited_here(&self) -> Duration {
        Duration::from_millis(WAITED_HERE.get())
    }

    /// Whether a write gave up.
    pub fn gave_up(&self) -> bool {
        self.library.gave_up.load(Ordering::SeqCst)
    }
}

impl Drop for Stalled {
    fn drop(&mut self) {
        self.library.stalled.store(false, Ordering::SeqCst);
    }
}

/// The libraries a power cut is coming to (`PowerCut::coming`), each with
/// the copy kept of it as it was last flushed.
static FLUSHED: Mutex<Vec<(PathBuf, PathBuf)>> = Mutex::new(Vec::new());

/// The files flushed (`db::flush_file`) in the folder of a library a power
/// cut is coming to, by the name each had.
static FILES_FLUSHED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// A power cut to come to a library, which undoes its commits since it was
/// last flushed (`db::flush`) and leaves its files as they are. The commits
/// made before `coming` stay: they're on the disk by then. A checkpoint
/// flushes the library too, and isn't counted here, so this may undo more
/// than a real power cut would, never less.
pub struct PowerCut {
    db: PathBuf,
    kept: TempDir,
}

impl PowerCut {
    /// From now, the library at `paths` is kept as it's flushed.
    pub fn coming(paths: &Paths) -> Self {
        let cut = PowerCut { db: paths.db(), kept: TempDir::new("flushed") };
        copy_library(&cut.db, &cut.kept_db());
        flushed_ones().push((cut.db.clone(), cut.kept_db()));
        cut
    }

    /// It strikes: the library is as it was last flushed. Nothing may have
    /// it open.
    pub fn strikes(self) {
        // What readers share of the log is of the log it was.
        let _ = std::fs::remove_file(beside_it(&self.db, "-shm"));
        copy_library(&self.kept_db(), &self.db);
    }

    /// `file`, made since `coming`, is as the power cut leaves it: empty,
    /// unless it was flushed (`db::flush_file`), under this name or the `.tmp`
    /// one it had till it was whole (`settings::write_over`).
    pub fn reaches(&self, file: &Path) {
        assert!(file.is_file(), "no file at {}", file.display());
        let before = file.with_extension("tmp");
        if !files_flushed().iter().any(|f| f == file || *f == before) {
            std::fs::write(file, b"").unwrap();
        }
    }

    /// `reaches` for a file made as `made` and renamed to `file` since: the
    /// rename lasts, and the file is there at its size, but all zeros unless
    /// it was flushed before.
    pub fn reaches_renamed(&self, made: &Path, file: &Path) {
        if !files_flushed().iter().any(|f| f == made) {
            let size = std::fs::metadata(file).unwrap_or_else(|e| panic!("{}: {e}", file.display())).len();
            std::fs::write(file, vec![0; size as usize]).unwrap();
        }
    }

    fn kept_db(&self) -> PathBuf {
        self.kept.join("library.sqlite")
    }
}

impl Drop for PowerCut {
    fn drop(&mut self) {
        flushed_ones().retain(|(_, kept)| *kept != self.kept_db());
        let folder = self.db.parent().unwrap();
        files_flushed().retain(|f| !f.starts_with(folder));
    }
}

fn flushed_ones() -> std::sync::MutexGuard<'static, Vec<(PathBuf, PathBuf)>> {
    FLUSHED.lock().unwrap_or_else(|e| e.into_inner())
}

fn files_flushed() -> std::sync::MutexGuard<'static, Vec<PathBuf>> {
    FILES_FLUSHED.lock().unwrap_or_else(|e| e.into_inner())
}

/// `file` was flushed (`db::flush_file`): kept if a power cut is coming to
/// the library whose folder it's in (`PowerCut::reaches`).
pub fn file_flushed(file: &Path) {
    let coming = flushed_ones().iter().any(|(db, _)| file.starts_with(db.parent().unwrap()));
    if coming {
        files_flushed().push(file.to_path_buf());
    }
}

/// The library `paths` lays out was flushed (`db::flush`), as the disk it's
/// on lets it be (`disk_is`): kept as it is now if a power cut is coming to
/// it (`PowerCut`).
pub fn flushed(paths: &Paths) -> anyhow::Result<()> {
    let disk = disks().iter().find(|(db, _)| *db == paths.db()).map(|(_, disk)| disk.clone());
    // (With nothing locked: another library's flush goes on.)
    match disk {
        Some(Disk::Busy(gate)) => gate.wait(),
        Some(Disk::Failing) => anyhow::bail!("the disk is failing"),
        Some(Disk::Full) | None => {}
    }
    for (_, kept) in flushed_ones().iter().filter(|(db, _)| *db == paths.db()) {
        copy_library(&paths.db(), kept);
    }
    Ok(())
}

/// What the disk a library is on makes of its flushes (`db::flush`).
#[derive(Clone)]
pub enum Disk {
    /// Each waits at the gate till the test opens it, as seconds go by on a
    /// busy disk.
    Busy(Gate),
    /// Each fails.
    Failing,
    /// They go through, but nothing more can be written (`Db::atomically`).
    Full,
}

/// An error, SQLite's own, if the disk the library `paths` lays out is on is
/// full (`Disk::Full`).
pub(crate) fn room_to_write(paths: &Paths) -> rusqlite::Result<()> {
    let full = disks().iter().any(|(db, disk)| *db == paths.db() && matches!(disk, Disk::Full));
    if !full {
        return Ok(());
    }
    let said = "database or disk is full".to_string();
    Err(rusqlite::Error::SqliteFailure(ffi::Error::new(ffi::SQLITE_FULL), Some(said)))
}

/// The libraries whose disk isn't well (`disk_is`).
static DISKS: Mutex<Vec<(PathBuf, Disk)>> = Mutex::new(Vec::new());

fn disks() -> std::sync::MutexGuard<'static, Vec<(PathBuf, Disk)>> {
    DISKS.lock().unwrap_or_else(|e| e.into_inner())
}

/// From now the disk of the library at `paths` is `disk`, or well again with
/// none: the flushes waiting on it as it was go on then, and with another
/// `disk` still wait at their gate.
pub fn disk_is(paths: &Paths, disk: Option<Disk>) {
    let well = disk.is_none();
    let mut disks = disks();
    disks.retain(|(db, was)| {
        let its = *db == paths.db();
        if let Disk::Busy(gate) = was
            && its
            && well
        {
            gate.open();
        }
        !its
    });
    disks.extend(disk.map(|disk| (paths.db(), disk)));
}

/// The file SQLite keeps beside the library at `db`, named with `suffix`.
fn beside_it(db: &Path, suffix: &str) -> PathBuf {
    let mut name = db.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// The library at `from`, its log with it, copied over the one at `to`.
fn copy_library(from: &Path, to: &Path) {
    for suffix in ["", "-wal"] {
        let (from, to) = (beside_it(from, suffix), beside_it(to, suffix));
        let _ = std::fs::remove_file(&to);
        if from.is_file() {
            std::fs::copy(&from, &to).unwrap();
        }
    }
}

/// A library in a folder that goes when it's dropped.
pub struct Library {
    pub paths: Paths,
    pub db: Db,
    /// Where the test's own files go (a VOD's file on this computer):
    /// outside the library's folder, as a user's are.
    pub files: PathBuf,
    // Last, so the library closes before its folder goes.
    _dir: TempDir,
}

impl Library {
    /// An empty library, its folders made (`Paths::ensure`).
    pub fn new() -> Self {
        let dir = TempDir::new("library");
        let paths = Paths::new(dir.join("data"));
        paths.ensure().unwrap();
        let db = Db::open_in(&paths).unwrap();
        let files = dir.join("files");
        std::fs::create_dir_all(&files).unwrap();
        Library { paths, db, files, _dir: dir }
    }

    /// A file on this computer, `name` (with its extension), holding
    /// `media`, added as the app adds one (`local::probe`): titled with its
    /// name, read where it is.
    pub fn add_file(&self, name: &str, media: &Media) -> Vod {
        add_file(&self.db, &self.files, name, media)
    }

    /// A VOD of `platform` (youtube, twitch, kick) with `id`, titled `title`
    /// and `duration` seconds long, as yt-dlp's details give it (`yt_dlp::details`).
    pub fn add_site_vod(&self, platform: &str, id: &str, title: &str, duration: f64) -> Vod {
        add_site_vod(&self.db, platform, id, title, duration)
    }

    /// `add_site_vod`, the VOD streamed on `channel` (yt-dlp's `channel`).
    pub fn add_site_vod_of(&self, platform: &str, id: &str, title: &str, duration: f64, channel: &str) -> Vod {
        add_site_vod_of(&self.db, platform, id, title, duration, Some(channel))
    }

    /// `words` are said in VOD `vod_id` (`said`), as a transcription writes them.
    pub fn says(&mut self, vod_id: i64, words: Vec<Word>) {
        says(&mut self.db, vod_id, words)
    }

    /// `says`, by `speaker`, as an imported VODscription names who says a line.
    pub fn says_as(&mut self, vod_id: i64, words: Vec<Word>, speaker: &str) {
        says_as(&mut self.db, vod_id, words, speaker)
    }
}

impl Default for Library {
    fn default() -> Self {
        Self::new()
    }
}

/// `Library::add_file`, into `db`, the file written in `files`.
pub fn add_file(db: &Db, files: &std::path::Path, name: &str, media: &Media) -> Vod {
    let path = files.join(name);
    media.write(&path);
    // As `local::probe` names it: the path as the system resolves it.
    let path = dunce::canonicalize(&path).unwrap().to_string_lossy().into_owned();
    let title = std::path::Path::new(name).file_stem().unwrap().to_string_lossy().into_owned();
    let info = VodInfo {
        platform: crate::local::PLATFORM.into(),
        platform_id: path.clone(),
        url: path.clone(),
        title,
        channel: None,
        channel_login: None,
        channel_url: None,
        duration: Some(media.duration),
        thumbnail: None,
        published: None,
        started_at: None,
    };
    let (vod, _) = db.add_vod(&info).unwrap();
    db.set_source_path(vod.id, &path).unwrap();
    db.vod(vod.id).unwrap().unwrap()
}

/// `Library::add_site_vod`, into `db`.
pub fn add_site_vod(db: &Db, platform: &str, id: &str, title: &str, duration: f64) -> Vod {
    add_site_vod_of(db, platform, id, title, duration, None)
}

/// `Library::add_site_vod_of`, into `db`: on `channel`, if one is given.
pub fn add_site_vod_of(db: &Db, platform: &str, id: &str, title: &str, duration: f64, channel: Option<&str>) -> Vod {
    let url = match platform {
        "youtube" => format!("https://www.youtube.com/watch?v={id}"),
        "twitch" => format!("https://www.twitch.tv/videos/{id}"),
        "kick" => format!("https://kick.com/video/{id}"),
        other => format!("https://{other}.example/{id}"),
    };
    let info = VodInfo {
        platform: platform.into(),
        platform_id: id.into(),
        url,
        title: title.into(),
        channel: channel.map(str::to_string),
        channel_login: None,
        channel_url: None,
        duration: Some(duration),
        thumbnail: None,
        published: None,
        started_at: None,
    };
    db.add_vod(&info).unwrap().0
}

/// `Library::says`, into `db`: one line of `words`.
pub fn says(db: &mut Db, vod_id: i64, words: Vec<Word>) {
    if words.is_empty() {
        return;
    }
    db.insert_segments(vod_id, &[line(words)]).unwrap();
}

/// `Library::says_as`, into `db`: one line of `words`, by `speaker`, as an
/// import writes it (a transcription names no one).
pub fn says_as(db: &mut Db, vod_id: i64, words: Vec<Word>, speaker: &str) {
    if words.is_empty() {
        return;
    }
    let s = line(words);
    let sql = format!("INSERT INTO segments ({}) VALUES (?1, ?2, ?3, ?4, ?5, ?6)", crate::db::SEGMENT_COLUMNS);
    let words = serde_json::to_string(&s.words).unwrap();
    db.conn.execute(&sql, rusqlite::params![vod_id, s.start, s.end, s.text, words, speaker]).unwrap();
}

/// `words` (one at least) as one line of a transcript, as the library keeps
/// one: their text, from the first's start to the last's end.
pub fn line(words: Vec<Word>) -> Segment {
    let (start, end) = (words.first().expect("a word").start, words.last().expect("a word").end);
    let text = words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
    Segment { start, end, text, words }
}

/// `text`'s words said from `start` seconds on, half a second each.
pub fn said(start: f64, text: &str) -> Vec<Word> {
    spoken(start, text, 0.5, 0.5)
}

/// `text`'s words said from `start` seconds on, one every `every` seconds,
/// each `long` seconds long.
pub fn spoken(start: f64, text: &str, every: f64, long: f64) -> Vec<Word> {
    text.split_whitespace()
        .enumerate()
        .map(|(i, word)| {
            let at = start + i as f64 * every;
            Word { text: word.into(), start: at, end: at + long }
        })
        .collect()
}

/// A connection of its own to the library at `path`, open beside the app's:
/// for a test to change what the library allows, as a trigger that refuses
/// a change does, the way a full or failing disk would refuse it.
pub fn beside(path: &Path) -> Connection {
    Connection::open(path).unwrap()
}

/// A library that refuses a change, as one on a full disk does (`refuses`).
pub struct Refusing(Connection);

/// The library at `path` refuses `change` ("UPDATE OF chat ON vods") from now,
/// till it `takes` it.
pub fn refuses(path: &Path, change: &str) -> Refusing {
    let library = beside(path);
    // (FAIL, not ABORT, keeps what the trigger wrote before it.)
    let trigger = format!(
        "CREATE TABLE tries (at);
         CREATE TRIGGER refused BEFORE {change} BEGIN
             INSERT INTO tries VALUES (1);
             SELECT RAISE(FAIL, 'database or disk is full');
         END;"
    );
    library.execute_batch(&trigger).unwrap();
    Refusing(library)
}

impl Refusing {
    /// Whether the change was tried, on its own (one tried in a transaction
    /// taken back leaves no trace).
    pub fn tried(&self) -> bool {
        self.0.query_row("SELECT EXISTS (SELECT 1 FROM tries)", [], |r| r.get(0)).unwrap()
    }

    /// The library takes the change again.
    pub fn takes(self) {
        self.0.execute_batch("DROP TRIGGER refused; DROP TABLE tries;").unwrap();
    }
}

/// The format the library on `conn` is at: how many migrations it has had
/// (`PRAGMA user_version`).
pub fn format_of(conn: &Connection) -> usize {
    conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap() as usize
}

/// Column `column` of `table`'s row `id` (a clip's, in `renders`) in the
/// library at `paths`, read as an older version reads it: through a
/// read-only connection of its own, not through `Db`.
pub fn old_column(paths: &Paths, table: &str, column: &str, id: i64) -> Option<String> {
    let conn = Connection::open_with_flags(paths.db(), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let key = if table == "renders" { "clip_id" } else { "id" };
    conn.query_row(&format!("SELECT {column} FROM {table} WHERE {key} = ?1"), [id], |r| r.get(0)).unwrap()
}

/// A new library at `path` at format `version`, as a VODscribe whose newest
/// migration was that one made it: the first `version` migrations
/// (`db::MIGRATIONS`) run and `user_version` set, no rows. The test puts
/// rows in through the connection, as that version wrote them, and
/// `Db::open` then upgrades it.
pub fn at_version(path: &Path, version: usize) -> Connection {
    let migrations = crate::db::MIGRATIONS;
    assert!(version <= migrations.len(), "format {version} is newer than this version's {}", migrations.len());
    let conn = Connection::open(path).unwrap();
    let schema = migrations[..version].join("\n").replace("FLICKS", crate::db::FLICKS);
    conn.execute_batch(&format!("BEGIN; {schema}\n PRAGMA user_version = {version}; COMMIT;")).unwrap();
    conn
}

/// The library at `path`, made by this version, taken back to format
/// `version`, as if an older one had kept its rows: a library at that
/// format (`at_version`) with every row of each table both have, in the
/// columns both have. A column or table added since is gone, one dropped
/// since is back and empty, and the triggers and indexes are that format's;
/// a value whose meaning changed since (times in seconds before 22) is
/// copied as it is. Nothing may have the library open. The connection is
/// to the library at `version`, for a test to change rows as that version
/// would.
pub fn back_to(path: &Path, version: usize) -> Connection {
    let now = path.with_extension("now");
    let _ = std::fs::remove_file(&now);
    // Whole, with what the write-ahead log holds.
    Connection::open(path).unwrap().execute("VACUUM INTO ?1", [now.to_string_lossy()]).unwrap();
    for suffix in ["", "-wal", "-shm"] {
        let mut file = path.as_os_str().to_owned();
        file.push(suffix);
        let _ = std::fs::remove_file(file);
    }
    let conn = at_version(path, version);
    conn.execute("ATTACH ?1 AS now", [now.to_string_lossy()]).unwrap();
    let names = |sql: &str| -> Vec<(String, String)> {
        let mut stmt = conn.prepare(sql).unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|r| r.unwrap()).collect()
    };
    let columns = |schema: &str, table: &str| -> Vec<String> {
        let mut stmt = conn.prepare("SELECT name FROM pragma_table_info(?1, ?2)").unwrap();
        stmt.query_map([table, schema], |r| r.get(0)).unwrap().map(|c| c.unwrap()).collect()
    };
    // The format's triggers keep counts and the search index as rows change;
    // the rows copied are already counted, so they're off while they go in.
    let triggers = names("SELECT name, sql FROM main.sqlite_master WHERE type = 'trigger'");
    // Tables of rows: not views, virtual tables (the search index) or their
    // own shadow tables, nor SQLite's.
    let tables = names(
        "SELECT name, type FROM pragma_table_list WHERE schema = 'main' AND type = 'table' AND name NOT LIKE 'sqlite_%'",
    );
    conn.execute_batch("PRAGMA foreign_keys = OFF; BEGIN").unwrap();
    for (name, _) in &triggers {
        conn.execute_batch(&format!("DROP TRIGGER main.\"{name}\"")).unwrap();
    }
    for (table, _) in &tables {
        let theirs = columns("now", table);
        if theirs.is_empty() {
            continue;
        }
        let both: Vec<String> =
            columns("main", table).into_iter().filter(|c| theirs.contains(c)).map(|c| format!("\"{c}\"")).collect();
        let both = both.join(", ");
        // What the format's migrations put in (the next id) gives way to the library's own.
        conn.execute_batch(&format!(
            "DELETE FROM main.\"{table}\"; INSERT INTO main.\"{table}\" ({both}) SELECT {both} FROM now.\"{table}\";"
        ))
        .unwrap();
    }
    // The search index of what was copied, made again from its rows.
    let virtual_tables = names("SELECT name, sql FROM main.sqlite_master WHERE sql LIKE 'CREATE VIRTUAL TABLE %'");
    for (index, sql) in &virtual_tables {
        let sql = sql.to_lowercase();
        if !sql.contains("using fts5") || sql.contains("fts5vocab") {
            continue;
        }
        conn.execute_batch(&format!("INSERT INTO main.\"{index}\" (\"{index}\") VALUES ('rebuild')")).unwrap();
    }
    for (_, sql) in &triggers {
        conn.execute_batch(sql).unwrap();
    }
    conn.execute_batch("COMMIT; DETACH now").unwrap();
    std::fs::remove_file(&now).unwrap();
    conn
}

/// The library at `path`, made by this version, as a newer one left it:
/// changed by `sql`, as that version's migrations change it (a column
/// dropped, say), at the format after this version's, which `Db::open`
/// opens as it is. Nothing may have the library open.
pub fn newer(path: &Path, sql: &str) {
    let format = crate::db::MIGRATIONS.len() + 1;
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(&format!("BEGIN; {sql}\n PRAGMA user_version = {format}; COMMIT;")).unwrap();
}

/// `newer`, with the library marked as only that newer version's to open
/// (`crate::newer`, "The mark").
pub fn newer_only(path: &Path, sql: &str) {
    newer(path, &format!("{sql} PRAGMA application_id = {};", crate::db::MIGRATIONS.len() + 1));
}

/// The library at `path`, damaged past what opening it reads: the page
/// `table`'s rows begin at is overwritten, as a failing disk or a copy cut
/// short leaves a file. Nothing may have the library open.
pub fn damaged(path: &Path, table: &str) {
    let conn = Connection::open(path).unwrap();
    // The page is in the file itself, not only in the log beside it.
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
    let root = "SELECT rootpage FROM sqlite_master WHERE type = 'table' AND name = ?1";
    let page: i64 = conn.query_row(root, [table], |r| r.get(0)).unwrap();
    let size: i64 = conn.query_row("PRAGMA page_size", [], |r| r.get(0)).unwrap();
    drop(conn);
    let mut file = std::fs::File::options().write(true).open(path).unwrap();
    file.seek(SeekFrom::Start(((page - 1) * size) as u64)).unwrap();
    file.write_all(&vec![0xff; size as usize]).unwrap();
}

/// The library and settings file a release left, as the upgrade scenarios
/// keep them (tests/e2e/fixtures: `library-<version>.sqlite`,
/// `settings-<version>.json`), copied into a folder of the test's own as the
/// app's data folder holds them. The fixtures stay as they are. A file's
/// path in the library keeps its placeholder (`{FIXTURES}`).
pub struct Released {
    /// The copy of the library, `library.sqlite`.
    pub library: PathBuf,
    /// The copy of the settings, `settings.json`.
    pub settings: PathBuf,
    dir: TempDir,
}

impl Released {
    /// The fixtures' folder, tests/e2e/fixtures.
    pub fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/e2e/fixtures")
    }

    /// The releases there are fixtures of, oldest first, as their files name
    /// them ("0.3.0", "0.5.2-dev").
    pub fn versions() -> Vec<String> {
        let mut versions: Vec<String> = std::fs::read_dir(Self::fixtures())
            .unwrap()
            .filter_map(|e| {
                let name = e.unwrap().file_name().to_string_lossy().into_owned();
                Some(name.strip_prefix("library-")?.strip_suffix(".sqlite")?.to_owned())
            })
            .collect();
        let number = |v: &str| -> Vec<u32> { v.split(['.', '-']).filter_map(|n| n.parse().ok()).collect() };
        versions.sort_by_key(|v| number(v));
        versions
    }

    /// Release `version`'s library and settings, copied.
    pub fn new(version: &str) -> Self {
        let dir = TempDir::new(&format!("released-{version}"));
        let (library, settings) = (dir.join("library.sqlite"), dir.join("settings.json"));
        let fixtures = Self::fixtures();
        std::fs::copy(fixtures.join(format!("library-{version}.sqlite")), &library).unwrap();
        std::fs::copy(fixtures.join(format!("settings-{version}.json")), &settings).unwrap();
        Released { library, settings, dir }
    }

    /// The folder the two copies are in.
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}
