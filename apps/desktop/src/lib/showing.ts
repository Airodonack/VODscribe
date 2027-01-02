// Clips' and edits' files being shown in their folders. On a disk that takes
// no hard links (an exFAT one) the file is copied first, under the name it's
// handed out by (src-tauri clips.rs `shown`), which takes minutes for a long
// one: what asked for it says "Copying…" meanwhile, and does nothing more
// when pressed again.

import { SvelteSet } from "svelte/reactivity";

/** How long it takes, in ms, before it's said to be copying: sooner, the folder's open. */
export const COPYING_AFTER = 500;

const asked = new Set<number>();
const slow = new SvelteSet<number>();

/** Whether clip or edit `id`'s file is being copied, to be shown in its folder. */
export const copying = (id: number) => slow.has(id);

/** Shows clip or edit `id`'s file in its folder, as `show` asks the app to, unless that's under way. */
export async function showing(id: number, show: () => Promise<void>): Promise<void> {
  if (asked.has(id)) return;
  asked.add(id);
  const timer = setTimeout(() => slow.add(id), COPYING_AFTER);
  try {
    await show();
  } finally {
    clearTimeout(timer);
    asked.delete(id);
    slow.delete(id);
  }
}
