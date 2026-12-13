"""Exercise the lane probe's redactor without opening files or invoking a converter."""
import ast
import pathlib
import re
import unittest


class PlaneReasonRedaction(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        script = pathlib.Path(__file__).resolve().parents[2] / 'lanejob/planes.sh'
        source = script.read_text().split("<<'PY' > .lane/out/planes.counts.txt\n", 1)[1].rsplit('\nPY', 1)[0]
        function = next(node for node in ast.parse(source).body
                        if isinstance(node, ast.FunctionDef) and node.name == 'sanitize_reason')
        namespace = {'re': re}
        exec(compile(ast.Module(body=[function], type_ignores=[]), str(script), 'exec'), namespace)
        cls.redact = staticmethod(namespace['sanitize_reason'])

    def test_quotes_and_scalar_values_are_removed(self):
        result = self.redact('feature "private-name": offset -12.5e-3 from `private-id` at .75 and 0xA9', [], pathlib.Path('part.sldprt'))
        self.assertEqual(result, 'feature …: offset N from … at N and N')

    def test_report_names_ids_paths_and_curly_quotes_are_removed(self):
        features = [{'name': 'private-name', 'source_id': 'private-id', 'selected_face_ids': ['private-face']}]
        result = self.redact("private-name private-id private-face /input/part.sldprt ‘secret’ “other”", features, pathlib.Path('/input/part.sldprt'))
        self.assertEqual(result, '… … … … … …')

    def test_contractions_and_words_containing_short_ids_are_kept(self):
        result = self.redact("its plane's axis isn't perpendicular to its normal", [{'source_id': 'p'}], pathlib.Path('part.sldprt'))
        self.assertEqual(result, "its plane's axis isn't perpendicular to its normal")

    def test_escaped_quotes_and_single_quoted_names_are_removed(self):
        result = self.redact('feature "a\\"b" uses \'secret\' at 17', [], pathlib.Path('part.sldprt'))
        self.assertEqual(result, 'feature … uses … at N')


if __name__ == '__main__':
    unittest.main()
