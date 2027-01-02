# End-to-end tests

These tests drive a built VODscribe through its page, as a person would: a file added and transcribed, clips cut, edits rendered, settings changed, the app restarted. Each scenario starts the app on an empty library.

- `run.mjs`: runs the scenarios against one app on this computer, through WebDriver on Linux or the app's own test hook on Windows and macOS.
- `headless.sh`: runs `run.mjs` on Linux with a display, a D-Bus session and data folders of its own.
- `distros.mjs`: runs them on Linux distributions, each in a podman container with our package installed.
- `runners.mjs`: runs them on another computer over SSH, a "runner", and brings the results back.
- `runners.example.json`: the shape of `runners.json`, the list of runners, which stays out of the repository.
- `merge-results.mjs`: merges shards' results into one summary.
- `durations.mjs`, `durations.json`: each scenario's last passing time, which shards are dealt by.
- `flaky.json`: the flake ledger.
- `budgets.json`: the `perf-*` scenarios' budgets.
- `perf-compare.mjs`: compares two runs' timings, or judges one against the budgets.
- `contact-sheet.mjs`: a page of a run's checkpoints, one column per run.
- `verify.mjs`: has a model judge the checkpoints' pictures.
- `openrouter-stand-in.mjs`: for `verify.test.mjs`, puts a server of the test in OpenRouter's place.
- `profile-setup.sh`: readies a Debian system for profiled runs.
- `update-package.sh`: updates a release to a new .deb or .rpm as the app does, in a container.
- `update-installer.sh`: the same on Windows, with the installers.
- `*.test.mjs`: unit tests of the harness, run with `node --test`.
- `.gitignore`: results, `runners.json`, and SQLite's side files.
- [`scenarios`](scenarios): the scenarios.
- [`lib`](lib): helpers; `app.mjs` drives the page, `os.mjs` the OS's screenshots and clicks, `drivers.mjs` the driver.
- [`fixtures`](fixtures): recorded test files.
- [`gnome-shell`](gnome-shell): an extension for headless GNOME Shell runs.

## What they need

- **Node 24**, the version in `.nvmrc`, which runs the app's TypeScript file the harness imports.
- **tauri-driver**: `cargo install tauri-driver --locked`, on `PATH` or named by `TAURI_DRIVER`; `distros.mjs` mounts it into each container.
- **podman**, for `distros.mjs`, with the network for each distribution's first run. The Node that runs `distros.mjs` is mounted into each container, so use one from nodejs.org, or name one with `E2E_NODE`: a distribution's own package needs that distribution's libraries.
- **For `run.mjs` on Linux**: WebKitWebDriver (`webkit2gtk-driver` on Debian and Ubuntu, `webkitgtk-webdriver` from Ubuntu 26.04, `webkitgtk6.0` on Fedora); Xvfb with `xauth`, openbox, xdotool and D-Bus for `headless.sh`, and ffmpeg; Nautilus, or Dolphin under KDE, for the scenarios that drop a clip on a file manager; `prlimit` and `file` to keep and name crash cores.
- **For `runners.mjs`**: SSH access to each runner by key, and Node on the runner.

### A container to run in

On Linux, a [Distrobox](https://distrobox.it) container keeps those packages off your system and gives everyone the same web engine. It sees your home folder, so it runs the checkout, Node and tauri-driver you have there. This one is Debian 13:

```sh
distrobox create --name vodscribe-tests --image docker.io/library/debian:13 --additional-packages \
  "webkit2gtk-driver libwebkit2gtk-4.1-0 libasound2t64 gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-libav xvfb xauth openbox xdotool dbus procps nautilus file gdb ffmpeg"
distrobox enter vodscribe-tests -- tests/e2e/headless.sh target/debug/vodscribe --only setup,edits
```

A program built on a newer system than the container's may not start in it, for want of a newer glibc. Build in a container as old as the oldest system you test: Ubuntu 22.04 with the packages `build.yml` installs, as CI does.

### Building the packages

With what the root README's "Building from source" lists installed (CI's packages for Ubuntu are in `.github/workflows/build.yml`):

