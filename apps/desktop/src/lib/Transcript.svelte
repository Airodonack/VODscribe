<script lang="ts">
  import { flushSync, untrack } from "svelte";
  import { SvelteMap, SvelteSet } from "svelte/reactivity";
  import {
    api,
    events,
    type ChatOverview,
    type ChatWindow,
    type EditStretches,
    type Line,
    type Mark,
    type SearchHit,
    type Status,
    type Stretch,
    type Vod,
  } from "./api";
  import ChatMessage from "./ChatMessage.svelte";
  import Minimap from "./Minimap.svelte";
  import TranscriptHead, { type PaneTabs } from "./TranscriptHead.svelte";
  import { layers } from "./layers.svelte";
  import { followTarget, thirdDown } from "./follow";
  import { glides } from "./glide";
  import { Marks } from "./marks.svelte";
  import { lessMotion } from "./motion";
  import { firstPlays, playedLength, playedSpans, playsSame } from "./media";
  import { formatTime } from "./platform";
  import { pressToDrag } from "./pressToDrag";
  import {
    CHAT_BINS,
    CHAT_OPEN,
    CHAT_SHOWN,
    HEAD_HEIGHT,
    buildRows,
    linesFrom,
    linesSpan,
    messagesIn,
    nearestLine,
    rowAgain,
    shownTo,
    type Row,
  } from "./rows";
  import { speechModel } from "./speechModel.svelte";
  import {
    KEEPS_TRYING,
    editGaps,
    editUntouched,
    editWithoutLines,
    lineStep,
    partToCome,
    refusedBy,
    requestSays,
    shownGaps,
    waitsForSite,
    type Gap,
  } from "./stretches";
  import TranscribeFrom from "./TranscribeFrom.svelte";
  import { cuts } from "./cuts.svelte";
  import { edits } from "./edits.svelte";
  import { ffmpeg } from "./ffmpeg.svelte";
  import { nav } from "./nav.svelte";
  import { load, save } from "./stored";
  import { tabToView } from "./tabToView";
  import { toast } from "./toasts.svelte";
  import { transcriptReads } from "./transcriptReads";
  import Icon from "./Icon.svelte";
  import { annotated } from "./annotated.svelte";
  import { castIndex, isVoice, speakerColor } from "./annotated";
  import { GROUP_HEAD_HEIGHT, anyoneNamed, groupHeads, type GroupHead } from "./transcriptGroups";
  import { groupSpans, pinnedAt, reserveAt, type Divider } from "./pinned";
  import { showCard } from "./streamers.svelte";
  import { speakerName } from "./castNames";
  import CastDisc from "./CastDisc.svelte";

  // A VOD's transcript, or (`edit`) the open edit's: its pieces' lines
  // where they play, on its timeline, with their VODs' chat. A click on a line
  // plays from it; dragging across lines selects them: a VOD's to cut
  // around (Split), an edit's to take out (Delete). The line at the
  // playhead is kept in view, playing or not, until the reader scrolls away.
  // It reads as a chat window: a speaker's lines one after another sit under
  // one head with their name (transcriptGroups.ts), and each chapter's start
  // has a divider with its title. While a chapter's or a speaker's lines are
  // at the top, their heading stays pinned there (pinned.ts).
  let {
    vod = null,
    edit = null,
    vods = new Map(),
    reveal = null,
    onrevealed,
    tabs = null,
    onplay,
  }: {
    vod?: Vod | null;
    edit?: number | null;
    /** The library's VODs, for an edit's: whose chat it has. */
    vods?: Map<number, Vod>;
    /** A search match to scroll to and light for a moment (a double-click on it, App.svelte). */
    reveal?: SearchHit | null;
    /** `reveal` taken in hand: it isn't shown again. */
    onrevealed?: () => void;
    /** The switch between the transcript and the chapters and highlights,
     *  on a window too narrow for their column (App.svelte); the heading
     *  stays over the pane while it's open. */
    tabs?: PaneTabs | null;
    onplay: (time: number) => void;
  } = $props();

  // An edit's VODs, the one with most time in it first (the Timeline panel's).
  let editVods = $derived.by(() => {
    if (edit === null) return [];
    const time = new Map<number, number>();
    for (const p of edits.pieces) {
      time.set(p.vod_id, (time.get(p.vod_id) ?? 0) + playedLength(p));
    }
    return [...time.entries()].sort((a, b) => b[1] - a[1]).flatMap(([id]) => (vods.get(id) ? [vods.get(id)!] : []));
  });
  let chatVods = $derived(vod ? [vod] : editVods);

  /** Where VOD `vodId`'s moment `time` shows here: on a VOD, itself; on an
   *  edit, where it first plays, if it does. */
  const toTimeline = (vodId: number, time: number) => (edit === null ? time : plays(vodId, time));
  const plays = $derived(firstPlays(edits.pieces));

  let lines = $state.raw<Line[]>([]);
  // Who's who, from an annotations import: the speakers' colours.
  $effect(() => annotated.load(vod?.id));
  let cast = $derived(vod ? (annotated.of(vod.id)?.cast ?? []) : []);
  // What of the VOD is transcribed, and asked to be (stretches.ts).
  let stretches = $state.raw<Stretch[]>([]);
  // An edit's: of each of its VODs, and whose each request is.
  let parts = $state.raw<EditStretches[]>([]);
  // The lines couldn't be read (over them), and whether that was all of them.
  let error = $state<string | null>(null);
  let wholeFailed = false;
  // Whether the lines and stretches have been read once: until then nothing
  // is known of what's transcribed, so neither the parts not transcribed nor
  // the empty state show (they did for a frame or two, the whole VOD "not
  // transcribed", before its lines replaced them).
  let read = $state(false);

  // Everything is read again when the VOD changes, and when what's asked of it
  // does (a request made, started, ended); while a stretch is transcribed,
  // its lines are read again as they come (below).
  // What chat is of: the VOD, or the edit as it is (its pieces place it).
  let vodId = $derived(vod?.id ?? -1);
  let asked = $derived(vod ? `${vod.status} ${vod.stretch} ${vod.transcribed} ${vod.waiting}` : null);
  // The request running (App.svelte keeps the VOD's status and progress as
  // its events come), and how far, in steps: each reads its lines.
  let running = $derived(vod?.status === "transcribing" ? vod.stretch : null);
  let step = $derived(running !== null ? lineStep(vod!.progress) : null);
  // What places an edit's lines and chat: its pieces, as its last change left
  // them, null until they're read. Its lines are asked for again with them, and
  // at each change to a VOD it uses; not at its own news, which a chapter or a
  // highlight put in it brings too.
  let placed = $derived(edit !== null && (edits.pieces.length || edits.open?.pieces === 0) ? edits.pieces : null);
  // An edit's VODs may be out of the library's list, so none here has their
  // state: their progress itself says when to read again (`heard`), and how
  // far each request is (`live`, by its id).
  let heard = $state(0);
  let live = $state.raw(new Map<number, { status: Status; progress: number }>());
  $effect(() => {
    if (edit === null) return;
    const plays = (id: number) => edits.pieces.some((p) => p.vod_id === id);
    // As a VOD's lines are: again at each step of a stretch.
    const steps = new Map<number, string>();
    const news = events.vodProgress((id, stretch, status, progress) => {
      if (!plays(id)) return;
      live = new Map(live).set(stretch, { status, progress });
      const step = status === "transcribing" ? `${status} ${lineStep(progress)}` : status;
      if (steps.get(stretch) === step) return;
      steps.set(stretch, step);
      heard++;
    });
    return () => void news.then((stop) => stop());
  });
  let duration = $derived(edit !== null ? edits.length : (vod?.duration ?? 0));
  // One read at a time, the latest asked counting (transcriptReads.ts), so a
  // slow older read can't land over the lines a newer one brought.
  const reads = transcriptReads({
    lines: () => lines,
    show: (r, whole) => {
      // Lines come above what's being read too: the first of a stretch being transcribed, a piece put in an edit.
      keepPlace(() => {
        lines = r.lines;
        if (r.stretches) stretches = r.stretches;
        if (r.parts) parts = r.parts;
        // A stretch's read that failed is put right by the next one.
        if (whole || !wholeFailed) error = null;
        if (whole) {
          wholeFailed = false;
          read = true;
        }
      });
    },
    failed: (e, whole) => {
      keepPlace(() => (error = String(e)));
      if (whole) wholeFailed = read = true;
    },
  });
  $effect(() => {
    const id = vodId;
    void asked;
    if (edit !== null) {
      if (!placed) return;
      void edits.vodNews;
    }
    // Annotations imported bring a transcript of their own.
    void annotated.imports(vod?.id);
    void heard;
    const of = edit;
    reads.whole(async () => {
      if (of !== null) {
        const [lines, parts] = await Promise.all([api.editLines(of), api.editStretches(of)]);
        return { lines, parts };
      }
      const [l, s] = await Promise.all([api.transcript(id), api.transcriptStretches(id)]);
      return { lines: l, stretches: s };
    });
  });

  // A stretch being transcribed replaces the lines in its range as it goes
  // (crates/core `replace_segments`): those are read again, and put in place
  // of what was there, so a stretch in the middle doesn't mean reading all;
  // and the stretches, so its row of what's still to come moves on below them.
  $effect(() => {
    const id = running;
    void step;
    if (id === null) return;
    untrack(() => {
      const stretch = stretches.find((s) => s.id === id);
      // Not read yet: everything is being read, it with it.
      if (!stretch) return;
      const of = vodId;
      const { start, end } = stretch;
      reads.range(start, end, async () => {
        const [l, s] = await Promise.all([api.transcriptRange(of, start, end), api.transcriptStretches(of)]);
        return { lines: l, stretches: s };
      });
    });
  });

  // The parts not transcribed, each with the request that will transcribe it,
  // if any: rows of their own among the lines, even with none yet (a part
  // transcribed that was silence). Before anything is transcribed or asked
  // for, the empty state says so instead (stretches.ts `shownGaps`).
  // An edit's are those of what it plays, on its timeline.
  let played = $derived(
    edit === null
      ? []
      : edits.pieces.flatMap(({ vod_id, start, end, hole }) =>
          playedSpans(start, end).map(([start, end]) => ({ vod_id, start, end, hole })),
        ),
  );
  let editRest = $derived(read ? editGaps(played, parts) : []);
  let untouched = $derived(lines.length === 0 && editUntouched(played, parts, editRest));
  let gaps = $derived.by(() => {
    if (!vod) return untouched ? [] : editRest;
    return read ? shownGaps(stretches, vod.duration, vod.transcribed, lines.length) : [];
  });

  /** Asks for `start` to `end` (null: the end) to be transcribed. */
  function transcribe(start: number, end: number | null) {
    if (!vod) return;
    const { id } = vod;
    speechModel.whenReady(() => api.transcribeStretch(id, start, end)).catch((e) => toast.error(String(e)));
  }

  /** Asks, from the edit, for what it plays to be transcribed: all of it, or gap `gap`'s part; a request of
   *  its own there that was paused or failed goes on. */
  function transcribeEdit(gap?: Gap) {
    if (edit === null) return;
    const id = edit;
    speechModel.whenReady(() => api.transcribeEdit(id, gap?.of)).catch((e) => (error = String(e)));
  }

  // "Transcribe from here": how much from the playhead, from the player
  // bar's menu (TranscribeFrom.svelte), from where it was when opened.
  let fromButton = $state<HTMLElement>();
  let fromMenu = $state(false);
  let fromHere = $state(0);
  function transcribeFromHere() {
    fromHere = mine ? cuts.now : 0;
    fromMenu = !fromMenu;
  }

  /** Stops request `id`, keeping the lines it has written. */
  function stop(id: number) {
    api.cancelStretch(id).catch((e) => toast.error(String(e)));
  }

  speechModel.start();
  /** Request `request` as it is now: the VOD's own events have the latest of the one it shows, and an edit's (`live`)
   *  of what it plays, only while it's still at what its progress was of. */
  function latest(request: Stretch) {
    if (vod?.stretch === request.id) return vod;
    const news = live.get(request.id);
    return news?.status === request.status ? { ...request, ...news } : request;
  }
  /** Request `request`'s state, as far as it's got. */
  function requestLabel(request: Stretch): string {
    const now = latest(request);
    if (partToCome(request, now) && ffmpeg.said) return ffmpeg.said;
    const label = requestSays(now, vod, speechModel.wait(now));
    const busy = now.status === "downloading" || now.status === "transcribing";
    return busy ? `${label} ${Math.round(now.progress * 100)}%` : label;
  }
  /** What request `request`'s row says, pointed at: why it failed, or that its site is out of reach. */
  function requestWhy(request: Stretch): string | undefined {
    if (request.status === "error") return request.error ?? undefined;
    return waitsForSite(vod?.stretch === request.id ? vod : request) ? KEEPS_TRYING : undefined;
  }
  /** Goes on with the requests that failed or are paused, as the VOD's row does. */
  function goOn(status: "error" | "paused") {
    if (!vod) return;
    const { id } = vod;
    speechModel
      .whenReady(() => (status === "error" ? api.retryVod(id) : api.resumeVod(id)))
      .catch((e) => toast.error(String(e)));
  }
  /** Has the processor do what the graphics card didn't take of `request`'s VOD. */
  function useProcessor(request: Stretch) {
    api.useProcessor(request.vod_id).catch((e) => toast.error(String(e)));
  }
  // What it would download first, for the button to say.
  const anyRefused = $derived(gaps.some((g) => g.request?.status === "paused" && refusedBy(g.request) !== null));
  $effect(() => {
    if (anyRefused) speechModel.readLeft();
  });
  // The stretch being transcribed, for the header.
  let runningStretch = $derived(stretches.find((s) => s.id === running) ?? null);

  // Chat, beside the transcript and collapsible (remembered across VODs and
  // launches). A busy VOD's is a hundred thousand messages and more, so the
  // view never holds it all: it asks for the counts and events it draws on the
  // minimap (`overview`), and for each row it shows, that row's first messages
  // (`windows`). Both catch up as a fetch saves more.
  let chatError = $state<string | null>(null);
  let chatProgress = $state<number | null>(null);
  let chatOpen = $state(load(CHAT_OPEN) !== "false");
  // The chat as a whole (counts and events), when it's been asked for.
  let overview = $state.raw<ChatOverview | null>(null);
  // The length its histogram's bins divide.
  let overviewDuration = 0;
  /** The timeline they were last asked for over. */
  let overviewAsked = -1;
  // An edit's chat is its pieces' VODs' where they play: shown once there's some.
  // A file's chat is one an annotations import brought.
  let hasChat = $derived(vod ? vod.platform !== "local" || vod.chat === "done" : (overview?.count ?? 0) > 0);
  // A VOD without a chat replay (a video that wasn't a livestream, say): its
  // toggle is grayed out and the column stays shut. A fetch that stopped
  // partway (failed) keeps what it fetched, shown like the rest until Try
  // again brings the others.
  let chatStatus = $derived(vod ? vod.chat : "done");
  let noChat = $derived(chatStatus === "none");
  let showChat = $derived(hasChat && chatOpen && !noChat);
  let canHaveChat = $derived(!vod || (hasChat && !noChat));

  let root: HTMLDivElement;

  // Makes `change`, which may change the rows and any one's height (lines
  // come, chat shown or hidden, the view made narrower, rows measured),
  // keeping the row at the top of the view where it was, or the moment there
  // if the row is gone: what's being read stays put (WebKit has no scroll
  // anchoring of its own). Just after a seek, the moment sought stays
  // centered instead.
  function keepPlace(change: () => void) {
    // (An answer come late: the next VOD's transcript has the view now.)
    if (closed) return;
    // A pixel's leeway: scroll positions are rounded, so the row at the top
    // can otherwise read as the one ending just above it.
    const y = viewY();
    const index = rowAtY(y + 1);
    const within = y - offsets[index];
    const row = rows[index];
    const time = timeAtY(y);
    keeping = true;
    try {
      flushSync(change);
    } finally {
      keeping = false;
    }
    if (aimed()) place();
    else if (scroller && row && rows.length) {
      const now = rowAgain(rows, row, index);
      const top = listTop + (now >= 0 ? offsets[now] + within : yAtTime(time)) - headHeight;
      // Only if it moves: a glide goes on otherwise. One that can't, ends where it was going.
      if (hidden() || Math.abs(top - scroller.scrollTop) >= 1) {
        if (following && nowRow >= 0 && glide.to() !== null) glide.put(restFor(nowRow));
        else put(top);
      }
    }
    keepUp();
    caughtUp();
  }
  /** While `keepPlace` changes the rows, before it has put the view back: what follows the playhead waits for it. */
  let keeping = false;
  let closed = false;
  $effect(() => () => void (closed = true));

  function toggleChat() {
    keepPlace(() => (chatOpen = !chatOpen));
    save(CHAT_OPEN, String(chatOpen));
  }

  // The rows: each line with its chat, and minutes of chat where there's no line (rows.ts).
  // None until the lines are read: a VOD's minutes of chat stood in for its
  // lines meanwhile, every one of them asked for its chat.
  let rows = $derived(read ? buildRows(lines, duration, showChat, gaps) : []);

  // Whether the marks open (cuts.svelte.ts) are this VOD's or edit's: then
  // so are the playhead and the moment pointed at on the timeline there.
  const mine = $derived(vod ? cuts.vodId === vod.id : cuts.doc?.kind === "edit" && cuts.doc.id === edit);
  // Its chapters and highlights, the hidden ones too: the Timeline panel counts them, and shows them again.
  const titled = $derived(mine ? cuts.all.filter((m) => m.kind !== "cut") : []);

  // Each chapter's title (cuts.svelte.ts) as a divider over the row that
  // starts nearest its start: a line's, or a part not transcribed.
  const heads = $derived.by(() => {
    const out = new Map<string, Mark[]>();
    if (!mine) return out;
    const anchors = rows.filter((row) => row.line || row.gap).map((row) => ({ start: row.from, key: row.key }));
    if (!anchors.length) return out;
    for (const chapter of cuts.chapters) {
      const key = anchors[nearestLine(anchors, chapter.start)].key;
      out.set(key, [...(out.get(key) ?? []), chapter]);
    }
    return out;
  });

  // The head over each row that starts a group of one speaker's lines (by
  // place in `rows`): a group ends at a chapter's divider, so they agree.
  // A cast member's alias is them, grouped by their name, so one person reads
  // as one; a name not in the cast as the line has it. The head reads their
  // display name (castNames.ts): the character first, the streamer in parentheses where one plays them.
  // Where anyone is named, lines no one is named for are grouped under "Unknown", so they never read as
  // the speaker's before them; where no one is, there are no heads at all.
  const named = $derived(anyoneNamed(rows.map((row) => row.line)));
  const speakerHeads = $derived(
    groupHeads(
      rows.map((row) => ({ line: row.line, divided: heads.has(row.key) })),
      (name) => cast[castIndex(cast, name)]?.name ?? name,
      named,
    ),
  );

  // Only the rows in and near the view are laid out; empty space of the right
  // height stands in for the rest, so a long VOD with a busy chat opens, toggles
  // chat and jumps around at once, however far it goes. Each row's height is
  // measured the first time it's laid out and kept for the session (per row,
  // and per whether chat is shown, since that lays rows out differently); until
  // then it's estimated from its text and how many messages it shows.
  const measured = new Map<string, number>();
  let measuredGen = $state(0);
  /** Each row's key for its measured height, made once per set of rows. */
  let heightKeys = $derived(rows.map((row) => `${showChat ? "chat" : "text"}|${row.key}`));
  // How wide the lines are, for the heights guessed.
  let width = $state(0);
  $effect(() => {
    width = root.clientWidth;
    const ro = new ResizeObserver(() => {
      if (hidden()) return;
      const now = root.clientWidth;
      if (now !== width) keepPlace(() => (width = now));
    });
    ro.observe(root);
    return () => ro.disconnect();
  });
  function estimate(row: Row, index: number): number {
    const textWidth = Math.max(160, (showChat ? width * 0.6 : width) - 110);
    const head = (heads.get(row.key)?.length ?? 0) * HEAD_HEIGHT + (speakerHeads[index] ? GROUP_HEAD_HEIGHT : 0);
    // A gap's row says what it is in about this many characters.
    const chars = row.line ? row.line.text.length : row.gap ? 60 : 0;
    const text = chars ? head + 10 + 22.5 * Math.max(1, Math.ceil((chars * 7.8) / textWidth)) : 0;
    if (!showChat) return text;
    const win = windows.get(row.key);
    // Before its chat is fetched, a row is guessed to hold as many messages as
    // the chat's counts say it has (a couple, before they're read).
    const total = win
      ? win.total
      : overview
        ? Math.round(messagesIn(overview.histogram, overviewDuration, row.from, row.to))
        : 2;
    const shown = win ? win.messages.length : Math.min(total, limitOf(row));
    if (!row.line && !row.gap && !total) return 0;
    const chat = shown * 21 + (total > shown ? 22 : 0) + (shown ? 4 : 0);
    return Math.max(text, chat);
  }
  /** Where each row starts in the list, and (last) where it ends. */
  let offsets = $derived.by(() => {
    void measuredGen;
    void windows;
    const out = new Float64Array(rows.length + 1);
    const keys = heightKeys;
    rows.forEach((row, i) => (out[i + 1] = out[i] + (measured.get(keys[i]) ?? estimate(row, i))));
    return out;
  });
  /** The last row whose `at(i)` is at most `x`, or the first row (rows are in order). */
  function lastRowAtOrBefore(at: (i: number) => number, x: number): number {
    let lo = 0;
    let hi = rows.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (at(mid) <= x) lo = mid;
      else hi = mid - 1;
    }
    return Math.max(0, lo);
  }
  /** The row at `y` in the list (clamped). */
  const rowAtY = (y: number) => lastRowAtOrBefore((i) => offsets[i], y);

  // The scroller's position, and where the list starts in it (below the header).
  let scrollTop = $state(0);
  let listTop = $state(0);
  let topPad = $state<HTMLElement>();
  let wasHidden = false;
  /** Whether the transcript is hidden: the chapters and highlights in its
   *  place, or the player alone in a short window. It has no size then and
   *  its scroll goes to the top, which isn't the reader's doing: `scrollTop`
   *  stays where it was, and found shown again (its size changes, seen just
   *  before it's painted), it's put back there. */
  function hidden(): boolean {
    const now = !root.getClientRects().length;
    if (wasHidden && !now) {
      wasHidden = false;
      glide.put(scrollTop);
      readView();
    }
    return (wasHidden = now);
  }
  /** Puts the view at `top` at once, or hidden, as soon as it's shown. */
  function put(top: number) {
    if (hidden()) scrollTop = top;
    else glide.put(top);
  }
  // The switch over the transcript: where the view is, read before the pane
  // takes its place, and put back as soon as it's shown again.
  $effect.pre(() => {
    void tabs?.open;
    if (root) untrack(readView);
  });
  $effect(() => {
    void tabs?.open;
    untrack(hidden);
  });
  /** Reads where the view is now. */
  function readView() {
    const s = scroller;
    if (!s || hidden()) return;
    scrollTop = s.scrollTop;
    if (topPad) listTop = topPad.getBoundingClientRect().top - s.getBoundingClientRect().top + s.scrollTop;
  }
  /** The top of the view, in the list: just below the header, which stays at the top. */
  const viewY = () => (hidden() ? scrollTop : (scroller?.scrollTop ?? 0)) + headHeight - listTop;
  // Laid out: what's in view and this much either side, so scrolling finds rows ready.
  const AROUND = 1000;
  let range = $derived.by((): [number, number] => {
    const top = scrollTop + headHeight - listTop;
    const from = rowAtY(top - AROUND);
    const to = Math.min(rows.length, rowAtY(top + railHeight + AROUND) + 1);
    return [from, Math.max(from, to)];
  });

  // The headings pinned at the top of the view (pinned.ts): the chapter and
  // the speaker whose lines are there, once their own heading is above it.
  // Only the rows near the view are laid out, so they're drawn over the list
  // (`.pinned`) from where the rows are, not by the headings sticking.

  // How tall each row's dividers and head are, as laid out (`remeasure`);
  // those not laid out yet as the last that was (a title or a name that
  // wraps in a narrow pane is taller).
  const headHeights = new Map<string, { divider: number; speaker: number }>();
  let headsGen = $state(0);
  let dividerHeight = HEAD_HEIGHT;
  let speakerHeight = GROUP_HEAD_HEIGHT;
  const dividers = $derived.by(() => {
    void headsGen;
    return rows.flatMap((row, i): Divider[] => {
      const count = heads.get(row.key)?.length ?? 0;
      return count ? [{ row: i, height: headHeights.get(row.key)?.divider || dividerHeight * count }] : [];
    });
  });
  const spans = $derived(
    groupSpans(
      speakerHeads,
      rows.map((row) => !!row.line && (named || !!row.line.speaker?.trim())),
    ),
  );
  const groups = $derived.by(() => {
    void headsGen;
    return spans.map((span) => ({ ...span, height: headHeights.get(rows[span.row].key)?.speaker || speakerHeight }));
  });
  const pinned = $derived.by(() => pinnedAt(offsets, dividers, groups, scrollTop + headHeight - listTop));
  const pinnedChapters = $derived(pinned.chapter >= 0 ? (heads.get(rows[dividers[pinned.chapter].row].key) ?? []) : []);
  const pinnedGroup = $derived(pinned.group >= 0 ? speakerHeads[groups[pinned.group].row] : null);
  /** How much of the view's top the pinned headings cover with row `i` at the top. */
  const reserve = (i: number) => reserveAt(i, dividers, groups);
  /** Notes how tall the dividers and head over row `el` (row `index`) are, as laid out. */
  function measureHeads(el: HTMLElement, index: number) {
    let divider = 0;
    for (const d of el.querySelectorAll<HTMLElement>(":scope > .chapter-head"))
      divider += d.getBoundingClientRect().height + parseFloat(getComputedStyle(d).marginTop);
    const speaker = el.querySelector<HTMLElement>(":scope > .group-head")?.getBoundingClientRect().height ?? 0;
    if (!divider && !speaker) return;
    const key = rows[index].key;
    const was = headHeights.get(key);
    if (was?.divider === divider && was?.speaker === speaker) return;
    headHeights.set(key, { divider, speaker });
    if (divider) dividerHeight = divider / (heads.get(key)?.length || 1);
    if (speaker) speakerHeight = speaker;
    headsGen++;
  }

  /** Scrolls row `i` to the top of the view, below what's pinned with it there. */
  function toRow(i: number) {
    if (!scroller || i < 0 || i >= rows.length) return;
    aim = null;
    glide.put(listTop + offsets[i] - headHeight - reserve(i));
  }

  // A line focused from the keyboard is scrolled clear of the header and the
  // headings pinned under it, as are the rows brought into view below.
  $effect(() => {
    const s = scroller;
    if (!s) return;
    void headsGen;
    const most = (dividers.length ? dividerHeight : 0) + (groups.length ? speakerHeight : 0);
    s.style.scrollPaddingTop = `${headHeight + most}px`;
    return () => void (s.style.scrollPaddingTop = "");
  });

  // Measures rows as they're laid out or change size: one above the view may
  // turn out taller or shorter than thought (`keepPlace`).
  let resizes: ResizeObserver | undefined;
  function remeasure(entries: ResizeObserverEntry[]) {
    let changed = false;
    for (const entry of entries) {
      const el = entry.target as HTMLElement;
      const index = Number(el.dataset.index);
      const row = rows[index];
      // Hidden (the pane in the transcript's place), a row has no height of
      // its own: kept as it was, rather than every row laid out as 0 px
      // tall, all of them then laid out, and measured again on the way back.
      if (!row || !el.isConnected || !el.getClientRects().length) continue;
      measureHeads(el, index);
      const key = heightKeys[index];
      const before = measured.get(key) ?? estimate(row, index);
      // As laid out, to the fraction: rows a fraction of a pixel taller than
      // whole pixels would put each next row that much further from where
      // the list thinks, and the pinned headings would be pushed out early.
      const height = entry.borderBoxSize?.[0]?.blockSize ?? el.getBoundingClientRect().height;
      if (height === before) continue;
      measured.set(key, height);
      changed = true;
    }
    // Rows laid out at the height they were thought to be change nothing, but
    // just after a seek, the one sought may be among them.
    if (!changed) {
      if (aimed()) place();
      caughtUp();
      return;
    }
    keepPlace(() => measuredGen++);
  }
  /** Where the view is, now: measuring runs after the frame's scroll
   *  events, just before it's painted, so a move it makes would otherwise
   *  reach what's drawn from it (the pinned headings, the rows laid out) a
   *  frame late, drawn for the old place over the rows at the new one. */
  function caughtUp() {
    const s = scroller;
    if (s && !hidden() && s.scrollTop !== scrollTop) flushSync(() => (scrollTop = s.scrollTop));
  }
  function measure(node: HTMLElement) {
    resizes ??= new ResizeObserver(remeasure);
    resizes.observe(node);
    return { destroy: () => resizes?.unobserve(node) };
  }
  $effect(() => () => resizes?.disconnect());

  // A row shows CHAT_SHOWN messages at first (rows.ts); each "more" shows this many more.
  const SHOWN = CHAT_SHOWN;
  const MORE = 200;
  let windows = $state(new Map<string, ChatWindow>());
  /** Windows to fetch again: chat arrived since (a fetch is under way). */
  const stale = new Set<string>();
  /** How many messages expanded rows show, by window. */
  const limits = new SvelteMap<string, number>();
  const limitOf = (row: Row) => limits.get(row.key) ?? SHOWN;
  /** Windows being fetched: their "more" buttons wait. */
  const loading = new SvelteSet<string>();
  let chatGen = 0;
  // With chat shown, the rows wait for the chat of those in view: laid out
  // before it, they grew as it came and pushed the lines out of view (a
  // busy chat's first minutes are rows of hundreds of pixels each).
  let chatIn = $state(false);
  let held = $derived(showChat && !chatIn);
  $effect(() => {
    if (read && !showChat) chatIn = true;
  });

  // The VOD's chat fetched in full (or failed), or the edit changed, all of
  // it is read again. What's shown stays until that's in and takes its place:
  // the column, the counts and the header's buttons went for a moment at each
  // change to an edit.
  let placedWas: typeof placed = null;
  $effect(() => {
    void vodId;
    void placed;
    void chatStatus;
    void canHaveChat;
    // (An edit's pieces not read yet.)
    if (edit !== null && !placed) return;
    // Only those: what the loads read and change mustn't start this over.
    untrack(() => {
      chatGen++;
      // An edit's rows are others after each change to it: what was kept of those gone goes.
      const kept = new Set(rows.map((row) => row.key));
      for (const key of windows.keys()) {
        if (kept.has(key)) {
          stale.add(key);
          continue;
        }
        windows.delete(key);
        stale.delete(key);
      }
      for (const key of measured.keys()) if (!kept.has(key.slice(key.indexOf("|") + 1))) measured.delete(key);
      // A row opened stays so while it plays what it did, not another moment come to its time.
      if (placed) {
        const open = rows.filter((row) => limits.has(row.key) && playsSame(placedWas ?? [], placed, row.from));
        const same = new Set(open.map((row) => row.key));
        for (const key of [...limits.keys()]) if (!same.has(key)) limits.delete(key);
        placedWas = placed;
      }
      loading.clear();
      chatError = null;
      refreshOverview();
      loadWindows();
    });
  });

  /** Fetches the windows of the rows laid out (and a few more) that aren't loaded, or are stale. */
  function loadWindows() {
    if (!canHaveChat || !showChat) return;
    const id = vodId;
    const gen = chatGen;
    // The rows laid out, and a few more either side to have ready.
    const [from, to] = range;
    const wanted: Row[] = [];
    const near = rows.slice(Math.max(0, from - 10), to + 10);
    near.forEach((row) => {
      const key = row.key;
      if (loading.has(key)) return;
      if (!windows.has(key) || stale.has(key)) wanted.push(row);
    });
    if (read && near.every((row) => windows.has(row.key))) chatIn = true;
    if (wanted.length === 0) return;
    for (const row of wanted) loading.add(row.key);
    const fetch = (batch: Row[], cap: number) =>
      edit !== null
        ? api.editChatWindows(
            edit,
            batch.map((r) => [r.from, r.to]),
            cap,
          )
        : api.chatWindows(
            id,
            batch.map((r) => [r.from, r.to]),
            cap,
          );
    // One request per limit: almost every row has the first one.
    const byLimit = new Map<number, Row[]>();
    for (const row of wanted) byLimit.set(limitOf(row), [...(byLimit.get(limitOf(row)) ?? []), row]);
    const groups = [...byLimit];
    Promise.all(groups.map(([cap, batch]) => fetch(batch, cap))).then(
      (results) => {
        chatIn = true;
        if (gen !== chatGen || id !== vodId) return;
        // (Without the counts, what's said of them stays.)
        if (overview) chatError = null;
        const next = new Map(windows);
        let more = false;
        groups.forEach(([cap, batch], g) =>
          batch.forEach((row, i) => {
            const key = row.key;
            next.set(key, results[g][i]);
            loading.delete(key);
            // (More of it asked for meanwhile, `showUpTo`: it's still to come.)
            if (cap === limitOf(row)) stale.delete(key);
            else more = true;
          }),
        );
        // Rows fetched above the view grow (their estimates now count their
        // messages), which would push the view down.
        keepPlace(() => (windows = next));
        if (more) loadWindows();
      },
      (e) => {
        chatIn = true;
        for (const row of wanted) loading.delete(row.key);
        if (gen === chatGen) chatError = String(e);
      },
    );
  }
  // More rows shown (scrolling, a seek), chat shown, or new lines: their windows.
  $effect(() => {
    void rows;
    void range;
    void showChat;
    untrack(() => loadWindows());
  });

  function show(row: Row, limit: number) {
    limits.set(row.key, limit);
    stale.add(row.key);
    loadWindows();
  }
  const expand = (row: Row) => show(row, limitOf(row) + MORE);

  /** Has the row that search match `hit` is in show its chat up to it: a busy
   *  one shows its first few messages, and the match may be past those. */
  function showUpTo(hit: SearchHit) {
    const row = rows[rowAtTime(hit.time)];
    api.chatWindows(vodId, [[row.from, hit.time + 0.001]], 0).then(
      ([before]) => {
        if (closed || before.total <= limitOf(row)) return;
        // It's gone to as its messages come, however long the count took.
        if (aim?.hit === hit) aim.until = performance.now() + SETTLE_MS;
        // And the few after it, as it's read among them.
        show(row, before.total + SHOWN);
      },
      (e) => (chatError = String(e)),
    );
  }

  // The chat as a whole: how many messages, how busy each stretch was, and the events.
  const BINS = CHAT_BINS;
  let mapDuration = $derived(Math.max(duration, lines.at(-1)?.start ?? 0));
  /** The counts, and with `events` the subs, gifts and tips too, which
   *  otherwise keep what was had: while a fetch is saving, they're a megabyte
   *  and more for a busy chat, so they're read now and then, not each time. */
  const EVENTS_EVERY = 15000;
  let eventsAt = 0;
  // Only the latest of each kind counts, so a quick refresh of the counts
  // can't cancel a slower one that brings the events (a fetch just finished).
  let eventsSeq = 0;
  let countsSeq = 0;
  function refreshOverview(withEvents = true) {
    if (!canHaveChat) return void (overview = null);
    const id = vodId;
    // A refresh with the events has the counts too, newer than any asked for before it.
    const mine = withEvents ? ++eventsSeq : ++countsSeq;
    if (withEvents) {
      countsSeq++;
      eventsAt = Date.now();
    }
    const latest = () => id === vodId && mine === (withEvents ? eventsSeq : countsSeq);
    const over = (overviewAsked = mapDuration);
    (edit !== null
      ? api.editChatOverview(edit, mapDuration, BINS, withEvents)
      : api.chatOverview(id, mapDuration, BINS, withEvents)
    ).then(
      (o) => {
        if (!latest()) return;
        chatError = null;
        // The rows not laid out yet are guessed taller as the counts grow.
        keepPlace(() => {
          overviewDuration = over;
          overview = { ...o, events: o.events ?? (overview?.events || []) };
        });
      },
      (e) => latest() && (chatError = String(e)),
    );
  }
  let chatCount = $derived(overview?.count ?? 0);
  // An edit's length is known once its pieces load, after it opens, and a
  // VOD's whose site gave none goes by its last line: the minimap's counts
  // are asked for again on that timeline. (The VOD's events are where they
  // were, so with each new last line of one being transcribed they aren't.)
  $effect(() => {
    const length = mapDuration;
    untrack(() => length !== overviewAsked && refreshOverview(edit !== null || Date.now() - eventsAt >= EVENTS_EVERY));
  });

  // While a fetch saves batches: at most this often, the counts and the rows in
  // view are fetched again; other rows when they come into view.
  const REFRESH_EVERY = 1500;
  $effect(() => {
    const id = vodId;
    // A change of status (the fetch done) reads everything afresh; a refresh
    // still waiting here would only come after it. So does an import's chat.
    void chatStatus;
    void annotated.imports(vod?.id);
    let timer: ReturnType<typeof setTimeout> | undefined;
    let last = 0;
    const refresh = () => {
      timer = undefined;
      last = Date.now();
      for (const key of windows.keys()) stale.add(key);
      refreshOverview(Date.now() - eventsAt >= EVENTS_EVERY);
      loadWindows();
    };
    const unlisten = events.chatSaved((vid) => {
      if (vid !== id || timer) return;
      timer = setTimeout(refresh, Math.max(0, REFRESH_EVERY - (Date.now() - last)));
    });
    return () => {
      clearTimeout(timer);
      void unlisten.then((u) => u());
    };
  });

  $effect(() => {
    const id = vodId;
    chatProgress = null;
    const unlisten = events.chatProgress((vid, f) => vid === id && (chatProgress = f));
    return () => void unlisten.then((u) => u());
  });

  // Playing from a line (or a chapter, a chat message, lines selected, a
  // search match shown here) is choosing to follow: the transcript follows
  // the playhead from there.
  function play(time: number) {
    followFrom(time);
    onplay(time);
  }

  // Pressing on a line and dragging across others selects them (cuts.svelte.ts:
  // Split then cuts either side); a click without a drag still plays the line,
  // and the click a drag's release leaves isn't one on a line (pressToDrag).
  // Its ends are the lines' starts (rows.ts `linesFrom`), not their rows.
  let drag = $state<{ from: number; to: number } | null>(null);
  let pointer = { x: 0, y: 0 };
  let scrolling = 0;

  /** The index in `rows` of the line row under the point, if any. */
  function lineRowAt(x: number, y: number): number | null {
    const el = document.elementFromPoint(x, y)?.closest<HTMLElement>(".line");
    const i = el && root.contains(el) ? Number(el.dataset.index) : NaN;
    return Number.isInteger(i) && rows[i]?.line ? i : null;
  }

  function onRowDown(e: PointerEvent, line: Line) {
    if (e.pointerType === "touch") return false;
    drag = { from: line.start, to: line.start };
    pointer = { x: e.clientX, y: e.clientY };
  }

  function onDragMove(e: PointerEvent) {
    if (!drag) return;
    pointer = { x: e.clientX, y: e.clientY };
    follow();
    // Near the top or bottom of the view, it scrolls on, for picks longer than a screen.
    if (!scrolling) scrolling = requestAnimationFrame(autoScroll);
  }

  function follow() {
    if (!drag) return;
    const i = lineRowAt(pointer.x, pointer.y);
    const at = i === null ? null : rows[i].line!.start;
    if (at !== null && at !== drag.to) drag.to = at;
  }

  function autoScroll() {
    scrolling = 0;
    if (!drag || !scroller) return;
    const box = scroller.getBoundingClientRect();
    const edge = 48;
    const speed =
      pointer.y < box.top + edge
        ? -(box.top + edge - pointer.y)
        : pointer.y > box.bottom - edge
          ? pointer.y - (box.bottom - edge)
          : 0;
    if (!speed) return;
    scroller.scrollBy(0, Math.max(-24, Math.min(24, speed / 2)));
    follow();
    scrolling = requestAnimationFrame(autoScroll);
  }

  /** The press is over; `dragged`, the lines dragged across (one, or more) are selected. */
  function onDragEnd(dragged: boolean) {
    if (!drag) return;
    const { from, to } = drag;
    drag = null;
    cancelAnimationFrame(scrolling);
    scrolling = 0;
    if (!dragged) return;
    const span = linesFrom(lines, from, to);
    if (span) select(span[0], span[1]);
  }

  /** Selects lines `a` to `b` (either way round) and plays from the first. */
  function select(a: number, b: number) {
    if (a < 0 || b < 0) return;
    const { start, end } = linesSpan(lines, Math.min(a, b), Math.max(a, b), duration);
    // The lines selected (Split then cuts either side of them, or in an edit
    // Delete takes them out), and the playhead to their start, showing the
    // VOD in the player if it wasn't. The selection is the marks' (cuts.svelte.ts),
    // so a mark selected lets go: Delete is then the lines'.
    if (vod) cuts.open(vod.id);
    if (mine) cuts.selection = { start, end };
    play(start);
  }

  function onRowClick(e: MouseEvent, line: Line) {
    // Shift+click selects the line, or the lines from the selection's first to it.
    if (e.shiftKey) {
      const pick = mine ? cuts.selection : null;
      const at = lines.indexOf(line);
      select(pick ? nearestLine(lines, pick.start) : at, at);
      return;
    }
    const time = line.start;
    // A click elsewhere than the selection's edges lets go of it.
    if (mine) cuts.clearSelection();
    play(time);
  }

  /** Whether `row` is a line being dragged across, or selected. */
  function picked(row: Row): boolean {
    if (drag) {
      const start = row.line?.start;
      return start !== undefined && start >= Math.min(drag.from, drag.to) && start <= Math.max(drag.from, drag.to);
    }
    const pick = mine ? cuts.selection : null;
    return !!pick && !!row.line && row.line.start >= pick.start - 0.01 && row.line.start < pick.end - 0.01;
  }

  // The minimap at the right edge (Minimap.svelte): chat activity over the
  // whole VOD, or speech when there's no chat, as tall as the visible area.
  let scroller = $state<HTMLElement | null>(null);
  let railHeight = $state(0);
  $effect(() => {
    const s = root.closest<HTMLElement>(".body");
    scroller = s;
    if (!s) return;
    // At once, not when the observer first reports: the minimap was drawn a
    // few pixels tall in the first frame and grew to the view's height in the next.
    railHeight = s.clientHeight;
    const ro = new ResizeObserver(() => (railHeight = s.clientHeight));
    ro.observe(s);
    return () => ro.disconnect();
  });
  let lineTimes = $derived(lines.map((l) => l.start));
  let mapLabel = $derived(chatCount > 0 ? "How busy chat was over the VOD" : "Speech over the VOD");
  // Chat alone is enough to draw: it can be fetched before the transcript has a line.
  // From the first frame where the VOD has lines or chat to show on it, so it
  // doesn't come as they're read, narrowing the lines beside it.
  let showMap = $derived(
    (lines.length > 0 || chatCount > 0 || (!!vod && (vod.transcribed !== "none" || vod.chat === "done"))) &&
      mapDuration > 0,
  );

  // The header spans the transcript and the minimap, and stays at the top.
  let headHeight = $state(0);

  // The Timeline layers' matches and the chat events, on the minimap and in chat (marks.svelte.ts).
  $effect(() => void layers.load());
  const marks = new Marks({
    get vods() {
      return chatVods;
    },
    toTimeline,
    get canHaveChat() {
      return canHaveChat;
    },
    get chatCount() {
      return chatCount;
    },
    get overview() {
      return overview;
    },
  });

  /** When row `i` starts; the row of chat before the first line starts at 0. */
  const rowStart = (i: number) => rows[i]?.line?.start ?? Math.max(0, rows[i]?.from ?? 0);

  /** When row `i` ends: when the next one starts, or (the last) when the VOD ends. */
  const rowEnd = (i: number) => (i + 1 < rows.length ? rowStart(i + 1) : Math.max(mapDuration, rowStart(i)));

  // Times and places in the list map to each other evenly within each row:
  // a row's time is spread over its height. So the minimap's box moves as
  // smoothly as the list scrolls, even across a long row (a stretch without
  // speech), and seeking to a moment and reading the box back agree.

  /** The moment at `y` in the list. */
  function timeAtY(y: number): number {
    if (rows.length === 0) return 0;
    const i = rowAtY(y);
    const height = offsets[i + 1] - offsets[i];
    const f = height > 0 ? Math.min(1, Math.max(0, (y - offsets[i]) / height)) : 0;
    return rowStart(i) + f * (rowEnd(i) - rowStart(i));
  }

  /** The row moment `time` is in (clamped). */
  const rowAtTime = (time: number) => lastRowAtOrBefore(rowStart, time);

  /** Where moment `time` is in the list: the inverse of `timeAtY`. */
  function yAtTime(time: number): number {
    if (rows.length === 0) return 0;
    const lo = rowAtTime(time);
    const span = rowEnd(lo) - rowStart(lo);
    const f = span > 0 ? Math.min(1, Math.max(0, (time - rowStart(lo)) / span)) : 0;
    return offsets[lo] + f * (offsets[lo + 1] - offsets[lo]);
  }

  // The part of the VOD in view, for the minimap's box.
  let view = $derived.by(() => {
    if (!showMap || rows.length === 0) return null;
    const top = scrollTop + headHeight - listTop;
    const from = timeAtY(top);
    const to = timeAtY(top + railHeight - headHeight);
    return { from: from / mapDuration, to: Math.min(1, to / mapDuration) };
  });
  $effect(() => {
    const s = scroller;
    // Where the list starts moves with the header, and with a message above the rows.
    void headHeight;
    void error;
    void lines.length;
    if (!s) return;
    let frame = 0;
    const later = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(readView);
    };
    readView();
    s.addEventListener("scroll", later, { passive: true });
    return () => {
      cancelAnimationFrame(frame);
      s.removeEventListener("scroll", later);
    };
  });

  // Seeking scrolls a moment to the middle of the view, as the minimap's box
  // centers on where it's clicked or dragged. Rows far off have estimated
  // heights until they're laid out and measured, and grow when their chat
  // arrives, so for a moment after a seek, each of those re-centers it
  // (`remeasure`, `loadWindows`), until the reader scrolls by themselves.
  const SETTLE_MS = 2000;
  // A search match aimed at is found by itself (`found`), and lit once found.
  // The view brought back (`left`), its moment goes to the top instead.
  let aim: { time: number; until: number; hit?: SearchHit; lit?: boolean; top?: boolean } | null = null;
  const aimed = () => aim !== null && performance.now() < aim.until;

  /** Scrolls the moment aimed at to the middle of the view: the chat message
   *  nearest it once its row is laid out (a pixel of the minimap can be many
   *  seconds, so a click a hair past an event still finds it), until then
   *  where the row's time puts it. */
  function place() {
    if (!aim || !scroller) return;
    if (aim.top) return put(listTop + yAtTime(aim.time) - headHeight);
    if (hidden()) return;
    // The middle of what's in view below the header and the headings pinned there.
    const pin = reserve(rowAtTime(aim.time));
    const middle = headHeight + pin + (railHeight - headHeight - pin) / 2;
    const hit = aim.hit;
    const target = hit ? found(hit) : nearestMessage(aim.time);
    if (target) {
      const box = target.getBoundingClientRect();
      // A match's middle goes to the view's; a message's top, as the minimap places it.
      const top = box.top - scroller.getBoundingClientRect().top + (hit ? box.height / 2 : 0);
      glide.put(scroller.scrollTop + top - middle);
      if (hit && !aim.lit) {
        aim.lit = true;
        light(target);
      }
    } else {
      glide.put(listTop + yAtTime(aim.time) - middle);
    }
  }

  /** The laid-out chat message nearest moment `time` (within 30 s), found in
   *  the chat fetched for its row and the rows beside it, then on the page:
   *  only that one element, so dragging the minimap doesn't search them all. */
  function nearestMessage(time: number): HTMLElement | null {
    if (!showChat || rows.length === 0) return null;
    const at = rowAtTime(time);
    let best: { index: number; time: number } | null = null;
    let gap = 30;
    for (let index = at - 1; index <= at + 1; index++) {
      const row = rows[index];
      for (const m of (row && windows.get(row.key)?.messages) || []) {
        const d = Math.abs(m.time - time);
        if (d < gap) [best, gap] = [{ index, time: m.time }, d];
      }
    }
    if (!best) return null;
    return root.querySelector<HTMLElement>(`.line[data-index="${best.index}"] .chat [data-time="${best.time}"]`);
  }

  /** Search match `hit`, if it's laid out: its chat message (or, the chat
   *  come that far without it, the one nearest its time), or its line of the
   *  transcript, a chat message's too with chat hidden. */
  function found(hit: SearchHit): HTMLElement | null {
    const index = rowAtTime(hit.time);
    if (hit.source === "chat" && showChat) {
      const message = root.querySelector<HTMLElement>(`.chat [data-id="${hit.id}"]`);
      const chat = rows[index] && windows.get(rows[index].key);
      return message ?? (shownTo(chat, hit.time) ? nearestMessage(hit.time) : null);
    }
    if (!rows[index]?.line) return null;
    return root.querySelector<HTMLElement>(`.line[data-index="${index}"] > .row:not(.chapter-head)`);
  }

  /** Lights `el` for a moment, so the eye finds it (`.lit`). */
  function light(el: HTMLElement) {
    el.classList.remove("lit");
    void el.offsetWidth;
    el.classList.add("lit");
    el.addEventListener("animationend", () => el.classList.remove("lit"), { once: true });
  }

  // A search match double-clicked (App.svelte): to the middle of the view
  // once the rows are in, kept there as they're measured, as a seek is.
  $effect(() => {
    const hit = reveal;
    if (!hit || !read || !scroller) return;
    untrack(() => {
      onrevealed?.();
      toBring = null;
      // It plays from there (App.svelte), as a click on its line does.
      followFrom(hit.time);
      // Nothing to go to: no lines, and chat hidden.
      if (rows.length === 0) return;
      aim = { time: hit.time, until: performance.now() + SETTLE_MS, hit };
      if (hit.source === "chat" && showChat) {
        // It stays to be read, with what was said around it, as the VOD plays on: the
        // line playing would soon take the view, and is a press of the button away.
        following = false;
        showUpTo(hit);
      }
      place();
    });
  });

  function seek(time: number) {
    aim = { time, until: performance.now() + SETTLE_MS };
    place();
    // The rows there drawn with it, not a frame behind (the minimap dragged).
    caughtUp();
  }

  // Scrolling by wheel, touch, keys or the scrollbar is the reader's own: no
  // more re-centering, and no more following (until they ask for it again).
  const SCROLL_KEYS = new Set(["ArrowUp", "ArrowDown", "PageUp", "PageDown", "Home", "End"]);
  $effect(() => {
    const s = scroller;
    if (!s) return;
    const stop = (e: Event) => {
      if (e instanceof KeyboardEvent && !SCROLL_KEYS.has(e.key)) return void (aim = null);
      // A press on the scroller itself, not on what's in it, is on its scrollbar.
      if (e.type === "pointerdown" && e.target !== s) return;
      aim = null;
      if (s.scrollHeight > s.clientHeight) following = false;
    };
    const kinds = ["wheel", "touchstart", "keydown", "pointerdown"] as const;
    for (const kind of kinds) s.addEventListener(kind, stop, { passive: true });
    return () => kinds.forEach((kind) => s.removeEventListener(kind, stop));
  });

  // Back or forward to this VOD or edit (nav.svelte.ts): the view as it was
  // left, following the playhead or where the reader had scrolled to, by the
  // moment at the top (the rows' heights are guessed again, so pixels aren't
  // the same place).
  const doc = $derived(vod ? { kind: "vod" as const, id: vod.id } : { kind: "edit" as const, id: edit! });
  const left = untrack(() => nav.bringBack(doc)?.transcript);
  let toBring = left && !left.following ? left.time : null;
  $effect(() => {
    if (!read || rows.length === 0 || !scroller) return;
    const top = timeAtY(scrollTop + headHeight - listTop);
    const on = following;
    untrack(() => {
      if (toBring === null) return nav.note(doc, { transcript: { time: top, following: on } });
      aim = { time: toBring, until: performance.now() + SETTLE_MS, top: true };
      toBring = null;
      place();
    });
  });

  // Following the playhead, from the moment the transcript opens (each VOD
  // or edit opens it afresh, so it starts following, unless it's brought back
  // as it was left) and whether it plays or not: the line at the playhead
  // stays in view (follow.ts). The view stays still while it moves down the
  // page, and once it nears the bottom (or is out of view, after a jump of
  // the playhead: the timeline, a mark, the keys, the site's own player), the
  // view moves so that it's a third of the way down, with what's coming below
  // it. Moving once a screenful rather than with every line keeps the text
  // still to read. Scrolling away stops it (above, or by any other way the
  // line playing leaves the view, as the minimap does), and so does a search
  // match in chat, opened; playing from the transcript, or the button that
  // then shows, starts it again.
  let following = $state(left?.following ?? true);
  /** Just after playing from the transcript, the moment played from, until
   *  the player says it's there: the line followed meanwhile, not the one before. */
  const HOLD_MS = 3000;
  let playedFrom = $state<number | null>(null);
  let playedTimer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => () => clearTimeout(playedTimer));
  function followFrom(time: number) {
    following = true;
    playedFrom = time;
    clearTimeout(playedTimer);
    playedTimer = setTimeout(() => (playedFrom = null), HOLD_MS);
  }
  let now = $derived.by(() => {
    if (!mine) return null;
    return playedFrom !== null && Math.abs(cuts.now - playedFrom) > 2 ? playedFrom : cuts.now;
  });
  $effect(() => {
    if (playedFrom !== null && mine && Math.abs(cuts.now - playedFrom) <= 2) playedFrom = null;
  });
  /** The row playing, or -1. */
  let nowRow = $derived(now === null || rows.length === 0 ? -1 : rowAtTime(now));
  /** How tall the view is below the header. */
  const viewHeight = () => Math.max(0, railHeight - headHeight);
  /** Where the line playing is, next to the view: "above", "below" or in "view". */
  let nowPlace = $derived.by(() => {
    if (nowRow < 0) return null;
    const top = scrollTop + headHeight - listTop;
    if (offsets[nowRow + 1] <= top) return "above";
    if (offsets[nowRow] >= top + viewHeight()) return "below";
    return "view";
  });

  /** The view's own moves (glide.ts). A glide's time up, the line playing is looked for again. */
  const glide = glides(
    () => scroller,
    () => keepUp(),
  );
  $effect(() => glide.end);

  /** The scroll position with row `i` a third of the way down the view, below
   *  the headings pinned with it there: near the list's end, as far as it scrolls. */
  function restFor(i: number): number {
    const pin = reserve(i);
    const most = scroller ? scroller.scrollHeight - scroller.clientHeight : 0;
    return Math.max(0, Math.min(most, listTop + thirdDown(offsets[i], viewHeight() - pin) - pin - headHeight));
  }

  /** Brings row `i` into view a third of the way down, unless it's well in view already. */
  function bring(i: number) {
    if (!scroller || i < 0 || i >= rows.length) return;
    // In view means below the headings pinned at the top, not under them;
    // and, the view gliding, where it's going rather than where it's got to.
    const pin = reserve(i);
    const top = (glide.to() ?? scroller.scrollTop) + headHeight - listTop + pin;
    const go = followTarget(offsets[i], offsets[i + 1], top, viewHeight() - pin);
    // (Nor where it can't come further up: a glide going nowhere would be begun again each time it's over.)
    if (!go || Math.abs(restFor(i) - (glide.to() ?? scroller.scrollTop)) <= 1) return;
    // Nearby, it glides there, so the eye can keep its place; far (a jump),
    // or with less motion asked for, it's there at once.
    if (go.far || lessMotion()) glide.put(restFor(i));
    else glide.start(restFor(i));
  }
  /** Keeps the line playing in view, while the view follows it; a seek or a
   *  search match being centered (`place`) goes first, and a drag across lines
   *  finishes first: the lines would move under it, and be taken in. */
  function keepUp() {
    if (following && mine && nowRow >= 0 && !keeping && !drag && !aimed() && !hidden()) bring(nowRow);
  }

  // Playing or paused: a move of the playhead while paused (a click on the
  // timeline, a search match, the arrow keys) is followed as one playing is.
  $effect(() => {
    void nowRow;
    if (!following || !mine || drag) return;
    // Again as rows are measured or the view resizes: where the row is changes.
    void offsets;
    void railHeight;
    void headHeight;
    void listTop;
    untrack(keepUp);
  });

  // The line playing scrolled out of view by anything but following (the
  // minimap, a script, a way of scrolling not caught above): no more following.
  // A jump of the playhead isn't a scroll: following catches up with it.
  let seen = { row: -1, top: 0, place: null as string | null };
  $effect(() => {
    const row = nowRow;
    const place = nowPlace;
    const top = scrollTop;
    untrack(() => {
      const was = seen;
      seen = { row, top, place };
      if (
        following &&
        row === was.row &&
        top !== was.top &&
        was.place === "view" &&
        place !== "view" &&
        glide.to() === null &&
        // A search match being centred (`reveal`) is the view's own too.
        !(aimed() && aim?.hit)
      )
        following = false;
    });
  });

  /** The follow button: back to the line playing, and following again. */
  function followAgain() {
    // (Whatever the view is still held at: a place brought back, a moment picked on the minimap.)
    aim = null;
    following = true;
    bring(nowRow);
  }

  // The moment of the line or chat message under the pointer, marked on the
  // timeline (Scrubber.svelte); a mouse's or a pen's, not a finger's.
  function pointAt(time: number | null) {
    if (!mine) return;
    if (time !== null) cuts.pointed = { time, on: "transcript" };
    else if (cuts.pointed?.on === "transcript") cuts.pointed = null;
  }
  function onHover(e: PointerEvent) {
    if (e.pointerType === "touch") return;
    const el = (e.target as HTMLElement | null)?.closest<HTMLElement>("[data-time]");
    pointAt(el && root.contains(el) ? Number(el.dataset.time) : null);
  }
  $effect(() => () => pointAt(null));
  // The moment pointed at on the timeline, marked on the minimap.
  let pointed = $derived(mine && cuts.pointed?.on === "timeline" ? cuts.pointed.time : null);
