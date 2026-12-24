
# Surfaces and their thickening, face edits, corner chamfers, dogbones, bosses, parting drafts,
# sheet metal, guided lofts, and tapered sweeps. Rows marked 'kinds' come here; every other row
# is rebuilt as before. Each shape is worked out from the saved numbers and kept as one step.
plain_kinds_rebuild = rebuild
# The open surfaces made so far, by body name. They are not bodies: they hold no solid.
kinds_sheets = {}

def kinds_refused(why, row):
    return RuntimeError(why + ': ' + row['name'])

def kinds_need_tip(row, tip):
    if tip is None:
        raise kinds_refused('There is no body for this step', row)
    if len(tip.Shape.Solids) != 1:
        raise kinds_refused('This step on a body of several lumps is not supported yet', row)
    return tip.Shape.Solids[0]

def kinds_need_finished(why, row):
    # What the macro cannot check by itself it builds only where the finished shape can.
    if 'original' not in globals():
        raise kinds_refused(why + ' cannot be checked without a finished shape', row)

def kinds_close(a, b):
    return abs(a - b) <= max(abs(b), 1.0) * 1e-7

def kinds_keep(row, body, objects, names, tip, shape):
    shape = shape.removeSplitter()
    if len(shape.Solids) != 1:
        raise kinds_refused('A step that leaves anything but one solid is not supported yet', row)
    obj = more_held(body, row, tip, shape.Solids[0])
    return more_done(obj, row, body, objects, names, tip)

def kinds_frame(value):
    place = plane(value)
    return place.Base, place.Rotation.multVec(App.Vector(0, 0, 1))

def kinds_straight(face, normal):
    surface = face.Surface
    if isinstance(surface, Part.Plane):
        return abs(face.normalAt(*face.Surface.parameter(face.Vertexes[0].Point)).dot(normal)) < 1e-9
    if isinstance(surface, Part.Cylinder):
        return abs(abs(surface.Axis.dot(normal)) - 1) < 1e-9
    return False

def kinds_push_face(row, solid, face, distance):
    # Moving a flat face along its normal is exact only between walls that run along it.
    normal = face.normalAt(0, 0)
    for other in solid.Faces:
        if other.isSame(face):
            continue
        if any(edge.isSame(rim) for edge in other.Edges for rim in face.Edges) and not kinds_straight(other, normal):
            raise kinds_refused('A face beside a wall that leans or curves away is not supported yet', row)
    if abs(distance) < 1e-9:
        return solid
    tool = face.extrude(normal * distance)
    shape = solid.fuse(tool) if distance > 0 else solid.cut(tool)
    if not kinds_close(shape.Volume - solid.Volume, face.Area * distance):
        raise kinds_refused('The moved face runs into another part of its body, which is not supported yet', row)
    return shape

def kinds_replace_face(row, body, objects, names, tip):
    solid = kinds_need_tip(row, tip)
    face = more_face(solid, vector(row['faces'][0]), row)
    origin, turned = kinds_frame(row['target'])
    normal = face.normalAt(0, 0)
    if abs(abs(turned.dot(normal)) - 1) > 1e-9:
        raise kinds_refused('Replacing a face with a plane turned from it is not supported yet', row)
    distance = (origin - face.CenterOfMass).dot(normal)
    return kinds_keep(row, body, objects, names, tip, kinds_push_face(row, solid, face, distance))

def kinds_transform_face(row, body, objects, names, tip):
    solid = kinds_need_tip(row, tip)
    face = more_face(solid, vector(row['face']), row)
    if 'angle' in row and quantity(row['angle']) != 0:
        raise kinds_refused('Turning a face is not supported yet', row)
    by = App.Vector(*[quantity(part) for part in row['translate']])
    normal = face.normalAt(0, 0)
    distance = by.dot(normal)
    if (by - normal * distance).Length > 1e-9:
        raise kinds_refused('Sliding a face within its plane is not supported yet', row)
    return kinds_keep(row, body, objects, names, tip, kinds_push_face(row, solid, face, distance))

