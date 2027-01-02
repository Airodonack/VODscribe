// Ctrl+C, Ctrl+X and Ctrl+V (copyPaste.ts, with bulk.ts, where.ts and
// clipboardText.ts as they are), the app faked: the copy answers when the
// test says, and a paste goes ahead only with the last copy's text.
// node --test apps/desktop/src/lib/copyPaste.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

// copyPaste.ts's imports from the app, and bulk.ts's, are the fakes below,
// each kept on globalThis.fake for the test to read; bulk, where,
// clipboardText and writes are the .ts files they are.
const both = {
  "./api": `export const api = globalThis.fake.api;
    export const docKey = (doc) => doc.kind + ":" + doc.id;`,
  "./clips.svelte": `export const clips = globalThis.fake.clips;`,
  "./cuts.svelte": `export const cuts = globalThis.fake.cuts;`,
  "./edits.svelte": `export const edits = globalThis.fake.edits;`,
  "./keys.svelte": `export const is = (e, id) => e.id === id; export const bindingsOf = (id) => [id];`,
  "./selection.svelte": `export const snippets = globalThis.fake.snippets;
    export const library = globalThis.fake.library;
    export const count = (parts) => parts.filter(([n]) => n > 0).map(([n, one, many]) => n + " " + (n === 1 ? one : many)).join(" and ");`,
  "./toasts.svelte": `export const toast = globalThis.fake.toast;`,
  "./undo": `export const undoOf = (doc) => ({ label: "Undo", run: () => void globalThis.fake.undone.push(doc) });`,
};
const fakes = {
  "/copyPaste.ts": {
    ...both,
    "@tauri-apps/plugin-clipboard-manager": `export const writeText = (text) => globalThis.fake.write(text);`,
    svelte: `export const tick = async () => {};`,
    "./demo": `export let DEMO = false; globalThis.fake.website = (on) => void (DEMO = on);
      export const keysForApp = () => true;`,
  },
  "/bulk.ts": {
    ...both,
    "./actions": `export const removeEntries = async () => {};`,
    "./demo": `export const DEMO = false;`,
    "./dragout": `export const carrySet = () => {}, forgetHidden = () => {}; export const pullStretch = async () => null;
      export const exportStretches = async () => {}; export const stretchSaid = () => "";`,
    "./media": `export const inEdit = () => undefined;`,
    "./speechModel.svelte": `export const speechModel = {};`,
    "./playerKeys": `export const isEscape = () => false;`,
    "./where": `export const where = () => globalThis.fake.where;`,
  },
};
const hooks = `
const fakes = ${JSON.stringify(fakes)};
export async function resolve(specifier, context, next) {
  const parent = Object.keys(fakes).find((f) => context.parentURL?.endsWith(f));
  if (parent && fakes[parent][specifier])
    return { url: "data:text/javascript," + encodeURIComponent(fakes[parent][specifier]), shortCircuit: true };
  if (parent === "/copyPaste.ts" && ["./bulk", "./where", "./clipboardText", "./writes"].includes(specifier))
    return next(specifier + ".ts", context);
  if (context.parentURL?.endsWith("/clipboardText.ts") && specifier === "./platform")
    return next(specifier + ".ts", context);
  return next(specifier, context);
}`;
register("data:text/javascript," + encodeURIComponent(hooks));

/** Lets the copy in flight answer. */
let answer = () => {};
/** What the paste, or the taking out, in flight waits for before it answers; null to answer at once. @type {Promise<void> | null} */
let held = null;
/** Holds the next answer (a paste's, a taking out's): the function lets it go, and what follows it run. */
function hold() {
  let go = () => {};
  held = new Promise((done) => (go = () => done(undefined)));
  return async () => {
    go();
    held = null;
    await new Promise((r) => setTimeout(r, 0));
  };
}
const fake = {
  /** The clips deleted, by each call. @type {number[][]} */
  deleted: [],
  /** The clips cut (held for a paste), by each call. @type {number[][]} */
  cut: [],
  /** What each edit's removeFrom was asked: pieces, stretches, clips, cut, which edit. @type {unknown[][]} */
  removed: [],
  /** Where Undo was asked. @type {unknown[]} */
  undone: [],
  /** What the toasts said, with their action if any. @type {{ message: string, action?: { run: () => void } }[]} */
  toasts: [],
  toast: {
    /** @param {string} message @param {{ run: () => void }} [action] */
    show: (message, action) => void fake.toasts.push({ message, action }),
    /** @param {string} message */
    error: (message) => void fake.toasts.push({ message }),
  },
  api: {
    /** @param {unknown[]} items */
    copyItems: (items) => {
      fake.copies.push(items);
      return new Promise((done) => (answer = () => done(items.map(said))));
    },
    /** @param {string} text */
    copiedText: async (text) => void (fake.held = text),
    /** @param {number[]} ids */
    deleteClips: async (ids) => void fake.deleted.push(ids),
    /** @param {number[]} ids */
    cutClips: async (ids) => void fake.cut.push(ids),
    /** @param {unknown[]} args */
    pasteItems: async (...args) => {
      fake.pastes.push(args);
      await held;
      return args.at(-1) === fake.held ? fake.pasted : null;
    },
  },
  /** What each copy was asked to take. @type {unknown[][]} */
  copies: [],
  /** The last copy's text, as the app has it. @type {string | null} */
  held: null,
  /** The system's clipboard; null if it can't be written. @type {string | null} */
  clipboard: "",
  /** @param {string} text */
  write: async (text) => {
    if (fake.clipboard === null) throw new Error("no clipboard");
    fake.clipboard = text;
  },
  /** Whether an edit's removeFrom fails. */
  refused: false,
  /** What a paste answers. @type {unknown} */
  pasted: null,
  /** Makes the page the website's, or the app's again (demo.ts). @type {(on: boolean) => void} */
  website: () => {},
  /** The text of the page selected. */
  text: "",
  /** Whether a dialog is up. */
  modal: false,
  /** What each paste was asked: its target, on the bar or not, at, after, text. @type {unknown[][]} */
  pastes: [],
  /** Where Ctrl+V acts (where.ts `where`, faked). @type {string | null} */
  where: null,
  clips: {
    /** @type {{ kind: string, id: number } | null} */
    doc: { kind: "vod", id: 1 },
    /** @type {{ id: number }[]} */
    shown: [],
    hovered: null,
    error: null,
    news: 0,
    /** The clips a paste answered with. @type {unknown[]} */
    took: [],
    /** @param {unknown[]} made */
    answered: (made) => void fake.clips.took.push(...made),
    reload() {},
  },
  cuts: {
    /** @type {{ kind: string, id: number } | null} */
    doc: null,
    /** @type {{ start: number, end: number } | null} */
    selection: null,
    /** @type {number | null} */
    piece: null,
    justCut: false,
    acts: 0,
    acted() {
      this.acts++;
      this.justCut = false;
    },
    /** @type {number | null} */
    selected: null,
    /** @type {{ id: number, start: number }[]} */
    all: [],
    now: 0,
    length: 0,
    /** @param {{ kind: string, id: number } | null} doc */
    isOf(doc) {
      return !!doc && !!this.doc && doc.kind === this.doc.kind && doc.id === this.doc.id;
    },
    clearSelection() {
      this.selection = null;
    },
  },
  edits: {
    /** @type {number | null} */
    openId: null,
    /** @type {{ id: number, snippet_of: { kind: string, id: number } | null, ranges?: unknown[] } | null} */
    open: null,
    /** The library's edits, with what each plays. @type {{ id: number, ranges: unknown[] }[]} */
    list: [],
    news: 0,
    /** The stretch at the playhead, as the edit's view tells it. @type {(() => { start: number, end: number } | undefined) | null} */
    stretchHere: null,
    /** Where the player was asked to go. @type {{ time: number, play?: boolean } | null} */
    wanted: null,
    /** The edits shown as a paste left them. @type {unknown[]} */
    shown: [],
    /** @param {unknown} view */
    took: (view) => void fake.edits.shown.push(view),
    /** @param {unknown[]} args */
    removeFrom: async (...args) => {
      fake.removed.push(args);
      fake.cuts.justCut = false;
      await held;
      return !fake.refused && fake.edits.takes;
    },
    /** What taking things out does: "taken", or "deleted" (all of a clip). */
    takes: "taken",
  },
  snippets: {
    /** @type {({ kind: string, id: number } | { kind: string, start: number, end: number })[]} */
    items: [],
    get size() {
      return this.items.length;
    },
    clear() {
      this.items = [];
    },
    /** @param {(item: any) => boolean} still */
    keep(still) {
      this.items = this.items.filter(still);
    },
    /** @param {({ kind: string, id: number })[]} items */
    set(items) {
      this.items = items;
    },
  },
  library: {
    picking: false,
    /** @type {{ kind: string, id: number }[]} */
    items: [],
  },
};
/** What the app says of `item` copied (clipboard.rs `CopiedSaid`): a second of file 1, from its start or the stretch's.
 *  @param {any} item */
