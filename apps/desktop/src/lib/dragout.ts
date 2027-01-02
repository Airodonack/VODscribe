// Carrying a stretch of the timeline (or a clip's pill) somewhere: an
// Alt-drag on the timeline (Option on a Mac), a press held
// on the picture, a pill dragged from the clip bar, or a highlight's row
// dragged from the annotations pane (into an edit, a group named for it). Inside the window it's
// the app's own drag, showing the stretch's frame over its waveform. It lands
// on the clip bar (kept as a clip), on an edit's row in the library's list
// (a copy of the stretch put at the end of that edit; no clip), or on "Make
// new edit" atop the list (an edit made with it); dropped anywhere else,
// nothing happens. Held near the top or bottom of that list, it scrolls.
// Resting on an edit's row (resting.ts) opens that edit under it
// (`opensEdits`), to drop it on its timeline or its clip bar; let go on
// nothing, or called off (Escape), what was open before is back; dropped in
// another edit, that one opens. The document it came from is closed by then,
// so what's made of it is asked of that document, not of the one shown.
// Taken past the window's edge, it becomes the system's drag of the clip's
// file, into a video editor or a folder: a clip without a pill,
// forgotten once the drag's over (the file is the other app's then), seen
// meanwhile nowhere but in the list of jobs once it's let go on another app.
// Its file (each one's, for several picked) is made as the carry begins
// where its footage is here (the VOD plays from a file here), first in the
// queue; one to download from a site, at the edge (a carry that stays in the
// window asks nothing of the site). Before the first download from a site,
// the note on permission is asked at the edge instead, and no drag begins:
// said yes to, the clip is made in the clip bar, to drag from there, which
// is said (`downloading`). The system's drag begins at
// the edge at once, while the button is down, the file handed over once
// it's made (where the system can wait for it: `beforeMade`); else it begins
// once the file's there. An app that takes only files already made, let go on before it is,
// gets nothing: that's said, and the clip is kept in the clip bar to drag
// again (`finishedOnly`). Called off (Escape), or dropped on nothing or
// inside the window where no clip is kept, the clip made for it goes, its
// making stopped. Brought back over the window, the system's drag lands
// where a carry would (`backOver`, `backDropped`): on the clip bar it keeps
// the clip. Let go on another app that waits for it while it's made, that's
// said (`making`), on every system: the app may show nothing meanwhile. An
// app that refuses it unmade hears `finishedOnly` instead. Each drag says
// one thing at most at a time: a toast replaces the one before, and the
// same words aren't said again while they're up (`toast.showUnlessUp`).

import {
  api,
  events,
  thumbUrl,
  type Clip,
  type ClipEncoding,
  type ClipFormat,
  type Doc,
  type DragEnded,
  type Edit,
  type LibraryItem,
  type Put,
  type Vod,
} from "./api";
import { settings } from "./appSettings.svelte";
import { resolveNote } from "./resolveDrop.svelte";
import { clips } from "./clips.svelte";
import { cuts } from "./cuts.svelte";
import { edits, putOf, type Stretch } from "./edits.svelte";
import { PEAKS_RATE, columns, stretchIn } from "./media";
import { lessMotion } from "./motion";
import { formatTime, playsFromFile } from "./platform";
import { toast } from "./toasts.svelte";
import { DRAG_SLOP, holds, type PressToDrag } from "./pressToDrag";
import { scrollAtEdges } from "./edgeScroll";
import { resting } from "./resting";

/** How long a press is held before it picks the clip up. */
export const HOLD_MS = 250;
const FLY_MS = 150;

/** The files of the clips being dragged out, and the folder of the names
 *  each is handed out by, so the library doesn't add them if they're
 *  dropped back on the window (Library.svelte). */
let outgoing: { file: string; names: string }[] = [];

/** While a clip's file is being dragged out (until it's let go on another
 *  app, or the system's drag is over): brought back over the window, it isn't
 *  something dropped in to add. */
let out = false;
/** The number the last drag of clips out was given; `numbered`, the last
 *  given any drag out (an edit's too), so each hears its own end. */
let drags = 0;
let numbered = 0;
// The clips carried, from when they're made for it, and those in drags out
// whose end is still to come, each with how many have it: the same stretch
// picked up again meanwhile is the same clip, forgotten only once the last of
// them is over.
const inUse = new Map<number, number>();
/** What carries wait for: clips one of them has (`inUse`) once they're in. */
const coming = new Set<Promise<Clip[]>>();

/** The clips `files` makes for a carry, held for it from when they're in
 *  till it lets go of them (`release`). */
function heldOnceIn(files: () => Promise<Clip[]>): Promise<Clip[]> {
  const made = files().then((list) => {
    for (const c of list) inUse.set(c.id, (inUse.get(c.id) ?? 0) + 1);
    return list;
  });
  coming.add(made);
  const over = () => coming.delete(made);
  made.then(over, over);
  return made;
}

/** A carry, or the drag out it became, is over: its clips `list` are no longer held for it. */
function release(list: Clip[]) {
  for (const c of list) {
    const left = (inUse.get(c.id) ?? 1) - 1;
    if (left > 0) inUse.set(c.id, left);
    else inUse.delete(c.id);
  }
}
export const draggingOut = () => out;

/** Whether `paths` are just the clips being dragged out: their files, or
 *  the names they're handed out by. */
export function isOutgoing(paths: string[]): boolean {
  const named = (p: string, names: string) => p.startsWith(names + "/") || p.startsWith(names + "\\");
  return (
    outgoing.length > 0 &&
    paths.length > 0 &&
    paths.every((p) => outgoing.some((o) => p === o.file || named(p, o.names)))
  );
}

/** The folder clip `id`'s file `file` is handed out by its names in: beside
 *  the file, named by the clip's id (`Paths::clip_names`), whichever make
 *  the file is. */
function namesOf(file: string, id: number): string {
  return file.slice(0, Math.max(file.lastIndexOf("/"), file.lastIndexOf("\\")) + 1) + id;
}

/** Whether the system's drag can begin before the files are made (the app
 *  hands them over once they are); else it waits for them. */
const beforeMade = () => api.dragBeforeMade().catch(() => false);

/** Forgets `clip` if it was made only to be dragged out (no pill in the clip
 *  bar): its making stopped, and its file deleted unless it was handed out. */
export function forgetHidden(clip: Clip | null | undefined) {
  if (!clip) return;
  // One asked for meanwhile (C, or its stretch picked up again) may be this
  // one, its answer to come.
  const asked = clips.coming();
  if (asked || coming.size) return void Promise.allSettled([asked, ...coming]).then(() => forgetHidden(clip));
  // As it is now: kept in the clip bar meanwhile (C, or a drop there), or
  // carried or still being handed over (`inUse`), it stays.
  const now = clips.list.find((c) => c.id === clip.id) ?? clip;
  if (!now.shown && !inUse.has(now.id)) api.deleteClip(now.id).catch((e) => console.error("forget dragged clip", e));
}

/** Puts `clip`, made only to be dragged out, in its clip bar (a pill), to be
 *  dragged again once it's made. */
function keepHidden(clip: Clip) {
  if (!clip.shown) api.keepClip(clip.id).catch((e) => console.error("keep dragged clip", e));
}

/** What's said when `count` clips were let go on an app that takes only
 *  files already made (`receiver`, if its name is known) before theirs were;
 *  `bar`, the clip bar they're in: a piece's of the open edit isn't the one shown,
 *  and a clip open in the editor has no clip bar under it. */
export function finishedOnly(receiver: string | null, count: number, bar = "the clip bar"): string {
  const making = count > 1 ? "The clips are being made; drag them" : "The clip is being made; drag it";
  return `${receiver || "That app"} takes finished files only. ${making} from ${bar} when ${count > 1 ? "they're" : "it's"} ready.`;
}

