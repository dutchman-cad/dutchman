"""Keep the translations of the converter's notes in step with the code in the CI checks."""
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

SPEC = importlib.util.spec_from_file_location(
    'note_text', Path(__file__).resolve().parents[1] / 'check-note-text.py'
)
check = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(check)


class NoteTextTests(unittest.TestCase):
    def test_every_entry_fits_the_code(self):
        self.assertEqual(check.audit(), [])

    def tree(self, root, source, english, translation, status='draft'):
        notes = root / 'crates/dutchman-core/notes'
        notes.mkdir(parents=True)
        (root / 'Cargo.toml').write_text('', encoding='utf-8')
        (root / 'a.rs').write_text(source, encoding='utf-8')
        files = {
            'en.json': {'a': {'text': english, 'file': 'a.rs'}},
            'de.json': {'a': {'source': 'Lost {count} faces.', 'text': translation}},
            'languages.json': {'de': {'status': status}},
        }
        for name, data in files.items():
            (notes / name).write_text(json.dumps(data), encoding='utf-8')

    def audit(self, source, english, translation='{count} Flächen fehlen.', status='draft'):
        with tempfile.TemporaryDirectory() as folder:
            self.tree(Path(folder), source, english, translation, status)
            return check.audit(Path(folder))

    def test_a_reworded_note_fails(self):
        english = 'Lost {count} faces.'
        self.assertEqual(self.audit('let a = format!("Lost {n} \\\n     faces.");', english), [])
        for source in ('format!("Lost {n} faces entirely.")',
                       '// "Lost {n} faces."',
                       '#[cfg(test)]\nmod tests { const A: &str = "Lost {n} faces."; }'):
            self.assertIn('no longer writes', self.audit(source, english)[0])

    def test_a_stale_text_fails_when_the_anchor_is_current(self):
        source = 'format!("{n} faces were dropped{why}", why = " by the reader")'
        for text, fits in (('{count} faces were dropped by the reader', True),
                           ('{count} faces were lost by the reader', False),
                           ('{count} faces were dropped by the writer', False)):
            with tempfile.TemporaryDirectory() as folder:
                root = Path(folder)
                self.tree(root, source, text, '{count}')
                entry = {'text': text, 'file': 'a.rs', 'anchor': '{} faces were dropped{why}'}
                (root / 'crates/dutchman-core/notes/en.json').write_text(
                    json.dumps({'a': entry}), encoding='utf-8')
                self.assertEqual(not check.audit(root), fits, text)

    def test_a_missing_cadmpeg_checkout_is_said_and_can_be_required(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            self.tree(root, '', 'Lost {count} faces.', '{count}')
            (root / 'crates/dutchman-core/notes/en.json').write_text(
                json.dumps({'a': {'text': 'Lost {count} faces.', 'cadmpeg': 'x.rs'}}),
                encoding='utf-8')
            notes = []
            self.assertEqual(check.audit(root, notes), [])
            self.assertIn('NOT CHECKED', notes[0])
            self.assertIn('NOT CHECKED', check.audit(root, require_cadmpeg=True)[0])

    def test_a_stale_translation_fails_only_for_a_reviewed_language(self):
        source = 'format!("Dropped {n} faces.")'
        self.assertEqual(self.audit(source, 'Dropped {count} faces.'), [])
        self.assertIn('older English',
                      self.audit(source, 'Dropped {count} faces.', status='reviewed')[0])

    def test_placeholders_must_match(self):
        failures = self.audit('"Lost {n} faces."', 'Lost {count} faces.', 'Flächen fehlen.')
        self.assertIn('placeholders', failures[0])


if __name__ == '__main__':
    unittest.main()
