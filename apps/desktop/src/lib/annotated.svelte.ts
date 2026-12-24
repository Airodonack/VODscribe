// The open VOD's cast and activity, from an annotations import
// (crates/core annotations.rs), read through `vod_annotations` once per VOD
// and again whenever the app says one was imported (`annotations-imported`),
// whatever started it, or when it's shown again after it was removed.
// The timeline (Scrubber.svelte) draws the activity, the transcript
// (Transcript.svelte) colours its lines by speaker and heads them with the
// cast member's picture, and its header lists the cast.

import { SvelteMap } from "svelte/reactivity";
import { AVATAR_BASE } from "./accounts";
import { api, events, type VodAnnotations } from "./api";
import { settings } from "./appSettings.svelte";
import { cuts } from "./cuts.svelte";

class Annotated {
  /** Each VOD's, once read: null when it has none (or they couldn't be read). */
  #of = new SvelteMap<number, VodAnnotations | null>();
  /** How many imports each VOD has had this run: what's read of it is read again at each. */
  #imports = new SvelteMap<number, number>();
  /** How many times each VOD's have been asked for: only the last answer is kept, whatever order they come in. */
  #reads = new Map<number, number>();
  /** VODs read again the next time they're shown: ones removed since (added back, they may
   *  have none of it) and ones that couldn't be read. */
  #again = new Set<number>();

  #avatarBase = $state<string | null>(null);
  #askedBase = false;

  constructor() {
    void events.annotationsImported((id) => this.imported(id));
    void events.vodRemoved((id) => void this.#again.add(id));
  }

  /**
   * The image server the cast's pictures are asked of; null until the app
   * has said which (it may name its own, for tests), and while the settings
   * aren't read or turn pictures off (Settings › Privacy), when none is asked.
   */
  avatarBase(): string | null {
    if (!this.#askedBase) {
      this.#askedBase = true;
      // Read from a microtask, not while drawing (they change state).
      void Promise.resolve().then(() => settings.load());
      void Promise.resolve()
        .then(() => api.avatarBase())
        .then(
          (base) => (this.#avatarBase = base ?? AVATAR_BASE),
          () => (this.#avatarBase = AVATAR_BASE),
        );
    }
    // The website's stand-in settings say nothing of pictures: they show.
    if (!settings.value || settings.value.load_cast_pictures === false) return null;
    return this.#avatarBase;
  }

  /** VOD `id`'s cast and activity, once read (`load`). */
  of(id: number | null | undefined): VodAnnotations | null {
    return id == null ? null : (this.#of.get(id) ?? null);
  }

  /** Reads VOD `id`'s, the first time (or `#again`): from an effect, not while drawing (it changes state). */
  load(id: number | null | undefined) {
    if (id == null || (this.#of.has(id) && !this.#again.has(id))) return;
    // Asked once: until it's read, it has none.
    this.#of.set(id, null);
    void this.#read(id);
  }

  /** A number that changes when VOD `id` has annotations imported: a view reading its transcript reads it again. */
  imports(id: number | null | undefined): number {
    return id == null ? 0 : (this.#imports.get(id) ?? 0);
  }

  async #read(id: number) {
    const read = (this.#reads.get(id) ?? 0) + 1;
    this.#reads.set(id, read);
    this.#again.delete(id);
    let got: VodAnnotations | null = null;
    let failed = false;
    try {
      got = await api.vodAnnotations(id);
    } catch {
      failed = true;
    }
    if (this.#reads.get(id) !== read) return;
    if (failed) this.#again.add(id);
    this.#of.set(id, got);
  }

  /** VOD `id` has had annotations imported: what's shown of it is read again. */
  imported(id: number) {
    this.#imports.set(id, this.imports(id) + 1);
    void this.#read(id);
    cuts.reload({ kind: "vod", id });
  }
}

export const annotated = new Annotated();
