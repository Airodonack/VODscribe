// The action table and its bindings (keymap.ts), and that its defaults do
// what the handlers' own key tests did before it, press for press:
// node --test apps/desktop/src/lib/keymap.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

// playerKeys.ts imports "./keymap" as the page's bundler finds it; here it
// is the .ts file it is.
register(
  "data:text/javascript," +
    encodeURIComponent(`
export async function resolve(specifier, context, next) {
  if (specifier.startsWith("./") && !/\\.[a-z]+$/.test(specifier) && context.parentURL?.endsWith(".ts"))
    return next(specifier + ".ts", context);
  return next(specifier, context);
}`),
);
const {
  ACTIONS,
  LEGEND_GROUPS,
  SCOPES,
  ariaKeys,
  bindingOf,
  buildMap,
  canonical,
  caps,
  conflicts,
  defaultsOf,
  keyOf: keyOn,
  label,
  matches,
  parse,
  plainest,
  pressIn,
  typesText,
} = await import("./keymap.ts");
const { isEscape, markFramesOf, transportKey } = await import("./playerKeys.ts");

/** @typedef {import("./keymap.ts").KeyLike} Press */
/** @typedef {import("./keymap.ts").Os} Os */
/** @typedef {import("./keymap.ts").Is} Is */
/** @typedef {import("./keymap.ts").ActionId} ActionId */
/** @typedef {{ moving: boolean, fullscreen: boolean, os?: Os }} At */

/** A key press: `key` with the modifiers named in `mods` ("ctrl alt shift meta").
 *  @param {string} key @returns {Press} */
const press = (key, mods = "") => ({
  key,
  ctrlKey: mods.includes("ctrl"),
  altKey: mods.includes("alt"),
  shiftKey: mods.includes("shift"),
  metaKey: mods.includes("meta"),
});

/** `is` over the defaults on `os`, as keys.svelte.ts makes it.
 *  @param {Os} os @param {Record<string, string[]>} overrides @returns {Is} */
const isOn = (os, overrides = {}) => {
  const map = buildMap(os, overrides);
  return (e, id) => matches(e, id, map, os);
};
/** @type {Os[]} */
const OSES = ["linux", "mac", "windows"];

/** keymap.ts, module doc: "Bindings are written as text, \"Ctrl+Shift+ArrowLeft\", \"Meta+[\", \"Shift+<\", \" \" for Space: the modifiers in the order Ctrl, Alt, Shift, Meta". */
test("bindings are written one way: Ctrl, Alt, Shift, Meta, then the key", () => {
  assert.equal(canonical("Shift+Ctrl+Z"), "Ctrl+Shift+z");
  assert.equal(canonical("Meta+Shift+ArrowLeft"), "Shift+Meta+ArrowLeft");
  assert.equal(canonical(" "), " ");
  assert.equal(canonical("Shift+ "), "Shift+ ");
  assert.equal(canonical("Ctrl++"), "Ctrl++");
  assert.deepEqual([...(parse("Ctrl++")?.mods ?? [])], ["Ctrl"]);
  assert.equal(parse("Ctrl++")?.key, "+");
  for (const bad of ["", "Ctrl", "Shift+Control", "Ctrl+Ctrl+z", "Ctrl+", "arrowleft"])
    assert.equal(canonical(bad), null, bad);
  for (const action of ACTIONS)
    for (const b of [...action.defaults.linux, ...action.defaults.mac])
      assert.equal(canonical(b), b, `${action.id} ${b} is written as matched`);
});

/** keymap.ts, module doc: "A press matches a binding when its key and all four modifiers are the same, so \"b\" and \"Ctrl+b\" are different bindings"; `keyName`: "so Shift or Caps Lock don't change it". */
test("a press is its key, lower-cased, and exactly its modifiers", () => {
  assert.equal(bindingOf(press("K", "shift"), "linux"), "Shift+k");
  assert.equal(bindingOf(press("<", "shift"), "linux"), "Shift+<");
  assert.equal(bindingOf(press("z", "ctrl meta"), "linux"), "Ctrl+Meta+z");
  assert.equal(bindingOf(press("Shift", "shift"), "linux"), null);
  assert.equal(bindingOf(press("Control", "ctrl"), "linux"), null);
  const bare = isOn("linux", { "cut.here": ["b"] });
  assert.ok(bare(press("B"), "cut.here"), "Caps Lock doesn't matter");
  assert.ok(!bare(press("b", "ctrl"), "cut.here"));
  assert.ok(!isOn("linux", { "cut.here": ["Ctrl+b"] })(press("b"), "cut.here"));
});

/** A press on a real keyboard: what it types, the key's place and its number, as the web views give them.
 *  @param {string} key @param {string} code @param {number} keyCode @param {string} [mods] @returns {Press} */
const typed = (key, code, keyCode, mods = "") => ({
  ...press(key, mods),
  code,
  keyCode,
  getModifierState: (/** @type {string} */ name) => name === "AltGraph" && mods.includes("altgr"),
});
/** What press `e` fires on `os`, of every action. @param {Press} e @param {Os} os @param {Record<string, string[]>} [overrides] */
const fires = (e, os = "linux", overrides = {}) => {
  const is = isOn(os, overrides);
  return ACTIONS.filter((a) => is(e, a.id)).map((a) => a.id);
};

