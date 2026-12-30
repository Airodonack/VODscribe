// Profiling (profile.mjs), the parts that need no perf.

import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { after, describe, test } from "node:test";

import { emptied, finish, profiled } from "./profile.mjs";

const work = mkdtempSync(path.join(tmpdir(), "vodscribe-profile-test-"));
after(() => rmSync(work, { recursive: true, force: true }));

test("a folder with something in it that no profile made is refused, and left as it is", () => {
  const dir = path.join(work, "theirs");
  mkdirSync(path.join(dir, "raw"), { recursive: true });
  writeFileSync(path.join(dir, "notes.txt"), "a person's");
  assert.throws(() => emptied(dir), /no profiled run made it/);
  assert.equal(readFileSync(path.join(dir, "notes.txt"), "utf8"), "a person's");
  assert.deepEqual(readdirSync(dir).sort(), ["notes.txt", "raw"]);
});

test("a new folder is made, an empty one taken, and a profile's own emptied for the next", () => {
  const dir = path.join(work, "new", "profile");
  emptied(dir);
  writeFileSync(path.join(dir, "top.txt"), "the last run's");
  emptied(dir);
  assert.equal(existsSync(path.join(dir, "top.txt")), false);
  const empty = path.join(work, "empty");
  mkdirSync(empty);
  emptied(empty);
  emptied(empty);
});

describe("a recording read", { skip: process.platform !== "linux" }, () => {
  /** A profile's folder with one recording of `scenario`, by perf's pid `pid`, that perf's script reads as `text`. */
  function recorded(scenario, pid, text) {
    const dir = path.join(work, scenario);
    emptied(dir);
    mkdirSync(path.join(dir, "raw"));
    writeFileSync(path.join(dir, "raw", `${scenario}-1.data`), text);
    writeFileSync(path.join(dir, "raw", `${scenario}-1.pid`), `${pid}\n`);
    // Stand-ins: perf prints the recording, and the names in it are plain already.
    writeFileSync(path.join(dir, "perf"), '#!/bin/sh\n[ "$1" = script ] && exec /bin/cat "$3"\nexit 0\n');
    writeFileSync(path.join(dir, "c++filt"), "#!/bin/sh\nexec /bin/cat\n");
    for (const f of ["perf", "c++filt"]) chmodSync(path.join(dir, f), 0o755);
    return dir;
  }
  /** Runs `fn` with the stand-ins in `dir` for perf and, with `cxxfilt`, for c++filt: nothing else is on PATH. */
  async function standingIn(dir, fn, { cxxfilt = true } = {}) {
    const { PATH, PERF } = process.env;
    if (!cxxfilt) rmSync(path.join(dir, "c++filt"));
    Object.assign(process.env, { PATH: dir, PERF: path.join(dir, "perf") });
    try {
      return await fn();
    } finally {
      process.env.PATH = PATH;
      if (PERF === undefined) delete process.env.PERF;
      else process.env.PERF = PERF;
    }
  }
  /** One sample as perf's script writes it, its frames innermost first. */
  const sample = (...frames) => [`vodscribe 7/7 12.5:`, ...frames.map((f) => `\t    55d0c0de ${f}`), "", ""].join("\n");
  // (No process has a pid this high: Linux's limit is 2^22.)
  const GONE = 2 ** 22 + 1;

  test("each function keeps its own name, whatever parentheses are in it", async () => {
    const web = "/usr/lib/libwebkit2gtk-4.1.so.0";
    const text = [
      sample(`WTF::Function<void ()>::operator()() const (${web})`),
      sample(`WTF::Function<void ()>::~Function() (${web})`),
      sample("vodscribe_core::run::<Clip, ()> (/opt/vodscribe)"),
      sample("vodscribe_core::run::<Clip, (u8, u8)>::{closure#1} (inlined)"),
      sample("[unknown] (/memfd:JITCode (deleted))"),
      sample("vodscribe_core::hash::<[u8; 4]> (/opt/vodscribe (deleted))", "main (/opt/vodscribe)"),
    ].join("");
    const dir = recorded("names", GONE, text);
    const { samples, owners } = await standingIn(dir, () => finish(dir, "names"));
    assert.equal(samples, 6);
    assert.deepEqual(owners, { ours: 50, engine: 33.3, other: 16.7 });
    assert.deepEqual(
      readFileSync(path.join(dir, "names", "folded.txt"), "utf8")
        .trim()
        .split("\n")
        .sort(),
      [
        "vodscribe;vodscribe;WTF::Function<void ()>::operator() 1",
        "vodscribe;vodscribe;WTF::Function<void ()>::~Function 1",
        "vodscribe;vodscribe;[memfd:JITCode] 1",
        "vodscribe;vodscribe;main;vodscribe_core::hash::<[u8: 4]> 1",
        "vodscribe;vodscribe;vodscribe_core::run::<Clip, ()> 1",
        "vodscribe;vodscribe;vodscribe_core::run::<Clip, (u8, u8)>::{closure#1} 1",
      ],
    );
  });

  test("without c++filt there's no profile, rather than one with none of our code", async () => {
    const dir = recorded("mangled", GONE, sample("_RNvCs4GGy5gF48YR_13vodscribe_core4work (/opt/vodscribe)"));
    await standingIn(
      dir,
      async () => {
        assert.throws(() => profiled(path.join(dir, "next"), "/opt/vodscribe"), /needs c\+\+filt/);
        await assert.rejects(finish(dir, "mangled"), /c\+\+filt failed \(.*ENOENT/);
      },
      { cxxfilt: false },
    );
  });

  test("a perf that has ended is one, though nothing has reaped it", async () => {
    // The shell's child ends; the sleep the shell becomes never asks after it.
    const parent = spawn("sh", ["-c", "true & echo $!; exec sleep 60"], { stdio: ["ignore", "pipe", "ignore"] });
    try {
      const pid = await new Promise((resolve) => parent.stdout.once("data", (d) => resolve(Number(d))));
      const dir = recorded("zombie", pid, sample("main (/opt/vodscribe)"));
      const asked = Date.now();
      assert.equal((await standingIn(dir, () => finish(dir, "zombie"))).samples, 1);
      assert.ok(Date.now() - asked < 5000, `it took ${Date.now() - asked} ms`);
    } finally {
      parent.kill();
    }
  });

  test("a perf that won't end is killed, and said", async () => {
    const perf = spawn("sh", ["-c", "trap '' INT; echo up; while :; do sleep 0.1; done"], {
      stdio: ["ignore", "pipe", "ignore"],
    });
    const gone = new Promise((resolve) => perf.once("exit", (code, signal) => resolve(signal)));
    await new Promise((resolve) => perf.stdout.once("data", resolve));
    const dir = recorded("stuck", perf.pid, sample("main (/opt/vodscribe)"));
    await assert.rejects(
      standingIn(dir, () => finish(dir, "stuck", [], null, { itself: 300, told: 300 })),
      new RegExp(`^Error: perf \\(pid ${perf.pid}\\) didn't end when it was stopped`),
    );
    assert.equal(await gone, "SIGKILL");
    assert.deepEqual(readdirSync(path.join(dir, "raw")), []);
  });
});
