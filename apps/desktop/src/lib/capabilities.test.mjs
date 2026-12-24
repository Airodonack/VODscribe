// What the window may call of Tauri and its plugins (src-tauri/capabilities/default.json) is what the page uses:
// node --test apps/desktop/src/lib/capabilities.test.mjs
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { test } from "node:test";

/** The page's code (its tests are .mjs). */
const page = new URL("../", import.meta.url);
const code = readdirSync(page, { recursive: true, encoding: "utf8" })
  .filter((file) => /\.(ts|js|svelte)$/.test(file))
  .map((file) => readFileSync(new URL(file.replaceAll("\\", "/"), page), "utf8"));

/** The parts it imports: Tauri's own as "core:event", a plugin as "dialog". */
const used = new Set(
  code.flatMap((text) =>
    [...text.matchAll(/["']@tauri-apps\/(api\/|plugin-)([\w-]+)["']/g)].map(([, kind, name]) =>
      kind === "api/" ? `core:${name}` : name,
    ),
  ),
);
// `invoke` itself: the commands it calls are granted by name (the set "app").
used.delete("core:core");
// The updater's update is held by the app until the page lets go of it.
if (used.has("updater")) used.add("core:resources");

test("the window may call the parts of Tauri the page uses, and no others", () => {
  // Tauri's own default set grants menus, the tray, images read from any path and the system's folders too.
  const file = new URL("../../src-tauri/capabilities/default.json", import.meta.url);
  /** @type {(string | { identifier: string })[]} */
  const permissions = JSON.parse(readFileSync(file, "utf8")).permissions;
  const granted = permissions
    .map((p) => (typeof p === "string" ? p : p.identifier))
    .filter((id) => id !== "app")
    .map((id) => id.split(":").slice(0, -1).join(":"));
  assert.deepEqual([...new Set(granted)].sort(), [...used].sort());
});