function said(item) {
  const start = item.from ?? item.start ?? 0;
  const end = item.to ?? item.end ?? 1;
  return {
    kind: item.kind === "clip" ? "clip" : "stretch",
    title: "Hello there",
    first: { vodId: 1, vodTitle: "My file", start, end },
    pieces: 1,
    length: end - start,
  };
}
Object.assign(globalThis, {
  fake,
  window: { getSelection: () => ({ isCollapsed: !fake.text, toString: () => fake.text }) },
  document: {
    /** @param {string} selector */
    querySelector: (selector) => (fake.modal && selector.includes("aria-modal") ? {} : null),
    activeElement: null,
  },
});
const { clipboardKey, clipboardPaste, legendBindings } = await import("./copyPaste.ts");

/** VOD 1 open, its clips 1, 2 and 3 on the clip bar, `picked` of them picked. @param {number[]} picked */
function reset(picked) {
  fake.deleted.length = 0;
  fake.cut.length = 0;
  fake.removed.length = 0;
  fake.undone.length = 0;
  fake.edits.openId = null;
  fake.toasts.length = 0;
  fake.clips.doc = { kind: "vod", id: 1 };
  fake.clips.shown = [{ id: 1 }, { id: 2 }, { id: 3 }];
  fake.snippets.items = picked.map((id) => ({ kind: "clip", id }));
  Object.assign(fake, { copies: [], pastes: [], held: null, clipboard: "", pasted: null, text: "", modal: false });
  Object.assign(fake.cuts, {
    doc: { kind: "vod", id: 1 },
    selection: null,
    selected: null,
    justCut: false,
    all: [],
    now: 0,
    length: 10,
  });
  Object.assign(fake.edits, { open: null, list: [], wanted: null, shown: [], stretchHere: null, takes: "taken" });
  Object.assign(fake.library, { picking: false, items: [] });
  fake.clips.took = [];
  fake.where = "timeline";
}
/** Ctrl+X pressed (as keys.svelte.ts would match it): true if the app took it. */
const cut = () => clipboardKey(/** @type {any} */ ({ id: "edit.cut", repeat: false, target: null }), () => undefined);
/** The copy answers, and what follows it runs. */
async function copied() {
  answer();
  await new Promise((r) => setTimeout(r, 0));
}

test("Ctrl+X takes out the clips picked, with Undo for their clip bar", async () => {
  reset([1, 3]);
  assert.equal(cut(), true);
  await copied();
  assert.deepEqual(fake.cut, [[1, 3]]);
  assert.deepEqual(fake.snippets.items, []);
  fake.toasts.at(-1)?.action?.run();
  assert.deepEqual(fake.undone, [{ kind: "vod", id: 1 }]);
});

test("Ctrl+X takes out the clips it copied, not another clicked while the copy is made", async () => {
  reset([1]);
  cut();
  fake.snippets.items = [{ kind: "clip", id: 2 }];
  await copied();
  assert.deepEqual(fake.cut, [[1]]);
});

test("Ctrl+X takes out the clips it copied, not those of another VOD opened meanwhile", async () => {
  reset([1]);
  cut();
  fake.clips.doc = { kind: "vod", id: 2 };
  fake.clips.shown = [{ id: 7 }];
  fake.snippets.items = [{ kind: "clip", id: 7 }];
  await copied();
  assert.deepEqual(fake.cut, [[1]]);
  fake.toasts.at(-1)?.action?.run();
  assert.deepEqual(fake.undone, [{ kind: "vod", id: 1 }]);
});

// Decided for 0.7.3: Ctrl+X cuts for a paste, so the clips it takes off a bar
// keep their files until the clipboard is overwritten or the app quits.
test("Ctrl+X holds the clips it takes off a VOD's bar for a paste, not deleted", async () => {
  reset([2]);
  cut();
  await copied();
  assert.deepEqual([fake.cut, fake.deleted], [[[2]], []]);
});

test("Ctrl+X holds the clips it takes off an edit's bar for a paste, not deleted", async () => {
  reset([2]);
  fake.clips.doc = fake.cuts.doc = { kind: "edit", id: 5 };
  fake.edits.openId = 5;
  cut();
  await copied();
  assert.deepEqual(fake.removed, [[[], [], [2], true, 5]]);
  assert.deepEqual(fake.deleted, []);
});

