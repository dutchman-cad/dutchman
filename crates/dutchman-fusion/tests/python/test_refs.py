"""Planes, lines, and points of saved designs, on the fake API:
python3 -m unittest discover -s this folder.

The expected frames are what SolidCraft 0.69.1 built on a box 40 x 30 x 10 mm centered on the
Z axis, its bottom on the XY plane: each was read back from a small block drawn on the plane."""
import math
import types
import unittest

import test_core
from test_core import Run, XY, fake_adsk

R = 0.5 ** 0.5


def box():
    return fake_adsk.box_solid((-2.0, -1.5, 0.0), (2.0, 1.5, 1.0))


def face(x, y, z):
    return {'type': 'face', 'at': [x, y, z]}


def edge(x, y, z):
    return {'type': 'edge', 'at': [x, y, z]}


def vertex(x, y, z):
    return {'type': 'vertex', 'at': [x, y, z]}


def point(x, y, z):
    return {'type': 'point', 'p': [x, y, z]}


def saved(origin, x, y):
    return {'origin': origin, 'x_dir': x, 'y_dir': y}


def on_face(origin, x, y, at):
    return {'type': 'face', 'plane': saved(origin, x, y), 'at': at, 'name': 'F1'}


TOP = on_face([0, 0, 10], [1, 0, 0], [0, 1, 0], [-10, -10, 10])
SIDE = on_face([20, 0, 0], [0, 1, 0], [0, 0, 1], [20, 2, 3])


def dot_sketch(plane, ident=5, name='On it'):
    """A circle away from both axes, so that a turned or mirrored sketch shows."""
    return {'id': ident, 'name': name, 'type': 'sketch', 'plane': plane, 'sketch': {
        'points': [{'id': 'p1', 'pos': [3, 2]}],
        'curves': [{'id': 'c1', 'type': 'circle', 'c': 0, 'r': 1}], 'constraints': []}}


def plane_step(ref, ident=3, name='P'):
    return {'id': ident, 'name': name, 'type': 'construction_plane', 'plane': ref}


def axis_step(definition, ident=4, name='A'):
    return {'id': ident, 'name': name, 'type': 'construction_axis', 'def': definition}


def lines_sketch(ident=2, start=(3, 4), end=(13, 14), plane=XY):
    return {'id': ident, 'name': 'Lines', 'type': 'sketch', 'plane': plane, 'sketch': {
        'points': [{'id': 'a', 'pos': list(start)}, {'id': 'b', 'pos': list(end)}],
        'curves': [{'id': 'l1', 'type': 'line', 'a': 0, 'b': 1}], 'constraints': []}}


class Solid(Run):
    def setUp(self):
        super().setUp()
        self.world.solid = box()

    def near(self, found, wanted, places=3):
        for one, two in zip(found, wanted):
            self.assertAlmostEqual(one, two, places, '%s != %s' % (found, wanted))

    def ctx(self):
        app = fake_adsk.Application.current
        app.documents.add(None)
        design = self.design = app.activeProduct
        root = design.rootComponent
        if not root.bRepBodies:
            root.bRepBodies.append(fake_adsk.body())
        return self.core['Ctx'](fake_adsk.sys.modules['adsk'], app, design, root)

    def frame(self, ref, origin, x, y, ctx=None):
        found = (ctx or self.ctx()).frame(ref)
        for one, two in zip(found, (origin, x, y)):
            self.near(one, two)

    def drawn(self, sketch_name='On it'):
        """Where the circle's center is in the model, in mm."""
        for entry in self.design.timeline.entries:
            if isinstance(entry, fake_adsk.Sketch) and entry.name != sketch_name:
                continue
            if isinstance(entry, fake_adsk.Sketch):
                circle = [c for c in entry.curves if c.radius is not None]
                place = entry.sketchToModelSpace(circle[0].centerSketchPoint.geometry)
                return [place.x * 10, place.y * 10, place.z * 10]
        sketches = [e for e in self.design.timeline.entries if isinstance(e, fake_adsk.Sketch)]
        circle = [c for c in sketches[-1].curves if c.radius is not None]
        place = sketches[-1].sketchToModelSpace(circle[0].centerSketchPoint.geometry)
        return [place.x * 10, place.y * 10, place.z * 10]


