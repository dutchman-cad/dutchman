"""Every workflow file must be YAML that GitHub can read: it runs nothing from one it can't."""
from pathlib import Path
import re
import subprocess
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
FILES = sorted((ROOT / ".github/workflows").glob("*.y*ml"))
# Loads the YAML on stdin. A key given twice is an error for GitHub, but not for PyYAML.
LOAD = """
import sys, yaml
class Loader(yaml.SafeLoader):
    def construct_mapping(self, node, deep=False):
        keys = [self.construct_object(key, deep=True) for key, _ in node.value]
        twice = {key for key in keys if keys.count(key) > 1}
        if twice:
            raise yaml.YAMLError(f"{node.start_mark}: given twice: {sorted(map(str, twice))}")
        return super().construct_mapping(node, deep)
found = yaml.load(sys.stdin.buffer.read(), Loader)
# PyYAML reads the key `on` as true.
if not isinstance(found, dict) or not found.get("jobs") or not (found.get("on") or found.get(True)):
    sys.exit("it has no jobs or no trigger")
"""
ENTRY = re.compile(r"( *)((?:- +)*)([\w.$-]+):(?: +(.*))?$")


def python_with_yaml():
    """A Python here that has PyYAML: this one, or the system's own. None without one."""
    for python in (sys.executable, "/usr/bin/python3"):
        try:
            if subprocess.run([python, "-c", "import yaml"], capture_output=True).returncode == 0:
                return python
        except OSError:
            pass
    return None


def unquoted(text):
    """The lines whose value YAML takes for a second `key:`, because it isn't in quotes."""
    found, block = [], None
    for number, line in enumerate(text.splitlines(), 1):
        if not line.strip():
            continue
        indent = len(line) - len(line.lstrip())
        if block is not None and indent > block:
            continue
        block = None
        entry = ENTRY.match(line)
        if not entry or line.lstrip().startswith("#"):
            continue
        value = re.split(r"\s#", entry[4] or "", maxsplit=1)[0].strip()
        if value[:1] in ("|", ">"):
            block = len(entry[1]) + len(entry[2])
        elif value and value[0] not in "'\"[{&*!" and re.search(r":(?:\s|$)", value):
            found.append((number, line.strip()))
    return found


class WorkflowFiles(unittest.TestCase):
    def test_there_are_workflow_files(self):
        self.assertIn("ci.yml", [path.name for path in FILES])

    def test_every_file_loads_as_yaml(self):
        python = python_with_yaml()
        if python is None:
            self.skipTest("no Python with PyYAML here")
        for path in FILES:
            with self.subTest(path.name):
                done = subprocess.run([python, "-c", LOAD], input=path.read_bytes(), capture_output=True)
                self.assertEqual(done.returncode, 0, done.stderr.decode()[-600:])

    def test_values_with_a_colon_are_in_quotes(self):
        for path in FILES:
            with self.subTest(path.name):
                self.assertEqual(unquoted(path.read_text(encoding="utf-8")), [])

    def test_the_colon_check_finds_what_yaml_refuses(self):
        refused = "steps:\n  - run: cargo test routes::\n  - name: Build: all\n"
        self.assertEqual([number for number, _ in unquoted(refused)], [2, 3])
        allowed = (
            'steps:\n  - run: "cargo test routes::"\n  - run: cargo test cli::guide\n'
            "  - run: |\n      echo done: yes\n    name: x # note: fine\n"
        )
        self.assertEqual(unquoted(allowed), [])


if __name__ == "__main__":
    unittest.main()
