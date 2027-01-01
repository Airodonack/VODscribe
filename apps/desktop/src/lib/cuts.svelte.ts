// The open VOD's marks, or the open edit's (its cuts, chapters and
// highlights, on its timeline: crates/core edits.rs `place_marks`). Cuts
// between frames split it into stretches, each of which can become a clip
// (in an edit, a delete between them makes them a real split): Split (B)
// puts one where the playhead is (or takes away the one there). Chapters (N)
// name the part from their start to the next one's, and highlights (M) note
// a moment. A selected mark moves by frames with , and . or by seconds with
// the arrows, J and L (`markKey` below), or by dragging it on the
// timeline (Scrubber.svelte). Saved per VOD or clip (crates/core db.rs
// `marks`); changes show at once and are saved after. It also carries what
// the open VOD's or edit's timeline and transcript share: where its player
// is, and a moment pointed at in either.

import { api, docKey, type Doc, type Mark, type MarkKind } from "./api";
import { DEFAULT_FPS, frameStart, inFrame, nudge } from "./media";
import { is } from "./keys.svelte";
import { inOut, isEscape, markFramesOf } from "./playerKeys";
import { pressesFocused } from "./textFocus";
import { clearsMark, clearsStretch, snippets, stretchMade } from "./selection.svelte";
import { changed, movedTo, shownMarks, sourceOf, type MarkSources } from "./markSources";
import { layers } from "./layers.svelte";
import { toast } from "./toasts.svelte";

