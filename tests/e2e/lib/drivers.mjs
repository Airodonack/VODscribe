// The two ways into the app's page, behind one interface: each starts the app
// and returns { run(body, args, waitMs), screenshot(), focus(), resize(width,
// height), close({ hung }), proc }, where `run` does what WebDriver's "execute script"
// does (a function body, its `arguments`, the awaited result), `focus` asks
// for the window to be given the keyboard, `resize` asks for the window's page
// to be `width` by `height` CSS pixels (without waiting for it to get there),
// `close` ends the session and the app, calling `hung(pid)` first when the
// app outlives its grace and is about to be killed (run.mjs keeps its
// threads then, lib/threads.mjs), and says how it ended if that wasn't well
// (a hang; its page or the app gone before; through the bridge a failure's
// code too), or null, and `proc` is the app's process as far as it's known:
// { exe, pid, closedAt, exitedAt, exit } (times in ms since the epoch; null
// where not known or not yet), for the page dump (lib/dump.mjs). A scenario
// that has the app quit by itself sets its `quits` first.
//
// - webdriver: tauri-driver and the platform's driver (WebKitWebDriver on
//   Linux, msedgedriver on Windows: NATIVE_DRIVER), for the installed app
//   (on Windows, only a build with the `e2e` feature lets it in).
// - bridge: the app's own test hook (src-tauri/src/e2e.rs), in a build made
//   with the `e2e` feature, for macOS, whose webview has no WebDriver, and
//   Windows. Its `proc` also has `stderr`: the end of what the app wrote
//   there (passed on to this process's as it comes).

import { spawn, execFileSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { mkdirSync, readdirSync, readFileSync, readlinkSync, realpathSync, rmSync } from "node:fs";
import { createServer } from "node:net";
import { Script } from "node:vm";
import { tmpdir } from "node:os";
import path from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";

import { appPid, appPids, processesUnder } from "./memory.mjs";
import { alive, watchExit } from "./procs.mjs";
import { formatThreads, threadsOf } from "./threads.mjs";

const MINUTE = 60_000;

async function waitFor(what, check, timeout) {
  const end = Date.now() + timeout;
  while (Date.now() < end) {
    if (await check().catch(() => false)) return;
    await sleep(250);
  }
  throw new Error(`timed out waiting for ${what}`);
}

/** Calls `hung(pid)`, which only keeps evidence: its own failure (a full disk) mustn't leave the app running. */
function keepHung(hung, pid) {
  try {
    hung?.(pid);
  } catch (e) {
    console.error(`the app's threads couldn't be kept: ${e.message}`);
  }
}

/** Where the run's output goes (E2E_OUT, as run.mjs has it). */
const outDir = () => process.env.E2E_OUT ?? fileURLToPath(new URL("../out", import.meta.url));

/**
 * Lets the app and its web processes leave a core when they crash: their
 * soft core limit is 0 by default. Lifted on tauri-driver and what it has
 * started by now (WebKitWebDriver), so the apps their sessions start later
 * inherit it; with the kernel's usual pattern (`core`, with the pid) the
 * file lands in the crashing process's working directory, the run's output
 * folder (tauri-driver's, passed down). Linux only; a run goes on without it.
 */
function allowCores(pid) {
  try {
    for (const p of [String(pid), ...processesUnder(pid)])
      execFileSync("prlimit", ["--pid", p, "--core=unlimited"], { stdio: ["ignore", "ignore", "pipe"] });
  } catch (e) {
    const why = e.code === "ENOENT" ? "no prlimit here" : e.stderr?.toString().trim() || e.message;
    console.log(`tauri-driver: a crash leaves no core (${why})`);
  }
}

/** The core files (core.<pid>) in the run's output folder. */
export function cores() {
  try {
    return readdirSync(outDir()).filter((f) => /^core\.\d+$/.test(f));
  } catch {
    return [];
  }
}

/** Core file `name` (in the run's output folder), with the binary it's from as `file` reads it. */
export function describeCore(name) {
  const at = path.join(outDir(), name);
  let from = "the binary unknown: no `file` here";
  try {
    // A web process's core has thousands of program headers, past file's default limit.
    const said = execFileSync("file", ["-b", "-P", "elf_phnum=65535", at], { encoding: "utf8" });
    const exe = said.match(/execfn: '([^']*)'/)?.[1] ?? said.match(/from '([^']*)'/)?.[1];
    from = exe ? `from ${exe}` : said.trim();
  } catch {}
  return `${at} (${from})`;
}

/** A free port on 127.0.0.1. */
function freePort() {
  return new Promise((resolve, reject) => {
    const server = createServer();
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      server.close(() => resolve(port));
    });
    server.on("error", reject);
  });
}