def kinds_corner(row, solid, point, distances):
    # The plane through a point on each of the three edges of an outside corner.
    probe = Part.Vertex(point)
    found = [v for v in solid.Vertexes if v.distToShape(probe)[0] < 1e-6]
    if len(found) != 1:
        raise kinds_refused('No single corner at a saved point', row)
    corner = found[0].Point
    edges = [e for e in solid.Edges if any((v.Point - corner).Length < 1e-7 for v in e.Vertexes)]
    if len(edges) != 3 or any(not isinstance(e.Curve, Part.Line) for e in edges):
        raise kinds_refused('A chamfer needs a corner of three straight edges', row)
    runs = []
    for edge in edges:
        far = max((v.Point for v in edge.Vertexes), key=lambda p: (p - corner).Length)
        runs.append(far - corner)
    ordered = list(range(3))
    if max(distances) - min(distances) > 1e-9:
        # The first distance goes to the edge most along X, the second to the one of the others
        # most along Y, and the third to the last.
        left, ordered = [0, 1, 2], []
        for axis in ('x', 'y'):
            lean = lambda i: abs(getattr(runs[i], axis)) / runs[i].Length
            left.sort(key=lean, reverse=True)
            if lean(left[0]) - lean(left[1]) < 1e-6:
                raise kinds_refused('Which edge takes which distance is not clear', row)
            ordered.append(left.pop(0))
        ordered += left
    ends = []
    for edge, distance in zip(ordered, distances):
        if not 0 < distance < runs[edge].Length - 1e-7:
            raise kinds_refused('A chamfer distance does not fit its edge', row)
        ends.append(corner + runs[edge] * (distance / runs[edge].Length))
    a, b, c = ends
    sides = [(corner, a, b), (corner, b, c), (corner, c, a), (a, c, b)]
    tool = Part.Solid(Part.Shell([Part.Face(Part.makePolygon(list(s) + [s[0]])) for s in sides]))
    if tool.Volume < 0:
        tool.reverse()
    return tool

def kinds_vertex_chamfer(row, body, objects, names, tip):
    solid = kinds_need_tip(row, tip)
    first = quantity(row['distance'])
    distances = [first] + [quantity(row[key]) if key in row else first for key in ('distance2', 'distance3')]
    tools = [kinds_corner(row, solid, vector(point), distances) for point in row['vertices']]
    shape = solid
    for tool in tools:
        # Less than the whole corner is taken where it is not an outside corner of flat faces.
        cut = shape.cut(tool)
        if not kinds_close(shape.Volume - cut.Volume, tool.Volume):
            raise kinds_refused('A chamfer on an inside corner, or cuts that meet, are not supported yet', row)
        shape = cut
    return kinds_keep(row, body, objects, names, tip, shape)

def kinds_into(face, edge, along):
    # The direction from an edge into one of its faces, within that face.
    middle = (edge.Vertexes[0].Point + edge.Vertexes[-1].Point) * 0.5
    into = face.normalAt(*face.Surface.parameter(middle)).cross(along)
    into.normalize()
    step = min(edge.Length, 1.0) * 1e-3
    if face.distToShape(Part.Vertex(middle + into * step))[0] > 1e-7:
        into = -into
    return into

def kinds_relief(row, solid, edge, along, radius):
    # The bit's circle through an inside corner, its center on the corner's bisector.
    faces = [f for f in solid.Faces if any(e.isSame(edge) for e in f.Edges)]
    if len(faces) != 2 or any(not isinstance(f.Surface, Part.Plane) for f in faces):
        return None
    ends = sorted((v.Point for v in edge.Vertexes), key=lambda p: p.dot(along))
    one, two = [kinds_into(face, edge, along) for face in faces]
    middle = (ends[0] + ends[1]) * 0.5
    outward = faces[1].normalAt(*faces[1].Surface.parameter(middle))
    if one.dot(outward) <= 1e-7:
        return None
    if one.dot(two) < -1e-7:
        return None
    bisector = one + two
    bisector.normalize()
    return Part.makeCylinder(radius, (ends[1] - ends[0]).Length, ends[0] + bisector * radius, along)

def kinds_dogbone(row, body, objects, names, tip):
    solid = kinds_need_tip(row, tip)
    radius = quantity(row['diameter']) / 2
    if radius <= 0:
        raise kinds_refused('A dogbone needs a bit diameter above zero', row)
    picked = []
    for point in row.get('faces', []):
        floor = more_face(solid, vector(point), row)
        normal = floor.normalAt(0, 0)
        for edge in solid.Edges:
            if not isinstance(edge.Curve, Part.Line) or len(edge.Vertexes) != 2:
                continue
            a, b = [v.Point for v in edge.Vertexes]
            run = b - a
            if run.cross(normal).Length > 1e-9 * run.Length:
                continue
            low = a if run.dot(normal) > 0 else b
            if any((v.Point - low).Length < 1e-7 for v in floor.Vertexes):
                picked.append((edge, normal, False))
    for point in row.get('edges', []):
        probe = Part.Vertex(vector(point))
        found = [e for e in solid.Edges if isinstance(e.Curve, Part.Line) and e.distToShape(probe)[0] < 1e-6]
        if len(found) != 1:
            raise kinds_refused('No single straight edge at a saved point', row)
        along = found[0].Vertexes[-1].Point - found[0].Vertexes[0].Point
        along.normalize()
        picked.append((found[0], along, True))
    tools, seen = [], []
    for edge, along, named in picked:
        if any(edge.isSame(other) for other in seen):
            continue
        seen.append(edge)
        tool = kinds_relief(row, solid, edge, along, radius)
        if tool is not None:
            tools.append(tool)
        elif named:
            raise kinds_refused('A picked edge is not an inside corner of 90 degrees or less', row)
    if not tools:
        raise kinds_refused('No inside corner to relieve', row)
    return kinds_keep(row, body, objects, names, tip, solid.cut(tools))

