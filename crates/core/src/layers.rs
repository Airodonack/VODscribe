//! Timeline layers: saved chat searches drawn over the chat activity beside a
//! transcript, each in its own color, with the messages they match highlighted
//! in chat. A layer is a list of terms (words, phrases or emote names), for
//! every channel or just one (emotes are often a channel's own). Alongside
//! them, built-in toggles for chat events (subs, gifts, tips; see `chat::Kind`),
//! and for whose chapters and highlights are shown (`MarkSources`).

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::chat::Kind;

/// What `layers.json` holds.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Timeline {
    pub layers: Vec<Layer>,
    /// The chat events drawn on the timeline (never `Kind::Message`).
    #[serde(default)]
    pub events: Vec<Kind>,
    /// Whose chapters and highlights are shown, on the timeline and beside it.
    #[serde(default)]
    pub marks: MarkSources,
}

/// Whose chapters and highlights are shown: the user's own, those an
/// annotations import brought (`annotations::SOURCE`). Both, at first.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct MarkSources {
    pub user: bool,
    pub imported: bool,
}

impl Default for MarkSources {
    fn default() -> Self {
        Self { user: true, imported: true }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Layer {
    /// Stable within the file; the UI makes them.
    pub id: String,
    pub name: String,
    /// `#rrggbb`.
    pub color: String,
    pub terms: Vec<Term>,
    /// Drawn on the timeline (the UI shows a few at once).
    pub visible: bool,
    /// Only for this channel's VODs; `None` for every channel.
    pub channel: Option<Channel>,
}

/// A term, shown as a pill: a word, a phrase, or an emote's name. Matched as
/// search matches words, so only letters and digits count (not emoji).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Term {
    pub text: String,
    /// The emote's image, when the term was added as one (see `emotes`).
    pub emote: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Channel {
    pub platform: String,
    pub channel: String,
}

fn layer(id: &str, name: &str, color: &str, terms: &[&str], visible: bool) -> Layer {
    Layer {
        id: id.into(),
        name: name.into(),
        color: color.into(),
        terms: terms.iter().map(|t| Term { text: (*t).into(), emote: None }).collect(),
        visible,
        channel: None,
    }
}

/// The layers a new library starts with, to edit or delete.
pub fn defaults() -> Vec<Layer> {
    vec![
        layer("laughter", "Laughter", "#f59e0b", &["KEKW", "LUL", "OMEGALUL", "LMAO", "LOL", "ICANT"], true),
        layer("hype", "Hype", "#ec4899", &["Pog", "PogChamp", "POGGERS", "PogU", "W"], false),
        layer("clip", "Clip it", "#ef4444", &["clip", "clipped", "clip it"], false),
    ]
}

/// The saved timeline, or the default layers (and no events) if there's none
/// yet. Reads the plain list of layers the file held before event toggles
/// too, and leaves out the event kinds a later version added (`parse`).
///
/// A file that isn't layers (damaged, cut short) is set aside, as the
/// settings file is (`settings::set_aside`), so the next change doesn't save
/// the default layers over it; `taken_aside` says where it went. One that
/// can't be read just now (locked by another program, a disk or network
/// error), or set aside, may be whole: that's an error, never the default
/// layers, which the page would then save over it.
pub fn load(path: &Path) -> Result<Timeline> {
    let bytes = match fs::read(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(of(defaults())),
        read => read.context(UNREAD)?,
    };
    let why = match parse(&bytes) {
        Ok((timeline, _)) => return Ok(timeline),
        Err(e) => e.to_string(),
    };
    match crate::settings::set_aside(path, "layers", Some(&bytes), &why).context(UNREAD)? {
        Some(_) => Ok(of(defaults())),
        // Not what was read any more: another load set it aside, or a save
        // replaced it.
        None => load(path),
    }
}

/// What the page says of layers it couldn't be given, before the reason.
const UNREAD: &str = "Your timeline layers can't be read";

/// The timeline in `bytes`, or the plain list of layers there; and the event
/// kinds left out of it, as this version doesn't know them. That's how a
/// later version's file is told from a damaged one: its layers read, and only
/// a kind is new.
fn parse(bytes: &[u8]) -> serde_json::Result<(Timeline, Vec<Value>)> {
    let mut file: Value = serde_json::from_slice(bytes)?;
    if file.is_array() {
        return Ok((of(serde_json::from_value(file)?), Vec::new()));
    }
    let mut unknown = Vec::new();
    if let Some(Value::Array(events)) = file.get_mut("events") {
        events.retain(|kind| {
            let known = Kind::deserialize(kind).is_ok();
            if !known {
                unknown.push(kind.clone());
            }
            known
        });
    }
    Ok((serde_json::from_value(file)?, unknown))
}

/// A timeline of `layers`, the rest as it is at first.
fn of(layers: Vec<Layer>) -> Timeline {
    Timeline { layers, events: Vec::new(), marks: MarkSources::default() }
}

/// Where the layers' file at `path` was set aside as unreadable (`load`)
/// since this was last asked, for the user to be told once.
pub fn taken_aside(path: &Path) -> Option<PathBuf> {
    crate::settings::taken_aside(path)
}

/// Writes `timeline` over the file at `path`, keeping the event kinds `load`
/// left out of it for the version that wrote them. A file that can't be read
/// isn't written over.
pub fn save(path: &Path, timeline: &Timeline) -> Result<()> {
    let _turn = crate::settings::turn();
    let unknown = match fs::read(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
        read => parse(&read.context(UNREAD)?).map(|(_, unknown)| unknown).unwrap_or_default(),
    };
    let text = if unknown.is_empty() {
        serde_json::to_string_pretty(timeline)?
    } else {
        let mut file = serde_json::to_value(timeline)?;
        if let Some(Value::Array(events)) = file.get_mut("events") {
            events.extend(unknown);
        }
        serde_json::to_string_pretty(&file)?
    };
    let tmp = path.with_extension("tmp");
    crate::fresh::write(&tmp, text)?;
    fs::rename(tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests;
