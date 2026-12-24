import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { writeFileSync } from "node:fs";
import { test } from "node:test";

import { formatThreads, sampled, startedBy, threadDump, threadsOf } from "./threads.mjs";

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

test(
  "a process's dump has its threads and a backtrace or why there's none",
  { skip: process.platform !== "linux" },
  async () => {
    const child = spawn("sleep", ["30"], { stdio: "ignore" });
    await once(child, "spawn");
    try {
      const [main] = threadsOf(child.pid);
      assert.equal(main.tid, child.pid);
      assert.equal(main.name, "sleep");
      const dump = threadDump(child.pid);
      assert.match(dump, new RegExp(`^pid ${child.pid}: sleep 30$`, "m"));
      assert.match(dump, new RegExp(`^ +${child.pid} [RS] sleep `, "m"));
      // gdb's frames where it may attach, else what stopped it (no gdb, no leave to attach).
      assert.match(dump, /backtraces:\n(.*#0 |\()/s);
    } finally {
      child.kill("SIGKILL");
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
