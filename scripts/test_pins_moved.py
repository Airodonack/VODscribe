"""Tests for pins-moved.py, which has build.yml run every system's end-to-end
tests where a pin moved:
python3 -I scripts/test_pins_moved.py"""

import importlib.util
import subprocess
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("pins_moved", HERE / "pins-moved.py")
assert spec is not None and spec.loader is not None
script = importlib.util.module_from_spec(spec)
spec.loader.exec_module(script)


class Moved(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.git("init", "--quiet")
        self.base = self.has(f'sha256: "{"a" * 64}", // one')

    def git(self, *args: str) -> str:
        return subprocess.run(
            ["git", "-C", str(self.root), *args], check=True, capture_output=True, text=True
        ).stdout.strip()

    def has(self, deps: str) -> str:
        """Writes deps.rs, and returns the tree it's in: as good a base as a commit."""
        file = self.root / script.DEPS
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(deps, encoding="utf-8")
        self.git("add", ".")
        return self.git("write-tree")

    def test_another_hash_is_a_pin_moved(self):
        self.has(f'sha256: "{"b" * 64}", // one')
        self.assertTrue(script.moved(self.base, self.root))

    def test_other_changes_to_the_file_arent(self):
        self.has(f'let x = 1; sha256: "{"a" * 64}", // the same')
        self.assertFalse(script.moved(self.base, self.root))

    def test_a_base_that_cant_be_had_counts_as_moved(self):
        for base in ("0" * 40, "f" * 40):
            self.assertTrue(script.moved(base, self.root))

    def test_this_checkouts_file_has_a_pin_for_each_tool_and_system(self):
        self.assertEqual(len(set(script.pins((script.ROOT / script.DEPS).read_text(encoding="utf-8")))), 10)


if __name__ == "__main__":
    unittest.main()
