// Ctrl+C, Ctrl+X and Ctrl+V (⌘ on a Mac), the app's own copies (src-tauri
// clipboard.rs): Ctrl+C and Ctrl+X from the window's keys (App.svelte
// `onWindowKey`, before either player), Ctrl+V from the paste the web view
// makes of it (`clipboardPaste`, the page's `paste` event). What's copied
// is the selection (I and O, lines picked, Ctrl+A), or else what's picked
// on the timeline and the clip bar, or else the library's rows picked, or,
// in an edit with nothing selected or picked, the piece at the playhead (or
// the stretch of it between cuts), the one outlined, as Delete takes it: a
// click on a piece's bar goes to it. It's copied as it is at that moment; a
// paste makes a copy of that, however the original has changed since, or if
// it's gone. It goes where Ctrl+A would select
// (where.ts): over the clip bar, a clip of each thing copied on it;
// elsewhere on the main side, an edit's timeline, or a VOD's clip bar (a
// VOD's timeline takes no pieces). In either, after what's selected, never
// in its place, the playhead only when nothing is (where.ts
// `insertionPoint`); what's pasted is selected then, so pasting again lines
// copies up in order. A stretch pasted on a bar where it's a clip already
// is that clip, selected, not a second one. The system's clipboard gets
// a line of text for each (clipboardText.ts), and a paste goes ahead only
// if what it brings is still that: something copied since, in any app, is
// what's meant.
//
// Ctrl+X is a cut, to be pasted: the clips it takes off their bar are held
// in the app with their files (clipboard.rs), so a paste brings their
// frames back at once, until the next copy or cut, or quit, deletes them.
// Undo of the cut puts the clips themselves back.
//
// The clipboard is never read by the app itself, only handed over by the
// paste a person makes: macOS asks the user whether to allow an app that
// reads it on its own.
//
// In a text field the keys are the field's, and with text of the page
// selected (a chat message) Ctrl+C is the web view's own copy. On the
// website (the demo) they're the browser's.

import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { tick } from "svelte";
import { api, type Doc, type Put, type Vod } from "./api";
import { chosenClips, chosenEntries, chosenSegments, selectedNow, stretchPut, whereKeys } from "./bulk";
import { copiedSaid, copiedText, pastedSaid } from "./clipboardText";
import { clips } from "./clips.svelte";
import { cuts } from "./cuts.svelte";
import { DEMO, keysForApp } from "./demo";
import { edits } from "./edits.svelte";
import { bindingsOf, is } from "./keys.svelte";
import type { ActionId } from "./keymap";
import { count, library, snippets } from "./selection.svelte";
import { toast } from "./toasts.svelte";
import { undoOf } from "./undo";
import { insertionPoint, type Where } from "./where";
import { inTurn } from "./writes";

/** What's said when Ctrl+C has nothing to copy. */
const NOTHING = "Select a stretch (I and O) or clips to copy";

/** Ctrl+C's, Ctrl+X's and Ctrl+V's bindings for a legend: none on the
 *  website, where the keys are the browser's. */
export const legendBindings = (id: ActionId): readonly string[] =>
  DEMO && (id === "edit.copy" || id === "edit.cut" || id === "edit.paste") ? [] : bindingsOf(id);

/** Whether some of the page's own text is selected (a chat message, an error's words). */
const textSelected = () => {
  const picked = window.getSelection();
  return !!picked && !picked.isCollapsed && picked.toString().trim() !== "";
};

/**
 * Ctrl+C, Ctrl+X or Ctrl+V, outside a text field: true if `e` was one and
 * the app's (its default is then to be prevented, so the web view's own
 * copy does nothing more). `vodOf` finds the library's VODs, for the text
 * copied. `shown`: whether a VOD or an edit is on screen; what's picked in
 * an edit behind a search's results is let go, never copied or cut unseen.
 * A key held down is one press. Ctrl+V is left to the web view, which makes
 * a paste of it (`clipboardPaste`); a held one's repeats are taken, so they
 * paste nothing more.
 */
