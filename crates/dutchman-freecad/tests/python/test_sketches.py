"""The sketch and nested pattern parts of the macro runtime, over a stand-in for FreeCAD.

Run with `python3 -m unittest discover -s crates/dutchman-freecad/tests/python`.
"""
import math
import pathlib
import sys
import types
import unittest

SOURCE = pathlib.Path(__file__).resolve().parents[2] / 'src'


class Vector:
    def __init__(self, x=0.0, y=0.0, z=0.0):
        self.x, self.y, self.z = float(x), float(y), float(z)

    def __add__(self, other):
        return Vector(self.x + other.x, self.y + other.y, self.z + other.z)

    def __sub__(self, other):
        return Vector(self.x - other.x, self.y - other.y, self.z - other.z)

    def __mul__(self, number):
        return Vector(self.x * number, self.y * number, self.z * number)

    @property
    def Length(self):
        return math.sqrt(self.x ** 2 + self.y ** 2 + self.z ** 2)


class Line:
    def __init__(self, start, end):
        self.StartPoint, self.EndPoint = start, end
        self.FirstParameter, self.LastParameter = 0.0, 1.0

    def value(self, t):
        return self.StartPoint + (self.EndPoint - self.StartPoint) * t

    def copy(self):
        return Line(self.StartPoint, self.EndPoint)


class BSpline:
    def buildFromPolesMultsKnots(self, poles, mults, knots, periodic, degree, weights=None):
        self.poles, self.mults, self.knots = list(poles), list(mults), list(knots)
        self.periodic, self.degree, self.weights = periodic, degree, weights


class Constraint:
    def __init__(self, kind, *args):
        self.Type, self.args = kind, args


class Sketch:
    """Holds what it is given. `reject` says which constraint the solver cannot take."""

    def __init__(self, reject):
        self.reject = reject
        self.Geometry, self.Constraints, self.construction = [], [], []
        self.Name, self.Label = 'Sketch', ''

    def addGeometry(self, geom, construction):
        self.Geometry.append(geom)
        self.construction.append(construction)
        return len(self.Geometry) - 1

    def getConstruction(self, i):
        return self.construction[i]

    def toggleConstruction(self, i):
        self.construction[i] = not self.construction[i]

    def addConstraint(self, made):
        self.Constraints.append(made)
        if self.reject(made) == 'moves':
            line = self.Geometry[0]
            self.Geometry[0] = Line(line.StartPoint, line.EndPoint + Vector(1, 0, 0))
        return len(self.Constraints) - 1

    def delConstraint(self, i):
        del self.Constraints[i]

    def setDriving(self, i, driving):
        pass

    @property
    def ConstraintCount(self):
        return len(self.Constraints)

    @property
    def RedundantConstraints(self):
        return [i + 1 for i, c in enumerate(self.Constraints) if self.reject(c) == 'repeats']

    def solve(self):
        return -2 if self.RedundantConstraints else 0


class Body:
    def __init__(self, reject=lambda c: None):
        self.reject, self.made, self.Tip = reject, [], None

    def newObject(self, kind, name):
        if kind == 'Sketcher::SketchObject':
            obj = Sketch(self.reject)
        else:
            obj = types.SimpleNamespace(TypeId=kind, Name=name, ExpressionEngine=[], SuppressedIndices=[])
        self.made.append(obj)
        return obj


def load():
    warnings = []
    app = types.ModuleType('FreeCAD')
    app.Vector = Vector
    app.GuiUp = False
    app.newDocument = lambda name: types.SimpleNamespace(recompute=lambda: None, Objects=[])
    app.Console = types.SimpleNamespace(PrintWarning=warnings.append, PrintMessage=warnings.append)
    app.Placement = lambda *args: None
    app.Rotation = lambda *args: None
    app.Units = types.SimpleNamespace(Quantity=lambda text: types.SimpleNamespace(Value=float(text.split()[0])))
    part = types.ModuleType('Part')
    part.LineSegment = Line
    part.BSplineCurve = BSpline
    sketcher = types.ModuleType('Sketcher')
    sketcher.Constraint = Constraint
    sys.modules.update({'FreeCAD': app, 'Part': part, 'Sketcher': sketcher})
    generate = (SOURCE / 'generate.rs').read_text(encoding='utf-8')
    prelude = generate.split('pub(crate) const PRELUDE: &str = r#"', 1)[1].split('"#;')[0]
    env = {'__name__': 'macro'}
    exec(prelude, env)
    for name in ('sketches.py', 'repeats.py'):
        exec((SOURCE / name).read_text(encoding='utf-8'), env)
    env['plane'] = lambda value: None
    return env, warnings


