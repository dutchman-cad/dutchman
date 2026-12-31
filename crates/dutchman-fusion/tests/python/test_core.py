"""Run the Fusion runtime against the fake API: python3 -m unittest discover -s this folder."""
import inspect
import json
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.dont_write_bytecode = True

import fake_adsk  # noqa: E402

fake_adsk.install()
CORE = os.path.join(HERE, '..', '..', 'src', 'runtime', 'core.py')


def load():
    world = fake_adsk.install()
    runtime = {'__name__': 'core'}
    with open(CORE, encoding='utf-8') as stream:
        exec(compile(stream.read(), CORE, 'exec'), runtime)
    world.runtime = runtime
    return world, runtime


XY = {'type': 'origin', 'name': 'XY'}


def circle_sketch(ident=1, radius=2, constraints=(), plane=XY, name='Profile'):
    return {'id': ident, 'name': name, 'type': 'sketch', 'plane': plane, 'sketch': {
        'points': [{'id': 'p1', 'pos': [0, 0]}],
        'curves': [{'id': 'c1', 'type': 'circle', 'c': 0, 'r': radius}],
        'constraints': list(constraints)}}


def square(ident=1):
    points = [[0, 0], [10, 0], [10, 10], [0, 10]]
    return {'id': ident, 'name': 'Square', 'type': 'sketch', 'plane': XY, 'sketch': {
        'points': [{'id': 'p%d' % i, 'pos': p} for i, p in enumerate(points)],
        'curves': [{'id': 'l%d' % i, 'type': 'line', 'a': i, 'b': (i + 1) % 4}
                   for i in range(4)],
        'constraints': []}}


def extrude(extent=None, ident=2, sketch=1, **more):
    row = {'id': ident, 'name': 'Solid', 'type': 'extrude', 'sketch': sketch,
           'profiles': {'type': 'all'}, 'operation': 'new_body',
           'extent': extent or {'distance': '5 mm', 'direction': 'positive'}}
    row.update(more)
    return row


class Run(unittest.TestCase):
    def setUp(self):
        self.world, self.core = load()

    def run_rows(self, rows, parameters=(), stop=None, step=None, expected=None):
        data = {'name': 'Part', 'rows': rows, 'parameters': list(parameters), 'stop': stop}
        handle, path = tempfile.mkstemp(suffix='.json')
        os.close(handle)
        try:
            self.core['run_rebuild']({'result_path': path}, data, step, expected)
            with open(path, encoding='utf-8') as stream:
                result = json.load(stream)
        finally:
            os.unlink(path)
        self.assertNotIn('error', result, result.get('error'))
        self.design = fake_adsk.Application.current.activeProduct
        return result

    def built(self, rows, **more):
        result = self.run_rows(rows, **more)
        self.assertIsNone(result['stopped'], result['stopped'])
        return result

    def stopped(self, rows, **more):
        result = self.run_rows(rows, **more)
        self.assertIsNotNone(result['stopped'])
        return result['stopped']

    def extent(self):
        return self.world.named('extrude.add')[-1][0].extent


def parameter(name, expression, unit='mm', value=None):
    return {'name': name, 'expression': expression, 'unit': unit, 'value': value}


class Parameters(Run):
    def test_created_in_dependency_order_with_accepted_names(self):
        self.built([], parameters=[
            parameter('d1', 'wall thickness * 2'.replace(' thickness', '_t') + ' + 1 mm'),
            parameter('wall_t', '2 mm'),
            parameter('mm', '3', unit=''),
            parameter('a.b', 'hypot(wall_t, 4 mm)'),
        ])
        added = self.design.userParameters.added
        self.assertEqual([a[0] for a in added], ['wall_t', 'p_d1', 'p_mm', 'a_b'])
        self.assertEqual(added[1][1], 'wall_t * 2 + 1 mm')
        self.assertEqual(added[2], ('p_mm', '3', ''))
        # Fusion has no hypot, so the value is written.
        self.assertTrue(added[3][1].endswith(' mm'))
        self.assertAlmostEqual(float(added[3][1].split()[0]), 20 ** 0.5)

    def test_a_circle_of_parameters_is_noted_not_fatal(self):
        result = self.built([], parameters=[parameter('a', 'b', value=None),
                                            parameter('b', 'a', value=None)])
        self.assertTrue(result['notes'])

    def test_expressions_are_parsed_never_executed(self):
        ctx = self.core['Ctx'](None, None, None, None)
        for text in ('__import__("os")', 'open(1)', '1;2', '(' * 200 + '1'):
            with self.assertRaises(self.core['Unsupported']):
                ctx.number(text)
        self.assertEqual(ctx.number('2 cm + 1 in'), 45.4)
        self.assertEqual(ctx.number('-2^2'), -4)


