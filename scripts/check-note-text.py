#!/usr/bin/env python3
"""Check the translations of the converter's notes (crates/dutchman-core/notes).

    python3 scripts/check-note-text.py

Each entry of en.json names the source file that writes its sentence. The check fails when
that file no longer has the sentence, or when the entry's "text" no longer agrees with it, so a
reworded note cannot silently fall back to English: update both "text" and "anchor" (an entry
without an anchor has only "text") to the new wording. It also fails when a translation drops
or renames a placeholder.

A translation made from older English, or not made yet, is listed and is not a failure for a
draft language; the app shows English for it. A reviewed language must translate every entry.

Entries for cadmpeg's notes are checked against the pinned cadmpeg checkout when Cargo has
one on this computer, and listed as unchecked when not. --require-cadmpeg fails instead, for a
CI job that has fetched it.
"""
import difflib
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


def literals(source):
    return [
        unescape(token.group())
        for token in ui.TOKEN.finditer(ui.production_source(source))
        if token.group().startswith(('"', 'r"', 'r#'))
    ]


def pattern(anchor):
    """What a sentence built from `anchor` can read: a placeholder stands for anything, and a
    "(s)" ending takes either number."""
    pieces = PLACEHOLDER.split(anchor)
    out = []
    for piece in pieces:
        piece = re.escape(piece)
        if r'\(s\)' in piece or r'\(es\)' in piece:
            piece = piece.replace(r'\(s\)', 's?').replace(r'\(es\)', '(?:es)?')
            piece = re.sub(r'(?<![a-z])(?:were|was)(?![a-z])', '(?:were|was)', piece)
            piece = re.sub(r'(?<![a-z])(?:are|is)(?![a-z])', '(?:are|is)', piece)
        out.append(piece)
    return '(.*?)'.join(out)


def agrees(text, anchor, written):
    """Whether every word of `text` is in the anchor or in a string of the source. A number is
    no word: the code fills it in."""
    anchor = anchor.strip()

    def known(fragment):
        return any(fragment in literal for literal in written)

    def built(fragment, strings=3):
        """In one string, or a few joined, as `edges`, `of`, and `the part` are."""
        words = fragment.split(' ')
        return fragment.isdigit() or known(fragment) or strings > 1 and any(
            known(' '.join(words[:at])) and built(' '.join(words[at:]), strings - 1)
            for at in range(1, len(words)))

    found = re.search(pattern(anchor), text, re.DOTALL)
    if not found:
        return False
    # The anchor may be one end of the sentence, so end it where the text does.
    if anchor.endswith('}') or not anchor:
        found = re.search(pattern(anchor) + r'\Z', text, re.DOTALL) or found
    outside = [text[:found.start()], *found.groups(), text[found.end():]]
    fragments = (piece.strip(' .,;:()') for part in outside for piece in PLACEHOLDER.split(part))
    return all(built(fragment) for fragment in fragments if fragment)


def cadmpeg_crates(root):
    """The crates folder of the pinned cadmpeg, or None when Cargo has not fetched it."""
    pin = re.search(r'^cadmpeg-ir\s*=.*\brev\s*=\s*"([0-9a-f]+)"',
                    (root / 'Cargo.toml').read_text(encoding='utf-8'), re.MULTILINE)
    if not pin:
        return None
    home = Path(os.environ.get('CARGO_HOME') or Path.home() / '.cargo')
    found = sorted(home.glob(f'git/checkouts/cadmpeg-*/{pin.group(1)[:7]}/crates'))
    return found[0] if found else None


def audit(root=ROOT, notes=None, require_cadmpeg=False):
    notes = [] if notes is None else notes
    failures = []
    catalogs = root / 'crates/dutchman-core/notes'

    def load(name):
        return json.loads((catalogs / name).read_text(encoding='utf-8'))

    english = load('en.json')
    cadmpeg = cadmpeg_crates(root)
    sources = {}

    def written(path):
        if path not in sources:
            sources[path] = literals(path.read_text(encoding='utf-8')) if path.is_file() else []
        return sources[path]

    unchecked = 0
    for key, entry in english.items():
        anchor = entry.get('anchor', entry['text'])
        if 'file' in entry:
            path = root / entry['file']
        elif cadmpeg:
            path = cadmpeg / entry['cadmpeg']
        else:
            unchecked += 1
            continue
        found = written(path)
        has_anchor = shape(anchor) in {shape(literal) for literal in found}
        if has_anchor and agrees(entry['text'], anchor, found):
            continue
        where = entry.get('file') or entry['cadmpeg']
        near = difflib.get_close_matches(anchor, found, n=1, cutoff=0.6)
        problem = (f'"text" no longer agrees with what {where} writes' if has_anchor
                   else f'{where} no longer writes "{anchor}"')
        now = f'; it now writes "{near[0]}"' if near and near[0] != anchor else ''
        failures.append(
            f'en: {key}: {problem}{now}. Update both "text" and "anchor" of this entry in '
            'crates/dutchman-core/notes/en.json')
    if unchecked:
        message = (f'en: {unchecked} cadmpeg entries NOT CHECKED: Cargo has not fetched the pinned '
                   'cadmpeg here (any cargo build or cargo fetch does)')
        (failures if require_cadmpeg else notes).append(message)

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
    failures = audit(notes=notes, require_cadmpeg='--require-cadmpeg' in sys.argv[1:])
    for line in notes + failures:
        print(line)
    if failures:
        return 1
    print('note translation check passed')
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
