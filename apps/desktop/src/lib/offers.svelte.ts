// Annotations published for a VOD, offered (AnnotationsOffer.svelte): when
// the app finds some for a VOD just added (crates/core
// `annotations::look_up`), from the gift button in its library row, or from
// "Check for a VODscription" in the row's menu. At every start, and from "Check all
// VODs for VODscriptions" in that menu, the app checks the whole library against
// the file host's list of published annotations (crates/core
// `annotations_filter`): a VOD found shows its gift button, marked when its
// annotations are newer than the ones it brought in. Using them fetches the file and
// imports it, as an annotations file picked would be: the VOD's transcript
// and the marks an import brought are replaced, the user's own marks stay.
// After an add (or a refresh that finds newer ones), what's done goes by
// Settings › Privacy (`use_vodscription`): offered, used with a toast, or
// left for the gift button; the offer's "Don't ask again" keeps the answer.
// One that would replace a transcript made on this computer is offered even
// where they're used unasked: the offer says so, and there's no undo.
// The gift button and the row menu's checks always offer, so whoever asks
// sees what they'd get.

import { SvelteSet } from "svelte/reactivity";
import { api, type AnnotationsOffer, type Vod } from "./api";
import { settings } from "./appSettings.svelte";
import { foundVodscription } from "./asks";
import { removing } from "./removal.svelte";
import { toast } from "./toasts.svelte";

export interface Offered {
  vod: Vod;
  offer: AnnotationsOffer;
  /** Offered because it was just added: it has a "Don't ask again" box. */
  afterAdd: boolean;
  /** Why the file host wasn't asked just now (asking is off, or it failed), when the
   *  offer goes by the last check: the dialog says so. Null when it was asked. */
  unasked: string | null;
}

/** The longest between a double click's two clicks, in milliseconds. */
const DOUBLE_CLICK = 500;

class Offers {
  /** The offer shown, if any. */
  shown = $state<Offered | null>(null);
  /** The VODs whose annotations are being fetched and imported, their offer answered Use. */
  #using = new SvelteSet<number>();
  /** Whether the offer shown is one of them. */
  get busy() {
    return this.shown !== null && this.#using.has(this.shown.vod.id);
  }
  /** The file host being asked, for the gift button. */
  asking = $state(false);
  error = $state<string | null>(null);
  /** When Use put up the warning that a transcript made here goes (`performance.now()`). */
  #warnedAt = -Infinity;
  /** How many times each VOD went from the library (`forget`). */
  #went = new Map<number, number>();

  /** VOD `id` is out of the library: its offer closes, and what's still asked
   *  or fetched for it says nothing if it fails (`#leaves`). */
  forget(id: number) {
    this.#went.set(id, (this.#went.get(id) ?? 0) + 1);
    if (this.shown?.vod.id === id) this.close();
  }

