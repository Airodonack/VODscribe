// The app's colors (Settings → Appearance): the system's light or dark, or
// always one of them. Dark colors are keyed to data-theme on <html> (app.css).
// On Windows and macOS the window's title bar follows too. Not on Linux: the
// desktop theme draws it, and there resetting the window's theme ("system")
// turns off GTK's dark preference, which WebKitGTK's own light or dark (what
// System follows) comes from, so a dark desktop would show light.

import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { ThemeChoice } from "./api";
import { DEMO } from "./demo";
import { os } from "./platform";

class Theme {
  /** Whether the app shows its dark colors now, for what draws its own (the minimap). */
  dark = $state(false);
  #choice: ThemeChoice = "system";
  /** The color behind the page (`#paintBehind`); null as lib.rs chose it, by the system's theme. */
  #behind: string | null = null;
  #system = typeof window === "undefined" ? null : window.matchMedia("(prefers-color-scheme: dark)");

  constructor() {
    this.#system?.addEventListener("change", () => this.#changed());
    this.#update();
  }

  apply(choice: ThemeChoice) {
    this.#choice = choice;
    const root = document.documentElement;
    if (choice === "system") delete root.dataset.theme;
    else root.dataset.theme = choice;
    // The website's demo has no window of its own to theme.
    if (!DEMO && os !== "linux")
      getCurrentWindow()
        .setTheme(choice === "system" ? null : choice)
        .catch(() => {});
    this.#changed();
  }

  #changed() {
    this.#update();
    if (!DEMO) this.#paintBehind().catch(() => {});
  }

  #update() {
    this.dark = this.#choice === "dark" || (this.#choice === "system" && !!this.#system?.matches);
  }

  /** Gives what's behind the page its color (--bg in app.css): it shows at
   *  the window's edge as it's made larger, before the page is drawn there. */
  async #paintBehind() {
    const color = this.dark ? "#141413" : "#f4f4f2";
    if (color === this.#behind) return;
    this.#behind = color;
    if (os === "linux") {
      // Its web view has a color of its own, over the window's; clear where a
      // site's player's picture may be under the page (lib.rs).
      if (await invoke<boolean>("embed_takeover")) return;
      await getCurrentWebview().setBackgroundColor(color);
    }
    await getCurrentWindow().setBackgroundColor(color);
  }
}

export const theme = new Theme();
