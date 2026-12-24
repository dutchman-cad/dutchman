"""Holes placed by formulas or edges, patterns with a list of spacings, the primitives and
steps beyond the first set, and imported bodies, on the fake API."""
import types
import unittest

from test_behavior import MORE
from test_core import XY, circle_sketch, fake_adsk, load, parameter, Run

SIZE = [[-2.0, -1.5, 0.0], [2.0, 1.5, 1.0]]  # cm


def both():
    world, core = load()
    with open(MORE, encoding='utf-8') as stream:
        exec(compile(stream.read(), MORE, 'exec'), core)
    return world, core


def box(ident=1, **more):
    row = {'id': ident, 'name': 'Block', 'type': 'box', 'corner': [0, 0, 5], 'centred': True,
           'length': '40', 'width': '30', 'height': '10', 'operation': 'new_body'}
    row.update(more)
    return row


class Gaps(Run):
    def setUp(self):
        self.world, self.core = both()

    def solid(self):
        """A 40 x 30 x 10 box whose faces and edges answer picks."""
        faces, edges = fake_adsk.box_solid(*SIZE)
        owner = fake_adsk.body()
        for one in faces + edges:
            one.body = owner
        for edge in edges:
            start, end = edge.startVertex.geometry, edge.endVertex.geometry
            middle = fake_adsk.Point3D.create((start.x + end.x) / 2, (start.y + end.y) / 2,
                                              (start.z + end.z) / 2)
            edge.faces = []
            for face in faces:
                ok, uv = face.evaluator.getParameterAtPoint(middle)
                if ok and face.evaluator.isParameterOnFace(uv):
                    edge.faces.append(face)
        low, high = SIZE
        owner.coil = lambda at: all(a < value < b for a, value, b in zip(
            low, (at.x, at.y, at.z), high))
        self.world.solid = (faces, edges)
        return faces, edges

    def specs(self, call):
        return [spec for spec, in self.world.named(call)]

    def dimensions(self):
        return [p.expression for p in self.design.rootComponent.modelParameters.items]


class CylinderFaces(unittest.TestCase):
    def test_a_cylindrical_face_answers_its_radius(self):
        world, _ = both()
        owner = types.SimpleNamespace(com=(0.0, 0.0, 0.0), entityToken='b')
        self.assertEqual(fake_adsk.face_of(owner, (0, 0, 1)).geometry.radius, world.face_radius)


class HolePositions(Gaps):
    def hole(self, **more):
        row = {'id': 2, 'name': 'Bore', 'type': 'hole', 'diameter': '4', 'depth': '5',
               'direction': [0, 0, -1], 'position': [1, 1, 10], 'hole': {'type': 'simple'}}
        row.update(more)
        self.solid()
        return self.run_rows([row], parameters=[parameter('a', '15 mm'),
                                                parameter('b', '-4 mm')])

    def test_formulas_become_dimensions_of_a_position_sketch(self):
        result = self.hole(at=['a / 2', 'b', 10])
        self.assertIsNone(result['stopped'], result['stopped'])
        self.assertEqual(len(self.world.named('setPositionBySketchPoints')), 1)
        self.assertEqual(self.world.named('setPositionByPoint'), [])
        self.assertIn('a / 2', self.dimensions())
        # A coordinate below the sketch origin is dimensioned by its distance.
        self.assertIn('-(b)', self.dimensions())
        self.assertFalse([note for note in result['notes'] if 'lost' in note])

    def test_a_formula_that_gives_zero_is_said_to_be_lost(self):
        result = self.hole(at=['a / 2', 'b + 4 mm', 10])
        self.assertIsNone(result['stopped'], result['stopped'])
        self.assertTrue([note for note in result['notes'] if 'lost for Y' in note])

    def test_a_position_of_numbers_stays_a_point_on_the_face(self):
        result = self.hole(at=['7.5', 4, 10])
        self.assertIsNone(result['stopped'], result['stopped'])
        self.assertEqual(len(self.world.named('setPositionByPoint')), 1)

    def test_two_edges_place_the_hole_by_their_offsets(self):
        result = self.hole(position=[-12, -8, 10],
                           references=[{'distance': '8', 'edge': [-20, 0, 10]},
                                       {'distance': '7', 'edge': [0, -15, 10]}])
        self.assertIsNone(result['stopped'], result['stopped'])
        self.assertEqual(self.world.named('setPositionByPlaneAndOffsets'), [('8 mm', '7 mm')])

    def test_one_edge_is_refused(self):
        result = self.hole(references=[{'distance': '8', 'edge': [-20, 0, 10]}])
        self.assertIn('two straight edges', result['stopped']['why'])


