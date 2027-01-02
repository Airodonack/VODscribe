// Adding VODs to the library (Library.svelte): a pasted link, links dropped
// as text, and files dropped or picked. Adds queue up, one after another, and
// the errors of everything added together are shown together once the queue is
// done. Links go through the app's check (yt-dlp's probe); files are probed
// with ffmpeg. Adding doesn't transcribe; the first VOD of each add is opened
// (`onadded`), to watch, clip or transcribe, at the moment its link asks for
// if it does (`momentOf`), which goes no further than that. What's still
// waiting as the app quits is added at the next start (`takeUp`).

import { api } from "./api";
import { labelOf, momentOf } from "./platform";
import { load, save } from "./stored";

/** Where what's waiting to be added or being added is kept, oldest first, till it's in, fails or is canceled. */
const WAITING = "vodscribe.adding";
import { toast } from "./toasts.svelte";

/** The library's pane, which shows what's being added and what couldn't be:
 *  hidden, toasts say it instead (files dropped anywhere still add), with a way to it. */
export interface Pane {
  hidden: () => boolean;
  show: () => void;
}

/** Something being added, shown as a stand-in row until its VOD arrives. */
export interface Pending {
  key: number;
  /** The link, or the file's path. */
  item: string;
  /** A file's name, or a link's address. */
  label: string;
  /** Its turn has come (till then it waits behind the others). */
  started?: boolean;
}

/** The links in `text`, in order. Lines pasted into a one-line box come run
 *  together: a link begins wherever `https://` does, but for one that's part
 *  of another's address (after a `/`, or as what a `?`, `=`, `&` or `#`
 *  gives), as a web archive's or a redirect's has. */