/** Whether 127.0.0.1:`port` can be listened on now. */
function canListen(port) {
  return new Promise((resolve) => {
    const server = createServer();
    server.once("error", () => resolve(false));
    server.listen(port, "127.0.0.1", () => server.close(() => resolve(true)));
  });
}

/**
 * Thrown by a driver when the app's page is gone for good: its WebDriver
 * session ended under it, or tauri-driver isn't there. A wait gives up on it
 * at once (lib/app.mjs's `until`) rather than poll a page that can't come
 * back, and the next scenario starts with a new tauri-driver.
 */
export class SessionLost extends Error {}

/**
 * Why a failed WebDriver call means the session is gone, or null when only
 * that call failed: `failure` is the driver's error answer ({ error, message
 * }) or, when none came, the fetch's error. WebKitWebDriver answers "invalid
 * session id" to every command once the app's web process has died (CI,
 * 2026-10-25: WebKit aborted on an assertion in Skia, and a wait polled the
 * dead session for ten minutes); a refused connection is tauri-driver gone.
 */
export function sessionGone(failure) {
  if (failure?.error === "invalid session id")
    return `the WebDriver session is gone (the app's web process ended?)${failure.message ? `: ${failure.message}` : ""}`;
  if (failure?.cause?.code === "ECONNREFUSED") return "tauri-driver doesn't answer: it isn't running";
  return null;
}

/**
 * How long a new session may take: tauri-driver starting the app and the
 * page answering. Without a limit, fetch's own (undici's headersTimeout, 300
 * s) is what ended a start that never came.
 */
const SESSION_START = 2 * MINUTE;

/** The tauri-driver process, shared by every scenario's session. */
let tauriDriver;
/** Why tauri-driver must be started again before the next session, or null. */
let spoiled = null;
/** Whether tauri-driver is ended with this process (once set up). */
let stopOnExit = false;
/** The apps this tauri-driver's sessions started, by pid, with their binary: ended with it. */
const sessionApps = new Map();

/** How long an app may take to exit once its session is closed, before it's killed. */
const EXIT_WAIT = 5000;
/**
 * How long a session's start may go without an app of its own while one of
 * an earlier session's still runs: the new copy hands over to it and quits
 * at once (often before it can be seen), and the session never comes.
 */
const HANDOVER_WAIT = 5000;
/** How long a killed app, or one the disk holds, may take to be gone. */
const GONE_WAIT = 2 * MINUTE;
/** The name the app has on the session's bus while it runs (Linux): a copy started meanwhile hands over to it. */
const BUS_NAME = "app.vodscribe.SingleInstance";

/** The last session's app (its driver's `proc`) if it wasn't gone when that closed, or null. */
let leaving = null;

/**
 * Whether the app of `proc` is gone, every thread of it, within `ms`. While
 * the disk holds one (Linux's state D: an fsync, which on a busy disk takes
 * many seconds) it can't end, even killed: that time isn't counted, up to
 * GONE_WAIT in all.
 */
