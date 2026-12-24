// App updates: checked at launch and once a day, installed only when the user
// says so. Each update is signed; the updater refuses one that doesn't match
// the public key in tauri.conf.json (plugins.updater).

import { getCurrentWindow } from "@tauri-apps/api/window";
import { relaunch } from "@tauri-apps/plugin-process";
import { check, type Update } from "@tauri-apps/plugin-updater";
import { api } from "./api";
import { ask, tell } from "./ask";
import { os } from "./platform";

const DAY = 24 * 60 * 60 * 1000;

/** What a copy that never asks for updates (`asks`) says, one updated from elsewhere aside. */
export const CANNOT = "This copy can't update itself. New versions are at vodscribe.com.";

class Updates {
  /** The newer version, once a check finds one. */
  available = $state<Update | null>(null);
  checking = $state(false);
  installing = $state(false);
  /** Fraction downloaded while installing, or null while the size is unknown. */
  progress = $state<number | null>(null);
  error = $state<string | null>(null);
  /** What the last check from Settings found, when there's nothing to install. */
  status = $state<string | null>(null);
  /** Where this copy's updates come from, such as "the AUR", if its package turned the app's own off; else null. */
  from = $state<string | null>(null);
  /** Whether this copy asks for updates at all: not one built from source, nor one updated `from` elsewhere. */
  asks = $state(true);
  /** Whether a VOD is downloading or transcribing, which the restart interrupts (set by App). */
  busy = false;

  /** Checks now and daily. Development builds don't check. */
  start(): () => void {
    api.updatesFrom().then(
      (from) => (this.from = from),
      () => {},
    );
    api.selfUpdatable().then(
      (can) => (this.asks = can),
      () => {},
    );
    if (import.meta.env.DEV) return () => {};
    this.check(false);
    const timer = setInterval(() => this.check(false), DAY);
    return () => clearInterval(timer);
  }

  /** `manual` checks (from Settings) report their result; automatic ones fail quietly. */
  async check(manual: boolean) {
    if (this.checking || this.installing) return;
    this.checking = true;
    if (manual) {
      this.status = null;
      this.error = null;
    }
    try {
      // A copy that wasn't installed from a package has nothing to fetch: the
      // updater would only report that no file matches it. One whose package
      // turned the app's updates off never asks for any.
      if (!(await api.selfUpdatable())) {
        if (manual) this.status = CANNOT;
        return;
      }
      this.available = await check();
      // What an earlier check said no longer holds.
      this.error = null;
      if (this.available) this.status = null;
      else if (manual) this.status = "VODscribe is up to date.";
    } catch (e) {
      if (manual) this.error = `Couldn't check for updates: ${e}`;
    } finally {
      this.checking = false;
    }
  }

  /** Downloads, checks and installs the update, then restarts into it. */
  async install() {
    const update = this.available;
    if (!update || this.installing) return;
    if (
      this.busy &&
      !(await ask(
        "VODscribe restarts to update. The VOD in progress carries on from where it was after the restart.",
        "Restart and update",
        "Not now",
      ))
    )
      return;
    this.installing = true;
    this.error = null;
    this.progress = null;
    let total = 0;
    let done = 0;
    try {
      await update.downloadAndInstall((e) => {
        if (e.event === "Started") total = e.data.contentLength ?? 0;
        else if (e.event === "Progress") {
          done += e.data.chunkLength;
          this.progress = total ? done / total : null;
        }
      });
      // Windows has already closed the app to run the installer by now.
      await relaunch();
    } catch (e) {
      const why = `The update couldn't be installed (${e}). You can download it from vodscribe.com instead.`;
      const main = getCurrentWindow();
      // On Windows the updater hides the window and gives up the lock that
      // keeps a second copy from starting, then starts the installer. If that
      // can't start, the app is still here without either: it starts again.
      // (On a Mac a window in the Dock isn't visible either.)
      if (os === "windows" && !(await main.isVisible())) {
        await main.show();
        await tell(why, "Restart VODscribe");
        await relaunch();
        return;
      }
      this.error = why;
      this.installing = false;
    }
  }
}

export const updates = new Updates();