class Sketches(Run):
    def test_circle_radius_keeps_its_parameter(self):
        self.built([circle_sketch(constraints=[
            {'id': 'k1', 'type': 'radius', 'c': 0, 'value': 2, 'param': 'R'}])],
            parameters=[parameter('R', '2 mm', value=2.0)])
        self.assertEqual(self.world.named('addByCenterRadius'), [(0.2,)])
        self.assertEqual(self.world.named('dimension')[0][0].parameter.expression, 'R')

    def test_a_refused_constraint_is_counted_and_the_sketch_kept(self):
        self.world.refuse.add('addHorizontal')
        row = square()
        row['sketch']['constraints'] = [{'id': 'k1', 'type': 'horizontal', 'l': 0},
                                        {'id': 'k2', 'type': 'vertical', 'l': 1},
                                        {'id': 'k3', 'type': 'pierce', 'p': 0}]
        result = self.built([row])
        self.assertEqual(result['dropped_constraints'], 2)
        self.assertEqual(len(self.world.named('addVertical')), 1)

    def test_every_constraint_kind_uses_a_defined_call(self):
        row = square()
        row['sketch']['points'].append({'id': 'p4', 'pos': [5, 5]})
        row['sketch']['curves'].append({'id': 'c', 'type': 'circle', 'c': 4, 'r': 1})
        kinds = [('coincident', 'p', 'q'), ('point_on_curve', 'p', 'c'), ('horizontal', 'l'),
                 ('vertical', 'l'), ('horizontal_points', 'p', 'q'),
                 ('vertical_points', 'p', 'q'), ('parallel', 'a', 'b'),
                 ('perpendicular', 'a', 'b'), ('tangent', 'a', 'b'), ('smooth', 'a', 'b'),
                 ('equal', 'a', 'b'), ('pattern_radius', 'a', 'b'), ('concentric', 'a', 'b'),
                 ('collinear', 'a', 'b'), ('midpoint', 'p', 'l'), ('symmetric', 'p', 'q', 'l'),
                 ('symmetric_lines', 'a', 'b', 'l'), ('fix', 'p'), ('distance', 'p', 'q'),
                 ('distance_x', 'p', 'q'), ('distance_y', 'p', 'q'), ('length', 'l'),
                 ('radius', 'c'), ('diameter', 'c'), ('point_line_distance', 'p', 'l')]
        constraints = []
        for kind, *keys in kinds:
            constraint = {'id': kind, 'type': kind, 'value': 10}
            constraint.update({key: {'p': 0, 'q': 1, 'a': 0, 'b': 2, 'l': 0, 'c': 4}[key]
                               for key in keys})
            constraints.append(constraint)
        constraints.append({'id': 'angle', 'type': 'angle', 'a': 0, 'b': 1,
                            'value': 1.5707963267948966})
        constraints.append({'id': 'driven', 'type': 'distance', 'p': 0, 'q': 2, 'value': 14,
                            'driven': True})
        row['sketch']['constraints'] = constraints
        result = self.built([row])
        self.assertEqual(result['dropped_constraints'], 0, result['notes'])
        self.assertEqual(len(self.world.named('addAngularDimension')), 1)
        self.assertIn(('aligned', False), self.world.named('addDistanceDimension'))

    def test_all_curve_kinds(self):
        points = [[0, 0], [5, 0], [0, 5], [-5, 0], [2, 2], [8, 8]]
        row = {'id': 1, 'name': 'S', 'type': 'sketch', 'plane': XY, 'sketch': {
            'points': [{'id': 'p%d' % i, 'pos': p} for i, p in enumerate(points)],
            'curves': [
                {'id': 'a', 'type': 'arc', 'c': 0, 'a': 1, 'b': 3},
                {'id': 'e', 'type': 'ellipse', 'c': 0, 'm': 1, 'r': 2, 'construction': True},
                {'id': 'f', 'type': 'spline', 'pts': [1, 2, 3]},
                {'id': 'g', 'type': 'spline', 'pts': [1, 4, 2, 3], 'control': True, 'degree': 3},
                {'id': 'h', 'type': 'conic', 'a': 1, 'b': 3, 'apex': 2, 'rho': 0.5},
                {'id': 'i', 'type': 'line', 'a': 1, 'b': 3}],
            'constraints': []}}
        self.built([row])
        for call in ('addByThreePoints', 'sketchEllipses.add', 'sketchFittedSplines.add',
                     'addByNurbsCurve', 'sketchConicCurves.add', 'sketchPoints.add'):
            self.assertTrue(self.world.named(call), call)

    def test_custom_and_offset_planes(self):
        offset = {'type': 'offset', 'base': XY, 'distance': '3 mm'}
        side = {'type': 'custom', 'plane': {'origin': [0, -4, 0], 'x_dir': [1, 0, 0],
                                            'y_dir': [0, 0, 1]}}
        tilted = {'type': 'custom', 'plane': {'origin': [0, 0, 0], 'x_dir': [1, 0, 0],
                                              'y_dir': [0, 1, 1]}}
        self.built([circle_sketch(1, plane=offset, name='a'),
                    circle_sketch(2, plane=side, name='b'),
                    circle_sketch(3, plane=tilted, name='c')])
        # The XZ plane's normal is +Y, so a plane at y = -4 is offset by -4.
        self.assertEqual(self.world.named('setByOffset'), [('3 mm',), ('-4 mm',)])
        self.assertTrue(self.world.named('setByThreePoints'))


