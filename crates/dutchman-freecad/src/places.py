
# Sketches on faces, and axes on edges and round faces, of a saved design. Marked rows tie what
# they make to the model, so that it follows when an earlier step changes.
places_inner = rebuild
if 'places_axis' not in globals():
    places_axis = axis
places_wanted = None
places_made = {}
# The sketches and axes that follow the model, which each component's script adds to.
places_held = globals().get('places_held', set())
# What the document holds before this history, such as the embedded original and other
# components' bodies: no sketch here is on one of those.
places_before = set(o.Name for o in doc.Objects)

def places_flat(shape, point, normal):
    # The planar faces that lie in the plane and face along the normal.
    found = []
    for i, face in enumerate(shape.Faces):
        # The side of a tapered pad is flat without being a plane to FreeCAD.
        if face.findPlane() is not None and face.normalAt(0, 0).dot(normal) > 1 - 1e-7 \
                and abs((face.CenterOfMass - point).dot(normal)) < 1e-6:
            found.append(i)
    return found

def places_faces(body, tip, point, normal):
    # The flat faces in the plane, on the body the sketch is made in and on the others. A tool
    # body of an intersect is not one of the design's bodies.
    others = [(o, o.Tip) for o in doc.Objects if o.TypeId == 'PartDesign::Body' and o != body and o.Tip
              and o.Name not in places_before and not any(user.TypeId == 'PartDesign::Boolean' for user in o.InList)]
    return [(owner, last, i) for owner, last in ([(body, tip)] if tip else []) + others
            for i in places_flat(last.Shape, point, normal)]

def places_face(row, obj, body, tip):
    if places_tied(obj):
        return
    # A copy of a sketch that is already tied, as for another body, is tied to that one.
    first = doc.getObject(places_made.get(row['id']) or '')
    if first is not None and places_tied(first) and (first.Placement.Base - obj.Placement.Base).Length < 1e-6:
        places_bind(obj, first)
        return
    places_made[row['id']] = obj.Name
    spec = row['follow']
    frame = obj.Placement
    normal = frame.Rotation.multVec(App.Vector(0, 0, 1))
    if spec['flip']:
        normal = -normal
    point = frame.Base - normal * spec['offset']
    at = vector(spec['at'])
    probe = Part.Vertex(at - normal * (at - point).dot(normal))
    found = places_faces(body, tip, point, normal)
    near = [f for f in found if f[1].Shape.Faces[f[2]].distToShape(probe)[0] < 1e-6]
    if not near:
        # The picked point is covered by now: the only such face of this body is the one.
        near = [f for f in found if f[0] == body]
    if len(near) != 1:
        raise RuntimeError('%s: %s face of a body is where its sketch was' % (row['name'], 'more than one' if near else 'no'))
    owner, last, number = near[0]
    datum = owner.newObject('PartDesign::Plane', 'OnFace')
    datum.Label = row['name'] + ' face'
    datum.AttachmentSupport = [(last, 'Face%d' % (number + 1))]
    datum.MapMode = 'FlatFace'
    visible(datum, False)
    doc.recompute()
    # The sketch moves only along the face's normal, as SolidCraft moves it. A face that turns
    # would need another sketch frame: the square root then fails, and FreeCAD shows the error.
    start, base = App.Vector(obj.Placement.Base), App.Vector(datum.Placement.Base)
    facing = datum.Placement.Rotation.multVec(App.Vector(0, 0, 1))
    held = 'sqrt(%s - 0.999999) * 0' % ' + '.join('(%.17g) * %s.Placement.Matrix.A%d3' % (facing[i], datum.Name, i + 1)
                                                  for i in range(3))
    moved = ' + '.join('(%.17g) * (%s.Placement.Base.%s - (%.17g mm))' % (normal[i], datum.Name, k, base[i])
                       for i, k in enumerate('xyz') if abs(normal[i]) > 1e-12)
    if spec.get('bind'):
        # A distance from the face that follows the parameters is added to how far the face moved.
        try:
            text = param_text(spec['bind'])
            found = datum.evalExpression(text)
            found = float(getattr(found, 'Value', found))
            if param_close(found, spec['offset']):
                moved += ' + (%s) - (%.17g mm)' % (text, spec['offset'])
            else:
                param_note('the offset of %s stays a number: FreeCAD gets another value from its formula' % row['name'])
        except Exception as error:
            param_note('the offset of %s stays a number: %s' % (row['name'], error))
    for i, k in enumerate('xyz'):
        if abs(normal[i]) > 1e-12:
            obj.setExpression('.Placement.Base.' + k, '%.17g mm + (%.17g) * (%s) + %s * 1 mm' % (start[i], normal[i], moved, held))
    places_held.add(obj.Name)
    doc.recompute()

