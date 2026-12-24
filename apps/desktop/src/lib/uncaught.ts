// What went wrong on the page with nothing there to catch it, to the app's
// log (page.rs `page_error`): a release has no way to its page's console.

import { invoke } from "@tauri-apps/api/core";

/** How many are sent: one that comes back with every frame, its words
 *  changing, doesn't fill the log. */
const MOST = 50;

/** `thrown` as text: what it says, then where it came from. */
function told(thrown: unknown): string {
  const said = String(thrown);
  const stack = thrown instanceof Error ? (thrown.stack ?? "") : "";
  // WebKit's stack is without the message; Chromium's begins with it.
  return stack.startsWith(said) ? stack : [said, stack].filter(Boolean).join("\n");
}

/** Sends what `on` (the window) hears nothing caught, each once. */
export function logUncaught(on: Window) {
  const sent = new Set<string>();
  const send = (thrown: unknown) => {
    const error = told(thrown);
    if (sent.has(error) || sent.size >= MOST) return;
    sent.add(error);
    // Unsent, it's in the page's console still.
    void invoke("page_error", { error }).catch(() => {});
  };
  on.addEventListener("error", (e) => send(e.error ?? e.message));
  on.addEventListener("unhandledrejection", (e) => send(e.reason));
}
