"""Surfaces, face edits, vertex chamfers, sheet metal as solids, bosses, dogbones, boundary
fills, parting drafts, and offset combines, on the fake API."""
import unittest

from test_core import XY, fake_adsk, parameter  # noqa: F401
from test_gaps import Gaps, box


def middle(edge):
    a, b = edge.startVertex.geometry, edge.endVertex.geometry
    return ((a.x + b.x) * 5, (a.y + b.y) * 5, (a.z + b.z) * 5)  # mm


class Solids(Gaps):
    def block(self, low=(-2.0, -1.5, 0.0), high=(2.0, 1.5, 1.0), extra=()):
        """The first body is a box whose faces know their edges, with picks by position."""
        faces, edges = fake_adsk.box_solid(list(low), list(high))
        faces = faces + list(extra)
        owner = fake_adsk.body()

        def on(face, at):
            point = fake_adsk.Point3D.create(*[c / 10 for c in at])
            ok, uv = face.evaluator.getParameterAtPoint(point)
            if not ok or not face.evaluator.isParameterOnFace(uv):
                return False
            return face.evaluator.getPointAtParameter(uv)[1].distanceTo(point) < 1e-4

        for face in faces:
            face.body = owner
            face.edges = [e for e in edges if on(face, middle(e))]
        for edge in edges:
            edge.body = owner
            edge.entityToken = self.world.token()
            edge.faces = [f for f in faces if edge in f.edges]
        self.world.solid = (faces, edges)
        owner.coil = lambda at: all(a < v < b for a, v, b in zip(low, (at.x, at.y, at.z), high))
        ctx = self.core['Ctx']
        ctx.face_at = lambda c, at: [f for f in faces if on(f, at)][0]
        ctx.edge_at = lambda c, at, ref=None: [
            e for e in edges if all(abs(a - b) < 1e-6 for a, b in zip(middle(e), at))][0]
        self.faces, self.edges, self.owner = faces, edges, owner
        # The fake's new design holds one body, the one that answers picks: it is the block.
        start = ctx.__init__

        def named(made, *args):
            start(made, *args)
            first = made.root.bRepBodies[0]
            made.bodies['Body1'] = first
            for one in faces + edges:
                one.body = first
        ctx.__init__ = named
        return owner

    def row(self, kind, **more):
        return dict({'id': 2, 'name': 'Step', 'type': kind}, **more)

    def after_block(self, row, **more):
        return self.built([row], **more)

    def refused(self, row, **more):
        return self.stopped([row], **more)['why']

    def extrudes(self):
        return self.specs('extrude.add')


class Boss(Solids):
    def boss(self, **more):
        return self.row('boss', position=[0, 0, 10], direction=[0, 0, 1], diameter='8',
                        height='10', hole_diameter='3', hole_depth='8', **more)

    def test_a_post_and_a_hole_from_its_top(self):
        self.block()
        self.after_block(self.boss())
        post, hole = self.extrudes()
        self.assertEqual((post.operation, hole.operation), ('join', 'cut'))
        self.assertEqual(post.extent[1].value[0].text, '10 mm')
        self.assertEqual(hole.startExtent.value[0].text, '((10) - (8)) * (1 mm)')

    def test_ribs_are_refused(self):
        self.block()
        self.assertIn('ribs', self.refused(self.boss(ribs='4')))

    def test_a_hole_deeper_than_the_boss_is_refused(self):
        self.block()
        row = self.boss()
        row['hole_depth'] = '12'
        self.assertIn('deeper', self.refused(row))


class FaceEdits(Solids):
    def replace(self, height=14.0, x=(1, 0, 0), y=(0, 1, 0)):
        return self.row('replace_face', faces=[[0, 0, 10]], target={
            'type': 'custom', 'plane': {'origin': [0, 0, height], 'x_dir': list(x),
                                        'y_dir': list(y)}})

    def offsets(self):
        return [spec.distance.text for spec in self.specs('offset.add')]

    def test_a_face_replaced_by_a_parallel_plane_is_offset(self):
        self.block()
        self.after_block(self.replace())
        self.assertEqual(self.offsets(), ['4 mm'])

    def test_a_tilted_target_is_refused(self):
        self.block()
        self.assertIn('parallel', self.refused(self.replace(x=(1, 0, 0), y=(0, 0.6, 0.8))))

    def test_a_moved_face_keeps_its_formula_and_ignores_the_part_within_the_face(self):
        self.block()
        self.after_block(self.row('transform_face', face=[0, 0, 10], translate=['3', '0', 'h'],
                                  rotate_axis=[0, 0, 1]),
                         parameters=[parameter('h', '2 mm')])
        self.assertEqual(self.offsets(), ['h'])

    def test_a_turned_face_is_refused(self):
        self.block()
        self.assertIn('angle', self.refused(self.row(
            'transform_face', face=[0, 0, 10], translate=['0', '0', '2'], angle='10',
            rotate_axis=[0, 0, 1])))


