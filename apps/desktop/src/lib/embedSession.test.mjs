// What a site's player appends, sent on to the app's player
// (embedSession.ts), with the app faked: each command waits till the test
// answers it. The headers are those embed.rs `embed_append` reads.
// node --test apps/desktop/src/lib/embedSession.test.mjs
import assert from "node:assert/strict";
import { beforeEach, mock, test } from "node:test";
import { loadStoresWithShell } from "./shellFake.mjs";

loadStoresWithShell();
/** @type {any} */
const page = globalThis;
page.window = {};

/** @typedef {{ cmd: string, args: any, headers?: Record<string, string>, answer: (value?: unknown) => Promise<void>, fail: (e: unknown) => Promise<void> }} Asked */
/** @type {Asked[]} */
const asked = [];
const settle = () => new Promise((/** @type {(value?: any) => void} */ r) => setTimeout(r, 0));
page.shell = {
  /** @param {string} cmd @param {any} args @param {{ headers: Record<string, string> }} [options] */
  invoke: (cmd, args, options) =>
    new Promise((resolve, reject) =>
      asked.push({
        cmd,
        args,
        headers: options?.headers,
        answer: (value) => (resolve(value), settle()),
        fail: (e) => (reject(e), settle()),
      }),
    ),
};
// What fails is said on the console too.
mock.method(console, "warn", () => {});

const { openSession, MOST_PENDING } = await import("./embedSession.ts");
const reports = () => page.window.__vodscribeEmbed.reports;

/** @type {string[]} */
let failures = [];
beforeEach(() => {
  asked.length = 0;
  failures = [];
});
const open = () => openSession(7, 12.5, (reason) => failures.push(reason));
/** The one command the app was sent and hasn't answered. */
const next = () => {
  assert.equal(asked.length, 1, `sent ${asked.map((a) => a.cmd)}`);
  return /** @type {Asked} */ (asked.shift());
};
/** An append of `byte`, as the frame says it. @param {number} byte @returns {import("./embedMessages").AppendMessage} */
const append = (byte) => ({
  kind: "append",
  id: 2,
  type: 'video/mp4; codecs="avc1"',
  size: 1,
  init: byte === 1,
  ranges: [[byte, byte + 1]],
  complete: true,
  bytes: new Uint8Array([byte]).buffer,
});
/** @param {Asked} a */
const byteOf = (a) => new Uint8Array(a.args)[0];

test("appends go one at a time, in order, once the app's player is open", async () => {
  const session = open();
  session.append(append(1));
  session.append(append(2));
  await settle();
  const opening = next();
  assert.deepEqual([opening.cmd, opening.args], ["embed_open", { vodId: 7, at: 12.5 }]);
  await opening.answer(41);
  const first = next();
  assert.equal(first.cmd, "embed_append");
  assert.equal(byteOf(first), 1);
  assert.deepEqual(first.headers, {
    "x-session": "41",
    "x-buffer": "2",
    "x-type": 'video/mp4; codecs="avc1"',
    "x-init": "1",
    "x-ranges": "[[1,2]]",
    "x-complete": "1",
  });
  await first.answer();
  const second = next();
  assert.equal(byteOf(second), 2);
  assert.equal(second.headers?.["x-init"], "0");
  await second.answer();
  assert.deepEqual(failures, []);
});

test("an append the app refuses is reported, and the next still goes", async () => {
  const session = open();
  await next().answer(41);
  session.append(append(1));
  session.append(append(2));
  await settle();
  await next().fail("disk full");
  assert.deepEqual(reports().at(-1), { kind: "appendError", message: "disk full" });
  assert.equal(byteOf(next()), 2);
  assert.deepEqual(failures, []);
});

test("closed, what waits isn't sent, and its own session ends", async () => {
  const session = open();
  await next().answer(41);
  session.append(append(1));
  session.append(append(2));
  await settle();
  const first = next();
  session.close();
  await settle();
  const close = next();
  assert.deepEqual([close.cmd, close.args], ["embed_close", { token: 41 }]);
  await first.answer();
  assert.equal(asked.length, 0, "the append waiting isn't sent");
});

test("closed before it opened, it's ended once it has", async () => {
  const session = open();
  session.close();
  await settle();
  await next().answer(41);
  const close = next();
  assert.deepEqual([close.cmd, close.args], ["embed_close", { token: 41 }]);
});

test("not opened, it says so and has nothing to send or end", async () => {
  const session = open();
  session.append(append(1));
  await next().fail("no decoder");
  assert.deepEqual(failures, ["the app's player didn't open"]);
  session.close();
  await settle();
  assert.equal(asked.length, 0);
});

test("too many appends waiting, it can't keep up", async () => {
  const session = open();
  for (let i = 0; i < MOST_PENDING; i++) session.append(append(1));
  assert.deepEqual(failures, []);
  session.append(append(1));
  assert.deepEqual(failures, ["appends piling up"]);
});