/** Ctrl+V's paste, bringing what was copied: true if the app took it. */
function paste() {
  let taken = false;
  clipboardPaste(
    /** @type {any} */ ({
      defaultPrevented: false,
      target: null,
      clipboardData: { getData: () => "copied" },
      preventDefault: () => (taken = true),
    }),
  );
  return taken;
}

test("Ctrl+V on an edit's timeline goes after the stretch picked, not at the playhead", async () => {
  reset([]);
  fake.clips.doc = { kind: "edit", id: 5 };
  Object.assign(fake.cuts, { doc: { kind: "edit", id: 5 }, selection: null, selected: null, now: 0.5, length: 10 });
  // An Alt-click picked 2-3 s; the playhead stayed at 0.5 s.
  fake.snippets.items = [{ kind: "segment", start: 2, end: 3 }];
  assert.equal(paste(), true);
  await new Promise((r) => setTimeout(r, 0));
  assert.deepEqual(fake.pastes, [[{ kind: "edit", id: 5 }, false, 3, null, "copied"]]);
});

// Source for the tests below, unless one names its own: copyPaste.ts, module
// doc; CHANGELOG.md, 0.7.1 ("Copy and paste clips.", "Cut clips with Ctrl+X.").

const EDIT = { kind: "edit", id: 5 };
/** Edit 5 open, clips 1 to 3 on its clip bar, nothing selected, the playhead at 0.5 s, the pointer on its timeline. */
function openEdit() {
  reset([]);
  fake.clips.doc = EDIT;
  Object.assign(fake.cuts, { doc: EDIT, now: 0.5 });
  Object.assign(fake.edits, { openId: 5, open: { id: 5, snippet_of: null } });
}
/** Key `id` pressed (as keys.svelte.ts would match it): true if the app took it. @param {string} id @param {object} more */
const press = (id, more = {}) =>
  clipboardKey(/** @type {any} */ ({ id, repeat: false, target: null, ...more }), () => undefined);
/** What an event's target inside `what` is. @param {string} what */
const inside = (what) => ({
  /** @param {string} selector */
  closest: (selector) => (selector.split(", ").includes(what) ? {} : null),
});
/** The web view's paste of `text`: true if the app took it. @param {string | null} text @param {object} more */
function pasteOf(text, more = {}) {
  let taken = false;
  const e = { defaultPrevented: false, target: null, clipboardData: { getData: () => text }, ...more };
  clipboardPaste(/** @type {any} */ ({ ...e, preventDefault: () => (taken = true) }));
  return taken;
}
/** Copies the stretch 1-2 s of edit 5, then lets it go: its text on the clipboard. */
async function copyStretch() {
  fake.cuts.selection = { start: 1, end: 2 };
  press("edit.copy");
  await copied();
  fake.cuts.selection = null;
  fake.toasts.length = 0;
}
/** What a paste into edit 5 that went in at `span` answers. @param {[number, number]} span */
const wentIn = (span) => ({ clips: [], found: [], view: { edit: EDIT }, span, dropped: 0, refused: 0 });
/** Lets a paste answer, and what follows it run. */
const pasted = () => new Promise((r) => setTimeout(r, 0));

test("Ctrl+C on an edit's timeline copies the stretch selected, and leaves it there", async () => {
  openEdit();
  fake.cuts.selection = { start: 1, end: 2 };
  assert.equal(press("edit.copy"), true);
  await copied();
  assert.deepEqual(fake.copies, [[{ kind: "span", clip: 5, from: 1, to: 2 }]]);
  assert.deepEqual([fake.removed, fake.cut, fake.cuts.selection], [[], [], { start: 1, end: 2 }]);
  assert.deepEqual(
    fake.toasts.map((t) => t.message),
    ["Copied 0:01 of “My file”"],
  );
});

test("a copy's text goes on the system's clipboard, a line for each thing, and the app is told it", async () => {
  openEdit();
  fake.snippets.items = [
    { kind: "segment", start: 1, end: 2 },
    { kind: "segment", start: 4, end: 6 },
  ];
  press("edit.copy");
  await copied();
  assert.equal(fake.clipboard, "Hello there (0:01–0:02) — “My file”\nHello there (0:04–0:06) — “My file”");
  assert.equal(fake.held, fake.clipboard);
});

test("Ctrl+C with no stretch selected copies what's picked on the timeline and the clip bar, in the order picked", async () => {
  openEdit();
  fake.snippets.items = [
    { kind: "clip", id: 3 },
    { kind: "segment", start: 4, end: 6 },
    { kind: "clip", id: 1 },
  ];
  press("edit.copy");
  await copied();
  assert.deepEqual(fake.copies, [
    [
      { kind: "clip", id: 3 },
      { kind: "span", clip: 5, from: 4, to: 6 },
      { kind: "clip", id: 1 },
    ],
  ]);
});

test("Ctrl+C with nothing selected or picked in the edit copies the library's rows picked", async () => {
  openEdit();
  Object.assign(fake.library, {
    picking: true,
    items: [
      { kind: "vod", id: 2 },
      { kind: "edit", id: 7 },
    ],
  });
  press("edit.copy");
  await copied();
  assert.deepEqual(fake.copies, [
    [
      { kind: "vod", id: 2 },
      { kind: "clip", id: 7 },
    ],
  ]);
});

// Source: copyPaste.ts `NOTHING`: "What's said when Ctrl+C has nothing to copy."
test("Ctrl+C and Ctrl+X with nothing to copy say so, and copy nothing", async () => {
  for (const id of ["edit.copy", "edit.cut"]) {
    openEdit();
    assert.equal(press(id), true, id);
    await pasted();
    assert.deepEqual([fake.copies, fake.removed, fake.clipboard], [[], [], ""], id);
    assert.deepEqual(
      fake.toasts.map((t) => t.message),
      ["Select a stretch (I and O) or clips to copy"],
      id,
    );
  }
});

// Source: CHANGELOG.md, 0.7.1: "Ctrl+X (⌘X) copies the clips picked and takes
// them off their bar, or out of the edit"; copyPaste.ts `copyPicked`.
test("Ctrl+X on an edit's timeline copies the stretch selected, then takes it out, with Undo for the edit", async () => {
  openEdit();
  fake.cuts.selection = { start: 1, end: 2 };
  assert.equal(press("edit.cut"), true);
  assert.deepEqual(fake.removed, [], "taken out before it was copied");
  await copied();
  assert.deepEqual(fake.copies, [[{ kind: "span", clip: 5, from: 1, to: 2 }]]);
  assert.equal(fake.held, "Hello there (0:01–0:02) — “My file”");
  assert.deepEqual(fake.removed, [[[], [[1, 2]], [], true, 5]]);
  assert.equal(fake.cuts.selection, null);
  assert.equal(fake.toasts.at(-1)?.message, "Cut 1 stretch");
  fake.toasts.at(-1)?.action?.run();
  assert.deepEqual(fake.undone, [EDIT]);
});

