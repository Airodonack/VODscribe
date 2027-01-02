// Back and forward between the app's views (App.svelte): a VOD, an edit, or
// neither, each either as itself (its transcript) or with a search's results
// in its place. A step is taken when what's open changes, or the results come
// up or go, not when the playhead moves or a search is retyped; each
// remembers the search (its words and filter) and how its view was left (the
// playhead, the timeline's zoom, where its transcript was, how far the
// results were scrolled), which the views write here as they go (`note`) and
// read when brought back (`bringBack`). What they noted last also has a VOD
// or an edit opened any other way start where its playhead was left this
// session (`lastSeen`), which a look at a link's moment doesn't change till
// it's played on from there (`visit`).

import { docKey, type Doc } from "./api";

/** How a view was left, to bring back. */
export interface Left {
  time?: number;
  zoom?: { start: number; span: number };
  /** The moment at the top of its transcript's view, and whether the view followed the playhead. */
  transcript?: { time: number; following: boolean };
  /** With nothing open, how far the page was scrolled. */
  scroll?: number;
  /** How far the search's results over it were scrolled. */
  results?: number;
}

/** The search box and its filter. */
export interface Search {
  query: string;
  /** Every VOD, rather than just the one open. */
  all: boolean;
  audio: boolean;
  chat: boolean;
  /** The filter's window, in seconds, and who (empty for anyone). */
  within: number;
  from: string;
  /** Its results set aside for the view under them (a match double-clicked),
   *  the words kept in the box. */
  aside: boolean;
}

export interface Step {
  doc: Doc | null;
  search: Search;
  left: Left;
}

/** Where the app is, and its steps back and forward. */
interface Place {
  here: Step;
  back: Step[];
  forward: Step[];
}

/** The most steps kept each way. */
const KEEP = 100;
/** Where the page keeps them over a reload (`keep`, `restore`). */
const KEPT = "vodscribe.nav";

/** How far the playhead goes from a link's moment before the view is left where it is instead (s): more
 *  than the frame it's put on is from the time asked for. */
const MOVED_ON = 0.5;

const key = (doc: Doc | null) => (doc ? docKey(doc) : "none");
const same = (a: Doc | null, b: Doc | null) => key(a) === key(b);
/** Whether a search's results are up, rather than the view itself: words
 *  typed, or a name in From whom, which lists what it passes alone. */
export const searching = (search: Search) => (search.query.trim() !== "" || search.from.trim() !== "") && !search.aside;
/** What makes a step of its own: the words, whatever the spaces round them,
 *  or with none, the names (the filter's other settings don't). */
const searchKey = (s: Search) => s.query.trim() || `from ${s.from.trim()}`;
/** The same results, or both the view itself. */
const sameSearch = (a: Search, b: Search) =>
  searching(a) === searching(b) && (!searching(a) || searchKey(a) === searchKey(b));
/** Two steps that would bring back the same thing. */
const samePlace = (a: Step, b: Step) => same(a.doc, b.doc) && sameSearch(a.search, b.search);

/** `place` with `doc` deleted: no steps to it, nor then any to where they'd
 *  be already; and if it was open there, nothing is. */
function without({ here, back, forward }: Place, doc: Doc): Place {
  const now = same(here.doc, doc) ? { ...here, doc: null } : here;
  const keep = (list: Step[]) => {
    const out: Step[] = [];
    for (const s of list) {
      const step = !same(s.doc, doc) ? s : searching(s.search) && s.search.all ? { ...s, doc: null } : null;
      if (step && !(out.length && samePlace(step, out.at(-1)!))) out.push(step);
    }
    while (out.length && samePlace(out.at(-1)!, now)) out.pop();
    return out;
  };
  return { here: now, back: keep(back), forward: keep(forward) };
}

class Nav {
  back = $state.raw<Step[]>([]);
  forward = $state.raw<Step[]>([]);
  /** The view open now, and the search over it. */
  #here: Doc | null = null;
  #search: Search = { query: "", all: false, audio: true, chat: true, within: 20, from: "", aside: false };
  /** Set while a step is being taken, so arriving there isn't one of its own. */
  #moving = false;
  /** What each view says of itself now. */
  #now = new Map<string, Left>();
  /** Where each view opened at a link's moment (`at`) was left before it. */
  #visits = new Map<string, { at: number; was: number }>();
  /** The view being brought back, and how it was left. */
  #bringing: { key: string; left: Left } | null = null;
  /** What's been deleted (`forget`), in order. */
  #gone: Doc[] = [];
  #go: (step: Step) => void = () => {};

  /** How a step is taken. */
  attach(go: (step: Step) => void) {
    this.#go = go;
  }

