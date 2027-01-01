// distros.mjs run as it is from a terminal, with a stand-in for podman that
// starts no container.

import assert from "node:assert/strict";
import {
  chmodSync,
  cpSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { execFileSync, spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import path from "node:path";
import { after, test } from "node:test";

const bare = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(E2E|PROFILE)_/.test(k)));
const work = mkdtempSync(path.join(tmpdir(), "distros-test-"));
after(() => rmSync(work, { recursive: true, force: true }));

/**
 * Keeps the script a cell is given (`$KEPT/<n>.sh`), then does what the test
 * has a cell do, `$CELL`, with the folder of its results in `$out` and its
 * script in `$script`.
 */
const PODMAN = `#!/usr/bin/env bash
for arg in "$@"; do case "$arg" in *:/out) export out="\${arg%:/out}" ;; esac; done
export script="\${@: -1}"
printf '%s' "$script" > "$KEPT/$(ls "$KEPT" | wc -l).sh"
exec bash -c "$CELL"
`;

/** What a cell does that leaves `results` and ends with `exit`. */
const leaves = (results, exit) =>
  `echo '${JSON.stringify(results)}' > "$out/results.json"; echo log > "$out/run.log"; exit ${exit}`;
const PASSES = leaves([{ name: "clip", ok: true }], 0);

/**
 * What a cell does that runs its script here, its /out the results' folder,
 * with no commands but the test's `stubs` (each one's script, by name;
 * `suite` for run.mjs, `node-version` for what the cell's Node says it is)
 * and TOOLS: nothing of this computer's is installed or changed.
 */
const TOOLS = ["chmod", "grep", "mktemp", "seq", "sh", "tail", "tee"];
function runsItsScript(stubs) {
  const bin = mkdtempSync(path.join(work, "bin-"));
  for (const tool of TOOLS)
    symlinkSync(execFileSync("which", [tool], { encoding: "utf8" }).trim(), path.join(bin, tool));
  for (const [name, does] of Object.entries({ "node-version": "exit 0", ...stubs })) {
    writeFileSync(path.join(bin, name), `#!/bin/sh\n${does}\n`);
    chmodSync(path.join(bin, name), 0o755);
  }
  return `script="\${script//\\/out/$out}"; script="\${script//\\/opt\\/node\\/bin\\/node --version/node-version}"
script="\${script//\\/opt\\/node\\/bin\\/node/suite}"
TMPDIR=${bin} PATH=${bin} exec "$BASH" -c "\${script//\\/repo/.}"`;
}

/** Runs distros.mjs with `args` on a folder of `packages`, its cells doing `cell`. */
function distros(args, { cell = PASSES, packages = ["VODscribe.deb", "VODscribe.rpm"], env = {} } = {}) {
  // A copy, whose results go beside it and not over the checkout's.
  const dir = mkdtempSync(path.join(work, "run-"));
  const e2e = path.join(dir, "tests", "e2e");
  const [podman, kept, folder] = ["podman", "kept", "packages"].map((f) => path.join(dir, f));
  for (const made of [e2e, kept, folder]) mkdirSync(made, { recursive: true });
  cpSync(path.join(import.meta.dirname, "distros.mjs"), path.join(e2e, "distros.mjs"));
  writeFileSync(podman, PODMAN);
  chmodSync(podman, 0o755);
  for (const name of packages) {
    mkdirSync(path.dirname(path.join(folder, name)), { recursive: true });
    writeFileSync(path.join(folder, name), "");
  }
  const run = spawnSync(process.execPath, [path.join(e2e, "distros.mjs"), folder, ...args], {
    encoding: "utf8",
    // Without the harness's variables this test may itself be run with.
    env: { ...bare, E2E_PODMAN: podman, TAURI_DRIVER: "tauri-driver", KEPT: kept, CELL: cell, ...env },
  });
  const scripts = readdirSync(kept)
    .sort((a, b) => parseInt(a) - parseInt(b))
    .map((f) => readFileSync(path.join(kept, f), "utf8"));
  return { exit: run.status, said: run.stdout + run.stderr, scripts, out: path.join(e2e, "out", "distros") };
}