async function goneWithin(proc, ms) {
  const asked = Date.now();
  let left = ms;
  let held = null;
  while (proc.exitedAt === null) {
    const from = Date.now();
    if (left <= 0 || from - asked > GONE_WAIT) return false;
    const onDisk = process.platform === "linux" && threadsOf(proc.pid).find((t) => t.state === "D");
    if (onDisk) held = onDisk;
    await sleep(100);
    if (!onDisk) left -= Date.now() - from;
  }
  if (held && Date.now() - asked > EXIT_WAIT)
    console.log(
      `the app (pid ${proc.pid}) took ${seconds(asked)} s to be gone: the disk held it (${held.call ?? held.wchan})`,
    );
  return true;
}

const seconds = (since) => Math.round((Date.now() - since) / 1000);

/** What the session's bus says to a question about BUS_NAME, or null: no bus, or nothing here to ask it with. */
function busSays(question) {
  // (Without its address dbus-send would start a bus of its own.)
  if (process.platform !== "linux" || !process.env.DBUS_SESSION_BUS_ADDRESS) return null;
  const to = ["--dest=org.freedesktop.DBus", "/org/freedesktop/DBus", `org.freedesktop.DBus.${question}`];
  try {
    return execFileSync("dbus-send", ["--session", "--print-reply=literal", ...to, `string:${BUS_NAME}`], {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
      timeout: EXIT_WAIT,
    }).trim();
  } catch {
    return null;
  }
}

/**
 * Before an app starts: waits for the last one to be gone, and its name off
 * the bus. Started sooner, the new one hands over to it, or dies as it goes
 * ("failed to forward arguments to the running instance"), and that would
 * read as the fault of the scenario it's started for. Throws, saying what's
 * left of the last, if it doesn't go.
 */
async function lastGone() {
  if (leaving && !(await goneWithin(leaving, EXIT_WAIT)))
    throw new Error(
      `no app started: the last session's (pid ${leaving.pid}) isn't gone ${seconds(leaving.closedAt)} s after ` +
        `that closed; its threads:\n${formatThreads(threadsOf(leaving.pid))}`,
    );
  leaving = null;
  await waitFor("the name", async () => busSays("NameHasOwner") !== "boolean true", EXIT_WAIT).catch(() => {
    const pid = busSays("GetConnectionUnixProcessID")?.replace("uint32 ", "");
    throw new Error(
      `no app started: another has its name on the session's bus (${BUS_NAME}, pid ${pid ?? "unknown"}), and would be handed over to`,
    );
  });
}

/**
 * The apps (by pid) that said they couldn't listen where WebDriver reaches
 * them, with the address and why, from what they write to tauri-driver's
 * stderr (passed down to them). WebKitWebDriver picks a port for each
 * session by binding a socket to port 0 and closing it, and hands it to the
 * app in WEBKIT_INSPECTOR_SERVER; anything that binds that port before the
 * app's WebKit does (the app's own servers bind 127.0.0.1:0 first, in its
 * setup) leaves the app with no inspector server, and the session never
 * comes (CI run 43070303802: upgrade-0.5.1 waited out its 120 s).
 */
const inspectorRefused = new Map();

/**
 * What a line of an app's stderr says of its inspector server not starting
 * ({ pid, address, why }), or null: GLib's warning, as WebKitGTK writes it.
 */
export function inspectorRefusal(line) {
  const m = line.match(/\([^():]*:(\d+)\): WARNING \*\*:.* Failed to start remote inspector server on (\S+): (.*)$/);
  return m && { pid: Number(m[1]), address: m[2], why: m[3] };
}

/** The TCP states /proc/net/tcp numbers. */
const TCP_STATES = {
  "01": "ESTABLISHED",
  "02": "SYN_SENT",
  "03": "SYN_RECV",
  "04": "FIN_WAIT1",
  "05": "FIN_WAIT2",
  "06": "TIME_WAIT",
  "07": "CLOSE",
  "08": "CLOSE_WAIT",
  "09": "LAST_ACK",
  "0A": "LISTEN",
  "0B": "CLOSING",
};

/**
 * What has local TCP port `port` now, in words: each socket's state and the
 * process holding it (Linux, through /proc; null elsewhere). `app` is the
 * pid to call "the app itself".
 */
