import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { fanned } from "./fanout";
import { forget, kept, keptEach } from "./kept";
import type { CopiedSaid } from "./clipboardText";
import { inOrder } from "./writes";

/** A request's status, or a VOD's (the request its row shows; with none,
 *  "done" if all of it is transcribed, else "none"). */
export type Status = "queued" | "downloading" | "ready" | "transcribing" | "paused" | "done" | "error" | "none";

/** A stretch of a VOD (crates/core `stretches::Stretch`): transcribed if
 *  "done", otherwise a request for it, `reached` how far it has written lines. */
export interface Stretch {
  id: number;
  vod_id: number;
  start: number;
  /** null: to the VOD's end. */
  end: number | null;
  status: Exclude<Status, "none">;
  progress: number;
  reached: number | null;
  error: string | null;
  model: string | null;
  /** Its audio is here (its own section or the VOD's whole audio), and so its waveform. */
  audio: boolean;
  /** A request's: the edit (a clip of the library's list) it was asked from; none for its VOD. */
  asked_by?: number | null;
}

/** What of one of an edit's VODs is transcribed and asked for (vods.rs `edit_stretches`). */
export interface EditStretches {
  vod_id: number;
  stretches: Stretch[];
  /** The ids of the requests among them asked from this edit. */
  mine: number[];
}

export interface Vod {
  id: number;
  platform: string;
  platform_id: string;
  url: string;
  title: string;
  channel: string | null;
  /** The channel's login (Twitch's) or handle, as its site gave it, where it can differ from `channel`; null for a VOD added before it was kept. */
  channel_login?: string | null;
  /** The channel's page as its site gave it (https on the VOD's site), for a site whose channels' addresses can't be built from a login; null when it gave none. */
  channel_url?: string | null;
  duration: number | null;
  thumbnail: string | null;
  /** File name of the local thumbnail copy ("" if there's none); see `thumbUrl`. */
  thumb: string | null;
  /** For a file on this computer, its path; such VODs have platform "local". */
  source_path: string | null;
  /** A video kept to play here, from a site without an embed (crates/core `Vod::media`). */
  media: boolean;
  /** What plays here is audio alone (by its file type, or with no picture in it): none to show. */
  audio_only: boolean;
  /** The stretches its site has muted (from, to, in seconds), silent in what's downloaded since (crates/core `Vod::muted`; missing in the demo). */
  muted?: [number, number][];
  /** Its download, begun and not finished, has a part file here, which Show in folder shows as it is (crates/core `Vod::partial`). */
  partial: boolean;
  published: string | null;
  /** When it started, RFC 3339 in UTC to the second: by its chat, else the site, else an annotations file (crates/core `db::MIGRATE_V33`). */
  started_at: string | null;
  status: Status;
  /** 0..1 within the status, within the stretch the row shows. */
  progress: number;
  /** Why the request shown failed; for one waiting to download, that its site couldn't be reached; for one
   *  paused or ready, that the graphics card didn't take it (crates/core `Stretch::error`). */
  error: string | null;
  /** The stretch the row shows (a request); null when there's none. */
  stretch: number | null;
  /** How much of it is transcribed. */
  transcribed: "none" | "some" | "all";
  /** How many requests there are besides the one shown. */
  waiting: number;
  added_at: number;
  /** Not an error: e.g. which device transcribed it, or why the GPU wasn't used. */
  note: string | null;
  /** Has transcript from a model this version no longer uses; unfinished ones start over on resume. */
  outdated: boolean;
  /** Where its chat replay is: not fetched yet (or fetching), fetched, none on the site, or failed. */
  chat: "pending" | "done" | "none" | "failed";
  /** Why fetching the chat failed, when it did; what it fetched before is kept. */
  chat_error: string | null;
  /** In the library's list; one taken out stays, unlisted, while edits use it. */
  listed: boolean;
  /** Whether its annotations are published, as last asked (crates/core `db::Availability`; missing in the demo). */
  annotations?: Availability;
  /** It brought in published annotations, and a newer version of them is published (missing in the demo). */
  annotations_newer?: boolean;
}

export type Availability = "unknown" | "none" | "available";

/** What's known of a VOD's published annotations, to offer them (crates/core `annotations::Offer`). */
export interface AnnotationsOffer {
  available: Availability;
  /** The version published is the one it last brought in. */
  up_to_date: boolean;
  /** It has a transcript made on this computer, which bringing them in replaces. */
  local_transcript: boolean;
  /** A newer version than the one it brought in is published. */
  newer: boolean;
}

/** What a check of the whole library for published annotations found (crates/core `annotations_filter::Checked`). */
export interface LibraryChecked {
  /** False when nothing was asked: Settings turned asking off. */
  asked: boolean;
  /** VODs whose annotations were found published, never brought in. */
  found: number[];
  /** VODs whose annotations have a newer version published. */
  newer: number[];
}

export type Device = "cpu" | "gpu";

/** The app's own player's time, whether it's playing, whether the time
 *  moves yet (playing, it stands until the picture and sound start), how
 *  fast it plays, and where the frame on screen is (null: none shows),
 *  which the playhead follows (player.rs). */
export interface PlayerStatus {
  /** Counts up with each status the app makes (none on the page's own guesses): older ones are stale. */
  seq?: number;
  time: number;
  playing: boolean;
  running: boolean;
  speed: number;
  shown: number | null;
  /** The time stands for footage still to come (a VOD from a site, fetched as it plays). */
  waiting?: boolean;
  /** The last seek's picture is still to come: `shown` is from before it. */
  settling?: boolean;
  /** The frame rate at the frame shown, if known: frames are counted by it. */
  fps?: number | null;
  /** What plays there is sound alone: no frame is coming. */
  sound_only?: boolean;
}

/** A stretch of an edit as the app's own player plays it (player.rs `player_plan`). */
export interface PlayerStretch {
  at: number;
  length: number;
  piece_id: number | null;
  /** Its footage is here; else it plays nothing until it is. */
  footage: boolean;
}

/** What the app's own player says of what it opened: the frame rate at the start, if known, and the length. */
export interface PlayerOpened {
  fps: number | null;
  duration: number;
  /** Where it is, once opened and moved where it was asked (none from a page's stand-in). */
  status?: PlayerStatus;
}

export type ThemeChoice = "system" | "light" | "dark";

export interface Settings {
  device: Device;
  theme: ThemeChoice;
  /** Where chat's word emotes come from, in priority order (crates/core `settings::EmoteProviders`). */
  emote_providers: EmoteProvider[];
  /** The tallest video kept from sites without embeds; unset means DEFAULT_HEIGHT (platform.ts). */
  video_height: number | null;
  /** The file clips and rendered edits are made as (crates/core `settings::ClipFormat`): always the one
   *  `clip_codec` goes in, sent with it. */
  clip_format: ClipFormat;
  /** The codec clips and rendered edits are encoded with (crates/core `settings::ClipCodec`). */
  clip_codec: ClipCodec;
  /** How much picture they keep (crates/core `settings::ClipQuality`). */
  clip_quality: ClipQuality;
  /** The keyboard controls changed in Settings, by action id (keymap.ts): each
   *  action's whole list of bindings, an empty one for no key. */
  key_bindings: Record<string, string[]>;
  /** Whether the players' keyboard legend is open (PlayerPanel.svelte). */
  show_keys: boolean;
  /** Whether a VOD added from a site is looked up on the file host, for its published annotations. */
  ask_for_annotations: boolean;
  /** Whether the cast's pictures are asked of the image server (accounts.ts `AVATAR_BASE`); off, their initials show. */
  load_cast_pictures: boolean;
  /** Whether the note on permission shows before downloading from a site (permission.ts). */
  ask_before_downloading: boolean;
  /** Whether an MP4 clip dropped on DaVinci Resolve on Linux asks to switch to MOV (resolveDrop.svelte.ts). */
  suggest_mov_for_resolve: boolean;
  /** What's done with a VODscription found for a VOD just added or refreshed (offers.svelte.ts);
   *  the app writes `ask_to_use_vodscription` to match. */
  use_vodscription: UseVodscription;
  /** The switch before `use_vodscription`, on only while that's "ask": for older versions, which read only this. */
  ask_to_use_vodscription: boolean;
}

/** Offered, used with no offer, or not offered (crates/core `settings::UseVodscription`). */
export type UseVodscription = "ask" | "always" | "never";

/** MP4 (H.264 or H.265, AAC), or MOV (DNxHR or ProRes, PCM) for editors. */
export type ClipFormat = "mp4" | "mov";

export type ClipCodec = "h264" | "h265" | "dnxhr" | "prores";
/** The codecs the ffmpeg in use can't make, and whether it's VODscribe's own (`own`) or the system's (setup.rs `FfmpegCodecs`). */
export type FfmpegCodecs = { missing: ClipCodec[]; own: boolean };

export type ClipQuality = "proxy" | "standard" | "high";

/** A codec and quality together (crates/core `settings::ClipEncoding`). */
export interface ClipEncoding {
  codec: ClipCodec;
  quality: ClipQuality;
}

/** What this computer's webview plays, best first (crates/core `playable::Playable`). */
export interface Playable {
  video: ["av1" | "vp9" | "hevc" | "h264", "opus" | "aac" | "mp3" | "vorbis" | "flac"][];
  audio: ("opus" | "aac" | "mp3" | "vorbis" | "flac")[];
}

/** A word emote provider (crates/core `word_emotes`): "7tv", "bttv" or "ffz". */
export interface EmoteProvider {
  id: string;
  on: boolean;
}

