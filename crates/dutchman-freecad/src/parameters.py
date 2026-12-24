# The design's parameters as a spreadsheet, and the settings that follow them.
import re
# Each component's script runs this again, and they all share one sheet.
param_built = globals().get('param_built')
param_aliases = globals().get('param_aliases', [])
param_sheet_obj = globals().get('param_sheet_obj')

def param_note(text):
    App.Console.PrintWarning('Parameters: ' + text + '\n')

def param_text(text):
    # `$n$` is the parameter in row n of the table.
    return re.sub(r'\$(\d+)\$', lambda m: param_sheet_obj.Name + '.' + param_aliases[int(m.group(1))], text)

def param_cell(text):
    return re.sub(r'\$(\d+)\$', lambda m: param_aliases[int(m.group(1))], text)

def param_close(a, b):
    return abs(a - b) <= 1e-9 * max(1.0, abs(b))

def param_alias(sheet, cell, name, number):
    # FreeCAD refuses names of units, constants, and cells (`d1` is one).
    for alias in (name, 'p_' + name, 'parameter%d' % number):
        try:
            sheet.setAlias(cell, alias)
            return alias
        except Exception:
            continue
    raise RuntimeError('No cell name could be given to the parameter ' + name)

def param_sheet(rows):
    # One sheet for the document: components share the design's parameters.
    global param_built, param_aliases, param_sheet_obj
    if param_built == rows:
        return
    sheet = doc.addObject('Spreadsheet::Sheet', 'Parameters')
    sheet.Label = 'Parameters'
    for column, title in zip('ABCD', ('Name', 'Value', 'Saved expression', 'Comment')):
        sheet.set(column + '1', title)
    aliases = []
    for number, row in enumerate(rows):
        line = number + 2
        for column, key in (('A', 'name'), ('C', 'expression'), ('D', 'comment')):
            if row.get(key):
                sheet.set('%s%d' % (column, line), "'" + row[key])
        aliases.append(param_alias(sheet, 'B%d' % line, row['name'], number))
    param_built, param_aliases, param_sheet_obj = rows, aliases, sheet
    for number, row in enumerate(rows):
        cell = 'B%d' % (number + 2)
        if row.get('formula') is not None:
            sheet.set(cell, '=' + param_cell(row['formula']))
        elif row.get('literal') is not None:
            sheet.set(cell, '=' + row['literal'])
        else:
            sheet.set(cell, "'" + row['expression'])
    doc.recompute()
    # A cell that does not give what SolidCraft gave holds the number instead.
    for number, row in enumerate(rows):
        if row.get('formula') is None or row.get('value') is None:
            continue
        cell = 'B%d' % (number + 2)
        try:
            found = sheet.get(cell)
            found = float(getattr(found, 'Value', found))
        except Exception:
            found = None
        if found is None or not param_close(found, row['value']):
            sheet.set(cell, '=' + row['literal'])
            param_note('%s holds a number, because FreeCAD works out its formula differently' % row['name'])
            doc.recompute()

def param_value(obj, path):
    if path.startswith('Constraints['):
        constraint = obj.Constraints[int(path[12:-1])]
        return math.degrees(constraint.Value) if constraint.Type == 'Angle' else constraint.Value
    if path.startswith('Placement.Base.'):
        return getattr(obj.Placement.Base, path[-1])
    if path.startswith('Base.'):
        return getattr(obj.Base, path[-1])
    value = getattr(obj, path)
    return float(getattr(value, 'Value', value))

def param_set(obj, path, text, what, factors=(1, -1)):
    # Ties a property to the sheet, only when the sheet gives the value it already has.
    try:
        current = param_value(obj, path)
        found = obj.evalExpression(text)
        found = float(getattr(found, 'Value', found))
        for factor in factors:
            if param_close(found * factor, current):
                expression = text if factor == 1 else '(%s) * (%r)' % (text, factor)
                obj.setExpression(path, expression)
                return True
        param_note('%s stays a number: FreeCAD gets %.12g from its formula and not %.12g' % (what, found * factors[0], current))
    except Exception as error:
        param_note('%s stays a number: %s' % (what, error))
    return False

def param_move(obj, text, what):
    # The whole placement of a moved body.
    try:
        found = obj.evalExpression(text).toMatrix()
        current = obj.Placement.toMatrix()
        if all(param_close(a, b) for a, b in zip(found.A, current.A)):
            obj.setExpression('Placement', text)
        else:
            param_note('%s stays a number: FreeCAD gets another placement from its formula' % what)
    except Exception as error:
        param_note('%s stays a number: %s' % (what, error))

