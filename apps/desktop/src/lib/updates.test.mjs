// The app's updates as the page asks for them (updates.svelte.ts): which
// copies ask the server, at start, each day and from Settings' button, what's
// downloaded then and what the button says, and what a restart to update asks
// first. Compiled as the app's build does, with the app faked behind Tauri's
// invoke, and the updater, which counts its askings.
// node --test apps/desktop/src/lib/updates.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

const fakes = {
  "@tauri-apps/api/core": `export const invoke = (cmd) => globalThis.fake.invoke(cmd);`,
  "@tauri-apps/api/event": `export const listen = async () => () => {};`,
  "@tauri-apps/api/window": `export const getCurrentWindow = () => globalThis.fake.window;`,
  "@tauri-apps/plugin-dialog": `export const confirm = (text) => globalThis.fake.confirm(text); export const message = (text) => globalThis.fake.message(text);`,
  "@tauri-apps/plugin-process": `export const relaunch = () => globalThis.fake.relaunch();`,
  "@tauri-apps/plugin-updater": `export const check = (options) => globalThis.fake.newer(options);`,
};
// A build's `import.meta.env.DEV` is false.
const hooks = `
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
export async function resolve(specifier, context, next) {
  if (specifier === "./platform") {
    const os = new URL(context.parentURL).searchParams.get("os");
    return { url: "data:text/javascript," + encodeURIComponent("export const os = " + JSON.stringify(os)), shortCircuit: true };
  }
  if (fakes[specifier]) return { url: "data:text/javascript," + encodeURIComponent(fakes[specifier]), shortCircuit: true };
  if (specifier.startsWith("./") && !/\\.[a-z]+$/.test(specifier) && context.parentURL?.startsWith("file:"))
    return next(specifier + ".ts", context);
  return next(specifier, context);
}
export async function load(url, context, next) {
  if (!url.split("?")[0].endsWith(".svelte.ts")) return next(url, context);
  const source = stripTypeScriptTypes(await readFile(new URL(url), "utf8"), { mode: "transform" });
  const { js } = compileModule(source.replaceAll("import.meta.env.DEV", "false"), { filename: url, generate: "client" });
  return { format: "module", source: js.code, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

const HOUR = 60 * 60 * 1000;
const DAY = 24 * HOUR;
const settle = () => new Promise((r) => setImmediate(r));

/** What the app answers. @type {Record<string, unknown>} */
let answers = {};
/** How many times the server was asked for what's newer. */
let asked = 0;
/** What the server says is newer. @type {(options?: { timeout?: number }) => object | null | Promise<never>} */
let newer = () => null;
/** What downloading the version found does.
 *  @type {(onEvent: (event: object) => void, options: { timeout?: number }) => Promise<void>} */
let download = async () => {};
/** What installing the version found does. @type {() => Promise<void>} */
let install = async () => {};
/** What the updater was told of each version, in order, such as "9.9.9 downloads". @type {string[]} */
let told = [];
/** An update as the updater has it. @param {string} version */
const update = (version) => ({
  version,
  /** @param {(event: object) => void} onEvent @param {{ timeout?: number }} options */
  download: (onEvent, options) => (told.push(`${version} downloads`), download(onEvent, options)),
  install: () => (told.push(`${version} installs`), install()),
  close: async () => void told.push(`${version} freed`),
});
/** A promise to settle from outside. */
function open() {
  let done = () => {};
  let fail = (/** @type {unknown} */ _) => {};
  const promise = /** @type {Promise<void>} */ (new Promise((a, b) => ([done, fail] = [a, b])));
  return { promise, done, fail };
}
/** Whether the window is on the screen. */
let visible = true;
/** What the user saw and the app did, in order. @type {string[]} */
let done = [];
/** What the user was asked, and what they answer. @type {string[]} */
let questions = [];
/** @type {boolean | Promise<boolean>} */
let yes = true;
globalThis.fake = {
  /** @param {string} cmd */
  invoke: async (cmd) => answers[cmd],
  /** @param {{ timeout?: number }} options */
  newer: async (options) => (asked++, newer(options)),
  window: {
    isVisible: async () => visible,
    show: async () => {
      visible = true;
      done.push("window shown");
    },
  },
  /** @param {string} text */
  message: async (text) => (done.push(text), "Ok"),
  /** @param {string} text */
  confirm: async (text) => (questions.push(text), yes),
  relaunch: async () => void done.push("restarted"),
};

let copies = 0;
/**
 * The page's updates on a copy that answers `app`, with version 9.9.9 out.
 * @param {{ self_updatable: boolean, updates_from: string | null, list_jobs?: object[] | Promise<unknown>, setup_status?: object, video_downloads?: number[] | Promise<unknown> }} app
 * @param {"windows" | "mac" | "linux"} [os]
 * @returns {Promise<typeof import("./updates.svelte.ts").updates>}
 */
async function on(app, os = "windows") {
  answers = { list_jobs: [], video_downloads: [], ...app };
  questions = [];
  yes = true;
  asked = 0;
  told = [];
  download = async () => {};
  install = async () => {};
  newer = () => update("9.9.9");
  visible = true;
  done = [];
  return (await import(`./updates.svelte.ts?os=${os}&${copies++}`)).updates;
}

test("a copy that updates itself asks at start and each day, and offers what's newer", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval"] });
  const updates = await on({ self_updatable: true, updates_from: null });
  const stop = updates.start();
  await settle();
  assert.equal(asked, 1);
  assert.equal(updates.ready?.version, "9.9.9");
  assert.deepEqual([told, done], [["9.9.9 downloads"], []], "nothing installs or restarts by itself");
  assert.equal(updates.from, null);
  t.mock.timers.tick(DAY);
  await settle();
  assert.equal(asked, 2);
  stop();
});

test("a copy updated from elsewhere never asks the server, and says where from", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval"] });
  const updates = await on({ self_updatable: false, updates_from: "the AUR" });
  const stop = updates.start();
  await settle();
  t.mock.timers.tick(DAY);
  await settle();
  await updates.check(true);
  assert.equal(asked, 0);
  assert.equal(updates.ready, null);
  assert.equal(updates.from, "the AUR");
  stop();
});

test("a copy that can't update itself says so without guessing how it was installed", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval"] });
  // As a program built from source has it, whether or not a package brought it.
  const updates = await on({ self_updatable: false, updates_from: null });
  assert.equal(updates.asks, true, "till the app says it doesn't");
  updates.start()();
  await settle();
  assert.equal(updates.asks, false, "Settings says it checks for them");
  await updates.check(true);
  assert.equal(asked, 0);
  assert.equal(updates.status, "This copy can't update itself. New versions are at vodscribe.com.");
  assert.equal(updates.error, null);
});

test("a daily check that finds a version takes back what the button said before", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval"] });
  const updates = await on({ self_updatable: true, updates_from: null });
  newer = () => null;
  const stop = updates.start();
  await settle();
  await updates.check(true);
  assert.equal(updates.status, "VODscribe is up to date.");
  newer = () => update("9.9.9");
  t.mock.timers.tick(DAY);
  await settle();
  assert.deepEqual([updates.ready?.version, updates.status], ["9.9.9", null]);

  newer = () => {
    throw "offline";
  };
  await updates.check(true);
  assert.equal(updates.error, "Couldn't check for updates: offline");
  newer = () => update("9.9.9");
  t.mock.timers.tick(DAY);
  await settle();
  assert.deepEqual([updates.ready?.version, updates.error], ["9.9.9", null]);
  stop();
});

const NO_DOWNLOAD = "The update couldn't be downloaded (offline). You can download it from vodscribe.com instead.";

test("an update is offered only once it's downloaded, and Settings has how far it is", async () => {
  const updates = await on({ self_updatable: true, updates_from: null });
  const whole = open();
  let event = (/** @type {object} */ _) => {};
  download = (onEvent) => ((event = onEvent), whole.promise);
  const checked = updates.check(true);
  await settle();
  const now = () => [updates.checking, updates.downloading, updates.progress, updates.ready?.version ?? null];
  assert.deepEqual(now(), [false, "9.9.9", null, null]);
  event({ event: "Started", data: { contentLength: 200 } });
  event({ event: "Progress", data: { chunkLength: 50 } });
  event({ event: "Progress", data: { chunkLength: 50 } });
  assert.deepEqual(now(), [false, "9.9.9", 0.5, null]);
  whole.done();
  await checked;
  assert.deepEqual([updates.downloading, updates.ready?.version, updates.status], [null, "9.9.9", null]);
});

// The updater refuses a download cut short, or whose signature isn't ours, the same way as one it can't reach.
test("a download that fails in the background says nothing, and is tried once more in an hour", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval", "setTimeout"] });
  const updates = await on({ self_updatable: true, updates_from: null });
  download = async () => {
    throw "offline";
  };
  const stop = updates.start();
  await settle();
  assert.deepEqual([updates.ready, updates.downloading, updates.error, updates.status], [null, null, null, null]);
  assert.deepEqual(told, ["9.9.9 downloads", "9.9.9 freed"]);
  t.mock.timers.tick(HOUR);
  await settle();
  assert.equal(asked, 2);
  t.mock.timers.tick(DAY - HOUR - 1);
  await settle();
  assert.equal(asked, 2, "not each hour: a file that's wrong on the server is downloaded whole each time");
  download = async () => {};
  t.mock.timers.tick(1);
  await settle();
  assert.equal(updates.ready?.version, "9.9.9");
  assert.deepEqual([updates.error, done], [null, []]);
  t.mock.timers.tick(DAY - 1);
  await settle();
  assert.equal(asked, 3, "nothing to try again");
  stop();
});

test("a start with no network yet checks again in an hour, unless the page is gone", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval", "setTimeout"] });
  for (const gone of [false, true]) {
    const updates = await on({ self_updatable: true, updates_from: null });
    newer = () => {
      throw "offline";
    };
    const stop = updates.start();
    if (gone) stop();
    await settle();
    assert.equal(updates.error, null);
    newer = () => update("9.9.9");
    t.mock.timers.tick(HOUR);
    await settle();
    assert.equal(updates.ready?.version ?? null, gone ? null : "9.9.9");
    stop();
  }
});

test("a download that fails when checked by hand says why, and can be tried again", async () => {
  const updates = await on({ self_updatable: true, updates_from: null });
  download = async () => {
    throw "offline";
  };
  await updates.check(true);
  assert.deepEqual([updates.error, updates.status, updates.downloading], [NO_DOWNLOAD, null, null]);
  download = async () => {};
  await updates.check(true);
  assert.deepEqual([updates.error, updates.ready?.version], [null, "9.9.9"]);
});

// The updater's own requests never time out: one whose connection went dead, as when the computer slept, kept every
// later check from looking.
test("a server that stops answering doesn't put off the next day's check", async (t) => {
  t.mock.timers.enable({ apis: ["setInterval", "setTimeout"] });
  /** Never answers, till told to stop waiting. @param {{ timeout?: number }} [options] @returns {Promise<never>} */
  const dead = (options) =>
    new Promise((_, no) => void (options?.timeout && setTimeout(() => no("timed out"), options.timeout)));
  for (const where of ["check", "download"]) {
    const updates = await on({ self_updatable: true, updates_from: null });
    if (where === "check") newer = dead;
    else download = (_, options) => dead(options);
    const stop = updates.start();
    await settle();
    for (let hour = 0; hour < 23; hour++) {
      t.mock.timers.tick(HOUR);
      await settle();
    }
    newer = () => update("9.9.9");
    download = async () => {};
    t.mock.timers.tick(HOUR);
    await settle();
    assert.equal(updates.ready?.version, "9.9.9", where);
    stop();
  }
});

test("there's one download at a time", async () => {
  const updates = await on({ self_updatable: true, updates_from: null });
  const whole = open();
  download = () => whole.promise;
  const checks = [updates.check(false), updates.check(true)];
  await settle();
  checks.push(updates.check(true), updates.check(false));
  await settle();
  assert.deepEqual([asked, told], [1, ["9.9.9 downloads"]]);
  whole.done();
  await Promise.all(checks);
  assert.deepEqual([updates.ready?.version, told], ["9.9.9", ["9.9.9 downloads"]]);
});

test("the version that's ready stays so till a newer one is downloaded, and isn't downloaded again", async () => {
  const updates = await on({ self_updatable: true, updates_from: null });
  await updates.check(false);
  await updates.check(false);
  assert.deepEqual(
    [updates.ready?.version, told],
    ["9.9.9", ["9.9.9 downloads", "9.9.9 freed"]],
    "the one found again",
  );
  told = [];
  newer = () => {
    throw "offline";
  };
  await updates.check(false);
  assert.equal(updates.ready?.version, "9.9.9");
  newer = () => update("9.9.10");
  download = async () => {
    throw "offline";
  };
  await updates.check(false);
  assert.deepEqual([updates.ready?.version, told], ["9.9.9", ["9.9.10 downloads", "9.9.10 freed"]]);
  told = [];
  const whole = open();
  download = () => whole.promise;
  const checked = updates.check(false);
  await settle();
  assert.deepEqual([updates.ready?.version, told], ["9.9.9", ["9.9.10 downloads"]]);
  whole.done();
  await checked;
  assert.deepEqual([updates.ready?.version, told], ["9.9.10", ["9.9.10 downloads", "9.9.9 freed"]]);
  // And one that's taken back isn't offered any more.
  newer = () => null;
  await updates.check(false);
  assert.deepEqual([updates.ready, told.at(-1)], [null, "9.9.10 freed"]);
});

test("a newer version that comes while the other's question is up is the one installed", async () => {
  const updates = await on({ self_updatable: true, updates_from: null, list_jobs: [job("edit")] });
  await updates.check(false);
  let answer = (/** @type {boolean} */ _) => {};
  yes = new Promise((r) => (answer = r));
  const over = updates.install();
  await settle();
  newer = () => update("9.9.10");
  await updates.check(false);
  answer(true);
  await over;
  assert.deepEqual(told, ["9.9.9 downloads", "9.9.10 downloads", "9.9.9 freed", "9.9.10 installs"]);
  assert.deepEqual(done, ["restarted"]);
});

test("the version being installed isn't let go of for one that comes meanwhile", async () => {
  const updates = await on({ self_updatable: true, updates_from: null }, "linux");
  await updates.check(false);
  const whole = open();
  download = () => whole.promise;
  newer = () => update("9.9.10");
  const checked = updates.check(false);
  await settle();
  // The system's password prompt is up.
  const prompt = open();
  install = () => prompt.promise;
  const over = updates.install();
  await settle();
  whole.done();
  await checked;
  assert.deepEqual(told, ["9.9.9 downloads", "9.9.10 downloads", "9.9.9 installs", "9.9.10 freed"]);
  prompt.fail("refused");
  await over;
  assert.deepEqual([updates.ready?.version, updates.installing], ["9.9.9", false]);
});

test("a password prompt that's refused says so, and the update stays ready to install", async () => {
  // (A window that's out of sight on a Mac or Linux stays so.)
  for (const os of /** @type {const} */ (["mac", "linux"])) {
    const updates = await on({ self_updatable: true, updates_from: null }, os);
    await updates.check(false);
    visible = false;
    install = async () => {
      throw "refused";
    };
    await updates.install();
    assert.equal(
      updates.error,
      "The update couldn't be installed (refused). You can download it from vodscribe.com instead.",
    );
    assert.deepEqual([updates.ready?.version, updates.installing, done], ["9.9.9", false, []]);
    install = async () => {};
    await updates.install();
    assert.deepEqual([updates.error, done], [null, ["restarted"]]);
    assert.deepEqual(told, ["9.9.9 downloads", "9.9.9 installs", "9.9.9 installs"]);
  }
});

test("an installer that can't start gives the window back, says why, and starts the app again", async () => {
  const updates = await on({ self_updatable: true, updates_from: null });
  await updates.check(false);
  // On Windows the updater hides the window, then starts the installer.
  install = async () => {
    visible = false;
    throw "Access is denied.";
  };
  await updates.install();
  assert.deepEqual(done, [
    "window shown",
    "The update couldn't be installed (Access is denied.). You can download it from vodscribe.com instead.",
    "restarted",
  ]);
});

/** A job of the library's list. @param {string} kind @param {boolean} [running] */
const job = (kind, running = true) => ({ kind, id: 1, label: "One", running, progress: null });

/**
 * What Restart to update asks with `jobs` in the library's list, `videos`
 * downloading, a VOD transcribing or not (`busy`), and setup as it is
 * (`setup`): null if it goes ahead.
 * @param {{ jobs?: object[], videos?: number[], busy?: boolean, setup?: object }} [underWay]
 */
async function asks({ jobs = [], videos = [], busy = false, setup } = {}) {
  const updates = await on({
    self_updatable: true,
    updates_from: null,
    list_jobs: jobs,
    video_downloads: videos,
    setup_status: setup,
  });
  await updates.check(false);
  updates.busy = busy;
  install = async () => void done.push("installed");
  yes = false;
  await updates.install();
  assert.deepEqual(done, questions.length ? [] : ["installed", "restarted"], "installed only if nothing was asked");
  assert.ok(questions.length <= 1);
  return questions[0] ?? null;
}

// Sources: receive.rs, its module doc: a file "still being received can't be
// carried on, its drop gone"; 0.7.4: at a restart, downloads "carry on", and
// edits being rendered "start again".
test("Restart to update asks before it interrupts anything, and says what becomes of it", async () => {
  const restarts = "VODscribe restarts to update. ";
  assert.equal(await asks({ jobs: [job("edit")] }), `${restarts}The edit being rendered starts over.`);
  assert.equal(await asks({ jobs: [job("clip")] }), `${restarts}The clip being made starts over.`);
  assert.equal(await asks({ jobs: [job("receive")] }), `${restarts}The file being received has to be dropped again.`);
  assert.equal(
    await asks({ jobs: [job("receive"), job("receive")] }),
    `${restarts}The files being received have to be dropped again.`,
  );
  const goesOn = "The download in progress carries on from where it was after the restart.";
  assert.equal(await asks({ videos: [3] }), restarts + goesOn);
  assert.equal(await asks({ jobs: [job("addon")] }), restarts + goesOn);
  assert.equal(
    await asks({ jobs: [job("edit"), job("clip", false)], videos: [3], busy: true }),
    `${restarts}The VOD in progress carries on from where it was after the restart. The edit being rendered starts over.`,
  );
});

// Source: UpdateBanner.svelte: "Shown at the top of the library, or of what stands in its place (Setup, ...".
test("Restart to update asks before it stops setup's downloads", async () => {
  for (const running of [true, false]) {
    const updates = await on({ self_updatable: true, updates_from: null, setup_status: { running } });
    await updates.check(false);
    install = async () => void done.push("installed");
    await updates.install();
    const says = "VODscribe restarts to update. Setting up stops, and Download starts it again.";
    assert.deepEqual(questions, running ? [says] : []);
    assert.deepEqual(done, ["installed", "restarted"]);
  }
});

// Source: desktop speech_model.rs: "a job listed with the others ..., while the library is used", and setup.rs
// `downloading_deno`: both behind the library, and carried on from what came by the next start.
test("Restart to update says the speech model's download carries on, and Deno's", async () => {
  const carriesOn =
    "VODscribe restarts to update. The download in progress carries on from where it was after the restart.";
  assert.equal(await asks({ jobs: [job("model")] }), carriesOn);
  assert.equal(await asks({ jobs: [job("deno")], setup: { running: true } }), carriesOn);
  assert.equal(await asks({ jobs: [job("newer")] }), carriesOn);
  // It failed: nothing of it is under way.
  assert.equal(await asks({ jobs: [job("model", false)] }), null);
});

test("Restart to update goes ahead when nothing it interrupts is under way", async () => {
  assert.equal(await asks(), null);
  // Waiting, or a removed VOD being erased: the next start goes on with them.
  assert.equal(await asks({ jobs: [job("clip", false), job("edit", false), job("erase")] }), null);
});

test("told not now, the update stays ready, and the next press asks again and installs it", async () => {
  const updates = await on({ self_updatable: true, updates_from: null, list_jobs: [job("edit")] });
  await updates.check(false);
  yes = false;
  await updates.install();
  assert.deepEqual([updates.ready?.version, updates.installing, updates.error], ["9.9.9", false, null]);
  yes = true;
  await updates.install();
  assert.equal(questions.length, 2);
  assert.deepEqual(told, ["9.9.9 downloads", "9.9.9 installs"]);
  assert.deepEqual(done, ["restarted"]);
});

// Source: updates.svelte.ts `soon`: "an update may be the way out of what holds the app up".
test("Restart to update waits three seconds for the app, then asks about what's known", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const never = new Promise(() => {});
  for (const busy of [true, false]) {
    const updates = await on({ self_updatable: true, updates_from: null, list_jobs: never, video_downloads: never });
    install = async () => void done.push("installed");
    await updates.check(false);
    updates.busy = busy;
    const over = updates.install();
    t.mock.timers.tick(2999);
    await settle();
    assert.deepEqual([questions, done], [[], []], "not waited for");
    t.mock.timers.tick(1);
    await over;
    const vod = "VODscribe restarts to update. The VOD in progress carries on from where it was after the restart.";
    assert.deepEqual(questions, busy ? [vod] : []);
    assert.deepEqual(done, ["installed", "restarted"]);
  }
});

test("Restart to update clicked again while it asks asks once and installs once", async () => {
  const updates = await on({ self_updatable: true, updates_from: null, list_jobs: [job("edit")] });
  await updates.check(false);
  install = async () => void done.push("installed");
  let answer = (/** @type {boolean} */ _) => {};
  yes = new Promise((r) => (answer = r));
  const both = [updates.install(), updates.install()];
  await settle();
  both.push(updates.install());
  answer(true);
  await Promise.all(both);
  assert.equal(questions.length, 1);
  assert.deepEqual(done, ["installed", "restarted"]);
});
