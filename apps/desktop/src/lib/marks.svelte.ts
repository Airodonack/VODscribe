// What the transcript view (Transcript.svelte) marks in a VOD's chat, or an
// edit's (its pieces' VODs' chats where they play): the Timeline layers'
// matches (layers.svelte.ts: saved chat searches) and the events turned on
// (events.ts), drawn on the minimap and highlighted in chat. Also the emotes
// the chat writes as words (7TV, BTTV, FFZ), shown as images in chat and in
// the Timeline panel's pills. Made while the view is set up, since it runs
// effects.

import { untrack } from "svelte";
import { api, type ChatLine, type ChatOverview, type Vod, type WordEmote } from "./api";
import { EVENTS, eventColor, eventUsd, type EventKind } from "./events";
import { layers } from "./layers.svelte";
import { settings } from "./appSettings.svelte";

/** What the marks follow: getters, so each effect and derived tracks only
 *  what it reads (an overview refreshed while chat downloads mustn't refetch
 *  the emotes, or restart the layers' searches). */
export interface MarksOf {
  /** Whose chat it is: the VOD, or each VOD an edit's pieces are of. */
  vods: Vod[];
  /** Where VOD `vodId`'s moment `time` shows on the timeline shown (an
   *  edit's: where it first plays), if it does. */
  toTimeline: (vodId: number, time: number) => number | null;
  /** Whether the chat has (or is getting) messages to search. */
  canHaveChat: boolean;
  /** Messages in the chat so far. */
  chatCount: number;
  /** The chat's counts and events (`chat_overview`). */
  overview: ChatOverview | null;
}

interface Match {
  id: string;
  color: string;
  /** The ids of the messages it matched. */
  ids: Set<number>;
}

// While chat arrives, the same layers' searches run at most this often, not on every batch.
const MATCH_EVERY = 5000;

export class Marks {
  #of: MarksOf;

  /** The platform's own emotes used in the VOD's chat, by lowercase name. */
  #chatEmotes = $state(new Map<string, string>());
  /** The words each VOD's emote providers show as emotes in its chat, by exact name, by VOD. */
  #words = $state.raw(new Map<number, Map<string, WordEmote>>());
  /** Each shown layer's matches, and when they were said. */
  layerMatches = $state.raw<(Match & { times: number[] })[]>([]);