/** What's said when `count` clips pulled out of the window are downloaded
 *  into the clip bar instead, the note before downloading said yes to. */
export function downloading(count: number): string {
  return count > 1
    ? "Downloading the clips. Drag them from the clip bar when they're ready."
    : "Downloading the clip. Drag it from the clip bar when it's ready.";
}

/** What's said when clips let go on another app are still being made:
 *  `count` of them, which land there once made. */
export function making(count: number): string {
  return count > 1
    ? `Making ${count} clips. They'll be where you dropped them once they're made.`
    : "Making the clip. It'll be where you dropped it once it's made.";
}

/**
 * Starts the system drag of the files of clips `list` (one, or several in
 * one drag), made or (`beforeMade`) being made, showing `image` (a PNG) if
 * given; while `down()`, the button is still down. True if the drag was
 * asked for (then its end, "drag-ended", lets go of the clips (`release`) and
 * forgets one made only for it); false if the button was let go first, when nothing is asked and the clips
 * are the caller's to forget.
 */
async function dragOut(
  list: Clip[],
  image?: Uint8Array,
  down: () => boolean = () => true,
  vodId?: number,
): Promise<boolean> {
  if (!list.length || list.some((c) => c.status === "error")) return false;
  outgoing = list
    .filter((c) => c.status === "ready" && c.file_path)
    .map((c) => ({ file: c.file_path!, names: namesOf(c.file_path!, c.id) }));
  out = true;
  // Over a moment after the system says so (events about the drag can come
  // just after), unless another's begun. The system says so only once the
  // files went where they were dropped, or couldn't: however long their
  // making takes, they're not forgotten before. Another can begin meanwhile
  // (let go on a file manager that copies them as they're made), so the end
  // heard is this one's only if it bears its number (`mine`, sent with it).
  const mine = (drags = ++numbered);
  const own = back;
  let stop: (() => void) | undefined;
  let stopLetGo: (() => void) | undefined;
  let stopMaking: (() => void) | undefined;
  // What's said of it while it's still being made (`making`), till it's over.
  let told: number | undefined;
  let ended = false;
  const over = (end?: DragEnded) => {
    if ((end && end.drag !== mine) || ended) return;
    ended = true;
    release(list);
    stop?.();
    stopLetGo?.();
    stopMaking?.();
    if (told !== undefined) toast.drop(told);
    if (end?.failed) clips.error = `Couldn't make the clip: ${end.failed}`;
    // Let go on DaVinci Resolve, or perhaps (where the system can't tell),
    // with MP4 clips it can't open: asked whether to switch to MOV. Refused
    // there, they're kept in the clip bar, to drag again, made again as MOV
    // if switched.
    if (end?.resolve) {
      const remake = () => list.forEach((c) => void remadeOnceMade(c, vodId));
      resolveNote.show(end.resolve, list.length, end.resolve === "refused" ? remake : undefined);
    }
    if (end?.resolve === "refused") list.forEach(keepHidden);
    // Let go on an app that takes only files already made, before they were:
    // said, and they're kept in the clip bar, to drag again once made.
    else if (end?.finished_only) {
      const shown = vodId === undefined || vodId === clips.vodId;
      const on = edits.open?.snippet_of ? "the clip bar this clip is on" : undefined;
      toast.showUnlessUp(finishedOnly(end.receiver, list.length, shown ? on : "its VOD's clip bar"));
      list.forEach(keepHidden);
    }
    // Made only for this: forgotten (the file stays, if it was handed out);
    // unless it was brought back and dropped on the clip bar, which keeps it.
    else if (own?.kept) void own.kept.then((kept) => kept || list.forEach(forgetHidden));
    else list.forEach(forgetHidden);
    noWayBack(own);
    setTimeout(() => {
      if (mine !== drags) return;
      out = false;
      outgoing = [];
    }, 1000);
  };
  stop = await events.dragEnded(over).catch(() => undefined);
  stopLetGo = await letGoElsewhere(mine, own);
  // Let go on another app before they're all made: said once.
  stopMaking = await events
    .dragMaking((made) => {
      if (made.drag === mine && told === undefined) told = toast.showUnlessUp(making(made.making));
    })
    .catch(() => undefined);
  // Let go while that was set up (the release was already on its way when
  // the edge was crossed): a drag begun now, with no button down, would
  // never end. Nothing begun; undone as if never asked.
  if (!down()) {
    stop?.();
    stopLetGo?.();
    stopMaking?.();
    backLeft();
    if (mine === drags) out = false;
    return false;
  }
  performance.mark("drag-start");
  const began = await api
    .dragClips(
      list.map((c) => c.id),
      image,
      mine,
    )
    .catch((e) => {
      console.error("drag", e);
      clips.error = String(e);
      return false;
    });
  // Refused, or not begun because the button came up first (clips.rs
  // `start_drag`, said by the result, not an error): a drag that never was.
  if (!began) over();
  return true;
}

/** A drag out can't be brought back over the window any more, as `own` was
 *  to (`back`). Not a later one's, on screen now. One with none lit nothing
 *  up: what's carried by its end, which can be minutes after it was let go,
 *  is something else. */
function noWayBack(own: typeof back) {
  if (!own || back !== own) return;
  back = null;
  backLeft();
}

/**
 * Once drag `mine` is let go on another app, it can't come back over the
 * window as `own`, and files dropped there are others', to add: its files may
 * be minutes being made or copied yet, and "drag-ended" comes only then.
 * Unless another drag has begun since, whose window it is. Gives what stops
 * listening for it.
 */
function letGoElsewhere(mine: number, own: typeof back): Promise<(() => void) | undefined> {
  return events
    .dragLetGo((drag) => {
      if (drag !== mine || mine !== drags) return;
      out = false;
      noWayBack(own);
    })
    .catch(() => undefined);
}

/** The format clip (or edit) `clip`'s file is in, by its extension. */
const formatOf = (clip: { file_path?: string | null }): ClipFormat =>
  /\.(mov|wav)$/i.test(clip.file_path ?? "") ? "mov" : "mp4";

/**
 * Starts the system drag of edit `edit`'s rendered video out of the window
 * (call while the button is down). Rendered otherwise than clips are made
 * now (`madeAsWanted`: Settings › Encoding changed since), it's rendered
 * again instead, to drag once it's ready, as a clip is made again. Let go
 * on DaVinci Resolve as MP4, as a clip's: refused there on X11, and once
 * it's over asked whether to switch to MOV (or where the system doesn't say
 * where it went, and Resolve is installed); switched, the edit is rendered
 * again so, to drag once it's ready.
 */
export async function dragEditOut(edit: Edit): Promise<void> {
  await settings.load();
  const want = settings.value ?? { clip_format: "mp4" };
  if (!madeAsWanted(edit, want)) {
    // Nothing lands where it's let go: said why, and what to do.
    toast.show(`“${edit.title}” is rendering as ${madeAsSaid(edit, want)}. Drag it again once it's rendered.`);
    return edits.render(edit.id);
  }
  const mine = ++numbered;
  let stop: (() => void) | undefined;
  stop = await events
    .dragEnded((end) => {
      if (end.drag !== mine) return;
      stop?.();
      if (!end.resolve) return;
      const remake = async () => {
        await settings.load();
        if (formatOf(edit) !== (settings.value?.clip_format ?? "mp4")) await edits.render(edit.id);
      };
      // (Given to it or not, the edit's video is MP4 till it's rendered again.)
      resolveNote.show(end.resolve, 1, () => void remake(), "edit");
    })
    .catch(() => undefined);
  const began = await api.dragEdit(edit.id, mine).catch((e) => {
    edits.error = String(e);
    return false;
  });
  if (!began) stop?.();
}

