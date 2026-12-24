"""Behavior that must follow SolidCraft, the checks after each step, and the result file."""
import ast
import hashlib
import importlib.util
import json
import os
import pathlib
import tempfile
import unittest

from test_core import CORE, XY, Run, circle_sketch, extrude, fake_adsk, load, parameter, square

MORE = os.environ.get('DUTCHMAN_MORE_PY') or os.path.join(os.path.dirname(CORE), 'more.py')
BOX = [[-2.0, -2.0, 0.0], [2.0, 2.0, 5.0]]


def sketches(design):
    return [e for e in design.timeline.entries if isinstance(e, fake_adsk.Sketch)]


def linked_square(with_circle=True):
    sketch = square()
    data = sketch['sketch']
    data['links'] = [{'id': 'k', 'kind': 'project'}]
    for curve in data['curves']:
        curve['link'] = 'k'
    if with_circle:
        data['points'].append({'id': 'mid', 'pos': [5, 5]})
        data['curves'].append({'id': 'c1', 'type': 'circle', 'c': 4, 'r': 2})
    return sketch


class Profiles(Run):
    def chosen(self, sketch, selection):
        self.built([sketch, extrude(profiles=selection)])
        spec = self.world.named('extrude.add')[0][0]
        profile = spec.profile
        chosen = profile.items if isinstance(profile, fake_adsk.ObjectCollection) else [profile]
        return [[len(loop.profileCurves) for loop in p.profileLoops] for p in chosen]

    def test_all_leaves_projected_curves_out(self):
        self.assertEqual(self.chosen(linked_square(), {'type': 'all'}), [[1]])

    def test_all_uses_projected_curves_when_nothing_else_closes(self):
        self.assertEqual(self.chosen(linked_square(False), {'type': 'all'}), [[4]])

    def test_an_explicit_pick_may_use_projected_curves(self):
        pick = {'type': 'curves', 'loops': [['l0', 'l1', 'l2', 'l3']]}
        self.assertEqual(self.chosen(linked_square(), pick), [[4, 1]])


class Ends(Run):
    def through(self, **extent):
        self.world, self.core = load()
        self.built([circle_sketch(), extrude(dict({'distance': '-5 mm', 'through_all': True,
                                                   'direction': 'positive'}, **extent))])
        return self.extent()

    def test_a_negative_saved_distance_turns_through_all_round(self):
        self.assertEqual(self.through()[2], 'negative')
        self.assertEqual(self.through(direction='negative')[2], 'positive')
        self.assertEqual(self.through(through_all_by_direction=True)[2], 'positive')

    def test_it_turns_side_one_of_two_round(self):
        name, one, two = self.through(distance2='2 mm')[:3]
        self.assertEqual((name, one.kind, two.kind),
                         ('setTwoSidesExtent', 'distance', 'through_all'))

    def test_to_object_goes_where_the_face_is(self):
        # A face below the sketch is reached backward even though the row says positive.
        for level, way in ((9, 'positive'), (-9, 'negative')):
            self.world, self.core = load()
            self.core['Ctx'].face_at = lambda ctx, point: 'face'
            self.built([circle_sketch(), extrude({'to': [0, 0, level], 'direction': 'positive'})])
            self.assertEqual(self.extent()[2], way)

    def test_a_join_up_to_a_face_of_a_body_apart_is_fusions_own_join(self):
        # A post up to the underside of a lid. Fusion 2707.1.38 made one body of 10261.946711
        # mm3 with 8 faces this way, where SolidCraft has 10261.946711 and 8.
        self.world, self.core = load()
        self.core['Ctx'].face_at = lambda ctx, point: 'face'
        self.built([circle_sketch(), extrude(
            {'distance': '0', 'direction': 'positive', 'to': [0, 0, 20], 'to_body_apart': True},
            operation='join')])
        call, end = self.extent()[0], self.extent()[1]
        self.assertEqual((call, end.kind), ('setOneSideExtent', 'to'))
        self.assertIsNone(self.world.named('extrude.add')[-1][0].participantBodies)


