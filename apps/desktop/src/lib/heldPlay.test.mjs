// A Play that waits until a site's player has loaded (heldPlay.ts).
// node --test apps/desktop/src/lib/heldPlay.test.mjs
import assert from "node:assert/strict";
import { test } from "node:test";
import { HeldPlay, LOADS_MS } from "./heldPlay.ts";

/** A held play, and how often the player was told to play. @param {boolean} waits */
function held(waits) {
  const told = { times: 0 };
  return { play: new HeldPlay(() => told.times++, waits), told };
}

test("a Play goes to a player that has loaded at once", () => {
  const { play, told } = held(false);
  play.play();
  assert.equal(told.times, 1);
});

test("a Play waits till the player says it's where it starts, and is told once", () => {
  const { play, told } = held(true);
  play.play();
  play.ready();
  play.heardAt(0);
  assert.equal(told.times, 0, "0 is said before it has loaded");
  play.heardAt(0.01);
  play.heardAt(0.8);
  assert.equal(told.times, 1);
  play.play();
  assert.equal(told.times, 2, "loaded: at once");
});

test("a Play paused while it waits isn't told, and one not asked neither", () => {
  const { play, told } = held(true);
  play.play();
  play.pause();
  play.heardAt(25);
  assert.equal(told.times, 0);
  const other = held(true);
  other.play.heardAt(25);
  assert.equal(other.told.times, 0);
});

test("a player that never says its place is told to play after a while from its ready", (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const { play, told } = held(true);
  play.play();
  t.mock.timers.tick(LOADS_MS * 2);
  assert.equal(told.times, 0, "not ready yet: it takes no command");
  play.ready();
  t.mock.timers.tick(LOADS_MS - 1);
  assert.equal(told.times, 0);
  t.mock.timers.tick(1);
  assert.equal(told.times, 1);
});

test("a player closed, or loaded again, isn't told a Play held before", (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const { play, told } = held(true);
  play.play();
  play.ready();
  play.stop();
  t.mock.timers.tick(LOADS_MS);
  assert.equal(told.times, 0);
  play.play();
  play.reloaded(true);
  play.heardAt(25);
  assert.equal(told.times, 0);
  assert.equal(play.waits, false);
});
