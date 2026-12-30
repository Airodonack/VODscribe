import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { createServer as createHttpServer } from "node:http";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import path from "node:path";
import { after, before, describe, test } from "node:test";
import { setTimeout as sleep } from "node:timers/promises";

import { bridge, inspectorRefusal, SessionLost, sessionGone, stopWebDriver, webdriver } from "./drivers.mjs";
import { alive } from "./procs.mjs";

test("a session WebKitWebDriver no longer has is gone", () => {
  // As CI's run got it, every poll after the app's web process died.
  assert.match(sessionGone({ error: "invalid session id", message: "", stacktrace: "" }), /session is gone/);
  assert.match(
    sessionGone({ error: "invalid session id", message: "session deleted because of page crash or hang." }),
    /session is gone.*: session deleted because of page crash or hang\.$/,
  );
});

test("tauri-driver not listening is a session gone", () => {
  const refused = new TypeError("fetch failed", {
    cause: Object.assign(new Error("connect"), { code: "ECONNREFUSED" }),
  });
  assert.match(sessionGone(refused), /tauri-driver/);
});

test("a command that failed in a live session is only that command", () => {
  // A page promise rejected with a string, the first answer once the web
  // process had died, and a script's own error: the session may live on.
  assert.equal(sessionGone({ error: "unknown error", message: "Could not parse script result" }), null);
  assert.equal(sessionGone({ error: "javascript error", message: "ReferenceError: x is not defined" }), null);
  assert.equal(sessionGone({ error: "no such element", message: "" }), null);
  // fetch's own limit, or a connection dropped mid-answer: not known to be gone.
  const timedOut = new TypeError("fetch failed", {
    cause: Object.assign(new Error("headers"), { code: "UND_ERR_HEADERS_TIMEOUT" }),
  });
  assert.equal(sessionGone(timedOut), null);
  assert.equal(sessionGone(undefined), null);
});

test("WebKitGTK's warning that the inspector server didn't start is read for its app and port", () => {
  // As CI's run printed it (43070303802).
  const line =
    "** (vodscribe:23000): WARNING **: 17:58:32.295: Failed to start remote inspector server on 127.0.0.1:41295: Error binding to address 127.0.0.1:41295: Address already in use";
  assert.deepEqual(inspectorRefusal(line), {
    pid: 23000,
    address: "127.0.0.1:41295",
    why: "Error binding to address 127.0.0.1:41295: Address already in use",
  });
  assert.equal(inspectorRefusal("(vodscribe:23000): dbind-WARNING **: 17:58:32.195: AT-SPI: Error retrieving"), null);
});