/** Asks for the system's drag of files that are there already, with its
 *  picture and the page's number for it; false if the button came up first. */
type HandOut = (image: Uint8Array | undefined, drag: number) => Promise<boolean>;

/**
 * Starts the system's drag of files that are there already (`start`, given
 * the picture and the page's number for the drag), while `held()`, the button
 * is still down. Brought back over the window, it goes where a carry inside
 * could, as clips dragged out do (`dragOut`), till it's let go elsewhere
 * (`letGoElsewhere`). Refused, or its files not handed over, it says why.
 */
async function handOut(start: HandOut, image: Uint8Array | undefined, held: () => boolean): Promise<void> {
  out = true;
  outgoing = [];
  const mine = (drags = ++numbered);
  const own = back;
  let stop: (() => void) | undefined;
  let stopLetGo: (() => void) | undefined;
  let ended = false;
  const over = (end?: DragEnded) => {
    if ((end && end.drag !== mine) || ended) return;
    ended = true;
    stop?.();
    stopLetGo?.();
    if (end?.failed) toast.show(`Couldn't hand over the files: ${end.failed}`);
    noWayBack(own);
    // Events about the drag can come just after its end (`dragOut`).
    setTimeout(() => {
      if (mine === drags) out = false;
    }, 1000);
  };
  stop = await events.dragEnded(over).catch(() => undefined);
  stopLetGo = await letGoElsewhere(mine, own);
  // Let go while that was set up: a drag begun now would never end
  // (`dragOut`). None begun, so files dropped in next aren't its own.
  if (!held()) {
    over();
    if (mine === drags) out = false;
    return;
  }
  performance.mark("drag-start");
  const began = await start(image, mine).catch((e) => {
    toast.show(String(e));
    return false;
  });
  if (!began) over();
}

/** Whether the button a VOD is dragged out by (`vodOut`) is still down. */
let vodHeld = false;

/**
 * Dragging VOD `vod`'s video out of the window by a control of its own
 * (`pressToDrag`: the player's "Show in folder"), into a video editor or a
 * folder, as its row picked in the library goes. None for a null one: its
 * whole video isn't on this computer, and none is downloaded for a drag.
 */
export function vodOut(vod: Vod | null): PressToDrag {
  return {
    press: () => (vodHeld = vod !== null),
    start: () => {
      if (!vod) return;
      const rows: LibraryItem[] = [{ kind: "vod", id: vod.id }];
      void handOut(
        (image, drag) => api.dragEntries(rows, image, drag),
        undefined,
        () => vodHeld,
      );
    },
    end: () => {
      vodHeld = false;
    },
  };
}

/** How Settings › Encoding names each codec and quality (Settings.svelte shows these). */
export const CODEC_NAMES: Record<ClipEncoding["codec"], string> = {
  h264: "MP4 H.264",
  h265: "MP4 H.265",
  dnxhr: "MOV DNxHR",
  prores: "MOV ProRes",
};
export const QUALITY_NAMES: Record<ClipEncoding["quality"], string> = {
  proxy: "Proxy",
  standard: "Standard",
  high: "High",
};

/** How clips are made now (`want`, the settings), in Settings' words, for
 *  `clip`: its format alone if it's sound alone, which has no codec to choose. */
function madeAsSaid(clip: { file_path?: string | null }, want: Parameters<typeof madeAsWanted>[1]): string {
  if (/\.(m4a|wav)$/i.test(clip.file_path ?? "")) return want.clip_format.toUpperCase();
  const made = encodingBefore(want.clip_format);
  return `${CODEC_NAMES[want.clip_codec ?? made.codec]} ${QUALITY_NAMES[want.clip_quality ?? made.quality]}`;
}

/** What a file in `format` was made with before codecs were a choice (as
 *  crates/core `Settings::clip_encoding` reads settings from then). */
const encodingBefore = (format: ClipFormat): ClipEncoding =>
  format === "mov" ? { codec: "dnxhr", quality: "proxy" } : { codec: "h264", quality: "standard" };

/** Whether made clip `clip`'s file is as clips are made now (`want`, the
 *  settings): in its format and, with a picture, its codec and quality, as
 *  recorded (`encoding`), else as a file of its format was made before that
 *  was. Sound alone is the same in every codec of its format. */
export function madeAsWanted(
  clip: Pick<Clip, "file_path" | "encoding">,
  want: { clip_format: ClipFormat; clip_codec?: ClipEncoding["codec"]; clip_quality?: ClipEncoding["quality"] },
): boolean {
  if (formatOf(clip) !== want.clip_format) return false;
  if (/\.(m4a|wav)$/i.test(clip.file_path ?? "")) return true;
  const made = clip.encoding ?? encodingBefore(want.clip_format);
  const wanted = encodingBefore(want.clip_format);
  return made.codec === (want.clip_codec ?? wanted.codec) && made.quality === (want.clip_quality ?? wanted.quality);
}

/** Clip `clip` (of VOD `vodId`; with none, of the open edit's clip bar) to
 *  be as clips are made now (format, codec and quality: `madeAsWanted`): as
 *  it is, or being made again; null if it can't be, which is said. */
async function remade(clip: Clip, vodId?: number): Promise<Clip | null> {
  await settings.load();
  if (clip.status !== "ready" || madeAsWanted(clip, settings.value ?? { clip_format: "mp4" })) return clip;
  // An edit's clip can hold several pieces, as can a VOD's changed in the
  // editor, and a range is only the first one's: rendered again as it is, as
  // one opened in the editor is.
  if (vodId === undefined || clip.plain === false) {
    await edits.render(clip.id);
    return { ...clip, status: "cutting", file_path: null };
  }
  if (clips.vodId === vodId) {
    await clips.move(clip.id, clip.start, clip.end);
    return { ...clip, status: "waiting", file_path: null };
  }
  return api.setClipRange(clip.id, clip.start, clip.end).catch((e) => {
    clips.error = String(e);
    return null;
  });
}

/** The clip bar `clip` is on: VOD `vodId`'s, or an edit's, the one open or
 *  the one that was as the carry began. */
const barOf = (clip: Clip, vodId?: number): Doc | null =>
  vodId !== undefined ? { kind: "vod", id: vodId } : (clip.bar ?? null);

/** Clip `clip` (of VOD `vodId`, or the open edit's clip bar), carried in a
 *  drag, made again as clips are made now once it's made: one still being
 *  made when the drag ended (as it is now, not as it was then) is made in
 *  the format its making began in. */
async function remadeOnceMade(clip: Clip, vodId?: number): Promise<void> {
  const made = await clips.ready(clip.id, () => true, barOf(clip, vodId));
  if (made) await remade(made, vodId);
}

/** Clip `clip` (of VOD `vodId`, or the open edit's clip bar) as clips are
 *  made now, once made (again, if it was otherwise), while `still()`. */
async function inFormat(clip: Clip, vodId: number | undefined, still: () => boolean): Promise<Clip | null> {
  const want = await remade(clip, vodId);
  return want && (want === clip ? clip : clips.ready(clip.id, still, barOf(clip, vodId)));
}

/** The stretch between marks that `time` is in, of a VOD `duration` seconds long. */
export function stretchAt(time: number, duration: number): { start: number; end: number } | undefined {
  return stretchIn(
    cuts.list.map((m) => m.start),
    duration,
    time,
  );
}

/**
 * Makes the stretch `start`..`end` a clip (or gives the one made); in the
 * clip bar if `shown`, else only made to be dragged out.
 */
export function exportStretch(start: number, end: number, shown = true): Promise<Clip | null> {
  return clips.make(start, end, shown);
}