def at(piece, t):
    u = 1 - t
    a, b, c, d = piece
    return a * u ** 3 + b * (3 * u * u * t) + c * (3 * u * t * t) + d * t ** 3


def derivatives(piece, h, end):
    a, b, c, d = piece
    if end:
        return (d - c) * (3 / h), (d - c * 2 + b) * (6 / h ** 2)
    return (b - a) * (3 / h), (c - b * 2 + a) * (6 / h ** 2)


POINTS = [Vector(10, 0), Vector(0, 8), Vector(-10, 0), Vector(0, -8)]


class Curves(unittest.TestCase):
    def setUp(self):
        self.env, self.warnings = load()

    def joins_smoothly(self, pieces, h, pairs):
        for i, j in pairs:
            self.assertLess((pieces[i][3] - pieces[j][0]).Length, 1e-9)
            for left, right in zip(derivatives(pieces[i], h[i], True), derivatives(pieces[j], h[j], False)):
                self.assertLess((left - right).Length, 1e-9)

    def test_a_spline_through_points_is_the_natural_cubic(self):
        pieces, h = self.env['sketch_natural_pieces'](POINTS)
        for piece, point in zip(pieces, POINTS):
            self.assertLess((at(piece, 0) - point).Length, 1e-12)
        self.joins_smoothly(pieces, h, [(0, 1), (1, 2)])
        self.assertLess(derivatives(pieces[0], h[0], False)[1].Length, 1e-9)
        self.assertLess(derivatives(pieces[-1], h[-1], True)[1].Length, 1e-9)

    def test_a_closed_spline_is_smooth_where_it_closes(self):
        pieces, h = self.env['sketch_cyclic_pieces'](POINTS + POINTS[:1])
        self.joins_smoothly(pieces, h, [(0, 1), (1, 2), (2, 3), (3, 0)])

    def test_points_are_not_taken_for_poles(self):
        geom = self.env['sketch_spline']({'pts': [0, 1, 2, 3]}, POINTS)
        self.assertEqual(geom.mults, [4, 1, 1, 4])
        self.assertEqual(len(geom.poles), 6)

    def test_a_control_spline_stays_as_it_was(self):
        geom = self.env['sketch_spline']({'pts': [0, 1, 2, 3], 'control': True, 'degree': 3}, POINTS)
        self.assertEqual((geom.poles, geom.mults, geom.knots), (POINTS, [4, 4], [0.0, 1.0]))

    def test_a_closed_control_spline_takes_its_points_round_again(self):
        curve = {'pts': [0, 1, 2, 3], 'control': True, 'periodic': True, 'degree': 3}
        geom = self.env['sketch_spline'](curve, POINTS)
        self.assertEqual(geom.poles, POINTS + POINTS[:3])
        self.assertEqual((geom.mults, geom.knots), ([1] * 11, [float(k) for k in range(11)]))

    def test_a_control_spline_keeps_its_own_knots_and_weights(self):
        nurbs = {'knots': [0, 0, 0, 1, 3, 3, 3], 'weights': [1, 2, 0.5, 1]}
        geom = self.env['sketch_spline']({'pts': [0, 1, 2, 3], 'control': True, 'degree': 2, 'nurbs': nurbs}, POINTS)
        self.assertEqual((geom.knots, geom.mults, geom.weights), ([0.0, 1.0, 3.0], [3, 1, 3], [1, 2, 0.5, 1]))

    def test_tangent_handles_set_the_slopes(self):
        points = POINTS[:2]
        handles = [points[0] + Vector(0, 2), points[1] + Vector(2, 0)]
        pieces, h = self.env['sketch_handle_pieces'](points, handles, False)
        unit = h[0] / 3
        start = derivatives(pieces[0], h[0], False)[0]
        self.assertLess((start - Vector(0, 2 / unit)).Length, 1e-9)
        end = derivatives(pieces[0], h[0], True)[0]
        self.assertLess((end - Vector(-2 / unit, 0)).Length, 1e-9)

    def test_a_conic_is_a_rational_quadratic(self):
        curve = {'a': 0, 'b': 2, 'apex': 1, 'rho': 0.75}
        geom = self.env['sketch_conic'](curve, POINTS)
        self.assertEqual(geom.poles, [POINTS[0], POINTS[1], POINTS[2]])
        self.assertEqual((geom.degree, geom.mults, geom.weights), (2, [3, 3], [1.0, 3.0, 1.0]))


