// The file manager the drag scenarios drop on (fileManager.mjs).

import assert from "node:assert/strict";
import { chmodSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { after, test } from "node:test";

import { noFileManager } from "./fileManager.mjs";

const bin = mkdtempSync(path.join(tmpdir(), "file-manager-"));
after(() => rmSync(bin, { recursive: true, force: true }));

test("a Nautilus that doesn't run as root is none to drop on", { skip: process.platform !== "linux" }, (t) => {
  // As from 49 on: nothing said but a warning.
  const stubs = { nautilus: "echo Running as root is not supported >&2; exit 95", xdotool: "exit 0" };
  for (const [name, does] of Object.entries(stubs)) {
    writeFileSync(path.join(bin, name), `#!/bin/sh\n${does}\n`);
    chmodSync(path.join(bin, name), 0o755);
  }
  const env = { ...process.env };
  t.after(() => (process.env = env));
  process.env = { PATH: `${bin}:${env.PATH}`, DISPLAY: ":9", E2E_FILE_MANAGER: "nautilus" };
  const who = t.mock.method(process, "getuid", () => 0);
  assert.equal(noFileManager(), "Nautilus doesn't run as root");
  who.mock.mockImplementation(() => 1000);
  assert.equal(noFileManager(), null);
});
