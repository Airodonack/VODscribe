// What an import left for a VOD (annotated.svelte.ts), with the app faked:
// each read answers when the test says.
// node --test apps/desktop/src/lib/annotatedStore.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { beforeEach, test } from "node:test";

const fakes = {
  "./api": `export const api = globalThis.fake.api; export const events = globalThis.fake.events;`,
  "./appSettings.svelte": `export const settings = { value: null, load: async () => {} };`,
  "./cuts.svelte": `export const cuts = { reload() {} };`,
};
const hooks = `
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
export async function resolve(specifier, context, next) {
  if (context.parentURL?.endsWith("/annotated.svelte.ts") && fakes[specifier])
    return { url: "data:text/javascript," + encodeURIComponent(fakes[specifier]), shortCircuit: true };
  if (specifier.startsWith("./") && !/\\.[a-z]+$/.test(specifier) && context.parentURL?.startsWith("file:"))
    return next(specifier + ".ts", context);
  return next(specifier, context);
}
export async function load(url, context, next) {
  if (!url.endsWith(".svelte.ts")) return next(url, context);
  const source = stripTypeScriptTypes(await readFile(new URL(url), "utf8"), { mode: "transform" });
  const { js } = compileModule(source, { filename: url, generate: "client" });
  return { format: "module", source: js.code, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

const fake = {
  /** The reads asked for, in order. @type {{ answer: (v: any) => Promise<void>, fail: () => Promise<void> }[]} */
  reads: [],
  api: {
    vodAnnotations: () =>
      new Promise((done, fail) => {
        fake.reads.push({ answer: (v) => (done(v), settle()), fail: () => (fail("locked"), settle()) });
      }),
  },
  /** Tells the page that VOD `id` was removed, or had a VODscription brought in. */
  removed: (/** @type {number} */ _id) => {},
  imported: (/** @type {number} */ _id) => {},
  events: {
    annotationsImported: async (/** @type {(id: number) => void} */ cb) => void (fake.imported = cb),
    vodRemoved: async (/** @type {(id: number) => void} */ cb) => void (fake.removed = cb),
  },
};
/** @type {any} */ (globalThis).fake = fake;
/** @returns {Promise<void>} */
const settle = () => new Promise((r) => setImmediate(r));
const { annotated } = await import("./annotated.svelte.ts");
/** Each cast named by its one member. @param {string} name @returns {any} */
const cast = (name) => ({ cast: [{ name }] });
let id = 0;
beforeEach(() => {
  id++;
  fake.reads = [];
});

test("a VOD's is read once, however often it's shown", async () => {
  annotated.load(id);
  assert.equal(annotated.of(id), null);
  await fake.reads[0].answer(cast("Ada"));
  annotated.load(id);
  assert.deepEqual([annotated.of(id), fake.reads.length], [cast("Ada"), 1]);
});

test("a VOD removed and added back is read again, not shown with what it had", async () => {
  annotated.load(id);
  await fake.reads[0].answer(cast("Ada"));
  fake.removed(id);
  annotated.load(id);
  assert.equal(fake.reads.length, 2);
  assert.equal(annotated.of(id), null);
  await fake.reads[1].answer(null);
  annotated.load(id);
  assert.deepEqual([annotated.of(id), fake.reads.length], [null, 2]);
});

test("one that couldn't be read is read again the next time it's shown", async () => {
  annotated.load(id);
  await fake.reads[0].fail();
  assert.equal(annotated.of(id), null);
  annotated.load(id);
  await fake.reads[1]?.answer(cast("Ada"));
  assert.deepEqual(annotated.of(id), cast("Ada"));
});

test("a read answered after a later one doesn't take its place", async () => {
  annotated.load(id);
  fake.imported(id);
  await fake.reads[1].answer(cast("Ada"));
  await fake.reads[0].answer(null);
  assert.deepEqual(annotated.of(id), cast("Ada"));
});
