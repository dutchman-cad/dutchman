"""Several components, run against the fake API."""
import json
import os
import tempfile
import unittest

import fake_parts
from test_core import CORE, fake_adsk

RUNTIME = os.path.dirname(CORE)


def cm(volume, area, low, high, com, faces):
    """A shape given in mm, as the fake holds it."""
    return {'volume': volume / 1000, 'area': area / 100, 'low': tuple(v / 10 for v in low),
            'high': tuple(v / 10 for v in high), 'com': tuple(v / 10 for v in com),
            'faces': faces}


# The components of the design below, each in its own coordinates.
SHAPES = {
    'base': cm(72, 120, (0, 0, 0), (6, 6, 2), (3, 3, 1), 6),
    'frame': cm(800, 640, (0, 0, 0), (20, 10, 4), (10, 5, 2), 6),
    'knob': cm(75.39822368615503, 100.5309649148734, (-2, -2, 0), (2, 2, 6), (0, 0, 3), 3),
}

# What SolidCraft 0.69.1 saved for a design with a box, a component "Frame" turned a quarter
# turn and placed twice, and inside it a component "Knob" tipped over. Matrices by columns.
C = 6.123233995736766e-17
FRAME_1 = [[C, 1.0, 0.0, 0.0], [-1.0, C, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [40.0, 5.0, 0.0, 1.0]]
FRAME_2 = FRAME_1[:3] + [[40.0, 65.0, 7.0, 1.0]]
KNOB = [[1.0, 0.0, 0.0, 0.0], [0.0, C, 1.0, 0.0], [0.0, -1.0, C, 0.0], [3.0, 2.0, 12.0, 1.0]]
# What SolidCraft measured of that design, every body where it stands: volume, box, center.
SOLIDCRAFT = [
    (72.0, (0, 0, 0), (6, 6, 2), (3, 3, 1)),
    (800.0, (30, 5, 0), (40, 25, 4), (35, 15, 2)),
    (800.0, (30, 65, 7), (40, 85, 11), (35, 75, 9)),
    (75.39822368615503, (38, 66, 17), (44, 70, 21), (41, 68, 19)),
    (75.39822368615503, (38, 6, 10), (44, 10, 14), (41, 8, 12)),
]


def rows_of(columns):
    """A saved matrix as the writer embeds it: rows of a rotation and a translation."""
    return [[columns[j][i] for j in range(4)] for i in range(3)]


def measures(bodies):
    volume = sum(b[0] for b in bodies)
    return {'volume_mm3': volume,
            'bbox_mm': [[min(b[1][i] for b in bodies) for i in range(3)],
                        [max(b[2][i] for b in bodies) for i in range(3)]],
            'center_mm': [sum(b[0] * b[3][i] for b in bodies) / volume for i in range(3)],
            'bodies': len(bodies), 'steps': []}


def expected_part(name):
    shape = SHAPES[name]
    return {'volume_mm3': shape['volume'] * 1000, 'area_mm2': shape['area'] * 100,
            'bbox_mm': [[v * 10 for v in shape['low']], [v * 10 for v in shape['high']]],
            'center_mm': [v * 10 for v in shape['com']], 'bodies': 1, 'faces': shape['faces'],
            'steps': []}


WHOLE = dict(measures(SOLIDCRAFT), area_mm2=120 + 2 * 640 + 2 * 100.5309649148734, faces=24)


def step(ident, shape, name=None):
    return {'id': ident, 'name': name or 'Step%d' % ident, 'type': 'test_solid', 'shape': shape}


def design(parts, rows):
    return {
        'name': 'Assembly', 'rows': rows, 'parameters': [], 'parts': parts,
        'components': [
            {'id': 2, 'name': 'Frame', 'occurrences': [
                {'parent': 0, 'transform': rows_of(FRAME_1)},
                {'parent': 0, 'transform': rows_of(FRAME_2)}]},
            {'id': 5, 'name': 'Knob', 'occurrences': [{'parent': 2, 'transform': rows_of(KNOB)}]}],
    }


def part(component, name, rows, shape, **more):
    return dict({'component': component, 'name': name, 'rows': rows, 'stop': None,
                 'expected': expected_part(shape)}, **more)


def three(rows=None, **knob):
    rows = rows or [step(1, 'base'), step(2, 'frame'), step(3, 'knob')]
    return design([part(0, 'Assembly', [0], 'base'), part(2, 'Frame', [1], 'frame'),
                   part(5, 'Knob', [2], 'knob', **knob)], rows)


STEPS = ['step base', 'step frame', 'step knob']
WHOLE_STEP = 'step whole'


class Harness(unittest.TestCase):
    """The three runtime files on a fake Fusion that holds components."""

    def setUp(self):
        self.world = fake_parts.install(self)
        self.core = {'__name__': 'core'}
        for name in ('core.py', 'more.py', 'assembly.py'):
            path = os.path.join(RUNTIME, name)
            with open(path, encoding='utf-8') as stream:
                exec(compile(stream.read(), path, 'exec'), self.core)
        self.world.runtime = self.core

        def solid(ctx, row):
            """A feature with one body of the shape the row names."""
            made = ctx.root.features.extrudeFeatures._feature([fake_adsk.body()])
            made.bodies[0].shape = SHAPES[row['shape']]
            return made

        self.core['HANDLERS']['test_solid'] = solid
        world = self.world

        def import_step(manager, path, target):
            with open(path, encoding='utf-8') as stream:
                text = stream.read()
            world.log('importToTarget', text)
            made = []
            for shape in ('base', 'frame', 'knob'):
                if text == 'step ' + shape:
                    made.append(SHAPES[shape])
            if text == WHOLE_STEP:
                made = [cm(v, (WHOLE['area_mm2'] / 5), low, high, com, 24 // 5 + (i < 4))
                        for i, (v, low, high, com) in enumerate(SOLIDCRAFT)]
            bodies = [fake_adsk.body() for _ in made]
            for one, shape in zip(bodies, made):
                one.shape = shape
            fake_adsk.import_into(manager.application.activeProduct, target, bodies)
            return True

        original = fake_adsk.ImportManager.importToTarget
        fake_adsk.ImportManager.importToTarget = import_step
        self.addCleanup(setattr, fake_adsk.ImportManager, 'importToTarget', original)

    def run_design(self, data, steps=STEPS, whole=WHOLE_STEP, expected=WHOLE):
        handle, path = tempfile.mkstemp(suffix='.json')
        os.close(handle)
        try:
            self.core['run_assembly']({'result_path': path}, data, steps, whole, expected)
            with open(path, encoding='utf-8') as stream:
                result = json.load(stream)
        finally:
            os.unlink(path)
        self.root = fake_adsk.Application.current.activeProduct.rootComponent
        return result


class Assembled(Harness):
    def outcomes(self, result):
        return [(s['id'], s['outcome']) for s in result['steps']]

    def test_every_component_stands_where_solidcraft_has_it(self):
        result = self.run_design(three())
        self.assertNotIn('error', result, result.get('error'))
        self.assertTrue(result['ok'], result)
        self.assertEqual(result['differs'], [])
        self.assertFalse(result['finished_shape'])
        self.assertEqual(self.outcomes(result), [(1, 'rebuilt'), (2, 'rebuilt'), (3, 'rebuilt')])
        self.assertEqual(self.world.named('importToTarget'), [])
        # Body by body, the matrices put each one where SolidCraft measured it.
        found = sorted(
            (round(b.getPhysicalProperties(None).centerOfMass.x * 10, 6),
             round(b.getPhysicalProperties(None).centerOfMass.y * 10, 6),
             round(b.getPhysicalProperties(None).centerOfMass.z * 10, 6))
            for b in self.core['shown_bodies'](self.root, []))
        self.assertEqual(found, sorted(tuple(map(float, b[3])) for b in SOLIDCRAFT))

    def test_the_frame_is_one_component_placed_twice_with_the_knob_inside(self):
        self.run_design(three())
        first, second = self.root.occurrences
        self.assertIs(first.component, second.component)
        self.assertEqual(first.component.name, 'Frame')
        self.assertEqual([o.component.name for o in first.component.occurrences], ['Knob'])
        self.assertEqual(len(self.world.named('addExistingComponent')), 1)
        self.assertEqual(second.transform2.cells[1], [1.0, C, 0.0, 6.5])

    def test_a_placement_solidcraft_did_not_measure_is_not_a_match(self):
        data = three()
        data['components'][1]['occurrences'][0]['transform'][0][3] += 1.0
        result = self.run_design(data)
        self.assertEqual(result['differs'], ['center of mass'])
        # The whole finished shape takes the place of the components.
        self.assertTrue(result['finished_shape'])
        self.assertFalse(result['ok'])
        self.assertEqual(result['shape_differs'], [])
        self.assertEqual(self.world.named('importToTarget'), [(WHOLE_STEP,)])
        # The two frames are hidden; the import's occurrence is what shows.
        self.assertEqual([o.isLightBulbOn for o in self.root.occurrences], [False, False, True])

    def test_a_failing_component_falls_back_alone(self):
        result = self.run_design(three([step(1, 'base'), step(2, 'frame'), step(3, 'missing')]))
        self.assertNotIn('error', result, result.get('error'))
        self.assertEqual(self.outcomes(result), [(1, 'rebuilt'), (2, 'rebuilt'), (3, 'failed')])
        self.assertEqual(self.world.named('importToTarget'), [('step knob',)])
        self.assertTrue(result['finished_shape'])
        self.assertFalse(result['ok'])
        self.assertEqual(result['differs'], [], result['notes'])
        self.assertEqual([c['ok'] for c in result['components']], [True, True, False])
        said = self.core['assembly_message'](result)
        self.assertIn('"Knob" came in as its finished shape (stopped at "Step3"', said)
        self.assertIn('Finished shapes stand for what could not be rebuilt', said)

    def test_a_component_that_differs_brings_in_its_own_shape(self):
        result = self.run_design(three([step(1, 'base'), step(2, 'knob'), step(3, 'knob')]))
        self.assertEqual(self.world.named('importToTarget'), [('step frame',)])
        self.assertEqual(self.outcomes(result), [(1, 'rebuilt'), (2, 'rebuilt'), (3, 'rebuilt')])
        self.assertTrue(result['finished_shape'])
        self.assertFalse(result['ok'])
        self.assertEqual(result['differs'], [])

    def test_without_a_shape_to_bring_in_a_difference_is_a_failed_step(self):
        data = three([step(1, 'base'), step(2, 'knob'), step(3, 'knob')])
        result = self.run_design(data, steps=[None, None, None], whole=None)
        self.assertEqual(self.outcomes(result), [(1, 'rebuilt'), (2, 'failed'), (3, 'rebuilt')])
        self.assertFalse(result['finished_shape'])
        self.assertFalse(result['ok'])
        self.assertIn('DIFFERS from the original. Do not use it',
                      self.core['assembly_message'](result))

    def test_components_that_cannot_be_placed_leave_the_whole_shape(self):
        self.world.refuse.add('addNewComponent')
        result = self.run_design(three())
        self.assertTrue(result['finished_shape'])
        self.assertFalse(result['ok'])
        self.assertEqual(self.outcomes(result), [(1, 'rebuilt'), (2, 'not_run'), (3, 'not_run')])
        self.assertEqual(self.world.named('importToTarget'), [(WHOLE_STEP,)])

    def test_nothing_to_compare_with_is_never_a_match(self):
        data = three()
        for one in data['parts']:
            one['expected'] = None
        result = self.run_design(data, steps=[None, None, None], whole=None, expected=None)
        self.assertNotIn('error', result, result.get('error'))
        self.assertIsNone(result['differs'])
        self.assertFalse(result['ok'])

    def test_a_sketch_two_components_use_is_one_step_with_its_worst_outcome(self):
        data = three()
        data['parts'][2]['rows'] = [0, 2]
        data['parts'][2]['stop'] = {'step': 'Step1', 'why': 'no', 'row': 0}
        result = self.run_design(data)
        self.assertEqual(self.outcomes(result), [(1, 'failed'), (2, 'rebuilt'), (3, 'not_run')])

    def alone(self, component, matrices, bodies, holder=None):
        """A design whose features are all in one component, against SolidCraft's measures."""
        places = [{'parent': 1 if holder else 0, 'transform': rows_of(m)} for m in matrices]
        data = design([part(component, 'Frame', [0], 'frame')], [step(1, 'frame')])
        data['components'] = [{'id': component, 'name': 'Frame', 'occurrences': places}]
        if holder:
            data['components'].insert(0, {'id': 1, 'name': 'Holder', 'occurrences': [
                {'parent': 0, 'transform': rows_of(holder)}]})
        whole = dict(measures(bodies), area_mm2=640.0 * len(bodies), faces=6 * len(bodies))
        result = self.run_design(data, steps=['step frame'], whole=WHOLE_STEP,
                                 expected=whole)
        self.assertTrue(result['ok'], result)
        self.assertEqual(self.outcomes(result), [(1, 'rebuilt')])
        self.assertEqual(self.world.named('importToTarget'), [])
        found = sorted(
            tuple(round(v * 10, 6) for v in b.shape['com'])
            for b in self.core['shown_bodies'](self.root, []))
        self.assertEqual(found, sorted(tuple(map(float, b[3])) for b in bodies))

    def test_one_moved_component(self):
        self.alone(1, [FRAME_1], [(800.0, (30, 5, 0), (40, 25, 4), (35, 15, 2))])

    def test_one_component_placed_twice(self):
        here = [[float(i == j) for j in range(4)] for i in range(4)]
        again = here[:3] + [[0.0, 30.0, 7.0, 1.0]]
        self.alone(1, [here, again], [(800.0, (0, 0, 0), (20, 10, 4), (10, 5, 2)),
                                      (800.0, (0, 30, 7), (20, 40, 11), (10, 35, 9))])
        self.assertEqual(len(self.world.named('addExistingComponent')), 1)

    def test_one_nested_component(self):
        tipped = [[1.0, 0.0, 0.0, 0.0], [0.0, C, 1.0, 0.0], [0.0, -1.0, C, 0.0],
                  [0.0, 0.0, 50.0, 1.0]]
        inside = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0],
                  [3.0, 2.0, 1.0, 1.0]]
        self.alone(3, [inside], [(800.0, (3, -5, 52), (23, -1, 62), (13, -3, 57))], holder=tipped)
        holder, = self.root.occurrences
        self.assertEqual([o.component.name for o in holder.component.occurrences], ['Frame'])

    def test_parameters_are_made_once_for_the_whole_design(self):
        rows = [{'id': n, 'name': 'Ball%d' % n, 'type': 'sphere', 'center': [0, 0, 0],
                 'radius': 'D / 2'} for n in (1, 2, 3)]
        data = three(rows)
        data['parameters'] = [{'name': 'D', 'expression': '4 mm', 'unit': 'mm', 'value': 4.0,
                               'model': False}]
        result = self.run_design(data)
        self.assertNotIn('error', result, result.get('error'))
        added = self.world.named('userParameters.add')
        self.assertEqual([a[0] for a in added], ['D'])
        self.assertIsNone(result['stopped'], result['stopped'])


if __name__ == '__main__':
    unittest.main()
