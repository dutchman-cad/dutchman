"""Tests of runtime/more.py against a small fake of the Fusion objects it touches."""
import math
import unittest
from unittest import mock
from pathlib import Path
from types import SimpleNamespace as NS

SOURCE = Path(__file__).resolve().parents[2] / 'src' / 'runtime' / 'more.py'


class Unsupported(Exception):
    pass


HANDLERS = {}
SELECTIONS = []


def select_profiles(ctx, info, selection):
    """Stands in for core.py's choice of sketch regions."""
    SELECTIONS.append(selection)
    return Items(info.sketch.profiles)


exec(compile(SOURCE.read_text(), str(SOURCE), 'exec'),
     {'HANDLERS': HANDLERS, 'Unsupported': Unsupported, 'select_profiles': select_profiles,
      'remove_after': lambda design, count: True, 'RELATIVE_TOLERANCE': 1e-6})

HEALTHY = 'healthy'
ENUM = NS


class Point:
    """A point or vector in cm."""

    def __init__(self, x, y, z):
        self.x, self.y, self.z = x, y, z

    def transformBy(self, matrix):
        self.x, self.y, self.z = matrix(self.x, self.y, self.z)
        return True


def cm(point):
    return Point(*[c / 10 for c in point])


class Spy:
    """An API object that records every call and keeps every attribute set on it."""

    def __init__(self, **values):
        self.__dict__['calls'] = []
        self.__dict__.update(values)

    def __getattr__(self, name):
        # A property this Fusion version may not have.
        if name.startswith('__') or name == 'cornerType':
            raise AttributeError(name)
        if name == 'timelineObject':
            return Spy()

        def call(*args):
            self.calls.append((name, args))
            return self.__dict__.get('returns', {}).get(name, Spy())
        return call

    def named(self, name):
        return [args for called, args in self.calls if called == name]


SEED = (1.7, 0.9, 1.5)  # mm, the one face of whatever a pattern repeats


def faces_at(point):
    return [NS(centroid=cm(point), area=1.0)]


def moved_faces(motion):
    return faces_at(motion(SEED))


class Named(str):
    """A repeated feature that tests compare by name."""
    faces = faces_at(SEED)


class Body:
    count = 0
    faces = faces_at(SEED)

    def __init__(self, inside=None, center=(0, 0, 0), volume=1.0, name=''):
        Body.count += 1
        self.entityToken = 'body%d' % Body.count
        self.isSolid = True
        self.inside = inside or (lambda p: False)
        self.center, self.volume, self.name = center, volume, name
        self.box = None
        self.preciseBoundingBox = NS(minPoint=cm([c - 1 for c in center]),
                                     maxPoint=cm([c + 1 for c in center]))

    def getPhysicalProperties(self, accuracy):
        return NS(centerOfMass=cm(self.center), volume=self.volume)

    def pointContainment(self, point):
        at = (point.x * 10, point.y * 10, point.z * 10)
        if self.box:
            low, high = self.box
            if not all(low[i] - 1e-6 <= at[i] <= high[i] + 1e-6 for i in range(3)):
                return 'out'
            on = any(min(abs(at[i] - low[i]), abs(at[i] - high[i])) < 1e-6 for i in range(3))
            return 'on' if on else 'in'
        return 'in' if self.inside(at) else 'out'


def block(low, high):
    """A box body in mm, which rays can hit."""
    body = Body()
    body.box = (low, high)
    return body


class Hits(list):
    def add(self, item):
        self.append(item)


def cast(bodies, point, vector, hits):
    """The faces of the box bodies that a ray along a world axis meets."""
    start = (point.x * 10, point.y * 10, point.z * 10)
    way = (vector.x, vector.y, vector.z)
    axis = max(range(3), key=lambda i: abs(way[i]))
    faces = []
    for body in bodies:
        if not body.box:
            continue
        low, high = body.box
        if not all(low[i] <= start[i] <= high[i] for i in range(3) if i != axis):
            continue
        for level in (low[axis], high[axis]):
            along = (level - start[axis]) * way[axis]
            if along >= 0:
                faces.append(NS(body=body))
                hits.add(cm([start[i] + way[i] * along for i in range(3)]))
    return faces


class Features:
    """One of root.features.*: keeps the inputs and the features added."""

    def __init__(self, make=None):
        self.inputs, self.added, self.make = [], [], make

    def createInput(self, *args):
        inp = Spy(args=args, edgeSetInputs=Spy(), chamferEdgeSets=Spy(), loftSections=Spy(),
                  centerLineOrRails=Spy())
        self.inputs.append(inp)
        return inp

    createInput2 = createInput

    def createSimpleInput(self, *args):
        return self.kind('simple', args)

    def createCounterboreInput(self, *args):
        return self.kind('counterbore', args)

    def createCountersinkInput(self, *args):
        return self.kind('countersink', args)

    def createThreadInfo(self, *args):
        self.info = args
        return Spy()

    def kind(self, name, args):
        inp = self.createInput(*args)
        inp.__dict__['kind'] = name
        return inp

    def add(self, argument):
        feature = Spy(healthState=HEALTHY, bodies=[], input=argument)
        if self.make:
            self.make(feature, argument)
        self.added.append(feature)
        return feature


class Items(list):
    @property
    def count(self):
        return len(self)

    def item(self, index):
        return self[index]


class Sketch:
    """What core.py keeps of a sketch it drew (SketchInfo), on the XY plane."""

    def __init__(self, curves=(), points=(), profiles=(), shapes=()):
        self.entities = [(curve.entityToken, curve.entityToken) for curve in curves]
        self.row = {'sketch': {'points': list(points), 'curves': list(shapes)}}
        self.points = {index: 'point ' + p['id'] for index, p in enumerate(points)}
        self.normal = [0, 0, 1]
        self.sketch = NS(profiles=Items(profiles), xDirection=Point(1, 0, 0),
                         yDirection=Point(0, 1, 0))

    def model(self, uv):
        return [uv[0], uv[1], 0]


def axis_direction(entity):
    if hasattr(entity, 'direction'):
        return entity.direction, (0.0, 0.0, 0.0)
    a, d = entity.origin, entity.along
    length = math.sqrt(sum(c * c for c in d))
    return tuple(c / length for c in d), tuple(c / 10 for c in a)


def mm_value(value):
    return Context.evaluate(value[1])


