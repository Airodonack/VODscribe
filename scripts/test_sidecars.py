#!/usr/bin/env python3
"""Tests of prepare-sidecars.sh and stand-in-sidecars.sh in a folder of their
own, with a cargo that "builds" a small shell script and archives made here in
place of sherpa-onnx's, so nothing is compiled or downloaded.

    python3 -I scripts/test_sidecars.py
"""

import hashlib
import io
import os
import re
import shutil
import subprocess
import tarfile
import tempfile
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parent
TRIPLE = "x86_64-unknown-linux-gnu"
CARGO = f"""#!/bin/sh
target=target
while [ $# -gt 0 ]; do [ "$1" = --target-dir ] && target=$2; shift; done
mkdir -p "$target/{TRIPLE}/debug"
printf '#!/bin/sh\\necho runs\\n' > "$target/{TRIPLE}/debug/vodscribe-worker"
chmod +x "$target/{TRIPLE}/debug/vodscribe-worker"
"""


class Sidecars(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        tauri = self.root / "apps/desktop/src-tauri"
        tauri.mkdir(parents=True)
        self.workers = [tauri / f"binaries/vodscribe-worker{kind}-{TRIPLE}" for kind in ("", "-cuda")]
        scripts, tools = self.root / "scripts", self.root / "tools"
        scripts.mkdir()
        tools.mkdir()
        for name in ("prepare-sidecars.sh", "stand-in-sidecars.sh"):
            shutil.copy(SCRIPTS / name, scripts)
        (tools / "cargo").write_text(CARGO)
        (tools / "cargo").chmod(0o755)
        # The archives already downloaded, with their hashes pinned.
        version = re.search(r"^version=(\S+)$", (scripts / "prepare-sidecars.sh").read_text(), re.M)[1]
        cache = self.root / "target/sherpa-onnx-prebuilt"
        cache.mkdir(parents=True)
        pins = []
        for kind in ("static", "shared"):
            folder = f"sherpa-onnx-v{version}-linux-x64-{kind}-no-tts-lib"
            archive = cache / f"{folder}.tar.bz2"
            with tarfile.open(archive, "w:bz2") as tar:
                library = tarfile.TarInfo(f"{folder}/lib/libsherpa-onnx-c-api.so")
                library.size = 7
                tar.addfile(library, io.BytesIO(b"library"))
            pins.append(f"{hashlib.sha256(archive.read_bytes()).hexdigest()}  {archive.name}\n")
        (scripts / "sherpa-onnx-prebuilt.sha256").write_text("".join(pins))

    def run_script(self, name, *args):
        env = {**os.environ, "PATH": f"{self.root / 'tools'}:{os.environ['PATH']}", "TARGET_TRIPLE": TRIPLE}
        env.pop("CARGO_TARGET_DIR", None)
        done = subprocess.run(["bash", self.root / "scripts" / name, *args], env=env, capture_output=True, text=True)
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)

    def assert_workers_run(self):
        for worker in self.workers:
            self.assertEqual(subprocess.run([worker], capture_output=True, text=True).stdout, "runs\n", worker.name)

    def test_real_workers_over_stand_ins_run(self):
        self.run_script("stand-in-sidecars.sh")
        self.assertEqual([w.stat().st_size for w in self.workers], [0, 0])
        self.run_script("prepare-sidecars.sh", "debug")
        self.assert_workers_run()

    def test_real_workers_over_files_that_are_not_executable_run(self):
        for worker in self.workers:
            worker.parent.mkdir(exist_ok=True)
            worker.touch(0o644)
        self.run_script("prepare-sidecars.sh", "debug")
        self.assert_workers_run()

    def test_stand_ins_leave_real_workers_alone(self):
        self.run_script("prepare-sidecars.sh", "debug")
        self.run_script("stand-in-sidecars.sh")
        self.assert_workers_run()


if __name__ == "__main__":
    unittest.main()
