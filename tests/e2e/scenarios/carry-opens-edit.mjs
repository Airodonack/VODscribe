// A clip carried onto an edit's row in the library, and held still there,
// opens that edit under it (dragout.ts `opensEdits`), to drop it where it
// goes in the edit. On a file that says "landed" twice, with a clip of 1 to 3
// s and two edits, each holding 0 to 1 s: the pill swept over both rows
// without a stop opens neither, and let go on nothing leaves the VOD as it
// was. Held on the first's row, the edit opens, the VOD's clip bar gone from
// under the drag; let go at its timeline's start, the clip goes in there
// first. The pill held on the first's row and then the second's, and let go
// on the second's clip bar: a clip there, nothing in the first. Escape with
// an edit opened, and let go on nothing: the VOD is back, its playhead and
// its selection as they were, with no step back to the edit. The same from
// the player of a search's result, that VOD not picked in the list: it's
// back, paused where it was, over the results. Held on the first's row, but
// let go on the second's in one go: in the second, which is open then. Let go
// the moment the edit appears, over where its timeline is about to be: it
// goes in all the same. Then (Linux) with the system's mouse, whose press
// began on a pill that's gone by the time it's let go.

import path from "node:path";
import { until } from "../lib/app.mjs";
import { landedTwice } from "../lib/fixtures.mjs";
import * as os from "../lib/os.mjs";

/** A pointer event's fields at (x, y) with `buttons` down, in the page. */
const AT = `const at = (x, y, buttons) => ({ bubbles: true, cancelable: true, clientX: x, clientY: y, button: 0, buttons, isPrimary: true, pointerId: 1 });
  const go = (x1, y1) => {
    const [x0, y0] = window.__drag;
    for (let i = 1; i <= 5; i++) window.dispatchEvent(new PointerEvent("pointermove", at(x0 + ((x1 - x0) * i) / 5, y0 + ((y1 - y0) * i) / 5, 1)));
    window.__drag = [x1, y1];
  };
  const middle = (selector, share = 0.5) => {
    const el = document.querySelector(selector);
    if (!el) throw new Error("nothing at " + selector);
    const r = el.getBoundingClientRect();
    return [r.left + r.width * share, r.top + r.height / 2];
  };`;

