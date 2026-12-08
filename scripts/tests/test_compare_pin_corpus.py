"""Synthetic corpus regression records; no design files are used."""
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

SPEC = importlib.util.spec_from_file_location('pin_corpus', Path(__file__).resolve().parents[1] / 'compare-pin-corpus.py')
CORPUS = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(CORPUS)


class CompareTests(unittest.TestCase):
    def compare(self, old=5, new=4, timeout=False, body=''):
        # Exercise the JSONL reader as well as comparison.
        with tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parents[2] / '.lane') as tmp:
            paths = [Path(tmp) / name for name in ('before.jsonl', 'after.jsonl')]
            for path, rebuilt, timed_out in zip(paths, (old, new), (False, timeout)):
                path.write_text(json.dumps(dict(file='part.f3d', rebuilt=rebuilt, total=6, timed_out=timed_out, verified=False)) + '\n')
            return CORPUS.compare(CORPUS.load([paths[0]]), CORPUS.load([paths[1]]), body)[0]

    def test_loss_fails(self):
        self.assertEqual(self.compare(), ['part.f3d'])

    def test_gain_passes(self):
        self.assertEqual(self.compare(new=6), [])

    def test_listed_loss_passes(self):
        self.assertEqual(self.compare(body='## Expected changes\n- `part.f3d`: remove unsupported feature'), [])

    def test_new_timeout_fails(self):
        self.assertEqual(self.compare(new=5, timeout=True), ['part.f3d'])

    def test_reason_and_heading_required(self):
        for body in ('- part.f3d: reason', '## Expected changes\n- part.f3d:', '## Expected changes\n## Tests\n- part.f3d: reason'):
            self.assertTrue(self.compare(body=body))

    def test_file_sets_must_match(self):
        with self.assertRaises(ValueError):
            CORPUS.compare({'part': {}}, {}, '')