/** keymap.ts, module doc: "Two presses are named by the key's Latin letter instead ...: a letter of an alphabet without them (Russian's Ctrl+Z is \"я\", Greek's \"ζ\")". */
test("on a layout with no Latin letters, a letter's key is the one in its place", () => {
  // As WebKitGTK gives them (no number for another alphabet's letters), and as WebView2 does.
  for (const [layout, z, b, c, m] of [
    ["Russian", "я", "и", "С", "Ь"],
    ["Greek", "ζ", "β", "Ψ", "Μ"],
    ["Hebrew", "ז", "נ", "C", "M"],
    ["Arabic", "ئ", "لا", "ؤ", "ة"],
    ["Thai", "ผ", "ิ", "ฉ", "ท"],
    ["Korean", "ㅋ", "ㅠ", "ㅊ", "ㅡ"],
  ])
    for (const numbered of [false, true]) {
      /** @param {string} key @param {string} letter @param {string} [mods] */
      const at = (key, letter, mods) => typed(key, `Key${letter}`, numbered ? letter.charCodeAt(0) : 0, mods);
      assert.deepEqual(fires(at(z, "Z", "ctrl")), ["undo"], layout);
      assert.deepEqual(fires(at(b, "B")), ["cut.here"], layout);
      assert.deepEqual(fires(at(b, "B", "ctrl alt")), ["view.pane"], layout);
      assert.deepEqual(fires(at(c, "C", "shift")), ["captions.toggle"], layout);
      assert.deepEqual(fires(at(m, "M", "shift")), ["mute.toggle"], layout);
      assert.equal(keyOn(at(z, "Z"), "linux"), "z", layout);
    }
});

/** keymap.ts, module doc: "A layout that has the Latin letters is only ever read by them, wherever they are: AZERTY's A and Dvorak's are A. Signs stay as typed". */
test("on a Latin layout a key is what it types, wherever it is", () => {
  // AZERTY: A where Q is, W where Z is, "," where M is.
  assert.deepEqual(fires(typed("a", "KeyQ", 65, "ctrl")), ["select.all"]);
  assert.deepEqual(fires(typed("w", "KeyZ", 87, "ctrl")), []);
  assert.deepEqual(fires(typed(",", "KeyM", 188)), ["frame.back"]);
  assert.deepEqual(fires(typed("m", "Semicolon", 77)), ["mark.highlight"]);
  // Dvorak: "'" where Q is, ";" where Z is, "." where E is, Z where "/" is.
  assert.deepEqual(fires(typed("'", "KeyQ", 222, "ctrl")), []);
  assert.deepEqual(fires(typed(";", "KeyZ", 186, "ctrl")), []);
  assert.deepEqual(fires(typed(".", "KeyE", 190)), ["frame.forward"]);
  assert.deepEqual(fires(typed("z", "Slash", 90, "ctrl")), ["undo"]);
  // German: Y and Z change places. Turkish: "ı" where I is, "i" elsewhere.
  assert.deepEqual(fires(typed("z", "KeyY", 90, "ctrl")), ["undo"]);
  assert.deepEqual(fires(typed("ı", "KeyI", 73)), []);
  assert.deepEqual(fires(typed("i", "Quote", 222)), ["selection.in"]);
  // What AltGr types is a sign of its own, on any layout ("µ" from M, Greek's "ϻ").
  for (const key of ["µ", "ϻ", "{", "Dead"]) assert.deepEqual(fires(typed(key, "KeyM", 0, "altgr")), [], key);
});

/** keymap.ts `keyOf`: "Option on a Mac changes what's typed, but not with Control held"; CHANGELOG.md, 0.7.0: the chapters and highlights column's ⌥⌘B. */
test("on a Mac, a letter held with Option is the letter, not the sign it types", () => {
  assert.deepEqual(fires(typed("∫", "KeyB", 66, "alt meta"), "mac"), ["view.pane"]);
  // Dvorak's B is where N is; what's in B's place there is X.
  assert.deepEqual(fires(typed("∫", "KeyN", 66, "alt meta"), "mac"), ["view.pane"]);
  assert.deepEqual(fires(typed("≈", "KeyB", 88, "alt meta"), "mac"), []);
  assert.equal(bindingOf(typed("´", "KeyE", 69, "alt"), "mac"), "Alt+e");
  assert.equal(bindingOf(typed("Dead", "KeyE", 69, "alt"), "mac"), "Alt+e");
  assert.equal(bindingOf(typed("f", "KeyF", 70, "ctrl alt"), "mac"), "Ctrl+Alt+f");
  // A key that's no letter is still what it types; elsewhere Alt changes nothing.
  assert.equal(bindingOf(typed("∞", "Digit5", 53, "alt"), "mac"), "Alt+∞");
  assert.equal(bindingOf(typed("ArrowLeft", "ArrowLeft", 37, "alt"), "mac"), "Alt+ArrowLeft");
  assert.equal(bindingOf(typed("ı", "KeyI", 73, "alt"), "windows"), "Alt+ı");
});

/** keymap.ts `pressIn`: "one an action was given as its key is typed (up to 0.7.3 Controls kept \"Ctrl+я\" and \"Alt+∫\" so) is still that ... One or the other, so a press never fires the two." */
test("a key saved as another alphabet types it still works, and does only that", () => {
  const z = typed("я", "KeyZ", 0, "ctrl");
  assert.deepEqual(fires(z, "linux", { "search.focus": ["Ctrl+я"] }), ["search.focus"]);
  assert.deepEqual(fires(typed("z", "KeyZ", 90, "ctrl"), "linux", { "search.focus": ["Ctrl+я"] }), ["undo"]);
  assert.equal(pressIn(buildMap("linux", { "search.focus": ["Ctrl+я"] }), z, "linux"), "Ctrl+я");
  assert.deepEqual(fires(typed("∫", "KeyB", 66, "alt meta"), "mac", { undo: ["Alt+Meta+∫"] }), ["undo"]);
  // A new one is kept by its letter, so it's the same key once the layout is switched.
  assert.equal(pressIn(buildMap("linux", {}), z, "linux"), "Ctrl+z");
});

/** keymap.ts `NO_KEY`: "`e.key`s that name no key: a layout's dead key, and one an input method has." */
test("a dead key, or one an input method is composing with, is no binding", () => {
  for (const os of OSES)
    for (const [key, code] of [
      ["Dead", "BracketLeft"],
      ["Unidentified", "KeyB"],
      ["Process", "KeyB"],
    ])
      assert.equal(bindingOf(typed(key, code, 229), os), null, `${os} ${key}`);
  assert.equal(bindingOf(typed("∫", "KeyB", 229, "alt"), "mac"), "Alt+∫", "composing, no letter is read");
});

