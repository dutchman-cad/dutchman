#!/usr/bin/env python3
"""Select additional pull request coverage for platform and writer compatibility changes."""
import argparse
from bisect import bisect_right
import difflib
from collections import Counter
import importlib.util
from pathlib import Path, PurePosixPath
import re
import subprocess
import tomllib

ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location('version_gates', ROOT / 'scripts/check-version-gates.py')
gates = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(gates)
SPEC = importlib.util.spec_from_file_location('test_accept', ROOT / 'scripts/check-test-accept.py')
tests = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(tests)
PLATFORM = re.compile(
    r'\bcfg(?:_attr)?\s*\([^;]*(?:target_os|target_family|windows|unix)\b'
    r'|\b(?:std|tokio|async_std)\s*::\s*(?:(?:fs|path|process)\b|\{[^}]*\b(?:fs|path|process)\b)'
    r'|\b(?:Command|Path|PathBuf|File|OpenOptions)\s*::'
    r'|\.(?:join|canonicalize|read_dir|metadata|symlink_metadata|spawn|current_dir|file_name|extension|parent|to_str|to_string_lossy)\s*\('
    r'|\b(?:fs|path|process|rustix|winapi|windows_sys)\s*::')
MODULES = re.compile(r'^crates/dutchman/src/(?:onshape(?:/|\.rs$)|share_|report_send(?:/|\.rs$)|platform(?:/|\.rs$))')


def changed_lines(before, after):
    matcher = difflib.SequenceMatcher(None, before.splitlines(), after.splitlines(), autojunk=False)
    return [line for tag, a, b, c, d in matcher.get_opcodes() if tag != 'equal'
            for line in matcher.a[a:b] + matcher.b[c:d]]


def windows_required(path, before, after):
    name = PurePosixPath(path)
    changed = '\n'.join(changed_lines(before, after))
    if not changed:
        return False
    if path.startswith(('assets/windows/', 'packaging/windows/')) or name.suffix in ('.wxs', '.wxi', '.wixproj'):
        return True
    if name.name == 'Cargo.toml':
        try:
            old, new = (tomllib.loads(text).get('target', {}) for text in (before, after))
            return old != new
        except tomllib.TOMLDecodeError:
            return True
    if name.name == 'Cargo.lock':
        try:
            def packages(text):
                return {p['name']: p for p in tomllib.loads(text).get('package', [])
                        if re.search(r'windows|winapi|win32|wasi|rustix|libc|linux|macos|darwin', p['name'])}
            return packages(before) != packages(after)
        except (tomllib.TOMLDecodeError, KeyError):
            return True
    if name.suffix != '.rs':
        return False
    if MODULES.match(path):
        return True
    # Test-only edits do not select Windows. Native platform changes within a test
    # still receive coverage when their changed lines match the same rule.
    if PLATFORM.search(changed):
        return True
    # A changed value inside a multiline cfg is also a platform change.
    for source in (before, after):
        for match in re.finditer(r'#\[cfg(?:_attr)?\([\s\S]*?\)\]', source):
            if PLATFORM.search(match.group()) and any(line.strip() and line in match.group() for line in changed.splitlines()):
                return True
    return False

GATE = re.compile(r'\bVersionGate\b|\.\s*(?:supported|minimum)\s*\(|\btarget\b.*(?:[<>]=?|==|!=)|\b(?:NEWEST_SOLIDCRAFT|WINDOW_OLDEST|OLDEST_SOLIDCRAFT)\b')


def changed_tests(before, after):
    revisions = (before.splitlines(), after.splitlines())
    changed = (set(), set())
    for tag, a, b, c, d in difflib.SequenceMatcher(None, *revisions, autojunk=False).get_opcodes():
        if tag != 'equal':
            changed[0].update(range(a, b))
            changed[1].update(range(c, d))
    for source, lines in zip((before, after), changed):
        ts = tests.tokens(source)
        words = [word for word, _ in ts]
        newlines = [m.start() for m in re.finditer('\n', source)]
        for start, end in tests.test_ranges(words):
            # Include the cfg/test attribute itself, even when it spans several lines.
            start = next((i for i in range(start, -1, -1) if words[i] == '#'), start)
            first = bisect_right(newlines, ts[start][1])
            last = bisect_right(newlines, ts[min(end, len(ts)) - 1][1])
            if lines.intersection(range(first, last + 1)):
                return True
    return False


def required(files):
    """files maps each changed path to its before/after text, including deletions."""
    platform = False
    floor = False
    for path, (before, after) in files.items():
        name = PurePosixPath(path)
        platform |= windows_required(path, before, after)
        floor |= path == 'crates/dutchman-solidcraft/tests/history.rs'
    # Use the same inventory as the version policy check, so aliases and capability tables
    # receive coverage too. Compare keys, excluding line numbers and whitespace differences.
    before = {p: texts[0] for p, texts in files.items() if p.startswith('crates/dutchman-solidcraft/src/') and p.endswith('.rs')}
    after = {p: texts[1] for p, texts in files.items() if p in before}
    floor |= Counter(row[0] for row in gates.inventory(before)) != Counter(row[0] for row in gates.inventory(after))
    for path in before:
        # Also cover changes to capability uses and comparison logic whose release numbers
        # live in another module. Tokenization excludes comments and test-only items.
        old = [' '.join(word for word, _ in group) for group in _statements(before[path])]
        new = [' '.join(word for word, _ in group) for group in _statements(after[path])]
        changed = [line[2:] for line in difflib.ndiff(old, new) if line.startswith(('- ', '+ '))]
        floor |= any(GATE.search(line) for line in changed)
    return bool(platform), bool(floor)


def _statements(source):
    statement = []
    for token, line in gates.tokens(source):
        statement.append((token, line))
        if token in ('{', '}', ';'):
            yield statement
            statement = []
    if statement:
        yield statement


def select(base, head="HEAD", labels=()):
    if subprocess.run(['git', 'cat-file', '-e', f'{base}^{{commit}}'], capture_output=True).returncode:
        return True, True
    try:
        paths = subprocess.check_output(['git', 'diff', '--no-renames', '--name-only', '-z', base, head]).split(b'\0')
    except subprocess.CalledProcessError:
        return True, True
    files = {}
    for raw in filter(None, paths):
        path = raw.decode('utf-8', errors='surrogateescape')
        texts = []
        for revision in (base, head):
            result = subprocess.run(['git', 'show', f'{revision}:{path}'], capture_output=True)
            if result.returncode and result.stderr and not any(
                    message in result.stderr for message in (b'does not exist', b'exists on disk, but not in')):
                return True, True
            if result.returncode == 0:
                try:
                    text = result.stdout.decode('utf-8')
                except UnicodeDecodeError:
                    return True, True
            else:
                text = ''
            texts.append(text)
        files[path] = texts
    platform, floor = required(files)
    return platform or "windows" in labels, floor


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--base', required=True)
    parser.add_argument('--windows-label', action='store_true')
    args = parser.parse_args()
    platform, floor = select(args.base, labels=('windows',) if args.windows_label else ())
    print(f'platform={str(platform).lower()}')
    print(f'floor={str(floor).lower()}')