/** Makes each of `ranges` a clip in the clip bar (several stretches
 *  selected), in their order, as `exportStretch` makes one. */
export function exportStretches(ranges: { start: number; end: number }[]): Promise<boolean> {
  return clips.makeAll(ranges);
}

/** `exportStretch` of a stretch dragged from the VOD shown: its footage, so a
 *  clip listed there that was changed in the editor isn't the one given
 *  (`clips.find`'s `footage`). */
export function pullStretch(start: number, end: number, shown = true): Promise<Clip | null> {
  return clips.make(start, end, shown, true);
}

/** `exportStretches` of stretches dragged from the VOD shown, each as `pullStretch` makes one. */
export function pullStretches(ranges: { start: number; end: number }[]): Promise<boolean> {
  return clips.makeAll(ranges, true);
}

/** Where `start`..`end` is on screen: on the timeline if it's in view, else null. */
export function rectOf(start: number, end: number): DOMRect | null {
  const bar = document.querySelector<HTMLElement>(".scrubber");
  if (!bar) return null;
  const box = bar.getBoundingClientRect();
  const viewStart = Number(bar.dataset.viewStart);
  const span = Number(bar.dataset.span);
  if (!(span > 0)) return null;
  const left = box.left + ((Math.max(start, viewStart) - viewStart) / span) * box.width;
  const right = box.left + ((Math.min(end, viewStart + span) - viewStart) / span) * box.width;
  return right > left ? new DOMRect(left, box.top, right - left, box.height) : null;
}

const PICTURE_WIDTH = 160;
const WAVE_HEIGHT = 28;
/** How long the system's drag waits for a stretch's waveform (ms): one not
 *  read from its file yet can take minutes. */
const WAVE_WITHIN = 300;

/** A picture of the stretch: its first frame (or the VOD's thumbnail), as a URL; null if there's none.
 *  `own` if it's made here, to be revoked when done (a thumbnail's is shared, api.ts). */
async function pictureOf(vod: Vod, time: number, ownPlayer: boolean): Promise<{ url: string; own: boolean } | null> {
  if (ownPlayer && !vod.audio_only) {
    const jpeg = await api.frame(vod.id, time).catch(() => new Uint8Array());
    if (jpeg.length)
      return { url: URL.createObjectURL(new Blob([jpeg as BlobPart], { type: "image/jpeg" })), own: true };
  }
  const url = vod.thumb ? await thumbUrl(vod.thumb).catch(() => null) : null;
  return url ? { url, own: false } : null;
}

/** The stretch's waveform, drawn on `canvas`. */
function drawWave(canvas: HTMLCanvasElement, levels: Uint8Array, start: number, end: number) {
  const ctx = canvas.getContext("2d");
  if (!ctx) return;
  const shown = levels.subarray(Math.floor(start * PEAKS_RATE), Math.ceil(end * PEAKS_RATE) + 1);
  const bars = columns(shown, end - start, Math.floor(canvas.width / 2));
  ctx.fillStyle = getComputedStyle(document.documentElement).getPropertyValue("--accent").trim() || "#4f46e5";
  for (let i = 0; i < bars.length; i++) {
    const h = Math.max(1, bars[i] * canvas.height);
    ctx.fillRect(i * 2, (canvas.height - h) / 2, 1, h);
  }
}

/** How a stretch carried is said under its picture: "0:05  1:00–1:05". */
export const stretchSaid = (start: number, end: number) =>
  `${formatTime(end - start)}  ${formatTime(start)}–${formatTime(end)}`;

/** What a ghost's card shows: stretch `start`..`end` of `vod`. */
interface Look {
  vod: Vod;
  start: number;
  end: number;
  /** Whether the VOD plays in the app's own player (its frames can be read). */
  ownPlayer: boolean;
  /** The VOD's waveform, if it's at hand (else it's asked for). */
  levels?: Uint8Array;
}

/**
 * A carry's ghost card: `look`'s first frame over its waveform, with
 * `caption` under them if given (a card behind another has none). Its
 * picture and waveform come in as they're read; `image` resolves once both
 * have, or the waveform's late (the picture, or null if there's none), and
 * `done` lets go of what was made for it.
 */
function card(look: Promise<Look | null>, caption?: string) {
  const el = document.createElement("div");
  el.className = "carry-ghost";
  const img = document.createElement("img");
  img.alt = "";
  img.width = PICTURE_WIDTH;
  const wave = document.createElement("canvas");
  wave.width = PICTURE_WIDTH;
  wave.height = WAVE_HEIGHT;
  el.append(img, wave);
  if (caption !== undefined) {
    const span = document.createElement("span");
    span.textContent = caption;
    el.append(span);
  }
  const drawn = look.then(async (l) => {
    if (!l) return;
    const levels = l.levels ?? (await api.peaks(l.vod.id).catch(() => new Uint8Array()));
    if (levels.length) drawWave(wave, levels, l.start, l.end);
  });
  const late = look.then(() => new Promise((r) => setTimeout(r, WAVE_WITHIN)));
  let own: string | null = null;
  let gone = false;
  const picture = look
    .then((l) => (l ? pictureOf(l.vod, l.start, l.ownPlayer) : null))
    .then((p) => {
      if (p?.own) {
        // Come after the carry was over: let go of at once.
        if (gone) URL.revokeObjectURL(p.url);
        else own = p.url;
      }
      if (p) img.src = p.url;
      else img.remove();
      return p
        ? img.decode().then(
            () => img,
            () => null,
          )
        : null;
    });
  return {
    el,
    wave,
    image: Promise.all([picture, Promise.race([drawn, late])]).then(([img]) => img),
    done() {
      gone = true;
      if (own) URL.revokeObjectURL(own);
    },
  };
}

/** The ghost's picture and waveform as one PNG, for the system's drag. */
async function snapshot(
  img: HTMLImageElement | null,
  wave: HTMLCanvasElement,
  label: string,
): Promise<Uint8Array | undefined> {
  const pictureHeight = img?.naturalWidth ? Math.round((img.naturalHeight / img.naturalWidth) * PICTURE_WIDTH) : 0;
  const canvas = document.createElement("canvas");
  canvas.width = PICTURE_WIDTH;
  canvas.height = pictureHeight + WAVE_HEIGHT + 18;
  const ctx = canvas.getContext("2d");
  if (!ctx) return undefined;
  ctx.fillStyle = "#1c1c1b";
  ctx.fillRect(0, 0, canvas.width, canvas.height);
  if (img && pictureHeight) ctx.drawImage(img, 0, 0, PICTURE_WIDTH, pictureHeight);
  ctx.drawImage(wave, 0, pictureHeight);
  ctx.fillStyle = "#ecece9";
  ctx.font = "12px sans-serif";
  ctx.fillText(label, 6, pictureHeight + WAVE_HEIGHT + 13, PICTURE_WIDTH - 12);
  const blob = await new Promise<Blob | null>((r) => canvas.toBlob(r, "image/png"));
  return blob ? new Uint8Array(await blob.arrayBuffer()) : undefined;
}

/** Where a drop on the open edit's timeline goes: before its `index`th piece (of its top level), at `time` on it. */
export type Insertion = { index: number; time: number };

/** The open edit's timeline as a place to drop on (EditView.svelte): where a drop at `x` goes. */
let timeline: { el: HTMLElement; at: (x: number) => Insertion } | null = null;

/** Makes `node` (the open edit's timeline) a place to drop on: `at` says where a drop at x goes. */
export function dropsInEdit(node: HTMLElement, at: (x: number) => Insertion) {
  timeline = { el: node, at };
  return {
    update(next: (x: number) => Insertion) {
      if (timeline?.el === node) timeline.at = next;
    },
    destroy() {
      if (timeline?.el === node) timeline = null;
    },
  };
}