  /** View `doc` saying how it is now (its playhead, zoom or scroll). */
  note(doc: Doc | null, part: Left) {
    const k = key(doc);
    this.#now.set(k, { ...this.#now.get(k), ...part });
    const visit = this.#visits.get(k);
    if (visit && part.time !== undefined && Math.abs(part.time - visit.at) > MOVED_ON) this.#visits.delete(k);
  }

  /** View `doc` is about to open at `at`, the moment a link asks for: where
   *  it was left this session stays where it opens next (`lastSeen`), unless
   *  it's played on, or moved, from there. */
  visit(doc: Doc, at: number) {
    const was = this.lastSeen(doc)?.time;
    if (was !== undefined) this.#visits.set(key(doc), { at, was });
  }

  /** How view `doc` was when last seen this session, if it was; its playhead as before a `visit`. */
  lastSeen(doc: Doc | null): Left | null {
    const left = this.#now.get(key(doc));
    const visit = this.#visits.get(key(doc));
    return left ? { ...left, ...(visit && { time: visit.was }) } : null;
  }

  /** How view `doc` was left, while it's being brought back by a step; else null. */
  bringBack(doc: Doc | null): Left | null {
    return this.#bringing?.key === key(doc) ? this.#bringing.left : null;
  }

  /** What's open, or the search over it, changed (App.svelte): a step when
   *  the view changed or the results came up or went, unless one is being
   *  taken. A search retyped or refiltered is the same results, newer. */
  arrived(doc: Doc | null, search: Search) {
    if (this.#moving) {
      this.#moving = false;
      this.#here = doc;
      this.#search = search;
      return;
    }
    if (same(doc, this.#here) && searching(search) === searching(this.#search)) {
      this.#search = search;
      return;
    }
    this.#bringing = null;
    this.back = [...this.back, this.#leaving()].slice(-KEEP);
    this.forward = [];
    this.#here = doc;
    this.#search = search;
  }

  goBack() {
    const step = this.back.at(-1);
    if (!step) return;
    this.back = this.back.slice(0, -1);
    this.forward = [...this.forward, this.#leaving()].slice(-KEEP);
    this.#take(step);
  }

  goForward() {
    const step = this.forward.at(-1);
    if (!step) return;
    this.forward = this.forward.slice(0, -1);
    this.back = [...this.back, this.#leaving()].slice(-KEEP);
    this.#take(step);
  }

  /** The way back to where the app is now, its view as it is, as if nothing
   *  had been opened since: no step back or forward to what was (an edit a
   *  carry opened, dragout.ts), nor to what's deleted by then. */
  wayBack(): () => void {
    const place = this.#place;
    const gone = this.#gone.length;
    return () => {
      const { here, back, forward } = this.#gone.slice(gone).reduce(without, place);
      this.back = back;
      this.forward = forward;
      this.#take(here);
    };
  }

  /** Drops the steps to `doc` (it's deleted), and then any to where they'd be already;
   *  open now, it's nowhere, so leaving it is no step back to it. A search's
   *  results over it that looked through every VOD stay, over nothing open
   *  (their rows from it are gone, as the search runs again); those of it alone go. */
  forget(doc: Doc) {
    this.#gone.push(doc);
    const { here, back, forward } = without(this.#place, doc);
    this.#here = here.doc;
    this.back = back;
    this.forward = forward;
  }

  /** Keeps where the app is, and the steps back and forward, for the page
   *  loaded again in this one's place (`restore`): the web view's own
   *  Reload, in its right-click menu, starts the page afresh while the app
   *  (and its player) carries on. Kept for this window only, not past a quit. */
  keep() {
    try {
      sessionStorage.setItem(KEPT, JSON.stringify(this.#place));
    } catch {
      // Nothing kept: the page starts at the library, as at a start.
    }
  }

  /** The page loaded again (`keep`): back to where it was, as it was left,
   *  with its steps back and forward. False if nothing was kept. */
  restore(): boolean {
    let kept: Place | null = null;
    try {
      kept = JSON.parse(sessionStorage.getItem(KEPT) ?? "null");
      sessionStorage.removeItem(KEPT);
    } catch {
      return false;
    }
    if (!kept?.here) return false;
    this.back = kept.back ?? [];
    this.forward = kept.forward ?? [];
    this.#take(kept.here);
    return true;
  }

  /** Where the app is now, as it is, with its steps. */
  get #place(): Place {
    return { here: this.#leaving(), back: this.back, forward: this.forward };
  }

  #leaving(): Step {
    return { doc: this.#here, search: this.#search, left: { ...this.#now.get(key(this.#here)) } };
  }

  #take(step: Step) {
    this.#bringing = { key: key(step.doc), left: step.left };
    // Arriving where it already is changes nothing to wait for.
    this.#moving = !samePlace(step, this.#leaving());
    this.#go(step);
  }
}

export const nav = new Nav();