/** keymap.ts `buildMap`: "its defaults, or the user's own list where `overrides` has one (an empty list: no key). Bindings that aren't are dropped; ids the table doesn't have are left alone" (CHANGELOG.md, 0.6.0: "Every keyboard control can be changed."). */
test("the user's bindings replace an action's defaults, and only its", () => {
  const map = buildMap("linux", { "play.toggle": ["P", "nonsense key"], "cut.here": [], "gone.action": ["x"] });
  assert.deepEqual(map.get("play.toggle"), ["p"]);
  assert.deepEqual(map.get("cut.here"), []);
  assert.deepEqual(map.get("seek.back5"), ["ArrowLeft"]);
  // @ts-expect-error: an id the table doesn't have
  assert.ok(!map.has("gone.action"));
  const is = isOn("linux", { "play.toggle": ["p"] });
  assert.ok(is(press("p"), "play.toggle"));
  assert.ok(!is(press(" "), "play.toggle"));
});

/** keymap.ts `label`: "\"⇧⌘Z\" on a Mac, \"Ctrl+Shift+Z\" elsewhere"; `caps`, `plainest`. */
test("each OS writes keys its own way", () => {
  assert.equal(label("Shift+Meta+z", "mac"), "⇧⌘Z");
  assert.equal(label("Meta+[", "mac"), "⌘[");
  assert.equal(label("Ctrl+Alt+f", "mac"), "⌃⌥F");
  assert.equal(label("Ctrl+Shift+z", "linux"), "Ctrl+Shift+Z");
  assert.equal(label("Alt+ArrowLeft", "windows"), "Alt+←");
  assert.equal(label("Meta+f", "linux"), "Super+F");
  assert.equal(label("Meta+f", "windows"), "Win+F");
  assert.equal(label(" ", "linux"), "Space");
  assert.deepEqual(caps(["Shift+ArrowLeft", "Shift+ArrowRight"], "linux"), ["Shift", "+", "←", "→"]);
  assert.deepEqual(caps(["Shift+ArrowLeft", "Shift+ArrowRight"], "mac"), ["⇧", "←", "→"]);
  assert.deepEqual(caps(["Ctrl+z", "Shift+z"], "linux"), ["Ctrl", "+", "Z", "or", "Shift", "+", "Z"]);
  assert.deepEqual(plainest([" ", "k", "Shift+ ", "Shift+k", "Ctrl+Shift+k"]), [" ", "k"]);
  // The first default is the one shown: the OS's own.
  /** @param {Os} os @param {ActionId} id */
  const first = (os, id) => label(buildMap(os, {}).get(id)?.[0] ?? "", os);
  assert.equal(first("mac", "search.focus"), "⌘F");
  assert.equal(first("linux", "search.focus"), "Ctrl+F");
  assert.equal(first("windows", "nav.back"), "Alt+←");
  assert.equal(first("mac", "nav.forward"), "⌘]");
  assert.equal(first("mac", "redo"), "⇧⌘Z");
  assert.equal(first("linux", "mute.toggle"), "Shift+M");
});

/** keymap.ts `fullscreen.toggle`: "F, and F11 as on Linux and Windows. Not on a Mac". */
test("F11 toggles full screen where the system means it to, beside F", () => {
  for (const os of /** @type {Os[]} */ (["linux", "windows"])) {
    assert.ok(isOn(os)(press("F11"), "fullscreen.toggle"), `F11 on ${os}`);
    assert.ok(isOn(os)(press("f"), "fullscreen.toggle"), `F on ${os}`);
  }
  // On a Mac F11 shows the desktop, so only F.
  assert.ok(!isOn("mac")(press("F11"), "fullscreen.toggle"));
  assert.ok(isOn("mac")(press("f"), "fullscreen.toggle"));
});

/** keymap.ts `conflicts`: "Keys two actions have by default are shared on purpose", so the defaults name no conflict. */
test("ids are unique, and the defaults clash nowhere they could both be live", () => {
  const ids = ACTIONS.map((a) => a.id);
  assert.equal(new Set(ids).size, ids.length);
  for (const os of OSES) {
    const map = buildMap(os, {});
    for (const [id, bindings] of map)
      for (const b of bindings) assert.deepEqual(conflicts(map, b, id, os), [], `${os}: ${id} ${b}`);
  }
});

/** keymap.ts `conflicts`: "The actions other than `id` that `binding` would be taken from: those live at the same time with the binding in `map`" (Settings › Controls' "Used by …"). */
test("a key taken by an action live at the same time is named", () => {
  const map = buildMap("linux", {});
  /** @param {string} binding @param {ActionId} id @param {Map<ActionId, string[]>} m */
  const ids = (binding, id, m = map) => conflicts(m, binding, id, "linux").map((a) => a.id);
  assert.deepEqual(ids("k", "frame.back10"), ["play.toggle"]);
  assert.deepEqual(ids("Ctrl+z", "cut.here"), ["undo"]);
  assert.deepEqual(ids("j", "edit.render"), ["seek.back10"]);
  assert.deepEqual(ids("q", "play.toggle"), []);
  // Delete is the selected mark's, or else the edit's: on purpose.
  assert.deepEqual(ids("Delete", "edit.remove"), []);
  // Given away, it's free again.
  assert.deepEqual(ids("k", "frame.back10", buildMap("linux", { "play.toggle": [" "] })), []);
});

/** keymap.ts `conflicts`: "All of them, not just the first: Delete is four actions' by default, and a key given to another action must leave each of them (Settings › Controls' Replace)." */
test("a key several actions have is named for each, so Replace takes it from them all", () => {
  // Delete removes four things by default; given to Play, it must leave each,
  // or Delete would go on removing as well as playing.
  const map = buildMap("linux", {});
  const others = conflicts(map, "Delete", "play.toggle", "linux").map((a) => a.id);
  assert.deepEqual(others, ["library.remove", "clips.remove", "edit.remove", "mark.remove"]);
  /** @type {Record<string, string[]>} */
  const replaced = { "play.toggle": [...(map.get("play.toggle") ?? []), "Delete"] };
  for (const id of others) replaced[id] = (map.get(/** @type {ActionId} */ (id)) ?? []).filter((b) => b !== "Delete");
  const after = buildMap("linux", replaced);
  for (const id of others) assert.ok(!after.get(/** @type {ActionId} */ (id))?.includes("Delete"), id);
  assert.deepEqual(conflicts(after, "Delete", "play.toggle", "linux"), []);
});

