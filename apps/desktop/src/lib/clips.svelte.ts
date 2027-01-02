// The open VOD's clips (crates/core clips.rs): stretches between marks
// (cuts.svelte.ts) made with the Clip button, an Alt-drag on the
// timeline or a press held on the picture, shown as pills in the clip bar
// under the player (ClipStrip.svelte). Or the open edit's: stretches of it
// made clips with C (crates/core edits.rs `add_edit_clip`).

import { SvelteMap } from "svelte/reactivity";
import { api, docKey, events, type Clip, type Doc } from "./api";
import { hideNote, noteHidden } from "./permission";
import { showing } from "./showing";
import { toast } from "./toasts.svelte";

/** What a clip canceled from the list of jobs has for its error (src-tauri clips.rs). */
const CANCELED = "Canceled";
/** What's said of `clip`, which couldn't be made. */
const notMade = (clip: Clip) =>
  clip.error === CANCELED
    ? `The clip “${clip.title}” was canceled.`
    : `Couldn't make the clip “${clip.title}”: ${clip.error ?? "unknown error"}`;

class Clips {
  /** Whose clip bar this is: a VOD's or an edit's. */
  doc = $state.raw<Doc | null>(null);
  /** The VOD whose clips these are, if they're a VOD's. */
  vodId = $derived(this.doc?.kind === "vod" ? this.doc.id : null);
  list = $state.raw<Clip[]>([]);
  /** How far each clip being cut is, 0..1. */
  progress = new SvelteMap<number, number>();
  /** What last went wrong, if anything: shown as a toast (toasts.svelte.ts)
   *  wherever the user is, as the VOD's and the edit's errors are, rather than
   *  in one view's bar, where it went unseen from another view or with the
   *  player collapsed. Once something else is asked for (set back to null), it
   *  goes: then, not once that's done, or one of several things that went well
   *  would take down what was said of another. */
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
  /** The stretch of the clip whose pill is hovered, lit up on the timeline. */
  hovered = $state<{ start: number; end: number } | null>(null);
  /** A clip to pick on its bar once the bar shows it: one open in the
   *  editor, gone back from to its bar (EditView.svelte). */
  pick = $state<number | null>(null);
  /** A stretch being carried (dragout.ts), and whether it's over the clip bar. */
  carrying = $state<{ start: number; end: number } | null>(null);
  /** How many things picked are carried together (dragout.ts `carrySet`), while they are; else 0. */
  carried = $state(0);
  /** Whether anything is being carried: a stretch, or several things picked. */
  get carryingAny(): boolean {
    return this.carrying !== null || this.carried > 0;
  }
  overBar = $state(false);
  /** While the note before downloading a clip is up: how it's answered. */
  asking = $state<((download: boolean) => void) | null>(null);
  /** Told how the note is answered next (`nextAnswer`). */
  #heard: ((download: boolean) => void)[] = [];
  /** Whether the VOD shown is from a site, so its clips are downloaded. */
  #fromSite = false;
  get fromSite() {
    return this.#fromSite;
  }
  #making = new Map<string, Promise<Clip | null>>();
  /** What's asked for and not answered yet (`coming`). */
  #coming = new Set<Promise<unknown>>();
  #listening = false;
  #seq = 0;

  /** Shows VOD `vodId`'s clips (dropping a range picked on another); `fromSite`
   *  if they're downloaded from the site it's on rather than cut from a file here. */
  open(vodId: number, fromSite: boolean) {
    this.#fromSite = fromSite;
    this.#open({ kind: "vod", id: vodId });
  }

  /** Shows edit `id`'s clip bar. */
  openEdit(id: number) {
    this.#fromSite = false;
    this.#open({ kind: "edit", id });
  }

  #open(doc: Doc) {
    if (this.doc && docKey(this.doc) === docKey(doc)) return;
    this.answer(false);
    this.hovered = null;
    this.doc = doc;
    this.list = [];
    this.error = null;
    this.#listen();
    const mine = ++this.#seq;
    // Those whose file was deleted outside the app go first, then the rest are listed.
    this.#forgetGone(doc)
      .then(() => this.#listing(doc))
      .then(
        (list) => mine === this.#seq && (this.list = list),
        (e) => mine === this.#seq && (this.error = String(e)),
      );
  }

