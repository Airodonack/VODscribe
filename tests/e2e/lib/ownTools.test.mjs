// Which ffmpeg and Deno a run is of (ownTools.mjs): the pins read from
// deps.rs, a build that isn't the one pinned deleted before a run, and what a
// run says it had.

import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { after, test } from "node:test";

import { dropOtherBuilds, isPinned, pinned, saysOf } from "./ownTools.mjs";

const work = mkdtempSync(path.join(tmpdir(), "vodscribe-own-tools-test-"));
after(() => rmSync(work, { recursive: true, force: true }));

const exe = process.platform === "win32" ? ".exe" : "";
const PIN = "a".repeat(64);

/** A tools folder holding `files` ({ name: text }). */
function binWith(files) {
  const bin = mkdtempSync(path.join(work, "bin-"));
  mkdirSync(bin, { recursive: true });
  for (const [name, text] of Object.entries(files)) writeFileSync(path.join(bin, name), text);
  return bin;
}

const record = (sha256, size) => JSON.stringify({ sha256, size, version: "0.7.5" });

test("each system the app is built for has its own pins, in deps.rs as it is", () => {
  const systems = [
    ["linux", "x64"],
    ["linux", "arm64"],
    ["win32", "x64"],
    ["darwin", "arm64"],
    ["darwin", "x64"],
  ];
  const pins = systems.flatMap(([os, arch]) => ["ffmpeg", "deno"].map((t) => pinned(t, undefined, os, arch)));
  assert.equal(new Set(pins).size, 10);
  assert.throws(() => pinned("ffmpeg", undefined, "sunos", "x64"), /no ffmpeg is pinned in deps.rs for sunos/);
});

test("a tool kept from before its pin moved goes before a run, and the one pinned stays", () => {
  const bin = binWith({
    [`ffmpeg${exe}`]: "older",
    "ffmpeg.json": record("b".repeat(64), 5),
    [`deno${exe}`]: "pinned",
    "deno.json": record(PIN, 6),
    "yt-dlp": "its own",
  });
  const said = dropOtherBuilds(bin, () => PIN);
  assert.equal(said.length, 1);
  assert.match(said[0], /deleted the ffmpeg in .*: it isn't known for the build deps\.rs pins/);
  assert.deepEqual(readdirSync(bin).sort(), [`deno${exe}`, "deno.json", "yt-dlp"].sort());
  assert.deepEqual(
    dropOtherBuilds(path.join(work, "no-bin"), () => PIN),
    [],
  );
});

test("a tool nothing says the build of, or that isn't the file it was, isn't taken for the one pinned", () => {
  const ffmpeg = `ffmpeg${exe}`;
  assert.equal(isPinned("ffmpeg", binWith({ [ffmpeg]: "x" }), PIN), false);
  assert.equal(isPinned("ffmpeg", binWith({ [ffmpeg]: "x", "ffmpeg.json": record(PIN, 2) }), PIN), false);
  assert.equal(isPinned("ffmpeg", binWith({ [ffmpeg]: "x", "ffmpeg.json": "{" }), PIN), false);
  assert.equal(isPinned("ffmpeg", binWith({ [ffmpeg]: "x", "ffmpeg.json": record(PIN, 1) }), PIN), true);
  assert.equal(isPinned("ffmpeg", binWith({}), PIN), null);
});

test("a run says which it had, and one other build in it is what it says", () => {
  assert.equal(saysOf("ffmpeg", [null, true, null]), "ffmpeg: the one pinned");
  assert.equal(saysOf("ffmpeg", [true, false]), "ffmpeg: another build than the one pinned");
  assert.match(saysOf("deno", [null]), /^deno: none of the app's own/);
});
