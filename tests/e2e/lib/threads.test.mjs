import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";

import { callOf, formatThreads, sampled, startedBy, threadDump, threadsOf } from "./threads.mjs";

test("each thread is a line: its id, state, name and where it waits", () => {
  const lines = formatThreads([
    { tid: 41, state: "S", name: "vodscribe", wchan: "do_poll" },
    { tid: 1203, state: "D", name: "tokio-runtime-w", wchan: "futex_wait_queue" },
  ]).split("\n");
  assert.deepEqual(lines, ["       41 S vodscribe        do_poll", "     1203 D tokio-runtime-w  futex_wait_queue"]);
});

test("a thread in the kernel past waking says what it asked for", () => {
  const line = formatThreads([
    {
      tid: 7,
      state: "D",
      name: "tokio-rt-worker",
      wchan: "btrfs_sync_log",
      call: "fsync(fd 12: /d/library.sqlite-wal)",
    },
  ]);
  assert.equal(line, "        7 D tokio-rt-worker  btrfs_sync_log  fsync(fd 12: /d/library.sqlite-wal)");
});

test("what it asked for names the file, by the thread's own table", () => {
  const task = mkdtempSync(path.join(tmpdir(), "vodscribe-threads-test-"));
  try {
    mkdirSync(path.join(task, "fd"));
    symlinkSync("/d/library.sqlite-wal", path.join(task, "fd", "12"));
    const said = (line) => {
      writeFileSync(path.join(task, "syscall"), `${line}\n`);
      return callOf(task);
    };
    const [fsync, futex] = process.arch === "x64" ? ["fsync", "futex"] : ["syscall 74", "syscall 202"];
    assert.equal(said("74 0xc 0x0 0x0 0x0 0x0 0x0 0x7ffd 0x7f3a"), `${fsync}(fd 12: /d/library.sqlite-wal)`);
    assert.equal(said("202 0x7ffd3a10 0x80 0x0 0x0 0x0 0x0 0x7ffd 0x7f3a"), `${futex}(0x7ffd3a10, …)`);
    assert.equal(said("running"), "running");
    rmSync(path.join(task, "syscall"));
    assert.equal(callOf(task), null);
  } finally {
    rmSync(task, { recursive: true, force: true });
  }
});

/** Whether gdb is here and may attach to a process this one started. */
function gdbMayAttach() {
  if (spawnSync("gdb", ["--version"], { stdio: "ignore" }).status !== 0) return false;
  try {
    return process.getuid() === 0 || readFileSync("/proc/sys/kernel/yama/ptrace_scope", "utf8").trim() === "0";
  } catch {
    // No such limit in this kernel.
    return true;
  }
}

