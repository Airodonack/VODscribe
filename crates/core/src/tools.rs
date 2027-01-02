//! External binaries: yt-dlp (app-managed so it can stay current as platforms
//! change) and ffmpeg (from PATH or the app's bin dir).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::{Progress, net};

const EXE: &str = std::env::consts::EXE_SUFFIX;

/// How often code waiting on a child process checks whether to stop it.
pub const STOP_POLL: std::time::Duration = std::time::Duration::from_millis(100);

fn yt_dlp_asset() -> Result<&'static str> {
    Ok(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "yt-dlp_linux",
        ("linux", "aarch64") => "yt-dlp_linux_aarch64",
        ("macos", _) => "yt-dlp_macos",
        ("windows", "x86_64") => "yt-dlp.exe",
        ("windows", "aarch64") => "yt-dlp_arm64.exe",
        (os, arch) => bail!("no yt-dlp build for {os}/{arch}"),
    })
}

/// The yt-dlp binary the app manages inside `bin_dir`.
pub fn managed_yt_dlp(bin_dir: &Path) -> PathBuf {
    crate::deps::managed_path(bin_dir, "yt-dlp")
}

/// Where yt-dlp keeps what it works out about sites from one run to the next
/// (how YouTube's links are signed, SoundCloud's client id): a folder with
/// the programs, so Repair (`Paths::clear_cache`) clears it with them. Not
/// yt-dlp's own place, in the user's cache folder: that's shared with every
/// other program that runs yt-dlp.
pub fn yt_dlp_cache(bin_dir: &Path) -> PathBuf {
    bin_dir.join("yt-dlp-cache")
}

/// A yt-dlp binary plus the JavaScript runtime it needs for YouTube, if one exists.
#[derive(Clone, Debug)]
pub struct YtDlp {
    pub path: PathBuf,
    pub js_runtime: Option<(&'static str, PathBuf)>,
    /// `yt_dlp_cache`, which `find_yt_dlp` always gives; none is for a test's
    /// stand-in, which keeps nothing.
    pub cache: Option<PathBuf>,
}

impl YtDlp {
    /// The folder of the app's own programs it was found for (`find_yt_dlp`),
    /// where its cache is; none for a test's stand-in.
    pub fn bin_dir(&self) -> Option<&Path> {
        self.cache.as_deref()?.parent()
    }

    pub fn command(&self) -> Command {
        let mut cmd = self.command_any_extractor();
        // Only sites yt-dlp knows by name. The generic extractor reads any web
        // page for a video in it, following whatever the page points to.
        cmd.args(["--use-extractors", "default,-generic"]);
        cmd
    }

    /// `command` with the generic extractor too, which reads a direct stream
    /// link (an HLS manifest). Only for a link the app got from a platform's
    /// own API (Kick's), never one pasted in.
    pub fn command_any_extractor(&self) -> Command {
        let mut cmd = command(&self.path);
        // A yt-dlp.conf (user, system, or one planted in the working dir) could
        // add --exec, browser cookies or output paths outside the work dir.
        cmd.arg("--ignore-config");
        // Nor plugins: Python code from folders on this computer, run by yt-dlp.
        cmd.arg("--no-plugin-dirs");
        // Python writes to a pipe in Windows' ANSI code page unless told otherwise,
        // which mangles paths with characters outside it (a user named Jürgen).
        cmd.env("PYTHONIOENCODING", "utf-8").env("PYTHONUTF8", "1");
        // yt-dlp makes the folder when it has something to keep. One it can't
        // make or write is a warning, not an error: it works things out again.
        if let Some(cache) = &self.cache {
            cmd.arg("--cache-dir").arg(cache);
        }
        if let Some((name, path)) = &self.js_runtime {
            cmd.arg("--js-runtimes").arg(format!("{name}:{}", path.display()));
        }
        cmd
    }
}

/// yt-dlp as it's run: where it is (`yt_dlp_path`), and its JavaScript runtime,
/// which may take a program of the computer's to find (`find_js_runtime`).
pub fn find_yt_dlp(bin_dir: &Path) -> Option<YtDlp> {
    let path = yt_dlp_path(bin_dir)?;
    Some(YtDlp { path, js_runtime: find_js_runtime(bin_dir), cache: Some(yt_dlp_cache(bin_dir)) })
}

/// Prefers the managed yt-dlp; a system install is often too stale for YouTube.
/// Never a snap (`is_snap`). It runs nothing, so it can be asked with a lock held.
pub fn yt_dlp_path(bin_dir: &Path) -> Option<PathBuf> {
    let managed = managed_yt_dlp(bin_dir);
    if crate::deps::is_there(&managed) {
        return Some(managed);
    }
    all_on_path(bin_dir, "yt-dlp").into_iter().find(|path| !is_snap(path))
}

/// The JavaScript runtimes yt-dlp can be given, best first, each with the
/// oldest version it takes (`MIN_SUPPORTED_VERSION` in its `_jsruntime.py`).
const JS_RUNTIMES: [(&str, [u32; 3]); 3] = [("deno", [2, 3, 0]), ("node", [22, 0, 0]), ("bun", [1, 2, 11])];

/// yt-dlp solves YouTube's JavaScript challenges with an external runtime:
/// VODscribe's own Deno, or one on PATH that isn't too old for it, which it
/// would leave unused. Those on PATH are run the first time (`known_version`),
/// and one may hang: so never on the page's thread, nor with a lock held.
pub fn find_js_runtime(bin_dir: &Path) -> Option<(&'static str, PathBuf)> {
    JS_RUNTIMES.into_iter().find_map(|(name, oldest)| {
        let local = crate::deps::managed_path(bin_dir, name);
        if crate::deps::is_there(&local) {
            return Some((name, local));
        }
        let new_enough = |path: &PathBuf| known_version(path).is_some_and(|version| version[..] >= oldest[..]);
        Some((name, all_on_path(bin_dir, name).into_iter().find(new_enough)?))
    })
}

/// How long a program already on this computer has to say its version; it
/// takes tens of milliseconds.
const VERSION_TIMEOUT: Duration = Duration::from_secs(10);

/// The version of the system's `program`, asked once for the file that's
/// there (`FileVersion`). None when it can't say, which is kept too: each
/// download asks.
fn known_version(program: &Path) -> Option<Vec<u32>> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    type Known = HashMap<PathBuf, (FileVersion, Option<Vec<u32>>)>;
    static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
    let meta = fs::metadata(program).ok()?;
    let file: FileVersion = (meta.len(), meta.modified().ok());
    if let Some((was, version)) = KNOWN.lock().unwrap().get_or_insert_default().get(program)
        && *was == file
    {
        return version.clone();
    }
    let said = version(program, "--version", VERSION_TIMEOUT, &AtomicBool::new(false)).ok();
    let version = said.and_then(|said| version_numbers(&said));
    KNOWN.lock().unwrap().get_or_insert_default().insert(program.to_path_buf(), (file, version.clone()));
    version
}

