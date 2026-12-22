#!/usr/bin/env python3
"""Check the translations of the converter's notes (crates/dutchman-core/notes).

    python3 scripts/check-note-text.py

Each entry of en.json names the source file that writes its sentence. The check fails when
that file no longer has the sentence, so a reworded note cannot silently fall back to English:
update the entry's "text" (and its "anchor", where it has one) to the new wording. It also
fails when a translation drops or renames a placeholder.

A translation made from older English, or not made yet, is listed and is not a failure for a
draft language; the app shows English for it. A reviewed language must translate every entry.

Entries for cadmpeg's notes are checked against the pinned cadmpeg checkout when Cargo has
one on this computer, and listed as unchecked when not.
"""
import importlib.util
import json
import os
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location('german_ui', ROOT / 'scripts/check-german-ui.py')
ui = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(ui)

ESCAPE = re.compile(r'\\(?:\r?\n\s*|u\{([0-9a-fA-F]+)\}|(.))', re.DOTALL)
PLACEHOLDER = re.compile(r'\{[^{}"]*\}')


def unescape(literal):
    def replace(match):
        if match.group(1):
            return chr(int(match.group(1), 16))
        if match.group(2) is None:
            return ''
        return {'n': '\n', 't': '\t', 'r': '\r', '0': '\0'}.get(match.group(2), match.group(2))

    if literal.startswith('r'):
        return literal[literal.index('"') + 1:literal.rindex('"')]
    return ESCAPE.sub(replace, literal[1:-1])


def shape(sentence):
    """The sentence with every placeholder made the same, so names do not matter."""
    return PLACEHOLDER.sub('\0', sentence)


def rust_shapes(source):
    return {
        shape(unescape(token.group()))
        for token in ui.TOKEN.finditer(ui.production_source(source))
        if token.group().startswith(('"', 'r"', 'r#'))
    }


def cadmpeg_crates(root):
    """The crates folder of the pinned cadmpeg, or None when Cargo has not fetched it."""
    pin = re.search(r'^cadmpeg-ir\s*=.*\brev\s*=\s*"([0-9a-f]+)"',
                    (root / 'Cargo.toml').read_text(encoding='utf-8'), re.MULTILINE)
    if not pin:
        return None
    home = Path(os.environ.get('CARGO_HOME') or Path.home() / '.cargo')
    found = sorted(home.glob(f'git/checkouts/cadmpeg-*/{pin.group(1)[:7]}/crates'))
    return found[0] if found else None


def audit(root=ROOT, notes=None):
    notes = [] if notes is None else notes
    failures = []
    catalogs = root / 'crates/dutchman-core/notes'

    def load(name):
        return json.loads((catalogs / name).read_text(encoding='utf-8'))

    english = load('en.json')
    cadmpeg = cadmpeg_crates(root)
    shapes = {}

    def has(path, sentence):
        if path not in shapes:
            shapes[path] = rust_shapes(path.read_text(encoding='utf-8')) if path.is_file() else set()
        return shape(sentence) in shapes[path]

    unchecked = 0
    for key, entry in english.items():
        sentence = entry.get('anchor', entry['text'])
        if 'file' in entry:
            path = root / entry['file']
        elif cadmpeg:
            path = cadmpeg / entry['cadmpeg']
        else:
            unchecked += 1
            continue
        if not has(path, sentence):
            where = entry.get('file') or entry['cadmpeg']
            failures.append(
                f'en: {key}: {where} no longer writes "{sentence}"; bring the entry in '
                'crates/dutchman-core/notes/en.json up to date with the new wording')
    if unchecked:
        notes.append(f'en: {unchecked} cadmpeg entries unchecked: no pinned cadmpeg checkout')

    for tag, language in load('languages.json').items():
        translations = load(f'{tag}.json')
        for key in sorted(set(translations) - set(english)):
            failures.append(f'{tag}: {key}: en.json has no such entry')
        for key, entry in english.items():
            translation = translations.get(key)
            if translation is None or translation.get('source') != entry['text']:
                problem = 'not translated' if translation is None else 'translated from older English'
                (failures if language['status'] == 'reviewed' else notes).append(
                    f'{tag}: {key}: {problem}')
                continue
            text = translation.get('text', '')
            if not text.strip():
                failures.append(f'{tag}: {key}: empty translation')
            elif sorted(PLACEHOLDER.findall(text)) != sorted(PLACEHOLDER.findall(entry['text'])):
                failures.append(f'{tag}: {key}: placeholders differ from the English')
    return failures


def main():
    notes = []
    failures = audit(notes=notes)
    for line in notes + failures:
        print(line)
    if failures:
        return 1
    print('note translation check passed')
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
