// What's outlined is what the keys act on, and the playhead goes on from where
// it is. With . held on a VOD the frame number under the player runs, before
// the key is let go. In an edit of two short pieces and a long one, a short
// one's bar is clicked, which beside the long one is nearly all edges, so its
// edge is selected; then the long one's bar: Delete takes the long one, not
// the one before it, and after Ctrl+Z a click on its bar and Ctrl+X cut it,
// nothing else selected. A chapter clicked and played on from: . steps on
// from where it stopped, and the chapter stays. Last, a VOD added opens and is
// picked as if clicked: Ctrl+clicks add to it.
//
// The clipboard is the page's: its plugin's write is answered in the page
// (as in copy-paste.mjs), so the system's is never touched.

import path from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

import { MINUTE, until } from "../lib/app.mjs";
import { minute, videos } from "../lib/fixtures.mjs";

/** How long . is held, and how often it repeats: a usual keyboard's 30 a second. */
const HELD = 1500;
const EVERY = 33;

export default {
  name: "picked-piece",
  async run(app, ctx) {
    const dir = path.join(ctx.out, "fixtures");
    const files = videos(dir);
    await app.toLibrary();
    const [long] = await app.addFiles([minute(dir)]);
    await app.openVod(long.id);
    if (!(await app.invoke("player_available"))) ctx.skip("no player of the app's own here");
    const pictured = () =>
      until(
        "the player's picture",
        async () => (await app.invoke("player_set_speed", { speed: 1 }).catch(() => null))?.shown != null,
        MINUTE,
      );
    await pictured();

    // . held: the frame number runs meanwhile.
    if (!(await app.js(`return !!document.querySelector(".bar button.time .stack")`)))
      await app.click(".bar button.time");
    const counted = await app.js(
      `const [held, every] = arguments;
       const shown = () => document.querySelector("button.time .now > span:not(.widest)").textContent;
       const seen = new Set();
       const began = performance.now();
       for (let n = 0; performance.now() - began < held; n++) {
         document.body.dispatchEvent(new KeyboardEvent("keydown", { key: ".", repeat: n > 0, bubbles: true, cancelable: true }));
         await new Promise((r) => setTimeout(r, every));
         seen.add(shown());
       }
       return [...seen];`,
      HELD,
      EVERY,
    );
    if (counted.length < 10)
      throw new Error(`. held for ${HELD} ms, the frame number showed only ${counted.join(", ")}`);
    ctx.log(`. held for ${HELD} ms: ${counted.length} frame numbers shown, to ${counted.at(-1)}`);

    // The edit: two short pieces, then 50 seconds.
    const edit = await app.invoke("create_edit");
    const range = (start, end) => ({ kind: "range", vodId: long.id, start, end });
    await app.invoke("put_in_edit", {
      editId: edit.id,
      bar: false,
      items: [range(2, 2.6), range(4, 4.6), range(8, 58)],
    });
    await app.click(`.vod.edit[data-key="-${edit.id}"] button.main`);
    const pieces = async () => (await app.invoke("get_edit", { id: edit.id })).pieces.map((p) => p.start);
    const bands = (n) =>
      until(
        `${n} pieces drawn`,
        () => app.js(`return document.querySelectorAll(".piece").length === arguments[0]`, n),
        MINUTE,
      );
    await bands(3);
    await pictured();
    /** Presses at the middle of `selector`'s `at`th. */
    const press = (selector, at) =>
      app.js(
        `const box = document.querySelectorAll(arguments[0])[arguments[1]].getBoundingClientRect();
         const at = { clientX: box.left + box.width / 2, clientY: box.top + box.height / 2, button: 0, bubbles: true, cancelable: true, pointerId: 1, pointerType: "mouse", isPrimary: true };
         document.elementFromPoint(at.clientX, at.clientY).dispatchEvent(new PointerEvent("pointerdown", { ...at, buttons: 1 }));
         window.dispatchEvent(new PointerEvent("pointerup", at));`,
        selector,
        at,
      );
    const outlined = (n) =>
      until(
        `piece ${n + 1} outlined`,
        () => app.js(`return !!document.querySelectorAll(".piece")[arguments[0]]?.classList.contains("selected")`, n),
        10_000,
      );
    const playsNow = (starts, what) =>
      until(
        what,
        async () => {
          const now = await pieces();
          if (now.join() === starts.join()) return true;
          throw new Error(`the pieces begin at ${now.join(", ")} s`);
        },
        10_000,
      );
    await press(".piece", 1);
    await until(
      "the short piece's edge selected",
      () => app.js(`return !!document.querySelector(".scrubber .selection")`),
      10_000,
    );
    await press(".piece", 2);
    await outlined(2);
    await app.key("Delete");
    await playsNow([2, 4], "Delete to take the long piece, the one clicked");
    await app.key("z", { cmd: true });
    await playsNow([2, 4, 8], "Ctrl+Z to put it back");
    await bands(3);

    // Its bar clicked and Ctrl+X, nothing else selected.
    await app.js(
      `const fetch = window.fetch;
       window.fetch = (url, init) =>
         decodeURIComponent(String(url)).endsWith("plugin:clipboard-manager|write_text")
           ? Promise.resolve(new Response("null", { headers: { "Content-Type": "application/json", "Tauri-Response": "ok" } }))
           : fetch(url, init);`,
    );
    await press(".piece", 2);
    await outlined(2);
    await app.key("x", { cmd: true });
    await playsNow([2, 4], "Ctrl+X to cut the piece clicked");
    await app.key("z", { cmd: true });
    await playsNow([2, 4, 8], "Ctrl+Z to put it back");
    await bands(3);
    ctx.log("the long piece's bar clicked after the short one's: Delete and Ctrl+X took the long one");

    // A chapter clicked, played on from, then . pressed.
    const chapter = await app.invoke("add_mark", { vodId: long.id, time: 10, kind: "chapter" });
    await app.openVod(long.id);
    await until("the chapter drawn", () => app.js(`return !!document.querySelector(".chapter[data-chapter]")`), 10_000);
    await pictured();
    await press(".chapter[data-chapter]", 0);
    await app.click('.bar button[aria-label="Play"]');
    await sleep(2000);
    await app.key(".");
    await until(
      "it to stop",
      () => app.js(`return !!document.querySelector('.bar button[aria-label="Play"]')`),
      10_000,
    );
    await until("its picture", async () => !(await app.settling()), 10_000);
    const { time } = await app.invoke("player_set_speed", { speed: 1 });
    if (time < 10.5) throw new Error(`. went back to the chapter: at ${time} s`);
    const [mark] = await app.invoke("list_marks", { vodId: long.id });
    if (mark.start !== chapter.start) throw new Error(`the chapter moved from ${chapter.start} to ${mark.start} s`);
    ctx.log(`. pressed ${(time - 10).toFixed(2)} s past the chapter clicked: a frame on from there`);

    // One more VOD added, then the first Ctrl+clicked.
    const [added] = await app.addFiles([files.video]);
    const picked = () =>
      app.js(
        `return [...document.querySelectorAll('.library-list [aria-selected="true"]')].map((r) => Number(r.dataset.key))`,
      );
    await until("the VOD added open and picked", async () => (await picked()).join() === String(added.id), 10_000);
    await app.js(
      `const mac = /Mac/.test(navigator.platform);
       document.querySelector('.vod[data-key="' + arguments[0] + '"] button.main')
         .dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, ctrlKey: !mac, metaKey: mac, detail: 1 }))`,
      long.id,
    );
    await until("both picked", async () => (await picked()).length === 2, 10_000);
    ctx.log("a VOD added is picked: a Ctrl+click adds to it");
  },
};