def places_tied(obj):
    return [path.lstrip('.') for path, _ in obj.ExpressionEngine if path.lstrip('.').startswith('Placement')]

def places_bind(obj, source):
    # Keeps a copy of a sketch, or an axis drawn in one, where it is relative to the sketch.
    delta = obj.Placement.Base - source.Placement.Base
    for i, k in enumerate('xyz'):
        if 'Placement.Base.' + k in places_tied(source):
            obj.setExpression('.Placement.Base.' + k, '%s.Placement.Base.%s + (%.17g mm)' % (source.Name, k, delta[i]))
            places_held.add(obj.Name)

def places_copies(row, objects, before, axis_sketch):
    used = [row.get('sketch'), row.get('path_sketch'), (row.get('points') or {}).get('sketch')]
    used += [section.get('sketch') for section in row.get('sections') or []]
    fresh = [o for o in doc.Objects if o.Name not in before]
    for number in used:
        source = objects.get(number)
        # A sketch that only its parameters place is left to them.
        if source is None or source.Name not in places_held or 'from' in row.get('extent', {}):
            continue
        normal = source.Placement.Rotation.multVec(App.Vector(0, 0, 1))
        for obj in fresh:
            if obj.TypeId != 'Sketcher::SketchObject' or places_tied(obj) or str(obj.MapMode) != 'Deactivated':
                continue
            turned = obj.Placement.Rotation.multVec(App.Vector(0, 0, 1))
            if (turned - normal).Length < 1e-9 and (obj.Placement.Base - source.Placement.Base).cross(normal).Length < 1e-6:
                places_bind(obj, source)
    if axis_sketch in objects:
        for obj in fresh:
            if obj.TypeId == 'PartDesign::Line':
                places_bind(obj, objects[axis_sketch])
    doc.recompute()

def places_lines(shape, kind):
    # (subshape that gives the line, point on it, unit direction, shape a pick lies on)
    lines = []
    for i, edge in enumerate(shape.Edges):
        if edge.Degenerated:
            continue
        curve = edge.Curve
        if kind == 'edge' and isinstance(curve, Part.Line):
            lines.append((('TwoPointLine', 'Edge%d' % (i + 1)), curve.Location, App.Vector(curve.Direction), edge))
        elif kind == 'edge' and isinstance(curve, Part.Circle):
            lines.append((('AxisOfCurvature', 'Edge%d' % (i + 1)), curve.Center, App.Vector(curve.Axis), edge))
    if kind == 'face':
        for face in shape.Faces:
            surface = face.Surface
            if not isinstance(surface, Part.Cylinder):
                continue
            along = App.Vector(surface.Axis).normalize()
            for i, edge in enumerate(shape.Edges):
                if any(edge.isSame(own) for own in face.Edges) and not edge.Degenerated \
                        and isinstance(edge.Curve, Part.Circle) \
                        and along.cross(App.Vector(edge.Curve.Axis)).Length < 1e-7 \
                        and (edge.Curve.Center - surface.Center).cross(along).Length < 1e-6:
                    lines.append((('AxisOfCurvature', 'Edge%d' % (i + 1)), edge.Curve.Center, along, face))
                    break
    return lines

def places_same(point, direction, other, along):
    return direction.cross(along).Length < 1e-7 and (other - point).cross(direction).Length < 1e-6

def places_find(shape, spec, origin, direction, name):
    at = Part.Vertex(vector(spec['at']))
    lines = places_lines(shape, spec['kind'])
    if spec['line']:
        want = App.Vector(direction).normalize()
        lines = [l for l in lines if places_same(vector(origin), want, l[1], l[2])]
        lines.sort(key=lambda l: l[3].distToShape(at)[0])
        return lines[0] if lines else None
    lines = [l for l in lines if l[3].distToShape(at)[0] < 1e-6]
    if not lines or any(not places_same(lines[0][1], lines[0][2], l[1], l[2]) for l in lines):
        raise RuntimeError('%s: %s %s of the body is where its axis was picked' % (name, 'more than one' if lines else 'no', spec['kind']))
    return lines[0]

