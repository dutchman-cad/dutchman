"""Settings of steps, run through both runtime files on the fake API.

Where a number is quoted from SolidCraft, SolidCraft 0.69.1 measured it for the same row. The
fake computes its own side from what the script drew, never from the script's expectations.
"""
import math
import unittest
from types import SimpleNamespace

from test_behavior import MORE
from test_core import XY, Run, fake_adsk, load, parameter


BOX = [[-2.0, -2.0, 0.0], [2.0, 2.0, 5.0]]


def rectangle(ident=1, low=(0, 0), high=(20, 10), more_points=(), more_curves=()):
    points = [list(low), [high[0], low[1]], list(high), [low[0], high[1]]]
    curves = [{'id': 'l%d' % i, 'type': 'line', 'a': i, 'b': (i + 1) % 4} for i in range(4)]
    return {'id': ident, 'name': 'Outline', 'type': 'sketch', 'plane': XY, 'sketch': {
        'points': [{'id': 'p%d' % i, 'pos': p}
                   for i, p in enumerate(points + list(more_points))],
        'curves': curves + list(more_curves), 'constraints': []}}


def pull(extent, **extra):
    row = {'id': 2, 'name': 'Pull', 'type': 'extrude', 'sketch': 1, 'extent': extent,
           'profiles': {'type': 'all'}, 'operation': 'new_body'}
    row.update(extra)
    return row


class Case(unittest.TestCase):
    def run_rows(self, *rows, prepare=None):
        self.world, self.core = load()
        with open(MORE, encoding='utf-8') as stream:
            exec(compile(stream.read(), MORE, 'exec'), self.core)
        if prepare:
            prepare(self.world)
        data = {'name': 'test', 'rows': list(rows), 'parameters': [], 'stop': None}
        self.core['run_rebuild']({}, data, None, None)
        self.design = self.core['adsk'].core.Application.get().activeProduct

    def built(self, *rows, **options):
        self.run_rows(*rows, **options)
        self.assertFalse([m for m in self.world.messages if 'stopped' in m.lower()],
                         self.world.messages)

    def stopped(self, why, *rows, **options):
        self.run_rows(*rows, **options)
        self.assertIn(why, ' '.join(self.world.messages))


