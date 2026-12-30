// The wait for a run on a Windows runner (runnerTask.mjs), its answers and
// its clock made up here.

import assert from "node:assert/strict";
import { test } from "node:test";

import { answered, taskEnd } from "./runnerTask.mjs";

const running = (log) => `task:Running exit:False\r\n${log === undefined ? "" : `log:${log}`}`;
const refused = () => {
  throw new Error("Command failed: ssh runner\nssh: connect to host runner port 22: Connection refused\n");
};

/** Waits through `answers`, one a round (a function is called), the last again and again; { end, shown, logged, rounds }. */
async function waited(answers) {
  let clock = 0;
  let rounds = 0;
  const shown = [];
  const logged = [];
  const end = await taskEnd({
    ask: () => {
      const answer = answers[Math.min(rounds++, answers.length - 1)];
      return typeof answer === "function" ? answer() : answer;
    },
    show: (text) => shown.push(text),
    log: (line) => logged.push(line),
    sleep: async (ms) => {
      clock += ms;
      // A wait that never ends would hang the test.
      if (clock > 24 * 3_600_000) throw new Error("still waiting after a day");
    },
    now: () => clock,
  });
  return { end, shown, logged, rounds };
}

test("the runner's answer is read: the task's state, exit.txt, and the log", () => {
  assert.deepEqual(answered("task:Running exit:False"), { running: true, done: false, logged: false, text: "" });
  assert.deepEqual(answered("task:Running exit:False\r\nlog:"), { running: true, done: false, logged: true, text: "" });
  assert.deepEqual(answered("task:Ready exit:True\r\nlog:[1 s] one\r\n[2 s] two"), {
    running: false,
    done: true,
    logged: true,
    text: "[1 s] one\r\n[2 s] two",
  });
  // No such task, as after it was unregistered.
  assert.equal(answered("task: exit:False").running, false);
  assert.throws(() => answered("Get-ScheduledTask : no"), /isn't one/);
});

test("a run that ends leaves its exit code, its log shown as it grew", async () => {
  const { end, shown } = await waited([
    running(),
    running("a"),
    running("a\r\nb"),
    "task:Running exit:True\r\nlog:a\r\nb\r\nc",
  ]);
  assert.equal(end, null);
  assert.deepEqual(shown, ["", "a", "a\r\nb", "a\r\nb\r\nc"]);
});

test("a run cut off, its task ended with no exit code, ends the wait", async () => {
  const { end, rounds } = await waited([running("a"), "task:Ready exit:False\r\nlog:a"]);
  assert.match(end, /^its task isn't running any more, and left no exit code/);
  assert.equal(rounds, 3);
});

test("a run whose task's state couldn't be told once goes on", async () => {
  const untold = "task: exit:False\r\nlog:a";
  const { end } = await waited([running("a"), untold, running("ab"), untold, "task:Ready exit:True\r\nlog:abc"]);
  assert.equal(end, null);
});

test("a connection that drops is waited out, whatever was being asked, and told once", async () => {
  const { end, logged } = await waited([
    running("a"),
    refused,
    refused,
    refused,
    running("a"),
    "task:Ready exit:True\r\nlog:a",
  ]);
  assert.equal(end, null);
  assert.deepEqual(logged, [
    "lost the connection (ssh: connect to host runner port 22: Connection refused); still waiting",
  ]);
  await assert.rejects(waited([running("a"), refused]), /Connection refused/);
});

test("a run that never starts is told: no log in a minute, or nothing in it in five", async () => {
  await assert.rejects(waited([running()]), /hasn't started the tests in a minute/);
  await assert.rejects(waited([running("")]), /printed nothing in five minutes/);
});
