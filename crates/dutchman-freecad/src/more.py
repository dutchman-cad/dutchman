
plain_more_rebuild = rebuild

def more_checked(obj, row):
    doc.recompute()
    if 'Invalid' in obj.State or obj.Shape.isNull() or not obj.Shape.isValid() or not obj.Shape.Solids:
        raise RuntimeError('Feature failed: ' + row['name'])

def more_done(obj, row, body, objects, names, tip):
    obj.Label = row['name']
    more_checked(obj, row)
    if tip:
        visible(tip, False)
    visible(obj, True)
    body.Tip = obj
    objects[row['id']] = obj
    names[row['name']] = obj
    return obj

def more_new(body, tip, kind, label):
    if tip:
        body.Tip = tip
    return body.newObject(kind, label)

def more_held(body, row, tip, shape, values=()):
    # A shape worked out here, kept as one step of the history.
    obj = more_new(body, tip, 'PartDesign::Feature', 'Shape')
    obj.Shape = shape
    for name, value in values:
        obj.addProperty('App::PropertyFloat', name, 'Saved')
        setattr(obj, name, value)
    return obj

def more_flat_faces(shape, point):
    probe = Part.Vertex(point)
    return [face for face in shape.Faces
            if isinstance(face.Surface, Part.Plane) and face.distToShape(probe)[0] < 1e-6]

def more_face(shape, point, row):
    faces = more_flat_faces(shape, point)
    if len(faces) != 1:
        raise RuntimeError('No single flat face at the saved point: ' + row['name'])
    return faces[0]

def more_disk(face, row):
    circles = [edge.Curve for edge in face.Edges if isinstance(edge.Curve, Part.Circle)]
    refused = 'A dome on a face that is not a full circle is not supported yet: ' + row['name']
    if len(face.Wires) != 1 or not circles or len(circles) != len(face.Edges):
        raise RuntimeError(refused)
    center, radius = circles[0].Center, circles[0].Radius
    if any((c.Center - center).Length > 1e-6 or abs(c.Radius - radius) > 1e-6 for c in circles):
        raise RuntimeError(refused)
    return center, radius

def more_dome(row, body, objects, names, tip):
    if tip is None:
        raise RuntimeError('There is no body for the dome: ' + row['name'])
    face = more_face(tip.Shape, vector(row['face']), row)
    center, radius = more_disk(face, row)
    normal = face.normalAt(0, 0)
    height = quantity(row['height'])
    if height <= 0:
        raise RuntimeError('A dome needs a height above zero: ' + row['name'])
    turn = App.Rotation(App.Vector(0, 0, 1), normal)
    if row.get('shape') == 'spherical':
        sphere = (radius * radius + height * height) / (2 * height)
        obj = more_new(body, tip, 'PartDesign::AdditiveSphere', 'Dome')
        obj.Radius = sphere
        obj.Angle1 = math.degrees(math.asin(max(-1.0, min(1.0, (sphere - height) / sphere))))
        obj.Placement = App.Placement(center - normal * (sphere - height), turn)
    else:
        # A quarter ellipse turned about the face's normal.
        out = App.Vector(1, 0, 0)
        up = App.Vector(0, 1, 0)
        meridian = body.newObject('Sketcher::SketchObject', 'DomeSection')
        meridian.Placement = App.Placement(center, App.Rotation(App.Vector(0, 0, 1), normal).multiply(
            App.Rotation(App.Vector(1, 0, 0), 90)))
        if radius >= height:
            curve = Part.ArcOfEllipse(Part.Ellipse(out * radius, up * height, App.Vector()), 0, math.pi / 2)
        else:
            curve = Part.ArcOfEllipse(Part.Ellipse(up * height, out * -radius, App.Vector()), -math.pi / 2, 0)
        meridian.addGeometry(curve, False)
        meridian.addGeometry(Part.LineSegment(up * height, App.Vector()), False)
        meridian.addGeometry(Part.LineSegment(App.Vector(), out * radius), False)
        doc.recompute()
        visible(meridian, False)
        obj = more_new(body, tip, 'PartDesign::Revolution', 'Dome')
        obj.Profile = meridian
        obj.ReferenceAxis = (meridian, ['V_Axis'])
        obj.Angle = 360
    return more_done(obj, row, body, objects, names, tip)

def more_cone(row, body, objects, names, tip):
    prefix = 'Subtractive' if row.get('operation') == 'cut' else 'Additive'
    obj = more_new(body, tip, 'PartDesign::' + prefix + 'Cone', 'Cone')
    obj.Radius1 = quantity(row['radius'])
    obj.Radius2 = quantity(row['top_radius'])
    height = quantity(row['height'])
    axis_dir = vector(row.get('axis') or [0, 0, 1]) * (-1 if height < 0 else 1)
    obj.Height = abs(height)
    obj.Placement = App.Placement(vector(row['base']), App.Rotation(App.Vector(0, 0, 1), axis_dir))
    return more_done(obj, row, body, objects, names, tip)

