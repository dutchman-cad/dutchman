"""The parallel updater build must supply exactly the GUI test harness."""
import importlib.util
from pathlib import Path
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location('collect_test', ROOT / 'scripts/collect-release-test.py')
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


class CollectTests(unittest.TestCase):
    def test_selects_test_executable_and_rejects_missing_or_ambiguous(self):
        message = dict(reason='compiler-artifact', target=dict(name='dutchman_gui'),
                       profile=dict(test=True), executable='test.exe')
        with patch.object(module.shutil, 'copyfile') as copy:
            module.collect([dict(reason='build-script-executed'), message], 'out.exe')
            copy.assert_called_once_with('test.exe', 'out.exe')
        for messages in ([], [message, message]):
            with self.assertRaises(ValueError):
                module.collect(messages, 'out.exe')