class VertexChamfer(Solids):
    def chamfer(self, **more):
        return self.row('vertex_chamfer', vertices=[[20, 15, 10]], distance='2', distance2='3',
                        distance3='4', **more)

    def corner_taken(self, volume):
        """The fake's volume drops by `volume` (cm3) once the corner is cut."""
        self.world.measures['volume'] = lambda body: 12.0 - (
            volume if len(self.world.named('extrude.add')) > 0 else 0.0)

    def test_the_corner_is_cut_by_a_triangle(self):
        self.block()
        self.corner_taken(2 * 3 * 4 / 6 / 1000)
        self.after_block(self.chamfer())
        cut, = self.extrudes()
        self.assertEqual(cut.operation, 'cut')
        self.assertEqual(len(self.world.named('addByTwoPoints')), 3)

    def test_a_cut_that_takes_something_else_is_refused(self):
        self.block()
        self.corner_taken(1.0)
        self.assertIn('convex', self.refused(self.chamfer()))


class Sheet(Solids):
    RULE = {'thickness': '1', 'bend_radius': 'Thickness'}

    def panel(self):
        return self.block((0.0, 0.0, 0.0), (4.0, 3.0, 0.1))

    def flange(self, **more):
        fields = dict(edges=[[40, 15, 1]], height='20', angle='90', radius='1',
                      position='inside', sheet_rule=self.RULE)
        fields.update(more)
        return self.row('sheet_flange', **fields)

    def test_a_flange_is_a_cut_back_strip_and_one_bend_with_its_wall(self):
        self.panel()
        result = self.after_block(self.flange())
        cut, join = self.extrudes()
        self.assertEqual((cut.operation, join.operation), ('cut', 'join'))
        self.assertEqual(join.extent[1].value[0].text, '30 mm')
        self.assertEqual(len(self.world.named('addByThreePoints')), 2)
        self.assertIn('plain solids', ' '.join(result['notes']))

    def test_the_rule_gives_the_radius_when_the_flange_has_none(self):
        self.panel()
        row = self.flange()
        del row['radius']
        self.after_block(row)

    def test_flanges_meeting_at_a_corner_are_refused(self):
        self.panel()
        self.assertIn('corner', self.refused(self.flange(edges=[[40, 15, 1], [20, 30, 1]])))

    def test_a_flange_without_its_rule_is_refused(self):
        self.panel()
        row = self.flange()
        del row['sheet_rule']
        self.assertIn('sheet rule', self.refused(row))

    def test_a_segmented_edge_is_refused(self):
        self.panel()
        self.assertIn('segments', self.refused(self.flange(
            edges=[{'point': [40, 15, 1], 'segments': [{'from': 0, 'to': 1}]}])))

    def test_a_base_flange_is_an_extrude_of_the_thickness(self):
        from test_core import circle_sketch
        row = self.row('sheet_base', sketch=1, profiles={'type': 'all'}, sheet_rule=self.RULE,
                       flip=True)
        self.built([circle_sketch(), row])
        spec, = self.specs('extrude.add')
        self.assertEqual((spec.extent[1].value[0].text, spec.extent[2]), ('1 mm', 'negative'))


class Dogbone(Solids):
    def floor(self):
        """A floor facing up at the bottom of the box, under its upright edges."""
        floor = fake_adsk.flat_face((-2.0, -1.5, 0.0), (4.0, 0, 0), (0, 3.0, 0))
        self.block(extra=[floor])
        self.core['Ctx'].face_at = lambda c, at: floor

    def dogbone(self, **more):
        return self.row('dogbone', faces=[[0, 0, 0]], diameter='4', **more)

    def test_each_inside_corner_gets_one_round_through_its_height(self):
        self.floor()
        self.after_block(self.dogbone())
        cut, = self.extrudes()
        self.assertEqual((cut.operation, cut.extent[1].value[0].text), ('cut', '10 mm'))
        circles = self.world.named('addByCenterRadius')
        self.assertEqual(len(circles), 4)

    def test_outside_corners_are_left_alone(self):
        self.block()
        self.assertIn('no inside corner', self.refused(self.row(
            'dogbone', faces=[[0, 0, 10]], diameter='4')))

    def test_a_t_bone_is_refused(self):
        self.floor()
        self.assertIn('t_bone', self.refused(self.dogbone(style='t_bone')))


