"""Keep the environment reference synchronized with Rust environment reads.

Covers what the programs read, even behind platform/feature gates. Tests, examples, and build
scripts are left out.
This is a source inventory, so it does not require any CAD programs to be installed.
"""
import re
import unittest
from pathlib import Path

from test_loss_code_docs import test_only_modules

ROOT = Path(__file__).resolve().parents[2]
# Unfinished features must stay out of documentation until they are enabled.
ALLOWED_UNDOCUMENTED_PREFIXES = ('DUTCHMAN_FEATURE_',)
# Activity logging is already documented on this base. Other feature gates remain private.
DOCUMENTED_FEATURES = {'DUTCHMAN_FEATURE_ACTIVITY_LOG'}
# Set by the build, by a parent process, or by a test: nobody using Dutchman sets these.
INTERNAL_PREFIXES = ('CARGO_', 'DUTCHMAN_TEST_', 'DUTCHMAN_GUI_', 'DUTCHMAN_PRESENT_')
INTERNAL = {
    'DUTCHMAN_CADMPEG_VERSION', 'DUTCHMAN_COMMIT', 'DUTCHMAN_NIGHTLY_VERSION', 'DUTCHMAN_PRERELEASE',
    'DUTCHMAN_RELEASE_BUILD', 'DUTCHMAN_TARGET', 'DUTCHMAN_REPORT_ENDPOINT',
    'DUTCHMAN_ONSHAPE_AUTH_RELAY', 'DUTCHMAN_ONSHAPE_CLIENT_ID',
    'DUTCHMAN_CHECKED_OUTPUT', 'DUTCHMAN_INTERNAL_TELEMETRY_PARENT', 'DUTCHMAN_MEMBER_PROGRESS',
    'SOLIDCRAFT_IMPORT_CACHE_DIR',
    'DUTCHMAN_DIAGNOSE_TEST_FAULT', 'DUTCHMAN_DIAGNOSTICS_TEST_HOLD', 'DUTCHMAN_NARROW_TEST_ABORT_AFTER',
    'DUTCHMAN_INCOMPLETE_CHILD', 'DUTCHMAN_RESULT_ROW_DE_CHILD', 'DUTCHMAN_RUNLOG_RECOVERY_CHILD',
    'DUTCHMAN_SYNC_TEST_PROGRAM', 'DUTCHMAN_TELEMETRY_TEST_DIR', 'DUTCHMAN_REGION_COUNTS', 'UPDATE_GOLDEN',
}
REFERENCE_PAGES = ('docs/guide.md', 'docs/command-line.md')


def requires_documentation(name):
    if name in INTERNAL or name.startswith(INTERNAL_PREFIXES):
        return False
    return name in DOCUMENTED_FEATURES or not name.startswith(ALLOWED_UNDOCUMENTED_PREFIXES)

STRING = r'"([^"\\]*(?:\\.[^"\\]*)*)"'
READ = re.compile(r'(?<![\w.:])(?:(?:(?:std::)?env::)?(?:var|var_os)|env_path)\s*\(\s*([^\n,)]+)|\b(?:option_env|env)!\s*\(\s*([^\n,)]+)')
CONSTANT = re.compile(r'\bconst\s+(\w+)\s*:\s*&str\s*=\s*' + STRING)
# These functions pass the name through to std::env. Track their call sites too.
WRAPPER = re.compile(r'(?:(?<![\w.:])(?:var|env_path)\s*\(|\((?:self|store)\.env\)\s*\()\s*' + STRING)
# Indirect readers with computed arguments. Each entry must still occur in source;
# new computed reads fail closed and need an explicit inventory rule here.
INDIRECT = {
    ('crates/dutchman-core/src/parallel.rs', 'cadmpeg_core::parallelism::THREADS_ENV'): {'CADMPEG_THREADS'},
    ('crates/dutchman-gui/src/app.rs', 'if cfg!(windows'): {'USERPROFILE', 'HOME'},
    ('crates/dutchman-solidcraft/src/verify.rs', 'var'): {'%VAR% (registry expansion)'},
}
# Names passed through loops rather than literal wrapper calls.
LOOPS = {
    'crates/dutchman-solidcraft/src/verify.rs': {'ProgramFiles', 'ProgramW6432', 'ProgramFiles(x86)', 'LOCALAPPDATA'},
}


def program_sources(root):
    paths = sorted((root / 'crates').glob('*/src/**/*.rs'))
    tests_only = test_only_modules(paths)
    return {p.relative_to(root).as_posix(): p.read_text().split('#[cfg(test)]\nmod ')[0]
            for p in paths if p not in tests_only and 'tests' not in p.parts and 'test' not in p.stem}


