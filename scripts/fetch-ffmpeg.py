#!/usr/bin/env python3
"""Puts the ffmpeg the app ships for this system (the build pinned in
crates/core/src/deps.rs, checked by its SHA-256) in <dir>, with the ffprobe of
the same build, which only the tests use. For CI: GitHub's images have no
ffmpeg, Ubuntu 22.04's own (4.4) lacks options the player tests use, and the
format job's apt download of it kept running out of time.

The archives are kept in <dir> (CI caches it) and checked against the pins at
every run, and the programs are taken from them each time: nothing that only
claims to be them, cached or not, is run.

    python3 -I scripts/fetch-ffmpeg.py <dir>
"""

import hashlib
import platform
import re
import sys
import tarfile
import tempfile
import urllib.request
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEPS = ROOT / "crates/core/src/deps.rs"
# The Mac's ffmpeg comes without ffprobe, which is an archive of its own
# there: the same build's, for the CI's Macs. (URL, size, SHA-256, as deps.rs
# pins; check-pinned-downloads.py reads it here.)
MAC_FFPROBE = (
    "https://ffmpeg.martin-riedl.de/download/macos/arm64/1789931890_9.0.2/ffprobe.zip",
    28317701,
    "fcbe839537485eaee7a7a8bc5cbc0f90d53617e80943e8a5b2e31cb851197ea6",
)


def system() -> tuple[str, str]:
    """This computer, as deps.rs names it: ("linux", "x86_64")."""
    machine = platform.machine().lower()
    return (
        {"darwin": "macos"}.get(platform.system().lower(), platform.system().lower()),
        {"amd64": "x86_64", "arm64": "aarch64"}.get(machine, machine),
    )


def pin(os: str, arch: str) -> tuple[str, str]:
    """That system's ffmpeg's URL and SHA-256, from deps.rs."""
    text = DEPS.read_text(encoding="utf-8")
    body = text[text.index("pub fn ffmpeg()") : text.index("pub fn deno()")]
    _, found, block = body.partition(f'("{os}", "{arch}")')
    block = block[: block.find("},")]
    url = re.search(r'url: "([^"]+)"', block)
    sha = re.search(r'sha256: "([0-9a-f]{64})"', block)
    if not found or not url or not sha:
        sys.exit(f"{DEPS}: no ffmpeg URL and SHA-256 found for {os} {arch}")
    return url.group(1), sha.group(1)


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as f:
        while chunk := f.read(1 << 20):
            digest.update(chunk)
    return digest.hexdigest()


def fetch(url: str, sha: str, archive: Path) -> None:
    """The file at `url` as `archive`, whole and the pinned one, or none."""
    if archive.is_file() and sha256(archive) == sha:
        print(f"{archive} is the pinned one")
        return
    # The Mac builds' server refuses Python's own user agent.
    asked = urllib.request.Request(url, headers={"User-Agent": "vodscribe-ci"})
    with tempfile.TemporaryDirectory(dir=archive.parent) as tmp:
        fetched = Path(tmp) / archive.name
        with (
            urllib.request.urlopen(asked, timeout=120) as response,
            fetched.open("wb") as f,
        ):
            while chunk := response.read(1 << 20):
                f.write(chunk)
        if (got := sha256(fetched)) != sha:
            sys.exit(f"{url}: SHA-256 {got}, not {sha}")
        fetched.replace(archive)
    print(f"{archive} from {url}")


def member(archive: Path, name: str) -> bytes:
    """The program `name` in the archive, at its top or in its bin/."""

    def wanted(path: str) -> bool:
        return path == name or path.endswith(f"/bin/{name}")

    if archive.suffix == ".zip":
        with zipfile.ZipFile(archive) as files:
            return files.read(next(n for n in files.namelist() if wanted(n)))
    with tarfile.open(archive) as files:
        source = files.extractfile(next(m for m in files if wanted(m.name)))
        if source is None:
            sys.exit(f"{archive}: {name} isn't a file")
        return source.read()


def main() -> None:
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    os, arch = system()
    url, sha = pin(os, arch)
    ffmpeg = out / ("ffmpeg.zip" if url.endswith(".zip") else "ffmpeg.tar.xz")
    fetch(url, sha, ffmpeg)
    ffprobe = ffmpeg
    if os == "macos":
        if arch != "aarch64":
            sys.exit(f"no ffprobe is pinned for {os} {arch}")
        ffprobe = out / "ffprobe.zip"
        fetch(MAC_FFPROBE[0], MAC_FFPROBE[2], ffprobe)
    for archive, program in ((ffmpeg, "ffmpeg"), (ffprobe, "ffprobe")):
        name = f"{program}.exe" if os == "windows" else program
        target = out / name
        target.unlink(missing_ok=True)
        target.write_bytes(member(archive, name))
        target.chmod(0o755)
        print(f"{target} from {archive.name}")


if __name__ == "__main__":
    main()