/** An edit opened under a carry (`opensEdits`). */
export interface Opened {
  /** Settles once it's on the page, its timeline there to drop on. */
  shown: Promise<void>;
  /** Opens what was open before it again, as it was left; settles once that's on the page. */
  back: () => Promise<void>;
}

/** Opens edit `id` for a carry resting on its row; null if it's the one shown. */
type Opener = (id: number) => Opened | null;
let opener: Opener = () => null;

/** How a carry opens an edit (App.svelte, whose view it changes). */
export function opensEdits(open: Opener) {
  opener = open;
}

/** What's under (`px`, `py`) to drop on: an edit's row, "Make new edit", the open edit's timeline, or the clip bar. */
type Target = { edit: number | "new" | null; timeline: Insertion | null; bar: boolean };

/** Nowhere to drop. */
const NOWHERE: Target = { edit: null, timeline: null, bar: false };

function targetAt(px: number, py: number): Target {
  const el = document.elementFromPoint(px, py);
  const edit = el?.closest<HTMLElement>("[data-edit-drop]");
  if (edit) return { ...NOWHERE, edit: Number(edit.dataset.editDrop) };
  if (el?.closest("[data-new-edit]")) return { ...NOWHERE, edit: "new" };
  if (el && timeline?.el.contains(el) && edits.openId !== null) return { ...NOWHERE, timeline: timeline.at(px) };
  return { ...NOWHERE, bar: !!el?.closest(".clip-bar") };
}

/** Whether the pointer is at the window's edge, where a carry goes out as the system's drag. */
const atEdge = (e: PointerEvent) =>
  e.clientX <= 0 || e.clientY <= 0 || e.clientX >= innerWidth - 1 || e.clientY >= innerHeight - 1;

/** Puts a carry's `ghost` on the page beside the pointer at (`x`, `y`),
 *  flying there from `from` (at once, with less motion asked for); returns what moves it with the pointer. */
function showGhost(ghost: HTMLElement, from: DOMRect, x: number, y: number) {
  const place = (px: number, py: number) => {
    ghost.style.left = `${px + 14}px`;
    ghost.style.top = `${py + 14}px`;
  };
  document.body.appendChild(ghost);
  place(x, y);
  if (lessMotion()) return place;
  ghost.animate(
    [
      {
        transform: `translate(${from.left + from.width / 2 - x - 14}px, ${from.top - y - 14}px) scale(0.6)`,
        opacity: 0.5,
      },
      { transform: "translate(0, 0) scale(1)", opacity: 1 },
    ],
    { duration: FLY_MS, easing: "cubic-bezier(0.2, 0.8, 0.2, 1)" },
  );
  return place;
}

/** Shows what's under the pointer, `target`, as where it would drop (EditRow, the
 *  new-edit row, the clip bar, the marker on the open edit's timeline). */
function showTarget(target: Target) {
  clips.overBar = target.bar;
  edits.dropTarget = target.edit;
  edits.inserting = target.timeline?.time ?? null;
}

/** What's being dragged out as files, while it is: brought back over the
 *  window, it can still go where a carry inside could (`over` lights up
 *  what's under the pointer, `dropped` puts it there). `kept` once it's
 *  dropped on the clip bar: whether the clips made for the drag are kept there. */
let back: {
  over: (x: number, y: number) => void;
  dropped: (x: number, y: number) => void;
  kept?: Promise<boolean> | null;
} | null = null;

/** The system's drag of a clip out came back over the window, at (`x`, `y`)
 *  in its CSS pixels: what's under it lights up. */
export function backOver(x: number, y: number) {
  back?.over(x, y);
}

/** It left the window again, or ended. */
export function backLeft() {
  clips.carrying = null;
  clips.carried = 0;
  showTarget(NOWHERE);
}

/** It was dropped on the window, at (`x`, `y`): put where it was dropped. */
export function backDropped(x: number, y: number) {
  backLeft();
  back?.dropped(x, y);
}

export interface Carry {
  vod: Vod;
  start: number;
  end: number;
  /** Whether the VOD plays in the app's own player (its frames can be read). */
  ownPlayer: boolean;
  /** The VOD's waveform (`peaks`), if it has one. */
  levels?: Uint8Array;
  /** Where on screen the stretch (or pill) is, for the ghost to fly from. */
  from: DOMRect;
  x: number;
  y: number;
  /** Its name, if it's a clip's: a copy put in an edit keeps it. */
  title?: string;
  /** The clip it is, if it's a pill of the clip bar: an edit takes the clip
   *  itself (a group, its own cuts kept), not a bare stretch. */
  clip?: number;
  /** Whether it's a highlight (a row of the annotations pane): an edit takes
   *  it as a group named for it, one band as a clip's pill is. */
  highlight?: boolean;
  /** Where it came from, if coming back there ends the carry (an edit's timeline). */
  home?: CarryHome;
}

/** Where a carry came from: back over `el`, it ends and `back` takes the press on, at its x. */
export interface CarryHome {
  el: HTMLElement;
  back: (x: number, y: number) => void;
}

/** A carry's ghost: its front card (`card`) and those behind it (`deck`), on `el`. */
interface Ghost {
  el: HTMLElement;
  front: ReturnType<typeof card>;
  behind: ReturnType<typeof card>[];
}

/** What's carried (`carry`, one thing; `carrySet`, several), as the one way of carrying them (`carryWith`) needs it. */
interface Payload {
  /** What an edit takes of it, in order. */
  items: Put[];
  /** Its stretches of the open VOD: a VOD's clip bar keeps them as clips. */
  stretches: { start: number; end: number }[];
  /** Whether those are the VOD's footage (`pullStretch`), not a clip's pill. */
  footage: boolean;
  ghost: Ghost;
  /** The ghost as one PNG, for the system's drag. */
  image: () => Promise<Uint8Array | undefined>;
  /** Says what's carried (`clips.carrying`, the stretch; `clips.carried`, how many). */
  lift: () => void;
  /** Puts it on `target`, a place that takes something of it (`takerAt`); on
   *  the clip bar of the VOD or the edit the clips `made` for a drag out are
   *  of, which is to show them, whether it does in the end (not with the disk
   *  full, say). Else, or if it doesn't, they're forgotten. `created` is told
   *  the edit made for it on "Make new edit", if one was. */
  put: (target: Target, made: Promise<Clip[]> | null, created?: (edit: Edit | null) => void) => Promise<boolean> | null;
  /** Makes the clips whose files go out past the window's edge (not in the
   *  clip bar: only for the drag); with none, and no `handOut`, the carry ends there. */
  files?: () => Promise<Clip[]>;
  /** With no clips to make: asks for the system's drag of its files past the window's edge. */
  handOut?: HandOut;
  /** Whether those are made as the carry begins (their footage is here: no download), not at the edge. */
  early?: boolean;
  /** The VOD they're clips of, if it's one; else they're the open edit's. */
  vodId?: number;
  /** Where it came from, if coming back there ends the carry. */
  home?: CarryHome;
  /** Where on screen the thing pressed is, for the ghost to fly from, and the pointer. */
  from: DOMRect;
  x: number;
  y: number;
}

/** What of `p` the place under the pointer, `target`, takes into an edit:
 *  on an edit's timeline, not that timeline's own stretches (that would copy
 *  them in place), nor an edit into itself. (A VOD's clip bar takes its stretches.) */
function takes(p: { items: Put[] }, target: Target): Put[] {
  const into = target.edit === "new" ? null : target.timeline ? edits.openId : target.edit;
  const own = (put: Put) =>
    (put.kind === "clip" && put.id === into) || (!!target.timeline && put.kind === "span" && put.clip === into);
  if (target.edit !== null || target.timeline) return p.items.filter((put) => !own(put));
  return target.bar && clips.doc?.kind === "edit" ? p.items : [];
}

