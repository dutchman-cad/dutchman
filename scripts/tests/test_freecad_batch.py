"""Tests for scripts/freecad-batch.py, with a stand-in for FreeCAD."""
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
import types
import unittest
import unittest.mock

SCRIPT = Path(__file__).resolve().parents[1] / 'freecad-batch.py'
spec = importlib.util.spec_from_file_location('freecad_batch', SCRIPT)
batch = importlib.util.module_from_spec(spec)
spec.loader.exec_module(batch)

# Runs the driver as FreeCADCmd would, with a `FreeCAD` module that is only a name.
FAKE_FREECAD = f'''#!{sys.executable}
import runpy, sys, types
app = sys.modules['FreeCAD'] = types.ModuleType('FreeCAD')
app.newDocument = lambda name: types.SimpleNamespace(Objects=[], recompute=lambda: None)
runpy.run_path(sys.argv[-1], run_name='driver')
'''

# The parts of a generated macro that the batch looks at, over a small document of its own.
PRELUDE = '''import json, time

class Box:
    XMin = YMin = ZMin = 0.0
    XMax, YMax, ZMax = 1.0, 2.0, 3.0

class Solid:
    Volume, Edges, BoundBox = 6.0, [], Box()
    CenterOfMass = [0.5, 1.0, 1.5]
    def optimalBoundingBox(self, triangles, tolerance):
        return Box()

class Plane:
    pass

class Face:
    Surface, Edges = Plane(), []
    def __init__(self, area):
        self.Area = area

class Shape:
    Solids, Area = [Solid()], 22.0
    Faces = [Face(area) for area in (2.0, 2.0, 3.0, 3.0, 6.0, 6.0)]
    def copy(self):
        return self
    def isNull(self):
        return False
    def isValid(self):
        return True

class Obj:
    def __init__(self, document, name, kind='PartDesign::Feature'):
        self.Document, self.Name, self.TypeId = document, name, kind
        self.State, self.Shape, self.Visibility = [], Shape(), True
    def getParentGeoFeatureGroup(self):
        return None

class Document:
    def __init__(self):
        self.Objects = []
    def add(self, name, kind='PartDesign::Feature'):
        self.Objects.append(Obj(self, name, kind))
        return self.Objects[-1]
    def getObject(self, name):
        return next((o for o in self.Objects if o.Name == name), None)
    def recompute(self):
        pass

doc = Document()
dutchman_parts = []

def rebuild(row, body, objects, names, tip):
    if row['type'] == 'chamfer':
        return blend(row, objects)
    obj = doc.add('Feature%d' % row['id'])
    if row.get('break') == 'raise':
        raise RuntimeError('Feature failed: ' + row['name'])
    if row.get('break') == 'hang':
        time.sleep(60)
    if row.get('break') == 'invalid':
        obj.State = ['Invalid']
    objects[row['id']] = obj
    return obj

def blend(row, objects):
    # Another function finishes the step, after an attempt that fails.
    try:
        raise ValueError('first attempt')
    except ValueError:
        made = objects[row['id']] = doc.add('Feature%d' % row['id'])
    if row.get('break') == 'raise':
        raise RuntimeError('Feature failed: ' + row['name'])
    return made

def step_combine(row, states):
    if row.get('break') == 'raise':
        raise RuntimeError('No such body: ' + row['name'])

def rebuild_bodies(row, states, sketch_rows):
    if row['type'] == 'combine':
        step_combine(row, states)
        return
    rebuild(row, body, objects, {}, None)

class Once:
    done = False
    def __iter__(self):
        return self
    def __next__(self):
        if self.done:
            raise StopIteration
        self.done = True

def copy_bodies(row, states):
    if row.get('break') == 'raise':
        raise RuntimeError('No such body: ' + row['name'])
    for _ in Once():
        pass

def rebuild_faces_in_bodies(row, states, sketch_rows):
    copy_bodies(row, states)

body = doc.add('Body', 'PartDesign::Body')
original = doc.add('OriginalBody', 'PartDesign::Body')
original.Visibility = False
selected, fallback = body, None
'''


