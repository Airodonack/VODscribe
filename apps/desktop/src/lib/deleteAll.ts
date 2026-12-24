// What "Delete all VODscribe data" says before it's confirmed
// (DeleteAll.svelte): what goes, each with its size, and what stays, in the
// app's own words; and what's said of it after (DeleteOutcome.svelte). Which
// files those are is crates/core erase.rs's.

import type { EraseListing, EraseOutcome, EraseStaying } from "./api";
import { formatBytes } from "./platform.ts";

/** What's typed to confirm (erase.rs `WORD`): a click or a key too many can't. */
export const WORD = "delete";

/** Whether `typed` is the word, whatever its case and the spaces around it. */
export const confirms = (typed: string): boolean => typed.trim().toLowerCase() === WORD;

/** A line of the list, and its size if it has one. */
export interface Line {
  text: string;
  /** Why, where the text doesn't say. */
  note?: string;
  size?: string;
}

const count = (n: number, one: string, many = `${one}s`) => `${n.toLocaleString("en-US")} ${n === 1 ? one : many}`;

/** What goes: a line for each kind there is. The library's and the settings' always. */
export function goes(l: EraseListing): Line[] {
  const size = (bytes: number) => (bytes ? formatBytes(bytes) : undefined);
  const lines: Line[] = [
    {
      text: `Your library: ${count(l.vods, "VOD")}, ${count(l.clips, "clip")} and ${count(l.edits, "edit")}, with their transcripts, chats, chapters and highlights`,
      size: size(l.library),
    },
  ];
  if (l.videos) lines.push({ text: "Videos VODscribe downloaded or received from other apps", size: size(l.videos) });
  if (l.made) lines.push({ text: "The video files of your clips and edits", size: size(l.made) });
  if (l.aside)
    lines.push({
      text: `${count(l.aside, "old library", "old libraries")} kept because ${l.aside === 1 ? "it" : "they"} couldn't be opened, but not ${l.aside === 1 ? "its" : "their"} videos and clips`,
      size: size(l.aside_bytes),
    });
  if (l.tools) lines.push({ text: "The speech model, tools and GPU add-on", size: size(l.tools) });
  lines.push({ text: "Your settings, and the cookies of the sites' players" });
  return lines;
}

/** What stays. */
export function stays(l: EraseListing): Line[] {
  const lines: Line[] = [];
  if (l.added) lines.push({ text: `${count(l.added, "video file")} you added from your computer` });
  if (l.given)
    lines.push({
      text: `${count(l.given, "clip or edit file")} that other apps may be using, in VODscribe's clips folder`,
      size: formatBytes(l.given_bytes),
    });
  if (l.old_clips) lines.push({ text: "Clips older versions put in your Videos folder" });
  for (const one of l.others)
    lines.push({
      text: one.files === 1 ? one.path : `${count(one.files, "file")} in ${one.path}`,
      note: whyStays(one),
      size: one.bytes ? formatBytes(one.bytes) : undefined,
    });
  lines.push(
    {
      text: "Anything the video downloader (yt-dlp) kept in your own cache folder before 0.7.4, as other programs may use it",
    },
    { text: "VODscribe itself, until you uninstall it" },
  );
  return lines;
}

/** Why something stays, and what to do about it. */
export function whyStays({ why, files }: EraseStaying): string {
  const them = files === 1 ? "it" : "them";
  switch (why) {
    case "given":
      return `Other apps may be using ${them}. Delete ${them} once no project needs ${them}.`;
    case "old":
      return "Clips older versions made in your Videos folder.";
    case "aside":
      return "From a library that couldn't be opened, so some may be videos you added. Delete what you don't need.";
    case "copy":
      return "This looks like a copy of your library that VODscribe may not have made. Delete it if you don't need it.";
    case "link":
      return "A link to somewhere else. VODscribe doesn't follow or delete links.";
    case "added":
      return "A video you added from your computer.";
    case "unreadable":
      return "VODscribe can't open this folder, so what's in it stays.";
    case "other":
      return `VODscribe doesn't know ${them} as its own. Delete what you don't need.`;
  }
}

/** Whether all of it is gone, and there's nothing else to say (crates/core erase.rs `Outcome::is_all`). */
export const isAll = (o: EraseOutcome): boolean => o.deleted && !o.note && !o.left.length && !o.stays.length && !o.web;

/** The rows the message after shows of `all`, which may be thousands, and how many more there are. */
export const some = <T>(all: T[]): { rows: T[]; more: number } => ({
  rows: all.slice(0, ROWS),
  more: Math.max(0, all.length - ROWS),
});
const ROWS = 20;

/** What the message after is headed. */
export function titleOf(o: EraseOutcome): string {
  if (isAll(o)) return "All VODscribe data was deleted";
  if (!o.begun) return "Your data wasn't deleted";
  if (!o.deleted || o.left.length || o.web) return "VODscribe couldn't delete everything";
  return "VODscribe's data was deleted, but some files stayed";
}
