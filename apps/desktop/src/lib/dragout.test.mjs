// The carry engine (dragout.ts), with the page and the app faked: pointer
// events come when the test says. node --test apps/desktop/src/lib/dragout.test.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { register } from "node:module";
import { test } from "node:test";
import { sharedRule } from "./sharedRule.mjs";

// dragout.ts's imports from the app are the fakes below, each kept on
// globalThis.fake for the test to read; pressToDrag, resting and edgeScroll are the .ts files they are.
const fakes = {
  "./api": `export const api = globalThis.fake.api;
    export const events = {
      dragEnded: async (cb) => (globalThis.fake.listeners.add(cb), () => globalThis.fake.listeners.delete(cb)),
      dragLetGo: async (cb) => (globalThis.fake.letGoListeners.add(cb), () => globalThis.fake.letGoListeners.delete(cb)),
      dragMaking: async (cb) => (globalThis.fake.makingListeners.add(cb), () => globalThis.fake.makingListeners.delete(cb)),
    };
    export const thumbUrl = async () => null;`,
  "./appSettings.svelte": `export const settings = globalThis.fake.settings;`,
  "./resolveDrop.svelte": `export const resolveNote = {
    show: (how, count, remake, what = "clip") => (
      globalThis.fake.resolve.push(what === "clip" ? [how, count] : [how, count, what]),
      (globalThis.fake.remake = remake)
    ),
  };`,
  "./toasts.svelte": `export const toast = globalThis.fake.toast;`,
  "./clips.svelte": `export const clips = globalThis.fake.clips;`,
  "./cuts.svelte": `export const cuts = { list: [] };`,
  "./edits.svelte": `export const edits = globalThis.fake.edits;
    export const putOf = (s) => ({ kind: "range", vodId: s.vodId, start: s.start, end: s.end, title: s.title });`,
  "./media": `export const PEAKS_RATE = 1; export const columns = () => []; export const stretchIn = () => undefined;`,
  // The page's own time formatting, so the stretch reads as the page says it (stretchSaid).
  "./platform": `export { formatTime } from ${JSON.stringify(new URL("./platform.ts", import.meta.url).href)};
    export const playsFromFile = () => true;`,
};
const hooks = `
const fakes = ${JSON.stringify(fakes)};
export async function resolve(specifier, context, next) {
  if (context.parentURL?.endsWith("/dragout.ts") && fakes[specifier])
    return { url: "data:text/javascript," + encodeURIComponent(fakes[specifier]), shortCircuit: true };
  if (["./pressToDrag", "./resting", "./edgeScroll"].includes(specifier) && context.parentURL?.endsWith("/dragout.ts"))
    return next(specifier + ".ts", context);
  if (specifier === "./motion") return next("./motion.ts", context);
  return next(specifier, context);
}`;
register("data:text/javascript," + encodeURIComponent(hooks));

/** @typedef {{ type: string, clientX?: number, clientY?: number, buttons?: number }} Sent */
/** The window, as far as dragout.ts listens to it. */
const listening = new Map();
/** @param {Sent} e */
const send = (e) => {
  for (const cb of [...(listening.get(e.type) ?? [])]) cb({ preventDefault() {}, ...e });
};
/** How many ghosts flew to the pointer, and whether the system asks for less movement. */
let flown = 0;
let less = false;
const element = () => ({
  className: "",
  style: {},
  dataset: {},
  width: 0,
  height: 0,
  classList: { add() {}, remove() {} },
  append() {},
  remove() {},
  animate: () => void flown++,
  getContext: () => null,
  decode: async () => {},
  /** @param {(b: null) => void} r */
  toBlob: (r) => r(null),
});
/** What's under the pointer: an edit's row, or nothing. @type {unknown} */
let under = null;
/** The library's list, if the page has one. @type {unknown} */
let rows = null;
/** The page's next frame, if one's asked for: run by the test. @type {(() => void) | null} */
let nextFrame = null;
/** @param {number} id */
const editRow = (id) => ({
  /** @param {string} s */
  closest: (s) => (s === "[data-edit-drop]" ? { dataset: { editDrop: String(id) } } : null),
});
const fake = {
  /** How the note before a site's first download is answered, while it's up. @type {((made: boolean) => void) | null} */
  answer: null,
  /** Told how the note is answered next (`clips.nextAnswer`). @type {((yes: boolean) => void)[]} */
  heard: [],
  /** Whether that note comes up. */
  noted: false,
  /** What the page listens with for the system's drags to end ("drag-ended"). @type {Set<(e: unknown) => void>} */
  listeners: new Set(),
  /** The number each system's drag was asked for with, in order. @type {unknown[]} */
  numbers: [],
  /**
   * The system's drag numbered `drag` (the last asked for, unless said) ends
   * as `e` says: each listener hears it, as each hears Tauri's events.
   * @param {{ delivered: boolean, failed: string | null, finished_only: boolean, receiver: string | null, resolve?: "refused" | "maybe" }} e
   * @param {unknown} [drag]
   */
  ended: (e, drag = fake.numbers.at(-1)) => {
    for (const cb of [...fake.listeners]) cb({ drag, ...e });
  },
  /** What the page listens with for drags let go on another app ("drag-let-go"). @type {Set<(drag: unknown) => void>} */
  letGoListeners: new Set(),
  /**
   * The system's drag numbered `drag` (the last asked for, unless said) was
   * let go on another app, its end still to come.
   * @param {unknown} [drag]
   */
  letGo: (drag = fake.numbers.at(-1)) => {
    for (const cb of [...fake.letGoListeners]) cb(drag);
  },
  /** What the page listens with for drags let go on another app while still being made ("drag-making"). @type {Set<(e: unknown) => void>} */
  makingListeners: new Set(),
  /**
   * The system's drag numbered `drag` (the last asked for, unless said) was
   * let go on another app with `making` of its clips still being made.
   * @param {number} making
   * @param {unknown} [drag]
   */
  making: (making, drag = fake.numbers.at(-1)) => {
    for (const cb of [...fake.makingListeners]) cb({ drag, making });
  },
  /** Whether the system's drag can begin before the files are made. */
  beforeMade: true,
  /** How the app answers a drag asked for: begun, not (the button came up first), or refused. @type {() => boolean} */
  begins: () => true,
  /** @type {number[]} */
  deleted: [],
  /** @type {number[]} */
  waited: [],
  /** The clips asked for of a clip bar not shown: its kind, its id, the clip's. @type {unknown[][]} */
  askedOf: [],
  /** @type {unknown[][]} */
  added: [],
  /** The edit "Make new edit" makes, or null if it can't. @type {{ id: number } | null} */
  created: null,
  /** @type {unknown[]} */
  dragged: [],
  /** The clips made, in order. @type {{ shown: boolean }[]} */
  made: [],
  /** Clips kept in the clip bar. @type {number[]} */
  kept: [],
  /** The Resolve notes shown: how it went, and how many clips. @type {[string, number][]} */
  resolve: [],
  /** What the last note's Switch to MOV does, once clips are MOV. @type {(() => void) | undefined} */
  remake: undefined,
  /** The format clips are made in. */
  settings: { load: async () => {}, value: { clip_format: "mp4", clip_codec: "h264", clip_quality: "standard" } },
  /** Clips made again (`clips.move`): id, start and end. @type {number[][]} */
  moved: [],
  /** What the toasts said. @type {string[]} */
  toasts: [],
  /** The toasts hidden as no longer so, by their place in `toasts`. @type {number[]} */
  dropped: [],
  toast: {
    /** @param {string} message */
    show: (message) => fake.toasts.push(message) - 1,
    /** @param {string} message */
    showUnlessUp: (message) =>
      fake.toasts.at(-1) === message ? fake.toasts.length - 1 : fake.toasts.push(message) - 1,
    /** @param {number} seq */
    drop: (seq) => void fake.dropped.push(seq),
  },
  api: {
    frame: async () => new Uint8Array(),
    peaks: async () => new Uint8Array(),
    /** @param {unknown} ids @param {unknown} _image @param {unknown} drag */
    dragClips: async (ids, _image, drag) => (fake.dragged.push(ids), fake.numbers.push(drag), fake.begins()),
    dragBeforeMade: async () => fake.beforeMade,
    /** @param {number} id @param {unknown} drag */
    dragEdit: async (id, drag) => (fake.dragged.push(["edit", id]), fake.numbers.push(drag), fake.begins()),
    /** @param {unknown} rows @param {unknown} _image @param {unknown} drag */
    dragEntries: async (rows, _image, drag) => (fake.dragged.push(rows), fake.numbers.push(drag), fake.begins()),
    /** @param {number} id */
    deleteClip: async (id) => void fake.deleted.push(id),
    /** @param {number} id */
    keepClip: async (id) => void fake.kept.push(id),
    addClip: async () => null,
    addPieceClip: async () => null,
    setClipRange: async () => null,
    listVods: async () => [],
    listClips: async () => [],
  },
  clips: {
    /** @type {unknown} */
    carrying: null,
    carried: 0,
    overBar: false,
    doc: { kind: "vod", id: 1 },
    vodId: 1,
    fromSite: true,
    error: null,
    /** The clips of the bar shown, as the store has them now. @type {{ id: number, shown: boolean }[]} */
    list: [],
    find: () => undefined,
    /** What's asked for and not answered yet. @type {() => Promise<unknown> | null} */
    coming: () => null,
    failed: () => false,
    /** Clip `id` of a clip bar not shown, as the app gives it. @param {{ kind: string, id: number }} doc @param {number} id */
    of: async (doc, id) => (
      fake.askedOf.push([doc.kind, doc.id, id]),
      { id, start: 0, end: 5, shown: true, status: "ready", file_path: "/c.mp4" }
    ),
    /** @param {number} start @param {number} end @param {boolean} shown */
    make: async (start, end, shown) => {
      // The note before a site's first download, if the test asks for it.
      const asked = () =>
        new Promise((answer) => {
          fake.answer = (yes) => {
            answer(yes);
            for (const told of fake.heard.splice(0)) told(yes);
          };
        });
      if (fake.noted && !(await asked())) return null;
      const clip = { id: 9, start, end, shown, status: "ready", file_path: "/c.mp4" };
      fake.made.push(clip);
      return clip;
    },
    /** Whether making a clip asks the note first. */
    asksFor: () => fake.noted,
    nextAnswer: () => new Promise((told) => fake.heard.push(told)),
    /** @param {number} id @param {() => boolean} held */
    ready: async (id, held) => (
      fake.waited.push(id),
      held() ? { id, start: 0, end: 900, status: "ready", file_path: "/c.mp4" } : null
    ),
    /** @param {number} id @param {number} start @param {number} end */
    move: async (id, start, end) => void fake.moved.push([id, start, end]),
    makeAll: async () => true,
  },
  edits: {
    openId: null,
    /** The edit open, as far as a drag looks at it. @type {{ id: number, snippet_of: object | null } | undefined} */
    open: undefined,
    dropTarget: null,
    inserting: null,
    /** @param {unknown[]} a */
    add: (...a) => fake.added.push(["add", ...a]),
    /** Whether what's put in an edit can be (not with the disk full). */
    puts: true,
    /** @param {unknown[]} a */
    put: async (...a) => (fake.added.push(["put", ...a]), fake.edits.puts),
    /** @param {unknown[]} a */
    addRange: (...a) => fake.added.push(["addRange", ...a]),
    /** @param {unknown[]} a */
    createWith: async (...a) => {
      fake.added.push(["createWith", ...a]);
      return fake.created;
    },
    /** Edits rendered again. @type {number[]} */
    rendered: [],
    /** @param {number} id */
    render: async (id) => void fake.edits.rendered.push(id),
    error: null,
  },
};
/** What the page's body is marked with, for app.css. */
const bodyClasses = {
  /** @type {Set<string>} */
  on: new Set(),
  /** @param {string} c */
  add: (c) => void bodyClasses.on.add(c),
  /** @param {string} c */
  remove: (c) => void bodyClasses.on.delete(c),
};
Object.assign(globalThis, {
  fake,
  window: {
    /** @param {string} type @param {(e: unknown) => void} cb */
    addEventListener: (type, cb) => listening.set(type, new Set([...(listening.get(type) ?? []), cb])),
    /** @param {string} type @param {(e: unknown) => void} cb */
    removeEventListener: (type, cb) => listening.get(type)?.delete(cb),
    getSelection: () => null,
  },
  matchMedia: () => ({ matches: less }),
  innerWidth: 1000,
  innerHeight: 800,
  /** @param {() => void} f */
  requestAnimationFrame: (f) => ((nextFrame = f), 1),
  cancelAnimationFrame: () => (nextFrame = null),
  getComputedStyle: () => ({ getPropertyValue: () => "" }),
  document: {
    createElement: element,
    body: { appendChild() {}, classList: bodyClasses },
    documentElement: {},
    elementFromPoint: () => under,
    /** @param {string} selector */
    querySelector: (selector) => (selector === ".library-list" ? rows : null),
  },
});
const {
  carry,
  carrySet,
  backOver,
  backLeft,
  backDropped,
  draggingOut,
  dragEditOut,
  madeAsWanted,
  CODEC_NAMES,
  QUALITY_NAMES,
  finishedOnly,
  making,
  downloading,
  isOutgoing,
  stretchSaid,
  holdToCarry,
  HOLD_MS,
  opensEdits,
  dropsInEdit,
  vodOut,
} = await import("./dragout.ts");