def param_expressions(obj, start):
    return [path for path, _ in obj.ExpressionEngine if path.lstrip('.').startswith(start)]

def param_clear(obj, start, why):
    found = param_expressions(obj, start)
    for path in found:
        obj.setExpression(path, None)
    if found:
        param_note('%s stays a number: %s' % (obj.Label, why))

def param_targets(row, key, made, objects):
    # The properties that the setting `key` of the step `row` became.
    def of(*types):
        return [obj for obj in made if obj.TypeId in ['PartDesign::' + t for t in types]]
    def on(found, name, factors=(1, -1)):
        return [(obj, name, factors) for obj in found]
    kind = row['type']
    axis = {'0': 'x', '1': 'y', '2': 'z'}
    group, _, last = key.rpartition('/')
    if group == 'plane' and kind == 'mirror':
        found = [o for o in made if o.TypeId == 'PartDesign::Plane']
        mirrored = [o for o in made if o.TypeId == 'Part::Mirroring']
        return on(found, 'Placement.Base.' + axis[last], (1,)) + on(mirrored, 'Base.' + axis[last], (1,))
    if group == 'plane' and kind == 'split':
        return on(of('SubtractiveBox'), 'Placement.Base.' + axis[last], (1,))
    if group == 'plane':
        # A sketch hung from a construction plane moves with that plane.
        datum = row.get('ends', {}).get('datum')
        found = [objects[('plane', datum['feature'])]] if datum else of_sketches(made)
        return on(found, 'Placement.Base.' + axis[last], (1,))
    if kind == 'extrude':
        pads = of('Pad', 'Pocket')
        if key == 'extent/distance':
            return on([o for o in pads if o.Type == 'Length'], 'Length')
        if key == 'extent/distance2':
            return on(pads, 'Length2')
        if key == 'extent/taper':
            return on(pads, 'TaperAngle')
        if key == 'extent/taper2':
            return on(pads, 'TaperAngle2')
        if key == 'extent/to_offset':
            return on([o for o in pads if o.Type == 'UpToFace'], 'Offset')
        if key == 'thin/thickness':
            return on([o for o in made if o.TypeId == 'Part::Offset2D'], 'Value', (1, -1, 0.5, -0.5))
    if kind == 'revolve':
        return on(of('Revolution', 'Groove'), 'Angle')
    if kind == 'saved_fillet':
        rounds = of('Fillet')
        if key == 'radius' and not row.get('edge_radii'):
            return on(rounds, 'Radius')
        if group == 'edge_radii':
            radius = quantity(row['edge_radii'][int(last)])
            same = set(text for other, text in row['bind'].items()
                       if other.startswith('edge_radii/') and quantity(row['edge_radii'][int(other[11:])]) == radius)
            if len(same) != 1:
                return []
            return on([o for o in rounds if param_close(o.Radius.Value, radius)], 'Radius')
        return []
    if kind == 'saved_chamfer':
        return on(of('Chamfer'), {'distance': 'Size', 'distance2': 'Size2', 'angle': 'Angle'}[key])
    if kind == 'shell':
        # A closed shell is the offset behind its Booleans.
        return on(of('Thickness'), 'Value') + on([o for o in made if o.TypeId == 'Part::Offset'], 'Value')
    if kind == 'draft':
        return on(of('Draft'), 'Angle')
    if kind == 'offset_face':
        return on(of('Pad', 'Pocket'), 'Length')
    if kind == 'hole':
        name = {'diameter': 'Diameter', 'depth': 'Depth', 'hole/cb_diameter': 'HoleCutDiameter',
                'hole/cb_depth': 'HoleCutDepth', 'hole/cs_diameter': 'HoleCutDiameter',
                'hole/cs_angle': 'HoleCutCountersinkAngle', 'hole/tip_angle': 'DrillPointAngle'}[key]
        return on(of('Hole'), name)
    if kind in ('sphere', 'torus'):
        solids = [o for o in made if o.TypeId.startswith('PartDesign::') and o.TypeId.endswith(kind.title())]
        if group == 'center':
            return on(solids, 'Placement.Base.' + axis[last], (1,))
        return on(solids, {'radius': 'Radius', 'major': 'Radius1', 'minor': 'Radius2'}[key])
    return []

def of_sketches(made):
    return [obj for obj in made if obj.TypeId == 'Sketcher::SketchObject']

