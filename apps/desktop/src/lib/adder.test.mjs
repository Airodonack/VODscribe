// Adding VODs to the library (adder.svelte.ts), the page's store loaded as the
// app's build does, with the shell behind it faked: a link's lookup and a
// file's reading answer when the test says.
// node --test apps/desktop/src/lib/adder.test.mjs
import assert from "node:assert/strict";
import { test } from "node:test";
import { loadStoresWithShell } from "./shellFake.mjs";

loadStoresWithShell();
const stored = await import("./stored.ts");

/** @typedef {{ cmd: string, args: any, resolve: (v: any) => void, reject: (e: any) => void }} Call */

/** The shell's side of adding: every request is held until the test answers it, but
 *  for the page's choices, kept in `choices`. @param {Record<string, string>} [choices] */
function shell(choices = {}) {
  /** @type {Call[]} */
  const waiting = [];
  /** Every request made, in order. @type {{ cmd: string, args: any }[]} */
  const asked = [];
  /** @type {any} */ (globalThis).shell = {
    listen: async () => () => {},
    invoke: (/** @type {string} */ cmd, /** @type {any} */ args) => {
      if (cmd === "kept_choices") return Promise.resolve(choices);
      if (cmd === "keep_choice") {
        choices[args.key] = args.value;
        return Promise.resolve();
      }
      asked.push({ cmd, args });
      if (cmd === "cancel_add") {
        // A link being looked up stops, and so does a file being read.
        for (const c of waiting) {
          if (c.args.ticket !== args.ticket) continue;
          if (c.cmd === "add_vod") c.reject("canceled");
          if (c.cmd === "add_files") c.resolve({ vods: [], errors: ["canceled"] });
        }
        return Promise.resolve();
      }
      return new Promise((resolve, reject) => waiting.push({ cmd, args, resolve, reject }));
    },
  };
  /** Waits until the shell holds a request `cmd` (for `arg`, a url or a path), and takes it. */
  const request = async (/** @type {string} */ cmd, /** @type {string} */ arg) => {
    for (let turn = 0; turn < 1000; turn++) {
      const i = waiting.findIndex((c) => c.cmd === cmd && (c.args.url ?? c.args.paths?.[0]) === arg);
      if (i >= 0) return waiting.splice(i, 1)[0];
      await new Promise((r) => setImmediate(r));
    }
    throw new Error(`no ${cmd} ${arg} was asked for; asked: ${JSON.stringify(asked)}`);
  };
  return {
    asked,
    choices,
    /** The VOD's id a link's lookup answers with. */
    async found(/** @type {string} */ url, /** @type {number} */ id, /** @type {number | null} */ duration = null) {
      (await request("add_vod", url)).resolve({ vod: { id, duration }, created: true });
    },
    async failed(/** @type {string} */ url, /** @type {string} */ why) {
      (await request("add_vod", url)).reject(why);
    },
    async read(/** @type {string} */ path, /** @type {number[]} */ ids, /** @type {string[]} */ errors = []) {
      (await request("add_files", path)).resolve({ vods: ids.map((id) => ({ id })), errors });
    },
    async unreadable(/** @type {string} */ path, /** @type {string} */ why) {
      (await request("add_files", path)).reject(why);
    },
    /** @param {string} cmd @param {string} arg */
    held: (cmd, arg) => waiting.some((c) => c.cmd === cmd && (c.args.url ?? c.args.paths?.[0]) === arg),
  };
}

let copies = 0;
/** An adder of its own, the ids it was told to open, and with each the moment to open it at. */
async function adder(/** @type {import("./adder.svelte.ts").Pane | undefined} */ pane = undefined) {
  const { Adder } = await import(`./adder.svelte.ts?copy=${copies++}`);
  /** @type {number[]} */
  const opened = [];
  /** @type {[number, number | undefined][]} */
  const moments = [];
  const onadded = (/** @type {number} */ id, /** @type {number | undefined} */ at) => {
    opened.push(id);
    moments.push([id, at]);
  };
  /** @type {import("./adder.svelte.ts").Adder} */
  const a = new Adder(onadded, pane);
  return { a, opened, moments };
}
const labels = (/** @type {import("./adder.svelte.ts").Adder} */ a) => a.pending.map((p) => p.label);
/** Waits for the first stand-in's turn. @param {import("./adder.svelte.ts").Adder} a */
async function started(a) {
  for (let turn = 0; turn < 1000 && !a.pending.at(-1)?.started; turn++) await idle();
  assert.ok(a.pending.at(-1)?.started, "its turn never came");
}
const idle = () => new Promise((r) => setImmediate(r));

