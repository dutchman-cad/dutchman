"""Run saved designs through both runtime files on the fake API.

Point DUTCHMAN_DESIGNS at a folder of public or synthetic .sc files to run it.
"""
import glob
import json
import os
import tempfile
import unittest
import zipfile

from test_behavior import MORE
from test_core import fake_adsk, load

DESIGNS = os.environ.get('DUTCHMAN_DESIGNS')


def rows_and_parameters(path):
    with zipfile.ZipFile(path) as archive:
        document = json.loads(archive.read('document.json'))
    parameters = [{'name': p['name'], 'expression': p.get('expr', ''), 'unit': p.get('unit', 'mm'),
                   'value': None, 'model': bool(p.get('model'))}
                  for p in document.get('params') or []]
    return document['features'], parameters


def run_design(path):
    world, core = load()
    with open(MORE, encoding='utf-8') as stream:
        exec(compile(stream.read(), MORE, 'exec'), core)
    rows, parameters = rows_and_parameters(path)
    data = {'name': os.path.basename(path), 'rows': rows, 'parameters': parameters, 'stop': None}
    with tempfile.TemporaryDirectory() as folder:
        out = os.path.join(folder, 'result.json')
        core['run_rebuild']({'result_path': out}, data, None, None)
        with open(out, encoding='utf-8') as stream:
            return json.load(stream)


@unittest.skipUnless(DESIGNS, 'set DUTCHMAN_DESIGNS to a folder of saved designs')
class Designs(unittest.TestCase):
    def test_every_design_runs_to_its_end_or_a_plain_refusal(self):
        paths = sorted(glob.glob(os.path.join(DESIGNS, '*.sc')))
        self.assertTrue(paths)
        for path in paths:
            with self.subTest(os.path.basename(path)):
                result = run_design(path)
                self.assertNotIn('error', result, result.get('error'))
                stopped = result['stopped']
                # A missing fake method or a mistake in the script shows as an exception name.
                if stopped:
                    self.assertNotRegex(stopped['why'], r'^\w*(Error|Exception): ')


if __name__ == '__main__':
    unittest.main()
