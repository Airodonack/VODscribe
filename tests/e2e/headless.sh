#!/usr/bin/env bash
# Runs the end-to-end tests on Linux with nothing shown on the desktop and
# nothing of its session used: an X display of their own (Xvfb, with openbox
# as the window manager), a D-Bus session of their own, and data folders of
# their own, never the ones a VODscribe you use keeps its library in.
#
#   tests/e2e/headless.sh <the app> [run.mjs options, e.g. --only edits --repeat 5]
#
# Environment, beside run.mjs's own (README, "Environment"):
#   E2E_HOME   the folder for the app's data, config and cache
#              (default ~/.cache/vodscribe-e2e). The tools and speech model
#              stay in it between runs; everything else is emptied.
#   E2E_SEED   a data folder whose bin/ and models/ are copied in first,
#              where E2E_HOME has none, to save setup's download
set -euo pipefail

if [ $# -eq 0 ]; then
  echo "usage: tests/e2e/headless.sh <the app> [run.mjs options]" >&2
  exit 2
fi
if [ "$(uname -s)" != Linux ]; then
  echo "headless.sh is for Linux: elsewhere run tests/e2e/run.mjs on the desktop, or tests/e2e/runners.mjs" >&2
  exit 2
fi
# What a run needs, each missing one named before anything starts.
missing=()
for tool in node xvfb-run xauth openbox xdotool dbus-run-session; do
  command -v "$tool" > /dev/null || missing+=("$tool")
done
command -v "${TAURI_DRIVER:-tauri-driver}" > /dev/null || missing+=("tauri-driver (or TAURI_DRIVER)")
command -v "${NATIVE_DRIVER:-WebKitWebDriver}" > /dev/null || missing+=("WebKitWebDriver (or NATIVE_DRIVER)")
if [ ${#missing[@]} -gt 0 ]; then
  printf 'missing: %s\n' "${missing[@]}" >&2
  echo "tests/e2e/README.md, \"What they need\", names the packages" >&2
  exit 2
fi
# The tests take the app's own ffmpeg first, and leave some checks out without these.
for tool in ffmpeg ffprobe; do
  command -v "$tool" > /dev/null || echo "no $tool on PATH: some checks are left out" >&2
done

here=$(cd "$(dirname "$0")" && pwd)
home=${E2E_HOME:-$HOME/.cache/vodscribe-e2e}
mkdir -p "$home"
home=$(cd "$home" && pwd)
data=$home/data/app.vodscribe
if [ -n "${E2E_SEED:-}" ]; then
  mkdir -p "$data"
  for kept in bin models; do
    if [ -d "$E2E_SEED/$kept" ] && [ ! -e "$data/$kept" ]; then cp -a "$E2E_SEED/$kept" "$data/"; fi
  done
fi

# Not the session's XDG folders, even where they're set: the tests empty these.
export XDG_DATA_HOME=$home/data XDG_CONFIG_HOME=$home/config XDG_CACHE_HOME=$home/cache
export E2E_RESET_DATA=1 VODSCRIBE_NO_UPDATE_CHECK=1 GDK_BACKEND=x11
# With the session's own runtime folder, the test bus's keyring service finds
# the session's and quits, and the window waits 25 s for GTK's portal.
XDG_RUNTIME_DIR=$(mktemp -d)
export XDG_RUNTIME_DIR
trap 'rm -rf "$XDG_RUNTIME_DIR"' EXIT
chmod 700 "$XDG_RUNTIME_DIR"
unset DISPLAY WAYLAND_DISPLAY XAUTHORITY DBUS_SESSION_BUS_ADDRESS

# 1920 by 1080: room for a file manager beside the app's window (the drags).
# (The inner shell expands $0 and $@: run.mjs and its arguments.)
# shellcheck disable=SC2016
xvfb-run -a -s "-screen 0 1920x1080x24" dbus-run-session -- \
  sh -c 'openbox > /dev/null 2>&1 & sleep 1; node "$0" "$@"' "$here/run.mjs" "$@"