// 0.3.0: "Links and files being added show in the library right away, with a spinner, and ✕ cancels one."
test("a link being added shows at once as a stand-in that starts on its turn, and is opened when it's in", async () => {
  const s = shell();
  const { a, opened } = await adder();
  const added = a.link("https://www.twitch.tv/videos/1");
  assert.deepEqual(labels(a), ["twitch.tv/videos/1"], "a link without its scheme and www");
  assert.equal(a.adding, true);
  await s.found("https://www.twitch.tv/videos/1", 7);
  assert.equal(await added, true);
  assert.deepEqual(a.pending, []);
  assert.equal(a.adding, false);
  assert.equal(a.error, null);
  assert.deepEqual(opened, [7]);
});

// adder.svelte.ts `Pending.started`: "Its turn has come (till then it waits behind the others)."
test("a stand-in waiting behind another isn't started till its turn", async () => {
  const s = shell();
  const { a } = await adder();
  void a.link("https://a.example/1");
  void a.link("https://b.example/2");
  await idle();
  assert.deepEqual(
    a.pending.map((p) => [p.label, !!p.started]),
    [
      ["b.example/2", false],
      ["a.example/1", true],
    ],
    "the newest first, as the library shows VODs",
  );
  assert.equal(s.held("add_vod", "https://b.example/2"), false, "its lookup isn't asked for yet");
  await s.found("https://a.example/1", 1);
  await idle();
  assert.deepEqual(labels(a), ["b.example/2"], "the one that came in is gone, the one waiting stays");
  await s.found("https://b.example/2", 2);
});

// adder.svelte.ts `Adder.link`: "its VOD, or null if it failed"; `error`: "What went wrong, one line per failure".
test("a link that fails says why, and isn't opened", async () => {
  const s = shell();
  const { a, opened } = await adder();
  const added = a.link("https://a.example/1");
  await s.failed("https://a.example/1", "Unsupported URL");
  assert.equal(await added, false);
  assert.equal(a.error, "Unsupported URL");
  assert.deepEqual(a.pending, []);
  assert.deepEqual(opened, []);
});

// 0.2.1: "A link pasted while dropped links or files are still being added waits its turn, and the errors of both show together, instead of the Add button coming back early."
test("a link pasted while others are added waits its turn, and the errors of both show together", async () => {
  const s = shell();
  const { a } = await adder();
  a.items(["https://a.example/1"], false);
  const pasted = a.link("https://b.example/2");
  await s.failed("https://a.example/1", "first failed");
  await idle();
  assert.equal(a.adding, true, "the Add button doesn't come back early");
  assert.equal(a.error, null, "nothing is shown till all are done");
  await s.failed("https://b.example/2", "second failed");
  assert.equal(await pasted, false);
  assert.equal(a.adding, false);
  assert.equal(a.error, "first failed\nsecond failed");
});

// adder.svelte.ts `Adder.#enqueue`: errors are of one run of the queue; the next starts with none.
test("what an earlier add reported is gone when the next one starts", async () => {
  const s = shell();
  const { a } = await adder();
  const first = a.link("https://a.example/1");
  await s.failed("https://a.example/1", "no");
  await first;
  assert.equal(a.error, "no");
  const second = a.link("https://b.example/2");
  assert.equal(a.error, null, "put away as the next is added");
  await s.found("https://b.example/2", 3);
  await second;
  assert.equal(a.error, null);
});

// adder.svelte.ts `Adder.items`: "Adds what was dropped or picked: the links in it".
test("a link is taken out of the text dropped, whatever spaces and words are round it", async () => {
  const s = shell();
  const { a, opened } = await adder();
  a.items(["", "  look at https://www.youtube.com/watch?v=abc now  ", "   "], false);
  assert.deepEqual(labels(a), ["youtube.com/watch?v=abc"]);
  await s.found("https://www.youtube.com/watch?v=abc", 4);
  await idle();
  assert.deepEqual(opened, [4]);
});