/// VODscribe's own ffmpeg in `bin_dir`, else the system's on PATH. Never a
/// snap (`is_snap`).
pub fn find_ffmpeg(bin_dir: &Path) -> Option<PathBuf> {
    let local = crate::deps::managed_path(bin_dir, "ffmpeg");
    if crate::deps::is_there(&local) {
        return Some(local);
    }
    all_on_path(bin_dir, "ffmpeg").into_iter().find(|path| !is_snap(path))
}

/// Whether `program` is a snap's (Ubuntu's own packages): its name there is a
/// link to `snap`, which runs it shut in. It can't open anything in a hidden
/// folder of the user's, where the library is.
fn is_snap(program: &Path) -> bool {
    cfg!(target_os = "linux")
        && program.canonicalize().is_ok_and(|at| at.file_name().is_some_and(|name| name == "snap"))
}

/// The system's program `name`: the first of `all_on_path`.
pub fn on_path(bin_dir: &Path, name: &str) -> Option<PathBuf> {
    all_on_path(bin_dir, name).into_iter().next()
}

/// The system's programs called `name`, in the order PATH has them, for the
/// app whose own programs are in `bin_dir` (`Paths::bin`). In a test build, a
/// test may give that folder a PATH of its own (`testkit::tools::path_for`):
/// only that is looked in, so the tests' computer has no program it doesn't say.
fn all_on_path(bin_dir: &Path, name: &str) -> Vec<PathBuf> {
    #[cfg(any(test, feature = "testkit"))]
    if let Some(dirs) = crate::testkit::tools::path_of(bin_dir) {
        let Some(path) = std::env::join_paths(dirs).ok().filter(|p| !p.is_empty()) else { return Vec::new() };
        return which::which_in_all(name, Some(path), bin_dir).map(|found| found.collect()).unwrap_or_default();
    }
    let _ = bin_dir;
    which::which_all(name).map(|found| found.collect()).unwrap_or_default()
}

/// Whether `ffmpeg` (as `find_ffmpeg` found it) is VODscribe's own, the one
/// it downloaded into `bin_dir`, rather than the system's.
pub fn own_ffmpeg(bin_dir: &Path, ffmpeg: &Path) -> bool {
    ffmpeg == crate::deps::managed_path(bin_dir, "ffmpeg")
}

/// What tells one program at a path from another there: its file's size and
/// time, which an update or a new download changes.
type FileVersion = (u64, Option<std::time::SystemTime>);

/// How long ffmpeg has to list its encoders; it takes tens of milliseconds.
const ENCODERS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// The encoders `ffmpeg` has (`ffmpeg -encoders`), asked once per ffmpeg:
/// one at another path, or one replaced at the same path, is asked again.
/// None when it can't say (it won't start, answers something else, or not
/// within `ENCODERS_TIMEOUT`), so a caller goes on as if it had them all and
/// lets ffmpeg answer for itself; that isn't kept, and is asked again next
/// time. It runs ffmpeg the first time, so never on the page's thread.
///
/// A launcher that stays the same file while the ffmpeg behind it changes
/// (a Scoop shim on Windows) keeps its old answer until the app restarts.
pub fn encoders(ffmpeg: &Path) -> Option<Encoders> {
    encoders_within(ffmpeg, ENCODERS_TIMEOUT)
}

/// The names of an ffmpeg's encoders (`encoders`).
pub type Encoders = std::sync::Arc<std::collections::BTreeSet<String>>;

static ENCODERS: Answers<Encoders> = Answers::new();

fn encoders_within(ffmpeg: &Path, timeout: std::time::Duration) -> Option<Encoders> {
    ENCODERS.of(ffmpeg, || Some(Encoders::new(encoder_names(&say(ffmpeg, &["-encoders"], timeout)?)?)))
}

/// How long ffmpeg has to say what its https reader does: a first run can
/// wait for a virus scan, and no answer is taken for a no.
const TLS_TIMEOUT: Duration = Duration::from_secs(30);

static CHECKS: Answers<bool> = Answers::new();

/// Whether `ffmpeg` checks the certificate of each server it reads https
/// from, so that what it's given is known to be the site's. From version 9
/// on it does; before, it doesn't, and told to (`-tls_verify 1`) it still
/// doesn't for the servers a playlist names. So its own word is what counts:
/// what its https reader does unless told otherwise. Asked once per ffmpeg,
/// as `encoders` is; one that can't say is taken not to.
pub fn checks_certificates(ffmpeg: &Path) -> bool {
    let ask = || Some(verifies_tls(&say(ffmpeg, &["-h", "protocol=tls"], TLS_TIMEOUT)?));
    CHECKS.of(ffmpeg, ask).unwrap_or(false)
}

/// Whether `ffmpeg -h protocol=tls` has certificates checked by default. The
/// option's line ends `(default true)`, or, as a number, `(default 1)`.
fn verifies_tls(help: &str) -> bool {
    let line = help.lines().find(|l| l.split_whitespace().next() == Some("-tls_verify"));
    line.is_some_and(|l| ["(default true)", "(default 1)"].iter().any(|on| l.trim_end().ends_with(on)))
}

static PARTS: Answers<bool> = Answers::new();

/// Whether `ffmpeg` can read a part of a file as a file of its own (its
/// `subfile` protocol), which one built without it can't. Asked once per
/// ffmpeg, as `encoders` is; one that can't say is taken to, as nearly all
/// can: a no for an answer that came late would have a joined file counted
/// from its start, and that length kept (`local::counted`).
pub(crate) fn reads_parts(ffmpeg: &Path) -> bool {
    // (One given by its name alone is the PATH's.)
    let program = which::which(ffmpeg).unwrap_or_else(|_| ffmpeg.to_path_buf());
    PARTS.of(&program, || Some(has_subfile(&say(ffmpeg, &["-protocols"], ENCODERS_TIMEOUT)?))).unwrap_or(true)
}

/// Whether `subfile` is among what `ffmpeg -protocols` reads by: a name a
/// line after "Input:", up to "Output:".
fn has_subfile(listed: &str) -> bool {
    let read = listed.lines().map(str::trim).skip_while(|l| *l != "Input:").take_while(|l| *l != "Output:");
    read.into_iter().any(|name| name == "subfile")
}

/// Whether `ffmpeg` may read a site's streams, for the app whose own programs
/// are in `bin_dir`: VODscribe's own, which checks who it reads from, and
/// isn't asked, since no answer (a virus scan of it, just downloaded) would be
/// taken for a no; or another that says it does (`checks_certificates`).
pub fn may_read_links(bin_dir: Option<&Path>, ffmpeg: &Path) -> bool {
    bin_dir.is_some_and(|bin| own_ffmpeg(bin, ffmpeg)) || checks_certificates(ffmpeg)
}