class FaceSketches(Solid):
    def check(self, plane, place):
        for turn in (0, 90, 180, 30, -137):
            for mirrored in (False, True):
                with self.subTest(turn=turn, mirrored=mirrored):
                    self.setUp()
                    self.world.face_turn, self.world.face_mirrored = turn, mirrored
                    result = self.built([dot_sketch(plane)])
                    self.near(self.drawn(), place)
                    self.assertEqual(len(self.world.named('sketches.addWithoutEdges')), 1)
                    self.assertEqual(self.world.named('setByThreePoints'), [])
                    self.assertFalse([n for n in result['notes'] if 'fixed plane' in n])

    def test_top_face(self):
        self.check(TOP, [3, 2, 10])

    def test_side_face(self):
        self.check(SIDE, [20, 3, 2])

    def test_the_face_has_moved_since_the_sketch_was_saved(self):
        # The height went from 10 to 16; the saved plane and pick stayed.
        self.world.solid = fake_adsk.box_solid((-2.0, -1.5, 0.0), (2.0, 1.5, 1.6))
        self.built([dot_sketch(TOP)])
        self.near(self.drawn(), [3, 2, 16])

    def test_no_face_that_way_is_refused(self):
        self.world.solid = ([fake_adsk.flat_face((0.0, 0.0, 0.0), (0.0, 1.0, 0.0),
                                                 (0.0, 0.0, 1.0))], [])
        self.assertIn('the face "F1" was not found', self.stopped([dot_sketch(TOP)])['why'])

    def test_a_tilted_face_of_any_turn(self):
        self.world.solid = ([fake_adsk.flat_face((0.0, 0.0, 0.0), (3.0, 0.0, 0.0),
                                                 (0.0, 1.8, 2.4))], [])
        plane = on_face([0, 0, 0], [1, 0, 0], [0, 0.6, 0.8], [15, 9, 12])
        for turn in (0, 45, 180):
            self.setUp()
            self.world.solid = ([fake_adsk.flat_face((0.0, 0.0, 0.0), (3.0, 0.0, 0.0),
                                                     (0.0, 1.8, 2.4))], [])
            self.world.face_turn = turn
            self.built([dot_sketch(plane)])
            self.near(self.drawn(), [3, 1.2, 1.6])

    def test_without_the_bare_method_the_outline_is_deleted(self):
        ctx = self.ctx()
        deleted = []

        class Curves:
            count = 4

            def item(self, index):
                return type('C', (), {'deleteMe': lambda _: deleted.append(index)})()

        sketches = type('S', (), {'add': lambda _, plane: type(
            'T', (), {'sketchCurves': Curves()})()})()
        ctx.root = type('R', (), {'sketches': sketches})()
        self.core['new_sketch'](ctx, object(), True)
        self.assertEqual(deleted, [3, 2, 1, 0])