class Revolves(Run):
    def turn(self, sketch, axis, **more):
        self.world, self.core = load()
        row = {'id': 2, 'name': 'Turn', 'type': 'revolve', 'sketch': 1,
               'profiles': {'type': 'all'}, 'operation': 'new_body', 'angle': '90 deg',
               'convention': 'sketch_normal', 'axis': axis}
        row.update(more)
        self.built([sketch, row])
        return self.world.named('setAngleExtent')[0]

    def sketch(self, extra=()):
        sketch = circle_sketch()
        sketch['sketch']['points'][0]['pos'] = [10, 0]
        for points in extra:
            data = sketch['sketch']
            first = len(data['points'])
            data['points'] += [{'id': 'x%d' % (first + i), 'pos': p}
                               for i, p in enumerate(points)]
            data['curves'].append({'id': 'axis%d' % first, 'type': 'line', 'a': first,
                                   'b': first + 1})
        return sketch

    def test_only_the_region_decides_the_sign(self):
        # A long open line on the far side of the axis is drawn but bounds no region.
        axis = {'type': 'line', 'origin': [0, 0, 0], 'dir': [0, 1, 0]}
        self.assertEqual(self.turn(self.sketch([([-50, 0], [-50, 1])]), axis),
                         (False, '-(90 deg)'))

    def test_the_direction_of_the_axis_entity_decides_the_sign(self):
        axis = {'type': 'sketch_line', 'curve': 'axis1', 'origin': [0, 0, 0], 'dir': [0, 1, 0]}
        self.assertEqual(self.turn(self.sketch([([0, 0], [0, 5])]), axis), (False, '-(90 deg)'))
        # The same row, with the line in the sketch drawn the other way.
        self.assertEqual(self.turn(self.sketch([([0, 5], [0, 0])]), axis), (False, '90 deg'))


class Leftovers(Run):
    def rows(self):
        return [circle_sketch(), extrude(),
                {'id': 3, 'name': 'Later', 'type': 'step_from_the_future'}]

    def test_an_empty_import_is_a_failure_and_hides_nothing(self):
        self.world.empty_import = True
        result = self.run_rows(self.rows(), step='STEP')
        self.assertFalse(result['finished_shape'])
        self.assertIn('the import added no body', ' '.join(result['notes']))
        self.assertTrue(all(b.isLightBulbOn for b in self.design.rootComponent.bRepBodies))

    def test_parts_that_cannot_be_removed_are_reported(self):
        self.world.stuck = True
        wrong = measures()
        wrong['steps'][0]['bodies'] = 2
        result = self.run_rows([circle_sketch(), extrude()], expected=wrong)
        self.assertTrue(result['leftovers'])
        self.assertFalse(result['ok'])


class SketchState(Run):
    def test_a_fixed_point_is_fixed(self):
        sketch = circle_sketch()
        sketch['sketch']['points'][0].update(pos=[3, 0], fixed=True)
        self.built([sketch])
        self.assertTrue(sketches(self.design)[0].curves[0].centerSketchPoint.isFixed)

    def test_a_curve_end_on_the_origin_is_held_there(self):
        def joined(ident):
            self.world, self.core = load()
            sketch = square()
            sketch['sketch']['points'][0]['id'] = ident
            self.built([sketch])
            return len(self.world.named('addCoincident'))

        self.assertEqual(joined('origin'), joined('p0') + 1)

    def test_a_changed_radius_counts_as_moved(self):
        curve = fake_adsk.Curve(radius=2.0)
        info = type('Info', (), {'points': {}, 'curves': {0: curve}})
        before = self.core['positions'](info)
        curve.radius = 3.0
        self.assertEqual(self.core['moved'](before), ([], [(curve, 2.0)]))


class Kept(Run):
    """An expression Fusion reads differently, or not at all, is replaced by its number."""

    def rows(self):
        return [circle_sketch(constraints=[
            {'id': 'k1', 'type': 'radius', 'c': 0, 'value': 2, 'param': 'R'}]),
            extrude({'distance': 'R * 3', 'direction': 'positive'})]

    PARAMETERS = [parameter('R', '2 mm', value=2.0), parameter('S', 'R * 2', value=4.0)]

    def test_a_user_parameter_read_differently(self):
        self.world.misread['R_ * 2'] = 9.0
        result = self.built([], parameters=self.PARAMETERS)
        added = {a[0]: a[1] for a in self.design.userParameters.added}
        self.assertEqual(added['R_'], '2 mm')
        self.assertEqual(result['kept_as_numbers'], 1)
        values = [p.expression for p in self.world.made_parameters]
        self.assertIn('4 mm', values)

    def test_a_feature_input_read_differently(self):
        self.world.misread['R_ * 3'] = 9.0
        result = self.built(self.rows(), parameters=self.PARAMETERS[:1])
        self.assertEqual(self.extent()[1].value[0].text, '6 mm')
        self.assertEqual(result['kept_as_numbers'], 1)

    def test_a_dimension_fusion_rejects(self):
        self.world.rejected_expressions.add('R_')
        result = self.built(self.rows(), parameters=self.PARAMETERS[:1])
        self.assertEqual(self.world.named('dimension')[0][0].parameter.expression, '2 mm')
        self.assertGreaterEqual(result['kept_as_numbers'], 1)

    def test_trigonometry_states_its_unit(self):
        ctx = self.core['Ctx'](None, None, None, None)
        found = self.core['Evaluator']('10 mm * sin(30) + (2 + 3) mm', ctx.lookup,
                                       self.core['Defaults']('mm')).value()
        self.assertIn('sin(30 deg)', found.text)
        self.assertNotIn(') mm', found.text)