def kinds_boss(row, body, objects, names, tip):
    solid = kinds_need_tip(row, tip)
    at = vector(row['position'])
    up = vector(row.get('direction', [0, 0, 1]))
    up.normalize()
    radius, height = quantity(row['diameter']) / 2, quantity(row['height'])
    face = more_face(solid, at, row)
    if face.normalAt(0, 0).dot(up) < 1 - 1e-9 or radius <= 0 or height <= 0:
        raise kinds_refused('A boss that does not stand square on its face is not supported yet', row)
    base = Part.Face(Part.Wire([Part.makeCircle(radius, at, up)]))
    if not kinds_close(base.common(face).Area, base.Area):
        raise kinds_refused('A boss that reaches past its face is not supported yet', row)
    post = Part.makeCylinder(radius, height, at, up)
    shape = solid.fuse(post)
    added = post.Volume
    if 'hole_diameter' in row:
        bore, depth = quantity(row['hole_diameter']) / 2, quantity(row['hole_depth'])
        if not (0 < bore < radius and 0 < depth <= height):
            raise kinds_refused('A boss hole wider or deeper than its post is not supported yet', row)
        hole = Part.makeCylinder(bore, depth, at + up * height, -up)
        shape = shape.cut(hole)
        added -= hole.Volume
    if not kinds_close(shape.Volume - solid.Volume, added):
        raise kinds_refused('A boss that runs into another part of its body is not supported yet', row)
    return kinds_keep(row, body, objects, names, tip, shape)

def kinds_half_space(point, normal, size):
    # Everything behind the plane through `point` that faces `normal`, within `size` of the point.
    across = normal.cross(App.Vector(1, 0, 0) if abs(normal.x) < 0.9 else App.Vector(0, 1, 0))
    across.normalize()
    other = normal.cross(across)
    corners = [point + across * (a * size) + other * (b * size) for a, b in ((1, 1), (-1, 1), (-1, -1), (1, -1))]
    return Part.Face(Part.makePolygon(corners + corners[:1])).extrude(normal * -size)

def kinds_parting_draft(row, body, objects, names, tip):
    solid = kinds_need_tip(row, tip)
    origin, turned = kinds_frame(row['plane'])
    pull = vector(row['normal'])
    pull.normalize()
    angle = math.radians(quantity(row['angle']))
    if not 0 < angle < math.radians(45) or abs(abs(turned.dot(pull)) - 1) > 1e-9:
        raise kinds_refused('This parting draft is not supported yet', row)
    refused = kinds_refused('A parting draft on anything but a convex prism along the pull is not supported yet', row)
    sides = []
    for face in solid.Faces:
        if not isinstance(face.Surface, Part.Plane):
            raise refused
        normal = face.normalAt(0, 0)
        if abs(abs(normal.dot(pull)) - 1) < 1e-9:
            continue
        point = face.Vertexes[0].Point
        if abs(normal.dot(pull)) > 1e-9 or any((v.Point - point).dot(normal) > 1e-7 for v in solid.Vertexes):
            raise refused
        sides.append((normal, point - pull * (point - origin).dot(pull)))
    heights = [(v.Point - origin).dot(pull) for v in solid.Vertexes]
    if not min(heights) < -1e-7 < 1e-7 < max(heights):
        raise kinds_refused('A parting plane that does not cross its body is not supported yet', row)
    size = 4 * solid.BoundBox.DiagonalLength + 4 * (origin - solid.BoundBox.Center).Length
    halves = []
    for way in (1, -1):
        half = solid.common(kinds_half_space(origin, pull * -way, size))
        for normal, point in sides:
            leaning = normal * math.cos(angle) + pull * (way * math.sin(angle))
            half = half.common(kinds_half_space(point, leaning, size))
        if len(half.Solids) != 1:
            raise refused
        halves.append(half.Solids[0])
    return kinds_keep(row, body, objects, names, tip, halves[0].fuse(halves[1]))

def kinds_sheet_base(row, body, objects, names, tip):
    if tip is not None:
        raise kinds_refused('A sheet added to a body that already has one is not supported yet', row)
    source = objects[row['sketch']]
    thickness = quantity(row['sheet_rule']['thickness'])
    normal = source.Placement.Rotation.multVec(App.Vector(0, 0, 1))
    drawn = profile({'sketch': row['sketch'], 'profiles': row.get('profiles', {'type': 'all'}),
                     'extent': {}}, body, objects)
    region = Part.makeFace(drawn.Shape.Wires, 'Part::FaceMakerBullseye')
    shape = region.extrude(normal * (-thickness if row.get('flip') else thickness))
    return kinds_keep(row, body, objects, names, tip, shape)