export function holdersOf(port, app = null) {
  if (process.platform !== "linux") return null;
  const sockets = [];
  for (const file of ["/proc/net/tcp", "/proc/net/tcp6"]) {
    let rows;
    try {
      rows = readFileSync(file, "utf8").split("\n").slice(1);
    } catch {
      continue;
    }
    for (const row of rows) {
      const [, local, , state, , , , , , inode] = row.trim().split(/\s+/);
      if (inode !== undefined && parseInt(local.split(":")[1], 16) === port)
        sockets.push({ state: TCP_STATES[state] ?? state, link: `socket:[${inode}]` });
    }
  }
  if (!sockets.length) return "nothing by now";
  const owners = new Map();
  const wanted = new Set(sockets.map((s) => s.link));
  for (const pid of readdirSync("/proc").filter((d) => /^\d+$/.test(d))) {
    let fds;
    try {
      fds = readdirSync(`/proc/${pid}/fd`);
    } catch {
      continue;
    }
    for (const fd of fds) {
      try {
        const link = readlinkSync(`/proc/${pid}/fd/${fd}`);
        if (wanted.has(link)) owners.set(link, pid);
      } catch {}
    }
  }
  const named = (pid) => {
    if (Number(pid) === app) return `pid ${pid} (the app itself)`;
    try {
      return `pid ${pid} (${readFileSync(`/proc/${pid}/comm`, "utf8").trim()})`;
    } catch {
      return `pid ${pid}`;
    }
  };
  const said = sockets.map(({ state, link }) => {
    const pid = owners.get(link);
    return `${pid ? named(pid) : link === "socket:[0]" ? "no process" : "a process not seen"}, ${state}`;
  });
  return [...new Set(said)].join("; ");
}

/** Whether process `pid` (a number) is still the app of binary `exe`. */
function isApp(pid, exe) {
  try {
    return readlinkSync(`/proc/${pid}/exe`) === realpathSync(exe);
  } catch {
    return false;
  }
}

/**
 * Kills what `driver` (tauri-driver) started: WebKitWebDriver, and the apps.
 * An app left running takes the next one's start: the app is
 * single-instance, so the new copy hands over to the old and quits, and the
 * session never comes (CI, 2026-10-25: every later scenario on the shard
 * waited 300 s for it). Waits for nothing, so that it can be done as this
 * process exits. Returns the pids killed.
 */
function killUnder(driver) {
  // (Found through /proc: elsewhere, tauri-driver alone.) A tauri-driver that
  // died has none under it any more: its apps were handed to another parent,
  // so those its sessions found are ended by their pids.
  const killed = (process.platform === "linux" ? processesUnder(driver.pid) : []).map(Number);
  for (const pid of killed) {
    try {
      process.kill(pid, "SIGKILL");
    } catch {}
  }
  for (const [pid, exe] of sessionApps) {
    if (!isApp(pid, exe)) continue;
    console.log(`tauri-driver: its app (pid ${pid}) outlived it: killed`);
    killed.push(pid);
    try {
      process.kill(pid, "SIGKILL");
    } catch {}
  }
  sessionApps.clear();
  return killed;
}

/** Ends tauri-driver with all it started. */
async function stopTauriDriver() {
  const driver = tauriDriver;
  tauriDriver = null;
  const killed = killUnder(driver);
  if (driver.exitCode === null && driver.signalCode === null) {
    const ended = new Promise((resolve) => driver.once("exit", resolve));
    driver.kill("SIGKILL");
    await ended;
  }
  // The apps too: one still going would take the next one's start. (Not gone by then, the next start says so.)
  await waitFor("its apps gone", async () => !killed.some(alive), GONE_WAIT).catch(() => {});
}

/** Ends tauri-driver, if it runs, with whatever it started (as this process's exit does). */
export async function stopWebDriver() {
  if (tauriDriver) await stopTauriDriver();
}

