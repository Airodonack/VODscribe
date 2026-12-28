// The OS layer's pictures (os.mjs), on made-up screens.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { test } from "node:test";

import { ffmpeg } from "./fixtures.mjs";
import { crop } from "./os.mjs";

test("a window is cut from the screen, as much of it as is on it", () => {
  const args = ["-f", "lavfi", "-i", "testsrc2=size=64x48", "-frames:v", "1", "-f", "image2pipe", "-c:v", "png", "-"];
  const screen = execFileSync(ffmpeg(), ["-loglevel", "error", ...args]);
  const size = (x, y, w, h) => {
    const png = crop(screen, { x, y, w, h });
    return [png.readUInt32BE(16), png.readUInt32BE(20)];
  };
  assert.deepEqual(size(8, 4, 20, 10), [20, 10]);
  // Larger than the screen, as on GitHub's Windows runners; past its right and bottom; past its left and top.
  assert.deepEqual(size(0, 0, 70, 50), [64, 48]);
  assert.deepEqual(size(40, 30, 70, 50), [24, 18]);
  assert.deepEqual(size(-10, -8, 30, 20), [20, 12]);
  assert.throws(() => size(70, 0, 10, 10), /nothing of .* is on the screen/);
  assert.throws(() => size(undefined, 0, 10, 10), /a bad rectangle/);
});