class Cuts {
  /** Whose marks these are: a VOD's or an edit's. */
  doc = $state.raw<Doc | null>(null);
  /** The VOD whose marks these are, if they're a VOD's. */
  vodId = $derived(this.doc?.kind === "vod" ? this.doc.id : null);
  /** Every mark, in time order. */
  all = $state.raw<Mark[]>([]);
  /** The chapters and highlights of an edit's VODs removed from it, that
   *  `putBack` puts back; none for a VOD. */
  removed = $state.raw<Mark[]>([]);
  /** Those of them the Marks toggles show, as `shown` is of `all`. */
  removedShown = $derived(shownMarks(this.removed, layers.marks));
  /** Whether `doc`'s marks have been read since it was opened (`all` is
   *  empty until then, not because it has none). */
  read = $state(false);
  /** The marks shown: all the cuts, and the chapters and highlights of those
   *  the Timeline panel's Marks toggles show (layers.svelte.ts). */
  shown = $derived(shownMarks(this.all, layers.marks));
  /** The cuts. */
  list = $derived(this.all.filter((m) => m.kind === "cut"));
  chapters = $derived(this.shown.filter((m) => m.kind === "chapter"));
  highlights = $derived(this.shown.filter((m) => m.kind === "highlight"));
  /** The mark or cut selected: one thing of its own kind, so selecting it
   *  lets go of a set picked (selection.svelte.ts), as a stretch made does,
   *  and Delete is then the mark's. */
  #selected = $state<number | null>(null);
  get selected() {
    return this.#selected;
  }
  set selected(id: number | null) {
    this.#selected = id;
    if (id === null) return;
    this.acted();
    stretchMade();
  }
  /** A chapter or highlight whose title or note is being written, what's
   *  written so far in `draft`. Whatever ends that keeps it: a click away,
   *  another mark's opened, the VOD left for another. Only Escape doesn't
   *  (`dropText`). */
  #editing = $state<number | null>(null);
  get editing() {
    return this.#editing;
  }
  set editing(id: number | null) {
    const was = this.#editing;
    if (id === was) return;
    const written = this.draft;
    this.#editing = id;
    this.fresh = null;
    this.draft = this.#textOf(id);
    if (was !== null) this.setText(was, written);
  }
  draft = $state("");
  /** The mark just added whose title or note is being written: Escape takes it away. */
  fresh: number | null = null;
  /** A stretch picked (in the transcript, or with I and O) but not cut yet,
   *  of the VOD or edit open (`doc`), the one selection both players,
   *  the transcript and the timeline share: Split cuts both its ends, and in
   *  an edit Delete takes it out. Its edges drag on the timeline and move a
   *  frame at a time once selected (`selectedEdge`). Made, it lets go of a
   *  set picked (selection.svelte.ts) and of the mark selected. */
  #selection = $state<{ start: number; end: number } | null>(null);
  get selection() {
    return this.#selection;
  }
  set selection(picked: { start: number; end: number } | null) {
    this.#selection = picked;
    this.piece = null;
    if (picked) {
      this.acted();
      stretchMade();
      // Delete is then the selection's, not a mark's left selected.
      this.selected = null;
    }
  }
  /** Ctrl+X has just taken something out of the edit open, and nothing's been
   *  done since: Delete then does nothing, where with nothing selected it takes
   *  the piece at the playhead (EditView.svelte), so one pressed for what's
   *  gone already takes no more. Something selected or picked ends it, as do
   *  the playhead moved, Play or Pause, an undo, and any other change to an
   *  edit or its marks. Not the playhead going on by itself: a cut made while
   *  the edit plays, or one that leaves it shorter than the playhead was. */
  justCut = false;
  /** How many times something that ends `justCut` was done (`acted`), for
   *  Ctrl+X to tell whether anything was since it was pressed: it's a while
   *  before it has copied and takes anything out (copyPaste.ts). */
  acts = 0;
  /** Something that ends `justCut` was done. */
  acted() {
    this.acts++;
    this.justCut = false;
  }
  /** The selection's edge selected, to drag or move a frame at a time. */
  selectedEdge = $state<"start" | "end" | null>(null);
  /** The edit's piece the selection is, its edge just handled (`edgeHandled`):
   *  that edge selected moves the piece's, not only the selection's
   *  (EditView.svelte). Any other selection lets it go. */
  piece = $state<number | null>(null);
  /** The open VOD's or edit's frame rate, as its player says, for marks placed elsewhere. */
  fps = DEFAULT_FPS;
  /** How long its timeline is (the VOD's length, the edit's pieces end to
   *  end), as its player says: what Ctrl+A selects (bulk.ts). */
  length = $state(0);
  /** Where its player is (the time it shows) and whether it plays, as its
   *  player says: the transcript follows it (Transcript.svelte). */
  now = $state(0);
  playing = $state(false);
  /** A moment the pointer is over on its timeline (Scrubber.svelte) or in its
   *  transcript (a line or a chat message), marked on the other. */
  pointed = $state<{ time: number; on: "timeline" | "transcript" } | null>(null);
  /** What last went wrong, if anything: shown as a toast (toasts.svelte.ts)
   *  wherever the user is, as the VOD's and the edit's errors are, rather than
   *  in one view's bar, where it went unseen from another view or with the
   *  player collapsed. Put right (set back to null), it goes. */
  #error = $state<string | null>(null);
  #errorShown = 0;
  get error() {
    return this.#error;
  }
  set error(message: string | null) {
    this.#error = message;
    if (message) this.#errorShown = toast.error(message);
    else toast.drop(this.#errorShown);
  }
  #seq = 0;
  #removedSeq = 0;

  constructor() {
    // A set picked lets go of the stretch, and of a mark selected: Delete
    // is then the set's.
    clearsStretch(() => {
      this.acted();
      this.clearSelection();
      this.selected = null;
    });
    // A click on background lets go of a mark selected, not of the stretch.
    clearsMark(() => (this.selected = null));
  }

  /** Shows or hides the user's own chapters and highlights, or those imported; a mark
   *  hidden is no longer selected or being written. */
  setSources(change: Partial<MarkSources>) {
    layers.showMarks(change);
    const shown = (id: number | null) => id !== null && this.shown.some((m) => m.id === id);
    if (!shown(this.selected)) this.selected = null;
    if (!shown(this.editing)) this.editing = null;
  }

  open(vodId: number) {
    this.openDoc({ kind: "vod", id: vodId });
  }

  /** Shows `doc`'s marks (a VOD's or an edit's). */
  openDoc(doc: Doc) {
    if (this.doc && docKey(this.doc) === docKey(doc)) return;
    this.#show(doc);
    this.#reload();
  }

  /** `doc` is gone (its VOD removed), and its marks with it: added back under
   *  the same id, they're read again. */
  gone(doc: Doc) {
    if (!this.isOf(doc)) return;
    // A title being written has no mark to be saved on, and marks being read are of none shown.
    this.all = [];
    this.#seq++;
    this.#reading = Promise.resolve();
    this.#show(null);
  }

  /** Shows `doc` with no marks yet (`#reload` reads them), and nothing of the one before. */
  #show(doc: Doc | null) {
    // While its mark is still here: what's written is saved.
    this.editing = null;
    this.doc = doc;
    this.all = [];
    this.removed = [];
    this.read = false;
    this.length = 0;
    this.now = 0;
    this.playing = false;
    this.pointed = null;
    this.selected = null;
    this.selection = null;
    this.selectedEdge = null;
    this.acted();
    // Its player says its own once it shows a frame (drivePlayer.svelte.ts);
    // until then, lines picked aren't cut on the last one's grid.
    this.fps = DEFAULT_FPS;
    // What was picked is of the last one's timeline and clip bar.
    snippets.clear();
  }