def more_wedge(row, body, objects, names, tip):
    prefix = 'Subtractive' if row.get('operation') == 'cut' else 'Additive'
    obj = more_new(body, tip, 'PartDesign::' + prefix + 'Wedge', 'Wedge')
    obj.Xmin, obj.Ymin, obj.Zmin = 0, 0, 0
    obj.Xmax = quantity(row['length'])
    obj.Ymax = quantity(row['width'])
    obj.Zmax = quantity(row['height'])
    obj.X2min, obj.X2max = quantity(row['top_x_min']), quantity(row['top_x_max'])
    obj.Z2min, obj.Z2max = quantity(row['top_z_min']), quantity(row['top_z_max'])
    matrix = App.Matrix()
    # The saved turn lists the image of each model axis, so they are the columns.
    for column, image in enumerate((row.get('turn') or [])[:3]):
        for line in range(3):
            setattr(matrix, 'A%d%d' % (line + 1, column + 1), image[line])
    obj.Placement = App.Placement(vector(row['corner']), App.Placement(matrix).Rotation)
    return more_done(obj, row, body, objects, names, tip)

def more_path(row, objects):
    path = objects[row['path_sketch']]
    curves = objects[('data', row['path_sketch'])]['sketch']['curves']
    indices = {c['id']: i for i, c in enumerate(c for c in curves if not c.get('construction'))}
    names = ['Edge%d' % (indices[curve] + 1) for curve in row['path']]
    edges = [path.Shape.Edges[indices[curve]] for curve in row['path']]
    chains = Part.sortEdges(edges)
    if len(chains) != 1:
        raise RuntimeError('A pipe along a broken path is not supported yet: ' + row['name'])
    return path, names, chains[0]

def more_pipe(row, body, objects, names, tip):
    path, edge_names, chain = more_path(row, objects)
    first = chain[0]
    forward = str(first.Orientation) != 'Reversed'
    at = first.FirstParameter if forward else first.LastParameter
    start = first.valueAt(at)
    direction = first.tangentAt(at) * (1 if forward else -1)
    radius = quantity(row['diameter']) / 2
    wall = quantity(row['wall']) if row.get('wall') else 0
    if radius <= 0 or wall < 0 or wall >= radius:
        raise RuntimeError('The pipe wall does not fit its diameter: ' + row['name'])
    section = body.newObject('Sketcher::SketchObject', 'PipeSection')
    # A seam that lies on the saved shape's seam upsets the comparison of the two.
    section.Placement = App.Placement(start, App.Rotation(App.Vector(0, 0, 1), direction).multiply(
        App.Rotation(App.Vector(0, 0, 1), 90)))
    for size in ([radius, radius - wall] if wall else [radius]):
        section.addGeometry(Part.Circle(App.Vector(), App.Vector(0, 0, 1), size), False)
    doc.recompute()
    visible(section, False)
    kind = 'SubtractivePipe' if row.get('operation') == 'cut' else 'AdditivePipe'
    obj = more_new(body, tip, 'PartDesign::' + kind, 'Pipe')
    obj.Profile = section
    obj.Spine = (path, edge_names)
    obj.Transition = 0
    return more_done(obj, row, body, objects, names, tip)

def more_import(row, body, objects, names, tip):
    if tip is not None:
        raise RuntimeError('An import into a body that already has one is not supported yet: ' + row['name'])
    handle, path = tempfile.mkstemp(suffix='.step')
    try:
        with os.fdopen(handle, 'w', encoding='utf-8', newline='\n') as stream:
            stream.write(imported_steps[row['id']])
        shape = Part.Shape()
        shape.read(path)
    finally:
        os.unlink(path)
    if len(shape.Solids) != 1:
        raise RuntimeError('An imported file that is not one solid is not supported yet: ' + row['name'])
    obj = more_held(body, row, tip, shape.Solids[0])
    return more_done(obj, row, body, objects, names, tip)

