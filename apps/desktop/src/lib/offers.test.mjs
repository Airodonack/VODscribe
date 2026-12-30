// The offer of a VOD's VODscription (offers.svelte.ts), with the app faked:
// what's offered, what's used unasked, what's kept of the answer, and what's
// said when one couldn't be asked for or fetched.
// node --test apps/desktop/src/lib/offers.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { beforeEach, test } from "node:test";

const fakes = {
  "./api": `export const api = globalThis.fake.api;`,
  "./appSettings.svelte": `export const settings = globalThis.fake.settings;`,
  "./removal.svelte": `export const removing = globalThis.fake.removing;`,
  "./toasts.svelte": `export const toast = globalThis.fake.toast;`,
};
const hooks = `
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
export async function resolve(specifier, context, next) {
  if (context.parentURL?.endsWith("/offers.svelte.ts") && fakes[specifier])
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

/** Why the app refuses a check, in its own words (annotations.rs). */
const REFUSED = "Couldn't check for a VODscription: database or disk is full";
/** The app: every check refused; what's published for each VOD, the VODs fetched, each till the test lets it end, and the answers kept. */
const fake = {
  /** @type {Record<string, unknown>} */
  offer: {},
  /** @type {{ id: number, end: (e?: unknown) => Promise<void> }[]} */
  fetched: [],
  /** @type {string[]} */
  kept: [],
  /** The VODs being removed. @type {Set<number>} */
  removing: new Set(),
  /** What was said. @type {string[]} */
  said: [],
  /** What of it was said as what went wrong. @type {string[]} */
  wrong: [],
  api: {
    annotationsOffer: async () => ({ ...fake.offer }),
    checkAnnotations: () => Promise.reject(REFUSED),
    checkLibraryAnnotations: () => Promise.reject(REFUSED),
    /** @param {number} id */
    fetchAnnotations: (id) =>
      new Promise((done, fail) => {
        const end = (/** @type {unknown} */ e) => (e ? fail(e) : done(null), settle());
        fake.fetched.push({ id, end });
      }),
  },
  settings: {
    value: { use_vodscription: "ask" },
    load: async () => {},
    /** @param {{ use_vodscription: string }} change */
    update: async (change) => {
      fake.settings.value = { ...fake.settings.value, ...change };
      fake.kept.push(change.use_vodscription);
    },
  },
  toast: {
    /** @param {string} m */
    show: (m) => fake.said.push(m),
    /** @param {string} m */
    error: (m) => (fake.wrong.push(m), fake.said.push(m)),
  },
};
/** @type {any} */ (globalThis).fake = fake;
const settle = () => new Promise((/** @type {(v?: any) => void} */ r) => setImmediate(r));

const { offers } = await import("./offers.svelte.ts");

/** VOD `id`, as far as an offer goes. @param {number} id @returns {any} */
const vod = (id) => ({ id, title: `VOD ${id}` });
/** The VODs fetched. */
const fetched = () => fake.fetched.map((f) => f.id);

beforeEach(async () => {
  for (const f of fake.fetched) await f.end();
  offers.close();
  fake.offer = { available: "available", up_to_date: false, local_transcript: false, newer: false };
  fake.settings.value = { use_vodscription: "ask" };
  fake.fetched = [];
  fake.kept = [];
  fake.said = [];
  fake.wrong = [];
  fake.removing.clear();
});

test("used unasked where that's the choice", async () => {
  fake.settings.value = { use_vodscription: "always" };
  void offers.offer(vod(1), true);
  await settle();
  assert.deepEqual(fetched(), [1]);
  assert.equal(offers.shown, null);
  await fake.fetched[0].end();
  assert.deepEqual(fake.said, ["Found a VODscription for “VOD 1”, and used it."]);
});

test("a transcript made here isn't replaced unasked: it's offered, which says so", async () => {
  fake.settings.value = { use_vodscription: "always" };
  fake.offer.local_transcript = true;
  await Promise.race([offers.offer(vod(1), true), settle()]);
  assert.deepEqual(fetched(), []);
  assert.equal(offers.shown?.vod.id, 1);
  assert.equal(offers.shown?.offer.local_transcript, true);
  assert.deepEqual(fake.said, []);
});

test("a VOD transcribed while it's offered, and the offer closed as Use looks again: a toast says why it isn't used", async () => {
  await offers.offer(vod(1), true);
  fake.offer.local_transcript = true;
  void offers.use();
  offers.close();
  await settle();
  assert.deepEqual(fetched(), []);
  assert.deepEqual(fake.said, ["“VOD 1” was transcribed meanwhile, so its VODscription wasn't used."]);
});

test("a VOD transcribed while it's offered is offered again, saying so, before Use replaces that", async (t) => {
  let now = 1000;
  t.mock.method(performance, "now", () => now);
  await offers.offer(vod(1), true);
  fake.offer.local_transcript = true;
  void offers.use();
  await settle();
  assert.deepEqual(fetched(), []);
  assert.equal(offers.shown?.offer.local_transcript, true);
  // The second click of a double click on Use answers nothing.
  now += 499;
  void offers.use();
  await settle();
  assert.deepEqual(fetched(), []);
  now += 1;
  void offers.use();
  await settle();
  assert.deepEqual(fetched(), [1]);
});

test("Don't ask again keeps the answer given, and closing it after Use isn't another", async () => {
  await offers.offer(vod(1), true);
  void offers.use(true);
  await settle();
  // Escape while it's fetched, the box still ticked.
  offers.close(true);
  await fake.fetched[0].end();
  assert.deepEqual(fake.kept, ["always"]);

  fake.settings.value = { use_vodscription: "ask" };
  await offers.offer(vod(2), true);
  void offers.use(true);
  await settle();
  await fake.fetched[1].end("offline");
  assert.equal(offers.error, "offline");
  offers.close(true);
  assert.deepEqual(fake.kept, ["always", "always"], "closed after it failed");

  fake.settings.value = { use_vodscription: "ask" };
  await offers.offer(vod(3), true);
  offers.close(true);
  assert.deepEqual(fake.kept, ["always", "always", "never"], "closed unanswered");
});

test("one VOD's being fetched doesn't hold another's offer", async () => {
  await offers.offer(vod(1), false);
  void offers.use();
  await settle();
  assert.equal(offers.busy, true);
  offers.close();
  await offers.offer(vod(2), false);
  assert.equal(offers.busy, false);
  void offers.use();
  await settle();
  assert.deepEqual(fetched(), [1, 2]);
  await fake.fetched[0].end();
  assert.equal(offers.shown?.vod.id, 2, "the first one's end closes only its own");
  // Offered again meanwhile: still on its way, and closed as it's in.
  offers.close();
  await offers.offer(vod(2), false);
  assert.equal(offers.busy, true);
  await fake.fetched[1].end();
  assert.equal(offers.shown, null);
});

test("a check that was refused says why, as what went wrong: the file host may be fine", async () => {
  await offers.checkLibrary();
  await offers.check(vod(1));
  assert.deepEqual(fake.wrong, [REFUSED, REFUSED]);
});

test("the gift button's offer says why the file host wasn't asked again", async () => {
  await offers.gift(vod(1));
  assert.equal(offers.shown?.unasked, REFUSED);
});

test("one that couldn't be used, its offer closed meanwhile, is said to be so, by its VOD's name", async () => {
  await offers.offer(vod(1), false);
  void offers.use();
  await settle();
  offers.close();
  await fake.fetched[0].end("offline");
  assert.deepEqual(fake.wrong, ["Couldn't use the VODscription for “VOD 1”. offline"]);
});

test("one whose VOD is taken out of the library meanwhile says nothing, used from its offer or unasked, or checked", async () => {
  const GONE = "That VOD is gone.";
  await offers.offer(vod(1), false);
  void offers.use();
  await settle();
  offers.forget(1);
  assert.equal(offers.shown, null, "its offer stayed");
  await fake.fetched[0].end(GONE);
  // Being removed still, which can take a while.
  await offers.offer(vod(2), false);
  void offers.use();
  await settle();
  fake.removing.add(2);
  await fake.fetched[1].end(GONE);
  assert.equal(offers.error, null);
  offers.close();
  fake.settings.value = { use_vodscription: "always" };
  void offers.offer(vod(3), true);
  await settle();
  offers.forget(3);
  await fake.fetched[2].end(GONE);
  const checked = offers.check(vod(4));
  offers.forget(4);
  await checked;
  assert.deepEqual(fake.said, []);
  // Added back, it's one like any other.
  await offers.offer(vod(1), false);
  void offers.use();
  await settle();
  await fake.fetched[3].end("offline");
  assert.equal(offers.error, "offline");
});