/// The ffmpeg to read a site's streams with: `found` (by `find_ffmpeg`), if
/// it may (`may_read_links`); else VODscribe's own, downloaded now if it isn't
/// here yet, `coming` told how far that is (`deps::install_missing`): it's
/// over a hundred MB. Files are read with either.
pub fn ffmpeg_for_links(
    bin_dir: &Path,
    found: &Path,
    cancel: &AtomicBool,
    coming: &dyn Fn(Option<f64>),
) -> Result<PathBuf> {
    if may_read_links(Some(bin_dir), found) {
        return Ok(found.to_path_buf());
    }
    let dep = crate::deps::ffmpeg().context(UNCHECKED)?;
    crate::deps::install_missing(&dep, bin_dir, cancel, coming)
        .context("Couldn't get the ffmpeg that VODscribe downloads video with")
}

/// The message when the only ffmpeg here doesn't check who it reads from.
pub(crate) const UNCHECKED: &str = "The ffmpeg on this computer doesn't check that video comes from the site it \
     asked, so VODscribe won't download with it. Update it to version 9 or later.";

/// What the programs at each path answered to one question, each asked once
/// for the file that's there: one replaced since is asked again.
struct Answers<T>(std::sync::Mutex<Option<std::collections::HashMap<PathBuf, Answer<T>>>>);

/// One path's answer, for the program that was there then.
type Answer<T> = std::sync::Arc<std::sync::Mutex<Option<(FileVersion, T)>>>;

impl<T: Clone> Answers<T> {
    const fn new() -> Self {
        Answers(std::sync::Mutex::new(None))
    }

    /// `program`'s answer, by `ask` the first time. None, which isn't kept,
    /// if it can't say.
    fn of(&self, program: &Path, ask: impl FnOnce() -> Option<T>) -> Option<T> {
        let meta = fs::metadata(program).ok()?;
        let version = (meta.len(), meta.modified().ok());
        // Each path's answer behind its own lock, held while that program
        // answers: two asking of one ffmpeg at once (Settings and a cut) run
        // it once between them, and one that hangs holds up no other path.
        let asked = self.0.lock().unwrap().get_or_insert_default().entry(program.to_path_buf()).or_default().clone();
        let mut asked = asked.lock().unwrap();
        if let Some((was, answer)) = asked.as_ref()
            && *was == version
        {
            return Some(answer.clone());
        }
        let answer = ask()?;
        *asked = Some((version, answer.clone()));
        Some(answer)
    }

    #[cfg(any(test, feature = "testkit"))]
    fn forget(&self, program: &Path) {
        if let Some(answers) = self.0.lock().unwrap().as_mut() {
            answers.remove(program);
        }
    }
}

/// Forgets what the program at `path` answered, as a test puts another there:
/// their files may have the same size and time (`FileVersion`).
#[cfg(any(test, feature = "testkit"))]
pub(crate) fn forget_answers(path: &Path) {
    ENCODERS.forget(path);
    CHECKS.forget(path);
    PARTS.forget(path);
}

/// What `ffmpeg` writes when run with `args`, or None if it doesn't start,
/// fails, or isn't done within `timeout` (then it's stopped).
fn say(ffmpeg: &Path, args: &[&str], timeout: Duration) -> Option<String> {
    let mut cmd = command(ffmpeg);
    let out = output_within(cmd.arg("-hide_banner").args(args), timeout, &AtomicBool::new(false)).ok()??;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The names in `ffmpeg -encoders`' list: after its line of dashes, an
/// encoder a line, its flags and then its name. None without that line.
fn encoder_names(listed: &str) -> Option<std::collections::BTreeSet<String>> {
    let mut lines = listed.lines();
    lines.by_ref().find(|l| l.trim_start().starts_with("------"))?;
    Some(lines.filter_map(|l| l.split_whitespace().nth(1)).map(str::to_string).collect())
}

/// yt-dlp's release signing key (fingerprint AC0CBBE6848D6A873464AF4E57CF65933B5A7581),
/// from https://github.com/yt-dlp/yt-dlp/blob/master/public.key.
const YT_DLP_KEY: &str = include_str!("yt-dlp-signing-key.asc");
const YT_DLP_RELEASE: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";

/// Checks the release's signed checksum list and returns `asset`'s SHA-256.
fn signed_sha256(sums: &[u8], sig: &[u8], asset: &str) -> Result<String> {
    use pgp::composed::{Deserializable, DetachedSignature, SignedPublicKey};
    let (key, _) = SignedPublicKey::from_armor_single(YT_DLP_KEY.as_bytes())?;
    let sig = DetachedSignature::from_bytes(sig).context("read yt-dlp's checksum signature")?;
    sig.verify(&key, sums)
        .context("The video downloader couldn't be checked, so it wasn't installed. Try again later.")?;
    std::str::from_utf8(sums)?
        .lines()
        .find_map(|line| {
            let (hash, name) = line.split_once(char::is_whitespace)?;
            (name.trim_start_matches([' ', '*']) == asset).then(|| hash.to_ascii_lowercase())
        })
        .with_context(|| format!("yt-dlp's checksum list has no entry for {asset}"))
}

/// Checksum lists and their signatures are a few KB.
const SUMS_MAX_BYTES: u64 = 1 << 20;

/// Downloads the latest yt-dlp release into `bin_dir`, verified against the
/// release's checksum list, which must carry the yt-dlp signing key's signature.
/// One that doesn't run here, or is older than the one there, isn't installed
/// (`replace_yt_dlp`). Returns the binary's path and whether it changed. Its
/// steps are named like the GPU add-on's; its size isn't known until it arrives.
pub fn install_yt_dlp(
    bin_dir: &Path,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(Progress),
) -> Result<(PathBuf, bool)> {
    fs::create_dir_all(bin_dir)?;
    let asset = yt_dlp_asset()?;
    on_progress(Progress::step("Checking yt-dlp's release signature"));
    let sums = net::get_bytes(&format!("{YT_DLP_RELEASE}/SHA2-256SUMS"), SUMS_MAX_BYTES, cancel)?;
    let sig = net::get_bytes(&format!("{YT_DLP_RELEASE}/SHA2-256SUMS.sig"), SUMS_MAX_BYTES, cancel)?;
    let sha256 = signed_sha256(&sums, &sig, asset)?;

    let dest = managed_yt_dlp(bin_dir);
    if file_sha256(&dest).is_some_and(|h| h == sha256) {
        return Ok((dest, false));
    }
    let new = dest.with_extension("new");
    net::download_verified(&format!("{YT_DLP_RELEASE}/{asset}"), &new, None, &sha256, cancel, |n| {
        on_progress(Progress::file("Downloading yt-dlp", n, None))
    })?;
    on_progress(Progress::step("yt-dlp matches its signed SHA‑256 · installing"));
    let replaced = replace_yt_dlp(&new, &dest, cancel);
    // Nothing is left behind, whether it worked or not.
    let _ = fs::remove_file(&new);
    Ok((dest, replaced?))
}

/// Puts the yt-dlp at `new`, downloaded and checked, in place of the one at
/// `dest`, which stays if the new one doesn't run here, or is the older of
/// the two: the signed list doesn't say which release it's of, so an old one,
/// with a hole closed since, could be passed off as the latest (yt-dlp's own
/// update doesn't go back either). Whether it took its place.
fn replace_yt_dlp(new: &Path, dest: &Path, cancel: &AtomicBool) -> Result<bool> {
    let said = crate::deps::try_out(new, "The video downloader", "--version", cancel)?;
    let had = if dest.is_file() { version(dest, "--version", FIRST_RUN_TIMEOUT, cancel).ok() } else { None };
    if let (Some(new), Some(had)) = (version_numbers(&said), had.and_then(|had| version_numbers(&had)))
        && new < had
    {
        return Ok(false);
    }
    crate::deps::install_executable(new, dest)?;
    Ok(true)
}

fn file_sha256(path: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(fs::read(path).ok()?);
    Some(net::hex(&hasher.finalize()))
}

/// How long a program has to say its version when it may never have run here:
/// a moment, except that yt-dlp unpacks itself first, macOS checks a program
/// it hasn't seen, and so may an antivirus.
pub(crate) const FIRST_RUN_TIMEOUT: Duration = Duration::from_secs(120);

/// The version `program` says it is when run with `flag`: the first line it
/// writes. An error says why it doesn't: it can't start here, it fails, or it
/// goes `limit` without answering.
pub(crate) fn version(program: &Path, flag: &str, limit: Duration, cancel: &AtomicBool) -> Result<String> {
    let Some(out) = output_within(command(program).arg(flag), limit, cancel)? else {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(crate::Canceled.into());
        }
        bail!("it doesn't answer");
    };
    if !out.status.success() {
        let said = last_lines(&String::from_utf8_lossy(&out.stderr), 1);
        bail!("{}", if said.is_empty() { out.status.to_string() } else { said });
    }
    Ok(String::from_utf8_lossy(&out.stdout).lines().next().unwrap_or_default().trim().to_string())
}

