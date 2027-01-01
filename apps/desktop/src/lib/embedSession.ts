// The page's side of a session of embed.rs: what a site's player appends to
// its buffers while a VOD is open, sent on to the app's player.

import { invoke } from "@tauri-apps/api/core";
import type { AppendMessage } from "./embedMessages";
import { report } from "./embedReport";

/** Appends waiting to reach the app at most: past it, it can't keep up. */
export const MOST_PENDING = 400;

/** Opens the app's player on VOD `vodId` at `at`, waiting for what's
 *  appended. `failed` is told why it can't go on, if it can't. */
export function openSession(vodId: number, at: number, failed: (reason: string) => void) {
  // Goes with each append and the close.
  let token: number | null = null;
  let closed = false;
  const opened = invoke<number>("embed_open", { vodId, at }).then(
    (t) => void (token = t),
    (e) => {
      console.warn("embed_open", e);
      failed("the app's player didn't open");
    },
  );
  // Appends go one at a time, in the order they came: each follows on from
  // the last. Too many waiting, and the app can't keep up: their player alone.
  let appends: Promise<unknown> = opened;
  let pending = 0;
  return {
    /** Done once it's open, or has failed to. */
    opened,
    append(m: AppendMessage) {
      if (++pending > MOST_PENDING) return failed("appends piling up");
      appends = appends.then(() => {
        pending--;
        if (closed || token === null) return;
        return invoke("embed_append", m.bytes, {
          headers: {
            "x-session": String(token),
            "x-buffer": String(m.id ?? 0),
            "x-type": m.type ?? "",
            "x-init": m.init ? "1" : "0",
            "x-ranges": JSON.stringify(m.ranges ?? []),
            "x-complete": m.complete ? "1" : "0",
          },
        }).catch((e) => {
          console.warn("embed_append", e);
          report({ kind: "appendError", message: String(e) });
        });
      });
    },
    /** Ends it. Only this one: a later VOD's is left be. */
    close() {
      closed = true;
      void opened.then(() => token !== null && invoke("embed_close", { token }));
    },
  };
}