export function clipboardKey(e: KeyboardEvent, vodOf: (id: number) => Vod | undefined, shown = true): boolean {
  if (DEMO) return false;
  const paste = is(e, "edit.paste");
  const cut = is(e, "edit.cut");
  if (!paste && !cut && !is(e, "edit.copy")) return false;
  if ((e.target as HTMLElement | null)?.closest?.("[role=dialog]")) return false;
  if (paste) return e.repeat;
  // The page's text selected: the web view's copy. A mark selected: nothing of the app's to copy.
  if (textSelected() || cuts.selected !== null) return false;
  if (e.repeat) return true;
  if (!shown) {
    snippets.clear();
    cuts.clearSelection();
  }
  const still = selectedNow();
  const { acts } = cuts;
  void ifStillOpen("copied", async () => {
    if (still()) await copyPicked(cut, vodOf, acts, shown);
    else toast.show("Nothing copied: the selection changed meanwhile");
  });
  return true;
}

/** Does `act` (a copy, a cut or a paste) in turn (writes.ts), so it acts on
 *  what a cut before it left; nothing, and says so, if another VOD or edit
 *  was opened while it waited. */
const ifStillOpen = (word: string, act: () => Promise<void>) => {
  const doc = cuts.doc;
  return inTurn(async () => {
    if (doc && !cuts.isOf(doc)) return void toast.show(`Nothing ${word}: another VOD or edit was opened`);
    await act();
  });
};

/** What an edit plays, to tell whether its timeline has changed. A clip of a
 *  clip bar isn't on the list, only known while it's open in the editor. */
const playedBy = (id: number) =>
  JSON.stringify((edits.list.find((e) => e.id === id) ?? (edits.open?.id === id ? edits.open : undefined))?.ranges);

/** In an edit with nothing selected or picked, the stretch at its playhead,
 *  as Delete takes it: not right after a cut, for what's gone already
 *  (`cuts.justCut`). */
function atPlayhead(): { start: number; end: number } | null {
  if (cuts.selection || snippets.size || library.picking || cuts.justCut) return null;
  return edits.stretchHere?.() ?? null;
}

/** What Ctrl+C takes, as an edit would: `stretch` (the selection, or the one
 *  at the playhead), else what's picked on the timeline and the clip bar (in
 *  the order picked), else the library's rows picked; [] if nothing is. */
function copied(stretch: { start: number; end: number } | null): Put[] {
  if (stretch && cuts.doc) return stretchPut(stretch);
  if (snippets.size && cuts.doc)
    return snippets.items.flatMap((i): Put[] => {
      if (i.kind === "segment") return stretchPut(i);
      return clips.shown.some((c) => c.id === i.id) ? [{ kind: "clip", id: i.id }] : [];
    });
  return library.picking ? chosenEntries() : [];
}

/** Writes `text` to the system's clipboard; given up on after two seconds,
 *  as the keys pressed after it wait for it. One written later is no
 *  copy's: the app isn't told of it (`api.copiedText`), so it pastes nothing. */
async function write(text: string) {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<never>((_, giveUp) => {
    timer = setTimeout(() => giveUp("the clipboard didn't answer"), 2000);
  });
  await Promise.race([writeText(text), late]).finally(() => clearTimeout(timer));
}

/** Copies what's selected or picked (`copied`), writes its text to the
 *  system's clipboard and says so; with `cut`, then takes it out as Delete
 *  would, the clips held for its pastes: clips picked off their bar, and in
 *  an edit its stretches too. `acts` is `cuts.acts` when the key was pressed;
 *  `shown` is `clipboardKey`'s. */
async function copyPicked(cut: boolean, vodOf: (id: number) => Vod | undefined, acts: number, shown: boolean) {
  const selection = cuts.selection ?? (shown ? atPlayhead() : null);
  const items = copied(selection);
  if (!items.length) return void toast.show(NOTHING);
  // What's picked now, to take out once it's copied (the set may change meanwhile).
  // Of the open timeline: a clip open in the editor is an edit there, its bar still its owner's.
  const doc = cuts.doc;
  const inEdit = doc?.kind === "edit" && edits.openId === doc.id;
  const played = inEdit ? playedBy(doc.id) : undefined;
  const picked = { segments: chosenSegments(), clips: chosenClips(), selection, acts };
  // All of a clip open in the editor cut deletes it: undone on its bar.
  const bar = (inEdit && edits.open?.snippet_of) || doc;
  try {
    const said = await api.copyItems(items);
    const text = copiedText(said, vodOf);
    await write(text);
    await api.copiedText(text);
    if (!cut) return void toast.show(copiedSaid(said));
    await cutOut(doc, bar, inEdit, played, picked, copiedSaid(said), items.length);
  } catch (e) {
    toast.error(`Couldn't copy: ${e}`);
  }
}

