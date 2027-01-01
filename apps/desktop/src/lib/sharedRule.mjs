// The rules the page and crates/core each have a copy of (the page can't ask
// for them before it draws, and the website has no core), for the tests of
// the page's copies: each rule's table of cases, crates/core/tests/data/rule-<name>.json,
// which the core's tests read too (crates/core src/tests/shared_rule.rs).
import { readFileSync } from "node:fs";

/** @typedef {Record<string, any>} Case a case's `about` says what it is; the rest is the table's own. */

/**
 * Rule `name`'s table: `kept`, the cases the page answers as it says (those both sides do, and those only the
 * app gets wrong); `broken`, those the page answers otherwise, for a test skipped till it's fixed; and the
 * whole `table`.
 * @param {string} name
 * @returns {{ kept: Case[], broken: Case[], table: Record<string, any> }}
 */
export function sharedRule(name) {
  const file = new URL(`../../../../crates/core/tests/data/rule-${name}.json`, import.meta.url);
  const table = JSON.parse(readFileSync(file, "utf8"));
  /** @type {{ cases: Case[], apart: Case[] }} */
  const { cases = [], apart = [] } = table;
  return {
    kept: [...cases, ...apart.filter((c) => c.wrong !== "page")],
    broken: apart.filter((c) => c.wrong === "page"),
    table,
  };
}
