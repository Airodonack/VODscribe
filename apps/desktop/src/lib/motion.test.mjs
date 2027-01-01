// What the styles move, still where the system asks for less movement
// (motion.ts): each transition of a size or a place, and each animation that
// moves, is put out or slowed in the same component's own rule for it.
// node --test apps/desktop/src/lib/motion.test.mjs
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { test } from "node:test";
import postcss from "postcss";

/** What moves as it changes, rather than fades. */
const MOVES = /^(all|transform|translate|scale|rotate|left|right|top|bottom|inset|width|height|margin|stroke-dash)/;
const folder = new URL("./", import.meta.url);

/** The rules of `css` that move something (a transition's, an animation's), and those said again for less movement.
 *  @param {string} css */
function moving(css) {
  const root = postcss.parse(css);
  const moves = new Set();
  root.walkAtRules("keyframes", (frames) =>
    frames.walkDecls((d) => void (MOVES.test(d.prop) && moves.add(frames.params.replace("-global-", "")))),
  );
  /** @type {{ selector: string, prop: string }[]} */
  const found = [];
  const still = new Set();
  root.walkDecls(/^(transition|animation)/, (d) => {
    const { selector, parent } = /** @type {import("postcss").Rule} */ (d.parent);
    const prop = d.prop.split("-")[0];
    if (parent?.type === "atrule" && /prefers-reduced-motion: reduce/.test(String(parent)))
      return void still.add(`${selector} ${prop}`);
    const names = postcss.list.comma(d.value).map((v) => postcss.list.space(v)[0]);
    if (names.some((n) => (prop === "animation" ? moves.has(n) : MOVES.test(n)))) found.push({ selector, prop });
  });
  return { found, still };
}

test("what moves in each component's styles says what it does with less movement asked for", () => {
  let count = 0;
  for (const file of readdirSync(folder).filter((f) => f.endsWith(".svelte"))) {
    const style = readFileSync(new URL(file, folder), "utf8").match(/<style>([^]*)<\/style>/)?.[1];
    if (!style) continue;
    const { found, still } = moving(style);
    count += found.length;
    for (const { selector, prop } of found)
      assert.ok(still.has(`${selector} ${prop}`), `${file}: ${selector}'s ${prop}`);
  }
  assert.ok(count >= 9, `${count} found`);
});

test("a fade isn't movement; a width, a turn and a slide are", () => {
  const css = `@keyframes fade { 50% { opacity: 0 } } @keyframes turn { to { transform: rotate(1turn) } }
    .a { animation: fade 1s; transition: opacity 1s, background 1s } .b { animation: turn 1s }
    .c { transition: opacity 1s, width 1s } .d { transition: none }
    @media (prefers-reduced-motion: reduce) { .b { animation: none } }`;
  const { found, still } = moving(css);
  assert.deepEqual(found, [
    { selector: ".b", prop: "animation" },
    { selector: ".c", prop: "transition" },
  ]);
  assert.deepEqual([...still], [".b animation"]);
});