/// The numbers of the version in what a program says of itself (`version`):
/// `2026.12.12`, `v20.19.2`, `deno 2.9.7 (stable, …)`. They compare as versions do.
fn version_numbers(said: &str) -> Option<Vec<u32>> {
    said.split_whitespace().find_map(|word| {
        let word = word.strip_prefix('v').unwrap_or(word);
        let numbers: Vec<u32> = word.split(['.', '-', '+']).map_while(|n| n.parse().ok()).collect();
        (numbers.len() > 1).then_some(numbers)
    })
}

/// Updates the managed yt-dlp the same verified way it was installed (rather
/// than with its own `-U`) and describes the result.
pub fn update_yt_dlp(bin_dir: &Path, on_progress: impl FnMut(Progress)) -> Result<String> {
    let never = AtomicBool::new(false);
    let (path, changed) = install_yt_dlp(bin_dir, &never, on_progress)?;
    let version = version(&path, "--version", FIRST_RUN_TIMEOUT, &never)
        .context("The video downloader doesn't run on this computer")?;
    Ok(if changed {
        format!("Updated yt-dlp to {version} · signature and SHA‑256 checked")
    } else {
        format!("yt-dlp {version} is up to date · signature and SHA‑256 checked")
    })
}

/// Reads a child's stream to the end on its own thread, so a chatty process
/// can't block on a full pipe; join the handle for the text.
pub fn drain(mut stream: impl std::io::Read + Send + 'static) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        // Bytes that aren't UTF-8 are replaced, as in `send_lines`: one of
        // them would otherwise lose the rest of the text.
        let mut bytes = Vec::new();
        let _ = stream.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

/// Sends each line of a child's stream down `tx` from its own thread, so the
/// reader can wait with a timeout (and notice a stop) instead of blocking.
pub fn send_lines(
    stream: impl std::io::Read + Send + 'static,
    tx: std::sync::mpsc::Sender<String>,
) -> std::thread::JoinHandle<()> {
    use std::io::BufRead;
    std::thread::spawn(move || {
        // Bytes that aren't UTF-8 (a program writing in Windows' code page) are
        // replaced rather than ending the stream.
        let mut reader = std::io::BufReader::new(stream);
        let mut buf = Vec::new();
        while matches!(reader.read_until(b'\n', &mut buf), Ok(n) if n > 0) {
            let line = String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']).to_string();
            buf.clear();
            if tx.send(line).is_err() {
                break;
            }
        }
    })
}

/// Whether ffmpeg, in what it `said`, couldn't read a file to its end, as when
/// a disk fails or goes away partway: it writes what it has and exits as if
/// that were all, so its exit alone doesn't say. The reason is in the system's
/// words, which on Windows are others, so any counts but the one for a damaged
/// file: that's read as far as it can be. Versions before 6.1 give the reason
/// after the file's name.
pub fn cut_off(said: &str) -> bool {
    let mut whys = said.lines().filter_map(|line| Some(line.split_once("Error during demuxing: ")?.1));
    said.contains("Input/output error") || whys.any(|why| why != "Invalid data found when processing input")
}

/// The last `n` non-blank lines of `text`, for error messages from a tool's log.
pub fn last_lines(text: &str, n: usize) -> String {
    let tail: Vec<&str> = text.lines().rev().filter(|l| !l.trim().is_empty()).take(n).collect();
    hide_home(&tail.into_iter().rev().collect::<Vec<_>>().join("\n"))
}

/// `text` (a tool's error lines, which name the files it was given) with
/// the home folder written `~`, as `shown` writes a path: where a path begins
/// with it, not in another's (`/home/anna`, `/mnt/disk/home/ann`).
pub fn hide_home(text: &str) -> String {
    let Some(home) = std::env::home_dir().filter(|h| !h.as_os_str().is_empty()) else { return text.into() };
    let home = home.display().to_string();
    let home = home.trim_end_matches(['/', '\\']);
    if home.is_empty() {
        return text.into();
    }
    // Windows tools may write it either way round.
    write_home(&write_home(text, home), &home.replace('\\', "/"))
}

/// `text` with `home` written `~` where it's neither the end of a longer path
/// nor the beginning of a longer name.
fn write_home(text: &str, home: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (at, _) in text.match_indices(home) {
        let after = text[at + home.len()..].trim_start_matches(['.', '-', '_']);
        let longer = text[..at].ends_with(|c: char| c.is_alphanumeric() || ".-_".contains(c))
            || after.starts_with(char::is_alphanumeric);
        if !longer {
            out.push_str(&text[from..at]);
            out.push('~');
            from = at + home.len();
        }
    }
    out + &text[from..]
}

/// A helper binary shipped next to the running executable, such as the worker.
pub fn sidecar(name: &str) -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let path = exe.parent().context("executable has no parent dir")?.join(format!("{name}{EXE}"));
    if !path.is_file() {
        bail!("{} is missing", shown(path));
    }
    Ok(path)
}

