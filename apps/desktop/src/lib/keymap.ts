// The app's keyboard controls, in one table: each action (what a key does),
// where it can fire, and the keys it has by default on each OS. Bindings are
// written as text, "Ctrl+Shift+ArrowLeft", "Meta+[", "Shift+<", " " for
// Space: the modifiers in the order Ctrl, Alt, Shift, Meta, then the key as
// `e.key` names it, a letter or sign lower-cased (`keyName`, so Shift or Caps
// Lock don't change it). A press matches a binding when its key and all four
// modifiers are the same, so "b" and "Ctrl+b" are different bindings. The key is `e.key`, not `e.code`: what the user pressed
// is what the binding shows, on any layout; the price is that a binding
// moves with the layout (Shift+, is "<" on a US keyboard, ";" on a German
// one). The live map, with the user's own bindings over these defaults, is
// keys.svelte.ts. Pure: node --test apps/desktop/src/lib/keymap.test.mjs.
//
// Two presses are named by the key's Latin letter instead, as `e.key` isn't
// it (`keyOf`): a letter of an alphabet without them (Russian's Ctrl+Z is
// "я", Greek's "ζ"), and one held with Option on a Mac, which types a sign of
// its own (⌥B is "∫"). A layout that has the Latin letters is only ever read
// by them, wherever they are: AZERTY's A and Dvorak's are A. Signs stay as
// typed, a letter's place with a sign on it too (Q on a Greek or Hebrew
// layout), since Dvorak has signs there of its own.
//
// Not in the table, the same everywhere: Escape (cancels, deselects, leaves
// full screen, closes), Enter and the other keys in a text field, Tab,
// the plain arrows on a row of a list, Enter on a clip's name (opens it
// picked, else renames it), and the mouse (Alt+drag a clip out, the
// mouse's back and forward buttons).
// They're how a user gets out of any state, or the system's own.
//
// The defaults are the keys the app has always meant, one binding for each,
// so the Controls page shows them as they are. The handlers before the table
// tested more loosely and let some presses through by accident: B or Z with
// Super held as well, Shift+Space, Shift+F, Shift+J, Shift+N on a VOD, Shift
// with Enter or Delete, Ctrl+Super+Z and the like. Those now do nothing;
// keymap.test.mjs walks every old press and lists each such one. So does
// "<" or ">" pressed without Shift (a key of its own on European keyboards),
// which used to move a selected mark a frame. Nor does Alt+Shift+↑ (or Alt+↑
// with any other modifier) move a library row any more, nor F2 with a
// modifier rename a clip, nor Shift+A in the clip bar add to an edit.
// (WebKitGTK doesn't say Super is held, so on Linux a press with it, where the
// desktop lets it through, is still the bare key.)
//
// Shift with , and . is written as US keyboards give it, "Shift+<" and
// "Shift+>", which is what a press there records. Other layouts give
// other keys (German Shift+, is ";"; Russian "," itself needs Shift), so
// someone there rebinds them.

export type Os = "linux" | "mac" | "windows";

/**
 * Where an action can fire, in the order the handlers ask: `app` anywhere,
 * `player` in either player (a VOD's or an edit's), `edit` in an edit's
 * only, `mark` while a mark or an end of the selection is selected (the
 * seek keys then move it rather than the playhead). `library` is a row of
 * the library's list with the focus, which it keeps once clicked: the row is
 * asked before any of them.
 */
export type Scope = "app" | "player" | "edit" | "mark" | "library";

/** The scopes as the user knows them, in the order Settings › Controls
 *  groups the keys by. */
export const SCOPES: readonly { scope: Scope; heading: string }[] = [
  { scope: "app", heading: "Everywhere" },
  { scope: "player", heading: "Playing" },
  { scope: "edit", heading: "In an edit" },
  { scope: "mark", heading: "With a cut or mark selected" },
  { scope: "library", heading: "In the library" },
];

/**
 * The players' legend's columns (Shortcuts.svelte), in order: not the
 * scopes, whose sizes are far apart (most keys are a player's), but a few
 * kinds of thing done, each a short column under the controls.
 */
export type LegendGroup = "playing" | "cutting" | "marks" | "more";
export const LEGEND_GROUPS: readonly { group: LegendGroup; heading: string }[] = [
  { group: "playing", heading: "Playing" },
  { group: "cutting", heading: "Cutting" },
  { group: "marks", heading: "Marks" },
  { group: "more", heading: "More" },
];

