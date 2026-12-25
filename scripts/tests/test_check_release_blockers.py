"""Synthetic release blocker guard cases."""
import importlib.util
from pathlib import Path
import contextlib
import io
import json
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location('blockers', ROOT / 'scripts/check-release-blockers.py')
GUARD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(GUARD)


class ReleaseBlockersTests(unittest.TestCase):
    def test_multiline_cfg_and_test_name(self):
        source = '''#[cfg(windows)]
#[ignore =
 "0.7-blocker #1234: Repair the generic case."]
#[test]
fn generic_case() {}
'''
        found, errors = GUARD.scan('test.rs', source)
        self.assertFalse(errors)
        self.assertEqual(found[0]['test'], 'generic_case')
        self.assertEqual(found[0]['line'], 2)
        self.assertEqual(found[0]['issue'], '#1234')

    def test_malformed(self):
        for reason in ('0.7-blocker', '0.7-blocker #1234:',
                       '0.7-blocker: missing issue', '0.7-blocker #0: reason'):
            with self.subTest(reason=reason):
                self.assertTrue(GUARD.scan('a.rs', f'#[ignore = "{reason}"] fn a() {{}}')[1])

    def test_comments_strings_and_ordinary_ignores(self):
        source = '''// #[ignore = "0.7-blocker"]
/* nested /* #[ignore = "0.7-blocker"] */ comment */
const TEXT: &str = r##"#[ignore = "0.7-blocker"]"##;
#[ignore = "requires a tool"] fn a() {}
'''
        self.assertEqual(GUARD.scan('a.rs', source), ([], []))

    def test_a_quote_in_a_character_or_raw_string_hides_no_marker(self):
        marked = '\n#[test] #[ignore = "0.7-blocker #1234: Fix it."] fn b() {}\n'
        for before in ("fn a() { b'\"' }", "fn a() { '\"' }", "fn a() { ('\\'', '\"', '\\u{22}') }",
                       'fn a() { br"\\" }', 'fn a() { cr#"\\"# }',
                       "fn a<'x, 'y>(v: &'x str, w: &'y str) -> &'x str { v }"):
            with self.subTest(before=before):
                found, errors = GUARD.scan('a.rs', before + marked)
                self.assertFalse(errors)
                self.assertEqual([blocker['test'] for blocker in found], ['b'])

    def test_a_marker_that_cannot_be_read_is_an_error(self):
        for reason in ('0.7-blocker #1234: Fix \\\n    it.', '0.7-blocker #1234: caf\\u{e9}'):
            with self.subTest(reason=reason):
                self.assertTrue(GUARD.scan('a.rs', f'#[ignore = "{reason}"] fn a() {{}}')[1])
        self.assertEqual(GUARD.scan('a.rs', '#[ignore = "caf\\u{e9}"] fn a() {}'), ([], []))

    def test_raw_and_conditional_attribute(self):
        found, errors = GUARD.scan('a.rs', '''#[cfg_attr(windows, ignore = r#"0.7-blocker #1234: Fix it."#)]
#[test] fn a() {}''')
        self.assertFalse(errors)
        self.assertEqual(len(found), 1)

    def test_tags_allowlist_and_tracked_only(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / 'Cargo.toml').write_text('[workspace.package]\nversion = "0.7.2"\n')
            (root / 'a.rs').write_text('''#[test] #[ignore = "0.7-blocker #1234: Fix it."] fn a() {}
#[test] #[ignore = "0.8-blocker #2345: Fix later."] fn b() {}''')
            (root / 'untracked.rs').write_text('#[ignore = "0.7-blocker"] fn x() {}')
            allow = root / 'allowed.txt'
            with patch.object(GUARD.subprocess, 'check_output', return_value=b'a.rs\0'):
                self.assertFalse(GUARD.check(root, 'v0.6.9')[1])
                for tag in ('v0.7.0', 'v0.7.2', 'v0.9.0', 'v0.0.0-dryrun-probe'):
                    self.assertTrue(GUARD.check(root, tag)[1])
                allow.write_text('#1234: Ship as a known issue.\n')
                self.assertFalse(GUARD.check(root, 'v0.7.2', allow)[1])
                self.assertTrue(GUARD.check(root, 'v0.8.0', allow)[1])
                # Allowed, then fixed: the line is out of date, and the release isn't at fault.
                allow.write_text('#1234: Ship as a known issue.\n#9999: Stale entry.\n')
                with contextlib.redirect_stderr(io.StringIO()) as said:
                    self.assertFalse(GUARD.check(root, 'v0.7.2', allow)[1])
                self.assertIn('#9999 matches no blocker', said.getvalue())
                # An older branch has no such file. Nothing is allowed then, and nothing breaks.
                self.assertFalse(GUARD.check(root, 'v0.6.9', root / 'none.txt')[1])
                self.assertTrue(GUARD.check(root, 'v0.7.2', root / 'none.txt')[1])
                allow.write_text('#1234\n')
                self.assertTrue(GUARD.check(root, allow_file=allow)[1])
                with self.assertRaises(ValueError):
                    GUARD.check(root, 'v0.7')

    def test_open_issues_block_unless_allowed(self):
        issues = [{'number': 77, 'title': 'A regression without a test'}]
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            allow = root / 'allowed.txt'
            allow.write_text('// none\n')
            with patch.object(GUARD.subprocess, 'check_output', return_value=b''):
                errors = GUARD.check(root, 'v0.7.0', allow, issues)[1]
                self.assertEqual(errors, ['open blocker issue #77: A regression without a test'])
                allow.write_text('#77: Ship as a known issue.\n')
                self.assertFalse(GUARD.check(root, 'v0.7.0', allow, issues)[1])

    def test_json_cli(self):
        output = io.StringIO()
        with patch('sys.argv', ['check-release-blockers.py', '--list', '--json']), \
                patch.object(GUARD, 'check', return_value=([{'issue': '#1234'}], [])), \
                contextlib.redirect_stdout(output):
            self.assertEqual(GUARD.main(), 0)
        self.assertEqual(json.loads(output.getvalue()), [{'issue': '#1234'}])
