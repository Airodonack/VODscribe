// What parts of the page say by the state they're in, rendered as text
// (componentText.mjs) with their stores faked: each is a sentence that was
// shown and wasn't so.
// node --test apps/desktop/src/lib/words.test.mjs
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { readdir, readFile } from "node:fs/promises";
import { test } from "node:test";
import { textOf } from "./componentText.mjs";

const at = (/** @type {string} */ name) => new URL(`./${name}.svelte`, import.meta.url);

// PlayerBar.svelte's captions button: all of a VOD transcribed with nothing said in it has no captions, and "Transcribe
// to get captions" sent the user to do again what gave none.
test("a VOD transcribed whole that has no captions isn't said to need transcribing", async () => {
  const bar = { player: null, playing: false, now: 0, duration: 60, volume: 1, muted: false, rate: 1, fps: 30 };
  const said = async (/** @type {boolean} */ transcribed) =>
    (await textOf(at("PlayerBar"), { ...bar, captionsAvailable: false, captionsOn: false, transcribed })).titles;
  assert.ok((await said(false)).includes("Transcribe to get captions"));
  const titles = await said(true);
  assert.ok(titles.includes("This VOD has no captions"), titles.join(", "));
  assert.ok(!titles.some((title) => /^Transcribe/.test(title)), titles.join(", "));
});

// EditView.svelte's bar is the same one, and an edit has no Transcribe: with all of its VODs transcribed and nothing
// said in it, the button still said "Transcribe to get captions".
test("an edit without captions isn't said to need transcribing", async () => {
  /** What its page gives the bar. @type {Record<string, unknown>} */
  let bar = {};
  await textOf(
    at("EditView"),
    { vods: new Map(), onopenvod: () => {} },
    {
      "./PlayerPanel.svelte": { default: (/** @type {any} */ page, /** @type {any} */ { controls }) => controls(page) },
      "./PlayerBar.svelte": { default: (/** @type {any} */ _, /** @type {any} */ props) => (bar = props) },
    },
  );
  const { titles } = await textOf(at("PlayerBar"), { ...bar, player: null, actions: undefined });
  assert.ok(titles.includes("This edit has no captions"), titles.join(", "));
});

