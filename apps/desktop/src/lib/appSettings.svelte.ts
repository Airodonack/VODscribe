// The app's settings (crates/core `settings`), shared by the views that use
// them: loaded once, and saved whole on each change, so changing one setting
// never drops another.

import { api, type Settings } from "./api";
import { BROUGHT_OVER, broughtOver } from "./asks";
import { settingsWindow } from "./settingsWindow.svelte";
import { load as loadChoice, save as saveChoice } from "./stored";
import { toast } from "./toasts.svelte";

/** Some settings as they're to be, or how to work them out from the settings as they are. */
type Change = Partial<Settings> | ((now: Settings) => Partial<Settings>);

const changed = (now: Settings, change: Change): Settings => ({
  ...now,
  ...(typeof change === "function" ? change(now) : change),
});

class AppSettings {
  /** The settings as the page goes by them: as saved, with the changes on
   *  their way to be saved over them. */
  value = $state<Settings | null>(null);
  /** Why the settings couldn't be read, or the last change of them (or the
   *  last Reset) saved; null once it went through. */
  error = $state<string | null>(null);
  /** The settings as last read or saved. A change that can't be saved is
   *  undone in `value`: the app goes by the file, and so does the next launch. */
  #kept: Settings | null = null;
  /** The changes not saved yet, in the order made. */
  #waiting: Change[] = [];
  #loading: Promise<void> | null = null;
  // Saves go one after another, in the order made: each is sent on its own
  // thread, so two quick changes could otherwise land older-last, and the
  // next launch would miss the newer one.
  #saving: Promise<void> = Promise.resolve();
  /** Told once each save or reset has landed, with the settings as saved. */
  #saved = new Set<(saved: Settings) => void>();
  /** The toast that says `error`. */
  #errorShown = 0;

  /** Has `told` called once each save or reset has landed: the app reads
   *  the settings as saved from then on. */
  onSaved(told: (saved: Settings) => void) {
    this.#saved.add(told);
  }

  /** Shows the settings as kept, with the changes not saved yet over them. */
  #show() {
    this.value = this.#kept && this.#waiting.reduce(changed, this.#kept);
  }

  #landed(kept: Settings) {
    this.#kept = kept;
    this.#show();
    this.#worked();
    for (const told of this.#saved) told(kept);
  }

  #worked() {
    this.error = null;
    toast.drop(this.#errorShown);
  }

  /** Says `why` the settings couldn't be read or saved: in Settings while
   *  it's open (Settings.svelte), over which no toast shows, else in one. */
  #failed(why: string) {
    this.error = why;
    if (settingsWindow.open) return;
    const tryAgain = { label: "Try again", run: () => ((this.error = null), void this.load()) };
    this.#errorShown = toast.error(why, this.#kept ? undefined : tryAgain);
  }

  load(): Promise<void> {
    this.#loading ??= api.getSettings().then(
      (s) => {
        this.#kept = s;
        this.#show();
        this.#worked();
        this.#sayIfSetAside();
        void this.#bringOver();
      },
      (e) => {
        this.#loading = null;
        // Whoever needs them next asks again; the same reason isn't said each time.
        if (this.error !== String(e)) this.#failed(String(e));
      },
    );
    return this.#loading;
  }

  /** Settings that couldn't be read start over, the file kept (crates/core
   *  settings.rs `read`), and it's said once, as for a library
   *  (LibraryProblem.svelte). */
  #sayIfSetAside() {
    api.settingsSetAside().then(
      (name) =>
        name &&
        // One line, as toasts are: Open folder shows the old file (`name`).
        toast.errorInTurn("Your settings couldn't be read, so they're back to the defaults.", {
          label: "Open folder",
          run: () => void api.openDataDir().catch(() => {}),
        }),
      () => {},
    );
  }

  /** The notes stopped before they were settings (asks.ts), made so; each old
   *  key is marked once that's saved, so a later Reset brings the note back. */
  async #bringOver() {
    const old = broughtOver(loadChoice);
    if (!old) return;
    await this.update(old.change);
    if (!this.error) old.keys.forEach((key) => saveChoice(key, BROUGHT_OVER));
  }

  /** Puts every setting back as it starts, in turn with the saves: one asked
   *  for meanwhile is made after it, over the settings as they start. */
  reset(): Promise<void> {
    this.#saving = this.#saving.then(() =>
      api.resetSettings().then(
        (fresh) => this.#landed(fresh),
        (e) => this.#failed(String(e)),
      ),
    );
    return this.#saving;
  }

  /** Changes some settings and saves them all; one that can't be saved is
   *  undone, and said (`error`). A change can be worked out from the settings
   *  as they are (`now`): it's worked out again, as its turn comes, over
   *  whatever was saved before it, so it never undoes another one made
   *  meanwhile. */
  async update(change: Change) {
    await this.load();
    if (!this.#kept) return this.#failed(this.error ?? "");
    this.#waiting.push(change);
    this.#show();
    this.#saving = this.#saving.then(() => {
      const next = $state.snapshot(changed(this.#kept!, change)) as Settings;
      return api.setSettings(next).then(
        () => {
          this.#waiting.shift();
          this.#landed(next);
        },
        (e) => {
          this.#waiting.shift();
          this.#show();
          this.#failed(String(e));
        },
      );
    });
    await this.#saving;
  }
}

export const settings = new AppSettings();