export interface GpuStatus {
  supported: boolean;
  installed: boolean;
  installing: boolean;
  /** While installing, the latest progress (as the last `gpuProgress` event had it). */
  progress: DownloadProgress | null;
  worker: boolean;
  gpu: { name: string; total_mb: number; free_mb: number } | null;
  /** What the smallest job needs free on the card: one with less in all never takes any. */
  min_free_mb: number;
  /** A VOD is being transcribed with the card now, which takes most of what it had free. */
  transcribing: boolean;
  /** Bytes the add-on still downloads. */
  download_bytes: number;
  /** Bytes of it already here, which an install doesn't download again: all of it once installed. */
  downloaded_bytes: number;
}

/** How a match has the words searched for (crates/core db.rs `Fit`), the best first:
 *  as typed, every phrase whole; unquoted words apart, in the order typed; in any order; or further apart than usual,
 *  within the wider window asked for. What's quoted is whole in all of them. */
export type Fit = "exact" | "in_order" | "any_order" | "far";

export interface SearchHit {
  vod_id: number;
  /** What was said, or what chat wrote. */
  source: "speech" | "chat";
  /** The chat message's id, or the match's first line's: two matches can begin in one line (results.ts). */
  id: number;
  /** Where the match starts: its first matched word (chat: when it was sent). */
  time: number;
  /** Where it ends: its last matched word's end (chat: `time`). */
  end: number;
  /** How many lines the match runs over; `parts` is their words, one after another, a long stretch between two
   *  matched ones cut short with a "…". */
  lines: number;
  parts: { text: string; hit: boolean }[];
  fit: Fit;
  /** For chat, who wrote it, and their name color. */
  author: string | null;
  color: string | null;
}

/** A search query as parsed (crates/core query.rs `Node`): its grouping, to show. */
export type QueryNode =
  | { kind: "or"; items: QueryNode[] }
  | { kind: "and"; items: QueryNode[] }
  /** `text` as typed; strict: quoted, whole words; prefix: its last word is being typed. */
  | { kind: "phrase"; text: string; strict: boolean; prefix: boolean }
  | { kind: "not"; item: QueryNode }
  /** `value` as typed; empty while it's being typed. */
  | { kind: "filter"; key: "from" | "in" | "within" | "after" | "before"; value: string };

/** What the typed text set (crates/core `QueryInfo`): the filters that apply
 *  to the whole query, which the filter's controls show as set by the text. */
export interface SearchQuery {
  /** Null for an empty query, or one with an error. */
  tree: QueryNode | null;
  /** Seconds: the window the pieces must fit in, if typed (else 20). */
  within: number | null;
  /** Every name `from:` gives (`from:a,b`, or `from:a from:b`), separated by ", ". */
  from: string | null;
  /** If `in:` was typed: the sources it asked for, in place of the filter's. */
  sources: { audio: boolean; chat: boolean } | null;
  /** Seconds into the VOD. */
  after: number | null;
  before: number | null;
  /** An unbalanced quote or bracket, a value that isn't one: what to fix. No hits come with it. */
  error: string | null;
}

export interface SearchResponse {
  hits: SearchHit[];
  truncated: boolean;
  /** Only the matches as typed (`exact`): unquoted words are still to be looked for apart. */
  more: boolean;
  /** Words apart were looked for until there were enough, not everywhere. */
  stopped: boolean;
  query: SearchQuery;
}

/** A name `from:` can take (crates/core search.rs). */
export interface AuthorSuggestion {
  name: string;
  /** A VOD's channel: their speech and their own chat. */
  streamer: boolean;
  /** Chat messages under the name. */
  messages: number;
}

/** What a search looks through (crates/core `SearchFilter`). Fields left out don't filter. */
export interface SearchFilter {
  /** Only this VOD. */
  vodId?: number | null;
  speech?: boolean;
  chat?: boolean;
  /** Seconds a match's pieces must fit in, unless `within:` is typed (else 20). */
  within?: number | null;
  /** Who, as `from:` does, unless it is typed. */
  from?: string | null;
}

export interface SetupStatus {
  yt_dlp: boolean;
  /** yt-dlp is the app's own copy, verified when downloaded (not one found on PATH). */
  yt_dlp_managed: boolean;
  ffmpeg: boolean;
  ffmpeg_managed: boolean;
  js_runtime_managed: boolean;
  /** Setup can download ffmpeg and Deno on this platform. */
  can_install_tools: boolean;
  js_runtime: boolean;
  running: boolean;
}

/** What there is to download before a transcription can be asked for (desktop speech_model.rs `Needs`). */
export interface TranscriptionNeeds {
  /** Bytes the processor needs. */
  processor_bytes: number;
  /** The graphics card, if it can be used instead, and the bytes it needs. */
  card: { name: string; bytes: number } | null;
}

/** Where a download is (crates/core `Progress`). Sizes are null while unknown. */
export interface DownloadProgress {
  /** "Downloading <exact name>", then "<name> matches its SHA-256". */
  step: string;
  /** Bytes so far across the whole install, and its size. */
  done: number;
  total: number | null;
  /** Bytes of the file under way, and its size. */
  file_done: number;
  file_size: number | null;
  /** Which of the install's files this is, from 1, out of how many. */
  part: number;
  parts: number;
}

export interface Line {
  start: number;
  /** Missing in the website's demo, whose lines end where the next begins. */
  end?: number;
  text: string;
  /** Who says it, when an annotations import named them (a cast member's name). */
  speaker?: string;
}

export type ClipStatus = "waiting" | "cutting" | "ready" | "error";

/** A job in the library's list (desktop job_list.rs): a clip or an edit
 *  being made, one at a time, or a removed VOD being erased, beside them,
 *  or what an edit plays being transcribed, or a file dropped on the window
 *  being received, or the speech model, Deno, an ffmpeg or a Deno newer than
 *  the one here, or the GPU add-on downloading. */
export interface Job {
  kind: "clip" | "edit" | "erase" | "transcribe" | "receive" | "model" | "deno" | "newer" | "addon";
  /** The clip's or edit's id (the edit's, for its transcription); the VOD's, for an erasure; the file's own, for
   *  one received; 0 for the speech model, Deno and the GPU add-on; for a newer one, 0 is ffmpeg and 1 Deno. */
  id: number;
  /** The clip's or edit's title; the VOD's, for an erasure; the file's name; "Speech model"; "YouTube helper"
   *  (Deno); "Video reader" (ffmpeg); "GPU add-on". */
  label: string;
  /** Begun: the one each queue is at. */
  running: boolean;
  /** 0..1; null while it isn't known (waiting, or just begun). */
  progress: number | null;
  /** Why it failed: the speech model's download or the GPU add-on's, which stays in the list till it's tried again or
   *  canceled. */
  error: string | null;
  /** Transcriptions wait for it: one of those two, with nothing here that can transcribe. */
  awaited: boolean;
}

/** What the page hears of a file dropped with no path (receive.rs `Received`):
 *  VOD `vod` to open, the first of its drop added; or `name` (unknown when
 *  its app gave nothing) not received, and why, in a sentence; or `name`
 *  received, though its end may be missing. */
export type Received =
  { kind: "open"; vod: number } | { kind: "failed"; name: string | null; why: string } | { kind: "cut"; name: string };

/** How the system's drag of files out of the window ended (clips.rs `DragEnded`):
 *  whether they went to another app; if they never came, why; and whether
 *  they didn't because the app let go on takes only files already made
 *  (`finished_only`; `receiver`, its name, where the system gives it).
 *  `drag` is the number `dragClips`, `dragEdit` or `dragEntries` was given for it. */
export interface DragEnded {
  drag: number | null;
  delivered: boolean;
  failed: string | null;
  finished_only: boolean;
  receiver: string | null;
  /** Let go on DaVinci Resolve on Linux, which was refused the MP4 clips or edit
   *  ("refused"), or on an app the system doesn't name, where Resolve is
   *  installed ("maybe"): the page asks to switch to MOV (resolveDrop.svelte.ts). */
  resolve?: "refused" | "maybe" | null;
}

/** The VODs whose downloaded video another app was given once, in a drag, as the user is told before it's
 *  deleted (src-tauri videos.rs `GivenVideos`). Given back with the answer: those files go too, and no others. */
export interface GivenVideos {
  vods: number[];
  /** How many drags had handed out videos by then: one given out again since stays. */
  drags: number;
}

/** A drag of clips' files out of the window let go on another app before
 *  they were all made, which it waits for (clips.rs `DragMaking`): `drag`, as in `DragEnded`;
 *  `making`, how many are still being made. */
export interface DragMaking {
  drag: number | null;
  making: number;
}

/** A range of a VOD kept as a video file of its own (crates/core `db::Clip`). */
export interface Clip {
  id: number;
  vod_id: number;
  start: number;
  end: number;
  title: string;
  status: ClipStatus;
  file_path: string | null;
  error: string | null;
  /** In the clip bar (saved there), not only dragged out of the window. */
  shown: boolean;
  /** The revision it's at: every change to it is one. */
  revision: number;
  /** The clip bar it's on: a VOD's, or an edit's. */
  bar?: Doc | null;
  /** How long it plays: all its pieces, of which `start`..`end` are the
   *  first one's. */
  length?: number;
  /** What its file was made with; null if it isn't made, or was made
   *  before this was recorded (crates/core `Clip::encoding`). */
  encoding?: ClipEncoding | null;
  /** On a VOD's clip bar, whether it still plays just its stretch of the VOD,
   *  unchanged in the editor: what a drag of that stretch may give (crates/core
   *  `Clip::plain`). */
  plain?: boolean;
}