export type Action = {
  id: string;
  label: string;
  scope: Scope;
  /** The column of the players' legend it's in (playerKeys.ts), if any. */
  legend?: LegendGroup;
  /** Bindings, the first the one shown; Windows has Linux's unless it says. */
  defaults: { linux: string[]; mac: string[]; windows?: string[] };
};

const MODS = ["Ctrl", "Alt", "Shift", "Meta"] as const;
type Mod = (typeof MODS)[number];

/** A binding taken apart. */
export type Chord = { mods: Set<Mod>; key: string };

/** What a key press says about itself: a KeyboardEvent, or in tests one made up. */
export type KeyLike = Pick<KeyboardEvent, "key" | "ctrlKey" | "altKey" | "shiftKey" | "metaKey"> &
  Partial<Pick<KeyboardEvent, "code" | "keyCode" | "getModifierState">>;

/** `e.key`s that are a modifier on its own: never a binding's key. */
const LONE = new Set(["Control", "Shift", "Alt", "AltGraph", "Meta", "OS"]);

/** `e.key`s that name no key: a layout's dead key, and one an input method has. */
const NO_KEY = new Set(["Dead", "Unidentified", "Process"]);

/** A key as bindings write it: a letter or sign lower-cased, where that's
 *  still one character (Turkish "İ" becomes two). */
const keyName = (key: string) => (key.length === 1 && key.toLowerCase().length === 1 ? key.toLowerCase() : key);

/** Whether `key` is a letter of another alphabet than the Latin ("я", "ω",
 *  Thai's vowel signs, Arabic's "لا" from one key). Not "µ", a sign, which
 *  Latin layouts have. */
const otherLetter = (key: string) =>
  /^[\p{L}\p{M}]/u.test(key) && !/^[\p{Script=Latin}\p{Script=Common}\p{Script=Inherited}]/u.test(key);

/** The Latin letter of the key pressed, whatever it types, or null if it has
 *  none: by `keyCode`, which is the letter where the layout has it and the
 *  one the place has where it doesn't, or, as WebKitGTK gives none (0) for
 *  another alphabet's letters, by the place itself. */
function latinLetter(e: KeyLike): string | null {
  if (e.keyCode) return e.keyCode >= 65 && e.keyCode <= 90 ? String.fromCharCode(e.keyCode).toLowerCase() : null;
  return /^Key([A-Z])$/.exec(e.code ?? "")?.[1].toLowerCase() ?? null;
}

/** The key of press `e` as bindings write it: what it types, or its Latin
 *  letter where that's no name for it (the module doc). Option on a Mac
 *  changes what's typed, but not with Control held. AltGr picks its own
 *  letter on purpose, so it stays that. */
export function keyOf(e: KeyLike, os: Os): string {
  const byOption = os === "mac" && e.altKey && !e.ctrlKey;
  const letter = byOption || (otherLetter(e.key) && !e.getModifierState?.("AltGraph")) ? latinLetter(e) : null;
  return letter ?? keyName(e.key);
}

/** `binding` taken apart, or null if it isn't one. */
export function parse(binding: string): Chord | null {
  const mods = new Set<Mod>();
  let rest = binding;
  for (;;) {
    const mod = MODS.find((m) => rest.startsWith(m + "+") && rest.length > m.length + 1);
    if (!mod) break;
    if (mods.has(mod)) return null;
    mods.add(mod);
    rest = rest.slice(mod.length + 1);
  }
  // One character (a letter, a sign, " "), or a named key: Enter, ArrowLeft, F2.
  if (LONE.has(rest) || MODS.some((m) => m === rest) || !(rest.length === 1 || /^[A-Z][A-Za-z0-9]+$/.test(rest)))
    return null;
  return { mods, key: keyName(rest) };
}

/** `chord` written as a binding, its modifiers in their order. */
export function format(chord: Chord): string {
  return [...MODS.filter((m) => chord.mods.has(m)), chord.key].join("+");
}

/** `binding` written the one way it's matched, or null if it isn't one. */
export function canonical(binding: string): string | null {
  const chord = parse(binding);
  return chord && format(chord);
}

