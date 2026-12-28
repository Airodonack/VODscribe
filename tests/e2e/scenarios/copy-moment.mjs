// The timestamp in the player's header copies a link to where the playhead
// is (Player.svelte `copyLink`), on a site's VOD: our test VOD on
// Twitch (or YouTube or Kick, with E2E_SITE=youtube or kick). Opened at its
// start and played, the stamp comes up with the time playing; after a click
// further on the timeline, it follows. Open on <site> beside it opens the
// same moment, and is a link to it, so it drags as one. Kick's links can't
// name a time: on Kick, both are the VOD's link with none. What's copied is read from the clipboard command as the
// page sends it (the app's IPC), not back from the system's clipboard, which
// the app may only write; what's opened from the opener's command, which
// goes no further (no browser opens).

import { Failed, MINUTE, until } from "../lib/app.mjs";

const SITES = {
  youtube: "https://www.youtube.com/watch?v=noa29qsTc4g",
  twitch: "https://www.twitch.tv/videos/2901646294",
  kick: "https://kick.com/airodonack/videos/01a1b43f-da70-76d4-88f2-d22fbea8ec73",
};
const SITE = process.env.E2E_SITE || "twitch";

/** The seconds in a link's time: YouTube's `t=75s`, Twitch's `t=0h1m15s`; null in a Kick link, which has none. */
function linkTime(url) {
  const t = new URL(url).searchParams.get("t") ?? "";
  if (SITE === "kick") {
    if (t) throw new Error(`a Kick link with a time, which Kick ignores: ${url}`);
    return null;
  }
  const parts = t.match(/^(?:(\d+)h)?(?:(\d+)m)?(?:(\d+)s?)?$/);
  if (!t || !parts) throw new Error(`no time in the copied link ${url}`);
  return (Number(parts[1] ?? 0) * 60 + Number(parts[2] ?? 0)) * 60 + Number(parts[3] ?? 0);
}

export default {
  name: "copy-moment",
  needs: ["network"],
  async run(app, ctx) {
    await app.toLibrary();
    await app.type('input[aria-label="VOD link"]', SITES[SITE]);
    await app.submit('input[aria-label="VOD link"]');
    const vod = await until(
      `the ${SITE} VOD in the library`,
      async () => {
        const error = await app.js(`return document.querySelector(".add-error")?.textContent.trim() ?? ""`);
        if (error) throw new Failed(`adding it: ${error}`);
        return (await app.invoke("list_vods")).find((v) => v.platform === SITE);
      },
      5 * MINUTE,
    );
    await app.openVod(vod.id);
    // What the page asks the clipboard to hold, noted as the command goes
    // out (to the app's IPC, as player-seek.mjs traces the player's).
    await app.js(`
      window.__copied = [];
      window.__opened = [];
      const fetch = window.fetch;
      window.fetch = (url, init) => {
        const command = decodeURIComponent(String(url)).split("/").pop();
        if (command === "plugin:clipboard-manager|write_text") window.__copied.push(JSON.parse(init.body).text);
        if (command === "plugin:opener|open_url") {
          window.__opened.push(JSON.parse(init.body).url);
          return Promise.resolve(new Response("null", { headers: { "Content-Type": "application/json" } }));
        }
        return fetch(url, init);
      };`);

    /** Clicks the stamp, then Open on <site>: what the stamp showed, and the
     *  links copied and opened, checked against the time playing. */
    const copy = async (what) => {
      const { shown, link, opened, href, played } = await until(
        `the stamp (${what})`,
        () =>
          app.js(`
            const stamp = document.querySelector("button.stamp");
            if (!stamp) return null;
            const seconds = (text) => text.split(":").reduce((total, part) => total * 60 + Number(part), 0);
            const shown = seconds(stamp.querySelector(".time").textContent);
            const played = seconds(document.querySelector("button.time .now > span:not(.widest)")?.textContent ?? "");
            const before = [window.__copied.length, window.__opened.length];
            stamp.click();
            const open = document.querySelector("a.open");
            open.click();
            await new Promise((r) => setTimeout(r, 300));
            return window.__copied.length > before[0] && window.__opened.length > before[1] &&
              { shown, link: window.__copied.at(-1), opened: window.__opened.at(-1), href: open.href, played };`),
        MINUTE,
      );
      const copied = linkTime(link);
      const open = linkTime(opened);
      ctx.log(`${what}: the bar at ${played} s, the stamp at ${shown} s, copied ${link}, opened ${opened}`);
      if (Math.abs(shown - played) > 2 || (copied !== null && Math.abs(copied - shown) > 1))
        throw new Error(`${what}: the bar was at ${played} s, the stamp showed ${shown} s and copied ${link}`);
      if (open !== copied && (open === null || copied === null || Math.abs(open - copied) > 1))
        throw new Error(`${what}: copied ${link} but Open on opened ${opened}`);
      if (href !== opened) throw new Error(`${what}: Open on opened ${opened} but links to ${href}`);
      const feedback = await app.js(`return document.querySelector("button.stamp .copied-text")?.textContent ?? ""`);
      if (feedback !== "Copied") throw new Error(`${what}: the stamp said "${feedback}", not Copied`);
      return copied ?? shown;
    };

    // 1. Opened at its start and played: the stamp is where it plays.
    await app.click('.bar button[aria-label="Play"]');
    await until("it to play a few seconds in", async () => (await app.shownTime()) >= 4, 2 * MINUTE);
    const first = await copy("playing from the start");

    // 2. A click further on the timeline: the stamp follows the playhead there.
    const target = await app.js(`
      const bar = document.querySelector(".scrubber");
      const box = bar.getBoundingClientRect();
      const at = { clientX: box.left + 0.6 * box.width, clientY: box.top + box.height / 2, button: 0,
                   bubbles: true, pointerId: 1, pointerType: "mouse", isPrimary: true };
      document.elementFromPoint(at.clientX, at.clientY).dispatchEvent(new PointerEvent("pointerdown", at));
      window.dispatchEvent(new PointerEvent("pointerup", at));
      return Number(bar.dataset.viewStart) + 0.6 * Number(bar.dataset.span);`);
    await until("the playhead at the click", async () => Math.abs((await app.shownTime()) - target) < 3, MINUTE);
    const second = await copy(`after a click at ${target.toFixed(1)} s`);
    if (second <= first) throw new Error(`the link after the click (${second} s) isn't past the first (${first} s)`);
  },
};