/** @param {number} x @param {number} y @param {number} [buttons] */
const move = (x, y, buttons = 1) => send({ type: "pointermove", clientX: x, clientY: y, buttons });
/** @param {number} x @param {number} y */
const up = (x, y) => send({ type: "pointerup", clientX: x, clientY: y, buttons: 0 });
/** A stretch of a site's VOD, carried from (100, 100). @param {number} end */
const carried = (end) =>
  carry(
    /** @type {Parameters<typeof carry>[0]} */ ({
      vod: { id: 1, audio_only: true, thumb: null },
      start: 0,
      end,
      ownPlayer: false,
      from: { left: 0, top: 0, width: 10, height: 10 },
      x: 100,
      y: 100,
    }),
  );
function reset() {
  fake.added.length = 0;
  fake.dragged.length = 0;
  fake.made.length = 0;
  fake.deleted.length = 0;
  fake.waited.length = 0;
  fake.answer = null;
  fake.heard.length = 0;
  fake.noted = false;
  fake.kept.length = 0;
  fake.resolve.length = 0;
  fake.remake = undefined;
  fake.settings.value = { clip_format: "mp4", clip_codec: "h264", clip_quality: "standard" };
  fake.moved.length = 0;
  fake.edits.rendered.length = 0;
  fake.toasts.length = 0;
  fake.dropped.length = 0;
  fake.listeners.clear();
  fake.letGoListeners.clear();
  fake.makingListeners.clear();
  fake.numbers.length = 0;
  fake.beforeMade = true;
  fake.begins = () => true;
  fake.clips.error = null;
  fake.clips.list = [];
  under = null;
  rows = null;
}

test("let go where the page didn't see it, back with no button held: the carry is over, a later click drops nothing", async () => {
  reset();
  const done = carried(5);
  move(120, 120);
  under = editRow(7);
  move(200, 200, 0);
  assert.equal(fake.clips.carrying, null, "still carried with no button held");
  up(200, 200);
  await done;
  assert.deepEqual(fake.added, []);
});

