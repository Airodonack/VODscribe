//! The rules the core and the page each have a copy of (the page can't ask
//! for them before it draws, and the website has no core): one table of
//! cases per rule, in crates/core/tests/data/rule-*.json, read here and by
//! the page's tests (sharedRule.mjs), so neither copy changes alone.

use serde_json::Value;

/// A rule's table of cases.
pub(crate) struct SharedRule(Value);

impl SharedRule {
    /// The table in `json`, a file's text (`include_str!`).
    pub(crate) fn read(json: &str) -> Self {
        Self(serde_json::from_str(json).unwrap())
    }

    /// The table's `key`.
    pub(crate) fn get(&self, key: &str) -> &Value {
        &self.0[key]
    }

    /// The list at the table's `key`.
    pub(crate) fn list(&self, key: &str) -> &[Value] {
        self.0[key].as_array().unwrap_or_else(|| panic!("no list {key}"))
    }

    /// The cases each side answers as they say.
    pub(crate) fn cases(&self) -> &[Value] {
        self.list("cases")
    }
}