class NamesBound(Run):
    def two_new_bodies(self, bound):
        def split(ctx, row):
            root = ctx.root
            made = [fake_adsk.body(), fake_adsk.body()]
            root.bRepBodies.extend(made)
            if bound:
                ctx.bodies['A'] = made[0]
                ctx.names_bound = True
            return fake_adsk.Feature(healthState=0, bodies=made)
        self.core['HANDLERS']['two'] = split
        move = {'id': 3, 'name': 'Use', 'type': 'combine', 'target': 'A', 'tools': ['B'],
                'operation': 'join'}
        return [{'id': 1, 'name': 'Two', 'type': 'two', 'body_names': ['A', 'B']}, move]

    def test_bodies_nobody_bound_are_refused_later(self):
        stop = self.stopped(self.two_new_bodies(False))
        self.assertEqual(stop['step'], 'Use')
        self.assertIn('"A"', stop['why'])

    def test_a_handler_that_bound_them_keeps_its_names(self):
        stop = self.stopped(self.two_new_bodies(True))
        self.assertIn('"B"', stop['why'])


def measures(**more):
    found = {'volume_mm3': 20.0, 'area_mm2': 88.0, 'bbox_mm': BOX, 'center_mm': [0, 0, 0],
             'bodies': 1, 'faces': 3, 'steps': [
                 {'id': 2, 'name': 'Solid', 'bodies': 1, 'volume_mm3': 20.0, 'bbox_mm': BOX}]}
    found.update(more)
    return found


class Checks(Run):
    ROWS = [circle_sketch(), extrude()]

    def test_matching_steps_and_shape(self):
        result = self.built(self.ROWS, expected=measures())
        self.assertEqual((result['differs'], result['ok']), ([], True))

    def test_a_step_that_differs_stops_there(self):
        wrong = measures()
        wrong['steps'][0]['volume_mm3'] = 20.001
        result = self.run_rows(self.ROWS, expected=wrong, step='STEP')
        self.assertEqual(result['stopped']['step'], 'Solid')
        self.assertIn('volume', result['stopped']['why'])
        self.assertTrue(result['finished_shape'])
        self.assertEqual([s['outcome'] for s in result['steps']], ['rebuilt', 'failed'])

    def test_a_box_and_a_body_count_that_differ_are_named(self):
        entry = measures()['steps'][0]
        measured = {'volume_mm3': 20.0, 'bodies': 2, 'bbox_mm': [BOX[0], [2.0, 2.0, 5.002]]}
        found = self.core['step_differences'](measured, entry)
        self.assertEqual(found, ['body count (2, not 1)', 'box'])

    def test_no_step_measures_is_said(self):
        result = self.built(self.ROWS, expected=measures(steps=[]))
        self.assertIn('not checked one by one', ' '.join(result['notes']))

    def test_center_and_bodies_count_and_faces_are_only_noted(self):
        result = self.built(self.ROWS, expected=measures(center_mm=[0, 0, 0.01], bodies=2,
                                                         faces=9))
        self.assertEqual(result['differs'], ['center of mass', 'body count'])
        self.assertIn('face count is 3', ' '.join(result['notes']))


