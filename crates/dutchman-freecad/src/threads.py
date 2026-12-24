
# Modeled threads: SolidCraft's groove, swept along an editable helix in the Body.
import time

# Where each thread's groove lies, for the check against the finished shape.
thread_probes = []

def thread_cylinder(shape, point):
    name = picked_faces(shape, [point])[0]
    face = shape.Faces[int(name[4:]) - 1]
    surface = face.Surface
    if not isinstance(surface, Part.Cylinder):
        raise RuntimeError('A thread needs the round face of a hole or a shaft')
    axis = App.Vector(surface.Axis).normalize()
    # One way along every axis, so that the two ends of the face have one order.
    if axis.x + axis.y * 1e-3 + axis.z * 1e-6 < 0:
        axis = -axis
    center, radius = surface.Center, surface.Radius
    u0, u1, v0, v1 = face.ParameterRange
    ends = sorted((surface.value(u0, v) - center).dot(axis) for v in (v0, v1))
    at = surface.value((u0 + u1) / 2, (v0 + v1) / 2) - center
    outward = at - axis * at.dot(axis)
    internal = face.normalAt((u0 + u1) / 2, (v0 + v1) / 2).dot(outward) < 0
    whole = 2 * math.pi * radius * (ends[1] - ends[0])
    if abs(face.Area - whole) > whole * 1e-7:
        raise RuntimeError('A thread on a face that is cut open or does not go all round is not supported yet')
    return face, center, axis, radius, ends[0], ends[1], internal

def thread_ring(center, axis, inner, outer, low, high):
    base = center + axis * low
    ring = Part.makeCylinder(outer, high - low, base, axis)
    return ring.cut(Part.makeCylinder(inner, high - low, base, axis)) if inner > 0 else ring

def thread_groove(form, internal):
    pitch = form['pitch']
    # The basic 60 degree profile of ISO 68-1, which metric and Unified threads share.
    depth = pitch * math.sqrt(3) / 2
    major = form['major'] / 2
    minor = major - 5 * depth / 8
    shift = form.get('clearance', 0) if internal else -form.get('clearance', 0)
    groove = {'pitch': pitch, 'slope': math.tan(math.radians(30)), 'internal': internal,
        'crest': (minor if internal else major) + shift, 'root': (major if internal else minor) + shift,
        'flat': pitch / 4 if internal else pitch / 8, 'basic': major - minor}
    if form.get('clearance', 0) >= groove['basic']:
        raise RuntimeError('The thread clearance is as deep as the thread')
    return groove

def groove_width(groove, radius):
    into = radius - groove['crest'] if groove['internal'] else groove['crest'] - radius
    return groove['pitch'] - groove['flat'] - into * 2 * groove['slope']

def groove_section(groove, face_radius):
    # The points (radius, axial) of the section, its root flat centered on zero.
    reach = min((0.1 if groove['internal'] else 0.05) * groove['pitch'], groove['flat'] / (4 * groove['slope']))
    if groove['internal']:
        inner = min(face_radius, groove['crest'])
        low, high = max(inner - reach, inner / 2), groove['root']
    else:
        low, high = groove['root'], max(face_radius, groove['crest']) + reach
    half = lambda r: groove_width(groove, groove['root']) / 2 + abs(r - groove['root']) * groove['slope']
    if groove_width(groove, low if groove['internal'] else high) >= groove['pitch']:
        raise RuntimeError('The face is too far from the size of the thread')
    return [(low, -half(low)), (high, -half(high)), (high, half(high)), (low, half(low))]