class Planes(Solid):
    def built_plane(self, ref, more=()):
        """A plane step and a sketch on it; returns the result's notes."""
        rows = list(more) + [plane_step(ref),
                             dot_sketch({'type': 'construction', 'feature': 3})]
        return self.built(rows)['notes']

    def follows(self, ref, method, place, more=()):
        for sense in (1, -1):
            with self.subTest(sense=sense):
                solid = self.world.solid
                self.setUp()
                self.world.angle_sense, self.world.solid = sense, solid
                notes = self.built_plane(ref, more)
                self.assertTrue(self.world.named(method), self.world.calls)
                self.assertFalse([n for n in notes if 'fixed' in n], notes)
                if place:
                    self.near(self.drawn(), place)

    def test_midplane_of_parallel_faces_takes_the_world_frame(self):
        ref = {'type': 'midplane', 'a': face(20, 0, 5), 'b': face(-20, 0, 5)}
        self.frame(ref, [0, 0, 0], [0, 1, 0], [0, 0, 1])
        self.follows(ref, 'setByTwoPlanes', [0, 3, 2])
        self.frame({'type': 'midplane', 'a': face(0, 0, 0), 'b': face(0, 0, 10)},
                   [0, 0, 5], [1, 0, 0], [0, 1, 0])

    def test_midplane_of_meeting_faces(self):
        self.frame({'type': 'midplane', 'a': face(20, 4, 7), 'b': face(-3, 15, 2)},
                   [20, 15, 4.5], [0, 0, 1], [-R, -R, 0])
        self.frame({'type': 'midplane', 'a': face(0, 15, 5), 'b': face(20, 0, 5)},
                   [20, 15, 5], [0, 0, -1], [-R, -R, 0])
        self.frame({'type': 'midplane', 'a': face(2, 3, 10), 'b': face(-3, 15, 2)},
                   [-0.5, 15, 10], [-1, 0, 0], [0, -R, -R])
        self.follows({'type': 'midplane', 'a': face(20, 0, 5), 'b': face(0, 15, 5)},
                     'setByTwoPlanes', None)

    def test_plane_at_an_angle(self):
        base = {'type': 'face', 'plane': saved([0, 0, 10], [1, 0, 0], [0, 1, 0]),
                'at': [-10, -10, 10]}
        ref = {'type': 'at_angle', 'base': base, 'angle': '30 deg', 'line': edge(20, 0, 10),
               'axis_origin': [20, -15, 10], 'axis_dir': [0, 1, 0]}
        c, s = math.cos(math.radians(30)), 0.5
        self.frame(ref, [2.6795, 0, 20], [c, 0, -s], [0, 1, 0])
        # It holds the line, so Fusion can turn it about the edge.
        place = [2.6795 + 3 * c, 2, 20 - 3 * s]
        self.follows(ref, 'setByAngle', place)

    def test_plane_at_an_angle_off_its_base_is_fixed(self):
        ref = {'type': 'at_angle', 'base': XY, 'angle': '30 deg', 'line': edge(20, 0, 10),
               'axis_origin': [20, -15, 10], 'axis_dir': [0, 1, 0]}
        self.frame(ref, [-2.3205, 0, 11.3397], [math.cos(math.radians(30)), 0, -0.5], [0, 1, 0])
        notes = self.built_plane(ref)
        self.assertTrue([n for n in notes if 'fixed' in n])

    def test_plane_at_an_angle_about_a_fixed_axis(self):
        ref = {'type': 'at_angle', 'base': {'type': 'origin', 'name': 'XZ'}, 'angle': '30 deg',
               'axis_origin': [0, 0, 0], 'axis_dir': [1, 0, 0]}
        self.frame(ref, [0, 0, 0], [1, 0, 0], [0, 0.5, -math.cos(math.radians(30))])
        self.follows(ref, 'setByAngle', None)

    def test_three_points(self):
        ref = {'type': 'three_points', 'a': vertex(20, 15, 10), 'b': vertex(-20, 15, 10),
               'c': vertex(-20, -15, 0)}
        self.frame(ref, [20, 15, 10], [-1, 0, 0], [0, -0.9487, -0.3162])
        self.follows(ref, 'setByThreePoints', [17, 15 - 2 * 0.9487, 10 - 2 * 0.3162])
        self.frame({'type': 'three_points', 'a': point(1, 2, 3), 'b': point(1, 5, 3),
                    'c': point(4, 2, 9)}, [1, 2, 3], [0, 1, 0], [0.4472, 0, 0.8944])

    def test_tangent_to_a_cylinder(self):
        self.world.solid = ([fake_adsk.round_face((0.0, 0.0), 0.4, 0.0, 2.0)], [])
        ref = {'type': 'tangent', 'face': face(4, 0, 10), 'at': [0, 6, 5]}
        self.frame(ref, [0, 4, 5], [-1, 0, 0], [0, 0, 1])
        self.follows(ref, 'setByTangent', [-3, 4, 7])

    def test_tangent_facing_a_reference_or_at_a_point(self):
        self.world.solid = ([fake_adsk.round_face((0.0, 0.0), 0.4, 0.0, 2.0)], [])
        ref = {'type': 'tangent', 'face': face(4, 0, 10), 'at': [0, 6, 5],
               'reference': {'type': 'plane', 'plane': {'type': 'origin', 'name': 'YZ'}}}
        self.frame(ref, [4, 0, 5], [0, 1, 0], [0, 0, 1])
        self.frame({'type': 'tangent', 'face': face(4, 0, 10), 'at': [4, 0, 5],
                    'point': point(0, -4, 7)}, [0, -4, 7], [1, 0, 0], [0, 0, 1])

    def test_along_a_sketch_line(self):
        ref = {'type': 'along_path', 'path': {'type': 'sketch_curve', 'sketch': 2, 'curve': 'l1'},
               't': '0.25'}
        rows = [lines_sketch()]
        self.follows(ref, 'setByDistanceOnPath', [5.5 - 3 * R, 6.5 + 3 * R, 2], rows)

    def test_across_an_edge_at_its_middle(self):
        ref = {'type': 'along_path', 'path': edge(20, 15, 5), 't': '0.5'}
        rows = [plane_step(ref)]
        result = self.built(rows)
        self.assertTrue(self.world.named('setByDistanceOnPath'))
        stopped = self.refused(ref)
        self.assertIn('which way the sketch is turned', stopped)

    def refused(self, ref):
        self.setUp()
        return self.stopped([dot_sketch(ref)])['why']

    def test_built_from_edges_the_plane_is_made_but_not_sketched_on(self):
        cases = [
            ({'type': 'two_edges', 'a': edge(20, 15, 5), 'b': edge(-20, -15, 5)},
             'setByTwoEdges'),
            ({'type': 'axis_point', 'axis': edge(20, 15, 5), 'point': vertex(-20, 15, 0)},
             'setByThreePoints'),
            ({'type': 'perpendicular', 'plane': face(-10, -10, 10), 'line': edge(20, 0, 10)},
             'setByAngle'),
        ]
        for ref, method in cases:
            with self.subTest(ref['type']):
                self.setUp()
                result = self.built([plane_step(ref)])
                self.assertTrue(self.world.named(method), self.world.calls)
                self.assertFalse([n for n in result['notes'] if 'fixed' in n])
                self.assertIn('which way the sketch is turned', self.refused(ref))
                self.setUp()
                why = self.stopped([plane_step(ref),
                                    dot_sketch({'type': 'construction', 'feature': 3})])
                self.assertEqual(why['step'], 'On it')

    def test_from_sketch_lines_and_world_axes_the_frame_is_known(self):
        ref = {'type': 'axis_point', 'point': point(0, 0, 9),
               'axis': {'type': 'sketch_curve', 'sketch': 2, 'curve': 'l1'}}
        self.built([lines_sketch(start=(13, 14), end=(3, 4)), dot_sketch(ref)])
        # SolidCraft: origin (13, 14, 0), x (-R, -R, 0), y (0.0554, -0.0554, 0.9969).
        self.near(self.drawn(), [13 - 3 * R + 2 * 0.0554, 14 - 3 * R - 2 * 0.0554, 2 * 0.9969])
        ref = {'type': 'square_to_line', 'line': {'type': 'world', 'axis': 'X'},
               'point': point(7, 1, 1)}
        self.frame(ref, [7, 1, 1], [0, 1, 0], [0, 0, 1])

    def test_offset_from_a_saved_face_and_through_a_point(self):
        self.frame({'type': 'through_point', 'base': XY, 'point': vertex(20, 15, 10)},
                   [0, 0, 10], [1, 0, 0], [0, 1, 0])
        self.built([dot_sketch({'type': 'through_point', 'base': XY,
                                'point': vertex(20, 15, 10)})])
        self.near(self.drawn(), [3, 2, 10])

    def test_a_plane_built_from_a_face_that_has_moved(self):
        self.world.solid = fake_adsk.box_solid((-2.0, -1.5, 0.0), (2.0, 1.5, 1.6))
        self.built([dot_sketch({'type': 'flipped', 'base': TOP})])
        self.near(self.drawn(), [3, -2, 16])

    def test_flipped_planes(self):
        for about_y, place in ((False, [3, -2, 0]), (True, [-3, 2, 0])):
            with self.subTest(about_y=about_y):
                self.setUp()
                self.built([dot_sketch({'type': 'flipped', 'base': XY, 'about_y': about_y})])
                self.near(self.drawn(), place)

    def test_frames_from_a_normal(self):
        frame = self.core['from_normal']
        for normal, x in (([1, 0, 0], [0, 1, 0]), ([0, 1, 0], [-1, 0, 0]),
                          ([0, 0, 1], [1, 0, 0]), ([0, 0, -1], [1, 0, 0]),
                          ([0.7682, 0, -0.6402], [0, 1, 0]),
                          ([0.3511, 0, -0.9363], [0.9363, 0, 0.3511])):
            self.near(frame([0, 0, 0], normal)[1], x)

    def test_refusals_name_the_reason(self):
        cases = [
            ({'type': 'along_path', 'path': edge(20, 15, 5), 't': '0.25'}, 'which end'),
            ({'type': 'along_path', 'path': edge(20, 15, 5), 't': '0.5', 'chain': True},
             'chain of edges'),
            ({'type': 'sketch', 'sketch': 2}, 'taken from a sketch'),
            ({'type': 'datum', 'datum': 'o:2/origin/XY'}, "component's origin"),
            ({'type': 'three_points', 'a': vertex(9, 9, 9), 'b': point(0, 0, 0),
              'c': point(1, 0, 0)}, 'no vertex'),
            ({'type': 'midplane', 'a': face(99, 99, 99), 'b': face(20, 0, 5)}, 'faces are at'),
        ]
        for ref, reason in cases:
            with self.subTest(reason):
                self.assertIn(reason, self.refused(ref))

    def test_a_turned_tangent_is_refused(self):
        self.world.solid = ([fake_adsk.round_face((0.0, 0.0), 0.4, 0.0, 2.0)], [])
        ref = {'type': 'tangent', 'face': face(4, 0, 10), 'at': [0, 6, 5], 'angle': '30 deg',
               'reference': {'type': 'plane', 'plane': {'type': 'origin', 'name': 'YZ'}}}
        self.assertIn('which way the tangent plane turns',
                      self.stopped([dot_sketch(ref)])['why'])

    def test_a_plane_fusion_puts_elsewhere_stops_the_step(self):
        ctx = self.ctx()
        ctx.offset_plane = lambda *a: ctx.root.xYConstructionPlane
        ref = {'type': 'through_point', 'base': XY, 'point': point(0, 0, 9)}
        with self.assertRaisesRegex(self.core['Unsupported'], 'differs from the saved one'):
            self.core['derived_plane'](ctx, ref, 'P')


