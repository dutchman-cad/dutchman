"""packaging/module-list: the example release workflow pins its actions and asks for the least rights."""
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[2]
LIST = ROOT / "packaging/module-list"
RELEASE = (LIST / "example/release.yml").read_text(encoding="utf-8")
CHECK = (LIST / ".github/workflows/check.yml").read_text(encoding="utf-8")


def without_comments(text):
    return "\n".join(line for line in text.splitlines() if not line.lstrip().startswith("#"))


class ModuleListWorkflow(unittest.TestCase):
    def test_every_action_is_pinned_to_a_commit_with_its_version(self):
        for text in (RELEASE, CHECK):
            uses = re.findall(r"uses:\s*(.+)", text)
            self.assertTrue(uses)
            for action in uses:
                self.assertRegex(action, r"^actions/[a-z-]+@[0-9a-f]{40} # v\d+\.\d+\.\d+$")

    def test_only_the_job_that_attaches_may_write(self):
        text = without_comments(RELEASE)
        self.assertIn("\npermissions: {}\n", text)
        self.assertEqual(re.findall(r": write\b", text), [": write"])
        build, attach = text.split("\n  attach:\n")
        self.assertIn("contents: read", build)
        self.assertIn("contents: write", attach)
        # It neither checks out nor builds what the repository holds.
        self.assertNotIn("actions/checkout", attach)
        self.assertNotIn("cargo", attach)
        self.assertIn("persist-credentials: false", build)
        self.assertNotIn("secrets.", text)
        self.assertNotIn("pull_request", text)
        self.assertNotIn(": write", without_comments(CHECK))

    def test_no_script_holds_an_expression(self):
        # A tag name put straight into a script could run as a command.
        in_script = None
        scripts = 0
        for line in RELEASE.splitlines():
            indent = len(line) - len(line.lstrip())
            if in_script is not None and line.strip() and indent <= in_script:
                in_script = None
            if in_script is not None:
                self.assertNotIn("${{", line)
            if re.search(r"\brun: \|$", line):
                in_script = indent
                scripts += 1
        self.assertEqual(scripts, 5)

    def test_it_builds_the_four_platforms_and_packs_only_the_program(self):
        source = (ROOT / "crates/dutchman-core/src/module_package.rs").read_text(encoding="utf-8")
        block = re.search(r"pub const PLATFORMS: \[&str; \d+\] = \[(.*?)\];", source, re.S).group(1)
        self.assertEqual(sorted(re.findall(r"- platform: (\S+)", RELEASE)), sorted(re.findall(r'"([^"]+)"', block)))
        self.assertIn("COPYFILE_DISABLE=1 tar --format ustar", RELEASE)
        self.assertIn("lipo -create", RELEASE)
        self.assertIn("-eq 4", RELEASE)
        # A published file is never replaced, and a person publishes the draft.
        self.assertNotIn("--clobber", RELEASE)
        self.assertIn("--draft", RELEASE)


if __name__ == "__main__":
    unittest.main()
