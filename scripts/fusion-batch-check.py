#!/usr/bin/env python3
"""Compare what Fusion built with the originals, as a Markdown table.

    python3 scripts/fusion-batch-check.py FOLDER [--results DIR] [--expected FILE]

FOLDER is the folder of scripts that scripts/fusion-batch.py ran. The rules are those of
scripts/rebuild-coverage.py: a result with another script's id, a step missing or repeated, a
step not rebuilt, the finished shape brought in, or a measure missing never counts as matching.
See docs/fusion-batch.md.
"""
import argparse
import importlib.util
import json
import math
import os
from pathlib import Path
import sys

RELATIVE = 1e-6
LENGTH_MM = 1e-3  # for the box and the center of mass
RUN_OUTCOMES = ('rebuilt', 'failed', 'not_run')
MEASURES = (('volume_mm3', 'Volume'), ('area_mm2', 'Area'), ('bbox_mm', 'Box'),
            ('center_mm', 'Center'), ('bodies', 'Bodies'))
UNKNOWN = '-'
DESIGN_LINE = 'DESIGN = json.loads('


def load_batch():
    """scripts/fusion-batch.py, for the naming and script id rules the two share."""
    spec = importlib.util.spec_from_file_location(
        'fusion_batch', Path(__file__).with_name('fusion-batch.py'))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


BATCH = load_batch()


def script_steps(content):
    """The ids of the steps a script holds, read from its data without running it."""
    try:
        for line in content.decode('utf-8').split('\n'):
            line = line.rstrip('\r')
            if line.startswith(DESIGN_LINE) and line.endswith(')'):
                design = json.loads(json.loads(line[len(DESIGN_LINE):-1]))
                return [str(row.get('id')) for row in design['rows']
                        if not row.get('suppressed')]
    except (ValueError, KeyError, TypeError, AttributeError, RecursionError):
        pass
    return None


def numbers(value, size):
    """`size` finite numbers, flattened, or None."""
    if size == 1:
        value = [value]
    elif size == 6:
        value = [v for corner in value for v in corner]
    found = [float(v) for v in value]
    if len(found) != size or not all(math.isfinite(v) for v in found):
        return None
    return found


def measure_matches(name, result, reference):
    """Whether one measure agrees, or None when either side does not have it."""
    try:
        if name == 'bodies':
            if type(result[name]) is not int:
                return None
            return result[name] == int(reference[name])
        size = {'bbox_mm': 6, 'center_mm': 3}.get(name, 1)
        found, expected = numbers(result[name], size), numbers(reference[name], size)
        if found is None or expected is None:
            return None
        if size == 1:
            return math.isclose(found[0], expected[0], rel_tol=RELATIVE)
        return all(abs(a - b) <= LENGTH_MM for a, b in zip(found, expected))
    except (KeyError, TypeError, ValueError, OverflowError):
        return None


def verdict(rebuilt=UNKNOWN, columns=None, matching=False, reason=''):
    return {'rebuilt': rebuilt, 'columns': columns or [UNKNOWN] * len(MEASURES),
            'matching': matching, 'reason': reason}