class Axes(Solid):
    def line(self, definition, origin, direction, method, more=(), reverse=False):
        row = axis_step(definition)
        row['reverse'] = reverse
        kept = {}
        real = self.core['construction_axis']

        def spy(ctx, *args):
            kept['ctx'] = ctx
            return real(ctx, *args)
        self.core['construction_axis'] = spy
        result = self.built(list(more) + [row])
        self.assertTrue(self.world.named(method), self.world.calls)
        self.assertFalse([n for n in result['notes'] if 'fixed' in n], result['notes'])
        found = kept['ctx'].lines[4]
        self.near(found[0], origin)
        self.near(found[1], direction)
        return kept['ctx']

    def test_a_body_edge(self):
        ctx = self.line({'type': 'edge', 'edge': edge(20, 15, 5)}, [20, 15, 0], [0, 0, 1],
                        'setByEdge')
        self.assertEqual(ctx.loose_lines, {4})

    def test_a_sketch_line(self):
        self.line({'type': 'edge', 'edge': {'type': 'sketch_curve', 'sketch': 2, 'curve': 'l1'}},
                  [3, 4, 0], [R, R, 0], 'setByEdge', [lines_sketch()])

    def test_a_cylinder(self):
        self.world.solid = ([fake_adsk.round_face((0.5, 0.2), 0.4, 0.0, 2.0)], [])
        self.line({'type': 'through_face', 'face': face(9, 2, 10)}, [5, 2, 0], [0, 0, 1],
                  'setByCircularFace')

    def test_two_points(self):
        self.line({'type': 'two_points', 'a': vertex(20, 15, 0), 'b': point(20, 15, 20)},
                  [20, 15, 0], [0, 0, 1], 'setByTwoPoints')

    def test_reversed(self):
        self.line({'type': 'two_points', 'a': point(0, 0, 0), 'b': point(0, 0, 5)},
                  [0, 0, 0], [0, 0, -1], 'setByTwoPoints', reverse=True)

    def test_two_planes_one_a_face(self):
        self.line({'type': 'two_planes', 'a': {'type': 'plane', 'plane': XY},
                   'b': face(20, 0, 5)}, [20, 0, 0], [0, 1, 0], 'setByTwoPlanes')

    def test_square_to_a_face_at_a_vertex(self):
        self.line({'type': 'normal_to_face', 'face': face(-10, -10, 10),
                   'point': vertex(20, 15, 0)}, [20, 15, 10], [0, 0, 1],
                  'setByPerpendicularAtPoint')

    def test_square_to_a_face_at_a_free_point_is_fixed(self):
        result = self.built([axis_step({'type': 'normal_to_face', 'face': face(-10, -10, 10),
                                        'point': point(1, 2, 30)})])
        self.assertTrue([n for n in result['notes'] if 'fixed' in n])

    def test_a_revolve_axis_from_the_model(self):
        ctx = self.ctx()
        origin, direction = ctx.axis_line({'type': 'model', 'geo': edge(20, 15, 5)})
        self.near(origin, [20, 15, 0])
        self.near(direction, [0, 0, 1])