// adder.svelte.ts `Adder.items`: "Adds what was dropped or picked: the links in it".
test("every link in the text dropped is added, several on a line too", async () => {
  const s = shell();
  const { a, opened } = await adder();
  a.items(["part 1 https://a.example/1, part 2 https://b.example/2", "https://c.example/3"], false);
  assert.deepEqual(labels(a), ["c.example/3", "b.example/2", "a.example/1"]);
  await s.found("https://a.example/1", 1);
  await s.found("https://b.example/2", 2);
  await s.found("https://c.example/3", 3);
  await idle();
  assert.deepEqual(opened, [1]);
  assert.equal(a.error, null);
});

// adder.svelte.ts `Adder.pasted`: "Adds what was pasted, a link or several, and opens the first that's in."
test("several links pasted together are each added, however the box runs them together", async () => {
  const [one, two] = ["https://www.youtube.com/watch?v=aaaaaaaaaaa", "https://www.twitch.tv/videos/2"];
  for (const text of [`${one} ${two}`, `${one}${two}`, `${one},${two}`, ` ${one}; ${two} `]) {
    const s = shell();
    const { a, opened } = await adder();
    const left = a.pasted(text);
    await s.found(one, 1);
    await s.found(two, 2);
    assert.equal(await left, "", text);
    assert.deepEqual(opened, [1], text);
    assert.equal(s.asked.filter((r) => r.cmd === "add_vod").length, 2, text);
  }
});

// adder.svelte.ts `Adder.pasted`: "Gives back what's left to add: the text, or of several links those that failed."
test("of the links pasted, those that failed are left in the box", async () => {
  const s = shell();
  const { a } = await adder();
  const left = a.pasted("https://a.example/1 https://b.example/2 https://c.example/3 https://d.example/4");
  a.cancel(/** @type {any} */ (a.pending.find((p) => p.label === "d.example/4")).key);
  await s.failed("https://a.example/1", "no");
  await s.found("https://b.example/2", 2);
  await s.failed("https://c.example/3", "nor this");
  assert.equal(await left, "https://a.example/1 https://c.example/3", "not one canceled");
  assert.equal(a.error, "a.example/1: no\nc.example/3: nor this");
  const one = a.pasted("https://a.example/1");
  await s.failed("https://a.example/1", "no");
  assert.equal(await one, "https://a.example/1");
  const words = a.pasted("no link");
  await s.failed("no link", "That isn't a link.");
  assert.equal(await words, "no link");
});

test("a link that was added isn't left in the box when something else dropped meanwhile isn't a link", async () => {
  const s = shell();
  const { a } = await adder();
  const left = a.pasted("https://a.example/1 https://b.example/2");
  await s.found("https://a.example/1", 1);
  await idle();
  a.items(["not a link"], false);
  await s.found("https://b.example/2", 2);
  assert.equal(await left, "");
  await idle();
  assert.equal(a.error, "“not a link” isn't a link.");
});

// adder.svelte.ts `linksIn`: "but for one that's part of another's address".
test("a link within another's address stays part of it", async () => {
  const s = shell();
  const { a } = await adder();
  for (const url of [
    "https://web.archive.org/web/2020/https://www.youtube.com/watch?v=abc",
    "https://a.example/out?to=https://b.example/2",
    "https://a.example/out?https://b.example/2",
  ]) {
    const left = a.pasted(url);
    await s.found(url, 1);
    assert.equal(await left, "");
  }
});

// adder.svelte.ts `Adder.items`: "(only from a real file drop or the file picker, `allowFiles`) the files."
test("text that isn't a link isn't a file unless files were dropped or picked", async () => {
  const s = shell();
  const { a } = await adder();
  const long = "x".repeat(100);
  a.items(["hello", long], false);
  await idle();
  assert.equal(a.error, `“hello” isn't a link.\n“${"x".repeat(80)}…” isn't a link.`);
  assert.deepEqual(s.asked, [], "nothing was asked of the app");
  assert.equal(a.adding, false);
});

// adder.svelte.ts `Adder.items`: nothing to add changes nothing.
test("nothing dropped, or only blanks, adds nothing and shows nothing", async () => {
  const s = shell();
  const { a } = await adder();
  a.error = "an earlier error";
  a.items([], true);
  a.items(["  ", ""], true);
  assert.equal(a.adding, false);
  assert.deepEqual(a.pending, []);
  assert.equal(a.error, "an earlier error");
  assert.deepEqual(s.asked, []);
});