class ListedPatterns(Gaps):
    def pattern(self, **layout):
        pin = {'id': 1, 'name': 'Pin', 'type': 'cylinder', 'base': [0, 0, 0], 'radius': '2',
               'height': '6', 'operation': 'new_body'}
        row = {'id': 2, 'name': 'Row', 'type': 'pattern', 'features': [1],
               'pattern': dict({'type': 'rectangular', 'dir1': [1, 0, 0], 'count1': '5',
                                'distance1': 'count_list', 'spacing1': '5 mm',
                                'spacing_list1': ['a', '9']}, **layout)}
        # The fake builds no copies, so there are no new bodies to name.
        self.core['_more_name_seed_copies'] = lambda *args: None
        return self.run_rows([pin, row], parameters=[parameter('a', '5 mm')])

    def runs(self):
        return [(spec.quantity.text, spec.distance.text)
                for spec in self.specs('rectangular.add')]

    def test_each_run_of_copies_is_a_pattern_of_the_lists_own_spacings(self):
        result = self.pattern()
        self.assertIsNone(result['stopped'], result['stopped'])
        # Copies at 5, 14, 19, and 28: the one at 28 is twice the way to the one at 14.
        self.assertEqual(self.runs(), [
            ('2', '1 * (a)'), ('3', '1 * (a) + (1 * (9)) * (1 mm)'),
            ('2', '2 * (a) + (1 * (9)) * (1 mm)')])

    def test_one_spacing_is_one_pattern(self):
        self.assertIsNone(self.pattern(spacing_list1=['8'], count1='4')['stopped'])
        self.assertEqual(self.runs(), [('4', '(1 * (8)) * (1 mm)')])

    def test_a_skipped_copy_is_not_built(self):
        self.assertIsNone(self.pattern(skip=[[[0, 2, 0]]])['stopped'])
        self.assertEqual(self.runs(), [
            ('2', '1 * (a)'), ('2', '2 * (a) + (1 * (9)) * (1 mm)'),
            ('2', '2 * (a) + (2 * (9)) * (1 mm)')])

    def test_two_directions_are_refused(self):
        result = self.pattern(dir2=[0, 1, 0], count2='2', spacing2='10')
        self.assertIn('two directions', result['stopped']['why'])
        self.assertEqual(self.world.named('rectangular.add'), [])

    def test_a_spacing_of_nothing_is_refused(self):
        self.assertIn('greater than zero',
                      self.pattern(spacing_list1=['8', '0'])['stopped']['why'])


class Primitives(Gaps):
    def test_a_cone_is_a_revolved_outline_with_its_sizes(self):
        row = {'id': 1, 'name': 'Cone', 'type': 'cone', 'base': [0, 0, 0], 'radius': '8',
               'top_radius': '4', 'height': 'h', 'operation': 'new_body'}
        self.built([row], parameters=[parameter('h', '12 mm')])
        self.assertEqual(len(self.world.named('revolve.add')), 1)
        for size in ('8 mm', '4 mm', 'h'):
            self.assertIn(size, self.dimensions())

    def test_a_cone_with_a_point_has_three_corners(self):
        row = {'id': 1, 'name': 'Tip', 'type': 'cone', 'base': [0, 0, 0], 'radius': '8',
               'top_radius': '0', 'height': '12', 'operation': 'new_body'}
        self.built([row])
        self.assertEqual(len(self.world.named('addDistanceDimension')), 2)

    def wedge(self, **more):
        row = {'id': 1, 'name': 'Wedge', 'type': 'wedge', 'corner': [20, 0, 0], 'length': '20',
               'width': '10', 'height': '8', 'top_x_min': '5', 'top_x_max': '15',
               'top_z_min': '0', 'top_z_max': '8', 'operation': 'new_body'}
        row.update(more)
        return row

    def test_a_wedge_is_what_two_prisms_share(self):
        self.built([self.wedge()])
        specs = self.specs('extrude.add')
        self.assertEqual([spec.operation for spec in specs], ['new', 'intersect'])
        self.assertEqual(len(specs[1].participantBodies), 1)
        for size in ('20 mm', '10 mm', '5 mm', '15 mm', '8 mm'):
            self.assertIn(size, self.dimensions())

    def test_a_backward_span_and_a_turn_are_refused(self):
        self.assertIn('backward', self.stopped([self.wedge(top_x_min='16')])['why'])
        self.world, self.core = both()
        turn = [[1, 0, 0], [0, 1, 0], [0, 0, 1]]
        self.assertIn('turned', self.stopped([self.wedge(turn=turn)])['why'])