```sh
pnpm install
scripts/prepare-sidecars.sh release
pnpm --filter desktop tauri build --bundles deb,rpm
```

The packages land in `deb/` and `rpm/` under `target/release/bundle/`, or under `CARGO_TARGET_DIR`; `distros.mjs` takes that folder. Tauri leaves earlier versions' packages there: delete them first, as `distros.mjs` refuses two of a kind. For runners, build with the `e2e` feature as `build.yml` does: on Windows `--features e2e --no-bundle`, whose `vodscribe.exe` goes to `runners.mjs` with `--test-app` beside the installer; on macOS `--features e2e --bundles app`.

For `headless.sh` or `run.mjs` alone, a debug build is enough, and quicker:

```sh
scripts/prepare-sidecars.sh debug
pnpm --filter desktop tauri build --debug --features e2e --no-bundle   # target/debug/vodscribe
```

## Running

One scenario on one distribution, then under Wayland, then dark with the host's GPU. Everything after `--` goes to `run.mjs`:

```sh
node tests/e2e/distros.mjs target/release/bundle --only debian-13 -- --only edits
node tests/e2e/distros.mjs target/release/bundle --only debian-13 --env weston -- --only edits
node tests/e2e/distros.mjs target/release/bundle --only fedora-44 --scheme dark --gpu dri -- --only site-plain
```

`DISTROS` in `distros.mjs` lists the distributions. `--env weston` or `--env gnome` runs under a headless Wayland compositor instead of Xvfb with openbox. `--gpu nvidia` passes the host's NVIDIA GPU, and `--gpu dri` its render nodes with the distribution's Mesa.

Directly against an installed app, headless, on a library of its own. `XDG_DATA_HOME` must be an absolute path, and never the home's own data folder: the run refuses both, so no one's library is emptied.

```sh
tests/e2e/headless.sh /usr/bin/vodscribe --only edits
```

It keeps the app's data under `~/.cache/vodscribe-e2e`, or `E2E_HOME`, never where a VODscribe you use keeps its library. Give two runs side by side their own `E2E_HOME`, `E2E_OUT` and `E2E_DRIVER_PORT`.

The `setup` scenario always runs first when chosen, and downloads the tools, then the speech model the app would ask about at the first transcription; the others keep both. Without it, the first scenario downloads them. In a cell choose it too, also to run one scenario again: a cell starts without the ffmpeg setup downloads, which the scenarios that make their videos need, and few distributions come with one. Quit any VODscribe you have open: the run refuses to start beside one.

The screen is 1920 by 1080, as in the cells, so the drag scenarios have room for a file manager beside the app's window; on a smaller screen, or with a Nautilus older than 43, or as root with one from 49 on, they skip. A cell runs as root, so those with such a Nautilus have Dolphin instead. On Linux, drop-virtual drags a video out of a zip in an archive manager (File Roller before 43, Engrampa or Ark), or out of a stand-in where there's none. On the Windows machine, drag-promise drops on File Explorer and on PowerShell forms beside the app, and drop-virtual drags a video out of a zip folder onto the window. On the Mac, drag-promise drops on Finder in icon view and on an app built with swiftc that takes finished files only, and drop-virtual drags a file promise from another such app onto the window.

The app's short mode, the player alone in a short window, is off in every scenario but those that ask for it with `app.shortMode(true)`.

### On a test computer

`runners.mjs` drives the app on a Windows computer or a Mac, a "runner", over SSH:

```sh
node tests/e2e/runners.mjs windows-11 VODscribe_x64-setup.exe --test-app vodscribe.exe --only edits
node tests/e2e/runners.mjs macos-12 VODscribe.app --only edits
```

The app's data on the runner is emptied before each scenario, so use a computer kept for testing. To set one up:

1. Turn on its SSH server, and add your key so that `ssh <host>` asks for nothing. A host from your `~/.ssh/config` works, with its user and port. On Windows leave SSH's shell as it comes, `cmd.exe`: the commands sent are written for it.
2. Install Node there, in the version `.nvmrc` names. On a Mac, `~/.local/node` is looked in too.
3. On a Mac, allow Screen Recording and Accessibility in System Settings › Privacy & Security for the SSH server, listed as `sshd-keygen-wrapper`: the tests take screenshots and click.
4. Sign in on its desktop and stay signed in, with the screensaver and lock off and no window open: one in front stops the run.
5. Copy `runners.example.json` to `runners.json`, which Git ignores, and list it:

| Field  | What it is                                                                                              |
| ------ | ------------------------------------------------------------------------------------------------------- |
| `name` | what you call it on the command line; its results go to `tests/e2e/out/<name>/`                         |
| `host` | the SSH host                                                                                            |
| `os`   | `windows` or `macos`                                                                                    |
| `dir`  | a folder there for the harness and the app, made if missing; an absolute path with forward slashes      |
| `path` | optional: absolute folders to put first on `PATH`, for a Node installed where SSH sessions don't see it |

`E2E_RUNNERS` names another file, to share one list between checkouts. A Windows runner takes one run at a time.

### Crash cores

On Linux the harness lifts tauri-driver's core limit with `prlimit` and starts it in `E2E_OUT`, so a crash leaves `E2E_OUT/core.<pid>`. The scenario fails, and its result line names the file and its binary. To read one, with the binary that crashed:

```sh
gdb -batch -ex bt /usr/lib/x86_64-linux-gnu/webkit2gtk-4.1/WebKitWebProcess tests/e2e/out/core.<pid>
```

A system that pipes cores to systemd-coredump or apport keeps them there; `coredumpctl` lists them.

### Several at once, and shards

`--parallel N` runs N apps at once on Linux, each in a worker with its own D-Bus session, X display, driver port after `E2E_DRIVER_PORT`, and data folders: the `XDG_DATA_HOME`, `XDG_CONFIG_HOME` and `XDG_CACHE_HOME` given, with `-1`, `-2`, … added. Each worker starts with the configured data folder's tools and model, hard-linked, so run setup there first. Output is marked `[w1]`, `[w2]`, …, and results merge into `E2E_OUT` in scenario order. It doesn't combine with `--profile`.

```sh
node tests/e2e/run.mjs /usr/bin/vodscribe --parallel 3
```

Scenarios are dealt longest first, each to the worker with the least so far, by `durations.json`. Refresh it with `node tests/e2e/durations.mjs <out dir>...` when scenarios are added or change a lot; a new one goes last. `--shard i/N` runs the i-th of N such deals, the same on every computer, and combines with `--parallel`. `distros.mjs --parallel N` runs a cell that way; `runners.mjs` passes `--shard` on.

### In CI

`e2e.yml` runs the suite in shards with `run.mjs --shard i/N`: 2 on Ubuntu, 2 on Windows and 3 on macOS, the slowest. Each shard uploads `tests/e2e/out` as `e2e-<target>-<i>`, and a last job runs:

```sh
node tests/e2e/merge-results.mjs --expect <shards> <folder of the artifacts' folders>
```

It prints one summary in `run.mjs`'s words, with a line per shard and per failure, flaky pass, pass in part or skip, and exits 1 on a failed scenario or when fewer shards reported than `--expect`. The fast lane runs the Ubuntu shards only; the full lane every system's. `gh workflow run e2e.yml -f build_run=<run id>` tests an earlier build's installers, with `-f lane=fast` for the Ubuntu shards only.

### The flake ledger

