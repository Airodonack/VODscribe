<script lang="ts">
  import { onDestroy, onMount, tick, untrack, type Snippet } from "svelte";
  import {
    api,
    docKey,
    docOfKey,
    events,
    OVERTAKEN,
    type EraseOutcome,
    type LibraryItem,
    type SearchHit,
    type SearchResponse,
    type SetupStatus,
    type UnlistenFn,
    type Vod,
  } from "./api";
  import Library, { type LibraryRow } from "./Library.svelte";
  import Player from "./Player.svelte";
  import Results from "./Results.svelte";
  import SearchFilter, { type Sources } from "./SearchFilter.svelte";
  import SearchGrouping from "./SearchGrouping.svelte";
  import { DEFAULT_WITHIN, removeFilter } from "./queryChips";
  import { inTwo } from "./results";
  import Settings from "./Settings.svelte";
  import { settingsWindow } from "./settingsWindow.svelte";
  import Setup from "./Setup.svelte";
  import DeleteOutcome from "./DeleteOutcome.svelte";
  import QuitWaits from "./QuitWaits.svelte";
  import { isAll } from "./deleteAll";
  import Transcript from "./Transcript.svelte";
  import type { PaneTabs } from "./TranscriptHead.svelte";
  import { ownPlayer } from "./ownPlayer.svelte";
  import EditView from "./EditView.svelte";
  import { opensEdits } from "./dragout";
  import { edits } from "./edits.svelte";
  import { ffmpeg } from "./ffmpeg.svelte";
  import EdgeStrip from "./EdgeStrip.svelte";
  import Icon from "./Icon.svelte";
  import { load, save } from "./stored";
  import Modal from "./Modal.svelte";
  import { AUTHOR } from "./links";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { DEMO, demoOff, keysForApp } from "./demo";
  import { is, keyHint, labelOf } from "./keys.svelte";
  import { typesText, type ActionId } from "./keymap";
  import { os } from "./platform";
  import { updates } from "./updates.svelte";
  import { savePlayable } from "./playable";
  import { settings } from "./appSettings.svelte";
  import { theme } from "./theme.svelte";
  import { cuts } from "./cuts.svelte";
  import { clips } from "./clips.svelte";
  import { toast } from "./toasts.svelte";
  import { readAgain, undoRedo as undoRedoIn } from "./undo";
  import Toast from "./Toast.svelte";
  import AnnotationsOffer from "./AnnotationsOffer.svelte";
  import ResolveNote from "./ResolveNote.svelte";
  import { offers } from "./offers.svelte";
  import type { Doc, Settings as SettingsValues } from "./api";
  import { nav, searching, type Search, type Step } from "./nav.svelte";
  import { showsProgress } from "./stretches";
  import { removing } from "./removal.svelte";
  import { pointerAt, selectionKey } from "./bulk";
  import { library as pickedRows } from "./selection.svelte";
  import { clipboardKey, clipboardPaste } from "./copyPaste";
  import { escapeLetsGoOfText, focusCame, middlePastesInFieldOnly, pressLetsGoOfText } from "./textFocus";
  import AnnotationsPane from "./AnnotationsPane.svelte";
  import { isShort, shortMode } from "./shortMode.svelte";
  import { canEmbed } from "./embed";
  import { povLibrary } from "./castLink.svelte";
  import { isSetUp } from "./setup";
  import StreamerCard from "./StreamerCard.svelte";
  import type { PaneRow } from "./annotationRows";
  import { NO_PANE, paneNow, paneSet } from "./pane";

  // The website's VOD pages open straight onto their one VOD, without the
  // library (`library`), with their review controls in the chapters and
  // highlights pane (`review`, `reviewVod`: AnnotationsPane.svelte's).
  let {
    openVod = null,
    library = true,
    review,
    reviewVod,
  }: {
    openVod?: number | null;
    library?: boolean;
    review?: Snippet<[PaneRow]>;
    reviewVod?: Snippet;
  } = $props();

  let setup = $state<SetupStatus | null>(null);
  /** How deleting everything went, where not all of it is gone. */
  let erased = $state<EraseOutcome | null>(null);
  let ready = $derived(setup !== null && isSetUp(setup));

  let vods = $state<Vod[]>([]);
  /** Whether the library has been read: until then, no VODs doesn't mean there are none. */
  let read = $state(false);
  let vodsById = $derived(new Map(vods.map((v) => [v.id, v])));
  let selectedId = $state<number | null>(null);
  let selected = $derived(selectedId === null ? undefined : vodsById.get(selectedId));

  let query = $state("");
  // With a VOD selected, searches cover just it unless the filter is set to all VODs.
  let scopeAll = $state(false);
  let scopeId = $derived(scopeAll ? null : selectedId);
  // What a search looks through, remembered across launches. Both are on at
  // first, so chat search is there to be found. More filters join these as
  // the search grows; the scope isn't kept, since it follows the selection.
  const SOURCES = "vodscribe.searchSources";
  let sources = $state<Sources>(savedSources());
  function savedSources(): Sources {
    try {
      const saved = JSON.parse(load(SOURCES) ?? "null");
      const audio = saved?.audio !== false;
      const chat = saved?.chat !== false;
      // Never neither, whatever was saved.
      return audio || chat ? { audio, chat } : { audio: true, chat: true };
    } catch {
      return { audio: true, chat: true };
    }
  }
  $effect(() => {
    save(SOURCES, JSON.stringify({ audio: sources.audio, chat: sources.chat }));
  });
  // The filter's window and who, for this run of the app: defaults the typed
  // within: and from: override.
  let within = $state(DEFAULT_WITHIN);
  let from = $state("");
  /** What the box, the filter and the VOD open ask for now. */
  const asking = $derived({
    text: query.trim(),
    filter: { vodId: scopeId, speech: sources.audio, chat: sources.chat, within, from: from.trim() || null },
  });
  /** The last answer, with what it answers: it stays up while the next one is
   *  looked for, which can take seconds, and is shown under its own words. */
  type Answer = SearchResponse & { asked: typeof asking };
  let results = $state.raw<Answer | null>(null);
  let searchError = $state<string | null>(null);
  // The results set aside for the VOD under them (a match double-clicked),
  // the words kept in the box: back again when the box is clicked or edited,
  // Enter or the search key is pressed, a VOD is picked from the list, or Back
  // takes them there. Not as Tab goes through the box.
  let aside = $state(false);
  const showResults = $derived(!aside && (results !== null || searchError !== null));
  /** A search of `q` in one text, to compare it by. */
  const searchOf = (q: string, vodId: number | null, s: Omit<Search, "query" | "all" | "aside">) =>
    JSON.stringify([q.trim(), vodId, s.audio, s.chat, s.within, s.from.trim()]);
  /** What the results are of (`searchOf`): the words and the filter they were asked with. */
  const resultsOf = $derived.by(() => {
    if (!results) return null;
    const { text, filter } = results.asked;
    const { vodId, speech, chat, within, from } = filter;
    return searchOf(text, vodId, { audio: speech, chat, within, from: from ?? "" });
  });

  let searchInput = $state<HTMLInputElement>();
  // The search shortcut, as this computer writes it.
  const searchKey = $derived(labelOf("search.focus"));
  // The empty library's tip: a VOD's main keys, as the map has them now; one
  // whose actions have no key is left out.
  const KEY_TIPS: { ids: ActionId[]; does: string }[] = [
    { ids: ["play.toggle"], does: "play/pause" },
    { ids: ["seek.back5", "seek.forward5"], does: "5 s" },
    { ids: ["seek.back10", "seek.forward10"], does: "10 s" },
    { ids: ["seek.back1", "seek.forward1"], does: "1 s" },
  ];
  const keyTips = $derived(
    KEY_TIPS.map((t) => ({ does: t.does, keys: t.ids.map(labelOf).filter(Boolean) })).filter((t) => t.keys.length),
  );
  // The document open, which back and forward go by: an edit, or else a VOD.
  const view = $derived<Doc | null>(
    edits.openId !== null
      ? { kind: "edit", id: edits.openId }
      : selectedId !== null
        ? { kind: "vod", id: selectedId }
        : null,
  );

  // Back and forward (nav.svelte.ts): a step each time what's open changes,
  // or a search's results come up in its place or go.
  const search = $derived<Search>({
    query,
    all: scopeAll,
    audio: sources.audio,
    chat: sources.chat,
    within,
    from,
    aside,
  });
  $effect(() => {
    const doc = view;
    const now = search;
    untrack(() => {
      nav.arrived(doc, now);
      // Where the body is scrolled to now (swapping results and transcript
      // may move it without a scroll).
      noteScroll();
    });
  });
  nav.attach(goTo);
  // A clip carried onto an edit's row opens the edit (dragout.ts), over a
  // search's results too, which are set aside; `back` leaves no step to it.
  opensEdits((id) => {
    if (editOpen && edits.openId === id) return null;
    const goBack = nav.wayBack();
    // What the view alone doesn't say: the VOD in the player (a search's
    // match played there isn't the VOD picked), and the stretch selected.
    const played = playing?.vodId;
    const { doc, selection } = cuts;
    if (showResults) aside = true;
    edits.openEdit(id);
    return {
      shown: edits.loading.then(() => tick()),
      async back() {
        // Why it couldn't be opened, if that's why: still said.
        const { error } = edits;
        goBack();
        // Paused where it was, as the view is (`goTo`).
        playing = played !== undefined && vodsById.has(played) ? { vodId: played, at: null } : null;
        if (error) edits.error = error;
        await tick();
        if (selection && cuts.isOf(doc)) cuts.selection = selection;
      },
    };
  });
  /** How far the body (the results, or the page with nothing open) is
   *  scrolled, for back and forward; a transcript says it itself (Transcript.svelte). */
  function noteScroll() {
    const top = body?.scrollTop ?? 0;
    if (searching(search)) nav.note(view, { results: top });
    else if (!view) nav.note(view, { scroll: top });
  }
  /** Takes step `step`: its view open again, paused where it was, with its
   *  search, and the search's results if it had them, scrolled as they were
   *  (the search runs again, so a VOD removed since has no rows there). */
  function goTo(step: Step) {
    revealing = null;
    query = step.search.query;
    aside = step.search.aside;
    scopeAll = step.search.all;
    sources = { audio: step.search.audio, chat: step.search.chat };
    within = step.search.within;
    from = step.search.from;
    const doc = step.doc;
    if (doc?.kind === "edit") edits.openEdit(doc.id);
    else {
      edits.openEdit(null);
      selectedId = doc?.id ?? null;
      // Brought back as it was left (Player.svelte reads nav.bringBack).
      if (doc) playing = { vodId: doc.id, at: null };
    }
    if (searching(search)) {
      // Over an edit it's of every VOD.
      const vodId = scopeAll || doc?.kind !== "vod" ? null : doc.id;
      bringing = { of: searchOf(query, vodId, search), top: step.left.results ?? 0 };
      return;
    }
    bringing = null;
    // No words: the results go now, not once typing would have paused, so
    // what's scrolled is the view under them.
    if (!query.trim() && !from.trim()) void runSearch();
    // (A transcript puts itself back once its lines are in: only from the top till then.)
    bringScroll(step.left.scroll ?? 0, !!doc);
  }
  /** The results a step goes to, and how far they were scrolled. */
  let bringing = $state.raw<{ of: string; top: number } | null>(null);
  // The results and the transcript take turns in one scroller, which keeps
  // its scroll: results that come up, or are of another search, begin at
  // their top, or where the step to them left them. The same search run again
  // (more of a VOD transcribed) stays where it is.
  const listed = $derived(showResults ? resultsOf : null);
  let wasListed: string | null = null;
  $effect(() => {
    if (bringing && bringing.of === listed) {
      bringScroll(bringing.top, true);
      bringing = null;
    } else if (listed !== null && listed !== wasListed) bringScroll(0, true);
    wasListed = listed;
  });
  let scrolling = 0;
  /** Scrolls the results (or the page with nothing open) back to `top`, as they fill in: from
   *  the next frame, or at once if it's `drawn` (a scroll since is the user's). */
  function bringScroll(top: number, drawn = false) {
    const until = performance.now() + 2000;
    // One asked for since has the scroller.
    const mine = ++scrolling;
    const step = () => {
      const list = body;
      if (mine !== scrolling) return;
      if (list) list.scrollTop = top;
      if (performance.now() < until && (!list || Math.abs(list.scrollTop - top) > 1)) requestAnimationFrame(step);
    };
    if (drawn) step();
    else requestAnimationFrame(step);
  }
  /** What a step goes to, for the arrows' titles. */
  function named(step: Step | undefined): string {
    const doc = step?.doc;
    if (!doc) return "the library";
    if (doc.kind === "vod") return `“${vodsById.get(doc.id)?.title ?? "the VOD"}”`;
    const edit = edits.list.find((e) => e.id === doc.id) ?? (edits.open?.id === doc.id ? edits.open : undefined);
    return `“${edit?.title ?? "the edit"}”`;
  }
  // The mouse's back and forward buttons, but not behind a modal window, as
  // with the keys. (On the website they're the browser's.)
  function onMouseNav(e: MouseEvent) {
    if (DEMO || (e.button !== 3 && e.button !== 4)) return;
    e.preventDefault();
    if (e.type !== "mouseup" || document.querySelector('[aria-modal="true"]')) return;
    if (e.button === 3) nav.goBack();
    else nav.goForward();
  }

  /** Undoes (or redoes) the newest change in the history of what's on screen, and says what it was (undo.ts). */
  const undoRedo = (redo: boolean) => undoRedoIn(redo, onScreen);

  function onWindowKey(e: KeyboardEvent) {
    // Taken already by what has the focus (Alt+← moving an emote provider).
    if (!keysForApp() || e.defaultPrevented) return;
    const target = e.target as HTMLElement | null;
    const typing = !!target?.closest("input, textarea, select, [contenteditable]");
    // Ctrl+Q (⌘Q) quits, as many apps do, over a modal window too; the app has
    // no menu to offer it. (On the website it's the browser's.) A key given to
    // it that types a character is the text field's, as with those below, and
    // isn't meant for it in an open window either.
    const modal = document.querySelector('[aria-modal="true"]');
    if (!DEMO && is(e, "app.quit") && !((typing || modal) && typesText(e, os))) {
      e.preventDefault();
      if (!e.repeat) void api.quit();
      return;
    }
    // A modal window (Settings) has the keys while it's open: undo, back and
    // search mustn't reach the view behind it. Escape closes it (Modal.svelte).
    if (modal) return;
    // Escape in a text field lets go of it: the keys are the selection's again (textFocus.ts).
    if (escapeLetsGoOfText(e)) return;
    // Ctrl/Cmd+Z undoes, Ctrl/Cmd+Shift+Z or Ctrl+Y redoes; text fields keep their own.
    const undo = is(e, "undo");
    if (!typing && (undo || is(e, "redo"))) {
      e.preventDefault();
      undoRedo(!undo);
      return;
    }
    // Back and forward: Alt+Left and Alt+Right, or Cmd+[ and Cmd+] on a Mac.
    const back = is(e, "nav.back");
    if (!typing && (back || is(e, "nav.forward"))) {
      e.preventDefault();
      if (back) nav.goBack();
      else nav.goForward();
      return;
    }
    // A set selected: Escape lets it go, Delete removes the library's;
    // Ctrl+A (⌘A) selects all of the clip bar or the list, by the side the
    // pointer is on (bulk.ts).
    if (!typing && selectionKey(e, rows, (id) => selectedId === id && pick(null))) {
      e.preventDefault();
      return;
    }
    // Ctrl+C, Ctrl+X and Ctrl+V (⌘ on a Mac): the selection or what's
    // picked copied, and pasted where the pointer is (copyPaste.ts; Ctrl+V
    // goes on to the web view, whose paste brings the text); a text field's
    // are its own.
    if (!typing && clipboardKey(e, (id) => vodsById.get(id), editOpen || playerVod !== null)) {
      e.preventDefault();
      return;
    }
    // A key given to one of these that types a character (Search on "/") is
    // the field's while one's typed in.
    if (typing && typesText(e, os)) return;
    // Ctrl/Cmd+F jumps to search from anywhere, even another text field.
    // Ctrl+Shift+B (⇧⌘B) shows or hides the library, Ctrl+Alt+B (⌥⌘B) the
    // pane's column, from anywhere: chords, so a text field has no use for them.
    // Held down, a key repeats: one press, one toggle. A player in full
    // screen lies over all three, so there they do nothing.
    const covered = !!document.querySelector("section.fullscreen");
    if (library && is(e, "view.library")) {
      e.preventDefault();
      if (!e.repeat && !covered) toggleLibrary();
      return;
    }
    if (roomForColumn && is(e, "view.pane")) {
      e.preventDefault();
      if (!e.repeat && !covered) togglePane();
      return;
    }
    if (is(e, "search.focus")) {
      e.preventDefault();
      if (covered) return;
      aside = false;
      searchInput?.focus();
      searchInput?.select();
    }
  }
  // A link dropped where nothing handles it (during setup, say) would otherwise
  // navigate the whole window to it. The library's own drop handling still runs.
  // The website's demo leaves its page's drops alone.
  function keepDropsInApp(e: DragEvent) {
    if (!DEMO) e.preventDefault();
  }

  // `at` is replaced on every jump; the player seeks rather than reloading.
  // The VOD in the player's place, and the jump asked of it (none: it opens
  // where it was left, Player.svelte).
  let playing = $state<{ vodId: number; at: { time: number; play: boolean } | null } | null>(null);
  let playingVod = $derived(playing ? vodsById.get(playing.vodId) : undefined);

  const unlisten: UnlistenFn[] = [];

  async function refreshSetup() {
    setup = await api.setupStatus();
    // At each start: a download a quit cut short, Deno, if it's missing, and a newer ffmpeg or Deno than the one here.
    // Nothing else.
    if (isSetUp(setup)) void api.carryOnDownloads().catch((e) => console.error("carry on downloads", e));
  }

  // News of a VOD taken out of the list (kept for edits) doesn't put it back.
  // One added or taken out makes a new list: moving them all along in this one
  // tells every row of each that moved, so a long library froze the page.
  function upsert(vod: Vod) {
    const i = vods.findIndex((v) => v.id === vod.id);
    if (!vod.listed) {
      if (i >= 0) vods = vods.filter((v) => v.id !== vod.id);
    } else if (i >= 0) vods[i] = vod;
    else vods = [vod, ...vods];
  }

  // The library's list: VODs and edits in one order (`library_order`), by
  // key ("vod:3", "edit:2"). One added since it was read goes on top as it
  // appears, as the library puts it.
  let order = $state<string[]>([]);
  async function loadOrder() {
    order = (await api.libraryOrder().catch(() => [])).map(docKey);
  }
  $effect(() => {
    const keys = [
      ...vods.map((v) => docKey({ kind: "vod", id: v.id })),
      ...edits.list.map((e) => docKey({ kind: "edit", id: e.id })),
    ];
    untrack(() => {
      const known = new Set(order);
      const added = keys.filter((key) => !known.has(key));
      if (added.length) order = [...added, ...order];
    });
  });
  const rows = $derived.by(() => {
    const byKey = new Map<string, LibraryRow>([
      ...vods.map((vod) => [docKey({ kind: "vod", id: vod.id }), { kind: "vod", vod }] as const),
      ...edits.list.map((edit) => [docKey({ kind: "edit", id: edit.id }), { kind: "edit", edit }] as const),
    ]);
    return order.map((key) => byKey.get(key)).filter((row) => row !== undefined);
  });

  let reordering: Promise<void> = Promise.resolve();
  // Rows missing from `items` (added since the reorder began) stay on top.
  function reorder(items: LibraryItem[]) {
    const listed = new Set(items.map(docKey));
    const rowDoc = (r: LibraryRow) =>
      docKey(r.kind === "vod" ? { kind: "vod", id: r.vod.id } : { kind: "edit", id: r.edit.id });
    order = [...rows.map(rowDoc).filter((k) => !listed.has(k)), ...items.map(docKey)];
    const position = new Map(order.map((key, i) => [key, i]));
    const at = (id: number) => position.get(docKey({ kind: "vod", id })) ?? -1;
    vods = [...vods].sort((a, b) => at(a.id) - at(b.id));
    // One save at a time, in order: holding Alt+↓ sends many.
    const all: LibraryItem[] = order.map(docOfKey);
    reordering = reordering.then(() =>
      api
        .reorderLibrary(all)
        .catch(async (e) => {
          toast.error(`Couldn't reorder the library: ${e}`);
          // If reloading fails too, the chain must still go on for the next reorder.
          await reload().catch(() => {});
        })
        // Results come in the library's order as saved: once it is.
        .then(() => void runSearch()),
    );
  }

  // Events that arrive while the list loads (at the start, or again after a
  // reorder failed) are held and applied after it, so the list (possibly read
  // before them) doesn't overwrite them.
  let loaded = false;
  const early: (() => void)[] = [];
  const afterLoad =
    <A extends unknown[]>(f: (...args: A) => void) =>
    (...args: A) =>
      loaded ? f(...args) : early.push(() => f(...args));
  async function reload() {
    loaded = false;
    try {
      vods = await api.listVods();
      read = true;
      await loadOrder();
    } finally {
      loaded = true;
      early.splice(0).forEach((apply) => apply());
    }
  }

  /** The library's list couldn't be read: said, with another try, as an empty list says nothing's in it. */
  function unread(e: unknown) {
    const again = () => void refreshSetup().then(reload).catch(unread);
    toast.error(`Your library couldn't be read: ${e}`, { label: "Try again", run: again });
  }

  // The theme chosen in Settings, and again whenever it changes.
  $effect(() => {
    const chosen = settings.value?.theme;
    if (chosen) theme.apply(chosen);
  });

  onMount(async () => {
    // Whether VODs from sites play in the app's own player: known before one opens.
    void ownPlayer.ask();
    // The window starts hidden (tauri.conf.json) and is shown now that the page
    // is in place, in the theme chosen, rather than as a blank white window or
    // in the system's colors first. (Not after an animation frame: a hidden
    // window may never get one.)
    await settings.load();
    theme.apply(settings.value?.theme ?? "system");
    // Everything deleted before this start, as asked in Settings, and what's
    // left of it if anything (DeleteOutcome.svelte).
    void api
      .eraseOutcome()
      .then((o) => {
        if (o && isAll(o)) toast.stay("All VODscribe data was deleted.");
        else erased = o;
      })
      .catch(() => {});
    // Work the library couldn't be read for: the rest of VODscribe goes on without it.
    void api
      .notStarted()
      .then(
        (work) =>
          work.length > 0 &&
          toast.errorInTurn(`Part of your library couldn't be read, so these don't work: ${work.join(", ")}.`),
      )
      .catch(() => {});
    void getCurrentWindow()
      .show()
      .catch(() => {});
    unlisten.push(updates.start());
    // A document put back by undo or redo: what shows it loads it again.
    unlisten.push(await events.restored(readAgain));
    // What this computer plays, for videos kept from other sites; in the background.
    void savePlayable();
    if (!DEMO) {
      const keep = () => nav.keep();
      window.addEventListener("pagehide", keep);
      unlisten.push(() => window.removeEventListener("pagehide", keep));
    }
    unlisten.push(
      await events.vod(
        afterLoad((vod) => {
          const was = vodsById.get(vod.id);
          upsert(vod);
          // Search covers what's transcribed and the chat fetched: it's run
          // again when more of a VOD is transcribed, a request ends (its lines
          // in) or starts over lines, or its chat comes in.
          const changed =
            !was ||
            vod.transcribed !== was.transcribed ||
            vod.status !== was.status ||
            vod.stretch !== was.stretch ||
            vod.chat !== was.chat;
          if (changed) runSearch();
        }),
      ),
      await events.vodProgress(
        afterLoad((id, stretch, status, progress) => {
          const vod = vods.find((v) => v.id === id);
          // The row shows a running request before any other (stretches.ts).
          if (vod && showsProgress(vod.stretch, vod.status, stretch, status)) {
            vod.stretch = stretch;
            vod.status = status;
            vod.progress = progress;
          }
        }),
      ),
      // Annotations published for a VOD just added: offered.
      await events.annotationsFound(
        afterLoad((id) => {
          const vod = vodsById.get(id);
          if (vod) void offers.offer(vod, true);
        }),
      ),
      // One used replaced the VOD's transcript, though it was transcribed whole
      // before too (`changed`, above): its old lines are in no search now.
      await events.annotationsImported(afterLoad(() => void runSearch())),
      // A file dropped with no path, received: the first of its drop opens,
      // as a dropped file on disk does (the Adder); one that failed, or may
      // have been cut short, says so.
      await events.received(
        afterLoad((received) => {
          if (received.kind === "open") return pick(received.vod);
          if (received.kind === "cut")
            return toast.stay(
              `“${received.name}” may be cut short. If the app it came from was stopped, drop it again.`,
            );
          const what = received.name ? `“${received.name}”` : "the dropped file";
          toast.error(`Couldn't receive ${what}. ${received.why}`);
        }),
      ),
      await events.vodRemoved(
        afterLoad((id) => {
          nav.forget({ kind: "vod", id });
          removing.delete(id);
          // Its annotations offered or on their way: nothing to have them for now.
          offers.forget(id);
          cuts.gone({ kind: "vod", id });
          vods = vods.filter((v) => v.id !== id);
          if (selectedId === id) selectedId = null;
          if (playing?.vodId === id) playing = null;
          runSearch();
        }),
      ),
    );
    try {
      await refreshSetup();
      await reload();
      // The page reloaded (the web view's own Reload): back where it was.
      // Its player carried on meanwhile and is opened again with it.
      if (openVod !== null) select(openVod);
      else if (!DEMO) nav.restore();
    } catch (e) {
      unread(e);
    } finally {
      // The busy cursor (app.css `html.starting`) goes once the library is in.
      document.documentElement.classList.remove("starting");
    }
  });
  onDestroy(() => unlisten.forEach((u) => u()));

  // Searches run as you type; a sequence number drops responses that arrive
  // out of order. Each is one typed: one overtaken by a newer one stops, and
  // if the page's newest was overtaken (two sent close together arriving the
  // other way round), it's asked again. The matches as typed show first, and
  // the words found apart when they come (results.ts `inTwo`).
  let seq = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const searches = inTwo((found: Answer) => {
    results = found;
    searchError = null;
  });
  async function runSearch() {
    const mine = ++seq;
    const asked = asking;
    // A name in From whom lists what it passes with nothing typed, as
    // `from:` typed alone does; nothing typed and no name is no search.
    if (!asked.text && !asked.filter.from) {
      results = null;
      searchError = null;
      searches.cleared();
      return;
    }
    try {
      await searches.run(
        JSON.stringify(asked),
        async (exact) => ({ ...(await api.search(asked.text, asked.filter, true, exact)), asked }),
        () => mine === seq,
      );
    } catch (e) {
      if (mine !== seq) return;
      if (String(e) === OVERTAKEN) void runSearch();
      else {
        // With the last search's gone, so nothing above says what they were of.
        results = null;
        searchError = String(e);
      }
    }
  }

  $effect(() => {
    void asking;
    clearTimeout(timer);
    timer = setTimeout(() => runSearch(), 120);
    return () => clearTimeout(timer);
  });

  $effect(() => {
    updates.busy = vods.some((v) => v.status === "downloading" || v.status === "transcribing");
  });

  // An edit open shows in the player's place, its transcript in the body's,
  // unless a search's results are up.
  const editOpen = $derived(edits.openId !== null && !showResults);

  // The document on screen, whose history undo and redo go through: the edit,
  // or else the VOD in the player (its marks and clip bar), which a search's
  // result plays without opening it; with neither up (a search's results over
  // an edit), the one open. The backend's told, as changes made now are made
  // from it.
  const playerVod = $derived(editOpen ? null : (playingVod?.id ?? null));
  const onScreen = $derived<Doc | null>(playerVod === null ? view : { kind: "vod", id: playerVod });
  $effect(() => {
    if (!DEMO) api.setView(onScreen).catch(() => {});
  });

  function play(vodId: number, time: number) {
    edits.openEdit(null);
    keepPressedInPlace();
    if (playing?.vodId === vodId) playing.at = { time, play: true };
    else playing = { vodId, at: { time, play: true } };
  }

  // Starting the player can move what was clicked: the player opens or
  // reappears above the list, swaps its poster for the video, and its frame
  // taking focus can scroll the page. For a moment after a click, each frame
  // (before it's painted) scrolls the list back so the clicked line stays put,
  // unless the user scrolls meanwhile.
  let body = $state<HTMLElement>();

  // The open VOD's chapters and highlights (or the open edit's), when it has
  // any shown (or removed, to put back), in a column of their own on the window's right, full height
  // and scrolling on its own, the library's mirror; on a window too narrow
  // for three columns, the transcript's heading switches between the
  // transcript and them, the one open remembered.
  const paneDoc = $derived<Doc | null>(
    showResults ? null : editOpen ? view : selected ? { kind: "vod", id: selected.id } : null,
  );
  const paneMarks = $derived([...cuts.shown, ...cuts.removedShown]);
  const paneKinds = $derived({
    chapters: paneMarks.some((m) => m.kind === "chapter"),
    highlights: paneMarks.some((m) => m.kind === "highlight"),
  });
  const paneName = $derived(
    paneKinds.chapters && paneKinds.highlights
      ? "Chapters and highlights"
      : paneKinds.chapters
        ? "Chapters"
        : "Highlights",
  );
  // The heading's switch has less room: "Chapters & highlights".
  const paneLabel = $derived(paneKinds.chapters && paneKinds.highlights ? "Chapters & highlights" : paneName);
  // The library and the pane's column can each be hidden, as an editor's
  // sidebars are, to give the centre their room; the choice is remembered.
  // The library hidden stays mounted, so files dropped anywhere still add.
  const LIBRARY = "vodscribe.library";
  const PANE = "vodscribe.pane";
  let libraryHidden = $state(load(LIBRARY) === "hidden");
  let paneHidden = $state(load(PANE) === "hidden");
  const libraryShown = $derived(library && !libraryHidden);
  /** Where the home page says the library is. */
  const inLibrary = $derived(
    libraryShown ? "on the left" : `in the library, hidden at the left edge${keyHint("view.library")}`,
  );
  function toggleLibrary() {
    libraryHidden = !libraryHidden;
    // What's picked there isn't Delete's with nothing on screen to say so.
    if (libraryHidden) pickedRows.clear();
    save(LIBRARY, libraryHidden ? "hidden" : "shown");
  }
  // A column of its own once the window has the room for three with a
  // centre wide enough to read: 1440 px with the library, 1000 px without
  // it (hidden, or the website's VOD page). Half of a 2560 px screen (1280
  // px) squeezed the player and transcript to a strip between the two side
  // columns, so there the pane is the transcript's tab; a full 1920 px
  // screen keeps the column. Hidden, the column is gone, its edge left; on
  // a window too narrow for it, the pane is the transcript's tab whether
  // hidden or not, with no edge, as there's no column to hide.
  const columnFrom = $derived(libraryShown ? 1440 : 1000);
  let appWidth = $state(0);
  // Too narrow for the column, a VOD's or an edit's transcript heading has
  // the switch between the transcript and the pane, greyed while the pane
  // has nothing to show (so the switch stays where it is as marks come and
  // go); the pane takes the transcript's place only while it has something.
  // (Before the window's width is known, neither.)
  const tabbed = $derived(paneDoc !== null && appWidth > 0 && appWidth < columnFrom);
  const TAB = "vodscribe.paneTab";
  let tab = $state<"transcript" | "annotations">(load(TAB) === "annotations" ? "annotations" : "transcript");
  // Whether there's a pane, and whether it's open, as a column or as the tab.
  // (The marks open are the last VOD's until its player opens the next.)
  let paneWas = NO_PANE;
  // Counts the user's opening and closing it, which `paneWas` has.
  let paneSets = $state(0);
  const pane = $derived.by(() => {
    void paneSets;
    const mine = cuts.isOf(paneDoc);
    const coming = paneDoc?.kind === "edit" || playing?.vodId === paneDoc?.id;
    return (paneWas = paneNow(paneWas, {
      doc: paneDoc && docKey(paneDoc),
      reading: mine ? !cuts.read : coming,
      marks: mine && cuts.shown.some((m) => m.kind !== "cut"),
      removed: mine && cuts.removedShown.length > 0,
      hidden: tabbed ? tab === "transcript" : paneHidden,
    }));
  });
  /** Opens or closes the pane; remembered, unless it has only what's removed to put back. */
  function setPane(open: boolean) {
    const forGood = !pane.onlyRemoved;
    paneWas = paneSet(pane, open);
    paneSets++;
    if (!forGood) return;
    if (tabbed) {
      tab = open ? "annotations" : "transcript";
      save(TAB, tab);
    } else {
      paneHidden = !open;
      save(PANE, paneHidden ? "hidden" : "shown");
    }
  }
  const togglePane = () => setPane(!pane.open);
  const roomForColumn = $derived(pane.shown && appWidth >= columnFrom);
  const column = $derived(roomForColumn && pane.open);
  // The grid's columns: each side column's edge (EdgeStrip.svelte) is one of
  // its own, which stays at the window's edge while the column is hidden.
  const columns = $derived(
    [
      libraryShown && "minmax(280px, 340px)",
      library && "var(--edge-strip)",
      "minmax(0, 1fr)",
      roomForColumn && "var(--edge-strip)",
      column && "minmax(260px, 320px)",
    ]
      .filter(Boolean)
      .join(" "),
  );
  // The middle of the player, where the edges' chevrons go: measured again
  // as the window, the player or what's above it changes; null without one.
  let appEl = $state<HTMLElement>();
  let stageMid = $state<number | null>(null);
  $effect(() => {
    const app = appEl;
    const main = app?.querySelector(".app > .main");
    if (!app || !main) return;
    let frame = 0;
    let stage: Element | null = null;
    const sizes = new ResizeObserver(() => measure());
    const measure = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        const now = main.querySelector(".stage");
        if (now !== stage) {
          if (stage) sizes.unobserve(stage);
          stage = now;
          if (stage) sizes.observe(stage);
        }
        const box = stage?.getBoundingClientRect();
        stageMid =
          box && box.height > 0 ? Math.round(box.top + box.height / 2 - app.getBoundingClientRect().top) : null;
      });
    };
    sizes.observe(main);
    const changes = new MutationObserver(measure);
    changes.observe(main, { childList: true, subtree: true });
    measure();
    return () => {
      cancelAnimationFrame(frame);
      sizes.disconnect();
      changes.disconnect();
    };
  });
  // Short mode (shortMode.svelte.ts): the main column's size, and the
  // tallest the picture is let be (the website's demo sets its own share).
  let mainWidth = $state(0);
  let mainHeight = $state(0);
  let pictureMost = $state(0);
  $effect(() => {
    shortMode.on = isShort(mainWidth, mainHeight, pictureMost);
  });
  // Short mode's swap between the player and the transcript: only for a
  // picture to show with nothing else asked for in the transcript's place (a
  // search's results, an edit). Otherwise the player stays and offers no swap.
  const swappable = $derived(
    shortMode.on && !editOpen && !showResults && !!playingVod && canEmbed(playingVod) && !playingVod.audio_only,
  );
  // The player alone in the column: swappable, and swapped to the player.
  const alone = $derived(swappable && !shortMode.pane);
  const inTab = $derived(tabbed && pane.open);
  // Once the pane has been the open tab for a VOD (or the pointer rests on
  // its segment), it stays laid out, hidden, while the transcript is: the
  // switch shows one and hides the other, as the transcript is kept; made
  // afresh at every switch, the pane of a long VOD took a moment to come.
  const paneKey = $derived(paneDoc ? docKey(paneDoc) : null);
  let paneKeptFor = $state<string | null>(null);
  $effect(() => {
    if (inTab) paneKeptFor = paneKey;
  });
  const tabPane = $derived(tabbed && pane.shown && (inTab || (paneKey !== null && paneKeptFor === paneKey)));
  const paneTabs = $derived<PaneTabs | null>(
    tabbed
      ? {
          open: inTab ? "annotations" : "transcript",
          label: paneLabel,
          enabled: pane.shown,
          onopen: (to) => setPane(to === "annotations"),
          onnear: () => (paneKeptFor = paneKey),
        }
      : null,
  );
  let pressed: { el: HTMLElement; at: number } | null = null;
  $effect(() => {
    const list = body;
    if (!list) return;
    const remember = (e: PointerEvent) => {
      const el = (e.target as HTMLElement).closest<HTMLElement>("button");
      pressed = el ? { el, at: performance.now() } : null;
    };
    list.addEventListener("pointerdown", remember);
    return () => list.removeEventListener("pointerdown", remember);
  });
  function keepPressedInPlace() {
    const list = body;
    const p = pressed;
    pressed = null;
    if (!list || !p || performance.now() - p.at > 1000 || !list.contains(p.el)) return;
    const el = p.el;
    const top = el.getBoundingClientRect().top;
    const until = performance.now() + 1000;
    let stop = false;
    const userScrolled = () => (stop = true);
    list.addEventListener("wheel", userScrolled, { passive: true });
    list.addEventListener("keydown", userScrolled);
    const step = () => {
      if (!stop && el.isConnected) {
        // The app's page never scrolls (the website's demo is part of one that does).
        if (!DEMO && document.scrollingElement) document.scrollingElement.scrollTop = 0;
        const moved = el.getBoundingClientRect().top - top;
        if (Math.abs(moved) >= 1) list.scrollTop += moved;
      }
      if (!stop && performance.now() < until) requestAnimationFrame(step);
      else {
        list.removeEventListener("wheel", userScrolled);
        list.removeEventListener("keydown", userScrolled);
      }
    };
    requestAnimationFrame(step);
  }

  /** The search match last double-clicked, for its VOD's transcript to show (Transcript.svelte). */
  let revealing = $state<SearchHit | null>(null);
  /** Match `hit` double-clicked: its two clicks have played it, and now the
   *  results give way to its VOD's transcript, scrolled to it in the
   *  transcript or the chat (a step: back brings the results back). The
   *  words stay in the box, and the search's scope with them: results over
   *  every VOD stay so with this one open, to come back as they were. The
   *  transcript is brought out where something else would have its place: the
   *  pane's tab (the one chosen is still what the next start opens), or the
   *  player in a short window. */
  function reveal(hit: SearchHit) {
    if (scopeId !== hit.vod_id) scopeAll = true;
    select(hit.vod_id);
    aside = true;
    tab = "transcript";
    shortMode.pane = true;
    revealing = hit;
  }

  // Selecting a VOD opens its player paused, ready to jump around.
  /** Out of the open edit to VOD `vodId`, paused at `time`: from an edit's
   *  source link, what the edit plays of it staying lit (`keepLit`:
   *  `edits.lit`), or from a cast member's link to their stream at a moment
   *  (castLink.svelte.ts), which brings back a search's results set aside
   *  (`bringResults`: over it, if the box has words), as picking it from the
   *  list does. */
  function openVodAt(vodId: number, time: number, { keepLit = false, bringResults = false } = {}) {
    const lit = keepLit ? edits.lit : null;
    edits.openEdit(null);
    edits.lit = lit;
    if (bringResults) aside = false;
    selectedId = vodId;
    if (playing?.vodId === vodId) playing.at = { time, play: false };
    else playing = { vodId, at: { time, play: false } };
  }
  // A clip deleted by taking all of it out in the editor: its VOD, with the clip bar it was on.
  edits.openVod = (vodId, time) => openVodAt(vodId, time);
  // The website has no library of the visitor's own: its links to other streams go to their sites.
  $effect(() => {
    povLibrary.vods = DEMO ? [] : vods;
    povLibrary.open = DEMO ? null : (vodId, time) => openVodAt(vodId, time, { bringResults: true });
  });

  /** Opens VOD `id` (or none), paused where its playhead was left this session (its start if it's new),
   *  unless it's the one on screen. */
  function select(id: number | null) {
    if (id !== edits.lit?.vodId) edits.lit = null;
    // On screen already: as it is. Else it opens where it was left (Player.svelte).
    const shown = edits.openId === null && playing?.vodId === id;
    edits.openEdit(null);
    selectedId = id;
    if (id !== null && !shown) playing = { vodId: id, at: null };
  }

  /** VOD `id` picked from the list: opened, with a search's results over it
   *  (limited to it) if the box has words, even ones set aside. One added by
   *  a link to a moment (`at`) opens there, paused, and is still left where it
   *  was (`nav.visit`). */
  function pick(id: number | null, at?: number) {
    if (id !== null && at !== undefined) {
      nav.visit({ kind: "vod", id }, at);
      return openVodAt(id, at, { bringResults: true });
    }
    aside = false;
    select(id);
  }

  // Edits show in the clip bar under the player (ClipStrip.svelte); one opened
  // there takes the main area, and a VOD picked (or played) takes it back.
  edits.start();
  ffmpeg.start();
  // Whether a rendered edit is current depends on how clips are made, so a
  // change of that in Settings reads them again once it's saved.
  const madeWith = (s: SettingsValues | null) => s && `${s.clip_format} ${s.clip_codec} ${s.clip_quality}`;
  let editsMadeWith = madeWith(settings.value);
  settings.onSaved((saved) => {
    if (madeWith(saved) === editsMadeWith) return;
    editsMadeWith = madeWith(saved);
    edits.reread();
  });
  $effect(() => {
    if (edits.openId !== null) selectedId = null;
  });
