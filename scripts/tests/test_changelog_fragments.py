"""Check that every file in changelog.d/ follows the fragment style rules."""

import importlib.util
from pathlib import Path
import re
import unittest

SCRIPTS = Path(__file__).resolve().parents[1]
ROOT = SCRIPTS.parent


def load(name, filename):
    spec = importlib.util.spec_from_file_location(name, SCRIPTS / filename)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


CHANGELOG = load("changelog", "changelog.py")
ENGLISH = load("check_american_english", "check-american-english.py")

PR_NUMBER = re.compile(
    r"(?<![\w&])#\d+\b|\bPRs?\s*#?\d+\b|\bpull request\s+\d+\b|/(?:pull|issues)/\d+",
    re.IGNORECASE,
)
INTERNAL_NAME = re.compile(
    r"\b(?:lanes?|codex|buildq|aurora|fleet|coordinator|claude|anthropic|subagents?|xps|"
    r"sub[1-9]|worktrees?|dc-merge|pr-preflight)\b",
    re.IGNORECASE,
)
SCOPE_PREFIX = re.compile(r"^[\w./-]+/:\s+")


def bullets(content):
    """Each top-level bullet with its continuation lines joined."""
    items = []
    for line in content.splitlines():
        if line.startswith("- "):
            items.append(line[2:])
        elif items:
            items[-1] += " " + line.strip()
    return items


class FragmentStyle(unittest.TestCase):
    def fragments(self):
        entries = CHANGELOG.fragments(ROOT)
        self.assertTrue(entries, "changelog.d/ has no fragments to check")
        return entries

    def test_one_allowed_heading_and_bullets(self):
        # fragments() rejects an unknown heading, a second heading, and non-bullet text.
        for path, heading, content in self.fragments():
            with self.subTest(fragment=path.name):
                self.assertIn(heading, CHANGELOG.HEADINGS)
                self.assertTrue(bullets(content))

    def test_bullets_are_imperative_or_present_tense(self):
        for path, _, content in self.fragments():
            for bullet in bullets(content):
                first = SCOPE_PREFIX.sub("", bullet).split(None, 1)[0].strip("`*_,.:")
                with self.subTest(fragment=path.name, bullet=bullet[:60]):
                    self.assertIsNone(
                        re.search(r"(?:ed|ing)$", first, re.IGNORECASE),
                        f"{path.name}: start with an imperative verb or a present-tense "
                        f"statement, not {first!r}.",
                    )

    def test_no_pull_request_numbers(self):
        for path, _, content in self.fragments():
            with self.subTest(fragment=path.name):
                self.assertIsNone(PR_NUMBER.search(content),
                                  f"{path.name}: leave pull request and issue numbers out.")

    def test_no_internal_names(self):
        for path, _, content in self.fragments():
            with self.subTest(fragment=path.name):
                found = INTERNAL_NAME.search(content)
                self.assertIsNone(found, f"{path.name}: {found and found.group(0)!r} is an "
                                  "internal name; describe what changes for the user.")

    def test_us_spelling(self):
        allow = ENGLISH.allowed()
        for path, _, content in self.fragments():
            rel = path.relative_to(ROOT).as_posix()
            for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
                for start, end, word in ENGLISH.spans(line):
                    with self.subTest(fragment=path.name, line=number):
                        self.assertTrue(ENGLISH.is_allowed(rel, line, start, end, allow),
                                        f"{rel}:{number}: use American spelling, not {word!r}.")


class FragmentRules(unittest.TestCase):
    def test_patterns_catch_what_they_should(self):
        self.assertTrue(PR_NUMBER.search("Fixed in #1234"))
        self.assertTrue(PR_NUMBER.search("see PR 12"))
        self.assertTrue(PR_NUMBER.search("github.com/x/y/pull/9"))
        self.assertIsNone(PR_NUMBER.search("Keep &#38; as is; STEP part 21"))
        self.assertTrue(INTERNAL_NAME.search("queued on a lane"))
        self.assertIsNone(INTERNAL_NAME.search("a sketch plane"))


if __name__ == "__main__":
    unittest.main()
