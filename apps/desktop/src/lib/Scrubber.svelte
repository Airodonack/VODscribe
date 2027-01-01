<script lang="ts">
  // The timeline under every player: the whole VOD to start, zoomable to ten
  // seconds, with its waveform where there is one, its marks (cuts.svelte.ts)
  // and the clips made (an underline). A left click or drag only ever moves the
  // playhead; a mark's flag selects it and drags it (a frame at a time); an
  // Alt-drag (Option on a Mac) makes the stretch under the pointer a clip and
  // drags it out of the window (dragout.ts), lit with a dashed outline while
  // it's carried (from outside what's picked, the pick is let go), and an
  // Alt-click picks that stretch (selection.svelte.ts). Holding the middle button and
  // dragging pans (sideways) and zooms (up and down) about where it was
  // pressed; a middle click fits the whole VOD. The wheel zooms around the
  // pointer and Shift+wheel (or sideways) pans; zoomed in, it follows the
  // playhead until panned. A VOD from a site has its waveform only where its
  // audio was fetched to transcribe; elsewhere the bar is flat.
  //
  // Chapters (cuts.svelte.ts) show in a lane above it once there are any,
  // each from its start to the next one's; highlights are stars on its top
  // edge. Hovering one shows its title or note, a click goes to it and selects
  // it (to move like a cut), and a double click opens its title to write.
  // From an annotations import (annotated.ts): its chapters are slices in
  // two gray tints by turns, so neighbours part, each with its emoji when
  // the file gave one and the slice has room; its highlights are their
  // kind's emoji on the bar's upper part (annotations.ts `highlightGlyph`),
  // those closer than a glyph apart one glyph with their count, and hovering
  // one draws a line down the bar at its start, shades it to its end, and
  // says why it's one; and what the VOD is doing (a game, just chatting) is a
  // thin band under the chapters.
  //
  // An edit's timeline (EditView.svelte) is the same without any of a VOD's
  // marks or clips: its own time, its pieces' waveforms end to end (`waveform`)
  // and the joins between them. Its pieces are bands in a lane above it: a
  // click goes to one (the piece at the playhead is the one an edit's
  // Split and Remove act on, outlined), and dragging one (or Alt-dragging the
  // waveform under it, where no cut parts it) moves it, with a marker where it
  // would go; pulled well above or below the timeline, it's carried out
  // instead, as a stretch is carried from a VOD's. Dragging a band's edge
  // moves that end of the piece in its VOD, a frame at a time, to make it
  // shorter or longer (a group's, that end of its first or last piece that
  // plays): only that piece, the pieces past that edge moving
  // aside as it goes, a dashed guide down the waveform at the edge, and the
  // player shows the frame the edge is on. Footage still downloading
  // (a VOD from a site) is darker until it's in, and its piece's band shows
  // a spinner and how much is.
  //
  // Hovering, scrubbing or dragging a selection's edge shows a thumbnail of
  // that moment (ScrubFrame.svelte) just left of the pointer or the edge
  // (scrubFrame.ts `place`), the time tip centred on it at the bar's top,
  // for what plays from a file here: a selection's start shows its first
  // frame, its end the frame before it (the last one in), as the picture
  // does while it's dragged. Not for a finger, which has no hover.

  import { onDestroy, onMount, untrack } from "svelte";
  import { api, events, type Stretch, type Vod } from "./api";
  import { clips } from "./clips.svelte";
  import { cuts, edgeDragged, edgeRange, type PieceRange } from "./cuts.svelte";
  import {
    PEAKS_RATE,
    columns,
    edgeShows,
    frameStart,
    inFrame as frameAfter,
    mutedAt,
    stretches as between,
    tickStep,
  } from "./media";
  import { background, howOf, picks, snippets, type Snippet } from "./selection.svelte";
  import type { How } from "./pick";
  import { carryChosen, carrySnippets } from "./bulk";
  import { carry, stretchAt, type CarryHome } from "./dragout";
  import { DRAG_SLOP, holds } from "./pressToDrag";
  import { formatFraction, formatTime, os, playsFromFile, siteName } from "./platform";
  import { waveformGaps } from "./stretches";
  import MarkEditor from "./MarkEditor.svelte";
  import Spinner from "./Spinner.svelte";
  import ScrubFrame from "./ScrubFrame.svelte";
  import { TIP_INSET, nearWithin, place } from "./scrubFrame";
  import { ExactFrame } from "./exactFrame.svelte";
  import type { Mark } from "./api";
  import { activityColor, activityLabel, crowds } from "./annotated";
  import { highlightGlyph } from "./annotations";
  import { annotated } from "./annotated.svelte";
  import { markHover } from "./markHover.svelte";

  /** An edit's piece on its timeline (in the edit's time). */
  export interface LanePiece {
    id: number;
    start: number;
    end: number;
    label: string;
    /** While its footage downloads: how much is in, 0..1. */
    loading?: number;
    /** What it is of its VOD (start, end), and the VOD's length if known: for resizing. */
    range?: PieceRange;
    /** A group's ends, each the outer piece's whose it is; null: that end stays where it is. */
    ends?: { start: PieceRange | null; end: PieceRange | null };
    /** Lit up: its VOD's source link is hovered. */
    lit?: boolean;
    /** Its video is gone for good: it plays as black and silence. */
    hole?: boolean;
    /** A group (a clip dropped in): double-click opens it. */
    group?: boolean;
    /** In the group open: its pieces show one by one. */
    inGroup?: boolean;
  }
  import { pixelRatio } from "./pixelRatio.svelte";
  import { theme } from "./theme.svelte";
  import { nav } from "./nav.svelte";
  import { keyHint } from "./keys.svelte";
  import type { Activity, Doc } from "./api";

  let {
    vod,
    memo,
    waveform,
    pieces,
    joins: splits,
    pending = [],
    selectedPiece = null,
    onpiece,
    duration,
    time,
    shown = null,
    fps,
    highlight = [],
    removing = null,
    inserting = null,
    marks = false,
    ranges = [],
    current = null,
    ownPlayer = false,
    onseek,
    onpause,
  }: {
    /** The VOD shown, with its marks and clips; none for an edit. */
    vod?: Vod;
    /** What it's the timeline of, so its zoom is kept for going back to it (nav.svelte.ts). */
    memo?: Doc;
    /** An edit's waveform, given rather than fetched. */
    waveform?: Uint8Array;
    /** An edit's pieces, in its time, with what their bands say. */
    pieces?: LanePiece[];
    /** An edit's real splits, where what plays jumps (else where its pieces meet). */
    joins?: number[];
    /** Stretches whose footage isn't downloaded yet (an edit's, or a VOD's video downloading to play), and how much of each (from its start) is. */
    pending?: { start: number; end: number; done: number }[];
    /** The piece acted on (an edit's: the one at the playhead), outlined. */
    selectedPiece?: number | null;
    /** What's done with an edit's pieces in the lane. */
    onpiece?: {
      move: (id: number, index: number) => void;
      /** Makes it (or a group's outer piece, `range.piece`) `range` of its VOD (its `side`'s edge was dragged). */
      resize: (id: number, range: PieceRange, side: "start" | "end") => void;
      /** Its `side`'s edge pressed and let go, not dragged. */
      handled?: (id: number, side: "start" | "end") => void;
      /** While an edge is dragged: where it is in its VOD (null once it's let go). */
      resizing?: (id: number, side: "start" | "end", at: number | null) => void;
      /** Carries it out; `home` is the timeline, where coming back moves it again. */
      carry: (id: number, x: number, y: number, from: DOMRect, home: CarryHome) => void;
      /** Double-clicked: a group opens (or closes). */
      open?: (id: number) => void;
    };
    duration: number;
    /** Where the player is asked to be, or runs on to between frames. */
    time: number;
    /** Where the frame on screen is, where the player knows (the app's
     *  own): the playhead, solid. While `time` is apart from it (a seek still
     *  finding its frame, frames late), `time` shows faint. */
    shown?: number | null;
    /** The video's frame rate, for marks (assumed, for players that don't say). */
    fps: number;
    /** Stretches to light up: what Clip or an entry of the Transcribe menu would act on, while it's hovered. */
    highlight?: { start: number; end: number }[];
    /** A stretch to light up as going: the piece Remove would take out, while it's hovered. */
    removing?: { start: number; end: number } | null;
    /** Where on an edit's timeline something carried over it would go (dragout.ts), marked as a piece moved is. */
    inserting?: number | null;
    /** An edit's chapters and highlights show (cuts.svelte.ts has the edit open). */
    marks?: boolean;
    /** Stretches lit up another way: what an edit plays of the VOD, while its link is hovered. */
    ranges?: { start: number; end: number }[];
    /** Whether the VOD plays in the app's own player (its frames can be read). */
    ownPlayer?: boolean;
    /** The stretch between two cuts that the playhead is in, shaded. */
    current?: { start: number; end: number } | null;
    onseek: (time: number) => void;
    /** Pauses the player: a cut or an edge picked up is placed with the picture still. */
    onpause: () => void;
  } = $props();

  const SHORTEST = 10;
  const HEIGHT = 48;
  // The whole VOD to start.
  let span = $state(untrack(() => duration));
  let viewStart = $state(0);
  let follow = true;
  let width = $state(0);
  let fetched = $state.raw<Uint8Array>(new Uint8Array());
  const levels = $derived(waveform ?? fetched);
  // A VOD's marks and clips, and what's done with them; an edit has none.
  const marking = $derived(!!vod);
  // Chapters and highlights: a VOD's, or an edit's.
  const named = $derived(marking || marks);

  // Where a VOD from a site has no levels yet (stretches.ts `waveformGaps`), once
  // its stretches are known. A file, or a video kept here, has all of its
  // waveform read from that.
  let stretches = $state.raw<Stretch[] | null>(null);
  const gaps = $derived(
    vod && stretches && !playsFromFile(vod) ? waveformGaps(stretches, duration, 1 / PEAKS_RATE) : [],
  );

  // Asked again as the VOD changes: a stretch's levels arrive once its audio is fetched.
  onMount(() => {
    if (!vod) return;
    const id = vod.id;
    let asked = 0;
    const load = () => {
      const mine = ++asked;
      api.peaks(id).then(
        (l) => mine === asked && (fetched = l),
        (e) => console.error("waveform", e),
      );
      api.transcriptStretches(id).then(
        (s) => mine === asked && (stretches = s),
        (e) => console.error("waveform", e),
      );
    };
    load();
    const unlisten = events.vod((v) => v.id === id && load());
    return () => void unlisten.then((u) => u());
  });

  // A VOD whose length was unknown (or wrong) until the player said, or an
  // edit's that changed: keep the view inside it, and all of it if it showed
  // all of it before (an edit grown, a stretch taken out brought back).
  let shownLength = 0;
  $effect(() => {
    void duration;
    untrack(() => {
      const whole = span >= shownLength - 1e-6 || span >= duration;
      shownLength = duration;
      setView(viewStart, whole ? duration : span);
    });
  });

  // Zoomed in, the view keeps the playhead in sight while it plays. Not under
  // a drag held, so the pointer stays on the moment it's at: a playhead moved
  // meanwhile is brought in sight at the release.
  let followed = -1;
  $effect(() => {
    const now = time;
    if (drag || now === followed) return;
    followed = now;
    untrack(() => {
      if (follow && span < duration && (now < viewStart || now > viewStart + span * 0.92)) setView(now - span * 0.08);
    });
  });

  // Its zoom kept as it changes, and brought back with the view (back and forward).
  const memoKey = $derived(memo ? `${memo.kind}:${memo.id}` : null);
  $effect(() => {
    void memoKey;
    const left = untrack(() => memo && nav.bringBack(memo)?.zoom);
    if (left) {
      untrack(() => setView(left.start, left.span));
      follow = untrack(() => span >= duration);
    }
  });
  $effect(() => {
    const zoom = { start: viewStart, span };
    if (memo) untrack(() => nav.note(memo, { zoom }));
  });

  function setView(start: number, length = span) {
    span = Math.min(duration, Math.max(Math.min(SHORTEST, duration), length));
    viewStart = Math.min(Math.max(0, start), Math.max(0, duration - span));
  }

  const x = (t: number) => ((t - viewStart) / span) * width;
  const pct = (t: number) => `${((t - viewStart) / span) * 100}%`;
  // The playhead where the picture really is, and where it's going while
  // that's apart from it by more than a few frames' worth.
  const actual = $derived(shown ?? time);
  const going = $derived(shown !== null && Math.abs(time - shown) > 0.1 ? time : null);
  const widthPct = (a: number, b: number) => `${((x(b) - x(a)) / (width || 1)) * 100}%`;

  let bar = $state<HTMLDivElement>();
  function timeAt(clientX: number): number {
    const box = bar!.getBoundingClientRect();
    return Math.min(duration, Math.max(0, viewStart + ((clientX - box.left) / box.width) * span));
  }

  // The waveform of the stretch shown: played (left of the playhead) in the
  // accent, the rest muted; a thin line where there's no waveform, or a gap
  // in it.
  let canvas = $state<HTMLCanvasElement>();
  $effect(() => {
    if (!canvas || !bar) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    void theme.dark;
    const ratio = pixelRatio.now;
    const w = Math.round(width * ratio);
    const h = Math.round(HEIGHT * ratio);
    if (canvas.width !== w) canvas.width = w;
    if (canvas.height !== h) canvas.height = h;
    ctx.clearRect(0, 0, w, h);
    const style = getComputedStyle(bar);
    const played = style.getPropertyValue("--played").trim();
    const rest = style.getPropertyValue("--unplayed").trim();
    const at = x(actual) * ratio;
    const mid = h / 2 + 6 * ratio;
    // The tallest a column of the waveform is (in pixels).
    const tall = h - 16 * ratio;
    // A stretch with no waveform, from `from` to `to` (in pixels): a thin line
    // along the middle, in the accent left of the playhead and muted right of
    // it, so it reads as "nothing here yet" rather than as quiet audio.
    const flat = (from: number, to: number) => {
      const hair = Math.max(1, Math.round(ratio));
      const split = Math.max(from, Math.min(to, at));
      const y = Math.round(mid - hair / 2);
      ctx.fillStyle = played;
      ctx.fillRect(from, y, split - from, hair);
      ctx.fillStyle = rest;
      ctx.fillRect(split, y, to - split, hair);
    };
    if (!levels.length) return flat(0, w);
    // Only the stretch shown.
    const bars = columns(levels, span, Math.floor(width / 2), viewStart);
    const seen = gaps.filter((g) => g.end > viewStart && g.start < viewStart + span);
    for (let i = 0; i < bars.length; i++) {
      // A column whose middle is in a gap is the gap's.
      const t = viewStart + ((i + 0.5) / bars.length) * span;
      if (seen.some((g) => t >= g.start && t < g.end)) continue;
      const px = i * 2 * ratio;
      const b = Math.max(ratio, bars[i] * tall);
      ctx.fillStyle = px < at ? played : rest;
      ctx.fillRect(px, mid - b / 2, ratio, b);
    }
    for (const g of seen) flat(Math.max(0, x(g.start) * ratio), Math.min(w, x(g.end) * ratio));
  });

  const ticks = $derived.by(() => {
    if (!width || !span) return [];
    const step = tickStep(span, width);
    const out = [];
    for (let t = Math.ceil(viewStart / step) * step; t <= viewStart + span; t += step) out.push(t);
    return out;
  });

  // Pressing: scrubbing (the playhead follows), a mark's flag, or an Alt-drag
  // out. Followed on the window: the bar's contents changing under the
  // pointer mid-drag ended drags in WebKitGTK.
  type Drag =
    | { kind: "scrub" }
    | { kind: "piece"; id: number; x: number; dx: number; to: number; moved: boolean }
    | {
        kind: "resize";
        id: number;
        side: "start" | "end";
        x: number;
        /** The piece's range in its VOD when pressed, and as dragged. */
        from: PieceRange;
        start: number;
        end: number;
        moved: boolean;
      }
    | { kind: "edge"; edge: "start" | "end"; at: number; x: number; moved: boolean }
    | { kind: "mark"; id: number; at: number; x: number; moved: boolean; away: boolean }
    | { kind: "view"; x: number; y: number; at: number; share: number; span: number; moved: boolean }
    /** Alt held on the waveform (`piece`: an edit's, pressed on): a click picks
     *  the stretch there (`how`, "only" for Alt alone), a drag carries it. */
    | { kind: "alt"; x: number; y: number; at: number; how: How | "only"; piece?: number };
  let drag = $state<Drag | null>(null);
  let hover = $state<number | null>(null);

  // The stretches an Alt-drag grabbed, lit from the drag's start until it's
  // dropped or let go: a look of their own, apart from the picked ones', so
  // it's plain which the drag carries.
  let grabbed = $state<{ start: number; end: number }[]>([]);

  /** The modifier that drags a stretch out: Alt (Option on a Mac). Ctrl stays free for selecting. */
  const dragsOut = (e: PointerEvent) => e.altKey;

  // The stretches between cuts (in an edit, its pieces' ends too): an
  // Alt-click (Option on a Mac) picks one alone, a Ctrl-click (⌘ on a Mac,
  // with Alt or without) adds one to act on with others, a Shift-click the
  // run of them from the last picked (selection.svelte.ts). Picking doesn't
  // move the playhead.
  const segments = $derived(
    between(
      [...(named ? cuts.list.map((m) => m.start) : []), ...(pieces ?? []).slice(1).map((p) => p.start)],
      duration,
    ),
  );
  const chosen = $derived(
    snippets.items.filter((i): i is Extract<Snippet, { kind: "segment" }> => i.kind === "segment"),
  );
  // A cut added, moved or taken away: a stretch picked that isn't one any more goes.
  $effect(() => {
    const now = segments;
    if (!now.length) return;
    const near = (a: number, b: number) => Math.abs(a - b) < 1e-6;
    snippets.keep((i) => i.kind !== "segment" || now.some((s) => near(s.start, i.start) && near(s.end, i.end)));
  });
  /** The stretch between cuts at `t`, as picked. */
  function segmentAt(t: number): Extract<Snippet, { kind: "segment" }> | undefined {
    const seg = segments.find((s) => t >= s.start && t < s.end) ?? segments.at(-1);
    return seg && { kind: "segment", start: seg.start, end: seg.end };
  }
  function pickAt(t: number, how: How | "only") {
    const item = segmentAt(t);
    if (!item) return;
    const order = segments.map((s) => ({ kind: "segment" as const, start: s.start, end: s.end }));
    if (how === "only") snippets.only(item);
    else snippets.click(item, how, order);
  }
  /** Where `range` is on screen, for a carry's picture to fly from. */
  function boxOf(range: { start: number; end: number }): DOMRect {
    const box = bar!.getBoundingClientRect();
    return new DOMRect(
      box.left + Math.max(0, x(range.start)),
      box.top,
      Math.max(4, Math.min(width, x(range.end)) - Math.max(0, x(range.start))),
      HEIGHT,
    );
  }

  function onDown(e: PointerEvent) {
    if (e.button === 0 && picks(e) && !dragsOut(e)) {
      e.preventDefault();
      pickAt(timeAt(e.clientX), howOf(e));
      return;
    }
    /** Alt (and Ctrl or Shift, as their clicks pick) held on the waveform. */
    const alt = (piece?: number): Drag => ({
      kind: "alt",
      x: e.clientX,
      y: e.clientY,
      at: timeAt(e.clientX),
      how: picks(e) ? howOf(e) : "only",
      piece,
    });
    if (e.button === 1) {
      const at = timeAt(e.clientX);
      drag = { kind: "view", x: e.clientX, y: e.clientY, at, share: (at - viewStart) / span, span, moved: false };
      e.preventDefault();
      return;
    }
    touch = e.pointerType === "touch";
    if (e.button !== 0) return;
    // A mark, or an edge of the selection (cuts.svelte.ts, a VOD's or an edit's).
    const onMark = named && !!(e.target as HTMLElement).closest("[data-mark], [data-chapter], [data-edge]");
    if (!marking && !onMark) {
      // Anywhere but a mark lets go of the one selected (as on a VOD's), so
      // Delete and Remove act on the piece or stretch, not on it, and of the
      // selection's edge, so the arrows move the playhead.
      if (named) {
        cuts.selected = null;
        cuts.selectedEdge = null;
      }
      // A band's edge: resizing that piece.
      const grip = (e.target as HTMLElement).closest<HTMLElement>("[data-grip]");
      const gripped =
        grip && pieces?.find((p) => p.id === Number(grip.closest<HTMLElement>("[data-piece]")?.dataset.piece));
      const side = grip?.dataset.grip as "start" | "end";
      const from = gripped && edgeRange(gripped, side);
      if (gripped && from) {
        e.preventDefault();
        const { start, end } = from;
        drag = { kind: "resize", id: gripped.id, side, x: e.clientX, from, start, end, moved: false };
        onpause();
        return;
      }
      const band = (e.target as HTMLElement).closest<HTMLElement>("[data-piece]");
      // The piece pressed on: its band, or where the waveform is.
      const piece = band
        ? pieces?.find((p) => p.id === Number(band.dataset.piece))
        : pieces?.find((p) => timeAt(e.clientX) >= p.start && timeAt(e.clientX) < p.end);
      e.preventDefault();
      // Alt on the waveform: a click picks the stretch there, a drag
      // carries it (or moves its piece, where no cut parts it: onMove).
      if (piece && !band && dragsOut(e)) {
        drag = alt(piece.id);
        return;
      }
      // A band: dragged, it moves in the timeline and is carried out past it.
      if (piece && band) {
        const index = pieces!.indexOf(piece);
        drag = { kind: "piece", id: piece.id, x: e.clientX, dx: 0, to: index, moved: false };
        return;
      }
      // A plain click on the timeline is on background: what's picked goes
      // (selection.svelte.ts), a stretch selected stays.
      background();
      drag = { kind: "scrub" };
      follow = true;
      onseek(timeAt(e.clientX));
      return;
    }
    if (marking && dragsOut(e)) {
      // A click picks the stretch there, a drag carries it (onMove).
      e.preventDefault();
      drag = alt();
      return;
    }
    const flag = (e.target as HTMLElement).closest<HTMLElement>("[data-mark]");
    const mark = flag && cuts.all.find((m) => m.id === Number(flag.dataset.mark));
    const chapter = (e.target as HTMLElement).closest<HTMLElement>("[data-chapter]");
    const band = chapter && cuts.all.find((m) => m.id === Number(chapter.dataset.chapter));
    const edge = (e.target as HTMLElement).closest<HTMLElement>("[data-edge]")?.dataset.edge as
      "start" | "end" | undefined;
    if (edge && cuts.selection) {
      // An edge of the selection: selected, to drag or move a frame at a time.
      drag = { kind: "edge", edge, at: cuts.selection[edge], x: e.clientX, moved: false };
      onpause();
      cuts.selectedEdge = edge;
      cuts.selected = null;
    } else if (band && !mark) {
      // A chapter's band: to its start, selected.
      cuts.selected = band.id;
      cuts.clearSelection();
      onseek(inFrame(band.start));
    } else if (mark) {
      drag = { kind: "mark", id: mark.id, at: mark.start, x: e.clientX, moved: false, away: false };
      onpause();
      cuts.selected = mark.id;
      cuts.clearSelection();
    } else {
      // Anywhere else lets go of the cut (and the selection's edge), and of
      // what's picked (a click on background), but not of the selection: I,
      // a click to move the playhead, then O.
      background();
      drag = { kind: "scrub" };
      cuts.selected = null;
      cuts.selectedEdge = null;
      follow = true;
      onseek(timeAt(e.clientX));
    }
    e.preventDefault();
  }

  /** What a drag of piece `id` is measured on: the piece as it is and, for one being moved, which there are, in order. */
  function measuredOn(id: number, moving: boolean): string {
    const piece = pieces?.find((p) => p.id === id);
    const { start, end } = piece?.range ?? { start: 0, end: piece ? piece.end - piece.start : 0 };
    return [start, end, ...(moving ? (pieces ?? []).map((p) => p.id) : [])].join();
  }
  let held: { drag: Drag; on: string } | null = null;
  // That changed while it's held, by an undo: let go, and nothing of it changed. (Another piece trimmed, as the
  // answer to the trim before this one comes, only puts it elsewhere.)
  $effect(() => {
    const now = drag?.kind === "piece" || drag?.kind === "resize" ? drag : null;
    const on = now && measuredOn(now.id, now.kind === "piece");
    if (now && held?.drag === now && held.on !== on) {
      if (now.kind === "resize") untrack(() => onpiece?.resizing?.(now.id, now.side, null));
      drag = null;
      held = null;
    } else held = now && { drag: now, on: on! };
  });

  // Gone while a piece's edge is held (its edit left, or emptied by an undo): let go.
  onDestroy(() => {
    if (drag?.kind === "resize") onpiece?.resizing?.(drag.id, drag.side, null);
  });

  /** Whether the pointer moving is a finger: a touch has no hover to share. */
  let touch = $state(false);

  function onMove(e: PointerEvent) {
    touch = e.pointerType === "touch";
    const over = (e.target as HTMLElement | null)?.closest?.<HTMLElement>("[data-mark], [data-chapter]");
    const id = over && root?.contains(over) ? Number(over.dataset.mark ?? over.dataset.chapter) : null;
    hoverMarkId = id;
    // Its row in the chapters and highlights pane lights too.
    markHover.point(mine && !touch && hoverMark ? hoverMark.id : null, pointer);
    const doing = (e.target as HTMLElement | null)?.closest?.<HTMLElement>("[data-activity]");
    hoverActivity = doing && root?.contains(doing) ? (activity[Number(doing.dataset.activity)] ?? null) : null;
    if (bar) {
      const box = bar.getBoundingClientRect();
      const inside = e.clientX >= box.left && e.clientX <= box.right && e.clientY >= box.top && e.clientY <= box.bottom;
      const top = (markLane ?? activityLane ?? lane)?.getBoundingClientRect().top;
      const inLane = top !== undefined && e.clientY >= top && e.clientY < box.top;
      const across = e.clientX >= box.left && e.clientX <= box.right;
      // Under a dialog or a menu, it isn't pointed at.
      const covered = e.target instanceof Element && !root?.contains(e.target);
      // Of `width`, a whole number, as the box's own may not be: the moment is then `timeAt`'s.
      const at = (Math.min(box.width, Math.max(0, e.clientX - box.left)) / box.width) * width;
      hover = (!covered && (inside || (inLane && across))) || drag ? at : null;
      // Resizing a piece: its own label says the times.
      if (drag?.kind === "resize") hover = null;
    }
    if (!drag) return;
    // Its release missed (outside the window, or during the system's drag):
    // let go where it was, and no carry begins with no button held.
    if (!holds(e, drag.kind === "view" ? 1 : 0)) return onUp();
    if (drag.kind === "alt") {
      if (Math.hypot(e.clientX - drag.x, e.clientY - drag.y) < DRAG_SLOP) return;
      const { at, piece: id, x: pressX } = drag;
      drag = null;
      const seg = segmentAt(at);
      if (marking) {
        // With no cuts, the whole video.
        const range = stretchAt(at, duration);
        if (range) void takeOut(range, e.clientX, e.clientY);
        return;
      }
      // A stretch between cuts in the piece goes as itself, not the whole
      // piece (picked with others, with them).
      const piece = pieces?.find((p) => p.id === id);
      if (!piece) return;
      const near = (a: number, b: number) => Math.abs(a - b) < 1e-6;
      if (seg && !(near(seg.start, piece.start) && near(seg.end, piece.end)))
        return void takeOut(seg, e.clientX, e.clientY);
      drag = { kind: "piece", id: piece.id, x: pressX, dx: 0, to: pieces!.indexOf(piece), moved: false };
      return onMove(e);
    }
    if (drag.kind === "view") {
      const dx = e.clientX - drag.x;
      const dy = e.clientY - drag.y;
      if (!drag.moved && Math.hypot(dx, dy) < DRAG_SLOP) return;
      drag.moved = true;
      follow = false;
      // Up zooms in, down out; the time grabbed stays under the pointer as it pans.
      const length = Math.min(duration, Math.max(SHORTEST, drag.span * Math.exp(dy / 120)));
      const box = bar!.getBoundingClientRect();
      const share = (e.clientX - box.left) / box.width;
      setView(drag.at - share * length, length);
      return;
    }
    if (drag.kind === "resize") {
      if (!drag.moved && Math.abs(e.clientX - drag.x) < DRAG_SLOP) return;
      drag.moved = true;
      // As far as the pointer went, in seconds of the view, on a frame.
      const by = ((e.clientX - drag.x) / bar!.getBoundingClientRect().width) * span;
      Object.assign(drag, edgeDragged(drag.from, drag.side, by, fps));
      onpiece?.resizing?.(drag.id, drag.side, drag.side === "start" ? drag.start : drag.end);
      return;
    }
    const t = timeAt(e.clientX);
    if (drag.kind === "piece") {
      // Pulled well above or below the timeline: carried out instead.
      const box = root!.getBoundingClientRect();
      if (e.clientY < box.top - CARRY_OFF || e.clientY > box.bottom + CARRY_OFF) {
        const { id, x: pressX } = drag;
        const piece = pieces?.find((p) => p.id === id);
        drag = null;
        if (piece) {
          const bounds = bar!.getBoundingClientRect();
          const from = new DOMRect(
            bounds.left + Math.max(0, x(piece.start)),
            bounds.top,
            Math.max(4, Math.min(width, x(piece.end)) - Math.max(0, x(piece.start))),
            HEIGHT,
          );
          // Back over the timeline, the same press moves it again.
          const back = (cx: number) => {
            drag = { kind: "piece", id, x: pressX, dx: cx - pressX, to: 0, moved: true };
            drag.to = insertionAt(id, timeAt(cx));
          };
          onpiece?.carry(id, e.clientX, e.clientY, from, { el: root!, back });
        }
        return;
      }
      if (!drag.moved && Math.abs(e.clientX - drag.x) < DRAG_SLOP) return;
      drag.moved = true;
      drag.dx = e.clientX - drag.x;
      drag.to = insertionAt(drag.id, t);
      return;
    }
    if (drag.kind === "scrub") {
      onseek(t);
    } else if (drag.kind === "edge") {
      if (!drag.moved && Math.abs(e.clientX - drag.x) < DRAG_SLOP) return;
      drag.moved = true;
      cuts.setEdge(drag.edge, frameStart(t, fps));
      drag.edge = cuts.selectedEdge ?? drag.edge;
      // The picture shows what the edge keeps: for an end, the frame before it.
      onseek(inFrame(edgeShows(drag.edge, cuts.selection?.[drag.edge] ?? frameStart(t, fps), fps)));
    } else if (drag.kind === "mark") {
      // Pulled well off the timeline (its lanes too), up or down: let go there, it's removed.
      const box = root!.getBoundingClientRect();
      drag.away = e.clientY < box.top - AWAY || e.clientY > box.bottom + AWAY;
      if (drag.away) {
        drag.moved = true;
        return;
      }
      if (!drag.moved && Math.abs(e.clientX - drag.x) < DRAG_SLOP) return;
      drag.moved = true;
      const { id } = drag;
      const mark = cuts.all.find((m) => m.id === id);
      drag.at = mark ? cuts.moved(mark, frameStart(t, fps)).start : frameStart(t, fps);
      onseek(inFrame(drag.at));
    }
  }

  /** Carries `range` (dragout.ts): to the clip bar, or out of the window as a clip's file;
   *  picked with others, what's picked (bulk.ts); picked alone, as it would unpicked.
   *  Grabbed from outside what's picked, the pick is let go, as a file manager's drag
   *  of a file not selected carries that file alone. On an edit's timeline it goes
   *  as a stretch of the edit (bulk.ts), not as a VOD's. */
  async function takeOut(range: { start: number; end: number }, px: number, py: number) {
    const from = boxOf(range);
    const seg: Snippet = { kind: "segment", start: range.start, end: range.end };
    const withOthers = snippets.has(seg);
    if (!withOthers) snippets.clear();
    grabbed = withOthers && snippets.size > 1 ? chosen.map((c) => ({ start: c.start, end: c.end })) : [range];
    try {
      if (withOthers && snippets.size > 1) await carryChosen(from, px, py);
      else if (!marking) await carrySnippets([seg], from, px, py);
      else if (vod) await carry({ vod, start: range.start, end: range.end, ownPlayer, levels, from, x: px, y: py });
    } finally {
      grabbed = [];
    }
  }

  /** How far off the timeline a cut is dragged to remove it. */
  const AWAY = 60;
  /** Where piece `id` would go, dropped at `t`: before the first other piece whose middle is past it. */
  function insertionAt(id: number, t: number): number {
    const others = (pieces ?? []).filter((p) => p.id !== id);
    const to = others.findIndex((p) => t < (p.start + p.end) / 2);
    return to < 0 ? others.length : to;
  }

  /** How far above or below an edit's timeline a piece is pulled to carry it out. */
  const CARRY_OFF = 40;

  // While an edge is dragged, the pieces past it move aside by as much as it
  // moved (later ones for an end, earlier ones for a start), in pixels.
  const resized = $derived(drag?.kind === "resize" && drag.moved ? drag : null);
  function aside(id: number): number {
    const r = resized;
    if (!r || !pieces || !width) return 0;
    const at = pieces.findIndex((p) => p.id === r.id);
    const i = pieces.findIndex((p) => p.id === id);
    const perSecond = width / span;
    if (r.side === "end" && i > at) return (r.end - r.from.end) * perSecond;
    if (r.side === "start" && i < at) return (r.start - r.from.start) * perSecond;
    return 0;
  }

  // Where the edge being resized is on the edit's timeline, for a guide down
  // the waveform there: what the edge lines up with shows, to the frame.
  const guideAt = $derived.by(() => {
    const r = resized;
    const piece = r && pieces?.find((p) => p.id === r.id);
    if (!r || !piece) return null;
    return r.side === "end" ? piece.end + (r.end - r.from.end) : piece.start + (r.start - r.from.start);
  });

  /** A time in a VOD to a tenth of a second: 1:02.4. */
  const tenths = (t: number) => formatFraction(t, 1);

  const inFrame = (cut: number) => frameAfter(cut, fps, duration);

  function onUp() {
    const done = drag;
    drag = null;
    if (done?.kind === "resize") {
      onpiece?.resizing?.(done.id, done.side, null);
      if (done.moved && (done.start !== done.from.start || done.end !== done.from.end)) {
        // By as much in its times as they are now: its VOD removed since the
        // press, it's of the stretch kept of it, which starts at 0. (A group's
        // end is then one that doesn't move, and the app says so.)
        const now = pieces?.find((p) => p.id === done.id)?.range ?? done.from;
        const start = Math.max(0, done.start + (now.start - done.from.start));
        onpiece?.resize(done.id, { ...done.from, start, end: done.end + (now.end - done.from.end) }, done.side);
      } else onpiece?.handled?.(done.id, done.side);
    }
    if (done?.kind === "piece") {
      // A click on a band goes to the piece, letting go of what's picked
      // as a click elsewhere on the timeline does, and of a stretch selected,
      // as a chapter's does: the keys then act on the piece, the one
      // outlined. A drag moves it.
      const piece = pieces?.find((p) => p.id === done.id);
      if (done.moved && pieces?.findIndex((p) => p.id === done.id) !== done.to) onpiece?.move(done.id, done.to);
      else if (!done.moved && piece) {
        background();
        cuts.clearSelection();
        onseek(piece.start);
      }
    }
    if (done?.kind === "alt") pickAt(done.at, done.how);
    if (done?.kind === "view" && !done.moved) {
      follow = true;
      setView(0, duration);
    }
    if (done?.kind === "edge" && !done.moved) onseek(inFrame(edgeShows(done.edge, done.at, fps)));
    if (done?.kind === "mark") {
      // A click on a flag selects the mark and shows its frame; a drag moves it.
      if (done.away) cuts.remove(done.id);
      else if (done.moved) cuts.move(done.id, done.at);
      else onseek(inFrame(done.at));
    }
  }

  function onWheel(e: WheelEvent) {
    e.preventDefault();
    // An edge held goes as far as the pointer did, in the view it was pressed in.
    if (drag?.kind === "resize") return;
    // With Shift, a Mac sends a mouse's wheel as sideways already.
    const sideways = e.shiftKey ? e.deltaY || e.deltaX : e.deltaX;
    if (Math.abs(sideways) > Math.abs(e.shiftKey ? 0 : e.deltaY)) {
      follow = false;
      setView(viewStart + (sideways / width) * span);
      return;
    }
    // Zoom about the time under the pointer, keeping it where it is.
    const at = timeAt(e.clientX);
    const share = (at - viewStart) / span;
    const length = Math.min(duration, Math.max(SHORTEST, span * Math.exp(e.deltaY / 300)));
    // A pan stays where it went; with all of it in view, it follows again.
    if (length >= duration) follow = true;
    setView(at - share * length, length);
  }

  // Embedded players (iframes) would take the pointer mid-drag otherwise.
  $effect(() => {
    if (!drag) return;
    document.body.classList.add("timeline-drag");
    return () => document.body.classList.remove("timeline-drag");
  });

  const hoverTime = $derived(hover === null || !width ? null : viewStart + (hover / width) * span);
  // Where an edit's pieces meet, and where one being moved would go.
  const joins = $derived(splits ?? (pieces ?? []).slice(1).map((p) => p.start));
  const insertAt = $derived.by(() => {
    if (drag?.kind !== "piece" || !drag.moved) return inserting;
    const id = drag.id;
    const others = (pieces ?? []).filter((p) => p.id !== id);
    return others[drag.to]?.start ?? others.at(-1)?.end ?? 0;
  });
  let hoverMarkId = $state<number | null>(null);
  // As it is now: renamed or deleted under the pointer, the tip says so.
  const hoverMark = $derived(cuts.all.find((m) => m.id === hoverMarkId && m.kind !== "cut") ?? null);
  let hoverActivity = $state.raw<Activity | null>(null);
  /** The pointer left the timeline, or a finger was lifted off it. */
  function onLeave() {
    if (drag) return;
    hover = null;
    hoverMarkId = null;
    hoverActivity = null;
    markHover.point(null, pointer);
  }

  // The moment the tip and the thumbnail show: the pointer's, or a
  // selection's edge being dragged (its end: the frame before it).
  const tipTime = $derived.by(() => {
    const s = cuts.selection;
    if (named && drag?.kind === "edge" && drag.moved && s) return edgeShows(drag.edge, s[drag.edge], fps);
    return hoverTime;
  });
  // A thumbnail where the footage plays from a file here (a file, a kept
  // video, an edit's pieces), while hovering, scrubbing or dragging an edge.
  const framed = $derived(
    !!memo &&
      (vod ? ownPlayer : true) &&
      !touch &&
      !hoverMark &&
      !hoverActivity &&
      (!drag || drag.kind === "scrub" || drag.kind === "edge"),
  );
  // Its exact frame, from the app's own player, once the pointer rests or
  // while it moves slowly; dragging, only at rest, since each move seeks the
  // player there and the picture itself shows that frame.
  const exact = new ExactFrame();
  $effect(() => {
    const doc = framed && hover !== null ? memo : undefined;
    const at = tipTime;
    const [rate, dragging] = [fps, !!drag];
    untrack(() => exact.want(doc, at, rate, dragging));
  });
  $effect(() => () => exact.clear());
  // The thumbnail's width, kept from one hover to the next (an empty box
  // until its frame comes), so the tip goes over it from the first move;
  // another VOD or edit starts with none.
  let frameWidth = $state(0);
  $effect(() => {
    void memoKey;
    untrack(() => (frameWidth = 0));
  });
  let tipWidth = $state(0);
  const spot = $derived(
    place(hover ?? 0, width, tipWidth, framed && hoverTime !== null && hover !== null ? frameWidth : 0),
  );

  // The moment under the pointer, marked on the transcript's minimap; and the
  // moment of the line or chat message under it there, marked here, a thin
  // line (cuts.svelte.ts `pointed`). Only on the VOD's or edit's own timeline.
  const mine = $derived(cuts.isOf(memo));
  $effect(() => {
    if (!mine || hoverTime === null || touch) return;
    cuts.pointed = { time: hoverTime, on: "timeline" };
    return () => {
      if (cuts.pointed?.on === "timeline") cuts.pointed = null;
    };
  });
  const pointedAt = $derived(mine && cuts.pointed?.on === "transcript" ? cuts.pointed.time : null);

  // The chapter or highlight pointed at, here or by its row in the chapters
  // and highlights pane (markHover.svelte.ts): its slice or glyph lit, and a
  // highlight pointed at in the pane drawn as one pointed at here is.
  const pointer = {};
  $effect(() => () => markHover.point(null, pointer));
  const hoveredId = $derived(mine ? markHover.id : null);
  const momentMark = $derived.by(() => {
    if (hoverMark?.kind === "highlight" && hoverMark.category) return hoverMark;
    if (hoverMark || hoveredId === null) return null;
    return cuts.highlights.find((h) => h.id === hoveredId) ?? null;
  });

  /** Where mark `m` is drawn: where it's being dragged to, while it is. */
  const placed = (m: Mark) => (drag?.kind === "mark" && drag.id === m.id ? drag.at : m.start);

  // Each chapter from its start to the next one's (or the end), as drawn.
  const chapterSpans = $derived.by(() => {
    const starts = cuts.chapters.map((c) => ({ chapter: c, start: placed(c) })).sort((a, b) => a.start - b.start);
    return starts.map((c, i) => ({ ...c, end: starts[i + 1]?.start ?? duration }));
  });
  const nowChapter = $derived(chapterSpans.findIndex((c) => time >= c.start && time < c.end));
  const label = (m: Mark) => m.text ?? (m.kind === "chapter" ? "Untitled chapter" : "Highlight");
  /** From an annotations import, rather than made here. */
  const imported = (m: Mark) => m.source === "annotations";
  // Imported chapters' turns in the two tints (0 or 1), in their order along the timeline.
  const chapterTurns = $derived.by(() => {
    const out = new Map<number, number>();
    for (const { chapter } of chapterSpans) if (imported(chapter)) out.set(chapter.id, out.size % 2);
    return out;
  });
  // A chapter's icon shows in its slice once the slice has room for it and a little of its title.
  const ICON_ROOM = 32;
  // The imported highlights in view, those closer than a glyph apart as one.
  const GLYPH_WIDTH = 14;
  const glyphs = $derived(
    crowds(
      named ? cuts.highlights.filter((h) => h.category && placed(h) >= viewStart && placed(h) <= viewStart + span) : [],
      (h) => x(placed(h)),
      // Not until the bar's width is known, when all would be at 0.
      width ? GLYPH_WIDTH : 0,
    ),
  );
  // How many more each glyph drawn stands for, by its highlight's id, for its tip.
  const crowded = $derived(new Map(glyphs.map((g) => [g.first.id, g.count - 1])));
  // What the VOD is doing when, from an import; nothing on an edit's timeline.
  $effect(() => annotated.load(vod?.id));
  const activity = $derived(vod ? (annotated.of(vod.id)?.activity ?? []) : []);
  /** A highlight's end, if it has one past its start: imported ones do. */
  const endOf = (m: Mark) => (m.end != null && m.end > m.start ? m.end : null);

  let root = $state<HTMLDivElement>();
  let lane = $state<HTMLDivElement>();
  let markLane = $state<HTMLDivElement>();
  let activityLane = $state<HTMLDivElement>();