def call(row):
    text = json.dumps(json.dumps(row))
    return f'tip = rebuild(json.loads({text}), body, objects, names, tip)\n'


def call_bodies(row):
    return f'rebuild_bodies(json.loads({json.dumps(json.dumps(row))}), [], {{}})\n'


def call_other(name):
    """A call of one of the functions for copied bodies and for shells, drafts, and the like."""
    more = '' if name == 'copy_bodies' else ', {}'
    return lambda row: f'{name}(json.loads({json.dumps(json.dumps(row))}), []{more})\n'


def macro(*rows, call=call):
    """A macro in the generated form: the steps in a `try`, and the STEP when one raises."""
    steps = ''.join('    ' + call(row) for row in rows)
    return (PRELUDE + 'try:\n    objects, names, tip = {}, {}, None\n' + steps
            + 'except Exception as error:\n    fallback = str(error)\n'
            + '    body.Visibility, original.Visibility, selected = False, True, original\n'
            + 'dutchman_parts.append(("Part", original, selected, fallback))\n')


def row(identity, name, kind='extrude', **more):
    return {'id': identity, 'name': name, 'type': kind, **more}


def named(name, **more):
    return type(name, (), more)()


class Strip:
    """A curved strip of width 1 along X whose measured area is too large by its length cubed."""

    def __init__(self, low, high, lost=False):
        self.low, self.high, self.lost = low, high, lost
        self.Area = high - low + 1e-6 * (high - low) ** 3
        self.BoundBox = types.SimpleNamespace(
            XMin=low, XMax=high, YMin=0.0, YMax=0.0, ZMin=0.0, ZMax=0.0)
        spline = named('BSplineCurve', getKnots=lambda self: [0.0, 3.0, 10.0],
                       value=lambda self, at: (at, 0.0, 0.0))
        self.Edges = [types.SimpleNamespace(Curve=spline, FirstParameter=0.0, LastParameter=10.0)]
        self.Surface = named('SurfaceOfExtrusion')
        self.Faces = [self]

    def common(self, block):
        return types.SimpleNamespace(Faces=[Strip(self.low, min(self.high, block))])

    def cut(self, block):
        rest = [] if self.lost or block >= self.high else [Strip(max(self.low, block), self.high)]
        return types.SimpleNamespace(Faces=rest)


class MeasureTest(unittest.TestCase):
    def setUp(self):
        text = batch.DRIVER
        text = text[text.index('PLAIN_CURVES = '):text.index('def measure(')]
        self.driver = {}
        exec(text, self.driver)
        # The box to cut with starts 1 before the shape, so it ends at its length less 1.
        part = types.SimpleNamespace(makeBox=lambda x, y, z, corner: corner[0] + x)
        app = types.SimpleNamespace(Vector=lambda x, y, z: (x, y, z))
        modules = unittest.mock.patch.dict(sys.modules, {'FreeCAD': app, 'Part': part})
        modules.start()
        self.addCleanup(modules.stop)

    def test_a_curved_face_is_measured_in_parts(self):
        strip = Strip(0.0, 10.0)
        # Cut at the knot at 3 and in the middle at 5: 3, 2, and 5 long.
        self.assertAlmostEqual(self.driver['close_area'](strip),
                               10 + 1e-6 * (27 + 8 + 125), places=12)

    def test_a_cut_that_loses_a_part_is_not_used(self):
        strip = Strip(0.0, 10.0, lost=True)
        self.assertEqual(self.driver['close_area'](strip), strip.Area)

    def test_an_edge_without_a_curve_is_no_reason_to_cut(self):
        class Pole:
            @property
            def Curve(self):
                raise TypeError('undefined curve type')

        ball = types.SimpleNamespace(Surface=named('Sphere'), Edges=[Pole()], Area=4.0)
        self.assertEqual(self.driver['close_area'](types.SimpleNamespace(Faces=[ball])), 4.0)


