"""The rebuild coverage table counts only what reports and real runs prove."""
import contextlib
import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from unittest import mock
import zipfile

SCRIPTS = Path(__file__).resolve().parents[1]


def load(name, file):
    spec = importlib.util.spec_from_file_location(name, SCRIPTS / file)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


coverage = load('rebuild_coverage', 'rebuild-coverage.py')
designs = load('rebuild_coverage_designs', 'rebuild-coverage-designs.py')

# Stands in for `dutchman convert`: it prints the report listed for the design and target.
FAKE = '''#!{python}
import hashlib, json, os, pathlib, subprocess, sys, time
source, output, target = sys.argv[2], sys.argv[3], sys.argv[sys.argv.index('--to') + 1]
table = json.loads(pathlib.Path({table!r}).read_text())
answer = table[pathlib.Path(source).stem][target]
if answer == 'hang':
    # A child in its own group, and a grandchild whose parent ends at once.
    nap = [sys.executable, '-c', 'import time; time.sleep(60)']
    child = subprocess.Popen(nap, start_new_session=True)
    orphan = subprocess.run([sys.executable, '-c', 'import subprocess, sys; '
        'print(subprocess.Popen(sys.argv[1:], start_new_session=True, '
        'stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).pid)', *nap],
        capture_output=True, text=True).stdout
    pathlib.Path({pids!r}).write_text(f'{{os.getpid()}} {{child.pid}} {{orphan}}')
    time.sleep(60)
if answer == 'crash':
    sys.stderr.write('cannot go on with ' + source)
    sys.exit(139)
if answer.get('ok'):
    body = 'script ' + target + '\\n'
    if target != 'freecad' and not answer.get('no_id'):
        body = '# DUTCHMAN_SCRIPT_ID ' + hashlib.sha256(body.encode()).hexdigest() + '\\n' + body
    pathlib.Path(output).write_bytes(body.encode())
print(json.dumps(dict(answer, schema='dutchman.convert/1')))
sys.exit(0 if answer.get('ok') else 1)
'''

ROWS = [
    {'id': 1, 'name': 'Outline', 'type': 'sketch', 'plane': {'type': 'origin', 'name': 'XY'}},
    {'id': 2, 'name': 'Pull', 'type': 'extrude', 'extent': {'direction': 'positive'},
     'operation': 'new_body'},
    {'id': 3, 'name': 'Round', 'type': 'fillet'},
]
REFERENCE = {'volume_mm3': 100.0, 'area_mm2': 130.0, 'bbox_mm': [[0, 0, 0], [5, 5, 4]],
             'center_mm': [2.5, 2.5, 2.0], 'bodies': 1, 'faces': 6}


def converted(*statuses, rows=ROWS, **extra):
    features = [{'name': row['name'], 'kind': row['type'], 'status': status, 'reason': None,
                 'source_id': str(row['id'])} for row, status in zip(rows, statuses)]
    return {'ok': True, 'mode': 'history', 'history': {'features': features}, **extra}


ALL = converted('mapped', 'mapped', 'mapped')


def script_id(target='fusion'):
    return hashlib.sha256(f'script {target}\n'.encode()).hexdigest()


def ran(*pairs):
    return [{'id': key, 'name': '', 'outcome': outcome, 'reason': None} for key, outcome in pairs]


REBUILT = ran((1, 'rebuilt'), (2, 'rebuilt'), (3, 'rebuilt'))


def run_result(**changes):
    result = {'schema': 'dutchman.rebuild-result/1', 'target': 'fusion', 'design': 'part',
              'script_id': script_id(), 'steps': REBUILT, 'finished_shape': False, **REFERENCE}
    result.update(changes)
    return {key: value for key, value in result.items() if value is not None}


def alive(pid):
    state = subprocess.run(['ps', '-o', 'stat=', '-p', str(pid)], capture_output=True,
                           text=True).stdout.strip()
    return bool(state) and not state.startswith('Z')


