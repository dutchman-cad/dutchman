"""Keep documented and producer loss codes linkable without changing reports."""
import re
import unittest
from pathlib import Path

from test_loss_code_docs import collect, test_only_modules

ROOT = Path(__file__).resolve().parents[2]
CODE = r'[a-z][a-z0-9-]*/[a-z][a-z0-9_.-]*[a-z0-9]'


def producer_codes():
    codes = set()
    paths = sorted((ROOT / 'crates').glob('*/src/**/*.rs'))
    tests_only = test_only_modules(paths)
    for path in paths:
        if path in tests_only or 'test' in path.stem or 'tests' in path.parts:
            continue
        source = path.read_text().split('#[cfg(test)]')[0]
        codes.update(collect(source))
        # Constants include indirect arguments such as HISTORY_LEFT_OUT.
        codes.update(re.findall(r'const\s+\w+\s*:\s*&str\s*=\s*"(' + CODE + r')"', source))
        # Literal arguments to report producers, including calls spanning lines.
        for call in re.finditer(r'\.push_coded(?:_at)?\s*\(', source):
            start = call.end()
            depth = 1
            quoted = False
            escaped = False
            end = start
            for end in range(start, len(source)):
                char = source[end]
                if escaped:
                    escaped = False
                elif quoted and char == '\\':
                    escaped = True
                elif char == '"':
                    quoted = not quoted
                elif not quoted:
                    if char == '(':
                        depth += 1
                    elif char == ')':
                        depth -= 1
                        if depth == 0:
                            break
            codes.update(re.findall(r'"(' + CODE + r')"', source[start:end]))
    # The shared catalog includes cadmpeg codes forwarded by the readers and writer.
    catalog = (ROOT / 'crates/dutchman-telemetry/src/lib.rs').read_text()
    catalog = catalog.split('pub const LOSS_CODES:')[1].split('];')[0]
    codes.update(re.findall(r'"(' + CODE + r')"', catalog))
    # AppearanceLoss::code uses match arms rather than push_coded.
    report = (ROOT / 'crates/dutchman-core/src/report.rs').read_text()
    codes.update(re.findall(r'"(dutchman/appearance\.[a-z-]+)"', report.split('#[cfg(test)]')[0]))
    # File-path constants are not report codes.
    return {code for code in codes if not code.endswith((".json", ".md", ".rs"))}


def documented_codes(text):
    return {code for code in re.findall(r'`(' + CODE + r')`', text)
            if not code.endswith(('.json', '.md', '.rs'))}


def anchor_for(code):
    return 'loss-' + code.replace('/', '-').replace('.', '-')


class LossCodeAnchors(unittest.TestCase):
    def test_anchor_names_are_stable(self):
        self.assertEqual(anchor_for('history/body-mismatch'), 'loss-history-body-mismatch')
        self.assertEqual(anchor_for('dutchman/appearance.wire'), 'loss-dutchman-appearance-wire')

    def test_documented_codes_exclude_paths_and_open_families(self):
        self.assertEqual(documented_codes(
            '`history/body-mismatch`, `kit/anonymous.json`, `kit/next-steps.md`, '
            '`f3d/…`, `openscad/<construct>`'), {'history/body-mismatch'})

    def test_loss_codes_have_unique_anchors(self):
        reference = (ROOT / 'docs/json.md').read_text()
        codes = producer_codes()
        # Include the OpenSCAD reference, where construct-derived codes are documented.
        for name in ('json.md', 'openscad.md'):
            codes.update(documented_codes((ROOT / 'docs' / name).read_text()))
        self.assertGreater(len(codes), 50, 'loss-code discovery stopped finding producers')
        for code in sorted(codes):
            with self.subTest(code=code):
                anchor = anchor_for(code)
                self.assertEqual(reference.count(f'<a id="{anchor}"></a>'), 1,
                                 f'Add one explicit anchor for {code} in docs/json.md')


if __name__ == '__main__':
    unittest.main()