class WrongShape(Run):
    """A step without measures of its own can build the wrong shape and not stop."""

    ROWS = [circle_sketch(), extrude()]

    def wrong(self, step='STEP', **more):
        # The rebuilt body measures 30 mm3 instead of 20; the imported one is right.
        volumes = iter([0.03])
        first = {}

        def volume(body):
            if body.entityToken not in first:
                first[body.entityToken] = next(volumes, 0.02)
            return first[body.entityToken]

        self.world.measures['volume'] = volume
        return self.run_rows(self.ROWS, step=step, expected=measures(steps=[]), **more)

    def hidden(self):
        return [not b.isLightBulbOn for b in self.core['all_bodies'](self.design.rootComponent)]

    def said(self, result):
        return self.core['message'](result)

    def test_the_finished_shape_takes_its_place(self):
        result = self.wrong()
        self.assertIsNone(result['stopped'])
        self.assertEqual((result['finished_shape'], result['ok']), (True, False))
        self.assertEqual(result['differs'], ['volume'])
        self.assertEqual(result['volume_mm3'], 20.0)
        self.assertEqual(self.hidden(), [True, False])
        text = self.said(result)
        self.assertIn('rebuilt part DIFFERS from the original in: volume.', text)
        self.assertIn('imported in its place', text)
        self.assertNotIn('match', text)
        self.assertNotIn('Do not use', text)

    def test_without_a_finished_shape_the_part_is_not_to_be_used(self):
        result = self.wrong(step=None)
        self.assertEqual((result['finished_shape'], result['ok']), (False, False))
        self.assertIn('Do not use it as is', self.said(result))
        self.assertIn('There is no finished shape', self.said(result))

    def test_the_steps_without_a_check_are_named(self):
        result = self.wrong()
        self.assertIn('2 steps were not checked one by one: "Profile", "Solid"',
                      result['notes'])

    def test_only_the_first_few_names_are_listed(self):
        rows = [{'id': i, 'name': 'S%d' % i} for i in range(300)]
        note = self.core['unchecked_note']({'rows': rows}, [None] * 300, {0: {}})
        self.assertEqual(note, '299 steps were not checked one by one: "S1", "S2", "S3", "S4", '
                               '"S5", and 294 more')

    def test_an_import_that_fails_is_said_and_is_no_success(self):
        for failure in ('empty_import', 'refuse'):
            with self.subTest(failure):
                self.world, self.core = load()
                if failure == 'refuse':
                    self.world.refuse.add('importToTarget')
                else:
                    self.world.empty_import = True
                result = self.wrong()
                self.assertEqual((result['finished_shape'], result['ok']), (False, False))
                self.assertEqual(result['differs'], ['volume'])
                self.assertTrue(result['import_failed'])
                self.assertEqual(self.hidden(), [False])
                text = self.said(result)
                self.assertIn('could not be brought in', text)
                self.assertIn('Do not use it as is', text)

    def test_measures_taken_from_the_shape_itself_count_too(self):
        # With no stated measures, the imported finished shape is what to compare with.
        volumes = iter([0.03])
        first = {}

        def volume(body):
            if body.entityToken not in first:
                first[body.entityToken] = next(volumes, 0.02)
            return first[body.entityToken]

        self.world.measures['volume'] = volume
        result = self.run_rows(self.ROWS, step='STEP')
        self.assertEqual((result['finished_shape'], result['differs']), (True, ['volume']))
        self.assertEqual(self.hidden(), [True, False])
        self.assertEqual(len(self.world.named('importToTarget')), 2)