export default {
  name: "carry-opens-edit",
  // What a person should see at each checkpoint (verify.mjs).
  expects: {
    "edit-opened-under-a-carry":
      "An edit named Edit 1 is open with one piece on its timeline; its row in the library is the selected one and lit, a + in its middle, with a dashed Make new edit box above the rows; a card with a waveform and the text 0:02  0:01–0:03 is carried over the row.",
    "over-the-edit-opened":
      "Edit 1 is open: at the very start of its timeline an insert marker with a 0:00 tip shows where the clip would go, and a card with the text 0:02  0:01–0:03 is carried near it.",
  },
  async run(app, ctx) {
    await app.toLibrary();
    const vod = await app.addAndTranscribe(landedTwice(path.join(ctx.out, "fixtures")));
    await app.openPaused(vod.id);
    const clip = await app.clipOneToThree(vod.id);
    const edits = [];
    for (const title of ["Edit 1", "Edit 2"]) {
      const { id } = await app.invoke("create_edit");
      await app.invoke("add_range_to_edit", { editId: id, vodId: vod.id, start: 0, end: 1, title: "Start" });
      await app.invoke("rename_edit", { id, title });
      edits.push(id);
    }
    const [one, two] = edits;
    const drop = (id) => `[data-edit-drop="${id}"]`;
    const pill = `.chip.ready[data-clip="${clip.id}"]`;
    for (const id of edits)
      await until(
        "the edits' rows",
        () => app.js(`return !!document.querySelector(arguments[0])`, `.list .vod[data-key="${-id}"]`),
        10_000,
      );

    const press = async () => {
      await until("the clip's pill", () => app.js(`return !!document.querySelector(arguments[0])`, pill), 15_000);
      await app.js(
        `${AT}
         const [x, y] = middle(arguments[0] + " .time");
         document.querySelector(arguments[0] + " .time").dispatchEvent(new PointerEvent("pointerdown", at(x, y, 1)));
         window.dispatchEvent(new PointerEvent("pointermove", at(x + 10, y + 10, 1)));
         window.__drag = [x + 10, y + 10];`,
        pill,
      );
      await until(
        "the rows, to drop on",
        () => app.js(`return !!document.querySelector(arguments[0])`, drop(two)),
        10_000,
      );
    };
    const moveOnto = (selector, share = 0.5) =>
      app.js(`${AT} go(...middle(arguments[0], arguments[1]));`, selector, share);
    const letGo = () => app.js(`${AT} window.dispatchEvent(new PointerEvent("pointerup", at(...window.__drag, 0)));`);
    // Its name in the edit's head and its one piece's band: open, and in.
    const opened = (title, pieces = 1) =>
      until(
        `${title} open, with its timeline`,
        () =>
          app.js(
            `return document.querySelector("section.edit-view input.title")?.value === arguments[0]
               && document.querySelectorAll(".drop-in [data-piece]").length === arguments[1]`,
            title,
            pieces,
          ),
        15_000,
      );
    const editOpen = () => app.js(`return !!document.querySelector("section.edit-view")`);
    const steps = () => app.js(`return document.querySelector(".nav .back").title`);
    const vodBack = async (what, at, title) => {
      await until(what, async () => !(await editOpen()) && (await app.shownTime()) === at, 10_000);
      const now = await steps();
      if (now !== title) throw new Error(`${what}, but Back says "${now}", not "${title}"`);
      if (await app.js(`return !!document.querySelector(".carry-ghost")`)) throw new Error(`${what}, still carried`);
    };
    const starts = async (id) => (await app.invoke("get_edit", { id })).pieces.map((p) => Math.round(p.start)).join();

    // The VOD open again from the list, its pill and its playhead there.
    const toVod = async () => {
      await app.openVod(vod.id);
      await until(
        "the VOD open, where it was left",
        async () =>
          (await app.js(`return !!document.querySelector(arguments[0])`, pill)) && (await app.shownTime()) === time,
        15_000,
      );
    };

    // Swept over both rows and off them, in one go: neither opens.
    const time = await app.shownTime();
    const back = await steps();
    await press();
    await app.js(
      `${AT} go(...middle(arguments[0])); go(...middle(arguments[1])); go(...middle(".toolbar"));
       await new Promise((done) => setTimeout(done, 500));`,
      drop(one),
      drop(two),
    );
    if (await editOpen()) throw new Error("an edit only crossed was opened");
    await letGo();
    await vodBack("the VOD still open", time, back);
    ctx.log("a clip swept over two edits' rows opened neither");

    // Held on the first's row: it opens, and the clip goes in at its start.
    await press();
    await moveOnto(drop(one));
    await opened("Edit 1");
    if (await app.js(`return !!document.querySelector(arguments[0])`, pill)) throw new Error("the VOD's pill is there");
    if (!(await app.js(`return !!document.querySelector(arguments[0])`, `${drop(one)}.target`)))
      throw new Error("the row isn't lit with its edit open");
    await ctx.checkpoint("edit-opened-under-a-carry");
    await moveOnto(".drop-in .scrubber", 0.02);
    await until(
      "the marker where it would go",
      () => app.js(`return !!document.querySelector(".drop-in .lane .insert")`),
      10_000,
    );
    await ctx.checkpoint("over-the-edit-opened");
    // Where the timeline is, for the last drop.
    const timeline = await app.js(`${AT} return middle(".drop-in .scrubber", 0.98);`);
    await letGo();
    await until("the clip first in the edit", async () => (await starts(one)) === "1,0", 15_000);
    await opened("Edit 1", 2);
    ctx.log("a clip held on an edit's row opened it, and went in where it was dropped on its timeline");

    // The first's row, then the second's; let go on the second's clip bar.
    await toVod();
    await press();
    await moveOnto(drop(one));
    await opened("Edit 1", 2);
    await moveOnto(drop(two));
    await opened("Edit 2");
    await moveOnto(".clip-bar");
    await until("the clip bar lit", () => app.js(`return !!document.querySelector(".clip-bar.over")`), 10_000);
    await letGo();
    await until(
      "the clip on the second edit's clip bar",
      async () => (await app.invoke("edit_clips", { id: two })).filter((c) => c.shown).length === 1,
      15_000,
    );
    if ((await starts(one)) !== "1,0" || (await starts(two)) !== "0")
      throw new Error(`the edits' pieces start at ${await starts(one)} and ${await starts(two)}`);
    ctx.log("from one edit's row to another's, and onto that one's clip bar: a clip there");

    // Called off, and let go on nothing: the VOD again, as it was.
    await toVod();
    const before = await steps();
    const selected = () => app.js(`return !!document.querySelector(".scrubber .selection")`);
    await app.key("i");
    await until("a stretch selected", selected, 10_000);
    for (const how of ["Escape", "let go on nothing"]) {
      await press();
      await moveOnto(drop(two));
      await opened("Edit 2");
      await moveOnto(".toolbar");
      if (how === "Escape") {
        await app.key("Escape");
        await vodBack(`the VOD again, after ${how}`, time, before);
        await letGo();
      } else await letGo();
      await vodBack(`the VOD again, after ${how}`, time, before);
      await until(`the stretch selected again, after ${how}`, selected, 10_000);
    }
    if ((await starts(two)) !== "0") throw new Error("a clip called off went in the edit");
    ctx.log("Escape, or let go on nothing: the VOD again, where it was, with no step to the edit");

    // The VOD let go of in the list (its row clicked), and played from a
    // search's result: the player shows it, the list has none picked.
    await app.click(`.vod[data-key="${vod.id}"]`);
    await until(
      "no VOD picked",
      () => app.js(`return !document.querySelector(arguments[0])`, `.vod.selected[data-key="${vod.id}"]`),
      10_000,
    );
    await app.playFromSearch("landed");
    await until(
      "the match to play",
      () => app.js(`return !!document.querySelector('.bar button[aria-label="Pause"]')`),
      60_000,
    );
    await app.pause();
    await app.toStart();
    await app.key("ArrowRight", { shift: true });
    await app.standsAt(1);
    const overResults = await steps();
    for (const how of ["Escape", "let go on nothing"]) {
      const what = `the result's VOD again, after ${how}`;
      await press();
      await moveOnto(drop(two));
      await opened("Edit 2");
      await moveOnto(".toolbar");
      if (how === "Escape") await app.key("Escape");
      else await letGo();
      await vodBack(what, 1, overResults);
      if (how === "Escape") await letGo();
      await until(
        `${what}, over the results`,
        () => app.js(`return !!document.querySelector(".results button.row")`),
        10_000,
      );
      // Paused: it would have run on by now.
      await app.standsAt(1);
      if (!(await app.js(`return !!document.querySelector('.bar button[aria-label="Play"]')`)))
        throw new Error(`${what}, but playing`);
    }
    await app.type('input[placeholder="Search for a phrase…"]', "");
    await until("the results gone", () => app.js(`return !document.querySelector(".results")`), 10_000);
    ctx.log("the same from a search's result: its VOD again, paused where it was, over the results");

    // Held on the first's row, then let go on the second's with no stop there.
    await app.openVod(vod.id);
    await press();
    await moveOnto(drop(one));
    await opened("Edit 1", 2);
    await app.js(
      `${AT} go(...middle(arguments[0])); window.dispatchEvent(new PointerEvent("pointerup", at(...window.__drag, 0)));`,
      drop(two),
    );
    await until("the clip last in the second edit", async () => (await starts(two)) === "0,1", 15_000);
    await opened("Edit 2", 2);
    if ((await starts(one)) !== "1,0") throw new Error("the first edit got the clip too");
    ctx.log("one edit opened, but dropped on another's row: in that one, which is open");

    // Let go as the edit appears, before its pieces are in.
    await app.openVod(vod.id);
    await press();
    const early = await app.js(
      `${AT}
       const shown = new Promise((done, failed) => {
         const seen = new MutationObserver(() => {
           if (!document.querySelector("section.edit-view")) return;
           seen.disconnect();
           const there = !!document.querySelector(".drop-in");
           go(arguments[1], arguments[2]);
           window.dispatchEvent(new PointerEvent("pointerup", at(...window.__drag, 0)));
           done(!there);
         });
         seen.observe(document.body, { childList: true, subtree: true });
         setTimeout(() => failed(new Error("the edit never opened")), 10000);
       });
       go(...middle(arguments[0]));
       return shown;`,
      drop(one),
      ...timeline,
    );
    ctx.log(`let go ${early ? "before" : "once"} the edit's timeline was there`);
    await until("the clip last in the edit", async () => (await starts(one)) === "1,0,1", 15_000);
    await opened("Edit 1", 3);
    ctx.log("let go as the edit was opening: in there once it had");

    const why = os.unavailable({ linuxOnly: "drags" });
    if (why) return void ctx.log(`not with the system's mouse: ${why}`);
    // The system's own press, on a pill the edit's opening takes away.
    await app.openVod(vod.id);
    const centre = async (selector, share = 0.5) => {
      const r = await os.rectOf(app, selector);
      return [r.x + Math.round(r.w * share), r.y + Math.round(r.h / 2)];
    };
    const [x, y] = await centre(`${pill} .length`);
    await os.gesture([
      ["down", x, y],
      ["wait", 100],
      ["move", x + 10, y + 5],
      ["wait", 50],
      ["move", x + 20, y + 10],
    ]);
    await until(
      "the rows, to drop on",
      () => app.js(`return !!document.querySelector(arguments[0])`, drop(two)),
      10_000,
    );
    const [rowX, rowY] = await centre(drop(two));
    await os.gesture([
      ["move", rowX + 30, rowY],
      ["wait", 20],
      ["move", rowX, rowY],
    ]);
    await opened("Edit 2", 2);
    const [toX, toY] = await centre(".drop-in .scrubber", 0.02);
    await os.gesture([
      ["move", toX + 30, toY],
      ["wait", 50],
      ["move", toX, toY],
      ["wait", 200],
      ["letgo", toX + 1, toY],
    ]);
    await until("the clip first in the second edit", async () => (await starts(two)) === "1,0,1", 15_000);
    ctx.log("the same with the system's mouse");
  },
};
