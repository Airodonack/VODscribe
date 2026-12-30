// Windows' receivers for drags out of the window (drag-promise), and File
// Explorer as a source of drags into it (drop-virtual): File
// Explorer on a folder of the test's own, an app that takes real files only
// (a WinForms form taking FileDrop, as many apps do), Explorer's copy
// dialogs, and the app's own windows. Also a form that drags a link as a
// browser does (drop-link). All through PowerShell, in the
// signed-in session the tests run in (runners.mjs starts them there). Each
// opens its window where it's told, beside the app's, and closes only its own.

import { execFileSync, spawn } from "node:child_process";
import { existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

/** user32, for the windows these find and place. */
const USER32 = `Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type @'
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class Win {
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc f, IntPtr l);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int cx, int cy, uint f);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern int GetSystemMetrics(int i);
  public static List<IntPtr> Tops() { var l = new List<IntPtr>(); EnumWindows((h, p) => { if (IsWindowVisible(h)) l.Add(h); return true; }, IntPtr.Zero); return l; }
  public static string Text(IntPtr h) { var s = new StringBuilder(512); GetWindowText(h, s, 512); return s.ToString(); }
  public static string Cls(IntPtr h) { var s = new StringBuilder(256); GetClassName(h, s, 256); return s.ToString(); }
  public static uint Pid(IntPtr h) { uint p; GetWindowThreadProcessId(h, out p); return p; }
}
'@
[Win]::SetProcessDPIAware() | Out-Null
function Dialogs { [Win]::Tops() | Where-Object { $p = (Get-Process -Id ([Win]::Pid($_)) -ErrorAction SilentlyContinue).ProcessName; $p -eq 'explorer' -and [Win]::Cls($_) -notmatch '^(CabinetWClass|Shell_.*|Progman|WorkerW|.*Tray.*)$' -and [Win]::Text($_) } }
`;

/** Runs `script` (written to a file: its here-strings and blocks span lines) and gives what it printed. */
function powershell(script) {
  const file = path.join(tmpdir(), `vodscribe-e2e-${process.pid}-explorer.ps1`);
  writeFileSync(file, script);
  try {
    return execFileSync(
      "powershell.exe",
      ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", file],
      {
        encoding: "utf8",
      },
    ).trim();
  } finally {
    rmSync(file, { force: true });
  }
}

/** The primary screen's size in pixels. */
export function screenSize() {
  const [w, h] = powershell(`${USER32} "$([Win]::GetSystemMetrics(0)) $([Win]::GetSystemMetrics(1))"`)
    .split(" ")
    .map(Number);
  return { w, h };
}

/** Moves process `pid`'s main window (the visible one with a title) to `rect` ({x, y, w, h}, its outer box),
 *  restored first if it was minimized (it can open so, after the desktop was shown). */
export function placeWindowOf(pid, rect) {
  const done = powershell(
    `${USER32}
     $h = [Win]::Tops() | Where-Object { [Win]::Pid($_) -eq ${pid} -and [Win]::Text($_) } | Select-Object -First 1
     if (-not $h) { 'none'; exit }
     [Win]::ShowWindow($h, 9) | Out-Null
     [Win]::SetWindowPos($h, [IntPtr]::Zero, ${rect.x}, ${rect.y}, ${rect.w}, ${rect.h}, 0x44) | Out-Null; 'placed'`,
  );
  if (done !== "placed") throw new Error(`process ${pid} has no window to place`);
}

/**
 * Explorer's dialogs up now (copying, an error): each one's title and the
 * texts in it, as UI Automation reads them.
 */
export function explorerDialogs() {
  const out = powershell(
    `${USER32}
     $all = @(foreach ($h in Dialogs) {
       $texts = @()
       try {
         $e = [System.Windows.Automation.AutomationElement]::FromHandle($h)
         foreach ($x in $e.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)) {
           if ($x.Current.Name) { $texts += $x.Current.Name } }
       } catch {}
       [pscustomobject]@{ title = [Win]::Text($h); class = [Win]::Cls($h); texts = $texts }
     })
     ConvertTo-Json -Depth 3 -InputObject $all`,
  );
  return out ? [JSON.parse(out)].flat() : [];
}

/** Closes Explorer's dialogs left up (a copy's, an error's). */
export function closeExplorerDialogs() {
  powershell(
    `${USER32} foreach ($h in Dialogs) { [Win]::PostMessage($h, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null }`,
  );
}

/**
 * Opens a File Explorer window on folder `dir`, at `rect` (screen pixels):
 * where to drop on it (`drop`, in its list of files), and `close()`, which
 * closes that window only, and any dialog Explorer left up.
 */
export async function openExplorer(dir, rect) {
  const placed = powershell(
    `${USER32}
     Start-Process explorer.exe '${dir}'
     $win = $null
     for ($i = 0; $i -lt 75 -and -not $win; $i++) {
       Start-Sleep -Milliseconds 200
       foreach ($w in (New-Object -ComObject Shell.Application).Windows()) {
         try { if ($w.Document.Folder.Self.Path -eq '${dir}') { $win = $w } } catch {}
       }
     }
     if (-not $win) { 'none'; exit }
     [Win]::SetWindowPos([IntPtr]$win.HWND, [IntPtr]::Zero, ${rect.x}, ${rect.y}, ${rect.w}, ${rect.h}, 0x40) | Out-Null
     "$($win.HWND)"`,
  );
  if (placed === "none") throw new Error(`no Explorer window opened on ${dir}`);
  await sleep(800);
  const close = () => {
    powershell(
      `foreach ($w in (New-Object -ComObject Shell.Application).Windows()) {
         try { $p = $w.Document.Folder.Self.Path } catch { $p = '' }
         if ($p -eq '${dir}') { $w.Quit() }
       }`,
    );
    closeExplorerDialogs();
  };
  return { drop: { x: rect.x + Math.round(rect.w / 2), y: rect.y + Math.round(rect.h * 0.6) }, close };
}

/**
 * Where the item named `name` is in the Explorer window open on `dir`
 * (by its name's start, screen pixels: a row of the details view runs past
 * the window), as UI Automation finds it in the list of files; or null. (Explorer may show it without its extension.)
 */
export function itemIn(dir, name) {
  const stem = name.replace(/\.[^.]+$/, "");
  const out = powershell(
    `${USER32}
     $win = $null
     foreach ($w in (New-Object -ComObject Shell.Application).Windows()) {
       try { if ($w.Document.Folder.Self.Path -eq '${dir}') { $win = $w } } catch {}
     }
     if (-not $win) { 'none'; exit }
     $e = [System.Windows.Automation.AutomationElement]::FromHandle([IntPtr]$win.HWND)
     $items = $e.FindAll([System.Windows.Automation.TreeScope]::Descendants,
       (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::ListItem)))
     foreach ($x in $items) {
       if ($x.Current.Name -eq '${name}' -or $x.Current.Name -eq '${stem}') {
         $r = $x.Current.BoundingRectangle
         "$([int]($r.X + [Math]::Min(40, $r.Width / 2))) $([int]($r.Y + $r.Height / 2))"; exit
       }
     }
     'none'`,
  );
  if (out === "none") return null;
  const [x, y] = out.split(" ").map(Number);
  return { x, y };
}

/**
 * Waits for the form `child` runs to say "ready" in its log (`said`), and
 * kills it if that wait fails for any reason: a form left up is TopMost, so
 * it stays over the app's window for the rest of the suite, and every check
 * of the screen after it sees the form instead.
 */
async function ready(child, said, what) {
  try {
    for (let waited = 0; !said().includes("ready"); waited += 100) {
      if (waited > 20_000) throw new Error(`${what} didn't open`);
      await sleep(100);
    }
    await sleep(500);
  } catch (e) {
    child.kill();
    throw e;
  }
}

// The forms below log with AppendAllText, which lets others read the log
// while it writes; Add-Content doesn't, so the tests' reads of it while it
// wrote failed with EBUSY, and its writes during theirs were lost.

/** The WinForms receiver: takes a drop only as real files (FileDrop), logs what it got; or, with $refuse, refuses
 *  every drag. First it logs the name its own program gives itself (the FileDescription in its version information). */
const RECEIVER = `param([string]$log, [int]$x, [int]$y, [int]$w, [int]$h, [int]$refuse)
Add-Type -AssemblyName System.Windows.Forms
function L($m) { [IO.File]::AppendAllText($log, "$m\`r\`n") }
$f = New-Object System.Windows.Forms.Form
$f.Text = 'Real files only'; $f.AllowDrop = $true; $f.TopMost = $true
$f.StartPosition = 'Manual'; $f.Location = New-Object System.Drawing.Point($x, $y); $f.Size = New-Object System.Drawing.Size($w, $h)
$f.Add_DragEnter({ param($s, $e)
  if ($refuse) { $e.Effect = 'None'; L 'refused' }
  elseif ($e.Data.GetDataPresent([System.Windows.Forms.DataFormats]::FileDrop)) { $e.Effect = 'Copy' } else { $e.Effect = 'None' } })
$f.Add_DragDrop({ param($s, $e)
  $files = @($e.Data.GetData([System.Windows.Forms.DataFormats]::FileDrop))
  if (-not $files -or -not $files[0]) { L 'gave nothing' }
  foreach ($p in $files) { if ($p) { if (Test-Path $p) { L "took $p" } else { L "missing $p" } } } })
L "named $((Get-Process -Id $PID).MainModule.FileVersionInfo.FileDescription)"
$f.Add_Shown({ L 'ready' })
[System.Windows.Forms.Application]::Run($f)
`;

/**
 * Opens an app that takes real files only (CF_HDROP: Windows PowerShell's
 * WinForms form) at `rect`: where to drop on it, the `name` its program gives
 * itself (which differs between Windows images: "Windows PowerShell",
 * "Windows PowerShell 5.1"), what it has said (`said()`: "gave nothing",
 * "took <path>", "missing <path>"), and `close()`. With `refuses`, it
 * refuses every drag instead (and says "refused").
 */
export async function openFilesOnly(work, rect, { refuses = false } = {}) {
  const script = path.join(work, "files-only.ps1");
  const log = path.join(work, "files-only.log");
  writeFileSync(script, RECEIVER);
  writeFileSync(log, "");
  const child = spawn(
    "powershell.exe",
    [
      ...["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", script, log],
      ...[rect.x, rect.y, rect.w, rect.h, refuses ? 1 : 0].map(String),
    ],
    { stdio: "ignore" },
  );
  const said = () => (existsSync(log) ? readFileSync(log, "utf8").split(/\r?\n/).filter(Boolean) : []);
  await ready(child, said, "the app that takes real files only");
  const name = said()
    .find((l) => l.startsWith("named "))
    ?.slice("named ".length)
    .trim();
  if (!name) {
    child.kill();
    throw new Error(`PowerShell gives itself no name: it says ${JSON.stringify(said())}`);
  }
  return {
    name,
    drop: { x: rect.x + Math.round(rect.w / 2), y: rect.y + Math.round(rect.h / 2) },
    said,
    close: () => child.kill(),
  };
}

/** The WinForms link giver: pressed and dragged from, it drags $link as a
 *  browser does a link (UniformResourceLocatorW and its text), or with
 *  $textOnly as selected text alone (CF_UNICODETEXT); logs how the drag ended. */
const LINK_GIVER = `param([string]$log, [string]$link, [int]$textOnly, [int]$x, [int]$y, [int]$w, [int]$h)
Add-Type -AssemblyName System.Windows.Forms
function L($m) { [IO.File]::AppendAllText($log, "$m\`r\`n") }
$f = New-Object System.Windows.Forms.Form
$f.Text = 'Link giver'; $f.TopMost = $true; $f.BackColor = 'Teal'
$f.StartPosition = 'Manual'; $f.Location = New-Object System.Drawing.Point($x, $y); $f.Size = New-Object System.Drawing.Size($w, $h)
$script:dragging = $false
$f.Add_MouseDown({ $script:dragging = $false })
$f.Add_MouseMove({ param($s, $e)
  if ($e.Button -ne 'Left' -or $script:dragging) { return }
  $script:dragging = $true
  $data = New-Object System.Windows.Forms.DataObject
  if (-not $textOnly) {
    $bytes = [System.Text.Encoding]::Unicode.GetBytes($link + [char]0)
    $data.SetData('UniformResourceLocatorW', (New-Object System.IO.MemoryStream(,$bytes)))
  }
  $data.SetData([System.Windows.Forms.DataFormats]::UnicodeText, $link)
  L 'drag begins'
  $done = $f.DoDragDrop($data, [System.Windows.Forms.DragDropEffects]'Copy, Link')
  L "ended with $done" })
$f.Add_Shown({ L 'ready' })
[System.Windows.Forms.Application]::Run($f)
`;

/**
 * Opens the link giver (`LINK_GIVER`) for `link` at `rect`, its script and
 * log in folder `work`: where to press to drag from it (`from`), what it has
 * said (`said()`), and `close()`. With `textOnly`, the link goes as text alone.
 */
export async function openLinkGiver(work, rect, link, { textOnly = false } = {}) {
  const script = path.join(work, "link-giver.ps1");
  const log = path.join(work, "link-giver.log");
  writeFileSync(script, LINK_GIVER);
  writeFileSync(log, "");
  const child = spawn(
    "powershell.exe",
    [
      ...["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", script, log, link],
      ...[textOnly ? 1 : 0, rect.x, rect.y, rect.w, rect.h].map(String),
    ],
    { stdio: "ignore" },
  );
  const said = () => (existsSync(log) ? readFileSync(log, "utf8").split(/\r?\n/).filter(Boolean) : []);
  await ready(child, said, "the link giver");
  return {
    from: { x: rect.x + Math.round(rect.w / 2), y: rect.y + Math.round(rect.h / 2) },
    said,
    close: () => child.kill(),
  };
}
