//! Whether a section ffmpeg fetched is all of it. Where the site or the
//! connection fails partway, ffmpeg goes past the pieces it can't get, or
//! stops there, and ends well either way, so yt-dlp does too. A section can
//! then be short, or as long as it should be with a hole in it, everything
//! after the hole early by its length (ffmpeg reads on past the end asked
//! for to fill it up). Only ffmpeg's own words tell of a hole (`Heard`),
//! which yt-dlp silences unless told otherwise (`OPTIONS`).
//!
//! A section missing some is downloaded again. Missing the same a second
//! time, it's what the site has (`Missing::is_the_sites`): a VOD that ends
//! before its site says so, or a piece the site hasn't got.
//!
//! ffmpeg waits for a site that says nothing for good, and one section
//! downloading holds up all others, so it's given a limit (`OPTIONS`), and
//! stopped once nothing more comes in for a while (`Coming`), or a connection
//! broke with a piece coming in, after which the rest is no use
//! (`Heard::broke_off`).
//!
//! What ffmpeg says was tried with versions 7.1 and 9.0 on Linux, and read in
//! its source for the rest. Its `-xerror` isn't used instead: it lets pieces
//! that couldn't be opened pass, and refuses streams that play, as one joined
//! from two broadcasts.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::{Duration, Instant};

/// More options for the ffmpeg fetching a section: to say what goes wrong
/// (yt-dlp, quiet itself (`--print`), begins with `-loglevel quiet`, and the
/// later one counts), and to wait at most half a minute (in microseconds)
/// for the site to answer or go on.
pub(super) const OPTIONS: &str = "-loglevel warning -rw_timeout 30000000";

/// How long a section's download may go on failing with nothing more in.
/// Where the network's gone, ffmpeg asks for one piece after another, half a
/// minute each, which for a video of hours is hours.
const PATIENCE: Duration = Duration::from_secs(60);

/// How long after a connection broke ffmpeg may still say that nothing was
/// lost by it. It does so at once.
const MOMENT: Duration = Duration::from_secs(2);

/// What a line of ffmpeg's says, without the part of it that says it
/// (`[hls @ 0x55e8b99705c0] `); None if it isn't one of its lines, or only
/// says at the end that it failed.
pub(super) fn said(line: &str) -> Option<&str> {
    // The second with the stream's address, which is no one else's to read.
    if ["    Last message repeated ", "Error opening input file "].iter().any(|own| line.starts_with(own)) {
        return Some(line.trim_start());
    }
    let (who, said) = line.strip_prefix('[')?.split_once("] ")?;
    who.contains(" @ ").then_some(said)
}

/// Whether ffmpeg says by `said` that a connection broke. Its https reader
/// says why with OpenSSL and GnuTLS, but not with Windows' own.
fn breaks(said: &str) -> bool {
    match said.strip_prefix("IO error: ") {
        // The server closed it, or had: what that cut off is said besides.
        Some(why) => !matches!(why, "End of file" | "Broken pipe"),
        None => matches!(said, "Unable to read from socket" | "Writing encrypted data to socket failed"),
    }
}

/// What ffmpeg said, as it fetched a section, of what it couldn't get.
#[derive(Default)]
pub(super) struct Heard {
    /// What it went past, by a name that's the same the next time.
    past: BTreeSet<String>,
    /// How often it said of a piece that it couldn't open it.
    unopened: BTreeMap<String, u32>,
    /// How many connections broke with a piece coming in, which it says no
    /// more of.
    broken: u32,
    /// Whether all it couldn't get isn't there, as the site said each time
    /// (404, 410, or 403: `refused`); None if it said nothing of the site.
    gone: Option<bool>,
    /// The site refused some (403): a few answer so for what they haven't
    /// got, and all do once the addresses have run out.
    refused: bool,
    /// It couldn't open the stream, so nothing came in.
    shut_out: bool,
    /// Since when it's known that one broke (`broke_off`).
    since: Option<Instant>,
    /// The last thing it said was that one broke.
    breaking: bool,
    /// The last it said of why the site or the connection failed: what a
    /// section fails for, of which yt-dlp says only that ffmpeg did.
    pub why: Option<String>,
}

