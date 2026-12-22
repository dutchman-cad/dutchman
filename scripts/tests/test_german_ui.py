"""Keep desktop catalog coverage and literal widget text in the CI script checks."""
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

SPEC = importlib.util.spec_from_file_location(
    'german_ui', Path(__file__).resolve().parents[1] / 'check-german-ui.py'
)
audit = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(audit)


class GermanUiTests(unittest.TestCase):
    def test_catalogs_and_widget_literals(self):
        self.assertEqual(audit.audit(), [])

    def test_nested_and_multiline_widgets_cannot_bypass_catalogs(self):
        source = '''
        // ui.label("Comment");
        ui.label(RichText::new("English"));
        dialog.set_title(
            "Title"
        );
        ui.checkbox(&mut enabled, "Enabled");
        ui.label(format!("Found {} files", count));
        ui.label(i18n::format(locale, Text::Count, &[("count", count)]));
        ui.label(crate::i18n::current_text(crate::i18n::Text::Translated));
        ui.label(format!("{path}"));
        '''
        self.assertEqual(
            {value for _, value in audit.literals(source).values()},
            {'English', 'Title', 'Enabled', 'Found {} files'},
        )

    def test_raw_literals_and_code_after_test_items_are_checked(self):
        source = '\n'.join([
            '#[cfg(test)] mod tests { fn sample() { ui.label("Test"); } }',
            'fn window() { ui.label(r#"English raw text"#); }',
        ])
        source = audit.production_source(source)
        self.assertEqual(
            {value for _, value in audit.literals(source).values()},
            {'English raw text'},
        )

    def test_drawing_code_cannot_pick_its_own_language(self):
        source = '''
        // Locale::default() in a comment
        let a = Locale::default();
        let b = i18n::text(crate::i18n::Locale::En, Text::Title);
        if locale == Locale::En {}
        if crate::i18n::Locale::En != locale {}
        match locale { Locale::En => 1, _ => 2 }
        let c = i18n::current_locale();
        // A terminal message: English on purpose.
        let d = Locale::En;
        '''
        self.assertEqual(audit.fixed_language(source), [3, 4])

    def test_every_spelling_of_a_fixed_language_is_found(self):
        for source in (
            'let a = <Locale>::default();',
            'let a = <Locale>::En;',
            'use crate::i18n::Locale as L;',
            'use crate::i18n::Locale::En;',
            'let a = Some(Locale::En);',
            'f(window, Locale::En)',
            'Panel { locale: Locale::En }',
            'fn f() -> Locale { Locale::En }',
            'let a = f(Locale::En) || true;',
        ):
            self.assertEqual(audit.fixed_language(source), [1], source)

    def test_reading_the_language_is_not_picking_one(self):
        for source in (
            'if matches!(locale, Locale::En) {}',
            'if matches!(locale, Locale::De | Locale::En) {}',
            'match locale { Locale::En | Locale::De => 1, _ => 2 }',
            'match locale { Some(Locale::En) => 1, _ => 2 }',
            'match locale { (Locale::En, true) if ok => 1, _ => 2 }',
            'if let Some(Locale::En) = locale {}',
            'for locale in [Locale::En, Locale::De] {}',
            'const ALL: &[Locale] = &[Locale::De, Locale::En];',
            'use crate::i18n::{self, Locale};',
        ):
            self.assertEqual(audit.fixed_language(source), [], source)

    def test_keys_need_direct_production_references(self):
        definitions = 'DownloadFile => "ui.audit_0",'
        dead = audit.unreferenced_keys(
            definitions, 'ui.label("Download file"); // Text::DownloadFile')
        self.assertEqual(len(dead), 1)
        self.assertIn('ui.audit_0: Text::DownloadFile has no production call site', dead[0])
        self.assertIn('--drop-removed', dead[0])
        drawn = 'ui.label(i18n::current_text(Text::DownloadFile));'
        self.assertEqual(audit.unreferenced_keys(definitions, drawn), [])
        stale_allowance = audit.unreferenced_keys(definitions, drawn, {'ui.audit_0'})
        self.assertEqual(len(stale_allowance), 1)
        self.assertIn('drop it from KNOWN_UNUSED', stale_allowance[0])

    def test_test_only_variants_and_arms_do_not_hide_the_code_after_them(self):
        source = """
        enum Locale { En, #[cfg(test)] Pending, }
        fn draw(locale: Locale) {
            match locale {
                #[cfg(test)]
                Locale::Pending => {}
                Locale::En => show(Text::Kept),
            }
        }
        """
        self.assertIn('Text::Kept', audit.production_source(source))
        self.assertNotIn('Pending => {}', audit.production_source(source))

    def catalogs(self, directory, status, done, pending=None):
        root = Path(directory)
        files = [
            ('en.json', {'a.one': 'One {n}', 'a.two': 'Two'}),
            ('languages.json', {'xx': {'status': status}}),
            ('xx.json', done),
        ]
        if pending is not None:
            files.append(('xx.pending.json', pending))
        for name, value in files:
            (root / name).write_text(json.dumps(value))
        return root

    DEFINITIONS = 'One => "a.one" [n],\nTwo => "a.two",\n'
    DROP = 'run python3 scripts/check-german-ui.py --drop-removed'

    def test_a_reviewed_language_must_be_complete_and_current(self):
        with tempfile.TemporaryDirectory() as directory:
            root = self.catalogs(directory, 'reviewed', {
                'a.one': {'source': 'Old one', 'text': 'Uno'},
                'a.old': {'source': 'Old', 'text': 'Viejo'},
            }, {})
            notes = []
            self.assertEqual(audit.catalog_failures(root, self.DEFINITIONS, notes), [
                f'xx: a.old: not in en.json; {self.DROP}',
                'xx: a.one: stale; translate the new English in xx.json and copy it into "source"',
                'xx: a.two: missing translation; add it to xx.json with its English as "source"',
            ])
            self.assertEqual(notes, [])

    def test_a_draft_lists_what_it_has_yet_to_translate_without_failing(self):
        with tempfile.TemporaryDirectory() as directory:
            # The stale text has other placeholders: only current entries are compared.
            root = self.catalogs(directory, 'draft', {
                'a.one': {'source': 'Old one', 'text': 'Uno'},
            })
            notes = []
            self.assertEqual(audit.catalog_failures(root, self.DEFINITIONS, notes), [])
            self.assertEqual(notes, [
                'xx: a.one: translated from older English',
                'xx: a.two: not translated yet',
            ])

    def test_a_draft_still_fails_on_unknown_empty_and_mismatched_texts(self):
        with tempfile.TemporaryDirectory() as directory:
            root = self.catalogs(directory, 'draft', {
                'a.one': {'source': 'One {n}', 'text': 'Uno'},
                'a.two': {'source': 'Older two', 'text': ' '},
                'a.old': {'source': 'Old', 'text': 'Viejo'},
            })
            self.assertEqual(audit.catalog_failures(root, self.DEFINITIONS), [
                f'xx: a.old: not in en.json; {self.DROP}',
                'xx: a.one: placeholders differ from the English; keep every {name} of it in '
                'xx.json',
                'xx: a.two: empty translation; write one in xx.json',
            ])

    def test_dropping_removed_ids_keeps_stale_translations(self):
        with tempfile.TemporaryDirectory() as directory:
            stale = {'source': 'Old one', 'text': 'Uno'}
            root = self.catalogs(directory, 'draft', {
                'a.one': stale,
                'a.old': {'source': 'Old', 'text': 'Viejo'},
            })
            audit.drop_removed(root)
            self.assertEqual(json.loads((root / 'xx.json').read_text()), {'a.one': stale})
            self.assertEqual(audit.catalog_failures(root, self.DEFINITIONS), [])
