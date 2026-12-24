"""What Fusion 2707.1.38 answered about its API, held against the fake API and the runtime.

The part is a box 40 x 30 x 10 mm centered on the Z axis with its bottom on the XY plane, a
rod of radius 4 mm and height 20 mm at (50, 7), and a prism with a slanted wall. Every number
in `MEASURED_*` was read back from Fusion. Lengths are mm."""
import math
import unittest

import fake_adsk
import test_assembly
from test_core import fake_adsk  # noqa: F401  (puts the runtime folder on the path)
from test_refs import (Solid, XY, axis_step, box, dot_sketch, edge, face, lines_sketch,
                       on_face, plane_step, point, vertex)

R = 0.707107
SLANT = [0.514496, 0.857493, 0.0]

# face: (outward normal, sketch x, sketch y, sketch origin)
MEASURED_SKETCHES = {
    'top': ([0, 0, 1], [1, 0, 0], [0, 1, 0], [0, 0, 10]),
    'bottom': ([0, 0, -1], [-1, 0, 0], [0, 1, 0], [0, 0, 0]),
    '+x': ([1, 0, 0], [0, 1, 0], [0, 0, 1], [20, 0, 0]),
    '-x': ([-1, 0, 0], [0, -1, 0], [0, 0, 1], [-20, 0, 0]),
    '+y': ([0, 1, 0], [-1, 0, 0], [0, 0, 1], [0, 15, 0]),
    '-y': ([0, -1, 0], [1, 0, 0], [0, 0, 1], [0, -15, 0]),
    'tilted': (SLANT, [-0.857493, 0.514496, 0], [0, 0, 1], [26.47059, 44.11765, 0]),
}

# (plane origin, normal); Fusion's origin is any point of the plane.
MEASURED_PLANES = {
    'midplane parallel': ([0, 0, 5], [1, 0, 0]),
    'midplane meeting': ([9.3934, 4.3934, 5], [R, -R, 0]),
    'angle 30': ([20, 0, 10], [0.5, 0, 0.866025]),
    'angle -30': ([20, 0, 10], [-0.5, 0, 0.866025]),
    'angle 180 - 30': ([20, 0, 10], [0.5, 0, -0.866025]),
    'angle 180 + 30': ([20, 0, 10], [-0.5, 0, -0.866025]),
    'angle about X from XZ': ([12.125, 0, 0], [0, 0.866025, 0.5]),
    'along upright edge': ([20, 15, 2.5], [0, 0, 1]),
    'along sketch line': ([5.5, 42.5, 0], [R, R, 0]),
    'three vertices': ([20, 15, 10], [0, -0.316228, 0.948683]),
    'three sketch points': ([0, 0, 5], [0, -0.371391, 0.928477]),
    'two edges': ([20, 15, 0], [-0.6, 0.8, 0]),
    'angle 90 from a face': ([20, 0, 10], [0, 0, -1]),
}

# (base, degrees): (plane origin, outward normal)
MEASURED_TANGENTS = {
    ('XZ', 0): ([50, 3, 10], [0, -1, 0]),
    ('XZ', 30): ([52, 3.5359, 10], [0.5, -0.866025, 0]),
    ('XZ', -90): ([46, 7, 10], [-1, 0, 0]),
    ('YZ', 0): ([54, 7, 10], [1, 0, 0]),
    ('YZ', 30): ([53.4641, 9, 10], [0.866025, 0.5, 0]),
    ('YZ', -90): ([50, 3, 10], [0, -1, 0]),
}

MEASURED_AXES = {
    'edge': ([20, 15, 0], [0, 0, 1]),
    'sketch line': ([3, 40, 0], [R, R, 0]),
    'two vertices': ([20, 15, 0], [-0.970143, 0, 0.242536]),
    'two sketch points': ([0, 0, 5], [1, 0, 0]),
    'cylinder face': ([50, 7, 0], [0, 0, 1]),
    'two faces': ([20, 0, 10], [0, -1, 0]),
    'square to top at a vertex': ([20, 15, 10], [0, 0, 1]),
}