impl Heard {
    pub fn hear(&mut self, said: &str) {
        if let Some(times) = said.strip_prefix("Last message repeated ") {
            let times = times.split(' ').next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
            self.broken += if self.breaking { times } else { 0 };
            return;
        }
        self.shut_out |= said.starts_with("Error opening input");
        let fails = ["HTTP error ", "Connection to ", "Failed to resolve ", "Stream ends prematurely at "];
        if fails.iter().any(|fails| said.starts_with(fails)) {
            let gone = ["HTTP error 404", "HTTP error 410", "HTTP error 403"].iter().any(|gone| said.starts_with(gone));
            self.gone = Some(gone && self.gone != Some(false));
            self.refused |= said.starts_with("HTTP error 403");
        }
        self.breaking = breaks(said);
        self.broken += u32::from(self.breaking);
        if self.breaking {
            self.why = Some("Connection reset".into());
        } else if ["HTTP error ", "Connection to ", "Failed to resolve "].iter().any(|why| said.starts_with(why)) {
            self.why = Some(said.into());
        }
        if let Some(piece) = said.strip_suffix(" failed too many times, skipping") {
            self.past.insert(piece.trim_start_matches("Segment ").into());
        } else if let Some(piece) = said.strip_prefix("Failed to open segment ").filter(|p| p.contains(" of playlist "))
        {
            // Also said of the piece after the one it's reading, which it
            // opens ahead, and again only if it then can't open it either.
            // Versions before 6.1 say no more of a piece they go past.
            let times = self.unopened.entry(piece.into()).or_default();
            *times += 1;
            if *times == 2 {
                self.past.insert(piece.into());
            }
        } else if said.starts_with("Stream ends prematurely at ")
            || said.starts_with("Failed to open an initialization section")
        {
            self.past.insert(said.into());
        } else if said.starts_with("keepalive request failed ") {
            // Asking for a piece on the connection the one before came by,
            // which the server has closed since: it asks on a new one, and
            // nothing's lost. Unless that connection broke before, as that
            // piece came: then asking fails for another reason, or is a break
            // of its own.
            let closed = ["Broken pipe", "Input/output error", "End of file"];
            if !closed.iter().any(|why| said.contains(&format!("with error: '{why}'"))) {
                self.broken = self.broken.saturating_sub(1);
                self.why = None;
            }
        }
    }

    /// Whether what came in broke off partway through a piece. ffmpeg can end
    /// with an error then, where it was in the middle of a frame of sound. Not
    /// a connection that couldn't be made, which is for the caller to try.
    pub fn cut_off(&self) -> bool {
        let ends = || self.past.iter().any(|past| past.starts_with("Stream ends prematurely at "));
        !self.shut_out && (self.broken > 0 || ends())
    }

    /// Whether, as of `now`, a connection broke with a piece coming in, so
    /// this section won't be used, however much more comes.
    pub fn broke_off(&mut self, now: Instant) -> bool {
        if self.broken == 0 || self.shut_out {
            self.since = None;
            return false;
        }
        now.duration_since(*self.since.get_or_insert(now)) >= MOMENT
    }

    /// What's missing of the section of `length` seconds in `file`; None if
    /// it's all there, as far as can be told.
    pub fn missing(self, file: &Path, length: f64) -> Option<Missing> {
        let written = crate::mkv::written(file);
        let short = written.is_some_and(|written| super::is_short(written, length));
        let (broke, gone) = (self.broken > 0, self.gone == Some(true));
        let missing = Missing { past: self.past, broke, gone, refused: self.refused, written, short };
        (missing.short || missing.broke || !missing.past.is_empty()).then_some(missing)
    }
}

/// How much of a section had come in when it last failed to get more, and
/// since when it hasn't got any.
pub(super) struct Coming {
    bytes: u64,
    since: Instant,
}

impl Coming {
    pub fn new(now: Instant) -> Self {
        Coming { bytes: 0, since: now }
    }

    /// ffmpeg `said` this at `now`, with `bytes` of the section in: whether
    /// it's been failing to get more for too long.
    pub fn stalls(&mut self, said: &str, now: Instant, bytes: impl FnOnce() -> u64) -> bool {
        let fails = ["Failed to open segment ", "Connection to ", "Failed to resolve hostname "];
        if !breaks(said) && !fails.iter().any(|fails| said.starts_with(fails)) {
            return false;
        }
        let bytes = bytes();
        if bytes != self.bytes {
            *self = Coming { bytes, since: now };
        }
        now.duration_since(self.since) >= PATIENCE
    }
}

/// What a section that came in lacks.
#[derive(Debug)]
pub(super) struct Missing {
    past: BTreeSet<String>,
    broke: bool,
    /// What it lacks isn't there, by what the site said (`Heard::gone`).
    gone: bool,
    /// The site refused some of it (`Heard::refused`).
    refused: bool,
    /// How far it goes, in seconds, if that can be read.
    written: Option<f64>,
    short: bool,
}

impl Missing {
    /// Whether that's how the site has it, `before` being what the download
    /// before this one lacked: the same again, and a piece in the middle or
    /// an end that comes early, not a download that broke off. Where ffmpeg
    /// asked for more after that end, the site must have said there's none; if
    /// it refused it, that says so only with addresses looked up just now
    /// (`fresh`).
    pub fn is_the_sites(&self, before: &Missing, fresh: bool) -> bool {
        let as_long = match (self.written, before.written) {
            (Some(now), Some(then)) => (now - then).abs() <= 1.0,
            (now, then) => now == then,
        };
        let ends = !self.short || self.past.is_empty() || (self.gone && (fresh || !self.refused));
        !self.broke && as_long && self.past == before.past && ends
    }
}

#[cfg(test)]
mod tests;
