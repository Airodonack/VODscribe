// Checks packaging/'s files: the AUR package's .SRCINFO is what its PKGBUILD
// says, its version is one CHANGELOG.md has released, and the app still reads
// the file it turns the app's own updates off with (packaging/README.md).
// Nobody builds the package between releases, so nothing else would show these.
//
//     node scripts/check-linux-packages.mjs [root]
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

/** A PKGBUILD's plain fields and arrays, `$pkgver` and `$pkgname` filled in. */
function pkgbuild(text) {
  const fields = {};
  for (const [, name, list, one] of text.matchAll(
    /^(\w+)=(?:\(([^)]*)\)|(.*))$/gm,
  )) {
    const words = [
      ...(list ?? one).matchAll(/'([^']*)'|"([^"]*)"|([^\s'"]+)/g),
    ];
    fields[name] = words.map(([, single, double, bare]) =>
      single !== undefined
        ? single
        : (double ?? bare).replace(
            /\$(pkgver|pkgname)\b/g,
            (_, v) => fields[v][0],
          ),
    );
  }
  return fields;
}

/** A .SRCINFO's fields, each a list. */
function srcinfo(text) {
  const fields = {};
  for (const [, name, value] of text.matchAll(/^\s*(\w+) = (.*)$/gm))
    (fields[name] ??= []).push(value);
  return fields;
}

/** What's wrong with the packages; `read` gives a file's text by its path from the root. */
export function problems(read) {
  const found = [];
  const same = (what, is, want) => {
    if (is !== want) found.push(`${what} is ${is}, not ${want}`);
  };

  const pkg = pkgbuild(read("packaging/aur/PKGBUILD"));
  const info = srcinfo(read("packaging/aur/.SRCINFO"));
  for (const field of new Set([...Object.keys(pkg), ...Object.keys(info)])) {
    if (field === "pkgbase") continue;
    same(
      `.SRCINFO's ${field}`,
      info[field]?.join(", "),
      pkg[field]?.join(", "),
    );
  }
  same(
    "the PKGBUILD's number of sha256sums",
    pkg.sha256sums.length,
    pkg.source.length,
  );
  const [version] = pkg.pkgver;
  if (!read("CHANGELOG.md").includes(`\n## ${version} — `))
    found.push(
      `the PKGBUILD's pkgver is ${version}, which CHANGELOG.md hasn't released`,
    );

  const off = read("packaging/aur/PKGBUILD").match(
    /^\s*echo .* > "\$pkgdir\/usr\/lib\/vodscribe\/([\w-]+)"$/m,
  )?.[1];
  if (!read("apps/desktop/src-tauri/src/setup.rs").includes(`.join("${off}")`))
    found.push(
      `the PKGBUILD turns updates off with ${off}, which setup.rs doesn't read`,
    );
  return found;
}

if (import.meta.main) {
  const root =
    process.argv[2] ??
    path.join(path.dirname(fileURLToPath(import.meta.url)), "..");
  const found = problems((file) => readFileSync(path.join(root, file), "utf8"));
  for (const problem of found) console.error(problem);
  process.exit(found.length ? 1 : 0);
}