def kinds_flange(row, solid, point, thickness, radius):
    # A bend of the inside radius and a flat leg, in place of the strip of panel behind the edge.
    refused = kinds_refused('A flange on anything but a whole straight edge of a flat panel with square ends is not supported yet', row)
    probe = Part.Vertex(point)
    edges = [e for e in solid.Edges if isinstance(e.Curve, Part.Line) and e.distToShape(probe)[0] < 1e-6]
    if len(edges) != 1:
        raise refused
    edge = edges[0]
    ends = [v.Point for v in edge.Vertexes]
    along = ends[1] - ends[0]
    length = along.Length
    along.normalize()
    faces = [f for f in solid.Faces if any(e.isSame(edge) for e in f.Edges)]
    if len(faces) != 2 or any(not isinstance(f.Surface, Part.Plane) for f in faces):
        raise refused
    # The side face is as tall as the sheet is thick; the other one is the face picked.
    sides = [f for f in faces if kinds_close(f.Area, length * thickness)]
    if len(sides) != 1:
        raise refused
    panel = [f for f in faces if not f.isSame(sides[0])][0]
    rise, out = panel.normalAt(0, 0), sides[0].normalAt(0, 0)
    if abs(rise.dot(out)) > 1e-9:
        raise refused
    # The faces at both ends face away from the edge: the panel does not run on past them.
    for end, way in zip(ends, (-1, 1)):
        square = [f for f in solid.Faces if isinstance(f.Surface, Part.Plane)
                  and f.normalAt(0, 0).dot(along) * way > 1 - 1e-9
                  and f.distToShape(Part.Vertex(end))[0] < 1e-7]
        if not square:
            raise refused
    angle = math.radians(quantity(row['angle']))
    height = quantity(row['height'])
    corner = ends[0]
    if row.get('flip'):
        corner, rise = corner - rise * thickness, -rise
    if not (0 < angle < math.pi and radius > 0):
        raise kinds_refused('This flange angle or radius is not supported yet', row)
    start = (radius + thickness) * math.tan(angle / 2)
    leg = height - start
    if leg < 1e-7:
        raise kinds_refused('A flange no taller than its bend is not supported yet', row)

    def at(u, w):
        return corner + out * u + rise * w

    def arc_point(size, turn):
        return at(-start + size * math.sin(turn), radius - size * math.cos(turn))

    def arc(size, a, b):
        return Part.Arc(arc_point(size, a), arc_point(size, (a + b) / 2), arc_point(size, b)).toShape()

    run = out * math.cos(angle) + rise * math.sin(angle)
    inner, outer = arc_point(radius, angle), arc_point(radius + thickness, angle)
    outline = Part.Wire([
        arc(radius + thickness, 0, angle),
        Part.makeLine(outer, outer + run * leg),
        Part.makeLine(outer + run * leg, inner + run * leg),
        Part.makeLine(inner + run * leg, inner),
        arc(radius, angle, 0),
        Part.makeLine(arc_point(radius, 0), arc_point(radius + thickness, 0))])
    flange = Part.Face(outline).extrude(along * length)
    strip = Part.Face(Part.makePolygon(
        [at(-start, 0), at(0, 0), at(0, -thickness), at(-start, -thickness), at(-start, 0)])).extrude(along * length)
    if not kinds_close(solid.common(strip).Volume, start * thickness * length):
        raise refused
    shape = solid.cut(strip).fuse(flange)
    if not kinds_close(shape.Volume, solid.Volume - strip.Volume + flange.Volume):
        raise kinds_refused('A flange that runs into the rest of the sheet is not supported yet', row)
    return shape.removeSplitter()

def kinds_sheet_flange(row, body, objects, names, tip):
    solid = kinds_need_tip(row, tip)
    thickness = quantity(row['sheet_rule']['thickness'])
    radius = quantity(row['radius'] if 'radius' in row else row['sheet_rule']['bend_radius'])
    shape = solid
    for point in row['edges']:
        shape = kinds_flange(row, shape, vector(point), thickness, radius)
        if len(shape.Solids) != 1:
            raise kinds_refused('A flange that leaves anything but one solid is not supported yet', row)
        shape = shape.Solids[0]
    return kinds_keep(row, body, objects, names, tip, shape)

def kinds_line(row, objects, sketch_id, curve_id):
    data = objects[('data', sketch_id)]['sketch']
    found = [c for c in data['curves'] if c['id'] == curve_id]
    if len(found) != 1 or found[0]['type'] != 'line':
        raise kinds_refused('A guide that is not one straight line is not supported yet', row)
    place = objects[sketch_id].Placement
    return [place.multVec(App.Vector(*data['points'][found[0][key]]['pos'], 0)) for key in ('a', 'b')]