/** keymap.ts `Scope`: "`library` is a row of the library's list with the focus, which it keeps once clicked: the row is asked before any of them". */
test("a key that moves a library row is named when given to anything else", () => {
  for (const os of OSES) {
    const map = buildMap(os, {});
    /** @param {string} binding @param {ActionId} id */
    const ids = (binding, id) => conflicts(map, binding, id, os).map((a) => a.id);
    for (const id of /** @type {ActionId[]} */ (["undo", "play.toggle", "edit.render", "mark.rename"])) {
      assert.deepEqual(ids("Alt+ArrowUp", id), ["library.rowUp"], `${os}: ${id}`);
      assert.deepEqual(ids("Alt+ArrowDown", id), ["library.rowDown"], `${os}: ${id}`);
    }
    assert.deepEqual(ids("k", "library.rowUp"), ["play.toggle"], os);
  }
});

/** ClipStrip.svelte: "its rename key (F2 unless changed) on its name renames it". */
test("the key that renames a clip is F2, named when given to anything live beside the clip bar", () => {
  for (const os of OSES) {
    assert.ok(isOn(os)(press("F2"), "clip.rename"), os);
    assert.ok(!isOn(os, { "clip.rename": ["r"] })(press("F2"), "clip.rename"), os);
    for (const id of /** @type {ActionId[]} */ (["undo", "play.toggle", "edit.render", "mark.remove"]))
      assert.deepEqual(
        conflicts(buildMap(os, {}), "F2", id, os).map((a) => a.id),
        ["clip.rename"],
        `${os}: ${id}`,
      );
  }
});

/** keymap.ts `apart`: "Renaming a clip needs the focus on its name ... and a library row's moves need the focus on the row: one key can do each in its place." */
test("a clip's rename shares a key with a mark's rename or a row's moves unasked", () => {
  const map = buildMap("linux", {});
  /** @param {string} binding @param {ActionId} id */
  const ids = (binding, id) => conflicts(map, binding, id, "linux").map((a) => a.id);
  for (const id of /** @type {ActionId[]} */ (["mark.rename", "library.rowUp", "library.rowDown"]))
    assert.deepEqual(ids("F2", id), [], id);
  for (const key of ["Enter", "Alt+ArrowUp", "Alt+ArrowDown"]) assert.deepEqual(ids(key, "clip.rename"), [], key);
  // The mark's rename and a row's moves can meet: the row keeps the focus while a mark is selected.
  assert.deepEqual(ids("Enter", "library.rowUp"), ["mark.rename"]);
});

/** CHANGELOG.md, 0.7.0: "press A on a highlight (or right-click it, or use the menu key) to pick the edit to add it to." */
test("the key that adds to an edit is A, named when given to anything live beside it", () => {
  for (const os of OSES) {
    assert.ok(isOn(os)(press("a"), "edit.addTo"), os);
    assert.ok(isOn(os)(press("A"), "edit.addTo"), `${os}: with Caps Lock`);
    assert.ok(!isOn(os)(press("a", os === "mac" ? "meta" : "ctrl"), "edit.addTo"), `${os}: select all's is its own`);
    for (const id of /** @type {ActionId[]} */ (["undo", "play.toggle", "edit.render", "mark.rename"]))
      assert.deepEqual(
        conflicts(buildMap(os, {}), "a", id, os).map((a) => a.id),
        ["edit.addTo"],
        `${os}: ${id}`,
      );
  }
});

/** keymap.ts `ariaKeys`: "`bindings` as `aria-keyshortcuts` lists them (\"Control+a F2\"), or undefined if there are none." */
test("a screen reader is told an action's keys by the names it knows", () => {
  assert.equal(ariaKeys(["Ctrl+a", "F2"]), "Control+a F2");
  assert.equal(ariaKeys(["Shift+Meta+ArrowLeft", " "]), "Shift+Meta+ArrowLeft Space");
  assert.equal(ariaKeys([]), undefined);
});

// What the handlers did before the action table, transcribed from them
// (Player.svelte, EditView.svelte and App.svelte `onKey`/`onWindowKey`,
// cuts.svelte.ts `markKey`, playerKeys.ts `transportKey` and `stepOf`), as
// the effect each press had. `moving`: a highlight is selected (Enter
// renames it, the frame and seek keys move it, Delete removes it).

/** @param {Press} e */
const keyOf = (e) => (e.key.length === 1 ? e.key.toLowerCase() : e.key);
/** @type {Record<string, number>} */
const STEPS = { ArrowLeft: -5, ArrowRight: 5, j: -10, l: 10 };
/** @param {string} key @param {boolean} shift */
const stepOf = (key, shift) =>
  key in STEPS ? (shift && key.startsWith("Arrow") ? Math.sign(STEPS[key]) : STEPS[key]) : undefined;
const FPS = 30;

/** @param {string} key @param {Press} e @param {boolean} moving */
function oldMark(key, e, moving) {
  if (!moving) return undefined;
  if (key === "Enter") return "rename";
  if (key === "Escape") return "let go";
  const frameKey = key === "," || key === "." || key === "<" || key === ">";
  if (frameKey || stepOf(key, e.shiftKey) !== undefined) {
    const frames = frameKey
      ? (key === "," || key === "<" ? -1 : 1) * (e.shiftKey ? 10 : 1)
      : Math.round((stepOf(key, e.shiftKey) ?? 0) * FPS);
    return `mark ${frames}`;
  }
  if (key === "Delete" || key === "Backspace") return "remove mark";
  return undefined;
}

/** @param {string} key @param {boolean} shift @param {boolean} fullscreen */
function oldTransport(key, shift, fullscreen) {
  if (key === "f" || (key === "Escape" && fullscreen)) return `full ${key === "f" ? !fullscreen : false}`;
  if (key === " " || key === "k") return "play";
  if (key === "," || key === ".") return `step ${key === "," ? -1 : 1}`;
  if (stepOf(key, shift) !== undefined) return `seek ${stepOf(key, shift)}`;
  return null;
}

