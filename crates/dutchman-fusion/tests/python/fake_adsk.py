"""A small stand-in for Fusion's `adsk` modules.

Every class is closed: reading or writing a name it does not define raises, so a misspelled
API name fails a test. Refusals raise RuntimeError, as Fusion does.
"""
import math
import sys
import types


class Strict:
    _fields = ()

    def __init__(self, **values):
        for name in self._all():
            object.__setattr__(self, name, None)
        for name, value in values.items():
            setattr(self, name, value)

    def _all(self):
        return [f for cls in type(self).__mro__ for f in cls.__dict__.get('_fields', ())]

    def __setattr__(self, name, value):
        if name not in self._all() and not isinstance(getattr(type(self), name, None), property):
            raise AttributeError('%s has no attribute %s' % (type(self).__name__, name))
        object.__setattr__(self, name, value)


class World:
    """What the tests read back and steer."""

    def __init__(self):
        self.calls = []
        self.refuse = set()  # call names that raise RuntimeError
        self.reject = set()  # call names that return False
        self.measures = {'volume': 0.02, 'area': 0.88, 'low': (-0.2, -0.2, 0.0),
                         'high': (0.2, 0.2, 0.5), 'faces': 3}
        self.messages = []
        self.serial = 0
        self.runtime = None  # the loaded core.py, used to read expressions
        self.misread = {}  # expression -> the value Fusion computes instead
        self.normal = None  # the outward normal of the picked face, when a test needs one
        self.setback = 0.0
        self.face_radius = 0.5  # cm, of the generic picked face's cylinder
        self.flip_xz = False  # an XZ plane whose second axis points the other way
        self.solid = None  # (faces, edges) of the first body, for tests of picks
        self.face_turn = 0.0  # degrees Fusion turns a sketch made on a face
        self.face_mirrored = False  # a face sketch whose normal points into the solid
        self.angle_sense = 1  # which way setByAngle and setByTangent count
        self.rejected_expressions = set()
        self.made_parameters = []  # user parameters, in order
        self.refused_names = {'H', 'R', 'T', 'W', 'A', 'mm', 'in', 'PI', 'deg', 'Gauss'}
        self.empty_import = False  # an import that reports success and adds nothing
        self.names = {}  # component names, when components are in play
        self.import_item_stays = False  # deleting an imported occurrence keeps its item
        self.stuck = False  # nothing can be deleted
        self.open_spline_ends_raise = False  # not measured
        # The radius (cm) a cosmetic M10x1.5 thread leaves a rod of 5 and a hole of 4.25 mm,
        # measured on 2707.1.38.
        self.thread_radius = {0.5: 0.4925, 0.425: 0.4263}
        # What a coil swept without a guide rail holds of the exact volume, measured on
        # 2707.1.38 for a circle (1998.591816 of 1998.594891 mm3) along a helix of degree five.
        # With a second such helix as the rail, circles, squares, and triangles gave the exact volume.
        self.coil_share = 1998.591816 / 1998.594891220595
        self.rail_ignored = False
        self.coil_wire = None
        # What a thin wall of a circle of radius 10, 8 high and 1 thick, holds (cm3), measured
        # on 2707.1.38: Side1 lies inside the circle and Side2 outside it.
        self.thin_volumes = {'side1': 0.477522083, 'side2': 0.527787566, 'center': 0.502654825}
        self.start_heights = []  # mm, the starting cap of each next extrude from a face

    def compute(self, expression):
        """What Fusion makes of an expression, in cm and radians."""
        if expression in self.rejected_expressions:
            raise RuntimeError('invalid expression')
        if expression in self.misread:
            return self.misread[expression]
        core, design = self.runtime, Application.current.activeProduct

        def lookup(name, depth):
            for made, text, _ in design.userParameters.added:
                if made == name:
                    found = core['Evaluator'](text, lookup, depth=depth).value()
                    return found.v, found.dims
            raise RuntimeError('unknown parameter ' + name)

        try:
            found = core['Evaluator'](expression, lookup).value()
        except core['Unsupported'] as error:
            raise RuntimeError(str(error))
        return found.v / 10.0 ** found.dims[0]

    def log(self, name, *args):
        self.calls.append((name,) + args)
        if name in self.refuse:
            raise RuntimeError(name + ' was refused')

    def named(self, name):
        return [c[1:] for c in self.calls if c[0] == name]

    def token(self):
        self.serial += 1
        return 'token%d' % self.serial


WORLD = World()


class Point3D(Strict):
    _fields = ('x', 'y', 'z')

    def transformBy(self, transform):
        self.x, self.y, self.z = transform((self.x, self.y, self.z))

    @staticmethod
    def create(x=0, y=0, z=0):
        return Point3D(x=float(x), y=float(y), z=float(z))

    def distanceTo(self, other):
        return math.dist((self.x, self.y, self.z), (other.x, other.y, other.z))


class Vector3D(Strict):
    _fields = ('x', 'y', 'z')

    @staticmethod
    def create(x=0, y=0, z=0):
        return Vector3D(x=float(x), y=float(y), z=float(z))


class ValueInput(Strict):
    _fields = ('text',)

    @staticmethod
    def createByReal(number):
        return ValueInput(text=repr(float(number)))

    @staticmethod
    def createByString(text):
        if not isinstance(text, str):
            raise TypeError('createByString takes text')
        return ValueInput(text=text)


class ObjectCollection(Strict):
    _fields = ('items',)

    @staticmethod
    def create():
        return ObjectCollection(items=[])

    def add(self, item):
        self.items.append(item)
        return True

    def __iter__(self):
        return iter(self.items)

    @property
    def count(self):
        return len(self.items)

    def item(self, index):
        return self.items[index]


class Parameter(Strict):
    _fields = ('expression',)

    def __setattr__(self, name, value):
        if name == 'expression' and self.expression is not None \
                and value in WORLD.rejected_expressions:
            raise RuntimeError('invalid expression')
        super().__setattr__(name, value)

    @property
    def value(self):
        return WORLD.compute(self.expression)


def model_parameter(expression, design):
    """A parameter of the component being built in, as Fusion files it."""
    made = Parameter(expression=expression)
    design.rootComponent.modelParameters.items.append(made)
    return made


class Deletable(Strict):
    _fields = ('owner',)

    def deleteMe(self):
        WORLD.log('deleteMe', type(self).__name__)
        if WORLD.stuck:
            return False
        if self.owner is not None:
            self.owner(self)
        return True


class Dimension(Deletable):
    _fields = ('parameter',)


class Constraint(Deletable):
    pass


class SketchPoint(Strict):
    _fields = ('geometry', 'isFixed', 'entityToken')

    def move(self, delta):
        WORLD.log('move')
        self.geometry = Point3D.create(self.geometry.x + delta.x, self.geometry.y + delta.y, 0)


def sketch_point(p):
    return SketchPoint(geometry=Point3D.create(p.x, p.y, p.z), isFixed=False,
                       entityToken=WORLD.token())


class Line3D(Strict):
    _fields = ('startPoint', 'endPoint', 'curveType')


class Curve(Deletable):
    _fields = ('startSketchPoint', 'endSketchPoint', 'centerSketchPoint', 'fitPoints',
               'isConstruction', 'isFixed', 'isClosed', 'entityToken', 'radius', 'geometry',
               'sketch')

    @property
    def worldGeometry(self):
        if self.startSketchPoint is None or self.radius is not None or self.geometry:
            return None
        ends = [self.sketch.sketchToModelSpace(point.geometry)
                for point in (self.startSketchPoint, self.endSketchPoint)]
        return Line3D(startPoint=ends[0], endPoint=ends[1], curveType='line')


def raw(curve, name):
    """What the fake itself knows of a curve, whatever Fusion would answer."""
    return object.__getattribute__(curve, name)


class Evaluator(Strict):
    _fields = ('points',)

    def getParameterExtents(self):
        return True, 0.0, 1.0

    def getStrokes(self, low, high, tolerance):
        return True, self.points


class Strokes(Strict):
    _fields = ('evaluator',)


def strokes(curve):
    if curve.radius is not None and raw(curve, 'startSketchPoint') is None:
        c = curve.centerSketchPoint.geometry
        points = [Point3D.create(c.x + curve.radius * math.cos(i * math.pi / 32),
                                 c.y + curve.radius * math.sin(i * math.pi / 32))
                  for i in range(65)]
    elif curve.geometry is not None:
        points = curve.geometry
    else:
        points = [raw(curve, 'startSketchPoint').geometry, raw(curve, 'endSketchPoint').geometry]
    return Strokes(evaluator=Evaluator(points=points))


class ProfileCurve(Strict):
    _fields = ('sketchEntity', 'geometry')


class ProfileLoop(Strict):
    _fields = ('isOuter', 'profileCurves')


class Profile(Strict):
    _fields = ('profileLoops',)


def loop_of(curves, outer):
    return ProfileLoop(isOuter=outer, profileCurves=[
        ProfileCurve(sketchEntity=c, geometry=strokes(c)) for c in curves])


def find_loops(curves):
    """Closed loops of solid curves: circles, and chains meeting end to end."""
    loops, chain = [], []
    open_curves = [c for c in curves if not c.isConstruction]
    for curve in list(open_curves):
        if raw(curve, 'startSketchPoint') is None:
            loops.append([curve])
            open_curves.remove(curve)

    def ends(c):
        return [(round(p.geometry.x, 7), round(p.geometry.y, 7))
                for p in (raw(c, 'startSketchPoint'), raw(c, 'endSketchPoint'))]

    while open_curves:
        chain = [open_curves.pop(0)]
        start, at = ends(chain[0])
        while at != start:
            for curve in open_curves:
                a, b = ends(curve)
                if at in (a, b):
                    at = b if at == a else a
                    chain.append(curve)
                    open_curves.remove(curve)
                    break
            else:
                break
        if at == start:
            loops.append(chain)
    return loops


