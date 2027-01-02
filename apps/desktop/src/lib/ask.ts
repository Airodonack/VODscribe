// Asking before something that can't be undone. The dialog plugin replaces
// window.confirm with an async version whose Promise `if` reads as yes, so
// asking that way never stopped anything: ask with the plugin's dialog, and
// await the answer. A dialog that fails to show counts as no.

import { confirm, message } from "@tauri-apps/plugin-dialog";

/** Each box's title. Left out, it's the app's name as its package has it, which on Linux is "vodscribe". */
const title = "VODscribe";

/** The box's picture: a warning where something can't be undone; "info" where nothing is lost. */
type Kind = "warning" | "info";

/** Asks `message`, with `ok` and `cancel` as the buttons; true if `ok` was chosen. */
export function ask(message: string, ok: string, cancel = "Cancel", kind: Kind = "warning"): Promise<boolean> {
  return confirm(message, { title, kind, okLabel: ok, cancelLabel: cancel }).catch((e) => {
    console.error("couldn't ask", e);
    return false;
  });
}

/** Says `text`, with `ok` as its only button; done once it's closed, or if it fails to show. */
export async function tell(text: string, ok: string): Promise<void> {
  await message(text, { title, kind: "error", buttons: { ok } }).catch((e) => console.error("couldn't say", e));
}

/** Asks `text` with three buttons, `yes`, `no` and `cancel`: the label of `yes` or `no` if one was
 *  chosen, else null (`cancel`, Escape, or a dialog that fails to show). */
export async function choose(
  text: string,
  yes: string,
  no: string,
  cancel: string,
  kind: Kind = "warning",
): Promise<string | null> {
  try {
    const answer = await message(text, { title, kind, buttons: { yes, no, cancel } });
    return answer === yes || answer === no ? answer : null;
  } catch (e) {
    console.error("couldn't ask", e);
    return null;
  }
}
