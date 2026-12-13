"""Check native-only aggregation without running the conversion job."""
import ast
import collections
import pathlib
import re
import unittest


class NativeCounts(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        path = pathlib.Path(__file__).resolve().parents[2] / 'lanejob/planes.sh'
        source = path.read_text().split("<<'PY' > .lane/out/planes.counts.txt\n", 1)[1].rsplit('\nPY', 1)[0]
        tree = ast.parse(source)
        function = next(node for node in tree.body
                        if isinstance(node, ast.FunctionDef) and node.name == 'record_native_kind')
        namespace = {'re': re}
        exec(compile(ast.Module(body=[function], type_ignores=[]), str(path), 'exec'), namespace)
        cls.record = staticmethod(namespace['record_native_kind'])

    def test_whole_ascii_identifiers_and_unknowns_are_counted(self):
        counts = collections.Counter()
        for value in ['SyntheticType', 'SyntheticType', '', 'Type7', 'Type Name', 'Type-name', 'Type_name', 'Ünicode', None]:
            self.record({'native_kind': value}, counts)
        self.record({}, counts)
        self.assertEqual(counts, {'SyntheticType': 2, 'other': 8})

    def test_supplement_does_not_mutate_the_structure_row(self):
        for kind in ['block_instance', 'sweep']:
            row = {'operation': kind, 'reason': 'synthetic reason'}
            before = dict(row)
            self.record(row, collections.Counter())
            self.assertEqual(row, before)


if __name__ == '__main__':
    unittest.main()
