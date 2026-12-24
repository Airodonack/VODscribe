// The offer of a VOD's VODscription as it's drawn (AnnotationsOffer.svelte):
// rendered as text, with the store it shows faked.
// node --test apps/desktop/src/lib/AnnotationsOffer.test.mjs
import assert from "node:assert/strict";
import { register } from "node:module";
import { test } from "node:test";

const fakes = {
  "./Modal.svelte": `export default function Modal(renderer, props) { props.children(renderer); }`,
  "./offers.svelte": `export const offers = globalThis.offers;`,
};
const hooks = `
import { readFile } from "node:fs/promises";
import { compile } from ${JSON.stringify(import.meta.resolve("svelte/compiler"))};
const fakes = ${JSON.stringify(fakes)};
const dialog = (url) => url?.endsWith("/AnnotationsOffer.svelte");
export async function resolve(specifier, context, next) {
  if (dialog(context.parentURL) && fakes[specifier])
    return { url: "data:text/javascript," + encodeURIComponent(fakes[specifier]), shortCircuit: true };
  return next(specifier, context);
}
export async function load(url, context, next) {
  if (!dialog(url)) return next(url, context);
  const { js } = compile(await readFile(new URL(url), "utf8"), { filename: url, generate: "server" });
  return { format: "module", source: js.code, shortCircuit: true };
}`;
register("data:text/javascript," + encodeURIComponent(hooks), import.meta.url);

/** @type {any} */
const offers = { shown: null, busy: false, error: null };
Object.assign(globalThis, { offers });
const { render } = await import("svelte/server");
const { default: AnnotationsOffer } = await import("./AnnotationsOffer.svelte");

/** The offer as drawn, for a VOD just added or (`afterAdd` false) asked for, its transcript made here or not.
 *  @param {boolean} afterAdd @param {boolean} local */
function drawn(afterAdd, local) {
  const offer = { available: "available", up_to_date: false, local_transcript: local, newer: false };
  offers.shown = { vod: { id: 1, title: "A stream" }, offer, afterAdd, unasked: null };
  return render(AnnotationsOffer).body.replaceAll(/<!--.*?-->/g, "");
}
const REPLACES = "This replaces the transcript made on this computer.";

test("the warning is an alert, which a screen reader tells when it comes up over an offer already read", () => {
  assert.match(drawn(true, true), new RegExp(`<p [^>]*role="alert"[^>]*>${REPLACES}</p>`));
});

test("an offer in place of a transcript made here says so, and its answer isn't one to keep", () => {
  assert.ok(drawn(true, true).includes(REPLACES));
  assert.ok(!drawn(true, true).includes("Don't ask again"));
  assert.ok(!drawn(true, false).includes(REPLACES));
  assert.ok(drawn(true, false).includes("Don't ask again"));
});

test("only an offer asked for, with nothing made here to lose, has the focus on Use", () => {
  /** What Modal.svelte puts the focus on as it opens. @param {string} html */
  const focused = (html) => html.match(/<(\w+)[^>]*\sdata-autofocus/g)?.map((tag) => tag.match(/\w+/)?.[0]);
  assert.deepEqual(focused(drawn(false, false)), ["button"]);
  assert.deepEqual(focused(drawn(true, false)), ["div"], "it came by itself");
  assert.deepEqual(focused(drawn(true, true)), ["div"]);
  assert.deepEqual(focused(drawn(false, true)), ["div"], "it replaces a transcript made here");
});

test("the text the focus is on is named by the VOD and described by what's offered and what goes", () => {
  const html = drawn(true, true);
  /** What a screen reader says of the text the focus is on. @param {string} attribute */
  const said = (attribute) =>
    html
      .match(new RegExp(`<div [^>]*role="group"[^>]*${attribute}="([^"]+)"[^>]*data-autofocus`))?.[1]
      .split(" ")
      .map((id) => html.match(new RegExp(`<p [^>]*id="${id}"[^>]*>([^<]*)</p>`))?.[1].trim());
  assert.deepEqual(said("aria-labelledby"), ["A stream"]);
  assert.deepEqual(said("aria-describedby"), [
    "A VODscription is available for this VOD: a transcript, chapters and highlights.",
    REPLACES,
  ]);
});
