// What there is still to download (desktop setup.rs `SetupStatus`), for
// App.svelte to show setup or the library.

import type { SetupStatus } from "./api";

/** Whether the tools are here, yt-dlp and ffmpeg, so the library shows. Deno, which setup downloads last and few VODs
 *  need, may come after, as a job, while the library is used. What transcribing needs isn't setup's: it's asked about
 *  at the first transcription (speechModel.svelte.ts `whenReady`). */
export const isSetUp = (setup: SetupStatus) => setup.yt_dlp && setup.ffmpeg;
