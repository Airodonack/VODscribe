import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import test from "node:test";

import { migrationNames, migrationSql } from "./migrations.mjs";

const CONSTANTS = `
const SCHEMA: &str = r#"
CREATE TABLE vods (title TEXT DEFAULT "");
"#;
/// v2: a note.
const MIGRATE_V2: &str = "ALTER TABLE vods ADD COLUMN note TEXT;";
const MIGRATE_BUILT_PATHS: &str = "
ALTER TABLE vods ADD COLUMN video_ext TEXT;
";
const MIGRATE_V4: &str = "-- struck_to_splits";
`;

test("a migration is read whatever its name, in the list's order", () => {
  const before = `${CONSTANTS}let migrations = [SCHEMA, MIGRATE_BUILT_PATHS, MIGRATE_V2];`;
  const since = `${CONSTANTS}pub(crate) const MIGRATIONS: &[&str] = &[
    SCHEMA,
    // Out of order, as they landed.
    MIGRATE_BUILT_PATHS,
    MIGRATE_V2,
];`;
  for (const source of [before, since]) {
    assert.deepEqual(migrationNames(source), ["SCHEMA", "MIGRATE_BUILT_PATHS", "MIGRATE_V2"]);
    assert.deepEqual(
      migrationSql(source).map((sql) => sql.trim()),
      [
        'CREATE TABLE vods (title TEXT DEFAULT "");',
        "ALTER TABLE vods ADD COLUMN video_ext TEXT;",
        "ALTER TABLE vods ADD COLUMN note TEXT;",
      ],
    );
  }
});

test("a migration that isn't SQL to run is refused, not left out", () => {
  assert.throws(() => migrationSql(`${CONSTANTS}let migrations = [SCHEMA, MIGRATE_V4];`), /MIGRATE_V4 is done in Rust/);
  assert.throws(() => migrationSql(`${CONSTANTS}let migrations = [SCHEMA, MIGRATE_V9];`), /MIGRATE_V9 isn't a string/);
  assert.throws(() => migrationNames(CONSTANTS), /no list of migrations/);
});

test("every migration of this version's db.rs is one of its constants", () => {
  const source = readFileSync(path.join(import.meta.dirname, "../../../crates/core/src/db.rs"), "utf8");
  const names = migrationNames(source);
  assert.equal(names[0], "SCHEMA");
  assert.equal(new Set(names).size, names.length);
  for (const name of names) assert.match(source, new RegExp(`^const ${name}: &str =`, "m"), name);
});