def thread_size(row, body, tip, face, center, axis, radius, low, high, target, internal):
    # SolidCraft first sets the face to the size of the thread. That is a turned ring here.
    for edge in face.Edges:
        for other in tip.Shape.ancestorsOfType(edge, Part.Face):
            if other.isSame(face):
                continue
            if not isinstance(other.Surface, Part.Plane) or other.Surface.Axis.cross(axis).Length > 1e-7:
                raise RuntimeError('Setting a face to the thread size beside a slanted or curved face is not supported yet')
    add = (target < radius) if internal else (target > radius)
    inner, outer = sorted((radius, target))
    ring = thread_ring(center, axis, inner, outer, low, high)
    common = ring.common(tip.Shape).Volume
    if (add and common > ring.Volume * 1e-7) or (not add and common < ring.Volume * (1 - 1e-7)):
        raise RuntimeError('Setting this face to the thread size changes more than the face, which is not supported yet')
    aside = axis.cross(App.Vector(1, 0, 0) if abs(axis.x) < 0.9 else App.Vector(0, 1, 0)).normalize()
    profile_sketch = thread_sketch(body, 'ThreadSizeProfile', center, axis, aside,
        [(inner, low), (outer, low), (outer, high), (inner, high)])
    body.Tip = tip
    obj = body.newObject('PartDesign::' + ('Revolution' if add else 'Groove'), 'ThreadSize')
    obj.Profile = profile_sketch
    obj.ReferenceAxis = (profile_sketch, ['V_Axis'])
    obj.Angle = 360
    doc.recompute()
    if 'Invalid' in obj.State or obj.Shape.isNull() or not obj.Shape.isValid() or len(obj.Shape.Solids) != 1:
        raise RuntimeError('Feature failed: ' + row['name'])
    obj.Label = row['name'] + ' size'
    visible(tip, False)
    body.Tip = obj
    return obj

def thread_sketch(body, label, center, axis, across, points):
    obj = body.newObject('Sketcher::SketchObject', label)
    obj.Placement = App.Placement(center, App.Rotation(across, axis, across.cross(axis), 'ZYX'))
    corners = [App.Vector(r, z, 0) for r, z in points]
    for i, corner in enumerate(corners):
        obj.addGeometry(Part.LineSegment(corner, corners[(i + 1) % len(corners)]), False)
    for i in range(len(corners)):
        obj.addConstraint(Sketcher.Constraint('Coincident', i, 2, (i + 1) % len(corners), 1))
    doc.recompute()
    visible(obj, False)
    return obj

def thread_extent(row, shape, center, axis, low, high, pitch):
    # Which part of the face is threaded, and from which end.
    along = lambda p: (vector(p) - center).dot(axis)
    offset = quantity(row.get('offset', '0 mm'))
    length = quantity(row['length']) if 'length' in row else None
    if offset < 0 or offset >= high - low - pitch * 1e-3:
        raise RuntimeError('The thread offset leaves nothing to thread')
    nearest = None
    if 'from' in row:
        first, second = abs(along(row['from']) - low), abs(high - along(row['from']))
        if first == second:
            raise RuntimeError('The thread start is as near one end of the face as the other')
        nearest = 0 if first < second else 1
    if not offset and (length is None or length >= high - low - pitch * 1e-3):
        return low, high, nearest or 0, offset, None
    if length is not None and length <= 0:
        raise RuntimeError('The thread length is not positive')
    return low, high, nearest, offset, length

