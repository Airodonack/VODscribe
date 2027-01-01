// Keyboard controls are the user's (Settings › Controls): P added to Play or
// pause and Space taken from it, P plays a VOD and Space no longer does, and
// the legend under the player says so; still so after a restart. While a row
// waits for its key, Escape cancels it and leaves Settings open; a key that
// another action has is named ("Used by …") and stays where it was on
// Cancel; Delete, four actions' key, names them all, and Replace takes it
// from each. Search on "/" goes to the box from the page, and in the box "/"
// is typed; with no key at all, the home page names none. Reset all
// controls… gives Space back. Last, a key given to Move up moves a row of the
// library, and the one taken from it no longer does.

import path from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

import { MINUTE, SAVED, until } from "../lib/app.mjs";
import { videos } from "../lib/fixtures.mjs";

const DIALOG = '[role="dialog"][aria-label="Settings"]';
const PLAY = "play.toggle";

/** The key caps on action `id`'s row in Settings › Controls. */
const chips = (app, id) =>
  app.js(
    `return [...document.querySelectorAll('[data-action="' + arguments[0] + '"] .chip kbd')].map((k) => k.textContent.trim())`,
    id,
  );

/** Presses `key` on what has the focus (the row waiting for its key), as a person would. */
const press = (app, key) =>
  app.js(
    `document.activeElement.dispatchEvent(new KeyboardEvent("keydown", { key: arguments[0], bubbles: true, cancelable: true }))`,
    key,
  );

/** Action `id`'s "+", then the row waiting for a key. */
const record = async (app, id) => {
  await app.click(`[data-add="${id}"]`);
  await until(
    `${id} waiting for a key`,
    () => app.js(`return document.activeElement?.classList.contains("recorder") ?? false`),
    10_000,
  );
};

const closeSettings = async (app) => {
  await app.click(`${DIALOG} button[aria-label="Close"]`);
  await until("Settings closed", () => app.js(`return !document.querySelector(arguments[0])`, DIALOG), 10_000);
};

const playing = (app) => app.js(`return !!document.querySelector('.bar button[aria-label="Pause"]')`);

/** In the open VOD: the legend's keys for play/pause, then P plays and Space doesn't. */
async function pPlays(app, ctx, label) {
  if (!(await app.js(`return !!document.querySelector(".legend")`)))
    await app.click('.bar button[aria-label="Keyboard shortcuts"]');
  const legend = await until(
    "the legend",
    () =>
      app.js(
        `const row = [...document.querySelectorAll(".legend .row")].find((r) => r.querySelector(".does").textContent.trim() === "play/pause");
         return row?.querySelector(".keys").textContent.trim() ?? false`,
      ),
    10_000,
  );
  if (legend !== "K or P") throw new Error(`${label}: the legend's play/pause keys are "${legend}", not "K or P"`);
  // Paused at the start: the 5 s file may have played to its end while the
  // keys were changed (a slow runner), and a press there isn't shown playing.
  await app.pause();
  await app.toStart();
  await app.key("p");
  await until(`${label}: P to play`, () => playing(app), MINUTE);
  await app.pause();
  await app.key(" ");
  await sleep(1500);
  if (await playing(app)) throw new Error(`${label}: Space played it`);
  ctx.log(`${label}: P plays, Space doesn't; the legend says ${legend}`);
}