</script>

<svelte:window
  onpointermove={onMove}
  onpointerup={onUp}
  onpointercancel={() => {
    if (drag?.kind === "resize") onpiece?.resizing?.(drag.id, drag.side, null);
    drag = null;
  }}
/>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="timeline" bind:this={root} onpointerleave={onLeave}>
  {#if pieces?.length}
    <div
      class="chapters lane"
      class:resizing={!!resized}
      class:windows={os === "windows"}
      bind:this={lane}
      onpointerdown={onDown}
    >
      {#each pieces as piece (piece.id)}
        {#if piece.end > viewStart && piece.start < viewStart + span}
          {@const moving = drag?.kind === "piece" && drag.id === piece.id && drag.moved ? drag : null}
          {@const sizing = drag?.kind === "resize" && drag.id === piece.id && drag.moved ? drag : null}
          <!-- Being resized: its dragged edge where the pointer took it. -->
          {@const from = sizing ? piece.start + (sizing.start - sizing.from.start) : piece.start}
          {@const to = sizing ? piece.end + (sizing.end - sizing.from.end) : piece.end}
          <div
            class="chapter piece"
            class:current={time >= piece.start && time < piece.end}
            class:selected={selectedPiece === piece.id}
            class:lifted={!!moving}
            class:sizing={!!sizing}
            class:lit={piece.lit}
            class:hole={piece.hole}
            class:group={piece.group}
            class:in-group={piece.inGroup}
            data-piece={piece.id}
            ondblclick={() => onpiece?.open?.(piece.id)}
            style:left={pct(Math.max(from, viewStart))}
            style:width={widthPct(Math.max(from, viewStart), Math.min(to, viewStart + span))}
            style:transform={moving
              ? `translateX(${moving.dx}px)`
              : aside(piece.id)
                ? `translateX(${aside(piece.id)}px)`
                : null}
            title="{piece.label}{piece.hole
              ? ' · its video was deleted: it plays as black and silence'
              : ''}{piece.group ? ' · double-click to open it' : ''}{piece.inGroup
              ? ' · double-click to close its group'
              : ''} · drag to move it (pull it off the timeline to carry it out){edgeRange(piece, 'start') ||
            edgeRange(piece, 'end')
              ? ', drag an edge to resize it'
              : ''}"
          >
            <!-- An edge out of view has none: the band's end there is only the view's. -->
            {#if edgeRange(piece, "start") && from >= viewStart - 1e-6}<span class="grip start" data-grip="start"
              ></span>{/if}
            {#if edgeRange(piece, "end") && to <= viewStart + span + 1e-6}<span class="grip end" data-grip="end"
              ></span>{/if}
            {#if sizing}
              <span class="sizes" class:at-end={sizing.side === "end"}
                >{piece.ends ? "" : `${tenths(sizing.start)} – ${tenths(sizing.end)} · `}{(to - from).toFixed(1)} s</span
              >
            {/if}
            {#if piece.loading !== undefined}
              <span class="loading" title="Downloading its footage">
                <Spinner size={10} />{Math.round(piece.loading * 100)}%
              </span>
            {/if}
            <span class="label">{piece.label}</span>
          </div>
        {/if}
      {/each}
      {#if insertAt !== null}
        <!-- Out of view, at that side. -->
        <span class="insert" style:left={pct(Math.min(Math.max(insertAt, viewStart), viewStart + span))}></span>
      {/if}
    </div>
  {/if}
  {#if named && chapterSpans.length}
    <div class="chapters" bind:this={markLane} onpointerdown={onDown}>
      {#each chapterSpans as { chapter, start, end }, i (chapter.id)}
        {#if end > viewStart && start < viewStart + span}
          {@const turn = chapterTurns.get(chapter.id)}
          {@const shownWidth = x(Math.min(end, viewStart + span)) - x(Math.max(start, viewStart))}
          <div
            class="chapter"
            class:current={i === nowChapter}
            class:selected={cuts.selected === chapter.id}
            class:hovered={hoveredId === chapter.id}
            class:imported={turn !== undefined}
            class:other={turn === 1}
            data-chapter={chapter.id}
            style:left={pct(Math.max(start, viewStart))}
            style:width={widthPct(Math.max(start, viewStart), Math.min(end, viewStart + span))}
            ondblclick={() => (cuts.editing = chapter.id)}
          >
            {#if chapter.icon && shownWidth >= ICON_ROOM}<span class="icon" aria-hidden="true">{chapter.icon}</span
              >{/if}
            <span class="label" class:untitled={!chapter.text}>{label(chapter)}</span>
          </div>
          {#if start >= viewStart}
            <span
              class="chapter-start"
              class:selected={cuts.selected === chapter.id}
              class:away={drag?.kind === "mark" && drag.id === chapter.id && drag.away}
              data-mark={chapter.id}
              style:left={pct(start)}
            ></span>
          {/if}
        {/if}
      {/each}
    </div>
  {/if}
  {#if activity.length}
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div class="activity" bind:this={activityLane} onpointerdown={onDown}>
      {#each activity as a, i (i)}
        {#if a.end > viewStart && a.start < viewStart + span}
          <span
            class="doing"
            class:lit={hoverActivity === a}
            data-activity={i}
            style:left={pct(Math.max(a.start, viewStart))}
            style:width={widthPct(Math.max(a.start, viewStart), Math.min(a.end, viewStart + span))}
            style:background={activityColor(a.kind)}
          ></span>
        {/if}
      {/each}
    </div>
  {/if}
  <div
    class="scrubber"
    class:panning={drag?.kind === "view"}
    class:resizing={!!resized}
    data-view-start={viewStart}
    data-span={span}
    bind:this={bar}
    bind:clientWidth={width}
    onpointerdown={onDown}
    onmousedown={(e) => e.button === 1 && e.preventDefault()}
    onauxclick={(e) => e.button === 1 && e.preventDefault()}
    onwheel={onWheel}
  >
    <canvas bind:this={canvas} style:height="{HEIGHT}px"></canvas>
    {#each ticks as t (t)}
      <span class="tick" style:left={pct(t)}>{formatTime(t)}</span>
    {/each}
    {#each vod?.muted ?? [] as [from, to] (from)}
      {#if to > viewStart && from < viewStart + span}
        <!-- Muted by its site: silent, so its waveform is flat. The tip says so. -->
        <div
          class="muted-by-site"
          data-muted="{from} {to}"
          style:left={pct(Math.max(from, viewStart))}
          style:width={widthPct(Math.max(from, viewStart), Math.min(to, viewStart + span))}
        ></div>
      {/if}
    {/each}
    {#if named && current && current.end > viewStart && current.start < viewStart + span}
      <div
        class="between"
        style:left={pct(Math.max(current.start, viewStart))}
        style:width={widthPct(Math.max(current.start, viewStart), Math.min(current.end, viewStart + span))}
      ></div>
    {/if}
    <!-- The selection (cuts.svelte.ts), a VOD's or an edit's, with its edges to drag. -->
    {#if named && cuts.selection && cuts.selection.end > viewStart && cuts.selection.start < viewStart + span}
      {@const picked = cuts.selection}
      <div
        class="selection"
        style:left={pct(Math.max(picked.start, viewStart))}
        style:width={widthPct(Math.max(picked.start, viewStart), Math.min(picked.end, viewStart + span))}
        title={marking
          ? `Selected: Split${keyHint("cut.here")} cuts both ends`
          : `Selected: Delete${keyHint("edit.remove")} takes it out, Split${keyHint("cut.here")} cuts both ends`}
      ></div>
      {#each ["start", "end"] as const as edge (edge)}
        {#if picked[edge] >= viewStart && picked[edge] <= viewStart + span}
          <span
            class="cut pick"
            class:selected={cuts.selectedEdge === edge}
            data-edge={edge}
            style:left={pct(picked[edge])}
            title="The selection's {edge} · drag to move it"
            >{#if cuts.selectedEdge === edge}<span class="foot"></span>{/if}</span
          >
        {/if}
      {/each}
    {/if}
    {#each chosen as seg (`${seg.start} ${seg.end}`)}
      {#if seg.end > viewStart && seg.start < viewStart + span}
        {@const n = snippets.number(seg)}
        <!-- A stretch picked, with its place in the order while two or more are. -->
        <div
          class="chosen"
          data-segment="{seg.start} {seg.end}"
          style:left={pct(Math.max(seg.start, viewStart))}
          style:width={widthPct(Math.max(seg.start, viewStart), Math.min(seg.end, viewStart + span))}
        >
          {#if n !== null}<span class="order">{n}</span>{/if}
        </div>
      {/if}
    {/each}
    {#each pending as w, i (i)}
      {@const from = Math.max(w.start + w.done, viewStart)}
      {@const to = Math.min(w.end, viewStart + span)}
      {#if to > from}
        <!-- Not downloaded yet: darker, until the download reaches it. -->
        <div class="pending" style:left={pct(from)} style:width={widthPct(from, to)}></div>
      {/if}
    {/each}
    {#each ranges as r, i (i)}
      {#if r.end > viewStart && r.start < viewStart + span}
        <div
          class="lit used"
          style:left={pct(Math.max(r.start, viewStart))}
          style:width={widthPct(Math.max(r.start, viewStart), Math.min(r.end, viewStart + span))}
        ></div>
      {/if}
    {/each}
    {#each grabbed as g (`${g.start} ${g.end}`)}
      {#if g.end > viewStart && g.start < viewStart + span}
        <!-- A stretch an Alt-drag carries. -->
        <div
          class="grabbed"
          data-segment="{g.start} {g.end}"
          style:left={pct(Math.max(g.start, viewStart))}
          style:width={widthPct(Math.max(g.start, viewStart), Math.min(g.end, viewStart + span))}
        ></div>
      {/if}
    {/each}
    {#each [...highlight, removing] as lit, i (i)}
      {#if lit && lit.end > viewStart && lit.start < viewStart + span}
        <div
          class="lit"
          class:removing={i === highlight.length}
          style:left={pct(Math.max(lit.start, viewStart))}
          style:width={widthPct(Math.max(lit.start, viewStart), Math.min(lit.end, viewStart + span))}
        ></div>
      {/if}
    {/each}
    {#each marking ? clips.shown : [] as clip (clip.id)}
      {#if clip.end > viewStart && clip.start < viewStart + span}
        <!-- A clip made, on the clip bar (one deleted may be kept off it, for an undo): an underline along its stretch. -->
        <span
          class="made {clip.status}"
          style:left={pct(Math.max(clip.start, viewStart))}
          style:width={widthPct(Math.max(clip.start, viewStart), Math.min(clip.end, viewStart + span))}
          title="Clip: {clip.title}"
        ></span>
      {/if}
    {/each}
    {#if guideAt !== null && guideAt >= viewStart && guideAt <= viewStart + span}
      <!-- The edge of the piece being resized, down the waveform. -->
      <span class="size-guide" style:left={pct(guideAt)}></span>
    {/if}
    {#if going !== null && going >= viewStart && going <= viewStart + span}
      <span class="playhead going" style:left={pct(going)}></span>
    {/if}
    {#if actual >= viewStart && actual <= viewStart + span}
      <span class="playhead" style:left={pct(actual)}></span>
    {/if}
    {#each joins ?? [] as join (join)}
      {#if join > viewStart && join < viewStart + span}
        <span class="join" style:left={pct(join)}></span>
      {/if}
    {/each}
    {#each named ? cuts.list : [] as mark (mark.id)}
      {@const at = drag?.kind === "mark" && drag.id === mark.id ? drag.at : mark.start}
      {#if at >= viewStart && at <= viewStart + span}
        <span
          class="cut"
          class:selected={cuts.selected === mark.id}
          class:plain={!!cuts.selection}
          class:away={drag?.kind === "mark" && drag.id === mark.id && drag.away}
          data-mark={mark.id}
          style:left={pct(at)}
          title="Cut at {formatTime(at)} · drag to move it, or off the timeline to remove it"
        >
          {#if cuts.selected === mark.id}<span class="foot"></span>{/if}
        </span>
      {/if}
    {/each}
    {#if momentMark}
      {@const at = placed(momentMark)}
      {@const until = endOf(cuts.moved(momentMark, at))}
      <!-- The highlight pointed at: a line at its start, and its stretch to its end. -->
      {#if until !== null && until > viewStart && at < viewStart + span}
        <span
          class="moment"
          style:left={pct(Math.max(at, viewStart))}
          style:width={widthPct(Math.max(at, viewStart), Math.min(until, viewStart + span))}
        ></span>
      {/if}
      {#if at >= viewStart && at <= viewStart + span}
        <span class="moment-line" style:left={pct(at)}></span>
      {/if}
    {/if}
    {#each glyphs as { first: h, count, members } (h.id)}
      <!-- An imported highlight: its kind's emoji, with how many it stands for when they crowd. -->
      <span
        class="emoji"
        class:selected={cuts.selected === h.id}
        class:hovered={hoveredId !== null && members.some((m) => m.id === hoveredId)}
        class:away={drag?.kind === "mark" && drag.id === h.id && drag.away}
        data-mark={h.id}
        data-category={h.category}
        data-count={count}
        style:left={pct(placed(h))}
        ondblclick={() => (cuts.editing = h.id)}
        >{highlightGlyph(h.category)}{#if count > 1}<span class="crowd">{count}</span>{/if}</span
      >
    {/each}
    {#each named ? cuts.highlights : [] as h (h.id)}
      {@const at = placed(h)}
      {#if at >= viewStart && at <= viewStart + span}
        {#if !h.category}
          <span
            class="star"
            class:selected={cuts.selected === h.id}
            class:hovered={hoveredId === h.id}
            class:away={drag?.kind === "mark" && drag.id === h.id && drag.away}
            data-mark={h.id}
            style:left={pct(at)}
            ondblclick={() => (cuts.editing = h.id)}
          ></span>
        {/if}
      {/if}
    {/each}
    {#if hoverTime !== null && hover !== null}
      <span class="hover" style:left="{hover}px"></span>
    {/if}
    {#if pointedAt !== null && pointedAt >= viewStart && pointedAt <= viewStart + span}
      <span class="pointed" style:left={pct(pointedAt)}></span>
    {/if}
    {#if hoverTime !== null && hover !== null}
      {#if framed && memo && tipTime !== null}
        <ScrubFrame
          doc={memo}
          time={tipTime}
          within={nearWithin(span, width)}
          left={spot.frame ?? 0}
          exact={exact.frame}
          bind:shown={frameWidth}
        />
      {/if}
      <span
        class="tip"
        class:wide={!!hoverMark || !!hoverActivity}
        class:noted={!!hoverMark?.note}
        bind:offsetWidth={tipWidth}
        style:left={`${spot.tip}px`}
        >{#if hoverMark}<strong>{label(hoverMark)}</strong>
          {formatTime(placed(hoverMark))}{#if endOf(hoverMark) !== null}–{formatTime(
              endOf(hoverMark)!,
            )}{/if}{#if hoverMark.note}<span class="why">{hoverMark.note}</span
            >{/if}{#if crowded.get(hoverMark.id)}<span class="why"
              >{crowded.get(hoverMark.id)} more close by: zoom in to see them</span
            >{/if}{:else if hoverActivity}<strong>{activityLabel(hoverActivity)}</strong>
          {formatTime(hoverActivity.start)}–{formatTime(hoverActivity.end)}{:else}{formatTime(
            tipTime ?? hoverTime,
          )}{#if vod && mutedAt(vod.muted, tipTime ?? hoverTime)}
            · Muted by {siteName(vod)}{/if}{/if}</span
      >
    {/if}
  </div>
</div>

<MarkEditor {root} fallback={bar} />

<style>
  .timeline {
    position: relative;
  }

  /* Chapters: a band each, from its start to the next one's. */
  .chapters {
    position: relative;
    height: 20px;
    margin-bottom: 3px;
    cursor: pointer;
    user-select: none;
    touch-action: none;
  }

  .chapter {
    position: absolute;
    top: 0;
    bottom: 0;
    display: flex;
    align-items: center;
    padding: 0 6px 0 8px;
    overflow: hidden;
    border-radius: 3px;
    background: var(--surface-2);
    box-shadow: inset 2px 0 0 var(--chapter);
    font-size: 11px;
    color: var(--muted);
  }

  .chapter.current {
    background: color-mix(in srgb, var(--chapter) 16%, var(--surface-2));
    color: var(--text);
  }

  /* An imported chapter: a gray slice, the next one a shade darker so
     neighbours part, the one playing darker still. A chapter has no colour
     of its own: colour on the timeline means a person, a played stretch or
     an event. */
  .chapter.imported {
    background: color-mix(in srgb, var(--muted) 16%, transparent);
    box-shadow: none;
    color: var(--text);
  }

  .chapter.imported.other {
    background: color-mix(in srgb, var(--muted) 26%, transparent);
  }

  .chapter.imported.current {
    background: color-mix(in srgb, var(--muted) 40%, transparent);
  }

  /* Pointed at, here or by its row in the chapters and highlights pane. */
  .chapter.hovered {
    box-shadow: inset 0 0 0 1px var(--text);
  }

  .chapter.selected {
    box-shadow:
      inset 2px 0 0 var(--picked),
      inset 0 0 0 1px var(--picked);
  }

  /* An imported chapter's emoji, before its title. */
  .chapter .icon {
    flex: none;
    margin-right: 4px;
    font-family: "Apple Color Emoji", "Segoe UI Emoji", "Noto Color Emoji", sans-serif;
    font-size: 12px;
  }

  .label {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .label.untitled {
    font-style: italic;
  }

  /* An edit's pieces: bands to select and move. */
  .piece {
    cursor: grab;
    padding-right: 2px;
    box-shadow: inset 2px 0 0 var(--cut);
  }

  .piece.lit {
    background: var(--accent-soft);
    box-shadow:
      inset 2px 0 0 var(--cut),
      inset 0 0 0 1px var(--accent);
  }

  /* A group: a clip dropped in, shown as one. */
  .piece.group {
    box-shadow:
      inset 2px 0 0 var(--cut),
      inset 0 -3px 0 color-mix(in srgb, var(--accent) 45%, transparent);
  }

  /* The group open: its pieces, one by one. */
  .piece.in-group {
    background: color-mix(in srgb, var(--accent) 12%, transparent);
  }

  /* Its video deleted: plays as black and silence. */
  .piece.hole {
    background: repeating-linear-gradient(
      -45deg,
      transparent 0 4px,
      color-mix(in srgb, var(--cut) 30%, transparent) 4px 8px
    );
  }

  .piece.lifted {
    z-index: 2;
    opacity: 0.85;
    cursor: grabbing;
    box-shadow:
      inset 2px 0 0 var(--cut),
      var(--shadow);
  }

  .piece .label {
    flex: 1;
    min-width: 0;
  }

  /* A band's edges, to resize it by. */
  .grip {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 6px;
    z-index: 1;
  }

  /* One-way cursors: the system's, which follow the user's cursor theme. */
  .grip.start {
    left: 0;
    cursor: w-resize;
  }

  .grip.end {
    right: 0;
    cursor: e-resize;
  }

  /* Windows has none (its w-resize and e-resize are two-way arrows), so
     they're drawn: an arrow from inside the piece pointing at its edge, |<-
     and ->|, white with a black outline like Windows' own pointer, and its
     size: at the top of a 32 px box, about 11 px tall, the hotspot on the
     bar's middle (Windows' IDC_SIZEWE: 23 x 9 at the top, hotspot 11,4). */
  .lane.windows .grip.start {
    cursor:
      url("data:image/svg+xml,%3Csvg%20xmlns='http://www.w3.org/2000/svg'%20width='32'%20height='32'%3E%3Cg%20stroke='black'%20stroke-width='4'%20stroke-linecap='square'%3E%3Cpath%20d='M3%202V8'/%3E%3Cpath%20d='M10%205H18'/%3E%3C/g%3E%3Cpath%20d='M5.5%205L10.5%200.5V9.5Z'%20fill='white'%20stroke='black'/%3E%3Cg%20stroke='white'%20stroke-width='2'%20stroke-linecap='square'%3E%3Cpath%20d='M3%202V8'/%3E%3Cpath%20d='M10%205H18'/%3E%3C/g%3E%3C/svg%3E")
        3 5,
      w-resize;
  }

  .lane.windows .grip.end {
    cursor:
      url("data:image/svg+xml,%3Csvg%20xmlns='http://www.w3.org/2000/svg'%20width='32'%20height='32'%3E%3Cg%20stroke='black'%20stroke-width='4'%20stroke-linecap='square'%3E%3Cpath%20d='M19%202V8'/%3E%3Cpath%20d='M4%205H12'/%3E%3C/g%3E%3Cpath%20d='M16.5%205L11.5%200.5V9.5Z'%20fill='white'%20stroke='black'/%3E%3Cg%20stroke='white'%20stroke-width='2'%20stroke-linecap='square'%3E%3Cpath%20d='M19%202V8'/%3E%3Cpath%20d='M4%205H12'/%3E%3C/g%3E%3C/svg%3E")
        19 5,
      e-resize;
  }

  .piece:hover .grip,
  .piece.sizing .grip {
    background: color-mix(in srgb, var(--cut) 45%, transparent);
  }

  .piece.sizing {
    z-index: 2;
    overflow: visible;
  }

  /* While resizing, pieces moved aside stay within the timeline's sides (the
     label above the band still shows). */
  .lane.resizing {
    clip-path: inset(-40px 0 0 0);
  }

  /* While resizing, the waveform is as it was until it's let go: dimmed. */
  .scrubber.resizing canvas {
    opacity: 0.35;
  }

  /* While resizing: the piece's new stretch of its VOD (a group's new length), above the band. */
  .sizes {
    position: absolute;
    bottom: calc(100% + 4px);
    left: 0;
    padding: 2px 6px;
    border-radius: var(--radius-sm);
    background: var(--text);
    color: var(--bg);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
    pointer-events: none;
  }

  .sizes.at-end {
    left: auto;
    right: 0;
  }

  .lane .insert {
    position: absolute;
    top: -2px;
    bottom: -2px;
    width: 2px;
    margin-left: -1px;
    background: var(--accent);
    z-index: 3;
  }

  /* A chapter's start, to grab and move. */
  .chapter-start {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 9px;
    margin-left: -4px;
    z-index: 1;
  }

  .chapter-start.away {
    opacity: 0.35;
  }

  /* What the VOD is doing (an import's): a thin band under the chapters, each
     stretch in its kind's colour. */
  .activity {
    position: relative;
    height: 4px;
    margin-bottom: 3px;
    cursor: pointer;
    touch-action: none;
  }

  /* Taller where it's pointed at, so a thin band is easy to hit. */
  .activity::before {
    content: "";
    position: absolute;
    inset: -3px 0;
  }

  .doing {
    position: absolute;
    top: 0;
    bottom: 0;
    border-radius: 2px;
    opacity: 0.75;
    /* A hair apart from the next one. */
    box-shadow: inset -1px 0 0 var(--bg);
  }

  .doing.lit {
    opacity: 1;
  }

  /* An imported highlight: its kind's emoji on the bar's upper part (under the
     time labels), centred on its start. */
  .emoji {
    position: absolute;
    top: 12px;
    width: 16px;
    height: 16px;
    margin-left: -8px;
    border-radius: 50%;
    font-family: "Apple Color Emoji", "Segoe UI Emoji", "Noto Color Emoji", sans-serif;
    font-size: 13px;
    line-height: 16px;
    text-align: center;
    cursor: pointer;
    z-index: 3;
  }

  .emoji.hovered {
    box-shadow: 0 0 0 2px var(--text);
  }

  .emoji.selected {
    box-shadow: 0 0 0 2px var(--picked);
  }

  .emoji.away {
    opacity: 0.35;
  }

  /* How many highlights a glyph stands for, at its lower right. */
  .crowd {
    position: absolute;
    left: 11px;
    top: 9px;
    min-width: 11px;
    padding: 0 2px;
    box-sizing: border-box;
    border-radius: 6px;
    background: var(--text);
    color: var(--surface);
    font-family: var(--font);
    font-size: 9px;
    font-weight: 700;
    line-height: 11px;
    text-align: center;
    pointer-events: none;
  }

  /* The highlight pointed at: its start, and its stretch to its end. */
  .moment-line {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 2px;
    margin-left: -1px;
    background: var(--text);
    pointer-events: none;
    z-index: 1;
  }

  .moment {
    position: absolute;
    top: 0;
    bottom: 0;
    background: color-mix(in srgb, var(--text) 14%, transparent);
    pointer-events: none;
  }

  /* A highlight: a star on the timeline's top edge. */
  .star {
    position: absolute;
    top: -6px;
    width: 13px;
    height: 13px;
    margin-left: -6.5px;
    background: var(--highlight);
    clip-path: polygon(50% 0, 61% 35%, 98% 35%, 68% 57%, 79% 91%, 50% 70%, 21% 91%, 32% 57%, 2% 35%, 39% 35%);
    cursor: ew-resize;
    z-index: 3;
  }

  .star.hovered {
    background: var(--text);
  }

  .star.selected {
    background: var(--picked);
  }

  .star.away {
    opacity: 0.35;
  }

  .tip.wide {
    max-width: 320px;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .tip strong {
    font-weight: 600;
  }

  /* A highlight's why, under its title: wrapped, the tip as wide as it needs up to its most. */
  .tip.noted {
    white-space: normal;
    width: max-content;
  }

  .tip .why {
    display: block;
    margin-top: 1px;
    opacity: 0.85;
  }

  .scrubber.panning {
    cursor: grabbing;
  }

  .scrubber {
    --played: var(--accent);
    --unplayed: color-mix(in srgb, var(--muted) 50%, transparent);
    position: relative;
    height: 48px;
    border-radius: var(--radius-sm);
    background: var(--surface-2);
    cursor: pointer;
    touch-action: none;
    user-select: none;
  }

  canvas {
    position: absolute;
    inset: 0;
    width: 100%;
    border-radius: inherit;
  }

  .tick {
    position: absolute;
    top: 0;
    padding: 1px 0 0 3px;
    border-left: 1px solid var(--border);
    height: 10px;
    font-size: 9px;
    line-height: 1;
    color: var(--muted);
    font-variant-numeric: tabular-nums;
    pointer-events: none;
    white-space: nowrap;
  }

  /* A stretch an Alt-drag carries: dashed, so it reads apart from the
     picked ones' solid outline. */
  .grabbed {
    position: absolute;
    top: 0;
    bottom: 0;
    background: color-mix(in srgb, var(--accent) 14%, transparent);
    border: 2px dashed var(--accent);
    border-radius: 3px;
    pointer-events: none;
  }

  /* The stretch Clip would take. */
  .lit {
    position: absolute;
    top: 0;
    bottom: 0;
    background: color-mix(in srgb, var(--accent) 18%, transparent);
    box-shadow: inset 0 0 0 1px var(--accent);
    border-radius: 3px;
    pointer-events: none;
  }

  /* Muted by its site: slanted lines, apart from the plain dark of what isn't here yet. */
  .muted-by-site {
    position: absolute;
    top: 0;
    bottom: 0;
    background: repeating-linear-gradient(
      -45deg,
      color-mix(in srgb, var(--muted) 45%, transparent) 0 1.5px,
      transparent 1.5px 7px
    );
    pointer-events: none;
  }

  /* Footage not downloaded yet: an edit's, or a VOD's video playing as it downloads. */
  .pending {
    position: absolute;
    top: 0;
    bottom: 0;
    background: color-mix(in srgb, #000 38%, transparent);
    pointer-events: none;
  }

  .piece .loading {
    display: inline-flex;
    flex: none;
    align-items: center;
    gap: 3px;
    margin-right: 4px;
    font-size: 10px;
    font-variant-numeric: tabular-nums;
    color: var(--muted);
  }

  /* What an edit plays of the VOD, while its link is hovered. */
  .lit.removing {
    background: color-mix(in srgb, var(--danger) 18%, transparent);
    box-shadow: inset 0 0 0 1px var(--danger);
  }

  .lit.used {
    background: color-mix(in srgb, var(--chapter) 22%, transparent);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--chapter) 80%, transparent);
    border-radius: 2px;
  }

  .made {
    position: absolute;
    bottom: 1px;
    height: 3px;
    min-width: 2px;
    border-radius: 2px;
    background: var(--accent);
    pointer-events: none;
  }

  .made.waiting,
  .made.cutting {
    opacity: 0.5;
  }

  .made.error {
    background: var(--danger);
  }

  /* A cut: a line between two frames, with a notch at the top to grab. */
  .cut {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 13px;
    margin-left: -6px;
    z-index: 1;
    --color: var(--cut);
  }

  .cut::before {
    content: "";
    position: absolute;
    top: 0;
    bottom: 0;
    left: 6px;
    width: 1px;
    background: var(--color);
  }

  .cut::after {
    content: "";
    position: absolute;
    top: 0;
    left: 1px;
    border-left: 5.5px solid transparent;
    border-right: 5.5px solid transparent;
    border-top: 8px solid var(--color);
  }

  /* A selection's edges: its color (a notch at the bottom too once selected). */
  .cut.pick {
    --color: var(--pick);
  }

  /* Selected (a cut, or a selection's edge): its own color, and a notch at
     the bottom, so it's told apart by shape as well as color. */
  .cut.selected {
    --color: var(--picked);
    z-index: 2;
  }

  /* While there's a selection, cuts are plain lines: its edges are the ones with notches. */
  .cut.plain:not(.selected)::after {
    display: none;
  }

  /* Dragged off the timeline: removed when let go. */
  .cut.away {
    opacity: 0.35;
  }

  .cut.away::before {
    background: repeating-linear-gradient(var(--color) 0 4px, transparent 4px 7px);
  }

  .foot {
    position: absolute;
    bottom: 0;
    left: 1px;
    border-left: 5.5px solid transparent;
    border-right: 5.5px solid transparent;
    border-bottom: 8px solid var(--color);
  }

  /* The stretch between two cuts the playhead is in. */
  .between {
    position: absolute;
    top: 0;
    bottom: 0;
    background: color-mix(in srgb, var(--cut) 16%, transparent);
    pointer-events: none;
  }

  /* A stretch picked with others (Ctrl- or Shift-click), its number in the order on it. */
  .chosen {
    position: absolute;
    top: 0;
    bottom: 0;
    background: color-mix(in srgb, var(--accent) 22%, transparent);
    box-shadow: inset 0 0 0 2px var(--accent);
    border-radius: 3px;
    pointer-events: none;
  }

  .chosen .order {
    position: absolute;
    top: 3px;
    left: 4px;
  }

  /* A stretch selected in the transcript, waiting for Clip. */
  .selection {
    position: absolute;
    top: 0;
    bottom: 0;
    background: color-mix(in srgb, var(--pick) 20%, transparent);
    pointer-events: none;
  }

  /* Where an edit's pieces meet. */
  .join {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 1px;
    background: var(--cut);
    pointer-events: none;
  }

  /* The edge of a piece being resized, carried down across the waveform. */
  .size-guide {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 0;
    border-left: 1px dashed var(--text);
    pointer-events: none;
  }

  .playhead {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 2px;
    margin-left: -1px;
    background: var(--text);
    pointer-events: none;
  }

  /* Where it's going, while the picture isn't there yet. */
  .playhead.going {
    opacity: 0.35;
  }

  .hover {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 1px;
    background: color-mix(in srgb, var(--text) 35%, transparent);
    pointer-events: none;
  }

  /* The moment of the line or chat message the pointer is over in the transcript. */
  .pointed {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 1px;
    background: var(--accent);
    pointer-events: none;
  }

  /* Inside the bar's top edge, as the thumbnail is, rather than above
     it: above, it would rise into the picture's box, where the app's own
     player draws over the page. In the bar, not over a lane above it, so
     it's where the hover line and the waveform it points at are. */
  .tip {
    position: absolute;
    top: 2px;
    padding: 2px 6px;
    border-radius: var(--radius-sm);
    background: var(--text);
    color: var(--surface);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
    pointer-events: none;
    white-space: nowrap;
    /* Over the highlights' emoji and stars, which it would otherwise cut through. */
    z-index: 4;
  }
</style>
