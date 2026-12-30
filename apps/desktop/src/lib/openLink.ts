// Opens a link outside VODscribe, in the browser, and says so where it
// can't: a Linux may have nothing here to open one with (no xdg-utils), and
// the click then did nothing at all.

import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { openUrl } from "@tauri-apps/plugin-opener";
import { toast } from "./toasts.svelte";

/** Opens `url`; refused with what to say when it can't be: the address, to go to by hand. */
export const openOutside = (url: string): Promise<void> =>
  openUrl(url).catch((e) => {
    console.error(`couldn't open ${url}:`, e);
    throw `Couldn't open ${url}`;
  });

/** Opens `url`, as a click on it asks; what goes wrong, as a toast, with the link to copy. */
export const openLink = (url: string): Promise<void> =>
  openOutside(url).catch((e) => {
    toast.error(String(e), { label: "Copy link", run: () => void copyLink(url) });
  });

const copyLink = (url: string) =>
  writeText(url).then(
    () => toast.show("Link copied"),
    () => toast.show("Couldn't copy the link"),
  );