test("a site's player leaves the pointer to a stretch carried off the timeline till it's let go", async () => {
  reset();
  const css = readFileSync(new URL("../app.css", import.meta.url), "utf8");
  // The rule for embedded players, by what marks the body.
  const rules = [...css.matchAll(/([^{}]*)\{\s*pointer-events: none;/g)].map((m) => m[1]).join();
  const ignored = () => [...bodyClasses.on].some((c) => new RegExp(`body\\.${c} iframe\\b`).test(rules));
  assert.ok(!ignored());
  // As Scrubber.svelte does: its own drag, marked, becomes the carry, and its mark goes just after.
  bodyClasses.add("timeline-drag");
  assert.ok(ignored());
  const done = carried(5);
  bodyClasses.remove("timeline-drag");
  move(120, 120);
  assert.ok(ignored(), "the player takes the pointer from the carry");
  up(120, 120);
  await done;
  assert.ok(!ignored(), "the player ignores the pointer after the carry");
});

test("a pointer cancelled mid-carry ends it, as a press ends", async () => {
  reset();
  const done = carried(5);
  move(120, 120);
  send({ type: "pointercancel", buttons: 0 });
  assert.equal(fake.clips.carrying, null);
  await done;
});

// dragout.ts: "Held near the top or bottom of that list, it scrolls."
test("held still near the bottom of the library's list, it scrolls, and the edit then under the pointer is the one lit", async () => {
  reset();
  const list = { scrollTop: 0, getBoundingClientRect: () => ({ left: 0, right: 300, top: 100, bottom: 500 }) };
  rows = list;
  const done = carried(5);
  under = editRow(7);
  move(150, 490);
  assert.equal(fake.edits.dropTarget, 7);
  under = editRow(8);
  nextFrame?.();
  assert.ok(list.scrollTop > 0, "not scrolled");
  assert.equal(fake.edits.dropTarget, 8, "the row lit is the one that was there before");
  up(150, 490);
  await done;
  assert.equal(nextFrame, null, "goes on scrolling once dropped");
  assert.equal(fake.added.length, 1);
  assert.deepEqual(fake.added[0].slice(0, 2), ["addRange", 8]);
});

test("a long stretch of a site's VOD is made with no question at the edge", async () => {
  reset();
  // 15 minutes, downloaded at the edge: once a question (the long download's).
  const done = carried(900);
  move(0, 300);
  await new Promise((r) => setTimeout(r, 20));
  assert.equal(fake.answer, null, "asked about first");
  assert.equal(fake.dragged.length, 1, "the system's drag didn't begin at once");
  fake.ended?.({ delivered: true, failed: null, finished_only: false, receiver: null });
  await done;
});

test("a stretch whose waveform is still being read goes out of the window all the same", async () => {
  reset();
  const { peaks } = fake.api;
  fake.api.peaks = () => new Promise(() => {});
  try {
    const done = carried(5);
    move(0, 300);
    await new Promise((r) => setTimeout(r, 600));
    assert.deepEqual(fake.dragged, [[9]], "the system's drag waited for the waveform");
    fake.ended?.({ delivered: true, failed: null, finished_only: false, receiver: null });
    await done;
  } finally {
    fake.api.peaks = peaks;
  }
});

test("at the window's edge, the note before a site's first download is asked instead of the system's drag", async () => {
  reset();
  // A site VOD's first download: a question can't be answered in the
  // middle of the system's drag, so none begins; the carry ends at the edge.
  fake.noted = true;
  const done = carried(900);
  move(0, 300);
  const over = await Promise.race([done.then(() => true), new Promise((r) => setTimeout(() => r(false), 200))]);
  assert.ok(over, "the carry went on at the edge, waiting for the note's answer");
  await new Promise((r) => setTimeout(r, 20));
  assert.ok(fake.answer, "the note wasn't shown");
  assert.equal(fake.clips.carrying, null, "still carried while the note asks");
  // Let go after, wherever: nothing more happens, and the note waits.
  up(300, 300);
  fake.answer(true);
  await new Promise((r) => setTimeout(r, 20));
  assert.deepEqual(fake.dragged, [], "the system's drag was asked for");
  assert.deepEqual(
    fake.made.map((c) => c.shown),
    [true],
    "said yes to, the clip isn't made in the clip bar",
  );
  assert.deepEqual(fake.deleted, [], "the clip made was forgotten");
  assert.deepEqual(fake.toasts, ["Downloading the clip. Drag it from the clip bar when it's ready."]);
});

test("the note at the window's edge said no to: nothing made, nothing said", async () => {
  reset();
  fake.noted = true;
  const done = carried(900);
  move(0, 300);
  await done;
  await new Promise((r) => setTimeout(r, 20));
  up(300, 300);
  fake.answer?.(false);
  await new Promise((r) => setTimeout(r, 20));
  assert.deepEqual(fake.made, []);
  assert.deepEqual(fake.toasts, []);
});

/** Two stretches picked, carried from (100, 100); `files` makes their clips; `items` is what an edit takes of them.
 *  @param {boolean} early @param {() => Promise<unknown[]>} files @param {boolean} [ofEdit] @param {unknown[]} [items] */
const carriedSet = (early, files, ofEdit = false, items = []) =>
  carrySet(
    /** @type {Parameters<typeof carrySet>[0]} */ (
      /** @type {unknown} */ ({
        items,
        label: "2 stretches",
        stretches: [
          { start: 0, end: 5 },
          { start: 5, end: 10 },
        ],
        files,
        early,
        vodId: ofEdit ? undefined : 1,
        from: { left: 0, top: 0, width: 10, height: 10 },
        x: 100,
        y: 100,
      })
    ),
  );
/** Two clips only for a drag, made. */
const pair = () => [
  { id: 3, start: 0, end: 5, shown: false, status: "waiting", file_path: null },
  { id: 4, start: 5, end: 10, shown: false, status: "waiting", file_path: null },
];
const tick = () => new Promise((r) => setTimeout(r, 20));
/** Two rows picked in the library, carried from (100, 100). @param {(image: unknown, drag: number) => Promise<boolean>} [handOut] */
const carriedRows = (handOut) =>
  carrySet(
    /** @type {Parameters<typeof carrySet>[0]} */ (
      /** @type {unknown} */ ({
        items: [
          { kind: "vod", id: 1 },
          { kind: "vod", id: 2 },
        ],
        label: "2 VODs",
        stretches: [],
        handOut,
        from: { left: 0, top: 0, width: 10, height: 10 },
        x: 100,
        y: 100,
      })
    ),
  );
/** Asks for the system's drag of rows, noting its number. @param {unknown} _image @param {number} drag */
const rowsOut = async (_image, drag) => (fake.dragged.push("rows"), fake.numbers.push(drag), fake.begins());
/** A drag let go on another app that took it. */
const took = { delivered: true, failed: null, finished_only: false, receiver: null };

// (Let go just past the edge, before their files are made: no system drag,
// whose minute-long timers would hold the test up.)
test("several picked from a file here: their files are made as the carry begins, not again at the edge", async () => {
  reset();
  let asked = 0;
  const done = carriedSet(true, async () => (asked++, pair()));
  assert.equal(asked, 1, "not made as the carry began");
  move(120, 120);
  move(0, 300);
  up(-5, 300);
  await done;
  assert.equal(asked, 1, "made again at the edge");
  assert.deepEqual(fake.dragged, []);
});

test("several picked from a site: their files are made only at the edge", async () => {
  reset();
  let asked = 0;
  const done = carriedSet(false, async () => (asked++, pair()));
  move(120, 120);
  await tick();
  assert.equal(asked, 0, "made before the edge");
  move(0, 300);
  up(-5, 300);
  await done;
  assert.equal(asked, 1);
});

test("several made ahead, dropped on a VOD's clip bar: kept once they're made, not made twice", async () => {
  reset();
  /** @type {(list: unknown[]) => void} */
  let finish = () => {};
  const makeAll = fake.clips.makeAll;
  /** @type {unknown[]} */
  const kept = [];
  fake.clips.makeAll = /** @type {typeof makeAll} */ (
    /** @type {unknown} */ (async (/** @type {unknown} */ ranges) => kept.push(ranges) > 0)
  );
  try {
    const done = carriedSet(true, () => new Promise((r) => (finish = r)));
    move(120, 120);
    under = { closest: (/** @type {string} */ s) => (s === ".clip-bar" ? {} : null) };
    move(300, 300);
    up(300, 300);
    await done;
    await tick();
    assert.deepEqual(kept, [], "kept before those made ahead were there");
    finish(pair());
    await tick();
    assert.equal(kept.length, 1);
  } finally {
    fake.clips.makeAll = makeAll;
  }
});

/** dragout.ts `carrySet`: "Another VOD can be open by then: they're still this one's." */
test("several made ahead, dropped on a VOD's clip bar, another VOD opened before they're made: kept in the first's", async () => {
  reset();
  const { makeAll, vodId } = fake.clips;
  const api = /** @type {Record<string, unknown>} */ (fake.api);
  /** @type {unknown[]} */
  const kept = [];
  fake.clips.makeAll = /** @type {typeof makeAll} */ (
    /** @type {unknown} */ (async () => void kept.push(["the one open", fake.clips.vodId]))
  );
  api.addPieceClips = async (/** @type {unknown[]} */ ...asked) => void kept.push(asked);
  /** @type {(list: unknown[]) => void} */
  let finish = () => {};
  try {
    const done = carriedSet(true, () => new Promise((r) => (finish = r)));
    move(120, 120);
    under = { closest: (/** @type {string} */ s) => (s === ".clip-bar" ? {} : null) };
    move(300, 300);
    up(300, 300);
    await done;
    fake.clips.vodId = 2;
    finish(pair());
    await tick();
    assert.deepEqual(kept, [
      [
        1,
        [
          [0, 5],
          [5, 10],
        ],
      ],
    ]);
  } finally {
    Object.assign(fake.clips, { makeAll, vodId });
    delete api.addPieceClips;
  }
});

/** Runs `drag` with edit 4 open, two stretches of it to carry (`items`) and its clip bar under the pointer once `overBar` says so.
 *  @param {(items: unknown[], overBar: () => void) => Promise<void>} drag */
async function inEditFour(drag) {
  reset();
  const doc = fake.clips.doc;
  fake.clips.doc = { kind: "edit", id: 4 };
  const span = (/** @type {number} */ from, /** @type {number} */ to) => ({ kind: "span", clip: 4, from, to });
  try {
    await drag([span(0, 5), span(5, 10)], () => {
      under = { closest: (/** @type {string} */ s) => (s === ".clip-bar" ? {} : null) };
    });
  } finally {
    fake.clips.doc = doc;
  }
}

// (0.7.1: "A drag called off makes nothing.", "dropped on the clip bar, it's
// kept there": on an edit's clip bar as on a VOD's.)
test("an edit's stretches dragged out and brought back onto its clip bar: the clips made for the drag stay there", () =>
  inEditFour(async (items, overBar) => {
    const done = carriedSet(true, async () => pair(), true, items);
    move(120, 120);
    move(0, 300);
    await done;
    overBar();
    backDropped(300, 300);
    // The app's answer and the bar's list are still to come as the drag ends.
    fake.ended({ delivered: false, failed: null, finished_only: false, receiver: null });
    await tick();
    assert.deepEqual(fake.added, [["put", 4, items, true]]);
    assert.deepEqual(fake.deleted, [], "the clips on the clip bar went once the drag was over");
  }));

test("an edit's stretches let go on its clip bar: put there once those made ahead are made, and those are kept", () =>
  inEditFour(async (items, overBar) => {
    /** @type {(list: unknown[]) => void} */
    let finish = () => {};
    const done = carriedSet(true, () => new Promise((r) => (finish = r)), true, items);
    move(120, 120);
    overBar();
    move(300, 300);
    up(300, 300);
    await done;
    await tick();
    assert.deepEqual(fake.added, [], "put before those made ahead were there, to be made twice");
    finish(pair());
    await tick();
    assert.deepEqual(fake.added, [["put", 4, items, true]]);
    assert.deepEqual(fake.deleted, [], "those made ahead went, to be made a second time");
  }));

test("several that can't be put on a clip bar, the disk full, leave none of the clips made ahead behind", () =>
  inEditFour(async (items, overBar) => {
    const { makeAll } = fake.clips;
    fake.edits.puts = false;
    fake.clips.makeAll = async () => false;
    try {
      // An edit's, let go there; a VOD's, let go there; an edit's, taken out of the window and back.
      for (const [doc, out] of /** @type {const} */ ([
        ["edit", false],
        ["vod", false],
        ["edit", true],
      ])) {
        fake.deleted.length = 0;
        fake.clips.doc = { kind: doc, id: 4 };
        under = null;
        const done = carriedSet(true, async () => pair(), doc === "edit", items);
        if (out) move(0, 300);
        else overBar();
        if (!out) up(300, 300);
        await done;
        await tick();
        if (out) {
          overBar();
          backDropped(300, 300);
          fake.ended({ delivered: false, failed: null, finished_only: false, receiver: null });
          await tick();
        }
        assert.deepEqual(fake.deleted, [3, 4], `${doc}'s${out ? ", brought back" : ""}`);
      }
    } finally {
      fake.edits.puts = true;
      fake.clips.makeAll = makeAll;
    }
  }));

test("past the edge before its files are made: the system's drag begins at once, and they're forgotten only once it's over", async () => {
  reset();
  const done = carriedSet(true, async () => pair());
  move(120, 120);
  move(0, 300);
  await done;
  assert.deepEqual(fake.dragged, [[3, 4]], "the drag didn't begin with the clips being made");
  assert.deepEqual(fake.waited, [], "waited for the files at the edge");
  await tick();
  assert.deepEqual(fake.deleted, [], "forgotten before the drag was over");
  fake.ended?.({ delivered: true, failed: null, finished_only: false, receiver: null });
  await tick();
  assert.deepEqual(fake.deleted, [3, 4]);
  assert.equal(fake.clips.error, null);
});

test("let go on another app before they're made: it's said once, and unsaid when the drag is over", async () => {
  reset();
  const done = carriedSet(true, async () => pair());
  move(120, 120);
  move(0, 300);
  await done;
  fake.making(2, -1);
  assert.deepEqual(fake.toasts, [], "said of another drag");
  fake.making(2);
  fake.making(1);
  assert.deepEqual(fake.toasts, ["Making 2 clips. They'll be where you dropped them once they're made."]);
  fake.ended?.({ delivered: true, failed: null, finished_only: false, receiver: null });
  await tick();
  assert.deepEqual(fake.dropped, [0], "still said once they went");
  assert.equal(fake.makingListeners.size, 0, "still listened for after the drag");
});

// dragout.ts `letGoElsewhere`, for clips: the window is free, their files are still not ones to add, and they're forgotten only at the end.
test("clips let go on another app: other files dropped in are heard meanwhile, their own aren't", async () => {
  reset();
  const files = pair().map((c) => ({ ...c, status: "ready", file_path: `/clips/${c.id}.mp4` }));
  const done = carriedSet(true, async () => files);
  move(120, 120);
  move(0, 300);
  await done;
  assert.equal(draggingOut(), true);
  fake.letGo();
  assert.equal(draggingOut(), false, "files dropped in go unheard till the copy is over");
  assert.ok(isOutgoing(["/clips/3/Clip.mp4"]), "a clip of its own would be added");
  await tick();
  assert.deepEqual(fake.deleted, [], "forgotten while the other app copies them");
  fake.ended(took);
  await tick();
  assert.deepEqual(fake.deleted, [3, 4]);
  assert.equal(fake.letGoListeners.size, 0, "still listening for it");
});

test("one clip still being made is said as the clip", async () => {
  reset();
  const done = carried(5);
  move(120, 120);
  move(0, 300);
  await new Promise((r) => setTimeout(r, 20));
  await done;
  fake.making(1);
  assert.deepEqual(fake.toasts, ["Making the clip. It'll be where you dropped it once it's made."]);
});

test("let go on an app that takes finished files only: it's said, by its name, and the clips are kept to drag again", async () => {
  reset();
  const done = carriedSet(true, async () => pair());
  move(120, 120);
  move(0, 300);
  await done;
  fake.ended?.({ delivered: false, failed: null, finished_only: true, receiver: "Kdenlive" });
  await tick();
  assert.deepEqual(fake.toasts, [
    "Kdenlive takes finished files only. The clips are being made; drag them from the clip bar when they're ready.",
  ]);
  assert.deepEqual(fake.kept, [3, 4], "not kept in the clip bar");
  assert.deepEqual(fake.deleted, [], "forgotten, with nothing to drag again");
  assert.equal(fake.clips.error, null);
});

test("an app that takes finished files only, its name unknown, is said as that app", async () => {
  reset();
  const done = carried(5);
  move(120, 120);
  move(0, 300);
  await new Promise((r) => setTimeout(r, 20));
  fake.ended?.({ delivered: false, failed: null, finished_only: true, receiver: null });
  await done;
  await tick();
  assert.deepEqual(fake.toasts, [
    "That app takes finished files only. The clip is being made; drag it from the clip bar when it's ready.",
  ]);
  assert.deepEqual(fake.kept, [9]);
});

test("refused to DaVinci Resolve: its note asks, and the clips are kept to drag again", async () => {
  reset();
  const done = carriedSet(true, async () => pair());
  move(120, 120);
  move(0, 300);
  await done;
  fake.ended?.({ delivered: false, failed: null, finished_only: false, receiver: null, resolve: "refused" });
  await tick();
  assert.deepEqual(fake.resolve, [["refused", 2]]);
  assert.deepEqual(fake.kept, [3, 4], "not kept in the clip bar");
  assert.deepEqual(fake.deleted, []);
  assert.deepEqual(fake.toasts, [], "said in the note alone");
});

test("refused to Resolve while still being made, then switched to MOV: made again as MOV once made as MP4", async () => {
  reset();
  const done = carriedSet(true, async () => pair());
  move(120, 120);
  move(0, 300);
  await done;
  fake.ended?.({ delivered: false, failed: null, finished_only: false, receiver: null, resolve: "refused" });
  await tick();
  // Made meanwhile, in the format their making began in.
  const ready = fake.clips.ready;
  fake.clips.ready = async (id) => ({ id, start: 0, end: 5, shown: true, status: "ready", file_path: `/${id}.mp4` });
  try {
    fake.settings.value.clip_format = "mov";
    fake.remake?.();
    await tick();
    assert.deepEqual(
      fake.moved,
      [
        [3, 0, 5],
        [4, 0, 5],
      ],
      "left as MP4",
    );
  } finally {
    fake.clips.ready = ready;
  }
});

// dragout.ts `remade`: "null if it can't be, which is said". A piece of an edit's clip: its VOD isn't the one shown.
test("a clip refused to Resolve that can't be made again as MOV says so", async () => {
  await inEditFour(async () => {
    const { vodId } = fake.clips;
    const { setClipRange } = fake.api;
    fake.clips.vodId = 0;
    Object.assign(fake.api, {
      addPieceClip: async () => ({ id: 9, start: 0, end: 5, status: "ready", file_path: "/9.mp4" }),
      setClipRange: () => Promise.reject("That clip is gone."),
    });
    try {
      const done = carried(5);
      move(120, 120);
      move(0, 300);
      await tick();
      fake.ended({ delivered: false, failed: null, finished_only: false, receiver: null, resolve: "refused" });
      await done;
      fake.settings.value.clip_format = "mov";
      fake.remake?.();
      await tick();
      assert.equal(fake.clips.error, "That clip is gone.");
    } finally {
      fake.clips.vodId = vodId;
      Object.assign(fake.api, { setClipRange, addPieceClip: async () => null });
    }
  });
});

// (The races review's case: a stretch carried out, its clip still being cut
// as MP4 when Resolve refuses it; and trimmed while the note is up.)
test("one clip refused to Resolve while being cut, trimmed meanwhile: Switch makes it again as MOV, as trimmed", async () => {
  reset();
  const make = fake.clips.make;
  const ready = fake.clips.ready;
  /** The clip as the store has it now. */
  let now = {
    id: 9,
    start: 0,
    end: 5,
    shown: false,
    status: "cutting",
    file_path: "",
  };
  fake.clips.make = async (start, end, shown) => (fake.made.push(now), { ...now, start, end, shown });
  fake.clips.ready = async (id) => ({ ...now, id });
  try {
    const done = carried(5);
    move(120, 120);
    move(0, 300);
    await new Promise((r) => setTimeout(r, 20));
    // Resolve refused it at its first ask (no hold), the clip still being cut as MP4.
    fake.ended?.({ delivered: false, failed: null, finished_only: false, receiver: null, resolve: "refused" });
    await done;
    await tick();
    assert.deepEqual(fake.resolve, [["refused", 1]]);
    // Meanwhile its cut finished as MP4, and it was trimmed; then Switch to MOV.
    now = { ...now, start: 1, end: 4, shown: true, status: "ready", file_path: "/9.mp4" };
    fake.settings.value.clip_format = "mov";
    fake.remake?.();
    await tick();
    assert.deepEqual(fake.moved, [[9, 1, 4]], "the clip from the drop isn't made again as MOV, as trimmed");
  } finally {
    fake.clips.make = make;
    fake.clips.ready = ready;
  }
});

/** Two clips made already, each with `encoding` recorded (none: made before that was), as `ext` files.
 *  @param {{ codec: string; quality: string } | null} encoding */
const madePair = (encoding, ext = "mp4") =>
  pair().map((c) => ({ ...c, shown: true, status: "ready", file_path: `/${c.id}.${ext}`, encoding }));

/** `list` carried out of the window by the pill, with clips made with `codec` and `quality`: those made again first.
 *  Of a VOD's clip bar, or (`ofEdit`) the open edit's.
 *  @param {any[]} list @param {string} codec @param {string} quality @param {boolean} [ofEdit] */
async function carriedOutAs(list, codec, quality, ofEdit = false) {
  fake.settings.value = { ...fake.settings.value, clip_codec: codec, clip_quality: quality };
  const done = carriedSet(true, async () => list, ofEdit);
  move(120, 120);
  move(0, 300);
  await done;
  fake.ended?.({ delivered: true, failed: null, finished_only: false, receiver: null });
  await tick();
  return fake.moved.map(([id]) => id);
}

test("a clip made as H.264 is made again on its next drag once clips are H.265, as a change of format makes it", async () => {
  reset();
  const h264 = { codec: "h264", quality: "standard" };
  assert.deepEqual(await carriedOutAs(madePair(h264), "h265", "standard"), [3, 4]);
  reset();
  assert.deepEqual(await carriedOutAs(madePair(h264), "h264", "high"), [3, 4], "a change of quality too");
  reset();
  const prores = { codec: "prores", quality: "standard" };
  fake.settings.value.clip_format = "mov";
  assert.deepEqual(await carriedOutAs(madePair(prores, "mov"), "dnxhr", "standard"), [3, 4], "within MOV too");
});

test("a clip made as clips are made now isn't made again on its next drag", async () => {
  reset();
  assert.deepEqual(await carriedOutAs(madePair({ codec: "h265", quality: "high" }), "h265", "high"), []);
  // Made before what with was recorded: as a file of its kind was made then.
  reset();
  assert.deepEqual(await carriedOutAs(madePair(null), "h264", "standard"), []);
  reset();
  assert.deepEqual(await carriedOutAs(madePair(null), "h265", "standard"), [3, 4]);
  reset();
  fake.settings.value.clip_format = "mov";
  assert.deepEqual(await carriedOutAs(madePair(null, "mov"), "dnxhr", "proxy"), []);
  // Sound alone is the same in every codec of its format.
  reset();
  assert.deepEqual(await carriedOutAs(madePair({ codec: "h264", quality: "standard" }, "m4a"), "h265", "high"), []);
});

test("a clip of an edit's clip bar made as H.264 is rendered again on its next drag once clips are H.265", async () => {
  // It may hold several pieces: rendered as an edit is, not cut again as a
  // VOD's clip is.
  const h264 = { codec: "h264", quality: "standard" };
  for (const beforeMade of [true, false]) {
    reset();
    fake.beforeMade = beforeMade;
    assert.deepEqual(await carriedOutAs(madePair(h264), "h265", "standard", true), [], "cut again as a VOD's");
    assert.deepEqual(fake.edits.rendered, [3, 4], `the H.264 files handed over (before made: ${beforeMade})`);
    assert.deepEqual(fake.dragged, [[3, 4]]);
  }
  reset();
  await carriedOutAs(madePair({ codec: "h265", quality: "standard" }), "h265", "standard", true);
  assert.deepEqual(fake.edits.rendered, [], "one made as clips are made now is made again");
});

test("a clip of a VOD's clip bar changed in the editor is rendered again on its next drag, not cut again", async () => {
  const h264 = { codec: "h264", quality: "standard" };
  reset();
  const changed = madePair(h264).map((c) => ({ ...c, plain: false }));
  assert.deepEqual(await carriedOutAs(changed, "h265", "standard"), [], "cut again by its first piece's range");
  assert.deepEqual(fake.edits.rendered, [3, 4]);
  assert.deepEqual(fake.dragged, [[3, 4]]);
});

test("an MP4 edit refused to Resolve: the note asks of the edit, and Switch to MOV renders it again", async () => {
  reset();
  const edit = /** @type {import("./api").Edit} */ (/** @type {unknown} */ ({ id: 7, file_path: "/e.mp4" }));
  await dragEditOut(edit);
  assert.deepEqual(fake.dragged, [["edit", 7]]);
  // Another drag's end isn't the edit's.
  fake.ended({ delivered: false, failed: null, finished_only: false, receiver: null, resolve: "refused" }, -1);
  assert.deepEqual(fake.resolve, []);
  fake.ended({ delivered: false, failed: null, finished_only: false, receiver: null, resolve: "refused" });
  assert.deepEqual(fake.resolve, [["refused", 1, "edit"]]);
  assert.equal(fake.listeners.size, 0, "still listened for after the drag");
  fake.settings.value.clip_format = "mov";
  fake.remake?.();
  await tick();
  assert.deepEqual(fake.edits.rendered, [7], "left as MP4");
});

test("an edit let go where Resolve may be is rendered again too once switched; one already MOV isn't", async () => {
  reset();
  await dragEditOut(/** @type {import("./api").Edit} */ (/** @type {unknown} */ ({ id: 7, file_path: "/e.mp4" })));
  fake.ended({ delivered: true, failed: null, finished_only: false, receiver: null, resolve: "maybe" });
  assert.deepEqual(fake.resolve, [["maybe", 1, "edit"]]);
  fake.settings.value.clip_format = "mov";
  fake.remake?.();
  await tick();
  assert.deepEqual(fake.edits.rendered, [7]);
  reset();
  fake.settings.value = { clip_format: "mov", clip_codec: "dnxhr", clip_quality: "proxy" };
  await dragEditOut(/** @type {import("./api").Edit} */ (/** @type {unknown} */ ({ id: 8, file_path: "/e.mov" })));
  assert.deepEqual(fake.dragged, [["edit", 8]]);
  fake.ended({ delivered: true, failed: null, finished_only: false, receiver: null, resolve: "maybe" });
  fake.remake?.();
  await tick();
  assert.deepEqual(fake.edits.rendered, []);
});

test("an edit rendered otherwise than clips are made now is rendered again on its drag, not handed over", async () => {
  /** @param {unknown} edit */
  const dragged = async (edit) => {
    await dragEditOut(/** @type {import("./api").Edit} */ (edit));
    return { dragged: fake.dragged, rendered: fake.edits.rendered };
  };
  reset();
  fake.settings.value = { ...fake.settings.value, clip_codec: "h265" };
  const h264 = { codec: "h264", quality: "standard" };
  const landing = { id: 7, title: "Landing", file_path: "/e.mp4" };
  assert.deepEqual(await dragged({ ...landing, encoding: h264 }), { dragged: [], rendered: [7] });
  // Nothing lands where it was let go: said why, and what to do.
  assert.deepEqual(fake.toasts, ["“Landing” is rendering as MP4 H.265 Standard. Drag it again once it's rendered."]);
  reset();
  fake.settings.value = { clip_format: "mov", clip_codec: "prores", clip_quality: "high" };
  assert.deepEqual(await dragged({ ...landing, encoding: null }), { dragged: [], rendered: [7] });
  assert.deepEqual(fake.toasts, ["“Landing” is rendering as MOV ProRes High. Drag it again once it's rendered."]);
  reset();
  await dragged({ ...landing, file_path: "/e.m4a", encoding: null, title: "Talk" });
  fake.settings.value = { clip_format: "mov", clip_codec: "dnxhr", clip_quality: "proxy" };
  await dragged({ ...landing, file_path: "/e.m4a", encoding: null, title: "Talk" });
  assert.deepEqual(
    fake.toasts,
    ["“Talk” is rendering as MOV. Drag it again once it's rendered."],
    "sound alone: its format",
  );
  reset();
  assert.deepEqual(
    await dragged({ id: 7, file_path: "/e.mp4", encoding: null }),
    { dragged: [["edit", 7]], rendered: [] },
    "rendered before that was recorded, as clips are made now",
  );
  reset();
  assert.deepEqual(await dragged({ id: 8, file_path: "/e.mov", encoding: null }), { dragged: [], rendered: [8] });
});

test("an edit's drag that never began listens no more", async () => {
  reset();
  fake.begins = () => false;
  await dragEditOut(/** @type {import("./api").Edit} */ (/** @type {unknown} */ ({ id: 7, file_path: "/e.mp4" })));
  assert.equal(fake.listeners.size, 0);
});

test("let go where Resolve may be: its note asks, and the clips go as any drop's", async () => {
  reset();
  const done = carriedSet(true, async () => pair());
  move(120, 120);
  move(0, 300);
  await done;
  fake.ended?.({ delivered: true, failed: null, finished_only: false, receiver: null, resolve: "maybe" });
  await tick();
  assert.deepEqual(fake.resolve, [["maybe", 2]]);
  assert.deepEqual(fake.kept, []);
  assert.deepEqual(fake.deleted, [3, 4]);
});

// dragout.ts `carrySet`: "Past the window's edge, the system's drag … (rows of the library: of their own files, `handOut`)."
test("rows of the library taken past the edge go out in the system's drag, once", async () => {
  reset();
  const done = carriedRows(rowsOut);
  move(500, 400);
  assert.deepEqual(fake.dragged, [], "asked for inside the window");
  move(0, 400);
  move(0, 410);
  await done;
  assert.deepEqual(fake.dragged, ["rows"]);
  assert.equal(draggingOut(), true, "its files coming back would be added");
  fake.ended(took);
  assert.equal(fake.listeners.size, 0, "still listening for its end");
  assert.deepEqual([fake.added, fake.toasts, fake.deleted], [[], [], []]);
});

// dragout.ts `handOut`: "Brought back over the window, it goes where a carry inside could".
test("rows brought back over the window go in the edit they're dropped on", async () => {
  reset();
  const done = carriedRows(rowsOut);
  move(0, 400);
  await done;
  under = editRow(7);
  backOver(150, 300);
  assert.equal(fake.edits.dropTarget, 7);
  backDropped(150, 300);
  assert.deepEqual(
    fake.added.map((a) => a.slice(0, 2)),
    [["put", 7]],
  );
  fake.ended({ ...took, delivered: false });
  backDropped(150, 300);
  assert.equal(fake.added.length, 1, "dropped again after its end");
});

// dragout.ts `letGoElsewhere`: "files dropped there are others', to add: its files may be minutes being made or
// copied yet".
test("rows let go on another app: files dropped in are heard while it copies them", async () => {
  reset();
  const done = carriedRows(rowsOut);
  move(0, 400);
  await done;
  under = editRow(7);
  backOver(150, 300);
  fake.letGo(-1);
  assert.equal(draggingOut(), true, "let go of by the end of another drag");
  fake.letGo();
  assert.equal(draggingOut(), false, "files dropped in go unheard till the copy is over");
  assert.equal(fake.edits.dropTarget, null, "still shown over the edit");
  backDropped(150, 300);
  assert.deepEqual(fake.added, [], "what's with the other app was dropped here too");
  fake.ended({ ...took, delivered: false, failed: "Its file is gone." });
  assert.equal(fake.toasts.at(-1), "Couldn't hand over the files: Its file is gone.", "its end goes unheard");
  assert.equal(fake.letGoListeners.size, 0, "still listening for it");
});

// dragout.ts `letGoElsewhere`: "Unless another drag has begun since, whose window it is."
test("rows let go on another app leave the window to the drag begun since", async () => {
  reset();
  const first = carriedRows(rowsOut);
  move(0, 400);
  await first;
  const other = fake.numbers.at(-1);
  const next = carriedRows(rowsOut);
  move(0, 400);
  await next;
  fake.letGo(other);
  assert.equal(draggingOut(), true, "the second drag's files coming back would be added");
  fake.letGo();
  assert.equal(draggingOut(), false);
  fake.ended(took, other);
  fake.ended(took);
  assert.equal(fake.letGoListeners.size, 0);
});

// dragout.ts `handOut`: "Refused, or its files not handed over, it says why."
test("rows refused, or not handed over, say why", async () => {
  reset();
  const done = carriedRows(async () => {
    throw "“Day 1” can't be dragged out.";
  });
  move(0, 400);
  await done;
  assert.deepEqual(fake.toasts, ["“Day 1” can't be dragged out."]);
  assert.equal(fake.listeners.size, 0);

  const next = carriedRows(rowsOut);
  move(0, 400);
  await next;
  fake.ended({ ...took, delivered: false, failed: "Its file is gone." });
  assert.equal(fake.toasts.at(-1), "Couldn't hand over the files: Its file is gone.");
});

test("rows let go just past the edge, before the drag began, go nowhere", async () => {
  reset();
  const done = carriedRows(rowsOut);
  move(0, 400);
  up(0, 400);
  await done;
  assert.deepEqual([fake.dragged, fake.added, fake.toasts], [[], [], []]);
  assert.equal(fake.listeners.size, 0);
});

// dragout.ts `handOut`: "None begun, so files dropped in next aren't its own."
test("rows let go as their drag was being set up: files dropped in next are heard", async () => {
  reset();
  const done = carriedRows(rowsOut);
  move(0, 400);
  while (!fake.listeners.size) await Promise.resolve();
  up(0, 400);
  await done;
  assert.deepEqual(fake.dragged, []);
  assert.equal(fake.listeners.size, 0);
  assert.equal(draggingOut(), false, "still taken for a drag of its own");
});

test("rows with no drag out of the window (the website's demo) end at the edge", async () => {
  reset();
  const done = carriedRows();
  move(0, 400);
  await done;
  assert.equal(fake.clips.carried, 0);
  assert.deepEqual(fake.dragged, []);
});

test("a drag whose file couldn't be made says so once it's over", async () => {
  reset();
  const done = carriedSet(true, async () => pair());
  move(120, 120);
  move(0, 300);
  await done;
  fake.ended?.({ delivered: false, failed: "no footage", finished_only: false, receiver: null });
  await tick();
  assert.equal(fake.clips.error, "Couldn't make the clip: no footage");
  assert.deepEqual(fake.deleted, [3, 4]);
});

test("a drag out begun while the last one's files are still being handed over: each hears its own end", async () => {
  reset();
  const ended = { delivered: true, failed: null, finished_only: false, receiver: null };
  // Let go on a file manager that copies the files as they're made (Dolphin,
  // Explorer, Finder): the system's drag is over, its end still to come.
  const first = carriedSet(true, async () => pair());
  move(120, 120);
  move(0, 300);
  await first;
  const second = carriedSet(true, async () => pair().map((c) => ({ ...c, id: c.id + 2 })));
  move(120, 120);
  move(0, 300);
  await second;
  assert.deepEqual(fake.dragged, [
    [3, 4],
    [5, 6],
  ]);
  fake.ended(ended, fake.numbers[0]);
  await tick();
  assert.deepEqual(fake.deleted, [3, 4], "the second's clips were forgotten as the first ended");
  // An edit's drag out (edits.rs drag_edit) has no number: neither's.
  fake.ended(ended, null);
  await tick();
  assert.deepEqual(fake.deleted, [3, 4], "forgotten as an edit's drag ended");
  // The second, brought back over the window, still lands where a carry would.
  under = { closest: (/** @type {string} */ s) => (s === ".clip-bar" ? {} : null) };
  backOver(300, 300);
  assert.equal(fake.clips.overBar, true, "brought back over the clip bar, nothing lit up");
  backLeft();
  fake.ended(ended, fake.numbers[1]);
  await tick();
  assert.deepEqual(fake.deleted, [3, 4, 5, 6], "the second's own end wasn't heard");
});

test("the same clips dragged out again while the first drag's are still being handed over: kept till the last ends", async () => {
  reset();
  const ended = { delivered: true, failed: null, finished_only: false, receiver: null };
  // Let go on a file manager that copies them as they're made; the same
  // stretches pulled out again meanwhile are the same clips (clips.make).
  const first = carriedSet(true, async () => pair());
  move(120, 120);
  move(0, 300);
  await first;
  const second = carriedSet(true, async () => pair());
  move(120, 120);
  move(0, 300);
  await second;
  assert.deepEqual(fake.dragged, [
    [3, 4],
    [3, 4],
  ]);
  fake.ended(ended, fake.numbers[0]);
  await tick();
  assert.deepEqual(fake.deleted, [], "forgotten as the first ended, while the second still hands them over");
  fake.ended(ended, fake.numbers[1]);
  await tick();
  assert.deepEqual(fake.deleted, [3, 4], "not forgotten once the last was over");
});

test("the same clips pulled out again but let go before that drag began: the first's still hands them over", async () => {
  reset();
  const first = carriedSet(true, async () => pair());
  move(120, 120);
  move(0, 300);
  await first;
  // Let go just past the edge, before the second's system drag could begin.
  const second = carriedSet(true, async () => pair());
  move(120, 120);
  move(0, 300);
  up(-5, 300);
  await second;
  await tick();
  assert.deepEqual(fake.deleted, [], "forgotten while the first drag still hands them over");
  fake.ended({ delivered: true, failed: null, finished_only: false, receiver: null }, fake.numbers[0]);
  await tick();
  assert.deepEqual(fake.deleted, [3, 4]);
});

// dragout.ts `inUse`: "The clips carried, from when they're made for it".
test("the same clips picked up again, still inside the window as the first drag ends: kept for the second", async () => {
  const ended = { delivered: true, failed: null, finished_only: false, receiver: null };
  // Theirs in before the first drag ends, or asked for and given just after it.
  for (const late of [false, true]) {
    reset();
    const first = carriedSet(true, async () => pair());
    move(120, 120);
    move(0, 300);
    await first;
    /** @type {(list: unknown[]) => void} */
    let given = () => {};
    const second = carriedSet(true, () => (late ? new Promise((r) => (given = r)) : Promise.resolve(pair())));
    move(120, 120);
    await tick();
    fake.ended(ended, fake.numbers[0]);
    given(pair());
    await tick();
    assert.deepEqual(fake.deleted, [], "forgotten as the first ended, while the second carries them");
    move(0, 300);
    await second;
    assert.deepEqual(fake.dragged.at(-1), [3, 4]);
    fake.ended(ended, fake.numbers[1]);
    await tick();
    assert.deepEqual(fake.deleted, [3, 4], "not forgotten once the last was over");
  }
});

test("a clip kept in the clip bar while its drag out is still being handed over stays", async () => {
  reset();
  const done = carriedSet(true, async () => pair());
  move(120, 120);
  move(0, 300);
  await done;
  // C pressed on the same stretch meanwhile (clips.make with shown): a pill.
  fake.clips.list = [{ ...pair()[0], shown: true }, pair()[1]];
  fake.ended({ delivered: true, failed: null, finished_only: false, receiver: null });
  await tick();
  assert.deepEqual(fake.deleted, [4], "the clip kept meanwhile was deleted as the drag ended");
});

test("where the system can't wait for the files, the drag begins once they're made", async () => {
  reset();
  fake.beforeMade = false;
  const done = carriedSet(true, async () => pair());
  move(120, 120);
  move(0, 300);
  await done;
  assert.deepEqual(fake.waited, [3, 4], "didn't wait for the files");
  assert.deepEqual(fake.dragged, [[3, 4]]);
  fake.ended?.({ delivered: true, failed: null, finished_only: false, receiver: null });
  await tick();
});

test("the button up before the system's drag could begin: nothing said, the clips forgotten, whatever the words", async () => {
  reset();
  fake.begins = () => false;
  const done = carriedSet(true, async () => pair());
  move(120, 120);
  move(0, 300);
  await done;
  await tick();
  assert.deepEqual(fake.dragged, [[3, 4]]);
  assert.equal(fake.clips.error, null);
  assert.deepEqual(fake.deleted, [3, 4], "kept, for a drag that never began");
});

test("a drag the app refused is said, even when its words say released", async () => {
  reset();
  // (Tauri rejects with the command's error text.)
  fake.begins = () =>
    /** @type {boolean} */ (/** @type {unknown} */ (Promise.reject("The clip was released from the library.")));
  const done = carriedSet(true, async () => pair());
  move(120, 120);
  move(0, 300);
  await done;
  await tick();
  assert.equal(fake.clips.error, "The clip was released from the library.");
  assert.deepEqual(fake.deleted, [3, 4]);
});

// What a clip's file is made as, said by `madeAsWanted` (the page's half of
// what crates/core clips.rs `made_as` says).

/** A made clip's file and the encoding recorded for it. @param {string} file_path @param {{ codec: string, quality: string }} [encoding] */
const madeClip = (file_path, encoding) =>
  /** @type {Parameters<typeof madeAsWanted>[0]} */ (/** @type {unknown} */ ({ file_path, encoding }));
/** Clips are made as @param {"mp4" | "mov"} clip_format @param {string} [clip_codec] @param {string} [clip_quality] */
const wanted = (clip_format, clip_codec, clip_quality) =>
  /** @type {Parameters<typeof madeAsWanted>[1]} */ (
    /** @type {unknown} */ ({ clip_format, clip_codec, clip_quality })
  );

/**
 * A file in another format is not as clips are made now (crates/core
 * clips.rs `made_as`: "The page asks the same"; dragout.ts `madeAsWanted`).
 */
test("a file in another format is not as clips are made now", () => {
  assert.equal(
    madeAsWanted(madeClip("/c/1.mp4", { codec: "h264", quality: "standard" }), wanted("mov", "dnxhr", "proxy")),
    false,
  );
  assert.equal(
    madeAsWanted(madeClip("/c/1.mov", { codec: "dnxhr", quality: "proxy" }), wanted("mp4", "h264", "standard")),
    false,
  );
  assert.equal(
    madeAsWanted(madeClip("/c/1.MOV", { codec: "dnxhr", quality: "proxy" }), wanted("mp4")),
    false,
    "whatever the case of its extension",
  );
  assert.equal(
    madeAsWanted(madeClip("/c/1.mp4", { codec: "h264", quality: "standard" }), wanted("mp4", "h264", "standard")),
    true,
  );
  assert.equal(
    madeAsWanted(madeClip("/c/1.mov", { codec: "prores", quality: "high" }), wanted("mov", "prores", "high")),
    true,
  );
});

/**
 * A file in another codec or quality is not as clips are made now
 * (a fix for 0.7.2: a clip made as H.264 stayed as it was after clips were
 * set to H.265; dragout.ts `madeAsWanted`).
 */
test("a file in another codec or quality is not as clips are made now", () => {
  const h264 = madeClip("/c/1.mp4", { codec: "h264", quality: "standard" });
  assert.equal(madeAsWanted(h264, wanted("mp4", "h265", "standard")), false, "codec");
  assert.equal(madeAsWanted(h264, wanted("mp4", "h264", "high")), false, "quality");
  assert.equal(madeAsWanted(h264, wanted("mp4", "h265", "high")), false, "both");
  const prores = madeClip("/c/1.mov", { codec: "prores", quality: "high" });
  assert.equal(madeAsWanted(prores, wanted("mov", "dnxhr", "high")), false, "a MOV in another codec");
  assert.equal(madeAsWanted(prores, wanted("mov", "prores", "standard")), false, "a MOV in another quality");
  assert.equal(madeAsWanted(h264, wanted("mp4", "h264", "standard")), true, "as now");
});

/**
 * A file with no encoding recorded reads as its format was made when codecs
 * were no choice: MP4 as H.264 standard, MOV as DNxHR proxy (dragout.ts
 * `encodingBefore` and `madeAsWanted`: "else as a file of its format was made
 * before that was").
 */
test("a file with no encoding recorded reads as its format was made then", () => {
  assert.equal(madeAsWanted(madeClip("/c/1.mp4"), wanted("mp4", "h264", "standard")), true);
  assert.equal(madeAsWanted(madeClip("/c/1.mp4"), wanted("mp4", "h265", "standard")), false);
  assert.equal(madeAsWanted(madeClip("/c/1.mp4"), wanted("mp4", "h264", "high")), false);
  assert.equal(madeAsWanted(madeClip("/c/1.mov"), wanted("mov", "dnxhr", "proxy")), true);
  assert.equal(madeAsWanted(madeClip("/c/1.mov"), wanted("mov", "prores", "proxy")), false);
  assert.equal(madeAsWanted(madeClip("/c/1.mov"), wanted("mov", "dnxhr", "standard")), false);
  assert.equal(
    madeAsWanted(madeClip("/c/1.mp4"), wanted("mp4")),
    true,
    "settings that choose nothing want the format's own",
  );
  assert.equal(
    madeAsWanted(madeClip("/c/1.mov"), wanted("mov")),
    true,
    "settings that choose nothing want the format's own",
  );
});

/**
 * Sound alone is as wanted in any codec of its format (dragout.ts
 * `madeAsWanted`: "Sound alone is the same in every codec of its format"): .m4a is MP4's, .wav MOV's.
 */
test("sound alone is as wanted in any codec of its format", () => {
  assert.equal(
    madeAsWanted(madeClip("/c/1.m4a", { codec: "h264", quality: "standard" }), wanted("mp4", "h265", "high")),
    true,
  );
  assert.equal(madeAsWanted(madeClip("/c/1.m4a"), wanted("mp4", "h265", "high")), true);
  assert.equal(
    madeAsWanted(madeClip("/c/1.wav", { codec: "dnxhr", quality: "proxy" }), wanted("mov", "prores", "high")),
    true,
  );
  assert.equal(madeAsWanted(madeClip("/c/1.WAV"), wanted("mov", "prores", "high")), true);
  assert.equal(
    madeAsWanted(madeClip("/c/take.m4a.mp4", { codec: "h264", quality: "standard" }), wanted("mp4", "h265", "high")),
    false,
    "a picture's file only named so",
  );
  assert.equal(madeAsWanted(madeClip("/c/1.m4a"), wanted("mov", "dnxhr", "proxy")), false, "but in its format");
  assert.equal(madeAsWanted(madeClip("/c/1.wav"), wanted("mp4", "h264", "standard")), false, "but in its format");
});

/**
 * The page and the app give the same answer on whether a file is as clips are
 * made now, for every codec and quality Settings › Encoding offers
 * (crates/core clips.rs `made_as`: "The page asks the same (dragout.ts
 * `madeAsWanted`)"). One table, crates/core/tests/data/made-as.json, is read
 * here and by the core's tests.
 */
test("a file is as wanted for the page exactly when it is for the app", () => {
  /** @type {{ file: string, made: string | null, as_wanted: string[] }[]} */
  const table = JSON.parse(
    readFileSync(new URL("../../../../crates/core/tests/data/made-as.json", import.meta.url), "utf8"),
  );
  assert.ok(table.length > 0);
  for (const { file, made, as_wanted } of table) {
    const [madeCodec, madeQuality] = made?.split(" ") ?? [];
    const clip = madeClip(file, made ? { codec: madeCodec, quality: madeQuality } : undefined);
    for (const codec of Object.keys(CODEC_NAMES)) {
      const format = codec === "dnxhr" || codec === "prores" ? "mov" : "mp4";
      for (const quality of Object.keys(QUALITY_NAMES)) {
        const now = `${codec} ${quality}`;
        const answer = madeAsWanted(clip, wanted(format, codec, quality));
        assert.equal(answer, as_wanted.includes(now), `${file} made as ${made}, clips now ${now}`);
      }
    }
  }
});

/**
 * An app that takes finished files only is named when its name is known
 * (0.7.1: "Some apps take finished files only. If one takes nothing or
 * refuses the drop before the clip is made, VODscribe says which app it
 * was"; dragout.ts `finishedOnly`).
 */
test("an app that takes finished files only is named when its name is known", () => {
  assert.equal(
    finishedOnly("Kdenlive", 1),
    "Kdenlive takes finished files only. The clip is being made; drag it from the clip bar when it's ready.",
  );
  assert.equal(
    finishedOnly(null, 1),
    "That app takes finished files only. The clip is being made; drag it from the clip bar when it's ready.",
  );
  assert.equal(finishedOnly("", 1).startsWith("That app takes"), true, "an empty name is none");
});

/** dragout.ts `finishedOnly`: "a piece's of the open edit isn't the one shown": its clip is its VOD's
 *  (clips.rs `add_piece_clip`), and the edit's own bar doesn't have it. */
test("a piece's clip refused by such an app is said to be in its VOD's clip bar", async () => {
  await inEditFour(async () => {
    const { vodId } = fake.clips;
    const { addPieceClip } = fake.api;
    const piece = { id: 9, start: 0, end: 5, shown: false, status: "pending", file_path: null };
    Object.assign(fake.clips, { vodId: null, list: [piece] });
    fake.api.addPieceClip = async () => /** @type {any} */ (piece);
    try {
      const done = carried(5);
      move(0, 300);
      await tick();
      fake.ended({ delivered: false, failed: null, finished_only: true, receiver: "Kdenlive" });
      await done;
      assert.deepEqual(fake.toasts, [
        "Kdenlive takes finished files only. The clip is being made; drag it from its VOD's clip bar when it's ready.",
      ]);
      assert.deepEqual(fake.kept, [9]);
    } finally {
      Object.assign(fake.clips, { vodId });
      fake.api.addPieceClip = addPieceClip;
    }
  });
});

/** dragout.ts `finishedOnly`: "a clip open in the editor has no clip bar under it": what's kept of
 *  its stretches is on the bar the clip is on, and that's what's named. */
test("an open clip's stretches refused by such an app are said to be in the clip bar the clip is on", () =>
  inEditFour(async (items) => {
    fake.edits.open = { id: 4, snippet_of: { kind: "vod", id: 1 } };
    try {
      const done = carriedSet(true, async () => pair(), true, items);
      move(120, 120);
      move(0, 300);
      await tick();
      fake.ended({ delivered: false, failed: null, finished_only: true, receiver: "Kdenlive" });
      await done;
      assert.deepEqual(fake.toasts, [
        "Kdenlive takes finished files only. The clips are being made; drag them from the clip bar this clip is on when they're ready.",
      ]);
      assert.deepEqual(fake.kept, [3, 4]);
    } finally {
      fake.edits.open = undefined;
    }
  }));

/** Several clips refused by such an app are said as they (dragout.ts `finishedOnly`). */
test("several clips refused by such an app are said as they", () => {
  assert.equal(
    finishedOnly("Kdenlive", 2),
    "Kdenlive takes finished files only. The clips are being made; drag them from the clip bar when they're ready.",
  );
  assert.equal(
    finishedOnly(null, 3),
    "That app takes finished files only. The clips are being made; drag them from the clip bar when they're ready.",
  );
});

/**
 * Clips let go while being made are said to land once made (0.7.1: "once you
 * let it go on another app, VODscribe says it's being made"; dragout.ts
 * `making`).
 */
test("clips let go while being made are said to land once made", () => {
  assert.equal(making(1), "Making the clip. It'll be where you dropped it once it's made.");
  assert.equal(making(2), "Making 2 clips. They'll be where you dropped them once they're made.");
  assert.equal(making(5), "Making 5 clips. They'll be where you dropped them once they're made.");
});

/**
 * A clip downloaded into the clip bar instead says so (0.7.1 Fixes: "The
 * download note survives a drag ... Download clip puts it on the clip bar to
 * drag out once it's made"; drag-note.mjs: "Download clip makes the clip in
 * the clip bar ... and says so"; dragout.ts `downloading`).
 */
test("a clip downloaded into the clip bar instead says so", () => {
  assert.equal(downloading(1), "Downloading the clip. Drag it from the clip bar when it's ready.");
  assert.equal(downloading(2), "Downloading the clips. Drag them from the clip bar when they're ready.");
});

/**
 * A drag's own files coming back are not added to the library (0.4.1 Fixes:
 * "A clip dragged out of the window and back in couldn't be dropped on an
 * edit or the clip bar"; dragout.ts `isOutgoing`: the files, or the names they're
 * handed out by in the folder beside each, `Paths::clip_names`).
 */
test("a drag's own files coming back are not added to the library", async () => {
  reset();
  assert.equal(isOutgoing(["/lib/clips/7.mp4"]), false, "none is being dragged");
  const done = carriedSet(true, async () => [
    { id: 7, start: 0, end: 5, shown: false, status: "ready", file_path: "/lib/clips/7.mp4" },
    { id: 8, start: 5, end: 10, shown: false, status: "ready", file_path: "C:\\lib\\clips\\8.mp4" },
    { id: 11, start: 10, end: 15, shown: false, status: "ready", file_path: "/lib/clips/11-1.mp4" },
  ]);
  move(120, 120);
  move(0, 300);
  await done;
  // A clip made since each make got a file of its own (`Paths::clip_make`):
  // its names are still in the folder named by its id.
  assert.equal(isOutgoing(["/lib/clips/11-1.mp4"]), true, "a later make's file");
  assert.equal(isOutgoing(["/lib/clips/11/Day 3 10-15.mp4"]), true, "a name of a later make");
  assert.equal(isOutgoing(["/lib/clips/11-1/x.mp4"]), false, "no folder is named by the make");
  assert.equal(isOutgoing(["/lib/clips/7.mp4"]), true, "the file");
  assert.equal(isOutgoing(["/lib/clips/7/Day 3 0-5.mp4"]), true, "a name it is handed out by");
  assert.equal(isOutgoing(["C:\\lib\\clips\\8\\Day 3 5-10.mp4"]), true, "a name, on Windows");
  assert.equal(isOutgoing(["/lib/clips/7.mp4", "/lib/clips/7/x.mp4", "C:\\lib\\clips\\8.mp4"]), true, "all of them");
  assert.equal(isOutgoing(["/lib/clips/7.mp4", "/home/me/other.mp4"]), false, "one that is not");
  assert.equal(isOutgoing(["/lib/clips/70/x.mp4"]), false, "another clip's folder");
  assert.equal(isOutgoing(["/lib/clips/7.mp4.bak"]), false, "another file");
  assert.equal(isOutgoing(["/lib/clips/7"]), false, "the folder itself is not a file of it");
  assert.equal(isOutgoing([]), false, "nothing");
  assert.equal(isOutgoing(["/lib/clips/7.mp4", "/lib/clips/7/Day 3 0-5.mp4"]), true, "the file and its name together");
  fake.ended?.({ delivered: true, failed: null, finished_only: false, receiver: null });
  await tick();
  // A dot in a folder's name is not the file's extension.
  const dotted = carriedSet(true, async () => [
    { id: 9, start: 0, end: 5, shown: false, status: "ready", file_path: "/lib/v1.2/clips/9.mp4" },
    { id: 10, start: 5, end: 10, shown: false, status: "ready", file_path: "/lib/v1.2/clips/10.mp4" },
  ]);
  move(120, 120);
  move(0, 300);
  await dotted;
  assert.equal(isOutgoing(["/lib/v1.2/clips/9/Day 3 0-5.mp4"]), true, "a name, under a dotted folder");
  assert.equal(isOutgoing(["/lib/v1.2/other.mp4"]), false, "a file beside, not of it");
  // (Its own no longer a moment after it's over: the next spec.)
  fake.ended?.({ delivered: true, failed: null, finished_only: false, receiver: null });
  await tick();
});

/**
 * However a drag out ends, a moment later the window takes what's dropped on
 * it again, the drag's own files too (0.6.0: files and links dropped anywhere
 * are added; dragout.ts `out`, `isOutgoing`). Left as it was, every file and
 * link dropped would be taken for the drag's till the app is started again.
 */
test("however a drag out ends, files dropped on the window are added again a moment later", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const heard = async () => {
    for (let i = 0; i < 60; i++) await Promise.resolve();
  };
  const nothing = { delivered: false, failed: null, finished_only: false, receiver: null };
  /** Each end the app tells (clips.rs `DragEnded`), and a drag it couldn't begin. @type {[string, () => void][]} */
  const ends = [
    ["taken by another app", () => fake.ended({ ...nothing, delivered: true })],
    ["called off, refused, or let go on nothing", () => fake.ended(nothing)],
    ["brought back to the window", () => (backOver(300, 300), backDropped(300, 300), fake.ended(nothing))],
    ["let go on an app that takes finished files only", () => fake.ended({ ...nothing, finished_only: true })],
    ["never made", () => fake.ended({ ...nothing, failed: "the download was blocked" })],
    ["refused to DaVinci Resolve", () => fake.ended({ ...nothing, resolve: "refused" })],
    ["let go before it began", () => {}],
    ["one that couldn't begin", () => {}],
  ];
  for (const [how, end] of ends) {
    reset();
    if (how === "let go before it began") fake.begins = () => false;
    if (how === "one that couldn't begin")
      fake.begins = () => {
        throw new Error("The drag couldn't start.");
      };
    const file = "/lib/clips/7.mp4";
    const done = carriedSet(true, async () => [
      { id: 7, start: 0, end: 5, shown: false, status: "ready", file_path: file },
    ]);
    move(120, 120);
    move(0, 300);
    await done;
    assert.equal(draggingOut(), true, how);
    end();
    await heard();
    t.mock.timers.tick(999);
    assert.equal(draggingOut(), true, `${how}: its own drop, heard a moment late, would be added`);
    t.mock.timers.tick(1);
    assert.equal(draggingOut(), false, `${how}: what's dropped next is taken for this drag's`);
    assert.equal(isOutgoing([file]), false, `${how}: its file still is`);
    assert.equal(fake.listeners.size, 0, `${how}: still listening for its end`);
  }
});

