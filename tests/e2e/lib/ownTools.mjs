// Which ffmpeg and Deno a run is of. The app downloads its own, each pinned
// (crates/core/src/deps.rs), into its data folder, which a run keeps for the
// next (data.mjs): one a run kept from before a pin moved would pass the next
// in the new one's place. So each that isn't the build pinned in this checkout
// is deleted before a run, and the app's setup downloads the one that is.

import { lstatSync, readFileSync, rmSync } from "node:fs";
import path from "node:path";

import { dataDirs } from "./data.mjs";

const TOOLS = ["ffmpeg", "deno"];
const DEPS = new URL("../../../crates/core/src/deps.rs", import.meta.url);

/** The SHA-256 of the archive `tool` is pinned to in `deps` (deps.rs, its text), on this system. */
export function pinned(tool, deps = readFileSync(DEPS, "utf8"), platform = process.platform, arch = process.arch) {
  const os = { darwin: "macos", win32: "windows" }[platform] ?? platform;
  const machine = { x64: "x86_64", arm64: "aarch64" }[arch] ?? arch;
  const its = deps.split(`pub fn ${tool}()`)[1]?.split("\npub fn ")[0];
  const sha256 = its?.split(`("${os}", "${machine}") =>`)[1]?.match(/"([0-9a-f]{64})"/)?.[1];
  if (!sha256) throw new Error(`no ${tool} is pinned in deps.rs for ${os} ${machine}`);
  return sha256;
}

/** In `bin`, the app's own `tool`, and what the app keeps of which build it is (deps/renew.rs `Record`). */
const filesOf = (bin, tool) => [
  path.join(bin, tool + (process.platform === "win32" ? ".exe" : "")),
  path.join(bin, `${tool}.json`),
];

/** Whether the app's own `tool` in `bin` is the build pinned; null where it has none. */
export function isPinned(tool, bin = path.join(dataDirs().at(-1), "bin"), sha256 = pinned(tool)) {
  const [program, record] = filesOf(bin, tool);
  const size = lstatSync(program, { throwIfNoEntry: false })?.size;
  if (size === undefined) return null;
  try {
    const kept = JSON.parse(readFileSync(record, "utf8"));
    return kept.sha256 === sha256 && kept.size === size;
  } catch {
    return false; // No record: from a version before 0.7.5, or anyone's.
  }
}

/** Deletes each of the app's own tools in `bin` that isn't the build pinned; what was deleted, in words. */
export function dropOtherBuilds(bin = path.join(dataDirs().at(-1), "bin"), of = pinned) {
  return TOOLS.filter((tool) => isPinned(tool, bin, of(tool)) === false).map((tool) => {
    for (const file of filesOf(bin, tool)) rmSync(file, { force: true });
    return `deleted the ${tool} in ${bin}: it isn't known for the build deps.rs pins, which setup downloads`;
  });
}

/** What the app ran with, for a run's summary: `seen` is `isPinned`'s answers for a tool, one for each scenario. */
export function saysOf(tool, seen) {
  if (seen.includes(false)) return `${tool}: another build than the one pinned`;
  if (seen.includes(true)) return `${tool}: the one pinned`;
  return `${tool}: none of the app's own (the computer's, if it has one)`;
}