class RowMeanings(Run):
    def test_an_axis_from_another_sketch_uses_that_sketchs_line(self):
        def line(ident, x):
            return {'points': [{'id': 'a', 'pos': [x, 0]}, {'id': 'b', 'pos': [x, 5]}],
                    'curves': [{'id': 'axis', 'type': 'line', 'a': 0, 'b': 1,
                                'construction': True}], 'constraints': []}

        holder = {'id': 1, 'name': 'Axis', 'type': 'sketch', 'plane': XY, 'sketch': line(1, -3)}
        profile = circle_sketch(ident=2)
        profile['sketch']['points'][0]['pos'] = [10, 0]
        # The profile's own sketch has a line with the same curve id elsewhere.
        other = line(2, 4)
        profile['sketch']['points'] += other['points']
        profile['sketch']['curves'] += [dict(other['curves'][0], a=1, b=2)]
        turn = {'id': 3, 'name': 'Turn', 'type': 'revolve', 'sketch': 2,
                'profiles': {'type': 'all'}, 'operation': 'new_body', 'angle': '90 deg',
                'axis': {'type': 'sketch_line', 'sketch': 1, 'curve': 'axis'}}
        self.built([holder, profile, turn])
        used = self.world.named('revolve.add')[0][0].axis
        self.assertAlmostEqual(used.worldGeometry.startPoint.x, -0.3)

    def primitives(self):
        return [{'type': 'box', 'corner': [0, 0, 0], 'length': '2 mm', 'width': '2 mm',
                 'height': '2 mm'},
                {'type': 'cylinder', 'base': [0, 0, 0], 'radius': '1 mm', 'height': '2 mm'},
                {'type': 'sphere', 'center': [0, 0, 0], 'radius': '1 mm'},
                {'type': 'torus', 'center': [0, 0, 0], 'major': '3 mm', 'minor': '1 mm'}]

    def steps(self):
        """Every step that takes participants, as the rows after a first body."""
        steps = [([], dict(row, id=3, name='Tool')) for row in self.primitives()]
        steps.append(([], extrude(ident=3)))
        profile = circle_sketch(ident=2)
        profile['sketch']['points'][0]['pos'] = [10, 0]
        steps.append(([profile], {'id': 3, 'name': 'Turn', 'type': 'revolve', 'sketch': 2,
                                  'angle': '360 deg', 'profiles': {'type': 'all'},
                                  'axis': {'type': 'world', 'axis': 'Y'}}))
        return steps

    def run_step(self, before, row, **more):
        self.world, self.core = load()
        first = [circle_sketch(), extrude(body_names=['A']),
                 extrude(ident=9, body_names=['B'])]
        return self.run_rows(first + before + [dict(row, operation='cut', **more)])

    def limited_to(self):
        spec = [call[0] for name in ('extrude.add', 'revolve.add')
                for call in self.world.named(name)][-1]
        return [body.name for body in spec.participantBodies]

    def test_participants_limit_every_step_that_takes_them(self):
        for before, row in self.steps():
            for key in ('participants', 'targets'):
                if key == 'targets' and row['type'] not in ('extrude', 'revolve'):
                    continue
                with self.subTest(row['type'], key=key):
                    result = self.run_step(before, row, **{key: ['B']})
                    self.assertIsNone(result['stopped'])
                    self.assertEqual(self.limited_to(), ['B'])
            with self.subTest(row['type'], key='*'):
                result = self.run_step(before, row, participants=['*'])
                self.assertIsNone(result['stopped'])
                self.assertEqual(self.limited_to(), ['A', 'B'])

    def test_a_setting_that_is_not_applied_is_refused_by_name(self):
        for before, row in self.steps():
            keys = ['references']
            if row['type'] not in ('extrude', 'revolve'):
                keys.append('targets')
            for key in keys:
                with self.subTest(row['type'], key=key):
                    result = self.run_step(before, row, **{key: ['B']})
                    self.assertIn('setting "%s"' % key, result['stopped']['why'])

    def gapped(self, gap, constraints=()):
        """A square whose every corner is two points `gap` mm apart."""
        corners = [[0, 0], [10, 0], [10, 10], [0, 10]]
        points, curves = [], []
        for i in range(4):
            a, b = corners[i], corners[(i + 1) % 4]
            points += [{'id': 's%d' % i, 'pos': [a[0] + gap, a[1]]}, {'id': 'e%d' % i, 'pos': b}]
            curves.append({'id': 'l%d' % i, 'type': 'line', 'a': 2 * i, 'b': 2 * i + 1})
        return {'id': 1, 'name': 'Gaps', 'type': 'sketch', 'plane': XY, 'sketch': {
            'points': points, 'curves': curves, 'constraints': list(constraints)}}

    def test_ends_that_lie_together_make_one_loop(self):
        result = self.built([self.gapped(5e-5), extrude()])
        self.assertEqual(len(self.world.named('addCoincident')), 4)
        self.assertEqual(result['dropped_constraints'], 0)
        self.world, self.core = load()
        self.assertIn('no closed region', self.stopped([self.gapped(3e-4), extrude()])['why'])

    def test_a_saved_coincidence_is_not_added_twice(self):
        self.built([self.gapped(0, [{'id': 'k', 'type': 'coincident', 'p': 1, 'q': 2}])])
        self.assertEqual(len(self.world.named('addCoincident')), 4)


