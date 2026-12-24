
plain_more_bodies = rebuild_bodies

def more_states_at(states, point):
    return [state for state in states
            if state['tip'] is not None and more_flat_faces(state['tip'].Shape, point)]

def more_owner(row, states, sketch_rows):
    # The one body a step on a face or between walls works on.
    named = row.get('body') or (row.get('targets') or row.get('only_bodies') or [None])[0]
    if row['type'] == 'emboss':
        named = row['face'].get('body') or named
    if named:
        return named_body(states, named, row)
    if row['type'] == 'dome':
        found = more_states_at(states, vector(row['face']))
    else:
        found = states
    if len(found) != 1:
        raise RuntimeError('Which body this works on is not clear: ' + row['name'])
    return found[0]

def step_scale(row, states):
    origin = vector(row.get('origin') or [0, 0, 0])
    factors = [quantity(f) for f in row.get('factors') or [row['factor']] * 3]
    if any(f <= 0 for f in factors):
        raise RuntimeError('A scale factor of zero or less is not supported yet: ' + row['name'])
    for name in row['bodies']:
        source = named_body(states, name, row)
        matrix = App.Matrix()
        matrix.move(origin * -1)
        matrix.scale(*factors)
        matrix.move(origin)
        if max(factors) == min(factors):
            shape = source['tip'].Shape.copy()
            shape.scale(factors[0], origin)
        else:
            shape = source['tip'].Shape.transformGeometry(matrix)
        scaled = doc.addObject('Part::Feature', 'Scaled')
        scaled.Label = row['name']
        attach(scaled)
        scaled.Shape = shape
        checked(scaled, row)
        visible(scaled, False)
        state = body_on(source['body'].Label, scaled, source['name'], row)
        visible(source['body'], False)
        states[states.index(source)] = state

def step_grown_cut(row, states):
    target = named_body(states, row['target'], row)
    grow = quantity(row['offset'])
    bodies = []
    for name in row['tools']:
        tool = named_body(states, name, row)
        # Grown with sharp edges, as SolidCraft grows it; the tool itself is not changed.
        grown = doc.addObject('Part::Offset', 'Grown')
        attach(grown)
        grown.Source = snapshot(tool, row)
        grown.Value = grow
        grown.Join = 'Intersection'
        checked(grown, row)
        visible(grown, False)
        bodies.append(body_on(tool['body'].Label + ' (grown)', grown, None, row)['body'])
        if not row.get('keep_tools'):
            states.remove(tool)
            visible(tool['body'], False)
    obj = step_body(target, 'PartDesign::Boolean', 'Boolean')
    obj.setObjects(bodies)
    obj.Type = 'Cut'
    add_tip(target, obj, row)
    for body in bodies:
        visible(body, False)

def rebuild_bodies(row, states, sketch_rows):
    kind = row['type']
    if kind == 'scale':
        step_scale(row, states)
    elif kind == 'combine' and row.get('offset') is not None:
        step_grown_cut(row, states)
    elif kind in ('dome', 'emboss', 'rib'):
        body_apply(row, more_owner(row, states, sketch_rows), sketch_rows)
    elif kind == 'import':
        states.append(body_state((row.get('body_names') or [fallback_label])[0]))
        body_apply(row, states[-1], sketch_rows)
        states[-1]['name'] = (row.get('body_names') or [None])[0]
    else:
        plain_more_bodies(row, states, sketch_rows)
