// What every player remembers, the same in all of them: the volume, the
// speed, and whether captions show. A VOD's and an edit's player read and
// change one copy, kept on this computer (stored.ts). And the volume that
// unmuting comes back to, the same in all of them too.

import { load, save } from "./stored";

const VOLUME = "vodscribe.volume";
const LEVEL = "vodscribe.volumeLevel";
const SPEED = "vodscribe.speed";
const CAPTIONS = "vodscribe.captions";

/** The number kept under `key`, if it's one between `least` and `most`. */
function kept(key: string, least: number, most: number): number | null {
  const saved = load(key);
  const n = Number(saved);
  return saved !== null && n >= least && n <= most ? n : null;
}

/** A player's sound, or what one will start with (Player.svelte). */
type Sound = { get(): number; muted(): boolean; set(volume: number): void; setMuted(muted: boolean): void };

class PlayerPrefs {
  captions = $state(load(CAPTIONS) !== "false");
  #volume = $state(kept(VOLUME, 0, 1));
  #speed = $state(kept(SPEED, 0.25, 4));
  /** The last volume above 0 the slider was left at; before it's been moved, the volume kept, or full. */
  #level = kept(LEVEL, 0, 1) || this.#volume || 1;
  /** Where the slider was last dragged to. */
  #slid = 0;

  /** The volume last set (0 to 1), or null if none was. */
  volume(): number | null {
    return this.#volume;
  }

  setVolume(volume: number) {
    this.#volume = volume;
    save(VOLUME, String(volume));
  }

  /** The volume slider dragged to `volume`, a step of the way: `sound` is set to it. */
  slide(sound: Sound, volume: number) {
    this.#slid = volume;
    sound.set(volume);
  }

  /** The volume slider let go: what `toggleMute` comes back to is where it was
   *  dragged to, if above 0. Not each step (`slide`): a drag down to 0 passes
   *  every level, and it's the one before it that's wanted back. Nor what the
   *  slider shows by now: a site's player may say only then that it's at a
   *  level on the way (embed.ts), and the slider shows what the player says. */
  slideEnd() {
    if (this.#slid <= 0) return;
    this.#level = this.#slid;
    save(LEVEL, String(this.#slid));
  }

  /** Mutes or unmutes `sound`. With its volume at 0 there's nothing to unmute
   *  to, whether the player calls that muted or not (a site's doesn't, nor
   *  the web view's after a restart): back to the level it was left at before. */
  toggleMute(sound: Sound) {
    if (sound.get() === 0) sound.set(this.#level);
    else sound.setMuted(!sound.muted());
  }

  /** The speed last set, or null if none was. */
  speed(): number | null {
    return this.#speed;
  }

  setSpeed(speed: number) {
    this.#speed = speed;
    save(SPEED, String(speed));
  }

  toggleCaptions() {
    this.captions = !this.captions;
    save(CAPTIONS, String(this.captions));
  }
}

export const prefs = new PlayerPrefs();