/** @param {Press} e @param {At} at */
function oldVod(e, { moving, fullscreen }) {
  if (e.altKey) return null;
  const key = keyOf(e);
  const bare = !e.shiftKey && !e.ctrlKey && !e.metaKey;
  if (key === "b") return "cut";
  if (key === "c" && bare) return "clip";
  if (key === "t" && bare) return "transcribe";
  if (e.ctrlKey || e.metaKey) return null;
  if ((key === "i" || key === "o") && !e.shiftKey) return key;
  if (e.shiftKey && (key === "c" || key === "m")) return key === "c" ? "captions" : "mute";
  if (key === "m" || key === "n") return key === "m" ? "highlight" : "chapter";
  return oldMark(key, e, moving) ?? oldTransport(key, e.shiftKey, fullscreen);
}

/** @param {Press} e @param {At} at */
function oldEdit(e, { moving, fullscreen, os }) {
  if (e.altKey) return null;
  const key = keyOf(e);
  if (e.shiftKey && (key === "c" || key === "m") && !e.ctrlKey && !e.metaKey) return key === "c" ? "captions" : "mute";
  if (key === "b" || key === "e") return key === "b" ? "cut" : "render";
  if ((os === "mac" ? e.metaKey : e.ctrlKey) && !e.shiftKey && (key === "ArrowLeft" || key === "ArrowRight"))
    return `piece ${key === "ArrowLeft" ? -1 : 1}`;
  if (e.ctrlKey || e.metaKey) return null;
  if ((key === "i" || key === "o") && !e.shiftKey) return key;
  if (key === "c" && !e.shiftKey) return "clip";
  if ((key === "m" || key === "n") && !e.shiftKey) return key === "m" ? "highlight" : "chapter";
  const mark = oldMark(key, e, moving);
  if (mark) return mark;
  if (key === "Delete" || key === "Backspace") return "remove";
  return oldTransport(key, e.shiftKey, fullscreen);
}

/** @param {Press} e @param {{ os: Os, typing: boolean }} at */
function oldApp(e, { os, typing }) {
  const key = e.key.toLowerCase();
  if ((e.ctrlKey || e.metaKey) && !e.altKey && !typing && (key === "z" || key === "y"))
    return key === "y" || e.shiftKey ? "redo" : "undo";
  const back = os === "mac" ? e.metaKey && !e.altKey && key === "[" : e.altKey && !e.ctrlKey && key === "arrowleft";
  const forward = os === "mac" ? e.metaKey && !e.altKey && key === "]" : e.altKey && !e.ctrlKey && key === "arrowright";
  if (!typing && (back || forward)) return back ? "back" : "forward";
  if ((e.ctrlKey || e.metaKey) && !e.altKey && key === "f") return "search";
  return null;
}

// The same handlers as they are now, asking the map in their order.

/** @param {Press} e @param {Is} is @param {boolean} moving */
function newMark(e, is, moving) {
  if (!moving) return undefined;
  if (is(e, "mark.rename")) return "rename";
  if (isEscape(e)) return "let go";
  const frames = markFramesOf(e, is, FPS);
  if (frames !== undefined) return `mark ${frames}`;
  if (is(e, "mark.remove")) return "remove mark";
  return undefined;
}

/** @param {Press} e @param {Is} is @param {boolean} fullscreen */
function newTransport(e, is, fullscreen) {
  /** @type {string | null} */
  let did = null;
  transportKey(
    e,
    {
      togglePlay: () => (did = "play"),
      seekBy: (s) => (did = `seek ${s}`),
      step: (n) => (did = `step ${n}`),
      fullscreen,
      setFullscreen: (on) => (did = `full ${on}`),
    },
    is,
  );
  return did;
}

/** @param {Press} e @param {Is} is @param {At} at */
function newVod(e, is, { moving, fullscreen }) {
  if (is(e, "cut.here")) return "cut";
  if (is(e, "clip.make")) return "clip";
  if (is(e, "transcribe.here")) return "transcribe";
  if (is(e, "selection.in")) return "i";
  if (is(e, "selection.out")) return "o";
  if (is(e, "captions.toggle")) return "captions";
  if (is(e, "mute.toggle")) return "mute";
  if (is(e, "mark.highlight")) return "highlight";
  if (is(e, "mark.chapter")) return "chapter";
  const mark = newMark(e, is, moving);
  if (mark) return mark;
  // New: the clips selected in the clip bar go (Player.svelte `onKey`).
  if (is(e, "clips.remove")) return "remove clips";
  return newTransport(e, is, fullscreen);
}

/** @param {Press} e @param {Is} is @param {At} at */
function newEdit(e, is, { moving, fullscreen }) {
  if (is(e, "captions.toggle")) return "captions";
  if (is(e, "mute.toggle")) return "mute";
  if (is(e, "cut.here")) return "cut";
  if (is(e, "edit.render")) return "render";
  if (is(e, "edit.pieceEarlier")) return "piece -1";
  if (is(e, "edit.pieceLater")) return "piece 1";
  if (is(e, "selection.in")) return "i";
  if (is(e, "selection.out")) return "o";
  if (is(e, "clip.make")) return "clip";
  if (is(e, "mark.highlight")) return "highlight";
  if (is(e, "mark.chapter")) return "chapter";
  const mark = newMark(e, is, moving);
  if (mark) return mark;
  if (is(e, "edit.remove")) return "remove";
  return newTransport(e, is, fullscreen);
}