/** A video made of pieces of VODs (crates/core `edits::Edit`). */
export interface Edit {
  id: number;
  title: string;
  /** Its rendered video's: waiting (not rendered), cutting (rendering), ready or error. */
  status: ClipStatus;
  file_path: string | null;
  error: string | null;
  /** The revision it's at: every change to it is one. */
  revision: number;
  /** Whether the rendered video is of the edit as it is now, made as clips are made now. */
  current: boolean;
  /** What its video was made with; null if it isn't rendered, or was before
   *  this was recorded (crates/core `Edit::encoding`). */
  encoding?: ClipEncoding | null;
  pieces: number;
  /** How long it plays, in seconds. */
  length: number;
  /** The VODs its pieces are of. */
  vod_ids: number[];
  /** A clip on a clip bar opened in the editor: whose bar it's on, a VOD's or an edit's; null for an edit. */
  snippet_of: Doc | null;
  /** What it plays of each VOD, in order: its pieces. */
  ranges: { vod_id: number; start: number; end: number }[];
}

/** What removing VODs and deleting edits, together, takes and leaves (crates/core `sources::Removal`). */
export interface Removal {
  /** Each VOD going: whether its video is the copy another app gave VODscribe, and what stays that uses it
   *  (an edit; or else a VOD, by a clip in its clip bar). */
  vods: { id: number; received: boolean; users: { title: string; edit: boolean }[] }[];
  /** How many clips are in the clip bars of the edits going. */
  clips: number;
  /** Whether a file of those edits or clips was dragged out, or shown in its folder: it stays. */
  handed_out: boolean;
  /** The titles of the VODs removed before that only what's going uses: what was kept of them is erased. */
  kept: string[];
}

/** A piece of an edit: `start`..`end` of its VOD; its own, copied from a clip
 *  or the timeline (crates/core `edits::EditPiece`). */
export interface EditPiece {
  id: number;
  edit_id: number;
  vod_id: number;
  start: number;
  end: number;
  title: string;
  vod_title: string;
  /** Of a VOD removed with its video: the VOD it was, and the moment of it (seconds) that what was kept starts at;
   *  `vod_id`, and the piece's times, are of what was kept. */
  kept_from: { vod_id: number; start: number } | null;
  /** Its video is gone for good (deleted outside VODscribe): it plays and renders as black and silence. */
  hole: boolean;
  /** The group it's in at the edit's top level (a clip dropped into the edit, shown as one), if any. */
  group: { id: number; title: string; ends: Ends } | null;
}

/** The ends of a clip or a group as resizing it from outside moves them
 *  (crates/core `edits::Ends`): of the first and the last of its pieces that
 *  play. Null: that end stays where it is. */
export interface Ends {
  start: OuterEnd | null;
  end: OuterEnd | null;
}

/** A piece whose start or end is a clip's: `start`..`end` of its VOD, `max` seconds long (null if that isn't known). */
export interface OuterEnd {
  piece: number;
  vod_id: number;
  start: number;
  end: number;
  max: number | null;
}

/** A section (`from`..`to` of VOD `vod_id`) downloading for edits: its
 *  footage can be used up to `usable` (the VOD's time) already; before that's
 *  known, `progress` (0..1) guesses how far it is. */
/** Where a VOD's video download is (videos.rs `VideoProgress`): `progress`
 *  null once it's over; `streamed` while it plays as it comes in. */
export interface VideoProgress {
  id: number;
  progress: number | null;
  error: string | null;
  streamed: boolean;
}

export interface Fetching {
  vod_id: number;
  from: number;
  to: number;
  progress: number;
  usable: number | null;
}

/** Something put in an edit (`api.putInEdit`): a stretch of a VOD (a clip of its clip bar is one, named),
 *  a whole VOD, a clip of an edit's clip bar, a stretch of an edit's timeline (`clip` is the edit), or a
 *  highlight of a VOD (on a timeline a group named for it, as a clip's pill goes in). */
export type Put =
  | { kind: "range"; vodId: number; start: number; end: number; title?: string }
  | { kind: "highlight"; vodId: number; start: number; end: number; title: string }
  | { kind: "vod"; id: number }
  | { kind: "clip"; id: number }
  | { kind: "span"; clip: number; from: number; to: number };

export interface EditView {
  edit: Edit;
  pieces: EditPiece[];
}

/** A row of the library's list (crates/core `edits::LibraryItem`): VODs and edits share one order. */
export type LibraryItem = { kind: "vod" | "edit"; id: number };

/** What a paste made (`api.pasteItems`): the clips on the bar, or the edit as it is now and the stretch pasted. */
export interface Pasted {
  /** Those made, and those dragged out before that weren't on the bar. */
  clips: Clip[];
  /** The clips already on the bar that stretches pasted are: none made of those. */
  found: Clip[];
  view: EditView | null;
  span: [number, number] | null;
  /** Pieces left out, their VOD gone; copies left out, of another VOD. */
  dropped: number;
  refused: number;
}

export type MarkKind = "cut" | "chapter" | "highlight";

/** A mark on a VOD's timeline (crates/core `db::Mark`): a cut between two
 *  frames, a chapter's start (it runs to the next), or a highlight. */
export interface Mark {
  id: number;
  vod_id: number;
  kind: MarkKind;
  start: number;
  /** A chapter's title, or a highlight's note. */
  text: string | null;
  /** An imported highlight's end, its kind (funny, hype…) and why it's one. */
  end?: number | null;
  category?: string | null;
  note?: string | null;
  /** Who is in an imported highlight: cast members' names or aliases (missing when no one is named). */
  cast?: string[];
  /** What an imported chapter is about, as one emoji. */
  icon?: string | null;
  /** "user" for a mark made here, "annotations" for one an import brought (missing in the demo: the user's). */
  source?: string;
}

/** What putting a mark in an edit answers (clips.rs `AddedMark`). */
export interface AddedMark extends Mark {
  /** Whether it was there already, so nothing was added. */
  there: boolean;
}

/** A VOD's cast, from an annotations import (crates/core annotations.rs). */
export interface CastMember {
  name: string;
  aliases: string[];
  role: string;
  /** The streamer behind a character, by their public name. */
  player?: string;
  /** Where they stream: their card links to the channel, and they show its picture (accounts.ts). */
  account?: { platform: "twitch" | "kick" | "youtube"; login: string };
  /** Their streamer card's id, when the file names one (streamers.ts). */
  streamer?: string;
}

/** What a VOD is doing from `start` to `end`: a game, just chatting, an event. */
export interface Activity {
  start: number;
  end: number;
  kind: string;
  name?: string;
}

/** Another streamer's VOD that ran alongside, from an annotations import (annotations.ts `Pov`). */
export interface Pov {
  player: string;
  account: { platform: "twitch" | "kick" | "youtube"; login: string };
  video: { platform: "twitch" | "kick" | "youtube"; id: string };
  /** When it started, ISO 8601. */
  start: string;
  /** Seconds. */
  duration: number;
}

/** What an annotations import left of a VOD besides its transcript and marks. */
export interface VodAnnotations {
  cast: CastMember[];
  activity: Activity[];
  /** Other streamers' VODs that ran alongside. */
  povs: Pov[];
  /** What the VOD is part of ("nopixel"): which sections of a streamer card show (streamers.ts). */
  contexts: string[];
}

/** A caption (crates/core `transcript::Cue`). */
export interface Cue {
  start: number;
  end: number;
  text: string;
}

/** A run of a chat message (crates/core `ChatPart`). */
export type ChatPart = { type: "text"; text: string } | { type: "emote"; name: string; url: string };

/** What the transcript view needs of a VOD's chat as a whole (desktop `chats::ChatOverview`). */
export interface ChatOverview {
  count: number;
  histogram: number[];
  /** The subs, gifts and tips; null when they weren't asked for (`events` false). */
  events: ChatLine[] | null;
}

/** A stretch of chat: its first messages and how many it has (crates/core `db::ChatWindow`). */
export interface ChatWindow {
  messages: ChatLine[];
  total: number;
}

/** A saved chat search drawn on the timeline (crates/core `layers`). */
export interface Layer {
  id: string;
  name: string;
  /** `#rrggbb`. */
  color: string;
  terms: { text: string; emote: string | null }[];
  visible: boolean;
  /** Only this channel's VODs; null for every channel. */
  channel: { platform: string; channel: string } | null;
}

/** What a chat message is: someone writing, or an event the site posts in chat (crates/core `chat::Kind`). */
export type ChatKind = "message" | "sub" | "gift" | "tip";

/** The timeline's layers and the chat events drawn on it (crates/core `layers::Timeline`). */
export interface TimelineSettings {
  layers: Layer[];
  events: Exclude<ChatKind, "message">[];
  /** Whose chapters and highlights are shown (crates/core `layers::MarkSources`; markSources.ts). */
  marks: { user: boolean; imported: boolean };
}

/** An emote chat writes as a word: 7TV, BTTV, FFZ (crates/core `word_emotes::WordEmote`). */
export interface WordEmote {
  name: string;
  url: string;
  /** Drawn over the emote before it, not beside it. */
  overlay: boolean;
}

export interface ChatLine {
  /** Unique in the library; what `chatMatches` returns. */
  id: number;
  /** Seconds into the VOD. */
  time: number;
  author: string;
  /** `#rrggbb`, if the site gives one. */
  color: string | null;
  parts: ChatPart[];
  kind: ChatKind;
  /** For a gift, how many; for a tip, how many bits or KICKs. */
  amount: number | null;
  /** Its VOD's site, in a list mixing VODs' (an edit's chat). */
  platform?: string;
  /** Its VOD, in such a list. */
  vod_id?: number;
}

/** A document with an undo history (crates' history.rs): an edit, or a VOD's marks and clip bar. */
export type Doc = { kind: "edit" | "vod"; id: number };

/** A VOD or edit (a `Doc`, a `LibraryItem`) as one string, "vod:3" or
 *  "edit:2", for maps and lists keyed by it; `docOfKey` reads it back. (The
 *  library's rows key by number for reordering: Library.svelte `rowKey`.) */
