// The small choices the page remembers (stored.ts) outlast a restart: the
// speed and volume of the players, and the library hidden. The volume is
// dragged down to 0: after the restart it's still 0, and Unmute brings back
// the level it had before. An installed app's page comes from a port of its
// own each launch (app_server.rs), so what the web view keeps for a page
// (localStorage) was a new, empty one every time; the app keeps them in its
// data folder instead.

import { readFileSync } from "node:fs";
import path from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

import { MINUTE, SAVED, until } from "../lib/app.mjs";
import { dataDirs } from "../lib/data.mjs";
import { videos } from "../lib/fixtures.mjs";

const SPEED = ".bar button.speed";
const VOLUME = '.bar input[aria-label="Volume"]';
const TOGGLE = "button.library-edge";

/** What the page shows of the choices: the speed, the volume, the library shown. */
const shown = async (app) => {
  const [speed, volume, library] = await app.js(
    `return [
       document.querySelector(arguments[0])?.textContent.trim() ?? null,
       document.querySelector(arguments[1])?.value ?? null,
       document.querySelector(arguments[2])?.getAttribute("aria-expanded") ?? null,
     ]`,
    SPEED,
    VOLUME,
    TOGGLE,
  );
  // In this order, to compare as text (WebDriver's objects come back in any order).
  return { speed, volume, library };
};

export default {
  name: "remembered",
  async run(app, ctx) {
    await app.toLibrary();
    const [added] = await app.addFiles([videos(path.join(ctx.out, "fixtures")).video]);
    await until(
      "its length known",
      async () => (await app.invoke("list_vods")).find((v) => v.id === added.id)?.duration > 3,
      MINUTE,
    );
    await app.openVod(added.id);
    const before = await shown(app);
    if (before.speed !== "1×" || before.library !== "true")
      throw new Error(`a new library starts at ${JSON.stringify(before)}`);

    // Changed through the controls, as a person does.
    await app.click(SPEED);
    /** The volume dragged through `steps` and let go. */
    const drag = (...steps) =>
      app.js(
        `const input = document.querySelector(arguments[0]);
         for (const step of arguments[1]) {
           input.value = step;
           input.dispatchEvent(new Event("input", { bubbles: true }));
         }
         input.dispatchEvent(new Event("change", { bubbles: true }));`,
        VOLUME,
        steps,
      );
    await drag("0.7", "0.4");
    // Left there a moment, or it's a level on the way to 0 (playerPrefs.svelte.ts `STOOD`).
    await sleep(1500);
    await drag("0.25", "0.05", "0");
    await app.click(TOGGLE);
    const want = { speed: "1.25×", volume: "0", library: "false" };
    await until(
      "the choices shown",
      async () => {
        const now = await shown(app);
        if (JSON.stringify(now) === JSON.stringify(want)) return true;
        throw new Error(`the page shows ${JSON.stringify(now)}`);
      },
      10_000,
    );
    ctx.log(`set: ${JSON.stringify(want)}`);
    // Written by the app beside the page (choices.rs), and by its quit at the
    // latest; but a driver may end the app from outside, so the restart waits
    // for them to be in the file.
    const kept = {
      "vodscribe.speed": "1.25",
      "vodscribe.volume": "0",
      "vodscribe.volumeLevel": "0.4",
      "vodscribe.library": "hidden",
    };
    await until(
      "the choices kept",
      async () => {
        const all = JSON.parse(readFileSync(path.join(dataDirs()[0], "choices.json"), "utf8"));
        return Object.entries(kept).every(([key, value]) => all[key] === value);
      },
      SAVED,
    );

    // Restarted: the same choices, in the same VOD's player.
    app = await ctx.restart();
    await app.toLibrary();
    await app.openVod(added.id);
    const after = await shown(app);
    if (JSON.stringify(after) !== JSON.stringify(want))
      throw new Error(`after a restart: ${JSON.stringify(after)}, not ${JSON.stringify(want)}`);
    ctx.log("the same after a restart");
    // One press of the button, which says it's muted.
    await app.click('.bar button[aria-label="Unmute"]');
    await until(
      "the volume as it was before the drag to 0",
      async () => {
        const { volume } = await shown(app);
        if (volume === "0.4") return true;
        throw new Error(`Unmute went to ${volume}`);
      },
      10_000,
    );
    ctx.log("Unmute brought back the volume, 0.4");
  },
};