test("a run whose cells all pass ends well, skipped scenarios or not", () => {
  const cell = leaves(
    [
      { name: "clip", ok: true },
      { name: "drag-out", ok: true, skipped: "no nautilus to drop on" },
    ],
    0,
  );
  const run = distros(["--only", "debian-13"], { cell });
  assert.match(run.said, /debian-13: 1 of 2 passed; skipped: drag-out$/m);
  assert.equal(run.exit, 0);
});

test("a scenario with a step left out isn't counted as passed, and says which", () => {
  const cell = leaves(
    [
      { name: "clip", ok: true },
      { name: "drag-promise", ok: true, leftOut: ["no GTK 3 for /usr/bin/python3"] },
      { name: "drop-virtual", ok: true, flaky: true, leftOut: ["no portal", "no stand-in"] },
    ],
    0,
  );
  const run = distros(["--only", "debian-13"], { cell });
  const line =
    "debian-13: 1 of 3 passed; in part: drag-promise (left out: no GTK 3 for /usr/bin/python3); " +
    "flaky: drop-virtual (left out: no portal; no stand-in)\n";
  assert.ok(run.said.endsWith(line), run.said);
  assert.equal(run.exit, 0);
});

test("a cell with a failed scenario fails the run, and the cells after it still run", () => {
  const failed = leaves([{ name: "edits", ok: false, error: "boom" }], 1);
  const cell = `case "$out" in */debian-12) ${failed} ;; *) ${PASSES} ;; esac`;
  const run = distros(["--only", "debian-12,debian-13"], { cell });
  assert.match(run.said, /debian-12: 0 of 1 passed; failed: edits\ndebian-13: 1 of 1 passed$/m);
  assert.equal(run.exit, 1);
});

test("a cell whose run fails with every scenario passed fails the run", () => {
  const run = distros(["--only", "debian-13"], { cell: leaves([{ name: "clip", ok: true }], 1) });
  assert.match(run.said, /debian-13: 1 of 1 passed; ended with exit 1$/m);
  assert.equal(run.exit, 1);
});