// Source: copyPaste.ts, module comment: "in an edit with nothing selected or picked, the piece at the playhead, the one
// outlined, as Delete takes it" (a click on a piece's bar goes to it).
test("Ctrl+C and Ctrl+X in an edit with nothing selected take the stretch at the playhead, as Delete does", async () => {
  openEdit();
  fake.edits.stretchHere = () => ({ start: 4, end: 7 });
  press("edit.copy");
  await copied();
  assert.deepEqual([fake.copies, fake.removed], [[[{ kind: "span", clip: 5, from: 4, to: 7 }]], []]);
  press("edit.cut");
  await copied();
  assert.deepEqual(fake.removed, [[[], [[4, 7]], [], true, 5]]);
  assert.equal(fake.toasts.at(-1)?.message, "Cut 1 stretch");
  // Pressed again at once: not the piece the cut left at the playhead too.
  assert.equal(fake.cuts.justCut, true);
  press("edit.cut");
  await pasted();
  assert.equal(fake.removed.length, 1);
  assert.match(fake.toasts.at(-1)?.message ?? "", /^Select a stretch/);
});

test("what's selected, picked or in the library's set goes before the stretch at the playhead", async () => {
  for (const [what, of] of /** @type {const} */ ([
    ["selected", [{ kind: "span", clip: 5, from: 1, to: 2 }]],
    ["picked", [{ kind: "clip", id: 2 }]],
    ["the library's", [{ kind: "vod", id: 9 }]],
  ])) {
    openEdit();
    fake.edits.stretchHere = () => ({ start: 4, end: 7 });
    if (what === "selected") fake.cuts.selection = { start: 1, end: 2 };
    else if (what === "picked") fake.snippets.items = [{ kind: "clip", id: 2 }];
    else Object.assign(fake.library, { picking: true, items: [{ kind: "vod", id: 9 }] });
    press("edit.cut");
    await copied();
    assert.deepEqual(fake.copies, [of], what);
    assert.ok(!JSON.stringify(fake.removed).includes("[4,7]"), what);
  }
});

test("an edit behind a search's results has nothing of it copied or cut", async () => {
  openEdit();
  fake.edits.stretchHere = () => ({ start: 4, end: 7 });
  clipboardKey(/** @type {any} */ ({ id: "edit.cut", repeat: false, target: null }), () => undefined, false);
  await pasted();
  assert.deepEqual([fake.copies, fake.removed], [[], []]);
});

/** Clip 5 of VOD 1's clip bar open in the editor, two of its stretches picked: the bar is still the VOD's. */
function openClip() {
  openEdit();
  fake.clips.doc = { kind: "vod", id: 1 };
  fake.edits.open = { id: 5, snippet_of: { kind: "vod", id: 1 }, ranges: [{ vod_id: 1, start: 20, end: 30 }] };
  fake.snippets.items = [
    { kind: "segment", start: 1, end: 2 },
    { kind: "segment", start: 4, end: 5 },
  ];
}

// Source: bulk.ts `stretchPut`: "The timeline's own document (`cuts.doc`), not the clip bar's".
test("Ctrl+C in a clip open in the editor copies the clip's stretches picked, not the VOD's at those times", async () => {
  openClip();
  press("edit.copy");
  await copied();
  assert.deepEqual(fake.copies, [
    [
      { kind: "span", clip: 5, from: 1, to: 2 },
      { kind: "span", clip: 5, from: 4, to: 5 },
    ],
  ]);
  assert.deepEqual(fake.removed, []);
});

// Source: copyPaste.ts `copyPicked`: "a clip open in the editor is an edit there".
test("Ctrl+X in a clip open in the editor takes what's picked or selected out of the clip, with Undo for it", async () => {
  openClip();
  press("edit.cut");
  await copied();
  assert.deepEqual(fake.removed, [
    [
      [],
      [
        [1, 2],
        [4, 5],
      ],
      [],
      true,
      5,
    ],
  ]);
  openClip();
  fake.snippets.items = [];
  fake.cuts.selection = { start: 3, end: 4 };
  press("edit.cut");
  await copied();
  fake.toasts.at(-1)?.action?.run();
  assert.deepEqual(fake.undone, [EDIT]);
  assert.deepEqual(fake.removed, [[[], [[3, 4]], [], true, 5]]);
});

// Source: copyPaste.ts `cutOut`: "Nor has a clip closed meanwhile".
test("Ctrl+X takes nothing out of a clip changed or closed while the copy was made, and says so", async () => {
  for (const [ranges, why] of /** @type {const} */ ([
    [[{ vod_id: 1, start: 22, end: 30 }], "the edit changed"],
    [null, "it was closed"],
  ])) {
    openClip();
    press("edit.cut");
    if (ranges) fake.edits.open = { id: 5, snippet_of: { kind: "vod", id: 1 }, ranges: [...ranges] };
    else fake.edits.open = null;
    await copied();
    assert.deepEqual(fake.removed, []);
    assert.ok(fake.toasts.at(-1)?.message.endsWith(`, but not cut: ${why} meanwhile`), why);
  }
});

// Source: copyPaste.ts `copyPicked`: "All of a clip open in the editor cut deletes it: undone on its bar."
test("Ctrl+X of all of a clip open in the editor offers Undo for its clip bar, which has the page by then", async () => {
  openClip();
  fake.snippets.items = [];
  fake.cuts.selection = { start: 0, end: 10 };
  fake.edits.takes = "deleted";
  press("edit.cut");
  const go = hold();
  await copied();
  openOther({ kind: "vod", id: 1 });
  await go();
  assert.deepEqual(fake.snippets.items, [{ kind: "clip", id: 7 }]);
  fake.toasts.at(-1)?.action?.run();
  assert.deepEqual(fake.undone, [{ kind: "vod", id: 1 }]);
});

// Source: copyPaste.ts `copyPicked`: "clips picked off their bar, and in an edit its stretches too".
test("Ctrl+X in an edit takes out the stretches and the clips picked, as one change", async () => {
  openEdit();
  fake.snippets.items = [
    { kind: "segment", start: 4, end: 6 },
    { kind: "clip", id: 3 },
    { kind: "segment", start: 1, end: 2 },
    { kind: "clip", id: 1 },
  ];
  press("edit.cut");
  await copied();
  assert.deepEqual(fake.removed, [
    [
      [],
      [
        [4, 6],
        [1, 2],
      ],
      [3, 1],
      true,
      5,
    ],
  ]);
  assert.deepEqual([fake.cut, fake.snippets.items], [[], []]);
  assert.equal(fake.toasts.at(-1)?.message, "Cut 2 stretches and 2 clips");
});