class Steps(Gaps):
    def test_a_pipe_is_fusions_pipe(self):
        sketch = circle_sketch()
        sketch['sketch']['points'] = [{'id': 'p1', 'pos': [0, 0]}, {'id': 'p2', 'pos': [0, 20]}]
        sketch['sketch']['curves'] = [{'id': 'l1', 'type': 'line', 'a': 0, 'b': 1}]
        row = {'id': 2, 'name': 'Tube', 'type': 'pipe', 'path_sketch': 1, 'path': ['l1'],
               'diameter': '10', 'wall': '2', 'operation': 'new_body'}
        self.built([sketch, row])
        spec = self.specs('pipe.add')[0]
        self.assertEqual((spec.sectionSize.text, spec.isHollow, spec.sectionThickness.text),
                         ('10 mm', True, '2 mm'))
        self.world, self.core = both()
        self.assertIn('wall', self.stopped([sketch, dict(row, wall='5')])['why'])

    def scale(self, **more):
        row = {'id': 2, 'name': 'Double', 'type': 'scale', 'bodies': ['Body1'], 'factor': '2',
               'origin': [0, 0, 0]}
        row.update(more)
        return row

    def test_a_scale_about_the_origin_and_one_per_axis(self):
        self.built([box(body_names=['Body1']), self.scale()])
        spec = self.specs('scale.add')[0]
        self.assertEqual((spec.point, spec.factor, spec.factors), ('origin point', '2', None))
        self.world, self.core = both()
        self.built([box(body_names=['Body1']),
                    self.scale(origin=[40, 0, 0], factors=['2', '1', '0.5'])])
        spec = self.specs('scale.add')[0]
        self.assertEqual(spec.factors, ('2', '1', '0.5'))
        self.assertIsInstance(spec.point, fake_adsk.SketchPoint)

    def test_a_scale_about_the_center_of_the_body_is_refused(self):
        stop = self.stopped([box(body_names=['Body1']), self.scale(about={'type': 'centre'})])
        self.assertIn('about', stop['why'])

    def emboss(self, deboss=False):
        sketch = circle_sketch(ident=2, plane={'type': 'offset', 'base': XY, 'distance': '14'})
        row = {'id': 3, 'name': 'Raised', 'type': 'emboss', 'sketch': 2,
               'profiles': {'type': 'all'}, 'depth': '2', 'deboss': deboss,
               'face': {'at': [0, 0, 10], 'body': 'Body1'}}
        owner = self.solid()[0][0].body
        self.core['Ctx'].body = lambda ctx, name: owner
        self.built([sketch, row])
        return self.specs('extrude.add')[0]

    def test_an_emboss_on_a_flat_face_is_an_extrude_from_that_face(self):
        spec = self.emboss()
        self.assertEqual(spec.operation, 'join')
        self.assertEqual(spec.extent[1].value[0].text, '2 mm')
        self.assertEqual(spec.extent[2], 'positive')
        # The sketch is 4 above the face, so the extrude starts 4 back.
        self.assertEqual(spec.startExtent.value[0].text, '-4 mm')

    def test_a_deboss_cuts_into_the_face(self):
        spec = self.emboss(deboss=True)
        self.assertEqual((spec.operation, spec.extent[2]), ('cut', 'negative'))

    def disc(self, radius):
        circle = types.SimpleNamespace(curveType='circle', radius=radius,
                                       center=fake_adsk.Point3D.create(0, 0, 0.5))
        face = fake_adsk.flat_face((-radius, -radius, 0.5), (2 * radius, 0, 0),
                                   (0, 2 * radius, 0))
        face.edges, face.body = [fake_adsk.Edge(geometry=circle)], fake_adsk.body()
        self.core['Ctx'].face_at = lambda ctx, point: face
        return face

    def dome(self, **more):
        row = {'id': 1, 'name': 'Oval', 'type': 'dome', 'face': [0, 0, 5], 'height': '6'}
        row.update(more)
        return row

    def test_an_elliptical_dome_revolves_a_quarter_ellipse(self):
        face = self.disc(1.0)
        self.built([self.dome()])
        spec = self.specs('revolve.add')[0]
        self.assertEqual((spec.operation, spec.participantBodies), ('join', [face.body]))

    def test_a_spherical_dome_revolves_an_arc(self):
        self.disc(0.8)
        self.built([self.dome(height='4', shape='spherical')])
        self.assertEqual(len(self.specs('revolve.add')), 1)

    def test_a_dome_on_another_face_is_refused(self):
        face = self.disc(1.0)
        face.edges = face.edges * 2
        self.assertIn('round face', self.stopped([self.dome()])['why'])

    def tapered(self):
        profile = circle_sketch(radius=4)
        path = circle_sketch(ident=2, plane={'type': 'origin', 'name': 'XZ'}, name='Up')
        path['sketch'] = {'points': [{'id': 'p1', 'pos': [0, 0]}, {'id': 'p2', 'pos': [0, -20]}],
                          'curves': [{'id': 'l1', 'type': 'line', 'a': 0, 'b': 1}],
                          'constraints': []}
        row = {'id': 3, 'name': 'Tapered', 'type': 'sweep', 'sketch': 1,
               'profiles': {'type': 'all'}, 'path_sketch': 2, 'path': ['l1'], 'scale': '0.5',
               'operation': 'new_body'}
        return [profile, path, row]

    def test_a_scaled_circle_along_a_line_is_an_extrude_with_a_taper(self):
        self.built(self.tapered())
        spec = self.specs('extrude.add')[0]
        self.assertEqual(spec.extent[1].value[0].text, '20 mm')
        self.assertEqual(spec.extent[3], 'atan((4 mm) * ((0.5) - 1) / (20 mm))')

    def test_a_scaled_sweep_of_anything_else_is_refused(self):
        rows = self.tapered()
        rows[0]['sketch']['curves'].append({'id': 'c2', 'type': 'circle', 'c': 0, 'r': 1})
        self.assertIn('scale', self.stopped(rows)['why'])