</script>

<svelte:window
  onkeydown={onWindowKey}
  onpointerdowncapture={(e) =>
    pressLetsGoOfText(e.target as Element | null, document.activeElement as HTMLElement | null)}
  onfocusin={(e) => focusCame(e.target as Element | null)}
  onpointermove={(e) => pointerAt(e.clientX, e.clientY)}
  ondragover={keepDropsInApp}
  ondrop={keepDropsInApp}
  onmousedown={onMouseNav}
  onmouseup={onMouseNav}
  onpointerupcapture={(e) => DEMO || middlePastesInFieldOnly(e, document.activeElement as HTMLElement | null)}
  onmouseupcapture={(e) => DEMO || middlePastesInFieldOnly(e, document.activeElement as HTMLElement | null)}
/>
<svelte:document onpaste={clipboardPaste} />

<!-- The chapters and highlights pane: the window's right column, or the transcript's tab. -->
{#snippet annotationsPane(full: boolean, visible = true)}
  {#if paneDoc?.kind === "edit"}
    <AnnotationsPane vod={null} edit={paneDoc.id} {full} {visible} onplay={(time) => edits.playAt(time)} />
  {:else if selected}
    {@const vod = selected}
    <AnnotationsPane {vod} {full} {visible} onplay={(time) => play(vod.id, time)} {review} {reviewVod} />
  {/if}
{/snippet}

{#if setup === null}
  <!-- Loading -->
{:else if !ready}
  <Setup status={setup} onchange={refreshSetup} />
  <Toast />
{:else}
  <div
    class="app"
    class:library-hidden={library && libraryHidden}
    style:grid-template-columns={columns}
    bind:clientWidth={appWidth}
    bind:this={appEl}
  >
    {#if library}
      <Library
        {rows}
        {selectedId}
        {read}
        hidden={libraryHidden}
        onshow={() => libraryHidden && toggleLibrary()}
        onselect={pick}
        onreorder={reorder}
        onopenedit={(id) => edits.openEdit(id)}
      />
      <EdgeStrip
        side="left"
        open={libraryShown}
        label={libraryShown ? "Hide the library" : "Show the library"}
        hint={keyHint("view.library")}
        mid={stageMid}
        ontoggle={toggleLibrary}
      />
    {/if}
    <!-- In the website's demo, the page has its own <main>. -->
    <svelte:element
      this={DEMO ? "div" : "main"}
      class="main"
      data-press-blurs-text
      class:alone
      bind:clientWidth={mainWidth}
      bind:clientHeight={mainHeight}
    >
      <div class="picture-most" aria-hidden="true" bind:clientHeight={pictureMost}></div>
      <div class="toolbar">
        <!-- The window's way back and forward between what was open (nav.svelte.ts). -->
        <div class="nav">
          <button
            class="icon back"
            onclick={() => nav.goBack()}
            disabled={!nav.back.length}
            title={nav.back.length ? `Back to ${named(nav.back.at(-1))}${keyHint("nav.back")}` : "Back"}
            aria-label="Back"
          >
            <Icon name="arrow-left" size={18} />
          </button>
          <button
            class="icon forward"
            onclick={() => nav.goForward()}
            disabled={!nav.forward.length}
            title={nav.forward.length ? `Forward to ${named(nav.forward.at(-1))}${keyHint("nav.forward")}` : "Forward"}
            aria-label="Forward"
          >
            <Icon name="arrow-right" size={18} />
          </button>
        </div>
        <div class="search">
          <span class="search-icon muted"><Icon name="search" /></span>
          <input
            type="search"
            placeholder="Search for a phrase…"
            bind:value={query}
            bind:this={searchInput}
            onclick={() => (aside = false)}
            onkeydown={(e) => e.key === "Enter" && (aside = false)}
            oninput={() => (aside = false)}
            aria-label="Search"
            autocorrect="off"
            autocapitalize="off"
            spellcheck="false"
            title="Search{keyHint('search.focus')}"
          />
        </div>
        <SearchFilter
          bind:scopeAll
          bind:sources
          bind:within
          bind:from
          {selected}
          vods={vodsById}
          typed={results?.query ?? null}
        />
        <button
          class="icon"
          class:on={settingsWindow.open}
          onclick={() => (settingsWindow.open = !settingsWindow.open)}
          {...demoOff("The web demo has no settings. In the app: GPU speed-up, video downloader updates and storage.")}
          aria-label="Settings"
          aria-haspopup="dialog"
          aria-expanded={settingsWindow.open}
          title="Settings"><Icon name="settings" size={18} /></button
        >
        <Modal bind:open={settingsWindow.open} label="Settings">
          <Settings
            oncleared={(whole) => {
              // Else it says there why it stopped, unless setup is needed.
              if (whole) settingsWindow.open = false;
              refreshSetup();
            }}
          />
        </Modal>
      </div>

      {#if showResults && results}
        <SearchGrouping query={results.query} onremove={(text) => (query = removeFilter(query, text))} />
      {/if}

      {#if editOpen}
        <EditView vods={vodsById} onopenvod={(vodId, time) => openVodAt(vodId, time, { keepLit: true })} />
      {:else if playing && playingVod}
        {#key playing.vodId}
          <Player vod={playingVod} at={playing.at} swap={swappable} />
        {/key}
      {/if}

      <div class="below">
        <div class="body" class:away={inTab} bind:this={body} onscroll={noteScroll}>
          {#if showResults && searchError}
            <p class="error-text pad" role="alert">{searchError}</p>
          {:else if showResults && results?.query.error}
            <!-- What's wrong with the text shows under the box, in the grouping's place. -->
          {:else if showResults && results}
            {@const { text, filter } = results.asked}
            <Results
              hits={results.hits}
              truncated={results.truncated}
              waiting={results.asked !== asking}
              more={results.more}
              stopped={results.stopped}
              vods={vodsById}
              query={text || `from ${filter.from}`}
              scope={filter.vodId === null ? undefined : vodsById.get(filter.vodId)}
              sources={results.query.sources ?? { audio: filter.speech, chat: filter.chat }}
              onplay={play}
              onreveal={reveal}
              onclearscope={() => (scopeAll = true)}
            />
          {:else if editOpen}
            {#key edits.openId}
              <Transcript edit={edits.openId} vods={vodsById} tabs={paneTabs} onplay={(time) => edits.playAt(time)} />
            {/key}
          {:else if selected}
            <!-- Made afresh for each VOD, so nothing of the last one (its lines, row
               heights, a seek in progress) shows under the next while it loads. -->
            {#key selected.id}
              <Transcript
                vod={selected}
                reveal={revealing?.vod_id === selected.id ? revealing : null}
                onrevealed={() => (revealing = null)}
                tabs={paneTabs}
                onplay={(time) => play(selected.id, time)}
              />
            {/key}
          {:else if read}
            <div class="home">
              <div class="empty">
                <span class="glyph muted"><Icon name={vods.length === 0 ? "film" : "search"} size={28} /></span>
                {#if vods.length === 0}
                  <h2>{edits.list.length ? "No VODs in your library" : "Your library is empty"}</h2>
                  <p class="muted">
                    Paste a link from Kick, Twitch, YouTube or another video site {inLibrary}, or drop a video file
                    here. Transcribe it, and what's said is turned into text on your computer, every word of it
                    searchable.
                  </p>
                {:else}
                  <h2>Search every VOD</h2>
                  <p class="muted">
                    <!-- Search's key can be taken away (Settings › Controls): then the box is to click. -->
                    {#if searchKey}
                      Press <kbd>{searchKey}</kbd> to search
                    {:else}
                      Search
                    {/if}
                    {vods.length === 1 ? "your VOD, or pick it" : `all ${vods.length} VODs, or pick one`}
                    {inLibrary}{libraryShown ? "" : ","} to read its transcript.
                  </p>
                  {#if keyTips.length}
                    <p class="keys muted">
                      <Icon name="keyboard" size={14} /> While a VOD is open:
                      {#each keyTips as tip, i (tip.does)}{i ? ", " : ""}{#each tip.keys as k, j (j)}<kbd>{k}</kbd
                          >{/each}
                        {tip.does}{/each}.
                    </p>
                  {/if}
                {/if}
              </div>
              <span class="credit">Made with <span class="heart">❤︎</span> by {AUTHOR}</span>
            </div>
          {/if}
        </div>
        {#if tabPane}
          <div
            class="pane"
            class:away={!inTab}
            id="annotations-panel"
            role="tabpanel"
            aria-labelledby="tab-annotations"
          >
            {@render annotationsPane(false, inTab)}
          </div>
        {/if}
      </div>
    </svelte:element>
    {#if roomForColumn}
      <EdgeStrip
        side="right"
        open={column}
        label="{column ? 'Hide' : 'Show'} {paneName.toLowerCase()}"
        hint={keyHint("view.pane")}
        mid={stageMid}
        ontoggle={togglePane}
      />
    {/if}
    {#if column}
      <div class="pane side" id="annotations-panel">
        {@render annotationsPane(true)}
      </div>
    {/if}
  </div>
  <Toast />
  <AnnotationsOffer />
  <StreamerCard />
  <ResolveNote />
{/if}
<DeleteOutcome bind:outcome={erased} />
<QuitWaits />

<style>
  /* The library, the main column and the chapters and highlights pane (a
     column on the right as the library is on the left, a little narrower),
     with an edge between each side column and the main one: their columns
     are App's `columns`. */
  .app {
    --edge-strip: 12px;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    /* The website's demo sets its own height. */
    height: var(--app-height, 100vh);
  }

  /* The library hidden: still there (its drops still add), out of the grid. */
  .app.library-hidden > :global(.library-pane) {
    display: none;
  }

  /* Each side column's edge draws the line between it and the main column. */
  .app > :global(.library-pane) {
    border-right: none;
  }

  .app > .pane.side > :global(.annotations-pane) {
    border-left: none;
  }

  /* Under the player: the transcript (or the results); on a narrow window,
     or the chapters and highlights pane in its place, whichever tab is open. */
  .below {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .pane {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
    min-width: 0;
  }

  .pane > :global(aside) {
    flex: 1;
  }

  .pane.away {
    display: none;
  }

  /* The pane in the transcript's place: of the transcript, only its heading
     (with the switch back) stays, over the pane. */
  .body.away {
    flex: none;
    overflow: hidden;
  }

  .main {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
  }

  /* Short mode, the player alone: it takes the column, the transcript's place left out. */
  .main.alone > :global(section) {
    flex: 1;
  }

  .main.alone > .below {
    display: none;
  }

  /* How tall the picture is let be (Player.svelte's .frame), measured. */
  .picture-most {
    position: absolute;
    width: 0;
    height: var(--player-max-height, 44vh);
    visibility: hidden;
    pointer-events: none;
  }

  .nav {
    display: flex;
    gap: 2px;
  }

  .toolbar {
    display: flex;
    gap: 8px;
    align-items: center;
    padding: 10px 14px 10px 16px;
    border-bottom: 1px solid var(--border);
    background: var(--surface);
  }

  .search {
    position: relative;
    flex: 1;
    display: flex;
    align-items: center;
    min-width: 0;
  }

  .search-icon {
    position: absolute;
    left: 11px;
    display: flex;
    pointer-events: none;
  }

  .search input {
    padding-left: 34px;
    font-size: 15px;
  }

  .body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
  }

  .home {
    display: flex;
    flex-direction: column;
    align-items: center;
    min-height: 100%;
  }

  .empty {
    max-width: 440px;
    margin: 14vh auto 32px;
    text-align: center;
    padding: 0 16px;
  }

  .empty h2 {
    margin: 0 0 6px;
    font-size: 17px;
  }

  .empty p {
    margin: 0 0 12px;
  }

  .keys {
    font-size: 12px;
    margin-top: 20px;
    line-height: 2;
  }

  .credit {
    margin: auto 0 18px;
    color: var(--muted);
    font-size: 12px;
    font-weight: 400;
  }

  .heart {
    color: #e5484d;
    margin: 0 3px;
  }

  .pad {
    padding: 0 16px;
  }
</style>
