// Profiling (profile.mjs), the parts that need no perf.

import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { after, test } from "node:test";

import { emptied } from "./profile.mjs";

const work = mkdtempSync(path.join(tmpdir(), "vodscribe-profile-test-"));
after(() => rmSync(work, { recursive: true, force: true }));

test("a folder with something in it that no profile made is refused, and left as it is", () => {
  const dir = path.join(work, "theirs");
  mkdirSync(path.join(dir, "raw"), { recursive: true });
  writeFileSync(path.join(dir, "notes.txt"), "a person's");
  assert.throws(() => emptied(dir), /no profiled run made it/);
  assert.equal(readFileSync(path.join(dir, "notes.txt"), "utf8"), "a person's");
  assert.deepEqual(readdirSync(dir).sort(), ["notes.txt", "raw"]);
});

test("a new folder is made, an empty one taken, and a profile's own emptied for the next", () => {
  const dir = path.join(work, "new", "profile");
  emptied(dir);
  writeFileSync(path.join(dir, "top.txt"), "the last run's");
  emptied(dir);
  assert.equal(existsSync(path.join(dir, "top.txt")), false);
  const empty = path.join(work, "empty");
  mkdirSync(empty);
  emptied(empty);
  emptied(empty);
});
