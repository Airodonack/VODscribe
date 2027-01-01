// What's asked before VODs are removed and edits deleted (actions.ts
// `confirmRemove`): a line of what stays and one of what goes, of each, as
// the app's `removal` says it is, in the system's message box, which shows
// plain text. What one VOD's Remove does, several do each: one that
// something staying uses can keep its video and transcript for it, and one
// nothing uses is erased, whichever way the others go.

import type { Edit, Removal, Vod } from "./api";
import { listed } from "./platform";
import { DELETE, DELETE_TRANSCRIPT, REMOVE } from "./removal.svelte";
import { count } from "./selection.svelte";

const quoted = (title: string) => `“${title}”`;

/** The titles, all of them up to three, else two and how many more. */
const named = (titles: string[]) =>
  listed(titles.length > 3 ? [...titles.slice(0, 2).map(quoted), `${titles.length - 2} more`] : titles.map(quoted));

/** Files that stay whatever goes: another app may have them (clips.rs `let_go_files`). */
const GIVEN = "you dragged into other apps or showed in their folder";

/** The question, a line of what stays and one of what goes, if anything, then what each way `keeps`. */
function laidOut(question: string, stays: string[], goes: string[], keeps: string[] = []): string {
  // A comma before the last too: some have an "and" or an "or" of their own.
  const all = (parts: string[]) =>
    parts.length > 1 ? `${parts.slice(0, -1).join(", ")}, and ${parts.at(-1)}` : parts[0];
  const lines = [
    ...(stays.length ? [`✓ Stays: ${all(stays)}.`] : []),
    ...(goes.length ? [`✕ Goes: ${all(goes)}.`] : []),
  ];
  return [[question], lines, keeps]
    .filter((part) => part.length)
    .map((part) => part.join("\n"))
    .join("\n\n");
}

/** What `users` (what stays that uses a VOD) are called: edits by their
 *  names, a VOD's clips by the VOD's; and what they're said to do, by those
 *  names if edits are `going` too, which "the edit" could be. */
function using(users: { title: string; edit: boolean }[], going: boolean): { names: string; use: string } {
  const all = [...new Map(users.map((u) => [`${u.edit} ${u.title}`, u])).values()];
  const [edits, clips] = [all.filter((u) => u.edit), all.filter((u) => !u.edit)];
  const names = listed([
    ...(edits.length ? [named(edits.map((u) => u.title))] : []),
    ...(clips.length ? [`the clips of ${named(clips.map((u) => u.title))}`] : []),
  ]);
  const kinds = [
    ...(edits.length ? [edits.length === 1 ? "the edit" : "the edits"] : []),
    ...(clips.length ? ["the clips"] : []),
  ];
  return {
    names,
    use: `${going ? names : listed(kinds)} ${kinds.length === 1 && edits.length === 1 ? "uses" : "use"}`,
  };
}

/**
 * The question before `vods` are removed and `gone` (edits) deleted, one
 * named by its title and several by how many. `deletes`: with something
 * staying that uses one of the VODs, the second way to remove it, beside
 * `REMOVE`, by what it deletes (`DELETE` or `DELETE_TRANSCRIPT`); else null,
 * there being one way.
 */
