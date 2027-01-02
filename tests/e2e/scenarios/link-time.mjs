// A YouTube link with a time, pasted, opens its VOD paused at that moment,
// and the VOD's address is kept without it. Past the VOD's end it's a link
// like any other. Of several pasted at once, the one that opens does at its
// own time, and the others keep none. A VOD in the library already opens at
// the moment too, and goes on from where it was left when opened again.
//
// The site is a stand-in (lib/siteVod.mjs), each VOD a minute long, pasted by
// YouTube's own addresses, as only its links' times are read so: the app looks
// that name up, and asks YouTube for nothing, as its player loads only on Play.

import { MINUTE, until } from "../lib/app.mjs";
import { withSiteVods } from "../lib/siteVod.mjs";

const BOX = 'input[aria-label="VOD link"]';

export default {
  name: "link-time",
  async run(app, ctx) {
    await withSiteVods(ctx, async (app) => {
      await app.toLibrary();
      const find = async (id) => (await app.invoke("list_vods")).find((v) => v.platform_id === id);
      /** `links` pasted in the box and added: VOD `id` is open at `time`. */
      const paste = async (links, id, time) => {
        await app.type(BOX, links);
        await app.submit(BOX);
        const ready = () => app.js(`return !document.querySelector(arguments[0]).readOnly`, BOX);
        await until("the box ready again", ready, MINUTE);
        await openAt(id, time, `“${links}” pasted`);
      };
      /** Waits until VOD `id` is the one open, at `time`, and it's paused, its site's player not loaded. */
      const openAt = async (id, time, what) => {
        let now;
        await until(
          `${id} open at ${time} s`,
          async () => {
            const vod = await find(id);
            now = {
              open: await app.js(
                `return !!document.querySelector('.vod.selected[data-key="' + arguments[0] + '"]')`,
                vod?.id ?? "",
              ),
              time: await app.shownTime(),
              paused: await app.js(`return !!document.querySelector('.bar button[aria-label="Play"]')`),
              loaded: await app.js(`return !!document.querySelector(".stage iframe")`),
            };
            return now.open && now.time === time && now.paused && !now.loaded;
          },
          MINUTE,
        ).catch((e) => {
          throw new Error(`${e.message}: ${JSON.stringify(now)}`);
        });
        ctx.log(`${what}: ${id} is open at ${time} s`);
      };

      await paste("https://www.youtube.com/watch?v=xe2elinkone&t=30s", "xe2elinkone", 30);
      const { url } = await find("xe2elinkone");
      if (url !== "https://www.youtube.com/watch?v=xe2elinkone") throw new Error(`its address is kept as ${url}`);
      await ctx.checkpoint("opened-at-its-time");

      await paste("https://youtu.be/xe2elinktwo?t=9999", "xe2elinktwo", 0);
      await paste("https://youtu.be/xe2elinkthree?t=20 https://youtu.be/xe2elinkfour#t=0m50s", "xe2elinkthree", 20);
      await app.openVod((await find("xe2elinkfour")).id);
      await openAt("xe2elinkfour", 0, "picked from the library");

      // The first again, left at 30 s.
      await paste("https://youtu.be/xe2elinkone?t=10", "xe2elinkone", 10);
      await app.openVod((await find("xe2elinktwo")).id);
      await app.openVod((await find("xe2elinkone")).id);
      await openAt("xe2elinkone", 30, "picked from the library");
      if ((await app.invoke("list_vods")).length !== 4) throw new Error("a VOD was added twice");
    });
  },
  // What a person should see at each checkpoint (verify.mjs).
  expects: {
    "opened-at-its-time":
      "A VOD, A minute with Marlowe (YouTube · Marlowe, Open on YouTube), is open, its row selected in the library: the time under the player reads 0:30 of 1:00 with the play icon beside it, and the playhead stands halfway along the timeline.",
  },
};