/** `key` with the modifiers `e` has, as a binding; null for a modifier
 *  pressed on its own, and a press that names no key. */
function withMods(e: KeyLike, key: string): string | null {
  if (LONE.has(key) || NO_KEY.has(key) || key === "") return null;
  const flags = [e.ctrlKey, e.altKey, e.shiftKey, e.metaKey];
  return format({ mods: new Set(MODS.filter((_, i) => flags[i])), key });
}

/** The binding a key press is on `os` (its key by `keyOf`), or null if it's none. */
export const bindingOf = (e: KeyLike, os: Os): string | null => withMods(e, keyOf(e, os));

/**
 * The binding press `e` is with `map` in force: one an action was given as
 * its key is typed (up to 0.7.3 Controls kept "Ctrl+я" and "Alt+∫" so) is
 * still that, and any other is `bindingOf`'s. One or the other, so a press
 * never fires the two.
 */
export function pressIn(map: Map<ActionId, readonly string[]>, e: KeyLike, os: Os): string | null {
  const typed = withMods(e, keyName(e.key));
  const named = bindingOf(e, os);
  return typed !== named && typed !== null && [...map.values()].some((list) => list.includes(typed)) ? typed : named;
}

/**
 * Whether `e` types into a text field: a character (or the accent of one to
 * come, a dead key), with neither Ctrl nor ⌘ held. An action of the app's
 * that's given such a key (Search on "/") leaves it to the field the user is
 * typing in, as the field's own keys are.
 */
export const typesText = (e: KeyLike, os: Os) =>
  (e.key.length === 1 || e.key === "Dead" || otherLetter(e.key)) &&
  !e.ctrlKey &&
  !e.metaKey &&
  // (Option types on a Mac; Alt doesn't elsewhere, and AltGr isn't it.)
  (os === "mac" || !e.altKey);

/** Whether `e` is Tab, with Shift or not. Linux has a key of its own for
 *  Shift+Tab (ISO_Left_Tab), whose `key` WebKitGTK leaves "Unidentified". */
export const isTab = (e: { key: string; code?: string }) => e.key === "Tab" || e.code === "Tab";

/** The same keys on every OS. */
const all = (...bindings: string[]) => ({ linux: bindings, mac: bindings });