// adder.svelte.ts header: "files are probed with ffmpeg"; `Adder.items`: "A file at a time".
test("files are added a file at a time, the first one opened, and what couldn't be added shown", async () => {
  const s = shell();
  const { a, opened } = await adder();
  a.items(["/videos/one.mp4", "/videos/two.mp4"], true);
  assert.deepEqual(labels(a), ["two.mp4", "one.mp4"]);
  await idle();
  assert.equal(s.held("add_files", "/videos/two.mp4"), false, "the second isn't read while the first is");
  await s.read("/videos/one.mp4", [11]);
  await s.read("/videos/two.mp4", [], ["two.mp4: no video in it"]);
  await idle();
  assert.deepEqual(opened, [11]);
  assert.equal(a.error, "two.mp4: no video in it");
  assert.deepEqual(a.pending, []);
});

// adder.svelte.ts header: "the first VOD of each add is opened (`onadded`), to watch, clip or transcribe."
test("of the links and files dropped together, only the first one added is opened", async () => {
  const s = shell();
  const { a, opened } = await adder();
  a.items(["https://a.example/1", "https://b.example/2", "/videos/c.mp4"], true);
  await s.failed("https://a.example/1", "no");
  await s.found("https://b.example/2", 22);
  await s.read("/videos/c.mp4", [33]);
  await idle();
  assert.deepEqual(opened, [22], "the first that came in, not the first asked");
  assert.equal(a.error, "a.example/1: no");
});

const TALK = "https://www.youtube.com/watch?v=noa29qsTc4g";

// adder.svelte.ts header: "at the moment its link asks for if it does (`momentOf`), which goes no further than that".
test("a link with a time opens its VOD at it, and is looked up without it", async () => {
  const s = shell();
  const { a, moments } = await adder();
  const added = a.pasted(`${TALK}&t=83s`);
  await s.found(TALK, 7, 3600);
  assert.equal(await added, "");
  assert.deepEqual(moments, [[7, 83]]);
  // Dropped on the window or an edit, as selected text has it.
  a.items(["see https://www.twitch.tv/videos/2971289997?t=0h0m30s"], false);
  await s.found("https://www.twitch.tv/videos/2971289997", 8, 70);
  await idle();
  assert.deepEqual(moments.slice(1), [[8, 30]]);
});

test("a time that isn't one, or is past the VOD's end, opens it as a link without one", async () => {
  const s = shell();
  const { a, moments } = await adder();
  for (const t of ["abc", "-5", "70", "9999"]) {
    const added = a.link(`${TALK}&t=${t}`);
    await s.found(TALK, 7, 70);
    await added;
  }
  assert.deepEqual(moments, Array(4).fill([7, undefined]));
  // One whose length the site didn't say may have it.
  const added = a.link(`${TALK}&t=9999`);
  await s.found(TALK, 7, null);
  await added;
  assert.deepEqual(moments.at(-1), [7, 9999]);
});

test("of several links with times, the one that opens does at its own", async () => {
  const s = shell();
  const { a, moments } = await adder();
  const [one, two] = ["https://youtu.be/aaaaaaaaaaa", "https://www.twitch.tv/videos/2"];
  const left = a.pasted(`https://youtu.be/gone?t=5 ${one}?t=83 ${two}?t=1h2m3s`);
  await s.failed("https://youtu.be/gone", "no");
  await s.found(one, 1, 3600);
  await s.found(two, 2, 7200);
  assert.equal(await left, "https://youtu.be/gone?t=5", "one that failed is in the box as it was pasted");
  assert.deepEqual(moments, [[1, 83]]);
});

// "That video is private." alone, of three links dropped together, said nothing of which it was.
test("a link that fails among several says which it was", async () => {
  const app = shell();
  const { a } = await adder();
  a.items(["https://www.youtube.com/watch?v=one", "https://kick.com/video/two"], true);
  await app.failed("https://www.youtube.com/watch?v=one", "That video is private.");
  await app.found("https://kick.com/video/two", 2);
  await idle();
  assert.equal(a.error, "youtube.com/watch?v=one: That video is private.");
});

// 0.3.0: "✕ cancels one." adder.svelte.ts `Adder.cancel`: "one waiting is skipped".
test("a link waiting is canceled at once and never asked for", async () => {
  const s = shell();
  const { a, opened } = await adder();
  a.items(["https://a.example/1", "https://b.example/2"], false);
  const waiting = a.pending.find((p) => p.label === "b.example/2");
  a.cancel(/** @type {any} */ (waiting).key);
  assert.deepEqual(labels(a), ["a.example/1"]);
  await s.found("https://a.example/1", 5);
  await idle();
  assert.equal(
    s.asked.some((r) => r.cmd === "add_vod" && r.args.url === "https://b.example/2"),
    false,
  );
  assert.equal(a.error, null);
  assert.deepEqual(opened, [5]);
  assert.equal(a.adding, false);
});

