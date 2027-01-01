// What there is still to download (desktop setup.rs `SetupStatus`), for
// App.svelte to show setup or the library.

import type { SetupStatus } from "./api";

/** Whether the tools are here, yt-dlp and ffmpeg, so the library shows. The speech model comes after, as a job, while
 *  the library is used, and so may Deno, which setup downloads last and few VODs need. */
export const isSetUp = (setup: SetupStatus) => setup.yt_dlp && setup.ffmpeg;

/** Whether the speech model or Deno is still to come behind the library, for the page to ask for at each start
 *  (`api.downloadSpeechModel`): either can be here without the other, as each may fail or be canceled alone. */
export const moreToCome = (setup: SetupStatus) => isSetUp(setup) && !(setup.model && setup.js_runtime);