def thread_step(row, body, tip):
    form = row['thread_form']
    pitch = form['pitch']
    face, center, axis, radius, low, high, internal = thread_cylinder(tip.Shape, row['face'])
    groove = thread_groove(form, internal)
    target = groove['crest']
    near_radii = (min(radius, target, groove['root']), max(radius, target, groove['root']))
    reach = min((0.1 if internal else 0.05) * pitch, groove['flat'] / (4 * groove['slope']))
    beyond = (max(min(radius, groove['crest'], target) - reach, 0), radius) if internal \
        else (radius, max(radius, groove['root'], groove['crest'], target) + reach)
    error = pitch * 1e-3

    def material(radii, z0, z1):
        if radii[1] - radii[0] <= 2 * error:
            return False
        ring = thread_ring(center, axis, radii[0] + error, radii[1] - error, z0, z1)
        return ring.common(tip.Shape).Volume > 1e-9

    def free(side):
        end = (low, high)[side]
        z0, z1 = sorted((end + (-1 if side == 0 else 1) * error, end + (-1 if side == 0 else 1) * 1.5 * pitch))
        return not material(near_radii, z0, z1)

    low, high, side, offset, length = thread_extent(row, tip.Shape, center, axis, low, high, pitch)
    # Each place along the axis also as what it is made of, for `thread_follow`.
    a_of, b_of = {'low': 1}, {'high': 1}
    if length is None and not offset:
        a, b = low, high
    else:
        if side is None:
            # The only free end, else the end the picked point lies near.
            first, second = free(0), free(1)
            at = (vector(row['face']) - center).dot(axis)
            if first != second:
                side = 0 if first else 1
            elif at - low <= (high - low) / 3:
                side = 0
            elif high - at <= (high - low) / 3:
                side = 1
            else:
                raise RuntimeError('Which end the thread starts from is not said')
        start = low + offset if side == 0 else high - offset
        a, b = (start, high if side == 0 else low) if length is None else (start, start + length if side == 0 else start - length)
        start_of = {'low': 1, 'offset': 1} if side == 0 else {'high': 1, 'offset': -1}
        end_of = ({'high': 1} if side == 0 else {'low': 1}) if length is None \
            else dict(start_of, length=1 if side == 0 else -1)
        (a, a_of), (b, b_of) = sorted(((a, start_of), (b, end_of)), key=lambda pair: pair[0])
        if a <= low + pitch * 1e-3:
            a, a_of = low, {'low': 1}
        if b >= high - pitch * 1e-3:
            b, b_of = high, {'high': 1}
        if not b - a > pitch * 1e-3:
            raise RuntimeError('The thread has no length on the face')

    def meets(at, side):
        gap = at - low if side == 0 else high - at
        if not gap < pitch / 2:
            return 'inside'
        if free(side):
            return 'free' if gap < pitch * 1e-3 else 'inside'
        if gap < pitch * 1e-3 and (not internal or row.get('to_bottom')):
            z0, z1 = (low + error, low + pitch) if side == 0 else (high - pitch, high - error)
            if not material(beyond, z0, z1):
                # The groove runs on into the shoulder, and stops flat at its face.
                return 'shoulder'
        return 'closed'

    ends = [meets(a, 0), meets(b, 1)]
    start = row.get('start')
    if start:
        along, across = vector(start['along']).normalize(), vector(start['across']).normalize()
        if along.cross(axis).Length > 1e-7 or abs(across.dot(axis)) > 1e-7:
            raise RuntimeError('The saved start of the thread does not fit its face')
    else:
        along = axis
        across = axis.cross(App.Vector(1, 0, 0) if abs(axis.x) < 0.9 else App.Vector(0, 1, 0)).normalize()
    if abs(radius - target) > 1e-6:
        tip = thread_size(row, body, tip, face, center, axis, radius, low, high, target, internal)
    # From here on, places are along the direction the face was built in.
    face_low, face_high = low, high
    low_of, high_of = {'low': 1}, {'high': 1}
    axis_low, axis_high = low, high
    if along.dot(axis) < 0:
        a, b, ends = -b, -a, [ends[1], ends[0]]
        face_low, face_high = -high, -low
        flip = lambda made_of: dict((key, -n) for key, n in made_of.items())
        a_of, b_of, low_of, high_of = flip(b_of), flip(a_of), flip(high_of), flip(low_of)
    section = groove_section(groove, target)
    below = max(-z for r, z in section)
    above = max(z for r, z in section)
    s0 = {'free': a - pitch, 'closed': max(a, face_low + below), 'inside': a,
        'shoulder': face_low - above - 0.1 * pitch}[ends[0]]
    s1 = {'free': b + pitch, 'closed': min(b, face_high - above), 'inside': b,
        'shoulder': face_high + below + 0.1 * pitch}[ends[1]]
    s0_of = face_low_of = low_of
    if ends[0] != 'shoulder' and not (ends[0] == 'closed' and face_low + below > a):
        s0_of = a_of
    s1_of = high_of
    if ends[1] != 'shoulder' and not (ends[1] == 'closed' and face_high - above < b):
        s1_of = b_of
    if not s1 - s0 > pitch * 1e-3:
        raise RuntimeError('The thread is too short to model')
    if (s1 - s0) / pitch > 190:
        raise RuntimeError('A modeled thread is limited to 190 turns')
    # What the groove takes out of a shoulder is put back after the sweep.
    rings = []
    radii = (min(r for r, z in section), max(r for r, z in section))
    over = below + above + 0.2 * pitch
    for end, at in ((0, face_low), (1, face_high)):
        if ends[end] != 'shoulder':
            continue
        z0, z1 = (at - over, at) if end == 0 else (at, at + over)
        ring = thread_ring(center, along, radii[0], radii[1], z0, z1)
        if ring.common(tip.Shape).Volume < ring.Volume * (1 - 1e-7):
            raise RuntimeError('A thread that runs to a shoulder this small is not supported yet')
        rings.append((z0, z1, face_low_of if end == 0 else high_of))
    if ends[0] == 'free':
        # The same groove, begun further round. FreeCAD's sweep is only good to about a
        # millionth, and comes closest to SolidCraft's volume from here.
        across = App.Rotation(along, 150).multVec(across)
        advance = pitch * 150 / 360.0
        s0 += -advance if form.get('left') else advance - pitch
    base = center + along * s0
    profile_sketch = thread_sketch(body, 'ThreadProfile', base, along, across, section)
    body.Tip = tip
    obj = body.newObject('PartDesign::SubtractiveHelix', 'Thread')
    obj.Profile = profile_sketch
    obj.ReferenceAxis = (profile_sketch, ['V_Axis'])
    obj.Mode = 'pitch-height-angle'
    obj.Pitch = pitch
    obj.Height = s1 - s0
    obj.Angle = 0
    obj.LeftHanded = bool(form.get('left'))
    obj.Reversed = False
    # Merging faces after the cut moves the volume of a swept groove.
    obj.Refine = False
    if length is not None and b - a < face_high - face_low - pitch * 1e-3:
        thread_bind(profile_sketch, obj, along, base, length, s1 - s0, ends)
    doc.recompute()
    change = tip.Shape.Volume - obj.Shape.Volume
    if change <= 0:
        raise RuntimeError('The thread removed nothing: ' + row['name'])
    thread_probes.append({'center': center, 'along': along, 'across': across, 'pitch': pitch,
        'root': groove['root'], 'crest': groove['crest'], 'radii': radii, 'low': s0 - below, 'high': s1 + above})
    thread_made.clear()
    thread_made.update({'center': center, 'axis': axis, 'along': along, 'low': axis_low, 'high': axis_high,
        'offset': offset, 'length': length, 'clearance': form.get('clearance', 0), 'internal': internal,
        'target': target, 's0': s0_of, 's1': s1_of, 'rings': [of for z0, z1, of in rings]})
    for z0, z1, of in rings:
        ring_sketch = thread_sketch(body, 'ShoulderProfile', center, along, across,
            [(radii[0], z0), (radii[1], z0), (radii[1], z1), (radii[0], z1)])
        body.Tip = obj
        fill = body.newObject('PartDesign::Revolution', 'Shoulder')
        fill.Profile = ring_sketch
        fill.ReferenceAxis = (ring_sketch, ['V_Axis'])
        fill.Angle = 360
        fill.Refine = False
        doc.recompute()
        visible(obj, False)
        obj = fill
    return obj

