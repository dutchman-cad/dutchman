
plain_kinds_bodies = rebuild_bodies

def kinds_point(row):
    # A saved point on the body the step works on.
    for key in ('faces', 'vertices', 'edges'):
        if row.get(key):
            return vector(row[key][0])
    return vector(row['face'] if 'face' in row else row['position'])

def kinds_owner(row, states):
    if row.get('body'):
        return named_body(states, row['body'], row)
    found = states
    if len(states) > 1:
        if row['type'] in ('parting_draft', 'two_sided_revolve'):
            found = []
        else:
            probe = Part.Vertex(kinds_point(row))
            found = [s for s in states if s['tip'] is not None and s['tip'].Shape.distToShape(probe)[0] < 1e-6]
    if len(found) != 1:
        raise RuntimeError('Which body this works on is not clear: ' + row['name'])
    return found[0]

def kinds_boundary_fill(row, states):
    tools = [named_body(states, name, row) for name in row['tools']]
    solids = [tool['tip'].Shape for tool in tools]
    whole = Part.makeCompound(solids).BoundBox
    size = 4 * whole.DiagonalLength + 10
    cutters = []
    for value in row.get('planes', []):
        origin, normal = kinds_frame(value)
        middle = whole.Center - normal * (whole.Center - origin).dot(normal)
        cutters.append(kinds_half_space(middle, normal, size).Faces)
    faces = [min(found, key=lambda f: abs((f.CenterOfMass - whole.Center).Length)) for found in cutters]
    others = solids[1:] + faces
    pieces = solids[0].generalFuse(others)[0].Solids if others else solids[0].Solids
    cells = []
    for point in row['cells']:
        found = [s for s in pieces if s.isInside(vector(point), 1e-7, False)]
        if len(found) != 1:
            raise RuntimeError('A picked cell is not inside one of the tool bodies: ' + row['name'])
        if not any(found[0].isSame(cell) for cell in cells):
            cells.append(found[0])
    shape = cells[0].fuse(cells[1:]).removeSplitter() if len(cells) > 1 else cells[0]
    if len(shape.Solids) != 1:
        raise RuntimeError('A fill of separate cells is not supported yet: ' + row['name'])
    holder = doc.addObject('Part::Feature', 'FilledCells')
    holder.Label = row['name']
    attach(holder)
    holder.Shape = shape.Solids[0]
    visible(holder, False)
    label = (row.get('body_names') or [fallback_label])[0]
    state = body_on(label, holder, (row.get('body_names') or [None])[0], row)
    if row.get('remove_tools'):
        for tool in tools:
            states.remove(tool)
            visible(tool['body'], False)
    states.append(state)

def kinds_frame_members(row, states, sketch_rows):
    # Each picked line is a body of its own.
    taken = [s.get('name') for s in states]
    for line in row['lines']:
        label = (row.get('names') or {}).get(line) or line
        number = 2
        while label in taken:
            label = '%s (%d)' % ((row.get('names') or {}).get(line) or line, number)
            number += 1
        taken.append(label)
        state = body_state(label)
        state['name'] = label
        rebuild(sketch_rows[row['path_sketch']], state['body'], state['objects'], state['names'], None)
        kinds_member_ends(row, state['objects'])
        shape = kinds_member(row, state['objects'], line)
        state['tip'] = kinds_keep(dict(row, name=label), state['body'], state['objects'], state['names'], None, shape)
        states.append(state)

def rebuild_bodies(row, states, sketch_rows):
    if not row.get('kinds'):
        return plain_kinds_bodies(row, states, sketch_rows)
    kind = row['type']
    if kind == 'boundary_fill':
        return kinds_boundary_fill(row, states)
    if kind == 'frame_member':
        return kinds_frame_members(row, states, sketch_rows)
    if kind == 'surface_extrude':
        data = {('data', row['sketch']): sketch_rows[row['sketch']]}
        kinds_surface_extrude(row, None, data, {}, None)
        return
    guides = [guide['sketch'] for guide in row.get('guides', [])]
    new = row.get('operation') == 'new_body' or not states
    if new:
        state = body_state((row.get('body_names') or [fallback_label])[0])
        states.append(state)
        state['name'] = (row.get('body_names') or [None])[0]
    elif kind in ('loft', 'sweep') and len(states) > 1:
        raise RuntimeError('A guided step on a part of several bodies is not supported yet: ' + row['name'])
    else:
        state = states[0] if kind in ('loft', 'sweep') else kinds_owner(row, states)
    for sketch_id in guides:
        if sketch_id not in state['objects']:
            rebuild(sketch_rows[sketch_id], state['body'], state['objects'], state['names'], state['tip'])
    body_apply(row, state, sketch_rows)
