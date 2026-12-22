"""Check the desktop app's catalogs in every language and static text passed to UI widgets.

    python3 scripts/check-german-ui.py                  # check
    python3 scripts/check-german-ui.py --drop-removed   # delete translations of ids that
                                                        # en.json no longer has

A reviewed language must translate every text from the current English. A draft language may
miss texts or keep ones made from older English: they are listed, not failures, and the app
shows English for them.
"""
import json
import re
import sys
from pathlib import Path
# Tokenize comments and strings before looking for calls; punctuation in either cannot alter nesting.
TOKEN=re.compile(r"""//[^\n]*|/\*[\s\S]*?\*/|r"[^"]*"|r(#+)"[\s\S]*?"\1|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])'|[A-Za-z_][A-Za-z_0-9]*|\S""", re.DOTALL)
METHODS=set('label button heading small_button selected_text small weak strong monospace colored_label checkbox radio_value selectable_value selectable_label on_hover_text on_disabled_hover_text hint_text set_title link hyperlink hyperlink_to menu_button collapsing toggle_value'.split())
CONSTRUCTORS=set('Window Button Label RichText Link Checkbox RadioButton CollapsingHeader'.split())
def rust_string(token):
    if token.startswith('r'):
        first, last = token.index('"'), token.rindex('"')
        return token[first + 1:last]
    return json.loads(re.sub(r"\\\n\s*", "", token), strict=False)


def literals(s):
    ts=[m for m in TOKEN.finditer(s) if not m.group().startswith(('//','/*'))]
    found={}
    for i,t in enumerate(ts):
        name=t.group()
        widget=(i and ts[i-1].group()=='.' and name in METHODS) or name in {'section_label', 'header_button', 'text_with_links'} or (name=='new' and i>=3 and ts[i-3].group() in CONSTRUCTORS)
        if not widget or i+1>=len(ts) or ts[i+1].group()!='(':continue
        depth=0
        for j in range(i+1,len(ts)):
            v=ts[j].group()
            if v=='(':depth+=1
            if v==')':
                depth-=1
                if not depth:break
            if (v.startswith('"') or re.match(r'r#*"', v)) and re.search('[A-Za-z]',v):
                # Catalog placeholders and source literals inside translation calls already have coverage.
                stack=[]
                for k in range(i+1,j):
                    token=ts[k].group()
                    if token=='(':
                        head=k-1
                        macro = head>=0 and ts[head].group()=='!'
                        if macro:head-=1
                        stack.append((ts[head].group() + ('!' if macro else '')) if head>=0 else '')
                    elif token==')' and stack:stack.pop()
                if any(call in {'text','format','board_text','current_text','t','cfg','cfg!','metadata','join'} for call in stack):continue
                if 'format!' in stack and not re.search('[A-Za-z]', re.sub(r'\{[^}]*\}', '', rust_string(v))):continue
                found[ts[j].start()]=(ts[j].end(),rust_string(v))
    return found


def production_source(source):
    # Remove test-only items, preserving offsets and line numbers for diagnostics. The item
    # can be a block, a statement, or a single enum variant, field, or match arm.
    ranges = []
    for match in re.finditer(r'#\[cfg\((?:all\()?test\b[^\]]*\]', source):
        depth = 0
        for token in TOKEN.finditer(source, match.end()):
            value = token.group()
            if value in ('{', '(', '['):
                depth += 1
            elif value in ('}', ')', ']'):
                if depth == 0:
                    ranges.append((match.start(), token.start()))
                    break
                depth -= 1
                if depth == 0 and value == '}':
                    ranges.append((match.start(), token.end()))
                    break
            elif value in (';', ',') and depth == 0:
                ranges.append((match.start(), token.end()))
                break
    for start, end in reversed(ranges):
        source = source[:start] + re.sub(r'[^\n]', ' ', source[start:end]) + source[end:]
    return source

ROOT = Path(__file__).resolve().parents[1]