/** Ctrl+X's taking out, once copied (`said`): the clips picked go off
 *  their bar, held for the cut's pastes (`api.cutClips`); `inEdit` (`doc`
 *  was the edit open when they were copied; `bar`, for a clip open in the
 *  editor, the clip bar it's on), the stretches picked or the
 *  selection too, out of the edit they were copied from, whatever is open
 *  by now. A VOD's stretches stay, as they're splits, and so do the
 *  library's rows (`rows` of them): that's said. What's selected or
 *  picked while the copy was made stays, on the same footage; one of
 *  footage taken out goes. An edit that plays something else by now
 *  (`played`: `playedBy` when copied) has nothing taken out: the
 *  stretches' times are other footage's. Nor has a clip closed meanwhile,
 *  which can't be told to play the same. */
async function cutOut(
  doc: Doc | null,
  bar: Doc | null,
  inEdit: boolean,
  played: string | undefined,
  picked: {
    segments: { start: number; end: number }[];
    clips: number[];
    selection: { start: number; end: number } | null;
    acts: number;
  },
  said: string,
  rows: number,
) {
  if (doc && inEdit) {
    const stretches: [number, number][] = picked.selection
      ? [[picked.selection.start, picked.selection.end]]
      : picked.segments.map((s) => [s.start, s.end]);
    if (!stretches.length && !picked.clips.length) return void toast.show(said);
    const now = playedBy(doc.id);
    if (stretches.length && now !== played)
      return void toast.show(`${said}, but not cut: ${now ? "the edit changed" : "it was closed"} meanwhile`);
    letGoOf(picked.clips);
    if (cuts.isOf(doc)) {
      snippets.keep((i) => i.kind !== "segment" || !stretches.some(([a, b]) => a === i.start && b === i.end));
      if (cuts.selection === picked.selection) cuts.clearSelection();
    }
    const what = count([
      [stretches.length, "stretch", "stretches"],
      [picked.clips.length, "clip", "clips"],
    ]);
    const taking = edits.removeFrom([], stretches, picked.clips, true, doc.id);
    // Until it's done too: a Delete pressed meanwhile takes nothing more
    // either. Not if the playhead was moved, say, while the copy was made.
    cuts.justCut = cuts.acts === picked.acts && cuts.isOf(doc) && !cuts.selection && !snippets.size;
    const taken = await taking;
    if (!taken) return void (cuts.justCut = false);
    if (taken === "taken" && stretches.length && cuts.isOf(doc)) moveSelected(stretches);
    toast.show(`Cut ${what}`, undoOf(taken === "deleted" && bar ? bar : doc));
    return;
  }
  const stretch = !!picked.selection || picked.segments.length > 0;
  if (picked.clips.length && doc) return void (await cutClips(picked.clips, doc, stretch ? STAYS : ""));
  toast.show(said + (stretch ? STAYS : ` (${rows > 1 ? "they stay" : "it stays"} in the library)`));
}

/** Said of a cut that left a VOD's stretch where it was. */
const STAYS = " (a VOD's stretch stays)";

/** Clips `ids`, being cut, are picked no more; any others picked meanwhile are. */
const letGoOf = (ids: number[]) => snippets.keep((i) => i.kind !== "clip" || !ids.includes(i.id));

/** `gone` taken out of the open edit's timeline: the selection made
 *  meanwhile moves with its footage, less what's gone of it: the same
 *  selection still, for a key waiting to act on it (bulk.ts `selectedNow`). Of the
 *  stretches picked between cuts, one before all that's gone stays; the
 *  others go, their times other footage's now. */
function moveSelected(gone: [number, number][]) {
  const first = Math.min(...gone.map(([a]) => a));
  snippets.keep((i) => i.kind !== "segment" || i.end <= first + 1e-6);
  const s = cuts.selection;
  if (!s) return;
  const moved = (t: number) => t - gone.reduce((sum, [a, b]) => sum + Math.max(0, Math.min(t, b) - a), 0);
  const [start, end] = [moved(s.start), moved(s.end)];
  if (end - start < 1e-6) cuts.clearSelection();
  else {
    Object.assign(s, { start, end });
    // It's no piece's any more: the cut may have split it.
    cuts.piece = null;
  }
}