def kinds_guided_loft(row, body, objects, names, tip):
    # Guides that already lie on the plain loft between two sections leave it as it is.
    kinds_need_finished('A guided loft', row)
    plain = dict((key, value) for key, value in row.items() if key not in ('guides', 'kinds'))
    made = plain_kinds_rebuild(plain, body, objects, names, tip)
    faces = made.AddSubShape.Faces
    sections = [objects[s['sketch']] for s in row['sections']]
    planes = [(s.Placement.Base, s.Placement.Rotation.multVec(App.Vector(0, 0, 1))) for s in sections]
    centers = [Part.Face(s.Shape.Wires[0]).CenterOfMass for s in sections]
    for guide in row['guides']:
        ends = kinds_line(row, objects, guide['sketch'], guide['curve'])
        if guide['role'] == 'centerline':
            straight = min(max((a - b).Length for a, b in zip(ends, order)) for order in (centers, centers[::-1]))
            if straight > 1e-6:
                raise kinds_refused('A centerline that does not join the sections\' centers is not supported yet', row)
            continue
        on = [[abs((end - at).dot(normal)) < 1e-6 for at, normal in planes] for end in ends]
        if not (on[0][0] and on[1][1] or on[0][1] and on[1][0]):
            raise kinds_refused('A rail that does not run from section to section is not supported yet', row)
        for i in range(9):
            probe = Part.Vertex(ends[0] + (ends[1] - ends[0]) * (i / 8))
            gap = min(face.distToShape(probe)[0] for face in faces)
            if gap > 1e-6:
                raise kinds_refused('A rail that bends the loft (by %.3g mm) is not supported yet' % gap, row)
    return made

def kinds_tapered_sweep(row, body, objects, names, tip):
    # A section grown evenly along a straight path, about the point where the path starts.
    selected = profile(row, body, objects)
    start, end = kinds_line(row, objects, row['path_sketch'], row['path'][0])
    normal = selected.Placement.Rotation.multVec(App.Vector(0, 0, 1))
    base = selected.Placement.Base
    if abs((end - base).dot(normal)) < abs((start - base).dot(normal)):
        start, end = end, start
    run = end - start
    length = run.Length
    if abs((start - base).dot(normal)) > 1e-6 or length < 1e-6 or abs(run.dot(normal)) < length * (1 - 1e-9):
        raise kinds_refused('A tapered sweep must run square to its profile, from the profile', row)
    up = run * (1 / length)
    wires = selected.Shape.Wires
    if len(wires) != 1 or not wires[0].isClosed():
        raise kinds_refused('A tapered sweep of anything but one closed outline is not supported yet', row)
    wire = wires[0]
    curves = [edge.Curve for edge in wire.Edges]
    round_one = len(curves) == 1 and isinstance(curves[0], Part.Circle)
    if not round_one and any(not isinstance(c, (Part.Line, Part.LineSegment)) for c in curves):
        raise kinds_refused('A tapered sweep of this outline is not supported yet', row)
    center = curves[0].Center if round_one else Part.Face(wire).CenterOfMass
    if (center - start).Length > 1e-6:
        raise kinds_refused('A tapered sweep of an outline away from its path is not supported yet', row)
    if 'guides' in row:
        if not round_one:
            raise kinds_refused('A rail on anything but a circle is not supported yet', row)
        kinds_need_finished('A sweep with a rail', row)
        guide = row['guides'][0]
        ends = kinds_line(row, objects, guide['sketch'], guide['curve'])
        ends.sort(key=lambda p: (p - start).dot(up))
        radial = [p - start - up * (p - start).dot(up) for p in ends]
        stations = [(p - start).dot(up) for p in ends]
        if (abs(stations[0]) > 1e-6 or abs(stations[1] - length) > 1e-6
                or abs(radial[0].Length - curves[0].Radius) > 1e-6 or radial[1].Length < 1e-6
                or radial[0].cross(radial[1]).Length > 1e-6 or radial[0].dot(radial[1]) <= 0):
            raise kinds_refused('A rail other than a straight line beside the whole path is not supported yet', row)
        factor = radial[1].Length / radial[0].Length
    else:
        factor = quantity(row['scale'])
    if not factor > 0:
        raise kinds_refused('A sweep scaled to nothing is not supported yet', row)
    if round_one:
        near = curves[0].Radius
        if abs(factor - 1) < 1e-9:
            shape = Part.makeCylinder(near, length, start, up)
        else:
            shape = Part.makeCone(near, near * factor, length, start, up)
    else:
        far = wire.copy()
        far.scale(factor, start)
        far.translate(run)
        shape = Part.makeLoft([wire, far], True, True)
    operation = row.get('operation', 'join')
    if tip is not None and operation != 'new_body':
        shape = tip.Shape.cut(shape) if operation == 'cut' else tip.Shape.fuse(shape)
    elif operation == 'cut':
        raise kinds_refused('There is no body to cut', row)
    return kinds_keep(row, body, objects, names, tip, shape)

