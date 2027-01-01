// Text focus and the timeline's keys take turns (App.svelte asks here): a
// press on the player, the timeline, the transcript, the clip bar or the
// library's list lets go of a text field being written in (the search box,
// a title) or of the volume's slider, and so does Escape in a text field, so
// the next Ctrl+C, Ctrl+V, Delete or letter key is the selection's, not the
// field's. The browser does this by itself only where a press has its
// default: the timeline and the clip bar take theirs (a drag), so the field
// kept the focus and the keys. A key typed in a field never reaches the
// timeline (App.svelte `typing`). A button reached by key keeps its Enter.
// A middle click pastes in a text field only.
// Pure: node --test apps/desktop/src/lib/textFocus.test.mjs.

/** What a press or a key needs of an element: `closest`, as the DOM's. */
type Place = { closest(selector: string): unknown };
/** The element with the focus: one that can let go of it. */
type Focused = Place & { blur(): void; type?: string };

/** Where a press lets go of a text field, marked so in the page: the main
 *  side (the player, the timeline, the transcript, the clip bar; App.svelte)
 *  and the library's list (Library.svelte). */
export const AREAS = "[data-press-blurs-text]";
/** What keeps it: the toolbar (the search box, its filters), the search's
 *  own chips, another field, a dialog or a menu. */
const KEEPS = ".toolbar, .grouping, input, textarea, select, [contenteditable], [role=dialog], [role=menu]";
/** Inputs with no text to write. */
const TEXTLESS = new Set(["button", "checkbox", "color", "file", "radio", "range", "reset", "submit"]);

/** Whether `el` is a field text is written in. */
export function isTextField(el: Focused | null): el is Focused {
  return !!el?.closest("input, textarea, [contenteditable]") && !TEXTLESS.has(el.type ?? "");
}

/** A press on `target` (a pointerdown, seen first): `focused` (the page's
 *  active element) lets go of the focus if it's a text field, or a slider
 *  (its keys are its own too: playerKeys.ts `forPlayer`), and the press is on
 *  the player, the timeline, the transcript, the clip bar or the library's
 *  list. True if it did. */
export function pressLetsGoOfText(target: Place | null, focused: Focused | null): boolean {
  if (!focused || !(focused.type === "range" || isTextField(focused))) return false;
  if (!target?.closest(AREAS) || target.closest(KEEPS)) return false;
  focused.blur();
  return true;
}

/** Escape in a text field (`target`, the key's): the field lets go of the
 *  focus and keeps its words, as the key's default would empty a search box
 *  without an input event to say so. True if it did. */
export function escapeLetsGoOfText(
  e: Pick<KeyboardEvent, "key" | "defaultPrevented" | "preventDefault"> & { target: unknown },
): boolean {
  const field = e.target as Focused | null;
  if (e.key !== "Escape" || e.defaultPrevented || !isTextField(field)) return false;
  e.preventDefault();
  field.blur();
  return true;
}

/** What Enter presses: a button, a link, a tab. */
const PRESSED = "button, a[href], summary, [role=button], [role=tab]";
/** What has the focus, if it came there by key. */
let reached: unknown = null;
/** The button clicked last, until another has the focus. */
let clicked: unknown = null;

/** The focus came to `el` (App.svelte's focusin). Asked then, as the first key
 *  pressed on a button that was clicked makes it `:focus-visible` too. So does
 *  the focus given back to it, as a title's box closes (panelFocus.ts). */
export function focusCame(el: Pick<Element, "matches"> | null) {
  reached = null;
  if (!el?.matches?.(PRESSED)) return;
  if (!el.matches(":focus-visible")) clicked = el;
  else if (el !== clicked) [reached, clicked] = [el, null];
}

/** Whether `e` is Enter on a button, link or tab reached by key (Tab): its
 *  press, no key of the timeline's. On one that was clicked, and has the focus
 *  since, it's the timeline's. */
export const pressesFocused = (e: { key: string; target?: unknown }) =>
  e.key === "Enter" && !!e.target && e.target === reached;

/** The middle button let go on `e.target`, `focused` the page's active
 *  element. On Linux the web view makes a paste of it wherever it is, unless
 *  the pointerdown, the pointerup or the mouseup is prevented (the mousedown or
 *  the click prevented isn't enough): of the text selected last, in a text
 *  field, but elsewhere the page is handed what Ctrl+C copied, as if by Ctrl+V
 *  (copyPaste.ts `clipboardPaste`). So only one in the field being written in
 *  goes on; the click (a link's) comes all the same. For both the pointerup and
 *  the mouseup: over a disabled button no mouseup comes, and with another
 *  button held no pointerup. WebKitGTK 2.53.1 to 2.54.1 also crash at one with
 *  no text selected in any app. */
export function middlePastesInFieldOnly(
  e: Pick<MouseEvent, "button" | "preventDefault"> & { target: unknown },
  focused: Focused | null,
) {
  if (e.button === 1 && !(e.target === focused && isTextField(focused))) e.preventDefault();
}
