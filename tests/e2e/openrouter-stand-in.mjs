// For verify.test.mjs, which runs verify.mjs with `node --import` this: what
// it asks OpenRouter goes to the test's own server (STAND_IN), and a wait
// between two tries is said on stderr instead of waited. Where a test sets
// LIMIT, that's how long, in ms, the first try for a picture has.

import { syncBuiltinESMExports } from "node:module";
import timers from "node:timers/promises";

const OPENROUTER = "https://openrouter.ai/";
const { fetch } = globalThis;
globalThis.fetch = async (url, init) => {
  if (!String(url).startsWith(OPENROUTER)) throw new Error(`verify.mjs asked ${url}`);
  return fetch(new URL(String(url).slice(OPENROUTER.length), process.env.STAND_IN), init);
};

const timeout = AbortSignal.timeout.bind(AbortSignal);
let limits = 0;
AbortSignal.timeout = (ms) => {
  limits += 1;
  // The list of models is asked for first.
  return timeout(process.env.LIMIT && limits === 2 ? Number(process.env.LIMIT) : ms);
};

timers.setTimeout = async (ms) => console.error(`waits ${ms} ms`);
syncBuiltinESMExports();
