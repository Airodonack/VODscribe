// The app's updates as the page asks for them (updates.svelte.ts): which
// copies ask the server, at start, each day and from Settings' button, what
// the button then says, and what a restart to update asks first. Compiled as the app's build does, with the app
// faked behind Tauri's invoke, and the updater, which counts its askings.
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
  "@tauri-apps/plugin-updater": `export const check = () => globalThis.fake.newer();`,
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

const DAY = 24 * 60 * 60 * 1000;
const settle = () => new Promise((r) => setImmediate(r));

/** What the app answers. @type {Record<string, unknown>} */
let answers = {};
/** How many times the server was asked for what's newer. */
let asked = 0;
/** What the server says is newer. @type {() => object | null} */
let newer = () => null;
/** What downloading the version found does. @type {() => Promise<void>} */
let download = async () => {};
/** What installing the version found does. @type {() => Promise<void>} */
let install = async () => {};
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
  newer: async () => (asked++, newer()),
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
  download = async () => {};
  newer = () => ({
    version: "9.9.9",
    download: () => download(),
    install: () => install(),
  });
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
  assert.equal(updates.available?.version, "9.9.9");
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
  assert.equal(updates.available, null);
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
  newer = () => ({ version: "9.9.9" });
  t.mock.timers.tick(DAY);
  await settle();
  assert.deepEqual([updates.available?.version, updates.status], ["9.9.9", null]);

  newer = () => {
    throw "offline";
  };
  await updates.check(true);
  assert.equal(updates.error, "Couldn't check for updates: offline");
  newer = () => ({ version: "9.9.9" });
  t.mock.timers.tick(DAY);
  await settle();
  assert.deepEqual([updates.available?.version, updates.error], ["9.9.9", null]);
  stop();
});

test("an update that doesn't download says so and leaves the app as it was", async () => {
  const updates = await on({ self_updatable: true, updates_from: null });
  await updates.check(false);
  download = async () => {
    throw "offline";
  };
  await updates.install();
  assert.equal(
    updates.error,
    "The update couldn't be installed (offline). You can download it from vodscribe.com instead.",
  );
  assert.equal(updates.installing, false);
  assert.deepEqual(done, []);
});

test("a window that's out of sight on a Mac or Linux stays so when an update fails", async () => {
  for (const os of /** @type {const} */ (["mac", "linux"])) {
    const updates = await on({ self_updatable: true, updates_from: null }, os);
    await updates.check(false);
    visible = false;
    download = async () => {
      throw "offline";
    };
    await updates.install();
    assert.equal(
      updates.error,
      "The update couldn't be installed (offline). You can download it from vodscribe.com instead.",
    );
    assert.equal(updates.installing, false);
    assert.deepEqual(done, []);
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
 * What Update and restart asks with `jobs` in the library's list, `videos`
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
test("Update and restart asks before it interrupts anything, and says what becomes of it", async () => {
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
test("Update and restart asks before it stops setup's downloads", async () => {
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
test("Update and restart says the speech model's download carries on, and Deno's", async () => {
  const carriesOn =
    "VODscribe restarts to update. The download in progress carries on from where it was after the restart.";
  assert.equal(await asks({ jobs: [job("model")] }), carriesOn);
  assert.equal(await asks({ jobs: [job("deno")], setup: { running: true } }), carriesOn);
  // It failed: nothing of it is under way.
  assert.equal(await asks({ jobs: [job("model", false)] }), null);
});

test("Update and restart goes ahead when nothing it interrupts is under way", async () => {
  assert.equal(await asks(), null);
  // Waiting, or a removed VOD being erased: the next start goes on with them.
  assert.equal(await asks({ jobs: [job("clip", false), job("edit", false), job("erase")] }), null);
});

// Source: 0.7.4: "Updating asks before interrupting a render": the update can
// take minutes to download, and work begun meanwhile is interrupted too.
test("an update asks once it's downloaded about work begun meanwhile", async () => {
  const restarts = "VODscribe restarts to update. ";
  const render = `${restarts}The edit being rendered starts over.`;
  /** What's asked with `before` under way at the click and `after` once it's downloaded.
   *  @param {object[]} before @param {object[]} after @param {boolean} [agreed] */
  const during = async (before, after, agreed = true) => {
    const updates = await on({ self_updatable: true, updates_from: null, list_jobs: before });
    await updates.check(false);
    install = async () => void done.push("installed");
    download = async () => {
      answers.list_jobs = after;
      yes = agreed;
    };
    await updates.install();
    return { questions, done, installing: updates.installing };
  };
  const gone = ["installed", "restarted"];
  assert.deepEqual(await during([], [job("edit")]), { questions: [render], done: gone, installing: true });
  assert.deepEqual(await during([], [job("edit")], false), { questions: [render], done: [], installing: false });
  // Already agreed to, or over by now: not asked about again.
  assert.deepEqual(await during([job("edit")], [job("edit")]), { questions: [render], done: gone, installing: true });
  assert.deepEqual(await during([job("edit")], []), { questions: [render], done: gone, installing: true });
  assert.deepEqual(await during([job("edit")], [job("edit"), job("receive")]), {
    questions: [render, `${render} The file being received has to be dropped again.`],
    done: gone,
    installing: true,
  });
});

// Source: updates.svelte.ts `soon`: "an update may be the way out of what holds the app up".
test("Update and restart waits three seconds for the app, then asks about what's known", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const never = new Promise(() => {});
  install = async () => void done.push("installed");
  for (const busy of [true, false]) {
    const updates = await on({ self_updatable: true, updates_from: null, list_jobs: never, video_downloads: never });
    await updates.check(false);
    updates.busy = busy;
    const over = updates.install();
    t.mock.timers.tick(2999);
    await settle();
    assert.deepEqual([questions, done], [[], []], "not waited for");
    t.mock.timers.tick(1);
    await settle();
    // And as long again once it's downloaded.
    t.mock.timers.tick(3000);
    await over;
    const vod = "VODscribe restarts to update. The VOD in progress carries on from where it was after the restart.";
    assert.deepEqual(questions, busy ? [vod] : []);
    assert.deepEqual(done, ["installed", "restarted"]);
  }
});

test("Update and restart clicked again while it asks asks once and installs once", async () => {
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