class Extrudes(Run):
    def rows(self, extent=None, **more):
        return [circle_sketch(), extrude(extent, **more)]

    def test_one_side_keeps_the_expression(self):
        self.built(self.rows({'distance': 'H/2', 'direction': 'positive'}),
                   parameters=[parameter('H', '10 mm', value=10.0)])
        name, distance, direction, taper = self.extent()
        self.assertEqual((name, direction, taper), ('setOneSideExtent', 'positive', '0 deg'))
        self.assertEqual(distance.value[0].text, 'H / 2')

    def test_a_negative_distance_turns_round(self):
        self.built(self.rows({'distance': '-5 mm', 'direction': 'positive'}))
        self.assertEqual(self.extent()[2], 'negative')

    def test_symmetric_total_and_per_side(self):
        for convention, full in (('total_distance', True), (None, False)):
            self.world, self.core = load()
            extent = {'distance': '5 mm', 'direction': 'symmetric'}
            if convention:
                extent['convention'] = convention
            self.built(self.rows(extent))
            self.assertEqual(self.extent(), ('setSymmetricExtent', '5 mm', full, '0 deg'))

    def test_two_sides_and_taper_swap_together(self):
        self.built(self.rows({'distance': '5 mm', 'distance2': '2 mm', 'direction': 'negative',
                              'taper': '3 deg', 'taper2': '1 deg'}))
        name, one, two, taper1, taper2 = self.extent()
        self.assertEqual((one.value[0].text, two.value[0].text), ('2 mm', '5 mm'))
        self.assertEqual((taper1, taper2), ('1 deg', '3 deg'))

    def test_through_all_and_start_offset(self):
        self.built(self.rows({'distance': '5 mm', 'through_all': True, 'direction': 'negative',
                              'start_offset': '1 mm'}))
        self.assertEqual(self.extent()[1].kind, 'through_all')
        spec = self.world.named('extrude.add')[0][0]
        self.assertEqual(spec.startExtent.value[0].text, '1 mm')

    def test_to_a_face_needs_exactly_one(self):
        stop = self.stopped(self.rows({'to': [0, 0, 9], 'direction': 'positive'}))
        self.assertIn('0 faces', stop['why'])

    def test_thin_wall_about_its_center_only(self):
        thin = {'curves': ['c1'], 'thickness': '1 mm'}
        self.built(self.rows(thin=thin))
        self.assertEqual(self.world.named('setThinExtrude'), [('center', '1 mm')])
        self.world, self.core = load()
        stop = self.stopped(self.rows(thin=dict(thin, side='inside')))
        self.assertIn('one side', stop['why'])

    def test_unknown_settings_are_refused_by_name(self):
        for rows in (self.rows(twist='1 deg'),
                     self.rows({'distance': '1 mm', 'to_next': True})):
            self.world, self.core = load()
            self.assertIn('not supported yet', self.stopped(rows)['why'])

    def test_bodies_are_named_from_the_row(self):
        rows = self.rows(body_names=['Wheel'])
        rows.append({'id': 3, 'name': 'Again', 'type': 'extrude', 'sketch': 1,
                     'profiles': {'type': 'all'}, 'operation': 'cut', 'targets': ['Wheel'],
                     'extent': {'distance': '1 mm'}})
        self.built(rows)
        self.assertEqual(self.design.rootComponent.bRepBodies[0].name, 'Wheel')
        self.assertEqual(len(self.world.named('extrude.add')[1][0].participantBodies), 1)