/** A carried stretch is said as its length, then its times (dragout.ts `stretchSaid`: "0:05  1:00–1:05"). */
// dragout.ts `showGhost`: "flying there from `from` (at once, with less motion asked for)".
test("a stretch picked up flies to the pointer, but not with less motion asked for", async () => {
  for (const asked of [false, true]) {
    [flown, less] = [0, asked];
    const done = carried(5);
    up(100, 100);
    await done;
    assert.equal(flown, asked ? 0 : 1);
  }
  less = false;
});

// dragout.ts `holdToCarry`: "One that moves from where it began, or is let go, off the picture too, carries nothing".
test("a press on the picture that moves away slowly, or ends off it, carries nothing; one held still does", (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  reset();
  /** @type {number[][]} */
  const carries = [];
  let clicks = 0;
  const hold = holdToCarry(
    () => (x, y) => void carries.push([x, y]),
    () => void clicks++,
  );
  /** @param {() => void} then What comes while it's held. */
  const press = (then) => {
    hold.down(/** @type {PointerEvent} */ ({ button: 0, clientX: 100, clientY: 100 }));
    then();
    t.mock.timers.tick(HOLD_MS);
  };
  press(() => {
    for (let x = 103; x <= 298; x += 3) move(x, 100);
  });
  assert.deepEqual(carries, [], "moved 198 px");
  press(() => up(100, 100));
  press(() => send({ type: "pointercancel", buttons: 0 }));
  press(() => move(100, 100, 0));
  assert.deepEqual(carries, [], "let go");
  hold.click();
  assert.equal(clicks, 1, "a click plays or pauses");
  press(() => move(102, 101));
  assert.deepEqual(carries, [[102, 101]]);
  hold.click();
  assert.equal(clicks, 1, "its release is no click");
});

