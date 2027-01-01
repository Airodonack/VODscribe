//! Timeline layers: saved chat searches drawn over the chat activity beside a
//! transcript, each in its own color, with the messages they match highlighted
//! in chat. A layer is a list of terms (words, phrases or emote names), for
//! every channel or just one (emotes are often a channel's own). Alongside
//! them, built-in toggles for chat events (subs, gifts, tips; see `chat::Kind`),
//! and for whose chapters and highlights are shown (`MarkSources`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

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
/// settings file is (`settings::read_or_set_aside`), so the next change
/// doesn't save the default layers over it; `taken_aside` says where it went.
/// One that can't be read just now, or set aside, may be whole: that's an
/// error, never the default layers, which the page would then save over it.
pub fn load(path: &Path) -> Result<Timeline> {
    let layers = |bytes: &[u8]| parse(bytes).map(|(timeline, _)| timeline);
    let read = crate::settings::read_or_set_aside(path, "layers", layers).context(UNREAD)?;
    Ok(read.unwrap_or_else(|| of(defaults())))
}

/// What the page says of layers it couldn't be given, before the reason.
const UNREAD: &str = "Your timeline layers can't be read";

/// The timeline in `bytes`, or the plain list of layers there, without the
/// event kinds this version doesn't know; and the whole file, for what a later
/// version added to it (`keep_unknown`). That's how a later version's file is
/// told from a damaged one: its layers read, and only a kind or a key is new.
fn parse(bytes: &[u8]) -> serde_json::Result<(Timeline, Value)> {
    let file: Value = serde_json::from_slice(bytes)?;
    let mut file = if file.is_array() { json!({ "layers": file }) } else { file };
    tell_apart(&mut file);
    let mut known = file.clone();
    if let Some(Value::Array(events)) = known.get_mut("events") {
        events.retain(is_known);
    }
    Ok((serde_json::from_value(known)?, file))
}

/// Gives a layer in `file` with the id of one before it (copied there by hand)
/// an id of its own, and leaves out a term its layer has already: the page
/// tells them apart by these, and can't draw two alike.
fn tell_apart(file: &mut Value) {
    let Some(Value::Array(layers)) = file.get_mut("layers") else { return };
    let id_of = |layer: &Value| layer.get("id").and_then(Value::as_str).map(str::to_string);
    let mut taken: HashSet<String> = layers.iter().filter_map(id_of).collect();
    let mut seen = HashSet::new();
    for layer in layers {
        if let Some(id) = id_of(layer).filter(|id| !seen.insert(id.clone())) {
            let own = (2..).map(|n| format!("{id}-{n}")).find(|own| !taken.contains(own)).expect("one is free");
            taken.insert(own.clone());
            layer["id"] = own.into();
        }
        if let Some(Value::Array(terms)) = layer.get_mut("terms") {
            let mut texts = HashSet::new();
            terms.retain(|term| term.get("text").and_then(Value::as_str).is_none_or(|t| texts.insert(t.to_string())));
        }
    }
}

/// Whether an event kind in the file is one this version has.
fn is_known(kind: &Value) -> bool {
    Kind::deserialize(kind).is_ok()
}

/// Puts back in `file`, about to be written, what `there`, the one it's
/// written over, holds that this version doesn't know: event kinds, and keys
/// beside its own in the file, in whose marks are shown, in each layer (by its
/// id) and in each of a layer's terms (by its text). Whether there was any.
/// (Its own keys are all written, an emote or a channel there isn't as null,
/// so one taken out isn't put back.)
fn keep_unknown(file: &mut Value, there: &Value) -> bool {
    let mut kept = keep_keys(file, there);
    if let (Some(marks), Some(were)) = (file.get_mut("marks"), there.get("marks")) {
        kept |= keep_keys(marks, were);
    }
    kept |= keep_in_each(file.get_mut("layers"), there.get("layers"), "id", |layer, was| {
        let of_layer = keep_keys(layer, was);
        keep_in_each(layer.get_mut("terms"), was.get("terms"), "text", keep_keys) || of_layer
    });
    if let (Some(Value::Array(events)), Some(Value::Array(were))) = (file.get_mut("events"), there.get("events")) {
        let known = events.len();
        events.extend(were.iter().filter(|kind| !is_known(kind)).cloned());
        kept |= events.len() > known;
    }
    kept
}

/// `keep` for each of `list` and the one of `there` with the same `key`;
/// whether any had something to keep.
fn keep_in_each(
    list: Option<&mut Value>,
    there: Option<&Value>,
    key: &str,
    keep: impl Fn(&mut Value, &Value) -> bool,
) -> bool {
    let (Some(Value::Array(list)), Some(Value::Array(there))) = (list, there) else { return false };
    let mut kept = false;
    for one in list {
        if let Some(was) = there.iter().find(|was| was.get(key) == one.get(key)) {
            kept |= keep(one, was);
        }
    }
    kept
}

/// Gives `object` the keys of `there` it doesn't have; whether there were any.
fn keep_keys(object: &mut Value, there: &Value) -> bool {
    let (Value::Object(object), Value::Object(there)) = (object, there) else { return false };
    let own = object.len();
    for (key, value) in there {
        if !object.contains_key(key) {
            object.insert(key.clone(), value.clone());
        }
    }
    object.len() > own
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

/// Writes `timeline` over the file at `path`, keeping what `load` left out of
/// it for the version that wrote it (`keep_unknown`). A file that can't be
/// read isn't written over.
pub fn save(path: &Path, timeline: &Timeline) -> Result<()> {
    let _turn = crate::settings::turn();
    let there = crate::settings::bytes_of(path).context(UNREAD)?;
    let mut file = serde_json::to_value(timeline)?;
    let kept = there.and_then(|bytes| parse(&bytes).ok()).is_some_and(|(_, there)| keep_unknown(&mut file, &there));
    let text = if kept { serde_json::to_string_pretty(&file)? } else { serde_json::to_string_pretty(timeline)? };
    crate::settings::write_over(path, &text)
}

#[cfg(test)]
mod tests;