/** @param {Press} e @param {Is} is @param {{ typing: boolean }} at */
function newApp(e, is, { typing }) {
  if (!typing && is(e, "undo")) return "undo";
  if (!typing && is(e, "redo")) return "redo";
  if (!typing && is(e, "nav.back")) return "back";
  if (!typing && is(e, "nav.forward")) return "forward";
  if (is(e, "search.focus") && !(typing && typesText(e, "linux"))) return "search";
  // New, with something to select or selected (App.svelte `onWindowKey`,
  // bulk.ts `selectionKey`): all of the clip bar or the library, and the
  // VODs and edits selected removed.
  if (!typing && is(e, "select.all")) return "select all";
  if (!typing && is(e, "library.remove")) return "remove from the library";
  // New (copyPaste.ts, from App.svelte `onWindowKey`): Ctrl+C, Ctrl+X and
  // Ctrl+V, which were the web view's alone (outside text fields: nothing).
  if (!typing && is(e, "edit.copy")) return "copy";
  if (!typing && is(e, "edit.cut")) return "cut out";
  if (!typing && is(e, "edit.paste")) return "paste";
  // New (App.svelte `onWindowKey`): the library and the pane's column shown or hidden.
  if (is(e, "view.library")) return "library shown or hidden";
  if (is(e, "view.pane")) return "pane shown or hidden";
  return null;
}

const KEYS = [
  ..."aAbBcCtTiIoOmMnNeEzZyYfFkKjJlLqQvVxX ,.<>[]{};",
  "ArrowLeft",
  "ArrowRight",
  "ArrowUp",
  "Enter",
  "Delete",
  "Backspace",
  "Escape",
  "F2",
];
const MODS = ["ctrl", "alt", "shift", "meta"];
const PRESSES = KEYS.flatMap((key) =>
  Array.from({ length: 16 }, (_, mask) => press(key, MODS.filter((_, i) => mask & (1 << i)).join(" "))),
);
/** @param {Press} e */
const named = (e) =>
  [e.ctrlKey && "ctrl", e.altKey && "alt", e.shiftKey && "shift", e.metaKey && "meta", JSON.stringify(e.key)]
    .filter(Boolean)
    .join("+");

/** Every default binding on `os`: the keys the app means. @param {Os} os */
const meant = (os) => new Set([...buildMap(os, {}).values()].flat());

/** The window's keys added since the map, on `os`. @param {Os} os */
const windowsNow = (os) => {
  const map = buildMap(os, {});
  return new Set([...(map.get("view.library") ?? []), ...(map.get("view.pane") ?? [])]);
};

/**
 * Why a press that did something before the map does nothing now, or null
 * if it shouldn't have stopped. The old tests were looser than the keys the
 * app meant, and these were let through by accident:
 * - "held as well": the meant key with a modifier more (Super+B, Shift+Space,
 *   Shift+F, Shift+J, Shift+N on a VOD, Shift+Enter, Shift+Delete,
 *   Ctrl+Super+Z, Alt+Shift+←). Among them Shift+"," (a layout whose comma
 *   needs Shift, such as Russian), which stepped a frame, or ten for a mark:
 *   there it is rebound.
 * - "the other way round": Ctrl for ⌘ on a Mac (Ctrl+Z, Ctrl+F), ⌘ (Super)
 *   for Ctrl elsewhere (Super+Z, Super+F).
 * - "Y on a Mac": ⌘Y redid; a Mac's redo is ⇧⌘Z.
 * - "< or > alone": their own key on European keyboards, which moved a
 *   selected mark a frame; US Shift+, and Shift+. still move it ten.
 * - "the window's now": a press a player took by accident that's since the
 *   window's own (Ctrl+Shift+B cut; it shows or hides the library).
 * @param {Os} os @param {Press} e
 */
function dropped(os, e) {
  const binding = bindingOf(e, os);
  const chord = binding === null ? null : parse(binding);
  if (!chord) return null;
  if (windowsNow(os).has(binding ?? "")) return "the window's now";
  if (meant(os).has(binding ?? "")) return null;
  const keys = [...meant(os)].map(parse).filter((c) => c !== null && c.key === chord.key);
  /** @param {Set<string>} mods */
  const covers = (mods) => keys.some((c) => c !== null && [...c.mods].every((m) => mods.has(m)));
  if (covers(chord.mods)) return "held as well";
  const swapped = new Set([...chord.mods].map((m) => (m === "Ctrl" ? "Meta" : m === "Meta" ? "Ctrl" : m)));
  if (covers(swapped)) return "the other way round";
  if (os === "mac" && chord.key === "y") return "Y on a Mac";
  if ((chord.key === "<" || chord.key === ">") && chord.mods.size === 0) return "< or > alone";
  return null;
}

/** What actions added since the map do: each on presses that did nothing before. */
const NEW = new Set([
  "select all",
  "remove from the library",
  "remove clips",
  "library shown or hidden",
  "pane shown or hidden",
  "copy",
  "cut out",
  "paste",
]);

/** The deliberate differences met, by reason, with a press or two each. */
/** @type {Map<string, Set<string>>} */
const met = new Map();
/** @param {Os} os @param {string} where @param {Press} e @param {string | null} now @param {string | null} before */
function check(os, where, e, now, before, context = "") {
  const label = `${os} ${where} ${named(e)}${context}`;
  // An action added since the map, on a press that did nothing: so it may.
  if (before === null && now !== null && NEW.has(now)) {
    if (!met.has("new")) met.set("new", new Set());
    met.get("new")?.add(`${os} ${named(e)} ${now}`);
    return;
  }
  if (now === null && before !== null) {
    const reason = dropped(os, e);
    assert.ok(reason, `${label} did "${before}" and now does nothing`);
    if (!met.has(reason)) met.set(reason, new Set());
    met.get(reason)?.add(`${os} ${named(e)}`);
    return;
  }
  assert.equal(now, before, label);
}

/** keymap.ts, module doc: "The defaults are the keys the app has always meant ... Those now do nothing", walked press by press against the handlers' own tests from before the table. */
test("on every OS, every press does in either player what it did before the map, or nothing", () => {
  for (const os of OSES) {
    const is = isOn(os);
    for (const moving of [false, true])
      for (const fullscreen of [false, true])
        for (const e of PRESSES) {
          const at = { moving, fullscreen, os };
          const context = ` moving=${moving} fullscreen=${fullscreen}`;
          check(os, "vod", e, newVod(e, is, at), oldVod(e, at), context);
          check(os, "edit", e, newEdit(e, is, at), oldEdit(e, at), context);
        }
  }
});