// adder.svelte.ts `Adder.cancel`: "a link being looked up or a file being read is stopped".
test("a link being looked up is stopped when canceled, and its stopping isn't an error", async () => {
  const s = shell();
  const { a, opened } = await adder();
  const added = a.link("https://a.example/1");
  await started(a);
  a.cancel(a.pending[0].key);
  assert.deepEqual(a.pending, []);
  assert.equal(await added, false);
  assert.equal(a.error, null);
  assert.deepEqual(opened, []);
  assert.equal(a.adding, false);
});

test("a file being read is stopped when canceled, and what waits behind it goes on", async () => {
  const s = shell();
  const { a, opened } = await adder();
  // On a drive that never answers.
  a.items(["/network/one.mp4", "/videos/two.mp4"], true);
  await started(a);
  a.cancel(a.pending.at(-1)?.key ?? 0);
  assert.deepEqual(labels(a), ["two.mp4"], "its stand-in is gone at once");
  await s.read("/videos/two.mp4", [9]);
  await idle();
  assert.deepEqual(opened, [9]);
  assert.equal(a.error, null);
});

// adder.svelte.ts `Adder.cancel`: "One in just before stays, but isn't opened".
test("a file that comes in as it's canceled isn't opened", async () => {
  const s = shell();
  const { a, opened } = await adder();
  a.items(["/videos/one.mp4"], true);
  await started(a);
  const answered = s.read("/videos/one.mp4", [8]);
  a.cancel(a.pending[0].key);
  await answered;
  await idle();
  assert.deepEqual(opened, []);
  assert.equal(a.error, null);
});

test("a link that comes in as it's canceled isn't opened", async () => {
  const s = shell();
  const { a, opened } = await adder();
  const added = a.link("https://a.example/1");
  await started(a);
  const { key } = a.pending[0];
  await s.found("https://a.example/1", 4);
  a.cancel(key);
  assert.equal(await added, false);
  assert.deepEqual(opened, []);
});

// CHANGELOG 0.3.0: "Drop files and links anywhere". adder.svelte.ts `Pane`:
// "hidden, toasts say it instead (files dropped anywhere still add), with a way to it".
test("with the library hidden, a file dropped says it's being added, and why it couldn't be", async () => {
  const { toast } = await import("./toasts.svelte.ts");
  toast.hide();
  const s = shell();
  let hidden = true;
  const { a } = await adder({ hidden: () => hidden, show: () => void (hidden = false) });
  a.items(["/videos/notes.pdf"], true);
  assert.equal(toast.shown?.message, "Adding…");
  await s.read("/videos/notes.pdf", [], ["notes.pdf isn't a video."]);
  await idle();
  assert.deepEqual([toast.shown?.message, toast.shown?.error], ["notes.pdf isn't a video.", true]);
  toast.shown?.action?.run();
  assert.equal(hidden, false, "its button shows the library, where the error is too");
  assert.equal(a.error, "notes.pdf isn't a video.");

  hidden = true;
  toast.hide();
  a.items(["/videos/one.mp4"], true);
  await s.read("/videos/one.mp4", [1]);
  await idle();
  assert.equal(toast.shown, null, "one that's added opens: nothing more to say");

  hidden = false;
  a.items(["/videos/notes.pdf"], true);
  await s.read("/videos/notes.pdf", [], ["notes.pdf isn't a video."]);
  await idle();
  assert.equal(toast.shown, null, "with the library there, it's said in it");
});

// adder.svelte.ts `Adder.items`: "A file at a time, so one canceled before its turn is skipped."
test("a file canceled before its turn is skipped", async () => {
  const s = shell();
  const { a, opened } = await adder();
  a.items(["/videos/one.mp4", "/videos/two.mp4"], true);
  a.cancel(/** @type {any} */ (a.pending.find((p) => p.label === "two.mp4")).key);
  await s.read("/videos/one.mp4", [1]);
  await idle();
  assert.equal(
    s.asked.some((r) => r.cmd === "add_files" && r.args.paths[0] === "/videos/two.mp4"),
    false,
  );
  assert.deepEqual(opened, [1]);
  assert.equal(a.adding, false);
});