def thread_bind(profile_sketch, obj, along, base, length, height, ends):
    # The saved length stays a number to change: the sweep, and its start, follow it.
    profile_sketch.addProperty('App::PropertyLength', 'ThreadLength', 'Thread')
    profile_sketch.ThreadLength = length
    name = profile_sketch.Name
    obj.setExpression('Height', '%s.ThreadLength + %.17g mm' % (name, height - length))
    # The end that is inside the face moves with the length. The other stays at the face's end.
    if ends[0] == 'inside' and ends[1] != 'inside':
        for letter, part in (('x', along.x), ('y', along.y), ('z', along.z)):
            if abs(part) > 1e-12:
                profile_sketch.setExpression('.Placement.Base.' + letter,
                    '%.17g mm - %.17g * (ThreadLength - %.17g mm)' % (getattr(base, letter), part, length))

# What the last thread was built from.
thread_made = {}

def thread_follow(row, made):
    # Ties a built thread to the sheet. Its sketches take the dimensions that move, and the
    # sweep its height, so that a change gives what building at the new values gives.
    info, bound, label = thread_made, row['bind'], row['name']
    sketches = [o for o in made if o.TypeId == 'Sketcher::SketchObject']
    named = lambda start: [o for o in sketches if o.Name.startswith(start)]
    helix = [o for o in made if o.TypeId == 'PartDesign::SubtractiveHelix'][0]
    profile_sketch = named('ThreadProfile')[0]
    axis, along, center = info['axis'], info['along'], info['center']

    def value(text):
        found = helix.evalExpression(text)
        return float(getattr(found, 'Value', found))

    changes, sideways = {}, [None, None, None]
    k = max(range(3), key=lambda i: abs(axis[i]))
    for key in ('thread/end/0', 'thread/end/1'):
        if key not in bound:
            continue
        text = param_text(bound[key])
        found = value(text)
        for name in ('low', 'high'):
            if abs(abs(axis[k]) - 1) < 1e-9 and abs(center[k] + axis[k] * info[name] - found) < 1e-6:
                changes[name] = '(%s - (%.17g mm)) * %.17g' % (text, found, axis[k])
                break
        else:
            param_note('%s stays where it was built: an end of its face is not where its formula says' % label)
    for i in range(3):
        key = 'thread/at/%d' % i
        if key in bound:
            text = param_text(bound[key])
            sideways[i] = '(%s - (%.17g mm))' % (text, value(text))
    ring = named('ThreadSizeProfile')
    for name in ('length', 'offset', 'clearance'):
        key = 'thread/' + name
        if key not in bound:
            continue
        text = param_text(bound[key])
        built = info[name]
        if (name == 'clearance' and not ring) or (name != 'clearance' and not built):
            param_note('%s of %s stays a number: the thread was built without it' % (name, label))
        elif abs(value(text) - built) > 1e-9:
            param_note('%s of %s stays a number: its formula gives another value' % (name, label))
        else:
            changes[name] = '(%s - (%.17g mm))' % (text, built)
    if info['length'] is not None and 'ThreadLength' in profile_sketch.PropertiesList:
        # The length stays a number to change on the sketch, and follows its parameter.
        for path, _ in list(helix.ExpressionEngine) + list(profile_sketch.ExpressionEngine):
            owner = helix if path.lstrip('.') == 'Height' else profile_sketch
            owner.setExpression(path, None)
        if 'length' in changes:
            param_set(profile_sketch, 'ThreadLength', param_text(bound['thread/length']),
                'length of ' + label, (1,))
        changes['length'] = '(%s.ThreadLength - (%.17g mm))' % (profile_sketch.Name, info['length'])

    def moved(made_of):
        return ['%+d * %s' % (n, changes[key]) for key, n in sorted(made_of.items()) if key in changes]

    def place(obj, along_of):
        for i, letter in enumerate('xyz'):
            terms = ['+ %.17g * (%s)' % (along[i], ' '.join(along_of))] \
                if along_of and abs(along[i]) > 1e-12 else []
            if sideways[i]:
                terms.append('+ ' + sideways[i])
            if terms:
                base = getattr(obj.Placement.Base, letter)
                param_set(obj, 'Placement.Base.' + letter, ' '.join(['(%.17g mm)' % base] + terms),
                    'the place of ' + label, (1,))

    def dimension(obj, heights, radial):
        # Every corner of the four is dimensioned, and those that move take expressions.
        corners = [obj.getPoint(i, 1) for i in range(4)]
        for i, corner in enumerate(corners):
            for letter, at, terms in (('X', corner.x, radial[i]), ('Y', corner.y, heights[i])):
                index = obj.addConstraint(Sketcher.Constraint('Distance' + letter, -1, 1, i, 1, at))
                if terms:
                    param_set(obj, 'Constraints[%d]' % index, ' '.join(['(%.17g mm)' % at] + terms),
                        'the section of ' + label, (1,))

    sign = 1 if info['internal'] else -1
    radial = ['%+d * %s' % (sign, changes['clearance'])] if 'clearance' in changes else []
    for obj in ring:
        low, high = moved({'low': 1}), moved({'high': 1})
        if low or high or radial:
            at_target = [radial if abs(obj.getPoint(i, 1).x - info['target']) < 1e-9 else [] for i in range(4)]
            dimension(obj, [low, low, high, high], at_target)
        place(obj, [])
    for obj, made_of in zip(named('ShoulderProfile'), info['rings']):
        heights = moved(made_of)
        if heights or radial:
            dimension(obj, [heights] * 4, [radial] * 4)
        place(obj, [])
    if radial:
        dimension(profile_sketch, [[]] * 4, [radial] * 4)
    start, end = moved(info['s0']), moved(info['s1'])
    place(profile_sketch, start)
    if start or end:
        terms = ['(%.17g mm)' % helix.Height.Value] + end
        if start:
            terms.append('- (%s)' % ' '.join(start))
        param_set(helix, 'Height', ' '.join(terms), 'the length of ' + label, (1,))
    doc.recompute()