// What ffmpeg may use on a file it reads: every file is from somewhere else (a
// site, or whatever was added from the computer), and ffmpeg's rarely used
// demuxers and decoders are where its security bugs have been. The lists hold
// what the app's files use (local::MEDIA_TYPES, and what sites serve); a file
// needing anything else fails to open rather than reaching that code.

/// Containers (demuxer names).
pub const FFMPEG_FORMATS: &str = "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,avi,mpegts,flv,mp3,aac,wav,flac,ogg";
/// Audio decoders, for reading the sound (transcribing, and a file's details)
/// of what a site sends. A person's own file may use more (`OLD_RECORDERS`).
pub const FFMPEG_AUDIO: &str = "aac,aac_fixed,aac_latm,mp3,mp3float,mp2,mp2float,mp1,mp1float,opus,libopus,\
     vorbis,libvorbis,flac,alac,ac3,ac3_fixed,eac3,dca,truehd,mlp,pcm_s16le,pcm_s16be,pcm_s24le,pcm_s24be,\
     pcm_s32le,pcm_s32be,pcm_f32le,pcm_f32be,pcm_f64le,pcm_u8,pcm_alaw,pcm_mulaw";
/// Older recorders' audio decoders, for a person's own file alone
/// (`sound_decoders`): a WAV's compressed sound, and Speex in an Ogg file.
const OLD_RECORDERS: &str = "adpcm_ms,adpcm_ima_wav,gsm_ms,speex";
/// Picture decoders (and the JPEG encoder), for a thumbnail from a file's video.
pub const FFMPEG_PICTURE: &str = "h264,hevc,vp8,libvpx,vp9,libvpx-vp9,av1,libdav1d,libaom-av1,mpeg4,msmpeg4v3,\
     msmpeg4v2,mpeg2video,mpeg1video,mjpeg,png,theora,vc1,wmv3,prores,dnxhd";

/// The folders libraries keep their files in (`Paths::local`), for `is_sites`.
static LIBRARIES: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<PathBuf>>> =
    std::sync::LazyLock::new(Default::default);

/// A library keeps its files in `folder` from now on: what's there came from a
/// site (`is_sites`).
pub(crate) fn keeps_files_in(folder: &Path) {
    LIBRARIES.lock().unwrap().insert(folder.to_path_buf());
}

/// The files the app told this process are the person's own (`is_own`).
static OWN: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<PathBuf>>> =
    std::sync::LazyLock::new(Default::default);

/// The app says that `file` is the person's own, in a process of its own that
/// has no library to tell by: the transcription worker (`--own-file`).
pub fn is_own(file: &Path) {
    OWN.lock().unwrap().insert(file.to_path_buf());
}

/// Whether `input` came from a site: it's among a library's files, and not
/// one dropped from another app (`Home::received`), or is still downloading
/// (`served`). Any other is a file of the person's own. But where no library is
/// known there's no telling, and all do that aren't said not to (`is_own`).
pub(crate) fn is_sites(input: &Path) -> bool {
    if OWN.lock().unwrap().contains(input) {
        return false;
    }
    let libraries = LIBRARIES.lock().unwrap();
    let inside = input.ancestors().find(|dir| libraries.contains(*dir)).and_then(|dir| input.strip_prefix(dir).ok());
    let received = |inside: &Path| inside.ancestors().any(|dir| dir.ends_with("media/received"));
    served(input) || inside.map_or(libraries.is_empty(), |inside| !received(inside))
}

/// The audio decoders ffmpeg may use on `input`: `FFMPEG_AUDIO`, and on a
/// person's own file `OLD_RECORDERS` too.
pub fn sound_decoders(input: &Path) -> String {
    if is_sites(input) { FFMPEG_AUDIO.into() } else { format!("{FFMPEG_AUDIO},{OLD_RECORDERS}") }
}

/// The same, and the picture's (`FFMPEG_PICTURE`).
pub fn decoders(input: &Path) -> String {
    format!("{},{FFMPEG_PICTURE}", sound_decoders(input))
}

/// Limits the next input `-i` of an ffmpeg `cmd` to `FFMPEG_FORMATS`, the
/// `decoders` given, and files.
pub fn ffmpeg_allow<'a>(cmd: &'a mut Command, decoders: &str) -> &'a mut Command {
    cmd.args(["-format_whitelist", FFMPEG_FORMATS, "-codec_whitelist", decoders, "-protocol_whitelist", "file"])
}

/// `ffmpeg_allow` for an `input` that may be the app's own media server
/// rather than a file (`served`): then HTTP over TCP instead of files, and
/// never through the network's proxy, which can't reach it.
pub fn ffmpeg_allow_for<'a>(cmd: &'a mut Command, decoders: &str, input: &Path) -> &'a mut Command {
    let protocols = if served(input) { "http,tcp" } else { "file" };
    if served(input) {
        // In place of the environment's `http_proxy`.
        cmd.args(["-http_proxy", ""]);
    }
    cmd.args(["-format_whitelist", FFMPEG_FORMATS, "-codec_whitelist", decoders, "-protocol_whitelist", protocols])
}

/// Whether `input` is a URL of the app's media server on this computer (footage still
/// downloading is read through it: ffmpeg holding the file would stop its renaming on Windows).
pub fn served(input: &Path) -> bool {
    input.to_str().is_some_and(|s| s.starts_with("http://127.0.0.1:"))
}