class Extrudes(Case):
    def span(self):
        """The heights the last one-sided or two-sided extrude runs between, in mm."""
        spec = self.world.named('extrude.add')[-1][0]
        read = self.world.compute
        start = read(spec.startExtent.value[0].text) * 10 if spec.startExtent else 0.0
        call = spec.extent
        if call[0] == 'setOneSideExtent':
            length = read(call[1].value[0].text) * 10
            sign = -1 if call[2] == 'negative' else 1
            return tuple(sorted((start, start + sign * length)))
        forward, back = (read(end.value[0].text) * 10 for end in call[1:3])
        return start - back, start + forward

    def test_two_sides_whatever_the_signs_run_between_their_two_ends(self):
        # SolidCraft puts the first end `distance` along the direction and the second
        # `distance2` the other way; a negative one turns only its own side over.
        for direction, way in (('positive', 1), ('negative', -1), ('symmetric', 1)):
            for one, two in ((10, -3), (3, -10), (-4, 10), (-10, 4), (-2, -5), (10, 0),
                             (0, 5), (7, 3)):
                with self.subTest((direction, one, two)):
                    self.built(rectangle(), pull({'distance': '%d mm' % one,
                                                  'distance2': '%d mm' % two,
                                                  'direction': direction}))
                    ends = sorted((way * one, -way * two))
                    for found, wanted in zip(self.span(), ends):
                        self.assertAlmostEqual(found, wanted)

    def test_a_negative_second_side_starts_off_the_sketch(self):
        # SolidCraft measured this block from z 3 to z 10.
        self.built(rectangle(), pull({'distance': '10 mm', 'distance2': '-3 mm'}))
        low, high = self.span()
        self.assertAlmostEqual(low, 3)
        self.assertAlmostEqual(high, 10)

    def test_a_taper_on_one_sided_ends_is_refused(self):
        self.stopped('one side of the start', rectangle(), pull(
            {'distance': '10 mm', 'distance2': '-3 mm', 'taper': '2 deg'}))

    def wall(self, side, volume, prepare=None):
        ring = {'id': 1, 'name': 'Ring', 'type': 'sketch', 'plane': XY, 'sketch': {
            'points': [{'id': 'p1', 'pos': [0, 0]}], 'constraints': [],
            'curves': [{'id': 'c1', 'type': 'circle', 'c': 0, 'r': 10}]}}
        self.world, self.core = load()
        with open(MORE, encoding='utf-8') as stream:
            exec(compile(stream.read(), MORE, 'exec'), self.core)
        if prepare:
            prepare(self.world)
        rows = [ring, pull({'distance': '8 mm'},
                           thin={'curves': ['c1'], 'thickness': '1 mm', 'side': side})]
        stated = {'volume_mm3': volume, 'area_mm2': 88.0, 'center_mm': [0, 0, 0],
                  'bbox_mm': BOX, 'bodies': 1, 'faces': 3, 'steps': [
                      {'id': 2, 'name': 'Pull', 'bodies': 1, 'volume_mm3': volume,
                       'bbox_mm': BOX, 'center_mm': [0, 0, 0]}]}
        self.core['run_rebuild']({}, {'name': 'test', 'rows': rows, 'parameters': [],
                                      'stop': None}, None, stated)
        self.design = self.core['adsk'].core.Application.get().activeProduct
        return [call[0] for call in self.world.named('setThinExtrude')]

    def test_each_side_of_a_thin_wall_is_the_one_measured_and_built_once(self):
        for side, location, volume in (('inside', 'side1', 477.522083),
                                       ('outside', 'side2', 527.787566),
                                       ('center', 'center', 502.654825)):
            with self.subTest(side):
                self.assertEqual(self.wall(side, volume), [location])
                self.assertNotIn('stopped', ' '.join(self.world.messages).lower())
                self.assertEqual(len(self.world.named('extrude.add')), 1)

    def test_a_wall_on_the_other_side_is_refused_by_the_check_after_the_step(self):
        def swapped(world):
            world.thin_volumes = {'side1': 0.527787566, 'side2': 0.477522083}
        self.wall('inside', 477.522083, prepare=swapped)
        self.assertIn('differs from the original in volume', ' '.join(self.world.messages))

    def test_a_thin_wall_on_one_side_of_an_open_chain_is_refused(self):
        self.stopped('not one closed loop', rectangle(), pull(
            {'distance': '8 mm'},
            thin={'curves': ['l0', 'l1'], 'thickness': '1 mm', 'side': 'inside'}))

    def test_the_start_offset_from_a_face_is_checked_on_the_result(self):
        box = {'id': 3, 'name': 'Base', 'type': 'box', 'corner': [0, 0, 0], 'length': '40 mm',
               'width': '40 mm', 'height': '2 mm', 'operation': 'new_body'}
        row = pull({'distance': '5 mm', 'from': [0, 0, 2], 'start_offset': '3 mm'})

        def heights(*found):
            def prepare(world):
                world.start_heights = list(found)
                face_at = self.core['Ctx'].face_at

                def level(ctx, point):
                    face = face_at(ctx, point)
                    face.geometry = fake_adsk.Cylinder(
                        surfaceType='plane', normal=fake_adsk.Vector3D.create(0, 0, 1))
                    return face
                self.core['Ctx'].face_at = level
            return prepare
        # The box's own height comes first. Then the first sign starts below the face, so the
        # other one is taken.
        self.built(box, rectangle(), row, prepare=heights(2.0, -1.0, 5.0))
        self.assertEqual(self.world.named('extrude.add')[-1][0].startExtent.value[1].text,
                         '-(3 mm)')
        self.stopped('saved offset from its face', box, rectangle(), row,
                     prepare=heights(2.0, -1.0, -1.0))


class Regions(Case):
    def test_the_default_pick_leaves_holes_open(self):
        # SolidCraft made two bodies here: the holed plate and the second square.
        circle = {'id': 'c1', 'type': 'circle', 'c': 4, 'r': 2}
        other = [{'id': 'm%d' % i, 'type': 'line', 'a': 5 + i, 'b': 5 + (i + 1) % 4}
                 for i in range(4)]
        sketch = rectangle(more_points=([10, 5], [30, 0], [40, 0], [40, 10], [30, 10]),
                           more_curves=[circle] + other)
        self.built(sketch, pull({'distance': '5 mm'}, profiles={'type': 'drawn_material'}))
        chosen = self.world.named('extrude.add')[-1][0].profile
        self.assertEqual(chosen.count, 2)
        self.assertEqual(sorted(len(p.profileLoops) for p in chosen), [1, 2])