export function linksIn(text: string): string[] {
  const apart = text.replace(/([^\s/?=&#])(?=https?:\/\/)/gi, "$1 ");
  return (apart.match(/https?:\/\/\S+/gi) ?? []).map((link) => link.replace(/[,;]+$/, ""));
}

/** A link's VOD now in the library, and the moment to open it at, if its link asks for one it has. */
interface In {
  id: number;
  at?: number;
}

/** What the library says of a file picker that failed with `e`. One file whose
 *  name isn't text, as a Linux disk may hold, and none of those picked come. */
export const pickerFailed = (e: unknown) =>
  /invalid UTF-8/.test(String(e))
    ? "One of those files has letters in its name VODscribe can't read. Rename it, then choose them again."
    : `The file picker didn't open: ${e}. Drop the files here instead.`;

/** `text` as an error names it. */
const short = (text: string) => (text.length > 80 ? text.slice(0, 80) + "…" : text);

export class Adder {
  /** What's waiting to be added or being added, newest first, as the library shows VODs. */
  pending = $state<Pending[]>([]);
  // Also the add's ticket in the app, so it starts somewhere new each launch:
  // a reloaded window's keys don't meet tickets left from before.
  #nextKey = Math.floor(Math.random() * 2 ** 40);
  /** Something is being added: the form waits. */
  adding = $state(false);
  /** What couldn't be added, one line per failure, until it's dismissed or the next add. */
  error = $state<string | null>(null);

  #queue: Promise<void> = Promise.resolve();
  #queued = 0;
  #errors: string[] = [];

  /** Told the id of the first VOD each add brings in, and the moment its link asks for, if it does. */
  #onadded: (id: number, at?: number) => void;
  #pane: Pane;
  /** The toast saying something's being added, while there's one. */
  #saying: number | null = null;

  constructor(
    onadded: (id: number, at?: number) => void = () => {},
    pane: Pane = { hidden: () => false, show: () => {} },
  ) {
    this.#onadded = onadded;
    this.#pane = pane;
  }

  /** Runs `job` after what's queued, collecting its failures with `early` (found before it ran). */
  #enqueue(job: (errors: string[]) => Promise<void>, early: string[] = []): Promise<void> {
    if (this.#queued++ === 0) this.#errors = [];
    this.#errors.push(...early);
    this.adding = true;
    this.error = null;
    if (this.#pane.hidden()) this.#saying = toast.stay("Adding…");
    const done = this.#queue.then(() => job(this.#errors));
    this.#queue = done.finally(() => {
      if (--this.#queued > 0) return;
      this.adding = false;
      this.error = this.#errors.length ? this.#errors.join("\n") : null;
      if (this.#saying !== null) toast.drop(this.#saying);
      this.#saying = null;
      if (this.error && this.#pane.hidden())
        toast.error(this.error, { label: "Show the library", run: this.#pane.show });
    });
    return this.#queue;
  }

  /** Keys of stand-ins canceled: skipped if not started, stopped or ignored if started. */
  #canceled = new Set<number>();

  /** A stand-in for `item`, shown until it's #done or canceled. */
  #standIn(item: string): Pending {
    const p = { key: this.#nextKey++, item, label: labelOf(item) };
    this.#pend([p, ...this.pending]);
    return p;
  }

  /** What's pending is now `pending`, and kept so. */
  #pend(pending: Pending[]) {
    this.pending = pending;
    save(WAITING, JSON.stringify(pending.map((p) => p.item).reverse()));
  }

  #start(p: Pending) {
    this.pending = this.pending.map((q) => (q.key === p.key ? { ...q, started: true } : q));
  }

  #done(p: Pending) {
    this.#pend(this.pending.filter((q) => q.key !== p.key));
    this.#canceled.delete(p.key);
  }

  /**
   * Cancels adding the stand-in `key`: one waiting is skipped; a link being
   * looked up or a file being read is stopped (a site or a drive can take a
   * while, or never answer). One in just before stays, but isn't opened:
   * whoever canceled it has gone on to something else.
   */
  cancel(key: number) {
    this.#canceled.add(key);
    this.#pend(this.pending.filter((p) => p.key !== key));
    void api.cancelAdd(key).catch(() => {});
  }

  /** Adds link `p.label` came from; its VOD, or null if it failed or was canceled (even as it came in).
   *  `named`: one of several added, so its error says which it's of (a file's always does). */
  async #addLink(url: string, p: Pending, failed: string[], named = false): Promise<In | null> {
    if (this.#canceled.has(p.key)) {
      this.#done(p);
      return null;
    }
    this.#start(p);
    const { link, at } = momentOf(url);
    const vod = await api.addVod(link, p.key).then(
      ({ vod }): In => (at !== null && at < (vod.duration || Infinity) ? { id: vod.id, at } : { id: vod.id }),
      (e) => {
        if (!this.#canceled.has(p.key)) failed.push(named ? `${short(p.label)}: ${e}` : String(e));
        return null;
      },
    );
    const canceled = this.#canceled.has(p.key);
    this.#done(p);
    return canceled ? null : vod;
  }

  /** Adds what was pasted, a link or several, and opens the first that's in.
   *  Gives back what's left to add: the text, or of several links those that
   *  failed. */
  async pasted(text: string): Promise<string> {
    const links = linksIn(text);
    if (links.length > 1) return (await this.#all(links)).join(" ");
    return (await this.link(text)) ? "" : text;
  }

  /** Adds a pasted link, and opens it; true if it was added. */
  async link(url: string): Promise<boolean> {
    let vod: In | null = null;
    const p = this.#standIn(url);
    await this.#enqueue(async (errors) => {
      vod = await this.#addLink(url, p, errors);
      if (vod) this.#onadded(vod.id, vod.at);
    });
    return vod !== null;
  }

  /**
   * Adds what was dropped or picked: the links in it, and (only from a real
   * file drop or the file picker, `allowFiles`) the files.
   */
  items(items: string[], allowFiles: boolean) {
    this.#sort(items, allowFiles, true);
  }

  /** Adds what was still waiting as the app quit. None of it is opened: what
   *  was open then is. */
  takeUp() {
    let waiting: unknown;
    try {
      waiting = JSON.parse(load(WAITING) ?? "[]");
    } catch {
      return;
    }
    if (Array.isArray(waiting)) this.#sort(waiting.map(String), true, false);
  }

  #sort(items: string[], allowFiles: boolean, opens: boolean) {
    const links: string[] = [];
    const files: string[] = [];
    const errors: string[] = [];
    for (const item of items.map((i) => i.trim()).filter(Boolean)) {
      const found = linksIn(item);
      if (found.length) links.push(...found);
      else if (allowFiles) files.push(item);
      else errors.push(`“${short(item)}” isn't a link.`);
    }
    if (links.length || files.length || errors.length) void this.#all(links, files, errors, opens);
  }

  /** Adds `links`, then `files`, and opens the first that's in if it `opens`;
   *  `errors` are of what's neither. The links that failed. */
  async #all(links: string[], files: string[] = [], errors: string[] = [], opens = true): Promise<string[]> {
    const linkStandIns = links.map((link) => this.#standIn(link));
    const fileStandIns = files.map((file) => this.#standIn(file));
    const left: string[] = [];
    await this.#enqueue(async (failed) => {
      // The first one added is opened, as soon as it's in.
      let opened = !opens;
      const added = (vod: In | null | undefined) => {
        if (!vod || opened) return;
        opened = true;
        this.#onadded(vod.id, vod.at);
      };
      const several = links.length + files.length > 1;
      for (const [i, link] of links.entries()) {
        // Its own: another add's text that isn't a link is said in `failed` meanwhile.
        const why: string[] = [];
        added(await this.#addLink(link, linkStandIns[i], why, several));
        failed.push(...why);
        if (why.length) left.push(link);
      }
      // A file at a time, so one canceled before its turn is skipped.
      for (const [i, file] of files.entries()) {
        const p = fileStandIns[i];
        if (!this.#canceled.has(p.key)) {
          this.#start(p);
          await api.addFiles([file], p.key).then(
            (r) => {
              if (this.#canceled.has(p.key)) return;
              failed.push(...r.errors);
              added(r.vods[0] && { id: r.vods[0].id });
            },
            (e) => failed.push(String(e)),
          );
        }
        this.#done(p);
      }
    }, errors);
    return left;
  }
}
