<script lang="ts">
  // An edit (edits.svelte.ts), opened from its row in the library's list, in the
  // player's place and laid out like it: the picture (editPlayer.ts, the app's
  // own player playing its pieces one after another), the timeline in the edit's own time with its
  // pieces' waveforms and the joins between them, and the same controls,
  // where Split puts a cut at the playhead (as on a VOD) and Remove
  // takes out the stretch there between cuts, which become a real
  // split, or else the piece (Delete, too); Render, at the top beside the
  // rendered video, makes it. Its pieces
  // are bands in the timeline's lane (Scrubber.svelte): clicked to go to,
  // dragged to move (pulled off the timeline, carried out), their edges dragged to resize. Under it, the edit's
  // transcript, only what plays: a click on a line plays from it, and lines
  // selected are a slice of the timeline that Delete takes out as any other.

  import { onDestroy, onMount, untrack } from "svelte";
  import { api, type Doc, type EditPiece, type PlayerStretch, type Vod } from "./api";
  import { keysForApp } from "./demo";
  import { is, keyHint, labelOf } from "./keys.svelte";
  import { editShortcuts, forPlayer, isEscape, markFramesOf, transportKey } from "./playerKeys";
  import { carry, dragEditOut, dropsInEdit, holdToCarry, rectOf, type CarryHome, type Insertion } from "./dragout";
  import { drivePlayer } from "./drivePlayer.svelte";
  import { latest } from "./latest";
  import { pressToDrag } from "./pressToDrag";
  import { playsFromFile } from "./platform";
  import { EditPlayer, type EditPlayback } from "./editPlayer";
  import { clips } from "./clips.svelte";
  import ClipStrip from "./ClipStrip.svelte";
  import { cuts, edgeNudged, edgeRange, markKey, type PieceRange } from "./cuts.svelte";
  import { EditCaptions } from "./editCaptions.svelte";
  import { edits, type Taken } from "./edits.svelte";
  import { ffmpeg } from "./ffmpeg.svelte";
  import { EditWaveform } from "./editWaveform.svelte";
  import Icon from "./Icon.svelte";
  import { cueAt, frameStart, playedLength, playedSpans, stretchIn } from "./media";
  import { prefs } from "./playerPrefs.svelte";
  import PlayerBar, { toggleMute } from "./PlayerBar.svelte";
  import PlayerPanel from "./PlayerPanel.svelte";
  import { PlayerReading } from "./playerReading.svelte";
  import { formatFraction, os } from "./platform";
  import Scrubber, { type LanePiece } from "./Scrubber.svelte";
  import Spinner from "./Spinner.svelte";
  import { toast } from "./toasts.svelte";
  import { undoOf } from "./undo";
  import { hasVideo, removeEntries, showEditFile } from "./actions";
  import { nav } from "./nav.svelte";
  import * as overlay from "./screenOverlay";
  import { carryChosen, carrySnippets, chosenClips, chosenSegments, clipSegments, onSelected } from "./bulk";
  import { count, snippets } from "./selection.svelte";
  import { legendBindings } from "./copyPaste";
  import { copying } from "./showing";

  let {
    vods,
    onopenvod,
  }: {
    /** The library's VODs, for carrying a piece out (its ghost, its VOD). */
    vods: Map<number, Vod>;
    /** Opens VOD `vodId` with the playhead at `at` (a source link was followed). */
    onopenvod: (vodId: number, at: number) => void;
  } = $props();

  const edit = $derived(edits.open);
  // Only its id: the edit itself is another at each news of it.
  const editId = $derived(edit?.id);
  const pieces = $derived(edits.pieces);
  // Its footage all in files here: a clip of it dragged out is made from the press.
  $effect(() => {
    edits.footageHere =
      pieces.length > 0 &&
      pieces.every((p) => {
        const vod = vods.get(p.vod_id);
        return !!vod && playsFromFile(vod);
      });
  });

  // The name, written in place: put back when the saved name changes, not
  // whenever the edit's news comes (a render's), which would undo typing.
  let title = $state("");
  // (Keyed by the edit too: another edit of the same name gets its own.)
  const saved = $derived(`${edit?.id ?? ""}\u0000${edit?.title ?? ""}`);
  $effect(() => {
    void saved;
    title = untrack(() => edit?.title ?? "");
  });
  function rename() {
    if (edit && title.trim() && title.trim() !== edit.title) edits.rename(edit.id, title);
    else title = edit?.title ?? "";
  }

  // What plays: each piece's spans (its VOD's time), one after another.
  type Played = { piece: EditPiece; at: number; vodFrom: number; length: number };
  const segments = $derived.by(() => {
    const out: Played[] = [];
    let at = 0;
    for (const piece of pieces) {
      for (const [a, b] of playedSpans(piece.start, piece.end)) {
        out.push({ piece, at, vodFrom: a, length: b - a });
        at += b - a;
      }
    }
    return out;
  });
  const total = $derived(segments.reduce((sum, s) => sum + s.length, 0));
  // How long its timeline is, for what selects all of it (Ctrl+A: bulk.ts).
  $effect(() => {
    if (edit && cuts.isOf({ kind: "edit", id: edit.id })) cuts.length = total;
  });
  // The real splits: wherever what plays jumps, between pieces.
  const joins = $derived(segments.slice(1).map((s) => s.at));

  const waveform = new EditWaveform(() =>
    segments.map((s) => ({ vodId: s.piece.vod_id, from: s.vodFrom, length: s.length })),
  );

  // Captions, on the edit's timeline.
  const captions = new EditCaptions();
  const cues = $derived(captions.cues);

  // The player, and what the controls show, read from it every frame.
  let host = $state<HTMLDivElement>();
  let player = $state<EditPlayback | null>(null);
  let playError = $state<string | null>(null);
  // What the controls show (playerReading.svelte.ts).
  const reading = new PlayerReading();
  const now = $derived(reading.now);
  const fps = $derived(reading.fps);
  const cue = $derived(prefs.captions ? cueAt(cues, now) : null);
  /** Whether the app says edits play in this window; not till it has. */
  let plays = $state(false);
  // The app's own player (editPlayer.ts), drawing on the window's screen;
  // where the screen couldn't be put in the window, the edit can't play here.
  onMount(() => {
    api.playerAvailable().then(
      (native) => {
        if (native) plays = true;
        else playError = "Edits can't play in this window. Render the edit to watch it.";
      },
      (e) => (edits.error = String(e)),
    );
  });
  // Made in the frame once that's there: a clip of a clip bar opening is
  // undefined till it's loaded, which can be after the app has said. The frame
  // is made again when the open edit goes for a moment: the screen follows it.
  $effect(() => {
    const el = host;
    if (!plays || !el) return;
    untrack(() => {
      if (player instanceof EditPlayer) player.moveTo(el);
      else player = new EditPlayer(el, (message) => (playError = message));
    });
  });
  // How many tens of seconds of the sections downloading are in: each ten
  // more, the edit is planned again, so the player plays further into them.
  const reached = $derived(
    (edit?.vod_ids ?? []).reduce((sum, vodId) => sum + Math.floor(Math.max(0, edits.usable(vodId) ?? 0) / 10), 0),
  );
  /** Whether it has no pieces: not while they're still being read, or couldn't be. */
  const empty = $derived(edit?.pieces === 0);
  const EMPTY =
    `Empty for now. Carry clips onto this edit's row in the list on the left (drag a clip's pill, or ${os === "mac" ? "Option" : "Alt"}-drag a ` +
    "stretch of a VOD's timeline). What's put in an edit is its own copy.";

  // Another edit opened in this view: the one playing pauses, and the new one
  // starts where its playhead was left this session (nav.svelte.ts), paused.
  // Before the plan opens the new one in the player: from then on nothing is
  // sent to the one before, which would play on till that's open, or for good
  // if it can't be.
  let bringTime: number | null = null;
  /** The edit the player's playhead is of: none while it still shows the one before. */
  let playsEdit: number | null = null;
  $effect(() => {
    const id = editId;
    untrack(() => player?.playing() && player.togglePlay());
    // A clip of a clip bar, till it's loaded.
    if (id === undefined) return;
    edits.unfetched.clear();
    planned = [];
    playsEdit = null;
    const doc = { kind: "edit" as const, id };
    const left = untrack(() => nav.bringBack(doc));
    // (An edit not seen yet starts at its start, not where the last one was.)
    bringTime = left?.time ?? untrack(() => nav.lastSeen(doc))?.time ?? 0;
  });
  // The player's plan, asked for again whenever the pieces change, footage
  // of their VODs comes in, or what's downloading reaches more of them.
  let planSeq = 0;
  let planned = $state.raw<PlayerStretch[]>([]);
  $effect(() => {
    void segments;
    void reached;
    // Where it opens, the first time (it plays on from wherever it is after).
    const from = bringTime ?? untrack(() => now);
    for (const piece of pieces) void edits.footage.get(piece.vod_id);
    const p = player;
    const id = editId;
    if (!p || id === undefined) return;
    const mine = ++planSeq;
    p.plan(id, from).then(
      (plan) => {
        if (mine !== planSeq) return;
        planned = plan;
        // Where its playhead was left (or its start), once there's a plan to seek in.
        if (bringTime !== null && plan.length) {
          p.seek(bringTime, false);
          reading.at(bringTime);
          bringTime = null;
          playsEdit = id;
        }
      },
      (e) => (edits.error = String(e)),
    );
  });
  drivePlayer(reading, () => (edit ? { kind: "edit", id: edit.id } : undefined), {
    player: () => player,
    each() {
      // Still to seek to where it was left (no plan yet): the player's time is
      // where it opened, not where the page has put the playhead meanwhile
      // (`seekTo`), which reading it would put back, under Split and Delete.
      if (bringTime !== null) reading.at(bringTime);
    },
    // Only once it's this edit's playhead (after the seek to where it was left).
    noted: () => !!edit && playsEdit === edit.id,
  });

  const seekTo = (time: number) => {
    cuts.acted();
    reading.at(time);
    // Still waiting to seek to where it was left (no plan yet to seek in):
    // this is where it goes instead, and it's what's remembered meanwhile.
    if (bringTime !== null && edit) {
      bringTime = time;
      nav.note({ kind: "edit", id: edit.id }, { time });
      return;
    }
    player?.seek(time, false);
  };
  const togglePlay = () => {
    cuts.acted();
    player?.togglePlay();
  };

  const openGroup = $derived(edits.openGroup);
  /** What `piece` moves, shows and goes as: the group it's in (a clip
   *  dropped into the edit), unless that's open, or itself. */
  const unitOf = (piece: EditPiece) => (piece.group && piece.group.id !== openGroup ? piece.group.id : piece.id);
  /** The pieces `piece` moves among: its open group's, or the edit's own and its groups, the open one too. */
  const unitsBeside = (piece: EditPiece) =>
    piece.group && piece.group.id === openGroup
      ? pieces.filter((p) => p.group?.id === openGroup).map((p) => p.id)
      : [...new Set(pieces.map((p) => p.group?.id ?? p.id))];
  /** What `piece` is called: its own title, or its group's. */
  const nameOf = (piece: EditPiece) => piece.title || piece.group?.title || "";

  // The piece at the playhead.
  const atNow = $derived.by(() => {
    let found: Played | undefined;
    for (const s of segments) if (s.at <= now + 1e-6) found = s;
    return found;
  });
  const context = $derived.by(() => {
    if (!atNow) return "";
    const n = pieces.findIndex((p) => p.id === atNow.piece.id) + 1;
    const group = atNow.piece.group;
    const where = group ? ` · in “${group.title}”${group.id === openGroup ? " (open: Escape closes it)" : ""}` : "";
    const hole = atNow.piece.hole ? " · its video was deleted: it plays as black and silence" : "";
    return `Piece ${n} of ${pieces.length} · ${nameOf(atNow.piece)} · ${atNow.piece.vod_title}${where}${hole}`;
  });

  let clipButton = $state<HTMLButtonElement>();
  const clipBox = () => clipButton?.getBoundingClientRect();

  /** Remove is hovered: the piece it would take out lights up on the timeline. */
  let removeHover = $state(false);

  /** Says `what` was taken out of the edit once it is (`taken`), with Undo;
   *  or that the clip open here was deleted, all of it taken out: its Undo is
   *  its clip bar's. */
  async function sayTaken(taken: Promise<Taken>, what: string) {
    if (!edit) return;
    const own: Doc = { kind: "edit", id: edit.id };
    const bar = edit.snippet_of ?? own;
    const how = await taken;
    if (!how) return;
    const [said, doc] = how === "deleted" ? ["Clip deleted", bar] : [`${what} removed`, own];
    toast.show(said, undoOf(doc));
  }

  /** Remove: the piece at the playhead out of the edit (the one on screen). */
  async function removeCurrent() {
    if (atNow) await sayTaken(edits.removePiece(unitOf(atNow.piece)), "Piece");
  }

  /** The selection, or else the stretch at the playhead (between split
   *  marks, or the piece), a clip on the edit's clip bar. */
  function clipNow() {
    const make = async (range?: { start: number; end: number } | null) => {
      if (range && clips.doc?.kind === "edit") await clips.make(range.start, range.end);
    };
    if (chosenSegments().length) void onSelected(clipSegments);
    else if (cuts.selection) void onSelected(() => make(cuts.selection));
    else void edits.inTurn(() => make(stretchNow));
  }

  /** What's carried from the picture held (`hold`) or Clip dragged
   *  (`clip`: the selection first, as C clips it), started at the pointer:
   *  a stretch between splits as itself, a piece whole as its band pulled
   *  off the timeline carries (`onpiece.carry`). None with nothing at the playhead. */
  function carryNow(what: "hold" | "clip", from?: () => DOMRect | undefined) {
    if (what === "clip" && chosenSegments().length) {
      return (x: number, y: number) => {
        const box = from?.() ?? host?.getBoundingClientRect();
        if (box) carryChosen(box, x, y);
      };
    }
    const picked = what === "clip" ? cuts.selection : null;
    const range = picked ?? stretchNow;
    const unit = unitNow;
    // (A clip open here has no Clip to drag: C makes none of it.)
    if (!range || !unit || (snippet && what === "clip")) return null;
    return (x: number, y: number) => {
      const box = from?.() ?? rectOf(range.start, range.end) ?? host?.getBoundingClientRect();
      if (!box) return;
      if (!picked && stretchNow?.whole) onpiece.carry(unit.id, x, y, box);
      else carrySnippets([{ kind: "segment", start: range.start, end: range.end }], box, x, y);
    };
  }
  // A press held still on the picture carries the stretch at the playhead,
  // as on a VOD's; a click plays or pauses.
  const hold = holdToCarry(() => carryNow("hold"), togglePlay);

  /** Delete with nothing selected: the stretch at the playhead between split
   *  marks (which become a real split), or else the piece. */
  const removeHere = () =>
    void edits.inTurn(async () => {
      const s = stretchNow;
      if (!s) return;
      if (s.whole) return removeCurrent();
      await sayTaken(edits.removeStretch(s.start, s.end), "Stretch");
    });

  /** What's picked on the timeline and in the clip bar (selection.svelte.ts)
   *  out of the edit, as one change: a stretch that's a whole band goes as
   *  that piece (or group), as Remove takes one; the others as stretches. */
  const removeChosen = () =>
    void onSelected(async () => {
      const picked = chosenSegments();
      const clipIds = chosenClips();
      if (!picked.length && !clipIds.length) return;
      const near = (a: number, b: number) => Math.abs(a - b) < 1e-6;
      const units: number[] = [];
      const stretches: [number, number][] = [];
      for (const s of picked) {
        const band = lane.find((b) => near(b.start, s.start) && near(b.end, s.end));
        if (band) units.push(band.id);
        else stretches.push([s.start, s.end]);
      }
      snippets.clear();
      const what = count([
        [units.length + stretches.length, "piece", "pieces"],
        [clipIds.length, "clip", "clips"],
      ]);
      await sayTaken(edits.removeFrom(units, stretches, clipIds), what);
    });

  /** The lines selected in the transcript: their slice of the timeline out
   *  of the edit (the pieces split at its ends); the transcript then has them no more. */
  const removeSelection = () => void onSelected(() => sayTaken(edits.removeSelection(), "Lines"));

  // The edit's chapters and highlights (cuts.svelte.ts), on its timeline:
  // placed again whenever it changes, since its pieces place them.
  $effect(() => {
    const id = edit?.id;
    void edit?.revision;
    if (id === undefined) return;
    untrack(() => {
      const doc = { kind: "edit" as const, id };
      if (cuts.doc?.kind === "edit" && cuts.doc.id === id) cuts.reload(doc);
      else cuts.openDoc(doc);
      // Its clip bar: a clip of the bar open in the editor has none.
      if (!snippet) clips.openEdit(id);
    });
  });

  // A line clicked in the transcript: the edit plays from there.
  $effect(() => {
    const wanted = edits.wanted;
    if (!wanted) return;
    untrack(() => {
      edits.wanted = null;
      cuts.acted();
      if (bringTime !== null || !player) seekTo(wanted.time);
      else {
        reading.at(wanted.time);
        player.seek(wanted.time, wanted.play ?? true);
        // Now, as the time is (Player.svelte `go`).
        reading.playing = player.playing();
      }
    });
  });

  /** Moves the piece at the playhead a place earlier (-1) or later (1), the
   *  playhead with it, so pressing again moves it on, once it's there. */
  const moveCurrent = (by: -1 | 1) =>
    void edits.inTurn(async () => {
      const piece = atNow?.piece;
      if (!piece) return;
      const unit = unitOf(piece);
      const units = unitsBeside(piece);
      const index = units.indexOf(unit);
      if (index + by < 0 || index + by >= units.length) return;
      const into = now - (segments.find((s) => unitOf(s.piece) === unit)?.at ?? now);
      if (await edits.move(unit, index + by)) {
        const first = segments.find((s) => unitOf(s.piece) === unit);
        if (first) seekTo(first.at + into);
      }
    });

  /** Split: a cut at both ends of the selection, else one here (or
   *  the one here taken away), as on a VOD. A delete at one makes it real. */
  async function split() {
    if (cuts.selection) await onSelected(() => cuts.cutSelection(total, joins));
    else await cuts.toggle(now, fps, !reading.playing);
  }

  // Full screen (the panel's, PlayerPanel.svelte).
  let fullscreen = $state(false);
  const setFullscreen = (on: boolean) => (fullscreen = on);

  // The keys the VOD's player has, where they mean the same (playerKeys.ts);
  // B splits, E exports (renders). Which key does what is the map's
  // (keys.svelte.ts); Escape is always Escape.
  function onKey(e: KeyboardEvent) {
    if (!forPlayer(e) || !keysForApp()) return;
    const render = is(e, "edit.render");
    // E renders even where edits can't play here: then it's the way to watch one.
    if (render && !player) {
      if (!e.repeat && renderable !== null) edits.render(renderable);
      e.preventDefault();
      return;
    }
    // Till it's known whether edits play here. Where they can't, all that
    // isn't playing still works, as its buttons do.
    if (!player && !playError) return;
    // Shift with a letter is the player's own: captions (C) and mute (M).
    if (is(e, "captions.toggle") || is(e, "mute.toggle")) {
      if (e.repeat) return e.preventDefault();
      if (is(e, "captions.toggle")) prefs.toggleCaptions();
      else toggleMute(player);
      e.preventDefault();
      return;
    }
    if (is(e, "cut.here") || render) {
      if (!e.repeat) {
        if (!render) split();
        else if (renderable !== null) edits.render(renderable);
      }
      e.preventDefault();
      return;
    }
    // Ctrl+← and → (⌘ on a Mac) move the piece at the playhead, as Alt+↑/↓
    // moves a row in the library (Alt+← and → are back and forward).
    const earlier = is(e, "edit.pieceEarlier");
    if (earlier || is(e, "edit.pieceLater")) {
      if (!e.repeat) moveCurrent(earlier ? -1 : 1);
      e.preventDefault();
      return;
    }
    const p = player;
    // I and O put the selection's in and out points at the playhead (as on
    // a VOD); with none, I or O begins one, up to a cut or a piece's end.
    const end = is(e, "selection.in") ? "i" : is(e, "selection.out") ? "o" : null;
    if (end) {
      const stops = [...lane.flatMap((u) => [u.start, u.end]), ...cuts.list.map((m) => m.start)];
      cuts.inOut(end, frameStart(now, fps), stops, total);
      e.preventDefault();
      return;
    }
    // M marks a highlight here, N starts a chapter, each with its title to
    // write; Enter renames the selected one (as on a VOD).
    // C makes a clip of the selection, or of the piece at the playhead, on
    // the edit's clip bar (bare: Ctrl+C is copy).
    if (is(e, "clip.make")) {
      if (!e.repeat && !snippet) clipNow();
      e.preventDefault();
      return;
    }
    const highlight = is(e, "mark.highlight");
    if (highlight || is(e, "mark.chapter")) {
      if (!e.repeat && edit && segments.length) cuts.add(highlight ? "highlight" : "chapter", now, fps);
      e.preventDefault();
      return;
    }
    // A piece's edge just handled: , and . (and the arrows, J and L) move that edge.
    if (pieceEdgeKey(e)) {
      e.preventDefault();
      return;
    }
    // The selected mark: renamed, moved, taken away (as on a VOD).
    if (markKey(e, { fps, length: total, now, pause: () => p?.playing() && p.togglePlay(), seekTo })) {
      e.preventDefault();
      return;
    }
    if (isEscape(e) && openGroup !== null) {
      edits.openGroup = null;
    } else if ((is(e, "edit.remove") || is(e, "clips.remove")) && snippets.size) {
      // What's picked on the timeline and in the clip bar goes, at once.
      if (!e.repeat) removeChosen();
    } else if (is(e, "edit.remove")) {
      // Held down, it's one press: one piece, not one after another. Lines
      // selected in the transcript go, or else the piece at the playhead.
      if (e.repeat) {
        // Nothing more.
      } else if (cuts.selection) removeSelection();
      // Pressed for what Ctrl+X just took (cuts.svelte.ts): not the piece the
      // cut left at the playhead, too. The Remove button still takes that.
      else if (!cuts.justCut) removeHere();
    } else if (
      !transportKey(
        e,
        {
          togglePlay,
          seekBy: (step) => seekTo(Math.max(0, (bringTime ?? p?.time() ?? now) + step)),
          step: p?.step && ((n) => (cuts.acted(), p.step!(n))),
          fullscreen,
          setFullscreen,
        },
        is,
      )
    )
      return;
    e.preventDefault();
  }

  // The VODs the edit's pieces come from, in the order they're first used,
  // each a link back to it, but for one no longer in the library (`gone`);
  // the one hovered lights up its pieces. One removed with its video is one
  // still, though each piece kept of it is a source of its own.
  let hoveredSource = $state<number | null>(null);
  const sourceOf = (piece: EditPiece) => piece.kept_from?.vod_id ?? piece.vod_id;
  const sources = $derived.by(() => {
    const out: { vodId: number; title: string; count: number; first: number; gone: boolean }[] = [];
    for (const p of pieces) {
      const vodId = sourceOf(p);
      const known = out.find((s) => s.vodId === vodId);
      const vod = vods.get(vodId);
      // Where its first piece starts, in the VOD's own time.
      const first = (p.kept_from?.start ?? 0) + p.start;
      if (known) known.count++;
      else out.push({ vodId, title: vod?.title ?? p.vod_title, count: 1, first, gone: !vod });
    }
    return out;
  });

  // The pieces as bands in the timeline's lane: what each says, where it is.
  const lane = $derived.by(() => {
    const out: LanePiece[] = [];
    let at = 0;
    // How much each band waits for of downloads, and how much of that is in.
    const waiting = new Map<number, { wanted: number; done: number }>();
    for (const piece of pieces) {
      const length = playedLength(piece);
      const unit = unitOf(piece);
      for (const w of pending.filter((w) => w.pieceId === piece.id)) {
        const sum = waiting.get(unit) ?? { wanted: 0, done: 0 };
        waiting.set(unit, { wanted: sum.wanted + w.end - w.start, done: sum.done + w.done });
      }
      const sum = waiting.get(unit);
      // None once it couldn't be downloaded: the band stays dark there.
      const coming = sum && sum.wanted > 0 && !edits.unfetched.has(piece.vod_id);
      const loading = coming ? sum.done / sum.wanted : undefined;
      const lit = hoveredSource === sourceOf(piece);
      const last = out[out.length - 1];
      if (piece.group && last?.id === unit) {
        // A group is one band: its pieces one after another.
        Object.assign(last, { end: at + length, loading, lit: last.lit || lit, hole: last.hole && piece.hole });
      } else {
        // A group's band is resized by the ends of its first and last pieces
        // (open it to change what's in between).
        const group = !!piece.group && piece.group.id !== openGroup;
        const inGroup = !!piece.group && piece.group.id === openGroup;
        const range = group
          ? undefined
          : { start: piece.start, end: piece.end, max: vods.get(piece.vod_id)?.duration ?? null };
        out.push({
          id: unit,
          start: at,
          end: at + length,
          label: nameOf(piece),
          loading,
          range,
          ends: group ? piece.group?.ends : undefined,
          lit,
          hole: piece.hole,
          group,
          inGroup,
        });
      }
      at += length;
    }
    return out;
  });

  // Footage it waits for is read with an ffmpeg that's to come first.
  const getting = $derived(lane.some((piece) => piece.loading === 0) ? ffmpeg.said : null);

  // The band at the playhead, and the stretch of it between its cuts
  // (as a VOD's between its cuts) that the playhead is in: all of it if it has none.
  const unitNow = $derived(atNow ? lane.find((p) => p.id === unitOf(atNow.piece)) : undefined);
  const stretchNow = $derived.by(() => {
    const unit = unitNow;
    if (!unit) return undefined;
    const inside = cuts.list.map((m) => m.start - unit.start).filter((t) => t > 0 && t < unit.end - unit.start);
    const s = stretchIn(inside, unit.end - unit.start, now - unit.start);
    return s && { start: unit.start + s.start, end: unit.start + s.end, whole: inside.length === 0 };
  });
  $effect(() => {
    edits.stretchHere = () => stretchNow;
    return () => (edits.stretchHere = null);
  });

  // Where the edit waits for footage still to download (a VOD from a site):
  // each such stretch of it, and how far into it the download has come (a
  // section comes in from its start on).
  const pending = $derived.by(() => {
    const out: { start: number; end: number; done: number; pieceId: number }[] = [];
    for (const seg of planned) {
      if (seg.footage || seg.piece_id === null) continue;
      // A hole has nothing to wait for.
      if (pieces.find((p) => p.id === seg.piece_id)?.hole) continue;
      // The stretch it's of, and so where it is in the VOD.
      const s = segments.find((x) => x.piece.id === seg.piece_id && x.at <= seg.at + 1e-6 && seg.at < x.at + x.length);
      const vodFrom = s ? s.vodFrom + (seg.at - s.at) : 0;
      const f = s && edits.fetching.get(s.piece.vod_id);
      const upTo = s && edits.usable(s.piece.vod_id);
      let done = 0;
      if (s && f && upTo != null && f.from <= vodFrom + 1e-3 && f.to >= vodFrom + seg.length - 1e-3)
        done = Math.max(0, Math.min(seg.length, upTo - vodFrom));
      const last = out[out.length - 1];
      if (last && last.pieceId === seg.piece_id && Math.abs(last.end - seg.at) < 1e-6) {
        last.end = seg.at + seg.length;
        last.done += done;
      } else out.push({ start: seg.at, end: seg.at + seg.length, done, pieceId: seg.piece_id });
    }
    return out;
  });

  // While a piece's edge is dragged: the frame it's on, over the player, and
  // what it is. One frame is asked for at a time, the latest edge's next.
  let edgeFrame = $state<{ url: string | null; label: string; missing?: boolean } | null>(null);
  const edgeLabel = $derived(
    edgeFrame
      ? `${edgeFrame.label}${edgeFrame.missing ? " · not downloaded yet; it's fetched once you let go" : ""}`
      : "",
  );

  // With the app's own player, nothing of the page shows over the picture:
  // the hint and a dragged edge's frame are drawn over it by its screen
  // (screenOverlay.ts) instead.
  let hostSize = $state({ width: 0, height: 0 });
  $effect(() => {
    const el = host;
    if (!el) return;
    const sizes = new ResizeObserver(() => {
      const r = el.getBoundingClientRect();
      hostSize = { width: r.width, height: r.height };
    });
    sizes.observe(el);
    return () => sizes.disconnect();
  });
  let edgePicture = $state.raw<HTMLImageElement | null>(null);
  $effect(() => {
    const url = edgeFrame?.url;
    if (!url) {
      edgePicture = null;
      return;
    }
    const picture = new Image();
    picture.onload = () => (edgePicture = picture);
    picture.src = url;
  });
  $effect(() => {
    if (!(player instanceof EditPlayer)) return;
    const { width, height } = hostSize;
    if (!width || !height) return;
    if (edgeFrame) overlay.show(overlay.framed(edgePicture, edgeLabel, width, height));
    else if (empty) overlay.show(overlay.hint(EMPTY, width, height));
    else if (playError) overlay.show(overlay.hint(playError, width, height));
    else if (cue) overlay.show(overlay.caption(cue.text, width, height, fullscreen));
    else overlay.show(null);
  });
  onDestroy(() => overlay.show(null));
  // The new edge's frame, one asked at a time (latest.ts); one come for a
  // moment since moved on from still shows while the newest is asked.
  const edgeAsking = latest<{ vodId: number; at: number }, string | null>({
    async fetch(want) {
      const bytes = await api.vodFrame(want.vodId, want.at, 960);
      return bytes.length ? URL.createObjectURL(new Blob([bytes as BlobPart], { type: "image/jpeg" })) : null;
    },
    got(url) {
      if (!edgeFrame) return;
      edgeFrame.url = url;
      edgeFrame.missing = !url;
    },
    free: (url) => url && URL.revokeObjectURL(url),
    between: true,
    failed: (e) => console.error("edge frame", e),
  });
  function showEdge(id: number, side: "start" | "end", at: number | null) {
    // A group's edge is its outer piece's.
    const outer = lane.find((b) => b.id === id)?.ends?.[side]?.piece ?? id;
    const piece = pieces.find((p) => p.id === outer);
    if (at === null || !piece) {
      edgeAsking.clear();
      edgeFrame = null;
      return;
    }
    // The last frame is the one just before the end.
    const frameAt = side === "start" ? at : Math.max(0, at - 1 / fps);
    const label = `New ${side === "start" ? "first" : "last"} frame · ${formatFraction(at, 1)}`;
    if (!edgeFrame) edgeFrame = { url: null, label };
    else edgeFrame.label = label;
    edgeAsking.want({ vodId: piece.vod_id, at: frameAt });
  }

  /** Piece `id`'s `side` handled: the piece is the selection, that edge selected (cuts.svelte.ts). */
  function edgeHandled(id: number, side: "start" | "end") {
    const band = lane.find((b) => b.id === id);
    if (band && edgeRange(band, side)) cuts.edgeHandled(id, band, side);
  }
  /** A trim of piece `id`'s edge on its way: , and . wait for it, so each moves a frame from where it got to. */
  let trimming = false;
  /** Makes piece `id` (or group `id`'s outer piece, `range.piece`) `range` of its VOD
   *  (its `side` dragged, or moved by a key, `held` down since the last move), then
   *  selects that edge. */
  async function trimEdge(id: number, range: PieceRange, side: "start" | "end", held = false) {
    trimming = true;
    try {
      const { piece, start, end } = range;
      const done =
        piece === undefined ? edits.trim(id, start, end, held) : edits.resizeGroup(id, side, piece, range[side], held);
      if (await done) edgeHandled(id, side);
    } finally {
      trimming = false;
    }
  }
  /** , and . (the keys that move a mark: the arrows, J and L too) with a
   *  piece's edge just handled (`cuts.piece`): that edge moved, as dragging
   *  it would. True if `e` was one. */
  function pieceEdgeKey(e: KeyboardEvent): boolean {
    const id = cuts.piece;
    const side = cuts.selectedEdge;
    const frames = id !== null && side ? markFramesOf(e, is, fps) : undefined;
    if (id === null || !side || frames === undefined) return false;
    const band = lane.find((b) => b.id === id);
    const range = band && edgeRange(band, side);
    if (!range) return false;
    if (player?.playing()) player.togglePlay();
    if (!trimming) void trimEdge(id, { ...range, ...edgeNudged(range, side, frames, fps) }, side, e.repeat);
    return true;
  }

  const onpiece = {
    move(id: number, index: number) {
      // In the open group: among its pieces, from where they start in the lane.
      const piece = pieces.find((p) => p.id === id);
      if (piece?.group && piece.group.id === openGroup) {
        const first = lane.findIndex((b) => b.inGroup);
        const count = pieces.filter((p) => p.group?.id === openGroup).length;
        index = Math.max(0, Math.min(count - 1, index - first));
      } else {
        // The open group is one place, though its pieces show one by one: let go among them, it goes past it.
        const others = lane.filter((b) => b.id !== id);
        const places = (bands: LanePiece[]) => new Set(bands.map((b) => (b.inGroup ? openGroup : b.id))).size;
        const back = index < lane.findIndex((b) => b.id === id);
        index = back ? places(others) - places(others.slice(index)) : places(others.slice(0, index));
      }
      edits.move(id, index);
    },
    open(id: number) {
      const piece = pieces.find((p) => p.id === id);
      if (piece?.group && piece.group.id === openGroup) edits.openGroup = null;
      else if (pieces.some((p) => p.group?.id === id)) edits.openGroup = id;
    },
    resize: (id: number, range: PieceRange, side: "start" | "end") => trimEdge(id, range, side),
    handled: (id: number, side: "start" | "end") => edgeHandled(id, side),
    resizing: showEdge,
    carry(id: number, x: number, y: number, from: DOMRect, home?: CarryHome) {
      // A piece, or a group of one: a group of more doesn't go out as one clip.
      const of = pieces.filter((p) => unitOf(p) === id);
      const piece = of.length === 1 ? of[0] : undefined;
      const vod = piece && vods.get(piece.vod_id);
      // A band picked with others: all of what's picked goes together. Picked
      // alone, a piece goes as it would unpicked; a group of more, as what's picked.
      const band = lane.find((b) => b.id === id);
      const picked = band && snippets.has({ kind: "segment", start: band.start, end: band.end });
      if (picked && (snippets.size > 1 || !piece || !vod)) return void carryChosen(from, x, y, home);
      if (!piece || !band) return;
      // Its VOD out of the library, it goes as a stretch of this edit.
      if (!vod) {
        void carrySnippets([{ kind: "segment", start: band.start, end: band.end }], from, x, y, home);
        return;
      }
      const { start, end } = piece;
      carry({ vod, start, end, title: nameOf(piece), ownPlayer: playsFromFile(vod), from, x, y, home });
    },
  };

  /** Where something carried over the timeline at `x` (on screen) would go
   *  (dragout.ts): before the first of the edit's pieces (a group as one)
   *  whose middle is past it, at its start. */
  function insertionAt(x: number): Insertion {
    const bar = document.querySelector<HTMLElement>(".drop-in .scrubber");
    const box = bar?.getBoundingClientRect();
    const viewStart = Number(bar?.dataset.viewStart ?? 0);
    const span = Number(bar?.dataset.span ?? total);
    const t = box?.width ? viewStart + ((x - box.left) / box.width) * span : 0;
    const tops: { id: number; start: number; end: number }[] = [];
    let at = 0;
    for (const piece of pieces) {
      const id = piece.group?.id ?? piece.id;
      const last = tops.at(-1);
      const end = at + playedLength(piece);
      if (last?.id === id) last.end = end;
      else tops.push({ id, start: at, end });
      at = end;
    }
    const index = tops.findIndex((p) => t < (p.start + p.end) / 2);
    return index < 0 ? { index: tops.length, time: total } : { index, time: tops[index].start };
  }

  // The rendered video, carried out of the window into an editor or a folder.
  function onOutDrag() {
    if (edit) void dragEditOut(edit);
  }

  /** Delete edit: asked as from its row (actions.ts). */
  function remove() {
    if (edit) void removeEntries([], [edit]);
  }

  onDestroy(() => {
    hold.stop();
    player?.destroy();
    edgeAsking.clear();
  });

  const progress = $derived(edit ? edits.progress.get(edit.id) : undefined);
  /** A clip of a clip bar, opened here: it's made again by itself as it
   *  changes, and is deleted from its clip bar. */
  const snippet = $derived(edit?.snippet_of != null);
  /** For a clip open here, the clip bar it's on (a VOD's or an edit's) and its owner's name. */
  const bar = $derived.by(() => {
    const of = edit?.snippet_of;
    if (!of) return null;
    const title =
      of.kind === "vod"
        ? (vods.get(of.id)?.title ?? sources.find((s) => s.vodId === of.id)?.title)
        : edits.list.find((e) => e.id === of.id)?.title;
    return { ...of, title: title ?? (of.kind === "vod" ? "the VOD" : "the edit") };
  });
  /** Back to the clip bar the clip open here is on: its VOD (at the clip) or
   *  its edit opened, the clip's pill picked there (ClipStrip.svelte). */
  function backToBar() {
    if (!edit || !bar) return;
    clips.pick = edit.id;
    if (bar.kind === "vod") onopenvod(bar.id, pieces.find((p) => p.vod_id === bar.id)?.start ?? 0);
    else edits.openEdit(bar.id);
  }
  /** The edit E renders, if it can be: one with pieces, not a snippet, not rendering already. */
  const renderable = $derived(edit && !snippet && edit.status !== "cutting" && segments.length ? edit.id : null);