def kinds_surface_extrude(row, body, objects, names, tip):
    data = objects[('data', row['sketch'])]
    place = plane(data['plane'])
    points = [place.multVec(App.Vector(*p['pos'], 0)) for p in data['sketch']['points']]
    curves = [c for c in data['sketch']['curves'] if c['id'] in row['curves']]
    if len(curves) != len(row['curves']) or any(c['type'] != 'line' for c in curves):
        raise kinds_refused('A surface from anything but lines is not supported yet', row)
    chains = Part.sortEdges([Part.makeLine(points[c['a']], points[c['b']]) for c in curves])
    if len(chains) != 1:
        raise kinds_refused('A surface from separate lines is not supported yet', row)
    extent = row['extent']
    normal = place.Rotation.multVec(App.Vector(0, 0, 1))
    distance = quantity(extent['distance'])
    direction = extent.get('direction', 'positive')
    if direction == 'symmetric':
        side = distance / 2 if extent.get('convention') == 'total_distance' else distance
        low, high = -side, side
    else:
        way = -1 if direction == 'negative' else 1
        other = quantity(extent['distance2']) if 'distance2' in extent else 0
        low, high = sorted((way * distance, -way * other))
    offset = quantity(extent.get('start_offset', '0 mm'))
    if high - low < 1e-9:
        raise kinds_refused('A surface of no height is not supported yet', row)
    wire = Part.Wire(chains[0])
    wire.translate(normal * (low + offset))
    shape = wire.extrude(normal * (high - low))
    obj = doc.addObject('Part::Feature', 'Surface')
    obj.Label = row['name']
    attach(obj)
    obj.Shape = shape
    # SolidCraft's front side of a wall: the line's direction turned into the extrude's.
    front = None
    if len(curves) == 1:
        front = (points[curves[0]['b']] - points[curves[0]['a']]).cross(normal * (-1 if direction == 'negative' else 1))
        front.normalize()
    kinds_sheets[(row.get('body_names') or [row['name']])[0]] = (obj, front)
    return tip

def kinds_thicken(row, body, objects, names, tip):
    if tip is not None:
        raise kinds_refused('Thickening into a body that already has a solid is not supported yet', row)
    found = kinds_sheets.get(row['bodies'][0])
    if found is None or found[1] is None or len(found[0].Shape.Faces) != 1:
        raise kinds_refused('Thickening anything but one flat surface from a line is not supported yet', row)
    obj, front = found
    face = obj.Shape.Faces[0]
    thickness = quantity(row['thickness'])
    if thickness == 0:
        raise kinds_refused('A thickness of zero is not supported yet', row)
    if row.get('symmetric'):
        face = face.copy()
        face.translate(front * (-thickness / 2))
    else:
        kinds_need_finished('Which side a surface is thickened to', row)
    return kinds_keep(row, body, objects, names, tip, face.extrude(front * thickness))

def kinds_delete_face(row, body, objects, names, tip):
    solid = kinds_need_tip(row, tip)
    faces = []
    for point in row['faces']:
        probe = Part.Vertex(vector(point))
        found = [f for f in solid.Faces if f.distToShape(probe)[0] < 1e-6]
        if len(found) != 1:
            raise kinds_refused('No single face at a saved point', row)
        faces.append(found[0])
    # FreeCAD extends the faces around the deleted ones until they close, or gives back nothing new.
    shape = solid.defeaturing(faces)
    if not shape.isValid() or len(shape.Solids) != 1 or len(shape.Faces) >= len(solid.Faces):
        raise kinds_refused('The faces around the deleted ones do not close the gap', row)
    return kinds_keep(row, body, objects, names, tip, shape)

def kinds_split_face(row, body, objects, names, tip):
    solid = kinds_need_tip(row, tip)
    origin, normal = kinds_frame(row['plane'])
    size = 4 * solid.BoundBox.DiagonalLength + 10
    middle = solid.BoundBox.Center - normal * (solid.BoundBox.Center - origin).dot(normal)
    half = kinds_half_space(middle, normal, size)
    sheet = min(half.Faces, key=lambda f: (f.CenterOfMass - middle).Length)
    cuts = []
    for point in row['faces']:
        edges = more_face(solid, vector(point), row).section(sheet).Edges
        if not edges:
            raise kinds_refused('The splitting plane misses a picked face', row)
        cuts += edges
    pieces = solid.generalFuse(cuts)[0].Solids
    if len(pieces) != 1 or len(pieces[0].Faces) <= len(solid.Faces) or not kinds_close(pieces[0].Volume, solid.Volume):
        raise kinds_refused('The face did not split in two', row)
    # Kept as it is: cleaning the shape would join the two halves again.
    obj = more_held(body, row, tip, pieces[0])
    return more_done(obj, row, body, objects, names, tip)

def kinds_two_sided_revolve(row, body, objects, names, tip):
    source = objects[row['sketch']]
    drawn = profile({'sketch': row['sketch'], 'profiles': row.get('profiles', {'type': 'all'}),
                     'extent': {}}, body, objects)
    region = Part.makeFace(drawn.Shape.Wires, 'Part::FaceMakerBullseye')
    letter = row['axis']['axis']
    way = App.Vector(*[1 if name == letter else 0 for name in 'XYZ'])
    origin = App.Vector()
    normal = source.Placement.Rotation.multVec(App.Vector(0, 0, 1))
    # A positive angle turns the profile toward its sketch's normal.
    toward = way.cross(region.CenterOfMass - origin).dot(normal)
    if abs(toward) < 1e-9:
        raise kinds_refused('Which way this revolve turns is not clear', row)
    if toward < 0:
        way = -way
    first, second = quantity(row['angle']), quantity(row['angle2'])
    if not (first > 0 and second > 0 and first + second <= 360):
        raise kinds_refused('A two sided revolve of these angles is not supported yet', row)
    region.rotate(origin, way, -second)
    shape = region.revolve(origin, way, first + second)
    operation = row.get('operation', 'join')
    if tip is not None:
        shape = tip.Shape.cut(shape) if operation == 'cut' else tip.Shape.fuse(shape)
    elif operation == 'cut':
        raise kinds_refused('There is no body to cut', row)
    return kinds_keep(row, body, objects, names, tip, shape)