ROD = face(54, 7, 10)
LINE = {'type': 'sketch_curve', 'sketch': 2, 'curve': 'l1'}


def rod():
    return fake_adsk.round_face((5.0, 0.7), 0.4000000000000004, 0.0, 2.0)


def part():
    faces, edges = box()
    return faces + [rod()], edges


class Measured(Solid):
    def setUp(self):
        super().setUp()
        self.world.solid = part()

    def same_plane(self, made, measured):
        origin, normal = measured
        found = [v * 10 for v in fake_adsk._xyz(made.geometry.origin)]
        across = fake_adsk._xyz(made.geometry.normal)
        self.assertAlmostEqual(abs(sum(a * b for a, b in zip(across, normal))), 1.0, 5,
                               '%s != %s' % (across, normal))
        self.assertAlmostEqual(sum((a - b) * n for a, b, n in zip(found, origin, normal)), 0, 3,
                               '%s is off the plane through %s' % (found, origin))


class FaceSketches(Measured):
    def test_the_fake_turns_a_sketch_as_fusion_did(self):
        ctx = self.ctx()
        for name, (normal, x, y, origin) in MEASURED_SKETCHES.items():
            with self.subTest(name):
                if name == 'tilted':
                    # The prism's slanted wall runs from (100, 0) to (70, 18), 24 mm high.
                    found = fake_adsk.flat_face((10.0, 0.0, 0.0), (-3.0, 1.8, 0.0),
                                                (0.0, 0.0, 2.4))
                else:
                    found = self.world.solid[0][list(MEASURED_SKETCHES).index(name)]
                self.near(found.normal, normal, 5)
                sketch = ctx.root.sketches.addWithoutEdges(found)
                self.near(self.core['vector_list'](sketch.xDirection), x, 5)
                self.near(self.core['vector_list'](sketch.yDirection), y, 5)
                self.near([v * 10 for v in sketch.origin], origin, 4)
                self.assertEqual(len(sketch.curves), 0)
                # `add` projects the outline, and deleting all of it leaves nothing.
                outlined = ctx.root.sketches.add(found)
                self.assertEqual(len(outlined.curves), 4)
                for curve in list(outlined.curves):
                    self.assertTrue(curve.deleteMe())
                self.assertEqual((len(outlined.curves), outlined.profiles.count), (0, 0))

    def test_a_sketch_on_each_face_draws_where_it_was_saved(self):
        for name, (normal, x, y, origin) in MEASURED_SKETCHES.items():
            with self.subTest(name):
                self.setUp()
                if name == 'tilted':
                    self.world.solid = ([fake_adsk.flat_face(
                        (10.0, 0.0, 0.0), (-3.0, 1.8, 0.0), (0.0, 0.0, 2.4))], [])
                at = self.core['add'](origin, self.core['add'](
                    self.core['scale'](x, 3), self.core['scale'](y, 2)))
                pick = [85, 9, 12] if name == 'tilted' else at
                self.built([dot_sketch(on_face(origin, x, y, pick))])
                self.near(self.drawn(), at)
                self.assertEqual(len(self.world.named('sketches.addWithoutEdges')), 1)

    def test_a_sketch_on_the_top_moves_with_it(self):
        self.world.solid = fake_adsk.box_solid((-2.0, -1.5, 0.0), (2.0, 1.5, 1.6))
        sketch = self.ctx().root.sketches.addWithoutEdges(self.world.solid[0][0])
        self.near([v * 10 for v in sketch.origin], [0, 0, 16])