class BoundaryFill(Solids):
    def fill(self, **more):
        fields = dict(tools=['Body1'], cells=[[0, 0, 2]], remove_tools=True,
                      planes=[{'type': 'offset', 'base': XY, 'distance': '4'}],
                      body_names=['Kept'])
        fields.update(more)
        return self.row('boundary_fill', **fields)

    def test_the_tool_is_split_and_the_picked_cell_kept(self):
        self.block()
        self.after_block(self.fill())
        self.assertEqual(len(self.world.named('split.add')), 1)
        self.assertEqual(len(self.world.named('remove.add')), 1)
        self.assertEqual([b.name for b in self.design.rootComponent.bRepBodies], ['Kept'])

    def test_a_plane_that_misses_the_tool_is_refused(self):
        self.block()
        self.assertIn('cross', self.refused(self.fill(
            planes=[{'type': 'offset', 'base': XY, 'distance': '40'}])))

    def test_several_cells_are_refused(self):
        self.block()
        self.assertIn('cells', self.refused(self.fill(cells=[[0, 0, 2], [0, 0, 8]])))


class PartingDraft(Solids):
    def draft(self, height, method='shrink'):
        return self.row('parting_draft', angle='5', method=method, normal=[0, 0, 1], plane={
            'type': 'custom', 'plane': {'origin': [0, 0, height], 'x_dir': [1, 0, 0],
                                        'y_dir': [0, 1, 0]}})

    def test_a_plane_on_the_base_drafts_one_side(self):
        self.block()
        self.after_block(self.draft(0))
        self.assertEqual(len(self.world.named('draft.add')), 1)
        self.assertEqual(self.world.named('split.add'), [])

    def test_a_plane_across_the_body_splits_drafts_both_sides_and_joins(self):
        self.block()
        self.core['_more_cut_in_two'] = lambda ctx, body, plane: (None, [body, body])
        self.after_block(self.draft(5))
        # The lower side leans the other way, which takes a second try.
        self.assertGreaterEqual(len(self.world.named('draft.add')), 2)
        self.assertEqual(len(self.world.named('combine.add')), 1)

    def test_a_plane_that_misses_the_body_is_refused(self):
        self.block()
        self.assertIn('misses', self.refused(self.draft(40)))


class Surfaces(Solids):
    SKETCH = {'id': 1, 'name': 'Line', 'type': 'sketch', 'plane': XY, 'sketch': {
        'points': [{'id': 'p1', 'pos': [0, 0]}, {'id': 'p2', 'pos': [30, 0]}],
        'curves': [{'id': 'l1', 'type': 'line', 'a': 0, 'b': 1}], 'constraints': []}}

    def sheet(self):
        return {'id': 2, 'name': 'Sheet', 'type': 'surface_extrude', 'sketch': 1,
                'curves': ['l1'], 'body_names': ['Body1'], 'whole_curves': True,
                'extent': {'distance': '10', 'direction': 'positive',
                           'convention': 'total_distance'}}

    def wall(self, **more):
        row = {'id': 3, 'name': 'Wall', 'type': 'thicken', 'bodies': ['Body1'],
               'thickness': '2', 'operation': 'new_body', 'symmetric': False}
        row.update(more)
        return row

    def test_a_surface_extrude_is_not_solid(self):
        self.built([self.SKETCH, self.sheet()])
        spec, = self.specs('extrude.add')
        self.assertFalse(spec.isSolid)
        self.assertEqual(len(self.world.named('createOpenProfile')), 1)

    def test_a_symmetric_wall_needs_no_side(self):
        self.built([self.SKETCH, self.sheet(), self.wall(symmetric=True)])
        spec, = self.specs('thicken.add')
        self.assertTrue(spec.isSymmetric)

    def test_a_one_sided_wall_without_the_originals_measures_is_refused(self):
        stop = self.stopped([self.SKETCH, self.sheet(), self.wall()])
        self.assertIn('which side', stop['why'])

    def test_the_side_is_the_one_that_measures_like_the_original(self):
        tried = []
        self.core['Ctx'].measures_like = lambda ctx, stated: (
            tried.append(1) or len(self.world.named('thicken.add')) == 2)
        self.core['step_differences'] = lambda measured, expected: []
        measures = {'bodies': 1, 'volume_mm3': 20.0, 'center_mm': [0, 0, 0],
                    'bbox_mm': [[0, 0, 0], [1, 1, 1]]}
        self.built([self.SKETCH, self.sheet(), self.wall()],
                   expected={'steps': [dict(measures, id=3, name='Wall')], 'volume_mm3': 20.0,
                             'area_mm2': 88.0, 'bbox_mm': measures['bbox_mm']})
        self.assertEqual([s.thickness.text for s in self.specs('thicken.add')], ['2 mm', '-(2) * (1 mm)'])