def more_wrapped_emboss(row, body, objects, names, tip):
    # On the outside of a cylinder, from a sketch on a plane that touches it: a distance across
    # the sketch becomes the same length of arc, so a rectangle becomes a sector of a ring.
    def refused(why):
        return RuntimeError(why + ' is not supported yet: ' + row['name'])

    probe = Part.Vertex(vector(row['face']['at']))
    faces = [f for f in tip.Shape.Faces if f.distToShape(probe)[0] < 1e-6]
    if len(faces) != 1 or not isinstance(faces[0].Surface, Part.Cylinder):
        raise refused('An emboss on a curved face other than one cylinder')
    face, surface = faces[0], faces[0].Surface
    radius, axis, center = surface.Radius, surface.Axis, surface.Center
    source = objects[row['sketch']]
    radial = source.Placement.Rotation.multVec(App.Vector(0, 0, 1))
    off = source.Placement.Base - center
    u, v = face.Surface.parameter(probe.Point)
    outward = face.normalAt(u, v)
    from_axis = probe.Point - center
    from_axis -= axis * from_axis.dot(axis)
    if abs(radial.dot(axis)) > 1e-9 or abs(off.dot(radial) - radius) > 1e-7 or outward.dot(from_axis) <= 0:
        raise refused('An emboss from a sketch that does not touch the outside of its cylinder')
    tangent = axis.cross(radial)
    deboss = bool(row.get('deboss'))
    depth = quantity(row['depth'])
    inner, outer = (radius - depth, radius) if deboss else (radius, radius + depth)
    if not (depth > 0 and inner > 0):
        raise refused('An emboss this deep')
    drawn = profile({'sketch': row['sketch'], 'profiles': row.get('profiles', {'type': 'all'}),
                     'extent': {}}, body, objects)
    shape = tip.Shape
    for wire in drawn.Shape.Wires:
        points = [vertex.Point - center for vertex in wire.Vertexes]
        across = [p.dot(tangent) for p in points]
        along = [p.dot(axis) for p in points]
        low, high, bottom, top = min(across), max(across), min(along), max(along)
        corners = all(min(abs(a - low), abs(a - high)) < 1e-7 and min(abs(z - bottom), abs(z - top)) < 1e-7
                      for a, z in zip(across, along))
        if len(wire.Edges) != 4 or not corners or any(not isinstance(e.Curve, Part.Line) for e in wire.Edges):
            raise refused('An emboss on a cylinder of anything but rectangles along its axis')
        start, sweep = low / radius, (high - low) / radius
        if not 0 < sweep < 2 * math.pi - 1e-6:
            raise refused('An emboss that goes all the way round its cylinder')
        way = radial * math.cos(start) + tangent * math.sin(start)
        at = lambda r, z: center + axis * z + way * r
        ring = [at(inner, bottom), at(outer, bottom), at(outer, top), at(inner, top)]
        section = Part.Face(Part.makePolygon(ring + ring[:1]))
        tool = section.revolve(center, radial.cross(tangent), math.degrees(sweep))
        on_face = min(tool.Faces, key=lambda f: abs(f.Area - radius * sweep * (top - bottom))
                      if isinstance(f.Surface, Part.Cylinder) and abs(f.Surface.Radius - radius) < 1e-7 else 1e99)
        if abs(on_face.common(face).Area - on_face.Area) > max(on_face.Area, 1.0) * 1e-7:
            raise refused('An emboss that reaches past its face')
        made = shape.cut(tool) if deboss else shape.fuse(tool)
        if abs(abs(made.Volume - shape.Volume) - tool.Volume) > max(tool.Volume, 1.0) * 1e-7:
            raise refused('An emboss that runs into another part of its body')
        shape = made
    shape = shape.removeSplitter()
    if len(shape.Solids) != 1:
        raise refused('An emboss that leaves anything but one solid')
    return more_done(more_held(body, row, tip, shape.Solids[0]), row, body, objects, names, tip)

def more_emboss(row, body, objects, names, tip):
    if tip is None:
        raise RuntimeError('There is no body to emboss: ' + row['name'])
    if not more_flat_faces(tip.Shape, vector(row['face']['at'])):
        return more_wrapped_emboss(row, body, objects, names, tip)
    face = more_face(tip.Shape, vector(row['face']['at']), row)
    source = objects[row['sketch']]
    normal = source.Placement.Rotation.multVec(App.Vector(0, 0, 1))
    outward = face.normalAt(0, 0)
    side = outward.dot(normal)
    if abs(abs(side) - 1) > 1e-7:
        raise RuntimeError('An emboss from a sketch not parallel to its face is not supported yet: ' + row['name'])
    offset = (face.CenterOfMass - source.Placement.Base).dot(normal)
    deboss = bool(row.get('deboss'))
    drawn = profile({'sketch': row['sketch'], 'profiles': row.get('profiles', {'type': 'all'}),
                     'extent': {'start_offset': '%.17g mm' % offset}}, body, objects)
    region = Part.makeFace(drawn.Shape.Wires, 'Part::FaceMakerBullseye')
    if drawn.Name == source.Name:
        region.translate(normal * offset)
    if abs(region.common(face).Area - region.Area) > max(region.Area, 1.0) * 1e-7:
        raise RuntimeError('An emboss that reaches past its face is not supported yet: ' + row['name'])
    extrude = {'type': 'extrude', 'id': row['id'], 'name': row['name'], 'sketch': row['sketch'],
               'profiles': row.get('profiles', {'type': 'all'}), 'operation': 'cut' if deboss else 'join',
               'extent': {'distance': row['depth'], 'start_offset': '%.17g mm' % offset,
                          'direction': 'positive' if (side > 0) != deboss else 'negative'}}
    return plain_more_rebuild(extrude, body, objects, names, tip)