// The session's start and end against a stand-in tauri-driver (Linux: the
// app is found through /proc). The stand-in app is single-instance as the
// real one is: a second copy, while the first holds its lock (a port), hands
// over and exits (at once, or after FAKE_LINGER_FILE's milliseconds), and the stand-in driver then never answers, as
// WebKitWebDriver didn't (CI run 40231703153). Ended, the app lingers a
// moment, as the real one may after WebKitWebDriver's DELETE returns.
const FAKE_DRIVER = `
import { spawn } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { createServer as createNetServer } from "node:net";
const port = Number(process.argv[process.argv.indexOf("--port") + 1]);
// The app's inspector port, as WebKitWebDriver picks it: bound to port 0 and
// closed; or the next of FAKE_INSPECTOR_FILE's ports, the test's to hold.
const inspectorPort = () => {
  const queued = readFileSync(process.env.FAKE_INSPECTOR_FILE, "utf8").split(" ").filter(Boolean);
  if (queued.length) {
    writeFileSync(process.env.FAKE_INSPECTOR_FILE, queued.slice(1).join(" "));
    return Promise.resolve(Number(queued[0]));
  }
  return new Promise((resolve) => {
    const s = createNetServer().listen(0, "127.0.0.1", () => {
      const { port } = s.address();
      s.close(() => resolve(port));
    });
  });
};
const apps = new Map();
let next = 1;
const send = (res, code, value) => { res.writeHead(code, { "Content-Type": "application/json" }); res.end(JSON.stringify({ value })); };
createServer(async (req, res) => {
  let body = "";
  for await (const chunk of req) body += chunk;
  if (req.url === "/status") return send(res, 200, { ready: true });
  if (req.method === "POST" && req.url === "/session") {
    // A copy that hands over before anything can see it: nothing to find, and no answer.
    if (readFileSync(process.env.FAKE_LINGER_FILE, "utf8") === "unseen") return;
    const exe = JSON.parse(body).capabilities.alwaysMatch["tauri:options"].application;
    const script = exe.endsWith("python") ? process.env.FAKE_APP_THREADS_SCRIPT : process.env.FAKE_APP_SCRIPT;
    const env = { ...process.env, WEBKIT_INSPECTOR_SERVER: "127.0.0.1:" + (await inspectorPort()) };
    const app = spawn(exe, [script], { env, stdio: ["ignore", "pipe", "inherit"] });
    // An app that exits before its page answers leaves the request waiting.
    app.stdout.once("data", () => { const id = String(next++); apps.set(id, app); send(res, 200, { sessionId: id }); });
    return;
  }
  const m = req.url.match(/^\\/session\\/([^/]+)$/);
  // Its page gone, as WebKitWebDriver has it: the session with it, and nothing ends the app.
  if (m && readFileSync(process.env.FAKE_LINGER_FILE, "utf8") === "crashed")
    return send(res, 404, { error: "invalid session id", message: "session deleted because of page crash or hang." });
  if (req.method === "DELETE" && m) { apps.get(m[1])?.kill("SIGTERM"); apps.delete(m[1]); return send(res, 200, null); }
  send(res, 404, { error: "unknown command", message: req.url });
}).listen(port, "127.0.0.1");
`;
const FAKE_APP = `
import { readFileSync } from "node:fs";
import { createServer } from "node:net";
// How long it runs before handing over (the real one starts GTK first): the test's to set.
const linger = Number(readFileSync(process.env.FAKE_LINGER_FILE, "utf8"));
const lock = createServer();
lock.on("error", () => setTimeout(() => process.exit(0), linger));
const start = () => lock.listen(Number(process.env.FAKE_LOCK), "127.0.0.1", () => process.stdout.write("ready\\n"));
// WebKit's inspector server, where the driver said: its port taken, the app
// runs on with none, as WebKitGTK's does, saying so as GLib does.
const inspector = process.env.WEBKIT_INSPECTOR_SERVER;
const [host, at] = inspector.split(":");
const server = createServer();
server.on("error", () =>
  process.stderr.write(
    "** (vodscribe:" + process.pid + "): WARNING **: 17:58:32.295: Failed to start remote inspector server on " +
      inspector + ": Error binding to address " + inspector + ": Address already in use\\n",
  ),
);
server.listen(Number(at), host, start);
process.on("SIGTERM", () => {
  // One that won't quit, while the test says so.
  if (readFileSync(process.env.FAKE_LINGER_FILE, "utf8") !== "never") setTimeout(() => process.exit(0), 1500);
});
setInterval(() => {}, 1000);
`;

// A stand-in app whose quit ends its first thread before the others, as a
// process's exit can: its first thread then reads as a zombie while another
// still runs and holds its lock (python's, for a thread of its own to end).
const FAKE_APP_THREADS = `
import ctypes, os, platform, signal, socket, subprocess, sys, threading, time
lock = socket.socket()
lock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
lock.bind(("127.0.0.1", int(os.environ["FAKE_LOCK"])))
lock.listen()
print("ready", flush=True)
def last():
    time.sleep(1.5)
    os._exit(0)
def held():
    # As an fsync on a busy disk holds it: a thread waiting on vfork's child is
    # in the same state (D), and the child waits 7 s for the other end of a pipe.
    fifo = os.environ["FAKE_LINGER_FILE"] + ".fifo"
    os.mkfifo(fifo)
    subprocess.Popen(["sh", "-c", 'sleep 7; exec 3<> "$0"; sleep 1; rm "$0"', fifo])
    os.posix_spawn("/bin/true", ["true"], os.environ, file_actions=[(os.POSIX_SPAWN_OPEN, 0, fifo, os.O_RDONLY, 0)])
    os._exit(0)
def quit(*_):
    if open(os.environ["FAKE_LINGER_FILE"]).read() == "disk":
        held()
    threading.Thread(target=last).start()
    # The first thread ends alone (the exit system call, not exit_group).
    ctypes.CDLL(None).syscall(60 if platform.machine() == "x86_64" else 93, 0)
signal.signal(signal.SIGTERM, quit)
while True:
    time.sleep(1)
`;