export const ACTIONS = [
  // Anywhere.
  { id: "undo", label: "Undo", scope: "app", legend: "more", defaults: { linux: ["Ctrl+z"], mac: ["Meta+z"] } },
  {
    id: "redo",
    label: "Redo",
    scope: "app",
    legend: "more",
    defaults: { linux: ["Ctrl+Shift+z", "Ctrl+y"], mac: ["Shift+Meta+z"] },
  },
  { id: "nav.back", label: "Back", scope: "app", defaults: { linux: ["Alt+ArrowLeft"], mac: ["Meta+["] } },
  { id: "nav.forward", label: "Forward", scope: "app", defaults: { linux: ["Alt+ArrowRight"], mac: ["Meta+]"] } },
  { id: "search.focus", label: "Search", scope: "app", defaults: { linux: ["Ctrl+f"], mac: ["Meta+f"] } },
  // By where the pointer is: over the clip bar, its clips; over the library's
  // pane, its list; elsewhere, the whole timeline of what's open.
  {
    id: "select.all",
    label: "Select the whole timeline, all the clips or all the library (where the pointer is)",
    scope: "app",
    defaults: { linux: ["Ctrl+a"], mac: ["Meta+a"] },
  },
  // As an editor's sidebars: Ctrl+B is Cut here's (as video editors have it),
  // so the left one has Shift rather than none.
  {
    id: "view.library",
    label: "Show or hide the library",
    scope: "app",
    defaults: { linux: ["Ctrl+Shift+b"], mac: ["Shift+Meta+b"] },
  },
  {
    id: "view.pane",
    label: "Show or hide the chapters and highlights column",
    scope: "app",
    defaults: { linux: ["Ctrl+Alt+b"], mac: ["Alt+Meta+b"] },
  },
  {
    id: "app.quit",
    label: "Quit VODscribe",
    scope: "app",
    defaults: { linux: ["Ctrl+q"], mac: ["Meta+q"] },
  },
  {
    id: "library.remove",
    label: "Remove the selected VODs and edits",
    scope: "app",
    defaults: all("Delete", "Backspace"),
  },
  // Either player.
  { id: "play.toggle", label: "Play or pause", scope: "player", legend: "playing", defaults: all(" ", "k") },
  { id: "seek.back5", label: "Back 5 s", scope: "player", legend: "playing", defaults: all("ArrowLeft") },
  { id: "seek.forward5", label: "Forward 5 s", scope: "player", legend: "playing", defaults: all("ArrowRight") },
  { id: "seek.back1", label: "Back 1 s", scope: "player", legend: "playing", defaults: all("Shift+ArrowLeft") },
  { id: "seek.forward1", label: "Forward 1 s", scope: "player", legend: "playing", defaults: all("Shift+ArrowRight") },
  { id: "seek.back10", label: "Back 10 s", scope: "player", legend: "playing", defaults: all("j") },
  { id: "seek.forward10", label: "Forward 10 s", scope: "player", legend: "playing", defaults: all("l") },
  { id: "frame.back", label: "A frame back", scope: "player", legend: "playing", defaults: all(",") },
  { id: "frame.forward", label: "A frame on", scope: "player", legend: "playing", defaults: all(".") },
  // B cuts with Ctrl (⌘) held too, on purpose: as in video editors.
  {
    id: "cut.here",
    label: "Cut here",
    scope: "player",
    legend: "cutting",
    defaults: { linux: ["b", "Ctrl+b"], mac: ["b", "Meta+b"] },
  },
  { id: "selection.in", label: "Start the selection here", scope: "player", legend: "cutting", defaults: all("i") },
  { id: "selection.out", label: "End the selection here", scope: "player", legend: "cutting", defaults: all("o") },
  {
    id: "clip.make",
    label: "Clip the stretch, or each one selected",
    scope: "player",
    legend: "cutting",
    defaults: all("c"),
  },
  // On the clip bar's pill clicked last: its name has the focus. Enter opens
  // it instead, as a double-click does.
  { id: "clip.rename", label: "Rename the clip you clicked", scope: "player", defaults: all("F2") },
  { id: "clips.remove", label: "Remove the selected clips", scope: "player", defaults: all("Delete", "Backspace") },
  // Ctrl+C and Ctrl+V as everywhere (C alone clips): a copy of the selection
  // or what's picked, pasted where the pointer is (copyPaste.ts).
  {
    id: "edit.copy",
    label: "Copy the selection, or what's picked",
    scope: "player",
    legend: "cutting",
    defaults: { linux: ["Ctrl+c"], mac: ["Meta+c"] },
  },
  {
    id: "edit.cut",
    label: "Cut: copy what's picked and remove it",
    scope: "player",
    defaults: { linux: ["Ctrl+x"], mac: ["Meta+x"] },
  },
  {
    id: "edit.paste",
    label: "Paste: on the clip bar, or in an edit after the selection",
    scope: "player",
    legend: "cutting",
    defaults: { linux: ["Ctrl+v"], mac: ["Meta+v"] },
  },
  // With things picked in the clip bar or on the timeline, or on a highlight's
  // row in the pane beside it (AddToEdit.svelte).
  {
    id: "edit.addTo",
    label: "Add what's picked, or the highlight, to an edit",
    scope: "player",
    defaults: all("a"),
  },
  {
    id: "transcribe.here",
    label: "Transcribe the selection, or the whole VOD",
    scope: "player",
    legend: "cutting",
    defaults: all("t"),
  },
  { id: "mark.highlight", label: "Highlight here", scope: "player", legend: "marks", defaults: all("m") },
  { id: "mark.chapter", label: "New chapter here", scope: "player", legend: "marks", defaults: all("n") },
  { id: "captions.toggle", label: "Captions", scope: "player", legend: "more", defaults: all("Shift+c") },
  { id: "mute.toggle", label: "Mute", scope: "player", legend: "more", defaults: all("Shift+m") },
  {
    id: "fullscreen.toggle",
    label: "Full screen",
    scope: "player",
    legend: "more",
    // F, and F11 as on Linux and Windows. Not on a Mac: there F11 shows the
    // desktop, and Ctrl+Cmd+F is the window menu's own full screen.
    defaults: { linux: ["f", "F11"], mac: ["f"] },
  },
  // An edit's player only.
  { id: "edit.render", label: "Export: render the edit", scope: "edit", legend: "cutting", defaults: all("e") },
  {
    id: "edit.pieceEarlier",
    label: "Move the piece here earlier",
    scope: "edit",
    legend: "cutting",
    defaults: { linux: ["Ctrl+ArrowLeft"], mac: ["Meta+ArrowLeft"] },
  },
  {
    id: "edit.pieceLater",
    label: "Move the piece here later",
    scope: "edit",
    legend: "cutting",
    defaults: { linux: ["Ctrl+ArrowRight"], mac: ["Meta+ArrowRight"] },
  },
  {
    id: "edit.remove",
    label: "Remove the selected lines, pieces and clips, the stretch here or the piece",
    scope: "edit",
    legend: "cutting",
    defaults: all("Delete", "Backspace"),
  },
  // A selected mark (or end of the selection).
  {
    id: "mark.rename",
    label: "Rename the selected chapter or highlight",
    scope: "mark",
    legend: "marks",
    defaults: all("Enter"),
  },
  {
    id: "mark.remove",
    label: "Remove the selected mark",
    scope: "mark",
    legend: "marks",
    defaults: all("Delete", "Backspace"),
  },
  { id: "frame.back10", label: "Ten frames back", scope: "mark", legend: "marks", defaults: all("Shift+<") },
  { id: "frame.forward10", label: "Ten frames on", scope: "mark", legend: "marks", defaults: all("Shift+>") },
  // A row of the library with the focus (reorder.svelte.ts).
  { id: "library.rowUp", label: "Move the VOD or edit up", scope: "library", defaults: all("Alt+ArrowUp") },
  { id: "library.rowDown", label: "Move the VOD or edit down", scope: "library", defaults: all("Alt+ArrowDown") },
] as const satisfies readonly Action[];

