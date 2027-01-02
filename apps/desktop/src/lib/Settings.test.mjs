// What Settings says when something asked for there doesn't work
// (Settings.svelte): why, beside its own button, in its own section; and what
// it says of the graphics card. The page is rendered as text with the rest of
// it faked, and the shell refuses the one command a spec names. What's kept of
// deleted clips, and the question before it's deleted, in Storage.
// node --test apps/desktop/src/lib/Settings.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";
import { loadStoresWithShell } from "./shellFake.mjs";

loadStoresWithShell();

/** What the fakes below ask of the specs: the shell, the page's section, and what it can try. @type {any} */
const page = globalThis;

// What Settings imports, faked but for api.ts and attempt.svelte.ts. A page
// rendered as text has no buttons to press: what they try is `page.tries`'s,
// for a spec to run, and the page to be rendered again with how it went. Nor
// does it ask the app anything as it opens: what `gpu_status` answered is
// `page.gpu`, there from the start.
const component = "export default function Part() {}";
const fakes = {
  "@tauri-apps/plugin-opener": `export const openUrl = async () => {
    if (globalThis.noBrowser) throw "No such file or directory (os error 2)";
  };`,
  "./appSettings.svelte": `
    export const settings = {
      get value() { return globalThis.settings ?? null; },
      get error() { return globalThis.unsaved; },
    };`,
  "./ask": `export const ask = async (...said) => { globalThis.asked?.push(said); return globalThis.answer ?? true; };`,
  "./attempt.svelte": `
    import { Attempt as Real } from ${JSON.stringify(import.meta.resolve("./attempt.svelte.ts"))};
    export class Attempt extends Real {
      constructor(act) {
        super(act);
        return globalThis.tries(this);
      }
    }`,
  "./dragout": `export const CODEC_NAMES = {}, QUALITY_NAMES = {};`,
  "./settingsWindow.svelte": `
    export const SECTIONS = [], settingsWindow = { get section() { return globalThis.section; } };`,
  "./toasts.svelte": `export const toast = {};`,
  "./updates.svelte": `export const CANNOT = "This copy can't.", updates = globalThis.updates;`,
  "./videos.svelte": `export const givenAsks = () => "", videosLeft = () => null;`,
  "./Controls.svelte": component,
  "./DeleteAll.svelte": component,
  "./DownloadStep.svelte": component,
  "./EmoteProviders.svelte": component,
  "./Icon.svelte": component,
  "./Progress.svelte": `export default function Progress(out, { value, indeterminate }) {
    out.push(indeterminate ? "[so far unknown]" : "[" + value * 100 + "%]");
  }`,
  "./Tip.svelte": component,
};
const hooks = `
import { readFile } from "node:fs/promises";
import { compile } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
const page = (url) => url?.endsWith("/Settings.svelte");
export async function resolve(specifier, context, next) {
  if ((page(context.parentURL) || context.parentURL?.endsWith("/openLink.ts")) && fakes[specifier])
    return { url: "data:text/javascript," + encodeURIComponent(fakes[specifier]), shortCircuit: true };
  return next(specifier, context);
}
export async function load(url, context, next) {
  if (!page(url)) return next(url, context);
  const source = await readFile(new URL(url), "utf8");
  const asked = source.replace("let gpu = $state<GpuStatus | null>(null)", "let gpu = $state(globalThis.gpu ?? null)");
  if (asked === source) throw new Error("Settings keeps what gpu_status answered some other way");
  const held = asked.replace(
    "let heldBytes = $state<number | null>(null);",
    "let heldBytes = $state(globalThis.held ?? null); globalThis.deletesHeld = deleteHeldClips;",
  );
  if (held === asked) throw new Error("Settings keeps what held_clips_size answered some other way");
  const { js } = compile(held, { filename: url, generate: "server" });
  return { format: "module", source: js.code, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

/** What the page has of the app's updates (updates.svelte.ts). */
page.updates = { asks: true, from: null, ready: null, downloading: null };

/** The command the app refuses. @type {string | null} */
let refuses = null;
page.shell = {
  listen: async () => () => {},
  invoke: async (/** @type {string} */ command) => {
    if (command === refuses) throw "Refused.";
    return command === "delete_all_videos" ? { kept: 0, given: 0 } : undefined;
  },
};

const { render } = await import("svelte/server");
const { default: Settings } = await import("./Settings.svelte");

/** What the page was told of each Repair: whether it deleted all it does. @type {boolean[]} */
let cleared = [];

/** The page rendered as `body`, as text. @param {string} body */
const words = (body) =>
  body
    .replace(/<[^>]*>/g, "")
    .replace(/\s+/g, " ")
    .trim();

/** Settings › `section` as text, once everything its buttons try has been tried, and the app refused `command`:
 *  from its button `button` on. @param {string} section @param {string} button @param {string} command */
async function refused(section, button, command) {
  page.section = section;
  refuses = command;
  cleared = [];
  /** Kept from the first rendering for the next. @type {any[]} */
  const kept = [];
  const text = () => {
    let at = 0;
    page.tries = (/** @type {any} */ made) => {
      kept[at] ??= made;
      return kept[at++];
    };
    const props = { oncleared: (/** @type {boolean} */ whole) => cleared.push(whole) };
    return words(render(Settings, { props }).body);
  };
  text();
  for (const attempt of kept) await attempt.run();
  const all = text();
  return all.slice(all.indexOf(button));
}

test("a Repair that's refused says why under its button, in Help", async () => {
  const text = await refused("help", "Repair VODscribe…", "clear_cache");
  assert.ok(text.startsWith("Repair VODscribe… Refused. Repair deletes"), text);
});

test("setup is looked at again after a Repair, one that stopped partway too", async () => {
  await refused("help", "Repair VODscribe…", "clear_cache");
  assert.deepEqual(cleared, [false]);
  await refused("help", "Repair VODscribe…", "nothing");
  assert.deepEqual(cleared, [true]);
});

test("Delete all downloaded videos says why it didn't work under its button, in Storage", async () => {
  const text = await refused("storage", "Delete all downloaded videos…", "delete_all_videos");
  assert.ok(text.startsWith("Delete all downloaded videos… Refused. Fetched video"), text);
});

test("Delete fetched video says why it didn't work under its button, in Storage", async () => {
  const text = await refused("storage", "Delete fetched video", "clear_footage");
  assert.equal(text, "Delete fetched video Refused.");
});

/** What Delete their files… asks, answered `answer`, with `held` bytes of them: the question, its buttons, what the app
 *  was asked to do for it, and the page after. @param {number} held @param {boolean} answer */
async function deletesHeld(held, answer) {
  page.section = "storage";
  refuses = null;
  Object.assign(page, { held, answer, asked: [] });
  /** @type {string[]} */
  const ran = [];
  const { invoke } = page.shell;
  page.shell.invoke = (/** @type {string} */ command) => {
    ran.push(command);
    return invoke(command);
  };
  page.tries = (/** @type {any} */ made) => made;
  try {
    // (Rendered once its text is asked for.)
    assert.match(render(Settings, { props: { oncleared() {} } }).body, /Delete their files…/);
    ran.length = 0;
    await page.deletesHeld();
    return { asked: page.asked, ran };
  } finally {
    page.shell.invoke = invoke;
    page.held = page.answer = page.asked = null;
  }
}

test("what deleted clips take is said in Storage only while some is kept", async () => {
  page.held = 1.2e9;
  const text = await refused("storage", "Deleted clips", "nothing");
  page.held = 0;
  const none = await refused("storage", "", "nothing");
  page.held = null;
  assert.match(text, /^Deleted clips When you delete a clip whose video isn't on this computer, its file is kept/);
  assert.match(text, /It goes when VODscribe next starts, or sooner once undo can't reach it\./);
  assert.match(text, /Deleted clips take 1\.2 GB now\. Delete their files…$/);
  for (const nothing of [none, await refused("storage", "", "nothing")]) assert.doesNotMatch(nothing, /Deleted clips/);
});

test("deleting deleted clips' files asks first, and Keep keeps them", async () => {
  const { asked, ran } = await deletesHeld(1.2e9, false);
  const [[question, ...buttons], ...more] = asked;
  assert.equal(
    question,
    "Delete the files of the clips you've deleted (1.2 GB)? " +
      "Undo then has to make those clips again, and can't if their video is gone.",
  );
  assert.deepEqual([buttons, more], [["Delete the files", "Keep"], []]);
  assert.deepEqual(ran, []);
});

test("answered yes, they're deleted and what's left is asked for again", async () => {
  const { asked, ran } = await deletesHeld(1.2e9, true);
  assert.equal(asked.length, 1);
  assert.deepEqual(ran, ["delete_held_clips", "held_clips_size"]);
});

test("deleted clips' files say why one couldn't be deleted under their button, and what's left", async () => {
  page.held = 1.2e9;
  const { invoke } = page.shell;
  // (The page rendered again has what the app answered last.)
  page.shell.invoke = async (/** @type {string} */ command) =>
    command === "held_clips_size" ? (page.held = 3e8) : invoke(command);
  try {
    const text = await refused("storage", "Deleted clips take", "delete_held_clips");
    assert.equal(text, "Deleted clips take 300 MB now. Delete their files… Refused.");
  } finally {
    page.shell.invoke = invoke;
    page.held = null;
  }
});

test("the downloaded videos' Open folder says why it didn't open under its button, in Storage", async () => {
  const text = await refused("storage", "Open folder", "open_videos_dir");
  assert.ok(text.startsWith("Open folder Delete all downloaded videos… Refused. Fetched video"), text);
});

test("the library's Open folder says why it didn't open under its button, in Privacy", async () => {
  const text = await refused("privacy", "Open folder", "open_data_dir");
  assert.ok(text.startsWith("Open folder Refused. More about privacy"), text);
});

test("a link that can't be opened says its address under it, in Privacy and Help", async () => {
  page.noBrowser = true;
  try {
    const privacy = await refused("privacy", "More about privacy", "nothing");
    assert.match(privacy, /^More about privacy Licenses Couldn't open \S+\/privacy Couldn't open \S+\/licenses$/);
    const help = await refused("help", "Get help", "nothing");
    assert.match(help, /^Get help or report a problem Couldn't open \S+\/support Reset and repair/);
  } finally {
    page.noBrowser = false;
  }
});

test("with nothing refused, no section says anything of it", async () => {
  for (const section of ["transcription", "storage", "privacy", "help"])
    assert.doesNotMatch(await refused(section, "", "nothing"), /Refused/, section);
});

test("a setting that couldn't be saved says why in the section it was changed in, above it", async () => {
  // appSettings.svelte.ts `error`, of any change and of Reset settings.
  page.unsaved = "Your settings can't be saved: No space left on device (os error 28)";
  try {
    for (const section of [
      "transcription",
      "appearance",
      "controls",
      "storage",
      "encoding",
      "updates",
      "privacy",
      "help",
    ]) {
      const text = await refused(section, "", "nothing");
      assert.ok(text.startsWith(page.unsaved), `${section}: ${text}`);
      assert.equal(text.split(page.unsaved).length, 2, `said twice in ${section}`);
    }
  } finally {
    page.unsaved = null;
  }
});

/** Settings › Transcription as text, `device` chosen, on a computer whose card has `card`'s memory (MB), the add-on
 *  installed or not, a VOD being transcribed with the card or not.
 *  @param {{ total_mb: number, free_mb: number }} card
 *  @param {{ device?: string, installed?: boolean, transcribing?: boolean, downloaded_bytes?: number }} [rest] */
async function withCard(card, { device = "gpu", installed = true, transcribing = false, downloaded_bytes = 0 } = {}) {
  page.settings = { device };
  page.gpu = {
    supported: true,
    installed,
    installing: false,
    progress: null,
    worker: true,
    gpu: { name: "GeForce", ...card },
    min_free_mb: 3500,
    transcribing,
    download_bytes: installed ? 0 : 3e9 - downloaded_bytes,
    downloaded_bytes: installed ? 3e9 : downloaded_bytes,
  };
  const text = await refused("transcription", "", "nothing");
  page.settings = page.gpu = null;
  return text;
}

// A card with less memory in all than a VOD needs free never takes one
// (crates/core gpu.rs `MIN_FREE_MB`).
test("a card too small to transcribe with is said to be, and isn't offered the add-on", async () => {
  const text = await withCard({ total_mb: 2048, free_mb: 1900 }, { device: "cpu", installed: false });
  assert.match(text, /Needs a graphics card with at least 4 GB of memory\./);
  assert.doesNotMatch(text, /Download/);
});

test("the add-on a card too small for it has already can be removed", async () => {
  const whole = await withCard({ total_mb: 2048, free_mb: 1900 });
  assert.match(whole, /Needs a graphics card with at least 4 GB of memory\..*Remove GPU add-on/);
  assert.doesNotMatch(whole, /for now/);
  const part = await withCard({ total_mb: 2048, free_mb: 1900 }, { installed: false, downloaded_bytes: 1e9 });
  assert.match(part, /Remove what's downloaded/);
  assert.doesNotMatch(part, /Download the rest/);
});

test("a card without the memory free for a VOD is said to be only to who chose it", async () => {
  const card = { total_mb: 8192, free_mb: 1500 };
  assert.match(await withCard(card), /too little memory free, so VODs use the processor for now\. They need 3\.5 GB/);
  assert.doesNotMatch(await withCard(card, { device: "cpu" }), /for now/);
  assert.doesNotMatch(await withCard({ total_mb: 8192, free_mb: 7000 }), /for now/);
});

test("the memory a VOD of ours takes on the card isn't said to be missing", async () => {
  const text = await withCard({ total_mb: 8192, free_mb: 1500 }, { transcribing: true });
  assert.doesNotMatch(text, /for now/);
});

// updates.svelte.ts `asks` ("not one built from source"): it said it checks at every start and once a day.
test("a copy that can't update itself doesn't say it checks for updates", () => {
  page.tries = (/** @type {any} */ made) => made;
  const said = (/** @type {string} */ section, /** @type {boolean} */ asks) => {
    page.section = section;
    page.updates.asks = asks;
    return words(render(Settings, { props: { oncleared() {} } }).body);
  };
  assert.match(said("updates", true), /VODscribe checks at every start and once a day/);
  assert.match(said("privacy", true), /, to check for updates and download them, /);
  assert.match(said("updates", false), /^(Settings )?.*Updates This copy can't\./);
  assert.doesNotMatch(said("updates", false), /checks at every start|Check for updates/);
  assert.doesNotMatch(said("privacy", false), /updates/);
  page.updates.asks = true;
});

test("Settings' button says what the update is doing, and restarts once it's ready", () => {
  page.tries = (/** @type {any} */ made) => made;
  page.section = "updates";
  const before = page.updates;
  const said = (/** @type {object} */ state) => {
    page.updates = Object.assign(before, { checking: false, downloading: null, ready: null, installing: false }, state);
    const text = words(render(Settings, { props: { oncleared() {} } }).body);
    return text.match(/only when you say so\. (.*) Video downloader/)?.[1];
  };
  assert.equal(said({}), "Check for updates");
  assert.equal(said({ checking: true }), "Checking…");
  assert.equal(said({ downloading: "9.9.9", progress: null }), "Downloading 9.9.9… [so far unknown]");
  assert.equal(said({ downloading: "9.9.9", progress: 0.5 }), "Downloading 9.9.9… [50%]");
  assert.equal(said({ ready: { version: "9.9.9" } }), "Restart to update to 9.9.9");
  assert.equal(said({ ready: { version: "9.9.9" }, downloading: "9.9.10" }), "Restart to update to 9.9.9");
  assert.equal(said({ ready: { version: "9.9.9" }, installing: true }), "Updating…");
  said({});
});