test("a carried stretch is said as its length then its times", () => {
  assert.equal(stretchSaid(60, 65), "0:05  1:00–1:05");
  assert.equal(stretchSaid(3725, 3785), "1:00  1:02:05–1:03:05");
});

// (0.6.0: "drop files and links anywhere" adds them; dragout.ts `letGoElsewhere`.)
test("clips let go on another app: other files dropped in are heard while they're still on their way, their own aren't", async () => {
  reset();
  const files = pair().map((c) => ({ ...c, status: "ready", file_path: `/clips/${c.id}.mp4` }));
  const done = carriedSet(true, async () => files);
  move(120, 120);
  move(0, 300);
  await done;
  under = editRow(7);
  backOver(150, 300);
  fake.letGo(-1);
  assert.equal(draggingOut(), true, "let go of by another drag's");
  fake.letGo();
  assert.equal(draggingOut(), false, "files dropped in go unheard till the drag is over");
  assert.equal(fake.edits.dropTarget, null, "still shown over the edit");
  assert.ok(isOutgoing(["/clips/3/Clip.mp4"]), "a clip of its own would be added");
  backDropped(150, 300);
  assert.deepEqual(fake.added, [], "what's with the other app was dropped here too");
  await tick();
  assert.deepEqual(fake.deleted, [], "forgotten while the other app takes them");
  fake.ended(took);
  await tick();
  assert.deepEqual(fake.deleted, [3, 4]);
  assert.equal(fake.letGoListeners.size, 0, "still listening for it");
});

