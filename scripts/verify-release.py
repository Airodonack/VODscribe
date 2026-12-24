"""Checks a release: before its upload, and once published from the outside, as
the app and the website see it.

    python3 scripts/verify-release.py --prepared <dir> <version>

Run by the publish job on what release.py wrote into <dir>, before anything is
uploaded. Fails (listing every problem) unless:

  version      no newer one is out: an old tag's run, started again, would name
               the old one in latest.json and releases/latest/
  key          the release that's out is signed with tauri.conf.json's updater
               key too: installed copies know no other
  updates      each update file's signature in latest.json verifies, as below
  files        none of releases/<version>/ is already served with other bytes:
               they never change, since the app that installed one is not offered
               the version again and winget has its hash

    python3 scripts/verify-release.py --signed <file> <latest.json>

Run by the end-to-end tests on the last release's packages before they install
one. Fails unless the latest.json has a signature of <file>, which keeps the name
it's released under, and it verifies as below.

    python3 scripts/verify-release.py <version>

Run by the publish job once the upload is done, and by hand any time. Fails
(listing every problem) unless:

  latest.json  names <version>, with CHANGELOG.md's notes for it and every
               platform of release.py's FILES, each at its versioned URL
  updates      every file the updater fetches downloads, and its signature in
               latest.json verifies against the updater key in tauri.conf.json
  website      every releases/latest/ installer the website links to is served,
               saved under its versioned name, and is the same size as that file

Downloads about 1 GB (each update file once). Requests say "vodscribe-release-check"
as their user agent, so they can be told apart in the site's analytics.
"""

import base64
import contextlib
import hashlib
import json
import re
import sys
import urllib.error
import urllib.request
import uuid
from http.client import HTTPException
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import release  # noqa: E402

CONF = release.ROOT / "apps/desktop/src-tauri/tauri.conf.json"
AGENT = {"User-Agent": "vodscribe-release-check"}