/** CHANGELOG.md, 0.5.0: "C makes a clip (it was E; E now renders an edit)". */
test("an edit's E renders, bare, even before its player is there", () => {
  for (const os of OSES) {
    const is = isOn(os);
    for (const e of PRESSES) {
      const before = !e.altKey && keyOf(e) === "e" ? "render" : null;
      check(os, "edit, no player", e, is(e, "edit.render") ? "render" : null, before);
    }
  }
});

/** keymap.ts, module doc: the app's keys (undo, redo, back, forward, search) as before the table. */
test("on every OS, the app's keys do what they did, in a text field or not, or nothing", () => {
  for (const os of OSES) {
    const is = isOn(os);
    for (const typing of [false, true])
      for (const e of PRESSES)
        check(os, "app", e, newApp(e, is, { typing }), oldApp(e, { os, typing }), ` typing=${typing}`);
  }
});

/** keymap.ts `typesText`: "An action of the app's that's given such a key (Search on \"/\") leaves it to the field the user is typing in". */
test("an app key that types a character leaves it to the text field being typed in", () => {
  // Search given "/": it jumps to the box from anywhere but a text field,
  // where "/" is typed as ever (the box itself, a clip's name, a mark's note).
  const is = isOn("linux", { "search.focus": ["/", "Ctrl+f"] });
  assert.equal(newApp(press("/"), is, { typing: false }), "search");
  assert.equal(newApp(press("/"), is, { typing: true }), null);
  assert.equal(newApp(press("f", "ctrl"), is, { typing: true }), "search", "a chord still reaches it");
  assert.equal(typesText(press(" "), "linux"), true);
  assert.equal(typesText(press("A", "shift"), "linux"), true);
  assert.equal(typesText(press("a", "ctrl"), "linux"), false);
  assert.equal(typesText(press("a", "meta"), "linux"), false);
  assert.equal(typesText(press("ArrowLeft"), "linux"), false);
  // Arabic's "لا" is one key, an accent waits for its letter: both are typed.
  assert.equal(typesText(press("لا"), "linux"), true);
  assert.equal(typesText(press("Dead", "shift"), "linux"), true);
  // Alt+L is a chord, but a Mac's Option with a letter types one of its own.
  assert.equal(typesText(press("l", "alt"), "linux"), false);
  assert.equal(typesText(press("l", "alt"), "windows"), false);
  assert.equal(typesText(press("¬", "alt"), "mac"), true);
});

/** keymap.ts, module doc: "B or Z with Super held as well, Shift+Space, ... Those now do nothing; keymap.test.mjs walks every old press and lists each such one." */
test("the presses let through by accident before are the ones listed", () => {
  // Runs after the three above, which collected them.
  assert.deepEqual([...met.keys()].sort(), [
    "< or > alone",
    "Y on a Mac",
    "held as well",
    "new",
    "the other way round",
    "the window's now",
  ]);
  const all = new Set([...met.values()].flatMap((s) => [...s]));
  for (const example of [
    'linux meta+"b"',
    'linux shift+" "',
    'linux shift+"N"',
    'linux shift+"f"',
    'linux shift+"j"',
    'linux shift+"Enter"',
    'linux shift+"Delete"',
    'linux ctrl+meta+"z"',
    'linux alt+shift+"ArrowLeft"',
    'linux meta+"f"',
    'linux shift+","',
    'mac ctrl+"z"',
    'mac meta+"y"',
    'linux "<"',
    'linux ctrl+"a" select all',
    'mac meta+"a" select all',
    'linux "Delete" remove from the library',
    'linux "Backspace" remove clips',
    'linux ctrl+shift+"B"',
    'mac shift+meta+"B"',
    'linux ctrl+shift+"B" library shown or hidden',
    'linux ctrl+alt+"b" pane shown or hidden',
  ])
    assert.ok(all.has(example), example);
});

/** keymap.ts `Action`: "Bindings, the first the one shown; Windows has Linux's
 *  unless it says." */
test("Windows has Linux's keys unless an action gives its own", () => {
  const own = { id: "x", label: "x", scope: "app", defaults: { linux: ["a"], mac: ["b"], windows: ["c"] } };
  assert.deepEqual(defaultsOf(/** @type {any} */ (own), "linux"), ["a"]);
  assert.deepEqual(defaultsOf(/** @type {any} */ (own), "mac"), ["b"]);
  for (const action of ACTIONS) {
    const { windows } = /** @type {{ windows?: string[] }} */ (action.defaults);
    assert.deepEqual(defaultsOf(action, "windows"), windows ?? action.defaults.linux, action.id);
    assert.deepEqual(defaultsOf(action, "linux"), action.defaults.linux, action.id);
    assert.deepEqual(defaultsOf(action, "mac"), action.defaults.mac, action.id);
  }
  assert.deepEqual(defaultsOf(/** @type {any} */ (own), "windows"), ["c"]);
});

/** keymap.ts `ACTIONS`: "(⌘ for Ctrl where ... metaKey)": a Mac's own keys use ⌘ where the others use Ctrl. */
test("a Mac's defaults use Meta where the other systems use Ctrl", () => {
  for (const action of ACTIONS) {
    for (const b of action.defaults.mac) assert.ok(!parse(b)?.mods.has("Ctrl"), `${action.id} ${b} on a Mac`);
    for (const b of action.defaults.linux) assert.ok(!parse(b)?.mods.has("Meta"), `${action.id} ${b} on Linux`);
  }
});

/** keymap.ts, module doc: "Not in the table, the same everywhere: Escape (cancels, deselects, leaves full screen, closes) ... Tab". */
test("Escape and Tab are no action's key", () => {
  for (const action of ACTIONS)
    for (const os of OSES)
      for (const b of defaultsOf(action, os))
        assert.ok(!["Escape", "Tab"].includes(parse(b)?.key ?? ""), `${action.id} ${b}`);
});

/** keymap.ts `buildMap`: the one way a binding is written, so a key given twice in different ways is one. */
test("a key given twice, written differently, is one binding", () => {
  const map = buildMap("linux", { "play.toggle": ["Shift+Ctrl+P", "Ctrl+Shift+p", "Ctrl+Shift+P"] });
  assert.deepEqual(map.get("play.toggle"), ["Ctrl+Shift+p"]);
});