export const docKey = (doc: { kind: "edit" | "vod"; id: number }) => `${doc.kind}:${doc.id}`;
export const docOfKey = (key: string): Doc => {
  const [kind, id] = key.split(":");
  return { kind: kind === "edit" ? "edit" : "vod", id: Number(id) };
};

/** What an undo or redo did: to which document, what it was ("Piece removed"), and the revision it left. */
export interface Undone {
  doc: Doc;
  label: string;
  revision: number;
}

/** A footage download done (footage.rs `Fetched`). */
export interface Fetched {
  vod_id: number;
  /** Why it couldn't be fetched, if it couldn't. */
  error: string | null;
}

/** Why the app isn't running on its library (recovery.rs `LibraryProblem`). */
export interface LibraryProblem {
  error: string;
  /** Its file can't be read; a folder of it is a link, so it isn't opened; the disk is full; another program is using
   *  it; or something else, the library being well. */
  wrong: "library" | "linked" | "full" | "busy" | "other";
}

/** A library marked for a newer version (crates/core `newer::Refused`), with the copy of it from before that version
 *  upgraded it, by its name in the same folder, if there's one. */
export interface NewerLibrary {
  copy: string | null;
}

/** A typed search's error when a newer one typed came first (vods.rs `OVERTAKEN`): its answer isn't wanted. */
export const OVERTAKEN = "overtaken by a newer search";

/** Files that stay when all VODscribe's data is deleted, in one place for one reason (crates/core erase.rs `Staying`). */
export interface EraseStaying {
  /** The file or link itself where it's one, else the folder they're in. */
  path: string;
  files: number;
  bytes: number;
  /**
   * Other apps may use it; 0.7.1's clips; of a library set aside; a copy of the library VODscribe may not have made;
   * a link; a video added from this computer; a folder that can't be looked in; not known to be VODscribe's.
   */
  why: "given" | "old" | "aside" | "copy" | "link" | "added" | "unreadable" | "other";
}

/** How deleting all VODscribe's data went (crates/core erase.rs `Outcome`). */
export interface EraseOutcome {
  /** Whether it's gone, but for what follows. */
  deleted: boolean;
  /** Whether any of it is. */
  begun: boolean;
  /** Why it isn't. */
  note: string | null;
  /** What couldn't be deleted. */
  left: { path: string; error: string }[];
  stays: EraseStaying[];
  /** Whether what the sites' players keep couldn't be. */
  web: boolean;
}

/** How many VODs have their video after Delete all downloaded videos, or will (src-tauri videos.rs `Left`). */
export interface VideosLeft {
  /** Kept, as their transcription is still stopping. */
  stopping: number;
  /** Being transcribed, or waiting to be, which downloads their video. */
  coming: number;
  /** Kept, as what edits use of them couldn't be. */
  unkept: number;
  /** Dragged into other apps, and no longer their VODs'. */
  given: number;
}

/** What deleting all VODscribe's data would delete, in bytes and counts (crates/core erase.rs `Listing`). */
export interface EraseListing {
  /** What has to be seen to first, a line each: nothing can be deleted while there's any. */
  blocked: string[];
  vods: number;
  clips: number;
  edits: number;
  /** Its file, pictures and the rest that goes with it. */
  library: number;
  /** Downloaded, or received from other apps' drops. */
  videos: number;
  /** The files made of clips and edits. */
  made: number;
  tools: number;
  /** Libraries set aside, as they wouldn't open. */
  aside: number;
  aside_bytes: number;
  total: number;
  /** Videos added from this computer, which stay. */
  added: number;
  /** Clips' and edits' files that stay, as other apps may use them. */
  given: number;
  given_bytes: number;
  /** Whether 0.7.1 or before made clips in the Videos folder, which stay. */
  old_clips: boolean;
  /** What else stays in the app's folders. */
  others: EraseStaying[];
}

/** The app's commands. Each that's a step of undo, and undo and redo
 *  themselves, goes `inOrder` (writes.ts): the app does them in the order asked for. */