`flaky.json` names failures known to come now and then from outside what a scenario checks: `{ "<scenario>": { "on": "linux", "says": "<words of its failure>", "why": "<what happened, where, when>" } }`, with the system as node names it (`linux`, `darwin`, `win32`). A listed scenario that fails with those words on that system runs once more; any other failure of it stands, and so does one where the app crashed or hung. If it passes then, it's reported `flaky`, counted apart from the passes, with `attempts: 2`, `flaky: true` and `firstError` in `results.json`, and its first page and screenshot kept as `<scenario>.first.txt` and `.png`. If it can't run the second time, the first failure is its result. A scenario goes in once its failure is found to be the computer's or the runner's, and comes out when the cause is fixed or a few rounds pass without it.

## Environment

- `E2E_OUT`: where `run.mjs` writes its results; default `tests/e2e/out`.
- `E2E_RESET_DATA`: `1` lets a scenario empty a data folder that already holds a library; without it the run refuses. On Linux it never allows the home's own.
- `E2E_PINNED_FFMPEG`: `1` fails a run the app didn't have its own ffmpeg in, the build pinned in `crates/core/src/deps.rs`; set on CI. Every run deletes a kept one of another build, or that isn't known for it, and its summary says which the app had (`lib/ownTools.mjs`).
- `E2E_NETWORK`: `1` runs the scenarios that reach Twitch, YouTube or Kick.
- `E2E_SITE`: the site the site scenarios play, `twitch` by default, or `youtube` or `kick`.
- `E2E_SHOTS`: set, `site-embed` keeps a whole-screen screenshot at each step.
- `E2E_TRACE`: `1` logs each call into the page and its time.
- `E2E_DRIVER_PORT`: tauri-driver's port, default 4444; give two runs side by side different ones. A run whose port is taken fails, naming what has it.
- `E2E_WORKER`: set by `--parallel` in each worker.
- `E2E_SCREEN`: `hosted-mac` sizes the page as CI's hosted Mac's 1024 by 768 screen does, at most 613 px tall at open and 581 px after a resize.
- `E2E_SCHEME`: the run's colour scheme, `light` or `dark`; `distros.mjs` sets it from `--scheme`.
- `E2E_FILE_MANAGER`: `dolphin` or `nautilus` for the drag scenarios on Linux; unset, Dolphin in a KDE session, else Nautilus, and always Finder on the Mac. A cell installs the one set, else its own.
- `E2E_DISPLAY`: the Wayland compositor, `weston` or `gnome`; `distros.mjs` sets it from `--env`.
- `E2E_HOME`: for `headless.sh`, the folder for the app's data, config and cache; default `~/.cache/vodscribe-e2e`.
- `E2E_SEED`: for `distros.mjs` and `headless.sh`, a data folder whose `bin/` and `models/` a run starts with, such as an earlier run's `<E2E_HOME>/data/app.vodscribe`.
- `E2E_NODE`: for `distros.mjs`, the Node folder mounted into each container; default the one running it.
- `E2E_RUNNERS`: for `runners.mjs`, the list of runners; default `tests/e2e/runners.json`.
- `E2E_WORK`: for `distros.mjs`, where each cell's data folder goes; default `tests/e2e/out/distros`.
- `E2E_PODMAN`: the podman command for `distros.mjs`, which passes `run.mjs`'s own variables on to each cell.
- `E2E_BUDGET_SCALE`: multiplies every budget, for a slower computer.
- `E2E_COMMIT`: what `perf.json` names the build by; default this checkout's `git describe`.
- `TAURI_DRIVER`: the tauri-driver binary, if not on `PATH`.
- `NATIVE_DRIVER`: the platform's WebDriver, if not where tauri-driver looks.
- `XDG_DATA_HOME`: on Linux, where the app keeps its library, and so what the tests empty. An absolute path to a folder of their own; without it the run refuses.
- `VODSCRIBE_NO_UPDATE_CHECK`: read by the app; set, it doesn't look for updates.
- `PROFILE_CG`: with `--profile`, `fp` for frame pointers, the default, or `dwarf`, deeper and about 60 times the disk.
- `PROFILE_HZ`: with `--profile`, samples a second; default 999.
- `PERF`: the perf command, if not `perf` on `PATH`.

## Results