  constructor(of: MarksOf) {
    this.#of = of;

    // What's read of the VODs, compared by what it says: news of any VOD
    // makes new objects of them, and asking again for each searched their
    // whole chats.
    const ids = $derived(
      this.#of.vods
        .map((v) => v.id)
        .sort()
        .join(),
    );
    const chats = $derived(
      this.#of.vods
        .map((v) => `${v.id} ${v.platform} ${v.chat}`)
        .sort()
        .join(),
    );

    let emotesOf: string | null = null;
    $effect(() => {
      void chats;
      // Other VODs' emotes go at once; the same VODs' stay until the new list
      // is in, rather than flickering to words.
      if (emotesOf !== ids) {
        emotesOf = ids;
        this.#chatEmotes = new Map();
      }
      const vods = untrack(() => this.#of.vods);
      if (!this.#of.canHaveChat || vods.length === 0) {
        this.#chatEmotes = new Map();
        return;
      }
      let stale = false;
      Promise.all(vods.map((v) => api.chatEmotes(v.id).catch(() => []))).then((lists) => {
        if (!stale) this.#chatEmotes = new Map(lists.flat().map(([n, url]) => [n.toLowerCase(), url]));
      });
      return () => (stale = true);
    });

    // From the providers turned on in Settings (none at first), again when
    // they change. Fetched once a day per channel (the app keeps the list),
    // so this is usually quick; until it's in, those words show as words.
    void settings.load();
    const on = $derived(
      (settings.value?.emote_providers ?? [])
        .filter((p) => p.on)
        .map((p) => p.id)
        .join(),
    );
    // Only the latest lookup's answer counts: toggling quickly sends several,
    // and an older one can finish last.
    let wordsSeq = 0;
    let wordsOf: string | null = null;
    $effect(() => {
      void chats;
      const from = on === "" ? [] : on.split(",");
      const withWords = untrack(() => this.#of.vods).filter((v) => v.platform === "twitch" || v.platform === "kick");
      const key = withWords.map((v) => v.id).join();
      // Other VODs' (other channels') emotes go at once, as above.
      if (wordsOf !== key) {
        wordsOf = key;
        this.#words = new Map();
      }
      const mine = ++wordsSeq;
      if (!this.#of.canHaveChat || withWords.length === 0 || from.length === 0) {
        this.#words = new Map();
        return;
      }
      Promise.all(
        withWords.map((v) =>
          api.chatWordEmotes(v.id, from).catch((e) => {
            console.warn("word emotes:", e);
            return [];
          }),
        ),
      ).then((lists) => {
        if (mine !== wordsSeq) return;
        this.#words = new Map(withWords.map((v, i) => [v.id, new Map(lists[i].map((e) => [e.name, e]))]));
      });
    });

    // Each VOD's shown layers (a layer may be one channel's), searched in its chat.
    const shown = $derived(
      this.#of.vods
        .filter((v) => this.#activeFor(v))
        .map((v) => ({
          vod: v.id,
          layers: layers.shownFor(v).map((l) => ({ id: l.id, color: l.color, terms: l.terms.map((t) => t.text) })),
        }))
        .filter((a) => a.layers.length > 0),
    );
    const search = $derived(JSON.stringify(shown));
    const arriving = $derived(this.#of.vods.some((v) => v.chat === "pending"));
    let seq = 0;
    let matchedAt = 0;
    let matchedOf = "";
    /** What the last search found, by VOD and layer. */
    let last = new Map<string, [number, number][]>();
    $effect(() => {
      void chats;
      const key = search;
      const { chatCount, toTimeline } = this.#of;
      // Asked again with the counts, which an edit's change asks for again:
      // where its matches play moves with its pieces.
      void this.#of.overview;
      const asked = untrack(() => shown);
      if (asked.length === 0 || chatCount === 0) {
        seq++;
        this.layerMatches = [];
        return;
      }
      // A layer no longer shown goes at once.
      const still = new Set(asked.flatMap((a) => a.layers.map((l) => l.id)));
      const had = untrack(() => this.layerMatches);
      if (had.some((m) => !still.has(m.id))) this.layerMatches = had.filter((m) => still.has(m.id));
      const run = () => {
        const mine = ++seq;
        matchedAt = Date.now();
        matchedOf = key;
        Promise.all(
          asked.map((a) =>
            api
              .chatMatches(
                a.vod,
                a.layers.map((l) => l.terms),
              )
              .catch((e) => {
                // What was found of this VOD stays, and the others' are shown.
                console.warn("layers' matches:", e);
                return a.layers.map((l) => last.get(`${a.vod} ${l.id}`) ?? []);
              }),
          ),
        ).then((found) => {
          if (mine !== seq) return;
          last = new Map(asked.flatMap((a, i) => a.layers.map((l, j) => [`${a.vod} ${l.id}`, found[i][j]] as const)));
          // A layer shown for several VODs is one: its matches from each, where they play.
          const merged = new Map<string, Match & { times: number[] }>();
          asked.forEach((a, i) =>
            a.layers.forEach((l, j) => {
              const m = merged.get(l.id) ?? { id: l.id, color: l.color, ids: new Set(), times: [] };
              for (const [id, time] of found[i][j]) {
                const at = toTimeline(a.vod, time);
                if (at === null) continue;
                m.ids.add(id);
                m.times.push(at);
              }
              merged.set(l.id, m);
            }),
          );
          this.layerMatches = [...merged.values()];
        });
      };
      // More of the chat waits its turn; a layer shown, hidden or changed doesn't.
      const wait = arriving && key === matchedOf ? Math.max(0, MATCH_EVERY - (Date.now() - matchedAt)) : 0;
      if (wait === 0) return void run();
      const timer = setTimeout(run, wait);
      return () => clearTimeout(timer);
    });
  }

  /** Emote images by lowercase name, for the Timeline panel's pills: the
   *  platform's own as used in this chat, then the providers'. */
  emotes = $derived.by(() => {
    const out = new Map(this.#chatEmotes);
    for (const words of this.#words.values())
      for (const e of words.values())
        if (!e.overlay && !out.has(e.name.toLowerCase())) out.set(e.name.toLowerCase(), e.url);
    return out;
  });

  #everyWord = $derived(new Map([...this.#words.values()].flatMap((words) => [...words])));

  /** The words shown as emotes in `message`, by exact name: its own channel's, in an edit of several; every
   *  channel's, for a VOD that isn't listed (removed since, or a kept stretch), whose channel's weren't asked for. */
  wordsIn(message: Pick<ChatLine, "vod_id">): Map<string, WordEmote> | undefined {
    const { vods } = this.#of;
    const id = message.vod_id ?? vods[0]?.id;
    return vods.some((v) => v.id === id) ? this.#words.get(id) : this.#everyWord;
  }

  /** Whether `vod` has a chat to mark at all. */
  // A file's chat is one an annotations import brought.
  #activeFor = (vod: Vod) => (vod.platform !== "local" || vod.chat === "done") && vod.chat !== "none";
  #active = $derived.by(() => this.#of.vods.some(this.#activeFor));
  /** The site of the chat's VOD (an edit's first with chat), for what's named or coloured by it. */
  #platform = $derived.by(() => this.#of.vods.find(this.#activeFor)?.platform ?? "local");

  /** The chat's events (the overview has them all, few as they are). */
  #events = $derived.by(() => this.#of.overview?.events ?? []);

  /** How many of each event the chat has. */
  eventCounts = $derived.by(() => {
    const out = new Map<EventKind, number>();
    for (const m of this.#events) if (m.kind !== "message") out.set(m.kind, (out.get(m.kind) ?? 0) + 1);
    return out;
  });

  #eventMatches = $derived.by((): Match[] => {
    if (!this.#active) return [];
    // Each kind once per site: an edit's events are coloured by their VOD's.
    const platforms = [...new Set(this.#events.map((m) => m.platform ?? this.#platform))];
    if (platforms.length === 0) platforms.push(this.#platform);
    return EVENTS.filter((e) => layers.events.includes(e.kind)).flatMap((e) =>
      platforms.map((platform) => ({
        id: `${e.kind} ${platform}`,
        color: eventColor(platform),
        ids: new Set(
          this.#events.filter((m) => m.kind === e.kind && (m.platform ?? this.#platform) === platform).map((m) => m.id),
        ),
      })),
    );
  });
  #all = $derived([...this.#eventMatches, ...this.layerMatches]);

  /** The layers' matches over the VOD, for the minimap. */
  overlays = $derived(this.layerMatches.map((m) => ({ color: m.color, times: m.times })));

  /** The events turned on. */
  #eventsOn = $derived.by(() => {
    if (this.#eventMatches.length === 0) return [];
    const on = new Set(layers.events);
    return this.#events.filter((m) => m.kind !== "message" && on.has(m.kind));
  });

  /** The events turned on, with what each was worth, for the minimap. */
  eventMarks = $derived(
    this.#eventsOn.map((m) => ({ time: m.time, value: eventUsd(m, m.platform ?? this.#platform) })),
  );

  /** What colour the minimap draws them in: their site's, or gray if an edit's are of several. */
  eventMarksColor = $derived.by(() => {
    const sites = new Set(this.#eventsOn.map((m) => m.platform ?? this.#platform));
    return eventColor(sites.size === 1 ? [...sites][0] : "local");
  });

  /** How many messages each shown layer matched, by layer id. */
  counts = $derived(new Map(this.layerMatches.map((m) => [m.id, m.ids.size])));

  /** The color of the first shown event or layer that matched message `id`, if any. */
  highlightOf(id: number): string | null {
    return this.#all.find((m) => m.ids.has(id))?.color ?? null;
  }
}