export type ActionId = (typeof ACTIONS)[number]["id"];

/** Whether a key press fires an action (keys.svelte.ts `is`, or in tests a map of their own). */
export type Is = (e: KeyLike, id: ActionId) => boolean;

/** `action`'s default bindings on `os`. */
export const defaultsOf = (action: Action, os: Os): readonly string[] =>
  (os === "windows" ? action.defaults.windows : undefined) ??
  (os === "mac" ? action.defaults.mac : action.defaults.linux);

/**
 * Every action's bindings on `os`: its defaults, or the user's own list where
 * `overrides` has one (an empty list: no key). Bindings that aren't are
 * dropped; ids the table doesn't have are left alone.
 */
export function buildMap(os: Os, overrides: Record<string, readonly string[]>): Map<ActionId, string[]> {
  const map = new Map<ActionId, string[]>();
  for (const action of ACTIONS) {
    const list = Object.hasOwn(overrides, action.id) ? overrides[action.id] : defaultsOf(action, os);
    const bindings = list.map(canonical).filter((b): b is string => b !== null);
    map.set(action.id, [...new Set(bindings)]);
  }
  return map;
}

/** Whether press `e` fires action `id` with `map` in force. */
export function matches(e: KeyLike, id: ActionId, map: Map<ActionId, readonly string[]>, os: Os): boolean {
  const pressed = pressIn(map, e, os);
  return pressed !== null && !!map.get(id)?.includes(pressed);
}

const MAC_MODS: Record<Mod, string> = { Ctrl: "⌃", Alt: "⌥", Shift: "⇧", Meta: "⌘" };
const metaName = (os: Os) => (os === "windows" ? "Win" : "Super");
const KEY_NAMES: Record<string, string> = {
  " ": "Space",
  ArrowLeft: "←",
  ArrowRight: "→",
  ArrowUp: "↑",
  ArrowDown: "↓",
  Escape: "Esc",
};

/** A key as the user reads it: "Space", "←", "Z". */
const keyLabel = (key: string) => KEY_NAMES[key] ?? (key.length === 1 ? key.toUpperCase() : key);

/** A chord's modifiers as key caps, in their order: "⇧", "⌘" on a Mac, else "Ctrl", "Shift". */
const modLabels = (chord: Chord, os: Os) =>
  MODS.filter((m) => chord.mods.has(m)).map((m) => (os === "mac" ? MAC_MODS[m] : m === "Meta" ? metaName(os) : m));