/** The app started again, with the choices the one before kept. @param {Record<string, string>} choices */
async function restarted(choices) {
  const s = shell({ ...choices });
  await stored.start();
  return { s, ...(await adder()) };
}

// adder.svelte.ts `Adder.takeUp`: "Adds what was still waiting as the app quit. None of it is opened: what was open then is."
test("what's still waiting as the app quits is added at the next start, and not opened", async () => {
  const before = shell();
  const { a, opened: openedBefore } = await adder();
  a.items(["https://a.example/1", "https://b.example/2", "https://c.example/3", "/videos/d.mp4"], true);
  a.cancel(/** @type {any} */ (a.pending.find((p) => p.label === "c.example/3")).key);
  void a.link("https://e.example/5");
  await before.found("https://a.example/1", 1);
  // Quit as the second is looked up.
  await idle();
  assert.deepEqual(openedBefore, [1]);
  assert.equal(before.held("add_vod", "https://b.example/2"), true);
  const { s, a: next, opened } = await restarted(before.choices);
  next.takeUp();
  assert.deepEqual(labels(next), ["d.mp4", "e.example/5", "b.example/2"], "not one added, nor one canceled");
  await s.found("https://b.example/2", 2);
  await s.failed("https://e.example/5", "no");
  await s.read("/videos/d.mp4", [4]);
  await idle();
  assert.deepEqual(opened, []);
  assert.equal(next.error, "e.example/5: no");
  assert.deepEqual(next.pending, []);
  const { s: later, a: last } = await restarted(s.choices);
  last.takeUp();
  assert.deepEqual(last.pending, [], "added, or failed: not again at the start after");
  assert.deepEqual(later.asked, []);
});

// adder.svelte.ts `Adder.takeUp`: a list that can't be read is none.
test("a kept list of what waits that can't be read adds nothing", async () => {
  for (const kept of ["{", "5", "null", ""]) {
    const { s, a } = await restarted({ "vodscribe.adding": kept });
    a.takeUp();
    assert.deepEqual(a.pending, [], kept);
    assert.deepEqual(s.asked, [], kept);
  }
});

// adder.svelte.ts `Adder.#nextKey`: "the add's ticket in the app, so it starts somewhere new each launch: a reloaded window's keys don't meet tickets left from before."
test("each launch of the page starts its stand-in keys somewhere new", async () => {
  shell();
  const first = await adder();
  const second = await adder();
  void first.a.link("https://a.example/1");
  void second.a.link("https://a.example/1");
  assert.notEqual(first.a.pending[0].key, second.a.pending[0].key);
  assert.ok(first.a.pending[0].key > 2 ** 20, "not from 0 up");
});

// adder.svelte.ts header: "Links go through the app's check"; `Adder.items`: `https?://`.
test("a link with http, in any case, is a link", async () => {
  const s = shell();
  const { a } = await adder();
  a.items(["see HTTP://a.example/1 and"], false);
  assert.deepEqual(labels(a), ["a.example/1"]);
  await s.found("HTTP://a.example/1", 1);
});

// adder.svelte.ts `Adder.items`: a name of eighty characters is shown whole, a longer one cut.
test("a name of exactly eighty characters in the error isn't cut", async () => {
  shell();
  const { a } = await adder();
  const name = "y".repeat(80);
  a.items([name], false);
  await idle();
  assert.equal(a.error, `“${name}” isn't a link.`);
});

// adder.svelte.ts `Adder.items`: a file the app can't read is a failure shown with the others.
test("a file the app fails to read is shown as an error", async () => {
  const s = shell();
  const { a, opened } = await adder();
  a.items(["/videos/one.mp4"], true);
  await s.unreadable("/videos/one.mp4", "disk gone");
  await idle();
  assert.equal(a.error, "disk gone");
  assert.deepEqual(opened, []);
  assert.deepEqual(a.pending, []);
});

// serde, which gives the page the files picked: "path contains invalid UTF-8 characters".
test("a file picked whose name isn't text is said to need another, not that the picker didn't open", async () => {
  const { pickerFailed } = await import("./adder.svelte.ts");
  assert.equal(
    pickerFailed("path contains invalid UTF-8 characters"),
    "One of those files has letters in its name VODscribe can't read. Rename it, then choose them again.",
  );
  assert.equal(pickerFailed("no portal"), "The file picker didn't open: no portal. Drop the files here instead.");
});
