# The crate root's tests

- `layout.rs`: where `Paths` puts each file and what the old columns hold, and what clearing the cache keeps.
- `links.rs`: the library's small files are never written through a link.
- `placed.rs`: a folder just installed is put in its place, though another program has a file in it open for a moment.
- `shared_rule.rs`: the tables of the rules the page has a copy of (`rule-*.json` in [`tests/data`](../../tests/data)), for the tests of the core's copy; the page's read them through `sharedRule.mjs`.
