#!/usr/bin/env python3
"""Whether the ffmpeg or the Deno the app downloads is pinned to another build
in this checkout (crates/core/src/deps.rs) than in <base>, a commit: prints
true or false. For build.yml: a push or a pull request that moves a pin gets
every system's end-to-end tests, with the very files pinned.

    python3 -I scripts/pins-moved.py <base>

A base that isn't here, and can't be fetched (a branch's first push, one it
was rebased from), counts as moved.
"""

import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEPS = "crates/core/src/deps.rs"


def pins(text: str) -> list[str]:
    """What deps.rs pins: each archive's SHA-256, in order."""
    return re.findall(r'"([0-9a-f]{64})"', text)


def at(base: str, root: Path) -> str | None:
    """deps.rs as `base` has it, fetched if it isn't here; None if it can't be had."""
    show = ["git", "-C", str(root), "show", f"{base}:{DEPS}"]
    fetch = ["git", "-C", str(root), "fetch", "--quiet", "--depth=1", "origin", base]
    for before in ([], fetch):
        if before and subprocess.run(before, check=False, capture_output=True).returncode != 0:
            return None
        shown = subprocess.run(show, check=False, capture_output=True, text=True)
        if shown.returncode == 0:
            return shown.stdout
    return None


def moved(base: str, root: Path = ROOT) -> bool:
    before = at(base, root)
    return before is None or pins(before) != pins((root / DEPS).read_text(encoding="utf-8"))


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    print("true" if moved(sys.argv[1]) else "false")
