// The app quit while its library's disk doesn't answer, as another program
// that has the library makes it: the change just made isn't saved yet, so the
// window stays and says so, and the app ends by itself once the disk answers,
// the change saved; or at once by Quit anyway, without it. Asked for as Ctrl+Q
// asks, and by the system: the window's close on Linux and Windows, Quit in
// the Dock on macOS.

import { execFileSync } from "node:child_process";
import { DatabaseSync } from "node:sqlite";

import { until } from "../lib/app.mjs";
import { libraryPath } from "../lib/data.mjs";
import * as os from "../lib/os.mjs";

const SAVING = "Saving your last change. The disk your library is on isn't answering.";

/** What the message says, once it shows. */
const said = (app) => app.js(`return document.querySelector(".modal.small [role=status]")?.textContent.trim() ?? null`);

/** Has the page call `command`, whose answer may never come: the app may end. */
const asks = (app, command) =>
  app.js(`window.__TAURI_INTERNALS__.invoke(arguments[0]).catch(() => {}); return true`, command).catch(() => {});

/** The system asks the app to quit, as a click of its window's close button or the Dock's Quit does. */
function systemQuits(app) {
  const { pid } = app.driver.proc;
  if (process.platform === "darwin") {
    const quit = `ObjC.import("AppKit"); $.NSRunningApplication.runningApplicationWithProcessIdentifier(${pid}).terminate`;
    execFileSync("osascript", ["-l", "JavaScript", "-e", quit]);
  } else if (process.platform === "win32") {
    execFileSync("powershell", ["-NoProfile", "-Command", `(Get-Process -Id ${pid}).CloseMainWindow()`]);
  } else {
    os.activate(app.driver.proc);
    execFileSync("xdotool", ["key", "alt+F4"]);
  }
}

export default {
  name: "quit-waits",
  // What a person should see at each checkpoint (verify.mjs).
  expects: {
    "quit-waits":
      "The library dimmed behind a small window titled VODscribe, with no close button, that says Saving your last change. The disk your library is on isn't answering. and has one button, Quit anyway.",
  },
  async run(app, ctx) {
    const cannot = os.unavailable();
    if (cannot) ctx.skip(cannot);
    if (!app.driver.proc?.pid) ctx.skip("the app's process isn't known here");
    /** Makes an edit the disk doesn't save, quits by `quit`, and waits for the message. */
    const quitUnsaved = async (quit) => {
      await app.toLibrary();
      const other = new DatabaseSync(libraryPath(), { timeout: 10_000 });
      other.exec("BEGIN IMMEDIATE");
      await asks(app, "create_edit");
      await quit();
      await until("the window to say what it waits for", async () => (await said(app)) === SAVING, 10_000);
      return other;
    };
    const ended = async (proc) => {
      await until("the app to end", () => proc.exitedAt !== null || null, 20_000, { every: 50 });
      await ctx.quit();
    };
    const edits = async () => (await app.invoke("list_edits")).length;

    let other = await quitUnsaved(() => asks(app, "quit_app"));
    await ctx.checkpoint("quit-waits");
    let { proc } = app.driver;
    if (proc.exitedAt !== null) throw new Error("the app ended without its last change");
    proc.quits = true;
    other.exec("ROLLBACK");
    other.close();
    await ended(proc);
    app = await ctx.start();
    await app.toLibrary();
    if ((await edits()) !== 1) throw new Error("the change the quit waited for isn't in the library");
    ctx.log("quit as the disk answered, the change saved");

    other = await quitUnsaved(() => systemQuits(app));
    ({ proc } = app.driver);
    proc.quits = true;
    const pressed = Date.now();
    await app.clickText("Quit anyway").catch(() => {});
    await ended(proc);
    ctx.log(`Quit anyway ended it in ${proc.exitedAt - pressed} ms, the disk still not answering`);
    other.exec("ROLLBACK");
    other.close();
    app = await ctx.start();
    await app.toLibrary();
    if ((await edits()) !== 1) throw new Error("the change given up is in the library");
  },
};
