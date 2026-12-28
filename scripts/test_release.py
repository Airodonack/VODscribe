"""Tests for release.py, and verify-release.py's checks of a signature, of a
release about to be uploaded and of one published:
python3 -I scripts/test_release.py"""

import base64
import contextlib
import hashlib
import http.server
import importlib.util
import io
import json
import shutil
import tempfile
import threading
import unittest
import urllib.error
from pathlib import Path
from unittest import mock

spec = importlib.util.spec_from_file_location("release", Path(__file__).with_name("release.py"))
assert spec is not None and spec.loader is not None
release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release)

spec = importlib.util.spec_from_file_location("verify", Path(__file__).with_name("verify-release.py"))
assert spec is not None and spec.loader is not None
verify = importlib.util.module_from_spec(spec)
spec.loader.exec_module(verify)

CHANGELOG = """# Changelog

Intro text with ## inside a sentence, which isn't a heading.

## 0.1.10 (unreleased)

- Ten.

## 0.1.1 — 2026-10-12

- One.
- Two.

## 0.1.0 — 2026-10-12

First release.
"""


class ChangelogEntry(unittest.TestCase):
    def test_matches_the_exact_version(self):
        self.assertEqual(release.changelog_entry(CHANGELOG, "0.1.1"), ("- One.\n- Two.", False))
        self.assertEqual(release.changelog_entry(CHANGELOG, "0.1.0"), ("First release.", False))

    def test_tells_unreleased(self):
        self.assertEqual(release.changelog_entry(CHANGELOG, "0.1.10"), ("- Ten.", True))

    def test_exits_without_an_entry(self):
        with self.assertRaises(SystemExit):
            release.changelog_entry(CHANGELOG, "0.1")
        with self.assertRaises(SystemExit):
            release.changelog_entry(CHANGELOG, "9.9.9")

    def test_works_without_a_title_line(self):
        self.assertEqual(release.changelog_entry("## 1.0.0 — 2026-01-01\n\nText\n", "1.0.0"), ("Text", False))


class OutOfStep(unittest.TestCase):
    DATED = CHANGELOG.replace("(unreleased)", "— 2026-10-20")

    def test_development_goes_with_the_unreleased_entry(self):
        self.assertIsNone(release.out_of_step(CHANGELOG, "0.1.10+dev"))
        self.assertIn("dates 0.1.10", release.out_of_step(self.DATED, "0.1.10+dev") or "")

    def test_a_release_goes_with_the_dated_entry(self):
        self.assertIsNone(release.out_of_step(self.DATED, "0.1.10"))
        self.assertIn("still marks it", release.out_of_step(CHANGELOG, "0.1.10") or "")

    def test_the_entry_is_the_newest(self):
        for version in ("0.1.1", "0.1.1+dev"):
            self.assertIn("newest entry is 0.1.10's", release.out_of_step(CHANGELOG, version) or "")
        with self.assertRaises(SystemExit):
            release.out_of_step(CHANGELOG, "0.1.11+dev")


class Notes(unittest.TestCase):
    def test_gives_a_dated_entry(self):
        self.assertEqual(release.notes(CHANGELOG, "0.1.1"), "- One.\n- Two.")

    def test_refuses_unreleased_or_empty(self):
        with self.assertRaises(SystemExit):
            release.notes(CHANGELOG, "0.1.10")
        with self.assertRaises(SystemExit):
            release.notes(CHANGELOG.replace("(unreleased)", "(Unreleased)"), "0.1.10")
        with self.assertRaises(SystemExit):
            release.notes("## 2.0.0 — 2026-01-01\n\n## 1.0.0 — 2025-01-01\n\nOld\n", "2.0.0")


class Previous(unittest.TestCase):
    def test_in_development_it_is_the_last_release(self):
        self.assertEqual(release.previous(CHANGELOG, "0.1.10"), "0.1.1")

    def test_at_a_release_it_is_the_one_before(self):
        dated = CHANGELOG.replace("0.1.10 (unreleased)", "0.1.10 — 2026-10-13")
        self.assertEqual(release.previous(dated, "0.1.10"), "0.1.1")

    def test_exits_before_the_first_release(self):
        with self.assertRaises(SystemExit):
            release.previous("## 0.1.0 (unreleased)\n\n- One.\n", "0.1.0")