export default {
  name: "controls",
  // What a person should see at each checkpoint (verify.mjs).
  expects: {
    "controls-changed":
      "Settings is open on Controls: rows of actions grouped under headings such as Everywhere and Playing, each with its keys at the right as small boxed key caps, each cap with an × and a + after the last; Play or pause shows K and P and no Space.",
    "controls-recording":
      "Settings is open on Controls over the dimmed app: a Filter controls box, then rows under Everywhere and Playing, each action's keys at the right as boxed key caps with an ×; on the Play or pause row, after Space and K, a dashed box reads Press a key….",
    "controls-clash":
      "Settings, Controls, scrolled to the Playing rows: under Cut here (keys B and Ctrl+B, its + ringed) an extra row reads K Used by Play or pause. in orange, then Replace and Cancel buttons; the rows below are unchanged.",
    "controls-end":
      "Settings, Controls, scrolled to the end: the With a cut or mark selected group (some of In an edit may show above it), a Reset link beside its Remove row left with Backspace only, then In the library with Alt+↑ and Alt+↓ (⌥↑ and ⌥↓ on a Mac), then a Reset all controls… link and a grey paragraph starting Always the same: that names Esc and Tab; nothing cut off at the bottom.",
  },
  async run(app, ctx) {
    await app.toLibrary();
    const [added] = await app.addFiles([videos(path.join(ctx.out, "fixtures")).video]);
    await app.transcribe(added.id);

    await app.openSettings("Controls");
    if ((await chips(app, PLAY)).join() !== "Space,K") throw new Error(`Play or pause has ${await chips(app, PLAY)}`);
    await record(app, PLAY);
    await ctx.checkpoint("controls-recording");
    await press(app, "p");
    await until("P on Play or pause", async () => (await chips(app, PLAY)).includes("P"), 10_000);
    await app.click('button[aria-label="Remove Space from Play or pause"]');
    await until("Space gone", async () => (await chips(app, PLAY)).join() === "K,P", 10_000);
    await ctx.checkpoint("controls-changed");
    await until(
      "the keys saved",
      async () =>
        JSON.stringify((await app.invoke("get_settings")).key_bindings) === JSON.stringify({ [PLAY]: ["k", "p"] }),
      SAVED,
    );

    // Escape lets go of a row waiting for a key, and Settings stays open.
    await record(app, "cut.here");
    await press(app, "Escape");
    await until("the row let go", () => app.js(`return !document.querySelector(".recorder")`), 10_000);
    if (!(await app.js(`return !!document.querySelector(arguments[0])`, DIALOG)))
      throw new Error("Escape on a row waiting for a key closed Settings");

    // K is Play or pause's: asked for Cut here, it's named, and Cancel keeps it there.
    await record(app, "cut.here");
    await press(app, "k");
    const clash = await until(
      "the clash named",
      () => app.js(`return document.querySelector(".clash")?.textContent.replace(/\\s+/g, " ").trim() ?? false`),
      10_000,
    );
    if (!clash.includes("Used by Play or pause")) throw new Error(`the clash says "${clash}"`);
    await ctx.checkpoint("controls-clash");
    await app.click(".clash button:last-child");
    await until("the clash gone", () => app.js(`return !document.querySelector(".clash")`), 10_000);
    if ((await chips(app, "cut.here")).includes("K")) throw new Error("Cancel gave K to Cut here");
    if ((await chips(app, PLAY)).join() !== "K,P")
      throw new Error(`after Cancel, Play or pause has ${await chips(app, PLAY)}`);

    // Delete is four actions' (the library's, the clips', the edit's, the
    // mark's): given to Play or pause, all four are named, and Replace takes
    // it from each of them. Then taken from Play or pause, it's nobody's.
    const REMOVERS = ["library.remove", "clips.remove", "edit.remove", "mark.remove"];
    await record(app, PLAY);
    await press(app, "Delete");
    const named = await until(
      "Delete's clash named",
      () => app.js(`return document.querySelector(".clash")?.textContent.replace(/\\s+/g, " ").trim() ?? false`),
      10_000,
    );
    for (const what of ["VODs and edits", "selected clips", "or the piece", "selected mark"])
      if (!named.includes(what)) throw new Error(`Delete's clash says "${named}", without "${what}"`);
    await app.click(".clash button:first-of-type");
    await until("Delete on Play or pause", async () => (await chips(app, PLAY)).join() === "K,P,Delete", 10_000);
    for (const id of REMOVERS)
      if ((await chips(app, id)).includes("Delete")) throw new Error(`after Replace, ${id} still has Delete`);
    await app.click('button[aria-label="Remove Delete from Play or pause"]');
    await until("Delete gone again", async () => (await chips(app, PLAY)).join() === "K,P", 10_000);

    // Search given "/" in place of Ctrl+F (⌘F).
    await record(app, "search.focus");
    await press(app, "/");
    await until("/ on Search", async () => (await chips(app, "search.focus")).includes("/"), 10_000);
    await app.click('[data-action="search.focus"] .chip:first-child button.remove');
    await until("only / on Search", async () => (await chips(app, "search.focus")).join() === "/", 10_000);
    // The end of the list: Reset all controls… and the keys that are always the same.
    await app.js(
      `const pane = document.querySelector(arguments[0] + " .pane"); pane.scrollTop = pane.scrollHeight;`,
      DIALOG,
    );
    await ctx.checkpoint("controls-end");
    await closeSettings(app);
    // "/" from the page goes to the search box; in the box, it's typed.
    const SEARCH = 'input[aria-label="Search"]';
    await app.key("/");
    await until("/ to search", () => app.js(`return document.activeElement?.matches(arguments[0])`, SEARCH), 10_000);
    const typed = await app.js(
      `return document.activeElement.dispatchEvent(new KeyboardEvent("keydown", { key: "/", bubbles: true, cancelable: true }))`,
    );
    if (!typed) throw new Error("/ in the search box was taken for Search, not typed");
    await app.blur(SEARCH);

    // Search with no key at all: the home page names none.
    await app.openSettings("Controls");
    await app.click('[data-action="search.focus"] button.remove');
    await until("Search keyless", async () => (await chips(app, "search.focus")).length === 0, 10_000);
    await closeSettings(app);
    if (!(await app.js(`return !!document.querySelector(".home")`))) await app.click(".list .vod.selected .main");
    const home = await until(
      "the home page",
      () => app.js(`return document.querySelector(".home .empty")?.textContent.replace(/\\s+/g, " ").trim() ?? false`),
      10_000,
    );
    if (
      !home.includes("Search your VOD, or pick it") ||
      (await app.js(`return !!document.querySelector(".home .empty p:not(.keys) kbd")`))
    )
      throw new Error(`with Search keyless, the home page says "${home}"`);

    await app.openVod(added.id);
    await pPlays(app, ctx, "changed");

    app = await ctx.restart();
    await app.toLibrary();
    await app.openVod(added.id);
    await pPlays(app, ctx, "after a restart");

    // Reset all controls… (answered Reset): Space is back, and plays.
    await app.openSettings("Controls");
    await app.answer("Reset");
    await app.clickText("Reset all controls…");
    await until("Space back", async () => (await chips(app, PLAY)).join() === "Space,K", 10_000);
    await until(
      "no keys of the user's saved",
      async () => Object.keys((await app.invoke("get_settings")).key_bindings).length === 0,
      SAVED,
    );
    await closeSettings(app);
    await app.pause();
    await app.toStart();
    await app.key(" ");
    await until("Space to play", () => playing(app), MINUTE);
    await app.pause();
    ctx.log("Reset all controls gave Space back");

    // Two rows: the VOD and an edit. U in place of Alt+↑ takes the lower one up.
    // (An edit made by the command alone isn't told to the page; one changed is.)
    const edit = await app.invoke("create_edit");
    await app.invoke("put_in_edit", {
      editId: edit.id,
      items: [{ kind: "range", vodId: added.id, start: 1, end: 2 }],
      bar: false,
    });
    const order = () => app.js(`return [...document.querySelectorAll(".list .vod")].map((r) => r.dataset.key)`);
    const [upper, lower] = await until("two rows", async () => (await order()).length === 2 && order(), 10_000);
    await app.openSettings("Controls");
    await record(app, "library.rowUp");
    await press(app, "u");
    await until("U on Move up", async () => (await chips(app, "library.rowUp")).includes("U"), 10_000);
    await app.click('[data-action="library.rowUp"] .chip:first-child button.remove');
    await until("only U on Move up", async () => (await chips(app, "library.rowUp")).join() === "U", 10_000);
    await closeSettings(app);
    const pressOnLower = (key, altKey) =>
      app.js(
        `const el = document.querySelector('.list .vod[data-key="' + arguments[0] + '"] .main');
         el.focus();
         el.dispatchEvent(new KeyboardEvent("keydown", { key: arguments[1], altKey: arguments[2], bubbles: true, cancelable: true }));`,
        lower,
        key,
        altKey,
      );
    await pressOnLower("ArrowUp", true);
    await sleep(1000);
    if ((await order()).join() !== [upper, lower].join()) throw new Error("Alt+↑, taken from Move up, moved the row");
    await pressOnLower("u", false);
    await until("U to move the row up", async () => (await order()).join() === [lower, upper].join(), 10_000);
    ctx.log("U moved the library's lower row up; Alt+↑ no longer did");
  },
};
