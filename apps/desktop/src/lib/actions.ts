// What can be done with a VOD or an edit, wherever it shows: the library's
// rows and their right-click menus (Library.svelte, VodRow.svelte,
// EditRow.svelte), the player's header (Player.svelte, EditView.svelte).
// Each surface shows those it has room for, from this one list, so one
// doesn't have an action its sibling lacks. And removing, from a row, a
// header or several picked (bulk.ts), asks one way (`confirmRemove`) and
// goes one way (`removeEntries`).

import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { untrack } from "svelte";
import { api, type Edit, type Stretch, type Vod } from "./api";
import { ask, choose } from "./ask";
import { cuts } from "./cuts.svelte";
import { edits } from "./edits.svelte";
import type { MenuItem } from "./Menu.svelte";
import { openLink } from "./openLink";
import { chaptersSaid, chaptersText, hasSitePlayer, siteName, watchUrl } from "./platform";
import { REMOVE, removeVod } from "./removal.svelte";
import { removeQuestion } from "./removeWords";
import { copying, showing } from "./showing";
import { onDisk } from "./stretches";
import { toast } from "./toasts.svelte";

/** What the actions are of. A VOD's link is to `at` seconds in: if not given,
 *  the playhead of the one open, any other's start. */
export type Target = { kind: "vod"; vod: Vod; at?: number } | { kind: "edit"; edit: Edit };

/** One action: a menu's item, with the name a surface finds it by. */
export type Action = MenuItem & {
  id: "folder" | "open" | "copy" | "add" | "remove";
  /** The address it opens, for a surface that shows it as a link (one that drags). */
  href?: string;
};

/** What a surface lends the actions it can't do on its own. */
export type Hooks = {
  /** Asks which edit to put it in (AddToEdit.svelte, anchored where the surface is). */
  addToEdit?: () => void;
  /** Told before a VOD goes: it may be the one open (`removeEntries`). */
  onremove?: (vodId: number) => void;
  /** Picked in the library with others (bulk.ts `removeAllSaid`): Remove says how many it takes, and takes them all. */
  removeAll?: RemoveAll;
};
/** Remove on one of several rows picked: what it says, and removing them all, once asked. */
export type RemoveAll = { label: string; run: () => void };

/** Where VOD `vod` is played to, if it's the one open. As it is now: a menu
 *  that's open doesn't change as the VOD plays on. */
const playedTo = (vod: Vod) => untrack(() => (cuts.vodId === vod.id ? cuts.now : 0));

/** Whether `vod` has a file here, so its folder can be shown: a file's
 *  own, the video downloaded for a site's VOD (`media`), or its download
 *  so far (`partial`). */
export const hasFile = (vod: Vod) => vod.source_path !== null || vod.media || vod.partial;

/** Shows VOD `vod`'s file in its folder; what goes wrong, as a toast. */
export const showVodFile = (vod: Vod) => api.showFile(vod.id).catch((e) => toast.error(String(e)));

/** Whether `edit` has a rendered video to show or drag out: one that couldn't
 *  be rendered again still has the one from before. */
export const hasVideo = (edit: Edit) => !!edit.file_path && (edit.status === "ready" || edit.status === "error");

/** Shows edit `edit`'s rendered video in its folder. */
export const showEditFile = (edit: Edit) =>
  showing(edit.id, () => api.showEdit(edit.id)).catch((e) => (edits.error = String(e)));

/** Copies a link to VOD `vod` on its site, at `at` seconds where its links can say one. */
export async function copyVodLink(vod: Vod, at = 0): Promise<boolean> {
  return writeText(watchUrl(vod, at)).then(
    () => true,
    (e) => (console.error("copy failed", e), false),
  );
}

/** Copies `chapters`, of the open timeline, as a YouTube video's description lists them
 *  (platform.ts `chaptersText`): from a chapter's title box (MarkEditor.svelte)
 *  or the chapters pane's header (AnnotationsPane.svelte). What to say of it. */
export async function copyChapters(chapters: { start: number; text: string | null }[]): Promise<string> {
  try {
    await writeText(chaptersText(chapters));
    return chaptersSaid(chapters, cuts.length);
  } catch (e) {
    return `Couldn't copy them: ${e}`;
  }
}

/** What Cancel asks of `vod`'s transcription: the question, the button that cancels it and the one that
 *  doesn't. A paused one isn't going, so it's neither stopped nor kept going. It ends all that's asked of
 *  the VOD (`stretches`), an edit's too. */
export function cancelAsks(vod: Vod, stretches: Pick<Stretch, "status" | "asked_by">[] = []): [string, string, string] {
  const edits = stretches.some((s) => s.status !== "done" && s.asked_by != null)
    ? " Your edits' transcription of it stops too."
    : "";
  const rest = `What's transcribed so far is kept${onDisk(vod) ? "" : "; what's downloaded for the rest is deleted"}.${edits}`;
  return vod.status === "paused"
    ? [`Cancel transcribing “${vod.title}”? ${rest}`, "Cancel it", "Keep it paused"]
    : [`Stop transcribing “${vod.title}”? ${rest}`, "Stop", "Keep going"];
}

/** What deleting `vod`'s kept video asks, `clips` being what it says of the edits with its clips. Its
 *  transcript is spoken of only if it has one. One `given` to another app once says so, in a paragraph of its
 *  own: VODscribe can't know whether that app uses it still, and the file goes too. */