@unittest.skipIf(os.name == 'nt', 'the stand-in is a script with a first line naming Python')
class BatchTest(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name).resolve()
        self.folder = self.root / 'scripts'
        self.folder.mkdir()
        self.results = self.folder / batch.RESULTS
        self.freecad = self.root / 'FreeCADCmd'
        self.freecad.write_text(FAKE_FREECAD)
        self.freecad.chmod(0o755)

    def add(self, design, text):
        home = self.folder / f'{design}.sc'
        home.mkdir()
        path = home / f'{design}.FCMacro'
        path.write_text(text)
        return path

    def run_main(self, *more):
        output = io.StringIO()
        with contextlib.redirect_stdout(output), contextlib.redirect_stderr(output):
            code = batch.main([str(self.folder), '--freecad', str(self.freecad), *more])
        return code, output.getvalue()

    def result(self, name):
        return json.loads((self.results / f'{name}.result.json').read_text())

    def test_every_step_rebuilt_gives_a_result_the_table_accepts(self):
        path = self.add('good', macro(row(1, 'Base', 'sketch'), row(2, 'Block', sketch=1)))
        before = path.read_bytes()
        code, output = self.run_main()
        self.assertEqual(code, 0, output)
        self.assertEqual(path.read_bytes(), before)
        result = self.result('good')
        self.assertEqual(result['script_sha256'], hashlib.sha256(before).hexdigest())
        self.assertEqual([(s['id'], s['name'], s['outcome']) for s in result['steps']],
                         [(1, 'Base', 'rebuilt'), (2, 'Block', 'rebuilt')])
        self.assertFalse(result['finished_shape'])
        self.assertEqual(
            [result[key] for key in batch.MEASURES],
            [6.0, 22.0, [[0, 0, 0], [1, 2, 3]], [0.5, 1.0, 1.5], 1, 6])
        records = [{'id': str(i), 'name': n, 'outcome': 'written', 'reason': ''}
                   for i, n in ((1, 'Base'), (2, 'Block'))]
        note = batch.coverage.apply_result(
            records, result, result, batch.coverage.script_identity(path), 'freecad', True)
        self.assertEqual(note, '')
        self.assertEqual([r['outcome'] for r in records], ['matched', 'matched'])
        self.assertIn('| good | ran |', (self.results / batch.SUMMARY).read_text())

    def test_the_step_stands_in_when_a_step_raises(self):
        self.add('stops', macro(row(1, 'One'), row(2, 'Two', **{'break': 'raise'}),
                                row(3, 'Three')))
        self.assertEqual(self.run_main()[0], 1)
        result = self.result('stops')
        self.assertEqual([s['outcome'] for s in result['steps']],
                         ['rebuilt', 'failed', 'not_run'])
        self.assertIn('Feature failed: Two', result['steps'][1]['reason'])
        self.assertTrue(result['finished_shape'])

    def test_a_step_another_function_finishes_counts(self):
        for name, rows, broken in (
                ('blend', [row(1, 'Block'), row(2, 'Bevel', 'chamfer')], None),
                ('bad', [row(1, 'Block'), row(2, 'Bevel', 'chamfer', **{'break': 'raise'})],
                 'RuntimeError: Feature failed: Bevel')):
            with self.subTest(name):
                self.add(name, macro(*rows))
                self.run_main()
                steps = self.result(name)['steps']
                self.assertEqual([step['outcome'] for step in steps],
                                 ['rebuilt', 'failed' if broken else 'rebuilt'])
                self.assertEqual(steps[1]['reason'], broken)

    def test_a_step_on_whole_bodies_counts(self):
        for name, more, broken in (
                ('joined', {}, None),
                ('lost', {'break': 'raise'}, 'RuntimeError: No such body: Merge')):
            with self.subTest(name):
                self.add(name, macro(row(1, 'Block'), row(2, 'Tool'),
                                     row(3, 'Merge', 'combine', **more), call=call_bodies))
                self.run_main()
                steps = self.result(name)['steps']
                self.assertEqual([step['outcome'] for step in steps],
                                 ['rebuilt', 'rebuilt', 'failed' if broken else 'rebuilt'])
                self.assertEqual(steps[2]['reason'], broken)

    def test_a_step_that_copies_bodies_or_works_on_their_faces_counts(self):
        for name in ('copy_bodies', 'rebuild_faces_in_bodies'):
            for more, broken in (({}, None),
                                 ({'break': 'raise'}, 'RuntimeError: No such body: Row')):
                with self.subTest(name, broken=broken):
                    design = f"{name}{'-lost' if broken else ''}"
                    self.add(design, macro(row(2, 'Row', 'pattern', **more),
                                           call=call_other(name)))
                    self.run_main()
                    self.assertEqual(self.result(design)['steps'],
                                     [{'id': 2, 'name': 'Row', 'reason': broken,
                                       'outcome': 'failed' if broken else 'rebuilt'}])

    def test_a_component_in_several_places_counts_its_steps_once(self):
        for name, more in (('copies', {}), ('copies-lost', {'break': 'raise'})):
            with self.subTest(name):
                self.add(name, macro(row(3, 'Shaft'), row(4, 'Lead'),
                                     row(3, 'Shaft'), row(4, 'Lead', **more)))
                self.run_main()
                steps = self.result(name)['steps']
                self.assertEqual([step['id'] for step in steps], [3, 4])
                self.assertEqual([step['outcome'] for step in steps],
                                 ['rebuilt', 'failed' if more else 'rebuilt'])

    def test_an_object_the_document_marks_invalid_does_not_count(self):
        self.add('invalid', macro(row(1, 'One', **{'break': 'invalid'})))
        self.run_main()
        step = self.result('invalid')['steps'][0]
        self.assertEqual(step['outcome'], 'failed')
        self.assertIn('invalid', step['reason'])

    def test_a_macro_that_raises_keeps_every_step_and_has_no_measurement(self):
        text = PRELUDE + 'objects, names, tip = {}, {}, None\n' \
            + call(row(1, 'One', **{'break': 'raise'})) + call(row(2, 'Two'))
        self.add('raises', text)
        self.run_main()
        result = self.result('raises')
        self.assertEqual([s['outcome'] for s in result['steps']], ['failed', 'not_run'])
        self.assertIn('RuntimeError', result['error'])
        self.assertIsNone(result['volume_mm3'])

    def test_an_added_sketch_is_counted_with_its_step(self):
        sketch = row(9, 'Block sketch', 'sketch')
        self.add('box', macro(sketch, row(1, 'Block', sketch=9)))
        self.add('badbox', macro(dict(sketch, **{'break': 'invalid'}), row(1, 'Block', sketch=9)))
        self.run_main()
        self.assertEqual(self.result('box')['steps'],
                         [{'id': 1, 'name': 'Block', 'outcome': 'rebuilt', 'reason': None}])
        step = self.result('badbox')['steps']
        self.assertEqual([(s['id'], s['outcome']) for s in step], [(1, 'failed')])
        self.assertTrue(step[0]['reason'].startswith('its sketch: '))
        # A sketch the design itself holds has a lower id, whatever its name.
        self.assertFalse(batch.added_sketch(row(1, 'Block sketch', 'sketch'),
                                            row(2, 'Block', sketch=1)))

    def test_the_time_limit_is_recorded_and_the_run_goes_on(self):
        self.add('hangs', macro(row(1, 'One', **{'break': 'hang'})))
        self.add('later', macro(row(1, 'One')))
        started = time.monotonic()
        self.results.mkdir()
        with contextlib.redirect_stdout(io.StringIO()):
            rows, _ = batch.run_batch(batch.find_freecad(str(self.freecad)), self.folder,
                                      self.results, timeout=3)
        self.assertLess(time.monotonic() - started, 40)
        self.assertEqual([r[:2] for r in rows], [('hangs', 'did not finish'), ('later', 'ran')])
        step = self.result('hangs')['steps'][0]
        self.assertEqual(step['outcome'], 'not_run')
        self.assertTrue(step['reason'].startswith('cannot tell: '))

    def test_a_second_run_skips_what_is_done_and_runs_a_changed_macro(self):
        path = self.add('good', macro(row(1, 'One')))
        self.run_main()
        first = (self.results / 'good.result.json').stat().st_mtime_ns
        code, output = self.run_main()
        self.assertEqual(code, 0, output)
        self.assertIn('ran (earlier run)', output)
        self.assertEqual((self.results / 'good.result.json').stat().st_mtime_ns, first)
        path.write_text(macro(row(1, 'Other')))
        self.assertNotIn('earlier run', self.run_main()[1])
        self.assertEqual(self.result('good')['steps'][0]['name'], 'Other')

    def test_several_at_once_and_a_stop_file_from_an_earlier_run(self):
        for name in 'abc':
            self.add(name, macro(row(1, 'One')))
        (self.folder / batch.STOP).write_text('')
        code, output = self.run_main('--jobs', '3')
        self.assertEqual(code, 0, output)
        self.assertEqual(len(list(self.results.glob('*.result.json'))), 3)

    def test_nothing_is_written_when_freecad_cannot_run(self):
        self.add('good', macro(row(1, 'One')))
        self.freecad.write_text('#!/bin/sh\nexit 3\n')
        code, output = self.run_main()
        self.assertEqual(code, 2, output)
        self.assertEqual(list(self.results.glob('*.json')), [])

    @unittest.skipUnless(hasattr(signal, 'SIGINT') and os.name != 'nt', 'needs SIGINT')
    def test_an_interrupted_macro_leaves_no_result_and_runs_the_next_time(self):
        self.add('hangs', macro(row(1, 'One', **{'break': 'hang'})))
        run = subprocess.Popen([sys.executable, str(SCRIPT), str(self.folder), '--freecad',
                                str(self.freecad)], stdout=subprocess.DEVNULL,
                               stderr=subprocess.DEVNULL)
        self.addCleanup(run.kill)
        # The second work folder is the macro's; the first one only tries FreeCAD.
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline and not any(
                b'break' in path.read_bytes() for path in self.results.glob('run-*/macro.py')):
            time.sleep(0.05)
        run.send_signal(signal.SIGINT)
        self.assertEqual(run.wait(timeout=30), 130)
        self.assertEqual(list(self.results.rglob('*.json')), [])

    def test_more_than_four_jobs_are_refused(self):
        with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()):
            batch.main([str(self.folder), '--jobs', '5'])


class FindTest(unittest.TestCase):
    def test_the_flatpak_form_shares_the_work_folder(self):
        with tempfile.TemporaryDirectory() as folder:
            program = Path(folder) / 'flatpak'
            program.write_text('')
            program.chmod(0o755)
            found = batch.find_freecad(
                'flatpak run --command=FreeCADCmd org.freecad.FreeCAD', {'PATH': folder})
        if os.name == 'nt':
            self.skipTest('no Flatpak on Windows')
        command = batch.process_of(found, Path('/work'), Path('/work/driver.py'))
        self.assertEqual(command[1:], [
            'run', '--command=FreeCADCmd', '--die-with-parent', f'--filesystem={Path("/work")}',
            'org.freecad.FreeCAD', str(Path('/work/driver.py'))])

    def test_designs_with_one_stem_are_named_by_their_folders(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            for design in ('a.sc', 'a.f3d'):
                (root / design).mkdir()
                (root / design / 'a.FCMacro').write_text('')
            names = [name for name, _ in batch.find_macros(root, root / batch.RESULTS)]
        self.assertEqual(names, ['a.f3d', 'a.sc'])


if __name__ == '__main__':
    unittest.main()