`run.mjs` writes `results.json` to `E2E_OUT`, each scenario passed, failed, skipped or flaky and why, with its `timings` and, on Linux, `memory`. One that passed without the steps that can't run there, as a drop on a program that isn't installed, has why for each in `leftOut`, and is counted as passed in part. It ends with a summary: how many passed, a line per scenario, the ledger's size, and the wall time. A failure leaves `<scenario>.txt`, the page dump from `lib/dump.mjs`, and `<scenario>.png`; checkpoints go in `checkpoints/`. A scenario whose app crashed or had to be killed fails, whatever it checked itself, with what happened in its result's `badEnds`: a core left, on Linux; through the app's own hook, an exit by a signal or with a code other than 0, or no exit within 20 s of being asked. An app still running 5 s after its session closed (20 s after it was asked to quit, through the app's own hook; the time the disk holds it isn't counted, up to two minutes) leaves `<scenario>.threads.txt` (`-<n>` for the n-th run of a `--repeat`) before it's killed: on Linux each thread's state, where the kernel has it waiting, and gdb's backtraces; on macOS each thread's stack, from `sample`; nothing on Windows (`lib/threads.mjs`). The next app isn't started until the last is gone, and on Linux its name off the session's bus; a start that can't be made says so. Every run also writes `perf.json`: each scenario's timed steps, the app's memory at its end, and what the run was on.

`distros.mjs` keeps each cell's results in `tests/e2e/out/distros/<cell>/`, named like `debian-13-weston-dark`, with the whole log in `run.log` and the package manager's in `install.log`. It runs every cell chosen and exits 1 if one had a failed scenario or no results. Two runs of the same cell from one checkout wipe each other. `runners.mjs` brings a runner's back to `tests/e2e/out/<runner>/`, also with the whole log in `run.log`.

## Judging the pictures

`verify.mjs` has a model look at the checkpoints as a person would, for what no check can judge: a picture cut off, text over text, a dark theme half applied. A scenario says what each should show beside its `run`:

```js
expects: {
  "search-or": 'Under the search box, which reads "zebra OR landed", the query is shown as two word chips, ...',
},
```

Write what a person should see, in one or two sentences, and nothing a check already asserts. Name what's there and where, so a wrong picture fails. Every checkpoint needs one: `verify.test.mjs` fails without it.

```sh
OPENROUTER_API_KEY=... E2E_VERIFY_MODEL='vendor/family*' node tests/e2e/verify.mjs tests/e2e/out
```

`--model` or `E2E_VERIFY_MODEL` is a model id, or a prefix ending in `*` for the cheapest model with that prefix that takes pictures. `--only a,b` keeps those scenarios, `--concurrency N` caps the requests at once, default 4, and `--out` names the verdict sheet, default `verify.html` with `verify.json` beside it. A request gets up to four tries of 60 s each, on a timeout, 408, 429 or 5xx, and `--dry-run` prints the prompts and calls nothing. The last line is `verify: P pass, F fail, U unsure, N without expectation; ~T tokens`.

It exits 1 on any fail, and 2 when it couldn't judge what it was asked to: a folder that isn't there or has no checkpoints, an `--only` that names none of them, an index that names pictures or scenarios not its own, a picture that can't be read, a request with no answer. An unsure doesn't fail.

Without a key, a person or a model that reads image files judges them instead:

```sh
node tests/e2e/verify.mjs tests/e2e/out --manifest verify-manifest.json   # [--only a,b]
# read each picture the manifest lists, and write verdicts.jsonl, one line each:
# {"file": "/.../out/checkpoints/05-legend-legend-vod.png", "verdict": "pass", "reason": "...", "concerns": []}
node tests/e2e/verify.mjs tests/e2e/out --verdicts verdicts.jsonl         # [--only a,b]
```

`file` is a picture's absolute path, or its name when only one run has it. A picture with no line counts as unsure. A line that isn't a verdict, fits no picture or is a picture's second stops the run with exit 2. Verifying costs money per run, so it belongs in the full lane only; `e2e.yml`'s step is commented out until `OPENROUTER_API_KEY` is a repository secret.

