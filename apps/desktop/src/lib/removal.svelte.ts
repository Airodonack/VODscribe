// Removing a VOD from the library: its row's Remove (VodRow.svelte), or
// several selected at once (bulk.ts), the same way; and deleting its
// downloaded video. What's asked first is the caller's; this is what happens after.

import { SvelteSet } from "svelte/reactivity";
import { api, type Vod } from "./api";
import { choose } from "./ask";
import { edits } from "./edits.svelte";
import { listed } from "./platform";
import { toast } from "./toasts.svelte";

/** The VODs being removed: their rows say so meanwhile (a long transcript
 *  takes a few seconds to erase), until the news that each is gone
 *  (App.svelte), or its Remove answers or fails: one added back meanwhile
 *  isn't gone, and the news is its row as it is now. */
export const removing = new SvelteSet<number>();

/** The VODs whose downloaded video is being deleted: their rows say so
 *  meanwhile, as what edits use of it is copied out first, which can take
 *  minutes. */
export const deletingVideo = new SvelteSet<number>();

/** The two ways to remove a VOD that edits use: the second by what it deletes, as a file the user added never is. */
export const REMOVE = "Remove from the library";
export const DELETE = "Remove and delete the video";
export const DELETE_TRANSCRIPT = "Remove and delete the transcript";

/** A sentence about the edits with VOD `vodId`'s clips, between `before` and `after`; empty if none. */
export function inEdits(vodId: number, before: string, after: string): string {
  const names = edits.forVod(vodId).map((e) => `“${e.title}”`);
  if (!names.length) return "";
  return `${before}${names.length === 1 ? "the edit" : "the edits"} ${listed(names)}${after}`;
}

/**
 * Removes `vod` (asked already), its video too if `deleteVideo`: then the
 * stretches edits use are kept as videos of their own first ("realized"),
 * and if that fails (offline, a full disk) nothing is removed yet and it
 * asks again what to do: called off there, the VOD stays. An error is given
 * to `onerror`.
 */
export async function removeVod(vod: Vod, deleteVideo: boolean, onerror: (message: string) => void): Promise<void> {
  removing.add(vod.id);
  let anyway = false;
  for (;;) {
    let unkept: string | null;
    try {
      unkept = await api.deleteVod(vod.id, deleteVideo, anyway);
    } catch (e) {
      removing.delete(vod.id);
      onerror(String(e));
      return;
    }
    if (unkept === null) {
      removing.delete(vod.id);
      return;
    }
    const answer = await choose(
      `The stretches of “${vod.title}”${inEdits(vod.id, " in ", "")} couldn't be kept: ${unkept.replace(/[^.!?]$/, "$&.")} Removing the VOD anyway leaves gaps in them.`,
      "Try again",
      "Remove anyway",
      "Keep the VOD",
    );
    if (answer === "Remove anyway") anyway = true;
    else if (answer !== "Try again") {
      removing.delete(vod.id);
      return;
    }
  }
}

/**
 * Deletes `vod`'s downloaded video (asked already). What edits use of it is
 * kept first, as fetched video; if it can't be (a full disk), it asks what to
 * do. One another app was given in a drag stays for it,
 * which is said: the space isn't freed. Fails as the app does. Under way
 * already, it does nothing.
 */
export async function deleteKeptVideo(vod: Vod): Promise<void> {
  if (deletingVideo.has(vod.id)) return;
  deletingVideo.add(vod.id);
  try {
    await keepThenDelete(vod);
  } finally {
    deletingVideo.delete(vod.id);
  }
}

async function keepThenDelete(vod: Vod): Promise<void> {
  let anyway = false;
  for (;;) {
    const { unkept, stays } = await api.deleteVideo(vod.id, anyway);
    if (unkept === null) {
      if (stays) sayItStays(vod);
      return;
    }
    const answer = await choose(
      `The stretches of “${vod.title}”${inEdits(vod.id, " in ", "")} couldn't be kept: ${unkept.replace(/[^.!?]$/, "$&.")} ` +
        "Deleted anyway, they need downloading again, if the site still has the VOD.",
      "Try again",
      "Delete anyway",
      "Keep the video",
    );
    if (answer === "Delete anyway") anyway = true;
    else if (answer !== "Try again") return;
  }
}

/** `vod`'s video was deleted, but its file stays for the app it was dragged into. */
function sayItStays(vod: Vod) {
  toast.show(
    `“${vod.title}” was dragged into another app, so its video file stays. Delete it once that app is done with it.`,
    { label: "Show in folder", run: () => void api.showGivenVideo(vod.id).catch((e) => toast.error(String(e))) },
  );
}