// Source: copyPaste.ts `copyPicked`: "What's picked now, to take out once it's copied (the set may change meanwhile)."
test("Ctrl+X takes out the stretch it copied, not one selected while the copy is made", async () => {
  openEdit();
  fake.cuts.selection = { start: 1, end: 2 };
  press("edit.cut");
  fake.cuts.selection = { start: 7, end: 9 };
  await copied();
  assert.deepEqual(fake.removed, [[[], [[1, 2]], [], true, 5]]);
});

// Source: copyPaste.ts `cutOut`: "Ctrl+X's taking out, once copied".
test("Ctrl+X that can't write the clipboard takes nothing out, and says it couldn't copy", async () => {
  openEdit();
  fake.cuts.selection = { start: 1, end: 2 };
  fake.clipboard = null;
  press("edit.cut");
  await copied();
  assert.deepEqual([fake.removed, fake.cut, fake.cuts.selection], [[], [], { start: 1, end: 2 }]);
  assert.match(fake.toasts.at(-1)?.message ?? "", /^Couldn't copy: /);
});

// Source: cuts.svelte.ts `justCut`: "Delete then does nothing", for one pressed for what's gone already.
test("after Ctrl+X in an edit a cut was just made, from when nothing is selected any more", async () => {
  for (const what of ["the stretch selected", "a stretch and a clip picked"]) {
    openEdit();
    if (what === "the stretch selected") fake.cuts.selection = { start: 1, end: 2 };
    else
      fake.snippets.items = [
        { kind: "segment", start: 1, end: 2 },
        { kind: "clip", id: 3 },
      ];
    const go = hold();
    press("edit.cut");
    assert.equal(fake.cuts.justCut, false, `${what}: still selected`);
    await copied();
    const meanwhile = [fake.cuts.selection, fake.snippets.items, fake.cuts.justCut];
    await go();
    assert.deepEqual(meanwhile, [null, [], true], `${what}: being taken out`);
    assert.equal(fake.cuts.justCut, true, `${what}: taken out`);
  }
});

test("no cut was just made where something's selected since, another edit is open, or it failed", async () => {
  openEdit();
  fake.cuts.selection = { start: 1, end: 2 };
  press("edit.cut");
  fake.cuts.selection = { start: 7, end: 9 };
  await copied();
  assert.equal(fake.cuts.justCut, false, "selected while the copy was made");
  openEdit();
  fake.cuts.selection = { start: 1, end: 2 };
  press("edit.cut");
  fake.cuts.doc = { kind: "edit", id: 6 };
  await copied();
  assert.equal(fake.cuts.justCut, false, "another edit open");
  openEdit();
  fake.cuts.selection = { start: 1, end: 2 };
  fake.refused = true;
  press("edit.cut");
  await copied();
  fake.refused = false;
  assert.deepEqual([fake.removed.length, fake.cuts.justCut], [1, false], "failed: nothing was taken out");
});

// Source: cuts.svelte.ts `acts`: "to tell whether anything was since it was pressed".
test("the playhead moved, or Play pressed, while the copy is made: no cut was just made", async () => {
  openEdit();
  fake.cuts.selection = { start: 1, end: 2 };
  press("edit.cut");
  fake.cuts.acted();
  await copied();
  assert.equal(fake.removed.length, 1, "it's cut all the same");
  assert.equal(fake.cuts.justCut, false);
  assert.match(fake.toasts.at(-1)?.message ?? "", /^Cut /);
});

test("a second Ctrl+X pressed before the first is done: a cut was just made", async () => {
  openEdit();
  fake.cuts.selection = { start: 1, end: 2 };
  press("edit.cut");
  fake.cuts.selection = { start: 7, end: 9 };
  fake.cuts.acted();
  press("edit.cut");
  await copied();
  assert.equal(fake.cuts.justCut, false, "the second stretch is selected still");
  await copied();
  assert.deepEqual([fake.removed.length, fake.cuts.justCut], [2, true]);
});

// Source: copyPaste.ts `cutOut`: "A VOD's stretches stay, as they're splits"
test("Ctrl+X on a VOD's timeline copies its stretch, which stays", async () => {
  reset([]);
  fake.cuts.selection = { start: 1, end: 2 };
  press("edit.cut");
  await copied();
  assert.deepEqual(fake.copies, [[{ kind: "range", vodId: 1, start: 1, end: 2 }]]);
  assert.deepEqual([fake.removed, fake.cut], [[], []]);
  assert.equal(fake.toasts.at(-1)?.message, "Copied 0:01 of “My file” (a VOD's stretch stays)");
});

// Source: copyPaste.ts `cutOut`: "A VOD's stretches stay, as they're splits, and so do the library's rows ...: that's
// said."
test("Ctrl+X says what it left: a VOD's stretch, or the library's rows", async () => {
  reset([2]);
  fake.snippets.items.push({ kind: "segment", start: 1, end: 2 });
  press("edit.cut");
  await copied();
  assert.deepEqual(fake.cut, [[2]]);
  assert.equal(fake.toasts.at(-1)?.message, "Cut 1 clip (a VOD's stretch stays)");
  for (const [items, stay] of /** @type {const} */ ([
    [[{ kind: "edit", id: 5 }], "it stays"],
    [[5, 6].map((id) => ({ kind: "edit", id })), "they stay"],
  ])) {
    reset([]);
    Object.assign(fake.library, { picking: true, items });
    press("edit.cut");
    await copied();
    assert.deepEqual([fake.removed, fake.cut], [[], []]);
    assert.match(fake.toasts.at(-1)?.message ?? "", new RegExp(`^Copied .* \\(${stay} in the library\\)$`));
  }
  Object.assign(fake.library, { picking: false, items: [] });
});

// Source: copyPaste.ts `clipboardKey`: "A key held down is one press."
test("Ctrl+C or Ctrl+X held down is one press, its repeats the app's too", async () => {
  for (const id of ["edit.copy", "edit.cut"]) {
    openEdit();
    fake.cuts.selection = { start: 1, end: 2 };
    press(id);
    assert.equal(press(id, { repeat: true }), true, id);
    await copied();
    assert.equal(fake.copies.length, 1, id);
  }
});

// Source: copyPaste.ts, module doc: "with text of the page selected (a chat
// message) Ctrl+C is the web view's own copy"; `clipboardKey`: "A mark
// selected: nothing of the app's to copy."
test("Ctrl+C and Ctrl+X aren't the app's with the page's text or a mark selected, or in a dialog", () => {
  for (const id of ["edit.copy", "edit.cut"]) {
    openEdit();
    fake.cuts.selection = { start: 1, end: 2 };
    fake.text = "a chat message";
    assert.equal(press(id), false, `${id}, text selected`);
    openEdit();
    fake.cuts.selected = 8;
    assert.equal(press(id), false, `${id}, a mark selected`);
    openEdit();
    assert.equal(press(id, { target: inside("[role=dialog]") }), false, `${id}, in a dialog`);
    assert.deepEqual([fake.copies, fake.toasts], [[], []]);
  }
});

// Source: copyPaste.ts `clipboardKey`: "Ctrl+V is left to the web view, which
// makes a paste of it …; a held one's repeats are taken, so they paste nothing more."
test("Ctrl+V's key is left to the web view, and its repeats taken", () => {
  openEdit();
  assert.equal(press("edit.paste"), false);
  assert.equal(press("edit.paste", { repeat: true }), true);
  assert.equal(press("play.toggle"), false);
  assert.deepEqual(fake.pastes, []);
});

// Source: CHANGELOG.md, 0.7.1: "after what's selected, or at the playhead when nothing is".
test("Ctrl+V on an edit's timeline goes after the stretch selected, at the mark selected, else at the playhead", async () => {
  openEdit();
  await copyStretch();
  const text = fake.clipboard;
  fake.cuts.selection = { start: 3, end: 4 };
  assert.equal(pasteOf(text), true);
  await pasted();
  fake.cuts.selection = null;
  Object.assign(fake.cuts, {
    all: [
      { id: 7, start: 1 },
      { id: 8, start: 6 },
    ],
    selected: 8,
  });
  pasteOf(text);
  await pasted();
  fake.cuts.selected = null;
  pasteOf(text);
  await pasted();
  assert.deepEqual(fake.pastes, [
    [EDIT, false, 4, null, text],
    [EDIT, false, 6, null, text],
    [EDIT, false, 0.5, null, text],
  ]);
});

// Source: copyPaste.ts, module doc: "what's pasted is selected then, so pasting again lines copies up in order".
test("what Ctrl+V puts in an edit's timeline is selected, the playhead at its start, and the next goes after it", async () => {
  openEdit();
  await copyStretch();
  fake.pasted = wentIn([0.5, 1.5]);
  pasteOf(fake.clipboard);
  await pasted();
  assert.deepEqual(fake.edits.shown, [{ edit: EDIT }]);
  assert.deepEqual(fake.cuts.selection, { start: 0.5, end: 1.5 });
  assert.deepEqual(fake.edits.wanted, { time: 0.5, play: false });
  assert.equal(fake.toasts.at(-1)?.message, "Pasted 0:01");
  fake.toasts.at(-1)?.action?.run();
  assert.deepEqual(fake.undone, [EDIT]);
  pasteOf(fake.clipboard);
  await pasted();
  assert.equal(fake.pastes[1][2], 1.5);
});

// Source: copyPaste.ts, module doc: "a paste goes ahead only if what it brings is still that".
test("Ctrl+V of something copied since, in any app, does nothing", async () => {
  openEdit();
  await copyStretch();
  fake.pasted = wentIn([0.5, 1.5]);
  assert.equal(pasteOf("copied elsewhere"), true);
  assert.equal(pasteOf(""), true);
  await pasted();
  assert.deepEqual([fake.cuts.selection, fake.edits.shown, fake.toasts], [null, [], []]);
});

// Source: copyPaste.ts `clipboardPaste`: "Windows's clipboard may give the lines back ended as \r\n; the copy's are \n."
test("a copy of several things pastes with its lines ended as Windows ends them", async () => {
  openEdit();
  fake.snippets.items = [
    { kind: "segment", start: 1, end: 2 },
    { kind: "segment", start: 4, end: 6 },
    { kind: "segment", start: 7, end: 8 },
  ];
  press("edit.copy");
  await copied();
  fake.snippets.clear();
  fake.pasted = wentIn([0.5, 4.5]);
  pasteOf((fake.clipboard ?? "").replaceAll("\n", "\r\n"));
  await pasted();
  assert.deepEqual(fake.cuts.selection, { start: 0.5, end: 4.5 });
});

// Source: copyPaste.ts, module doc: "over the clip bar, a clip of each thing copied on it".
test("Ctrl+V over an edit's clip bar goes there, after the last clip picked, and what's pasted is picked", async () => {
  openEdit();
  await copyStretch();
  fake.where = "clips";
  fake.cuts.selection = { start: 3, end: 4 };
  fake.snippets.items = [
    { kind: "clip", id: 2 },
    { kind: "clip", id: 1 },
  ];
  fake.pasted = { clips: [{ id: 9 }], found: [], view: null, span: null, dropped: 0, refused: 0 };
  pasteOf(fake.clipboard);
  await pasted();
  assert.deepEqual(fake.pastes, [[EDIT, true, null, 2, fake.clipboard]]);
  assert.deepEqual(fake.clips.took, [{ id: 9 }]);
  assert.deepEqual(fake.snippets.items, [{ kind: "clip", id: 9 }]);
  assert.equal(fake.toasts.at(-1)?.message, "Pasted 1 clip");
});

// Source: copyPaste.ts, module doc: "A stretch pasted on a bar where it's a clip already is that clip, selected, not a second one."
test("a stretch pasted on a bar where it's a clip already is that clip, picked, and said to be there", async () => {
  openEdit();
  await copyStretch();
  fake.where = "clips";
  fake.pasted = { clips: [], found: [{ id: 2 }], view: null, span: null, dropped: 0, refused: 0 };
  pasteOf(fake.clipboard);
  await pasted();
  assert.deepEqual(fake.snippets.items, [{ kind: "clip", id: 2 }]);
  assert.deepEqual(
    fake.toasts.map((t) => t.message),
    ["Already on the clip bar."],
  );
  assert.equal(fake.toasts[0].action, undefined, "nothing was changed");
  // With another copied that can't go there: that's said too.
  fake.pasted = { clips: [], found: [{ id: 2 }], view: null, span: null, dropped: 0, refused: 1 };
  pasteOf(fake.clipboard);
  await pasted();
  assert.equal(
    fake.toasts.at(-1)?.message,
    "Already on the clip bar; 1 of another VOD left out (those go in an edit).",
  );
});

// Source: copyPaste.ts `pasteHere`: "A clip open in the editor has no bar of its own: its timeline."
test("Ctrl+V with a clip open in the editor goes in its timeline, wherever the pointer is", async () => {
  openEdit();
  await copyStretch();
  fake.edits.open = { id: 5, snippet_of: { kind: "vod", id: 1 } };
  fake.where = "clips";
  pasteOf(fake.clipboard);
  await pasted();
  assert.deepEqual(fake.pastes, [[EDIT, false, 0.5, null, fake.clipboard]]);
});

// Source: copyPaste.ts, module doc: "a VOD's timeline takes no pieces".
test("Ctrl+V on a VOD's timeline goes on its clip bar", async () => {
  openEdit();
  await copyStretch();
  const text = fake.clipboard;
  reset([]);
  pasteOf(text);
  await pasted();
  assert.deepEqual(fake.pastes, [[{ kind: "vod", id: 1 }, true, null, null, text]]);
});

// Source: copyPaste.ts, module doc: "It goes where Ctrl+A would select: over
// the clip bar ...; elsewhere on the main side, an edit's timeline".
test("Ctrl+V over the library, or with nothing open, pastes nothing", async () => {
  for (const where of ["library", null]) {
    openEdit();
    await copyStretch();
    fake.where = where;
    pasteOf(fake.clipboard);
    await pasted();
    assert.deepEqual(fake.pastes, [], String(where));
  }
});

// Source: copyPaste.ts `clipboardPaste`: "What a text field or a dialog takes is theirs".
test("a paste in a text field or a dialog, or taken already, isn't the app's", async () => {
  openEdit();
  await copyStretch();
  for (const what of ["input", "textarea", "select", "[contenteditable]", "[role=dialog]"])
    assert.equal(pasteOf(fake.clipboard, { target: inside(what) }), false, what);
  assert.equal(pasteOf(fake.clipboard, { defaultPrevented: true }), false);
  fake.modal = true;
  assert.equal(pasteOf(fake.clipboard), false);
  await pasted();
  assert.deepEqual(fake.pastes, []);
});

// Source: copyPaste.ts, module doc: "On the website (the demo) they're the
// browser's"; `legendBindings`: "none on the website".
test("on the website the three keys are the browser's, and no legend shows them", async () => {
  const keys = /** @type {const} */ (["edit.copy", "edit.cut", "edit.paste"]);
  openEdit();
  await copyStretch();
  for (const id of keys) assert.deepEqual(legendBindings(id), [id]);
  fake.copies = [];
  fake.website(true);
  try {
    fake.cuts.selection = { start: 1, end: 2 };
    for (const id of keys) {
      assert.equal(press(id, { repeat: true }), false, id);
      assert.equal(press(id), false, id);
      assert.deepEqual(legendBindings(id), [], id);
    }
    assert.deepEqual(legendBindings("clip.make"), ["clip.make"]);
    assert.equal(pasteOf(fake.clipboard), false);
    await pasted();
    assert.deepEqual([fake.copies, fake.pastes], [[], []]);
  } finally {
    fake.website(false);
  }
});

/** Another document opened: its clips 7 and 8 on the clip bar, clip 7 picked. @param {{ kind: string, id: number }} doc */
function openOther(doc) {
  fake.clips.doc = doc;
  fake.clips.shown = [{ id: 7 }, { id: 8 }];
  Object.assign(fake.cuts, { doc, selection: null, selected: null });
  Object.assign(fake.edits, {
    openId: doc.kind === "edit" ? doc.id : null,
    open: doc.kind === "edit" ? { id: doc.id, snippet_of: null } : null,
  });
  fake.snippets.items = [{ kind: "clip", id: 7 }];
}
const OTHERS = [
  { kind: "vod", id: 2 },
  { kind: "edit", id: 6 },
];

// Source: copyPaste.ts `pasteHere`: "Another VOD or edit opened meanwhile: what's picked there stays".
test("a paste on a clip bar answered once another VOD or edit is open leaves what's picked there", async () => {
  for (const other of OTHERS) {
    openEdit();
    await copyStretch();
    fake.where = "clips";
    fake.pasted = { clips: [{ id: 9 }], found: [], view: null, span: null, dropped: 0, refused: 0 };
    const answered = hold();
    pasteOf(fake.clipboard);
    openOther(other);
    await answered();
    assert.deepEqual(fake.snippets.items, [{ kind: "clip", id: 7 }], other.kind);
    assert.equal(fake.toasts.at(-1)?.message, "Pasted 1 clip");
    fake.toasts.at(-1)?.action?.run();
    assert.deepEqual(fake.undone, [EDIT]);
  }
});

// Source: copyPaste.ts `cutOut`: "What's selected or picked while the copy was made stays".
test("a stretch selected while Ctrl+X copies another stays selected, on the same footage", async () => {
  for (const [was, now] of [
    [
      { start: 7, end: 9 },
      { start: 6, end: 8 },
    ],
    [
      { start: 0, end: 0.5 },
      { start: 0, end: 0.5 },
    ],
    [
      { start: 0.5, end: 4 },
      { start: 0.5, end: 3 },
    ],
  ]) {
    openEdit();
    fake.cuts.selection = { start: 1, end: 2 };
    press("edit.cut");
    fake.cuts.selection = was;
    const answered = hold();
    await copied();
    assert.deepEqual(fake.cuts.selection, was, "moved before the stretch was out");
    await answered();
    assert.deepEqual(fake.cuts.selection, now);
  }
});

// Source: copyPaste.ts `moveSelected`: "It's no piece's any more: the cut may have split it".
test("a piece's stretch moved by a cut is no piece's: , and . can't trim the wrong end", async () => {
  openEdit();
  fake.cuts.selection = { start: 1, end: 2 };
  press("edit.cut");
  fake.cuts.selection = { start: 0, end: 5 };
  fake.cuts.piece = 4;
  await copied();
  assert.deepEqual([fake.cuts.selection, fake.cuts.piece], [{ start: 0, end: 4 }, null]);
});

// Source: copyPaste.ts `cutOut`: "one of footage taken out goes".
test("a stretch selected inside the one Ctrl+X takes out goes with it", async () => {
  openEdit();
  fake.cuts.selection = { start: 1, end: 3 };
  press("edit.cut");
  fake.cuts.selection = { start: 1.5, end: 2 };
  await copied();
  assert.equal(fake.cuts.selection, null);
});

// Source: copyPaste.ts `cutOut`: "What's selected or picked while the copy was made stays".
test("clips picked while Ctrl+X copies others stay picked, on a VOD's bar and an edit's", async () => {
  for (const open of [() => reset([]), openEdit]) {
    open();
    fake.snippets.items = [{ kind: "clip", id: 1 }];
    cut();
    fake.snippets.items = [...fake.snippets.items, { kind: "clip", id: 2 }];
    await copied();
    assert.deepEqual(fake.snippets.items, [{ kind: "clip", id: 2 }]);
  }
});

// Source: copyPaste.ts `cutOut`: "out of the edit they were copied from, whatever is open by now".
test("Ctrl+X takes a stretch out of its edit though another VOD or edit was opened meanwhile", async () => {
  for (const other of OTHERS) {
    openEdit();
    fake.cuts.selection = { start: 1, end: 2 };
    press("edit.cut");
    openOther(other);
    fake.cuts.selection = { start: 3, end: 4 };
    await copied();
    assert.deepEqual(fake.removed, [[[], [[1, 2]], [], true, 5]], other.kind);
    assert.deepEqual(fake.cuts.selection, { start: 3, end: 4 });
    assert.deepEqual(fake.snippets.items, [{ kind: "clip", id: 7 }]);
    assert.equal(fake.toasts.at(-1)?.message, "Cut 1 stretch");
    fake.toasts.at(-1)?.action?.run();
    assert.deepEqual(fake.undone, [EDIT]);
  }
});

// Source: writes.ts `inTurn`: "Runs `act` once every change sent so far has been answered".
test("a second Ctrl+X pressed while the first is copied takes out what was selected, where it is by then", async () => {
  openEdit();
  fake.cuts.selection = { start: 1, end: 2 };
  press("edit.cut");
  fake.cuts.selection = { start: 7, end: 9 };
  press("edit.cut");
  assert.equal(fake.copies.length, 1, "copied before the first was cut");
  await copied();
  await copied();
  assert.deepEqual(fake.copies[1], [{ kind: "span", clip: 5, from: 6, to: 8 }]);
  assert.deepEqual(
    fake.removed.map((r) => r[1]),
    [[[1, 2]], [[6, 8]]],
  );
});

// Source: writes.ts `inTurn`: "Runs `act` once every change sent so far has been answered".
test("the last of two copies pressed quickly is the one on the clipboard", async () => {
  openEdit();
  fake.cuts.selection = { start: 1, end: 2 };
  press("edit.copy");
  const first = answer;
  fake.cuts.selection = { start: 7, end: 9 };
  press("edit.copy");
  // The second's answer first, if it was asked for already.
  if (answer !== first) await copied();
  first();
  await pasted();
  await copied();
  assert.equal(fake.clipboard, "Hello there (0:07–0:09) — “My file”");
});

// Source: copyPaste.ts, module doc: "what's pasted is selected then".
test("a paste pressed while a cut is taken out goes in after it, and stays selected where it went", async () => {
  openEdit();
  fake.cuts.selection = { start: 1, end: 2 };
  press("edit.cut");
  const answered = hold();
  await copied();
  fake.cuts.selection = { start: 7, end: 9 };
  fake.pasted = wentIn([8, 9]);
  const theCut = held;
  held = null;
  pasteOf(fake.clipboard);
  await pasted();
  held = theCut;
  assert.deepEqual(fake.pastes, [], "pasted before the stretch was out");
  await answered();
  await pasted();
  assert.deepEqual(fake.pastes, [[EDIT, false, 8, null, fake.clipboard]]);
  assert.deepEqual(fake.cuts.selection, { start: 8, end: 9 });
});

// Source: copyPaste.ts `moveSelected`: "one before all that's gone stays".
test("a stretch between cuts picked while Ctrl+X takes out a later one stays picked, one after it goes", async () => {
  openEdit();
  fake.cuts.selection = { start: 4, end: 6 };
  press("edit.cut");
  const answered = hold();
  await copied();
  fake.snippets.items = [
    { kind: "segment", start: 0, end: 4 },
    { kind: "segment", start: 6, end: 8 },
  ];
  await answered();
  assert.deepEqual(fake.snippets.items, [{ kind: "segment", start: 0, end: 4 }]);
});

// Source: copyPaste.ts `cutOut`: "An edit that plays something else by now (…) has nothing taken out".
test("Ctrl+X takes nothing out of an edit changed while the copy was made, still open or not, and says so", async () => {
  for (const other of [null, ...OTHERS]) {
    openEdit();
    fake.edits.list = [{ id: 5, ranges: [{ vod_id: 1, start: 0, end: 10 }] }];
    fake.cuts.selection = { start: 1, end: 2 };
    press("edit.cut");
    fake.edits.list = [{ id: 5, ranges: [{ vod_id: 1, start: 3, end: 10 }] }];
    if (other) openOther(other);
    await copied();
    assert.deepEqual([fake.removed, fake.cut], [[], []], other?.kind);
    assert.deepEqual(
      fake.toasts.map((t) => t.message),
      ["Copied 0:01 of “My file”, but not cut: the edit changed meanwhile"],
    );
  }
});

// Source: copyPaste.ts `ifStillOpen`: "nothing, and says so, if another VOD or edit was opened while it waited".
test("a key that waited for a cut does nothing in another VOD or edit opened meanwhile, and says so", async () => {
  for (const [id, word] of [
    ["edit.copy", "copied"],
    ["edit.cut", "copied"],
    ["edit.paste", "pasted"],
  ]) {
    openEdit();
    fake.cuts.selection = { start: 1, end: 2 };
    press("edit.cut");
    if (id === "edit.paste") pasteOf("text");
    else press(id);
    openOther(OTHERS[0]);
    fake.cuts.selection = { start: 3, end: 4 };
    await copied();
    await pasted();
    assert.deepEqual([fake.copies.length, fake.pastes], [1, []], id);
    assert.equal(fake.toasts.at(-1)?.message, `Nothing ${word}: another VOD or edit was opened`);
  }
});

// Source: bulk.ts `selectedNow`: "a key that waited its turn acts on that, or on nothing".
test("a Ctrl+C or Ctrl+X that waited takes nothing selected or picked after it was pressed, and says so", async () => {
  for (const id of ["edit.copy", "edit.cut"])
    for (const later of [
      () => (fake.cuts.selection = { start: 7, end: 9 }),
      () => {
        fake.cuts.selection = null;
        fake.snippets.items = [{ kind: "segment", start: 7, end: 9 }];
      },
    ]) {
      openEdit();
      fake.cuts.selection = { start: 1, end: 2 };
      press("edit.copy");
      fake.cuts.selection = { start: 4, end: 5 };
      press(id);
      later();
      await copied();
      await copied();
      assert.deepEqual([fake.copies.length, fake.removed], [1, []], id);
      assert.equal(fake.toasts.at(-1)?.message, "Nothing copied: the selection changed meanwhile");
    }
});

// Source: copyPaste.ts `write`: "given up on after two seconds".
test("a clipboard that never answers a copy ends it, cuts nothing, and holds up no later key", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const settled = () => new Promise((r) => setImmediate(r));
  openEdit();
  fake.cuts.selection = { start: 1, end: 2 };
  const { write } = fake;
  fake.write = () => new Promise(() => {});
  try {
    press("edit.cut");
    answer();
    await settled();
    press("edit.copy");
    assert.equal(fake.copies.length, 1);
    t.mock.timers.tick(2000);
    await settled();
    assert.deepEqual(fake.removed, []);
    assert.equal(fake.toasts.at(-1)?.message, "Couldn't copy: the clipboard didn't answer");
    assert.equal(fake.copies.length, 2, "the next copy still waits");
  } finally {
    fake.write = write;
    answer();
    await settled();
  }
});
