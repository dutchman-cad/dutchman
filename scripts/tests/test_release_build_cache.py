"""Check that release builds restore the Rust cache main's nightly saves, and never save one."""
import json
import re
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[2]
RELEASE = ROOT / ".github/workflows/release-build.yml"
NIGHTLY = ROOT / ".github/workflows/nightly.yml"
# Swatinem/rust-cache hashes every variable with these prefixes into its key.
HASHED = ("CARGO", "CC", "CFLAGS", "CXX", "CMAKE", "RUST")
CACHE = re.compile(r"^      - uses: Swatinem/rust-cache@[0-9a-f]{40}[^\n]*\n        with:\n((?:          .*\n)+)", re.M)


def jobs(path):
    parts = re.split(r"^  ([\w-]+):\n", path.read_text().split("\njobs:\n", 1)[1], flags=re.M)
    return dict(zip(parts[1::2], parts[2::2]))


def env(block, indent):
    found = re.search(rf"^{indent}env:\n((?:{indent}  .*\n)+)", block, re.M)
    pairs = re.findall(r"^\s+([A-Z][A-Z0-9_]*): (.*)$", found.group(1), re.M) if found else []
    return {key: value.strip() for key, value in pairs if key.startswith(HASHED)}


def hashed_env(path, job):
    workflow = env(path.read_text().split("\njobs:\n", 1)[0], "")
    return {**workflow, **env(jobs(path)[job], "    ")}


def caches(job):
    return [dict(re.findall(r"^          ([\w-]+): (.*)$", found, re.M)) for found in CACHE.findall(job)]


def targets(job):
    """Each matrix target with its compile jobs, from either matrix style."""
    listed = re.findall(r'"target":"([\w-]+)"(?:,"container":"[^"]*")?,"jobs":(\d+)', job)
    listed += re.findall(r"^\s+- os: .*\n\s+target: ([\w-]+)\n(?:\s+container: .*\n)?\s+jobs: (\d+)$", job, re.M)
    plain = re.search(r"^\s+target: \[(.*)\]$", job, re.M)
    if plain:
        listed += [(name.strip(), None) for name in plain.group(1).split(",")]
    return dict(listed)


class ReleaseBuildCacheTests(unittest.TestCase):
    def test_release_builds_only_restore(self):
        for name, job in jobs(RELEASE).items():
            for cache in caches(job):
                with self.subTest(job=name):
                    self.assertEqual(cache.get("save-if"), "false")

    def test_native_builds_restore_nightly_dependencies(self):
        native = jobs(RELEASE)["native-build"]
        (restored,) = caches(native)
        self.assertEqual(restored["shared-key"], "release-${{ matrix.platform.target }}")
        self.assertNotIn("cache-workspace-crates: true", native)
        for name in ("build", "macos-build"):
            (saved,) = caches(jobs(NIGHTLY)[name])
            self.assertEqual(saved["shared-key"], "release-${{ matrix.target }}")
        self.assertIn('"jobs":3', native)
        self.assertEqual(hashed_env(NIGHTLY, "macos-build")["CARGO_BUILD_JOBS"], "3")
        self.assertIn("CARGO_BUILD_JOBS: ${{ matrix.platform.jobs }}", native)
        self.assertEqual(targets(jobs(NIGHTLY)["build"]), targets(jobs(RELEASE)["build"]))
        for name in ("build", "macos-build"):
            self.assertNotIn("cargo build", jobs(RELEASE)[name])

    def test_ci_wait_does_not_block_plan(self):
        release = jobs(RELEASE)
        self.assertNotIn("require-green-ci", release["plan"])
        self.assertIn("require-green-ci", release["ci-gate"])
        self.assertIn("ci-gate", release["required"])
        self.assertIn("--no-run", release["native-build"])
        self.assertNotIn("cargo test", release["build"])

    def test_linux_programs_start_on_older_systems(self):
        release = jobs(RELEASE)
        check = release["older-linux"]
        self.assertIn("scripts/check-older-linux.sh unpacked", check)
        for target in ("x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"):
            self.assertIn(target, check)
        # A program that doesn't start there must fail the whole build.
        self.assertIn("older-linux", re.search(r"needs: \[(.*)\]", release["required"]).group(1))
        self.assertIn("needs.older-linux.result == 'success'", release["required"])

    def test_target_reader_sees_every_matrix(self):
        self.assertEqual(json.dumps(targets(jobs(RELEASE)["build"]), sort_keys=True), json.dumps({
            "aarch64-unknown-linux-gnu": "2", "x86_64-pc-windows-msvc": "4",
            "x86_64-unknown-linux-gnu": "2"}, sort_keys=True))


if __name__ == "__main__":
    unittest.main()