test("rows let go on another app: files dropped in are heard while that one copies theirs", async () => {
  reset();
  const done = carriedRows(rowsOut);
  move(0, 400);
  await done;
  fake.letGo();
  assert.equal(draggingOut(), false, "files dropped in go unheard till the drag is over");
  fake.ended(took);
  assert.equal(fake.letGoListeners.size, 0, "still listening for it");
});

test("clips let go on another app leave the window to the drag begun since", async () => {
  reset();
  const first = carriedSet(true, async () => pair());
  move(120, 120);
  move(0, 300);
  await first;
  const other = fake.numbers.at(-1);
  const next = carriedSet(true, async () => pair());
  move(120, 120);
  move(0, 300);
  await next;
  fake.letGo(other);
  assert.equal(draggingOut(), true, "the second drag's files coming back would be added");
  fake.letGo();
  assert.equal(draggingOut(), false);
  fake.ended(took, other);
  fake.ended(took);
  await tick();
});

test("a carry begun once a clip was let go on another app keeps its lit place as that drag ends", async () => {
  reset();
  const first = carriedSet(true, async () => pair());
  move(120, 120);
  move(0, 300);
  await first;
  fake.letGo();
  const next = carried(5);
  under = editRow(7);
  move(200, 200);
  assert.equal(fake.edits.dropTarget, 7);
  fake.ended(took);
  assert.equal(fake.edits.dropTarget, 7, "the edit under what's carried no longer shows it");
  up(200, 200);
  await next;
});

