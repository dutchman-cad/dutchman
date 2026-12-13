import importlib.util
from pathlib import Path
import unittest
import sys

MODULE_PATH = Path(__file__).resolve().parents[2] / 'scripts/profile-comparison.py'
spec = importlib.util.spec_from_file_location('profile_comparison', MODULE_PATH)
module = importlib.util.module_from_spec(spec)
previous_bytecode = sys.dont_write_bytecode
sys.dont_write_bytecode = True
try:
    spec.loader.exec_module(module)
finally:
    sys.dont_write_bytecode = previous_bytecode


class ProfileComparisonTests(unittest.TestCase):
    def test_two_regressions_are_located_without_names_or_identities(self):
        def report(statuses):
            return {'history': {'features': [
                {'source_id': 'synthetic-private-id-' + str(i), 'name': 'private name',
                 'ordinal': i, 'kind': kind, 'status': status}
                for i, (kind, status) in enumerate(statuses)]}}
        before = report([('sketch', 'mapped'), ('revolve', 'mapped'), ('extrude', 'mapped')])
        after = report([('sketch', 'mapped'), ('revolve', 'blocked'), ('extrude', 'blocked')])
        result = module.compare(before, after)
        self.assertEqual([row['old_slot'] for row in result['lost']], [1, 2])
        self.assertNotIn('private', str(result))
        self.assertEqual(result['unmatched_before'], 0)

    def test_ambiguous_and_missing_identities_are_not_matched_by_position(self):
        row = {'source_id': 'same', 'kind': 'extrude', 'status': 'mapped'}
        result = module.compare({'history': {'features': [row, row]}},
                                {'history': {'features': [dict(row, status='blocked')]}})
        self.assertEqual(result['ambiguous_keys'], 1)
        self.assertEqual(result['lost'], [])
        anonymous = {'kind': 'revolve', 'status': 'mapped'}
        result = module.compare({'history': {'features': [anonymous]}},
                                {'history': {'features': [dict(anonymous, status='blocked')]}})
        self.assertEqual(result['unmatched_before'], 1)
        self.assertEqual(result['unmatched_after'], 1)


if __name__ == '__main__':
    unittest.main()