test(
  "a process's dump has every thread of it, each one's backtrace, and what it started",
  { skip: process.platform !== "linux" },
  async () => {
    // Node with a worker: threads of its own, one of them doing the worker's work.
    const script = `const { Worker } = require("node:worker_threads");
      new Worker("setInterval(() => {}, 1000); require('node:worker_threads').parentPort.postMessage(1)", { eval: true })
        .once("message", () => {
          const child = require("node:child_process").spawn("sleep", ["30"], { stdio: "ignore" });
          child.once("spawn", () => console.log(child.pid));
        });`;
    const parent = spawn(process.execPath, ["-e", script], { stdio: ["ignore", "pipe", "inherit"] });
    let started;
    try {
      const [line] = await once(parent.stdout, "data");
      started = Number(line);
      const threads = threadsOf(parent.pid);
      assert.equal(threads[0].tid, parent.pid);
      assert.ok(threads.length > 2, `${threads.length} threads`);
      assert.ok(
        threads.every((t) => /^[RSD]$/.test(t.state) && t.name !== "?"),
        JSON.stringify(threads),
      );

      const before = Date.now();
      const dump = threadDump(parent.pid);
      assert.ok(dump.startsWith(`pid ${parent.pid}: ${process.execPath} -e const { Worker }`), dump.slice(0, 200));
      const taken = dump.match(/^taken (\d{4}-\d\d-\d\d \d\d:\d\d:\d\d\.\d{3})$/m)?.[1];
      assert.ok(Math.abs(new Date(taken).getTime() - before) < 60_000, `taken ${taken}, the clock says ${new Date()}`);
      for (const { tid } of threads) assert.match(dump, new RegExp(`^ +${tid} [RSD] `, "m"));
      const [, below] = dump.split("processes it started:\n");
      assert.match(below, new RegExp(`^  ${started} S sleep 30$`, "m"));
      // gdb's frames where it may attach, else what stopped it (no gdb, no leave to attach).
      const [, traces] = dump.split("backtraces:\n");
      if (gdbMayAttach())
        for (const { tid } of threads) assert.match(traces, new RegExp(`LWP ${tid}\\b[^\\n]*\\n#0 `), traces);
      else assert.match(traces, /^\((no backtraces|no gdb here|gdb)/);
    } finally {
      if (started) process.kill(started, "SIGKILL");
      parent.kill("SIGKILL");
    }
  },
);

test(
  "a thread's state is read past a name with a parenthesis in it",
  { skip: process.platform !== "linux" },
  async () => {
    const dir = mkdtempSync(path.join(tmpdir(), "vodscribe-threads-test-"));
    const file = path.join(dir, "a) Z (b");
    writeFileSync(file, "#!/bin/sh\necho up\nread -r _\n");
    chmodSync(file, 0o755);
    const child = spawn(file, { stdio: ["pipe", "pipe", "ignore"] });
    try {
      await once(child.stdout, "data");
      const [thread] = threadsOf(child.pid);
      assert.equal(thread.name, "a) Z (b");
      assert.match(thread.state, /^[RS]$/);
    } finally {
      child.kill("SIGKILL");
      rmSync(dir, { recursive: true, force: true });
    }
  },
);

test("a process already gone says so", { skip: process.platform !== "linux" }, async () => {
  const child = spawn("true", [], { stdio: "ignore" });
  await once(child, "exit");
  assert.match(threadDump(child.pid), /gone before its threads could be read/);
});

/** What `sample` is run with and does: `stacks` in the file it's told, or refuses (null). */
const sampler = (ran, answers) => (command, args) => {
  ran.push(command);
  const stacks = answers[ran.length - 1];
  if (stacks) writeFileSync(args[args.indexOf("-file") + 1], stacks);
  return { stdout: "", stderr: stacks ? "" : "sample cannot examine process 41\n" };
};

test("a Mac's stacks are what sample wrote", () => {
  const ran = [];
  assert.equal(sampled(41, sampler(ran, ["Call graph: main"])), "Call graph: main");
  assert.deepEqual(ran, ["/usr/bin/sample"]);
});

test("a sample refused is taken as root", () => {
  const ran = [];
  assert.equal(sampled(41, sampler(ran, [null, "Call graph: main"])), "Call graph: main");
  assert.deepEqual(ran, ["/usr/bin/sample", "sudo"]);
});

test("no sample at all says why", () => {
  const said = sampled(41, sampler([], [null, null]));
  assert.match(said, /^\(no stacks\)\n\/usr\/bin\/sample: wrote nothing\nsample cannot examine process 41\nsudo: /);
});

test("a Mac's app has the processes it started, and theirs", () => {
  const table = `    1     0 Ss   07:12:01 /sbin/launchd
  300    41 S       00:09 ffmpeg -i b.mp3
   41     1 S       01:20 /Applications/VODscribe.app/Contents/MacOS/vodscribe
  301   300 S       00:08 child of ffmpeg
  410     1 S       00:09 ffmpeg -i another's.mp3
`;
  assert.deepEqual(startedBy(table, 41), [
    "300    41 S       00:09 ffmpeg -i b.mp3",
    "301   300 S       00:08 child of ffmpeg",
  ]);
});
