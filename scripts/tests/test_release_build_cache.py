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

    def test_release_builds_restore_what_main_nightly_saves(self):
        nightly = jobs(NIGHTLY)
        for name in ("build", "macos-build"):
            with self.subTest(job=name):
                release_job = jobs(RELEASE)[name]
                (restored,) = caches(release_job)
                self.assertEqual(restored["shared-key"], "release-${{ matrix.target }}")
                (saved,) = caches(nightly[name])
                self.assertEqual(saved["shared-key"], restored["shared-key"])
                self.assertEqual(saved["save-if"], "${{ github.ref == 'refs/heads/main' && needs.probe.outputs.mode == 'pinned' }}")
                # Same targets with the same compile jobs, and the same hashed variables.
                self.assertTrue(targets(release_job))
                self.assertEqual(targets(nightly[name]), targets(release_job))
                self.assertEqual(hashed_env(NIGHTLY, name), hashed_env(RELEASE, name))
                for workflow, job in ((RELEASE, release_job), (NIGHTLY, nightly[name])):
                    steps = job.split("\n      - ")
                    toolchain = next(i for i, step in enumerate(steps) if "dtolnay/rust-toolchain" in step)
                    cache = next(i for i, step in enumerate(steps) if "Swatinem/rust-cache" in step)
                    self.assertLess(toolchain, cache, workflow.name)
                    cadmpeg = [i for i, step in enumerate(steps) if "use-cadmpeg-main.sh" in step]
                    self.assertTrue(all(cache < i for i in cadmpeg), workflow.name)

    def test_target_reader_sees_every_matrix(self):
        self.assertEqual(json.dumps(targets(jobs(RELEASE)["build"]), sort_keys=True), json.dumps({
            "aarch64-unknown-linux-gnu": "2", "x86_64-pc-windows-msvc": "4",
            "x86_64-unknown-linux-gnu": "2"}, sort_keys=True))


if __name__ == "__main__":
    unittest.main()