/** keymap.ts `SCOPES` and `LEGEND_GROUPS`: "The scopes as the user knows them, in the order Settings › Controls groups the keys by"; the legend's four columns. */
test("every action is in a scope Settings groups by and a legend column the players show", () => {
  assert.deepEqual(
    SCOPES.map((s) => s.scope),
    ["app", "player", "edit", "mark", "library"],
  );
  assert.deepEqual(
    LEGEND_GROUPS.map((g) => g.group),
    ["playing", "cutting", "marks", "more"],
  );
  for (const action of ACTIONS) {
    assert.ok(
      SCOPES.some((s) => s.scope === action.scope),
      action.id,
    );
    if ("legend" in action)
      assert.ok(
        LEGEND_GROUPS.some((g) => g.group === action.legend),
        action.id,
      );
  }
  for (const s of SCOPES)
    assert.ok(
      ACTIONS.some((a) => a.scope === s.scope),
      `${s.heading} has an action`,
    );
});

/** keymap.ts `conflicts`: "Empty if none": a key that isn't one, or an action the table lacks, takes nothing from anyone. */
test("a binding that is none, or an action the table lacks, is taken from no one", () => {
  const map = buildMap("linux", {});
  assert.deepEqual(conflicts(map, "Ctrl+", "play.toggle", "linux"), []);
  assert.deepEqual(conflicts(map, "k", /** @type {ActionId} */ ("no.such.action"), "linux"), []);
});

/** keymap.ts `conflicts`: a key written another way still names who has it. */
test("a key is named as taken however it is written", () => {
  const map = buildMap("linux", {});
  assert.deepEqual(
    conflicts(map, "Shift+Ctrl+Z", "cut.here", "linux").map((a) => a.id),
    ["redo"],
  );
});

/** keymap.ts `label`: a binding that isn't one is shown as written. */
test("a binding that is none is shown as it was written", () => {
  assert.equal(label("Ctrl+", "linux"), "Ctrl+");
  assert.deepEqual(caps(["Ctrl+", "k"], "linux"), ["K"]);
});

/** keymap.ts `SCOPES`: "The scopes as the user knows them, in the order Settings › Controls groups the keys by". */
test("Settings groups the keys under the headings Everywhere, Playing, In an edit, With a cut or mark selected, In the library", () => {
  assert.deepEqual(
    SCOPES.map((s) => s.heading),
    ["Everywhere", "Playing", "In an edit", "With a cut or mark selected", "In the library"],
  );
});

/** keymap.ts `LONE`: "`e.key`s that are a modifier on its own: never a binding's key." */
test("a modifier pressed on its own, or no key at all, is no binding", () => {
  for (const key of ["Control", "Shift", "Alt", "AltGraph", "Meta", "OS", ""])
    assert.equal(bindingOf(press(key), "linux"), null, JSON.stringify(key));
  for (const bad of ["Alt", "AltGraph", "OS", "Meta", "Ctrl+Alt", "Shift+Meta"])
    assert.equal(canonical(bad), null, bad);
  assert.equal(isOn("linux", { undo: ["Alt+a"] })(press("Alt", "alt"), "undo"), false);
});

/** keymap.ts `keyName`: "where that's still one character (Turkish \"İ\" becomes two)". */
test("a Turkish İ given to an action is kept, and fires it", () => {
  const press_ = typed("İ", "Quote", 222, "shift");
  const binding = bindingOf(press_, "linux") ?? "";
  assert.equal(canonical(binding), binding);
  assert.deepEqual(fires(press_, "linux", { undo: [binding] }), ["undo"]);
});

/** keymap.ts `parse`: "One character (a letter, a sign, \" \"), or a named key: Enter, ArrowLeft, F2." */
test("a binding is its modifiers joined by +, then one character or a named key", () => {
  for (const bad of ["xArrowLeft", "aF2", "Ctrl+ab", "Ctrl+1a"]) assert.equal(canonical(bad), null, bad);
  for (const good of ["Ctrlz", "Ctrlzz", "Shiftab", "F2", "Enter", "ArrowLeft", "Ctrl+F12", "Alt+Shift+Delete"])
    assert.equal(canonical(good), good, good);
});

/** keymap.ts `keyLabel`: the named keys as the user reads them: "Space", "←", "Esc". */
test("the arrow keys and Escape are written as the user reads them", () => {
  assert.equal(label("Alt+ArrowUp", "linux"), "Alt+↑");
  assert.equal(label("Alt+ArrowDown", "linux"), "Alt+↓");
  assert.equal(label("Escape", "linux"), "Esc");
  assert.equal(label("Alt+ArrowRight", "mac"), "⌥→");
});

/** keymap.ts `plainest`: "`bindings` less those that are another of them with more modifiers held (Shift+K beside K)". */
test("a legend shows the plainest of a key's bindings, and keeps those that aren't another's with more", () => {
  assert.deepEqual(plainest(["Ctrl+Shift+k", "Ctrl+k"]), ["Ctrl+k"]);
  // Not the same key, or not the same modifiers plus more: both stay.
  assert.deepEqual(plainest(["k", "Shift+j"]), ["k", "Shift+j"]);
  assert.deepEqual(plainest(["Ctrl+k", "Alt+Shift+k"]), ["Ctrl+k", "Alt+Shift+k"]);
  assert.deepEqual(plainest(["Ctrl+k", "Shift+k"]), ["Ctrl+k", "Shift+k"]);
  assert.deepEqual(plainest(["k", "k"]), ["k", "k"]);
  assert.deepEqual(plainest(["Ctrl+", "k"]), ["k"], "a binding that is none isn't shown");
});

/** keymap.ts `conflicts`: "those live at the same time with the binding in `map`": a map that lacks an action has no key for it. */
test("an action a map has no keys for takes no key from anyone", () => {
  const map = new Map([["play.toggle", ["k"]]]);
  assert.deepEqual(
    conflicts(/** @type {any} */ (map), "k", "frame.back10", "linux").map((a) => a.id),
    ["play.toggle"],
  );
});
