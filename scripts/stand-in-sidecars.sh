#!/usr/bin/env bash
# Puts empty files where the desktop app's build looks for its transcription
# workers and sherpa-onnx library, in place of prepare-sidecars.sh's real
# ones: tauri-build only checks that they exist, and no Rust test runs them,
# so `cargo test`, `cargo check` and `cargo clippy` need no more. Files
# already there are left alone.
#
#   scripts/stand-in-sidecars.sh
#
# An app built with these can't transcribe: run prepare-sidecars.sh before
# starting or packaging it, which puts the real ones over them.
set -euo pipefail
cd "$(dirname "$0")/../apps/desktop/src-tauri"

triple="${TARGET_TRIPLE:-$(rustc -vV | sed -n 's/^host: //p')}"
case "$triple" in
  *linux*) files=("binaries/vodscribe-worker-$triple" "binaries/vodscribe-worker-cuda-$triple" lib/libsherpa-onnx-c-api.so) ;;
  *windows*) files=("binaries/vodscribe-worker-$triple.exe" "binaries/vodscribe-worker-cuda-$triple.exe" lib/sherpa-onnx-c-api.dll) ;;
  *) files=("binaries/vodscribe-worker-$triple") ;;
esac
mkdir -p binaries lib
for file in "${files[@]}"; do
  if [ -s "$file" ]; then
    echo "$file: already there"
  else
    : > "$file"
    chmod +x "$file"
    echo "$file: an empty stand-in"
  fi
done
