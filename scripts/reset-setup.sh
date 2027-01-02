#!/bin/sh
# Removes what a first run downloads (yt-dlp, ffmpeg, Deno, the speech model) so
# the setup screen appears again, and the next transcription asks to download the
# model. The GPU add-on's speech model goes with them (1.3 GB), so Settings
# offers the add-on again; its other files stay, as do the library, transcripts
# and settings.
set -eu
case "$(uname -s)" in
  Linux) data="${XDG_DATA_HOME:-$HOME/.local/share}/app.vodscribe" ;;
  Darwin) data="$HOME/Library/Application Support/app.vodscribe" ;;
  *) echo "Unsupported OS; delete models/ and bin/ in the app data folder by hand." >&2; exit 1 ;;
esac
if pgrep -f '(^|/)(vodscribe|VODscribe)$|/vodscribe-worker' >/dev/null 2>&1; then
  echo "VODscribe is running. Quit it first." >&2
  exit 1
fi
for dir in models bin; do
  if [ -d "$data/$dir" ]; then
    du -sh "$data/$dir"
    rm -rf "$data/$dir"
  fi
done
echo "Setup files removed from $data. The next launch shows the setup screen."
