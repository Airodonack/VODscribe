import assert from "node:assert/strict";
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import test from "node:test";

import { keepLibrary } from "./keepLibrary.mjs";

/** A library in a folder of its own holding the file at `video`, as an app left it: `keep(names)` keeps it in `kept`. */
function made(t, video) {
  const dir = mkdtempSync(path.join(tmpdir(), "keep-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const library = path.join(dir, "library.sqlite");
  const db = new DatabaseSync(library);
  db.exec("PRAGMA journal_mode = WAL; CREATE TABLE vods (id INTEGER PRIMARY KEY, platform_id TEXT, source_path TEXT)");
  db.prepare("INSERT INTO vods (platform_id, source_path) VALUES (?1, ?1)").run(video);
  db.close();
  const fixtures = mkdtempSync(path.join(dir, "fixtures-"));
  const keep = (names) => keepLibrary(library, "{}\n", "9.9.9", { "/media/videos": "{FIXTURES}" }, { fixtures, names });
  return { keep, kept: () => readdirSync(fixtures).sort(), fixtures };
}

test("a library is kept with its folders made placeholders", (t) => {
  const { keep, kept, fixtures } = made(t, "/media/videos/landing.mp4");
  assert.equal(keep(["/home/ada"]), path.join(fixtures, "library-9.9.9.sqlite"));
  assert.deepEqual(kept(), ["library-9.9.9.sqlite", "settings-9.9.9.json"]);
  const db = new DatabaseSync(path.join(fixtures, "library-9.9.9.sqlite"), { readOnly: true });
  t.after(() => db.close());
  const { platform_id, source_path } = db.prepare("SELECT * FROM vods").get();
  assert.deepEqual([platform_id, source_path], ["{FIXTURES}/landing.mp4", "{FIXTURES}/landing.mp4"]);
  assert.equal(readFileSync(path.join(fixtures, "settings-9.9.9.json"), "utf8"), "{}\n");
});

test("one with this computer's names left in it isn't kept, whatever their letters", (t) => {
  for (const home of ["/home/ada", "/home/José", "/home/アダ"]) {
    const { keep, kept } = made(t, `${home}/landing.mp4`);
    assert.throws(() => keep([home]), new RegExp(`library-9.9.9.sqlite still has "${home}" in it`));
    assert.deepEqual(kept(), [], `nothing of ${home}'s among the fixtures`);
  }
});
