// The volume every player shares and what unmuting comes back to
// (playerPrefs.svelte.ts, compiled as the app's build does), with what's kept
// on the computer faked: a new page reads what the one before it kept. The
// volume slider's own handlers are read out of PlayerBar.svelte.
// node --test apps/desktop/src/lib/playerPrefs.test.mjs
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { register } from "node:module";
import { beforeEach, mock, test } from "node:test";

const hooks = `
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
export async function resolve(specifier, context, next) {
  if (specifier === "./stored")
    return { url: "data:text/javascript," + encodeURIComponent(
      "export const load = (key) => globalThis.kept.get(key) ?? null; export const save = (key, value) => void globalThis.kept.set(key, value);"), shortCircuit: true };
  if (/^\\.\\/\\w+$/.test(specifier) && context.parentURL?.startsWith("file:")) return next(specifier + ".ts", context);
  return next(specifier, context);
}
export async function load(url, context, next) {
  if (!url.split("?")[0].endsWith(".svelte.ts")) return next(url, context);
  const source = stripTypeScriptTypes(await readFile(new URL(url), "utf8"), { mode: "transform" });
  const { js } = compileModule(source, { filename: url, generate: "client" });
  return { format: "module", source: js.code, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

/** What the app keeps. @type {Map<string, string>} */
const kept = new Map();
Object.assign(globalThis, { kept });
beforeEach(() => kept.clear());
// How long the slider stood at a level is told by the clock.
mock.timers.enable({ apis: ["Date"] });

let pages = 0;
/** A page just started: the preferences as it reads them. @returns {Promise<typeof import("./playerPrefs.svelte.ts").prefs>} */
const page = async () => (await import(`./playerPrefs.svelte.ts?${++pages}`)).prefs;
const { elementSound } = await import("./media.ts");

/** A player's sound; a site's `says` its volume when it gets round to it.
 *  @typedef {{ get(): number, muted(): boolean, set(volume: number): void, setMuted(muted: boolean): void, says?(volume: number): void }} Sound */
/** The players' sounds, each as its own file has it, saving what's set in `prefs`.
 *  @type {Record<string, (prefs: any) => Sound>} */
const PLAYERS = {
  // LocalPlayer.svelte, and embed.ts `videoPlayer` (Kick, Twitch clips).
  "the web view's": (prefs) => {
    const video = /** @type {HTMLMediaElement} */ ({ volume: prefs.volume() ?? 1, muted: false });
    return elementSound(
      () => video,
      (volume) => prefs.setVolume(volume),
    );
  },
  // nativeDriver.ts: a volume of 0 is a mute.
  "the app's own": (prefs) => {
    let loud = prefs.volume() ?? 1;
    let quiet = loud === 0;
    return {
      get: () => loud,
      muted: () => quiet,
      set: (volume) => ((loud = volume), (quiet = volume === 0), prefs.setVolume(volume)),
      setMuted: (muted) => (quiet = muted),
    };
  },
  // embed.ts, YouTube's and Twitch's: a volume of 0 isn't.
  "a site's": (prefs) => {
    let loud = prefs.volume() ?? 1;
    let quiet = false;
    return {
      get: () => loud,
      muted: () => quiet,
      set: (volume) => ((loud = volume), prefs.setVolume(volume), (quiet &&= volume <= 0)),
      setMuted: (muted) => (quiet = muted),
      says: (volume) => (loud = volume),
    };
  },
};

const bar = await readFile(new URL("./PlayerBar.svelte", import.meta.url), "utf8");
/** What the volume slider does on `event`, as written in PlayerBar.svelte, for its `player` and `prefs`.
 *  @param {string} event @returns {(player: unknown, prefs: unknown) => (e: unknown) => void} */
function handler(event) {
  const [, code] = bar.match(new RegExp(`class="volume"[^]*?\\b${event}=\\{(.*)\\}\\n`)) ?? [];
  assert.ok(code, `the volume slider has no ${event}`);
  return /** @type {any} */ (new Function("player", "prefs", `return ${code};`));
}
const [oninput, onchange] = [handler("oninput"), handler("onchange")];

/** The slider dragged through `steps`, held still. @param {any} prefs @param {Sound} sound @param {number[]} steps */
function slide(prefs, sound, ...steps) {
  for (const step of steps) oninput({ volume: sound }, prefs)({ currentTarget: { value: String(step) } });
}
/** The slider let go: by now it shows what the player says. @param {any} prefs @param {Sound} sound */
const letGo = (prefs, sound) =>
  onchange({ volume: sound }, prefs)({ currentTarget: { value: String(sound.muted() ? 0 : sound.get()) } });
/** The slider dragged through `steps`, let go and left there. @param {any} prefs @param {Sound} sound @param {number[]} steps */
function drag(prefs, sound, ...steps) {
  slide(prefs, sound, ...steps);
  letGo(prefs, sound);
  mock.timers.tick(1000);
}
/** The slider moved through `steps` by an arrow key, which lets go at each, the last left there.
 *  @param {any} prefs @param {Sound} sound @param {number[]} steps */
function press(prefs, sound, ...steps) {
  for (const step of steps) {
    mock.timers.tick(150);
    slide(prefs, sound, step);
    letGo(prefs, sound);
  }
  mock.timers.tick(1000);
}
/** What's heard. @param {{ get(): number, muted(): boolean }} sound */
const heard = (sound) => (sound.muted() ? 0 : sound.get());

for (const [name, make] of Object.entries(PLAYERS)) {
  test(`${name} player, dragged down to 0 and unmuted, is as loud as before the drag`, async () => {
    const prefs = await page();
    const sound = make(prefs);
    drag(prefs, sound, 0.7, 0.6);
    drag(prefs, sound, 0.4, 0.2, 0.05, 0);
    assert.equal(heard(sound), 0);
    prefs.toggleMute(sound);
    assert.equal(heard(sound), 0.6);
    assert.equal(prefs.volume(), 0.6, "and that's the volume kept");
    prefs.toggleMute(sound);
    assert.equal(heard(sound), 0, "muted again");
    prefs.toggleMute(sound);
    assert.equal(heard(sound), 0.6);
  });

  // Source: playerPrefs.svelte.ts `slide`: "so do the arrow keys, which let go at each".
  test(`${name} player, taken down to 0 by the arrow keys and unmuted, is as loud as before them`, async () => {
    const prefs = await page();
    const sound = make(prefs);
    drag(prefs, sound, 0.6);
    press(prefs, sound, 0.55, 0.5, 0.45, 0.4, 0.35, 0.3, 0.25, 0.2, 0.15, 0.1, 0.05, 0);
    prefs.toggleMute(sound);
    assert.equal(heard(sound), 0.6);
    press(prefs, sound, 0.55, 0.5);
    press(prefs, sound, 0.3, 0.1, 0);
    const next = await page();
    const again = make(next);
    next.toggleMute(again);
    assert.equal(heard(again), 0.5, "the level left there, after a restart too");
  });

  test(`${name} player, at 0 as VODscribe quit, comes back to the volume before that`, async () => {
    const before = await page();
    const was = make(before);
    drag(before, was, 0.6);
    drag(before, was, 0.3, 0);
    const prefs = await page();
    const sound = make(prefs);
    assert.equal(heard(sound), 0, "it starts silent, as it was left");
    prefs.toggleMute(sound);
    assert.equal(heard(sound), 0.6);
  });
}

// Source: playerPrefs.svelte.ts `slide`: "it may say late that it's at a level
// on the way (embed.ts), but not a moment after".
test("a level on the way to 0, said late by a site's player, isn't what's come back to", async () => {
  const prefs = await page();
  const sound = PLAYERS["a site's"](prefs);
  drag(prefs, sound, 0.7, 0.6);
  slide(prefs, sound, 0.3, 0.05, 0);
  sound.says?.(0.05);
  letGo(prefs, sound);
  sound.says?.(0);
  prefs.toggleMute(sound);
  assert.equal(heard(sound), 0.6);
});

// Source: playerPrefs.svelte.ts `toggleMute`: "back to the volume last set,
// where a site's own controls took it to 0".
test("a site's player, taken to 0 by its own controls, comes back to the volume last set", async () => {
  const prefs = await page();
  const sound = PLAYERS["a site's"](prefs);
  drag(prefs, sound, 0.2);
  sound.says?.(0);
  prefs.toggleMute(sound);
  assert.equal(heard(sound), 0.2);
});

// Source: playerPrefs.svelte.ts `slide`: "The player's volume, which a site's own
// controls may have changed since it was set here".
test("a site's player, turned down by its own controls, then to 0 by the slider, is no louder unmuted", async () => {
  const ways = {
    drag: () => drag(prefs, sound, 0.2, 0),
    keys: () => press(prefs, sound, 0.25, 0.2, 0.15, 0.1, 0.05, 0),
  };
  const prefs = await page();
  const sound = PLAYERS["a site's"](prefs);
  for (const [name, down] of Object.entries(ways)) {
    drag(prefs, sound, 1);
    sound.says?.(0.3);
    down();
    prefs.toggleMute(sound);
    assert.equal(heard(sound), 0.3, name);
  }
});

test("the volume kept before the slider was moved is what a drag to 0 comes back to", async () => {
  kept.set("vodscribe.volume", "0.4");
  const prefs = await page();
  const sound = PLAYERS["the app's own"](prefs);
  drag(prefs, sound, 0.2, 0);
  prefs.toggleMute(sound);
  assert.equal(heard(sound), 0.4);
});

test("with no volume above 0 known, unmuting goes to full", async () => {
  kept.set("vodscribe.volume", "0");
  const prefs = await page();
  const sound = PLAYERS["the web view's"](prefs);
  prefs.toggleMute(sound);
  assert.equal(heard(sound), 1);
});