def profiles_of(curves):
    """Regions with their holes, one level of nesting at a time."""
    loops = find_loops(curves)

    def segments(loop):
        found = []
        for c in loop:
            points = strokes(c).evaluator.points
            found.extend(zip(points, points[1:]))
        return found

    def holds(outer, inner):
        p = strokes(inner[0]).evaluator.points[0]
        result = False
        for a, b in segments(outer):
            if (a.y > p.y) != (b.y > p.y) and p.x < a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y):
                result = not result
        return result

    parents = [[j for j, other in enumerate(loops) if j != i and holds(other, loop)]
               for i, loop in enumerate(loops)]
    result = []
    for i, loop in enumerate(loops):
        holes = [loops[j] for j in range(len(loops))
                 if i in parents[j] and len(parents[j]) == len(parents[i]) + 1]
        result.append(Profile(profileLoops=[loop_of(loop, True)]
                              + [loop_of(h, False) for h in holes]))
    return result


class Items(Strict):
    _fields = ('items',)

    def __iter__(self):
        return iter(self.items)

    @property
    def count(self):
        return len(self.items)

    def item(self, index):
        return self.items[index]


class Lines(Strict):
    _fields = ('sketch',)

    def addByTwoPoints(self, a, b):
        WORLD.log('addByTwoPoints')
        start = a if isinstance(a, SketchPoint) else sketch_point(a)
        end = b if isinstance(b, SketchPoint) else sketch_point(b)
        return self.sketch.curve(startSketchPoint=start, endSketchPoint=end)

    def addTwoPointRectangle(self, a, b):
        WORLD.log('addTwoPointRectangle')
        corners = [(a.x, a.y), (b.x, a.y), (b.x, b.y), (a.x, b.y)]
        lines = [self.sketch.curve(
            startSketchPoint=sketch_point(Point3D.create(*corners[i])),
            endSketchPoint=sketch_point(Point3D.create(*corners[(i + 1) % 4])))
            for i in range(4)]
        return Items(items=lines)


class Circles(Strict):
    _fields = ('sketch',)

    def addByCenterRadius(self, center, radius):
        WORLD.log('addByCenterRadius', radius)
        return self.sketch.curve(centerSketchPoint=sketch_point(center), radius=radius)


class Arcs(Strict):
    _fields = ('sketch',)

    def addByThreePoints(self, a, middle, b):
        WORLD.log('addByThreePoints')
        start = a if isinstance(a, SketchPoint) else sketch_point(a)
        end = b if isinstance(b, SketchPoint) else sketch_point(b)
        return self.sketch.curve(startSketchPoint=start, endSketchPoint=end,
                                 centerSketchPoint=sketch_point(Point3D.create()),
                                 geometry=[start.geometry, middle, end.geometry])


class Ellipses(Strict):
    _fields = ('sketch',)

    def add(self, center, major, other):
        WORLD.log('sketchEllipses.add')
        return self.sketch.curve(centerSketchPoint=sketch_point(center), radius=1.0)


class Conics(Strict):
    _fields = ('sketch',)

    def add(self, a, b, apex, rho):
        WORLD.log('sketchConicCurves.add')
        start = a if isinstance(a, SketchPoint) else sketch_point(a)
        end = b if isinstance(b, SketchPoint) else sketch_point(b)
        return self.sketch.curve(startSketchPoint=start, endSketchPoint=end)


class Splines(Strict):
    _fields = ('sketch',)

    def add(self, points):
        WORLD.log('sketchFittedSplines.add')
        fit = [sketch_point(p) for p in points]
        return self.sketch.curve(startSketchPoint=fit[0], endSketchPoint=fit[-1],
                                 fitPoints=Items(items=fit))

    def addByNurbsCurve(self, geometry):
        WORLD.log('addByNurbsCurve')
        if 'addByNurbsCurve' in WORLD.refuse:
            return None
        first, last = geometry.points[0], geometry.points[-1]
        made = self.sketch.curve(startSketchPoint=sketch_point(first),
                                 endSketchPoint=sketch_point(last))
        object.__setattr__(made, '__class__', FixedSpline)
        made.noEnds = first.distanceTo(last) < 1e-9 or WORLD.open_spline_ends_raise
        made.nurbs = geometry
        return made


class FixedSpline(Curve):
    """Measured on 2707.1.38: both ends of a fixed spline whose ends lie together raise. An
    open one has not been asked."""
    _fields = ('noEnds', 'nurbs')

    def __getattribute__(self, name):
        if name in ('startSketchPoint', 'endSketchPoint') \
                and object.__getattribute__(self, 'noEnds'):
            raise RuntimeError('2 : InternalValidationError : pt')
        return object.__getattribute__(self, name)


class NurbsCurve3D(Strict):
    _fields = ('points', 'degree')

    @staticmethod
    def createNonRational(points, degree, knots, periodic):
        assert len(knots) == len(points) + degree + 1
        return NurbsCurve3D(points=points, degree=degree)

    @staticmethod
    def createRational(points, degree, knots, weights, periodic):
        assert len(knots) == len(points) + degree + 1 and len(weights) == len(points)
        return NurbsCurve3D(points=points, degree=degree)


class SketchCurves(Strict):
    _fields = ('sketchLines', 'sketchCircles', 'sketchArcs', 'sketchEllipses',
               'sketchConicCurves', 'sketchFittedSplines', 'sketchFixedSplines')


class SketchPoints(Strict):
    _fields = ()

    def add(self, p):
        WORLD.log('sketchPoints.add')
        return sketch_point(p)


class GeometricConstraints(Strict):
    _fields = ()

    def _add(self, name, *args):
        WORLD.log(name, *args)
        return Constraint()

    def addCoincident(self, a, b):
        return self._add('addCoincident', a, b)

    def addHorizontal(self, a):
        return self._add('addHorizontal', a)

    def addVertical(self, a):
        return self._add('addVertical', a)

    def addHorizontalPoints(self, a, b):
        return self._add('addHorizontalPoints')

    def addVerticalPoints(self, a, b):
        return self._add('addVerticalPoints')

    def addParallel(self, a, b):
        return self._add('addParallel')

    def addPerpendicular(self, a, b):
        return self._add('addPerpendicular')

    def addTangent(self, a, b):
        return self._add('addTangent')

    def addSmooth(self, a, b):
        return self._add('addSmooth')

    def addEqual(self, a, b):
        return self._add('addEqual')

    def addConcentric(self, a, b):
        return self._add('addConcentric')

    def addCollinear(self, a, b):
        return self._add('addCollinear')

    def addMidPoint(self, a, b):
        return self._add('addMidPoint')

    def addSymmetry(self, a, b, line):
        return self._add('addSymmetry')


class Dimensions(Strict):
    _fields = ('design',)

    def _add(self, name, *args):
        WORLD.log(name, *args)
        return Dimension(parameter=model_parameter('1 mm', self.design) if args[-1] else None)

    def addDistanceDimension(self, a, b, orientation, text, driving=True):
        return self._add('addDistanceDimension', orientation, driving)

    def addRadialDimension(self, curve, text, driving=True):
        made = self._add('addRadialDimension', driving)
        WORLD.calls.append(('dimension', made))
        return made

    def addDiameterDimension(self, curve, text, driving=True):
        made = self._add('addDiameterDimension', driving)
        WORLD.calls.append(('dimension', made))
        return made

    def addOffsetDimension(self, line, point, text, driving=True):
        return self._add('addOffsetDimension', driving)

    def addAngularDimension(self, a, b, text, driving=True):
        return self._add('addAngularDimension', driving)


class Plane(Strict):
    """A construction plane: the origin and axes a sketch on it gets, in cm."""
    _fields = ('geometry', 'origin', 'x', 'y', 'name', 'healthState', 'owner', 'isValid')

    def deleteMe(self):
        self.owner(self)
        self.isValid = False
        return True


class PlaneGeometry(Strict):
    _fields = ('normal', 'origin')


class Sketch(Deletable):
    _fields = ('xDirection', 'yDirection', 'origin', 'name', 'isComputeDeferred', 'curves',
               'sketchCurves', 'sketchPoints', 'geometricConstraints', 'sketchDimensions',
               'originPoint', 'healthState')

    def curve(self, **values):
        values.setdefault('isConstruction', False)
        made = Curve(entityToken=WORLD.token(), isFixed=False, sketch=self, **values)
        self.curves.append(made)
        return made

    def modelToSketchSpace(self, p):
        d = (p.x - self.origin[0], p.y - self.origin[1], p.z - self.origin[2])
        x, y = self.xDirection, self.yDirection
        n = (x.y * y.z - x.z * y.y, x.z * y.x - x.x * y.z, x.x * y.y - x.y * y.x)
        return Point3D.create(d[0] * x.x + d[1] * x.y + d[2] * x.z,
                              d[0] * y.x + d[1] * y.y + d[2] * y.z,
                              d[0] * n[0] + d[1] * n[1] + d[2] * n[2])

    def sketchToModelSpace(self, p):
        x, y = self.xDirection, self.yDirection
        n = (x.y * y.z - x.z * y.y, x.z * y.x - x.x * y.z, x.x * y.y - x.y * y.x)
        return Point3D.create(self.origin[0] + p.x * x.x + p.y * y.x + p.z * n[0],
                              self.origin[1] + p.x * x.y + p.y * y.y + p.z * n[1],
                              self.origin[2] + p.x * x.z + p.y * y.z + p.z * n[2])

    @property
    def profiles(self):
        return Items(items=profiles_of(self.curves))


class Timeline(Strict):
    _fields = ('entries', 'marker')  # marker: None at the end

    def moveToEnd(self):
        WORLD.log('timeline.moveToEnd')
        self.marker = None
        return True

    @property
    def count(self):
        return len(self.entries)

    def item(self, index):
        entry = self.entries[index]
        # Fusion names no entity for the item of an import into a component.
        return TimelineObject(entity=None if isinstance(entry, ImportItem) else entry,
                              timeline=self)

    def add(self, entity):
        entity.owner = self.entries.remove
        self.entries.append(entity)
        if isinstance(entity, Feature):
            entity.timeline = self
        return entity


class TimelineObject(Strict):
    _fields = ('entity', 'timeline')

    def rollTo(self, before):
        WORLD.log('rollTo', before)
        at = next(i for i, e in enumerate(self.timeline.entries) if e is self.entity)
        self.timeline.marker = at if before else at + 1
        return True


class ImportItem(Strict):
    _fields = ('owner',)


class Imported(Strict):
    """What an import makes: an occurrence below the target, at its origin, with the bodies.
    Deleting it is assumed to take its timeline item along; no Fusion has said."""
    _fields = ('component', 'bRepBodies', 'transform2', 'isLightBulbOn', 'holders', 'item')

    def deleteMe(self):
        WORLD.log('deleteMe', type(self).__name__)
        if WORLD.stuck:
            return False
        for holder in self.holders:
            holder.remove(self)
        if not WORLD.import_item_stays:
            self.item.owner(self.item)
        return True


