// The system's message boxes as the page asks for them (ask.ts), with the
// plugin that shows them faked.
// node --test apps/desktop/src/lib/ask.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

const plugin = `
  export const confirm = async (_text, options) => (globalThis.shown.push(options), true);
  export const message = async (_text, options) => (globalThis.shown.push(options), "Ok");`;
register(
  "data:text/javascript," +
    encodeURIComponent(`export const resolve = (specifier, context, next) =>
      specifier === "@tauri-apps/plugin-dialog"
        ? { url: "data:text/javascript," + encodeURIComponent(${JSON.stringify(plugin)}), shortCircuit: true }
        : next(specifier, context);`),
  import.meta.url,
);
const { ask, choose, tell } = await import("./ask.ts");

// Left to the plugin it's the app's name as the system's package has it, "vodscribe" on Linux.
test("each message box has the app's name for its title, as it's written everywhere", async () => {
  /** @type {{ title?: string }[]} */
  const shown = [];
  Object.assign(globalThis, { shown });
  await ask("Delete it?", "Delete");
  await tell("It couldn't be read.", "OK");
  await choose("Which?", "This", "That", "Cancel");
  assert.deepEqual(
    shown.map((options) => options.title),
    ["VODscribe", "VODscribe", "VODscribe"],
  );
});