  /** `doc`'s clips as listed now, with the news that comes before the answer (`#listed`). */
  #listing(doc: Doc): Promise<Clip[]> {
    const since = this.#serial;
    return this.#listOf(doc).then((list) => this.#listed(list, since));
  }

  /** `list`, the clips as listed when the news was at `since`, with the news
   *  since: a clip with news after it as that has it, or gone if deleted. */
  #listed(list: Clip[], since: number): Clip[] {
    const now = new Map(this.list.map((c) => [c.id, c]));
    const listed = new Set(list.map((c) => c.id));
    const fresh = (id: number) => (this.#news.get(id) ?? 0) <= since;
    const kept = list.flatMap((c) => (fresh(c.id) ? [c] : (now.get(c.id) ?? [])));
    return [...kept, ...this.list.filter((c) => !listed.has(c.id) && !fresh(c.id))];
  }

  #listOf = (doc: Doc) => (doc.kind === "vod" ? api.listClips(doc.id) : api.editClips(doc.id));

  /** Loads `doc`'s clips again (undo or redo changed its clip bar), if it's
   *  the one shown; resolves once they're read. */
  async reload(doc: Doc): Promise<void> {
    if (!this.doc || docKey(doc) !== docKey(this.doc)) return;
    const mine = ++this.#seq;
    await this.#listing(doc).then(
      (list) => mine === this.#seq && (this.list = list),
      (e) => mine === this.#seq && (this.error = String(e)),
    );
  }

  /** Takes off `doc`'s clip bar the clips whose file was deleted outside the app. */
  #forgetGone(doc: Doc): Promise<void> {
    return api.forgetGoneClips(doc).catch((e) => console.error("forget gone clips", e));
  }

  #listen() {
    if (this.#listening) return;
    this.#listening = true;
    // Back from another app (a file manager, where a clip's file may have been
    // deleted): the clip bar is checked again.
    window.addEventListener("focus", () => this.doc && this.#forgetGone(this.doc));
    events.clip((clip) => {
      if (clip.status !== "cutting") this.progress.delete(clip.id);
      this.#news.set(clip.id, ++this.#serial);
      this.#put(clip);
    });
    events.clipProgress((id, progress) => this.progress.set(id, progress));
    events.clipRemoved((id) => {
      this.#news.set(id, ++this.#serial);
      this.list = this.list.filter((c) => c.id !== id);
    });
  }

  // Each clip's latest news (its "clip" or "clip-removed" event), numbered:
  // a command's answer is older than news that came after it was sent (a
  // quick cut's "ready" can beat the answer's "waiting"; on Linux an event
  // sent from another thread can reach the page before an answer sent
  // earlier, page.rs), and isn't put over it: an answer after the clip's
  // deletion brought its pill back.
  #serial = 0;
  #news = new Map<number, number>();

  /** How far the clips' news has come: `answered` takes what a command
   *  sent at this point answers. */
  get news(): number {
    return this.#serial;
  }

  /** Puts `made`, a command's answer (a paste: copyPaste.ts) to one sent when
   *  the news was at `since` (`news`), unless news of each has come since. */
  answered(made: Clip[], since: number) {
    for (const clip of made) this.#answer(clip, since);
  }

  /** Puts `clip`, a command's answer to one sent when the news was at `since`,
   *  unless news of it has come since. */
  #answer(clip: Clip, since: number) {
    if ((this.#news.get(clip.id) ?? 0) <= since) this.#put(clip);
  }

  /** Those waiting or being made, of any clip bar. */
  #unmade = new Set<number>();

  /** Adds or updates `clip`, if it's on the clip bar shown. One being made
   *  that fails is said wherever the user is by then, once: its pill has the
   *  reason too, for the pointer. */
  #put(clip: Clip) {
    if (clip.status === "waiting" || clip.status === "cutting") this.#unmade.add(clip.id);
    else if (this.#unmade.delete(clip.id) && clip.status === "error" && clip.error !== CANCELED)
      this.error = notMade(clip);
    const bar = clip.bar ?? { kind: "vod", id: clip.vod_id };
    if (!this.doc || docKey(bar) !== docKey(this.doc)) return;
    const at = this.list.findIndex((c) => c.id === clip.id);
    this.list = at < 0 ? [...this.list, clip] : this.list.map((c, i) => (i === at ? clip : c));
  }

  /** The clip of exactly `start`..`end`, if one's been made; with `footage`,
   *  only one that still plays just that stretch of the VOD (`plain`): a drag
   *  of the stretch from the VOD is its footage, not a clip listed there that
   *  was changed in the editor. */
  find(start: number, end: number, footage = false): Clip | undefined {
    return this.list.find(
      (c) => Math.abs(c.start - start) < 0.001 && Math.abs(c.end - end) < 0.001 && (!footage || c.plain),
    );
  }

  /** The clips in the clip bar: saved there, not only dragged out of the window. */
  get shown(): Clip[] {
    return this.list.filter((c) => c.shown);
  }

  /** Whether making `ranges` clips here (of the VOD's `footage`, as `find`)
   *  asks the note on permission first: a VOD from a site, the note not
   *  hidden, one of them not made yet. */
  asksFor(ranges: { start: number; end: number }[], footage = false): boolean {
    return (
      this.doc?.kind === "vod" &&
      this.#fromSite &&
      !noteHidden() &&
      ranges.some((r) => !this.find(r.start, r.end, footage))
    );
  }

  /**
   * Makes `start`..`end` of the document whose clip bar this is (a VOD's
   * time, or an edit's timeline) a clip, or gives the one made already
   * (putting it in the clip bar if `shown`; one that failed, or was made
   * otherwise than clips are made now, is made again). Before the first
   * downloaded from a site, the note on permission is answered first. Null
   * if it's declined or fails. With `footage` (a stretch dragged from a
   * VOD), the one made already is one that plays just that stretch (`find`).
   */
  make(start: number, end: number, shown = true, footage = false): Promise<Clip | null> {
    this.error = null;
    return this.#one(start, end, shown, footage);
  }

  /** `make`, one of several: what went wrong with another stays said. */
  #one(start: number, end: number, shown: boolean, footage: boolean): Promise<Clip | null> {
    const doc = this.doc;
    if (!doc) return Promise.resolve(null);
    const key = (shown: boolean, footage: boolean) => `${docKey(doc)} ${start} ${end} ${shown} ${footage}`;
    // Asked twice before the first is answered (C pressed twice), it's made once.
    const same = this.#making.get(key(true, footage)) ?? (shown ? undefined : this.#making.get(key(false, footage)));
    if (same) return same;
    const ask = () =>
      doc.kind === "edit"
        ? this.#makeOfEdit(doc.id, start, end, shown)
        : this.#make(doc.id, start, end, shown, footage);
    // One being made only for a drag (C pressed as its stretch is carried) is
    // put in the clip bar once it's in: asked for side by side, the drag's
    // answer could come last, and take its pill away again.
    const unseen = shown ? (this.#making.get(key(false, true)) ?? this.#making.get(key(false, false))) : undefined;
    const made = this.#until(
      (unseen ? unseen.then(ask) : ask()).finally(() => this.#making.delete(key(shown, footage))),
    );
    this.#making.set(key(shown, footage), made);
    return made;
  }

  /** Has `coming` wait for `asked`. */
  #until<T>(asked: Promise<T>): Promise<T> {
    this.#coming.add(asked);
    const over = () => this.#coming.delete(asked);
    asked.then(over, over);
    return asked;
  }

  /** Resolves once the clips asked for by now have come (or couldn't be
   *  made); null with none to come. One of them may be a clip that's about to
   *  be forgotten as it's off the clip bar (dragout.ts `forgetHidden`). */
  coming(): Promise<unknown> | null {
    return this.#coming.size ? Promise.allSettled([...this.#coming]) : null;
  }

  /** `make` on an edit's clip bar: the app gives the clip of that stretch
   *  made already, and makes again one that failed or was made otherwise
   *  than clips are made now (app clips.rs `make_edit_clips`), as on a VOD's. */
  async #makeOfEdit(editId: number, from: number, to: number, shown: boolean): Promise<Clip | null> {
    try {
      const since = this.#serial;
      const clip = await api.addEditClip(editId, from, to, shown);
      this.#answer(clip, since);
      return clip;
    } catch (e) {
      this.error = String(e);
      return null;
    }
  }

  async #make(vodId: number, start: number, end: number, shown: boolean, footage: boolean): Promise<Clip | null> {
    // One made already is the app's to give, as it is or made again (app
    // clips.rs `make_clips`): no note to answer first.
    const made = this.find(start, end, footage);
    if (!made) {
      if (this.asking) return null;
      if (this.#fromSite && !noteHidden()) {
        const download = await new Promise<boolean>((answer) => (this.asking = answer));
        this.asking = null;
        if (!download) return null;
      }
    }
    try {
      const since = this.#serial;
      const add = footage ? api.addPieceClip : api.addClip;
      const clip = await add(vodId, made?.start ?? start, made?.end ?? end, shown);
      this.#answer(clip, since);
      return clip;
    } catch (e) {
      this.error = String(e);
      return null;
    }
  }

  /**
   * Makes each of `ranges` a clip in the clip bar, in their order, as `make`
   * makes one (the note on permission first, once): those not made yet as
   * one change, so undo takes them all back; any made already as `make`
   * gives them (of the VOD's `footage`, as it does). On an edit's clip bar,
   * of its timeline. Whether all of them are there then.
   */
  makeAll(ranges: { start: number; end: number }[], footage = false): Promise<boolean> {
    this.error = null;
    return this.#until(this.#makeAll(ranges, footage));
  }

  async #makeAll(ranges: { start: number; end: number }[], footage: boolean): Promise<boolean> {
    if (this.doc?.kind === "edit") return this.#makeAllOfEdit(this.doc.id, ranges);
    const vodId = this.vodId;
    if (vodId === null || this.asking) return false;
    let all = true;
    const fresh = ranges.filter((r) => !this.find(r.start, r.end, footage));
    for (const r of ranges)
      if (this.find(r.start, r.end, footage) && !(await this.#one(r.start, r.end, true, footage))) all = false;
    if (!fresh.length) return all;
    if (this.#fromSite && !noteHidden()) {
      const download = await new Promise<boolean>((answer) => (this.asking = answer));
      this.asking = null;
      if (!download) return false;
    }
    try {
      const since = this.#serial;
      const made = await (footage ? api.addPieceClips : api.addClips)(
        vodId,
        fresh.map((r) => [r.start, r.end]),
      );
      for (const clip of made) this.#answer(clip, since);
      return all;
    } catch (e) {
      this.error = String(e);
      return false;
    }
  }

  /** `makeAll` on an edit's clip bar, as one change: a stretch with a clip
   *  already gives that one (crates/core edits.rs `add_edit_clip`). */
  async #makeAllOfEdit(editId: number, ranges: { start: number; end: number }[]): Promise<boolean> {
    try {
      const since = this.#serial;
      const made = await api.addEditClips(
        editId,
        ranges.map((r) => [r.start, r.end]),
      );
      for (const clip of made) this.#answer(clip, since);
      return true;
    } catch (e) {
      this.error = String(e);
      return false;
    }
  }

  /** Clip `id` of `doc`'s clip bar as it is now, asked for if that isn't the bar shown; null if it's gone. */
  async of(doc: Doc, id: number): Promise<Clip | null> {
    const shown = this.list.find((c) => c.id === id);
    return shown ?? (await this.#listOf(doc).catch(() => [])).find((c) => c.id === id) ?? null;
  }

  /** The first of `list` that couldn't be made, if one couldn't, is said: it has no file to hand over. */
  failed(list: Clip[]): boolean {
    const clip = list.find((c) => c.status === "error");
    if (clip) this.error = notMade(clip);
    return !!clip;
  }

  /** Waits, while `still()`, for clip `id`'s file: the clip once made, else null.
   *  One of a clip bar other than the one shown (`bar`) is asked for. One that
   *  fails meanwhile is said, unless it was canceled: that's the user's doing. */
  async ready(id: number, still: () => boolean, bar?: Doc | null): Promise<Clip | null> {
    for (;;) {
      const clip = bar ? await this.of(bar, id) : this.list.find((c) => c.id === id);
      if (clip?.status === "error" && clip.error !== CANCELED) this.error = notMade(clip);
      if (!clip || clip.status === "error") return null;
      if (clip.status === "ready") return clip;
      if (!still()) return null;
      await new Promise((r) => setTimeout(r, 100));
    }
  }

  async #run(action: Promise<Clip | void>) {
    const since = this.#serial;
    this.error = null;
    try {
      const clip = await action;
      if (clip) this.#answer(clip, since);
    } catch (e) {
      this.error = String(e);
    }
  }

  /** Answers the note before downloading; `hide` keeps it from showing again. */
  answer(download: boolean, hide = false) {
    if (download && hide) hideNote();
    if (!this.asking) return;
    this.asking(download);
    const heard = this.#heard;
    this.#heard = [];
    for (const told of heard) told(download);
  }

  /** How the note before downloading is answered next: whether to download. */
  nextAnswer(): Promise<boolean> {
    return new Promise((told) => this.#heard.push(told));
  }

  rename = (id: number, title: string) => this.#run(api.renameClip(id, title));
  move = (id: number, start: number, end: number) => this.#run(api.setClipRange(id, start, end));
  /** Moves the `side` of clip `id`, piece `pieceId`'s, to `at` seconds of that piece's VOD. */
  resize = (id: number, side: "start" | "end", pieceId: number, at: number) =>
    this.#run(api.resizeClip(id, side, pieceId, at));
  remove = (id: number) => {
    // Its pill goes from under the pointer, which may not say it left.
    this.hovered = null;
    return this.#run(api.deleteClip(id));
  };
  show = (id: number) => this.#run(showing(id, () => api.showClip(id)));
}

export const clips = new Clips();