rebuild_without_threads = rebuild

def rebuild(row, body, objects, names, tip):
    if row['type'] != 'thread':
        return rebuild_without_threads(row, body, objects, names, tip)
    if tip is None:
        raise RuntimeError('No solid comes before: ' + row['name'])
    obj = thread_step(row, body, tip)
    obj.Label = row['name']
    doc.recompute()
    if 'Invalid' in obj.State or obj.Shape.isNull() or not obj.Shape.isValid() or len(obj.Shape.Solids) != 1:
        raise RuntimeError('Feature failed: ' + row['name'])
    visible(body.Tip, False)
    visible(obj, True)
    body.Tip = obj
    objects[row['id']] = obj
    names[row['name']] = obj
    return obj

# FreeCAD's booleans take minutes on swept grooves, and fail. A part with threads is compared by
# what SolidCraft measured, by where lines along each thread cross its flanks, and by points on
# every other face.

def thread_crossings(shape, probe):
    along, across = probe['along'], probe['across']
    side = along.cross(across)
    z0, z1 = probe['low'] - probe['pitch'], probe['high'] + probe['pitch']
    lines = []
    # Two depths into the groove, at four places round, clear of the start and of each other.
    for depth, turn in ((0.3, 7), (0.7, 97), (0.3, 187), (0.7, 277), (0.7, 7), (0.3, 97), (0.7, 187), (0.3, 277)):
        radius = probe['root'] + depth * (probe['crest'] - probe['root'])
        angle = math.radians(turn)
        foot = probe['center'] + (across * math.cos(angle) + side * math.sin(angle)) * radius
        lines.append((foot, Part.makeLine(foot + along * z0, foot + along * z1)))
    reach = lines[0][1].BoundBox
    for foot, line in lines[1:]:
        reach.add(line.BoundBox)
    near = Part.makeCompound([face for face in shape.Faces if face.BoundBox.intersect(reach)])
    crossed = near.section([line for foot, line in lines])
    found = [[] for line in lines]
    for vertex in crossed.Vertexes:
        for i, (foot, line) in enumerate(lines):
            offset = vertex.Point - foot
            if (offset - along * offset.dot(along)).Length < 1e-5:
                found[i].append(offset.dot(along))
    for places in found:
        places.sort()
        places[:] = [z for i, z in enumerate(places) if i == 0 or z - places[i - 1] > 1e-5]
    return found