@unittest.skipUnless(os.name == 'posix', 'the fake converter is a script with a #! line')
class CoverageTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name).resolve()
        self.designs = self.root / 'designs'
        self.results = self.root / 'results'
        self.designs.mkdir()
        self.results.mkdir()
        self.table = self.root / 'table.json'
        self.pids = self.root / 'pids'
        (self.root / 'bin').mkdir()
        self.fake = self.root / 'bin' / 'dutchman'
        self.fake.write_text(FAKE.format(python=sys.executable, table=str(self.table),
                                         pids=str(self.pids)))
        self.fake.chmod(0o755)

    def design(self, name, rows=ROWS, **document):
        with zipfile.ZipFile(self.designs / f'{name}.sc', 'w') as archive:
            archive.writestr('document.json', json.dumps({'features': rows, **document}))

    def arguments(self, *extra, targets='fusion'):
        return ['--dutchman', str(self.fake), '--designs', str(self.designs),
                '--targets', targets, '--out', str(self.root / 'out'), '--results',
                str(self.results), *extra]

    def run_table(self, answers, *extra, targets='fusion', rows=ROWS, reference=REFERENCE,
                  **document):
        for name in answers:
            if not (self.designs / f'{name}.sc').exists():
                self.design(name, rows, **document)
        self.table.write_text(json.dumps(answers))
        (self.designs / 'expected.json').write_text(
            json.dumps({name: reference for name in answers}))
        args = coverage.parse(self.arguments(*extra, targets=targets))
        args.solidcraft_cli = None
        return coverage.measure(args)

    def outcomes(self, data, design='part.sc'):
        found = next(c for c in data['conversions'] if c['design'] == design)
        return [step['outcome'] for step in found['steps']]

    def put_result(self, result, name='run.json'):
        (self.results / name).write_text(json.dumps(result))

    def after(self, result, report=ALL, **extra):
        self.put_result(result)
        return self.run_table({'part': {'fusion': report}}, **extra)

    def test_a_script_nobody_ran_is_written_not_rebuilt(self):
        data = self.run_table({'part': {'fusion': ALL}})
        self.assertEqual(self.outcomes(data), ['written'] * 3)
        self.assertEqual(data['summary'][0]['matched'], 0)
        self.assertEqual(data['summary'][0]['steps'], 3)

    def test_verification_in_a_report_proves_nothing(self):
        report = dict(ALL, verification={'status': 'verified'})
        data = self.run_table({'part': {'fusion': report, 'freecad': report}},
                              targets='freecad,fusion')
        self.assertEqual([row['matched'] for row in data['summary']], [0, 0])
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            coverage.parse(self.arguments('--verify-freecad'))

    def test_a_matching_run_proves_the_steps(self):
        self.assertEqual(self.outcomes(self.after(run_result())), ['matched'] * 3)

    def test_a_freecad_run_names_the_whole_script(self):
        digest = hashlib.sha256(b'script freecad\n').hexdigest()
        self.put_result(run_result(target='freecad', script_id=None, script_sha256=digest))
        data = self.run_table({'part': {'freecad': ALL}}, targets='freecad')
        self.assertEqual(self.outcomes(data), ['matched'] * 3)

    def test_each_wrong_measurement_is_a_mismatch(self):
        for changes in ({'volume_mm3': 100.1}, {'area_mm2': 131},
                        {'bbox_mm': [[0, 0, 0], [5, 5, 4.01]]},
                        {'center_mm': [2.5, 2.5, 2.01]}, {'bodies': 2}):
            with self.subTest(changes=changes):
                data = self.after(run_result(**changes))
                self.assertEqual(self.outcomes(data), ['mismatched'] * 3)

    def test_faces_count_only_where_the_design_marks_them(self):
        self.assertEqual(self.outcomes(self.after(run_result(faces=7))), ['matched'] * 3)
        data = self.after(run_result(faces=7), reference=dict(REFERENCE, compare_faces=True))
        self.assertEqual(self.outcomes(data), ['mismatched'] * 3)

    def test_a_missing_measurement_proves_nothing(self):
        for field in ('area_mm2', 'center_mm', 'bodies', 'faces', 'finished_shape'):
            with self.subTest(field=field):
                data = self.after(run_result(**{field: None}))
                self.assertEqual(self.outcomes(data), ['written'] * 3)

    def test_a_stopped_run_matches_nothing(self):
        cases = {
            'finished shape': (run_result(finished_shape=True), ['reference'] * 3),
            'failed step': (run_result(steps=ran((1, 'rebuilt'), (2, 'failed'), (3, 'not_run'))),
                            ['reference', 'finished', 'finished']),
            'missing step': (run_result(steps=REBUILT[:2]), ['written'] * 3),
            'repeated step': (run_result(steps=REBUILT + REBUILT[:1]), ['written'] * 3),
            'unknown step': (run_result(steps=REBUILT + ran((9, 'rebuilt'))), ['written'] * 3),
        }
        for name, (result, expected) in cases.items():
            with self.subTest(name):
                self.assertEqual(self.outcomes(self.after(result)), expected)

    def test_repeated_names_are_told_apart_by_id(self):
        rows = [ROWS[0], dict(ROWS[1], name='Same'), dict(ROWS[2], name='Same')]
        report = converted('mapped', 'mapped', 'mapped', rows=rows)
        data = self.after(run_result(steps=ran((1, 'rebuilt'), (2, 'rebuilt'), (3, 'failed'))),
                          report, rows=rows)
        self.assertEqual(self.outcomes(data), ['reference', 'reference', 'finished'])
        # Listed by name only, the two cannot be told apart, so the result proves nothing.
        named = [{'name': row['name'], 'outcome': 'rebuilt'} for row in rows]
        data = self.after(run_result(steps=named), report, rows=rows)
        self.assertEqual(self.outcomes(data), ['written'] * 3)

    def test_an_old_result_is_not_used(self):
        for changes in ({'script_id': '0' * 64}, {'script_id': None}):
            with self.subTest(changes=changes):
                data = self.after(run_result(**changes))
                self.assertEqual(self.outcomes(data), ['written'] * 3)
                self.assertIn('different script', data['conversions'][0]['note'])
        data = self.after(run_result(), dict(ALL, no_id=True))
        self.assertEqual(self.outcomes(data), ['written'] * 3)

    def test_scripts_are_kept_and_identified(self):
        data = self.run_table({'part': {'fusion': ALL}})
        conversion = data['conversions'][0]
        self.assertEqual(conversion['script'], 'scripts/fusion/part.sc/part.py')
        self.assertEqual(conversion['script_id'], script_id())
        content = (self.root / 'out' / conversion['script']).read_bytes()
        self.assertEqual(conversion['script_sha256'], hashlib.sha256(content).hexdigest())

    def test_results_under_the_label_and_the_name_are_duplicates(self):
        self.put_result(run_result())
        self.put_result(run_result(design='part.sc'), 'again.json')
        data = self.run_table({'part': {'fusion': ALL}})
        self.assertEqual(self.outcomes(data), ['written'] * 3)
        self.assertIn('more than one', data['conversions'][0]['note'])
        self.put_result(run_result(), 'again.json')
        data = self.run_table({'part': {'fusion': ALL}})
        self.assertEqual(self.outcomes(data), ['written'] * 3)

    def test_a_shared_name_needs_its_relative_path(self):
        (self.designs / 'more').mkdir()
        self.design('more/part')
        self.put_result(run_result(design='/somewhere/private/part'))
        self.put_result(run_result(), 'other.json')
        data = self.run_table({'part': {'fusion': ALL}})
        self.assertEqual(data['summary'][0]['matched'], 0)
        self.assertIn('part for fusion: no such design and target in this run', data['warnings'])
        self.assertNotIn('private', json.dumps(data))

    def test_steps_before_a_blocker_are_not_in_the_final_shape(self):
        data = self.run_table({'part': {'fusion': converted('mapped', 'mapped', 'blocked')}})
        self.assertEqual(self.outcomes(data), ['reference', 'reference', 'finished'])

    def test_partial_history_is_always_stopped(self):
        report = converted('mapped', 'mapped', 'mapped', mode='partial_history')
        data = self.after(run_result(), report)
        self.assertEqual(self.outcomes(data), ['reference'] * 3)

    def test_an_imported_part_rebuilds_nothing(self):
        report = converted('mapped', 'mapped', 'mapped', mode='import')
        data = self.run_table({'part': {'fusion': report}})
        self.assertEqual(self.outcomes(data), ['finished'] * 3)

    def test_a_step_the_report_leaves_out_is_counted_from_the_design(self):
        data = self.run_table({'part': {'fusion': converted('mapped', 'mapped')}})
        self.assertEqual(self.outcomes(data), ['written', 'written', 'unreported'])

    def test_rows_that_cannot_be_told_apart_give_the_worst_outcome(self):
        rows = [dict(ROWS[2], id=1), dict(ROWS[2], id=2)]
        report = converted('mapped', 'blocked', rows=rows, mode='history')
        for feature in report['history']['features']:
            del feature['source_id']
        data = self.run_table({'part': {'fusion': report}}, rows=rows)
        self.assertEqual(self.outcomes(data), ['finished'] * 2)

    def test_rows_pair_by_component_name_and_kind(self):
        rows = [dict(ROWS[2], id=1, component=4), dict(ROWS[2], id=2, component=5)]
        features = [{'name': f'{part}: Round', 'kind': 'fillet', 'status': status}
                    for part, status in (('Lid', 'blocked'), ('Base', 'not_needed'))]
        report = {'ok': True, 'mode': 'history', 'history': {'features': features}}
        data = self.run_table({'part': {'fusion': report}}, rows=rows,
                              components=[{'id': 4, 'name': 'Base'}, {'id': 5, 'name': 'Lid'}])
        self.assertEqual(self.outcomes(data), ['not_needed', 'finished'])

    def test_unexpected_fields_lose_no_steps(self):
        rows = [dict(ROWS[1], extent=['odd']), 'not a step', dict(ROWS[2], edge_radii=7)]
        data = self.run_table({'part': {'fusion': converted()}}, rows=rows)
        self.assertEqual([step['kind'] for step in data['conversions'][0]['steps']],
                         ['extrude', 'unknown', 'fillet'])
        self.assertEqual(data['unreadable'], [])

    def test_an_unreadable_design_is_shown_first_and_counts_nothing_as_written(self):
        (self.designs / 'part.sc').write_text('not a design')
        data = self.run_table({'part': {'fusion': ALL}})
        self.assertEqual(data['unreadable'], ['part.sc'])
        self.assertEqual(self.outcomes(data), ['unreported'] * 3)
        text = coverage.markdown(data)
        self.assertLess(text.index('could not be read'), text.index('## Targets'))

    def run_to_the_limit(self, answers):
        """Runs the table; the time limit hits a hanging program once its processes run.

        A fixed short limit could hit before that on a busy machine.
        """
        limit = 599
        wait = subprocess.Popen.wait

        def wait_for_processes(process, timeout=None):
            if timeout != limit:
                return wait(process, timeout)
            deadline = time.monotonic() + 60
            while time.monotonic() < deadline and process.poll() is None:
                pids = self.pids.read_text().split() if self.pids.exists() else []
                if len(pids) == 3 and int(pids[0]) == process.pid:
                    break
                time.sleep(0.02)
            return wait(process, 0.01)

        with mock.patch.object(subprocess.Popen, 'wait', wait_for_processes):
            return self.run_table(answers, '--timeout', str(limit))

    def test_refusals_crashes_and_timeouts_are_told_apart(self):
        refusal = {'ok': False, 'error': {'message': 'assemblies are not supported yet',
                                          'stage': 'encode'}}
        panic = {'ok': False, 'error': {'message': 'boom', 'kind': 'panic'}}
        data = self.run_to_the_limit(
            {'no': {'fusion': refusal}, 'panic': {'fusion': panic},
             'crash': {'fusion': 'crash'}, 'slow': {'fusion': 'hang'}})
        states = {c['design']: c['conversion'] for c in data['conversions']}
        self.assertEqual(states, {'crash.sc': 'failed', 'no.sc': 'refused',
                                  'panic.sc': 'failed', 'slow.sc': 'failed'})
        row = data['summary'][0]
        self.assertEqual((row['refused_designs'], row['failed_designs']), (1, 3))
        self.assertEqual((row['refused'], row['failed']), (3, 9))

    def assert_all_ended(self):
        pids = [int(pid) for pid in self.pids.read_text().split()]
        self.assertEqual(len(pids), 3)
        deadline = time.monotonic() + 10
        while any(map(alive, pids)) and time.monotonic() < deadline:
            time.sleep(0.05)
        # The orphan has no parent left to follow, so only Linux can find it.
        checked = pids if sys.platform == 'linux' else pids[:2]
        self.assertEqual([pid for pid in checked if alive(pid)], [])
        for pid in pids:
            coverage.send(pid, signal.SIGKILL)

    def test_the_time_limit_ends_the_whole_process_tree(self):
        self.run_to_the_limit({'part': {'fusion': 'hang'}})
        self.assert_all_ended()

    def test_a_cleanup_error_does_not_stop_the_run(self):
        with mock.patch.object(coverage, 'process_table', side_effect=OSError('no ps')):
            data = self.run_to_the_limit({'part': {'fusion': 'hang'}})
        self.assertEqual(data['conversions'][0]['conversion'], 'failed')
        for pid in self.pids.read_text().split():
            coverage.send(int(pid), signal.SIGKILL)

    def test_an_interrupt_ends_running_conversions_at_once(self):
        self.design('part')
        self.table.write_text(json.dumps({'part': {'fusion': 'hang'}}))
        with subprocess.Popen(
                [sys.executable, '-B', str(SCRIPTS / 'rebuild-coverage.py'), *self.arguments()],
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as process:
            deadline = time.monotonic() + 60
            while not (self.pids.exists() and len(self.pids.read_text().split()) == 3):
                self.assertLess(time.monotonic(), deadline)
                time.sleep(0.05)
            process.send_signal(signal.SIGINT)
            try:
                self.assertEqual(process.wait(timeout=20), 130)
            finally:
                process.kill()
        self.assert_all_ended()

    def test_messages_lose_the_folders_given_and_nothing_else(self):
        self.designs = self.root / 'my "public" designs'
        self.designs.mkdir()
        message = (f'cannot read "{self.designs}/a b.sc"; the designs need L / 2 and '
                   f'{self.designs}-old/x')
        escaped = str(self.designs).replace('"', '\\"')
        refusal = {'ok': False, 'error': {'message': f'{message} or "{escaped}/c"'}}
        data = self.run_table({'part': {'fusion': refusal}})
        self.assertEqual(data['conversions'][0]['reason'],
                         'cannot read "<folder>/a b.sc"; the designs need L / 2 and '
                         f'{self.designs}-old/x or "<folder>/c"')

    def test_output_is_the_same_every_time_and_names_no_folder(self):
        answers = {'part': {'fusion': converted('mapped', 'mapped', 'blocked')},
                   'crash': {'fusion': 'crash'}}
        first = self.run_table(answers, '--jobs', '8')
        second = self.run_table(answers, '--jobs', '1')
        self.assertEqual(first, second)
        for text in (json.dumps(first), coverage.markdown(first)):
            self.assertNotIn(str(self.root), text)

    def test_main_writes_both_reports(self):
        self.design('part')
        self.table.write_text(json.dumps({'part': {'fusion': ALL}}))
        with contextlib.redirect_stdout(io.StringIO()):
            code = coverage.main(self.arguments())
        self.assertEqual(code, 0)
        text = (self.root / 'out' / 'rebuild-coverage.md').read_text(encoding='utf-8')
        self.assertIn('| fillet | fusion | 1 | 0 | 0 | 1 |', text)
        data = json.loads((self.root / 'out' / 'rebuild-coverage.json').read_text())
        self.assertEqual([row['kind'] for row in data['by_kind']],
                         ['extrude', 'fillet', 'sketch'])


class PartsTests(unittest.TestCase):
    def test_variants_name_the_form(self):
        self.assertEqual(coverage.variant(ROWS[1]), 'distance, new body')
        self.assertEqual(coverage.variant(
            {'type': 'hole', 'hole': {'type': 'countersink'}, 'depth': '3'}), 'countersink, blind')

    def test_forms_with_different_shapes_have_different_names(self):
        def extrude(**extent):
            return {'type': 'extrude', 'extent': extent}

        def pattern(**more):
            return {'type': 'pattern', 'pattern': {'type': 'circular', **more}}

        for first, second in (
                ({'type': 'shell'}, {'type': 'shell', 'direction': 'outside'}),
                ({'type': 'draft', 'faces': [1]}, {'type': 'draft', 'faces': [1, 2, 3, 4]}),
                (pattern(angle='360 deg'), pattern(angle='120 deg')),
                (extrude(direction='positive'), extrude(direction='negative')),
                (extrude(), extrude(**{'from': [0, 0, 1]}))):
            with self.subTest(second=second):
                self.assertNotEqual(coverage.variant(first), coverage.variant(second))

    def test_every_design_has_commands_and_a_hand_volume(self):
        made = designs.designs()
        for name, (commands, volume, relative, *_) in made.items():
            with self.subTest(name=name):
                self.assertTrue(commands)
                low, high = sorted(volume) if isinstance(volume, tuple) else (volume, volume)
                self.assertGreater(low, 0)
                self.assertLess(relative, 1e-3)
        used = {step['command'] for commands, *_ in made.values() for step in commands}
        for command in ('extrude', 'revolve', 'box', 'cylinder', 'sphere', 'torus', 'combine',
                        'fillet', 'chamfer', 'shell', 'draft', 'hole', 'pattern.rectangular',
                        'pattern.circular', 'mirror', 'move', 'split_body', 'loft', 'sweep',
                        'coil', 'thread', 'offset_face'):
            self.assertIn(f'solid.{command}', used)
        self.assertIn('face.delete', used)
        self.assertIn('sketch.dimension', used)

    def test_shapes_that_could_measure_alike_have_a_center_or_a_face_count(self):
        made = designs.designs()
        for name in ('move-rotate', 'pattern-circular-partial', 'pattern-rectangular-skip',
                     'delete-face', 'hole-blind', 'mirror-body', 'mirror-feature'):
            with self.subTest(name):
                center = made[name][3]
                self.assertGreater(max(abs(center[0]), abs(center[1])), 0.01)
        self.assertEqual([name for name, entry in sorted(made.items()) if entry[4]],
                         ['delete-face', 'split-face'])
        self.assertIn('extrude-from-object', made)
        self.assertIn('coil-square', made)

    def test_the_variable_fillet_is_far_from_a_constant_radius(self):
        volume, relative = designs.designs()['fillet-variable'][1:3]
        constant = designs.BOX - designs.CORNER * 5 * 5 * 10
        self.assertGreater(abs(volume - constant) / volume, 50 * relative)

    def test_a_wrong_center_is_not_accepted(self):
        report = {'total': {'volume_mm3': 8.0, 'area_mm2': 24.0}, 'bodies': [
            {'volume_mm3': 8.0, 'area_mm2': 24.0, 'closed': True, 'faces': 6,
             'center_of_mass': [1, 1, 1],
             'bbox': {'min': [0, 0, 0], 'max': [2, 2, 2]}}]}

        def fake(command, timeout):
            if command[1] == 'run':
                Path(command[command.index('--save') + 1]).write_text('design')
            else:
                Path(command[command.index('--json-out') + 1]).write_text(json.dumps(report))
            return 0, '', ''

        def build(out, center):
            return designs.build('cli', Path(out), 'cube', [], 8, 1e-6, center, True)

        with tempfile.TemporaryDirectory() as out, mock.patch.object(designs, 'run_tool', fake):
            _, result, problem = build(out, [1, 1, 1])
            self.assertIsNone(problem)
            self.assertEqual((result['center_mm'], result['bodies'], result['faces'],
                              result['compare_faces']), ([1, 1, 1], 1, 6, True))
            self.assertIn('center of mass', build(out, [1, 1, 1.01])[2])

    def test_an_open_sheet_the_design_keeps_is_left_out_of_both_measures(self):
        solid = {'volume_mm3': 8.0, 'area_mm2': 24.0, 'closed': True, 'faces': 6,
                 'center_of_mass': [1, 1, 1], 'bbox': {'min': [0, 0, 0], 'max': [2, 2, 2]}}
        sheet = {'volume_mm3': None, 'area_mm2': 100.0, 'closed': False, 'faces': 1,
                 'center_of_mass': None, 'bbox': {'min': [0, 0, 0], 'max': [9, 9, 0]}}
        report = {'total': {'volume_mm3': 8.0, 'area_mm2': 124.0}, 'bodies': [sheet, solid]}
        for measure in (designs.measurement, coverage.eval_measurement):
            found = measure(report)
            self.assertEqual((found['area_mm2'], found['faces'], found['bodies'],
                              found['bbox_mm']), (24.0, 6, 1, [[0, 0, 0], [2, 2, 2]]))

    def test_a_wrong_volume_is_not_accepted(self):
        self.assertTrue(designs.volume_matches(100.00001, 100, 1e-6))
        self.assertFalse(designs.volume_matches(101, 100, 1e-6))
        self.assertTrue(designs.volume_matches(90, (110, 80), 1e-6))


if __name__ == '__main__':
    unittest.main()