class Fillets(Gaps):
    def fillet(self, matches):
        row = {'id': 1, 'name': 'Conic', 'type': 'fillet', 'edges': [[20, 15, 5]],
               'radius': '3', 'style': {'type': 'two_distance', 'distance2': '6'}}
        self.solid()
        seen = []

        def measures_like(ctx, stated):
            seen.append(1)
            return len(seen) in matches
        self.core['Ctx'].measures_like = measures_like
        self.core['step_differences'] = lambda measured, expected: []
        box_mm = [[-20.0, -15.0, 0.0], [20.0, 15.0, 10.0]]
        stated = {'id': 1, 'name': 'Conic', 'bodies': 1, 'volume_mm3': 20.0, 'bbox_mm': box_mm,
                  'center_mm': [0, 0, 0]}
        return self.run_rows([row], expected={
            'volume_mm3': 20.0, 'area_mm2': 88.0, 'bbox_mm': box_mm, 'center_mm': None,
            'bodies': 1, 'faces': 3, 'steps': [stated]})

    def test_the_way_round_that_measures_like_the_original_is_kept(self):
        result = self.fillet({2})
        self.assertIsNone(result['stopped'], result['stopped'])
        self.assertEqual(len(self.world.named('extrude.add')), 2)
        self.assertEqual(self.design.timeline.count, 2)  # one sketch and one cut

    def test_neither_way_round_is_refused_and_removed(self):
        result = self.fillet(set())
        self.assertIn('does not measure', result['stopped']['why'])
        self.assertEqual(self.design.timeline.count, 0)


class Imports(Gaps):
    def row(self, **more):
        row = {'id': 1, 'name': 'Bought', 'type': 'import', 'file': 'bought.step',
               'step': 'SYNTHETIC STEP', 'body_names': ['Bought']}
        row.update(more)
        return row

    def test_the_body_is_kept_in_a_base_feature_and_a_later_step_changes_it(self):
        self.built([self.row(), box(2, name='Pocket', operation='cut',
                                   participants=['Bought'])])
        self.assertEqual(self.world.named('importToTarget'), [('SYNTHETIC STEP',)])
        root = self.design.rootComponent
        self.assertEqual([body.name for body in root.bRepBodies], ['Bought'])
        self.assertEqual(list(root.occurrences), [])
        self.assertEqual(len(self.world.named('baseFeatures.add')), 1)
        self.assertEqual(self.specs('extrude.add')[0].operation, 'cut')

    def test_an_import_whose_file_was_not_read_is_refused_by_name(self):
        for row in (self.row(step='', step_blob='blobs/a.step'), self.row(step='')):
            self.world, self.core = both()
            why = self.stopped([row])['why']
            self.assertIn('bought.step', why)
            self.assertEqual(self.world.named('importToTarget'), [])

    def test_an_import_that_moves_its_bodies_is_refused(self):
        moved = [{'transform': [[1, 0, 0, 5], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]}]
        self.assertIn('moves', self.stopped([self.row(components=moved)])['why'])


if __name__ == '__main__':
    unittest.main()
