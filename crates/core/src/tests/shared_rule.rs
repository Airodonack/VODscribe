//! The rules the core and the page each have a copy of (the page can't ask
//! for them before it draws, and the website has no core): one table of
//! cases per rule, in crates/core/tests/data/rule-*.json, read here and by
//! the page's tests (sharedRule.mjs), so neither copy changes alone.
//!
//! A table's `cases` are those both sides answer as it says. Its `apart`
//! are those one side doesn't (`wrong`: "app" or "page"): the other side's
//! test reads them with its cases, and an ignored test on the wrong side
//! holds them till it's fixed; then they move to `cases`.

use serde_json::Value;

/// A rule's table of cases.
pub(crate) struct SharedRule(Value);

impl SharedRule {
    /// The table in `json`, a file's text (`include_str!`).
    pub(crate) fn read(json: &str) -> Self {
        Self(serde_json::from_str(json).unwrap())
    }

    /// The cases the core answers as the table says.
    pub(crate) fn kept(&self) -> impl Iterator<Item = &Value> {
        self.list("cases").iter().chain(self.apart().filter(|case| case["wrong"] != "app"))
    }

    /// The cases the core answers otherwise.
    pub(crate) fn broken(&self) -> impl Iterator<Item = &Value> {
        self.apart().filter(|case| case["wrong"] == "app")
    }

    /// The table's `key`.
    pub(crate) fn get(&self, key: &str) -> &Value {
        &self.0[key]
    }

    /// The list at the table's `key`.
    pub(crate) fn list(&self, key: &str) -> &[Value] {
        self.0[key].as_array().unwrap_or_else(|| panic!("no list {key}"))
    }

    fn apart(&self) -> impl Iterator<Item = &Value> {
        self.list("apart").iter()
    }
}