test("a cell that never started fails the run", () => {
  const run = distros(["--only", "debian-13"], { cell: "exit 125" });
  assert.match(run.said, /debian-13: the container didn't start \(exit 125\)$/m);
  assert.equal(run.exit, 1);
});

// Each package manager refusing our package, in the way it's asked for there.
const REFUSALS = {
  "debian-13": {
    "apt-cache": "exit 0",
    "apt-get": '[ "$1" = update ] || { echo "Unable to locate it" >&2; exit 100; }',
  },
  // The rpm is its second install.
  "fedora-44": { dnf: 'case "$*" in *app.rpm*) echo "Unable to locate it" >&2; exit 1 ;; esac' },
  arch: { pacman: 'echo "Unable to locate it" >&2; exit 1' },
};
for (const [name, stubs] of Object.entries(REFUSALS))
  test(`a package ${name} won't install ends its cell there, with the log that says why`, () => {
    const run = distros(["--only", name], { cell: runsItsScript(stubs) });
    const log = path.join(run.out, name, "install.log");
    assert.match(run.said, /^Unable to locate it$/m);
    assert.doesNotMatch(run.said, /^installed:/m);
    assert.ok(run.said.endsWith(`\n${name}: the install failed: see ${log} (exit 4)\n`), run.said);
    assert.equal(readFileSync(log, "utf8"), "Unable to locate it\n");
    assert.equal(run.exit, 1);
  });

test("the package tested is named, and two of a kind are refused", () => {
  const one = ["deb/VODscribe_0.7.4_amd64.deb", "rpm/VODscribe-0.7.4-1.x86_64.rpm"];
  const run = distros(["--only", "debian-13,fedora-44"], { packages: one });
  assert.match(run.said, /^== debian-13 \(\S+, VODscribe_0\.7\.4_amd64\.deb\)$/m);
  assert.match(run.said, /^== fedora-44 \(\S+, VODscribe-0\.7\.4-1\.x86_64\.rpm\)$/m);
  const two = distros(["--only", "debian-13"], { packages: [...one, "deb/VODscribe_0.7.3_amd64.deb"] });
  assert.match(two.said, /more than one \.deb in .*VODscribe_0\.7\.3_amd64\.deb/);
  assert.match(two.said, /more than one \.deb in .*VODscribe_0\.7\.4_amd64\.deb/);
  assert.equal(two.scripts.length, 0);
});

// Each run asks for something no cell can do, after or beside something one can.
const REFUSED = [
  ["a distribution there isn't", ["--only", "debian-13,fedora-99"], /no distro fedora-99 /],
  ["a missing package", ["--only", "debian-13,fedora-44"], /no \.rpm in /, ["VODscribe.deb"]],
  ["--parallel under Wayland", ["--only", "debian-13", "--env", "weston", "--parallel", "2"], /not with --env weston/],
  ["a GNOME too old", ["--only", "debian-13,debian-12", "--env", "gnome"], /GNOME 45 or newer \(debian-12 has 43\)/],
];
for (const [what, args, why, packages] of REFUSED)
  test(`${what} is refused before the first cell`, () => {
    const run = distros(args, { ...(packages && { packages }) });
    assert.match(run.said, why);
    assert.equal(run.scripts.length, 0);
    assert.notEqual(run.exit, 0);
  });

test("a cell gets the harness's variables set beside it, but its own and this script's", () => {
  const env = {
    E2E_BUDGET_SCALE: "2",
    E2E_SITE: "it's",
    PROFILE_CG: "dwarf",
    E2E_TRACE: "",
    E2E_COMMIT: "v1",
    E2E_OUT: "/elsewhere",
    E2E_DRIVER_PORT: "4500",
    E2E_SEED: "/seed",
  };
  const [script] = distros(["--only", "debian-13"], { env }).scripts;
  const given = script.match(/^export (E2E|PROFILE)_.*$/gm);
  assert.deepEqual(given.sort(), [
    "export E2E_BUDGET_SCALE='2'",
    "export E2E_COMMIT='v1'",
    "export E2E_SITE='it'\\''s'",
    "export PROFILE_CG='dwarf'",
  ]);
  assert.match(script, /^export XDG_DATA_HOME=\S+ .*E2E_OUT=\/out /m);
});

test("a cell's perf.json names the build as this checkout does, a cell having no git", () => {
  const git = path.join(mkdtempSync(path.join(work, "git-")), "git");
  writeFileSync(git, "#!/bin/sh\necho v0.7.3-12-gabcdef\n");
  chmodSync(git, 0o755);
  const env = { PATH: `${path.dirname(git)}:${process.env.PATH}` };
  const [script] = distros(["--only", "debian-13"], { env }).scripts;
  assert.match(script, /^export E2E_COMMIT='v0\.7\.3-12-gabcdef'$/m);
});

// Each compositor under a stand-in: `sleep` is no wait to speak of, and the
// suite passes if the compositor listens by the time it starts.
const INSTALLS = Object.fromEntries(
  ["apt-cache", "apt-get", "cp", "dbus-daemon", "gsettings", "ldd", "mkdir"].map((c) => [c, "exit 0"]),
);
const LISTENS = `sleep 1; exec ${process.execPath} -e 'require("net").createServer().listen(process.env.XDG_RUNTIME_DIR + "/wl-e2e"); setTimeout(() => process.exit(), 20000)'`;
const COMPOSITORS = [
  ["weston", "weston", {}],
  // The Shell answers once the extension is on, some time after it listens.
  [
    "gnome",
    "gnome-shell",
    {
      gdbus: `[ -e "$XDG_RUNTIME_DIR/on" ] && echo "(true, 'true')" && exit; echo "(false, '')"; : > "$XDG_RUNTIME_DIR/on"`,
    },
  ],
];
for (const [env, compositor, more] of COMPOSITORS) {
  const stubs = {
    ...INSTALLS,
    ...more,
    "dbus-run-session": 'shift; exec "$@"',
    sleep: `exec ${process.execPath} -e "setTimeout(() => {}, process.argv[1] < 1 ? 20 : 500)" "$1"`,
    suite: `[ -S "$XDG_RUNTIME_DIR/wl-e2e" ] || exit 9; echo '[{"name":"clip","ok":true}]' > "$E2E_OUT/results.json"`,
  };
  test(`the suite starts once ${compositor} is ready`, () => {
    const cell = runsItsScript({ ...stubs, [compositor]: LISTENS });
    const run = distros(["--only", "debian-13", "--env", env], { cell });
    assert.match(run.said, new RegExp(`debian-13-${env}: 1 of 1 passed$`, "m"));
    assert.equal(run.exit, 0);
  });
  test(`a ${compositor} that stops ends its cell with what it said`, () => {
    const cell = runsItsScript({ ...stubs, [compositor]: "echo no renderer; exit 1" });
    const run = distros(["--only", "debian-13", "--env", env], { cell });
    const log = path.join(run.out, `debian-13-${env}`, "run.log");
    assert.ok(run.said.endsWith(`: no results: see ${log} (exit 5)\n`), run.said);
    assert.match(readFileSync(log, "utf8"), /never got ready:\nno renderer\n$/);
    assert.equal(run.exit, 1);
  });
}

for (const [version, help, args] of [
  ["26.1", "-crtcs n[@WxH]", "-screen 0 1920x1080x24 -crtcs 1"],
  ["21.1", "-screen scrn WxHxD", "-screen 0 1920x1080x24"],
])
  test(`the monitor of an Xvfb ${version} is as big as its screen`, () => {
    const cell = runsItsScript({
      ...INSTALLS,
      Xvfb: `echo "${help}" >&2`,
      "dbus-run-session": 'shift; exec "$@"',
      // Called with -a -s <the server's arguments> <the command>.
      "xvfb-run": `echo '[{"name":"clip","ok":true}]' > "$E2E_OUT/results.json"; echo "given: $3"`,
    });
    const run = distros(["--only", "debian-13"], { cell });
    assert.equal(run.exit, 0, run.said);
    assert.equal(readFileSync(path.join(run.out, "debian-13", "run.log"), "utf8"), `given: ${args}\n`);
  });

test("a library our package doesn't ask for is missing even if a tool of the tests would bring it", () => {
  // The tools' install, were it before the look for missing libraries, would hide the gap.
  const cell = runsItsScript({
    ...INSTALLS,
    "apt-get": `case "$*" in *nautilus*) : > "$E2E_OUT/tools" ;; esac`,
    ldd: `[ -e "$E2E_OUT/tools" ] || echo "libgtk-3.so.0 => not found"`,
  });
  const run = distros(["--only", "debian-13"], { cell });
  assert.match(run.said, /^missing libraries: libgtk-3\.so\.0 => not found$/m);
  assert.match(run.said, /debian-13: no results: see .*run\.log \(exit 3\)$/m);
});

// What comes from this computer and may not run on the distribution.
const BROUGHT = [
  ["Node", { "node-version": "exit 127" }, /^missing: the host's Node doesn't run here; .* E2E_NODE$/m],
  [
    "tauri-driver",
    { ldd: 'case "$1" in */tauri-driver) echo "libzstd.so.1 => not found" ;; esac' },
    /^missing libraries for the host's tauri-driver \(TAURI_DRIVER names another\): libzstd\.so\.1 => not found$/m,
  ],
];
for (const [what, stubs, why] of BROUGHT)
  test(`a ${what} of this computer's that a distribution can't run is named`, () => {
    const run = distros(["--only", "debian-13"], { cell: runsItsScript({ ...INSTALLS, ...stubs }) });
    assert.match(run.said, why);
    assert.match(run.said, /debian-13: no results: see .*run\.log \(exit 3\)$/m);
  });

test("a cell whose Nautilus doesn't run as root has Dolphin to drop clips on", () => {
  const cells = "debian-13,ubuntu-26.04,fedora-44,arch";
  const chosen = (env) =>
    distros(["--only", cells], { env }).scripts.map((s) => {
      // What's installed is what the suite is told to use.
      assert.match(s, / \$FILES /);
      return s
        .match(/^export FILES='(\w+)' E2E_FILE_MANAGER='(\w+)'$/m)
        .slice(1)
        .join("/");
    });
  const [nautilus, dolphin] = ["nautilus/nautilus", "dolphin/dolphin"];
  assert.deepEqual(chosen({}), [nautilus, dolphin, dolphin, dolphin]);
  assert.deepEqual(chosen({ E2E_FILE_MANAGER: "dolphin" }), [dolphin, dolphin, dolphin, dolphin]);
});