// Settings › Controls: on a clip bar Enter opens a picked clip in the editor, or renames one that isn't; the
// legend had Enter rename it, and an Alt-drag on the Clip button, which any drag of it does.
test("the legend of what's always the same says what Enter does to a clip", async () => {
  const { text } = await textOf(at("Controls"), {});
  assert.match(text, /Enter opens a picked clip in the editor, or renames one that isn't/);
  assert.doesNotMatch(text, /Enter or F2 renames/);
});

// Library.svelte's add box in the web demo: the app adds a link, and transcribing it is a step of its own
// (adder.svelte.ts: "Adding doesn't transcribe").
test("the demo's add box doesn't say that adding a link transcribes it", async () => {
  const demo = { "./demo": { DEMO: true, demoOff: (/** @type {string} */ why) => ({ title: why }) } };
  const { titles } = await textOf(at("Library"), { rows: [], selectedId: null }, demo);
  const add = titles.filter((title) => /video link/.test(title));
  assert.ok(add.length > 0, titles.join(", "));
  for (const title of add) assert.match(title, /then transcribe it on your computer/);
});

// TranscriptHead.svelte, where a chat's fetch failed (`Vod.chat_error`): "…asked for the chat.. 1,234 messages" in the
// tooltip, and the line beside it cut inside a word.
test("why a chat couldn't be fetched is cut after a whole word, and ends in one full stop", async () => {
  const head = async (/** @type {string} */ why, chatCount = 0) => {
    const vod = { id: 7, platform: "twitch", chat: "failed", chat_error: why, status: "done" };
    const props = { vod, timelineVod: null, lineCount: 0, chatCount, chatProgress: null, chatError: null };
    const { text, titles } = await textOf(at("TranscriptHead"), {
      ...props,
      hasChat: true,
      showChat: false,
      named: [],
    });
    return { text, title: titles.find((title) => title.startsWith(why.slice(0, 12))) };
  };
  const answered = await head("Twitch answered 503 when asked for the chat.", 1234);
  assert.match(answered.title ?? "", /asked for the chat\. 1,234 messages fetched before it stopped/);
  const long = await head("Twitch sent something that isn't chat, or not all of the page asked for.");
  assert.match(long.text, /Couldn't fetch chat: Twitch sent something that isn't chat, or not…/);
  assert.equal(long.title, "Twitch sent something that isn't chat, or not all of the page asked for.");
});

// What failed is tried again by a button that says so, the same everywhere: a VOD's row and a part of its transcript
// had "Retry", and the chat, an edit's footage and the start's own pages "Try again".
test("a button that does again what failed says Try again", () => {
  const folder = new URL("./", import.meta.url);
  const files = readdirSync(folder).filter((name) => name.endsWith(".svelte"));
  const saying = (/** @type {RegExp} */ word) =>
    files.filter((name) =>
      word.test(readFileSync(new URL(name, folder), "utf8").replace(/<!--[^]*?-->|^\s*(\/\/|\*).*$/gm, "")),
    );
  assert.deepEqual(saying(/\bRetry\b/), []);
  for (const name of ["VodRow.svelte", "Transcript.svelte"]) assert.ok(saying(/\bTry again\b/).includes(name), name);
});

// A screen reader speaks what comes up on its own only where the page says to: 0.7.4's errors of transcribing, of setup
// and of an update were only to be seen.
test("an error that comes up is spoken by a screen reader", async () => {
  // How something in view stands, which isn't news: a row or a bar with its error in its words.
  const standing = ["EditView", "TranscriptHead", "VodRow"];
  const folder = new URL("./", import.meta.url);
  let seen = 0;
  for (const file of (await readdir(folder)).filter((name) => name.endsWith(".svelte"))) {
    if (standing.includes(file.replace(".svelte", ""))) continue;
    const source = (await readFile(new URL(file, folder), "utf8")).replace(
      /<script[^]*?<\/script>|<style[^]*?<\/style>/g,
      "",
    );
    for (const { 0: tag, index } of source.matchAll(/<(?:p|span|div)\b[^>]*class="[^"]*\berror-text\b[^>]*>/g)) {
      const around = source.slice(0, index).trimEnd();
      const spoken = /role="(alert|status)"/.test(tag) || /role="alert">$/.test(around);
      assert.ok(spoken, `${file}: ${tag}`);
      seen++;
    }
  }
  assert.ok(seen > 15, `${seen} errors found`);
});

// UpdateBanner.svelte: nothing of an update is said before it's here, and a download that fails says nothing.
test("the banner shows once an update is ready to install, with what went wrong installing it", async () => {
  const updates = {};
  const banner = async (/** @type {object} */ state) => {
    Object.assign(updates, { ready: null, downloading: null, installing: false, error: null }, state);
    return (await textOf(at("UpdateBanner"), {}, { "./updates.svelte": { updates } })).text;
  };
  assert.equal(await banner({ downloading: "9.9.9", error: "offline" }), "");
  const ready = { version: "9.9.9" };
  assert.equal(await banner({ ready }), "VODscribe 9.9.9 is ready. Restart to update What's new");
  assert.equal(await banner({ ready, installing: true }), "Updating to 9.9.9…");
  assert.match(await banner({ ready, error: "It was refused." }), /is ready\. Restart to update .* It was refused\.$/);
});

// 0.7.4 said a newer version was out only in the library and in Settings, which whoever may need it most never sees:
// with a library that won't open or needs a newer version, or not set up yet.
test("a newer version is offered on the screens shown instead of the library", async () => {
  const banner = "./UpdateBanner.svelte";
  /** Whether the component `name` shows the banner with `props`. @param {string} name @param {object} props */
  const offered = async (name, props) => {
    let shown = false;
    await textOf(at(name), { ...props }, { [banner]: { default: () => void (shown = true) } });
    return shown;
  };
  assert.ok(await offered("LibraryProblem", { error: "file is not a database", wrong: "library" }));
  assert.ok(await offered("NewerLibrary", { copy: null, from: null }));
  const status = { yt_dlp: false, ffmpeg: false, model: false, js_runtime: false, model_bytes: 1, running: false };
  assert.ok(await offered("Setup", { status, onchange: () => {} }));
});
