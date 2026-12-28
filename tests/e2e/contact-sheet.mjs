// A contact sheet of the end-to-end tests' checkpoints (ctx.checkpoint), for
// looking at: one row per checkpoint, and for each time it was taken
// (run.mjs --repeat), one column per run (a runner's out/<name>/, or out/
// itself), each picture where it was taken. It's the
// layer the tests can't judge: whether it looks right.
//
//   node tests/e2e/contact-sheet.mjs <out dir>... [--out sheet.html] [--title "..."]
//
// Pictures are scaled down and embedded, so the page stands alone. verify.mjs
// makes its verdict sheet with the same pieces (jpeg, img, esc, sheet).

import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";
import { parseArgs } from "node:util";

/** What ends a run with its message alone, no stack: the results or this computer are at fault, not the script. */
export class Stop extends Error {}

/**
 * Whether `name` in an out dir's checkpoints folder is that folder's own
 * file, not a link to somewhere else. One that isn't there is let through:
 * that's said where it's read.
 */
function own(dir, name) {
  try {
    const real = realpathSync(path.join(dir, "checkpoints", name));
    return real === path.join(realpathSync(dir), "checkpoints", name) && statSync(real).isFile();
  } catch (e) {
    return e.code === "ENOENT";
  }
}

/**
 * The checkpoints a run took (its out dir's checkpoints/index.json), none if
 * it took none, and the entries refused, as text: { list, refused }. An out
 * dir can come back from a runner, so an entry is taken only with a plain
 * name of a file in that folder: a name or a link leading elsewhere would
 * put another picture in the sheet (and, for verify.mjs, send it to the model).
 */
export function checkpointsOf(dir) {
  const index = path.join(dir, "checkpoints", "index.json");
  if (!existsSync(index)) return { list: [], refused: [] };
  let entries = null;
  try {
    if (own(dir, "index.json")) entries = JSON.parse(readFileSync(index, "utf8"));
  } catch {
    // Cut short, or not JSON: said below, without a word of what's in it.
  }
  if (!Array.isArray(entries)) throw new Stop(`${index} isn't a list of checkpoints`);
  const plain = (file) =>
    typeof file === "string" && file !== "" && file === path.basename(file) && ![".", ".."].includes(file);
  const taken = (c) =>
    typeof c?.scenario === "string" && typeof c.label === "string" && plain(c.file) && own(dir, c.file);
  return {
    list: entries.filter(taken),
    refused: entries.filter((c) => !taken(c)).map((c) => JSON.stringify(c).slice(0, 200)),
  };
}

/**
 * A picture scaled to at most 960 wide, as a base64 JPEG; null for one that
 * can't be read (a copy from a runner cut short, or not there). ffmpeg is
 * given its bytes and told they're a PNG, as run.mjs writes: left to guess,
 * it takes a "picture" that lists other files (ffconcat) and opens those.
 */
export function jpeg(file) {
  const smaller = ["-vf", "scale='min(960,iw)':-2", "-q:v", "5", "-f", "mjpeg", "-"];
  let png;
  try {
    png = readFileSync(file);
  } catch {
    return null;
  }
  try {
    const made = execFileSync("ffmpeg", ["-loglevel", "error", "-f", "png_pipe", "-i", "-", ...smaller], {
      input: png,
      maxBuffer: 1 << 26,
      stdio: ["pipe", "pipe", "ignore"],
    });
    return made.length ? made.toString("base64") : null;
  } catch (e) {
    if (e.code === "ENOENT") throw new Stop("ffmpeg isn't on the PATH: the sheet's pictures are made with it");
    return null;
  }
}

/** A cell's picture, `picture` its JPEG, or that it can't be read. */
export const img = (picture, alt) =>
  picture
    ? `<img loading="lazy" src="data:image/jpeg;base64,${picture}" alt="${esc(alt)}">`
    : `<p class="none">the picture can't be read</p>`;