export const api = {
  /** Why the app isn't running on its library since it started (recovery.rs); null if it is. */
  libraryProblem: () => invoke<LibraryProblem | null>("library_problem"),
  /** Sets the library that won't open aside, so a new one is made on restart; returns its new name. */
  setLibraryAside: () => invoke<string>("set_library_aside"),
  /** The library being marked for a newer version, and so not opened (recovery.rs); null if it isn't. */
  newerLibrary: () => invoke<NewerLibrary | null>("newer_library"),
  /** Shows the library's file in the file manager. */
  showLibrary: () => invoke<void>("show_library"),
  setupStatus: () => invoke<SetupStatus>("setup_status"),
  runSetup: () => invoke<void>("run_setup"),
  /** Stops setup's downloads; tools that finished stay. `setupDone` then fires with null. */
  cancelSetup: () => invoke<void>("cancel_setup"),
  /** Once set up, at each start: a download for transcribing that a quit cut short, or that a transcription waits for,
   *  carries on, unless it was canceled, and Deno is downloaded, if there's no JavaScript runtime. Nothing else. */
  carryOnDownloads: () => invoke<void>("carry_on_downloads"),
  /** What the user has to choose to download before a transcription can be asked for; null for nothing. Looking for
   *  the graphics card can take seconds. Asking for a transcription regardless is refused. */
  transcriptionNeeds: () => invoke<TranscriptionNeeds | null>("transcription_needs"),
  /** Bytes the processor still needs to transcribe; 0 with its speech model here. */
  processorBytes: () => invoke<number>("processor_bytes"),
  /** Downloads the speech model in the background, if it isn't here, as the user asked: a job in the list. */
  downloadSpeechModel: () => invoke<void>("download_speech_model"),
  /** False for a copy with no update to fetch: not installed from a package, or updated from elsewhere (`updatesFrom`). */
  selfUpdatable: () => invoke<boolean>("self_updatable"),
  /** Where this copy's updates come from, such as "the AUR", if its package turned the app's own off; else null. */
  updatesFrom: () => invoke<string | null>("updates_from"),
  dataDir: () => invoke<string>("data_dir"),
  openDataDir: () => invoke<void>("open_data_dir"),
  /** The folder the clips and videos are in, where it isn't `dataDir`'s (Windows); else null. */
  filesDir: () => invoke<string | null>("files_dir"),
  openFilesDir: () => invoke<void>("open_files_dir"),
  /** Quits the app, as closing its window does. */
  quit: () => invoke<void>("quit_app"),
  /** Starts the app again, into an update just installed: quits as `quit` does first. */
  restart: () => invoke<void>("restart_app"),
  /** The page shows `said`, as `events.quitWaits` told it to. */
  quitShown: (said: QuitWaits) => invoke<void>("quit_shown", { said }),
  /** Quits though the last change isn't saved, giving it up (QuitWaits.svelte). */
  quitNow: () => invoke<void>("quit_now"),
  /** The work that couldn't start with the app, as the library couldn't be read in full; told once it's up. */
  notStarted: () => invoke<string[]>("not_started"),
  /** Adds a link; `ticket` lets cancelAdd stop it while it's looked up. */
  addVod: (url: string, ticket?: number) => invoke<{ vod: Vod; created: boolean }>("add_vod", { url, ticket }),
  cancelAdd: (ticket: number) => invoke<void>("cancel_add", { ticket }),
  /** Adds files on this computer; `ticket` lets cancelAdd stop it while one is read. */
  addFiles: (paths: string[], ticket?: number) =>
    invoke<{ vods: Vod[]; errors: string[] }>("add_files", { paths, ticket }),
  /** The file extensions VODscribe accepts, for the file picker. */
  mediaExtensions: () => invoke<string[]>("media_extensions"),
  showFile: (id: number) => invoke<void>("show_file", { id }),
  openFile: (id: number) => invoke<void>("open_file", { id }),
  mediaUrl: (id: number) => invoke<string>("media_url", { id }),
  /** Loudness, ten levels a second (crates/core `peaks`); empty if unknown. */
  peaks: (id: number) => invoke<ArrayBuffer>("peaks", { id }).then((b) => new Uint8Array(b)),
  frameRate: (id: number) => invoke<number | null>("frame_rate", { id }),
  /** VOD `vodId`'s captions; without `all`, the first at most: whether it has any. */
  captions: (vodId: number, all: boolean) =>
    keptRead(vodId, all ? "captions" : "first captions", () => invoke<Cue[]>("captions", { vodId, all })),
  /** Edit (any clip) `id`'s captions, on its timeline; without `all`, the first at most. */
  editCaptions: (id: number, all: boolean) => invoke<Cue[]>("edit_captions", { id, all }),
  /** Edit (any clip) `id`'s transcript, on its timeline: only what plays. */
  editLines: (id: number) => invoke<Line[]>("edit_lines", { id }),
  /** Takes `from`..`to` (seconds of its timeline) out of edit `id`, as one change. */
  removeStretch: (id: number, from: number, to: number) =>
    inOrder(() => invoke<EditView | null>("remove_stretch", { id, from, to })),
  listClips: (vodId: number) => invoke<Clip[]>("list_clips", { vodId }),
  /** The clips on edit `id`'s clip bar. */
  editClips: (id: number) => invoke<Clip[]>("edit_clips", { id }),
  /** Makes `from`..`to` seconds of edit `editId`'s timeline a clip. */
  addEditClip: (editId: number, from: number, to: number, shown = true) =>
    inOrder(() => invoke<Clip>("add_edit_clip", { editId, from, to, shown })),
  /** Makes each of `ranges` of edit `editId`'s timeline a clip, in order, as one change. */
  addEditClips: (editId: number, ranges: [number, number][]) =>
    inOrder(() => invoke<Clip[]>("add_edit_clips", { editId, ranges })),
  listMarks: (vodId: number) => keptRead(vodId, "marks", () => invoke<Mark[]>("list_marks", { vodId })),
  /** Asks the file host again whether a VOD's annotations are published; `asked` is false when nothing was:
   *  the VOD can't have any (`can_have`: only Twitch's, YouTube's and Kick's can), or Settings turned asking off. */
  checkAnnotations: (vodId: number) =>
    invoke<{ asked: boolean; can_have: boolean; offer: AnnotationsOffer }>("check_annotations", { vodId }),
  /** Checks every VOD in the library against the file host's list of published annotations
   *  (which tells it nothing of the library), asking about only the ones it lists. */
  checkLibraryAnnotations: () => invoke<LibraryChecked>("check_library_annotations"),
  /** What's known of a VOD's published annotations. */
  annotationsOffer: (vodId: number) => invoke<AnnotationsOffer>("annotations_offer", { vodId }),
  /** Fetches a VOD's published annotations and imports them (the user's own marks stay). */
  fetchAnnotations: (vodId: number) => invoke<{ vod: Vod; created: boolean }>("fetch_annotations", { vodId }),
  /** The image server the cast's pictures come from when the app is pointed at another (tests); null for accounts.ts `AVATAR_BASE`. */
  avatarBase: () => invoke<string | null>("avatar_base"),
  /** A VOD's cast and activity, if annotations were imported for it. */
  vodAnnotations: (vodId: number) => invoke<VodAnnotations | null>("vod_annotations", { vodId }),
  /** Streamer card `id` as the file host has it, unread (streamers.ts reads it); null when it isn't there,
   *  or Settings turned asking the file host off. */
  streamerCard: (id: string) => invoke<unknown>("streamer_card", { id }),
  /** The file host's index of streamers' accounts, unread (streamers.ts), as `streamerCard` asks. */
  streamerIndex: () => invoke<unknown>("streamer_index"),
  /** A site's VOD's "Refresh details": what its site names of its channel now, and its VODscription asked for
   *  again (vods.rs `refresh_details`); the VOD then, or null when one for it is under way already. */
  refreshDetails: (vodId: number) => invoke<Vod | null>("refresh_details", { vodId }),
  /** A Twitch VOD opens in Twitch's player: Twitch is asked what it has muted of it, once each time the app is open
   *  (muted.rs `muted_asked`). A "vod" event tells if that's news. */
  mutedAsked: (vodId: number) => invoke<void>("muted_asked", { vodId }),
  /** Edit `id`'s own marks, each where its moment plays on the edit's timeline. */
  editMarks: (id: number) => invoke<Mark[]>("edit_marks", { id }),
  /** The chapters and highlights of its VODs removed from edit `id`, where they'd show on its timeline. */
  removedMarks: (id: number) => invoke<Mark[]>("removed_marks", { id }),
  /** Puts those back in edit `id`, as one step. */
  putBackMarks: (id: number) => invoke<void>("put_back_marks", { id }),
  /** A mark (a cut, chapter or highlight) in edit `editId` at `time` seconds of its timeline; its `start` is where
   *  it shows: where the moment first plays, if the edit plays it more than once. One of its kind there already,
   *  less than `within` seconds away, is given instead, but not one at `time` itself, for the page to look for. */
  addEditMark: (editId: number, time: number, kind: MarkKind, within: number) =>
    inOrder(() => invoke<AddedMark>("add_edit_mark", { editId, time, kind, within })),
  addMark: (vodId: number, time: number, kind: MarkKind = "cut", text: string | null = null) =>
    inOrder(() => marking(invoke<Mark>("add_mark", { vodId, time, kind, text }))),
  setMarkText: (id: number, text: string | null) => inOrder(() => marking(invoke<void>("set_mark_text", { id, text }))),
  /** The view open (an edit or a VOD's), for the history: what changes are made from. */
  setView: (view: Doc | null) => invoke<void>("set_view", { view }),
  /** Undoes the newest change in `view`'s history (or one made from it); null if there's none. */
  undo: (view: Doc) => inOrder(() => marking(invoke<Undone | null>("undo", { view }))),
  /** Redoes what was undone last in `view`'s history. */
  redo: (view: Doc) => inOrder(() => marking(invoke<Undone | null>("redo", { view }))),
  /** Whether the app's own player can play here (a native screen in the window). */
  playerAvailable: () => invoke<boolean>("player_available"),
  /** Opens VOD `id`'s file in the app's own player at `at` seconds, playing if `play`. */
  playerOpen: (id: number, at: number, play: boolean) => invoke<PlayerOpened>("player_open", { id, at, play }),
  /** Opens edit `id` in the app's own player, its pieces end to end, at `at` seconds. */
  playerOpenEdit: (id: number, at: number, play: boolean) => invoke<PlayerOpened>("player_open_edit", { id, at, play }),
  /** Edit `id`'s stretches as its pieces and footage are now; the player open for it plays them from here on. */
  playerPlan: (id: number) => invoke<PlayerStretch[]>("player_plan", { id }),
  /** Asks again for what couldn't be downloaded of the footage of edit `id`, open already. */
  retryFootage: (id: number) => invoke<void>("retry_footage", { id }),
  playerClose: () => invoke<void>("player_close"),
  /** How many bytes the video fetched from sites for clips and edits takes (mostly what edits keep). */
  footageBytes: () => invoke<number>("footage_bytes"),
  /** Deletes the video fetched from sites, but what edits use. */
  clearFootage: () => invoke<void>("clear_footage"),
  /** Asks VOD `id`'s site about it before its download is agreed to, so its video comes sooner (footage.rs `look_ahead`). */
  lookAhead: (id: number) => invoke<void>("look_ahead", { id }),
  playerPlay: () => invoke<PlayerStatus>("player_play"),
  playerPause: () => invoke<PlayerStatus>("player_pause"),
  playerSeek: (time: number, play: boolean) => invoke<PlayerStatus>("player_seek", { time, play }),
  playerStep: (frames: number) => invoke<PlayerStatus>("player_step", { frames }),
  /** Plays `speed` times as fast, the sound at the same pitch. */
  playerSetSpeed: (speed: number) => invoke<PlayerStatus>("player_set_speed", { speed }),
  playerSetVolume: (volume: number) => invoke<void>("player_set_volume", { volume }),
  /** What's drawn over the screen's picture (screenOverlay.ts): RGBA pixels as a canvas gives
   *  them, `size` of them, shown in `rect` (CSS pixels in the player box); none takes it away. */
  setScreenOverlay: (
    overlay: {
      rect: { x: number; y: number; width: number; height: number };
      size: [number, number];
      pixels: Uint8ClampedArray;
    } | null,
  ) =>
    overlay
      ? invoke<void>("set_screen_overlay", new Uint8Array(overlay.pixels.buffer), {
          headers: { overlay: JSON.stringify({ rect: overlay.rect, size: overlay.size }) },
        })
      : invoke<void>("set_screen_overlay", new Uint8Array(0)),
  /** Where the page's player box is (Screen.svelte); none when no player is
   *  open. The page's own size and pixels go with it (`pageView`). Answers
   *  whether the picture can show there; if not, the page draws it. */
  setScreen: (rect: { x: number; y: number; width: number; height: number } | null, under = false) =>
    invoke<boolean>("set_screen", { rect, under, view: pageView() }),
  /** Whether the picture can go under the page here (not under X11). */
  screenUnder: () => invoke<boolean>("screen_under"),
  listEdits: () => invoke<Edit[]>("list_edits"),
  createEdit: () => invoke<Edit>("create_edit"),
  getEdit: (id: number) => invoke<EditView>("get_edit", { id }),
  renameEdit: (id: number, title: string) => inOrder(() => invoke<EditView>("rename_edit", { id, title })),
  deleteEdit: (id: number) => invoke<void>("delete_edit", { id }),
  /** Puts a copy of clip `clipId`'s stretch in edit `editId`. */
  addToEdit: (editId: number, clipId: number, index?: number) =>
    inOrder(() => invoke<EditView>("add_to_edit", { editId, clipId, index })),
  /** Copies `items` (what's selected or picked) as they are now, for Ctrl+V; what to say and write of each. */
  copyItems: (items: Put[]) => invoke<CopiedSaid[]>("copy_items", { items }),
  /** What was written to the system's clipboard for the last copy: a paste goes ahead while it holds it. */
  copiedText: (text: string) => invoke<void>("copied_text", { text }),
  /** Pastes the last copy into `target`: on its clip bar if `bar` (after its clip `after`, else last), else in its
   *  timeline at `at` seconds; null if nothing was pasted (nothing copied, or `text`, what the system's clipboard
   *  holds, isn't the copy's). */
  pasteItems: (target: Doc, bar: boolean, at: number | null, after: number | null, text: string) =>
    inOrder(() => invoke<Pasted | null>("paste_items", { target, bar, at, after, text })),
  /** Puts `items` (several picked) in edit `editId`, in order, as one change: on its clip bar if `bar`, else on its timeline at `index` (or last). */
  putInEdit: (editId: number, items: Put[], bar: boolean, index?: number) =>
    inOrder(() => invoke<EditView>("put_in_edit", { editId, items, bar, index })),
  /** Puts `start`..`end` of VOD `vodId` in edit `editId`, named `title` (else for what's said). */
  addRangeToEdit: (editId: number, vodId: number, start: number, end: number, title?: string, index?: number) =>
    inOrder(() => invoke<EditView>("add_range_to_edit", { editId, vodId, start, end, title, index })),
  /** Edit `id`'s picture (its first frame, or its VOD's thumbnail); empty if none. */
  editThumb: (id: number) => invoke<ArrayBuffer>("edit_thumb", { id }).then((b) => new Uint8Array(b)),
  /** VOD `vodId`'s frame at `at` seconds, a JPEG `width` wide, from its footage here; empty if none of that moment is. */
  vodFrame: (vodId: number, at: number, width: number) =>
    invoke<ArrayBuffer>("vod_frame", { vodId, at, width }).then((b) => new Uint8Array(b)),
  /** The storyboard frame to show for `time` of `doc`: the keyframe at or before it, or while the storyboard is made,
   *  the nearest within `within` seconds (or its spacing). Where it shows in `doc`, and its JPEG; null if there's none
   *  (no footage here, its storyboard not made yet). */
  storyboardFrame: (doc: Doc, time: number, within: number) =>
    invoke<ArrayBuffer>("storyboard_frame", { doc, time, within }).then((b) => {
      if (b.byteLength < 8) return null;
      return { time: new DataView(b, 0, 8).getFloat64(0, true), jpeg: new Uint8Array(b, 8) };
    }),
  movePiece: (id: number, index: number) => inOrder(() => invoke<EditView>("move_piece", { id, index })),
  /** `held`: by a key held down since the trim before, one step of undo with it. */
  trimPiece: (id: number, start: number, end: number, held = false) =>
    inOrder(() => invoke<EditView>("trim_piece", { id, start, end, held })),
  /** Moves the `side` of group `id`, piece `piece`'s, to `at` seconds of that piece's VOD (`held`: `trimPiece`). */
  resizeGroup: (id: number, side: "start" | "end", piece: number, at: number, held = false) =>
    inOrder(() => invoke<EditView>("resize_group", { id, side, piece, at, held })),
  removePiece: (id: number) => inOrder(() => invoke<EditView | null>("remove_piece", { id })),
  /** Takes `pieces`, `stretches` (of its timeline) and clips `clips` of its clip bar out of edit
   *  `id`, as one change; with `cut` (Ctrl+X, copied just before), the clips are held for its pastes. */
  removeFromEdit: (id: number, pieces: number[], stretches: [number, number][], clips: number[], cut = false) =>
    inOrder(() => invoke<EditView | null>("remove_from_edit", { id, pieces, stretches, clips, cut })),
  renderEdit: (id: number) => invoke<void>("render_edit_now", { id }),
  stopRender: (id: number) => invoke<void>("stop_render", { id }),
  /** The jobs as they are now (then the `jobs` news). */
  listJobs: () => invoke<Job[]>("list_jobs"),
  /** Puts the clips and edits waiting in the order of `ids`. */
  reorderJobs: (ids: number[]) => invoke<void>("reorder_jobs", { ids }),
  /** Takes a job out of the list, or stops it: a clip shows it was canceled, an edit is as it was before; an
   *  erasure goes on at the next start, as Deno's download does; what waited for the speech model or the GPU add-on is
   *  paused. */
  cancelJob: (kind: Job["kind"], id: number) => invoke<void>("cancel_job", { kind, id }),
  showEdit: (id: number) => invoke<void>("show_edit", { id }),
  /** Starts dragging edit `id`'s video out of the window; false if the button came up before it could. */
  /** Starts dragging edit `id`'s video out of the window; `drag`, the page's
   *  number for the drag, comes back with its end (`DragEnded`). */
  dragEdit: (id: number, drag: number) => invoke<boolean>("drag_edit", { id, drag }),
  /** Starts dragging the files of rows of the library out of the window, in
   *  one drag: VODs whose whole video is on this computer, and
   *  rendered edits; refused if one of them is neither. `image` and `drag` as
   *  `dragClips`'. */
  dragEntries: (items: LibraryItem[], image: Uint8Array | undefined, drag: number) =>
    invoke<boolean>("drag_entries", image ?? new Uint8Array(), {
      headers: { items: items.map(docKey).join(","), drag: String(drag) },
    }),
  /** `held`: by a key held down since the move before, one step of undo with it. */
  moveMark: (id: number, time: number, held = false) =>
    inOrder(() => marking(invoke<void>("move_mark", { id, time, held }))),
  deleteMark: (id: number) => inOrder(() => marking(invoke<void>("delete_mark", { id }))),
  /** Takes away a mark just added, as if never made (not undoable, nor its adding). */
  cancelMark: (id: number) => inOrder(() => marking(invoke<void>("cancel_mark", { id }))),
  addClip: (vodId: number, start: number, end: number, shown = true) =>
    inOrder(() => invoke<Clip>("add_clip", { vodId, start, end, shown })),
  /** A clip of a stretch dragged from a VOD (the one shown, or a piece of an
   *  edit): one made already only if it plays just that stretch (app clips.rs
   *  `add_piece_clip`). */
  addPieceClip: (vodId: number, start: number, end: number, shown = true) =>
    inOrder(() => invoke<Clip>("add_piece_clip", { vodId, start, end, shown })),
  /** `addClips` of stretches dragged from VOD `vodId` onto its clip bar, each as `addPieceClip` makes one. */
  addPieceClips: (vodId: number, ranges: [number, number][]) =>
    inOrder(() => invoke<Clip[]>("add_piece_clips", { vodId, ranges })),
  /** Makes each of `ranges` of VOD `vodId` a clip in its clip bar, in order, as one change. */
  addClips: (vodId: number, ranges: [number, number][]) =>
    inOrder(() => invoke<Clip[]>("add_clips", { vodId, ranges })),
  /** Puts clip `id` (one only dragged out) in the clip bar. */
  keepClip: (id: number) => inOrder(() => invoke<Clip>("keep_clip", { id })),
  setClipRange: (id: number, start: number, end: number) =>
    inOrder(() => invoke<Clip>("set_clip_range", { id, start, end })),
  /** Clip `id`'s ends, as its pill's edges move them. */
  clipEnds: (id: number) => invoke<Ends>("clip_ends", { id }),
  /** Moves the `side` of clip `id`, piece `piece`'s, to `at` seconds of that piece's VOD. */
  resizeClip: (id: number, side: "start" | "end", piece: number, at: number) =>
    inOrder(() => invoke<Clip>("resize_clip", { id, side, piece, at })),
  renameClip: (id: number, title: string) => inOrder(() => invoke<Clip>("rename_clip", { id, title })),
  deleteClip: (id: number) => inOrder(() => invoke<void>("delete_clip", { id })),
  /** Deletes clips `ids`, as one change in each clip bar's history. */
  deleteClips: (ids: number[]) => inOrder(() => invoke<void>("delete_clips", { ids })),
  /** Ctrl+X's taking off of clips `ids`, copied just before: as `deleteClips`, but each one made
   *  is held, with its file, for the cut's pastes until the next copy or cut, or quit. */
  cutClips: (ids: number[]) => inOrder(() => invoke<void>("cut_clips", { ids })),
  /** Takes clips whose file was deleted outside the app off `doc`'s clip bar (`clip-removed` for each). */
  forgetGoneClips: (doc: Doc) =>
    invoke<void>("forget_gone_clips", doc.kind === "vod" ? { vodId: doc.id } : { editId: doc.id }),
  showClip: (id: number) => invoke<void>("show_clip", { id }),
  /** Starts dragging the files of clips `ids` out of the window, in one drag; call while the mouse button is down. */
  /** `image` (a PNG) goes as the request's bytes, not a JSON array of numbers;
   *  `drag`, the page's number for the drag, comes back with its end (`DragEnded`).
   *  False if the button came up before the drag could begin. */
  dragClips: (ids: number[], image: Uint8Array | undefined, drag: number) =>
    invoke<boolean>("drag_clip", image ?? new Uint8Array(), { headers: { clip: ids.join(","), drag: String(drag) } }),
  /** Whether a clip can be dragged out before its file is made (handed over once it is). */
  dragBeforeMade: () => invoke<boolean>("drag_before_made"),
  /** VOD `id`'s frame at `time`, a small JPEG; empty if it doesn't play from a file here. */
  frame: (id: number, time: number) => invoke<ArrayBuffer>("frame", { id, time }).then((b) => new Uint8Array(b)),
  /** The app's own player's frame showing now, as width, height (4 bytes each,
   *  little-endian) and RGB; empty if none shows. */
  playerStill: () => invoke<ArrayBuffer>("player_still"),
  /** The frame showing, for the page to draw (player_frame); empty if it's `since`. */
  playerFrame: (since: number | null, width: number, height: number) =>
    invoke<ArrayBuffer>("player_frame", { since, width, height }),
  /** The frame a seek to `time` of `doc` would show (the player not moved), scaled to fit `width` by `height`:
   *  where it shows, whether it's exactly the frame there, and its pixels; null if `doc` isn't open in the player. */
  playerPreview: (doc: Doc, time: number, width: number, height: number) =>
    invoke<ArrayBuffer>("player_preview", { doc, time, width, height }).then((b) => {
      if (b.byteLength < 20) return null;
      const view = new DataView(b);
      const [w, h] = [view.getUint32(0, true), view.getUint32(4, true)];
      return {
        time: view.getFloat64(8, true),
        exact: view.getUint32(16, true) === 1,
        pixels: new ImageData(new Uint8ClampedArray(b, 20, w * h * 4), w, h),
      };
    }),
  /** Downloads VOD `id`'s whole video to play here (YouTube, Twitch, Kick). */
  keepVideo: (id: number, height?: number) => invoke<void>("keep_video", { id, height }),
  /** Stops (and discards) VOD `id`'s video download. */
  stopVideo: (id: number) => invoke<void>("stop_video", { id }),
  /** VODs whose video is downloading or waiting to. */
  videoDownloads: () => invoke<number[]>("video_downloads"),
  /** What to tell before Delete video or Delete all downloaded videos, as it is now. */
  givenVideos: () => invoke<GivenVideos>("given_videos"),
  /** Deletes every downloaded video, first keeping what edits use of each, but for those it says are left. Those
   *  another app was given go only if the user was `told`. */
  deleteAllVideos: (told: GivenVideos | null) => invoke<VideosLeft>("delete_all_videos", { told }),
  openVideosDir: () => invoke<void>("open_videos_dir"),
  listVods: () => invoke<Vod[]>("list_vods"),
  libraryOrder: () => invoke<LibraryItem[]>("library_order"),
  reorderLibrary: (items: LibraryItem[]) => invoke<void>("reorder_library", { items }),
  /** What removing VODs `vods` and deleting edits `edits`, together, takes and leaves. */
  removal: (vods: number[], edits: number[]) => invoke<Removal>("removal", { vods, edits }),
  /** Takes a VOD out of the library; with `deleteVideo`, erases it now, first keeping the stretches edits
   *  use, or not (`anyway`: those pieces become holes). If they can't be kept, nothing is removed and
   *  the answer is why; otherwise null. */
  deleteVod: (id: number, deleteVideo = false, anyway = false) =>
    invoke<string | null>("delete_vod", { id, deleteVideo, anyway }),
  retryVod: (id: number) => invoke<void>("retry_vod", { id }),
  cancelVod: (id: number) => invoke<void>("cancel_vod", { id }),
  /** Ends request `id` alone, keeping the lines it wrote. */
  cancelStretch: (id: number) => invoke<void>("cancel_stretch", { id }),
  /** Transcribes a VOD again: all of it, or with `outdated`, the parts made by an older version. */
  retranscribeVod: (id: number, outdated = false) => invoke<void>("retranscribe_vod", { id, outdated }),
  pauseVod: (id: number) => invoke<void>("pause_vod", { id }),
  /** Has the processor do the VOD's requests the graphics card didn't take (`refusedBy`), downloading the speech model
   *  first if it isn't here. Only these: Settings' choice stays. */
  useProcessor: (id: number) => invoke<void>("use_processor", { id }),
  resumeVod: (id: number) => invoke<void>("resume_vod", { id }),
  /** Searches the library; `typed` (the search box's) gives way to a newer one typed, failing with `OVERTAKEN`.
   *  `exact`: only the matches as typed, which come much sooner (results.ts `inTwo`). */
  search: (query: string, filter: SearchFilter, typed = false, exact = false) =>
    invoke<SearchResponse>("search", { query, filter, typed, exact }),
  /** Names starting with `prefix` (any case) for `from:`: channels first, then chatters by messages. */
  authorSuggestions: (prefix: string, vodId: number | null = null) =>
    invoke<AuthorSuggestion[]>("author_suggestions", { prefix, vodId }),
  /** A URL that plays Twitch clip `slug`'s video, signed for a while. */
  twitchClipVideo: (slug: string) => invoke<string>("twitch_clip_video", { slug }),
  /** The transcript's lines. */
  transcript: (vodId: number) => keptRead(vodId, "lines", () => invoke<Line[]>("transcript", { vodId })),
  /** The lines starting from `from` to before `to` (null: on to the end): a stretch's, as it's transcribed. */
  transcriptRange: (vodId: number, from: number, to: number | null) =>
    invoke<Line[]>("transcript", { vodId, from, to }),
  /** What of a VOD is transcribed and asked to be, in time order. */
  transcriptStretches: (vodId: number) =>
    keptRead(vodId, "stretches", () => invoke<Stretch[]>("transcript_stretches", { vodId })),
  /** Asks for `start`..`end` (null: to the end) of a VOD to be transcribed. */
  transcribeStretch: (vodId: number, start: number, end: number | null) =>
    invoke<Stretch>("transcribe_stretch", { vodId, start, end }),
  /** Asks, from edit (any clip) `id`, for what it plays to be transcribed where it isn't yet: all of it, or what
   *  it plays of stretch `of` (`editGaps`); its own requests there, paused or failed, go on. */
  transcribeEdit: (id: number, of?: { vodId: number; start: number; end: number }) =>
    invoke<void>("transcribe_edit", { id, ...of }),
  /** What of each of edit (any clip) `id`'s VODs is transcribed and asked for; none of a VOD that's gone. */
  editStretches: (id: number) => invoke<EditStretches[]>("edit_stretches", { id }),
  /** A VOD's chat count, messages per each of `bins` stretches of `duration`, and its
   *  events; `events: false` leaves those out (`events` is then null). */
  chatOverview: (vodId: number, duration: number, bins: number, events = true) =>
    keptRead(vodId, `chat overview ${duration} ${bins} ${events}`, () =>
      invoke<ChatOverview>("chat_overview", { vodId, duration, bins, events }),
    ),
  /** Edit `id`'s chat as a whole, on its timeline, as `chatOverview` gives a VOD's. */
  editChatOverview: (id: number, duration: number, bins: number, events = true) =>
    invoke<ChatOverview>("edit_chat_overview", { id, duration, bins, events }),
  /** For each stretch of edit `id`'s timeline, its first `cap` messages and how many. */
  editChatWindows: (id: number, ranges: [number, number][], cap: number) =>
    invoke<ChatWindow[]>("edit_chat_windows", { id, ranges, cap }),
  /** For each [from, to) in seconds, its first `cap` messages and how many it has. */
  chatWindows: (vodId: number, ranges: [number, number][], cap: number) => {
    watchKept();
    return keptEach(
      vodId,
      ranges.map(([from, to]) => `chat window ${from} ${to} ${cap}`),
      (missing) => invoke<ChatWindow[]>("chat_windows", { vodId, ranges: missing.map((i) => ranges[i]), cap }),
    );
  },
  /** The emotes in a VOD's chat, as [name, image URL]. */
  chatEmotes: (vodId: number) => invoke<[string, string][]>("chat_emotes", { vodId }),
  /** `providers`: the ids turned on, in priority order. */
  chatWordEmotes: (vodId: number, providers: string[]) => invoke<WordEmote[]>("chat_word_emotes", { vodId, providers }),
  getTimeline: () => invoke<TimelineSettings>("get_timeline"),
  /** The name of the layers' file set aside since this was last asked, as it couldn't be read; told once. */
  layersSetAside: () => invoke<string | null>("layers_set_aside"),
  setTimeline: (timeline: TimelineSettings) => invoke<void>("set_timeline", { timeline }),
  /** For each list of terms, the [id, time] of the VOD's chat messages with any of them as a whole word or phrase. */
  chatMatches: (vodId: number, terms: string[][]) => invoke<[number, number][][]>("chat_matches", { vodId, terms }),
  /** Fetches a VOD's chat again after it failed. */
  retryChat: (id: number) => invoke<void>("retry_chat", { id }),
  updateYtDlp: () => invoke<string>("update_yt_dlp"),
  kickStream: (url: string) => invoke<{ name: string; height: number; url: string }[]>("kick_stream", { url }),
  getSettings: () => invoke<Settings>("get_settings"),
  setSettings: (settings: Settings) => invoke<void>("set_settings", { settings }),
  /** The clip codecs the ffmpeg in use can't make (Settings › Encoding greys them out), and whether it's VODscribe's own. */
  missingClipCodecs: () => invoke<FfmpegCodecs>("missing_clip_codecs"),
  resetSettings: () => invoke<Settings>("reset_settings"),
  /** The name of the settings file set aside since this was last asked, as it couldn't be read; told once. */
  settingsSetAside: () => invoke<string | null>("settings_set_aside"),
  gpuStatus: () => invoke<GpuStatus>("gpu_status"),
  installGpuPack: () => invoke<void>("install_gpu_pack"),
  /** Stops the GPU add-on's download (its pack starts over next time); `gpuDone` then fires with null. */
  cancelGpuInstall: () => invoke<void>("cancel_gpu_install"),
  removeGpuPack: () => invoke<void>("remove_gpu_pack"),
  cacheSize: () => invoke<number>("cache_size"),
  /** Bytes of the videos kept from sites without embeds. */
  mediaSize: () => invoke<number>("media_size"),
  /** Bytes of the copy of the library from before 0.7.5, kept until it's deleted here; 0 without one. */
  oldLibrarySize: () => invoke<number>("old_library_size"),
  deleteOldLibrary: () => invoke<void>("delete_old_library"),
  /** Bytes of the files of deleted clips, kept only so undo can bring them back. */
  heldClipsSize: () => invoke<number>("held_clips_size"),
  /** Deletes those files now; refused with why once the rest are gone, if one couldn't be. */
  deleteHeldClips: () => invoke<void>("delete_held_clips"),
  setPlayable: (playable: Playable) => invoke<void>("set_playable", { playable }),
  /** Deletes the video kept for VOD `id`, keeping its transcript, and first what edits use of it, or not
   *  (`anyway`). If that can't be kept, nothing is deleted and the answer is why; otherwise null. One another
   *  app was given goes only if the user was `told`. */
  deleteVideo: (id: number, told: GivenVideos, anyway = false) =>
    invoke<string | null>("delete_video", { id, anyway, told }),
  clearCache: () => invoke<void>("clear_cache"),
  /** What deleting all VODscribe's data would delete, and what would stay (erase.rs). */
  eraseListing: () => invoke<EraseListing>("erase_listing"),
  /** Deletes all VODscribe's data, `word` being what was typed to confirm: the app starts again as new. */
  eraseEverything: (word: string) => invoke<void>("erase_everything", { word }),
  /** How the deleting went that was done at a start, till it's been seen; null if there's nothing to say. */
  eraseOutcome: () => invoke<EraseOutcome | null>("erase_outcome"),
  /** Tries again what couldn't be deleted; how it went. */
  eraseAgain: () => invoke<EraseOutcome | null>("erase_again"),
  /** How it went has been read: it isn't said at the next start. */
  eraseSeen: () => invoke<void>("erase_seen"),
  /** Opens the folder of a path that eraseOutcome named. */
  openErased: (path: string) => invoke<void>("open_erased", { path }),
};