class Scope(Run):
    def two_bodies(self, **cut):
        rows = [circle_sketch(), extrude(body_names=['A']),
                extrude(ident=3, body_names=['B']) | {'name': 'Second'}]
        rows.append(extrude({'distance': '1 mm'}, ident=4, operation='cut', **cut)
                    | {'name': 'Cut'})
        return rows

    def limited(self):
        return [b.name for b in self.world.named('extrude.add')[-1][0].participantBodies]

    def test_participants_limit_a_cut(self):
        self.built(self.two_bodies(participants=['B']))
        self.assertEqual(self.limited(), ['B'])
        self.world, self.core = load()
        self.built(self.two_bodies(participants=['*']))
        self.assertEqual(self.limited(), ['A', 'B'])
        self.world, self.core = load()
        self.assertIn('"C"', self.stopped(self.two_bodies(participants=['C']))['why'])

    def test_participants_limit_a_primitive(self):
        rows = self.two_bodies()[:3]
        rows.append({'id': 5, 'name': 'Hole', 'type': 'cylinder', 'base': [0, 0, 0],
                     'radius': '1 mm', 'height': '2 mm', 'operation': 'cut',
                     'participants': ['A']})
        self.built(rows)
        self.assertEqual(self.limited(), ['A'])

    def test_shape_changing_settings_are_refused_or_neutral(self):
        identity = [[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]
        self.built([circle_sketch(), extrude(touching='separate', profile_frame=identity)])
        moved = [row[:] for row in identity]
        moved[0][3] = 5
        for key, value in (('touching', 'one_body'), ('keep_removed', True),
                           ('profile_frame', moved)):
            self.world, self.core = load()
            stop = self.stopped([circle_sketch(), extrude(**{key: value})])
            self.assertIn(key, stop['why'])

    def test_an_uncertain_piece_is_never_guessed(self):
        ctx = self.core['Ctx'](None, None, None, None)
        ctx.bodies = {'A': object(), 'B': object()}
        ctx.uncertain.add('A')
        with self.assertRaises(self.core['Unsupported']):
            ctx.body('A')
        self.assertIs(ctx.body('B'), ctx.bodies['B'])


class Helpers(Run):
    """What the handlers in more.py rely on beyond `ctx`'s basic methods."""

    def test_loaded_with_more_the_helpers_are_there(self):
        more = os.path.join(os.path.dirname(CORE), 'more.py')
        with open(more, encoding='utf-8') as stream:
            exec(compile(stream.read(), more, 'exec'), self.core)
        ctx = self.core['Ctx'](None, None, None, None)
        self.assertEqual(ctx.sketches, {})
        self.assertEqual(ctx.notes, [])

        def arguments(function):
            return list(inspect.signature(function).parameters)

        self.assertEqual(arguments(self.core['select_profiles']), ['ctx', 'info', 'selection'])
        self.assertEqual(arguments(ctx.line3d), ['origin', 'direction', 'label'])
        self.assertEqual(arguments(ctx.body), ['name'])
        self.assertEqual(arguments(ctx.body_tokens), [])
        info = self.core['SketchInfo']
        for name in ('model', 'curve_id'):
            self.assertTrue(callable(getattr(info, name)), name)


class Selections(Run):
    def rings(self):
        row = circle_sketch()
        row['sketch']['curves'].append({'id': 'c2', 'type': 'circle', 'c': 0, 'r': 1})
        return row

    def profile_ids(self, selection):
        self.built([self.rings(), extrude(profiles=selection)])
        chosen = self.world.named('extrude.add')[-1][0].profile
        return [len(p.profileLoops) for p in chosen]

    def test_the_named_region_and_no_other(self):
        self.assertEqual(self.profile_ids({'type': 'curves', 'loops': [['c1']]}), [2])

    def test_whole_boundaries(self):
        self.assertEqual(self.profile_ids({'type': 'whole_boundaries', 'profiles': [
            {'outer': ['c2'], 'holes': []}]}), [1])

    def test_a_point_picks_one_region(self):
        self.assertEqual(self.profile_ids({'type': 'points', 'points': [[0, 1.5]]}), [2])

    def test_an_unmatched_loop_stops(self):
        stop = self.stopped([self.rings(), extrude(
            profiles={'type': 'curves', 'loops': [['gone']]})])
        self.assertIn('could not be matched', stop['why'])


class Other(Run):
    def revolve(self, **more):
        row = {'id': 2, 'name': 'Turn', 'type': 'revolve', 'sketch': 1,
               'profiles': {'type': 'all'}, 'operation': 'new_body', 'angle': '90 deg',
               'axis': {'type': 'line', 'origin': [0, 0, 0], 'dir': [0, 1, 0]}}
        row.update(more)
        sketch = circle_sketch()
        sketch['sketch']['points'][0]['pos'] = [10, 0]
        return [sketch, row]

    def test_revolve_sweeps_toward_the_sketch_normal(self):
        # A right-hand turn about +Y moves a point at +X toward -Z, against the XY normal.
        self.built(self.revolve(convention='sketch_normal'))
        self.assertEqual(self.world.named('setAngleExtent'), [(False, '-(90 deg)')])
        self.world, self.core = load()
        self.built(self.revolve(symmetric=True, axis={'type': 'world', 'axis': 'Y'}))
        self.assertEqual(self.world.named('setAngleExtent'), [(True, '(90 deg) / 2')])

    def test_primitives(self):
        rows = [
            {'id': 1, 'name': 'B', 'type': 'box', 'corner': [0, 0, 2], 'length': 'L',
             'width': '4 mm', 'height': '3 mm', 'operation': 'new_body'},
            {'id': 2, 'name': 'C', 'type': 'cylinder', 'base': [0, 0, 0], 'radius': '2 mm',
             'height': '3 mm', 'operation': 'join'},
            {'id': 3, 'name': 'S', 'type': 'sphere', 'center': [0, 0, 1], 'radius': '2 mm',
             'operation': 'cut'},
            {'id': 4, 'name': 'T', 'type': 'torus', 'center': [0, 0, 0], 'major': '9 mm',
             'minor': '1 mm', 'operation': 'join'}]
        result = self.built(rows, parameters=[parameter('L', '5 mm', value=5.0)])
        self.assertEqual(result['dropped_constraints'], 0)
        self.assertEqual([d[0].parameter.expression for d in self.world.named('dimension')],
                         ['2 * (2 mm)', '2 mm', '2 * (1 mm)'])
        names = [getattr(e, 'name') for e in self.design.timeline.entries]
        for name in ('B', 'C', 'S', 'T'):
            self.assertIn(name, names)

    def test_combine_planes_and_axes(self):
        rows = [circle_sketch(), extrude(body_names=['A']),
                extrude(ident=3, body_names=['B']) | {'name': 'Second'},
                {'id': 4, 'name': 'Join', 'type': 'combine', 'target': 'A', 'tools': ['B'],
                 'operation': 'join', 'keep_tools': True},
                {'id': 5, 'name': 'P', 'type': 'construction_plane',
                 'plane': {'type': 'offset', 'base': XY, 'distance': '2 mm'}},
                circle_sketch(6, plane={'type': 'construction', 'feature': 5}, name='on P'),
                {'id': 7, 'name': 'X', 'type': 'construction_axis', 'def': {
                    'type': 'two_points', 'a': {'type': 'origin'},
                    'b': {'type': 'point', 'p': [0, 0, 5]}}}]
        self.built(rows)
        self.assertTrue(self.world.named('combine.add')[0][0].isKeepToolBodies)


STEP = 'ISO-10303-21;\nEND-ISO-10303-21;\n'
EXPECTED = {'volume_mm3': 20.0, 'area_mm2': 88.0, 'bbox_mm': [[-2, -2, 0], [2, 2, 5]]}


class Runner(Run):
    def test_matching_measures(self):
        result = self.built([circle_sketch(), extrude()], step=STEP, expected=EXPECTED)
        self.assertTrue(result['ok'], result)
        self.assertEqual(self.world.messages, [])

    def test_a_difference_is_named(self):
        result = self.built([circle_sketch(), extrude()],
                            expected=dict(EXPECTED, volume_mm3=21.0))
        self.assertEqual(result['differs'], ['volume'])
        self.assertIn('DIFFERS', self.core['message'](result))

    def test_without_saved_measures_the_shape_is_measured_and_removed(self):
        result = self.built([circle_sketch(), extrude()], step=STEP)
        self.assertEqual(result['differs'], [])
        self.assertEqual(self.world.named('importToTarget'), [(STEP,)])
        self.assertEqual(len(self.design.rootComponent.bRepBodies), 1)
        self.assertEqual(self.design.timeline.count, 2)

    def test_a_failed_step_is_removed_and_the_finished_shape_imported(self):
        self.world.reject.add('setAngleExtent')
        rows = [circle_sketch(), extrude(),
                {'id': 3, 'name': 'Ball', 'type': 'sphere', 'center': [0, 0, 0],
                 'radius': '1 mm', 'operation': 'join'}]
        result = self.run_rows(rows, step=STEP, expected=EXPECTED)
        self.assertEqual(result['stopped']['step'], 'Ball')
        self.assertTrue(result['finished_shape'])
        self.assertEqual(result['differs'], [])
        self.assertFalse(result['ok'])
        # The sketch, the extrude, and the import; the sphere's own sketch is gone.
        self.assertEqual(self.design.timeline.count, 3)
        first, imported = self.design.rootComponent.bRepBodies
        self.assertEqual((first.isLightBulbOn, imported.isLightBulbOn), (False, True))

    def test_unknown_step_and_stop_from_the_writer(self):
        stop = self.stopped([{'id': 1, 'name': 'N', 'type': 'nothing_known'}])
        self.assertEqual(stop['step'], 'N')
        self.world, self.core = load()
        stop = self.stopped([circle_sketch()], stop={'step': 'Later', 'why': 'not mapped'})
        self.assertEqual(stop['step'], 'Later')

    def test_a_misspelled_call_fails(self):
        design = fake_adsk.make_design()
        with self.assertRaises(AttributeError):
            design.rootComponent.sketchs
        with self.assertRaises(AttributeError):
            design.rootComponent.sketch = None


if __name__ == '__main__':
    unittest.main()
