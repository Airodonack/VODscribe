#!/bin/bash
# Updates VODscribe on Windows the way the app updates itself: the last release
# installed, then the new installer over it with the flags the app's updater
# gives it, but for the one that starts the app. An installer can end well with
# an old file left where it couldn't write, such as one in use, and then lists
# itself as the new version, so every file is compared with the new installer's.
#
#   bash update-installer.sh <last release's -setup.exe> <new one>
#
# Run in Git Bash with 7-Zip, where VODscribe isn't installed (e2e.yml's update
# job). The versions are read from the installers' names.
set -euo pipefail
old=$1 new=$2
dir=$LOCALAPPDATA/VODscribe

version() { basename "$1" | grep -oE '[0-9]+\.[0-9]+\.[0-9]+'; }
was=$(version "$old")
want=$(version "$new")
# In order with the new one first: the same version, or an older one.
if printf '%s\n' "$want" "$was" | sort -VC; then
  echo "$want is no update of $was" >&2
  exit 1
fi

"$old" //S
if [[ ! -f "$dir/vodscribe.exe" ]]; then
  echo "the installer of $was left no vodscribe.exe in $dir" >&2
  exit 1
fi
echo "installed: $was"

# It asks when it can't write a file, and nobody answers here.
timeout 300 "$new" //P //UPDATE || {
  echo "the installer of $want ended with $? (124: it was still open after five minutes)" >&2
  exit 1
}

# What it holds, but for its own plugins, and the uninstaller it writes itself.
7z x -y -ounpacked "$new" >/dev/null
rm -rf "unpacked/\$PLUGINSDIR" unpacked/uninstall.exe
if [[ ! -f unpacked/vodscribe.exe ]]; then
  echo "no vodscribe.exe in $new" >&2
  exit 1
fi
stale=$(cd unpacked && find . -type f | while read -r file; do
  cmp -s "$file" "$dir/$file" || echo "${file#./}"
done)
if [[ -n "$stale" ]]; then
  echo "not updated to $want, these aren't its files:" "$stale" >&2
  exit 1
fi
echo "updated to $want"
