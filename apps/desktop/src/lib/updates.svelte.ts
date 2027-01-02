// App updates: checked at launch and once a day, and downloaded then; offered
// once they're here, and installed only when the user says so. Each update is
// signed; the updater refuses one that doesn't match the public key in
// tauri.conf.json (plugins.updater), once downloaded and again as it installs.
// It holds the download in memory, so one not installed is fetched again by
// the next start.

import { getCurrentWindow } from "@tauri-apps/api/window";
import { relaunch } from "@tauri-apps/plugin-process";
import { check, type Update } from "@tauri-apps/plugin-updater";
import { api, type Job } from "./api";
import { ask, tell } from "./ask";
import { os } from "./platform";

const MINUTE = 60 * 1000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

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

/** Lets go of `update`, and of its download, which the updater holds till told. */
function free(update: Update) {
  update.close().catch(() => {});
}

class Updates {
  /** The newer version, downloaded and ready to install. */
  ready = $state<Update | null>(null);
  checking = $state(false);
  /** The version being downloaded. One ready from before can still be installed meanwhile. */
  downloading = $state<string | null>(null);
  /** Fraction downloaded, or null while the size is unknown. */
  progress = $state<number | null>(null);
  installing = $state(false);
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

  /** Checks now and daily, and an hour after one of those fails, once: this
   *  computer may just not have been online yet. Development builds don't check. */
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
    let stopped = false;
    let again: ReturnType<typeof setTimeout> | undefined;
    const look = async () => {
      clearTimeout(again);
      if (!(await this.check(false)) && !stopped) again = setTimeout(() => this.check(false), HOUR);
    };
    void look();
    const timer = setInterval(look, DAY);
    return () => {
      stopped = true;
      clearTimeout(again);
      clearInterval(timer);
    };
  }

  /** Looks for a newer version and downloads it. `manual` checks (from
   *  Settings) report how it went; automatic ones fail quietly. False if it failed. */
  async check(manual: boolean): Promise<boolean> {
    if (this.checking || this.downloading || this.installing) return true;
    this.checking = true;
    if (manual) {
      this.status = null;
      this.error = null;
    }
    let found: Update | null;
    try {
      // A copy that wasn't installed from a package has nothing to fetch: the
      // updater would only report that no file matches it. One whose package
      // turned the app's updates off never asks for any.
      if (!(await api.selfUpdatable())) {
        if (manual) this.status = CANNOT;
        return true;
      }
      // (The updater itself waits forever for a server that stops answering.)
      found = await check({ timeout: MINUTE });
    } catch (e) {
      if (manual) this.error = `Couldn't check for updates: ${e}`;
      return false;
    } finally {
      this.checking = false;
    }
    // What an earlier check said no longer holds.
    this.error = null;
    if (found) this.status = null;
    else if (manual) this.status = "VODscribe is up to date.";
    if (found && found.version === this.ready?.version) {
      free(found);
      return true;
    }
    if (found && !(await this.#download(found, manual))) return false;
    // None is out: one ready from before was taken back.
    this.#hold(found);
    return true;
  }

  /** Downloads `update`, which the updater then checks. False if that failed. */
  async #download(update: Update, manual: boolean): Promise<boolean> {
    this.downloading = update.version;
    this.progress = null;
    let total = 0;
    let done = 0;
    try {
      await update.download(
        (e) => {
          if (e.event === "Started") total = e.data.contentLength ?? 0;
          else if (e.event === "Progress") {
            done += e.data.chunkLength;
            this.progress = total ? done / total : null;
          }
        },
        // Over by the next check, which a connection that went dead would else put off for good.
        { timeout: HOUR },
      );
      return true;
    } catch (e) {
      free(update);
      if (manual)
        this.error = `The update couldn't be downloaded (${e}). You can download it from vodscribe.com instead.`;
      return false;
    } finally {
      this.downloading = null;
    }
  }

  /** Has `update` ready in place of the one before, unless that's being installed. */
  #hold(update: Update | null) {
    const dropped = this.installing ? update : this.ready;
    if (!this.installing) this.ready = update;
    if (dropped) free(dropped);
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
    else if (videos.length || running("addon") || running("model") || running("deno") || running("newer"))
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

  /** Whether to restart now: asked, if that interrupts anything. */
  async #mayRestart(): Promise<boolean> {
    const said = await this.#interrupts();
    if (!said.length) return true;
    return ask(`VODscribe restarts to update. ${said.join(" ")}`, "Restart and update", "Not now");
  }

  /** Installs the update that's ready, then restarts into it. Told not now, or failing, it stays ready. */
  async install() {
    if (!this.ready || this.installing || this.#asking) return;
    this.#asking = true;
    const may = await this.#mayRestart().finally(() => (this.#asking = false));
    // (A newer one may have taken its place while that was asked.)
    const update = this.ready;
    if (!may || !update) return;
    this.installing = true;
    this.error = null;
    try {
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
