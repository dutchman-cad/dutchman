# Sketches of a saved design. The saved points are where SolidCraft solved the sketch, so the
# curves are built exactly from them, and a relation that FreeCAD cannot hold without changing
# that shape is left out by name.
_plain_add_constraint = add_constraint
# While set, every relation is checked as it is added, against this saved shape.
sketch_checking = None
sketch_noted = set()

def sketch_note(obj, c, why):
    # A sketch whose relations are added twice says each thing once.
    if (obj.Name, c.get('id')) in sketch_noted:
        return
    sketch_noted.add((obj.Name, c.get('id')))
    App.Console.PrintWarning('Sketch %s: the %s relation %s was left out, because %s. The saved shape is kept.\n'
                             % (obj.Label, c['type'].replace('_', ' '), c.get('id', ''), why))

def sketch_shape(obj):
    # The numbers that say where every curve of the sketch is.
    found = []
    for geom in obj.Geometry:
        if hasattr(geom, 'X'):
            values = [geom.X, geom.Y]
        elif hasattr(geom, 'MajorRadius') and not hasattr(geom, 'StartPoint'):
            values = [geom.Center.x, geom.Center.y, geom.MajorRadius, geom.MinorRadius,
                      abs(geom.XAxis.x), abs(geom.XAxis.y)]
        elif hasattr(geom, 'Radius') and not hasattr(geom, 'StartPoint'):
            values = [geom.Center.x, geom.Center.y, geom.Radius]
        else:
            first, last = geom.FirstParameter, geom.LastParameter
            values = []
            for k in range(5):
                at = geom.value(first + (last - first) * k / 4.0)
                values += [at.x, at.y]
        found.append(values)
    return found

def sketch_moved(obj, saved):
    size = max([1.0] + [abs(v) for values in saved for v in values])
    return any(abs(a - b) > 1e-9 * size + 1e-7
               for one, two in zip(sketch_shape(obj), saved) for a, b in zip(one, two))

def sketch_faults(obj):
    found = set()
    for name in ('ConflictingConstraints', 'RedundantConstraints', 'MalformedConstraints'):
        found.update((name, number) for number in getattr(obj, name, []))
    return found

def sketch_restore(obj, geometry):
    flags = [obj.getConstruction(i) for i in range(len(geometry))]
    obj.Geometry = [g.copy() for g in geometry]
    for i, flag in enumerate(flags):
        if obj.getConstruction(i) != flag:
            obj.toggleConstruction(i)

def sketch_hold(obj, c, made, driven=False):
    # Adds one FreeCAD constraint, and takes it back if the sketch cannot hold it.
    checking = sketch_checking
    geometry = [g.copy() for g in obj.Geometry] if checking is not None else None
    faults = sketch_faults(obj) if checking is not None else None
    count = obj.ConstraintCount
    why = None
    try:
        index = obj.addConstraint(made)
        if driven:
            obj.setDriving(index, False)
            # A driven dimension only reads the shape, which adding it may have moved.
            if checking is not None:
                sketch_restore(obj, geometry)
        if checking is not None:
            status = obj.solve()
            new = set(name for name, _ in sketch_faults(obj) - faults)
            if 'ConflictingConstraints' in new:
                why = 'it conflicts with other relations in FreeCAD'
            elif 'RedundantConstraints' in new:
                why = 'FreeCAD finds that other relations already hold it'
            elif new or status != 0:
                why = 'FreeCAD cannot solve the sketch with it'
            elif sketch_moved(obj, checking):
                why = 'FreeCAD would move the sketch to satisfy it'
    except Exception as error:
        why = 'FreeCAD does not accept it (%s)' % error
    if why is None:
        return True
    while obj.ConstraintCount > count:
        obj.delConstraint(obj.ConstraintCount - 1)
    if checking is not None:
        sketch_restore(obj, geometry)
        obj.solve()
    sketch_note(obj, c, why)
    return False

