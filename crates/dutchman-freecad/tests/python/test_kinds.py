"""The decisions of the macro's surfaces, face edits, and corner steps, over a stand-in for
FreeCAD: which rows they take, which edge takes which distance, and what is refused.

Run with `python3 -m unittest discover -s crates/dutchman-freecad/tests/python`.
"""
import math
import pathlib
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


def thing(**fields):
    return types.SimpleNamespace(**fields)


class Line:
    pass


class Probe:
    def __init__(self, point):
        self.Point = point

    def distToShape(self, other):
        return ((self.Point - other.Point).Length, [], [])


class Tool:
    """Keeps the faces it was made of, so that a test reads the chamfer's plane."""

    def __init__(self, faces):
        self.faces, self.Volume = faces, 1.0


class Sheets:
    def __init__(self, area, solids=()):
        self.Area, self.Faces, self.Solids, self.Vertexes = area, [self], list(solids), []


def runtime(compared):
    part = thing(Line=Line, Vertex=Probe, makePolygon=lambda points: points,
                 Face=lambda wire: wire, Shell=lambda faces: faces, Solid=Tool,
                 makeCompound=lambda shapes: thing(compound=list(shapes)))
    names = {
        'App': thing(Vector=Vector), 'Part': part, 'math': math,
        'rebuild': lambda row, *rest: ('plain', row['type']),
        'compare_original': lambda rebuilt, original: compared.append(original),
    }
    exec(compile((SOURCE / 'kinds.py').read_text(encoding='utf-8'), 'kinds.py', 'exec'), names)
    return names


def corner(ends):
    """A solid with one corner at the origin and straight edges to `ends`."""
    at = thing(Point=Vector())
    at.distToShape = lambda probe: probe.distToShape(at)
    edges = [thing(Curve=Line(), Vertexes=[at, thing(Point=Vector(*end))]) for end in ends]
    return thing(Vertexes=[at], Edges=edges)


class CornerTests(unittest.TestCase):
    def cut(self, ends, distances):
        names = runtime([])
        tool = names['kinds_corner']({'name': 'Corner'}, corner(ends), Vector(), distances)
        # The last face of the tool is the chamfer: its points are on the three edges.
        points = tool.faces[-1][:3]
        return sorted((round(p.x, 9), round(p.y, 9), round(p.z, 9)) for p in points)

    def test_distances_go_to_the_edges_most_along_x_then_y_then_the_last(self):
        # Listed z, x, y, so that the order of the list cannot be what is used.
        found = self.cut([(0, 0, -10), (-10, 0, 0), (0, 10, 0)], [2, 3, 4])
        self.assertEqual(found, sorted([(-2, 0, 0), (0, 3, 0), (0, 0, -4)]))

    def test_edges_that_lean_alike_are_not_guessed_between(self):
        with self.assertRaisesRegex(RuntimeError, 'is not clear: Corner'):
            self.cut([(10, 10, 0), (10, -10, 0), (0, 0, 10)], [2, 3, 4])

    def test_one_distance_needs_no_order(self):
        found = self.cut([(10, 10, 0), (10, -10, 0), (0, 0, 10)], [2, 2, 2])
        self.assertEqual(len(found), 3)

    def test_a_distance_longer_than_its_edge_is_refused(self):
        with self.assertRaisesRegex(RuntimeError, 'does not fit its edge'):
            self.cut([(10, 0, 0), (0, 10, 0), (0, 0, 10)], [11, 1, 1])


class MemberTests(unittest.TestCase):
    def check(self, lines):
        names = runtime([])
        names['kinds_line'] = lambda row, objects, sketch, line: [Vector(*p) for p in lines[line]]
        names['kinds_member_ends']({'name': 'Frame', 'path_sketch': 1, 'lines': list(lines)}, {})

    def test_members_that_meet_at_a_corner_are_refused(self):
        with self.assertRaisesRegex(RuntimeError, 'meet at a corner'):
            self.check({'a': [(0, 0, 0), (10, 0, 0)], 'b': [(10, 0, 0), (10, 5, 0)]})
        self.check({'a': [(0, 0, 0), (10, 0, 0)], 'b': [(0, 30, 0), (10, 30, 0)]})


class DispatchTests(unittest.TestCase):
    def test_only_marked_rows_are_built_here(self):
        names = runtime([])
        self.assertEqual(names['rebuild']({'type': 'loft'}, None, {}, {}, None), ('plain', 'loft'))

    def test_open_surfaces_are_left_out_of_the_solid_comparison(self):
        compared = []
        names = runtime(compared)
        solid = thing(Faces=[thing(Area=6.0)])
        original = thing(Faces=[thing(Area=6.0), thing(Area=3.0)], Solids=[solid])
        names['Part'].makeCompound = lambda shapes: thing(
            compound=list(shapes), distToShape=lambda probe: (0.0, [], []))
        names['kinds_sheets']['Body1'] = (thing(Shape=Sheets(3.0)), None)
        names['kinds_sheets']['Body1'][0].Shape.Faces = []
        names['compare_original']('rebuilt', original)
        self.assertEqual(compared[0].compound, [solid])
        names['kinds_sheets']['Body1'] = (thing(Shape=Sheets(2.0)), None)
        with self.assertRaisesRegex(RuntimeError, 'open surfaces differ'):
            names['compare_original']('rebuilt', original)


if __name__ == '__main__':
    unittest.main()