/** core settings.rs `ClipCodec::name` ("Its name as Settings › Encoding shows it (the page's `CODEC_NAMES`)"). */
test("a codec is named as the app names it", () => {
  const named = Object.entries(CODEC_NAMES).map(([codec, name]) => ({ codec, name }));
  assert.deepEqual(named, sharedRule("codec-name").cases);
});

// Edits opened under a carry (`opensEdits`): App.svelte's part, faked. An
// edit asked for is open at once; it's on the page once the test says (`shown`).
/** @type {{ asked: number[], back: number[], shown: () => void, slow: boolean }} */
const opens = { asked: [], back: [], shown: () => {}, slow: false };
opensEdits((id) => {
  if (fake.edits.openId === id) return null;
  opens.asked.push(id);
  const before = { openId: fake.edits.openId, doc: fake.clips.doc, vodId: fake.clips.vodId };
  Object.assign(fake.edits, { openId: id });
  Object.assign(fake.clips, { doc: { kind: "edit", id }, vodId: null });
  return {
    shown: opens.slow ? new Promise((r) => (opens.shown = r)) : Promise.resolve(),
    back: async () => {
      opens.back.push(id);
      Object.assign(fake.edits, { openId: before.openId });
      Object.assign(fake.clips, { doc: before.doc, vodId: before.vodId });
    },
  };
});
function resetOpens() {
  reset();
  opens.asked.length = opens.back.length = fake.askedOf.length = 0;
  opens.slow = false;
  Object.assign(fake.edits, { openId: null });
  Object.assign(fake.clips, { doc: { kind: "vod", id: 1 }, vodId: 1 });
}
/** What's on the open edit's timeline; a drop there goes before its second piece. */
const onTimeline = { closest: () => null };
dropsInEdit(
  /** @type {HTMLElement} */ (/** @type {unknown} */ ({ contains: (/** @type {unknown} */ el) => el === onTimeline })),
  () => ({ index: 1, time: 3 }),
);
const clipBar = { closest: (/** @type {string} */ s) => (s === ".clip-bar" ? {} : null) };
/** Long enough for a still pointer to be resting (resting.ts `IDLE`). */
const rested = () => new Promise((r) => setTimeout(r, 150));
/** Clip 9's pill of VOD 1, carried from (100, 100). */
const pill = () =>
  carry(
    /** @type {Parameters<typeof carry>[0]} */ (
      /** @type {unknown} */ ({
        vod: { id: 1, audio_only: true, thumb: null },
        start: 0,
        end: 5,
        title: "Mine",
        clip: 9,
        ownPlayer: false,
        from: { left: 0, top: 0, width: 10, height: 10 },
        x: 100,
        y: 100,
      })
    ),
  );
/** The pointer rests on edit `id`'s row. @param {number} id */
async function restOnRow(id) {
  under = editRow(id);
  move(200, 200);
  await rested();
}

test("resting on an edit's row opens the edit once, and the clip goes in where it's dropped on its timeline", async () => {
  resetOpens();
  const done = carried(5);
  await restOnRow(7);
  assert.deepEqual(opens.asked, [7]);
  move(201, 200);
  await rested();
  assert.deepEqual(opens.asked, [7], "opened again while resting on it");
  under = onTimeline;
  move(500, 500);
  assert.equal(fake.edits.inserting, 3, "no marker where it would go");
  up(500, 500);
  await done;
  assert.deepEqual(
    fake.added.map(([how, id, , index]) => [how, id, index]),
    [["addRange", 7, 1]],
  );
  assert.deepEqual(opens.back, [], "the edit dropped into was closed");
});

test("a carry crossing an edit's row, or let go on it before it rests, opens nothing", async () => {
  resetOpens();
  const crossing = carried(5);
  under = editRow(7);
  move(200, 200);
  under = null;
  move(400, 400);
  await rested();
  assert.deepEqual(opens.asked, []);
  under = editRow(7);
  move(200, 200);
  up(200, 200);
  await crossing;
  await rested();
  assert.deepEqual(opens.asked, []);
  assert.equal(fake.added.length, 1, "not dropped on the row");
});

test("let go on nothing, or called off with Escape, what was open before the first edit opened is back", async () => {
  for (const end of [() => up(500, 500), () => send(/** @type {Sent} */ ({ type: "keydown", key: "Escape" }))]) {
    resetOpens();
    const done = carried(5);
    await restOnRow(7);
    await restOnRow(8);
    assert.deepEqual(opens.asked, [7, 8]);
    under = null;
    move(500, 500);
    end();
    await done;
    assert.deepEqual(opens.back, [7], "not back to what was open before the first");
    assert.deepEqual(fake.added, []);
  }
});

