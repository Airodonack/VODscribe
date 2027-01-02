// Stretches picked in a clip open in the editor, carried together: each is
// made a file of the clip's own footage as the carry begins, off the clip bar
// the clip is on (the VOD's, a link back to it under the player), in the order picked.
// Let go in the window, nothing is left of them. Then (Linux) dragged out of
// the window with the system's mouse: one drag with both files, and called
// off, nothing is left again. The clip bar has its one pill throughout.

import { statSync } from "node:fs";
import path from "node:path";

import { Failed, MINUTE, SAVED, until } from "../lib/app.mjs";
import * as os from "../lib/os.mjs";

/** A click's modifier that picks one: ⌘ on a Mac, Ctrl elsewhere (in the page). */
const TOGGLE = `const mac = /Mac/.test(navigator.platform);
  const toggle = { ctrlKey: !mac, metaKey: mac };`;

/** A pointer event's fields at (x, y) with `buttons` down, in the page. */
const AT = `const at = (x, y, buttons) => ({ bubbles: true, cancelable: true, clientX: x, clientY: y, button: 0, buttons, isPrimary: true, pointerId: 1 });`;

export default {
  name: "clip-stretches-out",
  async run(app, ctx) {
    await app.toLibrary();
    const vod = await app.addAndTranscribe(ctx.fixtures.landed);
    await app.openPaused(vod.id);
    // A clip of 1-3 s of the VOD, in three pieces (of 1-1.5, 1.5-2.5 and
    // 2.5-3 s of it), opened in the editor.
    const clip = await app.clipOneToThree(vod.id);
    for (const at of [1.5, 2.5]) {
      const { pieces } = await app.invoke("get_edit", { id: clip.id });
      const piece = pieces.find((p) => p.start < at && at < p.end);
      await app.invoke("split_piece", { id: piece.id, at });
    }
    await until(
      "the clip made again, in three pieces",
      async () => {
        const { edit, pieces } = await app.invoke("get_edit", { id: clip.id });
        if (edit.status === "error") throw new Failed(`it failed: ${edit.error}`);
        return pieces.length === 3 && edit.status === "ready" && edit.current;
      },
      MINUTE,
    );
    const pill = `.chip.ready[data-clip="${clip.id}"] .time`;
    await until("its pill, made", () => app.js(`return !!document.querySelector(arguments[0])`, pill), MINUTE);
    await app.js(
      `const el = document.querySelector(arguments[0]);
       for (const detail of [1, 2]) el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, detail }));
       el.dispatchEvent(new MouseEvent("dblclick", { bubbles: true, cancelable: true, detail: 2 }));`,
      pill,
    );
    await until(
      "the clip open in the editor",
      () => app.js(`return !!document.querySelector('section.edit-view input.title[aria-label="Clip name"]')`),
      MINUTE,
    );
    const bands = `section.edit-view [data-piece]`;
    await until(
      "three pieces on its timeline",
      () => app.js(`return document.querySelectorAll(arguments[0]).length === 3`, bands),
      SAVED,
    );

    // The last and the first picked, in that order (Ctrl-click at a time of the clip).
    const pickAt = (time) =>
      app.js(
        `${TOGGLE} ${AT}
         const bar = document.querySelector("section.edit-view .scrubber");
         const box = bar.getBoundingClientRect();
         const x = box.left + ((arguments[0] - Number(bar.dataset.viewStart)) / Number(bar.dataset.span)) * box.width;
         const y = box.top + box.height / 2;
         bar.dispatchEvent(new PointerEvent("pointerdown", { ...at(x, y, 1), ...toggle }));
         window.dispatchEvent(new PointerEvent("pointerup", { ...at(x, y, 0), ...toggle }));`,
        time,
      );
    const picked = () => app.js(`return document.querySelectorAll("section.edit-view .scrubber .chosen").length`);
    const pick = async () => {
      await pickAt(1.75);
      await pickAt(0.25);
      await until("two stretches picked", async () => (await picked()) === 2, 10_000);
    };
    await pick();
    const band = await app.js(
      `
      const bar = document.querySelector("section.edit-view .scrubber");
      const box = bar.getBoundingClientRect();
      const x = box.left + ((1.75 - Number(bar.dataset.viewStart)) / Number(bar.dataset.span)) * box.width;
      return [...document.querySelectorAll(arguments[0])].find((b) => {
        const r = b.getBoundingClientRect();
        return r.left <= x && x < r.right;
      })?.dataset.piece;`,
      bands,
    );
    if (!band) throw new Error("no piece on the timeline at 1.75 s of the clip");
    const grabbed = `section.edit-view [data-piece="${band}"]`;

    // What the VOD's clip bar has: the pills showing, and the clips made only for a drag.
    const bar = async () => {
      const list = await app.invoke("list_clips", { vodId: vod.id });
      const failed = list.find((c) => c.status === "error");
      if (failed) throw new Failed(`a clip failed: ${failed.error}`);
      return { shown: list.filter((c) => c.shown), out: list.filter((c) => !c.shown) };
    };
    /** The two made for the carry, in the order picked: of 2.5-3 s, then of 1-1.5 s of the VOD. */
    const madeForIt = () =>
      until(
        "a file of each stretch picked, off the clip bar",
        async () => {
          const { shown, out } = await bar();
          if (shown.length !== 1) throw new Failed(`the clip bar has ${shown.length} pills, not its one`);
          const of = (start) =>
            out.find((c) => Math.abs(c.start - start) < 0.05 && Math.abs(c.end - start - 0.5) < 0.05);
          const both = [of(2.5), of(1)];
          return out.length === 2 && both.every((c) => c?.status === "ready" && c.file_path) && both;
        },
        MINUTE,
      );
    const nothingLeft = (when) =>
      until(
        `nothing left of them, ${when}`,
        async () => {
          const { shown, out } = await bar();
          return shown.length === 1 && shown[0].id === clip.id && out.length === 0;
        },
        MINUTE,
      );

    // Pressed on the one picked first and pulled down off the timeline: both carried.
    await app.js(
      `${AT}
       const el = document.querySelector(arguments[0]);
       const r = el.getBoundingClientRect();
       const [x, y] = [r.left + r.width / 2, r.top + r.height / 2];
       el.dispatchEvent(new PointerEvent("pointerdown", at(x, y, 1)));
       window.dispatchEvent(new PointerEvent("pointermove", at(x + 10, y + 130, 1)));
       window.__drag = [x + 10, y + 130];`,
      grabbed,
    );
    await until("the two carried", () => app.js(`return !!document.querySelector(".carry-stack")`), 10_000);
    const made = await madeForIt();
    for (const c of made) if (!statSync(c.file_path).size) throw new Error(`${c.file_path} is empty`);
    ctx.log(
      `two stretches of an open clip carried: a file of each, ${made.map((c) => path.basename(c.file_path)).join(", ")}`,
    );
    await app.js(
      `${AT}
       const [x, y] = window.__drag;
       window.dispatchEvent(new PointerEvent("pointerup", at(x, y, 0)));`,
    );
    await until("the carry over", () => app.js(`return !document.querySelector(".carry-stack")`), 10_000);
    await nothingLeft("let go in the window");
    ctx.log("let go in the window: nothing left of them, the clip bar as it was");

    // Nothing picked, its picture held still: the stretch at the playhead carried, as an edit's is.
    await pickAt(1.75);
    await pickAt(0.25);
    await until("nothing picked", async () => (await picked()) === 0, 10_000);
    await app.js(
      `${AT}
       const frame = document.querySelector("section.edit-view .frame");
       const r = frame.getBoundingClientRect();
       const [x, y] = [r.left + r.width / 2, r.top + r.height / 2];
       frame.dispatchEvent(new PointerEvent("pointerdown", at(x, y, 1)));
       window.__drag = [x, y];`,
    );
    await until(
      "the open clip's picture held: a carry",
      () => app.js(`return !!document.querySelector(".carry-ghost")`),
      10_000,
    );
    await app.js(
      `${AT}
       const [x, y] = window.__drag;
       window.dispatchEvent(new PointerEvent("pointerup", at(x, y, 0)));
       document.querySelector("section.edit-view .frame").dispatchEvent(new MouseEvent("click", { bubbles: true }));`,
    );
    await until("the carry over", () => app.js(`return !document.querySelector(".carry-ghost")`), 10_000);
    await nothingLeft("its picture let go");
    ctx.log("its picture held: the stretch at the playhead carried, nothing left of it once let go");

    // Out of the window with the system's mouse: one drag with both files.
    const why = os.unavailable({ linuxOnly: "drags" });
    if (why) return ctx.leftOut(`the two dragged out of the window: ${why}`);
    if ((await picked()) !== 2) await pick();
    await app.js(
      `window.__dragsEnded = 0;
       window.__entered = [];
       const internals = window.__TAURI_INTERNALS__;
       const ended = internals.transformCallback(() => window.__dragsEnded++);
       await internals.invoke("plugin:event|listen", { event: "drag-ended", target: { kind: "Any" }, handler: ended });
       const entered = internals.transformCallback((e) => window.__entered.push(e.payload.paths ?? []));
       await internals.invoke("plugin:event|listen", { event: "tauri://drag-enter", target: { kind: "Any" }, handler: entered });
       performance.clearMarks();`,
    );
    const at = await os.rectOf(app, grabbed);
    const page = await os.windowRect(app);
    const [x, y] = [at.x + Math.round(at.w / 2), at.y + Math.round(at.h / 2)];
    // Down off the timeline first (along it, a press moves the piece), then out past the window's left edge.
    const steps = [
      ["down", x, y],
      ["wait", 100],
    ];
    for (let i = 1; i <= 4; i++) steps.push(["move", x, y + 30 * i], ["wait", 50]);
    for (let i = 1; i <= 10; i++) steps.push(["move", Math.round(x + (page.x - x) * (i / 10)), y + 120], ["wait", 50]);
    await os.gesture(steps);
    await until(
      "the system's drag",
      () => app.js(`return performance.getEntriesByName("drag-start").length > 0`),
      30_000,
    );
    const out = await madeForIt();
    await os.gesture([
      ["move", page.x + 40, y + 120],
      ["wait", 300],
      ["move", page.x + 80, y + 120],
      ["wait", 500],
    ]);
    const paths = await until(
      "the drag, back over the window",
      () => app.js(`return window.__entered.find((p) => p.length) ?? false`),
      10_000,
    ).catch(() => null);
    // Each under the name it's handed out by, in a folder named by its clip's
    // id beside its file, a hard link to it; in the order picked. (Looked at
    // before the drag is called off: their files go then.)
    const folderOf = (file) => file.replace(/(\/\d+)-\d+(\.[^./]*)$/, "$1$2").replace(/\.[^./]*$/, "");
    const same = (p, c) => path.dirname(p) === folderOf(c.file_path) && statSync(p).ino === statSync(c.file_path).ino;
    const held = paths?.length === 2 && out.every((c, i) => same(paths[i], c));
    await os.gesture([["key", "Escape"], ["wait", 300], ["up"]]);
    await until("the system's drag, over", () => app.js("return window.__dragsEnded"), 10_000);
    if (!paths) throw new Error("the drag never came back over the window with its files");
    if (!held)
      throw new Error(
        `the drag held ${JSON.stringify(paths)}, not names of ${JSON.stringify(out.map((c) => c.file_path))} in that order`,
      );
    ctx.log(`dragged out of the window: one drag with both files, as ${paths.map((p) => path.basename(p)).join(", ")}`);
    await nothingLeft("the drag called off");
    ctx.log("called off: nothing left of them, the clip bar as it was");
  },
};
