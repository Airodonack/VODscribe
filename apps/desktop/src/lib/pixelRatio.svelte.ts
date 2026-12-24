// How many of the screen's pixels each of the page's is, for what's drawn in
// them (canvases, and the captions over the player's picture). It changes as
// the window moves to a screen of another scale, and what was drawn is then
// drawn again, or it stays blurred: reading `now` in an effect does that.

const read = () => (typeof devicePixelRatio === "number" ? devicePixelRatio : 1);

class PixelRatio {
  now = $state(read());
  /** Told once the ratio is no longer the one it was made at. Kept here, or
   *  a web view may drop it before then. */
  #left: MediaQueryList | undefined;

  constructor() {
    this.#watch();
  }

  #watch() {
    if (typeof matchMedia !== "function") return;
    // (By WebKit's own name for it, which every web view knows; `resolution`
    // came to macOS's with 13. Within a little of it: a scale of 110% isn't
    // a whole number to compare by.)
    const near = (end: "min" | "max", ratio: number) => `(-webkit-${end}-device-pixel-ratio: ${ratio})`;
    this.#left = matchMedia(`${near("min", this.now - 0.01)} and ${near("max", this.now + 0.01)}`);
    this.#left.addEventListener("change", () => this.#changed(), { once: true });
  }

  #changed() {
    this.now = read();
    this.#watch();
  }
}

export const pixelRatio = new PixelRatio();
