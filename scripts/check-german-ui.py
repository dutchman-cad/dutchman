#!/usr/bin/env python3
"""Find desktop UI literals and incomplete German catalog entries.

The full audit is strict. --base REV checks additions against an existing revision,
so CI can protect catalog coverage while older windows are being translated.
This is a source heuristic, not a Rust parser: indirect text needs human review.
"""
import argparse
from collections import Counter
import json
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[1]
GUI = 'crates/dutchman-gui'
# Preserve offsets while hiding comments, strings, and test-only modules. Raw strings
# come first so quotes or comment markers inside them cannot become source tokens.
TOKEN = re.compile(r'r(?P<hash>\#*)".*?"(?P=hash)|"(?:\\.|[^"\\])*"|//[^\n]*|/\*', re.S)
SINK = re.compile(r'(?:\.\s*(?:label|button|heading|small|weak|strong|checkbox|radio_value|selectable_label|on_hover_text|hint_text|set_title|selected_text)|(?:RichText|Button|Window|Label)::new)\s*\(')


def literals(source):
    """Return (offset, token) pairs, ignoring comments and inline test modules."""
    test = re.search(r'#\[cfg\(test\)\]\s*mod\s+\w+\s*\{', source)
    if test:
        source = source[:test.start()]
    found = []
    cleaned = list(source)
    pos = 0
    while match := TOKEN.search(source, pos):
        token = match.group()
        pos = match.end()
        if token == '/*':
            depth = 1
            while depth and pos < len(source):
                nested = re.search(r'/\*|\*/', source[pos:])
                if not nested:
                    pos = len(source)
                    break
                depth += 1 if nested.group() == '/*' else -1
                pos += nested.end()
        elif not token.startswith('//'):
            found.append((match.start(), token))
            continue
        cleaned[match.start():pos] = [c if c == '\n' else ' ' for c in source[match.start():pos]]
    return ''.join(cleaned), found


def ui_literals(source):
    source, strings = literals(source)
    masked = list(source)
    for start, token in strings:
        masked[start:start + len(token)] = ' ' * len(token)
    # Remove comments as well, preserving byte positions.
    for match in re.finditer(r'//[^\n]*|/\*.*?\*/', ''.join(masked), re.S):
        masked[match.start():match.end()] = ' ' * len(match.group())
    code = ''.join(masked)
    results = {}
    for sink in SINK.finditer(code):
        depth = 1
        end = sink.end()
        while end < len(code) and depth:
            depth += (code[end] == '(') - (code[end] == ')')
            end += 1
        for start, token in strings:
            if sink.end() <= start < end:
                prefix = source[sink.end():start]
                # A catalog lookup inside a sink is expected, including board text
                # adapters. The catalog's own tests check those source strings.
                if re.search(r'(?:\bi18n::|\bText::|\b(?:text|format|t|board_text)\s*\()', prefix):
                    continue
                # Empty labels and punctuation have no language.
                if not re.search(r'[^\W\d_]', token.strip('"'), re.UNICODE):
                    continue
                results[start] = token
    return [(source.count('\n', 0, start) + 1, token)
            for start, token in sorted(results.items())]


def catalog_issues(english, german, pending):
    problems = []
    placeholders = lambda value: set(re.findall(r'\{([^{}]+)\}', value))
    for key, source in english.items():
        entry = german.get(key)
        if not isinstance(entry, dict) or key in pending:
            problems.append(f'{key}: add a German translation')
        elif entry.get('source') != source:
            problems.append(f'{key}: update the German translation for the current English')
        elif not isinstance(entry.get('text'), str) or not entry['text'].strip():
            problems.append(f'{key}: German text is empty')
        elif placeholders(entry['text']) != placeholders(source):
            problems.append(f'{key}: keep the English placeholders in German')
    for key in (german.keys() | pending.keys()) - english.keys():
        problems.append(f'{key}: remove the entry missing from English')
    return problems


def read_revision(base, path):
    result = subprocess.run(['git', 'show', f'{base}:{path}'], cwd=ROOT,
                            capture_output=True, text=True, check=False)
    return result.stdout if result.returncode == 0 else ''


def audit(read, paths):
    issues = []
    for path in paths:
        if path.endswith('/tests.rs') or '/tests/' in path:
            continue
        for line, token in ui_literals(read(path)):
            issues.append((f'{path}: {token}', f'{path}:{line}: move {token} into i18n::Text and add German text'))
    catalogs = [json.loads(read(f'{GUI}/locales/{name}.json') or '{}')
                for name in ('en', 'de', 'de.pending')]
    issues.extend((problem, f'{GUI}/locales/de.json: {problem}')
                  for problem in catalog_issues(*catalogs))
    return issues


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--base', help='report new violations relative to this Git revision')
    args = parser.parse_args()
    paths = sorted(str(path.relative_to(ROOT)) for path in (ROOT / GUI / 'src').rglob('*.rs'))
    previous = Counter()
    if args.base:
        subprocess.run(['git', 'rev-parse', '--verify', f'{args.base}^{{commit}}'],
                       cwd=ROOT, check=True, stdout=subprocess.DEVNULL)
        previous.update(key for key, _ in audit(lambda path: read_revision(args.base, path), paths))
    problems = []
    for key, message in audit(lambda path: (ROOT / path).read_text(), paths):
        if previous[key]:
            previous[key] -= 1
        else:
            problems.append(message)
    for message in problems:
        print(message)
    print(f'German UI check: {len(problems)} violation(s)' + (' added' if args.base else ''))
    return bool(problems)


if __name__ == '__main__':
    raise SystemExit(main())