/** Clips `ids` of `doc`'s bar taken off it by a cut, held for its pastes,
 *  with Undo for the bar; `also` said after how many. */
async function cutClips(ids: number[], doc: Doc, also: string) {
  letGoOf(ids);
  clips.hovered = null;
  try {
    await api.cutClips(ids);
    toast.show(`Cut ${count([[ids.length, "clip", "clips"]])}${also}`, undoOf(doc));
  } catch (e) {
    clips.error = String(e);
  }
}

/**
 * The page's `paste` (Ctrl+V let through by `clipboardKey`, or Edit › Paste
 * on a Mac), outside a text field: the text it brings, pasted as the app's
 * copy (`pasteHere`) if it's that copy's. What a text field or a dialog
 * takes is theirs; on the website, the browser's.
 */
export function clipboardPaste(e: ClipboardEvent) {
  if (DEMO || e.defaultPrevented || !keysForApp()) return;
  const target = e.target as HTMLElement | null;
  if (target?.closest?.("input, textarea, select, [contenteditable], [role=dialog]")) return;
  if (document.querySelector('[aria-modal="true"]')) return;
  e.preventDefault();
  // Windows's clipboard may give the lines back ended as \r\n; the copy's are \n.
  const text = e.clipboardData?.getData("text/plain").replace(/\r\n/g, "\n") ?? "";
  // Where the pointer is now, not once it's this paste's turn.
  const into = whereKeys();
  if (text) void ifStillOpen("pasted", () => pasteHere(text, into));
}

/** Ctrl+V of `text`: what was copied last, pasted where Ctrl+A would select
 *  (`into`: `whereKeys`); nothing at all if `text` isn't that copy's (something else
 *  copied since), or nothing was copied. */
async function pasteHere(text: string, into: Where | null) {
  const doc = cuts.doc;
  if (!into || into === "library" || !doc) return;
  // A clip open in the editor has no bar of its own: its timeline. Over the
  // clip bar, the bar's; a VOD's timeline takes no pieces: its bar.
  const snippet = doc.kind === "edit" && edits.open?.id === doc.id && edits.open.snippet_of !== null;
  const onBar = !snippet && (into === "clips" || doc.kind === "vod");
  const target = onBar ? clips.doc : doc;
  if (!target) return;
  // After what's selected (never in its place), else at the playhead, or last on a bar.
  const mark = cuts.all.find((m) => m.id === cuts.selected);
  const point = insertionPoint(
    onBar ? "bar" : "timeline",
    {
      stretch: cuts.isOf(target) ? cuts.selection : null,
      picked: snippets.items,
      mark: mark && cuts.isOf(target) ? mark.start : null,
      playhead: cuts.now,
    },
    clips.shown.map((c) => c.id),
  );
  const at = "at" in point ? point.at : null;
  const after = "after" in point ? point.after : null;
  try {
    const since = clips.news;
    const editsSince = edits.news;
    const pasted = await api.pasteItems(target, onBar, at, after, text);
    if (!pasted) return;
    if (pasted.view) edits.took(pasted.view, editsSince);
    if (onBar) {
      // What's pasted is selected: the clips made, and those it already was.
      const all = [...pasted.clips, ...pasted.found];
      clips.answered(all, since);
      // Made beside a clip, not last: the bar's order as it is now.
      if (after !== null && pasted.clips.length) clips.reload(target);
      // Another VOD or edit opened meanwhile: what's picked there stays.
      if (cuts.isOf(target)) {
        snippets.set(all.map((c) => ({ kind: "clip", id: c.id })));
        await tick();
        document
          .querySelector(`.clip-bar .chip[data-clip="${all[0]?.id}"]`)
          ?.scrollIntoView({ block: "nearest", inline: "nearest" });
      }
    } else if (pasted.span && cuts.isOf(target)) {
      // Selected, the playhead at its start: the next paste goes after it.
      const [start, end] = pasted.span;
      cuts.selection = { start, end };
      edits.wanted = { time: start, play: false };
    }
    const said = pastedSaid({ ...pasted, clips: pasted.clips.length });
    // Nothing put there: nothing to undo.
    if (onBar && !pasted.clips.length) toast.show(said);
    else toast.show(said, undoOf(target));
  } catch (e) {
    toast.error(String(e));
  }
}