def add_constraint(obj, c, points):
    kind = c['type']
    driven = bool(c.get('driven')) and 'value' in c
    if kind in ('horizontal_points', 'vertical_points'):
        args = ['Horizontal' if kind == 'horizontal_points' else 'Vertical', *points[c['p']], *points[c['q']]]
    elif kind == 'arc_sweep':
        args = ['Angle', c['c'], abs(c['value'])]
    elif kind == 'fix':
        geo, pos = points[c['p']]
        at = obj.getPoint(geo, pos)
        sketch_hold(obj, c, Sketcher.Constraint('DistanceX', geo, pos, at.x))
        sketch_hold(obj, c, Sketcher.Constraint('DistanceY', geo, pos, at.y))
        return
    elif kind == 'collinear':
        sketch_hold(obj, c, Sketcher.Constraint('Parallel', c['a'], c['b']))
        sketch_hold(obj, c, Sketcher.Constraint('PointOnObject', c['a'], 1, c['b']))
        return
    else:
        # The arguments are the ones every other macro uses; they are collected, not added.
        collected = []

        class Collect:
            ConstraintCount = 0

            def addConstraint(self, made):
                collected.append(made)
                return 0

            def setDriving(self, index, value):
                pass

        try:
            _plain_add_constraint(Collect(), c, points)
        except RuntimeError:
            sketch_note(obj, c, 'FreeCAD has no matching relation')
            return
        sketch_hold(obj, c, collected[0], driven)
        return
    sketch_hold(obj, c, Sketcher.Constraint(*args), driven)

def sketch_natural_pieces(points):
    # The cubic pieces of the spline through `points` with free ends, at chord-length
    # parameters: how SolidCraft draws a spline through points.
    n = len(points)
    h = [max((b - a).Length, 1e-9) for a, b in zip(points, points[1:])]
    if n == 2:
        step = points[1] - points[0]
        return [[points[0], points[0] + step * (1 / 3.0), points[1] - step * (1 / 3.0), points[1]]], h
    diagonal = [2.0 * (h[i] + h[i+1]) for i in range(n-2)]
    rhs = [((points[i+2] - points[i+1]) * (1.0 / h[i+1]) - (points[i+1] - points[i]) * (1.0 / h[i])) * 6.0
           for i in range(n-2)]
    for i in range(1, n-2):
        factor = h[i] / diagonal[i-1]
        diagonal[i] -= factor * h[i]
        rhs[i] = rhs[i] - rhs[i-1] * factor
    second = [App.Vector() for _ in range(n)]
    for i in reversed(range(n-2)):
        second[i+1] = (rhs[i] - second[i+2] * h[i+1]) * (1.0 / diagonal[i])
    return sketch_pieces(points, second, h), h

def sketch_cyclic_pieces(points):
    # The same for a closed spline, whose last point repeats its first.
    n = len(points) - 1
    h = [(b - a).Length for a, b in zip(points, points[1:])]
    if n < 3 or (points[0] - points[n]).Length > 0 or min(h) <= 1e-9:
        raise RuntimeError('A closed spline needs three distinct points and an exact closing point')
    diagonal = [2.0 * (h[i-1] + h[i]) for i in range(n)]
    rhs = [((points[i+1] - points[i]) * (1.0 / h[i]) - (points[i] - points[(i-1) % n]) * (1.0 / h[i-1])) * 6.0
           for i in range(n)]
    corner = h[n-1]
    gamma = -diagonal[0]
    diagonal[0] -= gamma
    diagonal[n-1] -= corner * corner / gamma

    def solve(values):
        pivots = list(diagonal)
        for i in range(1, n):
            factor = h[i-1] / pivots[i-1]
            pivots[i] -= factor * h[i-1]
            values[i] = values[i] - values[i-1] * factor
        values[n-1] = values[n-1] * (1.0 / pivots[n-1])
        for i in reversed(range(n-1)):
            values[i] = (values[i] - values[i+1] * h[i]) * (1.0 / pivots[i])
        return values

    second = solve(rhs)
    correction = [App.Vector() for _ in range(n)]
    correction[0] = App.Vector(gamma, 0, 0)
    correction[n-1] = App.Vector(corner, 0, 0)
    correction = solve(correction)
    denominator = 1.0 + correction[0].x + corner * correction[n-1].x / gamma
    factor = (second[0] + second[n-1] * (corner / gamma)) * (1.0 / denominator)
    second = [value - factor * other.x for value, other in zip(second, correction)]
    return sketch_pieces(points, second + second[:1], h), h

