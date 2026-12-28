// What a run looks at before it starts (preflight.mjs), the parts that read
// what the system said.

import assert from "node:assert/strict";
import { test } from "node:test";

import { foldersApart } from "./preflight.mjs";

const ROAMING = "C:\\Users\\Marlowe\\AppData\\Roaming";
const LOCAL = "C:\\Users\\Marlowe\\AppData\\Local";
const SAID = `${ROAMING}\r\n${LOCAL}\r\n`;

test("Windows: the variables naming the folders Windows gives the app are fine, however they're spelled", () => {
  assert.deepEqual(foldersApart({ APPDATA: ROAMING, LOCALAPPDATA: LOCAL }, SAID), []);
  const spelled = { APPDATA: `${ROAMING.toUpperCase()}\\`, LOCALAPPDATA: LOCAL.replaceAll("\\", "/") };
  assert.deepEqual(foldersApart(spelled, SAID), []);
});

test("Windows: a folder moved by its variable alone is one the app doesn't open", () => {
  assert.deepEqual(foldersApart({ APPDATA: "D:\\e2e", LOCALAPPDATA: LOCAL }, SAID), [
    `APPDATA (D:\\e2e; the app's is ${ROAMING})`,
  ]);
  assert.deepEqual(foldersApart({ APPDATA: ROAMING }, SAID), [`LOCALAPPDATA (not set; the app's is ${LOCAL})`]);
});

test("Windows: no answer from it is no reason to refuse", () => {
  assert.deepEqual(foldersApart({ APPDATA: ROAMING, LOCALAPPDATA: LOCAL }, ""), []);
});
