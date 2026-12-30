// The wait for the tests on a Windows runner (runners.mjs), which run there
// in a scheduled task: what's asked of the runner each round, and what the
// answers mean.

const TASK = "vodscribe-e2e";

/**
 * The PowerShell that tells how the run in `dir` is going, in one question:
 * the task's state, whether exit.txt is there, and run.log so far ("log:"
 * once run.cmd has made it, even while it's empty). The state first: a run
 * that ends between the two has its exit.txt by the time that's looked for.
 */
export const asked = (dir) =>
  [
    `$state = (Get-ScheduledTask -TaskName ${TASK} -ErrorAction SilentlyContinue).State`,
    `"task:$state exit:$(Test-Path '${dir}\\out\\exit.txt')"`,
    `if (Test-Path '${dir}\\out\\run.log') { 'log:' + (Get-Content -Raw '${dir}\\out\\run.log') }`,
  ].join("\n");

/** What the runner said to `asked`: { running, done, logged, text }. */
export function answered(said) {
  const head = said.match(/^task:(\S*) exit:(True|False)\s*/);
  if (!head) throw new Error(`the runner's answer isn't one: ${said.slice(0, 200)}`);
  const rest = said.slice(head[0].length);
  const logged = rest.startsWith("log:");
  return {
    running: head[1] === "Running" || head[1] === "Queued",
    done: head[2] === "True",
    logged,
    text: logged ? rest.slice(4) : "",
  };
}

/**
 * Waits for the run to end, asking every quarter of a minute through `ask`
 * (which returns what `asked` printed, and throws when the runner can't be
 * reached: the tests go on in the task, so it's asked again, for ten
 * minutes). `show` gets run.log's whole text as it grows. Returns null for a
 * run that left its exit code, or, for one cut off, what happened: when it's
 * said twice in a row, as a busy runner that can't tell the task's state once
 * says the same. Throws when the tests never started.
 */
export async function taskEnd({ ask, show, log, sleep, now = Date.now }) {
  const begun = now();
  let stopped = 0;
  for (let lost = 0; ;) {
    await sleep(15_000);
    let state;
    try {
      state = answered(ask());
      lost = 0;
    } catch (e) {
      if (++lost > 40) throw e;
      if (lost === 1) log(`lost the connection (${e.message.split("\n").at(-2) ?? e.message}); still waiting`);
      continue;
    }
    show(state.text);
    if (state.done) return null;
    // The task runs as long as the tests do (run.vbs waits for them).
    if (!state.running && ++stopped > 1)
      return "its task isn't running any more, and left no exit code (a restart there, or the task was ended)";
    if (!state.running) continue;
    stopped = 0;
    // A minute is plenty for the task and desktop.ps1 to get node going. But
    // run.log's first line comes only once the first scenario's app is up,
    // and the first start of a freshly installed app can be slow (one
    // took 112 s), so that gets five.
    if (!state.logged && now() - begun > 60_000)
      throw new Error("the scheduled task hasn't started the tests in a minute (is desktop.ps1 behind a window?)");
    if (!state.text.trim() && now() - begun > 300_000)
      throw new Error("the tests have printed nothing in five minutes: the first scenario's app didn't start");
  }
}
