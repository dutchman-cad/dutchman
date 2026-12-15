"""Select platform-sensitive PRs without expanding the merge queue."""
import importlib.util
from pathlib import Path
import re
import subprocess
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location('platform_tests', ROOT / 'scripts/ci-platform-tests.py')
SELECTOR = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(SELECTOR)


class PlatformTests(unittest.TestCase):
    def test_test_layouts_and_manifests(self):
        for path in ('crates/a/tests/http.rs', 'scripts/tests/test_guard.py',
                     'Cargo.toml', 'Cargo.lock', '.github/workflows/ci.yml'):
            self.assertEqual(SELECTOR.required({path: ('', '# comment')}), (False, False))

    def test_platform_lines_in_either_revision(self):
        for code in ('#[cfg(windows)]', '#[cfg(unix)]', 'std::process::Command',
                     'use std::fs;', 'std::path::PathBuf', 'path.join("x")'):
            for texts in ((code, ''), ('', code)):
                self.assertTrue(SELECTOR.required({'crates/a/src/lib.rs': texts})[0])

    def test_changed_lines_only(self):
        before = 'use std::fs;\nfn value() -> u8 { 1 }'
        self.assertFalse(SELECTOR.required({'crates/a/src/lib.rs':
                                         (before, before.replace('{ 1 }', '{ 2 }'))})[0])

    def test_platform_modules_and_packaging(self):
        for path in ('crates/dutchman/src/platform/windows.rs',
                     'crates/dutchman/src/onshape.rs', 'assets/windows/dutchman.wxs'):
            self.assertTrue(SELECTOR.required({path: ('old', 'new')})[0])

    def test_platform_dependency_changes(self):
        for path, text in (('Cargo.toml', '[target.\'cfg(windows)\'.dependencies]\nwinapi = "1"'),
                           ('Cargo.lock', '[[package]]\nname = "windows-sys"\nversion = "1"')):
            self.assertTrue(SELECTOR.required({path: ('', text)})[0])
        self.assertFalse(SELECTOR.required({'Cargo.toml': ('', '[dependencies]\nserde = "1"')})[0])

    def test_windows_label(self):
        with patch.object(SELECTOR.subprocess, 'run', return_value=subprocess.CompletedProcess([], 0)), \
             patch.object(SELECTOR.subprocess, 'check_output', return_value=b''):
            self.assertEqual(SELECTOR.select('base', labels=('windows',)), (True, False))

    def test_history_and_changed_version_gates_select_floor(self):
        history = 'crates/dutchman-solidcraft/tests/history.rs'
        self.assertEqual(SELECTOR.required({history: ('', '')}), (False, True))
        path = 'crates/dutchman-solidcraft/src/document.rs'
        for before, after in (('', 'const FLOOR: Version = V0_18_2;'),
                              ('const FLOOR: Version = V0_18_2;', ''),
                              ('if target >= V0_25_1 { old(); }', 'if target >= V0_25_2 { old(); }'),
                              ('if target >= V0_25_1 { old(); }', 'if target > V0_25_1 { old(); }'),
                              ('VersionGate::ThinExtrude.supported(target)', 'VersionGate::Other.supported(target)'),
                              ('target >= self.minimum()', 'target > self.minimum()'),
                              ('gate.supported(target)', '!gate.supported(target)'),
                              ('if gate.supported(target)\n && allowed { old(); }',
                               'if gate.supported(target)\n || allowed { old(); }')):
            with self.subTest(before=before, after=after):
                self.assertTrue(SELECTOR.required({path: (before, after)})[1])

    def test_other_writer_and_docs_changes_keep_existing_coverage(self):
        for path in ('docs/guide.md', 'crates/a/src/math.rs', 'crates/dutchman-solidcraft/src/document.rs'):
            self.assertEqual(SELECTOR.required({path: ('fn old() {}', 'fn new() {}')}), (False, False))
        code = 'if target >= V0_25_1 { old(); }'
        self.assertEqual(SELECTOR.required({'crates/dutchman-solidcraft/src/document.rs':
                                          (code, code + '\n// explanation')}), (False, False))

    def test_unchanged_inline_tests_do_not_expand_math_changes(self):
        before = 'fn number() -> u8 { 1 }\n#[cfg(test)] mod checks { #[test] fn smoke() {} }'
        after = before.replace('{ 1 }', '{ 2 }')
        self.assertEqual(SELECTOR.required({'crates/a/src/math.rs': (before, after)}), (False, False))
        after = before.replace('fn smoke() {}', 'fn smoke() { assert!(true); }')
        self.assertEqual(SELECTOR.required({'crates/a/src/math.rs': (before, after)}), (False, False))

    def test_docs_examples_do_not_select_platform_coverage(self):
        self.assertEqual(SELECTOR.required({'docs/guide.md': ('', 'Use std::fs or #[cfg(windows)]')}), (False, False))

    def test_unreadable_diff_fails_open(self):
        with patch.object(SELECTOR.subprocess, 'run', return_value=subprocess.CompletedProcess([], 0)), \
             patch.object(SELECTOR.subprocess, 'check_output', side_effect=subprocess.CalledProcessError(1, 'git')):
            self.assertEqual(SELECTOR.select('base'), (True, True))

    def test_multiline_cfg_changes(self):
        before = '#[cfg(\n target_os = "windows"\n)]'
        after = before.replace('windows', 'linux')
        self.assertTrue(SELECTOR.required({'crates/a/src/lib.rs': (before, after)})[0])

    def test_missing_base_fails_open(self):
        with patch.object(SELECTOR.subprocess, 'run', return_value=subprocess.CompletedProcess([], 1)):
            self.assertEqual(SELECTOR.select('missing'), (True, True))

    def test_deletion_and_rename_read_both_trees(self):
        def run(args, **kwargs):
            if args[1] == 'cat-file':
                return subprocess.CompletedProcess(args, 0)
            revision = args[-1]
            return subprocess.CompletedProcess(args, 0 if revision.startswith('base:') else 1,
                                               stdout=b'use std::fs;')
        with patch.object(SELECTOR.subprocess, 'run', side_effect=run), \
             patch.object(SELECTOR.subprocess, 'check_output', return_value=b'crates/a/src/old.rs\0') as diff:
            self.assertEqual(SELECTOR.select('base'), (True, False))
            diff.assert_called_once_with(['git', 'diff', '--no-renames', '--name-only', '-z', 'base', 'HEAD'])

    def test_workflow_conditions_and_matrices(self):
        workflow = (ROOT / '.github/workflows/ci.yml').read_text()
        for event in ('pull_request', 'merge_group', 'push'):
            for selected in (False, True):
                values = {'github.event_name': event, 'needs.changes.outputs.full': str(event == 'push').lower(),
                          'needs.changes.outputs.code': 'true', 'needs.changes.outputs.rust': 'true',
                          'needs.changes.outputs.platform': str(selected).lower(),
                          'needs.changes.outputs.floor': str(selected).lower(),
                          'needs.changes.outputs.macos': str(selected).lower()}
                def evaluate(expression):
                    for key, value in values.items():
                        expression = expression.replace(key, repr(value))
                    return eval(expression.replace('&&', 'and').replace('||', 'or'), {'__builtins__': {}})
                for job in ('test-macos', 'solidcraft-roundtrip'):
                    block = workflow.split('  ' + job + ':\n', 1)[1]
                    condition = next(line[8:] for line in block.splitlines() if line.startswith('    if: '))
                    # The merge queue replays code changes in SolidCraft; macOS never runs there.
                    queued = event == 'merge_group' and job == 'solidcraft-roundtrip'
                    self.assertEqual(evaluate(condition),
                                     event == 'push' or queued or (event == 'pull_request' and selected))
                test = workflow.split('  test:\n', 1)[1].split('  test-arm:', 1)[0]
                expression = re.search(r'fromJSON\((.*)\)', test).group(1)
                self.assertEqual('windows-latest' in evaluate(expression),
                                 event == 'push' or (event == 'pull_request' and selected))
                roundtrip = workflow.split('  solidcraft-roundtrip:\n', 1)[1].split('  placements:', 1)[0]
                # The runner choice is a fromJSON too; the version matrix is the other one.
                expression = next(m.group(1) for m in re.finditer(r'fromJSON\((.*)\)', roundtrip)
                                  if 'self-hosted' not in m.group(1))
                self.assertIn('0.18.2', evaluate(expression))
                self.assertEqual('newest' in evaluate(expression), event in ('push', 'merge_group'))