  /** Whether these are `doc`'s marks (it's the VOD or edit open). */
  isOf(doc: Doc | null | undefined): boolean {
    return !!doc && !!this.doc && docKey(this.doc) === docKey(doc);
  }

  /** Loads `doc`'s marks again (undo or redo changed them, or an edit's
   *  pieces moved), if it's the one open; resolves once they're shown. */
  async reload(doc: Doc): Promise<void> {
    if (this.doc && docKey(this.doc) === docKey(doc)) await this.#reload();
  }

  /** The marks' reading asked for last (`#reload`). */
  #reading: Promise<void> = Promise.resolve();

  /** Reads the marks; resolves once they're shown, or those asked for since in their place. */
  #reload(): Promise<void> {
    const doc = this.doc;
    if (doc === null) return Promise.resolve();
    const mine = ++this.#seq;
    const changes = this.#changes;
    const removing = ++this.#removedSeq;
    // Both at once: a mark goes from one to the other in one step on screen.
    const read = () =>
      Promise.all(doc.kind === "vod" ? [api.listMarks(doc.id)] : [api.editMarks(doc.id), api.removedMarks(doc.id)]);
    // Read without a change made on screen (a mark moved on, its key held),
    // they'd put it back: read once those made are saved, and again if one
    // was made meanwhile.
    return (this.#reading = this.#saved.then(read).then(
      ([list, removed = []]) => {
        if (mine !== this.#seq) return this.#reading;
        if (changes !== this.#changes) return this.#reload();
        this.all = list;
        if (removing === this.#removedSeq) this.removed = removed;
        this.read = true;
        // A mark gone (undone, or a save that failed) is selected or open no more.
        const there = (id: number | null) => id !== null && list.some((m) => m.id === id);
        if (!there(this.selected)) this.selected = null;
        if (!there(this.editing)) this.editing = null;
        if (!there(this.fresh)) this.fresh = null;
      },
      (e) => {
        if (mine !== this.#seq) return this.#reading;
        this.error = String(e);
        this.read = true;
      },
    ));
  }

  /** How many changes were made on screen (`#save`, `#put`), and those sent all saved, or failed. */
  #changes = 0;
  #saved: Promise<unknown> = Promise.resolve();

  /** Reads what's removed from the edit open again. */
  #readRemoved() {
    const doc = this.doc;
    const mine = ++this.#removedSeq;
    if (doc?.kind !== "edit") return;
    api.removedMarks(doc.id).then(
      (list) => {
        if (mine === this.#removedSeq) this.removed = list;
      },
      (e) => {
        if (mine === this.#removedSeq) this.error = String(e);
      },
    );
  }

  /** Saves a change made on screen already; on failure, shows what's saved. */
  #save(change: Promise<unknown>) {
    this.acted();
    this.error = null;
    this.#changes++;
    const done = change.catch((e) => {
      this.error = String(e);
      this.#reload();
    });
    this.#saved = Promise.all([this.#saved, done]);
    return done;
  }

  #sorted(list: Mark[]) {
    return [...list].sort((a, b) => a.start - b.start || a.id - b.id);
  }

  /** Where a mark made at `time` goes: on the frame showing there, or at the
   *  end of the timeline if that's past it. A site gives a VOD's length in
   *  whole seconds, and its player plays on, up to a second. */
  #placed(time: number, fps: number): number {
    return Math.min(frameStart(time, fps), this.length || Infinity);
  }