class OtherAxes(Run):
    """Nothing may rest on which way the axes of a sketch on an origin plane point."""

    def built_points(self, flip):
        self.world, self.core = load()
        self.world.flip_xz = flip
        sketch = square()
        sketch['plane'] = {'type': 'origin', 'name': 'XZ'}
        self.built([sketch, extrude()])
        made = sketches(self.design)[0]
        ends = sorted(tuple(round(v, 6) for v in (p.x, p.y, p.z)) for curve in made.curves
                      for p in (made.sketchToModelSpace(curve.startSketchPoint.geometry),))
        return ends, self.extent()[2]

    def test_the_geometry_and_the_direction_are_the_same(self):
        points, way = self.built_points(False)
        other, turned = self.built_points(True)
        self.assertEqual(points, other)
        self.assertNotEqual(way, turned)


class Hostile(Run):
    NAMES = ['"""\nimport shutil\n"""', "'; __import__('os') #", 'back\\slash\\', '{0} {braces}',
             'line\u2028end\u2029', 'lone\ud800surrogate\udfff', '__import__']

    def test_names_stay_plain_data(self):
        for name in self.NAMES:
            with self.subTest(name=repr(name)):
                self.world, self.core = load()
                sketch = circle_sketch(name=name)
                row = extrude(name=name, body_names=[name])
                data = {'name': name, 'rows': [sketch, row], 'stop': None,
                        'parameters': [parameter(name, '2 mm', value=2.0)]}
                # As the writer embeds it: a string literal that is parsed back.
                literal = json.dumps(json.dumps(data))
                loaded = eval('json.loads(%s)' % literal, {'json': json})
                result = self.run_rows(loaded['rows'], parameters=loaded['parameters'])
                self.assertIsNone(result['stopped'], result['stopped'])
                self.assertEqual([s['name'] for s in result['steps']], [name, name])
                for added in self.design.userParameters.added:
                    self.assertRegex(added[0], r'^[A-Za-z_][A-Za-z0-9_]*$')


class FileAccess(unittest.TestCase):
    """The script writes its temporary STEP file and the result file, and nothing else."""

    ALLOWED = {'adsk.core', 'adsk.fusion', 'json', 'math', 'os', 're', 'sys', 'tempfile',
               'traceback'}
    FILES = {'import_step': {'os.fdopen', 'tempfile.mkstemp', 'os.unlink'},
             'write_result': {'open'}, 'result_path': {'os.environ'}}

    def test_imports_and_file_calls(self):
        source = ''
        for path in (CORE, MORE):
            with open(path, encoding='utf-8') as stream:
                source += stream.read() + '\n'
        tree = ast.parse(source)
        imported = set()
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                imported.update(alias.name for alias in node.names)
            elif isinstance(node, ast.ImportFrom):
                imported.add(node.module)
        self.assertLessEqual(imported, self.ALLOWED)
        owner = {}
        for function in ast.walk(tree):
            if isinstance(function, ast.FunctionDef):
                for node in ast.walk(function):
                    owner[node] = function.name
        for node in ast.walk(tree):
            if isinstance(node, ast.Name):
                self.assertNotIn(node.id, {'eval', 'exec', 'compile', '__import__', 'input',
                                           '__builtins__'})
                if node.id == 'open':
                    self.assertEqual(owner.get(node), 'write_result')
            if isinstance(node, ast.Attribute) and isinstance(node.value, ast.Name) \
                    and node.value.id in ('os', 'tempfile'):
                used = '%s.%s' % (node.value.id, node.attr)
                self.assertIn(used, self.FILES.get(owner.get(node), set()), used)
            if isinstance(node, ast.Attribute) and isinstance(node.value, ast.Name) \
                    and node.value.id == 'sys':
                self.assertNotIn(node.attr, {'modules', 'path'})


class ResultFile(Run):
    REQUIRED = {'schema', 'target', 'design', 'script_id', 'steps', 'finished_shape',
                'volume_mm3', 'area_mm2', 'bbox_mm', 'center_mm', 'bodies', 'faces'}

    def test_the_fields_of_the_contract(self):
        self.core['DUTCHMAN_SCRIPT_ID'] = 'ab' * 32
        rows = [circle_sketch(), extrude(), extrude(ident=3, name='Off', suppressed=True),
                {'id': 4, 'name': 'Later', 'type': 'step_from_the_future'},
                extrude(ident=5, name='Last')]
        result = self.run_rows(rows)
        self.assertLessEqual(self.REQUIRED, set(result))
        self.assertEqual(result['script_id'], 'ab' * 32)
        self.assertIs(result['finished_shape'], False)
        self.assertEqual([(s['id'], s['outcome']) for s in result['steps']],
                         [(1, 'rebuilt'), (2, 'rebuilt'), (4, 'failed'), (5, 'not_run')])
        self.assertEqual([bool(s['reason']) for s in result['steps']],
                         [False, False, True, False])
        self.assertEqual((result['bodies'], result['faces']), (1, 3))
        self.assertEqual(result['bbox_mm'], BOX)