class Versioned(unittest.TestCase):
    def test_puts_the_version_after_the_name(self):
        self.assertEqual(release.versioned("VODscribe-windows-x64-setup.exe", "9.9.9"), "VODscribe-9.9.9-windows-x64-setup.exe")
        self.assertEqual(release.versioned("VODscribe-macos-arm64.app.tar.gz", "1.0.0"), "VODscribe-1.0.0-macos-arm64.app.tar.gz")


class Main(unittest.TestCase):
    """release.py on the artifacts of a build of 9.9.9, each file holding its stable name."""

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.artifacts, self.out = Path(tmp.name) / "artifacts", Path(tmp.name) / "out"
        for target, suffix, name, keys in release.FILES:
            built = self.built(target, suffix)
            built.parent.mkdir(parents=True, exist_ok=True)
            built.write_text(name)
            if keys:
                built.with_name(built.name + ".sig").write_text(f"sig of {name}\n")
        changelog = Path(tmp.name) / "CHANGELOG.md"
        changelog.write_text(CHANGELOG.replace("0.1.10 (unreleased)", "9.9.9 — 2026-01-01"))
        patched = mock.patch.object(release, "CHANGELOG", changelog)
        patched.start()
        self.addCleanup(patched.stop)

    def built(self, target: str, suffix: str) -> Path:
        return self.artifacts / f"vodscribe-{target}" / "bundle" / f"VODscribe_9.9.9{suffix}"

    def lay_out(self):
        with contextlib.redirect_stdout(io.StringIO()):
            release.main(self.artifacts, "9.9.9", self.out)

    def refused(self) -> str:
        """What the release is refused for, with no latest.json written."""
        shutil.rmtree(self.out, ignore_errors=True)
        with self.assertRaises(SystemExit) as refusal:
            self.lay_out()
        self.assertFalse((self.out / "latest.json").exists())
        return str(refusal.exception)

    def test_lays_out_the_release(self):
        self.lay_out()
        files = sorted(p.name for p in (self.out / "files").iterdir())
        self.assertEqual(files, sorted(release.versioned(name, "9.9.9") for _, _, name, _ in release.FILES))
        # latest/ has the installers, the same files as their versioned copies, and latest.txt names both.
        lines = (self.out / "latest.txt").read_text().splitlines()
        self.assertEqual(sorted(p.name for p in (self.out / "latest").iterdir()), sorted(l.split()[0] for l in lines))
        self.assertEqual(len(lines), 6)
        for line in lines:
            name, named = line.split()
            self.assertEqual(named, release.versioned(name, "9.9.9"))
            self.assertTrue((self.out / "latest" / name).samefile(self.out / "files" / named))

    def test_each_platform_is_offered_its_own_build(self):
        self.lay_out()
        manifest = json.loads((self.out / "latest.json").read_text())
        self.assertEqual((manifest["version"], manifest["notes"]), ("9.9.9", "- Ten."))
        self.assertRegex(manifest["pub_date"], r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$")
        # Written out, not read from FILES: an installed copy asks for these names.
        builds = {
            "windows-x86_64": "windows-x64-setup.exe",
            "windows-x86_64-nsis": "windows-x64-setup.exe",
            "windows-x86_64-msi": "windows-x64.msi",
            "darwin-aarch64": "macos-arm64.app.tar.gz",
            "darwin-aarch64-app": "macos-arm64.app.tar.gz",
            "darwin-x86_64": "macos-x64.app.tar.gz",
            "darwin-x86_64-app": "macos-x64.app.tar.gz",
            "linux-x86_64-deb": "linux-x64.deb",
            "linux-x86_64-rpm": "linux-x64.rpm",
        }
        offered = {
            platform: {
                "url": f"https://dl.vodscribe.com/releases/9.9.9/VODscribe-9.9.9-{build}",
                "signature": f"sig of VODscribe-{build}",
            }
            for platform, build in builds.items()
        }
        self.assertEqual(manifest["platforms"], offered)
        # And each file is that system's build, by the artifact it came in.
        for target, suffix, build in (
            ("aarch64-apple-darwin", ".app.tar.gz", "macos-arm64.app.tar.gz"),
            ("aarch64-apple-darwin", ".dmg", "macos-arm64.dmg"),
            ("x86_64-apple-darwin", ".app.tar.gz", "macos-x64.app.tar.gz"),
            ("x86_64-apple-darwin", ".dmg", "macos-x64.dmg"),
            ("x86_64-pc-windows-msvc", "_x64-setup.exe", "windows-x64-setup.exe"),
            ("x86_64-pc-windows-msvc", ".msi", "windows-x64.msi"),
            ("x86_64-unknown-linux-gnu", ".deb", "linux-x64.deb"),
            ("x86_64-unknown-linux-gnu", ".rpm", "linux-x64.rpm"),
        ):
            name = f"VODscribe-9.9.9-{build}"
            self.assertEqual((self.out / "files" / name).read_bytes(), self.built(target, suffix).read_bytes(), name)

    def test_winget_gets_the_versions_installer(self):
        self.lay_out()
        manifests = {p.name: p.read_text() for p in (self.out / "winget").iterdir()}
        self.assertEqual(len(manifests), 3)
        for name, text in manifests.items():
            self.assertIn("\nPackageVersion: 9.9.9\n", text, name)
        installer = manifests[f"{release.WINGET_ID}.installer.yaml"]
        self.assertIn(f"InstallerUrl: {release.BASE}/9.9.9/VODscribe-9.9.9-windows-x64-setup.exe\n", installer)
        sha256 = hashlib.sha256(b"VODscribe-windows-x64-setup.exe").hexdigest().upper()
        self.assertIn(f"InstallerSha256: {sha256}\n", installer)

    def test_a_build_without_one_of_its_files_is_refused(self):
        for target, suffix, name, _ in release.FILES:
            built = self.built(target, suffix)
            with self.subTest(missing=name):
                built.unlink()
                self.assertIn(f"expected one *{suffix} for {target}, found []", self.refused())
            with self.subTest(twice=name):
                again = built.with_name(f"VODscribe_9.9.8{suffix}")
                for path in (built, again):
                    path.write_text(name)
                self.assertIn(f"expected one *{suffix} for {target}, found", self.refused())
                again.unlink()
        self.lay_out_again()

    def test_an_update_file_without_its_signature_is_refused(self):
        for target, suffix, _, keys in release.FILES:
            if not keys:
                continue
            built = self.built(target, suffix)
            signature = built.with_name(built.name + ".sig")
            with self.subTest(unsigned=built.name):
                saved = signature.read_text()
                signature.unlink()
                self.assertIn(f"{built.name} has no .sig", self.refused())
                signature.write_text(saved)
        self.lay_out_again()

    def lay_out_again(self):
        """With everything back it's laid out: what was refused was what was taken away."""
        shutil.rmtree(self.out, ignore_errors=True)
        self.lay_out()

    def test_without_its_notes_nothing_is_written(self):
        release.CHANGELOG.write_text(CHANGELOG.replace("0.1.10", "9.9.9"))
        self.assertIn("still marks 9.9.9 as unreleased", self.refused())
        self.assertFalse(self.out.exists())


class CargoVersion(unittest.TestCase):
    def test_reads_the_workspace_version(self):
        toml = '[package]\nversion = "9.9.9"\n\n[workspace.package]\nrust-version = "1.99.0"\nversion = "0.1.3"\n'
        self.assertEqual(release.cargo_version(toml), "0.1.3")

    def test_at_a_commit(self):
        root = Path(__file__).resolve().parent.parent
        self.assertRegex(release.cargo_version(release.cargo_toml("HEAD")), r"^\d+\.\d+\.\d+")
        self.assertEqual(release.cargo_toml(), (root / "Cargo.toml").read_text())
        with self.assertRaises(SystemExit):
            release.cargo_toml("no-such-commit")

    def test_the_real_files_agree(self):
        root = Path(__file__).resolve().parent.parent
        version = release.cargo_version((root / "Cargo.toml").read_text())
        self.assertIsNone(release.out_of_step((root / "CHANGELOG.md").read_text(), version))


def sign(secret: bytes, message: bytes) -> tuple[bytes, bytes]:
    """Ed25519 (RFC 8032): the public key for `secret`, and its signature of `message`."""
    h = hashlib.sha512(secret).digest()
    a = int.from_bytes(h[:32], "little") & ((1 << 254) - 8) | (1 << 254)
    encode = lambda p: (  # noqa: E731
        (p[1] * pow(p[2], verify.P - 2, verify.P) % verify.P)
        | ((p[0] * pow(p[2], verify.P - 2, verify.P) % verify.P) & 1) << 255
    ).to_bytes(32, "little")
    public = encode(verify._mul(a, verify.G))
    r = int.from_bytes(hashlib.sha512(h[32:] + message).digest(), "little") % verify.L
    big_r = encode(verify._mul(r, verify.G))
    k = int.from_bytes(hashlib.sha512(big_r + public + message).digest(), "little") % verify.L
    return public, big_r + ((r + k * a) % verify.L).to_bytes(32, "little")


def minisign(secret: bytes, data: bytes, key_id: bytes = b"\x01" * 8) -> tuple[str, str]:
    """The public key file and signature file minisign has for `data`, as text."""
    b64 = lambda b: base64.b64encode(b).decode()  # noqa: E731
    public, sig = sign(secret, hashlib.blake2b(data, digest_size=64).digest())
    trusted = b"timestamp:1\tfile:installer"
    global_sig = sign(secret, sig + trusted)[1]
    return (
        f"untrusted comment: key\n{b64(b'Ed' + key_id + public)}\n",
        f"untrusted comment: sig\n{b64(b'ED' + key_id + sig)}\ntrusted comment: {trusted.decode()}\n{b64(global_sig)}\n",
    )


class Prepared(unittest.TestCase):
    """verify-release.py --prepared, on a release laid out as release.py does
    and a server of its own."""

    SECRET = b"\x07" * 32

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.out, self.served = Path(tmp.name) / "release", Path(tmp.name) / "served"
        (self.out / "files").mkdir(parents=True)
        (self.served / "9.9.9").mkdir(parents=True)
        for _, _, stable, _ in release.FILES:
            self.file(stable).write_bytes(stable.encode())
        self.sign(self.SECRET)
        conf = Path(tmp.name) / "tauri.conf.json"
        pubkey = base64.b64encode(minisign(self.SECRET, b"")[0].encode()).decode()
        conf.write_text(json.dumps({"plugins": {"updater": {"pubkey": pubkey}}}))

        self.answers: dict[str, str] = {}
        answers = self.answers

        class Served(http.server.SimpleHTTPRequestHandler):
            def log_message(self, *_):
                pass

            def do_GET(self):
                how = answers.get(self.path.split("?")[0].rsplit("/", 1)[1])
                if how == "busy":
                    self.send_error(502)
                elif how == "cut short":
                    self.send_response(200)
                    self.send_header("Content-Length", "1000")
                    self.end_headers()
                    self.wfile.write(b"VODscribe")
                else:
                    super().do_GET()

        server = http.server.ThreadingHTTPServer(
            ("127.0.0.1", 0), lambda *a: Served(*a, directory=str(self.served))
        )
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        saved = verify.CONF, verify.release.BASE
        self.addCleanup(lambda: (setattr(verify, "CONF", saved[0]), setattr(verify.release, "BASE", saved[1])))
        verify.CONF, verify.release.BASE = conf, f"http://127.0.0.1:{server.server_port}"

    def file(self, stable: str) -> Path:
        return self.out / "files" / release.versioned(stable, "9.9.9")

    def sign(self, secret: bytes, **instead: str):
        platforms = {}
        for _, _, stable, keys in release.FILES:
            for key in keys:
                signature = base64.b64encode(minisign(secret, stable.encode())[1].encode()).decode()
                platforms[key] = {"signature": instead.get(key.replace("-", "_"), signature)}
        (self.out / "latest.json").write_text(json.dumps({"platforms": platforms}))

    def publish(self, version: str, secret: bytes = SECRET, key_id: bytes = b"\x01" * 8):
        """latest.json names `version`, signed so."""
        signature = base64.b64encode(minisign(secret, b"it", key_id)[1].encode()).decode()
        platforms = {"linux-x86_64-deb": {"signature": signature}, "linux-x86_64-rpm": {"signature": ""}}
        (self.served / "latest.json").write_text(json.dumps({"version": version, "platforms": platforms}))

    def problems(self) -> str:
        """What the check refuses the release for, or nothing."""
        with contextlib.redirect_stdout(io.StringIO()):
            try:
                verify.prepared(self.out, "9.9.9")
            except SystemExit as e:
                return str(e)
        return ""

    def test_a_signed_release_not_published_yet_passes(self):
        self.assertEqual(self.problems(), "")
        self.publish("9.9.8")
        self.assertEqual(self.problems(), "")

    def test_an_empty_or_garbage_signature_is_refused(self):
        self.sign(self.SECRET, linux_x86_64_deb="", linux_x86_64_rpm="not a signature")
        said = self.problems()
        self.assertIn("VODscribe-9.9.9-linux-x64.deb: its signature isn't one", said)
        self.assertIn("VODscribe-9.9.9-linux-x64.rpm: its signature isn't one", said)
        self.assertEqual(said.count("\n"), 2)

    def test_a_signature_by_another_key_or_of_another_file_is_refused(self):
        self.sign(b"\x08" * 32)
        self.assertEqual(self.problems().count("signature doesn't match the file"), 6)
        self.sign(self.SECRET)
        self.file("VODscribe-linux-x64.deb").write_bytes(b"another build")
        self.assertIn("linux-x64.deb: signature doesn't match the file", self.problems())

    def test_an_older_version_does_not_replace_a_newer_one(self):
        self.publish("9.9.9")
        self.assertEqual(self.problems(), "")
        self.publish("9.10.0")
        self.assertIn("9.10.0 is out", self.problems())

    def test_a_key_the_installed_copies_do_not_know_is_refused(self):
        # The key pair changed in both places: the signatures fit the config.
        self.publish("9.9.8", b"\x08" * 32, b"\x02" * 8)
        said = self.problems()
        self.assertIn("9.9.8 is signed with another key than tauri.conf.json's", said)
        self.assertEqual(said.count("\n"), 1)

    def test_a_published_file_keeps_its_bytes(self):
        name = release.versioned("VODscribe-macos-x64.dmg", "9.9.9")
        self.publish("9.9.8")
        # The upload that stopped half way, taken up again with the same build.
        (self.served / "9.9.9" / name).write_bytes(b"VODscribe-macos-x64.dmg")
        self.assertEqual(self.problems(), "")
        (self.served / "9.9.9" / name).write_bytes(b"an earlier build")
        self.assertIn(f"{name}: already uploaded, with other bytes: if 9.9.9 never was out, clear", self.problems())
        # Once it's out, nothing tells anyone to clear what people download.
        self.publish("9.9.9")
        said = self.problems()
        self.assertIn(f"{name}: already published, with other bytes: 9.9.9 is out", said)
        self.assertNotIn("clear", said)

    def test_a_download_cut_short_is_not_another_file(self):
        name = release.versioned("VODscribe-linux-x64.rpm", "9.9.9")
        self.answers[name] = "cut short"
        said = self.problems()
        self.assertIn(f"{name}: couldn't read the published one whole", said)
        self.assertNotIn("other bytes", said)

    def test_a_server_that_does_not_answer_is_no_yes(self):
        self.answers[release.versioned("VODscribe-linux-x64.deb", "9.9.9")] = "busy"
        self.assertIn("linux-x64.deb: couldn't ask whether it's published", self.problems())
        self.answers["latest.json"] = "busy"
        self.assertIn("Couldn't ask which version is out", self.problems())


class Published(unittest.TestCase):
    """verify-release.py on 9.9.9 as it's served, each file holding its stable name."""

    SECRET = b"\x07" * 32

    @classmethod
    def setUpClass(cls):
        cls.signatures = {
            stable: base64.b64encode(minisign(cls.SECRET, stable.encode())[1].encode()).decode()
            for _, _, stable, keys in release.FILES
            if keys
        }

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        conf, changelog = Path(tmp.name) / "tauri.conf.json", Path(tmp.name) / "CHANGELOG.md"
        pubkey = base64.b64encode(minisign(self.SECRET, b"")[0].encode()).decode()
        conf.write_text(json.dumps({"plugins": {"updater": {"pubkey": pubkey}}}))
        changelog.write_text(CHANGELOG.replace("0.1.10 (unreleased)", "9.9.9 — 2026-01-01"))
        for module, name, value in (
            (verify, "CONF", conf),
            (verify, "get", self.get),
            (verify.release, "CHANGELOG", changelog),
        ):
            patched = mock.patch.object(module, name, value)
            patched.start()
            self.addCleanup(patched.stop)
        self.publish()

    def publish(self):
        """What's served: each path under releases/, its bytes and its headers; and latest.json."""
        self.served: dict[str, tuple[bytes, dict[str, str]]] = {}
        platforms = {}
        for _, _, stable, keys in release.FILES:
            named = release.versioned(stable, "9.9.9")
            self.served[f"9.9.9/{named}"] = stable.encode(), {}
            if not stable.endswith(".app.tar.gz"):
                saved_as = {"Content-Disposition": f'attachment; filename="{named}"'}
                self.served[f"latest/{stable}"] = stable.encode(), saved_as
            for key in keys:
                url = f"{verify.release.BASE}/9.9.9/{named}"
                platforms[key] = {"url": url, "signature": self.signatures[stable]}
        self.latest = {"version": "9.9.9", "notes": "- Ten.", "platforms": platforms}

    def get(self, url: str, method: str = "GET"):
        path = url.removeprefix(f"{verify.release.BASE}/").split("?")[0]
        served = {**self.served, "latest.json": (json.dumps(self.latest).encode(), {})}
        if path not in served:
            raise urllib.error.HTTPError(url, 404, "Not Found", None, None)
        body, headers = served[path]
        response = io.BytesIO(body if method == "GET" else b"")
        response.headers = {"Content-Length": str(len(body)), **headers}
        return response

    def problems(self) -> list[str]:
        """What the check finds wrong with the release, a line each."""
        with contextlib.redirect_stdout(io.StringIO()):
            try:
                verify.main("9.9.9")
            except SystemExit as e:
                heading, *found = str(e).split("\n  ")
                self.assertEqual(heading, "The release has problems:")
                return found
        return []

    def test_a_release_as_it_should_be_passes(self):
        self.assertEqual(self.problems(), [])

    def test_latest_json_names_the_version_and_its_notes(self):
        self.latest["version"] = "9.9.8"
        self.assertEqual(self.problems(), ["latest.json names 9.9.8, not 9.9.9"])
        self.latest.update(version="9.9.9", notes="- Nine.")
        self.assertEqual(self.problems(), ["latest.json's notes aren't CHANGELOG.md's for this version"])

    def test_latest_json_has_every_platform_and_no_other(self):
        arm = self.latest["platforms"].pop("darwin-aarch64")
        self.assertIn("latest.json's platforms are", "".join(self.problems()))
        self.latest["platforms"].update({"darwin-aarch64": arm, "linux-x64-deb": arm})
        self.assertIn("latest.json's platforms are", "".join(self.problems()))

    def test_each_platform_has_its_own_file(self):
        platforms = self.latest["platforms"]
        platforms["darwin-aarch64"] = platforms["darwin-x86_64"]
        (found,) = self.problems()
        self.assertRegex(found, r"^darwin-aarch64: url is .*macos-x64.*, expected .*macos-arm64")

    def test_an_update_file_is_served_whole_and_signed(self):
        deb = "9.9.9/VODscribe-9.9.9-linux-x64.deb"
        named = "linux-x86_64-deb (VODscribe-9.9.9-linux-x64.deb)"
        latest = "latest/VODscribe-linux-x64.deb"
        cases = {
            # (Of the same size, so nothing but the signature tells.)
            "signature doesn't match the file": (b"VODscribe-linux-x64.rpm", {}),
            "couldn't download it whole": (b"VODscribe", {"Content-Length": "23"}),
        }
        for problem, served in cases.items():
            with self.subTest(problem):
                self.publish()
                self.served[deb] = served
                self.assertEqual(self.problems(), [f"{named}: {problem}"])
        self.publish()
        del self.served[deb]
        gone = "HTTP Error 404: Not Found"
        self.assertEqual(self.problems(), [f"{named}: couldn't download: {gone}", f"{latest}: {gone}"])
        self.publish()
        self.latest["platforms"]["linux-x86_64-deb"]["signature"] = ""
        self.assertEqual(self.problems(), [f"{named}: its signature isn't one"])

    def test_the_websites_downloads_are_the_versions_files(self):
        dmg = "latest/VODscribe-macos-arm64.dmg"
        named = "VODscribe-9.9.9-macos-arm64.dmg"
        body, headers = self.served[dmg]
        self.served[dmg] = body, {"Content-Disposition": 'attachment; filename="VODscribe-9.9.8-macos-arm64.dmg"'}
        (found,) = self.problems()
        self.assertRegex(found, rf"^{dmg} saves as .*9\.9\.8.*, not {named}$")
        self.served[dmg] = b"9.9.8's", headers
        self.assertEqual(self.problems(), [f"{dmg} is 7 bytes, {named} is {len(body)}"])
        del self.served[dmg]
        self.assertEqual(self.problems(), [f"{dmg}: HTTP Error 404: Not Found"])


class Signed(unittest.TestCase):
    """verify-release.py --signed, on a file downloaded from a release."""

    def test_only_what_latest_json_signs_with_the_updater_key_passes(self):
        name = "VODscribe-9.9.8-windows-x64-setup.exe"
        ours, others = b"\x07" * 32, b"\x08" * 32

        def said(data: bytes, by: bytes = ours, named: str = name) -> str:
            signature = base64.b64encode(minisign(by, b"the installer")[1].encode()).decode()
            of = {"url": f"{release.BASE}/9.9.8/{named}", "signature": signature}
            manifest = {"version": "9.9.8", "platforms": {"windows-x86_64": of, "windows-x86_64-nsis": of}}
            with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(io.StringIO()):
                file = Path(tmp) / name
                file.write_bytes(data)
                with mock.patch.object(verify, "updater_key", return_value=minisign(ours, b"")[0]):
                    try:
                        verify.signed(file, manifest)
                    except SystemExit as e:
                        return str(e)
            return ""

        self.assertEqual(said(b"the installer"), "")
        self.assertIn("signature doesn't match the file", said(b"another"))
        self.assertIn("signature doesn't match the file", said(b"the installer", by=others))
        self.assertIn("latest.json names 9.9.8 and has no signature of it", said(b"the installer", named="VODscribe-9.9.7-windows-x64-setup.exe"))


class SignatureTest(unittest.TestCase):
    def test_rfc8032_vector(self):
        public = bytes.fromhex("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a")
        sig = bytes.fromhex(
            "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"
        )
        self.assertTrue(verify.ed25519_ok(public, b"", sig))
        self.assertFalse(verify.ed25519_ok(public, b"x", sig))
        # The same signature written another way: RFC 8032 refuses it.
        over = int.from_bytes(sig[32:], "little") + verify.L
        self.assertFalse(verify.ed25519_ok(public, b"", sig[:32] + over.to_bytes(32, "little")))
        self.assertEqual(sign(bytes.fromhex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60"), b"")[1], sig)

    def test_minisign(self):
        key_id = b"\x01" * 8
        public, _ = sign(b"\x07" * 32, b"")
        file_hash = hashlib.blake2b(b"installer", digest_size=64).digest()
        sig = sign(b"\x07" * 32, file_hash)[1]
        trusted = b"timestamp:1\tfile:installer"
        global_sig = sign(b"\x07" * 32, sig + trusted)[1]
        b64 = lambda b: base64.b64encode(b).decode()  # noqa: E731
        public_file = f"untrusted comment: key\n{b64(b'Ed' + key_id + public)}\n"
        sig_file = f"untrusted comment: sig\n{b64(b'ED' + key_id + sig)}\ntrusted comment: {trusted.decode()}\n{b64(global_sig)}\n"
        self.assertIsNone(verify.minisign_ok(public_file, sig_file, file_hash))
        other = hashlib.blake2b(b"installer, changed", digest_size=64).digest()
        self.assertEqual(verify.minisign_ok(public_file, sig_file, other), "signature doesn't match the file")
        wrong_key = public_file.replace(b64(b"Ed" + key_id + public), b64(b"Ed" + b"\x02" * 8 + public))
        self.assertEqual(verify.minisign_ok(wrong_key, sig_file, file_hash), "signed with a different key")
        # Another way of signing (the file itself, not its hash) isn't the one tauri's signer has.
        plain = sig_file.replace(b64(b"ED" + key_id + sig), b64(b"Ed" + key_id + sig))
        self.assertIn("unexpected signature algorithm", verify.minisign_ok(public_file, plain, file_hash) or "")
        forged = sig_file.replace("file:installer", "file:other")
        self.assertIn("trusted comment", verify.minisign_ok(public_file, forged, file_hash) or "")


if __name__ == "__main__":
    unittest.main()