def kinds_section(row):
    # A library profile, about the origin of the plane across the member.
    profile = row['profile']['profile']
    size = lambda key, default=None: quantity(profile[key]) if key in profile else default
    flat = lambda wire: Part.Face(wire)
    ring = lambda radius: Part.Wire([Part.makeCircle(radius)])
    kind = profile['kind']
    if kind in ('round_bar', 'round_tube'):
        radius = size('diameter') / 2
        if kind == 'round_bar':
            return flat(ring(radius))
        wall = size('wall')
        if not 0 < wall < radius:
            raise kinds_refused('A tube wall that does not fit its diameter is not supported yet', row)
        return flat(ring(radius)).cut(flat(ring(radius - wall))).Faces[0]
    width, height = size('width'), size('height')

    def rounded(width, height, radius):
        if not 0 <= radius <= min(width, height) / 2:
            raise kinds_refused('A corner radius that does not fit its profile is not supported yet', row)
        x, y = width / 2, height / 2
        corners = [App.Vector(x, -y), App.Vector(x, y), App.Vector(-x, y), App.Vector(-x, -y)]
        if radius == 0:
            return flat(Part.makePolygon(corners + corners[:1]))
        face = flat(Part.makePolygon(corners + corners[:1]))
        solid = face.extrude(App.Vector(0, 0, 1))
        upright = [e for e in solid.Edges if abs(e.tangentAt(e.FirstParameter).z) > 0.5]
        solid = solid.makeFillet(radius, upright)
        return min(solid.Faces, key=lambda f: f.CenterOfMass.z)

    if kind == 'bar':
        return rounded(width, height, size('corner_radius', 0.0))
    wall = size('wall')
    if not 0 < wall < min(width, height) / 2:
        raise kinds_refused('A tube wall that does not fit its sides is not supported yet', row)
    outer = size('outer_radius', min(2 * wall, min(width, height) / 2))
    inner = size('inner_radius', outer - wall if outer - wall >= 0.01 else 0.0)
    return rounded(width, height, outer).cut(rounded(width - 2 * wall, height - 2 * wall, inner)).Faces[0]

def kinds_member(row, objects, line):
    points = kinds_line(row, objects, row['path_sketch'], line)
    start, end = points
    way = end - start
    length = way.Length
    way.normalize()
    # A profile's height stands as near upright as the line allows.
    if abs(way.z) < 1 - 1e-6:
        upright = App.Vector(0, 0, 1) - way * way.z
        upright.normalize()
    else:
        size = row['profile']['profile']
        if size['kind'] in ('bar', 'rect_tube') and quantity(size['width']) != quantity(size['height']):
            raise kinds_refused('How the profile of an upright member is turned is not supported yet', row)
        upright = way.cross(App.Vector(1, 0, 0))
    across = upright.cross(way)
    face = kinds_section(row)
    face.Placement = App.Placement(start, App.Rotation(across, upright, way, 'ZXY'))
    return face.extrude(way * length)

def kinds_member_ends(row, objects):
    ends = [kinds_line(row, objects, row['path_sketch'], line) for line in row['lines']]
    for i, (a, b) in enumerate(ends):
        for other in ends[i + 1:]:
            if any((p - q).Length < 1e-6 for p in (a, b) for q in other):
                raise kinds_refused('Frame members that meet at a corner are not supported yet', row)

def kinds_frame_member(row, body, objects, names, tip):
    kinds_member_ends(row, objects)
    if len(row['lines']) != 1 or tip is not None:
        raise kinds_refused('Several frame members in one body are not supported yet', row)
    return kinds_keep(row, body, objects, names, tip, kinds_member(row, objects, row['lines'][0]))

