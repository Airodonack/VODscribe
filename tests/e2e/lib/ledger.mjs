// The flake ledger (tests/e2e/flaky.json): the failures known to come now
// and then from the computer or the runner, not from what the scenario
// checks. One of them, and no other, gets its scenario a second try.
//
// flaky.json: { "<scenario>": { on, says, why } }: the system as node names
// it (linux, darwin, win32), words of the failure's message, and what
// happened, where and when.

import { readFileSync } from "node:fs";

/** The ledger in `file`; throws for an entry that doesn't say on which system, with what words, and why. */
export function readLedger(file) {
  const ledger = JSON.parse(readFileSync(file, "utf8"));
  for (const [name, entry] of Object.entries(ledger))
    if (!["linux", "darwin", "win32"].includes(entry?.on) || !entry.says || !entry.why)
      throw new Error(`${file}: ${name} needs "on" (linux, darwin or win32), "says" (words of its failure) and "why"`);
  return ledger;
}

/**
 * The entry that gives scenario `name` a second try after `result` (its
 * failed one, as results.json has it), or null. Never after a crash or a
 * hang of the app, whatever else was said.
 */
export function secondTry(ledger, name, result, platform = process.platform) {
  const entry = Object.hasOwn(ledger, name) ? ledger[name] : null;
  if (!entry || result.badEnds || entry.on !== platform) return null;
  return result.error.includes(entry.says) ? entry : null;
}
