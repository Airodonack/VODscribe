// A button's held menu (hold.svelte.ts, compiled as the app's build does),
// with the window faked: what the button's click does after each way the
// menu closes.
// node --test apps/desktop/src/lib/hold.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { beforeEach, mock, test } from "node:test";

const hooks = `
import { stripTypeScriptTypes } from "node:module";
import { readFile } from "node:fs/promises";
import { compileModule } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
export async function resolve(specifier, context, next) {
  if (/^\\.\\/\\w+$/.test(specifier) && context.parentURL?.startsWith("file:")) return next(specifier + ".ts", context);
  return next(specifier, context);
}
export async function load(url, context, next) {
  if (!url.endsWith(".svelte.ts")) return next(url, context);
  const source = stripTypeScriptTypes(await readFile(new URL(url), "utf8"), { mode: "transform" });
  const { js } = compileModule(source, { filename: url, generate: "client" });
  return { format: "module", source: js.code, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

/** What's under the pointer: the item of the menu, or none. @type {object | null} */
let under = null;
const page = new EventTarget();
Object.assign(globalThis, {
  window: page,
  document: { elementFromPoint: () => ({ closest: () => under }) },
});
const { Hold } = await import("./hold.svelte.ts");

mock.timers.enable({ apis: ["setTimeout"] });
beforeEach(() => (under = null));

/** The pointer over the page, or another finger (`pointerId`). @param {string} type @param {number} buttons */
const pointer = (type, buttons, pointerId = 1) =>
  page.dispatchEvent(Object.assign(new Event(type), { button: 0, buttons, pointerId, clientX: 10, clientY: 10 }));

/** A button held until its menu opened. */
function opened() {
  /** @type {object[]} */
  const picked = [];
  const hold = new Hold("[data-item]", (item) => picked.push(item));
  hold.down(/** @type {any} */ ({ button: 0, pointerId: 1, clientX: 10, clientY: 10 }));
  mock.timers.tick(400);
  assert.equal(hold.open, true);
  return { hold, picked };
}

test("let go over an item it's picked, and the click that follows isn't the button's", () => {
  const { hold, picked } = opened();
  pointer("pointermove", 1);
  under = { speed: 2 };
  pointer("pointerup", 0);
  assert.deepEqual(picked, [{ speed: 2 }]);
  assert.equal(hold.open, false);
  assert.equal(hold.held, true, "the click let go on the button comes now");
  mock.timers.tick(0);
  assert.equal(hold.held, false);
});

for (const [moved, buttons] of /** @type {const} */ ([
  ["still", []],
  ["moved", [1]],
]))
  test(`closed by Escape while held (the pointer ${moved}), and let go: the button works again`, () => {
    const { hold, picked } = opened();
    hold.open = false;
    for (const b of buttons) pointer("pointermove", b);
    under = { speed: 2 };
    pointer("pointerup", 0);
    assert.deepEqual(picked, [], "nothing's picked from a menu that's closed");
    assert.equal(hold.held, true, "the click let go on the button comes now");
    mock.timers.tick(0);
    assert.equal(hold.held, false);
  });

test("let go outside the window: closed as the pointer comes back, and the button works again", () => {
  const { hold } = opened();
  pointer("pointermove", 0);
  assert.equal(hold.open, false);
  assert.equal(hold.held, false);
});

/** hold.svelte.ts `#pointer`: "another finger's moves and let-go aren't its". */
test("another finger let go, moved or cancelled leaves the menu held open, and picks nothing", () => {
  const { hold, picked } = opened();
  under = { speed: 2 };
  for (const [type, buttons] of /** @type {const} */ ([
    ["pointermove", 0],
    ["pointerup", 0],
    ["pointercancel", 0],
  ]))
    pointer(type, buttons, 2);
  assert.deepEqual([hold.open, hold.held, hold.pointed, picked], [true, true, null, []]);
  pointer("pointerup", 0);
  assert.deepEqual([hold.open, picked], [false, [{ speed: 2 }]]);
  mock.timers.tick(0);
  assert.equal(hold.held, false);
});

test("another finger let go before the menu has opened: it opens all the same", () => {
  const hold = new Hold("[data-item]", () => {});
  hold.down(/** @type {any} */ ({ button: 0, pointerId: 1, clientX: 10, clientY: 10 }));
  mock.timers.tick(200);
  pointer("pointerup", 0, 2);
  mock.timers.tick(200);
  assert.equal(hold.open, true);
  pointer("pointerup", 0);
  mock.timers.tick(0);
});

test("held by a pointer that's cancelled, the menu closes as the next one moves", () => {
  const { hold } = opened();
  pointer("pointercancel", 0);
  assert.equal(hold.open, true);
  pointer("pointermove", 0, 2);
  assert.deepEqual([hold.open, hold.held], [false, false]);
});