/// Stops `child` and everything it started, and waits until they're gone, so
/// nothing writes after the caller cleans up. The managed yt-dlp unpacks
/// itself and runs as a child of a small launcher; killing only the launcher
/// left the downloader writing fragments for a second or more.
pub fn kill_tree(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        let group = child.id() as libc::pid_t;
        // SAFETY: plain syscalls on the process group `command` gave the child.
        unsafe { libc::killpg(group, libc::SIGKILL) };
        let _ = child.wait();
        // The group is gone once none of it is left to signal.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        // SAFETY: as above; signal 0 only asks whether any of it is left.
        while unsafe { libc::killpg(group, 0) } == 0 && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    #[cfg(windows)]
    {
        // taskkill /T stops the process and its descendants, and returns once
        // they're stopped. Windows' own, not whatever is first on the PATH.
        let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let _ = command(&Path::new(&windows).join(r"System32\taskkill.exe"))
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        let _ = child.kill();
        let _ = child.wait();
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// The processes `track`ed, by id: the long-running ones (downloads,
/// transcription, encodes, the player's decoders), stopped with what they
/// started when the app quits (`stop_tracked`).
static TRACKED: std::sync::Mutex<Registry> = std::sync::Mutex::new(Registry::new());

struct Registry {
    ids: Vec<u32>,
    /// Set by `stop_tracked`: what's tracked from then on is stopped at once.
    /// A process started as the app quits (spawned, not yet tracked, when
    /// `stop_tracked` ran, or started by a job after it) would otherwise run
    /// on after the app.
    stopping: bool,
}

impl Registry {
    const fn new() -> Self {
        Registry { ids: Vec::new(), stopping: false }
    }
}

/// A tracked process, untracked when dropped: held beside its `Child` (made
/// after it, so dropped first), till it's been waited for.
pub struct Tracked(Untrack);

/// What a `Tracked` takes out of its registry when it's dropped.
enum Untrack {
    /// A process, by its id.
    Process(&'static std::sync::Mutex<Registry>, u32),
    /// A run of a test's fake, by its number (`testkit::tools::track`).
    #[cfg(any(test, feature = "testkit"))]
    Fake(u64),
}

impl Tracked {
    /// The tracked run `run` of a test's fake.
    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn fake(run: u64) -> Self {
        Tracked(Untrack::Fake(run))
    }

    /// Whether `stop_tracked` stopped it: how it ended then says nothing of
    /// what it was doing. (Its status doesn't tell, on Windows.)
    pub fn stopped(&self) -> bool {
        match self.0 {
            Untrack::Process(registry, id) => !registry.lock().unwrap().ids.contains(&id),
            #[cfg(any(test, feature = "testkit"))]
            Untrack::Fake(run) => crate::testkit::tools::stopped(run),
        }
    }
}

/// Tracks `child` (made by `command`) until the returned guard is dropped.
/// On Windows it also ends with the app however that ends (`job`).
pub fn track(child: &std::process::Child) -> Tracked {
    #[cfg(windows)]
    if let Some(app) = &*job::APP {
        // (One that's over already can't be put in it.)
        let _ = app.add(child);
    }
    track_in(&TRACKED, child)
}

/// Windows' own way to end processes with the one that started them, which
/// nothing has to run for: an update's installer ends the app at once, with
/// none of its quit's work, and so do a crash and Task Manager. An encode
/// that ran on held its file, and the same one asked again at the next start
/// failed.
#[cfg(windows)]
mod job {
    use std::io::{Error, Result};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::sync::LazyLock;

    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
    };

    /// What the processes this one tracks are in, and what those start: the
    /// system closes it as this process ends, which ends them.
    pub(super) static APP: LazyLock<Option<Job>> = LazyLock::new(|| {
        Job::new().inspect_err(|e| eprintln!("What the app starts may outlive it, should it end at once: {e}")).ok()
    });

    /// Ends the processes in it once it's closed.
    pub(super) struct Job(OwnedHandle);

    impl Job {
        fn new() -> Result<Job> {
            // SAFETY: a plain call, with neither attributes nor a name.
            let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if handle.is_null() {
                return Err(Error::last_os_error());
            }
            // SAFETY: just made, and no one else's.
            let job = Job(unsafe { OwnedHandle::from_raw_handle(handle) });
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            // SAFETY: `limits` is what this kind of information is, of the
            // size given, and is only read.
            let set = unsafe {
                SetInformationJobObject(
                    job.0.as_raw_handle(),
                    JobObjectExtendedLimitInformation,
                    (&raw const limits).cast(),
                    size_of_val(&limits) as u32,
                )
            };
            if set == 0 { Err(Error::last_os_error()) } else { Ok(job) }
        }

        pub(super) fn add(&self, child: &std::process::Child) -> Result<()> {
            // SAFETY: a plain call; both handles are open while borrowed.
            let added = unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), child.as_raw_handle()) };
            if added == 0 { Err(Error::last_os_error()) } else { Ok(()) }
        }
    }
}

fn track_in(registry: &'static std::sync::Mutex<Registry>, child: &std::process::Child) -> Tracked {
    let stopping = {
        let mut tracked = registry.lock().unwrap();
        if !tracked.stopping {
            tracked.ids.push(child.id());
        }
        tracked.stopping
    };
    if stopping {
        stop_ids(&[child.id()]);
    }
    Tracked(Untrack::Process(registry, child.id()))
}

impl Drop for Tracked {
    fn drop(&mut self) {
        match self.0 {
            Untrack::Process(registry, id) => registry.lock().unwrap().ids.retain(|&i| i != id),
            #[cfg(any(test, feature = "testkit"))]
            Untrack::Fake(run) => crate::testkit::tools::untrack(run),
        }
    }
}

/// Stops every process tracked now, and what each started, and waits (a
/// little) till they're gone: for quitting, so no download or transcription
/// goes on after the app. Any tracked after it are stopped as they are.
pub fn stop_tracked() {
    stop_in(&TRACKED, |_| true, true)
}

/// Whether the app is quitting, and stops all it runs (`stop_tracked`): that
/// `program` failed then says nothing of it.
pub(crate) fn is_quitting(program: &Path) -> bool {
    #[cfg(any(test, feature = "testkit"))]
    if crate::testkit::tools::has_quit(program) {
        return true;
    }
    let _ = program;
    TRACKED.lock().unwrap().stopping
}

/// `stop_tracked` for the tracked processes `which` picks (a test stops only
/// its own, as others run beside it); `for_good`: and every one tracked after.
fn stop_in(registry: &std::sync::Mutex<Registry>, which: impl Fn(u32) -> bool, for_good: bool) {
    // Under one lock with `track`'s: each process is either taken here or
    // tracked after `stopping` is set, and so stopped there.
    let ids: Vec<u32> = {
        let mut tracked = registry.lock().unwrap();
        tracked.stopping |= for_good;
        let (ids, kept) = tracked.ids.drain(..).partition(|&id| which(id));
        tracked.ids = kept;
        ids
    };
    stop_ids(&ids);
}

