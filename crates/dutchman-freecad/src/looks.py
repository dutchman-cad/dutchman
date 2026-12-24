
def dutchman_property(obj, kind, name, value):
    if name not in obj.PropertiesList:
        obj.addProperty(kind, name, 'SolidCraft', '')
    setattr(obj, name, value)

def dutchman_owner(obj, solid, bodies):
    # The body a solid is: by SolidCraft's measures of it, else by its name.
    if len(bodies) == 1:
        return bodies[0]
    near = 1e-3 + 1e-6 * solid.BoundBox.DiagonalLength
    found = [body for body in bodies
             if body['volume'] is not None
             and abs(solid.Volume - body['volume']) <= max(abs(body['volume']), 1.0) * 1e-5
             and solid.CenterOfMass.distanceToPoint(App.Vector(*body['center'])) <= near]
    if len(found) != 1:
        found = [body for body in bodies if body['name'] == obj.Label]
    return found[0] if len(found) == 1 else None

def dutchman_face(shape, point):
    # The one face through a point, or None.
    at = App.Vector(*point)
    vertex = Part.Vertex(at)
    found = []
    for index, face in enumerate(shape.Faces):
        box = face.BoundBox
        box.enlarge(1e-3)
        if box.isInside(at) and face.distToShape(vertex)[0] <= 1e-4:
            found.append(index)
    return found[0] if len(found) == 1 else None

def dutchman_paint(obj, body, placed):
    painted = {}
    if body['faces']:
        shape = obj.Shape
        for number, face in enumerate(body['faces']):
            for point in face['points']:
                index = dutchman_face(shape, point)
                if index is not None:
                    painted[index] = (tuple(face['color']), face['alpha'])
                    placed.add((body['name'], number))
    color = None if body['color'] is None else tuple(body['color'])
    alpha = body['alpha']
    if color is not None:
        dutchman_property(obj, 'App::PropertyColor', 'SolidCraftColor', color)
    if alpha < 1:
        dutchman_property(obj, 'App::PropertyPercent', 'SolidCraftTransparency', int(round(100 * (1 - alpha))))
    # What a face without a color of its own shows.
    plain = (color or (0.8, 0.8, 0.8), alpha)
    faces = []
    if painted:
        faces = [painted.get(index, plain) for index in range(len(obj.Shape.Faces))]
        dutchman_property(obj, 'App::PropertyColorList', 'SolidCraftFaceColors',
                          [rgb + (opacity,) for rgb, opacity in faces])
    if body['material'] is not None:
        dutchman_property(obj, 'App::PropertyString', 'SolidCraftMaterial', body['material'])
        dutchman_property(obj, 'App::PropertyDensity', 'SolidCraftDensity', '%r kg/m^3' % body['density'])
    if App.GuiUp and (color is not None or alpha < 1 or painted):
        def look(rgb, opacity):
            material = App.Material()
            material.DiffuseColor = rgb + (1.0,)
            material.Transparency = 1 - opacity
            return material
        looks = [look(*face) for face in faces] or [look(*plain)]
        # A PartDesign Body is drawn by its last feature.
        tip = getattr(obj, 'Tip', None)
        for target in [obj] + ([tip] if tip is not None else []):
            target.ViewObject.ShapeAppearance = looks

def dutchman_dress(obj, body, placed):
    dutchman_paint(obj, body, placed)
    if obj.Visibility:
        obj.Label = body['name']
        if body['hidden']:
            visible(obj, False)

def dutchman_apply(before, looks):
    bodies = looks['bodies']
    made = [obj for obj in doc.Objects if obj.Name not in before]
    targets = [obj for obj in made if obj.TypeId == 'PartDesign::Body']
    placed, matched = set(), set()
    for obj in targets:
        solids = obj.Shape.Solids
        owners = [dutchman_owner(obj, solid, bodies) for solid in solids]
        names = set(owner['name'] for owner in owners if owner is not None)
        if not names:
            continue
        matched.update(names)
        if len(names) == 1 and None not in owners:
            dutchman_dress(obj, owners[0], placed)
        elif obj.Visibility:
            # One shape holds several bodies: show each as an object of its own.
            for solid, owner in zip(solids, owners):
                piece = doc.addObject('Part::Feature', 'BodyOfShape')
                piece.Label = obj.Label
                attach(piece)
                piece.Shape = solid
                if owner is not None:
                    dutchman_dress(piece, owner, placed)
            visible(obj, False)
    if looks['component'] is not None:
        group = doc.addObject('App::Part', 'Component')
        group.Label = looks['component']
        attach(group)
        for obj in [o for o in doc.Objects if o.Name not in before and o != group]:
            if obj.TypeId in ('PartDesign::Body', 'Part::Feature', 'App::DocumentObjectGroup') and not obj.InList:
                group.addObject(obj)
    if looks['hidden'] and parents:
        visible(parents[-1], False)
    doc.recompute()
    lost = sum(1 for body in bodies for number in range(len(body['faces']))
               if (body['name'], number) not in placed)
    if lost:
        App.Console.PrintWarning('%d face colors were not placed: no single face is at their points; those faces keep the body color\n' % lost)
    unfound = [body['name'] for body in bodies if body['volume'] is not None and body['name'] not in matched]
    if unfound:
        App.Console.PrintWarning('The looks of these bodies were not applied, because no built body matches them: %s\n' % ', '.join(unfound))
    if not App.GuiUp and any(body['color'] is not None or body['faces'] or body['alpha'] < 1 for body in bodies):
        App.Console.PrintWarning('Without a window, colors and opacity are kept only as document properties; run the macro in the FreeCAD window to see them\n')

def dutchman_looks(before, looks):
    try:
        dutchman_apply(before, looks)
    except Exception as error:
        App.Console.PrintWarning('Colors and materials could not be applied: %s\n' % error)