test("let go over an edit still opening: dropped once it's there, on its timeline and not on what was under it before", async () => {
  resetOpens();
  opens.slow = true;
  const done = carried(5);
  await restOnRow(7);
  // Its clip bar shows first, where its timeline is about to be.
  under = clipBar;
  move(500, 500);
  assert.equal(fake.clips.overBar, false, "lit while the edit is still coming in");
  up(500, 500);
  move(510, 510, 0);
  await tick();
  assert.deepEqual([fake.added, opens.back], [[], []], "dropped, or gone back, before the edit was there");
  under = onTimeline;
  opens.shown();
  await done;
  assert.deepEqual(
    fake.added.map(([how, id, , index]) => [how, id, index]),
    [["addRange", 7, 1]],
  );
  assert.deepEqual(opens.back, []);
});

test("let go on the row of an edit still opening goes in at once; Escape after letting go elsewhere calls it off", async () => {
  resetOpens();
  opens.slow = true;
  const onRow = carried(5);
  await restOnRow(7);
  up(200, 200);
  await onRow;
  assert.equal(fake.added.length, 1);
  resetOpens();
  opens.slow = true;
  const off = carried(5);
  await restOnRow(7);
  under = onTimeline;
  up(500, 500);
  send(/** @type {Sent} */ ({ type: "keydown", key: "Escape" }));
  await off;
  opens.shown();
  await tick();
  assert.deepEqual(fake.added, []);
  assert.deepEqual(opens.back, [7]);
});

test("a clip's pill dropped on the clip bar of an edit opened under it goes there as the clip, its own cuts kept", async () => {
  resetOpens();
  const done = pill();
  await restOnRow(7);
  under = clipBar;
  move(500, 500);
  up(500, 500);
  await done;
  assert.deepEqual(fake.added, [["put", 7, [{ kind: "clip", id: 9 }], true]]);
});

test("a clip's pill taken out of the window after an edit opened under it is still that clip's file", async () => {
  resetOpens();
  const done = pill();
  await restOnRow(7);
  under = null;
  move(0, 300);
  await tick();
  assert.deepEqual(fake.askedOf, [["vod", 1, 9]]);
  assert.deepEqual(fake.dragged, [[9]]);
  fake.ended?.({ delivered: true, failed: null, finished_only: false, receiver: null });
  await done;
  assert.deepEqual(opens.back, [], "the edit closed under the system's drag");
});

test("the note before a site's first download is still asked at the edge after an edit opened, over the VOD again", async () => {
  resetOpens();
  fake.noted = true;
  const done = carried(5);
  await restOnRow(7);
  under = null;
  move(0, 300);
  await done;
  await tick();
  assert.deepEqual(opens.back, [7]);
  assert.ok(fake.answer, "the note wasn't shown");
  assert.deepEqual(fake.dragged, [], "a drag began without it");
  /** @type {(yes: boolean) => void} */ (fake.answer)(false);
});

test("a stretch of one edit's timeline goes on the timeline of another opened under it, never on its own", async () => {
  for (const [into, added] of /** @type {[number, number][]} */ ([
    [7, 1],
    [4, 0],
  ])) {
    resetOpens();
    Object.assign(fake.edits, { openId: into === 4 ? 4 : 3 });
    const span = { kind: "span", clip: 4, from: 0, to: 5 };
    const done = carrySet(
      /** @type {Parameters<typeof carrySet>[0]} */ (
        /** @type {unknown} */ ({
          items: [span],
          label: "",
          stretches: [],
          files: async () => [],
          from: { left: 0, top: 0, width: 10, height: 10 },
          x: 100,
          y: 100,
        })
      ),
    );
    if (into === 7) await restOnRow(7);
    under = onTimeline;
    move(500, 500);
    up(500, 500);
    await done;
    assert.deepEqual(fake.added, added ? [["put", 7, [span], false, 1]] : [], `into edit ${into}`);
  }
});

// dragout.ts `carrySet`: "Of another edit or a VOD, this one opened under the carry, they aren't."
test("clips made ahead of another edit's stretches go again when those are dropped on the open edit's clip bar", async () => {
  for (const [clip, forgotten] of /** @type {[number, number[]][]} */ ([
    [4, [3, 4]],
    [7, []],
  ])) {
    resetOpens();
    const span = { kind: "span", clip, from: 0, to: 5 };
    const done = carriedSet(true, async () => pair(), true, [span]);
    await restOnRow(7);
    under = clipBar;
    move(500, 500);
    up(500, 500);
    await done;
    await tick();
    assert.deepEqual(fake.added, [["put", 7, [span], true]], `of edit ${clip}`);
    assert.deepEqual(fake.deleted, forgotten, `of edit ${clip}`);
  }
});

test("rows of the library carried open nothing", async () => {
  resetOpens();
  const done = carrySet(
    /** @type {Parameters<typeof carrySet>[0]} */ (
      /** @type {unknown} */ ({
        items: [{ kind: "vod", id: 1 }],
        label: "1 VOD",
        stretches: [],
        from: { left: 0, top: 0, width: 10, height: 10 },
        x: 100,
        y: 100,
      })
    ),
  );
  await restOnRow(7);
  up(200, 200);
  await done;
  assert.deepEqual(opens.asked, []);
  assert.equal(fake.added.length, 1);
});

test("where a piece came from no longer ends its carry once another edit is open", async () => {
  resetOpens();
  let home = 0;
  const done = carry(
    /** @type {Parameters<typeof carry>[0]} */ (
      /** @type {unknown} */ ({
        vod: { id: 1, audio_only: true, thumb: null },
        start: 0,
        end: 5,
        ownPlayer: false,
        from: { left: 0, top: 0, width: 10, height: 10 },
        x: 100,
        y: 100,
        home: {
          el: { getBoundingClientRect: () => ({ left: 400, right: 600, top: 400, bottom: 600 }) },
          back: () => home++,
        },
      })
    ),
  );
  await restOnRow(7);
  under = onTimeline;
  move(500, 500);
  assert.equal(home, 0);
  up(500, 500);
  await done;
  assert.equal(fake.added.length, 1);
});

/** "Make new edit", atop the library's list. */
const newEdit = { closest: (/** @type {string} */ s) => (s === "[data-new-edit]" ? {} : null) };

test("dropped on another edit's row, or Make new edit, after one opened: the edit it went in is left open", async () => {
  for (const [
    on,
    made,
    asked,
    left,
    back,
  ] of /** @type {[unknown, { id: number } | null, number[], number | null, number[]][]} */ ([
    [editRow(8), null, [7, 8], 8, []],
    [newEdit, { id: 99 }, [7, 99], 99, []],
    // Couldn't be made: it went nowhere.
    [newEdit, null, [7], null, [7]],
  ])) {
    resetOpens();
    fake.created = made;
    const done = carried(5);
    await restOnRow(7);
    under = on;
    move(200, 260);
    up(200, 260);
    await done;
    await tick();
    assert.equal(fake.added.length, 1);
    assert.deepEqual([opens.asked, fake.edits.openId, opens.back], [asked, left, back]);
  }
});

test("dropped on a row, or Make new edit, with no edit opened under it: the page stays as it was", async () => {
  for (const on of [editRow(8), newEdit]) {
    resetOpens();
    fake.created = { id: 99 };
    const done = carried(5);
    under = on;
    move(200, 260);
    up(200, 260);
    await done;
    await tick();
    assert.equal(fake.added.length, 1);
    assert.deepEqual(opens.asked, []);
  }
});

test("several dropped on Make new edit after an edit opened under them: the new one is opened", async () => {
  resetOpens();
  fake.created = { id: 99 };
  const items = [
    { kind: "clip", id: 3 },
    { kind: "clip", id: 4 },
  ];
  const done = carrySet(
    /** @type {Parameters<typeof carrySet>[0]} */ (
      /** @type {unknown} */ ({
        items,
        label: "2 clips",
        stretches: [],
        files: async () => [],
        from: { left: 0, top: 0, width: 10, height: 10 },
        x: 100,
        y: 100,
      })
    ),
  );
  await restOnRow(7);
  under = newEdit;
  move(200, 100);
  up(200, 100);
  await done;
  await tick();
  assert.deepEqual(fake.added, [["createWith", items]]);
  assert.equal(fake.edits.openId, 99);
});

test("another edit opened by hand as the new one is made stays open", async () => {
  resetOpens();
  fake.created = { id: 99 };
  const done = carried(5);
  await restOnRow(7);
  under = newEdit;
  move(200, 100);
  up(200, 100);
  Object.assign(fake.edits, { openId: 8 });
  await done;
  await tick();
  assert.deepEqual(opens.asked, [7]);
});

test("a row that scrolled away as the pointer came to rest opens on the next rest there", async () => {
  resetOpens();
  const done = carried(5);
  under = editRow(7);
  move(200, 200);
  under = null;
  await rested();
  under = editRow(7);
  move(201, 200);
  await rested();
  assert.deepEqual(opens.asked, [7]);
  up(201, 200);
  await done;
});

test("let go with an edit still opening, and another opened by hand meanwhile: not dropped there, nor taken off it", async () => {
  for (const escaped of [false, true]) {
    resetOpens();
    opens.slow = true;
    const done = carried(5);
    await restOnRow(7);
    under = null;
    move(500, 500);
    up(500, 500);
    Object.assign(fake.edits, { openId: 8 });
    under = onTimeline;
    if (escaped) send(/** @type {Sent} */ ({ type: "keydown", key: "Escape" }));
    opens.shown();
    await done;
    await tick();
    assert.deepEqual([fake.added, opens.back], [[], []]);
  }
});

test("held near the end of the library's list as it scrolls, no row passing under it opens; the one it stops on does", async () => {
  resetOpens();
  const list = { scrollTop: 0, getBoundingClientRect: () => ({ left: 0, right: 300, top: 100, bottom: 500 }) };
  rows = list;
  const done = carried(5);
  under = editRow(7);
  move(150, 490);
  for (let i = 0; i < 12; i++) {
    if (i === 6) under = editRow(8);
    nextFrame?.();
    await new Promise((r) => setTimeout(r, 25));
  }
  assert.deepEqual(opens.asked, [], "opened one passing");
  await rested();
  assert.deepEqual(opens.asked, [8]);
  up(150, 490);
  await done;
  assert.equal(nextFrame, null);
});

// dragout.ts `vodOut`: "as its row picked in the library goes. None for a null one".
test("a VOD whose video is here goes out from its button, and one that isn't doesn't", async () => {
  reset();
  /** The button pressed and moved, as `pressToDrag` tells it; `late`: let go before the drag is asked for. */
  const pressed = async (/** @type {any} */ vod, late = false) => {
    const button = vodOut(vod);
    const event = /** @type {any} */ ({});
    if (button.press?.(event) === false) return;
    button.start(event, { x: 0, y: 0 });
    // Its VOD changed under the press: the button's options are new ones.
    if (late) vodOut({ ...vod }).end?.(true);
    await tick();
    if (!late) button.end?.(true);
  };
  await pressed(null);
  assert.deepEqual(fake.dragged, [], "a VOD not downloaded went out");
  await pressed({ id: 7 }, true);
  assert.deepEqual(fake.dragged, [], "a drag begun with the button up never ends");
  await pressed({ id: 7 });
  assert.deepEqual(fake.dragged, [[{ kind: "vod", id: 7 }]]);
  assert.ok(draggingOut(), "brought back over the window, it would be added again");
  fake.ended({ delivered: false, failed: "Its file is gone.", finished_only: false, receiver: null });
  assert.equal(fake.toasts.at(-1), "Couldn't hand over the files: Its file is gone.");
});

test("the end of a VOD's drag, minutes after it was let go, leaves a carry begun since alone", async () => {
  reset();
  const button = vodOut(/** @type {any} */ ({ id: 7 }));
  const event = /** @type {any} */ ({});
  button.press?.(event);
  button.start(event, { x: 0, y: 0 });
  await tick();
  button.end?.(true);
  fake.letGo();
  assert.equal(draggingOut(), false);
  // Dolphin is still copying it as a stretch is carried inside the window.
  const carried = { start: 1, end: 2 };
  fake.clips.carrying = /** @type {any} */ (carried);
  fake.clips.carried = 1;
  fake.ended(took);
  assert.deepEqual(fake.clips.carrying, carried, "the carry was ended by the drag before it");
  assert.equal(fake.clips.carried, 1);
});