def thread_face(face, kind=None):
    # A face lying wholly in a thread: a flank, or with kind the flat strip at a root or crest.
    if isinstance(face.Surface, Part.Cylinder) != (kind is Part.Cylinder):
        return False
    if isinstance(face.Surface, (Part.Plane, Part.Cone)):
        return False
    u0, u1, v0, v1 = face.ParameterRange
    points = [face.valueAt(u0 + (u1 - u0) * i / 4.0, v0 + (v1 - v0) * j / 2.0) for i in range(5) for j in range(3)]
    for probe in thread_probes:
        def held(point):
            offset = point - probe['center']
            z = offset.dot(probe['along'])
            radius = (offset - probe['along'] * z).Length
            return (probe['radii'][0] - 1e-2 <= radius <= probe['radii'][1] + 1e-2
                and probe['low'] - probe['pitch'] <= z <= probe['high'] + probe['pitch'])
        if all(held(point) for point in points):
            return True
    return False

def thread_points(shape):
    # Flanks are left to the lines. A flat strip is tried at the middle of each of its edges,
    # and every other face all over.
    plain, strips = [], []
    for face in shape.Faces:
        if thread_face(face, Part.Cylinder):
            strips.append(face)
        elif not thread_face(face):
            plain.append(face)
    if len(plain) + len(strips) > 2000:
        raise RuntimeError('A threaded part with this many faces is not compared yet')
    for point in covering_points(Part.makeCompound(plain), 4):
        yield point
    for face in strips:
        for edge in face.Edges:
            yield edge.valueAt((edge.FirstParameter + edge.LastParameter) / 2.0)