# Texts that nothing draws since the combined update window replaced the module panel's own
# buttons. Removing an id from here or from the code must happen in both places.
KNOWN_UNUSED = {
    'module_update.available',
    'module_update.check',
    'module_update.install',
    'module_update.up_to_date',
    'module_update.updated',
}


# Marks, on the line or the one above, a place that keeps English: a terminal message.
ENGLISH_ON_PURPOSE = 'English on purpose'


def used_as_value(words, start, end):
    """Whether the `Locale::En` at `words[start:end]` is handed on as a language to draw in,
    rather than compared with, matched against, or listed beside the others."""
    comparisons = (['=', '='], ['!', '='])
    if words[max(start - 2, 0):start] in comparisons or words[end:end + 2] in comparisons:
        return False
    depth = 0
    for i in range(start - 1, -1, -1):
        word = words[i]
        if word in (')', ']', '}'):
            depth += 1
        elif word in ('(', '[', '{'):
            if depth:
                depth -= 1
                continue
            if word == '{':
                break
            # A list of languages, or anything inside matches!(..).
            if word == '[' or words[max(i - 2, 0):i] == ['matches', '!']:
                return False
    # A pattern: `Locale::En =>`, `Some(Locale::En) | ..`, a guard, or `if let .. = ..`.
    after = end
    while after < len(words) and words[after] in (')', ']', ','):
        if words[after] == ',':
            # Skip the rest of a tuple pattern; a list or a block ends elsewhere.
            depth = 0
            while after + 1 < len(words) and (depth or words[after + 1] not in (')', ']', '}', ';')):
                after += 1
                depth += (words[after] in ('(', '[', '{')) - (words[after] in (')', ']', '}'))
        after += 1
    following = words[after:after + 2]
    if following[:1] == ['|']:
        return following == ['|', '|']
    return following[:1] not in (['='], ['if'])


def fixed_language(source):
    """Lines of production code that pick a language instead of being handed the selected one:
    `Locale::En` as a value outside marked places, `Locale::default`, and imports that would
    hide either. `Locale` has no `Default`, so the compiler rejects the other spellings."""
    code = [token for token in TOKEN.finditer(source)
            if not token.group().startswith(('//', '/*'))]
    words = [token.group() for token in code]
    rows = source.split('\n')
    lines = []
    for i, word in enumerate(words):
        if word != 'Locale':
            continue
        rest = i + 1
        if words[rest:rest + 1] == ['>']:  # `<Locale>::En`
            rest += 1
        renamed = words[rest:rest + 1] == ['as'] and 'use' in words[max(i - 12, 0):i]
        name = words[rest + 2] if words[rest:rest + 2] == [':', ':'] else None
        imported = name in ('En', '*', '{') and 'use' in words[max(i - 12, 0):i]
        start = i - 1 if words[i - 1:i] == ['<'] else i
        while words[max(start - 2, 0):start] == [':', ':']:
            start -= 3
        line = source[:code[i].start()].count('\n') + 1
        marked = any(ENGLISH_ON_PURPOSE in text for text in rows[max(line - 2, 0):line])
        if (renamed or imported or name == 'default'
                or (name == 'En' and not marked and used_as_value(words, start, rest + 3))):
            lines.append(line)
    return lines


def declared_texts(definitions):
    """The `(variant, id, placeholders)` rows of the `texts!` table."""
    block = re.search(r'^texts! \{$(.*?)^\}$', definitions, re.DOTALL | re.MULTILINE)
    rows = re.findall(
        r'^\s*([A-Z]\w*)\s*=>\s*"([^"]+)"(?:\s*\[([^\]]*)\])?,',
        block.group(1) if block else definitions,
        re.MULTILINE,
    )
    return [(variant, key, {name.strip() for name in names.split(',') if name.strip()})
            for variant, key, names in rows]