def param_copies(row, made, objects):
    # Sketches that a step copied from a tied one: they move with it, and their shapes cannot.
    wanted = row.get('points', {}).get('sketch', row.get('sketch'))
    source = objects.get(wanted) if isinstance(wanted, int) else None
    if source is None:
        return
    for copy in of_sketches(made):
        if copy == source or not copy.Name.startswith(('HoleCenters', 'SelectedProfile')):
            continue
        param_clear(source, 'Constraints', 'a later step uses a copy of this sketch, which would not follow')
        # A copy that already follows the model is not bound a second time.
        if param_expressions(source, 'Placement') and not param_expressions(copy, 'Placement'):
            for letter in 'xyz':
                offset = getattr(copy.Placement.Base, letter) - getattr(source.Placement.Base, letter)
                param_set(copy, 'Placement.Base.' + letter, '%s.Placement.Base.%s + (%.17g mm)' % (source.Name, letter, offset),
                          row['name'], (1,))

def param_after(row, before, objects):
    made = [obj for obj in doc.Objects if obj.Name not in before]
    param_copies(row, made, objects)
    bound = row.get('bind')
    if not bound or row.get('repeat'):
        return
    if row['type'] == 'thread':
        thread_follow(row, made)
    for key, text in sorted(bound.items() if row['type'] != 'thread' else []):
        what = '%s of %s' % (key, row['name'])
        if key == 'motion':
            for obj in made:
                if obj.TypeId == 'PartDesign::FeatureBase':
                    param_move(obj, param_text(text), what)
            continue
        targets = param_targets(row, key, made, objects)
        if not targets:
            param_note('%s stays a number: the step has no property for it' % what)
        for obj, path, factors in targets:
            formula = param_text(text)
            if row['type'] == 'split':
                # The cutting box stands a fixed step from the plane.
                index = 'xyz'.index(path[-1])
                step = param_value(obj, path) - row['plane']['plane']['origin'][index]
                formula = '%s + (%.17g mm)' % (formula, step)
            param_set(obj, path, formula, what, factors)
    doc.recompute()
    for obj in made:
        if 'Invalid' in obj.State:
            raise RuntimeError('Feature failed: ' + row['name'])

def param_wraps(function):
    function.param_wrapper = True
    return function

def param_install():
    # Each component's script sets `rebuild` and `rebuild_bodies` anew; the rest stay wrapped.
    names = globals()

    def wrap(name, make):
        inner = names.get(name)
        if inner is not None and not getattr(inner, 'param_wrapper', False):
            names[name] = param_wraps(make(inner))

    def rebuilding(inner):
        def rebuild(row, body, objects, names, tip):
            before = set(obj.Name for obj in doc.Objects)
            result = inner(row, body, objects, names, tip)
            param_after(row, before, objects)
            return result
        return rebuild

    def placing(inner):
        def rebuild_bodies(row, states, sketch_rows):
            before = set(obj.Name for obj in doc.Objects)
            inner(row, states, sketch_rows)
            if row['type'] in ('move', 'mirror', 'split'):
                param_after(row, before, {})
        return rebuild_bodies

    def constraining(inner):
        def add_constraint(obj, constraint, points):
            count = obj.ConstraintCount
            inner(obj, constraint, points)
            text = constraint.get('bind')
            if text is None or obj.ConstraintCount != count + 1:
                return
            text = param_text(text)
            if constraint['type'] == 'angle' and constraint.get('flip'):
                text = '(%s) + 180 deg' % text
            param_set(obj, 'Constraints[%d]' % count, text, 'a dimension of ' + obj.Label)
        return add_constraint

    def moving(inner):
        def ends_move(sketch_object, offset):
            # A sketch on a face keeps its tie, to which `places.py` adds the offset.
            if sketch_object.Name not in globals().get('places_held', ()):
                param_clear(sketch_object, 'Placement', 'its start offset would not follow')
            inner(sketch_object, offset)
        return ends_move

    def sketching(inner):
        def sketch(row, body):
            found = [c for c in row['sketch']['constraints'] if 'bind' in c]
            obj = inner(row, body)
            if found and not obj.FullyConstrained:
                param_note('%s is not fully constrained, so after a change it may settle differently than in SolidCraft' % row['name'])
            return obj
        return sketch

    wrap('rebuild', rebuilding)
    wrap('rebuild_bodies', placing)
    wrap('add_constraint', constraining)
    wrap('ends_move', moving)
    wrap('sketch', sketching)
