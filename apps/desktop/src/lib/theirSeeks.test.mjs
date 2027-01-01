// A site's player's seeks (theirSeeks.ts), with the clock in the test's hands.
// node --test apps/desktop/src/lib/theirSeeks.test.mjs
import assert from "node:assert/strict";
import { beforeEach, mock, test } from "node:test";
import { loadStoresWithShell } from "./shellFake.mjs";

loadStoresWithShell();
const { PlayerReading } = await import("./playerReading.svelte.ts");
const { TheirSeeks } = await import("./theirSeeks.ts");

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

/** What the controls show of a VOD whose frame on screen is at 10 s, sought
 *  to 200 s by them, as their player's clock says at once. @param {boolean} playing */
function sought(playing) {
  const seeks = new TheirSeeks(600);
  const reading = new PlayerReading(0);
  const at = { time: 10, shown: 10 };
  const read = () =>
    reading.read({
      time: () => at.time,
      shown: () => at.shown,
      fps: () => 60,
      playing: () => playing,
      settled: () => seeks.settled(),
    });
  read();
  reading.at(200);
  at.time = 200;
  seeks.asked();
  read();
  assert.equal(reading.actual, 200, "the time asked for, while the seek is out");
  return { seeks, reading, at, read };
}

for (const playing of [false, true])
  test(`a seek their player never makes lets the time go back to the picture's, ${playing ? "playing" : "paused"}`, () => {
    const { reading, read } = sought(playing);
    now += 14_000;
    read();
    assert.equal(reading.actual, 200, "it may come yet");
    now += 2_000;
    read();
    assert.equal(reading.actual, 10);
  });

test("an answer after the seek was given up on moves nothing till its frame shows", async () => {
  const { seeks, reading, at, read } = sought(false);
  now += 16_000;
  read();
  seeks.passedOn(Promise.resolve());
  await settle();
  read();
  assert.equal(reading.actual, 10);
  at.shown = 200;
  read();
  assert.equal(reading.actual, 200);
});