</script>

<svelte:window onkeydown={onKey} />

{#if edit}
  <PlayerPanel
    bind:fullscreen
    label="edit-view"
    shortcuts={editShortcuts(!!player?.step, os, legendBindings)}
    stage={editStage}
    controls={editControls}
    below={editBelow}
  >
    {#snippet head()}
      <span class="kind"><Icon name="film" size={14} /></span>
      <!-- A clip: where it lives first, as a path to it. -->
      {#if bar}
        <button class="crumb" onclick={backToBar} title="Back to “{bar.title}”, this clip picked on its clip bar">
          {bar.title}
        </button>
        <span class="crumb-sep muted" aria-hidden="true">›</span>
      {/if}
      <input
        class="title"
        bind:value={title}
        onblur={rename}
        onkeydown={(e) => {
          if (e.key === "Enter") e.currentTarget.blur();
          // Escape lets go of the field too (textFocus.ts): the name stays as it was.
          else if (e.key === "Escape") title = edit?.title ?? "";
        }}
        aria-label={snippet ? "Clip name" : "Edit name"}
        autocorrect="off"
        autocapitalize="off"
        spellcheck="false"
      />
      <span class="grow"></span>
      {#if hasVideo(edit)}
        <button
          class="out"
          use:pressToDrag={{ start: onOutDrag }}
          onclick={() => showEditFile(edit)}
          aria-disabled={copying(edit.id)}
          title="Drag it into a video editor or a folder, or click to show it in its folder"
        >
          {#if copying(edit.id)}
            <Spinner size={12} />
            Copying…
          {:else}
            <Icon name="film" size={14} />
            {edit.current ? "Rendered" : "Rendered (changed since)"}
          {/if}
        </button>
      {/if}
      <!-- Making the video: after the link to it, so it stays put when that appears. -->
      {#if edit.status === "cutting"}
        <span class="rendering muted">
          <Spinner size={12} />
          {progress ? `Rendering ${Math.round(progress * 100)}%` : (ffmpeg.said ?? "Rendering…")}
        </span>
        <button onclick={() => edits.stop(edit.id)}>Stop</button>
      {:else if !snippet}
        {@const again = hasVideo(edit)}
        <button
          class="make"
          onclick={() => edits.render(edit.id)}
          disabled={!segments.length}
          title="{again ? 'Render the edit again' : 'Render the edit'} into one video{labelOf('edit.render')
            ? ` (${labelOf('edit.render')}: export)`
            : ''}"
        >
          <Icon name={again ? "redo" : "clapperboard"} size={14} />
          Render {#if labelOf("edit.render")}<kbd>{labelOf("edit.render")}</kbd>{/if}
        </button>
      {/if}
    {/snippet}
    {#snippet headEnd()}
      {#if !snippet}
        <button class="icon" onclick={remove} title="Delete edit" aria-label="Delete edit">
          <Icon name="trash" size={16} />
        </button>
      {/if}
    {/snippet}
  </PlayerPanel>
{/if}

{#snippet editStage()}
  <div class="stage">
    <!-- A click on the picture plays or pauses, and a press held carries, as on a VOD's player. -->
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
    <div class="frame" bind:this={host} onclick={hold.click} onpointerdown={hold.down}></div>
    {#if empty}
      <p class="hint">{EMPTY}</p>
    {:else if playError}
      <p class="hint">{playError}</p>
    {/if}
    <!-- Over the player and its notes while an edge is dragged. -->
    {#if edgeFrame}
      <div class="edge-frame">
        {#if edgeFrame.url}<img src={edgeFrame.url} alt="" />{/if}
        <span>{edgeLabel}</span>
      </div>
    {/if}
  </div>
{/snippet}

{#snippet editControls()}
  {#if total}
    <!-- Several things picked, carried here, go in where the marker shows (dragout.ts). -->
    <div class="drop-in" use:dropsInEdit={insertionAt}>
      <Scrubber
        memo={edit ? { kind: "edit", id: edit.id } : undefined}
        waveform={waveform.levels}
        pieces={lane}
        {pending}
        selectedPiece={atNow ? unitOf(atNow.piece) : null}
        marks
        removing={removeHover ? (stretchNow ?? null) : null}
        {joins}
        current={stretchNow && !stretchNow.whole ? stretchNow : null}
        {onpiece}
        duration={total}
        time={now}
        shown={reading.shown}
        {fps}
        onseek={seekTo}
        onpause={() => player?.playing() && player.togglePlay()}
        inserting={edits.inserting}
      />
    </div>
  {/if}
  <PlayerBar
    {player}
    playing={reading.playing}
    now={reading.actual}
    duration={total}
    volume={reading.volume}
    muted={reading.muted}
    rate={reading.rate}
    {fps}
    captionsAvailable={cues.length > 0}
    edit
    captionsOn={prefs.captions}
    {fullscreen}
    canFullscreen
    ontoggleplay={togglePlay}
    onfullscreen={setFullscreen}
  >
    {#snippet actions()}
      <button
        class="action split"
        onclick={split}
        disabled={!atNow}
        title="Put a split here, or take away the one here; a delete beside it makes it real{keyHint('cut.here')}"
      >
        <Icon name="scissors" size={14} /> Split {#if labelOf("cut.here")}<kbd>{labelOf("cut.here")}</kbd>{/if}
      </button>
      <button
        class="action remove"
        onclick={removeHere}
        onmouseenter={() => (removeHover = true)}
        onmouseleave={() => (removeHover = false)}
        disabled={!atNow}
        title="Take the stretch at the playhead (between splits, or else its piece) out of the edit; its VOD and clips aren't touched{keyHint(
          'edit.remove',
        )}"
      >
        <Icon name="circle-minus" size={14} /> Remove {#if labelOf("edit.remove")}<kbd>{labelOf("edit.remove")}</kbd
          >{/if}
      </button>
      <button
        class="action clip"
        class:picking={!!cuts.selection}
        bind:this={clipButton}
        use:pressToDrag={{
          press: () => !!carryNow("clip"),
          start: (e) => carryNow("clip", clipBox)?.(e.clientX, e.clientY),
        }}
        onclick={clipNow}
        disabled={!atNow || snippet}
        title="Clip the stretch at the playhead (or the selection, or each one picked), to the edit's clip bar{keyHint(
          'clip.make',
        )}. Or drag it: onto an edit, or straight into your video editor."
      >
        <Icon name="film" size={14} /> Clip {#if labelOf("clip.make")}<kbd>{labelOf("clip.make")}</kbd>{/if}
      </button>
      {#if edit?.status === "error" && edit.error}
        <span class="context error-text" title={edit.error}>Couldn't render: {edit.error}</span>
      {:else}
        <span class="context muted" title={context}>{context}</span>
      {/if}
    {/snippet}
  </PlayerBar>
{/snippet}

{#snippet sourceLinks()}
  <!-- A clip of a VOD's clip bar has its way back to that VOD (editBelow) in place of a link to it. -->
  {#each sources.filter((s) => !(bar?.kind === "vod" && s.vodId === bar.id)) as source (source.vodId)}
    {#if source.gone}
      <!-- Not a button, as there's nothing to open: its pieces light up all the same. -->
      <span
        class="source gone"
        role="note"
        onmouseenter={() => (hoveredSource = source.vodId)}
        onmouseleave={() => hoveredSource === source.vodId && (hoveredSource = null)}
        title="VOD removed"
      >
        <Icon name="play" size={12} />
        {@render sourceName(source)}
      </span>
    {:else}
      <button
        class="source"
        onclick={() => {
          hoveredSource = null;
          if (edit) edits.lit = { editId: edit.id, vodId: source.vodId };
          onopenvod(source.vodId, source.first);
        }}
        onmouseenter={() => (hoveredSource = source.vodId)}
        onmouseleave={() => hoveredSource === source.vodId && (hoveredSource = null)}
        title="{source.count === 1
          ? 'A piece comes'
          : `${source.count} pieces come`} from “{source.title}”, lit up in the timeline · open it there"
      >
        <Icon name="play" size={12} />
        {@render sourceName(source)}
        <Icon name="external" size={11} />
      </button>
    {/if}
  {/each}
{/snippet}

{#snippet sourceName(source: { title: string; count: number })}
  <span class="name">{source.title}</span>
  <span class="count muted">· {source.count} {source.count === 1 ? "piece" : "pieces"}</span>
{/snippet}

{#snippet editBelow()}
  {#if getting}
    <p class="muted note">{getting}.</p>
  {/if}
  <!-- An edit's links to its VODs sit on its clip bar, where a VOD's bar has
       its links to edits; a clip open in the editor has no bar, so a row of
       their own, after its way back to the bar it's on. -->
  {#if snippet}
    <div class="sources" aria-label="Where it comes from">
      {#if bar}
        <button class="source back" onclick={backToBar} title="Back to “{bar.title}”, this clip picked on its clip bar">
          <span class="arrow" aria-hidden="true">‹</span>
          <span class="name">Back to {bar.title}</span>
          <span class="what muted">· clip bar</span>
        </button>
      {/if}
      {@render sourceLinks()}
    </div>
  {:else if clips.doc?.kind === "edit" && (sources.length || clips.shown.length || snippets.size || clips.carryingAny)}
    <ClipStrip links={sourceLinks} />
  {/if}
{/snippet}

<style>
  /* Full screen: the picture as large as fits (PlayerPanel.svelte). */
  :global(.fullscreen) .frame {
    height: 100%;
    max-width: none;
    aspect-ratio: auto;
  }

  .kind {
    display: flex;
    color: var(--accent);
  }

  .note {
    margin: 0;
    padding: 0 16px 12px;
  }

  .title {
    font-weight: 600;
    font-size: 14px;
    border: 1px solid transparent;
    background: none;
    padding: 3px 6px;
    margin-left: -4px;
    min-width: 0;
    width: 240px;
  }

  /* A clip's way back, before its name: its clip bar's owner, as plain text
     that's a button; short of room, it gives way (ellipsized) well before the name. */
  .crumb {
    flex: 0 4 auto;
    min-width: 0;
    max-width: 320px;
    padding: 3px 4px;
    border: none;
    background: none;
    color: var(--muted);
    font-size: 14px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    cursor: pointer;
  }

  .crumb:hover {
    color: var(--text);
    text-decoration: underline;
  }

  .crumb-sep {
    flex: none;
    font-size: 14px;
  }

  .title:hover,
  .title:focus {
    border-color: var(--border);
    background: var(--surface);
  }

  .grow {
    flex: 1;
  }

  .rendering {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
  }

  .out {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    cursor: grab;
  }

  .drop-in {
    display: contents;
  }

  .stage {
    position: relative;
    background: #000;
  }

  /* As large as the VOD's player. */
  .frame {
    position: relative;
    width: 100%;
    aspect-ratio: 16 / 9;
    /* Capped by a width, not max-height: an older WebKit (macOS 12's) turned
       max-height and aspect-ratio together into a max-width, and the box
       shrank to the left. */
    max-width: calc(var(--player-max-height, 44vh) * 16 / 9);
    margin: 0 auto;
    background: #000;
  }

  /* The frame a dragged edge is on, over the player. */
  .edge-frame {
    position: absolute;
    inset: 0;
    background: #000;
    display: grid;
    place-items: center;
    overflow: hidden;
  }

  .edge-frame img {
    grid-area: 1 / 1;
    width: 100%;
    height: 100%;
    object-fit: contain;
  }

  .edge-frame span {
    grid-area: 1 / 1;
    align-self: start;
    margin-top: 12px;
    padding: 4px 10px;
    border-radius: var(--radius-sm);
    background: rgb(0 0 0 / 0.7);
    color: #fff;
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }

  .hint {
    position: absolute;
    inset: auto 24px 24px;
    margin: 0;
    padding: 10px 14px;
    border-radius: var(--radius-sm);
    background: rgb(0 0 0 / 0.7);
    color: #fff;
    font-size: 13px;
    text-align: center;
  }

  .split :global(svg) {
    color: var(--cut);
  }

  /* Clip as on a VOD's bar: in the selection's color while there's one to clip. */
  .clip :global(svg) {
    color: var(--accent);
  }

  .clip.picking:not(:disabled) {
    color: var(--pick);
    background: color-mix(in srgb, var(--pick) 14%, transparent);
  }

  .clip.picking :global(svg) {
    color: var(--pick);
  }

  /* Links back to the VODs its pieces come from, on its clip bar (a clip in
     the editor has them on a row of their own), looking as a VOD's clip bar's
     links to its edits do (ClipStrip.svelte's .edit-link). */
  .sources {
    display: flex;
    align-items: center;
    gap: 6px;
    min-height: 40px;
    padding: 6px 16px;
    /* The page's own scrollbar (app.css), below the links, as on a clip bar
       (ClipStrip.svelte): scrollbar-width: thin makes WebKitGTK draw an
       overlay whose hit area covers the row's lower half, so a click on a
       link's middle reaches the row instead. */
    overflow-x: auto;
  }

  .source {
    flex: none;
    display: flex;
    align-items: center;
    gap: 6px;
    max-width: 260px;
    height: 28px;
    padding: 0 10px;
    border: 1px dashed color-mix(in srgb, var(--accent) 55%, var(--border));
    border-radius: 14px;
    background: var(--accent-soft);
    color: var(--text);
    font-size: 12px;
    overflow: hidden;
    cursor: pointer;
  }

  .source :global(svg) {
    flex: none;
    color: var(--accent);
  }

  .source .name {
    min-width: 0;
    padding: 0 4px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .source .count {
    flex: none;
  }

  .source:not(.gone):hover {
    border-style: solid;
  }

  /* One whose VOD isn't in the library: gray, with nothing to click. */
  .source.gone {
    border-color: var(--border);
    background: var(--surface-2);
    color: var(--muted);
    cursor: default;
  }

  .source.gone :global(svg) {
    color: var(--muted);
  }

  /* Back to the clip bar a clip open here is on: a link back as the others
     are, and the only one to its VOD, the clip picked there. */
  .back {
    gap: 4px;
    max-width: 320px;
  }

  .back .arrow {
    flex: none;
    font-size: 14px;
    line-height: 1;
  }

  .back .what {
    flex: none;
  }

  .make :global(svg) {
    color: var(--accent);
  }

  .make kbd {
    font: inherit;
    font-size: 10px;
    padding: 0 4px;
    border: 1px solid currentColor;
    border-radius: 3px;
    opacity: 0.7;
  }

  /* Taking a piece out: red, softened towards the muted text so it reads
     as removing something, not as an error. */
  .remove :global(svg) {
    color: color-mix(in srgb, var(--danger) 85%, var(--muted));
  }
</style>