def coil(**extra):
    row = {'id': 1, 'name': 'Spring', 'type': 'coil', 'base': [0, 0, 0], 'axis': [0, 0, 1],
           'diameter': '30', 'pitch': '8', 'turns': '3', 'section_size': '3',
           'section': 'circular', 'operation': 'new_body'}
    row.update(extra)
    return row


LEFT = coil(section='square', position=1, turns='2.5', start_angle='30 deg', clockwise=True)


class Coils(Case):
    def test_a_section_we_do_not_know_keeps_the_finished_shape(self):
        self.stopped('a "hexagon" coil section is not supported yet', coil(section='hexagon'))

    def solid(self):
        solids = [b for b in self.design.rootComponent.bRepBodies if b.isSolid]
        self.assertEqual(len(solids), 1)
        return solids[0]

    def test_volumes_match_solidcraft(self):
        for row, volume in ((coil(), 1998.594891220595),
                            (coil(section='square'), 2544.6900494077327),
                            (coil(section='triangle'), 1133.6917393898839),
                            (LEFT, 2332.63254529042)):
            with self.subTest(row['section'], turns=row['turns']):
                self.built(row)
                solid = self.solid()
                self.assertAlmostEqual(solid.own_volume * 1000, volume, delta=volume * 1e-6)
                self.assertEqual(solid.name, 'Body1')

    def test_the_helix_starts_and_turns_as_solidcraft_does(self):
        self.built(LEFT)
        wire = fake_adsk.WORLD.coil_wire
        # The center of mass of a square section of side 3 about radius 16.5, in mm.
        radius = (16.5 ** 2 + 3 ** 2 / 12) / 16.5
        count = 20000
        middle = [0.0, 0.0]
        for i in range(count):
            turn = (i + 0.5) / count * wire.turns
            point = wire.point(turn)
            size = math.hypot(point[0], point[1])
            for axis in (0, 1):
                middle[axis] += point[axis] / size * radius / count
        self.assertAlmostEqual(middle[0], 1.0533163506445413, places=4)
        self.assertAlmostEqual(middle[1], -1.8243974357593826, places=4)

    def test_the_drawn_helix_stays_on_the_true_one(self):
        self.built(coil(section='square'))
        poles, knots = self.core['_more_helix_poles'](
            (0, 0, 0), (1, 0, 0), (0, 1, 0), (0, 0, 1), 15.0, 8.0, 3.0)
        self.assertEqual((len(poles), len(knots)), (241, 247))
        worst = 0.0
        for piece in range(48):
            for step in range(21):
                t = step / 20
                point = [sum(math.comb(5, i) * t ** i * (1 - t) ** (5 - i)
                             * poles[5 * piece + i][axis] for i in range(6)) for axis in range(3)]
                angle = (piece + t) * math.pi / 8
                worst = max(worst, math.dist(point, (15 * math.cos(angle), 15 * math.sin(angle),
                                                     8 * angle / (2 * math.pi))))
        self.assertLess(worst, 2e-5)

    def test_a_sweep_that_fails_says_that_fusion_has_no_coil_feature(self):
        self.stopped('makes no coil feature', coil(section='square'),
                     prepare=lambda world: world.refuse.add('addByNurbsCurve'))

    def test_a_sweep_that_lets_the_section_turn_is_refused(self):
        self.stopped('off the coil\'s volume', coil(section='square'),
                     prepare=lambda world: setattr(world, 'rail_ignored', True))

    def test_a_section_held_another_way_is_refused(self):
        real = fake_adsk.swept_coil

        def twisted(solid, profile, wire):
            real(solid, profile, wire)
            held = solid.coil
            solid.coil = lambda p: held(fake_adsk.Point3D.create(p.x, p.y, p.z + 0.05))
        fake_adsk.swept_coil = twisted
        try:
            self.stopped('keep its section', coil(section='square'))
        finally:
            fake_adsk.swept_coil = real

    def test_square_ends_are_refused(self):
        self.stopped('end_cut', coil(end_cut='square'))


