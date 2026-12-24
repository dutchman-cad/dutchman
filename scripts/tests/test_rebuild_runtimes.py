"""Runs the Python tests of the rebuild scripts, which stand beside the crates that write them.
They need no CAD program: a small stand-in answers for it."""
import subprocess
import sys
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def run(path):
    done = subprocess.run([sys.executable, path.name], cwd=path.parent, capture_output=True,
                          text=True, timeout=50, check=False)
    return path, done


class RebuildRuntimeTests(unittest.TestCase):
    def test_every_runtime_test_passes(self):
        found = sorted(ROOT.glob('crates/*/tests/python/test_*.py'))
        crates = {path.parts[-4] for path in found}
        self.assertLessEqual({'dutchman-freecad', 'dutchman-fusion'}, crates)
        with ThreadPoolExecutor(4) as pool:
            for path, done in pool.map(run, found):
                with self.subTest(path.name):
                    self.assertEqual(done.returncode, 0, done.stderr[-4000:])
                    self.assertRegex(done.stderr, r'Ran [1-9]\d* test')


if __name__ == '__main__':
    unittest.main()