/**
 * A session of the app, through tauri-driver. `starts` is what to start for
 * it, where that isn't its binary but a script that becomes it (lib/profile.sh):
 * the app is known by its binary, `app`. `again` is set on the second
 * try after the first's app couldn't listen for WebDriver (inspectorRefused):
 * the new session gets a new port, and a second refusal fails the start.
 * `goneMs` is how long the app has to be gone once killed, at the close.
 */
export async function webdriver(app, { starts = app, again = false, goneMs = GONE_WAIT } = {}) {
  // Another port for runs side by side on one computer: E2E_DRIVER_PORT.
  const port = Number(process.env.E2E_DRIVER_PORT ?? 4444);
  const base = `http://127.0.0.1:${port}`;
  if (tauriDriver && (spoiled || tauriDriver.exitCode !== null || tauriDriver.signalCode !== null)) {
    console.log(`tauri-driver: started again (${spoiled ?? "it had ended"})`);
    await stopTauriDriver();
  }
  await lastGone();
  if (!tauriDriver) {
    // One already there (a killed run's, or a person's own) would take this
    // run's sessions, and start the app in its environment: on another data
    // folder. Given a moment, for one that's just ending.
    await waitFor("the port", () => canListen(port), EXIT_WAIT).catch(() => {
      const holders = holdersOf(port);
      throw new Error(
        `port ${port}, for tauri-driver, is taken${holders ? ` (${holders})` : ""}: ` +
          "end what has it, or name another with E2E_DRIVER_PORT",
      );
    });
    spoiled = null;
    // Paths as given, from this process's folder: the driver starts in another (below).
    const command = (cmd) => (cmd.includes("/") || cmd.includes("\\") ? path.resolve(cmd) : cmd);
    const native = process.env.NATIVE_DRIVER ? ["--native-driver", command(process.env.NATIVE_DRIVER)] : [];
    // The native driver's port too (tauri-driver's default is 4445 for
    // every run): two runs side by side would otherwise share one
    // WebKitWebDriver, each sending its sessions to the other's.
    native.push("--native-port", String(await freePort()));
    // In the output folder: the app and its web processes inherit it, and
    // a crash's core lands there (allowCores). The app's binary and its
    // sidecars are found by absolute paths.
    mkdirSync(outDir(), { recursive: true });
    tauriDriver = spawn(command(process.env.TAURI_DRIVER ?? "tauri-driver"), ["--port", String(port), ...native], {
      cwd: outDir(),
      stdio: ["ignore", "inherit", "pipe"],
    });
    // Passed on as it comes, and read for an app that couldn't listen for WebDriver.
    let partial = "";
    tauriDriver.stderr.setEncoding("utf8");
    tauriDriver.stderr.on("data", (chunk) => {
      process.stderr.write(chunk);
      const lines = (partial + chunk).split("\n");
      partial = lines.pop();
      for (const line of lines) {
        const refused = inspectorRefusal(line);
        if (refused) inspectorRefused.set(refused.pid, refused);
      }
    });
    if (!stopOnExit) {
      stopOnExit = true;
      process.on("exit", () => {
        if (!tauriDriver) return;
        killUnder(tauriDriver);
        tauriDriver.kill();
      });
    }
    let ended = null;
    tauriDriver.once("exit", (code, signal) => (ended ??= signal ?? `code ${code}`));
    tauriDriver.once("error", (e) => (ended ??= e.message));
    await waitFor("tauri-driver", async () => ended !== null || (await fetch(`${base}/status`)).ok, MINUTE).catch(
      (e) => {
        spoiled = "it never answered";
        throw e;
      },
    );
    if (ended !== null) {
      tauriDriver = null;
      throw new Error(`tauri-driver ended before it answered on port ${port} (${ended}): see its output above`);
    }
    // Once it answers, its WebKitWebDriver has started too; no app has yet.
    if (process.platform === "linux") allowCores(tauriDriver.pid);
  }
  // Why this session is gone, once it is: every call after says so at once.
  let lost = null;
  const lose = (why) => {
    lost ??= why;
    spoiled ??= why;
    return new SessionLost(why);
  };
  const wd = async (method, url, body, signal) => {
    if (lost) throw new SessionLost(lost);
    let res;
    try {
      res = await fetch(base + url, {
        method,
        headers: { "Content-Type": "application/json" },
        body: body && JSON.stringify(body),
        signal,
      });
    } catch (e) {
      const why = sessionGone(e);
      if (why) throw lose(`${why} (${method} ${url})`);
      throw new Error(`${method} ${url}: ${e.message}${e.cause ? ` (${e.cause.code ?? e.cause.message})` : ""}`);
    }
    const json = await res.json();
    if (!res.ok) {
      const value = json.value ?? json;
      const said = `${method} ${url}: ${JSON.stringify(value)}`;
      const why = sessionGone(value);
      if (why) throw lose(`${why} (${said})`);
      throw new Error(said);
    }
    return json.value;
  };
  const limit = AbortSignal.timeout(SESSION_START);
  // The start fails at once when its app has gone without a session (handed
  // over to another copy still running, or ended on its own): the driver
  // would wait out SESSION_START for it.
  const early = new AbortController();
  const earlier = new Set(appPids(app));
  const asked = Date.now();
  const seen = new Set();
  // This session's app couldn't listen for WebDriver: what it said, and what had the port.
  let refused = null;
  const watch = setInterval(() => {
    const now = appPids(app);
    const mine = now.filter((pid) => !earlier.has(pid));
    for (const pid of mine) seen.add(pid);
    const said = mine.map((pid) => inspectorRefused.get(Number(pid))).find(Boolean);
    if (said) {
      inspectorRefused.delete(said.pid);
      const port = Number(said.address.split(":").pop());
      refused = { ...said, holders: holdersOf(port, said.pid) };
      early.abort(
        `the app (pid ${said.pid}) couldn't listen for WebDriver on ${said.address} (${said.why}; the port has: ${refused.holders})`,
      );
      return;
    }
    const others = now.filter((pid) => earlier.has(pid));
    const after = ((Date.now() - asked) / 1000).toFixed(1);
    const still = others.length
      ? `another instance still running? pid ${others.join(", ")} of this run's is`
      : "no other copy of it is running: see its output above";
    if (seen.size && !mine.length)
      early.abort(
        `the app (pid ${[...seen].join(", ")}) exited ${after} s after its start, before its session started: ${still}`,
      );
    else if (!seen.size && others.length && Date.now() - asked > HANDOVER_WAIT)
      early.abort(`no app of its own ${after} s after its start, before its session started: ${still}`);
  }, 100);
  let session;
  try {
    const caps = { capabilities: { alwaysMatch: { "tauri:options": { application: path.resolve(starts) } } } };
    session = (await wd("POST", "/session", caps, AbortSignal.any([limit, early.signal]))).sessionId;
  } catch (e) {
    // The driver may be left waiting on that app: a new one for the next.
    spoiled ??= "the last session didn't start";
    // Once more, on a new port: the port was taken in the moment after
    // WebKitWebDriver chose it (inspectorRefused), not refused by the app.
    // This app ended first: still running, it would take the next one's
    // start (single-instance).
    if (refused && !again) {
      clearInterval(watch);
      console.log(`tauri-driver: ${early.signal.reason}: the session once more`);
      for (const pid of seen) {
        try {
          process.kill(Number(pid), "SIGKILL");
        } catch {}
      }
      await waitFor("the app killed", async () => ![...seen].some((pid) => isApp(pid, app)), EXIT_WAIT).catch(() => {});
      return webdriver(app, { starts, again: true, goneMs });
    }
    if (early.signal.aborted) throw new Error(early.signal.reason);
    if (!limit.aborted) throw e;
    const older = appPid(app);
    const running = older ? ` (an app of this run, pid ${older}, is still running)` : "";
    throw new Error(`no WebDriver session in ${SESSION_START / 1000} s${running}`);
  } finally {
    clearInterval(watch);
  }
  // The app runs under the native driver, which doesn't say when it ends:
  // found by its binary under this process (Linux), and watched.
  const pid = appPids(app).find((pid) => !earlier.has(pid)) ?? appPid(app);
  const proc = { exe: app, pid: pid && Number(pid), closedAt: null, exitedAt: null, exit: null };
  if (proc.pid) {
    watchExit(proc);
    sessionApps.set(proc.pid, app);
  }
  return {
    run: (body, args = []) =>
      wd("POST", `/session/${session}/execute/sync`, { script: `return (async () => { ${body} })()`, args }),
    screenshot: async () => Buffer.from(await wd("GET", `/session/${session}/screenshot`), "base64"),
    // WebDriver's Switch To Window, to the window it's on. WebKitWebDriver
    // doesn't give the window the keyboard with it (openbox, 2026-10-23:
    // the OS does, os.activate); msedgedriver's not tried yet.
    focus: async () => {
      const handle = await wd("GET", `/session/${session}/window`);
      await wd("POST", `/session/${session}/window`, { handle });
    },
    // WebDriver's Set Window Rect, which sizes the whole window: the page is
    // asked for plus what the window has around its page now. (The installed
    // app has no e2e_set_inner_size: that's only in builds with the feature.)
    resize: async (width, height) => {
      const rect = await wd("GET", `/session/${session}/window/rect`);
      const page = await wd("POST", `/session/${session}/execute/sync`, {
        script: "return { width: innerWidth, height: innerHeight }",
        args: [],
      });
      await wd("POST", `/session/${session}/window/rect`, {
        width: width + rect.width - page.width,
        height: height + rect.height - page.height,
      });
    },
    close: async ({ hung } = {}) => {
      proc.closedAt = Date.now();
      let early = proc.exitedAt !== null;
      await wd("DELETE", `/session/${session}`).catch(() => {});
      if (!proc.pid) return null;
      early ||= !!lost;
      let end = null;
      // The driver answers before its app is gone: one still running takes
      // the next session's start (stopTauriDriver), so it's waited for. A lost
      // session can't end its app: still running, its page crashed or hung;
      // gone, the app ended first. Said whether or not a crash left a core.
      if (!(await goneWithin(proc, EXIT_WAIT))) {
        end = lost
          ? `the app (pid ${proc.pid}) ran on without its page (${lost}): killed`
          : `the app (pid ${proc.pid}) still ran ${seconds(proc.closedAt)} s after its session closed: killed`;
        console.log(end);
        keepHung(hung, proc.pid);
        try {
          process.kill(proc.pid, "SIGKILL");
        } catch {}
        if (!(await goneWithin(proc, goneMs))) leaving = proc;
      } else if (early && !proc.quits) {
        end = `the app (pid ${proc.pid}) had ended before its session was closed`;
        console.log(end);
      }
      sessionApps.delete(proc.pid);
      return end;
    },
    proc,
  };
}

