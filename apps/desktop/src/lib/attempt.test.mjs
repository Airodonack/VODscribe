// Something a button asks for that can fail (attempt.svelte.ts). Where Settings
// says why is Settings.test.mjs's.
// node --test apps/desktop/src/lib/attempt.test.mjs
import assert from "node:assert/strict";
import { test } from "node:test";
import { loadStoresWithShell } from "./shellFake.mjs";

loadStoresWithShell();
const { Attempt } = await import("./attempt.svelte.ts");

test("why it didn't work is kept till another begins", async () => {
  /** @type {{ resolve: (v?: any) => void, reject: (e: any) => void }[]} */
  const asked = [];
  const attempt = new Attempt(() => new Promise((resolve, reject) => asked.push({ resolve, reject })));
  const first = attempt.run();
  assert.deepEqual([attempt.running, attempt.error], [true, null]);
  asked[0].reject("Refused.");
  assert.equal(await first, false);
  assert.deepEqual([attempt.running, attempt.error], [false, "Refused."]);
  const second = attempt.run();
  assert.deepEqual([attempt.running, attempt.error], [true, null], "the last one's reason still said");
  asked[1].resolve();
  assert.equal(await second, true);
  assert.deepEqual([attempt.running, attempt.error], [false, null]);
});