export function removeQuestion(vods: Vod[], gone: Edit[], removal: Removal): { text: string; deletes: string | null } {
  const oneEdit = gone.length === 1;
  // What goes with the edits: their videos, and their clip bars' clips.
  const withEdits = [
    ...(gone.some((e) => e.file_path) ? [oneEdit ? "its video" : "their videos"] : []),
    ...(removal.clips
      ? [
          `${removal.clips === 1 ? "the clip" : `the ${removal.clips} clips`} in ${oneEdit ? "its clip bar" : "their clip bars"}`,
        ]
      : []),
  ];
  // Another app may have been given those, which then stay.
  if (removal.handed_out && withEdits.length) withEdits.push(`${withEdits.pop()}, except those files`);
  // A VOD removed before was kept for what uses it, edits or clips.
  const kept = removal.kept.length ? [`what was kept of ${named(removal.kept)}`] : [];
  const files = removal.handed_out ? [`files ${GIVEN}`] : [];
  if (!vods.length) {
    const what = oneEdit ? `the edit ${quoted(gone[0].title)}` : count([[gone.length, "edit", "edits"]]);
    return { text: laidOut(`Delete ${what}?`, files, [...kept, ...withEdits]), deletes: null };
  }

  const single = vods.length === 1;
  const its = single ? "its" : "their";
  // The first time they're spoken of: beside edits, "its" could be either's.
  const whose = !gone.length ? its : single ? "the VOD's" : "the VODs'";
  const what =
    single && !gone.length
      ? quoted(vods[0].title)
      : count([
          [vods.length, "VOD", "VODs"],
          [gone.length, "edit", "edits"],
        ]);
  const received = new Set(removal.vods.flatMap((v) => (v.received ? [v.id] : [])));
  // A file the user added is never deleted (vods.rs `erase_source`); a site's video and a received one are the app's.
  const added = (v: Vod) => v.source_path !== null && !received.has(v.id);
  const filesAdded = vods.filter(added).length;
  const stays = [
    ...(filesAdded ? [filesAdded === 1 ? "the file you added" : "the files you added"] : []),
    // (A VOD's video goes out as a file too, and stays if it's the app's.)
    `${files.length || !vods.every(added) ? "files" : "clips"} ${GIVEN}`,
  ];
  const fromSite = (of: Vod[]) => of.some((v) => v.source_path === null);
  const edits = gone.length ? [oneEdit ? "the edit" : "the edits", ...withEdits] : [];
  const users = new Map(removal.vods.map((v) => [v.id, v.users]));
  const used = vods.filter((v) => users.get(v.id)?.length);
  if (!used.length) {
    const goes = [
      `${whose} ${single ? "transcript" : "transcripts"}`,
      `${its} other clips`,
      ...(fromSite(vods) ? ["any downloaded audio or video"] : []),
      ...(received.size
        ? [received.size === 1 ? "the video received from another app" : "the videos received from other apps"]
        : []),
      ...kept,
      ...edits,
    ];
    return { text: laidOut(`Remove ${what}?`, stays, goes), deletes: null };
  }

  const { names, use } = using(
    used.flatMap((v) => users.get(v.id) ?? []),
    gone.length > 0,
  );
  const rest = vods.filter((v) => !used.includes(v));
  const goes = [
    `${whose} other clips`,
    `any ${fromSite(vods) ? "downloading or transcribing" : "transcribing"} under way`,
  ];
  // Some used and some not: which are which, as only the used are kept.
  const usedNames = named(used.map((v) => v.title));
  if (rest.length) {
    const got = rest.filter((v) => received.has(v.id)).length;
    const erased = [
      rest.length === 1 ? "the transcript" : "the transcripts",
      ...(fromSite(rest) ? ["any downloaded audio or video"] : []),
      ...(got ? [got === 1 ? "the received video" : "the received videos"] : []),
    ];
    const unused = `which nothing ${gone.length ? "else " : ""}uses`;
    goes.push(`${listed(erased)} of ${named(rest.map((v) => v.title))}, ${unused}`);
  }
  const deletes = used.every(added) ? DELETE_TRANSCRIPT : DELETE;
  const both = used.length === 1 ? "video and transcript" : "videos and transcripts";
  const theirs = rest.length ? (used.length === 1 ? "its" : "their") : whose;
  return {
    text: laidOut(
      `Remove ${what}?`,
      [rest.length ? `the pieces of ${usedNames} in ${names}` : `${whose} pieces in ${names}`, ...stays],
      [...goes, ...kept, ...edits],
      [
        `${rest.length ? `For ${usedNames}, ` : ""}${REMOVE} keeps ${theirs} ${both}.`,
        `${deletes} keeps only what ${use}${deletes === DELETE ? " and what you dragged into other apps" : ""}.`,
      ],
    ),
    deletes,
  };
}
