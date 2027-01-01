"""Keep tests independent of directories available only in local worktrees."""
from pathlib import Path
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
LOCAL_DIRECTORY = b'.' + b'lane'


def local_directory_references(root):
    """Return file and line locations of local-worktree directory references."""
    directories = [root / 'scripts/tests', *sorted(root.glob('crates/*/tests'))]
    references = []
    for directory in directories:
        for path in sorted(directory.rglob('*')):
            if not path.is_file() or '__pycache__' in path.parts:
                continue
            for number, line in enumerate(path.read_bytes().splitlines(), 1):
                if LOCAL_DIRECTORY in line:
                    references.append(f'{path.relative_to(root)}:{number}')
    return sorted(references)


class TestTemporaryPaths(unittest.TestCase):
    def test_repository_tests_use_portable_paths(self):
        self.assertEqual(
            local_directory_references(ROOT), [],
            'Use the system temporary directory (tempfile.TemporaryDirectory in '
            'Python or tempfile::tempdir in Rust) instead of a local worktree directory.',
        )

    def test_scan_covers_nested_script_and_crate_tests(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            paths = (
                'scripts/tests/test_example.py',
                'scripts/tests/support/example.py',
                'crates/example/tests/example.rs',
                'crates/example/tests/support/example.rs',
            )
            for name in paths:
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(b'first line\n' + LOCAL_DIRECTORY + b'/tmp\n')
            self.assertEqual(local_directory_references(root),
                             sorted(f'{name}:2' for name in paths))

    def test_system_temporary_paths_and_unrelated_files_are_allowed(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            path = root / 'scripts/tests/test_example.py'
            path.parent.mkdir(parents=True)
            path.write_text('with tempfile.TemporaryDirectory() as folder:\n    pass\n')
            (root / 'notes.txt').write_bytes(LOCAL_DIRECTORY)
            cache = path.parent / '__pycache__'
            cache.mkdir()
            (cache / 'example.pyc').write_bytes(LOCAL_DIRECTORY)
            self.assertEqual(local_directory_references(root), [])

    def test_missing_test_directories_are_allowed(self):
        with tempfile.TemporaryDirectory() as folder:
            self.assertEqual(local_directory_references(Path(folder)), [])
