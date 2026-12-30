// What every player remembers, the same in all of them: the volume, the
// speed, and whether captions show. A VOD's and an edit's player read and
// change one copy, kept on this computer (stored.ts). And the volume that
// unmuting comes back to, the same in all of them too.

import { load, save } from "./stored";

const VOLUME = "vodscribe.volume";
const LEVEL = "vodscribe.volumeLevel";
const SPEED = "vodscribe.speed";
const CAPTIONS = "vodscribe.captions";

/** How long the volume slider stands at a level that's left there, not passed
 *  on the way to another, in milliseconds: an arrow key moves it a step a press. */
const STOOD = 1000;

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
  /** The last volume above 0 the slider was moved from, or full. */
  #level = kept(LEVEL, 0, 1) || 1;
  /** When the slider was last let go; null while it's dragged. */
  #letGo: number | null = -Infinity;

  /** The volume last set (0 to 1), or null if none was. */
  volume(): number | null {
    return this.#volume;
  }

  setVolume(volume: number) {
    this.#volume = volume;
    save(VOLUME, String(volume));
  }

  /** The volume slider moved to `volume`, a step of the way: `sound` is set to
   *  it. What `toggleMute` comes back to is the volume it's moved from, if above
   *  0 and it stood there a moment (`STOOD`): on the way down to 0 a drag passes
   *  every level, and so do the arrow keys, which let go at each, and it's the
   *  one before them that's wanted back. The player's volume, which a site's
   *  own controls may have changed since it was set here: it may say late that
   *  it's at a level on the way (embed.ts), but not a moment after. */
  slide(sound: Sound, volume: number) {
    const from = sound.get();
    if (from && this.#letGo !== null && Date.now() - this.#letGo >= STOOD) {
      this.#level = from;
      save(LEVEL, String(this.#level));
    }
    this.#letGo = null;
    sound.set(volume);
  }

  /** The volume slider let go, or moved a step by an arrow key. */
  slideEnd() {
    this.#letGo = Date.now();
  }

  /** Mutes or unmutes `sound`. With its volume at 0 there's nothing to unmute
   *  to, whether the player calls that muted or not (a site's doesn't, nor
   *  the web view's after a restart): back to the volume last set, where a
   *  site's own controls took it to 0, or else the level the slider was moved
   *  from (`slide`). */
  toggleMute(sound: Sound) {
    if (sound.get() === 0) sound.set(this.#volume || this.#level);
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
