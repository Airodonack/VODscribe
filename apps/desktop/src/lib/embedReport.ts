// What a site's frame and the page's end of it (embedBridge.ts) reported
// lately, for the tests: tests/e2e/scenarios/site-embed.mjs reads it on the
// window.

/** What's kept at most: the newest. */
const MOST = 300;

const reports: object[] = [];
(window as unknown as { __vodscribeEmbed: { reports: object[] } }).__vodscribeEmbed = { reports };

export function report(message: object) {
  reports.push(message);
  if (reports.length > MOST) reports.splice(0, reports.length - MOST);
}