export function deleteVideoAsks(vod: Vod, clips: string, given: boolean): string {
  const site = siteName(vod);
  // Being transcribed, or waiting to be.
  const transcribing = ["queued", "downloading", "ready", "transcribing"].includes(vod.status);
  const video = transcribing
    ? "Transcribing it stops, what's transcribed so far stays, and the video"
    : vod.transcribed === "none"
      ? "The video"
      : "The transcript stays, and the video";
  const plays = hasSitePlayer(vod)
    ? `plays on ${site} instead`
    : `plays here again once it's downloaded again (${site} has no player VODscribe can show)`;
  const used = given ? "\n\nIt was once dragged into another app, which may still be using the file." : "";
  return `Delete the video of “${vod.title}” to free up space? ${video} ${plays}.${clips}${used}`;
}

/** The actions of `target`, in the order a menu lists them. */
export function actionsFor(target: Target, hooks: Hooks = {}): Action[] {
  const out: Action[] = [];
  const all = hooks.removeAll;
  if (target.kind === "vod") {
    const { vod, at = playedTo(vod) } = target;
    if (hasFile(vod)) out.push({ id: "folder", label: "Show in folder", icon: "folder", run: () => showVodFile(vod) });
    // A site's VOD, its video downloaded or not, links to its site.
    if (vod.source_path === null) {
      const site = siteName(vod);
      const href = watchUrl(vod, at);
      out.push({ id: "open", label: `Open on ${site}`, icon: "external", href, run: () => openLink(href) });
      out.push({
        id: "copy",
        // Some links can't say a time (Kick's, a Twitch clip's).
        label: href !== watchUrl(vod, 0) ? "Copy link to this moment" : "Copy link",
        icon: "copy",
        run: () => copyVodLink(vod, at).then((done) => toast.show(done ? "Link copied" : "Couldn't copy the link")),
      });
    }
    if (hooks.addToEdit) out.push({ id: "add", label: "Add to edit…", icon: "plus", run: hooks.addToEdit });
    out.push({
      id: "remove",
      label: `${all?.label ?? "Remove"}…`,
      icon: "trash",
      danger: true,
      run: all?.run ?? (() => void removeEntries([vod], [], { onremove: hooks.onremove })),
    });
  } else {
    const { edit } = target;
    if (hasVideo(edit))
      out.push({
        id: "folder",
        label: copying(edit.id) ? "Copying…" : "Show in folder",
        icon: "folder",
        run: () => showEditFile(edit),
      });
    if (hooks.addToEdit) out.push({ id: "add", label: "Add to edit…", icon: "plus", run: hooks.addToEdit });
    out.push({
      id: "remove",
      label: `${all?.label ?? "Delete edit"}…`,
      icon: "trash",
      danger: true,
      run: all?.run ?? (() => void removeEntries([], [edit])),
    });
  }
  return out;
}

/**
 * Asks whether to remove `vods` and delete `gone` (edits), saying what goes
 * and what stays (removeWords.ts). VODs that something staying uses can
 * keep their videos for it or have them deleted, all but the stretches it
 * uses. What was answered, or null if nothing's to go.
 */
export async function confirmRemove(vods: Vod[], gone: Edit[]): Promise<{ deleteVideo: boolean } | null> {
  if (!vods.length && !gone.length) return null;
  const removal = await api
    .removal(
      vods.map((v) => v.id),
      gone.map((e) => e.id),
    )
    .catch((e) => (toast.error(`Couldn't tell what removing would take: ${e}`), null));
  if (!removal) return null;
  const { text, deletes } = removeQuestion(vods, gone, removal);
  if (deletes === null)
    return (await ask(text, vods.length ? "Remove" : "Delete", "Keep")) ? { deleteVideo: false } : null;
  const answer = await choose(text, REMOVE, deletes, "Keep");
  return answer ? { deleteVideo: answer === deletes } : null;
}

/**
 * Removes `vods` and deletes `gone` (edits) once `confirmRemove` says so:
 * one row's Remove, or several picked (bulk.ts). `onremove` is told of each
 * VOD before it goes (it may be the one open), `confirmed` once it's
 * answered. With their videos deleted, a VOD may yet stay (`removeVod`):
 * `onremove` isn't told, and one that's open closes with the news that it's
 * gone (App.svelte). True if it was answered to remove them.
 */
export async function removeEntries(
  vods: Vod[],
  gone: Edit[],
  { onremove, confirmed }: { onremove?: (vodId: number) => void; confirmed?: () => void } = {},
): Promise<boolean> {
  const answer = await confirmRemove(vods, gone);
  if (!answer) return false;
  confirmed?.();
  // All that couldn't go so far, a line each: a toast takes the place of the one before.
  const failed: string[] = [];
  const say = (message: string) => toast.error((failed.push(message), failed.join("\n")));
  for (const edit of gone) await edits.remove(edit.id, (why) => say(`Couldn't delete “${edit.title}”: ${why}`));
  for (const vod of vods) {
    if (!answer.deleteVideo) onremove?.(vod.id);
    await removeVod(vod, answer.deleteVideo, (why) => say(`Couldn't remove “${vod.title}”: ${why}`));
  }
  return true;
}