def judge(content, result, reference):
    """One design's row. Only a result that proves something shows any "yes"."""
    identity = BATCH.script_identity(content)[1]
    if identity is None:
        return verdict(reason='the script was changed after it was written')
    if result is None:
        return verdict(reason='no result file')
    if result is REPEATED:
        return verdict(reason='more than one result file; none used')
    if result.get('script_id') != identity:
        return verdict(reason='the result is for a different script')
    if result.get('error'):
        return verdict(reason='the script did not finish: ' + BATCH.last_line(result['error']))
    wanted = script_steps(content)
    if wanted is None:
        return verdict(reason="the script's list of steps cannot be read")
    try:
        steps = [(str(s['id']), s['outcome'], s.get('name'), s.get('reason'))
                 for s in result['steps']]
    except (KeyError, TypeError, AttributeError):
        return verdict(reason='the result does not list its steps')
    if [s[0] for s in steps] != wanted or any(s[1] not in RUN_OUTCOMES for s in steps):
        return verdict(reason='the result does not list every step exactly once, in order')
    failing = [s for s in steps if s[1] != 'rebuilt']
    if failing:
        first = next((s for s in failing if s[1] == 'failed'), failing[0])
        return verdict('no', reason='%s: %s' % (first[2], first[3] or 'it was not run'))
    finished = result.get('finished_shape')
    if finished is not False:
        notes = result.get('notes')
        why = 'the finished shape was brought in' if finished is True else \
            'the result does not say whether the finished shape was brought in'
        if finished is True and isinstance(notes, list) and notes:
            why += ': %s' % notes[0]
        return verdict('yes', reason=why)
    if not isinstance(reference, dict):
        return verdict('yes', reason='no expected values for this design')
    same = [measure_matches(name, result, reference) for name, _ in MEASURES]
    columns = [{True: 'yes', False: 'no', None: UNKNOWN}[s] for s in same]
    reason = ''
    if any(s is None for s in same) or type(result.get('faces')) is not int:
        reason = 'the measurements are not complete'
    elif reference.get('compare_faces') and result['faces'] != reference.get('faces'):
        reason = 'the face count differs'
    return verdict('yes', columns, all(s is True for s in same) and not reason, reason)


REPEATED = object()


def load_results(folder):
    """Fusion result files by design name. REPEATED marks a name with several."""
    results = {}
    for path in sorted(Path(folder).rglob('*.json')):
        result = BATCH.read_result(str(path))
        if result is None or not isinstance(result.get('design'), str):
            continue
        name = result['design']
        results[name] = REPEATED if name in results else result
    return results


def read_expected(paths):
    expected = {}
    for path in paths:
        with open(path, encoding='utf-8') as stream:
            found = json.load(stream)
        if not isinstance(found, dict):
            raise ValueError('expected values must be a JSON object')
        expected.update(found)
    return expected


def table(folder, results, expected):
    """The Markdown report, and whether every design matches."""
    scripts = BATCH.find_scripts(folder)
    stems = [Path(path).stem for _, path in scripts]
    head = ['Design', 'Every step rebuilt'] + [label for _, label in MEASURES] \
        + ['Result', 'First failing step or reason']
    rows, matching = [], 0
    for name, path in scripts:
        stem = Path(path).stem
        unique = stems.count(stem) == 1
        row = judge(Path(path).read_bytes(), results.get(name),
                    expected.get(name, expected.get(stem) if unique else None))
        matching += row['matching']
        rows.append([name, row['rebuilt']] + row['columns']
                    + ['matching' if row['matching'] else 'not matching', row['reason']])
    lines = ['%d of %d designs match.' % (matching, len(scripts)), '',
             '| %s |' % ' | '.join(head), '|%s' % (' --- |' * len(head))]
    lines += ['| %s |' % ' | '.join(BATCH.cell(part, folder) for part in row) for row in rows]
    absent = sorted(set(expected) - set(stems) - {name for name, _ in scripts})
    if absent:
        lines += ['', '%d designs with expected values have no script here.' % len(absent)]
    return '\n'.join(lines) + '\n', bool(scripts) and matching == len(scripts)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    parser.add_argument('folder', help='the folder of scripts that was run')
    parser.add_argument('--results', help='the result files (default: FOLDER/fusion-results)')
    parser.add_argument('--expected', action='append',
                        help='expected values (default: FOLDER/expected.json); may repeat')
    args = parser.parse_args(argv)
    if not os.path.isdir(args.folder):
        parser.error('the folder of scripts was not found')
    results = args.results or os.path.join(args.folder, BATCH.RESULTS)
    try:
        expected = read_expected(args.expected or [os.path.join(args.folder, 'expected.json')])
    except (OSError, ValueError, RecursionError) as error:
        parser.error('cannot read the expected values: %s' % BATCH.scrub(error))
    text, all_match = table(args.folder, load_results(results), expected)
    sys.stdout.write(text)
    return 0 if all_match else 1


if __name__ == '__main__':
    sys.exit(main())