def import_into(design, target, bodies):
    """Put imported bodies where Fusion 2707.1.38 puts them: one level below the target."""
    item = design.timeline.add(ImportItem())
    component = types.SimpleNamespace(name='Imported (1)', bRepBodies=Bodies(bodies),
                                      occurrences=[])
    holders = [target.occurrences]
    if isinstance(target.allOccurrences, list):
        holders.append(target.allOccurrences)
    made = Imported(component=component, bRepBodies=component.bRepBodies,
                    isLightBulbOn=True, holders=holders, item=item)
    for holder in holders:
        holder.append(made)
    return made


class Sketches(Strict):
    _fields = ('design',)

    def add(self, plane):
        WORLD.log('sketches.add', plane)
        if getattr(plane, 'isValid', True) is False:
            # Fusion 2707.1.38, for a construction plane that was deleted.
            raise RuntimeError('3 : invalid argument planarEntity')
        if isinstance(plane, FlatFace):
            sketch = self.made(*plane.sketch_frame())
            for one, two in zip(plane.corners, plane.corners[1:] + plane.corners[:1]):
                outline = sketch.curve(
                    startSketchPoint=sketch_point(sketch.modelToSketchSpace(one)),
                    endSketchPoint=sketch_point(sketch.modelToSketchSpace(two)))
                outline.owner = sketch.curves.remove
            return sketch
        return self.made(plane.origin, plane.x, plane.y)

    def addWithoutEdges(self, face):
        WORLD.log('sketches.addWithoutEdges', face)
        return self.made(*face.sketch_frame())

    def made(self, origin, x, y):
        x, y = Vector3D.create(*x), Vector3D.create(*y)
        sketch = Sketch(xDirection=x, yDirection=y, origin=origin, curves=[],
                        isComputeDeferred=False, healthState=0)
        sketch.sketchCurves = SketchCurves(
            sketchLines=Lines(sketch=sketch), sketchCircles=Circles(sketch=sketch),
            sketchArcs=Arcs(sketch=sketch), sketchEllipses=Ellipses(sketch=sketch),
            sketchConicCurves=Conics(sketch=sketch), sketchFittedSplines=Splines(sketch=sketch),
            sketchFixedSplines=Splines(sketch=sketch))
        sketch.sketchPoints = SketchPoints()
        sketch.geometricConstraints = GeometricConstraints()
        sketch.sketchDimensions = Dimensions(design=self.design)
        sketch.originPoint = sketch_point(sketch.modelToSketchSpace(Point3D.create()))
        return self.design.timeline.add(sketch)


class PlaneInput(Strict):
    _fields = ('made',)

    def setByOffset(self, base, value):
        WORLD.log('setByOffset', value.text)
        number = evaluate(value.text)
        n = base.geometry.normal
        origin = tuple(o + number * d for o, d in zip(base.origin, (n.x, n.y, n.z)))
        self.made = (origin, base.x, base.y, n)
        return 'setByOffset' not in WORLD.reject

    def finish(self, origin, normal):
        x = _unit(_cross(normal, (0, 0, 1) if abs(normal[2]) < 0.9 else (1, 0, 0)))
        self.made = (origin, x, _cross(normal, x), Vector3D.create(*normal))
        return True

    def setByTwoPlanes(self, a, b):
        WORLD.log('setByTwoPlanes')
        return self.finish(*middle_of(plane_of(a), plane_of(b)))

    def setByAngle(self, line, angle, base):
        WORLD.log('setByAngle', angle.text)
        point, along = line_of(line)
        normal = spun(plane_of(base)[1], along, WORLD.angle_sense * degrees_of(angle.text))
        return self.finish(point, _unit(normal))

    def setByTangent(self, face, angle, base):
        WORLD.log('setByTangent', angle.text)
        surface = face.geometry
        axis = _xyz(surface.axis)
        if abs(_dot(plane_of(base)[1], axis)) > 1e-9:
            return False
        # For a +Z cylinder, Fusion starts on -Y from XZ and on +X from YZ.
        start = _unit(_cross(base.x, axis))
        normal = spun(start, axis, WORLD.angle_sense * degrees_of(angle.text))
        origin = tuple(o + surface.radius * n for o, n in zip(_xyz(surface.origin), normal))
        return self.finish(origin, normal)

    def setByDistanceOnPath(self, path, distance):
        WORLD.log('setByDistanceOnPath', float(distance.text))
        path = path[1] if isinstance(path, tuple) else path
        a, along = line_of(path)
        line = path.worldGeometry if isinstance(path, Curve) else None
        end = _xyz(line.endPoint) if line else _xyz(path.endVertex.geometry)
        t = float(distance.text)
        return self.finish(tuple(a[i] + (end[i] - a[i]) * t for i in range(3)), along)

    def setByTwoEdges(self, a, b):
        WORLD.log('setByTwoEdges')
        (oa, da), (ob, db) = line_of(a), line_of(b)
        normal = _cross(da, db)
        if math.hypot(*normal) < 1e-9:
            normal = _cross(da, [ob[i] - oa[i] for i in range(3)])
        return self.finish(oa, _unit(normal))

    def setByThreePoints(self, a, b, c):
        WORLD.log('setByThreePoints')
        # The points are drawn on the XY plane's sketch, so their places are model places.
        first, second, third = [(p.geometry.x, p.geometry.y, p.geometry.z) for p in (a, b, c)]

        def unit_of(v):
            size = math.sqrt(sum(value * value for value in v))
            return tuple(value / size for value in v)

        def cross_of(u, v):
            return (u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0])

        x = unit_of([second[i] - first[i] for i in range(3)])
        n = unit_of(cross_of(x, [third[i] - first[i] for i in range(3)]))
        self.made = (first, x, cross_of(n, x), Vector3D.create(*n))
        return True


def _unit(v):
    size = math.sqrt(sum(value * value for value in v))
    return tuple(value / size for value in v)


def _cross(u, v):
    return (u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0])


def _dot(u, v):
    return sum(a * b for a, b in zip(u, v))


def _xyz(p):
    return (p.x, p.y, p.z)


def plane_of(entity):
    """(point, unit normal) of a construction plane or a flat face, in cm."""
    if isinstance(entity, FlatFace):
        return _xyz(entity.pointOnFace), entity.normal
    return _xyz(entity.geometry.origin), _xyz(entity.geometry.normal)


def line_of(entity):
    """(point, unit direction) of an edge, sketch line, or construction axis."""
    if isinstance(entity, Axis):
        return _xyz(entity.geometry.origin), _xyz(entity.geometry.direction)
    if isinstance(entity, Curve):
        line = entity.worldGeometry
        a, b = _xyz(line.startPoint), _xyz(line.endPoint)
    else:
        a, b = _xyz(entity.startVertex.geometry), _xyz(entity.endVertex.geometry)
    return a, _unit([b[i] - a[i] for i in range(3)])


def spun(v, axis, degrees):
    c, s = math.cos(math.radians(degrees)), math.sin(math.radians(degrees))
    across = _cross(axis, v)
    return tuple(v[i] * c + across[i] * s + axis[i] * _dot(axis, v) * (1 - c) for i in range(3))


def middle_of(first, second):
    (oa, na), (ob, nb) = first, second
    if math.hypot(*_cross(na, nb)) < 1e-9:
        height = _dot([ob[i] - oa[i] for i in range(3)], na)
        return tuple(oa[i] + na[i] * height / 2 for i in range(3)), na
    along = _unit(_cross(na, nb))
    # A point of both planes.
    da, db = _dot(oa, na), _dot(ob, nb)
    second_axis, third = _cross(nb, along), _cross(along, na)
    point = tuple((da * second_axis[i] + db * third[i]) / _dot(na, second_axis) for i in range(3))
    sense = 1 if _dot(na, nb) > 0 else -1
    return point, _unit([na[i] + sense * nb[i] for i in range(3)])


def degrees_of(text):
    """An angle text of the runtime, with numbers or parameters inside."""
    return math.degrees(WORLD.compute(text))


def evaluate(text):
    """Offsets in the tests are numbers with a unit, possibly negated."""
    sign = 1
    if text.startswith('-(') and text.endswith(')'):
        sign, text = -1, text[2:-1]
    number, _, unit = text.partition(' ')
    try:
        return sign * float(number) * {'mm': 0.1, 'cm': 1.0, '': 0.1}[unit]
    except (KeyError, ValueError):
        return 0.0


def plane(origin, x, y, normal):
    return Plane(origin=origin, x=x, y=y, healthState=0, isValid=True,
                 geometry=PlaneGeometry(normal=Vector3D.create(*normal),
                                        origin=Point3D.create(*origin)))


class ConstructionPlanes(Strict):
    _fields = ('design',)

    def createInput(self):
        return PlaneInput()

    def add(self, spec):
        origin, x, y, n = spec.made
        return self.design.timeline.add(plane(origin, x, y, (n.x, n.y, n.z)))


class AxisGeometry(Strict):
    _fields = ('direction', 'origin')


class Axis(Deletable):
    _fields = ('name', 'healthState', 'geometry')


def axis(direction, origin=(0, 0, 0)):
    return Axis(healthState=0, geometry=AxisGeometry(direction=Vector3D.create(*direction),
                                                     origin=Point3D.create(*origin)))


class AxisInput(Strict):
    _fields = ('made',)

    def finish(self, origin, direction):
        self.made = (origin, _unit(direction))
        return True

    def setByTwoPoints(self, a, b):
        WORLD.log('setByTwoPoints')
        # A sketch point of the XY sketch is at its model place, as a vertex is.
        first, second = _xyz(a.geometry), _xyz(b.geometry)
        return self.finish(first, [second[i] - first[i] for i in range(3)])

    def setByEdge(self, edge):
        WORLD.log('setByEdge')
        return self.finish(*line_of(edge))

    def setByCircularFace(self, face):
        WORLD.log('setByCircularFace')
        return self.finish(_xyz(face.geometry.origin), _xyz(face.geometry.axis))

    def setByTwoPlanes(self, a, b):
        WORLD.log('setByTwoPlanes')
        (oa, na), (ob, nb) = plane_of(a), plane_of(b)
        point = middle_of((oa, na), (ob, nb))[0]
        return self.finish(point, _cross(na, nb))

    def setByPerpendicularAtPoint(self, face, point):
        WORLD.log('setByPerpendicularAtPoint')
        return self.finish(_xyz(point.geometry), plane_of(face)[1])


