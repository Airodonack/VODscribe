// The rules the page and crates/core each have a copy of (the page can't ask
// for them before it draws, and the website has no core), for the tests of
// the page's copies: each rule's table of cases, crates/core/tests/data/rule-<name>.json,
// which the core's tests read too (crates/core src/tests/shared_rule.rs).
import { readFileSync } from "node:fs";

/** @typedef {Record<string, any>} Case a case's `about` says what it is; the rest is the table's own. */

/**
 * Rule `name`'s table; its `cases` are what both sides answer as they say.
 * @param {string} name
 * @returns {Record<string, any> & { cases: Case[] }}
 */
export function sharedRule(name) {
  const file = new URL(`../../../../crates/core/tests/data/rule-${name}.json`, import.meta.url);
  return JSON.parse(readFileSync(file, "utf8"));
}