class Ribs(Case):
    """The fake cuts no solids, so these hold what the script asks Fusion for."""

    PART = rectangle(), pull({'distance': '5 mm'})

    def rib(self, fits, **more):
        """Build a rib on a slope, with the measures `fits` answers for each way round."""
        sketch = {'id': 3, 'name': 'Slope', 'type': 'sketch',
                  'plane': {'type': 'origin', 'name': 'XY'}, 'sketch': {
                      'points': [{'id': 'a', 'pos': [24, 4]}, {'id': 'b', 'pos': [4, 24]}],
                      'curves': [{'id': 'l1', 'type': 'line', 'a': 0, 'b': 1}],
                      'constraints': []}}
        row = dict({'id': 4, 'name': 'Gusset', 'type': 'rib', 'sketch': 3, 'curves': ['l1'],
                    'thickness': '3', 'whole_curves': True}, **more)
        answers = list(fits)

        def prepare(world):
            plain = fake_adsk.CombineFeatures.add

            def add(features, spec):
                made = plain(features, spec)
                if spec.operation == 'cut':
                    other = fake_adsk.body()
                    other.outside = True
                    features.design.rootComponent.bRepBodies.append(other)
                return made
            fake_adsk.CombineFeatures.add = add
            self.addCleanup(setattr, fake_adsk.CombineFeatures, 'add', plain)
            self.core['step_differences'] = lambda *a: []
            self.core['Ctx'].measures_like = lambda *a: answers.pop(0)

        self.world, self.core = load()
        with open(MORE, encoding='utf-8') as stream:
            exec(compile(stream.read(), MORE, 'exec'), self.core)
        prepare(self.world)
        stated = {'id': 4, 'name': 'Gusset', 'center_mm': [0, 0, 0]}
        expected = {'steps': [stated], 'volume_mm3': 0, 'area_mm2': 0, 'bbox_mm': None,
                    'bodies': 1, 'faces': 6, 'center_mm': None}
        self.core['run_rebuild']({}, {'name': 'test', 'rows': [*self.PART, sketch, row],
                                      'parameters': [], 'stop': None}, None, expected)
        self.design = self.core['adsk'].core.Application.get().activeProduct
        return ' '.join(self.world.messages)

    def combines(self):
        return [call[0] for call in self.world.named('combine.add')]

    def test_the_part_is_cut_from_a_band_and_what_is_left_is_joined(self):
        said = self.rib([True])
        self.assertNotIn('Stopped', said)
        cut, join = self.combines()
        self.assertEqual((cut.operation, cut.isKeepToolBodies, join.operation),
                         ('cut', True, 'join'))
        self.assertEqual(len(self.world.named('remove.add')), 1)

    def test_the_other_way_is_tried_when_the_measures_differ(self):
        self.assertNotIn('Stopped', self.rib([False, True]))
        self.assertEqual(len(self.world.named('combine.add')), 4)
        other = self.design.timeline.count
        self.doCleanups()
        self.rib([True])
        # The first way is taken out again.
        self.assertEqual(other, self.design.timeline.count)

    def test_a_wall_that_measures_wrong_both_ways_keeps_the_finished_shape(self):
        self.assertIn('does not come out as the original', self.rib([False, False]))

    def test_the_participant_takes_the_wall_and_every_body_stops_it(self):
        self.PART = (*self.PART, dict(pull({'distance': '5 mm'}), id=5, name='Pull2'))
        self.assertNotIn('Stopped', self.rib([True], participants=['Body2']))
        cut, join = self.combines()
        self.assertEqual(cut.tools.count, 2)
        self.assertEqual(join.target.name, 'Body2')

    def test_a_wall_two_bodies_could_take_is_refused(self):
        self.PART = (*self.PART, dict(pull({'distance': '5 mm'}), id=5, name='Pull2'))
        self.assertIn('could join several bodies',
                      self.rib([True], participants=['Body1', 'Body2']))

    def test_other_ribs_are_refused_by_name(self):
        for why, more in (('draft', {'draft': '2 deg'}), ('depth', {'depth': '3'}),
                          ('trimmed curves', {'whole_curves': False})):
            with self.subTest(why):
                self.assertIn(why, self.rib([True], **more))


