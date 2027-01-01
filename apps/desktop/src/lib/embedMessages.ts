// What a site's frame and the page say to each other where the app takes a
// site's picture into its own player: the script in the frame
// (embed_shim.js) and the page's end of it (embedBridge.ts) are both checked
// against these types. `pnpm check` checks the script, which is plain
// JavaScript and can only import types, by src-tauri/tsconfig.json.

/** The name a site's frame gets when its player is to play by itself, and
 *  its URL's fragment when it's loaded again to: the script in the frame
 *  then leaves it alone. */
export const PLAIN = "vodscribe-plain";

/** What the site's player did to its media element, for the app's player to follow. */
export type MediaMessage = { kind: "media" } & (
  | { event: "play" | "pause"; time: number }
  | { event: "seek"; time: number; paused: boolean }
  | { event: "volume"; volume: number; muted: boolean }
  | { event: "rate"; rate: number }
);

/** What the site's player appended to one of its buffers. */
export interface AppendMessage {
  kind: "append";
  /** The buffer, and its type. */
  id: number;
  type: string;
  size: number;
  /** Whether an init segment is in it. */
  init: boolean;
  /** The VOD times (seconds) its media holds. */
  ranges: [number, number][];
  /** Whether it ends on a whole box or block. */
  complete: boolean;
  bytes: ArrayBuffer;
}

/** What the script in the frame tells the page. */
export type FromFrame =
  /** It runs, and waits to be told the VOD (`ToFrame`). */
  | { kind: "loaded"; url: string }
  /** It leaves the site's player alone (`PLAIN`). */
  | { kind: "plain" }
  /** The colour scheme of the site's document. */
  | { kind: "scheme"; scheme: string }
  | MediaMessage
  | AppendMessage
  /** An append it couldn't read all of. */
  | { kind: "error"; id: number; message: string }
  /** An ad's source, handed to the site's own element. */
  | { kind: "ad"; phase: "handed"; source: number }
  /** A source whose length isn't the VOD's. */
  | { kind: "mismatch"; source: number; duration: number; vod: number }
  /** How far up from the bottom the site's controls reach (CSS pixels; 0: hidden). */
  | { kind: "controls"; cover: number };

/** What the page tells the script in the frame, one at a time. */
export interface ToFrame {
  /** The VOD's length (seconds; 0: not known). */
  vodscribeVod?: { duration: number };
  /** Where the app's player is, and whether its picture moves. */
  vodscribeClock?: { time: number; playing: boolean };
  /** Whether an ad shows. */
  vodscribeAd?: boolean;
}

/** How a `FromFrame` is posted, with the site it's from. */
export interface Posted {
  vodscribeShim: FromFrame & { site: "youtube" | "twitch" };
}

/** What the script in the frame says in the message `data`, or null if it's
 *  another of the site's. Known by its name alone: the site could post the
 *  same, so its fields are the site's word. */
export const fromFrame = (data: unknown): FromFrame | null => (data as Partial<Posted> | null)?.vodscribeShim ?? null;

/** Tells the script in `frame` (at `origin`). */
export const tellFrame = (frame: HTMLIFrameElement, origin: string, message: ToFrame) =>
  frame.contentWindow?.postMessage(message, origin);
