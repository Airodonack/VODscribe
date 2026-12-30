// The dark colors are listed twice in app.css, for Dark and for System on a
// dark system; and what's behind the page takes the theme's (theme.svelte.ts).
// node --test apps/desktop/src/lib/theme.test.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { loadStoresWithShell } from "./shellFake.mjs";

loadStoresWithShell();

const css = readFileSync(new URL("../app.css", import.meta.url), "utf8");
/** @param {string} selector */
const colors = (selector) => {
  const start = css.indexOf(`${selector} {`);
  assert.ok(start >= 0, `${selector} is in app.css`);
  const body = css.slice(start, css.indexOf("}", start));
  return [...body.matchAll(/(--[\w-]+):\s*([^;]+);/g)].map((m) => `${m[1]}: ${m[2].trim()}`);
};

test("Dark and System's dark have the same colors", () => {
  const dark = colors(':root[data-theme="dark"]');
  assert.ok(dark.length > 10);
  assert.deepEqual(colors(':root:not([data-theme="light"])'), dark);
});

test("what's behind the page has the background of the theme chosen, and of the system's as it changes", async () => {
  /** @type {any} */
  const page = globalThis;
  /** What the window, and on Linux the web view in it, were given. @type {string[]} */
  let given = [];
  const system = {
    matches: false,
    addEventListener: (/** @type {string} */ _, /** @type {() => void} */ f) => (told = f),
  };
  let told = () => {};
  page.document = { documentElement: { dataset: {} } };
  page.shell = { listen: async () => () => {}, invoke: async () => false };
  page.window = {
    matchMedia: () => system,
    __TAURI_INTERNALS__: {
      metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main", windowLabel: "main" } },
      invoke: async (/** @type {string} */ command, /** @type {any} */ { value }) => {
        if (command.endsWith("background_color")) given.push(value);
      },
    },
  };
  const { theme } = await import("./theme.svelte.ts");
  /** The one color given since, as app.css has it. */
  const behind = async () => {
    await new Promise((resolve) => setTimeout(resolve, 0));
    const colors = new Set(given);
    given = [];
    return [...colors];
  };
  const [light, dark] = [":root", ':root[data-theme="dark"]'].map((of) => colors(of)[0].replace("--bg: ", ""));
  theme.apply("dark");
  assert.deepEqual(await behind(), [dark], "Dark, on a light system");
  theme.apply("dark");
  assert.deepEqual(await behind(), [], "another setting saved");
  theme.apply("system");
  assert.deepEqual(await behind(), [light]);
  system.matches = true;
  told();
  assert.deepEqual(await behind(), [dark], "the system's went dark");
  theme.apply("light");
  assert.deepEqual(await behind(), [light], "Light, on a dark system");
});