/** What under (`px`, `py`) takes something of `p`; nothing, if nothing would
 *  go there: only that lights up as where it drops. */
function takerAt(p: Payload, px: number, py: number): Target {
  const target = targetAt(px, py);
  const vodBar = target.bar && clips.doc?.kind === "vod";
  return (vodBar ? p.stretches.length : takes(p, target).length) ? target : NOWHERE;
}

/** Brought back over the window, `p`'s system drag goes where a carry of it would. */
function bringsBack(p: Payload) {
  const b: NonNullable<typeof back> = {
    over(x, y) {
      p.lift();
      showTarget(takerAt(p, x, y));
    },
    dropped(x, y) {
      b.kept = p.put(takerAt(p, x, y), null);
    },
  };
  return b;
}

/**
 * Carries `p` from (`x`, `y`) while the button is down: see the top of this
 * file. Resolves once it's dropped, taken out of the window, or let go.
 */
function carryWith(p: Payload): Promise<void> {
  const ghost = p.ghost.el;
  const place = showGhost(ghost, p.from, p.x, p.y);
  p.lift();
  document.body.classList.add("carrying");
  // Text the press began selecting (a pill's name) isn't carried along.
  window.getSelection()?.removeAllRanges();

  return new Promise((resolve) => {
    let down = true;
    let leaving = false;
    let over = false;
    /** Where the pointer last was. */
    let pointer = { x: p.x, y: p.y };
    /** Where it came from, till another edit is opened: that timeline is gone then. */
    let home = p.home;
    // Resting on an edit's row opens the edit: how to go back from the first
    // opened to what was open before; the last one opened; its coming onto the
    // page, till it's there; and whether the note on permission was still to
    // be asked of the VOD left (`takeOut`).
    let goBack: (() => Promise<void>) | null = null;
    let opened: number | null = null;
    let opening: Promise<void> | null = null;
    let noteLeft = false;
    // Let go while an edit was still opening: dropped once it's there.
    let landing = false;
    /** What's under the pointer that takes something of `p`. An edit still
     *  opening has no place in it to drop yet: what's there moves as it comes in. */
    const under = () => {
      const target = takerAt(p, pointer.x, pointer.y);
      return opening && (target.timeline || target.bar) ? NOWHERE : target;
    };
    /** Whether making its files asks the note on permission first: its VOD is shown, and from a site. */
    const asksNote = () =>
      !!p.files && p.vodId !== undefined && p.vodId === clips.vodId && clips.asksFor(p.stretches, p.footage);
    // Rows of the library picked aren't clips: opening one would let go of the pick, moving the rows.
    const rest = resting(() => {
      const { edit } = under();
      if (!p.files) return;
      // (No row there any more, the list having moved: the next rest on one counts.)
      if (typeof edit !== "number") return rest.leave();
      const note = asksNote();
      const opens = opener(edit);
      if (!opens) return;
      opened = edit;
      home = undefined;
      if (!goBack) {
        goBack = opens.back;
        noteLeft = note;
      }
      const shown = opens.shown.then(() => {
        // (Another opened since is the one waited for.)
        if (opening !== shown) return;
        opening = null;
        if (!over && !leaving) showTarget(under());
      });
      opening = shown;
    });
    /** The row of an edit the pointer's on. */
    let row: number | null = null;
    /** Lights up what's under the pointer at time `t` (ms, as an event's
     *  `timeStamp`), and sees whether it rests on an edit's row. */
    const look = (t: number) => {
      const target = under();
      showTarget(target);
      const on = typeof target.edit === "number" ? target.edit : null;
      if (on !== row) rest.leave();
      row = on;
      if (row !== null) rest.move(pointer.x, pointer.y, t);
    };
    /** Puts it on `target` (`Payload.put`). With an edit opened under the
     *  carry, one it goes in instead is opened too (a new one, once it's made). */
    const put = (target: Target, made: Promise<Clip[]> | null) => {
      if (!goBack) return p.put(target, made);
      // (Before it goes in, so what the edit then holds is what's shown last.)
      if (typeof target.edit === "number") opener(target.edit);
      return p.put(target, made, (edit) => {
        // (Another opened by hand since stays.)
        if (edits.openId !== opened) return;
        if (edit) opener(edit.id);
        else void goBack?.();
      });
    };
    // The library's list scrolls while the pointer's held near its top or
    // bottom, so any edit in it can be dropped on. What's under the pointer
    // then changes with no move of it: a move as well, so a row passing by
    // opens nothing, only the one it stops on.
    const stopScrolling = scrollAtEdges(
      () => document.querySelector<HTMLElement>(".library-list"),
      () => pointer,
      () => {
        rest.leave();
        look(performance.now());
      },
    );
    // Made ahead for the system's drag, where its footage is here, rather
    // than once it's out of the window.
    const { files } = p;
    let early = p.early && files ? heldOnceIn(files) : null;
    const forgetAll = (list: Clip[]) => {
      release(list);
      list.forEach(forgetHidden);
    };
    const finish = () => {
      over = true;
      rest.leave();
      stopScrolling();
      // Made ahead for a drag out that didn't come: they go.
      void early?.then(forgetAll);
      early = null;
      window.removeEventListener("pointermove", onMove, true);
      window.removeEventListener("pointerup", onUp, true);
      window.removeEventListener("pointercancel", onCancel, true);
      window.removeEventListener("keydown", onKey, true);
      clips.carrying = null;
      clips.carried = 0;
      showTarget(NOWHERE);
      document.body.classList.remove("carrying");
      ghost.remove();
      for (const c of [p.ghost.front, ...p.ghost.behind]) c.done();
      resolve();
    };
    // Let go where the page didn't see it (outside the window, or on a
    // question the system asked at the edge): the carry is over, dropped
    // nowhere, and no drag out begins.
    const letGo = () => {
      down = false;
      if (!leaving) dropNowhere();
    };
    /** The carry is over, dropped on nothing: what was open before it is open again. */
    const dropNowhere = () => {
      finish();
      // (Something else opened by hand since, as it was still opening: that stays.)
      if (edits.openId === opened) void goBack?.();
    };
    const onMove = (e: PointerEvent) => {
      if (landing) return;
      if (!holds(e)) return letGo();
      if (leaving) return;
      const box = home?.el.getBoundingClientRect();
      if (
        home &&
        box &&
        e.clientX >= box.left &&
        e.clientX <= box.right &&
        e.clientY >= box.top &&
        e.clientY <= box.bottom
      ) {
        finish();
        home.back(e.clientX, e.clientY);
        return;
      }
      pointer = { x: e.clientX, y: e.clientY };
      place(pointer.x, pointer.y);
      look(e.timeStamp);
      if (atEdge(e)) takeOut();
    };
    const onUp = (e: PointerEvent) => {
      if (landing) return;
      down = false;
      if (leaving) return;
      pointer = { x: e.clientX, y: e.clientY };
      if (opening && under() === NOWHERE) {
        landing = true;
        rest.leave();
        stopScrolling();
        void opening.then(() => {
          // Called off (Escape) meanwhile, or another edit or a VOD opened by hand: it isn't dropped there.
          if (over) return;
          if (edits.openId === opened) land();
          else finish();
        });
      } else land();
    };
    /** Drops it where the pointer was let go. */
    const land = () => {
      const target = under();
      if (target === NOWHERE) return dropNowhere();
      // A drop on their clip bar keeps the clips made ahead (the same
      // stretches): waited for, then shown. Anywhere else, or if it can't, they go, as in finish.
      const ahead = early;
      early = null;
      finish();
      const kept = put(target, ahead);
      void ahead?.then(async (list) => ((await kept) ? release(list) : forgetAll(list)));
    };
    const onCancel = () => {
      if (!landing) letGo();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !leaving) {
        e.preventDefault();
        dropNowhere();
      }
    };
    // Past the window's edge: the system's drag of the files (in the format
    // clips are made in), if the button's still down: at once, or once each
    // is made where the system can't wait for them (`beforeMade`).
    const takeOut = async () => {
      // Its files to download from a site, before the note on permission was
      // ever answered: a question can't be answered in the middle of the
      // system's drag (its release lands on the page, and the note goes with
      // it), so none begins. The carry ends here and the note asks now; said
      // yes to, the clips are made in the clip bar, as a drop there makes
      // them, to drag out once they're made. (With an edit opened meanwhile,
      // the VOD is opened again first: the note and the clip bar are its.)
      if (goBack ? noteLeft : asksNote()) {
        finish();
        if (goBack) {
          await goBack();
          if (!asksNote()) return;
        }
        // Said yes to: where the clips are to be dragged from, once.
        const count = p.stretches.length;
        void clips.nextAnswer().then((yes) => yes && toast.showUnlessUp(downloading(count)));
        p.put({ ...NOWHERE, bar: true }, null);
        return;
      }
      leaving = true;
      rest.leave();
      stopScrolling();
      const ahead = early;
      early = null;
      if (!files) {
        try {
          const png = p.handOut && (await p.image());
          if (p.handOut && down) {
            back = bringsBack(p);
            await handOut(p.handOut, png, () => down);
          }
        } finally {
          finish();
        }
        return;
      }
      // From here to "drag-start" is what's waited at the edge (tests time it).
      performance.mark("carry-out");
      clips.overBar = false;
      p.ghost.front.el.classList.add("making");
      let made: Clip[] = [];
      let dragged = false;
      const promised = beforeMade();
      try {
        made = await (ahead ?? heldOnceIn(files));
        // One picked with others may have failed before (ClipStrip.svelte `canDrag`): none go, and that's said.
        if (clips.failed(made)) return;
        const waits = !(await promised);
        const ready: Clip[] = [];
        for (const clip of made) {
          if (!down) break;
          const cut = waits ? await clips.ready(clip.id, () => down, barOf(clip, p.vodId)) : clip;
          const want = (c: Clip) => (waits ? inFormat(c, p.vodId, () => down) : remade(c, p.vodId));
          const done = cut && (await want(cut));
          if (!done) break;
          ready.push(done);
        }
        // The files can be ready as the edge is crossed (a short clip from a
        // file here, on a slow machine); the release then arrives during the
        // waits below, so the button is checked again before the drag is
        // asked for (dragOut), not only here.
        if (made.length && ready.length === made.length && down) {
          const png = await p.image();
          back = bringsBack({ ...p, put });
          dragged = await dragOut(ready, png, () => down, p.vodId);
          if (!dragged) back = null;
        }
      } finally {
        finish();
        // Let go before their files were ready, or before the drag began:
        // the clips made only for the drag go (dragOut forgets them, after one).
        if (!dragged) forgetAll(made);
      }
    };
    window.addEventListener("pointermove", onMove, true);
    window.addEventListener("pointerup", onUp, true);
    window.addEventListener("pointercancel", onCancel, true);
    window.addEventListener("keydown", onKey, true);
  });
}