class ConstructionAxes(Strict):
    _fields = ('design',)

    def createInput(self):
        return AxisInput()

    def add(self, spec):
        origin, direction = spec.made
        return self.design.timeline.add(axis(direction, origin))


class PhysicalProperties(Strict):
    _fields = ('volume', 'area', 'centerOfMass')


class BoundingBox(Strict):
    _fields = ('minPoint', 'maxPoint')


class Body(Strict):
    """A solid. It reports the world's volume, area, box, and face count."""
    _fields = ('name', 'entityToken', 'isValid', 'isSolid', 'isLightBulbOn', 'com', 'outside',
               'own_volume', 'coil')

    def _measure(self, name):
        value = WORLD.measures[name]
        return value(self) if callable(value) else value

    def getPhysicalProperties(self, accuracy):
        volume = self._measure('volume') if self.own_volume is None else self.own_volume
        return PhysicalProperties(volume=volume, area=self._measure('area'),
                                  centerOfMass=Point3D.create(*self.com))

    @property
    def preciseBoundingBox(self):
        return BoundingBox(minPoint=Point3D.create(*self._measure('low')),
                           maxPoint=Point3D.create(*self._measure('high')))

    @property
    def boundingBox(self):
        return self.preciseBoundingBox

    # The first solid body answers every pick with one face and one edge.
    def _picked(self):
        bodies = Application.current.activeProduct.rootComponent.bRepBodies
        return bool(bodies) and bodies[0] is self

    @property
    def faces(self):
        if WORLD.solid and self._picked():
            return Faces(WORLD.solid[0])
        # The picked face, then plain fillers up to the measured face count.
        count = self._measure('faces')
        picked = [face_of(self, (0, 0, 1))] if self._picked() else []
        return Faces(picked + [far_face(self, i) for i in range(count - len(picked))])

    @property
    def edges(self):
        if WORLD.solid and self._picked():
            return list(WORLD.solid[1])
        return [edge_of(self)] if self._picked() else []

    def pointContainment(self, point):
        if self.coil is not None:
            return 'inside' if self.coil(point) else 'outside'
        return 'outside' if self.outside else 'inside'


class Faces(list):
    @property
    def count(self):
        return len(self)


def body(com=(0.0, 0.0, 0.0)):
    return Body(entityToken=WORLD.token(), isValid=True, isSolid=True, isLightBulbOn=True,
                com=com, outside=False)


class FarEvaluator(Strict):
    """A face no picked point is on."""
    _fields = ()

    def getParameterAtPoint(self, point):
        return False, None

    def getNormalAtPoint(self, point):
        return False, None


def spot(at, number):
    """A face's centroid (cm): a little off `at`, so that no turn or shift leaves it there."""
    return Point3D.create(at[0] + 0.17, at[1] + 0.09, at[2] + 0.03 * (number + 1))


def far_face(owner, number):
    return Face(centroid=spot(owner.com, number + 1), area=2.0 + number,
                evaluator=FarEvaluator(),
                entityToken='%s other face %d' % (owner.entityToken, number), edges=[])


class SurfaceEvaluator(Strict):
    _fields = ('normal', 'at')

    def getParameterAtPoint(self, point):
        self.at = point
        return True, 'uv'

    def isParameterOnFace(self, uv):
        return True

    def getPointAtParameter(self, uv):
        return True, self.at

    def getNormalAtPoint(self, point):
        return True, Vector3D.create(*(WORLD.normal or self.normal))


class Cylinder(Strict):
    _fields = ('surfaceType', 'origin', 'axis', 'normal', 'radius')  # radius in cm


class Face(Strict):
    _fields = ('evaluator', 'entityToken', 'geometry', 'pointOnFace', 'edges', 'centroid',
               'area', 'body')

    def sketch_frame(self):
        """The plane square to the face's normal through the last point asked about, with
        the design's origin dropped onto it."""
        normal = tuple(WORLD.normal or self.evaluator.normal)
        x = (1.0, 0.0, 0.0) if abs(normal[2]) > 1 - 1e-9 else _unit(_cross((0.0, 0.0, 1.0), normal))
        height = _dot(_xyz(self.evaluator.at), normal)
        return tuple(height * value for value in normal), x, _cross(normal, x)


def face_of(owner, normal):
    return Face(centroid=spot(owner.com, 0), area=1.0,
                evaluator=SurfaceEvaluator(normal=normal),
                entityToken='%s face %s' % (owner.entityToken, normal),
                geometry=Cylinder(surfaceType='cylinder', origin=Point3D.create(),
                                  axis=Vector3D.create(0, 0, 1), radius=WORLD.face_radius),
                pointOnFace=Point3D.create(), edges=[])


class FlatEvaluator(Strict):
    """A parallelogram: a corner and two sides, in cm."""
    _fields = ('corner', 'u', 'v', 'normal')

    def getParameterAtPoint(self, point):
        arm = [value - corner for value, corner in zip(_xyz(point), self.corner)]
        if abs(_dot(arm, self.normal)) > 1e-4:
            return False, None
        return True, (_dot(arm, self.u) / _dot(self.u, self.u),
                      _dot(arm, self.v) / _dot(self.v, self.v))

    def isParameterOnFace(self, uv):
        return all(-1e-9 <= value <= 1 + 1e-9 for value in uv)

    def getPointAtParameter(self, uv):
        return True, Point3D.create(*[self.corner[i] + self.u[i] * uv[0] + self.v[i] * uv[1]
                                      for i in range(3)])

    def getNormalAtPoint(self, point):
        return True, Vector3D.create(*self.normal)


class Surface(Strict):
    _fields = ('surfaceType', 'origin', 'axis', 'radius')


class FlatFace(Strict):
    """A rectangle with the outward normal u x v, in cm."""
    _fields = ('evaluator', 'entityToken', 'geometry', 'pointOnFace', 'edges', 'normal',
               'corners', 'body')

    def sketch_frame(self):
        """As Fusion 2707.1.38 made it on each side of a box and on a slanted wall: the origin
        is the design's origin dropped onto the face, and x and y turn right-handed about the
        outward normal, with y up a wall and +Y on a level face. A test can turn or mirror
        it further, which no measured face did."""
        normal = self.normal
        if abs(normal[2]) > 1 - 1e-9:
            x = (1.0 if normal[2] > 0 else -1.0, 0.0, 0.0)
        else:
            x = _unit(_cross((0.0, 0.0, 1.0), normal))
        x = spun(x, normal, WORLD.face_turn)
        y = _cross(normal, x)
        if WORLD.face_mirrored:
            y = tuple(-value for value in y)
        height = _dot(_xyz(self.pointOnFace), normal)
        return tuple(height * value for value in normal), x, y


def flat_face(corner, u, v):
    normal = _unit(_cross(u, v))
    at = lambda s, t: Point3D.create(*[corner[i] + u[i] * s + v[i] * t for i in range(3)])
    return FlatFace(evaluator=FlatEvaluator(corner=corner, u=u, v=v, normal=normal),
                    entityToken=WORLD.token(), geometry=Surface(surfaceType='plane'),
                    pointOnFace=at(0.5, 0.5), edges=[], normal=normal,
                    corners=[at(0, 0), at(1, 0), at(1, 1), at(0, 1)])


class RoundEvaluator(Strict):
    """An upright cylinder's side."""
    _fields = ('centre', 'radius', 'low', 'high', 'at', 'hole')

    def getNormalAtPoint(self, point):
        x, y, _ = _xyz(point)
        dx, dy = x - self.centre[0], y - self.centre[1]
        length = math.hypot(dx, dy) * (-1 if self.hole else 1)
        return True, Vector3D.create(dx / length, dy / length, 0)

    def getParameterAtPoint(self, point):
        x, y, z = _xyz(point)
        off = abs(math.hypot(x - self.centre[0], y - self.centre[1]) - self.radius)
        self.at = point
        return off <= 1e-4 and self.low - 1e-4 <= z <= self.high + 1e-4, 'uv'

    def isParameterOnFace(self, uv):
        return True

    def getPointAtParameter(self, uv):
        return True, self.at


def round_face(centre, radius, low, high):
    return Face(evaluator=RoundEvaluator(centre=centre, radius=radius, low=low, high=high),
                entityToken=WORLD.token(), edges=[],
                geometry=Surface(surfaceType='cylinder', radius=radius,
                                 origin=Point3D.create(centre[0], centre[1], low),
                                 axis=Vector3D.create(0, 0, 1)))


class SegmentEvaluator(Strict):
    _fields = ('a', 'b')

    def getParameterAtPoint(self, point):
        along = [b - a for a, b in zip(self.a, self.b)]
        arm = [value - a for value, a in zip(_xyz(point), self.a)]
        t = _dot(arm, along) / _dot(along, along)
        off = math.dist(_xyz(point), [a + t * d for a, d in zip(self.a, along)])
        return off <= 1e-4, t

    def getParameterExtents(self):
        return True, 0.0, 1.0

    def getPointAtParameter(self, t):
        return True, Point3D.create(*[a + t * (b - a) for a, b in zip(self.a, self.b)])


def segment(a, b):
    return Edge(evaluator=SegmentEvaluator(a=a, b=b), entityToken=WORLD.token(),
                startVertex=Vertex(geometry=Point3D.create(*a)),
                endVertex=Vertex(geometry=Point3D.create(*b)), faces=[],
                geometry=Line3D(curveType='line'))


def box_solid(low, high):
    """The faces and edges of a box, in cm."""
    (a, b, c), (d, e, f) = low, high
    w, h, t = d - a, e - b, f - c
    faces = [flat_face((a, b, f), (w, 0, 0), (0, h, 0)),  # top
             flat_face((a, b, c), (0, h, 0), (w, 0, 0)),  # bottom
             flat_face((d, b, c), (0, h, 0), (0, 0, t)),  # +X
             flat_face((a, b, c), (0, 0, t), (0, h, 0)),  # -X
             flat_face((a, e, c), (0, 0, t), (w, 0, 0)),  # +Y
             flat_face((a, b, c), (w, 0, 0), (0, 0, t))]  # -Y
    edges = [segment((x, y, c), (x, y, f)) for x in (a, d) for y in (b, e)]
    edges += [segment((a, y, z), (d, y, z)) for y in (b, e) for z in (c, f)]
    edges += [segment((x, b, z), (x, e, z)) for x in (a, d) for z in (c, f)]
    return faces, edges