/// Stops processes `ids` (each tracked, so leading its own group on Unix) and
/// what they started, and waits a little till they're gone.
fn stop_ids(ids: &[u32]) {
    #[cfg(unix)]
    {
        // Each leads its own process group (`command`).
        for &id in ids {
            // SAFETY: plain syscalls on a process group of ours.
            unsafe { libc::killpg(id as libc::pid_t, libc::SIGKILL) };
        }
        let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while ids.iter().any(|&id| group_left(id)) && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    #[cfg(windows)]
    {
        let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let mut kill = command(&Path::new(&windows).join(r"System32\taskkill.exe"));
        kill.args(["/T", "/F"]);
        for id in ids {
            kill.args(["/PID", &id.to_string()]);
        }
        if !ids.is_empty() {
            let _ = kill.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
        }
    }
}

/// Ends this process, and what it started (`stop_tracked`), once its stdin
/// closes: for a sidecar whose stdin is a pipe from the app, which closes
/// however the app ends, a crash or a kill included.
pub fn exit_when_stdin_closes() {
    std::thread::spawn(|| {
        let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
        stop_tracked();
        // At once, without the libraries' exit handlers, which would run
        // while the other threads are still at work in them.
        #[cfg(unix)]
        // SAFETY: ends the process; nothing after it runs.
        unsafe {
            libc::_exit(1)
        };
        #[cfg(not(unix))]
        std::process::exit(1);
    });
}

/// A `Command` that doesn't flash a console window on Windows.
/// Runs in the program's own directory rather than wherever the app was launched
/// from, so nothing in an untrusted working dir (configs, DLLs) gets picked up.
/// On Unix it leads a process group of its own, so `kill_tree` stops everything
/// it starts.
pub fn command(program: &Path) -> Command {
    let mut cmd = Command::new(program);
    if let Some(dir) = program.parent().filter(|d| d.is_dir()) {
        cmd.current_dir(dir);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    // The ffmpeg downloaded for macOS reads https with OpenSSL, which doesn't
    // know the system's certificates: every site's stream failed to verify
    // ("certificate verify failed"). macOS keeps them in a file too, which
    // OpenSSL is pointed at (and yt-dlp, whose ffmpeg inherits it).
    #[cfg(target_os = "macos")]
    if std::env::var_os("SSL_CERT_FILE").is_none() && Path::new(MAC_CERTIFICATES).is_file() {
        cmd.env("SSL_CERT_FILE", MAC_CERTIFICATES);
    }
    cmd
}

/// Where macOS keeps the certificates it trusts, as a file.
#[cfg(target_os = "macos")]
const MAC_CERTIFICATES: &str = "/etc/ssl/cert.pem";

/// Whether any of process group `id`, led by our child `id` and sent
/// SIGKILL, is left. Not once its leader has ended: the rest of the group
/// had the signal with it, and the leader stays a zombie till its owner
/// waits for it, which as the app quits may never be (the player's decoder,
/// whose player isn't dropped). Waiting for that zombie held every quit with
/// a file open up for the whole two seconds.
#[cfg(unix)]
fn group_left(id: u32) -> bool {
    // SAFETY: signal 0 only asks whether any of the group is left.
    if unsafe { libc::killpg(id as libc::pid_t, 0) } != 0 {
        return false;
    }
    // SAFETY: a zeroed siginfo_t is valid to write into; WNOWAIT leaves the
    // child to be waited for (reaped) by its owner, as before.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let found = unsafe {
        libc::waitid(libc::P_PID, id as libc::id_t, &mut info, libc::WEXITED | libc::WNOHANG | libc::WNOWAIT)
    };
    // SAFETY: filled in by waitid (zero when the child hasn't ended).
    !(found == 0 && unsafe { info.si_pid() } == id as libc::pid_t)
}

/// A program the app started (`spawn`): the process, or in a test build a
/// fake that answers as the program does (`testkit::tools`). Its pipes are
/// taken as a `std::process::Child`'s are.
pub struct Child {
    pub stdin: Option<Box<dyn std::io::Write + Send>>,
    pub stdout: Option<Box<dyn std::io::Read + Send>>,
    pub stderr: Option<Box<dyn std::io::Read + Send>>,
    process: Box<dyn Running>,
}

/// What `Child` asks of what's running: the process, or a test's fake.
pub(crate) trait Running: Send {
    fn wait(&mut self) -> std::io::Result<std::process::ExitStatus>;
    fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>>;
    /// Stops it and all it started, and waits till they're gone (`kill_tree`).
    fn kill_tree(&mut self);
    /// `track`; for a test's fake, tracked as the test's own
    /// (`testkit::tools::stop_tracked_in`).
    fn track(&self) -> Option<Tracked>;
}

impl Running for std::process::Child {
    fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        std::process::Child::wait(self)
    }
    fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        std::process::Child::try_wait(self)
    }
    fn kill_tree(&mut self) {
        kill_tree(self)
    }
    fn track(&self) -> Option<Tracked> {
        Some(track(self))
    }
}

impl Child {
    pub(crate) fn new(
        stdin: Option<Box<dyn std::io::Write + Send>>,
        stdout: Option<Box<dyn std::io::Read + Send>>,
        stderr: Option<Box<dyn std::io::Read + Send>>,
        process: Box<dyn Running>,
    ) -> Self {
        Self { stdin, stdout, stderr, process }
    }

    /// As `std::process::Child::wait`, which closes its stdin first.
    pub fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        self.stdin = None;
        self.process.wait()
    }

    pub fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        self.process.try_wait()
    }

    /// `kill_tree` for this program.
    pub fn kill_tree(&mut self) {
        self.process.kill_tree()
    }

    /// `kill_tree` for one that may be past stopping, waited for `limit` at
    /// most. No signal reaches a program waiting in a driver (a graphics
    /// card that stopped answering) or on a drive that's gone, till that lets
    /// it go: it's then left to a thread of its own, which is returned and
    /// ends with it.
    pub(crate) fn kill_within(mut self, limit: Duration) -> Option<std::thread::JoinHandle<()>> {
        let (running, ended) = std::sync::mpsc::channel::<()>();
        let killer = std::thread::spawn(move || {
            self.kill_tree();
            drop(running);
        });
        let left = ended.recv_timeout(limit) == Err(std::sync::mpsc::RecvTimeoutError::Timeout);
        left.then_some(killer)
    }

    /// `track` for this program, until the guard is dropped.
    pub fn track(&self) -> Option<Tracked> {
        self.process.track()
    }
}

/// Starts `cmd` (made by `command`), its pipes as `cmd` sets them. In a test
/// build, a program a test has faked (`testkit::tools::fake`) runs as that
/// fake instead.
pub fn spawn(cmd: &mut Command) -> std::io::Result<Child> {
    #[cfg(any(test, feature = "testkit"))]
    if let Some(child) = crate::testkit::tools::spawn(cmd) {
        return child;
    }
    let mut child = once_there(cmd, Command::spawn)?;
    let stdin = child.stdin.take().map(|p| Box::new(p) as Box<dyn std::io::Write + Send>);
    let stdout = child.stdout.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>);
    let stderr = child.stderr.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>);
    Ok(Child::new(stdin, stdout, stderr, Box::new(child)))
}

