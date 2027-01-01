// A site's player's seeks (theirSeeks.ts), with the clock in the test's hands.
// node --test apps/desktop/src/lib/theirSeeks.test.mjs
import assert from "node:assert/strict";
import { beforeEach, mock, test } from "node:test";
import { TheirSeeks } from "./theirSeeks.ts";

let now = 0;
mock.method(performance, "now", () => now);
beforeEach(() => (now = 100_000));
const settle = () => new Promise((r) => setTimeout(r, 0));

test("a seek to the start just after resuming, from well into the VOD, is nobody's", () => {
  const seeks = new TheirSeeks(600);
  seeks.resumed();
  now += 500;
  assert.equal(seeks.spurious(0, 300), true);
  assert.equal(seeks.spurious(120, 300), false, "elsewhere than the start");
  assert.equal(seeks.spurious(0, 1), false, "from the start itself");
  assert.equal(seeks.spurious(0, 599), false, "played again from the VOD's end");
  now += 2000;
  assert.equal(seeks.spurious(0, 300), false, "long after it resumed");
});

test("a seek to the start the app's controls asked for is passed on", () => {
  const seeks = new TheirSeeks(600);
  seeks.asked();
  seeks.resumed();
  now += 500;
  assert.equal(seeks.spurious(0, 300), false);
});

test("of a VOD of unknown length, a seek to the start is judged without its end", () => {
  const seeks = new TheirSeeks(null);
  seeks.resumed();
  assert.equal(seeks.spurious(0, 599), true);
});

test("a seek asked for is out until the app's player answers it", async () => {
  const seeks = new TheirSeeks(600);
  assert.equal(seeks.settled(), -Infinity, "none asked");
  seeks.asked();
  assert.equal(seeks.settled(), null);
  seeks.passedOn(Promise.resolve());
  assert.equal(seeks.settled(), null, "not answered yet");
  now += 40;
  await settle();
  assert.equal(seeks.settled(), now);
  // One their player makes by itself later isn't the one asked for.
  const answered = now;
  now += 1000;
  seeks.passedOn(Promise.resolve());
  await settle();
  assert.equal(seeks.settled(), answered);
});

test("only the latest seek's answer counts, and one that failed ends the wait", async () => {
  const seeks = new TheirSeeks(600);
  /** @type {(value?: unknown) => void} */
  let first = () => {};
  /** @type {(reason?: unknown) => void} */
  let second = () => {};
  seeks.asked();
  seeks.passedOn(new Promise((resolve) => (first = resolve)));
  seeks.passedOn(new Promise((_, reject) => (second = reject)));
  first();
  await settle();
  assert.equal(seeks.settled(), null, "the later one is out still");
  second(new Error("refused"));
  await settle();
  assert.equal(seeks.settled(), -Infinity);
});
