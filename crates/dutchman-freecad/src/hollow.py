
# A closed shell, which opens no face. PartDesign's Thickness needs a face to remove, so the
# walls are the difference from a 3D offset of the solid, as a Boolean in the Body. The offset
# keeps the thickness to change.

def shell_side(label, source):
    obj = doc.addObject('PartDesign::Body', 'ShellSide')
    obj.Label = label
    obj.BaseFeature = source
    attach(obj)
    doc.recompute()
    visible(obj, False)
    return obj

def shell_boolean(row, body, tip, other, operation):
    body.Tip = tip
    obj = body.newObject('PartDesign::Boolean', 'ClosedShell')
    obj.addObject(other)
    obj.Type = operation
    doc.recompute()
    if 'Invalid' in obj.State or obj.Shape.isNull() or not obj.Shape.isValid() or len(obj.Shape.Solids) != 1:
        raise RuntimeError('Feature failed: ' + row['name'])
    return obj

def closed_shell(row, body, tip):
    thickness = quantity(row['thickness'])
    outward = row.get('direction') == 'outside'
    if len(tip.Shape.Solids) != 1 or len(tip.Shape.Shells) != 1:
        raise RuntimeError('A closed shell of a solid that is already hollow or in several pieces is not supported yet')
    offset = doc.addObject('Part::Offset', 'ShellOffset')
    offset.Label = row['name'] + ' offset'
    offset.Source = tip
    offset.Value = thickness if outward else -thickness
    # Walls meet in sharp corners, as they do in the source.
    offset.Join = 'Intersection'
    attach(offset)
    doc.recompute()
    visible(offset, False)
    moved = offset.Shape
    if 'Invalid' in offset.State or moved.isNull() or not moved.isValid() or not moved.Solids:
        raise RuntimeError('This thickness leaves no shell: ' + row['name'])
    # An offset that is too deep turns inside out without any sign of failure.
    skin = Part.makeCompound(tip.Shape.Faces)
    for vertex in moved.Vertexes:
        if skin.distToShape(vertex)[0] < thickness - 1e-6:
            raise RuntimeError('This thickness leaves no hollow: ' + row['name'])
    larger = moved.Volume > tip.Shape.Volume
    if larger != outward:
        raise RuntimeError('This thickness leaves no hollow: ' + row['name'])
    walls = shell_side(row['name'] + ' outer' if outward else row['name'] + ' cavity', offset)
    obj = shell_boolean(row, body, tip, walls, 'Fuse' if outward else 'Cut')
    if outward:
        visible(obj, False)
        core = shell_side(row['name'] + ' core', tip)
        obj = shell_boolean(row, body, obj, core, 'Cut')
    return obj