  /** Whether VOD `id` went from the library since this was called, or is being removed: asked later. */
  #leaves(id: number): () => boolean {
    const before = this.#went.get(id);
    return () => removing.has(id) || this.#went.get(id) !== before;
  }

  /** Offers `vod`'s annotations, as last found, unless something else is
   *  offered already. Just added (or refreshed), it goes by the setting:
   *  used with no offer (unless they'd replace a transcript made here), or
   *  not offered (its gift button still offers them). */
  async offer(vod: Vod, afterAdd: boolean, unasked: string | null = null) {
    if (afterAdd) {
      const gone = this.#leaves(vod.id);
      await settings.load();
      const found = foundVodscription(settings.value);
      if (found === "never") return;
      if (found === "always" && (await this.#useUnasked(vod, gone))) return;
    }
    if (this.shown) return;
    const offer = await api.annotationsOffer(vod.id).catch(() => null);
    if (!offer || offer.available !== "available" || this.shown) return;
    this.#show({ vod, offer, afterAdd, unasked });
  }

  /** VODs whose annotations are being used unasked, so a second word of the
   *  same (an add, then a refresh) doesn't fetch them twice. */
  #usingUnasked = new Set<number>();

  /** Uses `vod`'s annotations with no offer ("Use it" in Settings › Privacy),
   *  unless it has the latest already, and says so in a toast naming it. No
   *  undo: an import forgets the VOD's history (the app's annotations.rs).
   *  False when they'd replace a transcript made here: that's for an offer. */
  async #useUnasked(vod: Vod, gone: () => boolean): Promise<boolean> {
    if (this.#usingUnasked.has(vod.id)) return true;
    this.#usingUnasked.add(vod.id);
    try {
      const offer = await api.annotationsOffer(vod.id);
      if (offer.available !== "available" || offer.up_to_date) return true;
      if (offer.local_transcript) return false;
      await api.fetchAnnotations(vod.id);
      toast.show(`Found a VODscription for “${vod.title}”, and used it.`);
    } catch (e) {
      if (!gone()) toast.error(`Couldn't use the VODscription for “${vod.title}”. ${String(e)}`);
    } finally {
      this.#usingUnasked.delete(vod.id);
    }
    return true;
  }

  #show(offered: Offered) {
    this.error = null;
    this.#warnedAt = -Infinity;
    this.shown = offered;
  }

  /** The gift button: asks the file host first (when the user lets the app ask),
   *  so "the latest already" is what the host says now, then offers them. */
  async gift(vod: Vod) {
    if (this.shown || this.asking) return;
    this.asking = true;
    try {
      const { asked, offer } = await api.checkAnnotations(vod.id);
      if (this.shown) return;
      if (!asked)
        return await this.offer(
          vod,
          false,
          "VODscribe didn't ask the file host again: that's turned off in Settings › Privacy.",
        );
      if (offer.available !== "available") toast.show("There's no VODscription for this VOD any more.");
      else this.#show({ vod, offer, afterAdd: false, unasked: null });
    } catch (e) {
      await this.offer(vod, false, String(e));
    } finally {
      this.asking = false;
    }
  }

  /** Checks the whole library (the row menu's "Check all VODs for VODscriptions"), and says what's found. */
  async checkLibrary() {
    try {
      const { asked, found, newer } = await api.checkLibraryAnnotations();
      if (!asked) return toast.show("VODscription annotations are turned off in Settings › Privacy.");
      const parts = [found.length && offered("", found.length), newer.length && offered("newer ", newer.length)].filter(
        Boolean,
      );
      toast.show(
        parts.length
          ? `Found ${parts.join(" and ")}: use the gift button in the library.`
          : "No new VODscriptions for the VODs in your library.",
      );
    } catch (e) {
      toast.error(String(e));
    }
  }

  /** The VODs their row's menu is asking the file host about (`check`): their rows say so. */
  checking = new SvelteSet<number>();

  /** Asks the file host again about `vod` (its row's menu), and offers what's found. */
  async check(vod: Vod) {
    if (this.checking.has(vod.id)) return;
    this.checking.add(vod.id);
    const gone = this.#leaves(vod.id);
    try {
      const { asked, can_have, offer } = await api.checkAnnotations(vod.id);
      if (!can_have) toast.show("VODscription is only for Twitch, YouTube and Kick VODs.");
      else if (!asked) toast.show("VODscription annotations are turned off in Settings › Privacy.");
      else if (offer.available !== "available") toast.show("There's no VODscription for this VOD yet.");
      else await this.offer(vod, false);
    } catch (e) {
      if (!gone()) toast.error(String(e));
    } finally {
      this.checking.delete(vod.id);
    }
  }

  /** The offer whose Use was kept ("Don't ask again" ticked): closing it after doesn't keep Not now. */
  #kept: Offered | null = null;

  /** Use, and with `hide` ("Don't ask again" ticked) use them unasked after an add from now on. */
  async use(hide = false) {
    // The second click of a double click that put up the warning isn't an answer to it.
    if (performance.now() - this.#warnedAt < DOUBLE_CLICK) return;
    const shown = this.shown;
    if (!shown || this.busy) return;
    if (hide && shown.afterAdd) {
      this.#kept = shown;
      void this.#keep("always");
    }
    this.#using.add(shown.vod.id);
    const gone = this.#leaves(shown.vod.id);
    this.error = null;
    try {
      // Transcribed here since it was offered: the offer says now what goes, and Use is asked again.
      const now = await api.annotationsOffer(shown.vod.id);
      if (now.local_transcript && !shown.offer.local_transcript) {
        // Closed meanwhile: there's no offer left to say it.
        if (this.shown !== shown)
          return toast.show(`“${shown.vod.title}” was transcribed meanwhile, so its VODscription wasn't used.`);
        shown.offer = now;
        this.#warnedAt = performance.now();
        return;
      }
      // The page reads it again on the app's word (`annotations-imported`).
      await api.fetchAnnotations(shown.vod.id);
      if (this.shown?.vod.id === shown.vod.id) this.shown = null;
      toast.show(`“${shown.vod.title}” has its VODscription now.`);
    } catch (e) {
      // Its VOD taken out of the library meanwhile: there's nothing to say.
      if (gone()) return;
      // Closed meanwhile: said in a toast instead.
      if (this.shown?.vod.id === shown.vod.id) this.error = String(e);
      else toast.error(`Couldn't use the VODscription for “${shown.vod.title}”. ${String(e)}`);
    } finally {
      this.#using.delete(shown.vod.id);
    }
  }

  /** "Don't ask again", answered: VODs added from now on get theirs used
   *  ("always") or aren't offered them ("never"). Either way the app still
   *  looks them up (`ask_for_annotations`), for the gift button. */
  async #keep(answer: "always" | "never") {
    await settings.update({ use_vodscription: answer });
  }

  /** Closes it (Not now, Escape, the close button), and with `hide` ("Don't
   *  ask again" ticked) stops offering after an add, unless its Use was kept;
   *  one being fetched carries on, and says when it's done. */
  close(hide = false) {
    if (hide && this.shown?.afterAdd && this.#kept !== this.shown) void this.#keep("never");
    this.shown = null;
    this.error = null;
  }
}

/** "a VODscription for 1 VOD", "newer VODscriptions for 3 VODs": what the library check found. */
const offered = (kind: string, n: number) =>
  n === 1 ? `a ${kind}VODscription for 1 VOD` : `${kind}VODscriptions for ${n} VODs`;

export const offers = new Offers();
