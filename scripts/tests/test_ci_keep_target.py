"""Our runners keep a build only for the Rust version that made it."""
import os
import re
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).parents[2]


class KeepTarget(unittest.TestCase):
    def run_with(self, tmp, version, name):
        tools = tmp / f"bin-{version}"
        tools.mkdir(exist_ok=True)
        rustc = tools / "rustc"
        rustc.write_text(f"#!/bin/sh\necho 'rustc {version} (abc 2026-01-01)'\n")
        rustc.chmod(0o755)
        env = tmp / "env"
        env.write_text("")
        subprocess.run(
            ["bash", ROOT / "scripts/ci-keep-target.sh", name],
            env={
                **os.environ,
                "PATH": f"{tools}:{os.environ['PATH']}",
                "RUNNER_WORKSPACE": str(tmp / "work" / "dutchman"),
                "GITHUB_ENV": str(env),
            },
            check=True,
            timeout=30,
        )
        folder = Path(env.read_text().strip().removeprefix("CARGO_TARGET_DIR="))
        folder.mkdir()
        return folder.resolve()

    def test_a_new_rust_version_starts_an_empty_folder_and_removes_the_old_one(self):
        with tempfile.TemporaryDirectory() as made:
            tmp = Path(made)
            (tmp / "work" / "dutchman").mkdir(parents=True)
            other = self.run_with(tmp, "1.100.1", "target-clippy")
            old = self.run_with(tmp, "1.100.1", "target")
            new = self.run_with(tmp, "1.101.0", "target")
            self.assertEqual(new.name, "target-rust1.101.0")
            self.assertFalse(old.exists())
            # Another job's folder stays.
            self.assertTrue(other.exists())

    def test_every_kept_build_names_its_rust_version(self):
        text = (ROOT / ".github/workflows/ci.yml").read_text("utf-8")
        plain = re.findall(r"CARGO_TARGET_DIR=\$RUNNER_WORKSPACE\S*", text)
        # The job for the oldest Rust always uses that one version.
        self.assertTrue(all("-msrv" in line for line in plain), plain)
        self.assertGreaterEqual(text.count("scripts/ci-keep-target.sh"), 8)


if __name__ == "__main__":
    unittest.main()
