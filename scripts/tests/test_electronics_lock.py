"""Exercise packaging with synthetic module archives; no network or CAD software."""
import importlib.util
import io
import hashlib
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import zipfile

SPEC = importlib.util.spec_from_file_location('electronics', Path(__file__).parents[1] / 'electronics-lock.py')
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)


class ElectronicsLockTests(unittest.TestCase):
    def fetch(self, checksum=None, license=True, mismatch=False):
        data = io.BytesIO()
        with zipfile.ZipFile(data, 'w') as archive:
            archive.writestr('module/dutchman-electronics.exe', b'synthetic executable')
            if license:
                archive.writestr('module/LICENSE', b'synthetic license')
            archive.writestr('module/AUTHOR-font.txt', b'synthetic author')
            archive.writestr('module/README.md', b'synthetic text')
        data = data.getvalue()
        checksum = checksum or hashlib.sha256(data).hexdigest()
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            lock = root / 'lock'
            lock.write_text('[targets.windows]\nasset="test.zip"\nurl="https://example.test/test.zip"\nsha256="' + checksum + '"\n')
            with patch.object(MODULE, 'LOCK', lock), patch.object(MODULE, 'download', return_value=b'wrong' if mismatch else data), patch('sys.argv', ['script', 'fetch', 'windows', str(root / 'out')]):
                MODULE.main()
            self.assertEqual((root / 'out/dutchman-electronics.exe').read_bytes(), b'synthetic executable')
            notices = sorted(path.name for path in (root / 'out/THIRD-PARTY/dutchman-electronics/module').iterdir())
            self.assertEqual(notices, ['AUTHOR-font.txt', 'LICENSE'])

    def test_stages_program_and_license(self):
        self.fetch()

    def test_placeholder_fails_before_download(self):
        with self.assertRaisesRegex(ValueError, 'checksum is missing'):
            self.fetch(checksum='PLACEHOLDER')

    def test_mismatch_fails(self):
        with self.assertRaisesRegex(ValueError, 'differs'):
            self.fetch(mismatch=True)

    def test_missing_license_fails(self):
        with self.assertRaisesRegex(ValueError, 'license/notice'):
            self.fetch(license=False)

    def update(self, version):
        with tempfile.TemporaryDirectory() as folder:
            lock = Path(folder) / 'lock'
            lock.write_text('[targets.x86_64-pc-windows-msvc]\nasset="a"\nurl="u"\nsha256="s"\n')
            checksum = ('ab' * 32 + '  file\n').encode()
            with patch.object(MODULE, 'LOCK', lock), patch.object(MODULE, 'download', return_value=checksum), \
                    patch('sys.argv', ['script', 'update', version]):
                MODULE.main()
            return lock.read_text()

    def test_update_accepts_a_release_candidate(self):
        text = self.update('0.2.0-rc.2')
        self.assertIn('version = "0.2.0-rc.2"', text)
        self.assertIn('/v0.2.0-rc.2/dutchman-electronics-0.2.0-rc.2-x86_64-pc-windows-msvc.zip', text)

    def test_update_refuses_other_versions(self):
        for version in ('0.2', '0.2.0-beta', 'v0.2.0', '0.2.0-rc.'):
            with self.assertRaisesRegex(ValueError, 'three-part'):
                self.update(version)


class LockReaderWithoutTomllibTests(unittest.TestCase):
    """The fallback reader used on Python before 3.11 reads the real lock like tomllib."""

    def test_fallback_matches_tomllib_on_the_real_lock(self):
        text = (Path(__file__).parents[2] / 'packaging/electronics.lock').read_text()
        with patch.object(MODULE, 'tomllib', None):
            fallback = MODULE.load_lock(text)
        try:
            import tomllib
        except ModuleNotFoundError:
            self.skipTest('tomllib needs Python 3.11')
        self.assertEqual(fallback, tomllib.loads(text))

    def test_fallback_refuses_other_syntax(self):
        with patch.object(MODULE, 'tomllib', None), self.assertRaisesRegex(ValueError, 'line 1'):
            MODULE.load_lock('version = 3\n')