/** Whether process `pid` runs (a zombie doesn't). */
function running(pid) {
  try {
    const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
    return stat.slice(stat.lastIndexOf(")") + 2)[0] !== "Z";
  } catch {
    return false;
  }
}

const freePort = () =>
  new Promise((resolve) => {
    const s = createServer().listen(0, "127.0.0.1", () => {
      const { port } = s.address();
      s.close(() => resolve(port));
    });
  });

/** What a close says of an app that had to be killed. */
const killedAfter = (pid, what) => new RegExp(`^the app \\(pid ${pid}\\) still ran \\d+ s after ${what}: killed$`);

describe("sessions against a stand-in tauri-driver", { skip: process.platform !== "linux" }, () => {
  /** @type {string} */ let dir;
  /** @type {string} */ let app;
  before(async () => {
    dir = mkdtempSync(path.join(tmpdir(), "vodscribe-drivers-test-"));
    writeFileSync(path.join(dir, "driver.mjs"), FAKE_DRIVER);
    writeFileSync(path.join(dir, "app.mjs"), FAKE_APP);
    writeFileSync(path.join(dir, "linger"), "0");
    writeFileSync(path.join(dir, "inspector"), "");
    writeFileSync(path.join(dir, "app.py"), FAKE_APP_THREADS);
    // The app is found by its binary: a copy of node's of its own.
    app = path.join(dir, "vodscribe");
    copyFileSync(process.execPath, app);
    chmodSync(app, 0o755);
    const driver = path.join(dir, "tauri-driver");
    writeFileSync(driver, `#!/bin/sh\nexec "${process.execPath}" "${path.join(dir, "driver.mjs")}" "$@"\n`);
    chmodSync(driver, 0o755);
    Object.assign(process.env, {
      TAURI_DRIVER: driver,
      FAKE_APP_SCRIPT: path.join(dir, "app.mjs"),
      FAKE_APP_THREADS_SCRIPT: path.join(dir, "app.py"),
      FAKE_LINGER_FILE: path.join(dir, "linger"),
      FAKE_INSPECTOR_FILE: path.join(dir, "inspector"),
      FAKE_LOCK: String(await freePort()),
      E2E_DRIVER_PORT: String(await freePort()),
      // (Not the desktop's bus, which a person's own VODscribe may be on.)
      DBUS_SESSION_BUS_ADDRESS: "",
    });
  });
  after(async () => {
    await stopWebDriver();
    rmSync(dir, { recursive: true, force: true });
  });

  test("a session closed has its app ended before the next starts", async () => {
    const one = await webdriver(app);
    const pid = one.proc.pid;
    assert.ok(pid && running(pid), "the app is found");
    await one.close();
    assert.equal(running(pid), false, "the app still runs after close()");
  });

  test("a session closed has its app ended, every thread of it, before the next starts", async (t) => {
    // Found by its binary as the app is: python's, under a name of its own.
    const python = ["/usr/bin/python3", "/usr/local/bin/python3"].find((p) => existsSync(p));
    if (!python) return t.skip("no python3");
    const threaded = path.join(dir, "python");
    symlinkSync(python, threaded);
    try {
      const one = await webdriver(threaded);
      await one.close();
      // Its lock free: a copy started now doesn't find it held and hand over.
      const free = await new Promise((resolve) => {
        const probe = createServer();
        probe.once("error", () => resolve(false));
        probe.listen(Number(process.env.FAKE_LOCK), "127.0.0.1", () => probe.close(() => resolve(true)));
      });
      assert.ok(free, "close() returned with a thread of the app still holding its lock");
    } finally {
      rmSync(threaded, { force: true });
    }
  });

  test("an app a script started is known as the app all the same", async () => {
    const script = path.join(dir, "profile.sh");
    writeFileSync(script, `#!/bin/sh\nexec "${app}" "$@"\n`);
    chmodSync(script, 0o755);
    const one = await webdriver(app, { starts: script });
    const pid = one.proc.pid;
    assert.ok(pid && running(pid), "the app isn't found");
    assert.equal(await one.close(), null);
    assert.equal(running(pid), false, "the app still runs after close()");
  });

  test("a session closed says nothing of an app that quit, and gives it its time to", async () => {
    const one = await webdriver(app);
    const hung = [];
    const asked = Date.now();
    assert.equal(await one.close({ hung: (pid) => hung.push(pid) }), null);
    // It takes 1.5 s over its quit: killed at once, it would be gone sooner.
    assert.ok(one.proc.exitedAt - asked > 1000, `gone after ${one.proc.exitedAt - asked} ms`);
    assert.deepEqual(hung, []);
  });

  test("an app that won't quit is killed, its threads asked for first, and the close says so", async () => {
    const one = await webdriver(app);
    writeFileSync(path.join(dir, "linger"), "never");
    try {
      const seen = [];
      const end = await one.close({
        hung: (pid) => {
          seen.push([pid, running(pid)]);
          throw new Error("no room for its threads");
        },
      });
      assert.match(end, killedAfter(one.proc.pid, "its session closed"));
      assert.deepEqual(seen, [[one.proc.pid, true]]);
      assert.equal(running(one.proc.pid), false, "the app still runs after close()");
    } finally {
      writeFileSync(path.join(dir, "linger"), "0");
    }
  });

  test("an app that ran on without its page is killed, and one that ended before its close is told", async () => {
    const one = await webdriver(app);
    const { pid } = one.proc;
    writeFileSync(path.join(dir, "linger"), "crashed");
    try {
      const end = await one.close();
      assert.match(
        end,
        new RegExp(`^the app \\(pid ${pid}\\) ran on without its page \\(.*page crash or hang.*\\): killed$`),
      );
      assert.equal(running(pid), false, "the app still runs after close()");
      // One that ended took its page with it: by itself, or as its scenario had it do.
      for (const quits of [undefined, true]) {
        writeFileSync(path.join(dir, "linger"), "0");
        const { proc, close } = await webdriver(app);
        writeFileSync(path.join(dir, "linger"), "crashed");
        Object.assign(proc, { quits });
        process.kill(proc.pid, "SIGKILL");
        assert.equal(await close(), quits ? null : `the app (pid ${proc.pid}) had ended before its session was closed`);
      }
    } finally {
      writeFileSync(path.join(dir, "linger"), "0");
    }
  });

  test("an app the disk holds as it quits isn't killed for it, and the next waits for it", async (t) => {
    const python = ["/usr/bin/python3", "/usr/local/bin/python3"].find((p) => existsSync(p));
    if (!python) return t.skip("no python3");
    const threaded = path.join(dir, "python");
    symlinkSync(python, threaded);
    writeFileSync(path.join(dir, "linger"), "disk");
    try {
      const one = await webdriver(threaded);
      const hung = [];
      assert.equal(await one.close({ hung: (pid) => hung.push(pid) }), null);
      assert.deepEqual(hung, []);
      const took = one.proc.exitedAt - one.proc.closedAt;
      assert.ok(took > 7000, `gone after ${took} ms`);
      const two = await webdriver(app);
      assert.ok(running(two.proc.pid));
      writeFileSync(path.join(dir, "linger"), "0");
      await two.close();
    } finally {
      writeFileSync(path.join(dir, "linger"), "0");
      rmSync(threaded, { force: true });
    }
  });

  test("while the last app isn't gone, killed as it was, none starts, and the start says so", async (t) => {
    const one = await webdriver(app, { goneMs: 500 });
    writeFileSync(path.join(dir, "linger"), "never");
    // As one the disk holds, it doesn't end though it's killed.
    const { pid } = one.proc;
    const { kill } = process;
    const spared = t.mock.method(process, "kill", (to, signal) => to === pid || kill.call(process, to, signal));
    try {
      assert.match(await one.close(), killedAfter(pid, "its session closed"));
      const said = await failedStart();
      assert.match(said, new RegExp(`^no app started: the last session's \\(pid ${pid}\\) isn't gone \\d+ s after`));
      assert.match(said, new RegExp(`^ +${pid} [SR] `, "m"));
    } finally {
      writeFileSync(path.join(dir, "linger"), "0");
      spared.mock.restore();
      process.kill(pid, "SIGKILL");
    }
    // Gone since: the next starts.
    await (await webdriver(app)).close();
  });

  test("a start waits for the app's name to be off the bus, and says who has it if it stays", async () => {
    const { PATH } = process.env;
    // Its answers: the name taken, and by whom, till the file's gone.
    const held = path.join(dir, "held");
    const bin = path.join(dir, "bin");
    mkdirSync(bin);
    writeFileSync(
      path.join(bin, "dbus-send"),
      `#!/bin/sh
echo "$*" >> "${path.join(dir, "asked")}"
case "$*" in
  *NameHasOwner*) [ -e "${held}" ] && echo "   boolean true" || echo "   boolean false" ;;
  *GetConnectionUnixProcessID*) echo "   uint32 4711" ;;
esac
`,
    );
    chmodSync(path.join(bin, "dbus-send"), 0o755);
    Object.assign(process.env, { PATH: `${bin}:${PATH}`, DBUS_SESSION_BUS_ADDRESS: "unix:path=/nowhere" });
    writeFileSync(held, "");
    try {
      assert.match(await failedStart(), /^no app started: another has its name .*SingleInstance, pid 4711\)/);
      setTimeout(() => rmSync(held), 1000);
      const begun = Date.now();
      const one = await webdriver(app);
      assert.ok(Date.now() - begun >= 1000, "it started with the name still held");
      await one.close();
      assert.match(
        readFileSync(path.join(dir, "asked"), "utf8"),
        /NameHasOwner string:app\.vodscribe\.SingleInstance$/m,
      );
    } finally {
      Object.assign(process.env, { PATH, DBUS_SESSION_BUS_ADDRESS: "" });
      rmSync(held, { force: true });
    }
  });

  /** A session's start that fails: what it said, and how long it took. */
  async function failedStart() {
    const started = Date.now();
    const err = await webdriver(app).then(
      () => new Error("the session started"),
      (e) => e,
    );
    const took = Date.now() - started;
    console.log(`  said: ${err.message} (${took} ms)`);
    assert.ok(took < 15_000, `it took ${took} ms to say so`);
    return err.message;
  }

  test("an app that hands over before it's ever seen fails its start in seconds, saying so", async () => {
    const one = await webdriver(app);
    writeFileSync(path.join(dir, "linger"), "unseen");
    try {
      assert.match(
        await failedStart(),
        /^no app of its own [\d.]+ s after its start, before its session started: another instance still running\?/,
      );
    } finally {
      writeFileSync(path.join(dir, "linger"), "0");
      await one.close();
    }
  });

  for (const linger of [0, 300])
    test(`an app that hands over to one still running (after ${linger} ms) fails its start at once, saying so`, async () => {
      writeFileSync(path.join(dir, "linger"), String(linger));
      const one = await webdriver(app);
      const said = await failedStart();
      await one.close();
      assert.match(said, /before its session started: another instance still running\? pid \d+ of this run's is$/);
      // Gone at once, it may not be seen; running a moment, it is.
      if (linger) assert.match(said, /^the app \(pid \d+\) exited [\d.]+ s after its start/);
    });

  /** A port held here, as something else held the one WebKitWebDriver chose; handed to the next `times` apps. */
  async function holdInspectorPort(times) {
    const held = createServer().listen(0, "127.0.0.1");
    await new Promise((ok) => held.once("listening", ok));
    const { port } = held.address();
    writeFileSync(path.join(dir, "inspector"), Array(times).fill(port).join(" "));
    return { port, close: () => held.close() };
  }

  test("an app whose WebDriver port was taken before it listened gets a session on another", async (t) => {
    // WebKitWebDriver chose the port and let it go, and something bound it
    // before the app's WebKit could (CI run 43070303802, upgrade-0.5.1:
    // "Failed to start remote inspector server on 127.0.0.1:41295 ...
    // Address already in use", then no session in 120 s).
    const held = await holdInspectorPort(1);
    const logged = t.mock.method(console, "log");
    try {
      const started = Date.now();
      const one = await webdriver(app);
      const took = Date.now() - started;
      assert.ok(took < 15_000, `it took ${took} ms`);
      await one.close();
    } finally {
      held.close();
    }
    const lines = logged.mock.calls.map((c) => c.arguments.join(" "));
    const said = new RegExp(
      `^tauri-driver: the app \\(pid \\d+\\) couldn't listen for WebDriver on 127\\.0\\.0\\.1:${held.port} ` +
        `\\(Error binding to address .*: Address already in use; the port has: pid ${process.pid} \\([^)]*\\), LISTEN\\): the session once more$`,
    );
    assert.ok(
      lines.some((l) => said.test(l)),
      `said:\n${lines.join("\n")}`,
    );
  });

  test("an app whose WebDriver port is taken twice running fails its start at once, saying so", async () => {
    const held = await holdInspectorPort(2);
    try {
      const said = await failedStart();
      assert.match(
        said,
        /^the app \(pid \d+\) couldn't listen for WebDriver on 127\.0\.0\.1:\d+ \(.*; the port has: pid \d+/,
      );
    } finally {
      held.close();
    }
  });

  test("an app that exits on its own, before its session, fails its start at once", async () => {
    // The app's lock held by something else: it quits, with no other copy of it running.
    writeFileSync(path.join(dir, "linger"), "300");
    const holder = createServer().listen(Number(process.env.FAKE_LOCK), "127.0.0.1");
    await new Promise((ok) => holder.once("listening", ok));
    const said = await failedStart();
    holder.close();
    assert.match(said, /^the app \(pid \d+\) exited .* no other copy of it is running: see its output above$/);
  });

  test("a tauri-driver that died has its app ended with it", async () => {
    const one = await webdriver(app);
    const pid = one.proc.pid;
    // tauri-driver dies: its app, reparented, runs on.
    const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
    const driver = Number(stat.slice(stat.lastIndexOf(")") + 2).split(" ")[1]);
    process.kill(driver, "SIGKILL");
    // (All of it: its first thread can end some ms before the last, and it holds its port till then.)
    while (alive(driver)) await sleep(20);
    assert.ok(running(pid), "the app outlives its driver");
    // What it's asked now fails as a session gone, which a wait gives up on
    // (all but the first, whose connection was open and is cut).
    await one.run("return 1").catch(() => {});
    await assert.rejects(one.run("return 1"), SessionLost);
    const two = await webdriver(app);
    assert.equal(running(pid), false, "the dead driver's app still runs");
    await two.close();
  });

  test("a driver already on the port isn't taken for this run's: the start fails, naming what has it", async () => {
    await stopWebDriver();
    const asked = [];
    const other = createHttpServer((req, res) => {
      asked.push(req.url);
      res.end(JSON.stringify({ value: { ready: true, sessionId: "theirs" } }));
    }).listen(Number(process.env.E2E_DRIVER_PORT), "127.0.0.1");
    await new Promise((ok) => other.once("listening", ok));
    try {
      const said = await failedStart();
      assert.match(said, new RegExp(`^port ${process.env.E2E_DRIVER_PORT}, for tauri-driver, is taken`));
      assert.ok(said.includes(`(pid ${process.pid} (`), said);
      assert.deepEqual(asked, [], "it was spoken to");
    } finally {
      other.closeAllConnections();
      await new Promise((ok) => other.close(ok));
    }
    // The port free again, the next start has a driver of its own.
    await (await webdriver(app)).close();
  });

  test("a tauri-driver that ends at once, or isn't there, fails the start at once, saying so", async () => {
    await stopWebDriver();
    const { TAURI_DRIVER } = process.env;
    const broken = path.join(dir, "broken-driver");
    writeFileSync(broken, "#!/bin/sh\nexit 3\n");
    chmodSync(broken, 0o755);
    try {
      process.env.TAURI_DRIVER = broken;
      assert.match(await failedStart(), /^tauri-driver ended before it answered on port \d+ \(code 3\)/);
      process.env.TAURI_DRIVER = path.join(dir, "no-driver");
      assert.match(await failedStart(), /^tauri-driver ended before it answered on port \d+ \(spawn .* ENOENT\)/);
    } finally {
      process.env.TAURI_DRIVER = TAURI_DRIVER;
    }
    await (await webdriver(app)).close();
  });

  test("a process that exits ends its driver and the app", async () => {
    await stopWebDriver();
    const script = path.join(dir, "exits.mjs");
    writeFileSync(
      script,
      `import { webdriver } from ${JSON.stringify(new URL("./drivers.mjs", import.meta.url).href)};
       const { proc } = await webdriver(${JSON.stringify(app)});
       console.log("app " + proc.pid);
       process.exit(0);`,
    );
    const said = execFileSync(process.execPath, [script], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] });
    const pid = Number(said.match(/^app (\d+)$/m)?.[1]);
    assert.ok(pid, said);
    for (let i = 0; i < 100 && running(pid); i++) await sleep(20);
    assert.equal(running(pid), false, "the app was left running");
  });
});

