// check-linux-packages.mjs on this repository's files, whole and with one
// thing in them changed.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { problems } from "./check-linux-packages.mjs";

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), "..");
const read = (file) => readFileSync(path.join(root, file), "utf8");
const PKGBUILD = "packaging/aur/PKGBUILD";
const version = read(PKGBUILD).match(/^pkgver=(.*)$/m)[1];

/** What's found with `from` in `file` made `to`. */
function withChange(file, from, to) {
  assert.ok(read(file).includes(from), `${file} has ${from}`);
  return problems((f) =>
    f === file ? read(f).replaceAll(from, to) : read(f),
  ).join("\n");
}

test("the packages as they are have no problems", () => {
  assert.deepEqual(problems(read), []);
});

test("a PKGBUILD changed without its .SRCINFO is found", () => {
  assert.match(withChange(PKGBUILD, "  'cairo'\n", ""), /^\.SRCINFO's depends/);
  assert.match(
    withChange(PKGBUILD, `pkgver=${version}`, "pkgver=99.0.0"),
    /^\.SRCINFO's pkgver/,
  );
});

test("a version the changelog hasn't released is found", () => {
  assert.match(
    withChange(
      "CHANGELOG.md",
      `## ${version} — `,
      `## ${version} (unreleased) `,
    ),
    /hasn't released/,
  );
});

test("the file that turns updates off, misnamed or no longer read, is found", () => {
  assert.match(
    withChange(
      "apps/desktop/src-tauri/src/setup.rs",
      '"updates-from"',
      '"updated-by"',
    ),
    /updates-from, which setup\.rs doesn't read/,
  );
  assert.match(
    withChange(PKGBUILD, "vodscribe/updates-from", "vodscribe/updated-by"),
    /updated-by, which setup\.rs doesn't read/,
  );
  assert.match(
    withChange(PKGBUILD, "  echo 'the AUR' >", "  # echo 'the AUR' >"),
    /setup\.rs doesn't read/,
  );
});
