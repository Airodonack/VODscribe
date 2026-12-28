// The videos made at test time (fixtures.mjs `make`), with a stand-in ffmpeg
// that notes each time it's run and writes its last argument.

import assert from "node:assert/strict";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { after, before, describe, test } from "node:test";

import { make, videos } from "./fixtures.mjs";

const FFMPEG = `#!/bin/sh
echo "$*" >> "$FAKE_FFMPEG_LOG"
for out; do :; done
printf half > "$out"
[ -e "$FAKE_FFMPEG_LOG.stop" ] && exit 1
printf ' and half' >> "$out"
`;

describe("a video made at test time", { skip: process.platform === "win32" }, () => {
  const work = mkdtempSync(path.join(tmpdir(), "vodscribe-fixtures-test-"));
  const saved = { ...process.env };
  const log = path.join(work, "log");
  const runs = () => (existsSync(log) ? readFileSync(log, "utf8").trim().split("\n") : []);
  const folder = () => {
    const dir = mkdtempSync(path.join(work, "made-"));
    rmSync(log, { force: true });
    return dir;
  };
  before(() => {
    const bin = path.join(work, "bin");
    mkdirSync(bin);
    writeFileSync(path.join(bin, "ffmpeg"), FFMPEG);
    chmodSync(path.join(bin, "ffmpeg"), 0o755);
    // (No data folder, so no ffmpeg of the app's own there.)
    Object.assign(process.env, { PATH: `${bin}:${saved.PATH}`, HOME: work, XDG_DATA_HOME: work, FAKE_FFMPEG_LOG: log });
  });
  after(() => {
    process.env = saved;
    rmSync(work, { recursive: true, force: true });
  });

  test("it's made once, and again when what makes it changes", () => {
    const dir = folder();
    const file = make(dir, "a.mp4", ["-i", "one"]);
    assert.equal(readFileSync(file, "utf8"), "half and half");
    make(dir, "a.mp4", ["-i", "one"]);
    assert.equal(runs().length, 1);
    assert.match(runs()[0], /-i one -f mp4 /);
    make(dir, "a.mp4", ["-i", "two"]);
    assert.equal(runs().length, 2);
  });

  test("one whose making was cut off isn't taken for made", () => {
    const dir = folder();
    writeFileSync(`${log}.stop`, "");
    assert.throws(() => make(dir, "a.mp4", ["-i", "one"]));
    rmSync(`${log}.stop`);
    assert.equal(existsSync(path.join(dir, "a.mp4")), false);
    assert.equal(readFileSync(make(dir, "a.mp4", ["-i", "one"]), "utf8"), "half and half");
    // One left by a run that wrote it in place, whole or not, can't be told.
    writeFileSync(path.join(dir, "b.mp4"), "half");
    assert.equal(readFileSync(make(dir, "b.mp4", ["-i", "one"]), "utf8"), "half and half");
  });

  test("the copy under another name follows its video", () => {
    const dir = folder();
    writeFileSync(path.join(dir, "Ünïcødé name — テスト 1.mp4"), "an old one's half");
    const { video, named } = videos(dir);
    assert.equal(readFileSync(named, "utf8"), readFileSync(video, "utf8"));
    assert.deepEqual(
      readdirSync(dir).filter((f) => f.endsWith(".making")),
      [],
    );
  });
});