test("an app that never listens on its test hook is stopped, not left running", async () => {
  // A stand-in that starts and never listens, as the Mac's app did once when
  // the host was thrashing (round072b): left up, it took every later start.
  const dir = mkdtempSync(path.join(tmpdir(), "vodscribe-bridge-"));
  const app = path.join(dir, "app");
  const pidFile = path.join(dir, "pid");
  writeFileSync(app, `#!/bin/sh\necho $$ > '${pidFile}'\nexec sleep 600\n`);
  chmodSync(app, 0o755);
  try {
    const start = assert.rejects(bridge(app, { listenMs: 1500 }), /the app's test hook/);
    while (!existsSync(pidFile) || !readFileSync(pidFile, "utf8").endsWith("\n")) await sleep(20);
    await start;
    const pid = Number(readFileSync(pidFile, "utf8"));
    assert.throws(() => process.kill(pid, 0), { code: "ESRCH" });
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

// The bridge against a stand-in app with a test hook of its own, whose end
// after /quit is the test's to say.
const FAKE_HOOK = `
import { createServer } from "node:http";
const [, , how] = process.argv;
if (how === "never listens") process.exit(7);
createServer((req, res) => {
  res.end(JSON.stringify({ ok: true, value: null }));
  if (req.url !== "/quit") return;
  res.on("finish", () => {
    if (how === "quits") process.exit(0);
    if (how === "fails") process.exit(3);
    if (how === "crashes") process.kill(process.pid, "SIGSEGV");
  });
}).listen(Number(process.env.VODSCRIBE_E2E_PORT), "127.0.0.1");
`;

describe("the end of an app driven through its own hook", { skip: process.platform === "win32" }, () => {
  /** @type {string} */ let dir;
  before(() => {
    dir = mkdtempSync(path.join(tmpdir(), "vodscribe-bridge-end-"));
    writeFileSync(path.join(dir, "hook.mjs"), FAKE_HOOK);
  });
  after(() => rmSync(dir, { recursive: true, force: true }));
  /** A stand-in app that ends as `how` says. */
  const appThat = (how) => {
    const app = path.join(dir, how.replaceAll(" ", "-"));
    writeFileSync(app, `#!/bin/sh\nexec "${process.execPath}" "${path.join(dir, "hook.mjs")}" "${how}"\n`);
    chmodSync(app, 0o755);
    return app;
  };

  test("a quit is no news", async () => {
    const one = await bridge(appThat("quits"));
    assert.equal(await one.close(), null);
    assert.equal(one.proc.exit, "code 0");
  });

  test("a crash, or a failure's code, as it quits is told", async () => {
    const crash = await bridge(appThat("crashes"));
    assert.equal(await crash.close(), `the app (pid ${crash.proc.pid}) ended with signal SIGSEGV as it quit`);
    const fail = await bridge(appThat("fails"));
    assert.equal(await fail.close(), `the app (pid ${fail.proc.pid}) ended with code 3 as it quit`);
  });

  test("a crash before it's asked to quit is told", async () => {
    const one = await bridge(appThat("quits"));
    process.kill(one.proc.pid, "SIGSEGV");
    while (one.proc.exitedAt === null) await sleep(20);
    assert.equal(
      await one.close(),
      `the app (pid ${one.proc.pid}) ended with signal SIGSEGV before it was asked to quit`,
    );
  });

  test("one that won't quit is killed, gone when the close is done, and told", async () => {
    const one = await bridge(appThat("stays"), { quitMs: 500 });
    const hung = [];
    const end = await one.close({ hung: (pid) => hung.push(pid) });
    assert.match(end, killedAfter(one.proc.pid, "it was asked to quit"));
    assert.deepEqual(hung, [one.proc.pid]);
    assert.equal(one.proc.exit, "signal SIGKILL");
  });

  test("one that exits before it listens, or can't be started, fails at once, saying so", async () => {
    const began = Date.now();
    await assert.rejects(bridge(appThat("never listens")), /^Error: the app exited \(7\) before it listened$/);
    await assert.rejects(bridge(path.join(dir, "no-such-app")), /^Error: the app couldn't be started: .*ENOENT/);
    assert.ok(Date.now() - began < 10_000, `it took ${Date.now() - began} ms`);
  });
});