class WrappedEmboss(Case):
    """A rectangle on a round wall of radius 10 about Z, its sketch touching it at y = 10."""

    def emboss(self, fits, corners=((-4, 10), (4, 10), (4, 20), (-4, 20)), **more):
        plane = {'type': 'custom', 'plane': {'origin': [0, 10, 0], 'x_dir': [-1, 0, 0],
                                             'y_dir': [0, 0, 1]}}
        sketch = {'id': 3, 'name': 'Label', 'type': 'sketch', 'plane': plane, 'sketch': {
            'points': [{'id': 'p%d' % i, 'pos': list(p)} for i, p in enumerate(corners)],
            'curves': [{'id': 'l%d' % i, 'type': 'line', 'a': i, 'b': (i + 1) % 4}
                       for i in range(4)], 'constraints': []}}
        row = dict({'id': 4, 'name': 'Band', 'type': 'emboss', 'sketch': 3, 'depth': '1',
                    'profiles': {'type': 'all'}, 'targets': ['Body1'],
                    'face': {'at': [0, 10, 15], 'body': 'Body1'}}, **more)
        answers = list(fits)
        self.world, self.core = load()
        with open(MORE, encoding='utf-8') as stream:
            exec(compile(stream.read(), MORE, 'exec'), self.core)
        wall = SimpleNamespace(origin=fake_adsk.Point3D.create(), radius=1.0,
                               axis=fake_adsk.Point3D.create(0, 0, 1))
        self.core['surface_of'] = lambda ctx, face: ('cylinder', wall)
        self.core['step_differences'] = lambda *a: []
        self.core['Ctx'].measures_like = lambda *a: answers.pop(0)
        stated = {'id': 4, 'name': 'Band', 'center_mm': [0, 0, 0]}
        expected = {'steps': [stated], 'volume_mm3': 0, 'area_mm2': 0, 'bbox_mm': None,
                    'bodies': 1, 'faces': 6, 'center_mm': None}
        part = rectangle(), pull({'distance': '5 mm'})
        self.core['run_rebuild']({}, {'name': 'test', 'rows': [*part, sketch, row],
                                      'parameters': [], 'stop': None}, None, expected)
        return ' '.join(self.world.messages)

    def turns(self):
        return [round(self.world.compute(call[0].extent[2]) * 180 / math.pi, 6)
                for call in self.world.named('revolve.add')]

    def test_the_arc_is_as_long_as_the_rectangle_is_wide(self):
        self.assertNotIn('Stopped', self.emboss([True]))
        self.assertEqual(self.turns(), [round(math.degrees(0.8), 6)])

    def test_the_other_turn_is_tried_and_then_the_finished_shape_is_kept(self):
        self.assertIn('does not come out', self.emboss([False, False]))
        turned = self.turns()
        self.assertEqual(turned, [turned[0], -turned[0]])

    def test_the_other_turn_gets_a_plane_of_its_own(self):
        # The first trial is removed with its tilted plane, so that plane takes no sketch.
        said = self.emboss([False, True])
        self.assertNotIn('Stopped', said)
        planes = [call[0] for call in self.world.named('sketches.add') if not call[0].isValid]
        self.assertTrue(planes)
        self.assertEqual(len(self.world.named('revolve.add')), 2)

    def test_another_outline_is_refused(self):
        self.assertIn('only a rectangle along the axis',
                      self.emboss([True], corners=((-4, 10), (4, 11), (4, 20), (-4, 20))))


class CosmeticThreads(Case):
    """A rod or a hole keeps its saved size under a cosmetic thread."""

    def threaded(self, radius, hole):
        face = fake_adsk.round_face((0.0, 0.0), radius / 10, 0.0, 2.0)
        face.evaluator.hole = hole

        def prepare(world):
            world.solid = ([face], [])
            # The rod or the plate round the hole, as much as the face's radius says.
            world.measures['volume'] = lambda body: (
                (-1 if hole else 1) * math.pi * face.geometry.radius ** 2 * 2.0
                + (18.0 if hole else 0.0))
        # The fake's design already holds the body of the picked face.
        self.built({'id': 2, 'name': 'Thread', 'type': 'thread', 'face': [radius, 0, 10],
                    'designation': 'M10x1.5'}, prepare=prepare)
        self.assertAlmostEqual(face.geometry.radius * 10, radius, places=9)
        return [call[0].distance.text for call in self.world.named('offset.add')]

    def test_the_face_is_offset_back_by_the_measured_amount(self):
        self.assertEqual(self.threaded(5, False), ['0.075 mm'])
        self.assertEqual(self.threaded(4.25, True), ['0.013 mm'])


