// The color-mix() fallbacks (colorMix.js), and the page's own styles as the
// build makes them with those: node --test apps/desktop/colorMix.test.mjs
import assert from "node:assert/strict";
import { globSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import postcss from "postcss";
import { compile, preprocess } from "svelte/compiler";
import { colorMix, colorMixFallbacks, colorMixStyles } from "./colorMix.js";

const SUPPORTS = "@supports not (color: color-mix(in srgb, red, red))";

/** What a web view without color-mix goes by after the first rule of `css`: the rule in the @supports that follows it.
 * @param {string} css @returns {{ selector: string, lines: string[] }} */
function fallback(css) {
  const [, supports] = postcss.parse(colorMixFallbacks(css)).nodes;
  assert.ok(supports?.type === "atrule" && `@supports ${supports.params}` === SUPPORTS, String(supports));
  const [rule, more] = supports.nodes ?? [];
  assert.ok(rule?.type === "rule" && !more, String(supports));
  return { selector: rule.selector, lines: rule.nodes.map(String) };
}

/** The fallback of `value`, a color's. @param {string} value */
const colorFor = (value) =>
  fallback(`.a { color: ${value}; }`)
    .lines.join()
    .replace(/^color: /, "");

test("colour tokens get rgb triplets beside them", () => {
  const out = colorMixFallbacks(":root { --accent: #4f46e5; --white: #fff; --gap: 4px; }");
  assert.match(out, /--accent-rgb: 79 70 229;/);
  assert.match(out, /--white-rgb: 255 255 255;/);
  assert.doesNotMatch(out, /--gap-rgb/);
});

test("a mix with transparent falls back to the same colour at that alpha", () => {
  const out = colorMixFallbacks(".a { background: color-mix(in srgb, var(--accent) 18%, transparent); }");
  assert.ok(out.includes(`${SUPPORTS} {`), out);
  assert.match(out, /\.a \{ background: rgb\(var\(--accent-rgb\) \/ 0\.18\); \}/);
  // The original stays first, for web views that have color-mix.
  assert.ok(out.indexOf("color-mix(in srgb, var(--accent)") < out.indexOf(SUPPORTS));
});

test("a hex colour mixed with transparent becomes rgb at that alpha", () => {
  const out = colorMixFallbacks(".a { box-shadow: inset 0 0 0 1px color-mix(in srgb, #000 38%, transparent); }");
  assert.match(out, /box-shadow: inset 0 0 0 1px rgb\(0 0 0 \/ 0\.38\)/);
});

test("a mix of two colours falls back to the larger share", () => {
  const out = colorMixFallbacks(
    ".a { border-color: color-mix(in srgb, var(--accent) 55%, var(--border)); color: color-mix(in srgb, var(--event) 18%, var(--text)); }",
  );
  assert.match(out, /border-color: var\(--accent\);/);
  assert.match(out, /color: var\(--text\);/);
});

test("custom properties get their fallback in the @supports block too", () => {
  const out = colorMixFallbacks(".bar { --unplayed: color-mix(in srgb, var(--muted) 50%, transparent); }");
  assert.match(out, /\.bar \{ --unplayed: rgb\(var\(--muted-rgb\) \/ 0\.5\); \}/);
});

test("rules inside @media keep their fallback inside it", () => {
  const out = colorMixFallbacks(
    "@media (max-width: 9px) { .b { color: color-mix(in srgb, var(--accent) 60%, transparent); } }",
  );
  const [media, more] = postcss.parse(out).nodes;
  assert.ok(media.type === "atrule" && media.name === "media" && !more, out);
  const [rule, supports] = (media.nodes ?? []).map(String);
  assert.match(rule, /^\.b \{ color: color-mix/);
  assert.ok(supports.startsWith(SUPPORTS), out);
});

test("what a rule says after a mix still goes over it in the fallback", () => {
  // The spinner's ring (Spinner.svelte): its top, which turns, after the faded border.
  const { lines } = fallback(
    ".s { width: 9px; border: 2px solid color-mix(in srgb, currentColor 22%, transparent); border-top-color: currentColor; }",
  );
  assert.deepEqual(lines, ["border: 2px solid transparent", "border-top-color: currentColor"]);
});

test("a fallback keeps every selector, every mix of a value, and !important", () => {
  const { selector, lines } = fallback(
    ".a:hover, .b { background: linear-gradient(color-mix(in srgb, #000 10%, transparent), color-mix(in srgb, #fff 20%, transparent)) !important; }",
  );
  assert.equal(selector, ".a:hover, .b");
  assert.deepEqual(lines, ["background: linear-gradient(rgb(0 0 0 / 0.1), rgb(255 255 255 / 0.2)) !important"]);
});

test("the shares of a mix are told whichever colour has one", () => {
  assert.equal(colorFor("color-mix(in srgb, var(--a), var(--b))"), "var(--a)", "an even mix: the first");
  assert.equal(colorFor("color-mix(in srgb, var(--a), var(--b) 80%)"), "var(--b)");
  assert.equal(colorFor("color-mix(in srgb, var(--a), var(--b) 20%)"), "var(--a)");
  assert.equal(colorFor("color-mix(in srgb, transparent 80%, var(--b))"), "rgb(var(--b-rgb) / 0.2)");
  assert.equal(colorFor("color-mix(in srgb, transparent, var(--b) 70%)"), "rgb(var(--b-rgb) / 0.7)");
});

test("a colour that can't be faded falls back to transparent below half", () => {
  const out = colorMixFallbacks(".s { border: 2px solid color-mix(in srgb, currentColor 22%, transparent); }");
  assert.match(out, /border: 2px solid transparent;/);
  assert.equal(colorFor("color-mix(in srgb, currentColor 60%, transparent)"), "currentColor", "itself from half up");
});

test("stylesheets without color-mix or tokens come back unchanged", () => {
  const css = ".a { color: red; }";
  assert.equal(colorMixFallbacks(css), css);
});

test("a token that's another token takes that one's triplet", () => {
  const out = colorMixFallbacks(":root { --accent: #3366ff; --chapter: var(--accent); }");
  assert.match(out, /--chapter: var\(--accent\);\s*--chapter-rgb: var\(--accent-rgb\);/);
  // In a stylesheet with nothing else to do too.
  assert.match(colorMixFallbacks(".a { --event: var(--accent); }"), /--event-rgb: var\(--accent-rgb\);/);
});

test("the build gives the fallbacks to the stylesheets it loads, and to nothing else", () => {
  const css = ".a { color: color-mix(in srgb, #000 10%, transparent); }";
  const transform = /** @type {(code: string, id: string) => { code: string } | null} */ (colorMix().transform);
  for (const id of ["/src/app.css", "/src/app.css?used"])
    assert.equal(transform(css, id)?.code, colorMixFallbacks(css));
  for (const id of ["/src/lib/cuts.ts", "/src/css.js", "/node_modules/x/x.css"])
    assert.equal(transform(css, id), null, id);
});

test("a step of @keyframes gets its fallback in a whole copy after them", () => {
  const out = colorMixFallbacks(
    "@keyframes glow { from { background: color-mix(in srgb, var(--accent) 24%, transparent); } to { color: red; } }",
  );
  const [first, supports] = postcss.parse(out).nodes;
  assert.equal(first.toString(), out.slice(0, first.toString().length), "the original first");
  assert.doesNotMatch(first.toString(), /@supports/, "an @supports among the steps, where it's ignored");
  assert.match(
    supports.toString(),
    /^@supports not \(.*\) \{\s*@keyframes glow \{ from \{ background: rgb\(var\(--accent-rgb\) \/ 0\.24\); \} to \{ color: red; \} \}\s*\}$/s,
  );
});

const root = fileURLToPath(new URL("..", import.meta.url));
/** Every component of the app's page and the website's: its source, and its styles as the build has them. */
const components = await Promise.all(
  globSync("{desktop,site}/src/**/*.svelte", { cwd: root }).map(async (name) => {
    const { code } = await preprocess(readFileSync(root + name, "utf8"), colorMixStyles);
    const { css } = compile(code, { filename: name, generate: "client", css: "external" });
    return { name, code, css: postcss.parse(css?.code ?? "") };
  }),
);
const app = postcss.parse(colorMixFallbacks(readFileSync(root + "desktop/src/app.css", "utf8")));

test("every animation has its keyframes, by the name the build gives them", () => {
  assert.ok(components.length > 50, "the components are found");
  for (const { name, css } of components) {
    /** @type {Set<string>} */
    const made = new Set();
    css.walkAtRules("keyframes", (steps) => void made.add(steps.params));
    css.walkDecls(/^animation(-name)?$/, (decl) => {
      if (decl.value === "none") return;
      assert.ok(
        decl.value.split(/\s+/).some((word) => made.has(word)),
        `${name}: \`${decl}\` names no keyframes (${[...made].join(", ")})`,
      );
    });
  }
});

test("text in a color of its own is held where it can be read, never shown as it is", () => {
  /** The theme's colors, chosen for its grounds; any other (a chatter's, an event's) can be as light or as dark. */
  const tokens = new Set();
  app.walkDecls(/^--/, (decl) => void tokens.add(decl.prop));
  const clamp = "clamp(var(--author-floor), l, var(--author-ceiling))";
  for (const { name, code } of components)
    assert.doesNotMatch(code, /\sstyle:color[\s=>]/, `${name}: a color in the markup, not through app.css`);
  for (const { name, css } of [...components, { name: "app.css", css: app }])
    css.walkDecls("color", (decl) => {
      const own = [...decl.value.matchAll(/var\((--[\w-]+)/g)].filter(([, color]) => !tokens.has(color));
      if (own.length) assert.ok(decl.value.includes(clamp), `${name}: \`${decl}\` is shown as it is`);
    });
});

test("a color set in a component's markup has its triplet beside it, for the fallbacks that fade it", () => {
  /** @type {Set<string>} */
  const tokens = new Set();
  app.walkDecls(/^--.*-rgb$/, (decl) => void tokens.add(decl.prop));
  for (const { name, code, css } of components)
    css.walkDecls((decl) => {
      for (const [, color] of decl.value.matchAll(/var\((--[\w-]+)-rgb\)/g)) {
        const set = (/** @type {string} */ prop) => code.split(`style:${prop}=`).length - 1;
        if (set(color)) assert.equal(set(`${color}-rgb`), set(color), `${name}: ${color} is set without ${color}-rgb`);
        else assert.ok(tokens.has(`${color}-rgb`), `${name}: nothing sets ${color}-rgb`);
      }
    });
});
