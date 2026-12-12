"""Regression coverage for the English serial-comma lint."""
import importlib.util
import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location("oxford", ROOT / "scripts/check-oxford-comma.py")
oxford = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(oxford)


class OxfordCommaTests(unittest.TestCase):
    def test_lists_require_serial_comma(self):
        for text in ("A, B and C", "Fusion, Inventor or FreeCAD", "faces, edge loops and shells"):
            with self.subTest(text=text):
                self.assertTrue(list(oxford.missing_commas(text)))

    def test_pairs_clauses_and_correct_lists(self):
        for text in ("A and B", "A, B, and C", "A, B, or C",
                     "When ready, choose an input and convert it",
                     "profiles, either solid or surface"):
            with self.subTest(text=text):
                self.assertFalse(list(oxford.missing_commas(text)))

    def test_rust_comments_are_skipped_and_raw_strings_checked(self):
        source = '// A, B and C\n/* A, B or C */\nlet a = r#"A, B or C"#;'
        strings = [source[a:b] for _, a, b in oxford.english.string_literals(source)]
        self.assertEqual(strings, ["A, B or C"])
        self.assertTrue(list(oxford.missing_commas(strings[0])))

    def test_allowlist_requires_reason_and_quote(self):
        import json
        entries = json.loads((ROOT / "scripts/oxford-comma-allowlist.json").read_text())
        for entry in entries:
            self.assertTrue(entry["reason"].strip())
            self.assertIn(entry["text"], (ROOT / entry["path"]).read_text())