def more_rib_tool(row, curves, points, normal, sign, reach):
    half = quantity(row['thickness']) / 2
    solids = []
    for curve in curves:
        a, b = points[curve['a']], points[curve['b']]
        along = (b - a)
        along.normalize()
        aside = normal.cross(along)
        aside.normalize()
        if row.get('normal'):
            # The curve is widened in its sketch and runs along the sketch's normal.
            corners = [a + aside * half, b + aside * half, b - aside * half, a - aside * half]
            sweep = normal * (sign * reach)
        else:
            # The curve is widened across its sketch and runs toward the body within it.
            corners = [p - normal * half for p in (a, b)]
            corners += [p + aside * (sign * reach) - normal * half for p in (b, a)]
            sweep = normal * (2 * half)
        wire = Part.makePolygon(corners + corners[:1])
        solids.append(Part.Face(wire).extrude(sweep))
    tool = solids[0]
    if len(solids) > 1:
        tool = tool.fuse(solids[1:]).removeSplitter()
    return tool

def more_rib(row, body, objects, names, tip):
    refused = lambda why: RuntimeError(why + ' is not supported yet: ' + row['name'])
    if tip is None:
        raise RuntimeError('There is no body for the rib: ' + row['name'])
    source = objects[row['sketch']]
    data = objects[('data', row['sketch'])]['sketch']
    place = source.Placement
    points = [place.multVec(App.Vector(*p['pos'], 0)) for p in data['points']]
    curves = [c for c in data['curves'] if c['id'] in row['curves']]
    if len(curves) != len(row['curves']) or any(c['type'] != 'line' for c in curves):
        raise refused('A rib on anything but lines')
    if len(curves) > 1 and not row.get('normal'):
        raise refused('A rib on several lines across its sketch')
    body_shape = tip.Shape
    ends = [points[c[key]] for c in curves for key in ('a', 'b')]
    if any(body_shape.distToShape(Part.Vertex(p))[0] > 1e-6 for p in ends):
        raise refused('A rib whose lines stop short of the walls')
    normal = place.Rotation.multVec(App.Vector(0, 0, 1))
    box = body_shape.BoundBox
    reach = 2 * box.DiagonalLength + 10
    found = []
    for sign in (1, -1):
        rest = more_rib_tool(row, curves, points, normal, sign, reach).cut(body_shape)
        probes = [Part.Vertex((points[c['a']] + points[c['b']]) * 0.5) for c in curves]
        pieces = [s for s in rest.Solids if any(s.distToShape(p)[0] < 1e-6 for p in probes)]
        # A piece that runs the whole reach met nothing on this side.
        bounded = all((v.Point - ends[0]).Length < reach / 2 for s in pieces for v in s.Vertexes)
        if pieces and bounded:
            found.append(pieces)
    if len(found) != 1:
        raise refused('A rib that does not close against the body on exactly one side')
    shape = body_shape.fuse(found[0]).removeSplitter()
    obj = more_held(body, row, tip, shape, [('Thickness', quantity(row['thickness']))])
    return more_done(obj, row, body, objects, names, tip)

def more_to_next(row, body, objects, names, tip):
    if tip is None:
        raise RuntimeError('There is no next face to reach: ' + row['name'])
    extent = row['extent']
    selected = profile({'sketch': row['sketch'], 'extent': {},
                        'profiles': row.get('profiles', {'type': 'all'})}, body, objects)
    cut = row.get('operation') == 'cut'
    obj = more_new(body, tip, 'PartDesign::Pocket' if cut else 'PartDesign::Pad', 'Feature')
    obj.Profile = selected
    obj.Type = 'UpToFirst'
    obj.Reversed = (extent.get('direction') == 'negative') != cut
    return more_done(obj, row, body, objects, names, tip)

more_steps = {'dome': more_dome, 'cone': more_cone, 'wedge': more_wedge, 'pipe': more_pipe,
              'import': more_import, 'emboss': more_emboss, 'rib': more_rib}

def rebuild(row, body, objects, names, tip):
    build = more_steps.get(row['type'])
    if row['type'] == 'extrude' and row.get('extent', {}).get('to_next'):
        build = more_to_next
    if build is None:
        return plain_more_rebuild(row, body, objects, names, tip)
    return build(row, body, objects, names, tip)