/**
 * Carries a stretch from (`x`, `y`) while the button is down: see the top of
 * this file. Resolves once it's dropped, taken out of the window, or let go.
 */
export function carry({
  vod,
  start,
  end,
  ownPlayer,
  levels,
  from,
  x,
  y,
  title,
  clip,
  highlight,
  home,
}: Carry): Promise<void> {
  // A clip's pill is that clip, by its id: another can be of the same
  // stretch. A stretch of the VOD shown is made a clip through its clip bar,
  // as its footage; another's (an edit's piece) directly, as a clip that
  // plays just the piece.
  const make = async (shown: boolean): Promise<Clip | null> => {
    // (Its clip bar can be gone from the page, an edit opened under the carry: that clip still.)
    if (clip !== undefined) return clips.of({ kind: "vod", id: vod.id }, clip);
    if (vod.id === clips.vodId) return pullStretch(start, end, shown);
    return api.addPieceClip(vod.id, start, end, shown).catch((e) => {
      clips.error = String(e);
      return null;
    });
  };
  const label = stretchSaid(start, end);
  const stretch: Stretch = { vodId: vod.id, start, end, title, clip, highlight };
  const front = card(Promise.resolve({ vod, start, end, ownPlayer, levels }), label);
  // The picture for the system's drag, made as soon as its parts are drawn.
  const image = front.image.then((img) => snapshot(img, front.wave, label));
  // A clip's pill goes in as the clip (`edits.add`) and a highlight as a
  // group named for it, both one band; a stretch as a range.
  const into = (editId: number, index?: number) =>
    clip !== undefined
      ? edits.add(editId, clip, index)
      : highlight
        ? edits.put(editId, [putOf(stretch)], false, index)
        : edits.addRange(editId, stretch, index);
  const items: Put[] = [clip !== undefined ? { kind: "clip", id: clip } : putOf(stretch)];
  return carryWith({
    items,
    stretches: [{ start, end }],
    footage: clip === undefined,
    ghost: { el: front.el, front, behind: [] },
    image: () => image,
    lift: () => (clips.carrying = { start, end }),
    put({ edit, timeline, bar }, made, created) {
      if (edit === "new") void edits.createWith(stretch).then(created);
      else if (edit !== null) into(edit);
      else if (timeline && edits.openId !== null) into(edits.openId, timeline.index);
      else if (bar && clips.doc?.kind === "edit") edits.put(clips.doc.id, items, true);
      else if (bar) return (made ?? Promise.resolve([])).then(() => make(true)).then((kept) => !!kept);
      return null;
    },
    // Its file is cut as the carry begins where its footage is here (no download).
    files: () => make(false).then((c) => (c ? [c] : [])),
    early: ownPlayer,
    vodId: vod.id,
    home,
    from,
    x,
    y,
  });
}

/** Several things picked (selection.svelte.ts), carried together (`carrySet`). */
export interface CarrySet {
  /** What they are, as an edit takes them, in the order picked. */
  items: Put[];
  /** What the ghost says under its picture: "3 clips" (one alone: as `carry` says it). */
  label: string;
  /** How the first few look (`Face`), in the order picked: the ghost shows
   *  the first's picture, with up to two more behind it. */
  faces?: Face[] | Promise<Face[]>;
  /** The open VOD's stretches among them: its clip bar keeps them as clips. */
  stretches: { start: number; end: number }[];
  /** Makes the clips whose files go out past the window's edge (one only for
   *  the drag isn't in the clip bar); none for rows of the library, whose
   *  files are there already (`handOut`). */
  files?: () => Promise<Clip[]>;
  /** For those rows: asks for the system's drag of their files. */
  handOut?: HandOut;
  /** Whether those are made as the carry begins (their footage is here: no download), not at the edge. */
  early?: boolean;
  /** The open VOD, if the files are its clips; else they're the open edit's. Either way made as clips are made now. */
  vodId?: number;
  /** Where it came from, if coming back there ends the carry (an edit's timeline). */
  home?: CarryHome;
  /** Where on screen the item pressed is, for the ghost to fly from. */
  from: DOMRect;
  x: number;
  y: number;
}

/** How a thing carried looks in the ghost: stretch `start`..`end` of VOD
 *  `vodId` (to the VOD's end, if no `end`). */
export interface Face {
  vodId: number;
  start: number;
  end?: number;
}

/** How many cards show behind the first in a ghost of several. */
const BEHIND = 2;
/** How many blank cards show behind those, past three things: the pile's thickness, capped where
 *  the cards' edges, SPREAD shared among them, would be under 2 px apart and merge. */