class JoinedFaces(Measured):
    """A boss joined over the box's (-x, -y) corner, flush with both walls, after the box grew
    to 16. The box's list kept four faces; the two merged walls are in the boss's list."""

    BOX = [([0, 1, 0], [0, 15, 8]), ([1, 0, 0], [20, 0, 8]), ([0, 0, 1], [0, 0, 16]),
           ([0, 0, -1], [0, 0, 0])]
    BOSS = [([0, 1, 0], [-15, -5, 18.5]), ([1, 0, 0], [-10, -10, 18.5]),
            ([0, 0, 1], [-15, -10, 21]), ([0, -1, 0], [0, -15, 10.5]),
            ([-1, 0, 0], [-20, 0, 10.5])]

    def joined(self, box_extra=()):
        def made(normal, at):
            across = [(0, 1, 0), (0, 0, 1)] if normal[0] else \
                [(0, 0, 1), (1, 0, 0)] if normal[1] else [(1, 0, 0), (0, 1, 0)]
            u, v = across if sum(normal) > 0 else across[::-1]
            corner = tuple(c / 10 - 0.5 * (a + b) for c, a, b in zip(at, u, v))
            return fake_adsk.flat_face(corner, u, v)

        held = [made(*one) for one in self.BOX + list(box_extra)]
        boss = [made(*one) for one in self.BOSS]
        self.world.solid = (held + boss, [])
        ctx = self.ctx()
        ctx.objects[1] = fake_adsk.Feature(faces=fake_adsk.Faces(held))
        ctx.objects[2] = fake_adsk.Feature(faces=fake_adsk.Faces(boss))
        ctx.rows[1] = {'sketch': 9}
        # The box's sketch: its -x line and its +x line.
        corners = {'a': [-20, -15, 0], 'b': [-20, 15, 0], 'c': [20, -15, 0], 'd': [20, 15, 0]}
        ctx.sketches[9] = fake_adsk.types.SimpleNamespace(row={'sketch': {
            'points': [{'pos': key} for key in 'abcd'],
            'curves': [{'id': 'west', 'type': 'line', 'a': 0, 'b': 1},
                       {'id': 'east', 'type': 'line', 'a': 2, 'b': 3}]}}, model=corners.get)
        return ctx, held, boss

    def chosen(self, ctx, name, origin, x, y):
        ref = dict(on_face(origin, x, y, origin), name=name)
        return self.core['stated_face'](ctx, ref, ctx.saved_frame(ref))[0]

    def test_a_merged_wall_is_found_outside_its_steps_list(self):
        ctx, _, boss = self.joined()
        self.assertIs(self.chosen(ctx, 'F1:side:west', [-20, 0, 0], [0, -1, 0], [0, 0, 1]),
                      boss[4])
        self.assertIs(self.chosen(ctx, 'F1:-x', [-20, 0, 0], [0, -1, 0], [0, 0, 1]), boss[4])

    def test_the_line_passes_over_another_wall_of_the_part(self):
        # A wall facing -x somewhere else: without the line it would be one of two.
        ctx, held, boss = self.joined()
        ctx.root.bRepBodies.append(fake_adsk.body())
        other = fake_adsk.flat_face((0.5, 0.0, 0.0), (0.0, 0.0, 1.0), (0.0, 1.0, 0.0))
        self.world.solid = (self.world.solid[0] + [other], [])
        self.assertIs(self.chosen(ctx, 'F1:side:west', [-20, 0, 0], [0, -1, 0], [0, 0, 1]),
                      boss[4])
        with self.assertRaisesRegex(self.core['Unsupported'], 'cannot be told'):
            self.chosen(ctx, 'F1:-x', [-20, 0, 0], [0, -1, 0], [0, 0, 1])

    def test_another_wall_left_in_the_list_is_not_taken_for_it(self):
        # The step keeps a second face that way, off the line: it is never chosen silently.
        ctx, _, _ = self.joined(box_extra=[([-1, 0, 0], [5, 0, 8])])
        with self.assertRaisesRegex(self.core['Unsupported'], 'F1:side:west" cannot be told'):
            self.chosen(ctx, 'F1:side:west', [-20, 0, 0], [0, -1, 0], [0, 0, 1])

    def test_a_face_still_listed_is_taken(self):
        ctx, held, _ = self.joined()
        self.assertIs(self.chosen(ctx, 'F1:side:east', [20, 0, 0], [0, 1, 0], [0, 0, 1]),
                      held[1])


