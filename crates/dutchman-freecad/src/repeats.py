
# Patterns, coils, lofts to a point, and turned sweeps of a saved design. Rows marked
# 'repeat' come here; every other row is rebuilt as before.
_plain_rebuild = rebuild
_plain_compare = compare_original
repeat_expected = None

def rebuild(row, body, objects, names, tip):
    if not row.get('repeat'):
        return _plain_rebuild(row, body, objects, names, tip)
    steps = {'pattern': repeat_pattern, 'coil': repeat_coil, 'loft': repeat_loft, 'sweep': repeat_sweep}
    return steps[row['type']](row, body, objects, names, tip)

def repeat_done(obj, row, body, objects, names, tip):
    doc.recompute()
    if 'Invalid' in obj.State or obj.Shape.isNull() or not obj.Shape.isValid():
        raise RuntimeError('Feature failed: ' + row['name'])
    if tip:
        visible(tip, False)
    visible(obj, True)
    body.Tip = obj
    objects[row['id']] = obj
    names[row['name']] = obj
    return obj

def parameter(row, key):
    # The formula a setting follows, over the parameter sheet.
    bound = row.get('bind', {})
    found = bound.get(key) or bound.get('pattern/' + key)
    return '(%s)' % param_text(found) if found else None

def term(row, key, value, unit):
    name = parameter(row, key)
    if name:
        return 'abs%s' % name
    return '%.17g%s' % (abs(value), ' ' + unit if unit else '')