/**
 * Writes `file` anew. A sheet goes in an out dir, which can come with a link
 * of that name: written through, whatever it leads to would be lost.
 */
export function writeAnew(file, text) {
  rmSync(file, { force: true });
  writeFileSync(file, text, { flag: "wx" });
}

/** Text from outside (an index, a model's answer) for the terminal: on one line, with no control characters. */
export const oneLine = (text) => String(text).replace(/\p{Cc}+/gu, " ");

export const esc = (s) =>
  String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);

/** The page around a sheet's table: its title, the shared look, and `style` for what a sheet adds. */
export const sheet = (title, table, style = "") => `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>${esc(title)}</title>
<style>
  :root { --bg: #fafaf8; --fg: #1d1d1b; --muted: #6b6b66; --line: #e2e2dc; }
  @media (prefers-color-scheme: dark) { :root { --bg: #161615; --fg: #ecece8; --muted: #9a9a93; --line: #2c2c2a; } }
  body { margin: 0; padding: 16px; background: var(--bg); color: var(--fg); font: 14px/1.4 system-ui, sans-serif; }
  h1 { font-size: 18px; margin: 0 0 12px; }
  .wrap { overflow-x: auto; }
  table { border-collapse: collapse; }
  th, td { border-top: 1px solid var(--line); padding: 8px; vertical-align: top; text-align: left; }
  th.row { position: sticky; left: 0; background: var(--bg); font-weight: 600; white-space: nowrap; }
  td img { display: block; width: 420px; max-width: 70vw; height: auto; border: 1px solid var(--line); }
  .from, .none { color: var(--muted); font-size: 12px; }${style}
</style></head>
<body><h1>${esc(title)}</h1><div class="wrap"><table>
${table}
</table></div></body></html>
`;

if (import.meta.main) {
  const { values: opts, positionals: dirs } = parseArgs({
    allowPositionals: true,
    options: { out: { type: "string" }, title: { type: "string" } },
  });
  if (!dirs.length) {
    console.error('usage: node tests/e2e/contact-sheet.mjs <out dir>... [--out sheet.html] [--title "..."]');
    process.exit(2);
  }

  const runs = dirs.map((dir) => ({ name: path.basename(path.resolve(dir)), dir, ...checkpointsOf(dir) }));
  for (const run of runs)
    for (const entry of run.refused) console.error(`  not a picture of ${run.name}'s own: ${oneLine(entry)}`);
  // Each run's checkpoints by row, one taken again having a row of its own.
  for (const run of runs) {
    run.rows = new Map();
    for (const c of run.list) {
      const name = `${c.scenario}/${c.label}`;
      let row = name;
      for (let time = 2; run.rows.has(row); time++) row = `${name}, time ${time}`;
      run.rows.set(row, c);
    }
  }
  // Rows in the order the checkpoints were first taken, across the runs.
  const rows = [...new Set(runs.flatMap((run) => [...run.rows.keys()]))];

  const cells = (row) =>
    runs
      .map((run) => {
        const c = run.rows.get(row);
        if (!c) return `<td class="none">not taken</td>`;
        const picture = jpeg(path.join(run.dir, "checkpoints", c.file));
        return `<td>${img(picture, `${row} on ${run.name}`)}<span class="from">${esc(c.from)} · ${esc(c.platform)}</span></td>`;
      })
      .join("");

  const table = `<tr><th></th>${runs.map((r) => `<th>${esc(r.name)}</th>`).join("")}</tr>
${rows.map((row) => `<tr><th class="row">${esc(row)}</th>${cells(row)}</tr>`).join("\n")}`;
  const file = opts.out ?? path.join(dirs[0], "contact-sheet.html");
  writeAnew(file, sheet(opts.title ?? "End-to-end checkpoints", table));
  console.log(`${rows.length} checkpoints from ${runs.length} runs: ${file}`);
}