/** The page as it is now, for the app to know what a box measured in it is on
 *  the screen: its size, and how many of the screen's pixels each of its own is. */
export const pageView = () => ({ width: innerWidth, height: innerHeight, ratio: devicePixelRatio });

// Every subscriber through one listener a name, told in subscription order
// (fanout.ts): the kept cache below subscribes first and lets go first.
const on = fanned<{ payload: any }>(listen as never) as <T>(
  name: string,
  handler: (e: { payload: T }) => void,
) => Promise<UnlistenFn>;

/** What a quit waits for: the last change being saved, or the user, as it couldn't be (quitting.rs). */
export type QuitWaits = "saving" | "unsaved";

export const events = {
  /** A quit waits, and the page is to say so (QuitWaits.svelte). */
  quitWaits: (cb: (said: QuitWaits) => void) => on<QuitWaits>("quit-waits", (e) => cb(e.payload)),
  /** The app's own player's time and state, at every change and now and then while playing. */
  playerTime: (cb: (status: PlayerStatus) => void) => on<PlayerStatus>("player-time", (e) => cb(e.payload)),
  /** The app can't draw the picture in the player's box any more: the page does (Screen.svelte). */
  screenRefused: (cb: () => void) => on<null>("screen-refused", () => cb()),
  /** A document put back as it was by undo or redo, at the revision it's at now: what shows it reloads it. */
  restored: (cb: (doc: Doc & { revision: number }) => void) =>
    on<Doc & { revision: number }>("restored", (e) => cb(e.payload)),
  vod: (cb: (vod: Vod) => void) => on<Vod>("vod", (e) => cb(e.payload)),
  /** A request's progress: its VOD, itself, its status and how far within the stretch. */
  vodProgress: (cb: (id: number, stretch: number, status: Status, progress: number) => void) =>
    on<[number, number, Status, number]>("vod-progress", (e) => cb(...e.payload)),
  vodRemoved: (cb: (id: number) => void) => on<number>("vod-removed", (e) => cb(e.payload)),
  /** The list of jobs (clips and edits being made, removed VODs being erased, downloads), whenever it changes. */
  jobs: (cb: (jobs: Job[]) => void) => on<Job[]>("jobs", (e) => cb(e.payload)),
  /** A file dropped with no path, received (receive.rs): the first of its drop added, or one that failed. */
  received: (cb: (received: Received) => void) => on<Received>("received", (e) => cb(e.payload)),
  /** A VOD just added has published annotations (crates/core `annotations::look_up`): they're offered. */
  annotationsFound: (cb: (id: number) => void) => on<number>("annotations-found", (e) => cb(e.payload)),
  /** VOD `id` has had annotations imported, from wherever: what's shown of it is read again. */
  annotationsImported: (cb: (id: number) => void) => on<number>("annotations-imported", (e) => cb(e.payload)),
  /** Which setup item ("yt-dlp", "ffmpeg", "deno") and where its download is. */
  setupProgress: (cb: (item: string, progress: DownloadProgress) => void) =>
    on<DownloadProgress & { item: string }>("setup-progress", (e) => cb(e.payload.item, e.payload)),
  /** How far VODscribe's own ffmpeg is (0..1), downloading for what needs it now; null once it's over. */
  ffmpegProgress: (cb: (progress: number | null) => void) => on<number | null>("ffmpeg-progress", (e) => cb(e.payload)),
  setupDone: (cb: (error: string | null) => void) => on<string | null>("setup-done", (e) => cb(e.payload)),
  /** Where the GPU add-on's download is, counted across the pack and its model. */
  gpuProgress: (cb: (progress: DownloadProgress) => void) => on<DownloadProgress>("gpu-progress", (e) => cb(e.payload)),
  gpuDone: (cb: (error: string | null) => void) => on<string | null>("gpu-done", (e) => cb(e.payload)),
  ytDlpProgress: (cb: (progress: DownloadProgress) => void) =>
    on<DownloadProgress>("yt-dlp-progress", (e) => cb(e.payload)),
  /** How far a VOD's chat fetch is, 0..1. */
  chatProgress: (cb: (id: number, fraction: number) => void) =>
    on<[number, number]>("chat-progress", (e) => cb(...e.payload)),
  /** A batch of a VOD's chat was saved while it's being fetched; `chat` has it now. */
  chatSaved: (cb: (id: number) => void) => on<number>("chat-saved", (e) => cb(e.payload)),
  clip: (cb: (clip: Clip) => void) => on<Clip>("clip", (e) => cb(e.payload)),
  /** A VOD's video download: how far, over (`progress` null), or failed (`error`). */
  videoProgress: (cb: (p: VideoProgress) => void) => on<VideoProgress>("video-progress", (e) => cb(e.payload)),
  clipProgress: (cb: (id: number, progress: number) => void) =>
    on<{ id: number; progress: number }>("clip-progress", (e) => cb(e.payload.id, e.payload.progress)),
  clipRemoved: (cb: (id: number) => void) => on<number>("clip-removed", (e) => cb(e.payload)),
  edit: (cb: (edit: Edit) => void) => on<Edit>("edit", (e) => cb(e.payload)),
  editProgress: (cb: (id: number, progress: number) => void) =>
    on<{ id: number; progress: number }>("edit-progress", (e) => cb(e.payload.id, e.payload.progress)),
  editRemoved: (cb: (id: number) => void) => on<number>("edit-removed", (e) => cb(e.payload)),
  /** The system's drag of a clip's file (out of the window) is over, dropped or not: once
   *  its files went where it was dropped, or couldn't (`DragEnded`). */
  dragEnded: (cb: (ended: DragEnded) => void) => on<DragEnded>("drag-ended", (e) => cb(e.payload)),
  /** Drag `drag` (the page's number for it) was let go on another app, which may be
   *  minutes from having its files yet: the window takes other drops again. */
  dragLetGo: (cb: (drag: number | null) => void) => on<number | null>("drag-let-go", (e) => cb(e.payload)),
  /** A clip's file being dragged out was let go on another app while `making`
   *  of the drag's clips were still being made (clips.rs `drag_clip`). */
  dragMaking: (cb: (made: DragMaking) => void) => on<DragMaking>("drag-making", (e) => cb(e.payload)),
  /** How far a section downloading for edits is. */
  footageProgress: (cb: (fetching: Fetching) => void) => on<Fetching>("footage-progress", (e) => cb(e.payload)),
  /** Footage of VOD `vod_id` downloaded for edits, or for the player (`player`), or with `error`, not. */
  footage: (cb: (fetched: Fetched) => void) => on<Fetched>("footage", (e) => cb(e.payload)),
};