class OffsetCombine(Solids):
    def test_the_tools_are_grown_before_the_cut(self):
        tool = box(ident=2, name='Tool', body_names=['Body2'])
        combine = {'id': 3, 'name': 'Clear', 'type': 'combine', 'target': 'Body1',
                   'tools': ['Body2'], 'operation': 'cut', 'offset': '1'}
        self.built([box(body_names=['Body1']), tool, combine])
        spec, = self.specs('offset.add')
        self.assertEqual(spec.distance.text, '1 mm')


class ToNext(Solids):
    SKETCH = {'id': 1, 'name': 'Post', 'type': 'sketch', 'plane': XY, 'sketch': {
        'points': [{'id': 'p1', 'pos': [0, 0]}],
        'curves': [{'id': 'c1', 'type': 'circle', 'c': 0, 'r': 6}], 'constraints': []}}

    def post(self):
        return {'id': 2, 'name': 'Up', 'type': 'extrude', 'sketch': 1,
                'profiles': {'type': 'all'}, 'operation': 'new_body',
                'extent': {'distance': '0', 'direction': 'positive', 'to_next': True}}

    def test_the_extrude_ends_on_the_face_the_outline_lands_on(self):
        self.block((-2.0, -1.5, 2.0), (2.0, 1.5, 3.0))
        self.built([self.SKETCH, self.post()])
        spec, = self.specs('extrude.add')
        self.assertEqual(spec.extent[1].kind, 'to')

    def test_an_outline_past_every_face_is_refused(self):
        self.block((-0.2, -0.2, 2.0), (0.2, 0.2, 3.0))
        self.assertIn('not supported yet', self.stopped([self.SKETCH, self.post()])['why'])


class Frames(Solids):
    SKETCH = {'id': 1, 'name': 'Spine', 'type': 'sketch', 'plane': XY, 'sketch': {
        'points': [{'id': 'a', 'pos': [0, 0]}, {'id': 'b', 'pos': [100, 0]},
                   {'id': 'c', 'pos': [0, 30]}, {'id': 'd', 'pos': [50, 30]}],
        'curves': [{'id': 'l1', 'type': 'line', 'a': 0, 'b': 1},
                   {'id': 'l2', 'type': 'line', 'a': 2, 'b': 3}], 'constraints': []}}

    def member(self, profile, lines=('l1',)):
        return {'id': 2, 'name': 'Bar', 'type': 'frame_member', 'path_sketch': 1,
                'lines': list(lines), 'names': {'l1': 'Rod', 'l2': 'Rail'},
                'profile': {'profile': profile, 'source': 'library'},
                'section_face_order': True}

    def test_each_line_gets_its_section_extruded_along_it(self):
        self.built([self.SKETCH, self.member({'kind': 'round_bar', 'diameter': '10'},
                                             ('l1', 'l2'))])
        lengths = [s.extent[1].value[0].text for s in self.specs('extrude.add')]
        self.assertEqual(lengths, ['100 mm', '50 mm'])
        names = [b.name for b in self.design.rootComponent.bRepBodies]
        self.assertEqual(names[-2:], ['Rod', 'Rail'])

    def test_a_tube_has_rounded_corners_and_two_loops(self):
        self.built([self.SKETCH, self.member(
            {'kind': 'rect_tube', 'width': '20', 'height': '20', 'wall': '2'})])
        self.assertEqual(len(self.world.named('addByThreePoints')), 8)

    def test_an_i_beam_and_a_corner_are_refused(self):
        stop = self.stopped([self.SKETCH, self.member({'kind': 'i_beam'})])
        self.assertIn('i_beam', stop['why'])
        self.world, self.core = __import__('test_gaps').both()
        sketch = dict(self.SKETCH, sketch=dict(self.SKETCH['sketch'], curves=[
            {'id': 'l1', 'type': 'line', 'a': 0, 'b': 1},
            {'id': 'l2', 'type': 'line', 'a': 1, 'b': 3}]))
        stop = self.stopped([sketch, self.member({'kind': 'round_bar', 'diameter': '10'},
                                                 ('l1', 'l2'))])
        self.assertIn('corner', stop['why'])


if __name__ == '__main__':
    unittest.main()