class ModeledThreads(Case):
    def test_the_thread_fusion_cuts_is_not_taken_for_solidcrafts(self):
        # M10x1.5 along a rod of 10 by 20 mm: Fusion 2707.1.38 left 1264.931452 mm3 in a box
        # of 4.925 about the axis, SolidCraft 0.69.1 1302.830612 mm3 in a box of 5.
        def shape(modeled):
            volume, half = (1.264931452, 0.4925) if modeled else (1.570796327, 0.5)
            return {'volume': volume, 'low': (-half, -half, 0.0), 'high': (half, half, 2.0)}

        def prepare(world):
            face = fake_adsk.round_face((0.0, 0.0), 0.5, 0.0, 2.0)
            face.evaluator.hole = False
            world.solid = ([face], [])
            for key in ('volume', 'low', 'high'):
                world.measures[key] = lambda body, key=key: shape(world.named('thread.add'))[key]
        box = [[-5.0, -5.0, 0.0], [5.0, 5.0, 20.0]]
        self.world, self.core = load()
        with open(MORE, encoding='utf-8') as stream:
            exec(compile(stream.read(), MORE, 'exec'), self.core)
        prepare(self.world)
        rows = [{'id': 2, 'name': 'Cut', 'type': 'thread', 'face': [5, 0, 10],
                 'designation': 'M10x1.5', 'modeled': True}]
        stated = {'volume_mm3': 1302.830611757458, 'area_mm2': 88.0, 'center_mm': [0, 0, 0],
                  'bbox_mm': box, 'bodies': 1, 'faces': 6, 'steps': [
                      {'id': 2, 'name': 'Cut', 'bodies': 1, 'volume_mm3': 1302.830611757458,
                       'bbox_mm': box, 'center_mm': [0, 0, 10]}]}
        self.core['run_rebuild']({}, {'name': 'test', 'rows': rows, 'parameters': [],
                                      'stop': None}, None, stated)
        said = ' '.join(self.world.messages)
        self.assertIn('Fusion cuts its own thread', said)
        self.assertIn('differs in volume (1264.93145 mm3, not 1302.83061), box', said)


class Splines(Case):
    def test_tangent_handles_give_solidcraft_area(self):
        # A fit point spline with one handle moved, closed by three lines, pulled 5 mm.
        fit = [[0, 0], [10, 8], [25, 2], [40, 12]]
        # Where SolidCraft put the handles, the second one dragged to (16, 16).
        handles = [[3.161172963661662, 3.894187771331077], [16, 16],
                   [30.182958897649435, 1.2877095739627569],
                   [35.23341821322553, 6.624348241596251]]
        points = fit + handles + [[0, -10], [40, -10]]
        sketch = {'id': 1, 'name': 'S', 'type': 'sketch', 'plane': XY, 'sketch': {
            'points': [{'id': 'p%d' % i, 'pos': p} for i, p in enumerate(points)],
            'curves': [{'id': 's1', 'type': 'spline', 'pts': [0, 1, 2, 3], 'degree': 3,
                        'handles': [4, 5, 6, 7]},
                       {'id': 'l1', 'type': 'line', 'a': 0, 'b': 8},
                       {'id': 'l2', 'type': 'line', 'a': 8, 'b': 9},
                       {'id': 'l3', 'type': 'line', 'a': 9, 'b': 3}],
            'constraints': []}}
        made = []

        def prepare(world):
            create = fake_adsk.NurbsCurve3D.createNonRational

            def record(poles, degree, knots, periodic):
                made.append([(p.x * 10, p.y * 10) for p in poles])
                return create(poles, degree, knots, periodic)
            self.core['adsk'].core.NurbsCurve3D = type(
                'Recorded', (), {'createNonRational': staticmethod(record)})
        self.built(sketch, prepare=prepare)
        poles = made[0]
        outline = []
        for i in range(0, len(poles) - 1, 3):
            a, b, c, d = poles[i:i + 4]
            for step in range(2000):
                t = step / 2000
                u = 1 - t
                outline.append([u ** 3 * a[k] + 3 * u * u * t * b[k] + 3 * u * t * t * c[k]
                                + t ** 3 * d[k] for k in (0, 1)])
        outline += [fit[-1], [40, -10], [0, -10]]
        area = abs(sum(a[0] * b[1] - b[0] * a[1]
                       for a, b in zip(outline, outline[1:] + outline[:1]))) / 2
        self.assertAlmostEqual(area * 5, 3151.6161038383375, delta=1e-3)