def slots(count, symmetric):
    if symmetric:
        return [k - (count - 1) // 2 for k in range(count)]
    return list(range(count))


def rectangular(feature, inp):
    _, axis, quantity, distance, _ = inp.args
    d1, _ = axis_direction(axis)
    rows = [(d1, slots(int(mm_value(quantity)), inp.__dict__.get('isSymmetricInDirectionOne')),
             mm_value(distance) / 10)]
    if 'directionTwoEntity' in inp.__dict__:
        d2, _ = axis_direction(inp.directionTwoEntity)
        rows.append((d2, slots(int(mm_value(inp.quantityTwo)),
                               inp.__dict__.get('isSymmetricInDirectionTwo')),
                     mm_value(inp.distanceTwo) / 10))
    else:
        rows.append(((0, 0, 0), [0], 0))
    elements = []
    for i in rows[0][1]:
        for j in rows[1][1]:
            move = [rows[0][0][k] * rows[0][2] * i + rows[1][0][k] * rows[1][2] * j
                    for k in range(3)]
            elements.append(Spy(isSuppressed=False, faces=moved_faces(
                lambda p, m=move: (p[0] + m[0] * 10, p[1] + m[1] * 10, p[2] + m[2] * 10))))
    feature.__dict__['patternElements'] = elements


def circular(feature, inp):
    (dx, dy, dz), origin = axis_direction(inp.args[1])
    assert abs(dz - 1) < 1e-9 or abs(dz + 1) < 1e-9, 'the fake only turns about Z'
    count, total = int(mm_value(inp.quantity)), mm_value(inp.totalAngle)
    step = total / count if abs(abs(total) - 360) < 1e-9 else total / max(count - 1, 1)
    elements = []
    for k in slots(count, inp.isSymmetric):
        angle = math.radians(step * k) * dz

        def turn(p, a=angle):
            x, y = p[0] - origin[0] * 10, p[1] - origin[1] * 10
            return (origin[0] * 10 + x * math.cos(a) - y * math.sin(a),
                    origin[1] * 10 + x * math.sin(a) + y * math.cos(a), p[2])
        elements.append(Spy(isSuppressed=False, faces=moved_faces(turn)))
    feature.__dict__['patternElements'] = elements


class Face:
    def __init__(self, normal, token='face', geometry=None):
        self.normal, self.entityToken, self.geometry = Point(*normal), token, geometry
        self.pointOnFace = Point(0, 0, 0)
        self.evaluator = NS(getNormalAtPoint=lambda point: (True, self.normal))


class Edge:
    def __init__(self, token, faces=(), ends=((0, 0, 0), (10, 0, 0))):
        self.entityToken, self.faces = token, list(faces)
        self.startVertex, self.endVertex = [NS(geometry=cm(end)) for end in ends]
        self.tangentiallyConnectedEdges = [self]


class Context:
    parameters = {'L': 20.0}

    def __init__(self):
        self.features = NS(
            filletFeatures=Features(), chamferFeatures=Features(), shellFeatures=Features(),
            draftFeatures=Features(), holeFeatures=Features(),
            rectangularPatternFeatures=Features(rectangular),
            circularPatternFeatures=Features(circular), pathPatternFeatures=Features(),
            mirrorFeatures=Features(), moveFeatures=Features(), copyPasteBodies=Features(),
            offsetFacesFeatures=Features(), deleteFaceFeatures=Features(),
            removeFeatures=Features(), splitBodyFeatures=Features(),
            splitFaceFeatures=Features(), loftFeatures=Features(), sweepFeatures=Features(),
            threadFeatures=Features(),
            createPath=lambda curves, chain: ('path', curves))
        self.root = NS(features=self.features, bRepBodies=[],
                       xConstructionAxis=NS(direction=(1, 0, 0)),
                       yConstructionAxis=NS(direction=(0, 1, 0)),
                       zConstructionAxis=NS(direction=(0, 0, 1)))
        self.root.findBRepUsingRay = (
            lambda point, way, kind, tolerance, visible, hits:
            cast(self.root.bRepBodies, point, way, hits))
        fusion = ENUM(
            FeatureHealthStates=NS(HealthyFeatureHealthState=HEALTHY),
            DesignTypes=NS(DirectDesignType='direct'),
            PointContainment=NS(PointInsidePointContainment='in',
                                PointOutsidePointContainment='out',
                                PointOnPointContainment='on'),
            BRepEntityTypes=NS(BRepFaceEntityType='face'),
            PatternDistanceType=NS(SpacingPatternDistanceType='spacing',
                                   ExtentPatternDistanceType='extent'),
            SurfaceContinuityTypes=NS(CurvatureSurfaceContinuityType='g2'),
            ExtentDirections=NS(PositiveExtentDirection='positive'),
            SweepOrientationTypes=NS(ParallelOrientationType='parallel'),
            CalculationAccuracy=NS(VeryHighCalculationAccuracy='very high'),
            ChamferCornerTypes=NS(MiterChamferCornerType='miter'))
        self.adsk = NS(fusion=fusion, core=NS(SurfaceTypes=NS(CylinderSurfaceType='cylinder'),
                                              ObjectCollection=NS(create=Hits),
                                              Curve3DTypes=NS(Line3DCurveType='line')))
        self.stated = None
        self.notes_shape = []  # what shape_is answers, in turn; then True
        self.differs = []
        self.like = True  # what measures_like answers
        self.design = NS(designType='parametric', findEntityByToken=lambda t: [self.tokens[t]],
                         timeline=NS(moveToEnd=lambda: True))
        self.app = NS()
        self.objects, self.rows, self.names, self.bodies = {}, {}, {}, {}
        self.suppressed = set()
        self.edges, self.faces, self.tokens, self.refs = {}, {}, {}, []
        self.sketches, self.notes = {}, []
        self.uncertain, self.names_bound, self.body_number = set(), False, 0
        self.copies = {}

    def body(self, name):
        if name not in self.bodies:
            raise Unsupported('the body "%s" was not found' % name)
        return self.bodies[name]

    def shape(self):
        return 'shape'

    def shape_is(self, before):
        return self.notes_shape.pop(0) if self.notes_shape else True

    def measures_like(self, stated):
        return self.like

    def differs_here(self):
        return self.differs

    def body_tokens(self):
        return {body.entityToken for body in self.root.bRepBodies}

    def line3d(self, origin, direction, label):
        return NS(origin=origin, along=direction)

    @classmethod
    def evaluate(cls, expression):
        if not isinstance(expression, str):
            return float(expression)
        text = expression.replace('mm', '').replace('deg', '')
        return eval(text, {'__builtins__': {}}, cls.parameters)

    def value(self, expression, unit):
        return ('V', expression, unit)

    def number(self, expression, unit):
        return self.evaluate(expression)

    def point(self, xyz):
        return cm(xyz)

    def vector(self, xyz):
        return Point(*xyz)

    def edge_at(self, xyz, ref=None):
        self.refs.append(ref)
        if tuple(xyz) not in self.edges:
            raise Unsupported('no edge')
        return self.edges[tuple(xyz)]

    def face_at(self, xyz):
        return self.faces[tuple(xyz)]

    def plane(self, ref):
        return ('plane', ref['type'])

    def collection(self, items):
        return list(items)

    def operation(self, row):
        return row.get('operation', 'new_body')

    def participants(self, row):
        names = row.get('participants') or row.get('targets')
        return [self.bodies[n] for n in names] if names else None

    def frame(self, ref):
        x, y = {'XY': ((1, 0, 0), (0, 1, 0)), 'YZ': ((0, 1, 0), (0, 0, 1))}[ref['name']]
        return [0, 0, 0], x, y

    def add_body(self, name, inside=None, **place):
        body = self.bodies[name] = Body(inside, name=name, **place)
        self.root.bRepBodies.append(body)
        return body

    def add_sketch(self, row_id, curves=(), points=(), profiles=(), shapes=()):
        self.sketches[row_id] = Sketch(curves, points, profiles, shapes)

    def makes(self, features, *bodies):
        """The next features added by `features` also leave `bodies` in the design."""
        before = features.make

        def make(feature, inp):
            if before:
                before(feature, inp)
            self.root.bRepBodies.extend(bodies)
        features.make = make


def run(ctx, kind, **fields):
    row = {'id': 9, 'name': 'Step', 'type': kind, 'suppressed': False}
    row.update(fields)
    return HANDLERS[kind](ctx, row)


class Case(unittest.TestCase):
    def setUp(self):
        self.ctx = Context()

    def refused(self, kind, message, **fields):
        with self.assertRaisesRegex(Unsupported, message):
            run(self.ctx, kind, **fields)


A, B, C = [0, 0, 0], [1, 0, 0], [2, 0, 0]


class Keys(Case):
    def test_every_handler_refuses_an_unknown_key(self):
        kinds = sorted(HANDLERS)
        self.assertEqual(len(kinds), 35)
        for kind in kinds:
            with self.subTest(kind):
                self.refused(kind, 'field "surprise"', surprise=False)

    def test_stored_names_are_accepted(self):
        self.ctx.edges[tuple(A)] = Edge('a')
        run(self.ctx, 'fillet', edges=[A], radius='1 mm', edge_names=['e'], face_names=['f'],
            body_names=['Body1'], component=2)

    def test_suppressed_and_unhealthy_are_refused(self):
        self.ctx.edges[tuple(A)] = Edge('a')
        self.refused('fillet', 'suppressed', edges=[A], radius='1 mm', suppressed=True)
        self.ctx.features.filletFeatures.make = (
            lambda f, i: f.__dict__.update(healthState='sick'))
        self.refused('fillet', 'not healthy', edges=[A], radius='1 mm')

    def test_api_failure_becomes_a_refusal(self):
        def fail(feature, inp):
            raise RuntimeError('too large')
        self.ctx.edges[tuple(A)] = Edge('a')
        self.ctx.features.filletFeatures.make = fail
        self.refused('fillet', 'too large', edges=[A], radius='1 mm')


class Fillet(Case):
    def setUp(self):
        super().setUp()
        self.ctx.edges = {tuple(A): Edge('a'), tuple(B): Edge('b')}
        self.sets = lambda: self.ctx.features.filletFeatures.inputs[0].edgeSetInputs

    def test_constant_with_edge_references(self):
        ref = {'dir': [1, 0, 0], 'min': A, 'max': B}
        run(self.ctx, 'fillet', edges=[A], edge_refs=[ref], radius='L/4')
        ((edges, radius, chain),) = self.sets().named('addConstantRadiusEdgeSet')
        self.assertEqual((radius, chain), (('V', 'L/4', 'mm'), True))
        self.assertEqual(self.ctx.refs, [ref])

    def test_per_edge_radii(self):
        run(self.ctx, 'fillet', edges=[A, B], radius='1 mm', edge_radii=['1 mm', '2 mm'],
            tangent_chain=False)
        made = self.sets().named('addConstantRadiusEdgeSet')
        self.assertEqual([(c[1][1], c[2]) for c in made], [('1 mm', False), ('2 mm', False)])

    def test_chord_and_curvature(self):
        run(self.ctx, 'fillet', edges=[A], radius='1 mm', style={'type': 'chord'})
        self.assertTrue(self.sets().named('addChordLengthEdgeSet'))
        self.ctx.features.filletFeatures.inputs.clear()
        group = Spy()
        inp = self.ctx.features.filletFeatures
        create = inp.createInput

        def with_group():
            made = create()
            made.edgeSetInputs.__dict__['returns'] = {'addConstantRadiusEdgeSet': group}
            return made
        inp.createInput = with_group
        run(self.ctx, 'fillet', edges=[A], radius='1 mm', style={'type': 'curvature'})
        self.assertEqual(group.continuity, 'g2')

    def test_variable_follows_the_start_point(self):
        run(self.ctx, 'fillet', edges=[A], radius='1 mm', tangent_chain=True,
            style={'type': 'variable', 'radius2': '3 mm', 'start': [10, 0, 0]})
        ((_, start, end, _),) = self.sets().named('addVariableRadiusEdgeSet')
        self.assertEqual((start[1], end[1]), ('3 mm', '1 mm'))

    def test_refusals(self):
        self.refused('fillet', 'setbacks', edges=[A], radius='1', setbacks=[{}])
        self.refused('fillet', 'takes which distance', edges=[A], radius='1',
                     style={'type': 'two_distance', 'distance2': '2'})
        self.refused('fillet', 'mid', edges=[A], radius='1',
                     style={'type': 'variable', 'radius2': '2', 'start': A, 'mid': [[0.5, '1']]})


class Chamfer(Case):
    def setUp(self):
        super().setUp()
        self.top, self.side = Face((0, 0, 1), 'top'), Face((1, 0, 0), 'side')
        self.ctx.edges = {tuple(A): Edge('a', [self.side, self.top])}
        self.ctx.tokens = {'top': self.top, 'side': self.side}
        self.features = self.ctx.features.chamferFeatures
        self.first_is_first = True

        def measure(point, face):
            # Unflipped, Fusion puts distance one on the side face here, so it must be flipped.
            call = [c for c in self.features.inputs[-1].chamferEdgeSets.calls][0][1]
            flipped = call[-2]
            return NS(value=0.1 if (face is self.top) == flipped else 0.2)
        self.ctx.app.measureManager = NS(measureMinimumDistance=measure)

    def calls(self):
        return [inp.chamferEdgeSets.calls[0] for inp in self.features.inputs]

    def test_equal(self):
        run(self.ctx, 'chamfer', edges=[A], distance='1 mm', measure='exact')
        self.assertEqual(self.calls()[0][0], 'addEqualDistanceChamferEdgeSet')

    def test_two_distances_flip_until_the_first_face_is_right(self):
        run(self.ctx, 'chamfer', edges=[A], distance='1 mm', distance2='2 mm')
        self.assertEqual([c[1][3] for c in self.calls()], [False, True])
        self.assertEqual(len(self.features.added[0].named('deleteMe')), 1)

    def test_flip_takes_the_other_face(self):
        run(self.ctx, 'chamfer', edges=[A], distance='1 mm', distance2='2 mm', flip=True)
        self.assertEqual([c[1][3] for c in self.calls()], [False])

    def test_distance_and_angle(self):
        run(self.ctx, 'chamfer', edges=[A], distance='1 mm', angle='30 deg')
        name, args = self.calls()[-1]
        self.assertEqual((name, args[2]),
                         ('addDistanceAndAngleChamferEdgeSet', ('V', '30 deg', 'deg')))

    def alike(self, fits):
        """Both faces stand upright; `fits` says which ways round measure like the original."""
        self.side.normal, self.top.normal = Point(1, 0, 0), Point(0, 1, 0)
        self.ctx.stated = {'center_mm': [0, 0, 0]}
        self.ctx.measures_like = lambda stated: self.calls()[-1][1][-2] in fits

    def test_faces_up_alike_take_the_way_that_measures_right(self):
        for way in (False, True):
            with self.subTest(way):
                self.features.inputs.clear()
                self.alike((way,))
                run(self.ctx, 'chamfer', edges=[A], distance='1 mm', distance2='2 mm')
                self.assertEqual([c[1][3] for c in self.calls()], [False, True, way])

    def test_faces_up_alike_that_cannot_be_told_are_refused(self):
        for fits, why in (((), 'no way round'), ((False, True), 'either way round')):
            with self.subTest(fits):
                self.alike(fits)
                self.refused('chamfer', why, edges=[A], distance='1', distance2='2')

    def test_refusals(self):
        self.refused('chamfer', 'corner', edges=[A], distance='1', corner='chamfer')
        self.side.normal = Point(0, 0, 1)
        self.refused('chamfer', 'face up alike', edges=[A], distance='1', distance2='2')


class ShellAndDraft(Case):
    def test_shell_directions(self):
        self.ctx.faces[tuple(A)] = 'top'
        for direction, names in (('', ['insideThickness']), ('outside', ['outsideThickness']),
                                 ('both', ['insideThickness', 'outsideThickness'])):
            run(self.ctx, 'shell', faces=[A], thickness='2 mm', direction=direction)
            inp = self.ctx.features.shellFeatures.inputs[-1]
            self.assertEqual(sorted(k for k in inp.__dict__ if 'Thickness' in k), names)

    def test_shell_without_open_faces(self):
        body = self.ctx.add_body('Body1')
        run(self.ctx, 'shell', faces=[], thickness='1 mm', body='Body1')
        self.assertEqual(self.ctx.features.shellFeatures.inputs[0].args[0], [body])

    def test_shell_refusal(self):
        self.refused('shell', 'sideways', faces=[], thickness='1', direction='sideways',
                     body=self.ctx.add_body('B') and 'B')

    def draft(self, up_when_flipped):
        self.ctx.faces[tuple(A)] = 'side'

        def make(feature, inp):
            up = 0.1 if inp.isDirectionFlipped == up_when_flipped else -0.1
            feature.__dict__['faces'] = [Face((1, 0, up))]
        self.ctx.features.draftFeatures.make = make
        return run(self.ctx, 'draft', faces=[A], angle='5 deg', neutral={'type': 'custom'},
                   pull=[0, 0, 1])

    def test_draft_flips_to_lean_the_saved_way(self):
        feature = self.draft(True)
        self.assertTrue(feature.input.isDirectionFlipped)
        self.assertEqual(len(self.ctx.features.draftFeatures.added), 2)

    def test_draft_refusal(self):
        self.refused('draft', 'field "exclude"', exclude=[])


def hole_row(**extra):
    row = dict(diameter='4 mm', depth='6 mm', direction=[0, 0, -1], position=[0, 0, 10],
               hole={'type': 'simple'})
    row.update(extra)
    return row


class Hole(Case):
    def setUp(self):
        super().setUp()
        self.holes = self.ctx.features.holeFeatures
        self.ctx.faces[(0, 0, 10)] = Face((0, 0, 1))

    def test_simple_blind_at_a_position_has_a_flat_bottom(self):
        run(self.ctx, 'hole', **hole_row())
        inp = self.holes.inputs[0]
        self.assertEqual((inp.kind, inp.tipAngle[1]), ('simple', '180'))
        self.assertTrue(inp.named('setPositionByPoint'))
        self.assertEqual(inp.named('setDistanceExtent')[0][0][1], '6 mm')

    def test_forms(self):
        for form, kind, tip in (
                ({'type': 'drilled', 'tip_angle': '118'}, 'simple', '118'),
                ({'type': 'counterbore', 'cb_diameter': '8', 'cb_depth': '2'}, 'counterbore',
                 '180'),
                ({'type': 'countersink', 'cs_diameter': '8', 'cs_angle': '90'}, 'countersink',
                 '180')):
            run(self.ctx, 'hole', **hole_row(hole=form))
            inp = self.holes.inputs[-1]
            self.assertEqual((inp.kind, inp.tipAngle[1]), (kind, tip))

    def test_through_all_and_to_a_face(self):
        row = hole_row()
        del row['depth']
        run(self.ctx, 'hole', **row)
        self.assertTrue(self.holes.inputs[-1].named('setAllExtent'))
        self.ctx.faces[(0, 0, 0)] = 'floor'
        run(self.ctx, 'hole', **dict(row, to=[0, 0, 0]))
        self.assertEqual(self.holes.inputs[-1].named('setOneSideToExtent'), [('floor', False)])

    def points(self, below, **extra):
        # The sketch is on XY, and the plate is on one side of it.
        low, high = (-10, -10, -10 if below else 0), (20, 20, 0 if below else 10)
        self.ctx.root.bRepBodies.append(block(low, high))
        self.ctx.add_sketch(3, points=[{'id': 'p1', 'pos': [5, 5]}])
        row = hole_row(points=dict({'sketch': 3, 'ids': ['p1']}, **extra))
        run(self.ctx, 'hole', **row)
        inp = self.holes.inputs[-1]
        self.assertEqual(inp.named('setPositionBySketchPoints'), [(['point p1'],)])
        return inp.__dict__.get('isDefaultDirection', True)

    def test_sketch_points_drill_into_the_material_below(self):
        self.assertTrue(self.points(below=True))

    def test_sketch_points_drill_up_when_the_material_is_above(self):
        # The saved direction points down, and SolidCraft does not read it.
        self.assertFalse(self.points(below=False))

    def test_sketch_points_flip(self):
        self.assertFalse(self.points(below=True, flip=True))

    def test_participants(self):
        body = self.ctx.add_body('Body1')
        run(self.ctx, 'hole', **hole_row(participants=['Body1']))
        self.assertEqual(self.holes.inputs[0].participantBodies, [body])

    def test_thread_label_is_noted(self):
        run(self.ctx, 'hole', **hole_row(thread='M5x0.8', thread_depth='4 mm'))
        self.assertIn('M5x0.8', self.ctx.notes[0])

    def test_refusals(self):
        self.refused('hole', 'far', **hole_row(far={'type': 'counterbore'}))
        self.refused('hole', 'modeled', **hole_row(modeled=True))
        self.refused('hole', 'bridge', **hole_row(
            hole={'type': 'counterbore', 'cb_diameter': '8', 'cb_depth': '2', 'bridge': '1'}))
        self.refused('hole', 'square', **hole_row(direction=[1, 0, -1]))


def grid(**extra):
    layout = dict(type='rectangular', dir1=[1, 0, 0], count1='3', spacing1='L')
    layout.update(extra)
    return layout


class Pattern(Case):
    def setUp(self):
        super().setUp()
        self.ctx.names['Boss'] = Named('boss')
        self.made = self.ctx.features.rectangularPatternFeatures

    def test_one_direction(self):
        run(self.ctx, 'pattern', features=['Boss'], pattern=grid())
        inp = self.made.inputs[0]
        self.assertEqual(inp.args[0], ['boss'])
        self.assertEqual(inp.args[3], ('V', 'L', 'mm'))
        self.assertEqual(inp.quantityTwo, ('V', '1', ''))

    def test_two_directions_reversed_with_skipped_copy(self):
        self.ctx.stated = {'center_mm': [0, 0, 0]}
        feature = run(self.ctx, 'pattern', features=['Boss'], pattern=grid(
            dir2=[0, -1, 0], count2='2', spacing2='5 mm', reversed=True, skip=[[[0, 2, 1]]]))
        # Skipping the far corner keeps two copies along x, one along y, and one across.
        self.assertEqual(self.patterns(self.made)[:2],
                         [('3', '(-1) * (L)', '1'), ('2', '(-1) * (5 mm)', '1')])
        self.assertEqual(len(self.made.added), 3)
        self.assertIs(feature, self.made.added[0])
        self.assertIn('does not follow the spacings', self.ctx.notes[-1])

    def test_any_direction_and_count_extent(self):
        run(self.ctx, 'pattern', features=['Boss'], pattern=grid(
            dir1=[1, 1, 0], distance1='count_extent', extent1='30 mm'))
        self.assertEqual(self.made.inputs[0].args[3][1], '(30 mm) / ((3) - 1)')

    def test_centered(self):
        run(self.ctx, 'pattern', features=['Boss'], pattern=grid(alignment='center'))
        self.assertTrue(self.made.inputs[0].isSymmetricInDirectionOne)

    def test_centered_when_fusion_counts_each_side(self):
        def make(feature, inp):
            count = int(mm_value(inp.args[2]))
            feature.__dict__['patternElements'] = [
                Spy(faces=moved_faces(shift(20 * k)))
                for k in range(1 - count, count)]
        self.made.make = make
        run(self.ctx, 'pattern', features=['Boss'], pattern=grid(alignment='center'))
        self.assertEqual(self.made.inputs[-1].args[2][1], '((3) + 1) / 2')
        self.assertEqual(len(self.made.added[0].named('deleteMe')), 1)

    def test_circular(self):
        self.ctx.features.circularPatternFeatures.inputs.clear()
        for extra in (dict(angle='360 deg'), dict(angle='90 deg', alignment='left'),
                      dict(angle='90 deg', alignment='center'),
                      dict(angle='90 deg', reversed=True, origin=[5, 0, 0], axis=[0, 0, -1])):
            layout = dict(type='circular', origin=['0', '0', '0'], axis=[0, 0, 1], count='3')
            layout.update(extra)
            with self.subTest(extra):
                run(self.ctx, 'pattern', features=['Boss'], pattern=layout)

    def patterns(self, made):
        return [(inp.args[2][1], inp.args[3][1], inp.quantityTwo[1]) for inp in made.inputs]

    def test_skipped_copies_in_one_direction_are_patterns_of_the_kept_ones(self):
        for skip, expected in (
                # The second of four is skipped: the third and fourth each from the original.
                ([1], [('2', '(2) * (L)', '1'), ('2', '(3) * (L)', '1')]),
                ([2], [('2', 'L', '1'), ('2', '(3) * (L)', '1')]),
                # Skipping the last one leaves one pattern.
                ([3], [('3', 'L', '1')])):
            with self.subTest(skip):
                self.made.inputs.clear()
                self.made.added.clear()
                feature = run(self.ctx, 'pattern', features=['Boss'], pattern=grid(
                    count1='4', skip=[[[0, i, 0]] for i in skip]))
                self.assertIs(feature, self.made.added[0])
                self.assertEqual(self.patterns(self.made), expected)
                self.assertFalse(any(e.isSuppressed for f in self.made.added
                                     for e in f.patternElements))
                self.assertIn('copies it keeps', self.ctx.notes[-1])

    def test_skipped_copies_along_both_directions(self):
        run(self.ctx, 'pattern', features=['Boss'], pattern=grid(
            dir2=[0, 1, 0], count2='2', spacing2='5', skip=[[[0, 1, 1]], [[0, 2, 1]]]))
        self.assertEqual(self.patterns(self.made),
                         [('3', 'L', '1'), ('2', '5', '1')])

    def test_every_copy_skipped_is_refused(self):
        self.refused('pattern', 'every copy', features=['Boss'],
                     pattern=grid(count1='2', skip=[[[0, 1, 0]]]))

    def test_kept_copies_that_measure_wrong_are_refused(self):
        self.ctx.stated, self.ctx.like = {'center_mm': [0, 0, 0]}, False
        self.refused('pattern', 'do not measure', features=['Boss'],
                     pattern=grid(skip=[[[0, 1, 0]]]))

    def test_circular_skip(self):
        circular = self.ctx.features.circularPatternFeatures
        run(self.ctx, 'pattern', features=['Boss'], pattern=dict(
            type='circular', origin=[0, 0, 0], axis=[0, 0, 1], count='4', angle='360 deg',
            skip=[[[0, 2, 0]]]))
        self.assertEqual([(i.quantity[1], i.totalAngle[1], i.isSymmetric)
                          for i in circular.inputs],
                         [('2', '(1) * (360 deg) / (4)', False),
                          ('2', '(3) * (360 deg) / (4)', False)])

    def test_refusals(self):
        self.refused('pattern', 'placements', features=['Boss'], pattern=grid(), placements=[[1]])
        self.refused('pattern', 'copy_at_end1', features=['Boss'],
                     pattern=grid(copy_at_end1=True))
        self.refused('pattern', 'not found', features=['Nothing'], pattern=grid())

    def test_wrong_places_are_refused(self):
        def make(feature, inp):
            feature.__dict__['patternElements'] = elements(*[shift(0)] * 6)
        self.made.make = make
        self.ctx.stated = {'center_mm': [0, 0, 0]}
        self.refused('pattern', 'saved places', features=['Boss'],
                     pattern=grid(alignment='center'))

    def test_copies_that_cannot_be_paired_leave_the_measurements_to_decide(self):
        self.made.make = lambda feature, inp: feature.__dict__.update(patternElements=[])
        run(self.ctx, 'pattern', features=['Boss'], pattern=grid())
        run(self.ctx, 'pattern', features=['Boss'], pattern=dict(
            type='circular', origin=[0, 0, 0], axis=[0, 0, 1], count='4', angle='360 deg'))


class Mirror(Case):
    def test_features_and_bodies(self):
        self.ctx.objects[4] = Named('boss')
        run(self.ctx, 'mirror', features=[4], plane={'type': 'custom'})
        body = self.ctx.add_body('Body1')
        features = self.ctx.features.mirrorFeatures
        run(self.ctx, 'mirror', features=[], bodies=['Body1'], plane={'type': 'custom'},
            combine=True, body_names=['Body2'])
        self.assertEqual(features.inputs[1].args, ([body], ('plane', 'custom')))
        self.assertTrue(features.inputs[1].isCombine)

    def test_refusal(self):
        self.refused('mirror', 'nothing', features=[], plane={'type': 'custom'})


class Move(Case):
    def test_turn_then_move(self):
        self.ctx.add_body('Body1')
        run(self.ctx, 'move', bodies=['Body1'], translate=['L', '0 mm', '0 mm'],
            rotate_axis=[0, 0, -1], angle='90 deg')
        turn, shift = self.ctx.features.moveFeatures.inputs
        self.assertEqual(turn.named('defineAsRotate')[0][1][1], '-(90 deg)')
        self.assertEqual(shift.named('defineAsTranslateXYZ')[0][0], ('V', 'L', 'mm'))

    def test_copy(self):
        self.ctx.add_body('Body1')
        copy = Body()
        self.ctx.features.copyPasteBodies.make = lambda f, i: (
            self.ctx.root.bRepBodies.append(copy), f.__dict__.update(bodies=[copy]))
        run(self.ctx, 'move', bodies=['Body1'], translate=['1', '0', '0'], copy=True,
            body_names=['Body2'])
        self.assertEqual((copy.name, self.ctx.names_bound), ('Body2', True))
        self.assertEqual(self.ctx.features.moveFeatures.inputs[0].args[0], [copy])

    def test_refusal(self):
        self.refused('move', 'rotate_about', bodies=[], translate=[], rotate_about={})


class Faces(Case):
    def setUp(self):
        super().setUp()
        self.ctx.faces[tuple(A)] = 'face'

    def test_offset(self):
        run(self.ctx, 'offset_face', faces=[A], distance='-1 mm')
        self.assertEqual(self.ctx.features.offsetFacesFeatures.inputs[0].args,
                         (['face'], ('V', '-1 mm', 'mm')))

    def test_offset_without_the_api(self):
        del self.ctx.features.offsetFacesFeatures
        self.refused('offset_face', 'no offsetFacesFeatures', faces=[A], distance='1')

    def test_delete(self):
        run(self.ctx, 'delete_face', faces=[A], heal=True)
        self.assertEqual(self.ctx.features.deleteFaceFeatures.added[0].input, ['face'])
        self.refused('delete_face', 'heal', faces=[A], heal=False)

    def test_remove(self):
        body = self.ctx.add_body('Body1')
        run(self.ctx, 'remove', bodies=['Body1'])
        self.assertIs(self.ctx.features.removeFeatures.added[0].input, body)
        self.assertNotIn('Body1', self.ctx.bodies)
        self.refused('remove', 'not found', bodies=['Body1'])


PLANE = {'type': 'origin', 'name': 'XY'}


class Split(Case):
    def test_body_keeps_its_name_at_the_saved_point(self):
        body = self.ctx.add_body('Body1', lambda p: p[0] < 0)
        piece = Body(lambda p: p[0] > 0)
        self.ctx.features.splitBodyFeatures.make = (
            lambda f, i: self.ctx.root.bRepBodies.append(piece))
        run(self.ctx, 'split', body='Body1', plane=PLANE, keep_name_at=[5, 0, 0],
            body_names=['Body2'])
        self.assertEqual((self.ctx.bodies['Body1'], self.ctx.bodies['Body2']), (piece, body))

    def test_the_side_of_the_plane_keeps_the_name(self):
        # Without a saved point, the piece on the side the YZ normal (+X) points to keeps it.
        old = self.ctx.add_body('Body1', center=(-5, 0, 0))
        new = Body(center=(5, 0, 0))
        self.ctx.makes(self.ctx.features.splitBodyFeatures, new)
        run(self.ctx, 'split', body='Body1', plane={'type': 'origin', 'name': 'YZ'},
            body_names=['Body1 (1)'])
        self.assertEqual((self.ctx.bodies['Body1'], self.ctx.bodies['Body1 (1)']), (new, old))
        self.assertEqual((new.name, old.name), ('Body1', 'Body1 (1)'))
        self.assertTrue(self.ctx.names_bound)

    def test_uncertain_pieces_are_refused(self):
        self.ctx.add_body('Body1')
        self.ctx.faces[tuple(A)] = 'face'
        self.refused('split', 'not certain', body='Body1', plane=PLANE,
                     tool={'body': 'x', 'point': A})
        self.assertEqual(self.ctx.features.splitBodyFeatures.added, [])
        self.ctx.makes(self.ctx.features.splitBodyFeatures, Body(), Body())
        self.refused('split', '3 pieces', body='Body1', plane=PLANE, keep_name_at=[5, 0, 0])
        self.assertFalse(self.ctx.names_bound)

    def test_face_tool_with_a_saved_point(self):
        self.ctx.add_body('Body1', lambda p: p[0] > 0)
        self.ctx.faces[tuple(A)] = 'face'
        self.ctx.makes(self.ctx.features.splitBodyFeatures, Body())
        run(self.ctx, 'split', body='Body1', plane=PLANE, tool={'body': 'x', 'point': A},
            keep_name_at=[5, 0, 0])
        self.assertEqual(self.ctx.features.splitBodyFeatures.inputs[0].args[1:], ('face', True))
        self.assertIn('Body1 (1)', self.ctx.bodies)

    def test_face(self):
        self.ctx.faces[tuple(A)] = 'face'
        run(self.ctx, 'split_face', faces=[A], body='Body1', plane=PLANE)
        self.assertEqual(self.ctx.features.splitFaceFeatures.inputs[0].args,
                         (['face'], ('plane', 'origin'), True))

    def test_refusals(self):
        self.refused('split', 'sketch', body='B', plane=PLANE, sketch=3)
        self.refused('split_face', 'sketch', faces=[], plane=PLANE, sketch=3)


POINTS = [{'id': 'a', 'pos': [0, 0]}, {'id': 'b', 'pos': [10, 0]}, {'id': 'c', 'pos': [0, 0]}]
PROFILE = 'region'


class LoftAndSweep(Case):
    def setUp(self):
        super().setUp()
        self.ctx.add_sketch(3, [NS(entityToken='c1')], POINTS, [PROFILE])

    def test_loft_to_a_point_with_a_rail(self):
        rails = [{'sketch': 3, 'curves': ['c1']}]
        run(self.ctx, 'loft', operation='join', targets=[], rails=rails,
            sections=[{'sketch': 3, 'profiles': {'type': 'all'}},
                      {'sketch': 3, 'profiles': {'type': 'all'}, 'point': 'b'}])
        inp = self.ctx.features.loftFeatures.inputs[0]
        self.assertEqual(inp.loftSections.named('add'), [(PROFILE,), ('point b',)])
        self.assertEqual(inp.centerLineOrRails.named('addRail'), [(('path', ['c1']),)])
        self.assertEqual((inp.args, inp.isSolid), (('join',), True))

    def test_sweep_with_twist(self):
        selection = {'type': 'curves', 'loops': [['c1']]}
        run(self.ctx, 'sweep', sketch=3, path_sketch=3, path=['c1'], operation='cut',
            profiles=selection, orientation='parallel', twist='30 deg')
        inp = self.ctx.features.sweepFeatures.inputs[0]
        self.assertEqual(SELECTIONS[-1], selection)
        self.assertEqual(inp.args, (PROFILE, ('path', ['c1']), 'cut'))
        self.assertEqual(inp.orientation, 'parallel')
        self.assertEqual(inp.twistAngle[1], '30 deg')

    def test_sweep_along_edges(self):
        self.ctx.edges[tuple(A)] = 'edge'
        run(self.ctx, 'sweep', sketch=3, profiles={'type': 'all'}, path_sketch=0, path=[],
            path_edges=[A])
        self.assertEqual(self.ctx.features.sweepFeatures.inputs[0].args[1], ('path', ['edge']))

    def test_refusals(self):
        self.refused('loft', 'continuity', sections=[], continuity=['g1', 'g0'])
        self.refused('sweep', 'scale', sketch=3, profiles={'type': 'all'}, path=['c1'],
                     scale='2')
        self.refused('sweep', 'not found', sketch=3, profiles={'type': 'all'}, path=['c9'],
                     path_sketch=3)


def elements(*motions):
    """Pattern elements from motions of a point in mm. Like Fusion's, their transforms do not
    say where they stand."""
    return [Spy(transform=lambda x, y, z: (x, y, z), faces=moved_faces(motion))
            for motion in motions]


def shift(x, y=0, z=0):
    return lambda p: (p[0] + x, p[1] + y, p[2] + z)


class SketchHoles(Case):
    """Holes at points of a sketch on XY, starting where SolidCraft starts them."""

    def drill(self, *bodies, plane=None, **extra):
        self.ctx.root.bRepBodies.extend(bodies)
        self.ctx.add_sketch(3, points=[{'id': 'p1', 'pos': [0, 0]}])
        if plane:
            self.ctx.sketches[3].row['plane'] = plane
        row = hole_row(points={'sketch': 3, 'ids': ['p1']})
        row.update(extra)
        run(self.ctx, 'hole', **{k: v for k, v in row.items() if v is not None})
        return self.ctx.features.holeFeatures.inputs[-1]

    def plate(self, low, high):
        return block((-10, -10, low), (10, 10, high))

    def test_a_depth_counts_from_the_face_below_the_sketch(self):
        inp = self.drill(self.plate(-12, -2))
        self.assertEqual(inp.named('setDistanceExtent')[0][0][1], '(6 mm) + 2.0 mm')

    def test_a_through_hole_from_above_needs_no_change(self):
        inp = self.drill(self.plate(-12, -2), depth=None)
        self.assertTrue(inp.named('setAllExtent'))

    def test_a_point_on_the_face_keeps_its_depth(self):
        inp = self.drill(self.plate(-10, 0))
        self.assertEqual(inp.named('setDistanceExtent')[0][0][1], '6 mm')

    def test_a_point_inside_a_body_moves_back_and_is_refused(self):
        self.refused_drill('inside the body', self.plate(-5, 5))

    def test_a_point_inside_stays_on_an_offset_plane(self):
        inp = self.drill(self.plate(-5, 5), plane={'type': 'offset'})
        self.assertEqual(inp.named('setDistanceExtent')[0][0][1], '6 mm')

    def test_old_surface_start_moves_it_on_any_plane(self):
        self.refused_drill('inside the body', self.plate(-5, 5), plane={'type': 'offset'},
                           old_surface_start=True)

    def test_recessed_forms_off_the_face_are_refused(self):
        self.refused_drill('off its face', self.plate(-12, -2),
                           hole={'type': 'counterbore', 'cb_diameter': '9', 'cb_depth': '2'})

    def test_something_in_the_gap_is_refused(self):
        # A lip beside the bore, which the ray from the point passes.
        self.refused_drill('stands between', self.plate(-12, -4),
                           block((1, -10, -2), (10, 10, -1)))

    def test_participants_choose_the_side_and_every_body(self):
        above, below = self.plate(0, 10), self.plate(-10, 0)
        self.ctx.bodies.update(Top=above)
        inp = self.drill(above, below, participants=['Top'])
        self.assertEqual(inp.participantBodies, [above])
        self.assertFalse(inp.isDefaultDirection)
        self.setUp()
        inp = self.drill(above, below, participants=['*'])
        self.assertEqual(inp.participantBodies, [above, below])

    def refused_drill(self, message, *bodies, **extra):
        with self.assertRaisesRegex(Unsupported, message):
            self.drill(*bodies, **extra)


class ResavedDesigns(Case):
    def test_piece_order_settings_only_name_things(self):
        self.ctx.edges[tuple(A)] = Edge('a')
        run(self.ctx, 'fillet', edges=[A], radius='1 mm', shell_piece_order=True,
            kernel_piece_order=True, least_face_piece_order=True, plain_face_names=True,
            pattern_names_in_order=True)

    def test_other_settings_are_refused_by_name(self):
        self.ctx.faces[(0, 0, 10)] = Face((0, 0, 1))
        self.refused('hole', 'mirror_outward', **hole_row(mirror_outward=True))
        self.refused('hole', 'measure_from', **hole_row(measure_from='position'))
        self.refused('fillet', 'participants', edges=[A], radius='1', participants=['*'])


class BodyNamesByPlace(Case):
    def row(self, count='3', **extra):
        return dict(dict(features=[], bodies=['Body1'], body_names=['Body1 (2)', 'Body1 (3)'],
                         pattern=grid(count1=count, spacing1='20'),
                         blend_copies_together=True), **extra)

    def copies(self, *places):
        made = [Body(center=place) for place in places]
        self.ctx.makes(self.ctx.features.rectangularPatternFeatures, *made)
        return made

    def test_names_follow_the_instances_not_the_body_order(self):
        self.ctx.add_body('Body1')
        far, near = self.copies((40, 0, 0), (20, 0, 0))
        run(self.ctx, 'pattern', **self.row())
        self.assertEqual((near.name, far.name), ('Body1 (2)', 'Body1 (3)'))
        self.assertIs(self.ctx.bodies['Body1 (3)'], far)
        self.assertTrue(self.ctx.names_bound)

    def test_a_skipped_copy_keeps_its_name(self):
        self.ctx.add_body('Body1')
        (far,) = self.copies((40, 0, 0))
        run(self.ctx, 'pattern', **self.row(pattern=grid(spacing1='20', skip=[[[0, 1, 0]]])))
        self.assertEqual(far.name, 'Body1 (3)')

    def test_template(self):
        self.ctx.add_body('Body1')
        near, far = self.copies((20, 0, 0), (40, 0, 0))
        run(self.ctx, 'pattern', **self.row(body_name_template='Peg {i}', body_name_start=4))
        self.assertEqual((near.name, far.name), ('Peg 4', 'Peg 5'))

    def test_a_copy_that_cannot_be_told_is_refused(self):
        self.ctx.add_body('Body1')
        self.copies((20, 0, 0), (41, 0, 0))
        self.refused('pattern', 'cannot be told', **self.row())
        self.assertFalse(self.ctx.names_bound)

    def test_mirrored_bodies(self):
        self.ctx.add_body('A', center=(5, 0, 0))
        self.ctx.add_body('B', center=(8, 0, 0), volume=2.0)
        b, a = Body(center=(-8, 0, 0), volume=2.0), Body(center=(-5, 0, 0))
        self.ctx.makes(self.ctx.features.mirrorFeatures, b, a)
        run(self.ctx, 'mirror', features=[], bodies=['A', 'B'], body_names=['Left'],
            plane={'type': 'origin', 'name': 'YZ'})
        self.assertEqual((a.name, b.name), ('Left', 'B (2)'))
        self.assertTrue(self.ctx.names_bound)

    def test_new_bodies_of_one_repeated_feature(self):
        seed = self.ctx.add_body('Pin')
        self.ctx.names['Pin'] = NS(bodies=[seed], faces=faces_at(SEED))
        near, far = self.copies((20, 0, 0), (40, 0, 0))
        run(self.ctx, 'pattern', features=['Pin'], pattern=grid(spacing1='20'))
        self.assertEqual((near.name, far.name), ('Pin (2)', 'Pin (3)'))

    def test_new_bodies_of_several_repeated_features_are_refused(self):
        self.ctx.names.update(Pin=NS(bodies=[Body()], faces=faces_at(SEED)),
                              Peg=NS(bodies=[Body()], faces=faces_at(SEED)))
        self.copies((20, 0, 0))
        self.refused('pattern', 'not supported yet', features=['Pin', 'Peg'], pattern=grid())


class Blend(Case):
    def setUp(self):
        super().setUp()
        self.ctx.names.update(Boss=Named('boss'), Round=Named('round'), Twin=Named('twin'))
        self.ctx.rows = {1: {'id': 1, 'name': 'Boss', 'type': 'extrude'},
                         2: {'id': 2, 'name': 'Round', 'type': 'fillet'},
                         3: {'id': 3, 'name': 'Twin', 'type': 'mirror', 'features': [2]}}

    def test_accepted_for_other_features(self):
        run(self.ctx, 'pattern', features=['Boss'], pattern=grid(), blend_copies_together=True)

    def test_refused_for_a_fillet_even_through_a_mirror(self):
        for seed in ('Round', 'Twin'):
            self.refused('pattern', 'blended together', features=[seed], pattern=grid(),
                         blend_copies_together=True)


ARC = [{'id': 'c1', 'type': 'arc', 'a': 0, 'b': 1, 'c': 2}]
LINE = [{'id': 'c1', 'type': 'line', 'a': 0, 'b': 1}]
QUARTER = str(5 * math.pi)


class PathPattern(Case):
    def path(self, shape, motions, points=((10, 0), (-10, 0), (0, 0))):
        self.ctx.add_sketch(3, curves=[NS(entityToken='c1')], shapes=shape,
                            points=[{'id': str(i), 'pos': list(p)} for i, p in enumerate(points)])
        made = self.ctx.features.pathPatternFeatures

        def make(feature, inp):
            feature.__dict__['patternElements'] = elements(*motions(inp))
        made.make = make
        self.ctx.names['Pin'] = Named('pin')
        return made

    def row(self, **layout):
        base = dict(type='path', path_sketch=3, path=['c1'], count='3', spacing='5')
        base.update(layout)
        return dict(features=['Pin'], pattern=base)

    def test_straight_line_in_whichever_direction_fusion_takes(self):
        made = self.path(LINE, lambda inp: [shift(k * (5 if inp.isFlipDirection else -5))
                                            for k in range(3)], points=((0, 0), (20, 0)))
        run(self.ctx, 'pattern', **self.row(from_seed=True, follow_frame=True, orient=True))
        self.assertEqual([i.isFlipDirection for i in made.inputs], [False, True])

    def test_extent_and_flip_on_a_line(self):
        self.path(LINE, lambda inp: [shift(-12 * k) for k in range(3)], points=((0, 0), (30, 0)))
        run(self.ctx, 'pattern', **self.row(spacing='24', extent=True, flip=True))

    def test_wrong_places_are_refused(self):
        self.path(LINE, lambda inp: [shift(0)] * 3, points=((0, 0), (20, 0)))
        self.refused('pattern', 'saved places', **self.row())

    def turned(self, orient):
        angles = [0, math.pi / 2, math.pi]

        def motion(a):
            if orient:
                return lambda p: (p[0] * math.cos(a) - p[1] * math.sin(a),
                                  p[0] * math.sin(a) + p[1] * math.cos(a), p[2])
            return shift(10 * math.cos(a) - 10, 10 * math.sin(a))
        return [motion(a) for a in angles]

    def test_bodies_at_the_start_of_an_arc(self):
        for orient in (False, True):
            self.ctx = Context()
            self.ctx.add_body('Body1', center=(10, 0, 0))
            self.path(ARC, lambda inp: self.turned(orient))
            moved = [(0, 10, 0), (-10, 0, 0)]
            self.ctx.makes(self.ctx.features.pathPatternFeatures,
                           *[Body(center=c) for c in moved])
            row = self.row(spacing=QUARTER, orient=orient, from_seed=True)
            row.update(features=[], bodies=['Body1'])
            run(self.ctx, 'pattern', **row)
            self.assertIn('Body1 (3)', self.ctx.bodies)

    def test_features_along_a_curve_need_their_place(self):
        self.path(ARC, lambda inp: [])
        self.ctx.names['Pin'] = NS(faces=[])
        self.refused('pattern', 'cannot be told', **self.row(spacing=QUARTER))

    def test_copies_past_the_end_of_an_arc_are_refused(self):
        self.ctx.add_body('Body1', center=(10, 0, 0))
        self.path(ARC, lambda inp: [])
        row = self.row(spacing='30')
        row.update(features=[], bodies=['Body1'])
        self.refused('pattern', 'past the end', **row)


class VariableEdges(Case):
    def test_each_edge_starts_at_its_end_nearest_the_start(self):
        self.ctx.edges = {tuple(A): Edge('a'), tuple(B): Edge('b')}
        for point, start, end in ((A, (20, 15, 0), (20, 15, 10)), (B, (-20, -15, 10),
                                                                   (-20, -15, 0))):
            edge = self.ctx.edges[tuple(point)]
            edge.startVertex = NS(geometry=cm(start))
            edge.endVertex = NS(geometry=cm(end))
            edge.tangentiallyConnectedEdges = [edge]
        run(self.ctx, 'fillet', edges=[A, B], radius='1 mm',
            style={'type': 'variable', 'radius2': '4 mm', 'start': [20, 15, 0]})
        sets = self.ctx.features.filletFeatures.inputs[0].edgeSetInputs
        made = sets.named('addVariableRadiusEdgeSet')
        self.assertEqual([(c[1][1], c[2][1]) for c in made],
                         [('1 mm', '4 mm'), ('4 mm', '1 mm')])


class SolidCraftPlaces(Case):
    """Copy places that SolidCraft 0.69.1 measured for the same settings."""

    def along(self, curves, points, shapes, places, row, **seed):
        self.ctx.add_sketch(3, curves=curves, shapes=shapes,
                            points=[{'id': str(i), 'pos': list(p)} for i, p in enumerate(points)])
        made = self.ctx.features.pathPatternFeatures
        made.make = lambda f, i: f.__dict__.update(patternElements=elements(
            *[shift(*place) for place in places]))
        run(self.ctx, 'pattern', pattern=dict(type='path', path_sketch=3, **row), **seed)
        return made

    def test_bodies_round_a_corner(self):
        self.ctx.add_body('Body1')
        self.ctx.makes(self.ctx.features.pathPatternFeatures,
                       Body(center=(15, 0, 0)), Body(center=(30, 0, 0)), Body(center=(30, 15, 0)))
        made = self.ctx.features.pathPatternFeatures
        before = made.make

        def make(feature, inp):
            before(feature, inp)
            feature.__dict__['patternElements'] = elements(
                shift(0), shift(15), shift(30), shift(30, 15))
        made.make = make
        self.ctx.add_sketch(3, curves=[NS(entityToken='c1'), NS(entityToken='c2')],
                            points=[{'id': str(i), 'pos': p} for i, p in
                                    enumerate([[0, 0], [30, 0], [30, 30]])],
                            shapes=[{'id': 'c1', 'type': 'line', 'a': 0, 'b': 1},
                                    {'id': 'c2', 'type': 'line', 'a': 1, 'b': 2}])
        run(self.ctx, 'pattern', bodies=['Body1'], body_names=['B2', 'B3', 'B4'],
            pattern=dict(type='path', path_sketch=3, path=['c1', 'c2'], count='4', spacing='15'))
        self.assertIn('B4', self.ctx.bodies)

    def test_features_along_an_arc_from_where_they_sit(self):
        for seed, count, spacing, centers in (
                ((30, 0), '4', '12', [(27.6318, 11.6826), (20.9012, 21.5207),
                                      (10.8707, 27.9612)]),
                ((21.2132, 21.2132), '3', '10', [(13.1047, 26.9864), (3.5536, 29.7888)])):
            with self.subTest(seed):
                self.setUp()
                box = NS(minPoint=cm((seed[0] - 2, seed[1] - 2, 0)),
                         maxPoint=cm((seed[0] + 2, seed[1] + 2, 3)))
                self.ctx.names['Pin'] = NS(faces=faces_at(SEED))
                # The seed built once more on its own, which core.py's extrude stands for.
                self.ctx.rows = {1: {'id': 1, 'name': 'Pin', 'type': 'extrude'}}
                self.ctx.planes, self.ctx.dropped, self.ctx.kept = {}, 0, 0
                self.ctx.design.timeline.count = 0
                alone = NS(healthState=HEALTHY, bodies=[NS(preciseBoundingBox=box)])
                patch = mock.patch.dict(HANDLERS, extrude=lambda ctx, row: alone)
                patch.start()
                self.addCleanup(patch.stop)
                places = [(0, 0)] + [(x - seed[0], y - seed[1]) for x, y in centers]
                self.along([NS(entityToken='c1')], ((30, 0), (0, 30), (0, 0)), ARC, places,
                           dict(path=['c1'], count=count, spacing=spacing), features=['Pin'])

    def test_an_even_centered_quantity(self):
        made = self.ctx.features.rectangularPatternFeatures
        self.ctx.names['Pin'] = Named('pin')
        run(self.ctx, 'pattern', features=['Pin'], pattern=dict(
            type='rectangular', dir1=[1, 0, 0], count1='4', spacing1='8', alignment='center'))
        # SolidCraft's places are 8 and 16 ahead and 8 behind.
        self.assertEqual([(i.args[2][1], i.args[3][1]) for i in made.inputs],
                         [('3', '8'), ('2', '(-1) * (8)')])


class Findings(Case):
    def hole_at(self, **extra):
        # The second sketch point is over air.
        self.ctx.root.bRepBodies.append(block((-7, -7, -10), (7, 7, 0)))
        self.ctx.add_sketch(3, points=[{'id': 'p1', 'pos': [0, 0]}, {'id': 'p2', 'pos': [20, 0]}])
        return hole_row(points={'sketch': 3, 'ids': ['p1', 'p2']}, **extra)

    def test_blind_holes_need_material_at_every_spot(self):
        self.refused('hole', 'one of its sketch points', **self.hole_at())

    def test_a_through_hole_needs_material_at_one_spot(self):
        row = self.hole_at()
        del row['depth']
        run(self.ctx, 'hole', **row)

    def test_to_a_face_keeps_the_tip(self):
        self.ctx.faces.update({(0, 0, 10): Face((0, 0, 1)), (0, 0, 0): 'floor'})
        for form, tip in (({'type': 'simple'}, '180'),
                          ({'type': 'drilled', 'tip_angle': '118'}, '118')):
            row = hole_row(hole=form, to=[0, 0, 0])
            del row['depth']
            run(self.ctx, 'hole', **row)
            self.assertEqual(self.ctx.features.holeFeatures.inputs[-1].tipAngle[1], tip)

    def test_clearance_and_hardware_are_noted(self):
        self.ctx.faces[(0, 0, 10)] = Face((0, 0, 1))
        run(self.ctx, 'hole', **hole_row(clearance={'size': 'M4'}, hardware={'kind': 'nut'}))
        self.assertEqual(len(self.ctx.notes), 2)

    def test_closed_shell_takes_the_only_solid(self):
        body = self.ctx.add_body('Body1')
        run(self.ctx, 'shell', faces=[], thickness='1 mm')
        self.assertEqual(self.ctx.features.shellFeatures.inputs[0].args[0], [body])
        self.ctx.add_body('Body2')
        self.refused('shell', 'which body', faces=[], thickness='1 mm')

    def corner(self, count):
        points = [[i, 0, 0] for i in range(count)]
        for i, point in enumerate(points):
            self.ctx.edges[tuple(point)] = Edge('e%d' % i, ends=((0, 0, 0), (i + 1, 1, 0)))
        return dict(edges=points, distance='1 mm')

    def test_miter_is_set(self):
        features = self.ctx.features.chamferFeatures
        create = features.createInput2

        def with_property():
            inp = create()
            inp.__dict__['cornerType'] = None
            return inp
        features.createInput2 = with_property
        run(self.ctx, 'chamfer', **self.corner(3))
        self.assertEqual(features.inputs[0].cornerType, 'miter')

    def test_a_corner_of_three_needs_the_setting(self):
        self.refused('chamfer', 'three chamfered edges', **self.corner(3))
        run(self.ctx, 'chamfer', **self.corner(2))

    def test_sides_changing_along_a_chain_are_refused(self):
        shared, up, down = Face((1, 0, 0), 'wall'), Face((0, 0, 1), 'top'), Face((0, 0, -1), 'low')
        one, two = Edge('a', [shared, up]), Edge('b', [shared, down])
        one.tangentiallyConnectedEdges = [one, two]
        two.tangentiallyConnectedEdges = [one, two]
        self.ctx.edges = {tuple(A): one, tuple(B): two}
        self.refused('chamfer', 'along a tangent chain', edges=[A, B], distance='1',
                     distance2='2')


class IgnoredKeys(Case):
    def test_move_copy_frames(self):
        self.ctx.add_body('Body1')
        identity = [[1.0, 0, 0, 0], [0, 1.0, 0, 0], [0, 0, 1.0, 0], [0, 0, 0, 1.0]]
        moved = [row[:] for row in identity]
        moved[3][0] = 5.0
        self.refused('move', 'another component', bodies=['Body1'], translate=['1', '0', '0'],
                     copy=True, copy_frames=[moved])
        run(self.ctx, 'move', bodies=['Body1'], translate=['1', '0', '0'], copy_frames=[identity])

    def test_sweep_edge_loop(self):
        self.refused('sweep', 'edge loop', sketch=3, profiles={'type': 'all'}, path_body='B',
                     path_edges=[])

    def test_feature_mirror_does_not_combine(self):
        self.ctx.objects[4] = Named('boss')
        run(self.ctx, 'mirror', features=[4], plane={'type': 'custom'}, combine=True)
        self.assertNotIn('isCombine', self.ctx.features.mirrorFeatures.inputs[0].__dict__)


class Thread(Case):
    def cylinder(self, outward, radius=0.5):
        face = Face((outward, 0, 0), geometry=NS(surfaceType='cylinder', origin=Point(0, 0, 0),
                                                 axis=Point(0, 0, 1), radius=radius))
        self.ctx.faces[(5, 0, 0)] = face
        return face

    def test_cosmetic_thread(self):
        self.cylinder(1)
        run(self.ctx, 'thread', face=[5, 0, 0], designation='M10x1.5', length='8 mm',
            cone_tip=True, start_on_face=True, continuous_flanks=True)
        features = self.ctx.features.threadFeatures
        self.assertEqual(features.info, (False, 'ISO Metric profile', 'M10x1.5', '6g'))
        inp = features.inputs[0]
        self.assertEqual((inp.isModeled, inp.isFullLength, inp.threadLength[1]),
                         (False, False, '8 mm'))

    def test_modeled_thread(self):
        self.cylinder(1)
        run(self.ctx, 'thread', face=[5, 0, 0], designation='M10x1.5', modeled=True)
        self.assertTrue(self.ctx.features.threadFeatures.inputs[0].isModeled)

    def test_unified_internal_thread(self):
        self.cylinder(-1)
        run(self.ctx, 'thread', face=[5, 0, 0], designation='1/4-20 UNC', form='unified')
        self.assertEqual(self.ctx.features.threadFeatures.info[0::3], (True, '2B'))

    def resized(self, outward, radius, answers=(False, True)):
        """A face that Fusion's thread brings to `radius` cm from 0.5."""
        self.cylinder(outward)
        after = Face((outward, 0, 0), geometry=NS(radius=radius))
        self.ctx.tokens = {'face': after}
        self.ctx.notes_shape = list(answers)
        return self.ctx.features.offsetFacesFeatures

    def test_a_cosmetic_thread_that_resized_its_face_is_put_back(self):
        for outward, radius, offset in ((1, 0.4925, '0.075 mm'), (-1, 0.4925, '-0.075 mm'),
                                        (-1, 0.51, '0.1 mm')):
            with self.subTest((outward, radius)):
                offsets = self.resized(outward, radius)
                offsets.inputs.clear()
                run(self.ctx, 'thread', face=[5, 0, 0], designation='M10x1.5')
                self.assertEqual(offsets.inputs[0].args[1][1], offset)

    def test_a_size_that_cannot_be_put_back_is_refused(self):
        for radius, answers in ((0.4925, (False, False)), (0.5, (False, True))):
            with self.subTest((radius, answers)):
                self.resized(1, radius, answers)
                self.refused('thread', 'could not be put back', face=[5, 0, 0],
                             designation='M10x1.5')

    def test_a_modeled_thread_unlike_the_original_says_why(self):
        self.cylinder(1)
        self.ctx.differs = ['volume']
        self.refused('thread', 'its own thread', face=[5, 0, 0], designation='M10x1.5',
                     modeled=True)

    def test_refusals(self):
        self.refused('thread', 'from its face', face=A)


if __name__ == '__main__':
    unittest.main()