def multiplier(alignment, i, turned):
    if alignment == 'left':
        value = -i
    elif alignment == 'center':
        value = -(i // 2) if i % 2 == 0 else (i + 1) // 2
    else:
        value = i
    return -value if turned else value

def rectangular_rows(layout):
    # One (direction, count, step, alignment, reversed, number) for each of the two directions.
    rows = []
    for number in ('1', '2'):
        count = int(layout.get('count' + number, '1'))
        direction = layout.get('dir' + number)
        if direction is None:
            count, direction = 1, [1, 0, 0]
        step = 0.0
        if count > 1:
            if layout.get('distance' + number, 'count_spacing') == 'count_extent':
                step = abs(quantity(layout['extent' + number])) / (count - 1)
            else:
                step = quantity(layout['spacing' + number])
        unit = vector(direction)
        if not unit.Length > 1e-12:
            raise RuntimeError('A pattern direction has no length')
        unit.normalize()
        alignment = layout.get('alignment' if number == '1' else 'alignment2', 'right')
        turned = layout.get('reversed' if number == '1' else 'reversed2', False)
        rows.append((unit, count, step, alignment, turned, number))
    if rows[0][1] * rows[1][1] > 10000:
        raise RuntimeError('Pattern exceeds the macro limit')
    return rows

def skipped(layout):
    # Saved as the two places of a copy, the first direction and then the second.
    return set((address[0][1], address[0][2]) for address in layout.get('skip', []))

def path_plan(row, seed):
    # A straight path is one direction of copies; an arc, when the copies turn with it, turns
    # them about the arc's center.
    layout, curve = row['pattern'], row['path_curve']
    place = plane(curve['plane'])
    a, b = (place.multVec(App.Vector(*curve[key], 0)) for key in ('a', 'b'))
    count = int(layout['count'])
    spacing = quantity(layout['spacing'])
    extent = layout.get('extent', False)
    step = (spacing / (count - 1) if count > 1 else 0.0) if extent else spacing
    flip = layout.get('flip', False)
    if curve['type'] == 'line':
        direction = (a - b) if flip else (b - a)
        plan = {'type': 'rectangular', 'dir1': list(direction), 'count1': layout['count']}
        bind = {}
        bound = row.get('bind', {})
        if 'pattern/count' in bound:
            bind['count1'] = bound['pattern/count']
        if 'pattern/spacing' in bound:
            bind['extent1' if extent else 'spacing1'] = bound['pattern/spacing']
        if extent and step >= 0:
            plan['distance1'], plan['extent1'] = 'count_extent', layout['spacing']
        else:
            plan['spacing1'] = '%.17g mm' % step
            if extent:
                bind.pop('extent1', None)
        plan['skip'] = layout.get('skip', [])
        return plan, bind
    center = place.multVec(App.Vector(*curve['c'], 0))
    normal = place.Rotation.multVec(App.Vector(0, 0, 1))
    start = [math.atan2(curve[key][1] - curve['c'][1], curve[key][0] - curve['c'][0]) for key in ('a', 'b')]
    radius = math.hypot(curve['a'][0] - curve['c'][0], curve['a'][1] - curve['c'][1])
    span = (start[1] - start[0]) % (2 * math.pi)
    # Where the first one sits along the arc, from the end the copies run from.
    if 'start_fraction' in layout:
        from_length = quantity(layout['start_fraction']) * radius * span
    elif 'start' in layout:
        from_length = quantity(layout['start'])
    else:
        if seed is None:
            raise RuntimeError('Where the first copy sits on the arc is not known')
        local = place.inverse().multVec(seed)
        angle = math.atan2(local.y - curve['c'][1], local.x - curve['c'][0])
        along = (angle - start[0]) % (2 * math.pi)
        if along > span:
            along = span if along - span < 2 * math.pi - along else 0.0
        from_length = radius * (span - along if flip else along)
    last = from_length + step * (count - 1)
    if min(from_length, last) < -1e-6 or max(from_length, last) > radius * span + 1e-6:
        raise RuntimeError('Copies past the end of an arc are not supported yet')
    total = math.degrees(step * (count - 1) / radius) * (-1 if flip else 1)
    if abs(total) > 360 - 1e-6:
        raise RuntimeError('Copies all the way around an arc are not supported yet')
    plan = {'type': 'circular', 'origin': list(center), 'axis': list(normal), 'count': layout['count'],
            'angle': '%.17g deg' % total, 'skip': layout.get('skip', [])}
    return plan, dict((k, v) for k, v in row.get('bind', {}).items() if k == 'pattern/count')

def seed_center(row, names):
    if len(row.get('features', [])) != 1:
        return None
    shape = getattr(names[row['features'][0]], 'AddSubShape', None)
    if shape is None or len(shape.Solids) != 1:
        return None
    return shape.Solids[0].CenterOfMass

def linear(body, originals, direction, step, count, spacing, number, alone):
    obj = body.newObject('PartDesign::LinearPattern', 'Pattern')
    if alone:
        obj.Originals = originals
    obj.Direction = axis(body, [0, 0, 0], list(direction * (1 if step > 0 else -1)))
    obj.Length = abs(step) * (count - 1)
    obj.Occurrences = count
    return obj

def follow(obj, row, number_key, step_key, extent_key, fixed_count=None):
    # Keeps a linear pattern's count and length on the design's parameters.
    name = parameter(row, number_key) if fixed_count is None else None
    what = row['name']
    if name and not param_set(obj, 'Occurrences', name, 'the count of ' + what, (1,)):
        name = None
    count = name or '%d' % obj.Occurrences
    if extent_key and parameter(row, extent_key):
        param_set(obj, 'Length', 'abs%s' % parameter(row, extent_key), 'the extent of ' + what, (1,))
    elif step_key and parameter(row, step_key):
        param_set(obj, 'Length', 'abs%s * (%s - 1)' % (parameter(row, step_key), count), 'the spacing of ' + what, (1,))

def suppress(obj, indices):
    if not indices:
        return
    if not hasattr(obj, 'SuppressedIndices'):
        raise RuntimeError('This FreeCAD cannot skip copies of a pattern')
    obj.SuppressedIndices = sorted(indices)

def centered(count):
    # Slot i of a centered row: which side of the original it is on, and how many steps out.
    return [(1, (i + 1) // 2) if i % 2 else (-1, i // 2) for i in range(count)]

def stacked(body, obj):
    # The next pattern builds on this one.
    body.Tip = obj
    doc.recompute()
    return obj

def linear_copies(row, layout, body, originals):
    first, second = rectangular_rows(layout)
    skip = skipped(layout)
    used = [r for r in (first, second) if r[1] > 1 and r[2] != 0]
    if not used:
        if first[1] > 1 or second[1] > 1:
            raise RuntimeError('A pattern with no spacing is not supported yet')
        return []
    if any(r[3] == 'center' for r in used):
        if len(used) != 1:
            raise RuntimeError('Centered patterns in two directions are not supported yet')
        direction, count, step, _, turned, number = used[0]
        made = []
        for side in (1, -1):
            slots = [(i, k) for i, (s, k) in enumerate(centered(count)) if s == side and k > 0]
            if not slots:
                continue
            sign = side * (-1 if turned else 1)
            obj = linear(body, originals, direction, step * sign, len(slots) + 1, None, number, True)
            follow(obj, row, None, 'spacing' + number, None, fixed_count=len(slots) + 1)
            suppress(obj, [k for i, k in slots if ((i, 0) if number == '1' else (0, i)) in skip])
            made.append(stacked(body, obj))
        return made
    made = []
    for direction, count, step, alignment, turned, number in used:
        obj = linear(body, originals, direction, step * multiplier(alignment, 1, turned), count, None, number, len(used) == 1)
        extent = layout.get('distance' + number) == 'count_extent'
        follow(obj, row, 'count' + number, None if extent else 'spacing' + number, 'extent' + number if extent else None)
        made.append(obj)
    # Copies are counted with the first direction running fastest.
    width = first[1] if first in used else 1
    flat = [j * width + i for i, j in skip if i < first[1] and j < second[1]]
    if len(used) == 1:
        suppress(made[0], flat)
        return made
    obj = body.newObject('PartDesign::MultiTransform', 'Pattern')
    obj.Originals = originals
    obj.Transformations = made
    suppress(obj, flat)
    return [obj]

def circle_plan(layout):
    count = int(layout['count'])
    total = quantity(layout['angle'])
    if not 1 <= count <= 10000 or abs(total) > 360 + 1e-9:
        raise RuntimeError('This circular pattern is not supported yet')
    full = abs(abs(total) - 360) < 1e-9
    step = total / count if full else (total / (count - 1) if count > 1 else 0.0)
    return count, total, step, full

def polar(body, originals, layout, angle, count, sign):
    obj = body.newObject('PartDesign::PolarPattern', 'Pattern')
    obj.Originals = originals
    obj.Axis = axis(body, layout['origin'], layout['axis'])
    obj.Reversed = sign < 0
    obj.Angle = angle
    obj.Occurrences = count
    return obj

def polar_copies(row, layout, body, originals):
    count, total, step, full = circle_plan(layout)
    if count < 2 or step == 0:
        return []
    alignment = layout.get('alignment', 'right')
    turned = layout.get('reversed', False)
    skip = set(i for i, j in skipped(layout))
    if alignment != 'center':
        sign = (1 if total > 0 else -1) * multiplier(alignment, 1, turned)
        obj = polar(body, originals, layout, 360 if full else abs(total), count, sign)
        if parameter(row, 'count'):
            param_set(obj, 'Occurrences', parameter(row, 'count'), 'the count of ' + row['name'], (1,))
        if parameter(row, 'angle') and not full:
            param_set(obj, 'Angle', 'abs%s' % parameter(row, 'angle'), 'the angle of ' + row['name'], (1,))
        suppress(obj, [i for i in skip if i < count])
        return [obj]
    made = []
    for side in (1, -1):
        slots = [(i, k) for i, (s, k) in enumerate(centered(count)) if s == side and k > 0]
        if not slots:
            continue
        angle = abs(step) * len(slots)
        if angle >= 360 - 1e-9:
            raise RuntimeError('This centered circular pattern is not supported yet')
        sign = side * (1 if step > 0 else -1) * (-1 if turned else 1)
        obj = polar(body, originals, layout, angle, len(slots) + 1, sign)
        suppress(obj, [k for i, k in slots if i in skip])
        made.append(stacked(body, obj))
    return made

def planned(row, seed):
    if row['pattern']['type'] != 'path':
        return row, row['pattern']
    layout, bind = path_plan(row, seed)
    return dict(row, bind=bind), layout

def pattern_stack(row, body, objects, names, followed, layout):
    # A pattern that repeats an earlier pattern together with what that one repeats: every
    # copy of the one by every copy of the other, which is one MultiTransform.
    unsupported = 'Patterns of patterns or mirrors are not supported yet, except a pattern of one earlier pattern and the features it repeats'
    inner = [name for name in row['features'] if ('pattern', name) in objects]
    if len(inner) != 1:
        raise RuntimeError(unsupported)
    made, seeds = objects[('pattern', inner[0])]
    rest = [name for name in row['features'] if name != inner[0]]
    if sorted(rest) != sorted(seeds) or len(made) != 1 or layout.get('alignment') == 'center':
        raise RuntimeError(unsupported)

    def parts(obj):
        if getattr(obj, 'SuppressedIndices', []):
            raise RuntimeError('Patterns of patterns with skipped copies are not supported yet')
        return list(obj.Transformations) if obj.TypeId == 'PartDesign::MultiTransform' else [obj]

    steps = []
    for source in parts(made[0]):
        copy = body.newObject(source.TypeId, 'Pattern')
        linear_kind = source.TypeId == 'PartDesign::LinearPattern'
        properties = ('Direction', 'Length') if linear_kind else ('Axis', 'Angle')
        for key in properties + ('Occurrences', 'Reversed'):
            setattr(copy, key, getattr(source, key))
        for path, text in source.ExpressionEngine:
            copy.setExpression(path, text)
        steps.append(copy)
    build = linear_copies if layout['type'] == 'rectangular' else polar_copies
    outer = build(followed, layout, body, [])
    if len(outer) != 1:
        raise RuntimeError(unsupported)
    if outer[0].TypeId == 'PartDesign::MultiTransform':
        steps += parts(outer[0])
        obj = outer[0]
    else:
        steps += parts(outer[0])
        obj = body.newObject('PartDesign::MultiTransform', 'Pattern')
    obj.Originals = [names[name] for name in seeds]
    obj.Transformations = steps
    return obj, seeds

def repeat_pattern(row, body, objects, names, tip):
    originals = [names[name] for name in row['features']]
    nested = any('Pattern' in o.TypeId or 'MultiTransform' in o.TypeId or 'Mirrored' in o.TypeId for o in originals)
    if tip:
        body.Tip = tip
    followed, layout = planned(row, None if nested else seed_center(row, names))
    seeds = row['features']
    if nested:
        obj, seeds = pattern_stack(row, body, objects, names, followed, layout)
        made = [obj]
    else:
        copies = linear_copies if layout['type'] == 'rectangular' else polar_copies
        made = copies(followed, layout, body, originals)
    if not made:
        return tip
    for number, obj in enumerate(made):
        obj.Label = row['name'] if number == 0 else row['name'] + ' (other side)'
        body.Tip = obj
        tip = repeat_done(obj, row, body, objects, names, tip)
    objects[('pattern', row['name'])] = (made, seeds)
    return tip

def placements(row, seed):
    # Where each copy of a body goes: (the movement, the expressions that keep it there).
    followed, layout = planned(row, seed)
    if layout['type'] == 'rectangular':
        first, second = rectangular_rows(layout)
        skip = skipped(layout)
        for i in range(first[1]):
            for j in range(second[1]):
                if (i, j) == (0, 0) or (i, j) in skip:
                    continue
                move, sums = App.Vector(), [[], [], []]
                for (direction, count, step, alignment, turned, number), slot in ((first, i), (second, j)):
                    times = multiplier(alignment, slot, turned)
                    move += direction * (step * times)
                    extent = layout.get('distance' + number) == 'count_extent'
                    name = parameter(followed, ('extent' if extent else 'spacing') + number)
                    for axis_number, part in enumerate(direction):
                        if times * part * step == 0:
                            continue
                        if name and extent:
                            count_name = parameter(followed, 'count' + number) or '%d' % count
                            length = 'abs%s / (%s - 1)' % (name, count_name)
                        elif name:
                            length = name
                        else:
                            length = '(%.17g mm)' % step
                        sums[axis_number].append(('(%.17g) * %s' % (times * part, length), bool(name)))
                expressions = {}
                for axis_name, terms in zip('xyz', sums):
                    if any(bound for _, bound in terms):
                        expressions['Placement.Base.' + axis_name] = ' + '.join(text for text, _ in terms)
                yield App.Placement(move, App.Rotation()), expressions
        return
    count, total, step, full = circle_plan(layout)
    skip = set(i for i, j in skipped(layout))
    center = vector(layout['origin'])
    for i in range(1, count):
        if i not in skip:
            angle = step * multiplier(layout.get('alignment', 'right'), i, layout.get('reversed', False))
            yield App.Placement(App.Vector(), App.Rotation(vector(layout['axis']), angle), center), {}

def copy_bodies(row, states):
    sources = []
    for wanted in row['bodies']:
        found = [s for s in states if (s.get('name') or s['body'].Label) == wanted]
        if len(found) != 1:
            raise RuntimeError('A patterned body is not one of the rebuilt bodies: ' + wanted)
        sources.append(found[0])
    seed = None
    if len(sources) == 1 and len(sources[0]['body'].Shape.Solids) == 1:
        seed = sources[0]['body'].Shape.Solids[0].CenterOfMass
    doc.recompute()
    labels = list(row.get('body_names', []))
    for move, expressions in placements(row, seed):
        for source in sources:
            body = doc.addObject('PartDesign::Body', 'Body')
            body.Label = labels.pop(0) if labels else source['body'].Label
            attach(body)
            clone = body.newObject('PartDesign::FeatureBase', 'Clone')
            clone.BaseFeature = source['body']
            doc.recompute()
            # On the clone, so that the body stays where later sketches expect it.
            clone.Placement = move.multiply(clone.Placement)
            for path, text in sorted(expressions.items()):
                param_set(clone, path, text, 'the place of a copy in ' + row['name'], (1,))
            clone.Label = row['name']
            body.Tip = clone
            doc.recompute()
            if clone.Shape.isNull() or not clone.Shape.isValid():
                raise RuntimeError('Feature failed: ' + row['name'])
            visible(source['tip'], True)
            states.append({'body': body, 'objects': {}, 'names': {}, 'tip': clone, 'name': body.Label})

def radial(direction, start_angle):
    across = App.Vector(1, 0, 0)
    if direction.cross(across).Length > 1e-6:
        x = across - direction * direction.dot(across)
    else:
        x = direction.cross(App.Vector(0, 1, 0))
    x.normalize()
    angle = math.radians(start_angle)
    return x * math.cos(angle) + direction.cross(x) * math.sin(angle)

def closed_lines(obj, corners):
    for i, corner in enumerate(corners):
        obj.addGeometry(Part.LineSegment(corner, corners[(i + 1) % len(corners)]), False)
    for i in range(len(corners)):
        obj.addConstraint(Sketcher.Constraint('Coincident', i, 2, (i + 1) % len(corners), 1))

def constrain(obj, expression, *args):
    index = obj.addConstraint(Sketcher.Constraint(*args))
    if expression:
        param_set(obj, 'Constraints[%d]' % index, expression, 'a dimension of the coil section', (1,))

def repeat_coil(row, body, objects, names, tip):
    turns, pitch = quantity(row['turns']), quantity(row['pitch'])
    diameter, size = quantity(row['diameter']), quantity(row['section_size'])
    if not (0 < turns <= 10000 and pitch > 0 and diameter > 0 and size > 0):
        raise RuntimeError('Coil exceeds the macro limit')
    section, position = row.get('section', 'circular'), row.get('position', 0)
    depth = size * math.sqrt(3) / 2 if section == 'triangle' else size
    radius = diameter / 2 + position * depth / 2
    if radius <= depth / 2:
        raise RuntimeError('The coil section reaches its axis')
    up = vector(row.get('axis', [0, 0, 1]))
    if not up.Length > 1e-12:
        raise RuntimeError('The coil axis has no length')
    up.normalize()
    if row.get('reversed'):
        up = -up
    x = radial(up, quantity(row.get('start_angle', '0 deg')))
    profile_sketch = body.newObject('Sketcher::SketchObject', 'CoilSection')
    profile_sketch.Placement = App.Placement(vector(row['base']), App.Rotation(x, up, x.cross(up), 'ZXY'))
    bound = parameter(row, 'diameter') or parameter(row, 'section_size')
    wide = term(row, 'section_size', size, 'mm')
    out = '(%s) / 2 + (%d) * (%s) / 2' % (term(row, 'diameter', diameter, 'mm'), position, wide)
    half = size / 2
    if section == 'circular':
        circle = profile_sketch.addGeometry(Part.Circle(App.Vector(radius, 0, 0), App.Vector(0, 0, 1), half), False)
        constrain(profile_sketch, None, 'PointOnObject', circle, 3, -1)
        constrain(profile_sketch, out if bound else None, 'DistanceX', -1, 1, circle, 3, radius)
        constrain(profile_sketch, wide if parameter(row, 'section_size') else None, 'Diameter', circle, size)
    elif section == 'square':
        closed_lines(profile_sketch, [App.Vector(radius + a * half, b * half, 0) for a, b in ((-1, -1), (1, -1), (1, 1), (-1, 1))])
        for line, kind in enumerate(('Horizontal', 'Vertical', 'Horizontal', 'Vertical')):
            constrain(profile_sketch, None, kind, line)
        follows = parameter(row, 'section_size')
        constrain(profile_sketch, wide if follows else None, 'DistanceX', 0, 1, 0, 2, size)
        constrain(profile_sketch, wide if follows else None, 'DistanceY', 1, 1, 1, 2, size)
        constrain(profile_sketch, '%s - (%s) / 2' % (out, wide) if bound else None, 'DistanceX', -1, 1, 0, 1, radius - half)
        constrain(profile_sketch, '-(%s) / 2' % wide if follows else None, 'DistanceY', -1, 1, 0, 1, -half)
    else:
        deep = depth / 2
        closed_lines(profile_sketch, [App.Vector(radius - deep, 0, 0), App.Vector(radius + deep, -half, 0),
                                      App.Vector(radius + deep, half, 0)])
    doc.recompute()
    visible(profile_sketch, False)
    if tip:
        body.Tip = tip
    cut = row.get('operation', 'join') == 'cut'
    obj = body.newObject('PartDesign::' + ('Subtractive' if cut else 'Additive') + 'Helix', 'Coil')
    obj.Profile = profile_sketch
    obj.ReferenceAxis = (profile_sketch, ['V_Axis'])
    obj.Mode = 'pitch-turns-angle'
    obj.Pitch = pitch
    obj.Turns = turns
    obj.LeftHanded = row.get('clockwise', False)
    for key, prop in (('pitch', 'Pitch'), ('turns', 'Turns')):
        if parameter(row, key):
            param_set(obj, prop, 'abs%s' % parameter(row, key), '%s of %s' % (key, row['name']), (1,))
    obj.Label = row['name']
    return repeat_done(obj, row, body, objects, names, tip)

def repeat_loft(row, body, objects, names, tip):
    # A profile and a point the loft closes to.
    pointed = [s for s in row['sections'] if 'point' in s]
    others = [s for s in row['sections'] if 'point' not in s]
    base = profile(others[0], body, objects)
    data = objects[('data', pointed[0]['sketch'])]['sketch']['points']
    found = [p for p in data if p.get('id') == pointed[0]['point']]
    if len(found) != 1:
        raise RuntimeError('The point the loft closes to is missing')
    apex = body.newObject('Sketcher::SketchObject', 'LoftPoint')
    apex.Placement = objects[pointed[0]['sketch']].Placement
    apex.addGeometry(Part.Point(App.Vector(*found[0]['pos'], 0)), False)
    doc.recompute()
    visible(apex, False)
    if tip:
        body.Tip = tip
    cut = row.get('operation', 'join') == 'cut'
    obj = body.newObject('PartDesign::' + ('Subtractive' if cut else 'Additive') + 'Loft', 'Feature')
    obj.Profile = base
    obj.Sections = [apex]
    obj.Ruled, obj.Closed = True, False
    obj.Label = row['name']
    return repeat_done(obj, row, body, objects, names, tip)

def twist_guide(row, selected, path, data):
    # A helix beside a straight path turns the profile evenly from one end to the other.
    curve = [c for c in data['sketch']['curves'] if c['id'] == row['path'][0]][0]
    ends = [path.Placement.multVec(App.Vector(*data['sketch']['points'][curve[key]]['pos'], 0)) for key in ('a', 'b')]
    normal = selected.Placement.Rotation.multVec(App.Vector(0, 0, 1))
    on_plane = [abs((end - selected.Placement.Base).dot(normal)) for end in ends]
    if on_plane[1] < on_plane[0]:
        ends, on_plane = ends[::-1], on_plane[::-1]
    along = ends[1] - ends[0]
    length = along.Length
    if on_plane[0] > 1e-6 or length <= 1e-6 or abs(along.dot(normal)) < length * (1 - 1e-9):
        raise RuntimeError('A twisted sweep must run square to its profile, from the profile')
    twist = quantity(row['twist'])
    if not 0 < abs(twist) <= 3600:
        raise RuntimeError('This twist is not supported yet')
    helix = doc.addObject('Part::Helix', 'TwistGuide')
    helix.Radius = 10
    helix.Height = length
    helix.Pitch = length * 360 / abs(twist)
    helix.LocalCoord = 1 if twist < 0 else 0
    helix.Placement = App.Placement(ends[0], App.Rotation(App.Vector(0, 0, 1), along))
    if parameter(row, 'twist'):
        param_set(helix, 'Pitch', '(%.17g mm) * (360 deg) / abs%s' % (length, parameter(row, 'twist')), 'the twist of ' + row['name'], (1,))
    attach(helix)
    doc.recompute()
    visible(helix, False)
    return helix

def keeps_square(direction, path, edges):
    # SolidCraft keeps the direction's shadow on the profile where it started. That is the plain
    # square-to-the-path sweep only while the shadow turns with the path, which is so for a
    # direction square to the path's plane, or one in that plane that never runs along the path.
    fixed = vector(direction)
    if not fixed.Length > 1e-12:
        return False
    fixed.normalize()
    across = path.Placement.Rotation.multVec(App.Vector(0, 0, 1))
    first = None
    for name in edges:
        edge = path.Shape.getElement(name)
        for i in range(33):
            at = edge.FirstParameter + (edge.LastParameter - edge.FirstParameter) * i / 32
            along = edge.tangentAt(at)
            shadow = fixed - along * fixed.dot(along)
            if shadow.Length < 1e-6:
                return False
            shadow.normalize()
            side = across.cross(along)
            # An edge may run either way; which way does not change the shadow.
            seen = (shadow.dot(across), abs(shadow.dot(side)))
            first = first or seen
            if abs(seen[0] - first[0]) > 1e-9 or abs(seen[1] - first[1]) > 1e-9:
                return False
    return True

def repeat_sweep(row, body, objects, names, tip):
    selected = profile(row, body, objects)
    path = objects[row['path_sketch']]
    data = objects[('data', row['path_sketch'])]
    curves = [c for c in data['sketch']['curves'] if not c.get('construction')]
    indices = dict((c['id'], i + 1) for i, c in enumerate(curves))
    edges = ['Edge%d' % indices[curve] for curve in row['path']]
    orientation = row.get('orientation')
    guide = twist_guide(row, selected, path, data) if 'twist' in row else None
    if isinstance(orientation, dict) and not keeps_square(orientation['direction'], path, edges):
        raise RuntimeError('This fixed sweep direction is not supported yet')
    if tip:
        body.Tip = tip
    cut = row.get('operation', 'join') == 'cut'
    obj = body.newObject('PartDesign::' + ('Subtractive' if cut else 'Additive') + 'Pipe', 'Feature')
    obj.Profile = selected
    obj.Spine = (path, edges)
    obj.Transition = 0
    if guide:
        obj.Mode = 'Auxiliary'
        obj.AuxiliarySpine = (guide, ['Edge1'])
        obj.AuxiliaryCurvilinear = False
    elif orientation == 'parallel':
        obj.Mode = 'Fixed'
    obj.Label = row['name']
    return repeat_done(obj, row, body, objects, names, tip)

def surface_points(face, across):
    u0, u1, v0, v1 = face.ParameterRange
    for i in range(across):
        for j in range(across):
            u, v = u0 + (u1 - u0) * (i + 0.137) / across, v0 + (v1 - v0) * (j + 0.311) / across
            if face.isPartOfDomain(u, v):
                yield face.valueAt(u, v)

def covering_points(shape, across):
    # Points inside and on the rim of every face; a face that yields none inside is refused.
    for face in shape.Faces:
        fine, inside = across, []
        while not inside and fine <= 64:
            inside = list(surface_points(face, fine))
            fine *= 2
        if not inside:
            raise RuntimeError('A face could not be sampled, so the shapes are not compared')
        yield from inside
        for edge in face.Edges:
            if not edge.Degenerated:
                for i in range(5):
                    yield edge.valueAt(edge.FirstParameter + (edge.LastParameter - edge.FirstParameter) * i / 4)

def compare_measured(rebuilt, original, expected):
    # FreeCAD's booleans do not hold on helical and some swept faces, so a coil or a curved
    # sweep is compared by what SolidCraft measured, and by how far points on either surface are from the other.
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
    faces = max(len(rebuilt.Faces), len(original.Faces))
    if faces > 400:
        raise RuntimeError('A coil or sweep on a part with this many faces is not compared yet')
    across = max(4, min(12, int((2000 / max(faces, 1)) ** 0.5)))
    for one, other in ((rebuilt, original), (original, rebuilt)):
        skin = Part.makeCompound(other.Faces)
        for point in covering_points(one, across):
            if skin.distToShape(Part.Vertex(point))[0] > 1e-3:
                raise RuntimeError('Rebuilt surface differs from original STEP')

def compare_original(rebuilt, original):
    try:
        _plain_compare(rebuilt, original)
    except Exception:
        if repeat_expected is None:
            raise
        compare_measured(rebuilt, original, repeat_expected)
