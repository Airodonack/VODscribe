// A component of the page (`.svelte`) rendered as text under node, with
// everything it imports faked: what a spec doesn't give answers anything asked
// of it, and shows nothing. For the words a component says by its state; one
// rendered so runs no effects and hears no events.
import { register } from "node:module";
import { render } from "svelte/server";

const hooks = `
import { readFile } from "node:fs/promises";
import { compile } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const faked = /[?]faked$/;
export async function resolve(specifier, context, next) {
  if (!faked.test(context.parentURL ?? "") || /^svelte(\\/|$)/.test(specifier)) return next(specifier, context);
  return { url: "fake:" + specifier + "|" + context.parentURL, shortCircuit: true };
}
export async function load(url, context, next) {
  const module = (source) => ({ format: "module", source, shortCircuit: true });
  if (url.startsWith("fake:")) {
    const [specifier, parent] = url.slice(5).split("|");
    const from = \`globalThis.componentFakes[\${JSON.stringify(specifier)}]\`;
    // Every name the component takes from it, and what it has by default: another component, showing nothing.
    const names = new Set();
    for (const [, list, path] of compiled.get(parent).matchAll(/import[^{}"']*[{]([^}]*)[}]\\s*from\\s*["']([^"']+)["']/g))
      if (path === specifier) for (const one of list.split(",")) names.add(one.trim().split(/\\s+as\\s+/)[0]);
    // Taken whole (import * as), what's asked of it.
    for (const [, whole, path] of compiled.get(parent).matchAll(/import\\s*[*]\\s*as\\s+(\\w+)\\s*from\\s*["']([^"']+)["']/g))
      if (path === specifier)
        for (const [, one] of compiled.get(parent).matchAll(new RegExp("\\\\b" + whole + "[.](\\\\w+)", "g"))) names.add(one);
    names.delete("");
    const takes = [...names].map((n) => \`export const \${n} = \${from}?.\${n} ?? globalThis.componentFakes.anything;\`);
    return module([\`export default \${from}?.default ?? (() => {});\`, ...takes].join("\\n"));
  }
  if (!faked.test(url)) return next(url, context);
  const { js } = compile(await readFile(new URL(url), "utf8"), { filename: url.replace(faked, ""), generate: "server" });
  compiled.set(url, js.code);
  return module(js.code);
}
const compiled = new Map();`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

/** Answers anything asked of it with itself, and shows as nothing. @type {any} */
const anything = new Proxy(function () {}, {
  get: (_, key) =>
    key === Symbol.toPrimitive
      ? () => ""
      : key === Symbol.iterator
        ? () => [][Symbol.iterator]()
        : key === "then" || key === "length"
          ? undefined
          : anything,
  apply: () => anything,
  construct: () => anything,
  has: () => true,
});

/**
 * The text and the titles of the component at `url` (its `.svelte`) with
 * `props`, `fakes` what its imports give, by specifier: those of its first
 * rendering, so a spec that needs another answer the next time has them look
 * it up.
 * @param {URL} url @param {Record<string, unknown>} props @param {Record<string, Record<string, unknown>>} [fakes]
 */
export async function textOf(url, props, fakes = {}) {
  Object.assign(globalThis, { componentFakes: { ...fakes, anything } });
  const { default: component } = await import(`${url.href}?faked`);
  const { body } = render(component, { props });
  const plain = (/** @type {string} */ s) =>
    s
      .replace(/&quot;/g, '"')
      .replace(/&amp;/g, "&")
      .replace(/&lt;/g, "<")
      .replace(/\s+/g, " ")
      .trim();
  const titles = [...body.matchAll(/ title="([^"]*)"/g)].map(([, title]) => plain(title));
  return { text: plain(body.replace(/<!--[^]*?-->/g, "").replace(/<[^>]*>/g, " ")), titles };
}