class Planes(Measured):
    def test_the_fake_makes_each_plane_as_fusion_did(self):
        ctx = self.ctx()
        faces, _ = self.world.solid
        top, _, plus_x, minus_x, plus_y, _, side = faces
        upright = fake_adsk.segment((2.0, 1.5, 0.0), (2.0, 1.5, 1.0))
        other = fake_adsk.segment((-2.0, -1.5, 0.0), (-2.0, -1.5, 1.0))
        along_y = fake_adsk.segment((2.0, -1.5, 1.0), (2.0, 1.5, 1.0))
        sketch = ctx.root.sketches.add(ctx.root.xYConstructionPlane)
        line = sketch.sketchCurves.sketchLines.addByTwoPoints(
            ctx.point([3, 40, 0]), ctx.point([13, 50, 0]))
        corners = [sketch.sketchPoints.add(ctx.point(p))
                   for p in ([0, 0, 5], [10, 0, 5], [0, 10, 9])]
        vertices = [fake_adsk.Vertex(geometry=ctx.point(p))
                    for p in ([20, 15, 10], [-20, 15, 10], [-20, -15, 0])]
        text = fake_adsk.ValueInput.createByString
        real = fake_adsk.ValueInput.createByReal
        x_axis, xz = ctx.root.xConstructionAxis, ctx.root.xZConstructionPlane
        ways = {
            'midplane parallel': lambda g: g.setByTwoPlanes(plus_x, minus_x),
            'midplane meeting': lambda g: g.setByTwoPlanes(plus_x, plus_y),
            'angle 30': lambda g: g.setByAngle(along_y, text('30 deg'), top),
            'angle -30': lambda g: g.setByAngle(along_y, text('-(30 deg)'), top),
            'angle 180 - 30': lambda g: g.setByAngle(along_y, text('180 deg - (30 deg)'), top),
            'angle 180 + 30': lambda g: g.setByAngle(along_y, text('180 deg + (30 deg)'), top),
            'angle about X from XZ': lambda g: g.setByAngle(x_axis, text('30 deg'), xz),
            'along upright edge': lambda g: g.setByDistanceOnPath(
                ctx.root.features.createPath(upright, False), real(0.25)),
            'along sketch line': lambda g: g.setByDistanceOnPath(
                ctx.root.features.createPath(line, False), real(0.25)),
            'three vertices': lambda g: g.setByThreePoints(*vertices),
            'three sketch points': lambda g: g.setByThreePoints(*corners),
            'two edges': lambda g: g.setByTwoEdges(upright, other),
            'angle 90 from a face': lambda g: g.setByAngle(along_y, text('90 deg'), plus_x),
        }
        self.assertEqual(set(ways), set(MEASURED_PLANES))
        for name, way in ways.items():
            with self.subTest(name):
                spec = ctx.root.constructionPlanes.createInput()
                self.assertTrue(way(spec))
                self.same_plane(ctx.root.constructionPlanes.add(spec), MEASURED_PLANES[name])
        for (base, degrees), measured in MEASURED_TANGENTS.items():
            with self.subTest(base=base, degrees=degrees):
                spec = ctx.root.constructionPlanes.createInput()
                self.assertTrue(spec.setByTangent(side, text('%d deg' % degrees),
                                                  ctx.origin_plane(base)))
                made = ctx.root.constructionPlanes.add(spec)
                self.same_plane(made, measured)
                self.near(fake_adsk._xyz(made.geometry.normal), measured[1], 5)

    def follows(self, ref, measured, method, more=()):
        """The runtime makes the plane the way Fusion can follow, at Fusion's place."""
        self.setUp()
        ctx = self.ctx()
        for row in more:
            ctx.rows[row['id']] = row
            self.core['HANDLERS'][row['type']](ctx, row)
        made = self.core['derived_plane'](ctx, ref, 'P')
        self.assertTrue(self.world.named(method), self.world.calls)
        self.assertFalse([n for n in ctx.notes if 'fixed' in n], ctx.notes)
        self.same_plane(made, measured)

    def test_the_runtime_follows_the_model_to_the_measured_planes(self):
        top = on_face([0, 0, 10], [1, 0, 0], [0, 1, 0], [0, 0, 10])

        def angle(degrees):
            return {'type': 'at_angle', 'base': top, 'angle': '%d deg' % degrees,
                    'line': edge(20, 0, 10)}
        cases = [
            ({'type': 'midplane', 'a': face(20, 0, 5), 'b': face(-20, 0, 5)},
             'midplane parallel', 'setByTwoPlanes'),
            ({'type': 'midplane', 'a': face(20, 0, 5), 'b': face(0, 15, 5)},
             'midplane meeting', 'setByTwoPlanes'),
            (angle(30), 'angle 30', 'setByAngle'),
            (angle(-30), 'angle -30', 'setByAngle'),
            ({'type': 'three_points', 'a': vertex(20, 15, 10), 'b': vertex(-20, 15, 10),
              'c': vertex(-20, -15, 0)}, 'three vertices', 'setByThreePoints'),
            ({'type': 'two_edges', 'a': edge(20, 15, 5), 'b': edge(-20, -15, 5)},
             'two edges', 'setByTwoEdges'),
            ({'type': 'perpendicular', 'plane': face(20, 0, 5), 'line': edge(20, 0, 10)},
             'angle 90 from a face', 'setByAngle'),
        ]
        for ref, name, method in cases:
            with self.subTest(name):
                self.follows(ref, MEASURED_PLANES[name], method)
        self.follows({'type': 'along_path', 'path': LINE, 't': '0.25'},
                     MEASURED_PLANES['along sketch line'], 'setByDistanceOnPath',
                     [lines_sketch(start=(3, 40), end=(13, 50))])

    def test_the_runtime_makes_each_measured_tangent_plane(self):
        for key, (origin, normal) in MEASURED_TANGENTS.items():
            with self.subTest(key):
                self.follows({'type': 'tangent', 'face': ROD, 'at': origin},
                             (origin, normal), 'setByTangent')

    def test_the_rod_reads_as_a_cylinder_and_its_rim_as_a_circle(self):
        ctx = self.ctx()
        kind, surface = self.core['surface_of'](ctx, ctx.face_at([54, 7, 10]))
        self.assertEqual(kind, 'cylinder')
        foot, out = self.core['surface_foot'](kind, surface, [60, 7, 12])
        self.near(foot, [54, 7, 12], 6)
        self.near(out, [1, 0, 0], 6)
        circle = fake_adsk.types.SimpleNamespace(
            curveType='circle', center=fake_adsk.Point3D.create(5.0, 0.7, 2.0),
            normal=fake_adsk.Vector3D.create(0, 0, 1))
        types = fake_adsk.sys.modules['adsk.core'].Curve3DTypes
        types.Circle3DCurveType = 'circle'
        ctx.edge_at = lambda at, ref=None: fake_adsk.types.SimpleNamespace(geometry=circle)
        self.near(self.core['geo_point'](ctx, edge(54, 7, 20)), [50, 7, 20])
        origin, along, reversible = self.core['geo_line'](ctx, edge(54, 7, 20))
        self.near(origin, [50, 7, 20])
        self.near(along, [0, 0, 1])
        self.assertTrue(reversible)