/// `cmd.output()`, or a faked program's (`spawn`).
pub fn output(cmd: &mut Command) -> std::io::Result<std::process::Output> {
    #[cfg(any(test, feature = "testkit"))]
    if let Some(output) = crate::testkit::tools::output(cmd) {
        return output;
    }
    once_there(cmd, Command::output)
}

/// `cmd` run by `run`; once more if its program wasn't there and now is, as
/// it was being replaced since it was found (`deps::is_there`).
fn once_there<T>(cmd: &mut Command, run: fn(&mut Command) -> std::io::Result<T>) -> std::io::Result<T> {
    match run(cmd) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && crate::deps::is_there(Path::new(cmd.get_program())) => {
            run(cmd)
        }
        ran => ran,
    }
}

/// Programs `output_within` stopped that haven't ended, by path, each with
/// the thread waiting for it (`Child::kill_within`).
static STUCK: std::sync::Mutex<Vec<(PathBuf, std::thread::JoinHandle<()>)>> = std::sync::Mutex::new(Vec::new());

/// Whether a run of `program` that `output_within` stopped still hasn't
/// ended: another would only get stuck beside it.
pub(crate) fn is_stuck(program: &Path) -> bool {
    let mut stuck = STUCK.lock().unwrap();
    stuck.retain(|(_, ending)| !ending.is_finished());
    stuck.iter().any(|(path, _)| path == program)
}

/// `output` of a program that may never answer: None when it isn't done
/// within `limit`, or once `cancel` is set. It's stopped then, and not waited
/// for if it can't be (`is_stuck`).
pub(crate) fn output_within(
    cmd: &mut Command,
    limit: Duration,
    cancel: &AtomicBool,
) -> std::io::Result<Option<std::process::Output>> {
    use std::process::Stdio;
    /// How often it's asked whether it's done.
    const POLL: Duration = Duration::from_millis(10);
    let read = |stream: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stream.map(|mut s| s.read_to_end(&mut bytes));
            bytes
        })
    };
    let program = PathBuf::from(cmd.get_program());
    let mut child = spawn(cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()))?;
    let _tracked = child.track();
    child.stdin = None;
    let (stdout, stderr) = (read(child.stdout.take()), read(child.stderr.take()));
    // Counted wait by wait, each by the clock: a busy Mac can take five times
    // as long over one. Not by one clock for all, which on Windows goes on
    // while the computer sleeps: a sleep counts as a second.
    let mut waited = Duration::ZERO;
    let status = loop {
        // Asked first: given up, its answer isn't wanted, also if it has one by now.
        let canceled = cancel.load(std::sync::atomic::Ordering::Relaxed);
        if !canceled && let Some(status) = child.try_wait()? {
            break status;
        }
        if canceled || waited >= limit {
            if let Some(ending) = child.kill_within(limit.min(Duration::from_secs(1))) {
                STUCK.lock().unwrap().push((program, ending));
            }
            return Ok(None);
        }
        let from = std::time::Instant::now();
        std::thread::sleep(POLL);
        waited += from.elapsed().min(Duration::from_secs(1));
    };
    let (stdout, stderr) = (stdout.join().unwrap_or_default(), stderr.join().unwrap_or_default());
    Ok(Some(std::process::Output { status, stdout, stderr }))
}

/// How long `program` may go without answering before it's taken to hang:
/// `limit`, or in a test build what a test gave it
/// (`testkit::tools::limit_for`).
pub(crate) fn limit_of(program: &Path, limit: Duration) -> Duration {
    #[cfg(any(test, feature = "testkit"))]
    if let Some(limit) = crate::testkit::tools::limit_of(program) {
        return limit;
    }
    let _ = program;
    limit
}

/// `cmd.status()`, or a faked program's (`spawn`).
pub fn status(cmd: &mut Command) -> std::io::Result<std::process::ExitStatus> {
    #[cfg(any(test, feature = "testkit"))]
    if let Some(output) = crate::testkit::tools::output(cmd) {
        return output.map(|o| o.status);
    }
    cmd.status()
}

/// Runs ffmpeg's `cmd`, which writes to `part` and was given `-progress
/// pipe:1`, reporting how far it is through `length` seconds of output from 0
/// to 1; once done, `part` becomes `out` (so `out` is never half written).
/// Whatever file is at `part` is taken away first, so a link there, a hard
/// one too, is never written through. A file ffmpeg couldn't read to the end
/// is an error too (`cut_off`): what it made is short.
/// `what` says what it was making, for its error.
pub fn encode(
    mut cmd: Command,
    part: &Path,
    out: &Path,
    length: f64,
    cancel: &AtomicBool,
    mut progress: impl FnMut(f64),
    what: &str,
) -> Result<()> {
    use std::process::Stdio;
    use std::sync::atomic::Ordering;
    use std::sync::mpsc;
    crate::fresh::remove(part)?;
    let mut child =
        spawn(cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped())).context("start ffmpeg")?;
    let _tracked = child.track();
    let errors = drain(child.stderr.take().context("ffmpeg's errors")?);
    let (tx, lines) = mpsc::channel();
    send_lines(child.stdout.take().context("ffmpeg's progress")?, tx);
    let mut canceled = false;
    // It can say nothing for seconds: at the end of a long video it writes the
    // whole file again to put its index at the start.
    loop {
        let line = match lines.recv_timeout(STOP_POLL) {
            Ok(line) => line,
            Err(mpsc::RecvTimeoutError::Timeout) => String::new(),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        if cancel.load(Ordering::Relaxed) {
            canceled = true;
            child.kill_tree();
            break;
        }
        if let Some(us) = line.strip_prefix("out_time_us=").and_then(|v| v.trim().parse::<f64>().ok()) {
            progress((us / 1e6 / length).clamp(0.0, 1.0));
        }
    }
    let status = child.wait()?;
    let errors = errors.join().unwrap_or_default();
    if canceled {
        let _ = fs::remove_file(part);
        return Err(crate::Canceled.into());
    }
    if !status.success() {
        let _ = fs::remove_file(part);
        bail!("ffmpeg couldn't make {what}: {}", last_lines(errors.trim(), 3));
    }
    if cut_off(&errors) {
        let _ = fs::remove_file(part);
        eprintln!("ffmpeg: {}", last_lines(&errors, 3));
        bail!("ffmpeg couldn't read all of what {what} is made of. Check the drive it's on, then try again.");
    }
    fs::rename(part, out)?;
    progress(1.0);
    Ok(())
}

/// `path` for a message a person may paste into an issue: the home folder,
/// whose name is often theirs, written `~`.
pub fn shown(path: impl AsRef<Path>) -> String {
    let path = path.as_ref();
    let rest = std::env::home_dir().filter(|h| !h.as_os_str().is_empty()).and_then(|h| path.strip_prefix(h).ok());
    match rest {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => Path::new("~").join(rest).display().to_string(),
        None => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests;