def ring(**layout):
    """Four copies about Z of what the step named Pull made."""
    pattern = dict({'type': 'circular', 'origin': [0, 0, 0], 'axis': [0, 0, 1], 'count': '4',
                    'angle': '360 deg'}, **layout)
    return {'id': 3, 'name': 'Ring', 'type': 'pattern', 'features': ['Pull'], 'pattern': pattern}


# What the fake measures, stated as the original's after the pattern step and at the end.
STATED = {'volume_mm3': 20.0, 'area_mm2': 88.0, 'bbox_mm': BOX, 'center_mm': [0, 0, 0],
          'bodies': 1, 'faces': 3, 'steps': [
              {'id': 3, 'name': 'Grid', 'bodies': 1, 'volume_mm3': 20.0, 'bbox_mm': BOX,
               'center_mm': [0, 0, 0]}]}


def grid(*skip):
    """Three by two copies of what the step named Pull made."""
    return {'id': 3, 'name': 'Grid', 'type': 'pattern', 'features': ['Pull'], 'pattern': {
        'type': 'rectangular', 'dir1': [1, 0, 0], 'count1': '3', 'spacing1': '30 mm',
        'dir2': [0, 1, 0], 'count2': '2', 'spacing2': '20 mm',
        'skip': [[[0, i, j]] for i, j in skip]}}


class PatternElements(Case):
    def grid(self, *skip, expected=STATED):
        self.world, self.core = load()
        with open(MORE, encoding='utf-8') as stream:
            exec(compile(stream.read(), MORE, 'exec'), self.core)
        data = {'name': 'test', 'parameters': [], 'stop': None,
                'rows': [rectangle(), pull({'distance': '5 mm'}), grid(*skip)]}
        self.core['run_rebuild']({}, data, None, expected)
        self.design = self.core['adsk'].core.Application.get().activeProduct
        return ' '.join(self.world.messages)

    def patterns(self):
        return [e for e in self.design.timeline.entries if getattr(e, 'patternElements', None)]

    def places(self):
        """Where the copies stand, in mm from the original."""
        return sorted(tuple(round(v * 10, 6) for v in place((0, 0, 0))[:2])
                      for made in self.patterns() for place in made.places)

    def test_skipped_copies_in_one_direction_suppress_nothing(self):
        for index in (1, 2, 3):
            with self.subTest(index):
                self.built(rectangle(), pull({'distance': '5 mm'}),
                           ring(skip=[[[0, index, 0]]]))
                self.assertEqual(self.world.named('rollTo'), [])
                made = [e for e in self.design.timeline.entries
                        if getattr(e, 'patternElements', None)]
                self.assertEqual([len(e.patternElements) for e in made],
                                 [3] if index == 3 else [2, 2])
                self.assertEqual(made[0].name, 'Ring')

    def test_the_kept_copies_of_a_grid_are_built_and_nothing_is_suppressed(self):
        everywhere = [(30, 0), (60, 0), (0, 20), (30, 20), (60, 20)]
        for skip in ((2, 1), (1, 1), (1, 0)):
            with self.subTest(skip):
                said = self.grid(skip)
                self.assertNotIn('stopped', said.lower())
                left = sorted(set(everywhere) - {(30 * skip[0], 20 * skip[1])})
                self.assertEqual(self.places(), [(float(x), float(y)) for x, y in left])
                self.assertEqual(self.world.named('rollTo'), [])
                self.assertFalse([e for made in self.patterns() for e in made.patternElements
                                  if e.isSuppressed])

    def test_a_copy_in_both_directions_needs_the_originals_measures(self):
        said = self.grid((1, 0), expected=None)
        self.assertIn('can only be checked', said)
        self.assertEqual(self.patterns(), [])

    def test_a_grid_that_keeps_only_copies_along_the_directions_needs_no_measures(self):
        said = self.grid((1, 1), (2, 1), expected=None)
        self.assertNotIn('stopped', said.lower())
        self.assertEqual(self.places(), [(0.0, 20.0), (30.0, 0.0), (60.0, 0.0)])

    def test_the_fake_suppresses_as_fusion_did(self):
        # Of four elements: the first took the second copy, the second the fourth, the others
        # none, every write raised, and False brought nothing back.
        for at, gone in ((0, [1]), (1, [3]), (2, []), (3, [])):
            with self.subTest(at):
                self.built(rectangle(), pull({'distance': '5 mm'}), ring())
                made = [e for e in self.design.timeline.entries
                        if getattr(e, 'patternElements', None)][0]
                elements = list(made.patternElements)
                made.timelineObject.rollTo(True)
                for value in (True, False):
                    with self.assertRaisesRegex(RuntimeError, 'not yet implemented'):
                        elements[at].isSuppressed = value
                self.design.timeline.moveToEnd()
                self.assertEqual([i for i, e in enumerate(elements) if e.isSuppressed], gone)

    def test_the_transforms_and_the_suppressions_are_left_alone(self):
        with open(MORE, encoding='utf-8') as stream:
            text = stream.read()
        self.assertNotIn('.transform)', text)
        self.assertNotIn('.isSuppressed', text)


