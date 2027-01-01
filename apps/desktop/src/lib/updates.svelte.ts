// App updates: checked at launch and once a day, installed only when the user
// says so. Each update is signed; the updater refuses one that doesn't match
// the public key in tauri.conf.json (plugins.updater).

import { getCurrentWindow } from "@tauri-apps/api/window";
import { relaunch } from "@tauri-apps/plugin-process";
import { check, type Update } from "@tauri-apps/plugin-updater";
import { api, type Job } from "./api";
import { ask, tell } from "./ask";
import { os } from "./platform";

const DAY = 24 * 60 * 60 * 1000;

/** What a copy that never asks for updates (`asks`) says, one updated from elsewhere aside. */
export const CANNOT = "This copy can't update itself. New versions are at vodscribe.com.";

/** `list`; none if it fails or takes over three seconds: an update may be the
 *  way out of what holds the app up. */
async function soon<T>(list: Promise<T[]>): Promise<T[]> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<T[]>((resolve) => {
    timer = setTimeout(() => resolve([]), 3000);
  });
  return Promise.race([list.catch(() => []), late]).finally(() => clearTimeout(timer));
}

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
  /** Whether `install` is finding out what it interrupts, or asking. */
  #asking = false;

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

  /** What becomes of the work a restart would interrupt now, a sentence for
   *  each kind; empty with none known of. What waits its turn loses nothing, nor does a
   *  removed VOD being erased. */
  async #interrupts(): Promise<string[]> {
    const [jobs, videos, setup] = await Promise.all([
      soon(api.listJobs()),
      soon(api.videoDownloads()),
      soon(api.setupStatus().then((s) => [s.running])),
    ]);
    const running = (kind: Job["kind"]) => jobs.filter((j) => j.kind === kind && j.running).length;
    const said = [];
    if (this.busy) said.push("The VOD in progress carries on from where it was after the restart.");
    else if (videos.length || running("addon") || running("model") || running("deno"))
      said.push("The download in progress carries on from where it was after the restart.");
    // (Deno alone downloads behind the library, where there's no Download to press.)
    if (setup.includes(true) && !running("deno")) said.push("Setting up stops, and Download starts it again.");
    if (running("edit")) said.push("The edit being rendered starts over.");
    if (running("clip")) said.push("The clip being made starts over.");
    // Its drop is over for the app it comes from, so nothing gives it again.
    const files = running("receive");
    if (files === 1) said.push("The file being received has to be dropped again.");
    else if (files) said.push("The files being received have to be dropped again.");
    return said;
  }

  /** What a restart now interrupts, as the user agreed to it: asked, if
   *  there's more than `agreed` to already. Null if they'd rather not. */
  async #mayRestart(agreed: string[] = []): Promise<string[] | null> {
    const said = await this.#interrupts();
    if (said.every((one) => agreed.includes(one))) return agreed;
    const may = await ask(`VODscribe restarts to update. ${said.join(" ")}`, "Restart and update", "Not now");
    return may ? said : null;
  }

  /** Downloads, checks and installs the update, then restarts into it. */
  async install() {
    const update = this.available;
    if (!update || this.installing || this.#asking) return;
    this.#asking = true;
    const agreed = await this.#mayRestart().finally(() => (this.#asking = false));
    if (!agreed) return;
    this.installing = true;
    this.error = null;
    this.progress = null;
    let total = 0;
    let done = 0;
    try {
      await update.download((e) => {
        if (e.event === "Started") total = e.data.contentLength ?? 0;
        else if (e.event === "Progress") {
          done += e.data.chunkLength;
          this.progress = total ? done / total : null;
        }
      });
      // It may have taken minutes, and work begun meanwhile is interrupted too.
      if (!(await this.#mayRestart(agreed))) {
        this.installing = false;
        return;
      }
      await update.install();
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
