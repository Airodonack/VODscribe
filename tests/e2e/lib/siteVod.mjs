// VODs "from a site", added by their link without the network: yt-dlp is a
// stand-in in the data folder's bin (the real one put back after) that
// answers any lookup as a YouTube video whose id is the link's last part, a
// minute long, of channel Marlowe (@marlowe) (or a Dailymotion one, for a
// link to /dailymotion/<id>, its channel's page named), and does nothing
// else: it has no chat replay, and a download fails. Asked again at the
// address it gave for the video, it answers for the same one, or, while
// told to (`siteSaysGone`), says the video's gone. YouTube's,
// as the file host is asked only about Twitch's, YouTube's and Kick's VODs,
// and YouTube's chat comes through yt-dlp alone; the answer names no
// thumbnail and its player loads only on Play, so adding one reaches nothing
// outside this computer. Links are on a name that never resolves
// (.invalid), as the stand-in never looks.

import { chmodSync, existsSync, renameSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";

import { Failed, MINUTE, until } from "./app.mjs";
import { dataDirs, putBackYtDlp, YT_DLP_STAND_IN } from "./data.mjs";
import * as os from "./os.mjs";

/** A yt-dlp answering `-J <link>` as YouTube's (or Dailymotion's) video of the link's last part. */
const STAND_IN = `#!/bin/sh
# The e2e tests' ${YT_DLP_STAND_IN} (tests/e2e/lib/siteVod.mjs).
json=0; chat=0; link=""
for arg in "$@"; do
  [ "$arg" = "-J" ] && json=1
  [ "$arg" = "--write-subs" ] && chat=1
  link="$arg"
done
# A chat replay asked for: none written, as for a video that wasn't a livestream.
[ "$chat" = 1 ] && exit 0
[ "$json" = 1 ] || exit 1
# The site says the video's gone while a file named as this one and ".gone" is beside it (\`siteSaysGone\`).
[ -e "$0.gone" ] && { echo "ERROR: [youtube] \${link##*/}: Video unavailable" >&2; exit 1; }
# A VOD's own address, as the site gave it when it was added, asks for the same video.
id="\${link##*/}"
id="\${id#watch?v=}"
rest="\${link%/*}"
case "\${rest##*/}" in
  dailymotion|video) printf '{"id":"%s","extractor_key":"Dailymotion","webpage_url":"https://www.dailymotion.com/video/%s","title":"A minute with Marlowe","channel":"Marlowe","channel_url":"https://www.dailymotion.com/marlowe","duration":60}\\n' "$id" "$id" ;;
  *) printf '{"id":"%s","extractor_key":"Youtube","webpage_url":"https://www.youtube.com/watch?v=%s","title":"A minute with Marlowe","channel":"Marlowe","uploader":"Marlowe","uploader_id":"@marlowe","uploader_url":"https://www.youtube.com/@marlowe","duration":60}\\n' "$id" "$id" ;;
esac
`;

/** Has the stand-in (`withSiteVods`) say every video is gone, or, with `gone` false, answer again. */
export function siteSaysGone(gone) {
  const marker = path.join(dataDirs().at(-1), "bin", "yt-dlp.gone");
  if (gone) writeFileSync(marker, "");
  else rmSync(marker, { force: true });
}

/** The link the stand-in answers for VOD `id`: YouTube's, or `site`'s ("dailymotion"). */
export const linkTo = (id, site = null) => `https://vods.example.invalid/${site ? `${site}/` : ""}${id}`;

/**
 * Runs `fn(app)` with the stand-in in place: the app is started again with
 * it. When `fn` is done or fails, the real yt-dlp is back in its place under
 * that same app, which runs on. Skips where a shell script can't stand in
 * (Windows).
 */
export async function withSiteVods(ctx, fn) {
  if (process.platform === "win32") ctx.skip("the stand-in yt-dlp is a shell script");
  await ctx.quit();
  const bin = path.join(dataDirs().at(-1), "bin");
  const ytDlp = path.join(bin, "yt-dlp");
  const real = path.join(bin, "yt-dlp.e2e-real");
  // A stand-in a killed run left is no real one to move aside and put back after.
  const putBack = putBackYtDlp(bin);
  if (putBack) ctx.log(putBack);
  // Moved aside, not written over: the tools in bin may be links to a seed's.
  if (existsSync(ytDlp)) renameSync(ytDlp, real);
  writeFileSync(ytDlp, STAND_IN);
  chmodSync(ytDlp, 0o755);
  try {
    return await fn(await ctx.start());
  } finally {
    rmSync(ytDlp, { force: true });
    rmSync(`${ytDlp}.gone`, { force: true });
    if (existsSync(real)) renameSync(real, ytDlp);
  }
}

/**
 * The test channel's VOD on each site (the project's own uploads): the only
 * ones the tests open there. Twitch's is a highlight, which it keeps; Kick
 * keeps a VOD about a week: streamed again, its link changes here.
 */
export const TEST_VODS = {
  twitch: { id: "2971289997", link: "https://www.twitch.tv/videos/2971289997" },
  youtube: { id: "noa29qsTc4g", link: "https://www.youtube.com/watch?v=noa29qsTc4g" },
  kick: {
    id: "01a2a87f-ceb0-73c6-9b45-77ab5409cfb3",
    link: "https://kick.com/airodonack/videos/01a2a87f-ceb0-73c6-9b45-77ab5409cfb3",
  },
};

/**
 * Adds the VOD at `link` as pasted in the library's box: the VOD of
 * `platform`'s video `id` once it's in the library, within `ms` (a site's
 * own lookup, over the network, can take minutes). What the box says went
 * wrong fails it at once.
 */
export async function addByLink(app, link, platform, id, ms = MINUTE) {
  await app.toLibrary();
  await app.type('input[aria-label="VOD link"]', link);
  await app.submit('input[aria-label="VOD link"]');
  return until(
    `${platform}'s VOD ${id} in the library`,
    async () => {
      const error = await app.js(`return document.querySelector(".add-error")?.textContent.trim() ?? ""`);
      if (error) throw new Failed(`adding ${link}: ${error}`);
      // Twitch's VOD ids come from yt-dlp as "v" and the number (platform.ts twitchNumber).
      const number = (v) => v.platform_id.replace(/^v(?=\d)/, "");
      return (await app.invoke("list_vods")).find((v) => v.platform === platform && number(v) === id);
    },
    ms,
  );
}

/** Adds the stand-in's VOD `id` (YouTube's, or `site`'s) by its link, as pasted in; the VOD, once in the library. */
export const addSiteVod = (app, id, site = null) => addByLink(app, linkTo(id, site), site ?? "youtube", id);

/** Adds the test channel's VOD on `site` (`TEST_VODS`) by its link, over the network; the VOD, once in the library. */
export const addTestVod = (app, site) => addByLink(app, TEST_VODS[site].link, site, TEST_VODS[site].id, 5 * MINUTE);

/** Presses the bar's Play with the system's pointer where there is one: a site's player may only start for a real click. */
export async function pressPlay(app) {
  if (os.unavailable()) return app.click('.bar button[aria-label="Play"]');
  os.activate();
  const play = await os.rectOf(app, '.bar button[aria-label="Play"]');
  os.click(play.x + play.w / 2, play.y + play.h / 2, play.scale);
}

/** The dialog offering a VOD's VODscription (its published annotations), by its title. */
export const OFFER = '[role="dialog"][aria-label="VODscription found"]';

/** Whether the offer (`OFFER`) is showing. */
export const offerShown = (app) => app.js(`return !!document.querySelector(arguments[0])`, OFFER);
