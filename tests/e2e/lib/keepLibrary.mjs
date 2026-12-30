// Keeps a library a release left as a fixture (fixtures/make-*.mjs): its
// folders made placeholders, and nothing of the computer it was made on in it.

import { copyFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { hostname, tmpdir, userInfo } from "node:os";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";

import { swapFolders } from "./data.mjs";

const FIXTURES = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "fixtures");

/** What names this computer or its user: none of it may be in a fixture. */
function namesHere() {
  const { username, homedir } = userInfo();
  return [process.env.HOME, process.env.USERPROFILE, process.env.USER, username, homedir, hostname()].filter(Boolean);
}

/** Throws if `bytes` (the fixture `what`'s) has one of `names` in it, in any case. */
function leavesNoTrace(what, bytes, names) {
  // Bytes, not text: a database isn't one, and a name's letters may take several.
  const lower = (text) => Buffer.from(text.toLowerCase(), "utf8").toString("latin1");
  const all = lower(bytes.toString("utf8"));
  for (const name of names) if (all.includes(lower(name))) throw new Error(`${what} still has "${name}" in it`);
}

/**
 * Keeps the library at `library` (its app stopped) and `settings` (a file's
 * text) as fixtures/library-<version>.sqlite and settings-<version>.json,
 * each folder of `places` ({ folder: placeholder }) in the library made its
 * placeholder. They're put there last, once nothing of this computer is left
 * in them: refused, the fixtures are as they were. Where the library is.
 */
export function keepLibrary(
  library,
  settings,
  version,
  places = {},
  { fixtures = FIXTURES, names = namesHere() } = {},
) {
  const tmp = mkdtempSync(path.join(tmpdir(), "keep-library-"));
  try {
    const live = new DatabaseSync(library);
    // Its write-ahead log folded in.
    live.exec("PRAGMA wal_checkpoint(TRUNCATE)");
    live.close();
    const file = path.join(tmp, "library.sqlite");
    copyFileSync(library, file);
    const copy = new DatabaseSync(file);
    swapFolders(copy, places);
    // What was deleted goes from the file too.
    copy.exec("VACUUM");
    copy.close();
    const bytes = readFileSync(file);
    leavesNoTrace(`library-${version}.sqlite`, bytes, names);
    leavesNoTrace(`settings-${version}.json`, Buffer.from(settings), names);
    const out = path.join(fixtures, `library-${version}.sqlite`);
    writeFileSync(out, bytes);
    writeFileSync(path.join(fixtures, `settings-${version}.json`), settings);
    return out;
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
}