class EdgeEvaluator(Strict):
    _fields = ('at',)

    def getParameterAtPoint(self, point):
        self.at = point
        return True, 0.5

    def getParameterExtents(self):
        return True, 0.0, 1.0

    def getPointAtParameter(self, parameter):
        return True, self.at


class Vertex(Strict):
    _fields = ('geometry',)


class Edge(Strict):
    _fields = ('evaluator', 'entityToken', 'startVertex', 'endVertex', 'faces',
               'tangentiallyConnectedEdges', 'geometry', 'body')


def edge_of(owner):
    token = owner.entityToken + ' edge'
    edge = Edge(evaluator=EdgeEvaluator(), entityToken=token,
                startVertex=Vertex(geometry=Point3D.create(0, 0, 0)),
                endVertex=Vertex(geometry=Point3D.create(0, 0, 1)),
                faces=[face_of(owner, (0, 0, 1)), face_of(owner, (1, 0, 0))],
                geometry=Line3D(curveType='line'))
    edge.tangentiallyConnectedEdges = [edge]
    return edge


class FaceVector:
    """Fusion's BRepFaceVector: it can be sized and iterated, and it has no count."""

    def __init__(self, faces):
        self._faces = list(faces)

    def __len__(self):
        return len(self._faces)

    def __iter__(self):
        return iter(self._faces)

    def __getitem__(self, index):
        return self._faces[index]


class Element(Strict):
    _fields = ('transform', 'suppressed', 'faces', 'feature')

    @property
    def isSuppressed(self):
        return self.suppressed

    @isSuppressed.setter
    def isSuppressed(self, value):
        # Measured on 2707.1.38 with the marker rolled back: every write raised. Of four
        # elements, True on the first took the second copy, on the second the fourth, and on
        # the others none. False brought nothing back. Other counts were not measured.
        timeline = self.feature.timeline
        if timeline.marker is None or timeline.entries[timeline.marker] is not self.feature:
            raise RuntimeError("3 : Didn't roll editing feature back.")
        elements = self.feature.elements
        at = next(i for i, one in enumerate(elements) if one is self)
        if value and len(elements) == 4 and at < 2:
            elements[(1, 3)[at]].suppressed = True
        raise RuntimeError('5 : API Function not yet implemented')


class Feature(Deletable):
    _fields = ('name', 'healthState', 'bodies', 'elements', 'faces', 'startFaces', 'timeline',
               'places')  # places: the motions of a pattern's or mirror's copies

    @property
    def patternElements(self):
        if self.timeline is not None and self.timeline.marker is not None:
            raise SystemExit('Fusion ends at once when patternElements is read rolled back')
        return self.elements

    @patternElements.setter
    def patternElements(self, value):
        self.elements = value

    @property
    def timelineObject(self):
        return TimelineObject(entity=self, timeline=self.timeline)


class Input(Strict):
    """A feature's settings. Every expression it is given becomes a model parameter."""
    _fields = ('kind', 'values')

    def __setattr__(self, name, value):
        super().__setattr__(name, value)
        if isinstance(value, ValueInput):
            self.values.append(value.text)

    def take(self, *values):
        for value in values:
            if isinstance(value, ValueInput):
                self.values.append(value.text)
            elif type(value).__name__ == 'Extent':
                self.take(*value.value)


class ExtrudeInput(Input):
    _fields = ('profile', 'operation', 'startExtent', 'participantBodies', 'extent', 'thin',
               'wall', 'isSolid')

    def _set(self, name, *args):
        WORLD.log(name, *args)
        self.take(*args)
        self.extent = (name,) + tuple(a.text if isinstance(a, ValueInput) else a for a in args)
        return name not in WORLD.reject

    def setOneSideExtent(self, extent, direction, taper):
        return self._set('setOneSideExtent', extent, direction, taper)

    def setTwoSidesExtent(self, one, two, taper1, taper2):
        return self._set('setTwoSidesExtent', one, two, taper1, taper2)

    def setSymmetricExtent(self, distance, full, taper):
        self.take(distance, taper)
        WORLD.log('setSymmetricExtent', distance.text, full, taper.text)
        self.extent = ('setSymmetricExtent', distance.text, full, taper.text)
        return 'setSymmetricExtent' not in WORLD.reject

    def setThinExtrude(self, location, thickness):
        self.thin, self.wall = location, thickness.text
        self.take(thickness)
        WORLD.log('setThinExtrude', location, thickness.text)
        return True


class RevolveInput(Input):
    _fields = ('profile', 'axis', 'operation', 'participantBodies', 'extent')

    def _set(self, name, *args):
        self.take(*args)
        texts = tuple(a.text if isinstance(a, ValueInput) else a for a in args)
        WORLD.log(name, *texts)
        self.extent = (name,) + texts
        return name not in WORLD.reject

    def setAngleExtent(self, symmetric, angle):
        return self._set('setAngleExtent', symmetric, angle)

    def setTwoSideAngleExtent(self, one, two):
        return self._set('setTwoSideAngleExtent', one, two)


class CombineInput(Input):
    _fields = ('target', 'tools', 'operation', 'isKeepToolBodies')


class EdgeSet(Strict):
    _fields = ('continuity',)


class EdgeSets(Strict):
    _fields = ('input',)

    def _add(self, name, *args):
        WORLD.log(name)
        self.input.take(*args)
        return EdgeSet()

    def addConstantRadiusEdgeSet(self, edges, radius, chain):
        return self._add('addConstantRadiusEdgeSet', radius)

    def addChordLengthEdgeSet(self, edges, length, chain):
        return self._add('addChordLengthEdgeSet', length)

    def addVariableRadiusEdgeSet(self, edges, start, end, chain):
        return self._add('addVariableRadiusEdgeSet', start, end)

    def addEqualDistanceChamferEdgeSet(self, edges, distance, chain):
        return self._add('addEqualDistanceChamferEdgeSet', distance)

    def addTwoDistancesChamferEdgeSet(self, edges, one, two, flip, chain):
        WORLD.setback = WORLD.compute(one.text)
        return self._add('addTwoDistancesChamferEdgeSet', one, two)

    def addDistanceAndAngleChamferEdgeSet(self, edges, distance, angle, flip, chain):
        WORLD.setback = WORLD.compute(distance.text)
        return self._add('addDistanceAndAngleChamferEdgeSet', distance, angle)


class FilletInput(Input):
    _fields = ('edgeSetInputs',)


class ChamferInput(Input):
    _fields = ('chamferEdgeSets', 'cornerType')


class ShellInput(Input):
    _fields = ('entities', 'insideThickness', 'outsideThickness')


class DraftInput(Input):
    _fields = ('faces', 'plane', 'isDirectionFlipped')

    def setSingleAngle(self, symmetric, angle):
        self.take(angle)
        return True


class HoleInput(Input):
    _fields = ('tipAngle', 'isDefaultDirection', 'participantBodies')

    def setPositionBySketchPoints(self, points):
        WORLD.log('setPositionBySketchPoints')
        return True

    def setPositionByPoint(self, face, point):
        WORLD.log('setPositionByPoint')
        return True

    def setPositionByPlaneAndOffsets(self, plane, point, one, offset1, two, offset2):
        self.take(offset1, offset2)
        WORLD.log('setPositionByPlaneAndOffsets', offset1.text, offset2.text)
        return True

    def setOneSideToExtent(self, face, chain):
        WORLD.log('setOneSideToExtent')
        return True

    def setDistanceExtent(self, depth):
        self.take(depth)
        return True

    def setAllExtent(self, direction):
        WORLD.log('setAllExtent')
        return True


class RectangularInput(Input):
    _fields = ('entities', 'axis', 'quantity', 'distance', 'spacing', 'directionTwoEntity',
               'quantityTwo', 'distanceTwo', 'isSymmetricInDirectionOne',
               'isSymmetricInDirectionTwo')


class CircularInput(Input):
    _fields = ('entities', 'axis', 'quantity', 'totalAngle', 'isSymmetric')


class PathInput(Input):
    _fields = ('entities', 'path', 'quantity', 'distance', 'spacing', 'isFlipDirection',
               'isOrientationAlongPath')


class MirrorInput(Input):
    _fields = ('entities', 'plane', 'isCombine')


class MoveInput(Input):
    _fields = ('entities', 'how')

    def defineAsRotate(self, entity, angle):
        self.take(angle)
        self.how = ('rotate', entity, angle.text)
        return True

    def defineAsTranslateXYZ(self, x, y, z, design_space):
        self.take(x, y, z)
        self.how = ('translate', x.text, y.text, z.text)
        return True


class OffsetInput(Input):
    _fields = ('faces', 'distance')


class SplitInput(Input):
    _fields = ('target', 'tool')


class Rails(Strict):
    _fields = ()

    def addRail(self, path):
        WORLD.log('addRail')

    def addCenterLine(self, path):
        WORLD.log('addCenterLine')


class Sections(Strict):
    _fields = ()

    def add(self, entity):
        WORLD.log('loftSections.add')


class LoftInput(Input):
    _fields = ('operation', 'loftSections', 'centerLineOrRails', 'isSolid', 'participantBodies')


class PipeInput(Input):
    _fields = ('path', 'operation', 'sectionSize', 'isHollow', 'sectionThickness',
               'participantBodies')


class ScaleInput(Input):
    _fields = ('entities', 'point', 'factor', 'factors')

    def setToNonUniform(self, x, y, z):
        self.take(x, y, z)
        self.factors = (x.text, y.text, z.text)
        return True


class SweepInput(Input):
    _fields = ('profile', 'path', 'operation', 'orientation', 'twistAngle', 'guideRail',
               'profileScaling', 'participantBodies')


class ThreadInfoValue(Strict):
    _fields = ('isRightHanded',)


class ThreadInput(Input):
    _fields = ('faces', 'info', 'isModeled', 'isRightHanded', 'isFullLength', 'threadLength',
               'threadOffset')