THIN_SIDES = (('inside', 448.0), ('outside', 512.0))


class ThinRectangles(Case):
    def test_each_side_of_a_rectangle_holds_what_fusion_measured(self):
        for side, volume in THIN_SIDES:
            for turned in (False, True):
                with self.subTest((side, turned)):
                    outline = rectangle()
                    if turned:
                        points = outline['sketch']['points']
                        points[1], points[3] = (dict(points[1], pos=points[3]['pos']),
                                                dict(points[3], pos=points[1]['pos']))
                    wall = {'curves': ['l0', 'l1', 'l2', 'l3'], 'thickness': '1 mm',
                            'side': side}
                    self.built(outline, pull({'distance': '8 mm'}, thin=wall))
                    bodies = self.design.rootComponent.bRepBodies
                    self.assertAlmostEqual(bodies[0].own_volume * 1000, volume, 6)


class ParameterNames(Run):
    REFUSED = ('H', 'R', 'T', 'W', 'A', 'mm', 'in', 'PI', 'deg', 'Gauss')

    def make(self, *parameters, refused=()):
        self.world.refused_names |= set(refused)
        self.notes = ' '.join(self.built([], parameters=list(parameters))['notes'])
        return {name: text for name, text, _ in self.design.userParameters.added}

    def said(self, words):
        self.assertIn(words, self.notes)

    def test_units_and_constants_get_an_underscore(self):
        made = self.make(*[parameter(name, '2', unit='', value=2.0) for name in self.REFUSED])
        self.assertEqual(set(made), {name + '_' for name in self.REFUSED})

    def test_references_follow_and_a_name_in_use_is_not_taken(self):
        made = self.make(parameter('H', '2 mm', value=2.0), parameter('H_', '3 mm', value=3.0),
                         parameter('Sum', 'H + H_', value=5.0))
        self.assertEqual(made, {'H__2': '2 mm', 'H_': '3 mm', 'Sum': 'H__2 + H_'})
        self.said('the parameter "H" is named "H__2" in Fusion')

    def test_another_refused_name_is_tried_with_an_underscore(self):
        made = self.make(parameter('Q', '2 mm', value=2.0), parameter('Twice', 'Q * 2', value=4.0),
                         refused=['Q'])
        self.assertEqual(made, {'Q_': '2 mm', 'Twice': 'Q_ * 2'})
        self.said('the parameter "Q" is named "Q_" in Fusion')

    def test_a_failure_carries_the_reason_given_by_fusion(self):
        self.make(parameter('Q', '2 mm', value=2.0), refused=['Q', 'Q_'])
        self.said('parameter Q was not created: 3 : param name is not valid')


if __name__ == '__main__':
    unittest.main()
