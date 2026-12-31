"""A job on our own runners uses the shared compiler cache only when it answers."""

import os
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
WORKING = """#!/bin/sh
while [ $# -gt 0 ]; do [ "$1" = --out-dir ] && out=$2; shift; done
echo built > "$out/libprobe.rlib"
"""


class CiSccacheTests(unittest.TestCase):
    def run_with(self, sccache):
        with tempfile.TemporaryDirectory() as root:
            tools, env = Path(root, "bin"), Path(root, "env")
            tools.mkdir()
            env.touch()
            if sccache is not None:
                Path(tools, "sccache").write_text(sccache)
                Path(tools, "sccache").chmod(0o755)
            done = subprocess.run(
                ["bash", ROOT / "scripts/ci-sccache.sh"],
                env={"PATH": f"{tools}:/usr/bin:/bin", "GITHUB_ENV": str(env), "CI_SCCACHE_LIMIT": "1"},
                capture_output=True,
                text=True,
                timeout=30,
                check=True,
            )
            return env.read_text().splitlines(), done.stdout

    def test_a_cache_that_compiles_is_used(self):
        env, out = self.run_with(WORKING)
        self.assertEqual(env, ["RUSTC_WRAPPER=sccache", "SCCACHE_IGNORE_SERVER_IO_ERROR=1"])
        self.assertEqual(out, "")

    def test_a_cache_that_hangs_fails_or_builds_nothing_is_left_out(self):
        for name, script in (
            ("hangs", "#!/bin/sh\nexec sleep 60\n"),
            ("fails", "#!/bin/sh\necho no server >&2\nexit 2\n"),
            ("builds nothing", "#!/bin/sh\nexit 0\n"),
        ):
            with self.subTest(name):
                env, out = self.run_with(script)
                self.assertEqual(env, ["RUSTC_WRAPPER="])
                self.assertIn("::warning title=Compiler cache::", out)

    @unittest.skipIf(os.path.exists("/usr/bin/sccache"), "this computer has sccache")
    def test_a_runner_without_a_cache_changes_nothing(self):
        self.assertEqual(self.run_with(None), ([], ""))

    def test_ci_never_turns_the_cache_on_without_the_check(self):
        ci = Path(ROOT, ".github/workflows/ci.yml").read_text()
        self.assertNotIn("RUSTC_WRAPPER=sccache", ci)
        self.assertEqual(ci.count("bash scripts/ci-sccache.sh"), 7)


if __name__ == "__main__":
    unittest.main()
