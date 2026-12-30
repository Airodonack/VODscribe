// The e2e file host: what it answers and when, and its filter of published
// annotations against the vectors the app's reader is tested by
// (crates/core/tests/data).

import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import { annotationsFilter, endServing, FILE_HOST_ENV, positions, serveFiles, startFileHost } from "./fileHost.mjs";

const vectors = JSON.parse(
  readFileSync(new URL("../../../crates/core/tests/data/annotations-filter-vectors.json", import.meta.url), "utf8"),
);

test("a key's bits are the vectors'", () => {
  for (const { key, bits, hashes, positions: want } of vectors.keys)
    assert.deepEqual(positions(key, bits, hashes), want, key);
});

test("a filter is the vectors' file, byte for byte", () => {
  for (const { name, present, file } of vectors.filters)
    assert.equal(annotationsFilter(present).toString("hex"), file, name);
  const { present_prefix, present_count, file_sha256 } = vectors.large;
  const keys = Array.from({ length: present_count }, (_, i) => `${present_prefix}${i}`);
  assert.equal(createHash("sha256").update(annotationsFilter(keys)).digest("hex"), file_sha256);
});

test("the host answers nobody till something is served, then as told, and nobody again after", async () => {
  await startFileHost();
  const at = process.env[FILE_HOST_ENV];
  // (Closed after each, so that no request finds a connection the host dropped.)
  const ask = (path, options = {}) =>
    fetch(at + path, { ...options, headers: { Connection: "close", ...options.headers } });
  await assert.rejects(ask("/a"));
  const host = serveFiles(async (method, path, since) => {
    if (path !== "/a") return { status: 404 };
    return since === '"1"' ? { status: 304 } : { status: 200, headers: { ETag: '"1"' }, body: "números" };
  });
  const whole = await ask("/a");
  assert.deepEqual([whole.status, whole.headers.get("etag"), await whole.text()], [200, '"1"', "números"]);
  const head = await ask("/a", { method: "HEAD" });
  assert.deepEqual([head.headers.get("content-length"), await head.text()], ["8", ""]);
  assert.equal((await ask("/a", { headers: { "If-None-Match": '"1"' } })).status, 304);
  assert.equal((await ask("/b")).status, 404);
  assert.deepEqual(host.requests, [
    { method: "GET", path: "/a" },
    { method: "HEAD", path: "/a" },
    { method: "GET", path: "/a", since: '"1"' },
    { method: "GET", path: "/b" },
  ]);
  // The next one's in its place: the first's stop is no matter of its.
  const next = serveFiles(() => ({ status: 200, body: "next" }));
  host.stop();
  assert.equal(await (await ask("/a")).text(), "next");
  next.stop();
  await assert.rejects(ask("/a"));

  // One left serving, as by a scenario that failed first, is ended by the run.
  serveFiles(() => ({ status: 200 }));
  assert.equal(endServing(), null);
  await assert.rejects(ask("/a"));

  // An answer that throws, or is none, is a 500, and told once.
  serveFiles((method, path) => {
    if (path === "/throws") throw new Error("no such picture");
    return undefined;
  });
  assert.equal((await ask("/throws")).status, 500);
  assert.equal((await ask("/nothing")).status, 500);
  assert.equal(endServing(), "the file host's answer to GET /throws failed: no such picture");
  assert.equal(endServing(), null);
});
