// What can be done with a VOD or an edit, wherever it shows: the library's
// rows and their right-click menus (Library.svelte, VodRow.svelte,
// EditRow.svelte), the player's header (Player.svelte, EditView.svelte).
// Each surface shows those it has room for, from this one list, so one
// doesn't have an action its sibling lacks. And removing, from a row, a
// header or several picked (bulk.ts), asks one way (`confirmRemove`) and
// goes one way (`removeEntries`).

import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { openUrl } from "@tauri-apps/plugin-opener";
import { untrack } from "svelte";
import { api, type Edit, type Vod } from "./api";
import { ask, choose } from "./ask";
import { cuts } from "./cuts.svelte";
import { edits } from "./edits.svelte";
import type { MenuItem } from "./Menu.svelte";
import { chaptersText, siteName, watchUrl } from "./platform";
import { DELETE, REMOVE, removeVod } from "./removal.svelte";
import { removeQuestion } from "./removeWords";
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
  /** Told before a VOD goes: it may be the one open. */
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
export const showEditFile = (edit: Edit) => api.showEdit(edit.id).catch((e) => (edits.error = String(e)));

/** Copies a link to VOD `vod` on its site, at `at` seconds where its links can say one. */
export async function copyVodLink(vod: Vod, at = 0): Promise<boolean> {
  return writeText(watchUrl(vod, at)).then(
    () => true,
    (e) => (console.error("copy failed", e), false),
  );
}

/** Copies `chapters` as a YouTube video's description lists them
 *  (platform.ts `chaptersText`): from a chapter's title box (MarkEditor.svelte)
 *  or the chapters pane's header (AnnotationsPane.svelte). What to say of it. */
export async function copyChapters(chapters: { start: number; text: string | null }[]): Promise<string> {
  try {
    await writeText(chaptersText(chapters));
    return chapters[0].start >= 1
      ? "Copied. YouTube shows chapters only when the first is at 0:00."
      : chapters.length < 3
        ? "Copied. YouTube shows chapters only when there are three or more."
        : "Copied, for the video's description on YouTube.";
  } catch (e) {
    return `Couldn't copy them: ${e}`;
  }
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
      const open = () => openUrl(href).catch((e) => toast.error(`Couldn't open the link: ${e}`));
      out.push({ id: "open", label: `Open on ${site}`, icon: "external", href, run: open });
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
      out.push({ id: "folder", label: "Show in folder", icon: "folder", run: () => showEditFile(edit) });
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
  const { text, keeps } = removeQuestion(vods, gone, removal);
  if (!keeps) return (await ask(text, vods.length ? "Remove" : "Delete", "Keep")) ? { deleteVideo: false } : null;
  const answer = await choose(text, REMOVE, DELETE, "Keep");
  return answer ? { deleteVideo: answer === DELETE } : null;
}

/**
 * Removes `vods` and deletes `gone` (edits) once `confirmRemove` says so:
 * one row's Remove, or several picked (bulk.ts). `onremove` is told of each
 * VOD before it goes (it may be the one open), `confirmed` once it's
 * answered. True if they went.
 */
export async function removeEntries(
  vods: Vod[],
  gone: Edit[],
  { onremove, confirmed }: { onremove?: (vodId: number) => void; confirmed?: () => void } = {},
): Promise<boolean> {
  const answer = await confirmRemove(vods, gone);
  if (!answer) return false;
  confirmed?.();
  for (const edit of gone) await edits.remove(edit.id);
  for (const vod of vods) {
    onremove?.(vod.id);
    await removeVod(vod, answer.deleteVideo, (message) => toast.error(`Couldn't remove “${vod.title}”: ${message}`));
  }
  return true;
}
