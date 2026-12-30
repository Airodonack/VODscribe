// Something a button asks the app to do that can be refused or fail, for the
// page to say so beside that button: Settings' Repair, deletions and Open
// folder.

export class Attempt {
  /** Under way: the button says so. */
  running = $state(false);
  /** Why the last one didn't work; null once another begins. */
  error = $state<string | null>(null);
  #act: () => Promise<unknown>;

  constructor(act: () => Promise<unknown>) {
    this.#act = act;
  }

  /** Does it: whether it worked. */
  async run(): Promise<boolean> {
    this.running = true;
    this.error = null;
    try {
      await this.#act();
      return true;
    } catch (e) {
      this.error = String(e);
      return false;
    } finally {
      this.running = false;
    }
  }
}