/** `binding` as the user reads it: "⇧⌘Z" on a Mac, "Ctrl+Shift+Z" elsewhere. */
export function label(binding: string, os: Os): string {
  const chord = parse(binding);
  if (!chord) return binding;
  const parts = [...modLabels(chord, os), keyLabel(chord.key)];
  return parts.join(os === "mac" ? "" : "+");
}

/** `bindings` as `aria-keyshortcuts` lists them ("Control+a F2"), or
 *  undefined if there are none. */
export const ariaKeys = (bindings: readonly string[]) =>
  bindings
    .map(parse)
    .filter((c): c is Chord => c !== null)
    .map((c) =>
      [
        ...MODS.filter((m) => c.mods.has(m)).map((m) => (m === "Ctrl" ? "Control" : m)),
        c.key === " " ? "Space" : c.key,
      ].join("+"),
    )
    .join(" ") || undefined;

/**
 * `bindings` as a legend's key caps (Shortcuts.svelte): each modifier and key
 * a cap, "+" between them except on a Mac, which writes ⇧⌘Z. Bindings that
 * share their modifiers are written once with the keys side by side,
 * "Shift + ← →"; others are joined with "or".
 */
export function caps(bindings: readonly string[], os: Os): string[] {
  const chords = bindings.map(parse).filter((c): c is Chord => c !== null);
  const out: string[] = [];
  for (let i = 0; i < chords.length;) {
    const mods = modLabels(chords[i], os);
    let j = i + 1;
    while (j < chords.length && modLabels(chords[j], os).join() === mods.join()) j++;
    if (out.length) out.push("or");
    for (const m of mods) out.push(m, ...(os === "mac" ? [] : ["+"]));
    for (const c of chords.slice(i, j)) out.push(keyLabel(c.key));
    i = j;
  }
  return out;
}

/** `bindings` less those that are another of them with more modifiers held
 *  (Shift+K beside K): the ones worth showing in a legend. */
export function plainest(bindings: readonly string[]): string[] {
  const chords = bindings.map((b) => [b, parse(b)] as const).filter((x): x is [string, Chord] => x[1] !== null);
  return chords
    .filter(
      ([, c]) =>
        !chords.some(
          ([, d]) => d !== c && d.key === c.key && d.mods.size < c.mods.size && [...d.mods].every((m) => c.mods.has(m)),
        ),
    )
    .map(([b]) => b);
}

/** Whether actions in scopes `a` and `b` can both be live for one key press. */
function together(a: Scope, b: Scope): boolean {
  // A library row keeps the focus while the player beside it has its keys.
  const anywhere = (s: Scope) => s === "app" || s === "library";
  if (a === b || anywhere(a) || anywhere(b)) return true;
  const pair = [a, b].sort().join(" ");
  return pair === "edit player" || pair === "mark player" || pair === "edit mark";
}

/**
 * Whether actions `a` and `b` can never both answer a key, though their scopes
 * are live together. Renaming a clip needs the focus on its name, which takes
 * the press from the selected mark's rename, and a library row's moves need
 * the focus on the row: one key can do each in its place.
 */
function apart(a: Action, b: Action): boolean {
  const beside = (x: Action) => x.id === "mark.rename" || x.scope === "library";
  return (a.id === "clip.rename" && beside(b)) || (b.id === "clip.rename" && beside(a));
}

/**
 * The actions other than `id` that `binding` would be taken from: those live
 * at the same time with the binding in `map`. Keys two actions have by
 * default are shared on purpose (Delete removes the selected mark, or else
 * the piece; the handlers' order decides), so they don't count. All of them,
 * not just the first: Delete is four actions' by default, and a key given to
 * another action must leave each of them (Settings › Controls' Replace).
 * Empty if none.
 */
export function conflicts(map: Map<ActionId, readonly string[]>, binding: string, id: ActionId, os: Os): Action[] {
  const b = canonical(binding);
  const mine = ACTIONS.find((a) => a.id === id);
  if (b === null || !mine) return [];
  const byDefault = (a: Action) => defaultsOf(a, os).some((d) => canonical(d) === b);
  return ACTIONS.filter(
    (other) =>
      other.id !== id &&
      together(mine.scope, other.scope) &&
      !apart(mine, other) &&
      !!map.get(other.id)?.includes(b) &&
      !(byDefault(mine) && byDefault(other)),
  );
}