## A chat without Twitch

`chat()` in `lib/fixtures.mjs` is a synthetic two-hour Twitch chat of about 3,000 messages, the same on every run. It has a streamer, `CHANNEL`, named chatters, `CHATTERS`, one with a space in the name, three bursts at 1200, 3600 and 5400 s, subs, gifts and tips as Twitch writes them, `@name` mentions, and the streamer saying "landed". It returns the facts to check against: `by(name)`, `withWord(word)`, `between(from, to)` and `events`.

The e2e build serves `<data>/e2e-chat.json` as Twitch's comment pages. `serveChat(fixture, failAfter)` writes it, and `fetchChat(app, ctx, id, fixture)` makes a VOD the chat's Twitch VOD, restarts the app and returns it once the chat is whole.

The seam carries only a message's time, author and text: no emote images, no colours, and no kind or amount but what the app reads from the text. A Twitch VOD has no player offline, so "the part in view" is where the minimap scrolled the transcript.

## Timings and profiling

A performance pass starts from measurements: the scenarios time what a person waits on, and a profiled run says where the time went.

### Timings

| Step                                                            | Where                                                                                              |
| --------------------------------------------------------------- | -------------------------------------------------------------------------------------------------- |
| start to first screen                                           | every scenario; a start that needed a page reload is named "(reloaded)"                            |
| open to first frame                                             | `player-picture`: opening the VOD and Play, to the app's own player showing a frame                |
| seek to frame shown                                             | `player-picture`: a seek, to the frame there showing                                               |
| play to the picture moving                                      | `player-open`: Play on a file opened paused, to the next frame                                     |
| search, many lines / one line a VOD / none                      | `search-large`: on 60 VODs of two hours' talk, from the words typed to the results drawn           |
| clip made (2 s) / whole video's clip made (5 s) / edit rendered | the scenarios that cut the 1 to 3 s clip / `export-whole` / `edits`: from the key to the file made |
| transcribed (the file's name)                                   | every scenario that adds and transcribes a file: the worker's time on it                           |
| memory at the end                                               | every scenario, on Linux: the app's processes' proportional set size                               |

A scenario times a step with `ctx.time` and `ctx.timing`. `--repeat N` runs the chosen scenarios N times, and `perf.json` keeps each step's median, least and most. `node tests/e2e/perf-compare.mjs <before perf.json> <after perf.json>` marks a step that moved clear of the other run's spread by more than 10% (`--threshold`), and exits 1 when one got worse, or when a scenario it compares failed: a failed run's times aren't kept, but for one that failed by its budgets alone. Time the release build, unprofiled.

### Budgets

The `perf-*` scenarios take each measure several times and fail when a median is over its budget in `budgets.json`, saying the numbers. A step with a budget that was never measured fails too, unless the scenario says why (`measures.without`).

| Scenario       | Steps, each taken five times; the scroll three                                                                                   |
| -------------- | -------------------------------------------------------------------------------------------------------------------------------- |
| `perf-player`  | open to first frame, five copies of the colour video in turn; a timeline click to the bar's time changing and to the frame there |
| `perf-library` | on 60 VODs: searches typed, to their results drawn; one transcript of 1,800 lines scrolled, its 95th percentile frame gap        |
| `perf-page`    | Settings opened, to the frame it's drawn in; a VOD with twenty clips opened, to all twenty pills drawn                           |

`budgets.json` has an entry per platform, `linux`, `darwin` and `win32`, only Linux's so far, with the computer and build they were set on. A budget is 1.5 times the slowest of three runs' medians, rounded up to 10 ms, and at least that median plus 34 ms. A debug build with `--features e2e` is within them too. Run them serially: under `--parallel` the numbers are logged, not judged. `perf-compare.mjs <perf.json> --budgets tests/e2e/budgets.json` judges a whole run's file the same way, with `--scale` for a slower computer.

### Profiling

On Linux, `run.mjs --profile <dir>` samples each scenario's app with perf, and every process it starts, through `lib/profile.sh`. It empties `<dir>` first, so that must be a new folder or an earlier profile's; any other with something in it is refused. Into `<dir>/<scenario>/` go perf's recordings, `<scenario>-<n>.data`, one per start of the app; `folded.txt`, every stack for a flame graph; `top.txt`; and `page.json`, the page's own measures.

- **The profiling build** has our code's names: `scripts/build-profiling.sh`, after `prepare-sidecars.sh release`, makes `target/profiling/vodscribe` with the worker beside it, run directly: `node tests/e2e/run.mjs <target>/profiling/vodscribe --only player-picture --profile out/profile`.
- **perf and symbols**: `tests/e2e/profile-setup.sh`, on Debian with sudo, installs perf, binutils, libc's debug symbols, and the debug symbols of the installed WebKitGTK from snapshot.debian.org; perf needs `kernel.perf_event_paranoid` at 1 or less, and a profile is read where it was recorded.
- **In a cell**: `distros.mjs --profile` installs perf there and lets it sample, into the cell's `perf/`; not in Ubuntu's cells, whose perf must match the host's kernel.

`top.txt` puts each sample down to an owner by its innermost frame: **ours**, our crates; **crates**, the Rust libraries we link; **engine**, WebKit and its JavaScript; **graphics**, wgpu, Mesa and software rendering; **media**, ffmpeg; **transcription**, the worker; **toolkit**, GTK, GLib and fonts; **system**, the kernel and libc. It shows the share by process and thread, by owner, our functions by their own time with their callers, everyone's functions, each timed step's samples, and the page's slow input events and animation frame gaps over 50 ms.

A **finding** is time in our code that needn't be spent, engine time our page causes, work done every frame that could be done on change, the same work twice, main-thread work that could be elsewhere, or a timing worse than the last release's. It names the scenario, step, stack and share. It is **confirmed** by a before-and-after on the same scenario, machine and build, `--repeat 3` and `perf-compare.mjs`, with a profile showing the samples gone.

### Every release

On the computer and container the last release was measured on:

1. `scripts/build-profiling.sh`, and the release build.
2. The profiling build, profiled once: `--only player-picture,player-seek,transcribe-search-play,search,search-large,clip,edits,export-whole --profile <dir>`.
3. The release build, timed: the same scenarios, `--repeat 3`.
4. `perf-compare.mjs` against the last release's `perf.json`, the results kept with the release's.

A scenario profiled at 999 samples a second with frame pointers has run no slower so far, and takes about a megabyte; with DWARF, about 40 MB for ten seconds.

### What it doesn't measure

- **The GPU.** Headless, wgpu and WebKit draw on the CPU; profile with `distros.mjs --gpu` before calling graphics time a finding.
- **The Windows machine and the Mac.** Timings and memory work there; profiling would need the platform's profiler, `wpr` or `xctrace`.
- **The sites' players.** Only the app around them is measured.
- **Our page's JavaScript by name.** perf sees it as `[JIT code]`, and `JSC_useJITDump=1` makes WebKitGTK 2.54 abort at start.

## Known limits

- `distros.mjs` is Linux only.
- ubuntu-22.04 needs a .deb built on Ubuntu 22.04, such as CI's; a newer one stops at "missing libraries".
- `--env gnome` needs GNOME 45 or newer, so not ubuntu-22.04 or debian-12.
- `--gpu nvidia` needs nvidia-container-toolkit and a CDI spec, `nvidia-ctk cdi generate`.
- `--gpu dri` needs podman with crun; on a GPU without a Mesa driver it draws in software. It hasn't been tried on an Intel or AMD GPU yet.
- Under `--env weston` the window never has the keyboard and the OS's clicks aren't available, so the scenarios that need them skip.
- drag-out's Alt-drag step skips under window managers that move windows on Alt-drag.