def unreferenced_keys(definitions, production, known=frozenset()):
    """Every `Text` variant needs production code that draws it; a reverse English lookup
    must not hide a dead one."""
    code = ''.join(token.group() + ' ' for token in TOKEN.finditer(production)
                   if not token.group().startswith(('//', '/*')))
    used = set(re.findall(r'\bText : : ([A-Za-z_][A-Za-z_0-9]*)', code))
    rows = declared_texts(definitions)
    unused = {key for variant, key, _ in rows if variant not in used}
    failures = [f'{key}: Text::{variant} has no production call site; draw it, or remove it '
                'from texts! and en.json, then run '
                'python3 scripts/check-german-ui.py --drop-removed'
                for variant, key, _ in rows if key in unused and key not in known]
    failures.extend(f'{key}: listed as unused, but it is drawn or gone; drop it from KNOWN_UNUSED'
                    ' in scripts/check-german-ui.py'
                    for key in sorted(known - unused))
    return failures


def placeholders(text):
    return set(re.findall(r'\{([^{}]*)\}', text))


def load(path):
    def unique(pairs):
        keys = [key for key, _ in pairs]
        repeated = sorted({key for key in keys if keys.count(key) > 1})
        if repeated:
            raise ValueError(f'{path.name}: repeated ids {repeated}; keep one entry of each')
        return dict(pairs)
    return json.loads(path.read_text(encoding='utf-8'), object_pairs_hook=unique)


def catalog_failures(catalogs, definitions, notes=None):
    """Missing, unused, stale, and mismatched texts across English and every language.

    What a draft language has yet to translate goes to `notes`, not to the failures.
    """
    notes = [] if notes is None else notes
    en = load(catalogs / 'en.json')
    languages = load(catalogs / 'languages.json')
    failures = []

    rows = declared_texts(definitions)
    ids = [key for _, key, _ in rows]
    failures.extend(f'{key}: id used twice in texts!; give each text its own id'
                    for key in sorted(set(ids)) if ids.count(key) > 1)
    failures.extend(f'{key}: no English; add it to en.json'
                    for key in sorted(set(ids) - set(en)))
    failures.extend(f'{key}: in en.json but not in the code; add it to texts! or delete it'
                    for key in sorted(set(en) - set(ids)))
    for _, key, names in rows:
        if key in en and placeholders(en[key]) != names:
            failures.append(f'{key}: English placeholders differ from the ones listed in texts!; '
                            'make them match')
    failures.extend(f'{key}: empty English; write it in en.json'
                    for key, text in en.items() if not text.strip())

    files = {path.name.split('.')[0] for path in catalogs.glob('*.json')} - {'en', 'languages'}
    failures.extend(f'{tag}: add both {tag}.json and its status in languages.json, or neither'
                    for tag in sorted(files ^ set(languages)))
    for tag in sorted(files & set(languages)):
        status = languages[tag].get('status')
        if status not in ('draft', 'reviewed'):
            failures.append(f'{tag}: set its status in languages.json to "draft" or "reviewed"')
        draft = status == 'draft'
        done = load(catalogs / f'{tag}.json')
        pending_path = catalogs / f'{tag}.pending.json'
        pending = load(pending_path) if pending_path.exists() else {}
        if draft and pending_path.exists():
            failures.append(f'{tag}: drafts have no pending file; delete {tag}.pending.json')
            pending = {}
        failures.extend(f'{tag}: {key}: not in en.json; run '
                        'python3 scripts/check-german-ui.py --drop-removed'
                        for key in sorted((set(done) | set(pending)) - set(en)))
        failures.extend(f'{tag}: {key}: both translated and pending; delete it from '
                        f'{tag}.pending.json' for key in sorted(set(done) & set(pending)))
        for key, source in en.items():
            entry = done.get(key)
            if entry is not None and not entry['text'].strip():
                failures.append(f'{tag}: {key}: empty translation; write one in {tag}.json')
            if key in pending:
                if pending[key] != source:
                    failures.append(f'{tag}: {key}: pending English is out of date; copy it from '
                                    f'en.json into {tag}.pending.json')
                if not draft:
                    failures.append(f'{tag}: {key}: missing current translation; translate it in '
                                    f'{tag}.json and delete it from {tag}.pending.json')
            elif entry is None:
                if draft:
                    notes.append(f'{tag}: {key}: not translated yet')
                else:
                    failures.append(f'{tag}: {key}: missing translation; add it to {tag}.json with '
                                    'its English as "source"')
            elif entry['source'] != source:
                if draft:
                    notes.append(f'{tag}: {key}: translated from older English')
                else:
                    failures.append(f'{tag}: {key}: stale; translate the new English in '
                                    f'{tag}.json and copy it into "source"')
            elif placeholders(entry['text']) != placeholders(source):
                failures.append(f'{tag}: {key}: placeholders differ from the English; keep every '
                                f'{{name}} of it in {tag}.json')
    return failures


