"""Jobs that can run on the shared self-hosted 'flyer' runners must not change those runners.

The six flyer runners share one user and one ~/.cargo. A job there must not install a toolchain or
extra targets or components beyond the default profile (that changed the default toolchain
for later jobs), and Swatinem/rust-cache must be
skipped there: its post step cleans ~/.cargo/bin, which removed the shared rustup.
"""
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[2]
WORKFLOWS = ROOT / ".github/workflows"


def jobs(text):
    """(name, block) for every job in a workflow file, split on two-space job headers."""
    body = text.split("\njobs:\n", 1)[1]
    parts = re.split(r"^  ([A-Za-z0-9_-]+):[ \t]*(?:#.*)?\n", body, flags=re.M)
    return list(zip(parts[1::2], parts[2::2]))


def steps(block):
    """Each step's text, split on '      - ' step starts."""
    return re.split(r"^      - ", block, flags=re.M)[1:]


def can_use_flyer(block):
    runs_on = re.search(r"^    runs-on:(.*)$", block, flags=re.M)
    return bool(runs_on) and "flyer" in runs_on.group(1)


class FlyerJobs(unittest.TestCase):
    def test_flyer_jobs_skip_rust_cache_and_toolchain_installs(self):
        checked = 0
        for path in sorted(WORKFLOWS.glob("*.yml")):
            for name, block in jobs(path.read_text()):
                if not can_use_flyer(block) or "    container:" in block:
                    continue
                checked += 1
                for step in steps(block):
                    where = f"{path.name}: {name}: {step.splitlines()[0]}"
                    if "Swatinem/rust-cache" in step:
                        self.assertIn("runner.environment == 'github-hosted'", step, where)
                    if "dtolnay/rust-toolchain" in step:
                        self.assertIn("runner.environment == 'github-hosted'", step, where)

                        # rustfmt and clippy ship in the default stable profile the runners carry.
                        for line in re.findall(r"components:(.*)", step):
                            extra = {c.strip() for c in line.split(",")} - {"rustfmt", "clippy"}
                            self.assertFalse(extra, where)
        self.assertGreater(checked, 0, "no job can use the flyer runners; the test found nothing to check")

    def test_linux_jobs_use_picker_and_windows_stays_hosted(self):
        found = dict(jobs((WORKFLOWS / "ci.yml").read_text()))
        for name in ("fmt", "clippy", "test", "wasm", "msrv", "docs",
                     "plugin-size", "plugin-host", "release-notes", "ci-result",
                     "solidcraft-roundtrip"):
            self.assertTrue(can_use_flyer(found[name]), name)
            self.assertIn("needs.changes.outputs.flyer == 'true'", found[name])
        self.assertIn("matrix.os == 'ubuntu-latest'", found["test"])
        self.assertIn("|| matrix.os", found["test"])

    def test_sudo_and_installs_are_hosted_only(self):
        for name, block in jobs((WORKFLOWS / "ci.yml").read_text()):
            if can_use_flyer(block):
                for step in steps(block):
                    if "sudo " in step or "cargo install " in step:
                        self.assertIn("runner.environment == 'github-hosted'", step, name)


if __name__ == "__main__":
    unittest.main()
