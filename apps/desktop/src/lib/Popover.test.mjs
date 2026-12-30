// Where the focus goes as a panel over the page opens and closes: Popover.svelte
// as it is but for its markup, there being no page to draw it on here, with a
// faked panel in its place.
// node --test apps/desktop/src/lib/Popover.test.mjs
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { register } from "node:module";
import { beforeEach, test } from "node:test";

// The panel is on the page while it's open, as the markup has it.
const drawn = `
  $effect(() => {
    if (!open) return;
    panel = globalThis.draw();
    return () => globalThis.gone();
  });`;
const hooks = `
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compile } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const module = (source) => ({ format: "module", source, shortCircuit: true });
export async function resolve(specifier, context, next) {
  // Svelte's own as in a window: its effects don't run in the one for a server.
  const at = { ...context, conditions: ["browser", ...context.conditions] };
  return next(/^\\.\\//.test(specifier) && context.parentURL?.endsWith("/Popover.svelte") ? specifier + ".ts" : specifier, at);
}
export async function load(url, context, next) {
  if (!url.includes("/src/lib/") || url.endsWith(".mjs")) return next(url, context);
  const source = await readFile(new URL(url), "utf8");
  if (!url.endsWith(".svelte")) return module(stripTypeScriptTypes(source, { mode: "transform" }));
  const script = source.match(/<script lang="ts">([^]*?)<\\/script>/)[1];
  return module(compile('<script lang="ts">' + script + ${JSON.stringify(drawn)} + "</script>", { filename: url, generate: "client" }).js.code);
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

/** The page, as far as the script uses it. @type {any} */
const page = globalThis;
/** @type {Map<string, Set<(e: object) => void>>} */
const hearing = new Map();
page.window = {
  innerWidth: 1000,
  innerHeight: 800,
  addEventListener: (/** @type {string} */ name, /** @type {any} */ f) =>
    void hearing.set(name, (hearing.get(name) ?? new Set()).add(f)),
  removeEventListener: (/** @type {string} */ name, /** @type {any} */ f) => void hearing.get(name)?.delete(f),
};
const fire = (/** @type {string} */ name) => hearing.get(name)?.forEach((f) => f({}));
/** What the page scrolled to as it got the focus. @type {Thing | null} */
let scrolledTo = null;
/** Something on the page that can have the focus, and what's in it. */
class Thing {
  isConnected = true;
  offsetWidth = 300;
  /** Whether a press on it gives it the focus (-1), as its markup or the script says. @type {number | undefined} */
  tabIndex = undefined;
  /** @param {Thing[]} inside */
  constructor(...inside) {
    this.inside = inside;
  }
  getBoundingClientRect = () => ({ left: 0, right: 100, top: 100, bottom: 120 });
  contains = (/** @type {Thing} */ el) => el === this || this.inside.includes(el);
  focus = (/** @type {FocusOptions} */ options = {}) => {
    page.document.activeElement = this;
    scrolledTo = options.preventScroll ? null : this;
  };
}
const [body, button, choice] = [new Thing(), new Thing(), new Thing()];
const panel = new Thing(choice);
const markup = (await readFile(new URL("./Popover.svelte", import.meta.url), "utf8")).split("</script>")[1];
page.document = { body, activeElement: body };
page.draw = () => panel;
// What had the focus goes, and the focus with it.
page.gone = () => panel.contains(page.document.activeElement) && body.focus();

const { default: Popover } = await import(/** @type {string} */ ("./Popover.svelte"));
const { effect_root, get, set, state } = await import(/** @type {string} */ ("svelte/internal/client"));
const settle = () => new Promise((resolve) => setTimeout(resolve, 5));

/** A panel, `asks` if it's a question: opens and closes it. @param {boolean} [asks] */
function made(asks) {
  const open = state(false);
  const props = { anchor: button, label: "Panel", width: 300, asks };
  Object.defineProperty(props, "open", { get: () => get(open), set: (v) => set(open, v) });
  effect_root(() => void Popover(null, props));
  return async (/** @type {boolean} */ to) => {
    set(open, to);
    await settle();
  };
}
const focused = () => page.document.activeElement;
beforeEach(() => {
  body.focus();
  panel.tabIndex = /tabindex="-1"/.test(markup) ? -1 : undefined;
});

/** panelFocus.ts ("opened by a key ... it takes the focus, and what had it gets it back once it closes"). */
test("a panel opened by a key has the focus, and gives it back as it closes", async () => {
  const open = made();
  button.focus();
  fire("keydown");
  await open(true);
  assert.equal(focused(), panel, "the panel, not its first control: the key may still be held");
  assert.equal(panel.tabIndex, -1, "it can have it");
  choice.focus();
  await open(false);
  assert.equal(focused(), button);
  assert.equal(scrolledTo, null, "where it was, the page not scrolled to it");
});

test("a panel opened by a click leaves the focus alone", async () => {
  const open = made();
  button.focus();
  fire("pointerdown");
  await open(true);
  assert.equal(focused(), button);
  assert.equal(panel.tabIndex, undefined, "nor does a click on its words give it to the panel");
  choice.focus();
  await open(false);
  assert.equal(focused(), body, "the keys are the player's again");
});

test("a question has the focus however it was opened", async () => {
  const open = made(true);
  button.focus();
  fire("pointerdown");
  await open(true);
  assert.equal(focused(), panel);
  await open(false);
  assert.equal(focused(), button);
});

test("what's in a panel that takes the focus itself keeps it", async () => {
  const open = made();
  fire("keydown");
  page.draw = () => (choice.focus(), panel);
  await open(true);
  page.draw = () => panel;
  assert.equal(focused(), choice);
  await open(false);
  assert.equal(focused(), body, "nothing had it before");
});

test("what took the focus from a panel keeps it as that closes", async () => {
  const open = made();
  button.focus();
  fire("keydown");
  await open(true);
  const elsewhere = new Thing();
  elsewhere.focus();
  await open(false);
  assert.equal(focused(), elsewhere);
});