</script>

<!-- A part not transcribed: where it is, whether it's asked for, and Transcribe or Stop;
     Try again or Resume too, for one that failed or is paused. In an edit that's for a request
     of its own: one asked elsewhere (from its VOD, say) only says how far it is. -->
{#snippet gapRow(gap: Gap)}
  {@const request = gap.request}
  <!-- Its audio is here, and what it needs to be transcribed didn't download: why. -->
  {@const failed = request && speechModel.wait(latest(request))?.failed}
  <!-- Why the graphics card didn't take it, paused. -->
  {@const refused = request?.status === "paused" ? refusedBy(request) : null}
  <!-- Whether its request is this page's to stop and go on with. -->
  {@const ours = request !== null && (!gap.of || !!gap.mine)}
  <div class="row gap" data-time={gap.start}>
    <span class="time"></span>
    <span class="muted" title={request ? requestWhy(request) : undefined}>
      {gap.end || duration
        ? `${formatTime(gap.start)} – ${formatTime(gap.end ?? duration)}`
        : `from ${formatTime(gap.start)}`} · {request ? requestLabel(request) : "not transcribed"}{failed || refused
        ? `: ${failed || refused}`
        : ""}{#if !request || ours || failed}&nbsp;·{/if}
      {#if failed && request}
        <button class="link accent" onclick={() => speechModel.retry(latest(request))}>Try again</button
        >{#if ours}&nbsp;·{/if}
      {:else if ours && request && (request.status === "error" || request.status === "paused")}
        {@const status = request.status}
        <button class="link accent" onclick={() => (gap.of ? transcribeEdit(gap) : goOn(status))}
          >{status === "error" || refused ? "Try again" : "Resume"}</button
        >
        ·
        {#if refused}
          <button class="link accent" onclick={() => useProcessor(request)}>{speechModel.useProcessor}</button> ·
        {/if}
      {/if}
      {#if request}
        {#if ours}
          <button class="link accent" onclick={() => stop(request.id)}>Stop</button>
        {/if}
      {:else}
        <button class="link accent" onclick={() => (gap.of ? transcribeEdit(gap) : transcribe(gap.start, gap.end))}
          >Transcribe</button
        >
      {/if}
    </span>
  </div>
{/snippet}

<!-- A chapter's divider: a rule across with its icon and title. Over its first
     line it plays from its start; pinned at the top, it scrolls back there. -->
{#snippet chapterHead(chapter: Mark, pinnedCopy: boolean)}
  <button
    class="row {pinnedCopy ? 'pinned-chapter' : 'chapter-head'}"
    data-time={chapter.start}
    tabindex={pinnedCopy ? -1 : undefined}
    onclick={() => (pinnedCopy ? toRow(dividers[pinned.chapter].row) : play(chapter.start))}
    title={pinnedCopy ? "Back to where this chapter starts" : `Play from ${formatTime(chapter.start)}`}
  >
    <span class="rule lead"></span>
    {#if chapter.icon}<span class="emoji" aria-hidden="true">{chapter.icon}</span>{/if}
    <span class="title" class:untitled={!chapter.text}>{chapter.text ?? "Untitled chapter"}</span>
    <span class="rule"></span>
  </button>
{/snippet}

<!-- Who says the lines below, and when the first is: their picture, or their
     initial; their name and picture open their streamer card at the pointer
     (StreamerCard.svelte), with their links: their channel, and their own stream
     at the moment the lines start when it ran alongside. Pinned at the top, the
     rest of it scrolls back to where their lines start. Lines no one is named
     for, where others are, are Unknown's: a person's outline, no card; nor has a
     text-to-speech voice one. -->
{#snippet speakerHead(group: GroupHead, pinnedCopy: boolean)}
  {@const color = group.unknown ? null : speakerColor(cast, group.name)}
  {@const member = group.unknown ? undefined : cast[castIndex(cast, group.name)]}
  {@const label = group.unknown ? group.name : speakerName(member, group.name)}
  {@const open =
    member && !isVoice(member)
      ? (e: MouseEvent) => showCard(e, { member, name: label, color, vod: vod ?? null, moment: group.start })
      : null}
  <span class="avatar-slot">
    <CastDisc name={label} {color} {member} onopen={open} anonymous={group.unknown} />
  </span>
  <span class="who">
    {#if open}
      <button
        type="button"
        class="speaker cast-name channel"
        class:unknown={!color}
        style:--author={color}
        tabindex={pinnedCopy ? -1 : undefined}
        onclick={open}>{label}</button
      >
    {:else}
      <span class="speaker cast-name" class:unknown={!color} style:--author={color}>{label}</span>
    {/if}
    <span class="head-time">{formatTime(group.start)}</span>
  </span>
{/snippet}

<div
  class="layout"
  use:tabToView={() =>
    scroller && { lines: root, covered: pinned.height, bottom: scroller.getBoundingClientRect().bottom }}
>
  <TranscriptHead
    {vod}
    {cast}
    stretch={runningStretch}
    timelineVod={chatVods[0] ?? null}
    lineCount={lines.length}
    {chatCount}
    chatRead={overview !== null}
    {chatProgress}
    bind:chatError
    {hasChat}
    {showChat}
    {noChat}
    ontoggle={toggleChat}
    emotes={marks.emotes}
    counts={marks.counts}
    eventCounts={marks.eventCounts}
    named={titled}
    bind:height={headHeight}
    {tabs}
  />
  <div
    class="cols"
    class:away={tabs?.open === "annotations"}
    id={tabs ? "transcript-panel" : undefined}
    role={tabs ? "tabpanel" : undefined}
    aria-labelledby={tabs ? "tab-transcript" : undefined}
  >
    <!-- Hover only marks the timeline: the lines and messages are the buttons. -->
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div
      class="transcript"
      id="transcript"
      class:with-chat={showChat}
      class:dragging={drag}
      bind:this={root}
      onpointermove={onHover}
      onpointerleave={() => pointAt(null)}
    >
      <!-- The headings pinned at the top of the view (pinned.ts): a copy for the
           eye and the pointer. Screen readers and the keyboard have the
           headings themselves, each over its lines in the list. -->
      <div class="pinned-anchor" style:top="{headHeight}px">
        {#if pinned.height > 0}
          <div class="pinned" aria-hidden="true" style:height="{pinned.height}px">
            {#if pinnedGroup}
              {@const start = groups[pinned.group].row}
              <div class="pinned-part" style:transform="translateY({pinned.speakerTop}px)">
                <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
                <div
                  class="pinned-speaker"
                  data-time={pinnedGroup.start}
                  title="Back to where these lines start"
                  onclick={(e) => !(e.target as Element).closest("a, button") && toRow(start)}
                >
                  {@render speakerHead(pinnedGroup, true)}
                </div>
              </div>
            {/if}
            {#if pinnedChapters.length}
              <div class="pinned-part" style:transform="translateY({pinned.chapterTop}px)">
                {#each pinnedChapters as chapter (chapter.id)}
                  {@render chapterHead(chapter, true)}
                {/each}
              </div>
            {/if}
          </div>
        {/if}
      </div>
      {#if error}
        <p class="error-text" role="alert">{error}</p>
      {/if}
      {#if read && lines.length === 0 && gaps.length === 0}
        <p class="muted">
          {#if untouched}
            Not transcribed yet.
            <button class="link accent" onclick={() => transcribeEdit()}>Transcribe this edit</button>
          {:else if !vod}
            {editWithoutLines(played, parts)}
          {:else if vod.transcribed === "none" && vod.status === "none"}
            Not transcribed yet.
            <button class="link accent" onclick={() => transcribe(0, null)}>Transcribe the whole VOD</button> ·
            <button class="link accent" bind:this={fromButton} onclick={transcribeFromHere}>Transcribe from here</button
            >
            <TranscribeFrom
              bind:open={fromMenu}
              anchor={fromButton}
              {vod}
              from={fromHere}
              onerror={(e) => toast.error(e)}
            />
          {:else if vod.transcribed === "all"}
            No speech was found in this VOD.
          {:else}
            The transcript appears here as it is produced.
          {/if}
        </p>
      {/if}
      <div bind:this={topPad} style:height="{offsets[range[0]]}px"></div>
      {#each held ? [] : rows.slice(range[0], range[1]) as row, k (row.key)}
        {@const key = row.key}
        {@const win = windows.get(key)}
        <div
          class="line"
          data-index={range[0] + k}
          use:measure
          class:empty={!row.line && !row.gap && !win?.total}
          class:picked={row.line && picked(row)}
          class:now={row.line && range[0] + k === nowRow}
        >
          {#each heads.get(key) ?? [] as chapter (chapter.id)}
            {@render chapterHead(chapter, false)}
          {/each}
          {#if speakerHeads[range[0] + k]}
            {@const group = speakerHeads[range[0] + k]!}
            <div class="group-head" data-time={group.start}>
              {@render speakerHead(group, false)}
            </div>
          {/if}
          {#if row.line}
            {@const line = row.line}
            <button
              class="row"
              data-time={line.start}
              use:pressToDrag={{
                press: (e) => onRowDown(e, line),
                start: onDragMove,
                move: onDragMove,
                end: onDragEnd,
              }}
              onclick={(e) => onRowClick(e, line)}
            >
              <span class="time">{formatTime(line.start)}</span>
              <span>{line.text}</span>
            </button>
          {:else if row.gap}
            {@render gapRow(row.gap)}
          {:else}
            <span></span>
          {/if}
          {#if showChat}
            <div class="chat">
              {#each win?.messages ?? [] as message (message.id)}
                <ChatMessage
                  {message}
                  platform={message.platform ?? vod?.platform ?? ""}
                  highlight={marks.highlightOf(message.id)}
                  words={marks.wordsIn(message)}
                  onplay={play}
                />
              {/each}
              {#if win && win.total > win.messages.length}
                <button class="link accent more" onclick={() => expand(row)} disabled={loading.has(key)}
                  >{(win.total - win.messages.length).toLocaleString("en-US")} more</button
                >
              {/if}
            </div>
          {/if}
        </div>
      {/each}
      <div style:height="{offsets[rows.length] - offsets[range[1]]}px"></div>
      {#if !following && nowRow >= 0}
        <!-- At the bottom of the view, over the lines: back to the line playing. -->
        <div class="follow-anchor">
          <button class="follow" onclick={followAgain} title="Scroll to the line playing and keep it in view">
            {#if nowPlace === "above"}<Icon name="chevron-up" size={14} />{:else if nowPlace === "below"}<Icon
                name="chevron-down"
                size={14}
              />{/if}
            Follow along
          </button>
        </div>
      {/if}
    </div>
    {#if showMap}
      <div class="rail" style:top="{headHeight}px" style:height="{Math.max(0, railHeight - headHeight)}px">
        <Minimap
          times={lineTimes}
          histogram={chatCount > 0 ? overview?.histogram : undefined}
          duration={mapDuration}
          {view}
          label={mapLabel}
          overlays={marks.overlays}
          events={marks.eventMarks}
          eventColor={marks.eventMarksColor}
          {pointed}
          onseek={seek}
          onpoint={pointAt}
        />
      </div>
    {/if}
  </div>
</div>

<style>
  .cols {
    display: flex;
    align-items: flex-start;
  }

  .cols.away {
    display: none;
  }

  .rail {
    position: sticky;
    user-select: none;
    top: 0;
    flex: none;
    width: 48px;
    margin-left: auto;
    padding: 8px 6px;
    box-sizing: border-box;
    border-left: 1px solid var(--border);
  }

  .transcript {
    flex: 1 1 auto;
    min-width: 0;
    padding: 8px 20px 32px;
    max-width: 960px;
    /* toggleChat keeps the view in place itself; the browser's own scroll
       anchoring (Firefox, Chromium) would move it a second time. */
    overflow-anchor: none;
  }

  .transcript.with-chat {
    max-width: 1320px;
  }

  /* The margin over a row's divider is inside the row, so the row's measured
     height (and where the next row starts) counts it. */
  .line {
    display: flow-root;
  }

  /* Columns apart; a divider or a group's head over the line sits as close
     as it does without chat. */
  .with-chat .line {
    display: grid;
    grid-template-columns: minmax(0, 3fr) minmax(0, 2fr);
    gap: 0 16px;
  }

  .chat {
    border-left: 1px solid var(--border);
    padding: 2px 0 2px 8px;
    min-width: 0;
  }

  .chat:empty {
    padding: 0 0 0 8px;
  }

  .more {
    margin: 0 8px 4px;
  }

  /* The row for chat before the first line, when there's none. */
  .line.empty {
    display: none;
  }

  .dragging {
    user-select: none;
    cursor: ns-resize;
  }

  /* Over a group of one speaker's lines, from an annotations import: a disc
     with their initial where their picture goes, over the lines' times, then
     their name in their colour in the cast and when the first line is. As
     wide as the row, as a chapter's divider is, so the chat beside the lines
     stays beside them. */
  .group-head,
  .pinned-speaker {
    grid-column: 1 / -1;
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 8px 10px 0;
    margin: 0 -10px;
    line-height: 1.5;
  }

  .avatar-slot {
    flex: none;
    display: flex;
    justify-content: flex-end;
    min-width: 56px;
  }

  .who {
    display: flex;
    align-items: baseline;
    gap: 8px;
    min-width: 0;
  }

  .speaker {
    font-weight: 600;
    overflow-wrap: anywhere;
  }

  .speaker.unknown {
    color: var(--text);
  }

  /* A name that opens a card: the name as it reads, underlined under the pointer. */
  button.speaker {
    padding: 0;
    border: none;
    background: none;
    text-align: left;
    cursor: pointer;
  }

  .speaker.channel:hover {
    text-decoration: underline;
  }

  .head-time {
    flex: none;
    font-family: var(--mono);
    font-size: 12px;
    color: var(--muted);
    font-variant-numeric: tabular-nums;
  }

  /* The headings pinned at the top of the view, over the lines going under
     them: in the list's place, as wide as its rows, opaque. A divider is over
     the speaker's head it pushes out with it. It takes no room in the list. */
  .pinned-anchor {
    position: sticky;
    z-index: 1;
    height: 0;
  }

  .pinned {
    position: absolute;
    top: 0;
    left: -20px;
    right: -20px;
    overflow: hidden;
  }

  .pinned-part {
    position: absolute;
    top: 0;
    left: 0;
    right: 0;
    padding: 0 20px;
    background: var(--bg);
  }

  .pinned-speaker {
    cursor: pointer;
  }

  /* A chapter's start: a rule across with its icon and title, muted, over its first line. */
  .chapter-head,
  .pinned-chapter {
    grid-column: 1 / -1;
    align-items: center;
    gap: 8px;
    margin-top: 10px;
    font-size: 12px;
    font-weight: 600;
    color: var(--muted);
  }

  .chapter-head .rule,
  .pinned-chapter .rule {
    flex: 1;
    height: 1px;
    background: var(--border);
  }

  /* As far in as the lines' times, so the title starts where their text does. */
  .chapter-head .rule.lead,
  .pinned-chapter .rule.lead {
    flex: none;
    width: 62px;
  }

  .chapter-head .emoji,
  .pinned-chapter .emoji {
    font-family: "Apple Color Emoji", "Segoe UI Emoji", "Noto Color Emoji", sans-serif;
    font-size: 13px;
  }

  .chapter-head .title,
  .pinned-chapter .title {
    overflow-wrap: anywhere;
  }

  /* A part not transcribed: it says so, and isn't a line to click. */
  .row.gap:hover {
    background: none;
  }

  .chapter-head .untitled,
  .pinned-chapter .untitled {
    font-weight: 400;
    font-style: italic;
  }

  /* A search match brought into view (`light`): the accent, fading. (Named
     `-global-` only where it's defined: Svelte takes that off there, and
     leaves the name used in a :global rule as it's written.) */
  .transcript :global(.lit) {
    animation: transcript-lit 1.6s ease-out;
  }

  @keyframes -global-transcript-lit {
    from {
      background: color-mix(in srgb, var(--accent) 24%, transparent);
    }
  }

  /* The line playing. */
  .line.now > :global(.row:not(.chapter-head)) {
    background: color-mix(in srgb, var(--accent) 9%, transparent);
    box-shadow: inset 2px 0 0 var(--accent);
  }

  /* Sticks to the bottom of the view; takes no room in the list. */
  .follow-anchor {
    position: sticky;
    bottom: 0;
    height: 0;
  }

  .follow {
    position: absolute;
    bottom: 16px;
    left: 50%;
    transform: translateX(-50%);
    gap: 4px;
    padding: 4px 12px;
    border-radius: 999px;
    font-size: 12.5px;
    color: var(--accent);
    box-shadow: var(--shadow);
  }

  .line.picked > :global(.row:not(.chapter-head)) {
    background: color-mix(in srgb, var(--pick) 16%, transparent);
  }
</style>
