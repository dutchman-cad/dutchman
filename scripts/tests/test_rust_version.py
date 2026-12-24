"""Every workflow names one Rust version, and it is raised on purpose.

A floating "stable" changes the compiler under a release, and its new clippy blocks every pull
request on the day it comes out. A job that may run on our own runners keeps "stable" unless its
toolchain step is for GitHub's runners alone: a named version there would change that machine's
default compiler for the other jobs (see test_ci_flyer_jobs).
"""
import re
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from test_ci_flyer_jobs import can_use_flyer, jobs, steps  # noqa: E402

WORKFLOWS = Path(__file__).parents[2] / ".github/workflows"
# The oldest Rust that must build Dutchman.
OLDEST = {"1.89"}


class RustVersion(unittest.TestCase):
    def test_every_workflow_names_the_same_version(self):
        found = {}
        for path in sorted(WORKFLOWS.glob("*.yml")):
            for name, block in jobs(path.read_text("utf-8")):
                for step in steps(block):
                    match = re.search(r"dtolnay/rust-toolchain@(\S+)", step)
                    if not match or match[1] in OLDEST:
                        continue
                    hosted_only = "runner.environment == 'github-hosted'" in step
                    if match[1] == "stable" and can_use_flyer(block) and not hosted_only:
                        continue
                    found.setdefault(match[1], set()).add(f"{path.name}: {name}")
        self.assertEqual(len(found), 1, found)
        version, places = found.popitem()
        self.assertRegex(version, r"^\d+\.\d+\.\d+$")
        files = {place.split(":")[0] for place in places}
        self.assertLessEqual({"ci.yml", "gate.yml", "nightly.yml", "release-build.yml"}, files)


if __name__ == "__main__":
    unittest.main()