def repeated_places(entity):
    """Where the geometry an entity of a pattern or mirror stands for is, as motions of the
    original. Measured on 2707.1.38: a pattern or mirror as the entity stands for all its copies
    and not the original."""
    places = getattr(entity, 'places', None)
    return [lambda p: p] if places is None else places


def composed(outer_motion, inner_motion):
    return lambda p: outer_motion(inner_motion(p))


def moved_by(vector):
    return lambda p: (p[0] + vector[0], p[1] + vector[1], p[2] + vector[2])


def turned(origin, direction, angle):
    n = math.sqrt(sum(c * c for c in direction))
    a = [c / n for c in direction]

    def turn(p):
        v = [p[i] - origin[i] for i in range(3)]
        cross = (a[1] * v[2] - a[2] * v[1], a[2] * v[0] - a[0] * v[2], a[0] * v[1] - a[1] * v[0])
        along = sum(a[i] * v[i] for i in range(3)) * (1 - math.cos(angle))
        return tuple(origin[i] + v[i] * math.cos(angle) + cross[i] * math.sin(angle)
                     + a[i] * along for i in range(3))
    return turn


def axis_of(entity):
    """The origin (cm) and direction of an axis entity."""
    if isinstance(entity, Axis):
        o, d = entity.geometry.origin, entity.geometry.direction
        return (o.x, o.y, o.z), (d.x, d.y, d.z)
    line = entity.worldGeometry
    a, b = line.startPoint, line.endPoint
    length = a.distanceTo(b)
    return (a.x, a.y, a.z), ((b.x - a.x) / length, (b.y - a.y) / length, (b.z - a.z) / length)


class Features(Strict):
    _fields = ('design', 'kind')

    def _made(self, spec_class, **values):
        WORLD.log(self.kind + '.createInput')
        return spec_class(kind=self.kind, values=[], **values)

    def _feature(self, bodies=()):
        """A new timeline feature that owns `bodies`; deleting it removes them."""
        root = self.design.rootComponent
        number = len(self.design.timeline.entries)
        own = Face(centroid=spot((1.5, 0.7, 0.0), number), area=1.0, entityToken=WORLD.token(),
                   edges=[], evaluator=FarEvaluator())
        made = Feature(healthState=0, bodies=Bodies(bodies), faces=Faces([own]))
        root.bRepBodies.extend(made.bodies)
        self.design.timeline.add(made)

        def undo(entity, remove=self.design.timeline.entries.remove):
            remove(entity)
            for one in entity.bodies:
                if one in root.bRepBodies:
                    root.bRepBodies.remove(one)
        made.owner = undo
        return made

    def add(self, spec):
        WORLD.log(self.kind + '.add', spec)
        root = self.design.rootComponent
        if isinstance(spec, Input):
            for text in spec.values:
                model_parameter(text, self.design)
        new = []
        if self.kind in ('extrude', 'revolve', 'loft', 'sweep'):
            if spec.operation == 'new' or not root.bRepBodies:
                new = [body()]
        made = self._feature(new)
        if self.kind == 'extrude':
            for one in new:
                if spec.thin in WORLD.thin_volumes:
                    ring = rectangle_wall(spec)
                    one.own_volume = WORLD.thin_volumes[spec.thin] if ring is None else ring
            if WORLD.start_heights:
                point = Point3D.create(0, 0, WORLD.start_heights.pop(0) / 10)
                made.startFaces = Items(items=[Face(pointOnFace=point)])
        curve = spec.path[1] if self.kind == 'sweep' else None
        if isinstance(curve, FixedSpline) and curve.nurbs.degree == 5:
            WORLD.coil_wire = helix_of(curve)
            held = spec.guideRail is not None and not WORLD.rail_ignored \
                and spec.profileScaling == 'none'
            for one in new:
                swept_coil(one, spec.profile, WORLD.coil_wire)
                if held:
                    one.own_volume /= WORLD.coil_share
        return made


# --- a helix wire and a profile swept along it ---------------------------------------------

def minus(a, b):
    return tuple(x - y for x, y in zip(a, b))


def inner(a, b):
    return sum(x * y for x, y in zip(a, b))


def outer(a, b):
    return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])


def normal_of(v):
    size = math.sqrt(inner(v, v))
    return tuple(x / size for x in v)


def xyz(p):
    return (p.x, p.y, p.z)


class Wire:
    """A helix, in cm: `pitch` along `axis` per turn, right-handed when `hand` is 1."""

    def __init__(self, origin, axis, start, pitch, turns):
        self.origin, self.axis, self.start = xyz(origin), normal_of(xyz(axis)), xyz(start)
        self.pitch, self.turns, self.hand = pitch, turns, 1

    def radial(self):
        out = minus(self.start, self.origin)
        return minus(out, tuple(a * inner(out, self.axis) for a in self.axis))

    def point(self, turn):
        out = self.radial()
        side = outer(self.axis, out)
        angle = 2 * math.pi * turn * self.hand
        rise = inner(minus(self.start, self.origin), self.axis) + self.pitch * turn
        return tuple(self.origin[i] + out[i] * math.cos(angle) + side[i] * math.sin(angle)
                     + self.axis[i] * rise for i in range(3))



