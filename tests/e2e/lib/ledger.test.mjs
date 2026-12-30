// The flake ledger (ledger.mjs): which failures get a second try.

import assert from "node:assert/strict";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import { readLedger, secondTry } from "./ledger.mjs";

const ledger = { edits: { on: "win32", says: "waiting for the render", why: "a slow disk" } };

test("only the failure an entry names, on its system, gets a second try", () => {
  const failed = (error, more) => ({ name: "edits", ok: false, error, ...more });
  const timedOut = failed('timed out waiting for the render (last: "")');
  assert.equal(secondTry(ledger, "edits", timedOut, "win32"), ledger.edits);
  assert.equal(secondTry(ledger, "edits", timedOut, "linux"), null);
  assert.equal(secondTry(ledger, "edits", failed("timed out waiting for the clip taken off"), "win32"), null);
  assert.equal(secondTry(ledger, "clip", timedOut, "win32"), null);
  assert.equal(secondTry(ledger, "toString", timedOut, "win32"), null);
  // The app crashed or hung beside it.
  const crashed = failed(timedOut.error, { badEnds: ["a crash left core.12"] });
  assert.equal(secondTry(ledger, "edits", crashed, "win32"), null);
});

test("an entry that doesn't say where, what and why is refused", () => {
  const dir = mkdtempSync(path.join(tmpdir(), "vodscribe-ledger-"));
  try {
    const file = path.join(dir, "flaky.json");
    for (const bad of [
      "timed out once on Windows",
      { says: "a", why: "b" },
      { on: "Windows", says: "a", why: "b" },
      { on: "win32", says: "", why: "b" },
      { on: "win32", says: "a" },
    ]) {
      writeFileSync(file, JSON.stringify({ edits: bad }));
      assert.throws(() => readLedger(file), /edits needs "on"/, JSON.stringify(bad));
    }
    writeFileSync(file, JSON.stringify(ledger));
    assert.deepEqual(readLedger(file), ledger);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("the committed ledger can be read", () => {
  readLedger(fileURLToPath(new URL("../flaky.json", import.meta.url)));
});