def sketch_pieces(points, second, h):
    pieces = []
    for i, step in enumerate(h):
        a, b = points[i], points[i+1]
        chord = b - a
        first = chord - (second[i] * 2.0 + second[i+1]) * (step * step / 6.0)
        last = chord + (second[i] + second[i+1] * 2.0) * (step * step / 6.0)
        pieces.append([a, a + first * (1 / 3.0), b - last * (1 / 3.0), b])
    return pieces

def sketch_handle_pieces(points, handles, periodic):
    # A spline through points whose tangents were set with handles.
    count = len(points) - 1 if periodic else len(points)
    if len(handles) != count:
        raise RuntimeError('The tangent handles of a spline do not match its points')
    chords = [(b - a).Length for a, b in zip(points, points[1:])]
    slopes = []
    for i, handle in enumerate(handles):
        before = chords[i-1] if i > 0 else (chords[count-1] if periodic else None)
        after = chords[i] if i < len(chords) else None
        near = [c for c in (before, after) if c is not None]
        unit = max(sum(near) / len(near) / 3.0, 1e-9)
        out = handle - points[i] if periodic or i + 1 < len(points) else points[i] - handle
        slopes.append(out * (1.0 / unit))
    h = [max(c, 1e-9) for c in chords]
    pieces = []
    for i, step in enumerate(h):
        a, b = points[i], points[i+1]
        following = 0 if i + 1 == count else i + 1
        pieces.append([a, a + slopes[i] * (step / 3.0), b - slopes[following] * (step / 3.0), b])
    return pieces, h

def sketch_cubic(pieces, h, smooth):
    # The pieces as one B-spline over chord-length knots. A smooth one (C2) takes a single
    # knot at each joint, so that it is one plain curve.
    knots = [0.0]
    for step in h:
        knots.append(knots[-1] + step)
    if smooth:
        poles = [pieces[0][0], pieces[0][1]]
        for left, right, h0, h1 in zip(pieces, pieces[1:], h, h[1:]):
            if h1 >= h0:
                b, c, ratio = right[1], right[2], h0 / h1
            else:
                b, c, ratio = left[2], left[1], h1 / h0
            poles.append(b + (b - c) * ratio)
        poles += [pieces[-1][2], pieces[-1][3]]
        mults = [4] + [1] * (len(h) - 1) + [4]
    else:
        poles = [pieces[0][0]]
        for piece in pieces:
            poles += piece[1:]
        mults = [4] + [3] * (len(h) - 1) + [4]
    geom = Part.BSplineCurve()
    geom.buildFromPolesMultsKnots(poles, mults, knots, False, 3)
    return geom

def sketch_spline(curve, points):
    at = [points[p] for p in curve['pts']]
    periodic = curve.get('periodic', False)
    if not curve.get('control'):
        handles = [points[p] for p in curve.get('handles', [])]
        if handles:
            if periodic:
                sketch_cyclic_pieces(at)
            return sketch_cubic(*sketch_handle_pieces(at, handles, periodic), False)
        pieces, h = sketch_cyclic_pieces(at) if periodic else sketch_natural_pieces(at)
        return sketch_cubic(pieces, h, True)
    degree = int(curve.get('degree', 3))
    geom = Part.BSplineCurve()
    if periodic:
        # Uniform knots over the points taken round once more.
        if not 1 <= degree < len(at):
            raise RuntimeError('A closed spline needs more points than its degree')
        count = len(at) + degree
        poles = [at[i % len(at)] for i in range(count)]
        geom.buildFromPolesMultsKnots(poles, [1] * (count + degree + 1),
                                      [float(k) for k in range(count + degree + 1)], False, degree)
        return geom
    nurbs = curve.get('nurbs')
    if nurbs:
        flat = nurbs['knots']
        weights = nurbs.get('weights') or [1.0] * len(at)
        if len(flat) != len(at) + degree + 1 or len(weights) != len(at):
            raise RuntimeError('The knots of a spline do not fit its points')
        knots, mults = [], []
        for knot in flat:
            if knots and knot == knots[-1]:
                mults[-1] += 1
            else:
                knots.append(float(knot))
                mults.append(1)
        geom.buildFromPolesMultsKnots(at, mults, knots, False, degree, weights)
        return geom
    degree = max(1, min(degree, len(at) - 1))
    spans = len(at) - degree
    knots = [float(k) for k in range(spans+1)]
    mults = [degree+1] + [1]*(spans-1) + [degree+1]
    geom.buildFromPolesMultsKnots(at, mults, knots, False, degree)
    return geom