  /** The mark on the frame showing at `time`, if any. */
  at(time: number, fps: number): Mark | undefined {
    const start = this.#placed(time, fps);
    return this.list.find((m) => Math.abs(m.start - start) < 0.5 / fps);
  }

  /** Adds a mark of `kind` to `doc` (a VOD's or an edit's) at `start`, a
   *  frame's at `fps`. An edit that plays that moment more than once shows it
   *  where it first does, and may have one of its kind there: that one comes
   *  back then (`there`), nothing added (clips.rs `add_edit_mark`). */
  #addTo = (doc: Doc, start: number, kind: MarkKind, fps: number): Promise<Mark & { there?: boolean }> =>
    doc.kind === "vod" ? api.addMark(doc.id, start, kind) : api.addEditMark(doc.id, start, kind, 0.5 / fps);

  /** Whether `doc`'s marks are the ones shown (it may have been left and opened again since). */
  #showing = (doc: Doc) => this.doc !== null && docKey(this.doc) === docKey(doc);

  /** Lists `mark`, unless it's listed already (a reload since may have it). */
  #put(mark: Mark) {
    this.#changes++;
    if (!this.all.some((m) => m.id === mark.id)) this.all = this.#sorted([...this.all, mark]);
  }

  /** The marks asked for and not made yet, by document, kind and frame. */
  #adding = new Set<string>();

  /** Puts a mark on the frame showing at `time` (selected, if `select`), or takes away the one there. */
  async toggle(time: number, fps: number, select = true) {
    const doc = this.doc;
    if (doc === null) return;
    this.acted();
    const there = this.at(time, fps);
    if (there) return this.remove(there.id);
    const start = this.#placed(time, fps);
    // B pressed again before the cut it asked for is made: that one cut, not
    // a second on the same frame (nothing in the app's store keeps them apart).
    const key = `${docKey(doc)} cut@${start}`;
    if (this.#adding.has(key)) return;
    this.#adding.add(key);
    try {
      const mark = await this.#addTo(doc, start, "cut", fps);
      // Another VOD or edit open by now: the mark is that one's, not to select here.
      if (!this.#showing(doc)) return;
      this.#put(mark);
      if (select) this.selected = mark.id;
      this.error = null;
    } catch (e) {
      this.error = String(e);
    } finally {
      this.#adding.delete(key);
    }
  }

  /** Puts a chapter or highlight on the frame showing at `time`, selected, and opens its title to write. */
  async add(kind: Exclude<MarkKind, "cut">, time: number, fps: number) {
    const doc = this.doc;
    if (doc === null) return;
    const start = this.#placed(time, fps);
    // One of its kind on that frame already: that one's title instead.
    const there = this.all.find((m) => m.kind === kind && Math.abs(m.start - start) < 0.5 / fps);
    // Pressed again before the one it asked for is made: that one (`toggle`).
    const key = `${docKey(doc)} ${kind}@${start}`;
    if (this.#adding.has(key)) return;
    this.#adding.add(key);
    try {
      const mark = there ? { ...there, there: true } : await this.#addTo(doc, start, kind, fps);
      if (!this.#showing(doc)) return;
      this.#put(mark);
      // Made (or opened) with its kind hidden by the Marks toggles: shown again, to be seen and named.
      if (!layers.marks[sourceOf(mark)]) layers.showMarks({ [sourceOf(mark)]: true });
      this.clearSelection();
      this.selected = mark.id;
      this.editing = mark.id;
      // One there before isn't Escape's to take away, unless it's the one just added (N pressed twice).
      if (!mark.there) this.fresh = mark.id;
      else if (this.fresh !== mark.id) this.fresh = null;
      this.error = null;
    } catch (e) {
      this.error = String(e);
    } finally {
      this.#adding.delete(key);
    }
  }

  /** Sets mark `id`'s title or note (none, if blank). */
  setText(id: number, text: string) {
    const clean = text.trim() || null;
    const mark = this.all.find((m) => m.id === id);
    if (!mark || mark.text === clean) return;
    this.all = this.all.map((m) => (m.id === id ? changed(m, { text: clean }) : m));
    this.#save(api.setMarkText(id, clean));
  }

  /** Mark `id`'s title or note, as a box to write it in has it. */
  #textOf = (id: number | null) => this.all.find((m) => m.id === id)?.text ?? "";

  /** Ends writing the title or note without keeping it; a mark just added goes too (Escape). */
  dropText() {
    if (this.editing !== null && this.editing === this.fresh) return this.cancel(this.editing);
    this.draft = this.#textOf(this.editing);
    this.editing = null;
  }

  /** The chapter `time` is in, if any. */
  chapterAt(time: number): Mark | undefined {
    let found: Mark | undefined;
    for (const c of this.chapters) if (c.start <= time + 1e-6) found = c;
    return found;
  }

  /** Cuts both ends of the selection, which then goes (the stretch between the cuts shows it);
   *  returns that stretch, from cut to cut. With `length`, an end at the start
   *  or the end of what plays (an edit's) is no place for a cut and gets none,
   *  nor does one within half a frame of `joins` (where an edit's pieces
   *  meet, split already): they needn't fall on the frame grid, and a cut
   *  snapped to it would leave a sliver of the piece before. */
  async cutSelection(length?: number, joins: number[] = []): Promise<{ start: number; end: number } | null> {
    const picked = this.selection;
    const doc = this.doc;
    if (!picked) return null;
    this.clearSelection();
    const split = (t: number) =>
      (length !== undefined && (t <= 0 || t >= length)) || joins.some((j) => Math.abs(j - t) < 0.5 / this.fps);
    for (const t of [picked.start, picked.end]) {
      if (split(t)) continue;
      await this.ensure(t);
      // Another VOD or edit opened meanwhile: its own marks aren't cut, nor is a clip made.
      if (!doc || !this.#showing(doc)) return null;
    }
    const edge = (t: number) => (split(t) ? t : frameStart(t, this.fps));
    return { start: edge(picked.start), end: edge(picked.end) };
  }

  /** I or O (`key`) at `at`: the selection's in or out point there, or with
   *  none a new one from there to the next of `stops` (cuts, an edit's piece
   *  ends) or the end of `length`. The arrows then go on moving the
   *  playhead, not an edge or a mark. False if there's nothing to select. */
  inOut(key: "i" | "o", at: number, stops: number[], length: number): boolean {
    const picked = length ? inOut(key, at, this.selection, stops, length) : null;
    if (!picked) return false;
    this.selection = picked;
    this.selectedEdge = null;
    this.selected = null;
    return true;
  }

  clearSelection() {
    this.selection = null;
    this.selectedEdge = null;
  }

  /** Piece `id`'s `edge` handled (dragged, or pressed) on the edit's
   *  timeline, the piece playing `span` of it: the piece is the selection,
   *  that edge selected, and nothing else, so , and . move what was just
   *  touched. The same piece's edge handled again (its trim saved) is the
   *  same selection, moved: a key waiting to act on it still does (bulk.ts
   *  `selectedNow`). */
  edgeHandled(id: number, span: { start: number; end: number }, edge: "start" | "end") {
    const { start, end } = span;
    if (this.piece === id && this.selection) Object.assign(this.selection, { start, end });
    else this.selection = { start, end };
    this.selected = null;
    this.selectedEdge = edge;
    this.piece = id;
  }

  /** Moves the selection's `edge` to `time`, a frame short of the other edge
   *  if that's on its frame; dragged past the other edge, it becomes that one. */
  setEdge(edge: "start" | "end", time: number) {
    const s = this.selection;
    if (!s) return;
    const other = edge === "start" ? s.end : s.start;
    // A selection of nothing could be neither cut, clipped nor deleted.
    if (Math.abs(time - other) < 0.5 / this.fps) time = other + (edge === "start" ? -1 : 1) / this.fps;
    if ((edge === "start" && time > other) || (edge === "end" && time < other)) {
      edge = edge === "start" ? "end" : "start";
    }
    this.selection = edge === "start" ? { start: time, end: other } : { start: other, end: time };
    this.selectedEdge = edge;
  }

  /** Puts a mark on the frame showing at `time`, unless there's one already. */
  async ensure(time: number) {
    if (!this.at(time, this.fps)) await this.toggle(time, this.fps, false);
  }

  /** `mark` as it would be, moved to `time`: a highlight stops where its end meets the VOD's (`movedTo`). In an
   *  edit, whose VODs may go on past what it plays, the app says where: news of it follows each change. */
  moved(mark: Mark, time: number): Mark {
    return movedTo(mark, time, this.doc?.kind === "vod" ? this.length : 0);
  }

  /** Moves mark `id` to `time`, or as near as it goes (`moved`); returns where it is now. One stopped where it
   *  was already is no change. `held`, by a key held down since the move before, undone as one with it. */
  move(id: number, time: number, held = false): number {
    const mark = this.all.find((m) => m.id === id);
    const moved = mark && this.moved(mark, time);
    if (moved && moved.start === mark.start && moved.start !== time) return moved.start;
    if (moved) this.all = this.#sorted(this.all.map((m) => (m.id === id ? moved : m)));
    const to = moved?.start ?? time;
    this.#save(api.moveMark(id, to, held));
    return to;
  }

  /** Moves the selected mark, or the selection's selected edge, `frames`
   *  frames (`held`: `move`); returns where it is now. */
  nudgeSelected(frames: number, fps: number, duration: number, held = false): number | null {
    const s = this.selection;
    if (s && this.selectedEdge) {
      const edge = this.selectedEdge;
      let time = nudge(s[edge], frames, fps, duration);
      // Onto the other edge, it stays a frame short: a selection of nothing
      // could be neither cut, clipped nor deleted.
      if (Math.abs(time - (edge === "start" ? s.end : s.start)) < 0.5 / fps) time = s[edge];
      this.setEdge(edge, time);
      return time;
    }
    const mark = this.all.find((m) => m.id === this.selected);
    if (!mark) return null;
    return this.move(mark.id, nudge(mark.start, frames, fps, duration), held);
  }

  remove(id: number) {
    const mark = this.all.find((m) => m.id === id);
    this.all = this.all.filter((m) => m.id !== id);
    if (this.selected === id) this.selected = null;
    if (this.editing === id) this.editing = null;
    // An edit's copy of a VOD's is now among those removed: there at once, so
    // the pane doesn't go and come back. The app says whether it is one.
    if (this.doc?.kind === "edit" && mark && mark.kind !== "cut") {
      this.#removedSeq++;
      this.removed = this.#sorted([...this.removed, mark]);
    }
    void this.#save(api.deleteMark(id)).then(() => this.#readRemoved());
  }

  /** Puts back in the edit open the chapters and highlights removed from it. */
  putBack() {
    const doc = this.doc;
    if (doc?.kind !== "edit" || !this.removed.length) return;
    this.#removedSeq++;
    this.all = this.#sorted([...this.all, ...this.removed]);
    this.removed = [];
    void this.#save(api.putBackMarks(doc.id)).then(() => this.reload(doc));
  }

  /** Takes away mark `id`, just added by mistake, as if it had never been. */
  cancel(id: number) {
    this.all = this.all.filter((m) => m.id !== id);
    if (this.selected === id) this.selected = null;
    if (this.editing === id) this.editing = null;
    this.#save(api.cancelMark(id));
  }
}

export const cuts = new Cuts();

/** The shortest a piece is trimmed to by its edge, in seconds. */
const SHORTEST_PIECE = 0.5;

/** A piece's stretch of its VOD (`max`: the VOD's length, if known); `piece`:
 *  which one it is, for the end of a group (crates/core `edits::OuterEnd`). */
export interface PieceRange {
  start: number;
  end: number;
  max: number | null;
  piece?: number;
}

/** What moving the `side` of a band of the timeline changes: a piece's
 *  `range`, or for a group the piece with that end (`ends`). Undefined: that
 *  edge doesn't move. */
export const edgeRange = (
  band: { range?: PieceRange; ends?: { start: PieceRange | null; end: PieceRange | null } },
  side: "start" | "end",
): PieceRange | undefined => (band.ends ? band.ends[side] : band.range) ?? undefined;

/** A piece's `range` with its `edge` at `to`, dragged (Scrubber.svelte) or
 *  moved by a key: inside the VOD and half a second long at least, or as long
 *  as it is if that's shorter (one left between two cuts). */
export function trimmed(range: PieceRange, edge: "start" | "end", to: number): { start: number; end: number } {
  const { start, end, max } = range;
  if (edge === "start") return { start: Math.min(Math.max(start, end - SHORTEST_PIECE), Math.max(0, to)), end };
  return { start, end: Math.max(Math.min(end, start + SHORTEST_PIECE), Math.min(max ?? Infinity, to)) };
}

/** A piece's `range` with its `edge` moved `frames` frames at `fps`, on the
 *  frame grid, as far as it goes (`trimmed`): what , and . do to a piece's
 *  edge just handled (`Cuts.edgeHandled`). Moved no frames, it's exactly
 *  where it was, on the grid or not. */
export function edgeNudged(
  range: PieceRange,
  edge: "start" | "end",
  frames: number,
  fps: number,
): { start: number; end: number } {
  if (!frames) return { start: range.start, end: range.end };
  return trimmed(range, edge, Math.round((range[edge] + frames / fps) * fps) / fps);
}

/** `range` (as `edgeNudged`'s) with its `edge` dragged `by` seconds, to a frame. */
export const edgeDragged = (
  range: { start: number; end: number; max: number | null },
  edge: "start" | "end",
  by: number,
  fps: number,
) => edgeNudged(range, edge, Math.round(by * fps), fps);

/** `range` (as `edgeNudged`'s) with its `edge` dragged `by` pixels on a pill
 *  `width` pixels wide of a clip `length` seconds long, to a frame: the
 *  pill is the clip to scale, so its own width is the clip's own length. */
export function pillDragged(
  range: { start: number; end: number; max: number | null },
  edge: "start" | "end",
  by: number,
  pill: { width: number; length: number },
  fps: number,
): { start: number; end: number } {
  return edgeDragged(range, edge, (by / pill.width) * pill.length, fps);
}

/**
 * The selected mark's keys (cuts.svelte.ts), the same in a VOD's player and
 * an edit's: Enter renames a chapter or highlight, as a double-click does (but
 * on a button reached by key, it's the button's);
 * , and . move it a frame (ten with Shift), the arrows, J and L as far as
 * they'd move the playhead, in whole frames, which the picture then shows.
 * The playhead gone on from it (played on, or put elsewhere from the
 * transcript), the mark is let go of and the keys are the playhead's again,
 * from where it is: moving the mark would take it back there. Delete takes
 * the mark away (a press, not its repeats); Escape lets go of it, or of the
 * selection. True if `e` was one of them, done. The keys are the map's
 * (keys.svelte.ts), Escape aside.
 */
export function markKey(
  e: KeyboardEvent,
  at: { fps: number; length: number; now: number; pause: () => void; seekTo: (time: number) => void },
): boolean {
  if (is(e, "mark.rename") && !pressesFocused(e) && cuts.all.some((m) => m.id === cuts.selected && m.kind !== "cut")) {
    cuts.editing = cuts.selected;
    return true;
  }
  const escape = isEscape(e);
  if (escape && cuts.selection) {
    cuts.clearSelection();
    return true;
  }
  const frames = markFramesOf(e, is, at.fps);
  const mark = cuts.all.find((m) => m.id === cuts.selected);
  // (A seek to its frame settles within a frame of it. A key held stays with what it began on.)
  if (mark && frames !== undefined && !e.repeat && Math.abs(at.now - mark.start) > 1.5 / at.fps) {
    cuts.selected = null;
    return false;
  }
  const moving = cuts.selected !== null || (cuts.selection && cuts.selectedEdge);
  if (moving && frames !== undefined) {
    at.pause();
    const time = cuts.nudgeSelected(frames, at.fps, at.length, e.repeat);
    if (time !== null) at.seekTo(inFrame(time, at.fps, at.length));
    return true;
  }
  if (cuts.selected !== null && (is(e, "mark.remove") || escape)) {
    if (escape) cuts.selected = null;
    else if (!e.repeat) cuts.remove(cuts.selected);
    return true;
  }
  return false;
}