/** How much of the app's stderr the bridge keeps (characters, the last). */
const STDERR_KEPT = 64 * 1024;

/**
 * The app, through its own test hook. `listenMs` is how long it has to
 * listen, `quitMs` how long to quit once asked, before it's killed.
 */
export async function bridge(app, { listenMs = MINUTE, quitMs = 20_000 } = {}) {
  await lastGone();
  const port = await freePort();
  const token = randomBytes(24).toString("hex");
  const base = `http://127.0.0.1:${port}`;
  // A .app is started by its binary, so the test holds the process.
  const exe = app.endsWith(".app") ? path.join(app, "Contents", "MacOS", path.basename(app, ".app")) : app;
  const child = spawn(exe, [], {
    env: { ...process.env, VODSCRIBE_E2E_PORT: String(port), VODSCRIBE_E2E_TOKEN: token },
    stdio: ["ignore", "inherit", "pipe"],
  });
  // Ended with this process: left, it would take the next run's starts.
  const stop = () => child.kill("SIGKILL");
  process.once("exit", stop);
  let exited = null;
  const proc = { exe, pid: child.pid, closedAt: null, exitedAt: null, exit: null, stderr: "" };
  child.stderr.on("data", (chunk) => {
    process.stderr.write(chunk);
    proc.stderr = (proc.stderr + chunk).slice(-STDERR_KEPT);
  });
  child.on("exit", (code, signal) => {
    process.off("exit", stop);
    exited = signal ?? code;
    proc.exitedAt = Date.now();
    proc.exit = signal ? `signal ${signal}` : `code ${code}`;
  });
  // One that can't be started at all (no such file, not a program) has no exit.
  child.on("error", (e) => {
    if (child.pid !== undefined) return;
    process.off("exit", stop);
    exited = e.message;
  });
  const post = (url, body) =>
    fetch(base + url, {
      method: "POST",
      headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" },
      body: body && JSON.stringify(body),
    });
  await waitFor(
    "the app's test hook",
    async () => {
      // Gone already: no use waiting on (said below).
      if (exited !== null) return true;
      // Any answer, even "no window yet", means it's listening.
      await post("/run", { script: "return 1", wait_ms: 1 });
      return true;
    },
    listenMs,
  ).catch(async (e) => {
    if (exited !== null) return;
    // Nothing will close an app that never listened: left running, it holds
    // the data folder and, the app being single-instance, takes every later
    // start (each then "exits (0) before it listened").
    child.kill("SIGKILL");
    await waitFor("the app killed", async () => exited !== null, 20_000).catch(() => {});
    throw e;
  });
  if (child.pid === undefined) throw new Error(`the app couldn't be started: ${exited}`);
  if (exited !== null) throw new Error(`the app exited (${exited}) before it listened`);
  const driver = {
    run: async (body, args = [], waitMs = 30_000) => {
      if (exited !== null) throw new Error(`the app exited (${exited})`);
      // A script that doesn't parse never answers from the page: say so here.
      try {
        new Script(`(async function () { ${body} })`);
      } catch (e) {
        throw new Error(`the script doesn't parse (${e.message}): ${body}`);
      }
      const res = await post("/run", { script: body, args, wait_ms: waitMs });
      const text = await res.text();
      if (!res.ok) throw new Error(`the test hook: ${res.status} ${text}`);
      const answer = JSON.parse(text);
      if (!answer.ok) throw new Error(answer.value);
      return answer.value;
    },
    screenshot: async () => screen(),
    // Nothing of its own: the hook runs scripts in the page, and the OS
    // brings the app to the front (App.focused).
    focus: async () => {},
    // The e2e build's own command, which sizes the page itself.
    resize: (width, height) =>
      driver.run(
        `return window.__TAURI_INTERNALS__.invoke("e2e_set_inner_size", arguments[0]).catch((e) => {
          throw new Error(String(e));
        })`,
        [{ width, height }],
      ),
    close: async ({ hung } = {}) => {
      proc.closedAt = Date.now();
      // (Gone before it was asked, a crash earlier on or a quit of the scenario's own, has its end told too.)
      const early = exited !== null;
      await post("/quit").catch(() => {});
      if (!(await goneWithin(proc, quitMs))) {
        const end = `the app (pid ${child.pid}) still ran ${seconds(proc.closedAt)} s after it was asked to quit: killed`;
        console.log(end);
        keepHung(hung, child.pid);
        child.kill("SIGKILL");
        // Till it's gone: it holds the data folder, and takes the next one's start.
        if (!(await goneWithin(proc, GONE_WAIT))) leaving = proc;
        return end;
      }
      if (proc.exit === "code 0") return null;
      return `the app (pid ${child.pid}) ended with ${proc.exit} ${early ? "before it was asked to quit" : "as it quit"}`;
    },
    proc,
  };
  return driver;
}

/** The whole screen, where the platform can take it without a driver. */
function screen() {
  if (process.platform !== "darwin") return null;
  const file = path.join(tmpdir(), `vodscribe-e2e-${process.pid}.png`);
  execFileSync("screencapture", ["-x", file]);
  const png = readFileSync(file);
  rmSync(file, { force: true });
  return png;
}