def places_attach(line, spec, tip, origin, direction, name):
    found = places_find(tip.Shape, spec, origin, direction, name)
    if found is None:
        App.Console.PrintWarning(name + ': its axis stays where it was saved\n')
        return
    mode, sub = found[0]
    line.AttachmentSupport = [(tip, sub)]
    line.MapMode = mode
    doc.recompute()
    along = line.Placement.Rotation.multVec(App.Vector(0, 0, 1))
    if along.dot(vector(direction)) < 0:
        line.AttachmentOffset = App.Placement(App.Vector(), App.Rotation(App.Vector(1, 0, 0), 180))
        doc.recompute()
        along = line.Placement.Rotation.multVec(App.Vector(0, 0, 1))
    if not places_same(vector(origin), vector(direction).normalize(), line.Placement.Base, along):
        raise RuntimeError(name + ': FreeCAD puts the axis elsewhere')

def places_aim(row, objects, tip):
    # An axis picked on the model: the line, pointed so that a positive angle turns the profile
    # toward the sketch normal, as SolidCraft turns it.
    name, source = row['name'], objects[row['sketch']]
    if tip is None:
        raise RuntimeError(name + ': there is no body whose edge or face it turns about')
    found = places_find(tip.Shape, row['follow_axis'], None, None, name)
    origin, direction = found[1], App.Vector(found[2]).normalize()
    base = source.Placement.Base
    normal = source.Placement.Rotation.multVec(App.Vector(0, 0, 1))
    if abs(direction.dot(normal)) > 1e-7 or abs((origin - base).dot(normal)) > 1e-6:
        raise RuntimeError(name + ': its axis does not lie in the sketch plane')
    selection = row.get('profiles') or {'type': 'all'}
    chosen = None
    if selection['type'] == 'curves':
        chosen = set(curve for loop in selection['loops'] for curve in loop)
    elif selection['type'] == 'whole_boundaries':
        chosen = set(curve for region in selection['profiles'] for curve in region['outer'])
    sides = []
    for i, curve in enumerate(objects[('data', row['sketch'])]['sketch']['curves']):
        if (not curve.get('construction')) if chosen is None else curve['id'] in chosen:
            for point in source.Geometry[i].toShape().discretize(17):
                sides.append(direction.cross(source.Placement.multVec(point) - origin).dot(normal))
    if not sides or (min(sides) < -1e-6 and max(sides) > 1e-6):
        raise RuntimeError(name + ': its profile does not lie on one side of the axis')
    if max(sides) <= 1e-6:
        direction = -direction
    return dict(row, axis={'type': 'line', 'origin': list(origin), 'dir': list(direction)})

def axis(body, origin, direction):
    reference = places_axis(body, origin, direction)
    if places_wanted:
        spec, tip, name = places_wanted
        places_attach(reference[0], spec, tip, origin, direction, name)
    return reference

def rebuild(row, body, objects, names, tip):
    global places_wanted, places_from
    if row['type'] == 'sketch':
        result = places_inner(row, body, objects, names, tip)
        if row.get('follow'):
            places_face(row, objects[row['id']], body, tip)
        return result
    spec = row.get('follow_axis') or {}
    if (row.get('axis') or {}) == {'type': 'model'}:
        row = places_aim(row, objects, tip)
    places_wanted = (spec, tip, row['name']) if spec.get('kind') and tip else None
    extent = row.get('extent') or {}
    places_from = 'from' in extent
    source = objects.get(row.get('sketch'))
    following = source is not None and source.Name in places_held
    before = set(o.Name for o in doc.Objects)
    try:
        result = places_inner(row, body, objects, names, tip)
    finally:
        places_wanted = None
        places_from = False
    if following and 'to' in extent and getattr(result, 'Type', None) != 'UpToFace':
        # A fixed length from a sketch that moves would not stop where SolidCraft stops.
        raise RuntimeError(row['name'] + ': extruding a sketch on a face to anything but a face of its body is not supported yet')
    places_copies(row, objects, before, spec.get('sketch'))
    return result

places_from = False
if 'ends_move' in globals() and ends_move.__name__ != 'places_ends_move' \
        and not getattr(ends_move, 'param_wrapper', False):
    places_move = ends_move

    def places_ends_move(obj, offset):
        # A start offset is added to what ties the sketch to its face, not written over it. A
        # start at an object is where the object is, so the sketch is then not tied.
        tied = dict((path.lstrip('.'), value) for path, value in obj.ExpressionEngine
                    if path.lstrip('.').startswith('Placement'))
        if not tied or places_from:
            for path in tied:
                obj.setExpression('.' + path, None)
            return places_move(obj, offset)
        normal = obj.Placement.Rotation.multVec(App.Vector(0, 0, 1))
        for i, k in enumerate('xyz'):
            path = 'Placement.Base.' + k
            if path in tied:
                obj.setExpression('.' + path, '(%s) + (%.17g mm)' % (tied[path], offset * normal[i]))
        doc.recompute()

    ends_move = places_ends_move
