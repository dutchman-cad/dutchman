"""Keep guide commands portable without running them or opening CAD files."""

import re
import unittest
from pathlib import Path

GUIDE = Path(__file__).resolve().parents[2] / "docs" / "guide.md"


def commands(text):
    """Include shell blocks and inline commands, excluding output and prose."""
    shell = False
    fenced = False
    for number, line in enumerate(text.splitlines(), 1):
        if line.startswith("```"):
            fenced = not fenced
            shell = fenced and line.strip() in {"```sh", "```bash", "```shell"}
        elif shell and line.strip():
            yield number, line
        elif not fenced:
            for span in re.findall(r"`([^`]+)`", line):
                if re.match(r"(?:dutchman|convert-all|brew|scoop|sudo|solidcraft(?:-cli)?)\b", span):
                    yield number, span


def problems(command):
    # Links and their public host names are intentional; local paths must be relative.
    local = re.sub(r"https?://[^\s'\"]+", "", command)
    rules = {
        "use a relative path, without a home folder or host name":
            r"(?:^|[\s='\"])(?:[~/\\]|[A-Za-z]:[\\/]|\$\{?(?:HOME|USERPROFILE|HOMEPATH|USER|USERNAME)\b|%\w+%|[^\s/]+@[^\s:]+:|[\w.-]+:/)",
        "use the guide's sample paths and quoted '<document-url>' placeholder":
            r"\b(?:FILE|RESULTS|FOLDER|URL)\b|(?<!')<document-url>|<document-url>(?!')",
    }
    return [message for message, pattern in rules.items() if re.search(pattern, local)]


class GuideExamples(unittest.TestCase):
    def test_every_command_uses_neutral_consistent_paths(self):
        examples = list(commands(GUIDE.read_text()))
        self.assertTrue(examples, "No guide commands found")
        for number, command in examples:
            with self.subTest(line=number, command=command):
                self.assertEqual(problems(command), [])

    def test_reject_personal_paths_and_inconsistent_placeholders(self):
        for path in (
            "/home/alex/part.f3d", "/Users/alex/part.f3d", "~/part.f3d",
            r"C:\Users\alex\part.f3d", "$HOME/part.f3d", "${USERPROFILE}/part.f3d",
            "%USERPROFILE%/part.f3d", "alex@workstation:/models/part.f3d",
            "workstation:/models/part.f3d", "FILE", "RESULTS", "FOLDER", "URL",
            "<document-url>",
        ):
            with self.subTest(path=path):
                self.assertTrue(problems(f"dutchman convert {path}"))

    def test_extract_shell_and_inline_but_not_output(self):
        text = "```sh\ndutchman convert part.f3d part.sc\n```\n"
        text += "```text\n/home/alex/output\n```\n"
        text += "Use `dutchman report --folder reports/converted`.\n"
        self.assertEqual([n for n, _ in commands(text)], [2, 7])


if __name__ == "__main__":
    unittest.main()