def row(constraints):
    return {'name': 'Outline', 'plane': {}, 'sketch': {
        'points': [{'pos': p} for p in ([0, 0], [5, 5], [25, 5], [25, 15])],
        'curves': [{'type': 'line', 'a': 1, 'b': 2}, {'type': 'line', 'a': 2, 'b': 3}],
        'constraints': constraints}}


class Relations(unittest.TestCase):
    CONSTRAINTS = [{'id': 'k1', 'type': 'horizontal_points', 'p': 1, 'q': 2},
                   {'id': 'k2', 'type': 'vertical_points', 'p': 2, 'q': 3},
                   {'id': 'k3', 'type': 'length', 'l': 0, 'value': 20.0}]

    def build(self, constraints, reject=lambda c: None):
        env, warnings = load()
        obj = env['sketch'](row(constraints), Body(reject))
        return [c.Type for c in obj.Constraints], obj, warnings

    def test_relations_between_points_are_taken_over(self):
        kinds, _, warnings = self.build(self.CONSTRAINTS)
        self.assertEqual(kinds, ['Coincident', 'Horizontal', 'Vertical', 'Distance'])
        self.assertEqual(warnings, [])

    def test_a_repeated_relation_is_left_out_by_name(self):
        kinds, _, warnings = self.build(self.CONSTRAINTS, lambda c: 'repeats' if c.Type == 'Vertical' else None)
        self.assertEqual(kinds, ['Coincident', 'Horizontal', 'Distance'])
        self.assertEqual(len(warnings), 1)
        self.assertIn('vertical points relation k2', warnings[0])

    def test_a_relation_that_would_move_the_shape_is_left_out(self):
        kinds, obj, warnings = self.build(self.CONSTRAINTS, lambda c: 'moves' if c.Type == 'Distance' else None)
        self.assertEqual(kinds, ['Coincident', 'Horizontal', 'Vertical'])
        self.assertEqual((obj.Geometry[0].EndPoint - Vector(25, 5)).Length, 0)
        self.assertIn('would move the sketch', warnings[0])

    def test_a_relation_freecad_has_no_match_for_is_noted_once(self):
        unknown = {'id': 'k4', 'type': 'smooth', 'a': 0, 'b': 1}
        kinds, _, warnings = self.build(self.CONSTRAINTS + [unknown],
                                        lambda c: 'repeats' if c.Type == 'Vertical' else None)
        self.assertEqual(kinds, ['Coincident', 'Horizontal', 'Distance'])
        self.assertEqual(sum('smooth relation k4' in w for w in warnings), 1)

    def test_joined_ends_that_repeat_each_other_go_without_a_note(self):
        kinds, _, warnings = self.build([], lambda c: 'repeats' if c.Type == 'Coincident' else None)
        self.assertEqual((kinds, warnings), ([], []))


class NestedPatterns(unittest.TestCase):
    def setUp(self):
        self.env, _ = load()
        self.body = Body()
        inner = types.SimpleNamespace(TypeId='PartDesign::LinearPattern', Direction='d', Length=16, Occurrences=3,
                                      Reversed=False, ExpressionEngine=[], SuppressedIndices=[])
        self.objects = {('pattern', 'Row'): ([inner], ['Bore'])}
        self.names = {'Bore': 'bore', 'Row': inner}
        outer = types.SimpleNamespace(TypeId='PartDesign::PolarPattern', SuppressedIndices=[])
        self.env['polar_copies'] = lambda followed, layout, body, originals: [outer]
        self.outer = outer

    def stack(self, features):
        layout = {'type': 'circular'}
        return self.env['pattern_stack']({'features': features}, self.body, self.objects, self.names, {}, layout)

    def test_every_copy_of_one_is_repeated_by_the_other(self):
        obj, seeds = self.stack(['Bore', 'Row'])
        self.assertEqual((obj.TypeId, obj.Originals, seeds), ('PartDesign::MultiTransform', ['bore'], ['Bore']))
        self.assertEqual([t.TypeId for t in obj.Transformations],
                         ['PartDesign::LinearPattern', 'PartDesign::PolarPattern'])

    def test_a_pattern_without_what_it_repeats_is_refused(self):
        with self.assertRaisesRegex(RuntimeError, 'not supported yet'):
            self.stack(['Row'])


if __name__ == '__main__':
    unittest.main()