def sketch_conic(curve, points):
    # A conic arc is exactly a rational curve of degree two, whose middle weight is
    # rho / (1 - rho).
    rho = curve['rho']
    if not 0 < rho < 1:
        raise RuntimeError('A conic whose rho is not between 0 and 1 is not supported yet')
    poles = [points[curve['a']], points[curve['apex']], points[curve['b']]]
    geom = Part.BSplineCurve()
    geom.buildFromPolesMultsKnots(poles, [3, 3], [0.0, 1.0], False, 2, [1.0, rho / (1.0 - rho), 1.0])
    return geom

def sketch(row, body):
    global sketch_checking
    obj = body.newObject('Sketcher::SketchObject', 'Sketch')
    obj.Label = row['name']
    obj.Placement = plane(row['plane'])
    data = row['sketch']
    points = [App.Vector(*p['pos'], 0) for p in data['points']]
    endpoints = {0: (-1, 1)}
    shared = []
    def endpoint(point, location):
        if point in endpoints:
            shared.append((endpoints[point], location))
        else:
            endpoints[point] = location
    for i, curve in enumerate(data['curves']):
        kind = curve['type']
        if kind == 'line':
            geom = Part.LineSegment(points[curve['a']], points[curve['b']])
            endpoint(curve['a'], (i, 1))
            endpoint(curve['b'], (i, 2))
        elif kind in ('circle', 'arc'):
            center = points[curve['c']]
            if kind == 'circle':
                geom = Part.Circle(center, App.Vector(0,0,1), curve['r'])
            else:
                start, end = points[curve['a']], points[curve['b']]
                radius = (start-center).Length
                a = math.atan2(start.y-center.y, start.x-center.x)
                b = math.atan2(end.y-center.y, end.x-center.x)
                while b <= a:
                    b += 2 * math.pi
                geom = Part.ArcOfCircle(Part.Circle(center, App.Vector(0,0,1), radius), a, b)
                endpoint(curve['a'], (i, 1))
                endpoint(curve['b'], (i, 2))
            endpoint(curve['c'], (i, 3))
        elif kind == 'ellipse':
            center, major = points[curve['c']], points[curve['m']]
            delta = major-center
            minor = center + App.Vector(-delta.y, delta.x, 0).normalize() * curve['r']
            geom = Part.Ellipse(major, minor, center)
            endpoint(curve['c'], (i, 3))
        elif kind == 'spline':
            geom = sketch_spline(curve, points)
        elif kind == 'conic':
            geom = sketch_conic(curve, points)
            endpoint(curve['a'], (i, 1))
            endpoint(curve['b'], (i, 2))
        else:
            raise RuntimeError('Sketch curve is not supported: ' + kind)
        obj.addGeometry(geom, curve.get('construction', False))
    for i, point in enumerate(points):
        if i not in endpoints:
            endpoints[i] = (obj.addGeometry(Part.Point(point), True), 1)
    for first, second in shared:
        obj.addConstraint(Sketcher.Constraint('Coincident', *first, *second))
    # Joined ends can imply one another, for example the centers of the arcs of a curved
    # slot. FreeCAD fails a sketch that says a thing twice, so the second saying goes.
    while obj.ConstraintCount and obj.solve() != 0:
        repeated = getattr(obj, 'RedundantConstraints', [])
        if not repeated:
            break
        obj.delConstraint(max(repeated) - 1)
    held = obj.ConstraintCount
    saved = sketch_shape(obj)
    geometry = [g.copy() for g in obj.Geometry]
    for constraint in data['constraints']:
        add_constraint(obj, constraint, endpoints)
    # Usually FreeCAD holds every relation. When it does not, or would move the sketch to do
    # so, they are added again one at a time.
    if data['constraints'] and (obj.solve() != 0 or sketch_moved(obj, saved)):
        while obj.ConstraintCount > held:
            obj.delConstraint(obj.ConstraintCount - 1)
        sketch_restore(obj, geometry)
        obj.solve()
        sketch_checking = saved
        try:
            for constraint in data['constraints']:
                add_constraint(obj, constraint, endpoints)
        finally:
            sketch_checking = None
    doc.recompute()
    return obj
