#!/usr/bin/env python3
"""Check known release blockers before promoting a release: ignored tests and open issues."""
import argparse
import json
from pathlib import Path
import re
import subprocess
import sys
import tomllib

# Preserve strings and character literals as single tokens, so a quote in '"' opens no string and
# lifetimes stay apart; skip comments, including nested block comments.
LEX = re.compile(r'//[^\n]*|/\*|(?:b|c)?r(?P<h>\#*)".*?"(?P=h)|'
                 r"b?'(?:\\[^\n][^'\n]*|[^\\'\n])'|"
                 r'"(?:\\.|[^"\\])*"|\w+|[^\s]', re.S)
MARKER = re.compile(r'^(\d+\.\d+(?:\.\d+)?)-blocker\s+#([1-9]\d*):\s*(\S[^\n]*)$', re.S)


def tokens(source):
    end = 0
    for match in LEX.finditer(source):
        if match.start() < end:
            continue
        word = match.group()
        if word.startswith('//'):
            continue
        if word == '/*':
            depth, end = 1, match.end()
            while depth:
                marker = re.search(r'/\*|\*/', source[end:])
                if marker is None:
                    break
                depth += 1 if marker.group() == '/*' else -1
                end += marker.end()
            else:
                continue
            return
        yield word, match.start()


def scan(path, source):
    words = list(tokens(source))
    blockers, errors, pending = [], [], []
    i = 0
    while i < len(words):
        word, offset = words[i]
        if word == '#' and i + 1 < len(words) and words[i + 1][0] == '[':
            start, depth = i, 1
            i += 2
            while i < len(words) and depth:
                depth += (words[i][0] == '[') - (words[i][0] == ']')
                i += 1
            attr = words[start:i]
            for j, (value, pos) in enumerate(attr):
                if value != 'ignore' or j + 2 >= len(attr) or attr[j + 1][0] != '=':
                    continue
                literal = attr[j + 2][0]
                if literal.startswith('r') and '"' in literal:
                    reason = literal.split('"', 1)[1].rsplit('"', 1)[0]
                else:
                    try:
                        reason = json.loads(literal)
                    except (ValueError, TypeError):
                        if '-blocker' in literal:
                            line = source.count('\n', 0, pos) + 1
                            errors.append(f'{path}:{line}: write the blocker as one plain line without escapes')
                        continue
                if not isinstance(reason, str) or not re.match(r'^\S*-blocker\b', reason):
                    continue
                line = source.count('\n', 0, pos) + 1
                parsed = MARKER.fullmatch(reason)
                if not parsed:
                    errors.append(f'{path}:{line}: malformed blocker; use 0.7-blocker #1234: reason')
                else:
                    version, issue, explanation = parsed.groups()
                    pending.append(dict(file=path, line=line, version=version,
                                        issue=f'#{issue}', reason=explanation.strip()))
            continue
        if word == 'fn' and i + 1 < len(words):
            for item in pending:
                blockers.append(dict(item, test=words[i + 1][0]))
            pending = []
        elif word in ('{', ';', '}'):
            if pending:
                errors.append(f'{path}: blocker must annotate a test function')
            pending = []
        i += 1
    if pending:
        errors.append(f'{path}: blocker must annotate a test function')
    return blockers, errors


def version_key(version):
    parts = tuple(map(int, version.split('.')))
    return parts + (0,) * (3 - len(parts))


def check(root, tag=None, allow_file=None, open_issues=()):
    tracked = subprocess.check_output(['git', 'ls-files', '-z', '--', '*.rs'], cwd=root).decode().split('\0')
    blockers, errors = [], []
    for name in sorted(filter(None, tracked)):
        found, bad = scan(name, (root / name).read_text())
        blockers.extend(found)
        errors.extend(bad)
    allowed = set()
    # A release tagged on an older branch may not have the file yet: then nothing is allowed.
    if allow_file and allow_file.exists():
        for line, text in enumerate(allow_file.read_text().splitlines(), 1):
            if not text.strip() or text.lstrip().startswith('//'):
                continue
            match = re.fullmatch(r'\s*(#[1-9]\d*):\s*(\S.*)', text)
            if not match:
                errors.append(f'{allow_file}:{line}: use #1234: reason')
            elif match[1] in allowed:
                errors.append(f'{allow_file}:{line}: duplicate issue {match[1]}')
            else:
                allowed.add(match[1])
        known = {b['issue'] for b in blockers} | {f"#{i['number']}" for i in open_issues}
        # Fixed since it was allowed, or it blocks another version. That's no reason to stop a release.
        for issue in sorted(allowed - known):
            print(f'note: {allow_file}: {issue} matches no blocker, so its line can go', file=sys.stderr)
    if tag:
        if re.fullmatch(r'v0\.0\.0-dryrun[\w.-]*', tag):
            version = tomllib.loads((root / 'Cargo.toml').read_text())['workspace']['package']['version']
        elif re.fullmatch(r'v\d+\.\d+\.\d+', tag):
            version = tag[1:]
        else:
            raise ValueError('Use a release tag vX.Y.Z or v0.0.0-dryrun suffix.')
        for b in blockers:
            if version_key(b['version']) <= version_key(version) and b['issue'] not in allowed:
                errors.append(f"{b['file']}:{b['line']}: {b['test']} {b['issue']}: {b['reason']} (blocks {b['version']})")
    for issue in open_issues:
        number = f"#{issue['number']}"
        if number not in allowed:
            errors.append(f"open blocker issue {number}: {issue['title']}")
    return blockers, errors


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--tag')
    parser.add_argument('--allow-file', type=Path)
    parser.add_argument('--open-issues', type=Path,
                        help='JSON from gh issue list --json number,title')
    parser.add_argument('--list', action='store_true')
    parser.add_argument('--json', action='store_true')
    args = parser.parse_args()
    try:
        issues = json.loads(args.open_issues.read_text()) if args.open_issues else ()
        blockers, errors = check(Path.cwd(), args.tag, args.allow_file, issues)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        print(str(error), file=sys.stderr)
        return 1
    if args.json:
        print(json.dumps(blockers, indent=2))
    elif args.list:
        for b in blockers:
            print(f"{b['file']}:{b['line']}: {b['test']} {b['issue']}: {b['version']}-blocker: {b['reason']}")
    for error in errors:
        print(error, file=sys.stderr)
    if args.tag:
        looked = f'{len(blockers)} marked tests and {len(issues)} open issues'
        print(f'{args.tag}: stopped by known regressions ({looked} read).' if errors else
              f'{args.tag}: no known regression stops it ({looked} read).', file=sys.stderr)
    return bool(errors)


if __name__ == '__main__':
    sys.exit(main())
