"""Synthetic source and catalogs for the German UI guard."""
import importlib.util
from pathlib import Path
import unittest

SPEC = importlib.util.spec_from_file_location(
    'check_german_ui', Path(__file__).resolve().parents[1] / 'check-german-ui.py')
CHECK = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(CHECK)


class GermanUiTests(unittest.TestCase):
    def test_multiline_nested_and_formatted_labels(self):
        source = '''ui.button(
            "Open");
        ui.label(RichText::new("Ready"));
        ui.label(format!("Done: {count}"));
        ui.checkbox(&mut enabled, r#"Keep files"#);'''
        self.assertEqual([token for _, token in CHECK.ui_literals(source)],
                         ['"Open"', '"Ready"', '"Done: {count}"', 'r#"Keep files"#'])

    def test_catalog_calls_comments_tests_and_protocol_values(self):
        source = '''// ui.button("Comment");
        /* ui.button("Block"); */
        let protocol = "application/json";
        ui.label(i18n::text(locale, Text::Ready));
        ui.label(crate::i18n::board_text("Circuit boards"));
        ui.label("·");
        #[cfg(test)] mod tests { ui.button("Synthetic"); }'''
        self.assertEqual(CHECK.ui_literals(source), [])

    def test_nested_comments_and_comment_markers_inside_strings(self):
        source = '\n'.join([
            '/* outer /* nested */ ui.button("Hidden"); */',
            'ui.button("https://example.test");',
            'ui.button(/* i18n::text */ "Visible");',
        ])
        self.assertEqual(CHECK.ui_literals(source),
                         [(2, '"https://example.test"'), (3, '"Visible"')])

    def test_repeated_literals_are_separate_violations(self):
        self.assertEqual(len(CHECK.ui_literals('ui.button("Open"); ui.button("Open");')), 2)

    def test_catalog_requires_current_nonempty_german_and_placeholders(self):
        english = {'ready': 'Ready {count}'}
        good = {'ready': {'source': 'Ready {count}', 'text': 'Bereit {count}'}}
        self.assertEqual(CHECK.catalog_issues(english, good, {}), [])
        for german, pending in [({}, {}), (good, english),
                                ({'ready': {'source': 'Old', 'text': 'Alt'}}, {}),
                                ({'ready': {'source': 'Ready {count}', 'text': ' '}}, {}),
                                ({'ready': {'source': 'Ready {count}', 'text': 'Bereit'}}, {})]:
            self.assertTrue(CHECK.catalog_issues(english, german, pending))

    def test_orphaned_entries_are_reported(self):
        self.assertTrue(CHECK.catalog_issues({}, {}, {'removed': 'Removed'}))


if __name__ == '__main__':
    unittest.main()