export type { UnlistenFn };

// A VOD's reads kept for the session (kept.ts), each let go when what it
// read changes: its transcript and captions as it's transcribed, its chat as
// it's fetched, all but its marks when it changes ("vod": its status, what's
// transcribed, its chat's), everything when its annotations are imported or
// it's removed, and every VOD's marks at a change to any mark here (made by
// mark id), an undo or a redo.
let watching = false;
function watchKept() {
  if (watching) return;
  watching = true;
  const isChat = (key: string) => key.startsWith("chat ");
  const isMarks = (key: string) => key === "marks";
  void events.vod((vod) => forget(vod.id, (key) => !isMarks(key)));
  void events.vodProgress((id) => forget(id, (key) => !isMarks(key) && !isChat(key)));
  void events.chatSaved((id) => forget(id, isChat));
  void events.annotationsImported((id) => forget(id));
  void events.vodRemoved((id) => forget(id));
  void events.restored(() => forget(null, isMarks));
}
// Watched from the start, so a change is let go of before what shows it
// (subscribed later) reads it again.
watchKept();
function keptRead<T>(vodId: number, key: string, read: () => Promise<T>): Promise<T> {
  watchKept();
  return kept(vodId, key, read);
}
/** A change to marks: every VOD's kept marks let go, before it and once it's made. */
function marking<T>(change: Promise<T>): Promise<T> {
  forget(null, (key) => key === "marks");
  return change.finally(() => forget(null, (key) => key === "marks"));
}

