//! The small choices the page remembers (apps/desktop/src/lib/stored.ts): the
//! players' volume and speed, which columns show, what waits to be added, and
//! the like, each a string under a short key. Only the page reads them.
//! They're kept here rather than in the web view's storage, which is per
//! origin: an installed app's page comes from a new port each launch (the
//! desktop's app_server.rs), so the web view's was a new, empty one every time.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Result, bail};

/// Every choice, by the page's key.
pub type Choices = BTreeMap<String, String>;

/// The longest key, in bytes.
pub const MAX_KEY: usize = 100;
/// The longest value, in bytes: room for the hundreds of links or files that
/// may wait to be added (adder.svelte.ts), where the others are under a hundred
/// bytes.
pub const MAX_VALUE: usize = 1 << 16;
/// The most choices kept: the page has about fifteen.
pub const MAX_CHOICES: usize = 200;

/// Whether `choices` may keep `value` under `key`: both within their sizes,
/// and room for it if the key is new.
fn fits(choices: &Choices, key: &str, value: &str) -> bool {
    key.len() <= MAX_KEY && value.len() <= MAX_VALUE && (choices.contains_key(key) || choices.len() < MAX_CHOICES)
}

/// The choices in `path`: none if it's missing, or damaged and set aside now
/// (settings.rs `read_or_set_aside`), and of a file edited by hand, only the
/// strings under keys within the sizes (whatever the key; one the page no
/// longer has stays as it is). An error if it can't be read just now: it may
/// be whole, so nothing is to be kept over it.
pub fn load(path: &Path) -> Result<Choices> {
    let read = |bytes: &[u8]| serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(bytes);
    let all = crate::settings::read_or_set_aside(path, "choices", read)?.unwrap_or_default();
    let mut choices = Choices::new();
    for (key, value) in all {
        if let serde_json::Value::String(value) = value
            && fits(&choices, &key, &value)
        {
            choices.insert(key, value);
        }
    }
    Ok(choices)
}

/// Keeps `value` under `key` in `choices`, for `write` to write: whether that
/// changed them. Refused (and nothing changed) if it doesn't fit (`MAX_KEY`,
/// `MAX_VALUE`, `MAX_CHOICES`).
pub fn keep(choices: &mut Choices, key: &str, value: &str) -> Result<bool> {
    if !fits(choices, key, value) {
        bail!("a choice too long, or one too many, to keep ({} bytes under a {}-byte key)", value.len(), key.len());
    }
    if choices.get(key).map(String::as_str) == Some(value) {
        return Ok(false);
    }
    choices.insert(key.to_string(), value.to_string());
    Ok(true)
}

/// Writes `choices` over the file at `path`, on the disk itself (settings.rs
/// `write_over`). It waits for the disk, seconds if that's busy, so call it
/// with no lock held, and one call at a time.
pub fn write(path: &Path, choices: &Choices) -> Result<()> {
    // Whole or not at all: a quit halfway through a write leaves the old file.
    crate::settings::write_over(path, &serde_json::to_string_pretty(choices)?)
}

#[cfg(test)]
mod tests;