const BLANK = 7;
/** How far, in pixels right and down, the pile's last card sits from the front: the same for any pile. */
const SPREAD = 18;

/** `faces`, the first few, as ghost cards show them; one whose VOD is gone, as none. */
async function looksOf(faces: Face[] | Promise<Face[]>): Promise<(Look | null)[]> {
  const list = (await faces).slice(0, 1 + BEHIND);
  if (!list.length) return [];
  const vods = await api.listVods().catch(() => [] as Vod[]);
  return list.map((f) => {
    const vod = vods.find((v) => v.id === f.vodId);
    return vod ? { vod, start: f.start, end: f.end ?? vod.duration ?? f.start, ownPlayer: playsFromFile(vod) } : null;
  });
}

/**
 * The ghost of `count` things carried together, which look as `faces` says:
 * one alone, as `carry`'s, its card captioned `label`; several, the first's
 * card, captioned `label` ("3 clips"), on top of up to BEHIND more and,
 * past those, up to BLANK blank cards, offset as a deck is.
 */
function deck(faces: Face[] | Promise<Face[]>, count: number, label: string) {
  const looks = looksOf(faces);
  const front = card(
    looks.then((l) => l[0] ?? null),
    label,
  );
  const behind = Array.from({ length: Math.min(BEHIND, count - 1) }, (_, i) =>
    card(looks.then((l) => l[i + 1] ?? null)),
  );
  if (!behind.length) return { el: front.el, front, behind };
  const el = document.createElement("div");
  el.className = "carry-stack";
  // The pile's depth stays the same, SPREAD px right and down, however many
  // cards are in it: the more there are, the closer they stack.
  const stacked = Math.min(BEHIND, count - 1) + Math.max(0, Math.min(BLANK, count - 1 - BEHIND));
  const step = SPREAD / stacked;
  const shift = (el: HTMLElement, i: number) => {
    el.style.transform = `translate(${(i * step).toFixed(1)}px, ${(i * step).toFixed(1)}px)`;
  };
  behind.forEach((c, i) => {
    c.el.classList.add("behind");
    shift(c.el, i + 1);
  });
  // The cards tell one, two and three apart; past three, blank cards behind
  // them (up to BLANK more) make the pile visibly thicker the more there
  // are, the caption under the front card giving the count.
  const blanks = Array.from({ length: Math.min(BLANK, count - 1 - BEHIND) }, (_, j) => {
    const b = document.createElement("div");
    b.className = "carry-ghost behind blank";
    shift(b, BEHIND + 1 + j);
    return b;
  });
  el.append(...blanks.reverse(), ...behind.map((c) => c.el).reverse(), front.el);
  return { el, front, behind };
}

/**
 * Carries several things picked from (`x`, `y`) while the button is down, as
 * `carry` carries one: onto an edit's row (at the end of its timeline), "Make
 * new edit", the open edit's timeline (where the marker shows) or the clip
 * bar (clips there), all in the order picked, as one change. Past the
 * window's edge, the system's drag of all their files, once they're made
 * (rows of the library: of their own files, `handOut`). Its ghost is
 * `carry`'s for the first, with the next stacked behind it (`deck`), so one
 * looks as it would carried alone. Resolves once it's dropped, taken out of
 * the window, or let go.
 */
export function carrySet(set: CarrySet): Promise<void> {
  const ghost = deck(set.faces ?? [], set.items.length, set.label);
  return carryWith({
    items: set.items,
    stretches: set.stretches,
    footage: true,
    ghost,
    image: () => ghost.front.image.then((img) => snapshot(img, ghost.front.wave, set.label)),
    lift: () => (clips.carried = set.items.length),
    put(target, made, created) {
      const items = takes(set, target);
      if (target.edit === "new") void edits.createWith(items).then(created);
      else if (target.edit !== null) edits.put(target.edit, items, false);
      else if (target.timeline && edits.openId !== null) edits.put(edits.openId, items, false, target.timeline.index);
      else if (target.bar && clips.doc?.kind === "edit") {
        // The clips made for a drag out are of the same stretches of this
        // edit, so they're the ones put on its clip bar (core edits.rs
        // `Db::put`): those made ahead waited for first, so they're not made twice.
        // (Of another edit or a VOD, this one opened under the carry, they aren't.)
        const id = clips.doc.id;
        if (!items.some((i) => i.kind === "span" && i.clip === id)) {
          edits.put(id, items, true);
          return null;
        }
        return (made ?? Promise.resolve([])).then(() => edits.put(id, items, true));
      } else if (target.bar) {
        // On a VOD's clip bar, the clips made for a drag out are the ones
        // kept: those made ahead waited for first, so they're not made twice.
        // Another VOD can be open by then: they're still this one's.
        const vodId = set.vodId ?? clips.vodId;
        return (made ?? Promise.resolve([])).then(() => {
          if (vodId === null || clips.vodId === vodId) return pullStretches(set.stretches);
          const ranges = set.stretches.map((s): [number, number] => [s.start, s.end]);
          return api.addPieceClips(vodId, ranges).then(
            () => true,
            (e) => {
              clips.error = String(e);
              return false;
            },
          );
        });
      }
      return null;
    },
    files: set.files,
    handOut: set.handOut,
    early: set.early,
    vodId: set.vodId,
    home: set.home,
    from: set.from,
    x: set.x,
    y: set.y,
  });
}

/**
 * What a press held on a VOD's picture carries: the stretch between cuts
 * that the playhead (`time`, in a VOD `length` long) is in, flying from the
 * timeline (or the picture, `box`); none with no cuts.
 */
export function stretchCarry(vod: Vod, time: number, length: number, box: HTMLElement | undefined) {
  const range = stretchAt(time, length);
  if (!range || !cuts.list.length) return null;
  return (x: number, y: number) => {
    const from = rectOf(range.start, range.end) ?? box?.getBoundingClientRect();
    if (from) carry({ vod, start: range.start, end: range.end, ownPlayer: true, from, x, y });
  };
}

/**
 * A press held still on a player's picture carries what `carryAt()` says
 * (`stretchCarry` on a VOD's; on an edit's, the stretch or piece at the
 * playhead), started at the pointer; a press let go first is a click,
 * which plays or pauses (`toggle`). One that moves from where it began, or is
 * let go, off the picture too, carries nothing. The picture's pointer
 * handlers; `stop()` when the player goes.
 */
export function holdToCarry(carryAt: () => ((x: number, y: number) => void) | null | undefined, toggle: () => void) {
  let hold: ReturnType<typeof setTimeout> | undefined;
  let held = false;
  let pressed = { x: 0, y: 0 };
  let pointer = pressed;
  const move = (e: PointerEvent) => {
    if (!holds(e) || Math.hypot(e.clientX - pressed.x, e.clientY - pressed.y) >= DRAG_SLOP) return stop();
    pointer = { x: e.clientX, y: e.clientY };
  };
  const stop = () => {
    clearTimeout(hold);
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", stop);
    window.removeEventListener("pointercancel", stop);
  };
  return {
    down(e: PointerEvent) {
      if (e.button !== 0) return;
      held = false;
      stop();
      pressed = pointer = { x: e.clientX, y: e.clientY };
      const start = carryAt();
      if (!start) return;
      hold = setTimeout(() => {
        stop();
        held = true;
        start(pointer.x, pointer.y);
      }, HOLD_MS);
      window.addEventListener("pointermove", move);
      window.addEventListener("pointerup", stop);
      window.addEventListener("pointercancel", stop);
    },
    click() {
      // A press that picked a clip up isn't a click.
      if (held) held = false;
      else toggle();
    },
    stop,
  };
}
