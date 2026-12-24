
# Steps on picked faces: shell, draft, and offset face, and the check a hole needs after them.

# How near (mm) a saved point must be to a face to pick it.
ON_FACE = 1e-3

def picked_faces(shape, points):
    names = []
    for point in points:
        vertex = Part.Vertex(vector(point))
        found = [i for i, face in enumerate(shape.Faces) if face.distToShape(vertex)[0] <= ON_FACE]
        if len(found) != 1:
            raise RuntimeError('%d faces lie at the saved point %s, not one' % (len(found), list(point)))
        name = 'Face%d' % (found[0] + 1)
        if name not in names:
            names.append(name)
    if not names:
        raise RuntimeError('No face is picked')
    return names

def shell_step(row, body, tip):
    if not row['faces']:
        return closed_shell(row, body, tip)
    names = picked_faces(tip.Shape, row['faces'])
    if len(names) == len(tip.Shape.Faces):
        raise RuntimeError('A shell that removes every face leaves no walls')
    body.Tip = tip
    obj = body.newObject('PartDesign::Thickness', 'Shell')
    obj.Base = (tip, names)
    obj.Value = quantity(row['thickness'])
    obj.Mode = 'Skin'
    # Walls meet in sharp corners, as they do in the source.
    obj.Join = 'Intersection'
    obj.Reversed = row.get('direction', 'inside') != 'outside'
    doc.recompute()
    # A wall thicker than the part can leave it whole without any sign of failure.
    if obj.Reversed and not obj.Shape.isNull() and obj.Shape.Volume > tip.Shape.Volume * (1 - 1e-9):
        raise RuntimeError('This thickness leaves no hollow: ' + row['name'])
    return obj

def draft_step(row, body, tip):
    angle = quantity(row['angle'])
    if abs(angle) >= 89.99:
        raise RuntimeError('A draft of 90 degrees or more is not supported yet')
    names = picked_faces(tip.Shape, row['faces'])
    neutral = plane(row['neutral'])
    pull = vector(row['pull']).normalize()
    if neutral.Rotation.multVec(App.Vector(0, 0, 1)).cross(pull).Length > 1e-9:
        raise RuntimeError('A pull direction off the neutral plane normal is not supported yet')
    # A positive angle leans the faces in going along this plane's normal.
    datum = body.newObject('PartDesign::Plane', 'NeutralPlane')
    datum.MapMode = 'Deactivated'
    datum.Placement = App.Placement(neutral.Base, App.Rotation(App.Vector(0, 0, 1), pull))
    doc.recompute()
    visible(datum, False)
    body.Tip = tip
    obj = body.newObject('PartDesign::Draft', 'Draft')
    obj.Base = (tip, names)
    obj.NeutralPlane = (datum, [''])
    obj.Angle = angle
    return obj

def straight_along(face, normal):
    surface = face.Surface
    if isinstance(surface, Part.Plane):
        return abs(surface.Axis.dot(normal)) < 1e-7
    if isinstance(surface, Part.Cylinder):
        return surface.Axis.cross(normal).Length < 1e-7
    return False

def offset_face_step(row, body, tip):
    distance = quantity(row['distance'])
    if len(row['faces']) != 1:
        raise RuntimeError('Offsetting several faces at once is not supported yet')
    name = picked_faces(tip.Shape, row['faces'])[0]
    if distance == 0:
        return None
    face = tip.Shape.Faces[int(name[4:]) - 1]
    if not isinstance(face.Surface, Part.Plane):
        raise RuntimeError('Offsetting a curved face is not supported yet')
    normal = face.normalAt(0, 0)
    for edge in face.Edges:
        for other in tip.Shape.ancestorsOfType(edge, Part.Face):
            if not other.isSame(face) and not straight_along(other, normal):
                raise RuntimeError('Offsetting a face whose neighbors slant or curve away from it is not supported yet')
    # With every neighbor straight along the normal, moving the face is a pad or a pocket of it.
    body.Tip = tip
    obj = body.newObject('PartDesign::Pad' if distance > 0 else 'PartDesign::Pocket', 'OffsetFace')
    obj.Profile = (tip, [name])
    obj.Length = abs(distance)
    obj.Refine = True
    doc.recompute()
    change, expected = obj.Shape.Volume - tip.Shape.Volume, face.Area * distance
    if abs(change - expected) > max(abs(expected), 1.0) * 1e-6:
        raise RuntimeError('Offsetting this face changes more than the material behind it, which is not supported yet')
    return obj

def check_open_start(row, tip, objects):
    # A hole placed after faces moved must still start on the part, with nothing over it.
    source = objects[row['points']['sketch']]
    points = objects[('data', row['points']['sketch'])]['sketch']['points']
    outward = -vector(row['direction']).normalize()
    size = tip.Shape.BoundBox.DiagonalLength
    for point in points:
        if point['id'] not in row['points']['ids']:
            continue
        start = source.Placement.multVec(App.Vector(*point['pos'], 0))
        if ('depth' in row or 'ends' in row) and tip.Shape.distToShape(Part.Vertex(start))[0] > ON_FACE:
            raise RuntimeError('The hole does not start on a face: ' + row['name'])
        reach = (start - tip.Shape.BoundBox.Center).Length + size
        above = Part.makeCylinder(quantity(row['diameter']) / 2, reach, start, outward)
        if above.common(tip.Shape).Volume > 1e-6:
            raise RuntimeError('There is material over the start of the hole: ' + row['name'])

FACE_STEPS = {'shell': shell_step, 'draft': draft_step, 'offset_face': offset_face_step}
rebuild_without_faces = rebuild

def rebuild(row, body, objects, names, tip):
    if row.get('open_start'):
        check_open_start(row, tip, objects)
    step = FACE_STEPS.get(row['type'])
    if step is None:
        return rebuild_without_faces(row, body, objects, names, tip)
    if tip is None:
        raise RuntimeError('No solid comes before: ' + row['name'])
    obj = step(row, body, tip)
    if obj is None:
        return tip
    obj.Label = row['name']
    doc.recompute()
    if 'Invalid' in obj.State or obj.Shape.isNull() or not obj.Shape.isValid() or len(obj.Shape.Solids) != 1:
        raise RuntimeError('Feature failed: ' + row['name'])
    visible(tip, False)
    visible(obj, True)
    body.Tip = obj
    objects[row['id']] = obj
    names[row['name']] = obj
    return obj

def rebuild_faces_in_bodies(row, states, sketch_rows):
    # The one body that has a face at every picked point takes the step.
    owners = []
    if row['type'] == 'shell' and not row['faces']:
        # A closed shell picks no face, so the body it names takes it.
        owners = [s for s in states if len(states) == 1 or s['body'].Label == row.get('body')]
    for state in states if row.get('faces') else []:
        try:
            picked_faces(state['tip'].Shape, row['faces'])
        except RuntimeError:
            continue
        owners.append(state)
    if len(owners) != 1:
        raise RuntimeError('%d bodies have the picked faces, not one: %s' % (len(owners), row['name']))
    body_apply(row, owners[0], sketch_rows)