def compare_threaded(rebuilt, original, expected):
    if len(rebuilt.Solids) != expected['bodies'] or len(original.Solids) != expected['bodies']:
        raise RuntimeError('Rebuilt solid count differs from the design')
    volume = sum(s.Volume for s in rebuilt.Solids)
    if abs(volume - expected['volume']) > max(expected['volume'], 1.0) * 1e-6:
        raise RuntimeError('Rebuilt volume differs from the design')
    if abs(sum(s.Area for s in rebuilt.Solids) - expected['area']) > max(expected['area'], 1.0) * 1e-6:
        raise RuntimeError('Rebuilt area differs from the design')
    box = rebuilt.optimalBoundingBox(False)
    found = [box.XMin, box.YMin, box.ZMin, box.XMax, box.YMax, box.ZMax]
    if any(abs(a - b) > 1e-3 for a, b in zip(found, expected['bbox'][0] + expected['bbox'][1])):
        raise RuntimeError('Rebuilt bounding box differs from the design')
    center = App.Vector()
    for solid in rebuilt.Solids:
        center += solid.CenterOfMass * (solid.Volume / volume)
    if (center - vector(expected['center'])).Length > 1e-3:
        raise RuntimeError('Rebuilt center of mass differs from the design')
    started = time.time()
    for i, probe in enumerate(thread_probes):
        crossings = list(zip(thread_crossings(rebuilt, probe), thread_crossings(original, probe)))
        if not any(saved for made, saved in crossings):
            raise RuntimeError('A rebuilt thread differs from original STEP')
        for made, saved in crossings:
            if len(made) != len(saved) or any(abs(a - b) > 1e-3 for a, b in zip(made, saved)):
                raise RuntimeError('A rebuilt thread differs from original STEP')
        if i == 0 and len(thread_probes) > 1:
            left = (time.time() - started) * (len(thread_probes) - 1)
            if left > 20:
                App.Console.PrintMessage('Checking %d more threads, about %d seconds\n' % (len(thread_probes) - 1, left))
    said = time.time()
    for one, other in ((rebuilt, original), (original, rebuilt)):
        # Flat and round faces are tried first, since a point is soon found on or off them.
        others = sorted(((face.BoundBox, face) for face in other.Faces),
            key=lambda pair: not isinstance(pair[1].Surface, (Part.Plane, Part.Cylinder)))
        for box, face in others:
            box.enlarge(1e-3)
        for number, point in enumerate(thread_points(one)):
            if not any(box.isInside(point) and face.isInside(point, 1e-3, True) for box, face in others):
                raise RuntimeError('Rebuilt surface differs from original STEP')
            if time.time() - said > 30:
                App.Console.PrintMessage('Still comparing surfaces with the finished shape, %d points so far\n' % number)
                said = time.time()

compare_without_threads = compare_original

def compare_original(rebuilt, original):
    if not thread_probes or repeat_expected is None:
        compare_without_threads(rebuilt, original)
    else:
        App.Console.PrintMessage('Checking %d threads against the finished shape, about %d seconds\n'
            % (len(thread_probes), 2 + 2 * len(thread_probes)))
        compare_threaded(rebuilt, original, repeat_expected)
