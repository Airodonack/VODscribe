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
//! What ffmpeg says was tried with versions 7.1 and 9.0 on Linux, and read in
//! its source for the rest. Its `-xerror` isn't used instead: it lets pieces
//! that couldn't be opened pass, and refuses streams that play, as one joined
//! from two broadcasts.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// More options for the ffmpeg fetching a section: to say what goes wrong.
/// yt-dlp, quiet itself (`--print`), begins with `-loglevel quiet`, and the
/// later one counts.
pub(super) const OPTIONS: &str = "-loglevel warning";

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
    /// (404, 410); None if it said nothing of the site.
    gone: Option<bool>,
    /// It couldn't open the stream, so nothing came in.
    shut_out: bool,
    /// The last thing it said was that one broke.
    breaking: bool,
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
            let gone = said.starts_with("HTTP error 404") || said.starts_with("HTTP error 410");
            self.gone = Some(gone && self.gone != Some(false));
        }
        self.breaking = breaks(said);
        self.broken += u32::from(self.breaking);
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

    /// What's missing of the section of `length` seconds in `file`; None if
    /// it's all there, as far as can be told.
    pub fn missing(self, file: &Path, length: f64) -> Option<Missing> {
        let written = crate::mkv::written(file);
        let short = written.is_some_and(|written| super::is_short(written, length));
        let (broke, gone) = (self.broken > 0, self.gone == Some(true));
        let missing = Missing { past: self.past, broke, gone, written, short };
        (missing.short || missing.broke || !missing.past.is_empty()).then_some(missing)
    }
}

/// What a section that came in lacks.
#[derive(Debug)]
pub(super) struct Missing {
    past: BTreeSet<String>,
    broke: bool,
    /// What it lacks isn't there, by what the site said (`Heard::gone`).
    gone: bool,
    /// How far it goes, in seconds, if that can be read.
    written: Option<f64>,
    short: bool,
}

impl Missing {
    /// Whether that's how the site has it, `before` being what the download
    /// before this one lacked: the same again, and a piece in the middle or
    /// an end that comes early, not a download that broke off. Where ffmpeg
    /// asked for more after that end, the site must have said there's none.
    pub fn is_the_sites(&self, before: &Missing) -> bool {
        let as_long = match (self.written, before.written) {
            (Some(now), Some(then)) => (now - then).abs() <= 1.0,
            (now, then) => now == then,
        };
        let ends = !self.short || self.past.is_empty() || self.gone;
        !self.broke && as_long && self.past == before.past && ends
    }
}

#[cfg(test)]
mod tests;
