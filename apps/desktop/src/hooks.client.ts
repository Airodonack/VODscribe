// Before the page starts: what nothing catches goes to the app's log
// (uncaught.ts), and the choices it remembers are read, which modules read as
// they load (stored.ts).
import { start } from "#lib/stored.ts";
import { logUncaught } from "#lib/uncaught.ts";

logUncaught(window);

export const init = start;