def kinds_styled_fillet(row, body, objects, names, tip):
    solid = kinds_need_tip(row, tip)
    style = row['style']
    shape = solid
    for point in row['edges']:
        probe = Part.Vertex(vector(point))
        found = [e for e in shape.Edges if isinstance(e.Curve, Part.Line) and e.distToShape(probe)[0] < 1e-6]
        if len(found) != 1:
            raise kinds_refused('No single straight edge at a saved point', row)
        edge = found[0]
        faces = shape.ancestorsOfType(edge, Part.Face)
        if len(faces) != 2 or any(not isinstance(f.Surface, Part.Plane) for f in faces):
            raise kinds_refused('This fillet style between anything but two flat faces is not supported yet', row)
        ends = [v.Point for v in edge.Vertexes]
        along = ends[1] - ends[0]
        length = along.Length
        along.normalize()
        normals = [f.normalAt(0, 0) for f in faces]
        angle = normals[0].getAngle(normals[1])
        if style['type'] == 'chord':
            shape = shape.makeFillet(quantity(row['radius']) / (2 * math.sin(angle / 2)), [edge])
        else:
            shape = kinds_two_distance(row, shape, ends[0], along, length, faces, angle)
        if len(shape.Solids) != 1:
            raise kinds_refused('A fillet that leaves anything but one solid is not supported yet', row)
        shape = shape.Solids[0]
    return kinds_keep(row, body, objects, names, tip, shape)

def kinds_two_distance(row, solid, start, along, length, faces, angle):
    # Between square faces the round is a quarter of an ellipse that reaches each distance.
    if abs(angle - math.pi / 2) > 1e-9:
        raise kinds_refused('A two distance fillet on faces that are not square is not supported yet', row)
    inward = []
    for face in faces:
        way = face.CenterOfMass - start
        way -= along * way.dot(along)
        side = face.normalAt(0, 0).cross(along)
        side.normalize()
        inward.append(side if side.dot(way) > 0 else -side)
    first, second = quantity(row['radius']), quantity(row['style']['distance2'])
    kinds_need_finished('Which face takes which fillet distance', row)
    fits = []
    for a, b in ((first, second), (second, first)):
        one, two = start + inward[0] * a, start + inward[1] * b
        middle = start + inward[0] * a + inward[1] * b
        turn = math.sqrt(0.5)
        bulge = middle - inward[0] * (a * turn) - inward[1] * (b * turn)
        if a >= b:
            oval = Part.Ellipse(middle + inward[0] * a, middle + inward[1] * b, middle)
        else:
            oval = Part.Ellipse(middle + inward[1] * b, middle + inward[0] * a, middle)
        lo, hi = sorted([oval.parameter(one), oval.parameter(two)])
        if hi - lo > math.pi:
            lo, hi = hi, lo + 2 * math.pi
        arc = oval.toShape(lo, hi)
        wire = Part.Wire(Part.__sortEdges__([Part.makeLine(start, one), arc, Part.makeLine(two, start)]))
        tool = Part.Face(wire).extrude(along * length)
        cut = solid.cut(tool)
        skin = Part.makeCompound(original.Shape.Faces)
        if (kinds_close(solid.Volume - cut.Volume, a * b * (1 - math.pi / 4) * length)
                and skin.distToShape(Part.Vertex(bulge + along * (length / 2)))[0] < 1e-6):
            fits.append(cut)
        if first == second:
            break
    if len(fits) != 1:
        raise kinds_refused('Which face takes which fillet distance is not shown by the finished shape', row)
    return fits[0]

kinds_steps = {'surface_extrude': kinds_surface_extrude, 'thicken': kinds_thicken,
               'replace_face': kinds_replace_face, 'transform_face': kinds_transform_face,
               'vertex_chamfer': kinds_vertex_chamfer, 'dogbone': kinds_dogbone, 'boss': kinds_boss,
               'parting_draft': kinds_parting_draft, 'sheet_base': kinds_sheet_base,
               'sheet_flange': kinds_sheet_flange, 'loft': kinds_guided_loft,
               'sweep': kinds_tapered_sweep, 'delete_face': kinds_delete_face,
               'split_face': kinds_split_face, 'two_sided_revolve': kinds_two_sided_revolve,
               'frame_member': kinds_frame_member, 'styled_fillet': kinds_styled_fillet}

def rebuild(row, body, objects, names, tip):
    if not row.get('kinds'):
        return plain_kinds_rebuild(row, body, objects, names, tip)
    return kinds_steps[row['type']](row, body, objects, names, tip)

kinds_plain_compare = compare_original

def compare_original(rebuilt, original):
    # A finished shape with open surfaces in it: the solids are compared as before, and the
    # surfaces by their area and by lying on the finished shape.
    if not kinds_sheets:
        return kinds_plain_compare(rebuilt, original)
    loose = sum(f.Area for f in original.Faces) - sum(f.Area for s in original.Solids for f in s.Faces)
    made = [obj.Shape for obj, _ in kinds_sheets.values()]
    if abs(sum(shape.Area for shape in made) - loose) > max(loose, 1.0) * 1e-7:
        raise RuntimeError('The open surfaces differ from the finished shape')
    skin = Part.makeCompound(original.Faces)
    for shape in made:
        points = [v.Point for v in shape.Vertexes] + [f.CenterOfMass for f in shape.Faces]
        if any(skin.distToShape(Part.Vertex(p))[0] > 1e-6 for p in points):
            raise RuntimeError('The open surfaces differ from the finished shape')
    return kinds_plain_compare(rebuilt, Part.makeCompound(original.Solids))
