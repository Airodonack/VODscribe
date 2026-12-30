// What's asked before VODs are removed and edits deleted (actions.ts
// `confirmRemove`): what goes and what stays, of each, as the app's
// `removal` says it is. What one VOD's Remove does, several do each: one
// that something staying uses can keep its video and transcript for it, and
// one nothing uses is erased, whichever way the others go.

import type { Edit, Removal, Vod } from "./api";
import { listed } from "./platform";
import { DELETE, REMOVE } from "./removal.svelte";
import { count } from "./selection.svelte";

const quoted = (title: string) => `“${title}”`;

/** The titles, all of them up to three, else two and how many more. */
const named = (titles: string[]) =>
  listed(titles.length > 3 ? [...titles.slice(0, 2).map(quoted), `${titles.length - 2} more`] : titles.map(quoted));

/** The files that stay whatever goes: another app may have them (clips.rs `let_go_files`). */
const GIVEN = "files you dragged into other apps or showed in their folder";
const GIVEN_STAY = " Files you dragged into other apps or showed in their folder stay.";

/** What's erased of `vods` besides their clips, by where their videos come
 *  from: a file the user added is never deleted (`addedStay`). */
function erased(vods: Vod[], received: Set<number>): string[] {
  const got = vods.filter((v) => received.has(v.id)).length;
  return [
    ...(vods.some((v) => v.source_path === null) ? ["any downloaded audio or video"] : []),
    ...(got ? [got === 1 ? "the video received from another app" : "the videos received from other apps"] : []),
  ];
}

/** What's said of the files among `vods` that were added from this computer. */
function addedStay(vods: Vod[], received: Set<number>): string {
  const added = vods.filter((v) => v.source_path !== null && !received.has(v.id)).length;
  return added
    ? ` The ${added === 1 ? "file you added stays where it is" : "files you added stay where they are"}.`
    : "";
}

/** What `users` (what stays that uses a VOD) are called: edits by their
 *  names, a VOD's clips by the VOD's; and what they're said to do. */
function using(users: { title: string; edit: boolean }[]): { names: string; use: string } {
  const all = [...new Map(users.map((u) => [`${u.edit} ${u.title}`, u])).values()];
  const [edits, clips] = [all.filter((u) => u.edit), all.filter((u) => !u.edit)];
  const names = listed([
    ...(edits.length ? [named(edits.map((u) => u.title))] : []),
    ...(clips.length ? [`the clips of ${named(clips.map((u) => u.title))}`] : []),
  ]);
  const use = clips.length ? "they use" : edits.length === 1 ? "the edit uses" : "the edits use";
  return { names, use };
}

/**
 * The question before `vods` are removed and `gone` (edits) deleted, one
 * named by its title and several by how many. `keeps`: whether something
 * staying uses one of the VODs, and so whether to ask which way it's to go
 * (`REMOVE` or `DELETE`).
 */
export function removeQuestion(vods: Vod[], gone: Edit[], removal: Removal): { text: string; keeps: boolean } {
  const oneEdit = gone.length === 1;
  // What goes with the edits: their videos, and their clip bars' clips.
  const clips = removal.clips === 1 ? "the clip" : `the ${removal.clips} clips`;
  const withEdits = [
    ...(gone.some((e) => e.file_path) ? [oneEdit ? "its video" : "their videos"] : []),
    ...(removal.clips ? [`${clips} in ${oneEdit ? "its clip bar" : "their clip bars"}`] : []),
  ];
  // A VOD removed before was kept for what uses it, edits or clips.
  const kept = removal.kept.length ? ` What was kept of ${named(removal.kept)} is erased too.` : "";
  const given = removal.handed_out ? GIVEN_STAY : "";
  if (!vods.length) {
    const what = oneEdit ? `the edit ${quoted(gone[0].title)}` : count([[gone.length, "edit", "edits"]]);
    return { text: `Delete ${listed([what, ...withEdits])}?${kept}${given}`, keeps: false };
  }

  const single = vods.length === 1;
  const [its, whose, it] = single ? ["its", "Its", "it"] : ["their", "Their", "them"];
  const what =
    single && !gone.length
      ? quoted(vods[0].title)
      : count([
          [vods.length, "VOD", "VODs"],
          [gone.length, "edit", "edits"],
        ]);
  const editText = gone.length
    ? ` ${oneEdit ? "The edit is" : "The edits are"} deleted${withEdits.length ? `, with ${listed(withEdits)}` : ""}.${kept}${given}`
    : kept;
  const received = new Set(removal.vods.flatMap((v) => (v.received ? [v.id] : [])));
  const users = new Map(removal.vods.map((v) => [v.id, v.users]));
  const used = vods.filter((v) => users.get(v.id)?.length);
  if (!used.length) {
    const transcript =
      !gone.length && single ? "Its transcript" : single ? "The VOD's transcript" : "The VODs' transcripts";
    return {
      text:
        `Remove ${what}? ${listed([transcript, `${its} clips`, ...erased(vods, received)])} are erased from this ` +
        `computer, except clip ${GIVEN}.${addedStay(vods, received)}${editText}`,
      keeps: false,
    };
  }

  const { names, use } = using(used.flatMap((v) => users.get(v.id) ?? []));
  const ways = (one: boolean) =>
    `${REMOVE} keeps ${one ? "its video and transcript" : "their videos and transcripts"}. ` +
    `${DELETE} keeps only what ${use}.`;
  const rest = vods.filter((v) => !used.includes(v));
  // (A file the user added, or one received, is here already.)
  const work = vods.some((v) => v.source_path === null) ? "downloading or transcribing" : "transcribing";
  const start = `Remove ${what}? ${whose} clips are deleted, except ${GIVEN}, and ${work} ${it} stops.${editText} `;
  if (!rest.length)
    return {
      text: `${start}${whose} pieces in ${names} stay. ${ways(single)}${addedStay(vods, received)}`,
      keeps: true,
    };
  // Some used and some not: which are which, as only the used are kept.
  const lone = rest.length === 1;
  const media = [lone ? "its transcript" : "their transcripts", ...erased(rest, received)];
  return {
    text:
      `${start}${named(used.map((v) => v.title))} ${used.length === 1 ? "has" : "have"} pieces in ${names}, which stay. ` +
      `${ways(used.length === 1)} Nothing ${gone.length ? "else " : ""}uses ${named(rest.map((v) => v.title))}: ` +
      `${listed(media)} ${lone && media.length === 1 ? "is" : "are"} erased either way.${addedStay(vods, received)}`,
    keeps: true,
  };
}