# Ed25519 signature checking (RFC 8032), small and slow, as minisign's isn't
# installed everywhere this runs and a release has only a few files to check.
P = 2**255 - 19
L = 2**252 + 27742317777372353535851937790883648493
D = -121665 * pow(121666, P - 2, P) % P
I = pow(2, (P - 1) // 4, P)


def _x(y: int, sign: int) -> int | None:
    xx = (y * y - 1) * pow(D * y * y + 1, P - 2, P) % P
    x = pow(xx, (P + 3) // 8, P)
    if (x * x - xx) % P:
        x = x * I % P
    if (x * x - xx) % P:
        return None
    return P - x if x & 1 != sign else x


def _point(b: bytes):
    y = int.from_bytes(b, "little")
    sign, y = y >> 255, y & ((1 << 255) - 1)
    x = None if y >= P else _x(y, sign)
    return None if x is None else (x, y, 1, x * y % P)


def _add(a, b):
    A = (a[1] - a[0]) * (b[1] - b[0]) % P
    B = (a[1] + a[0]) * (b[1] + b[0]) % P
    C = 2 * a[3] * b[3] * D % P
    Dd = 2 * a[2] * b[2] % P
    E, F, G, H = B - A, Dd - C, Dd + C, B + A
    return (E * F % P, G * H % P, F * G % P, E * H % P)


def _mul(s: int, p):
    q = (0, 1, 1, 0)
    while s:
        if s & 1:
            q = _add(q, p)
        p, s = _add(p, p), s >> 1
    return q


def _same(a, b) -> bool:
    return (a[0] * b[2] - b[0] * a[2]) % P == 0 and (a[1] * b[2] - b[1] * a[2]) % P == 0


_GY = 4 * pow(5, P - 2, P) % P
_GX = _x(_GY, 0)
assert _GX is not None
G = (_GX, _GY, 1, _GX * _GY % P)


def ed25519_ok(public: bytes, message: bytes, sig: bytes) -> bool:
    a, r = _point(public), _point(sig[:32])
    s = int.from_bytes(sig[32:], "little")
    if a is None or r is None or s >= L:
        return False
    h = int.from_bytes(hashlib.sha512(sig[:32] + public + message).digest(), "little") % L
    return _same(_mul(s, G), _add(r, _mul(h, a)))


def minisign_ok(public_key_file: str, sig_file: str, file_hash: bytes) -> str | None:
    """None if `sig_file` (a minisign signature, as tauri signer writes) signs the
    file whose BLAKE2b-512 is `file_hash`; otherwise what's wrong."""
    pk = base64.b64decode(public_key_file.strip().splitlines()[1])
    lines = sig_file.strip().splitlines()
    sig = base64.b64decode(lines[1])
    if sig[:2] != b"ED":
        return f"unexpected signature algorithm {sig[:2]!r}"
    if sig[2:10] != pk[2:10]:
        return "signed with a different key"
    if not ed25519_ok(pk[10:], file_hash, sig[10:]):
        return "signature doesn't match the file"
    trusted = lines[2].removeprefix("trusted comment: ").encode()
    if not ed25519_ok(pk[10:], sig[10:] + trusted, base64.b64decode(lines[3])):
        return "trusted comment's signature doesn't match"
    return None


def updater_key() -> str:
    """The public key file in tauri.conf.json."""
    return base64.b64decode(json.loads(CONF.read_text())["plugins"]["updater"]["pubkey"]).decode()


def key_id(minisign_file: str) -> bytes:
    """Which key a minisign public key or signature file is of."""
    return base64.b64decode(minisign_file.strip().splitlines()[1])[2:10]


def keys_of(manifest: dict) -> set[bytes]:
    """The keys latest.json's update files are signed with, by `key_id`; a
    signature that can't be read is of none."""
    keys = set()
    for platform in manifest["platforms"].values():
        with contextlib.suppress(ValueError, IndexError):
            keys.add(key_id(base64.b64decode(platform["signature"]).decode()))
    return keys


def numbers(version: str) -> tuple[int, ...]:
    return tuple(int(n) for n in version.split("."))


def update_problem(signature: str, file_hash: bytes) -> str | None:
    """None if the updater will take the file whose BLAKE2b-512 is `file_hash`
    with `signature`, as latest.json has it; otherwise what's wrong."""
    try:
        return minisign_ok(updater_key(), base64.b64decode(signature).decode(), file_hash)
    except (ValueError, IndexError):
        return "its signature isn't one"


def get(url: str, method: str = "GET"):
    return urllib.request.urlopen(urllib.request.Request(url, headers=AGENT, method=method), timeout=60)


def read_hash(file) -> tuple[bytes, int]:
    """What's left of `file`: its BLAKE2b-512, and how many bytes."""
    h, size = hashlib.blake2b(), 0
    while chunk := file.read(1 << 20):
        h.update(chunk)
        size += len(chunk)
    return h.digest(), size


def cut_short(response, size: int) -> bool:
    """Whether a download of `size` bytes ended early. urllib says so itself
    only where the server gave no length."""
    return response.headers.get("Content-Length", str(size)) != str(size)


def published() -> dict | None:
    """latest.json as it's served now; None when there is none yet."""
    try:
        with get(f"{release.BASE}/latest.json?check={uuid.uuid4().hex}") as r:
            return json.load(r)
    except urllib.error.HTTPError as e:
        if e.code == 404:
            return None
        raise


def prepared(out: Path, version: str) -> None:
    problems: list[str] = []
    try:
        latest = published()
    except (OSError, HTTPException, ValueError) as e:
        sys.exit(f"Nothing was uploaded. Couldn't ask which version is out: {e}")
    if latest and numbers(latest["version"]) > numbers(version):
        problems.append(f"{latest['version']} is out: this would put the website and new installs back on {version}")
    if latest and (known := keys_of(latest)) and key_id(updater_key()) not in known:
        problems.append(f"{latest['version']} is signed with another key than tauri.conf.json's: its copies would refuse this one")
    if latest and numbers(latest["version"]) >= numbers(version):
        changed = f"already published, with other bytes: {version} is out, and a fix takes the next number"
    else:
        changed = f"already uploaded, with other bytes: if {version} never was out, clear releases/{version}/ in R2 first"
    platforms = json.loads((out / "latest.json").read_text())["platforms"]
    for _, _, stable, keys in release.FILES:
        name = release.versioned(stable, version)
        print(f"checking {name}", flush=True)
        with (out / "files" / name).open("rb") as f:
            ours, _ = read_hash(f)
        for signature in {platforms[key]["signature"] for key in keys}:
            if problem := update_problem(signature, ours):
                problems.append(f"{name}: {problem}")
        try:
            with get(f"{release.BASE}/{version}/{name}?check={uuid.uuid4().hex}") as r:
                theirs, size = read_hash(r)
                if theirs != ours and cut_short(r, size):
                    problems.append(f"{name}: couldn't read the published one whole: run this again")
                elif theirs != ours:
                    problems.append(f"{name}: {changed}")
        except urllib.error.HTTPError as e:
            if e.code != 404:
                problems.append(f"{name}: couldn't ask whether it's published: {e}")
        except (OSError, HTTPException) as e:
            problems.append(f"{name}: couldn't ask whether it's published: {e}")
    if problems:
        sys.exit(f"Nothing was uploaded. {version} has problems:\n  " + "\n  ".join(problems))
    print(f"{version}: every update file is signed, and none is published with other bytes")


def signed(file: Path, manifest: dict) -> None:
    signatures = {p["signature"] for p in manifest["platforms"].values() if p["url"].endswith(f"/{file.name}")}
    if not signatures:
        sys.exit(f"{file.name}: latest.json names {manifest['version']} and has no signature of it")
    with file.open("rb") as f:
        file_hash, _ = read_hash(f)
    for signature in signatures:
        if problem := update_problem(signature, file_hash):
            sys.exit(f"{file.name}: {problem}")
    print(f"{file.name}: signed")


def main(version: str) -> None:
    problems: list[str] = []
    # A query the edge cache hasn't seen, so this reads what was just uploaded.
    with get(f"{release.BASE}/latest.json?check={uuid.uuid4().hex}") as r:
        manifest = json.load(r)
    if manifest.get("version") != version:
        problems.append(f"latest.json names {manifest.get('version')}, not {version}")
    if manifest.get("notes") != release.notes(release.CHANGELOG.read_text(), version):
        problems.append("latest.json's notes aren't CHANGELOG.md's for this version")
    platforms = manifest.get("platforms", {})
    expected = {p: release.versioned(stable, version) for _, _, stable, ps in release.FILES for p in ps}
    if set(platforms) != set(expected):
        problems.append(f"latest.json's platforms are {sorted(platforms)}, expected {sorted(expected)}")

    checked: dict[str, str | None] = {}
    for platform, name in sorted(expected.items()):
        entry = platforms.get(platform)
        if not entry:
            continue
        url = f"{release.BASE}/{version}/{name}"
        if entry.get("url") != url:
            problems.append(f"{platform}: url is {entry.get('url')}, expected {url}")
            continue
        if url not in checked:
            print(f"checking {name}", flush=True)
            try:
                with get(url) as r:
                    file_hash, size = read_hash(r)
                    checked[url] = update_problem(entry.get("signature", ""), file_hash)
                    if checked[url] and cut_short(r, size):
                        checked[url] = "couldn't download it whole"
            except Exception as e:  # noqa: BLE001 (reported, with the others)
                checked[url] = f"couldn't download: {e}"
        if checked[url]:
            problems.append(f"{platform} ({name}): {checked[url]}")

    for _, _, stable, _ in release.FILES:
        if stable.endswith(".app.tar.gz"):
            continue  # Update bundles aren't in latest/.
        named = release.versioned(stable, version)
        try:
            with get(f"{release.BASE}/latest/{stable}?check={uuid.uuid4().hex}", "HEAD") as r:
                disposition, size = r.headers.get("Content-Disposition", ""), r.headers.get("Content-Length")
            with get(f"{release.BASE}/{version}/{named}", "HEAD") as r:
                expected_size = r.headers.get("Content-Length")
        except Exception as e:  # noqa: BLE001
            problems.append(f"latest/{stable}: {e}")
            continue
        if f'filename="{named}"' not in disposition:
            problems.append(f"latest/{stable} saves as {disposition!r}, not {named}")
        if size != expected_size:
            problems.append(f"latest/{stable} is {size} bytes, {named} is {expected_size}")

    if problems:
        sys.exit("The release has problems:\n  " + "\n  ".join(problems))
    print(f"{version}: latest.json, {len(checked)} signed update files and the website's downloads all check out")


if __name__ == "__main__":
    if len(sys.argv) == 4 and sys.argv[1] == "--signed":
        signed(Path(sys.argv[2]), json.loads(Path(sys.argv[3]).read_bytes()))
    elif len(sys.argv) not in (2, 4) or not re.fullmatch(r"\d+\.\d+\.\d+", sys.argv[-1]):
        sys.exit(__doc__)
    elif len(sys.argv) == 2:
        main(sys.argv[1])
    elif sys.argv[1] == "--prepared":
        prepared(Path(sys.argv[2]), sys.argv[3])
    else:
        sys.exit(__doc__)
