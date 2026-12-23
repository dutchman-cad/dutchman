"""Settings of steps, run through both runtime files on the fake API.

Where a number is quoted from SolidCraft, SolidCraft 0.69.1 measured it for the same row. The
fake computes its own side from what the script drew, never from the script's expectations.
"""
import math
import unittest

from test_behavior import MORE
from test_core import XY, Run, fake_adsk, load, parameter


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

    def wall(self, side, volumes):
        ring = {'id': 1, 'name': 'Ring', 'type': 'sketch', 'plane': XY, 'sketch': {
            'points': [{'id': 'p1', 'pos': [0, 0]}], 'constraints': [],
            'curves': [{'id': 'c1', 'type': 'circle', 'c': 0, 'r': 10}]}}

        def prepare(world):
            world.thin_volumes = volumes
        self.built(ring, pull({'distance': '8 mm'},
                              thin={'curves': ['c1'], 'thickness': '1 mm', 'side': side}),
                   prepare=prepare)
        return self.world.named('setThinExtrude')[-1][0]

    def test_the_side_of_a_thin_wall_is_told_by_what_it_holds(self):
        # A wall inside a closed loop holds less than one outside it, whichever Fusion calls 1.
        for volumes, inside, outside in (({'side1': 3.0, 'side2': 1.0}, 'side2', 'side1'),
                                         ({'side1': 1.0, 'side2': 3.0}, 'side1', 'side2')):
            self.assertEqual(self.wall('inside', volumes), inside)
            self.assertEqual(self.wall('outside', volumes), outside)
        # The two trial walls are removed again.
        self.assertEqual(len(self.design.rootComponent.bRepBodies), 1)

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
    def solid(self):
        bodies = self.design.rootComponent.bRepBodies
        wires = [b for b in bodies if b.wire is not None]
        solids = [b for b in bodies if b.isSolid]
        self.assertEqual((len(wires), len(solids)), (1, 1))
        return wires[0].wire, solids[0]

    def test_volumes_match_solidcraft(self):
        for row, volume in ((coil(), 1998.594891220595),
                            (coil(section='square'), 2544.6900494077327),
                            (coil(section='triangle'), 1133.6917393898839),
                            (LEFT, 2332.63254529042)):
            with self.subTest(row['section'], turns=row['turns']):
                self.built(row)
                solid = self.solid()[1]
                self.assertAlmostEqual(solid.own_volume * 1000, volume, delta=volume * 1e-6)
                self.assertEqual(solid.name, 'Body1')

    def test_the_helix_starts_and_turns_as_solidcraft_does(self):
        self.built(LEFT)
        wire = self.solid()[0]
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


class PatternElements(Case):
    def suppressed(self):
        """Where the suppressed copies' faces stand, as turns from the first copy's."""
        features = [e for e in self.design.timeline.entries
                    if getattr(e, 'patternElements', None)]
        elements = features[-1].patternElements
        first = next(iter(elements[0].faces)).centroid
        found = []
        for element in elements:
            if element.isSuppressed:
                at = next(iter(element.faces)).centroid
                turn = math.atan2(at.y, at.x) - math.atan2(first.y, first.x)
                found.append(round(math.degrees(turn)) % 360)
        return found

    def test_a_skipped_copy_is_found_by_its_faces(self):
        for index, turn in ((1, 90), (2, 180), (3, 270)):
            with self.subTest(index):
                self.built(rectangle(), pull({'distance': '5 mm'}), ring(skip=[[[0, index, 0]]]))
                self.assertEqual(self.suppressed(), [turn])

    def test_the_transforms_and_the_timeline_marker_are_left_alone(self):
        with open(MORE, encoding='utf-8') as stream:
            text = stream.read()
        for never in ('.transform)', 'markerPosition', 'rollTo'):
            self.assertNotIn(never, text)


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
