// A library that won't open: the app starts on the recovery screen instead
// of failing, and "Start a new library" sets the old one aside (never
// deleting it), in a folder with its kept videos and clips, for an empty
// library at the next start.

import { existsSync, mkdirSync, readdirSync, writeFileSync } from "node:fs";
import path from "node:path";

import { MINUTE, until } from "../lib/app.mjs";
import { dataDirs, sharedHome } from "../lib/data.mjs";

/** Files of the old library's, in the local data: a VOD's kept video and a
 *  clip's file, named for their ids as the library keeps them. Of a VOD added
 *  before each had a folder of its own, and of one with its own (`Paths::vod_home`). */
const FILES = ["", path.join("sources", "twitch.tv", "v2901646294")].flatMap((home) => [
  path.join(home, "media", "1.mp4"),
  path.join(home, "clips", "1.mp4"),
]);

const DAMAGED = "This is not a SQLite database: the library's file, damaged.\n".repeat(100);

export default {
  name: "recovery",
  // What a person should see at each checkpoint (verify.mjs).
  expects: {
    "recovery-screen":
      "A screen of its own instead of the library: the VODscribe logo, the heading Your library couldn't be opened, a line saying nothing has been deleted, a box with the error naming library.sqlite and file is not a database, Try again and a filled Start a new library button each with a line of explanation, and Show the file and Report the problem links.",
  },
  before() {
    mkdirSync(dataDirs()[0], { recursive: true });
    writeFileSync(path.join(dataDirs()[0], "library.sqlite"), DAMAGED);
    for (const file of FILES) {
      const at = path.join(sharedHome(), file);
      mkdirSync(path.dirname(at), { recursive: true });
      writeFileSync(at, "a video");
    }
  },
  async run(app, ctx) {
    await until(
      "the recovery screen",
      () => app.js(`return document.querySelector("h1")?.textContent.includes("couldn't be opened")`),
      MINUTE,
    );
    // It waits for the person: the busy cursor of the start is gone.
    const cursor = await app.js(`return getComputedStyle(document.querySelector("button")).cursor`);
    if (cursor !== "pointer") throw new Error(`the cursor over the recovery screen's buttons is ${cursor}`);
    await ctx.checkpoint("recovery-screen");
    await app.clickText("Start a new library");
    await until("the app to ask to restart", async () => (await app.restarts()) === 1, 10_000);
    const dir = dataDirs()[0];
    const aside = readdirSync(dir).filter((f) => f.startsWith("library-broken-"));
    if (aside.length !== 1) throw new Error(`set aside: ${JSON.stringify(aside)}, in ${readdirSync(dir).join(", ")}`);
    ctx.log(`set aside as ${aside[0]}`);

    app = await ctx.restart();
    await app.toLibrary();
    if ((await app.invoke("list_vods")).length !== 0) throw new Error("the new library isn't empty");
    const kept = readdirSync(dir).filter((f) => f.startsWith("library-broken-"));
    if (kept.length !== 1) throw new Error(`after the restart, the old library is: ${JSON.stringify(kept)}`);
    // Its files went with it, where the new library's own VOD 1 can't take their place.
    const old = path.join(sharedHome(), kept[0]);
    for (const file of FILES) {
      if (!existsSync(path.join(old, file)))
        throw new Error(`the old library's ${file} is gone; ${kept[0]} has ${readdirSync(old).join(", ")}`);
      if (existsSync(path.join(sharedHome(), file)))
        throw new Error(`the old library's ${file} was left in the new one`);
    }
  },
};
