// What a run looks at before it starts (preflight.mjs), the parts that read
// what the system said.

import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { chmodSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";

import { foldersApart, onMac } from "./preflight.mjs";

const ROAMING = "C:\\Users\\Marlowe\\AppData\\Roaming";
const LOCAL = "C:\\Users\\Marlowe\\AppData\\Local";
const SAID = `${ROAMING}\r\n${LOCAL}\r\n`;

test("Windows: the variables naming the folders Windows gives the app are fine, however they're spelled", () => {
  assert.deepEqual(foldersApart({ APPDATA: ROAMING, LOCALAPPDATA: LOCAL }, SAID), []);
  const spelled = { APPDATA: `${ROAMING.toUpperCase()}\\`, LOCALAPPDATA: LOCAL.replaceAll("\\", "/") };
  assert.deepEqual(foldersApart(spelled, SAID), []);
});

test("Windows: a folder moved by its variable alone is one the app doesn't open", () => {
  assert.deepEqual(foldersApart({ APPDATA: "D:\\e2e", LOCALAPPDATA: LOCAL }, SAID), [
    `APPDATA (D:\\e2e; the app's is ${ROAMING})`,
  ]);
  assert.deepEqual(foldersApart({ APPDATA: ROAMING }, SAID), [`LOCALAPPDATA (not set; the app's is ${LOCAL})`]);
});

test("Windows: no answer from it is no reason to refuse", () => {
  assert.deepEqual(foldersApart({ APPDATA: ROAMING, LOCALAPPDATA: LOCAL }, ""), []);
});

// (Linux's pgrep takes the same options, and a script there goes by its own name.)
test("Mac: another VODscribe is found as a person opens it and as the tests start it", async (t) => {
  if (process.platform !== "linux") return t.skip("a script goes by its shell's name here");
  const dir = mkdtempSync(path.join(tmpdir(), "vodscribe-preflight-test-"));
  const started = [];
  try {
    for (const name of ["vodscribe", "VODscribe", "vodscribe-work"]) {
      const file = path.join(dir, name);
      writeFileSync(file, "#!/bin/sh\necho up\nread -r _\n");
      chmodSync(file, 0o755);
      const child = spawn(file, { stdio: ["pipe", "pipe", "ignore"] });
      started.push(child);
      await new Promise((resolve, reject) => {
        child.stdout.once("data", resolve);
        child.once("error", reject);
      });
    }
    const [opened, tests, worker] = started.map((c) => c.pid);
    const found = onMac();
    assert.ok(found.includes(`vodscribe (${opened})`), found.join(", "));
    assert.ok(found.includes(`VODscribe (${tests})`), found.join(", "));
    assert.ok(!found.some((f) => f.includes(`(${worker})`)), found.join(", "));
  } finally {
    for (const child of started) child.kill();
    rmSync(dir, { recursive: true, force: true });
  }
});