def source_names(root=ROOT, sources=None):
    full_inventory = sources is None
    if sources is None:
        sources = program_sources(root)
    constants = {}
    for source in sources.values():
        for key, value in CONSTANT.findall(source):
            constants.setdefault(key, set()).add(value)
    names = set()
    used_indirect = set()
    for path, source in sources.items():
        # Strip comments without interpreting comment markers inside string literals.
        source = re.sub(r'"(?:\\.|[^"\\])*"|//[^\n]*|/\*[\s\S]*?\*/',
                        lambda m: m[0] if m[0].startswith('"') else ' ', source)
        local = dict(CONSTANT.findall(source))
        names.update(WRAPPER.findall(source))
        names.update(re.findall(r'\benv\s*=\s*' + STRING, source))
        for match in READ.finditer(source):
            if re.search(r'fn\s+$', source[:match.start()]):
                continue
            arg = (match[1] or match[2]).strip()
            literal = re.fullmatch(STRING, arg)
            if literal:
                names.add(literal[1])
            elif (path, arg) in INDIRECT:
                names.update(INDIRECT[path, arg])
                used_indirect.add((path, arg))
            elif arg == 'name':
                # The local wrappers above are covered by WRAPPER; loop values below.
                if not re.search(r'let\s+(?:var|env_path)\s*=\s*\|name[^|]*\|', source) and path not in LOOPS and path != 'crates/dutchman/src/onshape/store.rs':
                    raise AssertionError(f'Unresolved environment reader: {path}: {arg}')
            else:
                key = arg.split('::')[-1]
                values = {local[key]} if key in local else constants.get(key, set())
                if len(values) != 1:
                    raise AssertionError(f'Unresolved environment reader: {path}: {arg}')
                names.update(values)
        if path in LOOPS:
            for name in LOOPS[path]:
                if f'"{name}"' not in source:
                    raise AssertionError(f'Stale loop inventory: {path}: {name}')
            names.update(LOOPS[path])
    if full_inventory and used_indirect != set(INDIRECT):
        raise AssertionError(f'Stale indirect inventory: {set(INDIRECT) - used_indirect}')
    return names


def documented_names():
    names = set()
    for page in REFERENCE_PAGES:
        text = (ROOT / page).read_text()
        for block in re.findall(r'<!-- environment-reference -->\n(.*?)<!-- /environment-reference -->', text, re.S):
            for line in block.splitlines():
                if not line.startswith('| `'):
                    continue
                cells = [cell.strip() for cell in line.strip('|').split('|')]
                if len(cells) != 3 or not cells[1] or not cells[2]:
                    raise AssertionError(f'Expected variable, effect, and default: {line}')
                name = cells[0].strip('`')
                if name in names:
                    raise AssertionError(f'Duplicate environment entry: {name}')
                names.add(name)
    return names


class EnvironmentDocsTests(unittest.TestCase):
    def test_literals_constants_macros_and_clap(self):
        source = '\n'.join([
            'const KEY: &str = "DUTCHMAN_CONSTANT";',
            'std::env::var_os(KEY);',
            'env::var("HOME");',
            'option_env!("DUTCHMAN_BUILD");',
            '#[arg(env = "DUTCHMAN_ARGUMENT")]',
        ])
        self.assertEqual(source_names(sources={'example.rs': source}),
                         {'DUTCHMAN_CONSTANT', 'HOME', 'DUTCHMAN_BUILD', 'DUTCHMAN_ARGUMENT'})

    def test_ignore_comments_writes_and_unrelated_methods(self):
        source = '\n'.join([
            '// std::env::var("OLD");',
            '/* env!("OLD_BUILD") */',
            'command.env("CHILD_ONLY", "1");',
            'sketch.var("dimension");',
        ])
        self.assertEqual(source_names(sources={'example.rs': source}), set())

    def test_unknown_computed_read_requires_inventory_rule(self):
        with self.assertRaisesRegex(AssertionError, 'Unresolved environment reader'):
            source_names(sources={'example.rs': 'std::env::var(compute_name());'})

    def test_wrapper_call_and_constant(self):
        source = '\n'.join([
            'const KEY: &str = "DUTCHMAN_SETTING";',
            'let var = |name| std::env::var_os(name);',
            'var(KEY); var("HOME");',
        ])
        self.assertEqual(source_names(sources={'example.rs': source}), {'DUTCHMAN_SETTING', 'HOME'})

    def test_unfinished_features_are_allowed_undocumented(self):
        self.assertFalse(requires_documentation('DUTCHMAN_FEATURE_FUTURE'))
        self.assertTrue(requires_documentation('DUTCHMAN_FUTURE'))
        self.assertTrue(requires_documentation('SOLIDCRAFT_CLI'))

    def test_unfinished_features_stay_out_of_docs(self):
        pages = set((ROOT / 'docs').rglob('*.md'))
        pages.add(ROOT / 'CONTRIBUTING.md')
        for page in sorted(pages):
            with self.subTest(page=page.relative_to(ROOT)):
                for prefix in ALLOWED_UNDOCUMENTED_PREFIXES:
                    text = page.read_text()
                    for name in DOCUMENTED_FEATURES:
                        text = text.replace(name, '')
                    self.assertNotIn(prefix, text)

    def test_environment_reference_matches_source(self):
        read = source_names()
        documented = documented_names()
        required = {name for name in read if requires_documentation(name)}
        self.assertEqual(required - documented, set(), 'Add these to the table in docs/command-line.md, or to INTERNAL here')
        self.assertEqual(INTERNAL - read, set(), 'INTERNAL names no longer read')
        self.assertEqual(documented - read, set(), 'Documented environment variables no longer read')


if __name__ == '__main__':
    unittest.main()