class Axes(Measured):
    def test_the_runtime_makes_each_axis_where_fusion_did(self):
        cases = {
            'edge': {'type': 'edge', 'edge': edge(20, 15, 5)},
            'sketch line': {'type': 'edge', 'edge': LINE},
            'two vertices': {'type': 'two_points', 'a': vertex(20, 15, 0),
                             'b': vertex(-20, 15, 10)},
            'two sketch points': {'type': 'two_points', 'a': point(0, 0, 5),
                                  'b': point(10, 0, 5)},
            'cylinder face': {'type': 'through_face', 'face': ROD},
            'two faces': {'type': 'two_planes', 'a': face(20, 0, 5), 'b': face(0, 0, 10)},
            'square to top at a vertex': {'type': 'normal_to_face', 'face': face(0, 0, 10),
                                          'point': vertex(20, 15, 10)},
        }
        self.assertEqual(set(cases), set(MEASURED_AXES))
        for name, definition in cases.items():
            with self.subTest(name):
                self.setUp()
                ctx = self.ctx()
                row = lines_sketch(start=(3, 40), end=(13, 50))
                self.core['HANDLERS']['sketch'](ctx, row)
                made = self.core['construction_axis'](ctx, definition, 'A')[0]
                origin, direction = MEASURED_AXES[name]
                self.near([v * 10 for v in fake_adsk._xyz(made.geometry.origin)], origin)
                self.near(fake_adsk._xyz(made.geometry.direction), direction, 5)
                self.assertFalse([n for n in ctx.notes if 'fixed' in n], ctx.notes)

    def test_an_axis_fusion_runs_the_other_way_is_the_same_axis(self):
        made = fake_adsk.axis((0, 1, 0), (2.0, 0.0, 1.0))
        self.assertFalse(self.core['axis_differs'](made, [20, 0, 10], [0, -1, 0]))