def drop_removed(catalogs):
    """Delete the translations and pending entries of ids that en.json no longer has."""
    en = load(catalogs / 'en.json')
    for path in sorted(catalogs.glob('*.json')):
        if path.name in ('en.json', 'languages.json'):
            continue
        entries = load(path)
        kept = {key: entry for key, entry in entries.items() if key in en}
        if kept != entries:
            path.write_text(json.dumps(kept, indent=2, ensure_ascii=False) + '\n',
                            encoding='utf-8')


def audit(root=ROOT, notes=None):
    catalogs = root / 'crates/dutchman-gui/locales'
    definitions = (root / 'crates/dutchman-gui/src/i18n.rs').read_text(encoding='utf-8')
    failures = catalog_failures(catalogs, definitions, notes)
    production = [production_source(definitions)]
    for path in sorted((root / 'crates/dutchman-gui/src').rglob('*.rs')):
        if 'tests' in path.parts or path.name == 'i18n.rs':
            continue
        source = production_source(path.read_text(encoding='utf-8'))
        if path.name != 'tests.rs' and not path.stem.endswith('_tests'):
            failures.extend(
                f'{path.relative_to(root)}:{line}: draw in the selected language: pass the '
                'window\'s locale or i18n::current_locale(); if it really is English, say '
                f'"{ENGLISH_ON_PURPOSE}" in a comment on that line or the one above '
                '(docs/translations.md)'
                for line in fixed_language(source))
        for start, (_, value) in literals(source).items():
            if value in {'electronics', 'app', '<company>.onshape.com', '{RELEASES}/tag/{}'}:  # Source ids, a host hint, and release URLs are language-neutral.
                continue
            failures.append(f'{path.relative_to(root)}:{source[:start].count(chr(10))+1}: {value}: '
                            'draw it from the catalogs, not as a literal (docs/translations.md)')
        if re.search(r'\bui_text\s*\(', source):
            failures.append(f'{path.relative_to(root)}: use an explicit Text key instead of ui_text')
        if path.name != 'tests.rs' and not path.stem.endswith('_tests'):
            production.append(source)
    failures.extend(unreferenced_keys(definitions, '\n'.join(production), KNOWN_UNUSED))
    return failures

def main(arguments):
    catalogs = ROOT / 'crates/dutchman-gui/locales'
    if arguments == ['--drop-removed']:
        drop_removed(catalogs)
    elif arguments:
        print(__doc__)
        return 2
    notes = []
    failures = audit(notes=notes)
    if notes:
        print('\n'.join(notes))
    if failures:
        print('\n'.join(failures))
        return 1
    for tag, language in load(catalogs / 'languages.json').items():
        if language['status'] == 'draft':
            waiting = sum(note.startswith(f'{tag}: ') for note in notes)
            print(f'{tag}: draft awaiting review, {waiting} texts to translate or update')
    print('UI catalog and widget audit passed')
    return 0


if __name__ == '__main__':
    raise SystemExit(main(sys.argv[1:]))