class SharedExpressions(unittest.TestCase):
    """The table of what SolidCraft makes of expressions, which the reader can use too."""

    def test_the_same_values_and_refusals(self):
        world, core = load()
        path = os.path.join(os.path.dirname(__file__), '..', '..', '..', 'dutchman-solidcraft',
                            'tests', 'expressions.json')
        with open(path, encoding='utf-8') as stream:
            table = json.load(stream)
        known = {p['name']: p for p in table['parameters']}

        def evaluate(expression, unit, depth=0):
            dims = core['kind_of'](unit)[0]
            return core['Evaluator'](expression, lookup, core['Defaults'](unit),
                                     depth=depth).of_kind(dims), dims

        def lookup(name, depth=0):
            if name not in known:
                raise core['Unsupported']('unknown parameter')
            found, dims = evaluate(known[name]['expression'], known[name]['unit'], depth)
            return found.v, dims

        wrong = []
        for case in table['cases']:
            try:
                found, dims = evaluate(case['expression'], case['unit'])
                value = found.v / core['RADIANS'] if dims == core['ANGLE'] else found.v
            except core['Unsupported']:
                value = None
            expected = case.get('value')
            if (value is None) != (expected is None) or (
                    value is not None
                    and abs(value - expected) > 1e-9 * max(1.0, abs(expected))):
                wrong.append((case['expression'], case['unit'], value, expected))
        self.assertEqual(wrong, [])


COVERAGE = os.environ.get('DUTCHMAN_COVERAGE_SCRIPT') or os.path.join(
    os.path.dirname(CORE), '..', '..', '..', '..', 'scripts', 'rebuild-coverage.py')


def written_script(data, expected):
    """A script laid out as the writer lays it out, with its id line."""
    head = ''
    for path in (CORE, MORE):
        with open(path, encoding='utf-8') as stream:
            head += stream.read() + '\n'
    body = ('\n\nDESIGN = json.loads(%s)\nFINISHED_STEP = None\nEXPECTED = json.loads(%s)\n'
            '\n\ndef run(context):\n    run_rebuild(context, DESIGN, FINISHED_STEP, EXPECTED)\n'
            % (json.dumps(json.dumps(data)), json.dumps(json.dumps(expected))))
    ident = hashlib.sha256((head + body).encode('utf-8')).hexdigest()
    return head + "DUTCHMAN_SCRIPT_ID = '%s'\n" % ident + body, ident


@unittest.skipUnless(os.path.isfile(COVERAGE), 'the coverage script is not here')
class CoverageReads(unittest.TestCase):
    def test_a_result_from_the_script_counts(self):
        spec = importlib.util.spec_from_file_location('coverage_script', COVERAGE)
        coverage = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(coverage)
        data = {'name': 'Part', 'rows': [circle_sketch(), extrude()], 'parameters': [],
                'stop': None}
        expected = measures()
        script, ident = written_script(data, expected)
        world, core = load()
        with tempfile.TemporaryDirectory() as folder:
            folder = pathlib.Path(folder)
            path = folder / 'part.py'
            path.write_bytes(script.encode('utf-8'))
            identity = coverage.script_identity(path)
            self.assertEqual(identity['script_id'], ident)
            namespace = {'__name__': 'part'}
            exec(compile(script, 'part.py', 'exec'), namespace)
            world.runtime = namespace
            namespace['run']({'result_path': str(folder / 'result.json')})
            warnings = []
            results = coverage.load_results(folder, warnings)
        self.assertEqual(warnings, [])
        result = results[('fusion', 'Part')]
        records = [{'id': '1', 'name': 'Profile', 'outcome': 'written', 'reason': ''},
                   {'id': '2', 'name': 'Solid', 'outcome': 'written', 'reason': ''}]
        note = coverage.apply_result(records, result, expected, identity, 'fusion', True)
        self.assertEqual(note, '')
        self.assertEqual([r['outcome'] for r in records], ['matched', 'matched'])


if __name__ == '__main__':
    unittest.main()