# Components. `turned` is a quarter turn about +Z and a move, as rows.
def turned(x, y, z):
    return [[0.0, -1.0, 0.0, x], [1.0, 0.0, 0.0, y], [0.0, 0.0, 1.0, z]]


FRAME = test_assembly.cm(800, 640, (0, 0, 0), (20, 10, 4), (10, 5, 2), 6)
KNOB = test_assembly.cm(12, 40, (0, 0, 0), (2, 1, 6), (1, 0.5, 3), 6)
# Every body where Fusion had it: (box low, box high, center).
MEASURED_BODIES = [
    ([36, 7, 12], [38, 8, 18], [37, 7.5, 15]),
    ([30, 5, 0], [40, 25, 4], [35, 15, 2]),
    ([36, 67, 19], [38, 68, 25], [37, 67.5, 22]),
    ([30, 65, 7], [40, 85, 11], [35, 75, 9]),
]


class Components(test_assembly.Harness):
    """The two components of the probe: "Frame" placed twice, "Knob" inside it."""

    def setUp(self):
        super().setUp()
        test_assembly.SHAPES.update(probe_frame=FRAME, probe_knob=KNOB)
        for name in ('probe_frame', 'probe_knob'):
            self.addCleanup(test_assembly.SHAPES.pop, name, None)

    def probe(self, knob_name='Knob'):
        data = test_assembly.design(
            [test_assembly.part(2, 'Frame', [0], 'probe_frame'),
             test_assembly.part(5, knob_name, [1], 'probe_knob')],
            [test_assembly.step(1, 'probe_frame'), test_assembly.step(2, 'probe_knob')])
        data['components'] = [
            {'id': 2, 'name': 'Frame', 'occurrences': [
                {'parent': 0, 'transform': turned(40, 5, 0)},
                {'parent': 0, 'transform': turned(40, 65, 7)}]},
            {'id': 5, 'name': knob_name, 'occurrences': [
                {'parent': 2, 'transform': turned(3, 2, 12)}]}]
        return data

    def stand(self, data):
        return self.run_design(data, steps=[None, None], whole=None, expected=None)

    def bodies(self):
        def box_of(body):
            box = body.preciseBoundingBox
            center = body.getPhysicalProperties(None).centerOfMass
            return tuple([round(v * 10, 4) for v in fake_adsk._xyz(p)]
                         for p in (box.minPoint, box.maxPoint, center))
        return sorted(box_of(b) for b in self.core['shown_bodies'](self.root, []))

    def test_every_body_stands_where_fusion_had_it(self):
        result = self.stand(self.probe())
        self.assertNotIn('error', result, result.get('error'))
        self.assertEqual(self.bodies(), sorted(
            tuple([float(v) for v in p] for p in one) for one in MEASURED_BODIES))
        first, second = self.root.occurrences
        self.assertEqual(first.component, second.component)
        self.assertEqual(second.transform2.asArray()[:8], [0, -1, 0, 4, 1, 0, 0, 6.5])
        self.assertEqual(first.component.occurrences[0].transform2.asArray()[:4],
                         [0, -1, 0, 0.3])

    def test_parameters_of_a_feature_go_to_its_component(self):
        self.stand(self.probe())
        frame = self.root.occurrences[0].component
        before = frame.modelParameters.count, self.root.modelParameters.count
        spec = frame.features.extrudeFeatures.createInput('profile', 'new')
        spec.values.append('4 mm')
        frame.features.extrudeFeatures.add(spec)
        self.assertEqual((frame.modelParameters.count, self.root.modelParameters.count),
                         (before[0] + 1, before[1]))

    def test_hiding_an_occurrence_leaves_its_bodies_lit(self):
        self.stand(self.probe())
        second = self.root.occurrences[1]
        second.isLightBulbOn = False
        self.assertTrue(second.bRepBodies[0].isLightBulbOn)
        # A body's own light bulb is one for every placement of it.
        second.bRepBodies[0].isLightBulbOn = False
        self.assertFalse(self.root.occurrences[0].bRepBodies[0].isLightBulbOn)

    def test_a_name_that_is_taken_is_numbered_and_noted(self):
        result = self.stand(self.probe(knob_name='Frame'))
        frame = self.root.occurrences[0].component
        self.assertEqual(frame.occurrences[0].component.name, 'Frame (1)')
        self.assertIn('the component "Frame" is named "Frame (1)" in Fusion', result['notes'])

    def into_frame(self, stays=False):
        self.world.import_item_stays = stays
        self.stand(self.probe())
        frame = self.root.occurrences[0].component
        ctx = self.core['component_context'](
            self.core['Ctx'](fake_adsk.sys.modules['adsk'], fake_adsk.Application.current,
                             fake_adsk.Application.current.activeProduct, self.root), frame)
        before = [len(frame.bRepBodies), len(frame.occurrences)]
        mark = self.core['import_mark'](ctx)
        added = self.core['import_step'](ctx, 'step knob')
        return frame, ctx, mark, added, before

    def test_an_import_lands_one_level_below_and_is_taken_out_again(self):
        for stays in (False, True):
            with self.subTest(stays=stays):
                self.setUp()
                frame, ctx, mark, added, before = self.into_frame(stays)
                self.assertEqual(len(added), 1)
                self.assertEqual([len(frame.bRepBodies), len(frame.occurrences)],
                                 [before[0], before[1] + 1])
                count = ctx.design.timeline.count
                self.assertIsNone(ctx.design.timeline.item(count - 1).entity)
                self.assertTrue(self.core['remove_import'](ctx, mark))
                self.assertEqual([len(frame.bRepBodies), len(frame.occurrences)], before)

    def test_an_import_that_cannot_be_taken_out_is_said(self):
        _, ctx, mark, _, _ = self.into_frame()
        self.world.stuck = True
        self.assertFalse(self.core['remove_import'](ctx, mark))



if __name__ == '__main__':
    unittest.main()