def helix_of(spline):
    """The helix a spline of degree five follows, read from the place, direction, and bend at
    its first two places."""
    poles = [xyz(spline.sketch.sketchToModelSpace(p)) for p in spline.nurbs.points]

    def scaled(a, by):
        return tuple(v * by for v in a)
    speed = scaled(minus(poles[1], poles[0]), 5)
    bend, after = [scaled(tuple(a - 2 * b + c for a, b, c in
                                zip(poles[i + 2], poles[i + 1], poles[i])), 20) for i in (0, 5)]
    step = math.acos(inner(normal_of(bend), normal_of(after)))
    turning = normal_of(outer(bend, after))
    hand = 1 if inner(turning, speed) > 0 else -1
    axis = scaled(turning, hand)
    radius = math.sqrt(inner(bend, bend)) / step ** 2
    centre = tuple(p + radius * n for p, n in zip(poles[0], normal_of(bend)))
    pitch = 2 * math.pi * inner(speed, axis) / step
    wire = Wire(Point3D.create(*centre), Point3D.create(*axis), Point3D.create(*poles[0]),
                pitch, step * ((len(poles) - 1) // 5) / (2 * math.pi))
    wire.hand = hand
    return wire


class Matrix3D(Strict):
    _fields = ('cells',)

    @staticmethod
    def create():
        return Matrix3D(cells=[[float(i == j) for j in range(4)] for i in range(4)])

    def apply(self, point, shift=True):
        return tuple(sum(self.cells[i][j] * point[j] for j in range(3))
                     + (self.cells[i][3] if shift else 0) for i in range(3))


class TemporaryBRepManager(Strict):
    @staticmethod
    def get():
        return TemporaryBRepManager()

    def copy(self, source):
        WORLD.log('copyBody', source.entityToken)
        return CopiedBody()



class CopiedBody(Strict):
    """A temporary copy of a body."""
    _fields = ()


class Bodies(list):
    def item(self, index):
        return self[index]

    def add(self, temporary, base):
        assert base.editing
        made = body()
        assert isinstance(temporary, CopiedBody)
        WORLD.log('bRepBodies.add copy')
        self.append(made)
        return made


class BaseFeature(Feature):
    _fields = ('editing',)

    def startEdit(self):
        self.editing = True
        return True

    def finishEdit(self):
        self.editing = False
        return True


class BaseFeatures(Features):
    def add(self):
        WORLD.log('baseFeatures.add')
        made = BaseFeature(healthState=0, bodies=[])
        self.design.timeline.add(made)
        return made


def swept_coil(solid, profile, wire):
    """The solid a profile in a plane through the axis makes when it follows the helix: its
    volume, and whether a point is in it."""
    out = normal_of(wire.radial())
    loop = profile.profileLoops[0].profileCurves

    def meridian(point):
        away = minus(point, wire.origin)
        rise = inner(away, wire.axis)
        flat = minus(away, tuple(a * rise for a in wire.axis))
        return inner(flat, out), rise

    def placed(curve, p):
        point = xyz(curve.sketchEntity.sketch.sketchToModelSpace(p))
        assert abs(inner(minus(point, wire.origin), outer(wire.axis, out))) < 1e-7
        return meridian(point)

    first = loop[0].sketchEntity
    if first.radius is not None:
        centre = placed(loop[0], first.centerSketchPoint.geometry)
        area, radius = math.pi * first.radius ** 2, centre[0]

        def within(u, v):
            return math.hypot(u - centre[0], v - centre[1]) < first.radius
    else:
        corners = [placed(c, c.sketchEntity.startSketchPoint.geometry) for c in loop]
        sides = list(zip(corners, corners[1:] + corners[:1]))
        twice = sum(a[0] * b[1] - b[0] * a[1] for a, b in sides)
        area = abs(twice) / 2
        radius = sum((a[0] + b[0]) * (a[0] * b[1] - b[0] * a[1]) for a, b in sides) / (3 * twice)

        def within(u, v):
            found = False
            for (au, av), (bu, bv) in sides:
                if (av > v) != (bv > v) and u < au + (v - av) * (bu - au) / (bv - av):
                    found = not found
            return found

    def contains(point):
        away = minus(xyz(point), wire.origin)
        rise = inner(away, wire.axis)
        flat = minus(away, tuple(a * rise for a in wire.axis))
        u = math.sqrt(inner(flat, flat))
        angle = math.atan2(inner(flat, outer(wire.axis, out)), inner(flat, out))
        part = angle * wire.hand / (2 * math.pi) % 1.0
        return any(within(u, rise - wire.pitch * (part + k))
                   for k in range(-1, int(wire.turns) + 2) if 0 <= part + k <= wire.turns)

    solid.own_volume = area * 2 * math.pi * radius * wire.turns * WORLD.coil_share
    solid.coil = contains


def rectangle_wall(spec):
    """What a thin wall of a drawn rectangle holds (cm3), or None for another outline.
    Measured on 2707.1.38, drawn either way round: Side1 lies inside and Side2 outside, and
    the corners stay sharp."""
    curves = list(spec.profile[1])
    if len(curves) != 4 or any(c.startSketchPoint is None for c in curves):
        return None
    ends = [c.startSketchPoint.geometry for c in curves]
    across, along = sorted({round(p.x, 9) for p in ends}), sorted({round(p.y, 9) for p in ends})
    if len(across) != 2 or len(along) != 2:
        return None
    width, depth = across[1] - across[0], along[1] - along[0]
    wall = WORLD.compute(spec.wall)
    grow = {'side1': -1.0, 'side2': 1.0, 'center': 0.0}[spec.thin]
    outside, inside = (grow + 1.0) * wall, (grow - 1.0) * wall
    ring = (width + outside) * (depth + outside) - (width + inside) * (depth + inside)
    return ring * WORLD.compute(spec.extent[1].value[0].text)


class ExtrudeFeatures(Features):
    def createInput(self, profile, operation):
        return self._made(ExtrudeInput, profile=profile, operation=operation)


class RevolveFeatures(Features):
    def createInput(self, profile, axis, operation):
        return self._made(RevolveInput, profile=profile, axis=axis, operation=operation)


class CombineFeatures(Features):
    def createInput(self, target, tools):
        return self._made(CombineInput, target=target, tools=tools)


class FilletFeatures(Features):
    def createInput(self):
        spec = self._made(FilletInput)
        spec.edgeSetInputs = EdgeSets(input=spec)
        return spec


class ChamferFeatures(Features):
    def createInput2(self):
        spec = self._made(ChamferInput)
        spec.chamferEdgeSets = EdgeSets(input=spec)
        return spec


class ShellFeatures(Features):
    def createInput(self, entities, chain):
        return self._made(ShellInput, entities=entities)


class ThickenInput(Input):
    _fields = ('faces', 'thickness', 'isSymmetric', 'operation', 'isChain')


class ThickenFeatures(Features):
    def createInput(self, faces, thickness, symmetric, operation, chain):
        spec = self._made(ThickenInput, faces=faces, thickness=thickness, isSymmetric=symmetric,
                          operation=operation, isChain=chain)
        spec.take(thickness)
        return spec


class DraftFeatures(Features):
    def createInput(self, faces, plane, chain):
        return self._made(DraftInput, faces=faces, plane=plane)

    def add(self, spec):
        made = super().add(spec)
        lean = WORLD.compute(spec.values[0])
        pull = spec.plane.geometry.normal
        sign = (1 if lean > 0 else -1) * (-1 if spec.isDirectionFlipped else 1)
        made.faces = [face_of(self.design.rootComponent.bRepBodies[0],
                              (sign * pull.x, sign * pull.y, sign * pull.z))]
        return made


class HoleFeatures(Features):
    def createSimpleInput(self, diameter):
        spec = self._made(HoleInput)
        spec.take(diameter)
        return spec

    def createCounterboreInput(self, diameter, bore, depth):
        spec = self._made(HoleInput)
        spec.take(diameter, bore, depth)
        return spec

    def createCountersinkInput(self, diameter, sink, angle):
        spec = self._made(HoleInput)
        spec.take(diameter, sink, angle)
        return spec


class PatternFeatures(Features):
    def add(self, spec):
        made = super().add(spec)
        transforms = self.transforms(spec)
        source = [face for entity in spec.entities.items for face in entity.faces or []]

        def element(index, motion):
            faces = [Face(centroid=Point3D.create(*motion((f.centroid.x, f.centroid.y,
                                                           f.centroid.z))), area=f.area)
                     for f in source]
            return Element(transform=self.stated(spec, index), suppressed=False,
                           faces=FaceVector(faces), feature=made)
        made.patternElements = [element(i, t) for i, t in enumerate(transforms)]
        made.places = [composed(t, p) for entity in spec.entities.items
                       for p in repeated_places(entity) for t in transforms[1:]]
        if any(getattr(entity, 'places', None) is not None for entity in spec.entities.items):
            made.faces = Faces([f for one in made.patternElements[1:] for f in one.faces])
        seeds = [e for e in spec.entities.items if isinstance(e, Body)]
        copies = [body(t(seed.com)) for seed in seeds for t in transforms[1:]]
        self.design.rootComponent.bRepBodies.extend(copies)
        made.bodies.extend(copies)
        return made

    def stated(self, spec, index):
        """PatternElement.transform, which does not say where the copy stands."""
        return moved_by((0, 0, 0))


class RectangularFeatures(PatternFeatures):
    def createInput(self, entities, axis, quantity, distance, spacing):
        spec = self._made(RectangularInput, entities=entities, axis=axis, spacing=spacing)
        spec.quantity, spec.distance = quantity, distance
        return spec

    def transforms(self, spec):
        def steps(entity, quantity, distance, symmetric):
            if quantity is None or entity is None:
                return [(0, 0, 0)]
            count = int(round(WORLD.compute(quantity.text)))
            direction = axis_of(entity)[1]
            step = WORLD.compute(distance.text)
            places = range(count)
            if symmetric:
                places = sorted(range(-(count // 2), count // 2 + 1), key=abs)
            return [tuple(c * step * i for c in direction) for i in places]

        one = steps(spec.axis, spec.quantity, spec.distance,
                    getattr(spec, 'isSymmetricInDirectionOne', False))
        two = steps(getattr(spec, 'directionTwoEntity', None), getattr(spec, 'quantityTwo', None),
                    getattr(spec, 'distanceTwo', None),
                    getattr(spec, 'isSymmetricInDirectionTwo', False))
        return [moved_by([a[i] + b[i] for i in range(3)]) for a in one for b in two]


class CircularFeatures(PatternFeatures):
    def createInput(self, entities, axis):
        return self._made(CircularInput, entities=entities, axis=axis)

    def stated(self, spec, index):
        # The turns a real Fusion stated for four copies standing at 0, 90, 180, and 270.
        turns = (0, math.pi, -math.pi / 2, 2 * math.pi)
        return turned(*axis_of(spec.axis), turns[index % 4])

    def transforms(self, spec):
        origin, direction = axis_of(spec.axis)
        count = int(round(WORLD.compute(spec.quantity.text)))
        total = WORLD.compute(spec.totalAngle.text)
        full = abs(abs(total) - 2 * math.pi) < 1e-9
        step = total / count if full else total / max(count - 1, 1)
        return [turned(origin, direction, step * i) for i in range(count)]


class PathFeatures(PatternFeatures):
    def createInput(self, entities, path, quantity, distance, spacing):
        spec = self._made(PathInput, entities=entities, path=path, spacing=spacing)
        spec.quantity, spec.distance = quantity, distance
        return spec

    def transforms(self, spec):
        curve = spec.path[1].items[0]
        if curve.radius is not None or curve.geometry:
            return [moved_by((0, 0, 0))]  # only straight paths are modeled here
        direction = axis_of(curve)[1]
        count = int(round(WORLD.compute(spec.quantity.text)))
        step = WORLD.compute(spec.distance.text)
        if spec.spacing == 'extent':
            step /= max(count - 1, 1)
        if getattr(spec, 'isFlipDirection', False):
            step = -step
        return [moved_by([c * step * i for c in direction]) for i in range(count)]


class MirrorFeatures(Features):
    def createInput(self, entities, plane):
        return self._made(MirrorInput, entities=entities, plane=plane)

    def add(self, spec):
        made = super().add(spec)
        normal, o = spec.plane.geometry.normal, spec.plane.origin
        n = (normal.x, normal.y, normal.z)
        origin = (o.x, o.y, o.z) if isinstance(o, Point3D) else tuple(o)

        def reflect(p):
            height = sum((p[i] - origin[i]) * n[i] for i in range(3))
            return tuple(p[i] - 2 * height * n[i] for i in range(3))
        made.places = [composed(reflect, p) for entity in spec.entities.items
                       for p in repeated_places(entity)]
        for seed in [e for e in spec.entities.items if isinstance(e, Body)]:
            if getattr(spec, 'isCombine', False):
                continue
            height = sum((seed.com[i] - o[i]) * n[i] for i in range(3))
            copy = body(tuple(seed.com[i] - 2 * height * n[i] for i in range(3)))
            self.design.rootComponent.bRepBodies.append(copy)
            made.bodies.append(copy)
        return made


class MoveFeatures(Features):
    def createInput2(self, entities):
        return self._made(MoveInput, entities=entities)

    def add(self, spec):
        made = super().add(spec)
        if spec.how[0] == 'translate':
            move = moved_by([WORLD.compute(text) for text in spec.how[1:]])
        else:
            move = turned(*axis_of(spec.how[1]), WORLD.compute(spec.how[2]))
        for one in spec.entities.items:
            one.com = move(one.com)
        return made


class CopyFeatures(Features):
    def add(self, entities):
        WORLD.log(self.kind + '.add')
        return self._feature([body(one.com) for one in entities.items])


class OffsetFeatures(Features):
    def add(self, spec):
        made = super().add(spec)
        for face in spec.faces if isinstance(spec.faces, list) else spec.faces.items:
            if isinstance(face.evaluator, RoundEvaluator):
                # A positive distance is outwards from the solid: toward a hole's axis.
                sign = -1 if face.evaluator.hole else 1
                face.geometry.radius += sign * WORLD.compute(spec.distance.text)
        return made

    def createInput(self, faces, distance):
        spec = self._made(OffsetInput, faces=faces)
        spec.distance = distance
        return spec


class DeleteFeatures(Features):
    def add(self, faces):
        WORLD.log(self.kind + '.add')
        return self._feature()


class RemoveFeatures(Features):
    def add(self, one):
        WORLD.log(self.kind + '.add')
        self.design.rootComponent.bRepBodies.remove(one)
        one.isValid = False
        return self._feature()


class SplitBodyFeatures(Features):
    def createInput(self, target, tool, extend):
        return self._made(SplitInput, target=target, tool=tool)

    def add(self, spec):
        WORLD.log(self.kind + '.add')
        geometry = getattr(spec.tool, 'geometry', None)
        normal = getattr(geometry, 'normal', None)
        n = (0.0, 0.0, 1.0) if normal is None else (normal.x, normal.y, normal.z)
        spec.target.com = tuple(c * 0.1 for c in n)
        other = body(tuple(-c * 0.1 for c in n))
        other.outside = True
        return self._feature([other])


class SplitFaceFeatures(Features):
    def createInput(self, faces, tool, extend):
        return self._made(SplitInput, target=faces, tool=tool)


class LoftFeatures(Features):
    def createInput(self, operation):
        return self._made(LoftInput, operation=operation, loftSections=Sections(),
                          centerLineOrRails=Rails())


class SweepFeatures(Features):
    def createInput(self, profile, path, operation):
        return self._made(SweepInput, profile=profile, path=path, operation=operation)


class PipeFeatures(Features):
    def createInput(self, path, operation):
        return self._made(PipeInput, path=path, operation=operation)


class ScaleFeatures(Features):
    def createInput(self, entities, point, factor):
        made = self._made(ScaleInput, entities=entities, point=point, factor=factor.text)
        made.take(factor)
        return made


class ThreadFeatures(Features):
    def add(self, spec):
        made = super().add(spec)
        if not spec.isModeled:
            # A cosmetic thread changes the radius too, as measured on 2707.1.38.
            for face in spec.faces.items:
                radius = face.geometry.radius
                face.geometry.radius = WORLD.thread_radius.get(round(radius, 6), radius)
        return made

    def createThreadInfo(self, internal, profile, designation, thread_class):
        return ThreadInfoValue()

    def createInput(self, faces, info):
        return self._made(ThreadInput, faces=faces, info=info)


FEATURES = {
    'baseFeatures': ('base', BaseFeatures),
    'extrudeFeatures': ('extrude', ExtrudeFeatures),
    'revolveFeatures': ('revolve', RevolveFeatures),
    'combineFeatures': ('combine', CombineFeatures),
    'filletFeatures': ('fillet', FilletFeatures),
    'chamferFeatures': ('chamfer', ChamferFeatures),
    'shellFeatures': ('shell', ShellFeatures),
    'draftFeatures': ('draft', DraftFeatures),
    'holeFeatures': ('hole', HoleFeatures),
    'rectangularPatternFeatures': ('rectangular', RectangularFeatures),
    'circularPatternFeatures': ('circular', CircularFeatures),
    'pathPatternFeatures': ('path', PathFeatures),
    'mirrorFeatures': ('mirror', MirrorFeatures),
    'moveFeatures': ('move', MoveFeatures),
    'copyPasteBodies': ('copy', CopyFeatures),
    'offsetFacesFeatures': ('offset', OffsetFeatures),
    'deleteFaceFeatures': ('delete_face', DeleteFeatures),
    'removeFeatures': ('remove', RemoveFeatures),
    'splitBodyFeatures': ('split', SplitBodyFeatures),
    'thickenFeatures': ('thicken', ThickenFeatures),
    'splitFaceFeatures': ('split_face', SplitFaceFeatures),
    'loftFeatures': ('loft', LoftFeatures),
    'sweepFeatures': ('sweep', SweepFeatures),
    'pipeFeatures': ('pipe', PipeFeatures),
    'scaleFeatures': ('scale', ScaleFeatures),
    'threadFeatures': ('thread', ThreadFeatures),
}


class FeatureCollections(Strict):
    _fields = tuple(FEATURES)

    def createPath(self, curves, chain):
        return ('path', curves)


class Component(Strict):
    _fields = ('sketches', 'features', 'constructionPlanes', 'constructionAxes', 'bRepBodies',
               'allOccurrences', 'xYConstructionPlane', 'xZConstructionPlane',
               'yZConstructionPlane', 'xConstructionAxis', 'yConstructionAxis',
               'zConstructionAxis', 'modelParameters', 'occurrences', 'originConstructionPoint')

    def createOpenProfile(self, curves, chain):
        WORLD.log('createOpenProfile', chain)
        return ('open', curves)


class UserParameters(Strict):
    _fields = ('added',)

    def add(self, name, value, units, comment):
        WORLD.log('userParameters.add', name, value.text, units)
        # Units and constants, as a real Fusion refused them.
        if name in WORLD.refused_names:
            raise RuntimeError('3 : param name is not valid')
        self.added.append((name, value.text, units))
        WORLD.made_parameters.append(Parameter(expression=value.text))
        return WORLD.made_parameters[-1]


class UnitsManager(Strict):
    _fields = ('distanceDisplayUnits',)

    def evaluateExpression(self, expression, units):
        return WORLD.compute(expression)


class Design(Strict):
    _fields = ('designType', 'unitsManager', 'rootComponent', 'timeline', 'userParameters')

    @staticmethod
    def cast(value):
        return value

    def findEntityByToken(self, token):
        owner = token.split(' face ')[0]
        for face in WORLD.solid[0] if WORLD.solid else []:
            if face.entityToken == token:
                return [face]
        for one in self.rootComponent.bRepBodies:
            if one.entityToken == owner:
                return [face_of(one, (0, 0, 1))]
        return []


def make_design():
    design = Design(unitsManager=UnitsManager(), timeline=Timeline(entries=[]),
                    userParameters=UserParameters(added=[]))
    root = Component(bRepBodies=Bodies(), allOccurrences=[], occurrences=[],
                     modelParameters=Items(items=[]))
    root.xYConstructionPlane = plane((0, 0, 0), (1, 0, 0), (0, 1, 0), (0, 0, 1))
    # Fusion's XZ sketches run x along +X and y along -Z, with the plane's normal +Y.
    up = 1 if WORLD.flip_xz else -1
    root.xZConstructionPlane = plane((0, 0, 0), (1, 0, 0), (0, 0, up), (0, -up, 0))
    root.yZConstructionPlane = plane((0, 0, 0), (0, 1, 0), (0, 0, 1), (1, 0, 0))
    root.xConstructionAxis, root.yConstructionAxis, root.zConstructionAxis = (
        axis((1, 0, 0)), axis((0, 1, 0)), axis((0, 0, 1)))
    root.originConstructionPoint = 'origin point'
    root.sketches = Sketches(design=design)
    root.features = FeatureCollections(
        **{name: made(design=design, kind=kind) for name, (kind, made) in FEATURES.items()})
    root.constructionPlanes = ConstructionPlanes(design=design)
    root.constructionAxes = ConstructionAxes(design=design)
    design.rootComponent = root
    return design


class Documents(Strict):
    _fields = ('application',)

    def add(self, kind):
        self.application.activeProduct = make_design()
        if WORLD.solid:
            # The part the picks are on.
            self.application.activeProduct.rootComponent.bRepBodies.append(body())


class UserInterface(Strict):
    _fields = ()

    def messageBox(self, text):
        WORLD.messages.append(text)


class ImportManager(Strict):
    _fields = ('application',)

    def createSTEPImportOptions(self, path):
        return path

    def importToTarget(self, path, target):
        with open(path, encoding='utf-8') as stream:
            WORLD.log('importToTarget', stream.read())
        if WORLD.empty_import:
            return True
        import_into(self.application.activeProduct, target, [body()])
        return True


class Distance(Strict):
    _fields = ('value',)


class MeasureManager(Strict):
    _fields = ()

    def measureMinimumDistance(self, one, two):
        return Distance(value=WORLD.setback)


class Application(Strict):
    _fields = ('documents', 'userInterface', 'importManager', 'activeProduct',
               'measureManager')
    current = None

    @staticmethod
    def get():
        return Application.current


def constants(**values):
    return types.SimpleNamespace(**values)


def install():
    """Put fresh fake modules in `sys.modules`; returns the world the tests read."""
    WORLD.__init__()
    application = Application()
    application.documents = Documents(application=application)
    application.userInterface = UserInterface()
    application.measureManager = MeasureManager()
    application.importManager = ImportManager(application=application)
    Application.current = application

    core = types.ModuleType('adsk.core')
    for cls in (Application, Point3D, Vector3D, ValueInput, ObjectCollection, NurbsCurve3D):
        setattr(core, cls.__name__, cls)
    core.DocumentTypes = constants(FusionDesignDocumentType='design')

    class Extent(Strict):
        _fields = ('kind', 'value', 'offset')

    def made(kind):
        return constants(create=lambda *args: Extent(kind=kind, value=args))

    fusion = types.ModuleType('adsk.fusion')
    fusion.Design = Design
    fusion.DesignTypes = constants(ParametricDesignType='parametric',
                                   DirectDesignType='direct')
    fusion.PointContainment = constants(PointInsidePointContainment='inside',
                                        PointOutsidePointContainment='outside')
    fusion.PatternDistanceType = constants(SpacingPatternDistanceType='spacing',
                                           ExtentPatternDistanceType='extent')
    fusion.SweepOrientationTypes = constants(ParallelOrientationType='parallel')
    fusion.SweepProfileScalingOptions = constants(SweepProfileNoScalingOption='none')
    fusion.SurfaceContinuityTypes = constants(CurvatureSurfaceContinuityType='curvature')
    fusion.ChamferCornerTypes = constants(MiterChamferCornerType='miter')
    core.SurfaceTypes = constants(CylinderSurfaceType='cylinder', PlaneSurfaceType='plane',
                                  ConeSurfaceType='cone', SphereSurfaceType='sphere',
                                  TorusSurfaceType='torus')
    core.Matrix3D = Matrix3D
    fusion.TemporaryBRepManager = TemporaryBRepManager
    core.Curve3DTypes = constants(Line3DCurveType='line', Circle3DCurveType='circle')
    fusion.DistanceUnits = constants(MillimeterDistanceUnits='mm')
    fusion.CalculationAccuracy = constants(VeryHighCalculationAccuracy='very high')
    fusion.FeatureHealthStates = constants(HealthyFeatureHealthState=0)
    fusion.FeatureOperations = constants(
        NewBodyFeatureOperation='new', JoinFeatureOperation='join',
        CutFeatureOperation='cut', IntersectFeatureOperation='intersect')
    fusion.DimensionOrientations = constants(
        HorizontalDimensionOrientation='horizontal', VerticalDimensionOrientation='vertical',
        AlignedDimensionOrientation='aligned')
    fusion.ExtentDirections = constants(
        PositiveExtentDirection='positive', NegativeExtentDirection='negative')
    fusion.ThinExtrudeWallLocation = constants(Center='center', Side1='side1', Side2='side2')
    fusion.DistanceExtentDefinition = made('distance')
    fusion.ThroughAllExtentDefinition = made('through_all')
    fusion.ToEntityExtentDefinition = made('to')
    fusion.OffsetStartDefinition = made('offset_start')
    fusion.FromEntityStartDefinition = made('from_start')

    adsk = types.ModuleType('adsk')
    adsk.core, adsk.fusion = core, fusion
    sys.modules.update({'adsk': adsk, 'adsk.core': core, 'adsk.fusion': fusion})
    return WORLD