const thumbUrls = new Map<string, Promise<string>>();

/**
 * A blob URL for a VOD's local thumbnail. The bytes come over IPC rather than a
 * custom URL scheme, which WebKitGTK won't load into the dev server's http page.
 */
export function thumbUrl(name: string): Promise<string> {
  let url = thumbUrls.get(name);
  if (!url) {
    const type = { jpg: "image/jpeg", png: "image/png", webp: "image/webp", gif: "image/gif" }[
      name.split(".").pop() ?? ""
    ];
    url = invoke<ArrayBuffer>("thumbnail", { name }).then((bytes) => URL.createObjectURL(new Blob([bytes], { type })));
    url.catch(() => thumbUrls.delete(name));
    thumbUrls.set(name, url);
  }
  return url;
}

const emoteUrls = new Map<string, Promise<string>>();
/** The blob URLs already made, for showing an emote at once. */
const emoteUrlsReady = new Map<string, string>();

/** The blob URL for emote `url` if it's been fetched before. */
export const emoteUrlNow = (url: string): string | undefined => emoteUrlsReady.get(url);

/**
 * A blob URL for a chat emote, by its URL on the emote provider's CDN. The app
 * fetches each emote once and keeps it, so chat doesn't load images from the
 * CDNs directly; the browser sniffs the image type.
 */
export function emoteUrl(url: string): Promise<string> {
  let blob = emoteUrls.get(url);
  if (!blob) {
    blob = invoke<ArrayBuffer>("emote", { url }).then((bytes) => {
      const made = URL.createObjectURL(new Blob([bytes]));
      emoteUrlsReady.set(url, made);
      return made;
    });
    blob.catch(() => emoteUrls.delete(url));
    emoteUrls.set(url, blob);
  }
  return blob;
}
