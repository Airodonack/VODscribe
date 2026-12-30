// A library marked as not to be opened by a version this old: the app starts
// on a screen with no way to open it, names the copy from before the
// upgrade, and leaves every file of the library as it was.

import { copyFileSync, readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";

import { MINUTE, until } from "../lib/app.mjs";
import { dataDirs, libraryPath, oldLibrary } from "../lib/data.mjs";
import { LANDED } from "../lib/fixtures.mjs";

const fixtures = path.dirname(LANDED);

/** The library's file and the copies beside it, by name, with what each holds. */
const libraryFiles = () =>
  readdirSync(dataDirs()[0])
    .filter((name) => /^library.*\.sqlite$/.test(name))
    .sort()
    .map((name) => ({ name, holds: readFileSync(path.join(dataDirs()[0], name)) }));

export default {
  name: "library-needs-newer",
  // What a person should see at each checkpoint (verify.mjs).
  expects: {
    "library-refused":
      "A screen of its own instead of the library: the VODscribe logo, the heading Your library needs a newer VODscribe, a paragraph ending Your library is safe, and nothing in it has been changed, a filled Get the newest version button and a Quit button, each with a line of explanation, a line naming a copy from before the upgrade that says not to put it in the library's place, ending in an Ask us how link, and a Show the folder link. No button opens the library.",
  },
  before() {
    // A library with one VOD in it.
    oldLibrary(fixtures, "0.5.1", { "{FIXTURES}": fixtures });
  },
  async run(app, ctx) {
    await app.toLibrary();
    await ctx.quit();
    // The newer version keeps a copy, then upgrades the library and marks it.
    const db = new DatabaseSync(libraryPath());
    const ours = db.prepare("PRAGMA user_version").get().user_version;
    db.exec("PRAGMA wal_checkpoint(TRUNCATE)");
    const copy = `library-v${ours}.sqlite`;
    copyFileSync(libraryPath(), path.join(dataDirs()[0], copy));
    db.exec(`PRAGMA user_version = ${ours + 1}; PRAGMA application_id = ${ours + 1}`);
    db.exec("CREATE TABLE from_a_newer_version (id INTEGER)"); // a name no version will give a table
    db.close();
    const before = libraryFiles();

    app = await ctx.start();
    await until(
      "the library refused",
      () => app.js(`return document.querySelector("h1")?.textContent.includes("needs a newer VODscribe")`),
      MINUTE,
    );
    // It waits for the person: the busy cursor of the start is gone.
    const cursor = await app.js(`return getComputedStyle(document.querySelector("button")).cursor`);
    if (cursor !== "pointer") throw new Error(`the cursor over the screen's buttons is ${cursor}`);
    const said = await app.js(`return document.body.textContent`);
    if (!said.includes(copy)) throw new Error(`${copy} isn't named: ${said}`);
    await ctx.checkpoint("library-refused");
    await ctx.quit();
    const after = libraryFiles();
    const same = (f, i) => f.name === before[i]?.name && f.holds.equals(before[i].holds);
    if (after.length !== before.length || !after.every(same))
      throw new Error(`the library changed: ${after.map((f) => f.name).join(", ")}`);
  },
};