class Points(Solid):
    def test_kinds(self):
        ctx = self.ctx()
        find = self.core['geo_point']
        self.near(find(ctx, {'type': 'origin'}), [0, 0, 0])
        self.near(find(ctx, vertex(20, 15, 10)), [20, 15, 10])
        self.near(find(ctx, {'type': 'snap', 'kind': 'middle', 'of': edge(20, 15, 5),
                             'at': [20, 15, 5]}), [20, 15, 5])
        with self.assertRaisesRegex(self.core['Unsupported'], 'not round'):
            find(ctx, edge(20, 15, 5))
        with self.assertRaisesRegex(self.core['Unsupported'], 'point reference'):
            find(ctx, {'type': 'construct_point', 'feature': 1})

    def test_a_circle_center_and_a_sketch_point(self):
        rows = [dot_sketch(XY, 2), axis_step({
            'type': 'two_points', 'a': {'type': 'sketch_curve', 'sketch': 2, 'curve': 'c1'},
            'b': point(3, 2, 8)})]
        self.built(rows)
        self.setUp()
        rows[1]['def']['a'] = {'type': 'sketch_point', 'sketch': 2, 'point': 'p1'}
        self.built(rows)



# A base 60 x 40 and a boss 10 x 10 on it. SolidCraft 0.69.1 saved this face reference with the
# base 5 mm high and the boss top at 15, and kept it when the base went to 15, the boss top to
# 22, and the boss 20 mm along X: the pick now lies on the base top.
BOSS_TOP = {'type': 'face', 'at': [5, 7, 15], 'name': 'F2:+z',
            'plane': saved([0, 0, 15], [1, 0, 0], [0, 1, 0])}

# The same release: a plane 5 mm over the top of a box, saved when the box was 10 mm high. With
# the box at 16 the design still says 10 here, and a sketch on the plane is at 21.
OVER_TOP = {'type': 'offset', 'distance': '5', 'base': {
    'type': 'face', 'at': [-10, -10, 10], 'centred': True, 'name': 'F1:+z',
    'plane': saved([0, 0, 10], [1, 0, 0], [0, 1, 0])}}


class MovedFaces(Solid):
    def stepped(self):
        """The changed base and boss, and which step made which face."""
        base = fake_adsk.flat_face((-3.0, -2.0, 1.5), (6.0, 0.0, 0.0), (0.0, 4.0, 0.0))
        boss = fake_adsk.flat_face((2.0, 0.2, 2.2), (1.0, 0.0, 0.0), (0.0, 1.0, 0.0))
        self.world.solid = ([base, boss], [])
        ctx = self.ctx()
        ctx.objects[1] = types.SimpleNamespace(faces=[base])
        ctx.objects[2] = types.SimpleNamespace(faces=[boss])
        return ctx, base, boss

    def test_a_sketch_step_takes_the_face_its_name_says(self):
        ctx, _, boss = self.stepped()
        self.core['HANDLERS']['sketch'](ctx, dot_sketch(BOSS_TOP))
        self.assertEqual(self.world.named('sketches.addWithoutEdges'), [(boss,)])
        self.near(self.drawn(), [3, 2, 22])

    def test_without_the_name_two_heights_are_refused(self):
        for name in (None, 'F9:+z'):
            with self.subTest(name):
                ctx = self.stepped()[0]
                ref = dict(BOSS_TOP, name=name)
                with self.assertRaisesRegex(self.core['Unsupported'], 'cannot be told'):
                    self.core['HANDLERS']['sketch'](ctx, dot_sketch(ref))
                self.assertEqual(self.world.named('sketches.addWithoutEdges'), [])

    def test_a_step_with_faces_at_two_heights_is_refused(self):
        ctx, base, boss = self.stepped()
        ctx.objects[2] = types.SimpleNamespace(faces=[base, boss])
        with self.assertRaisesRegex(self.core['Unsupported'], 'F2:\\+z" cannot be told'):
            ctx.frame(BOSS_TOP)

    def test_a_side_face_is_told_by_its_sketch_line(self):
        near = fake_adsk.flat_face((1.0, 0.0, 0.0), (0.0, 1.0, 0.0), (0.0, 0.0, 1.0))
        far = fake_adsk.flat_face((3.0, 0.0, 0.0), (0.0, 1.0, 0.0), (0.0, 0.0, 1.0))
        self.world.solid = ([near, far], [])
        ctx = self.ctx()
        ctx.objects[3] = types.SimpleNamespace(faces=[near, far])
        ctx.rows[3] = {'sketch': 2}
        points = {'a': [30, 0, 0], 'b': [30, 10, 0]}
        ctx.sketches[2] = types.SimpleNamespace(
            row={'sketch': {'points': [{'pos': 'a'}, {'pos': 'b'}],
                            'curves': [{'id': 'l1', 'type': 'line', 'a': 0, 'b': 1}]}},
            model=points.get)
        ref = {'type': 'face', 'at': [10, 5, 5], 'name': 'F3:side:l1',
               'plane': saved([10, 0, 0], [0, 1, 0], [0, 0, 1])}
        self.frame(ref, [30, 0, 0], [0, 1, 0], [0, 0, 1], ctx)

    def test_an_offset_from_a_face_is_measured_from_the_face_there_now(self):
        self.world.solid = fake_adsk.box_solid((-2.0, -1.5, 0.0), (2.0, 1.5, 1.6))
        self.frame(OVER_TOP, [0, 0, 21], [1, 0, 0], [0, 1, 0])
        self.setUp()
        self.world.solid = fake_adsk.box_solid((-2.0, -1.5, 0.0), (2.0, 1.5, 1.6))
        self.built([plane_step(OVER_TOP),
                    dot_sketch({'type': 'construction', 'feature': 3})])
        self.near(self.drawn(), [3, 2, 21])

    def test_two_steps_with_one_reference_measure_twice(self):
        ctx = self.ctx()
        for height in (1.0, 1.6):
            ctx.root.bRepBodies[:] = []
            self.world.solid = fake_adsk.box_solid((-2.0, -1.5, 0.0), (2.0, 1.5, height))
            ctx.root.bRepBodies.append(fake_adsk.body())
            made = ctx.plane(OVER_TOP)
            self.near([made.geometry.origin.z], [height + 0.5])


if __name__ == '__main__':
    unittest.main()
