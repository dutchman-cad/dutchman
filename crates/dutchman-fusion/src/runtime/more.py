# Handlers for the steps after the basics. This file follows core.py in the generated script, so
# HANDLERS, Unsupported, and select_profiles are already defined there, and the runner names each
# feature, checks it, and records the bodies it made.
#
# Fusion calls marked "unverified" are not yet proven by a run on a real Fusion. Every handler
# refuses (and the runner brings in the finished shape) when such a call fails.
import math

_MORE_AXES = ((1.0, 0.0, 0.0), (0.0, 1.0, 0.0), (0.0, 0.0, 1.0))

# A saved "body" on a fillet, chamfer, shell, draft, or face step only narrows which body a point
# picks. A point here must pick one face or edge of the whole design, so it needs no narrowing.

# Keys every saved row may have that do not change the shape: identity, stored names, and the
# component the reader already grouped the rows by.
_MORE_COMMON = frozenset((
    'id', 'name', 'type', 'body_names', 'requested_body_names', 'param_names', 'edge_names',
    'face_names', 'plain_face_names', 'component', 'started_component', 'shell_piece_order',
    'kernel_piece_order', 'least_face_piece_order', 'name_kept_by', 'kept_names',
    'requested_kept_names', 'split_names', 'section_face_order', 'plate_face_history',
    'pattern_names_in_order'))


def _more_walk(what, record, carried, defaults=None):
    """Refuse any key of `record` that is neither carried nor at a value that changes nothing."""
    defaults = defaults or {}
    for key, value in record.items():
        if key in carried:
            continue
        if key in defaults and value in defaults[key]:
            continue
        raise Unsupported('%s field "%s" is not supported yet' % (what, key))


def _more_checked(kind, carried, defaults=None):
    """Walk every key of a handler's row first, and turn a failed API call into a refusal."""
    carried = frozenset(carried) | _MORE_COMMON
    defaults = dict(defaults or {})
    defaults.setdefault('suppressed', (False,))
    defaults.setdefault('participants', ([],))

    def wrap(function):
        def step(ctx, row):
            _more_walk(kind, row, carried, defaults)
            try:
                return function(ctx, row)
            except Unsupported:
                raise
            except (ArithmeticError, AttributeError, IndexError, KeyError, RuntimeError,
                    TypeError, ValueError) as error:
                raise Unsupported('the %s step failed: %r' % (kind, error))
        return step
    return wrap


def _more_healthy(ctx, feature):
    if feature is None:
        raise Unsupported('Fusion did not create the feature')
    fusion = ctx.adsk.fusion
    # A direct design has no health states, and reading one there raises.
    if (ctx.design.designType != fusion.DesignTypes.DirectDesignType
            and hasattr(feature, 'healthState')
            and feature.healthState != fusion.FeatureHealthStates.HealthyFeatureHealthState):
        raise Unsupported('Fusion reports the feature as not healthy')
    return feature


def _more_add(ctx, features, argument):
    return _more_healthy(ctx, features.add(argument))


def _more_ok(result):
    if result is False:
        raise Unsupported('Fusion did not accept the feature settings')
    return result


def _more_features(ctx, member):
    features = getattr(ctx.root.features, member, None)
    if features is None:
        raise Unsupported('this Fusion version has no %s' % member)
    return features


def _more_source(ctx, expression):
    """An expression to put inside a larger one."""
    return expression if isinstance(expression, str) else repr(expression)


def _more_negated(ctx, expression):
    return '-(%s)' % _more_source(ctx, expression)


# Vectors, in model mm.

def _more_add3(a, b, scale=1.0):
    return tuple(a[i] + b[i] * scale for i in range(3))


def _more_dot(a, b):
    return sum(a[i] * b[i] for i in range(3))


def _more_cross(a, b):
    return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])


def _more_unit(v):
    length = math.sqrt(_more_dot(v, v))
    if not length > 1e-12:
        raise Unsupported('a direction has no length')
    return tuple(c / length for c in v)


def _more_mm(point):
    """A Fusion point (cm) or vector as a tuple in mm."""
    return (point.x * 10, point.y * 10, point.z * 10)


def _more_dir(vector):
    return (vector.x, vector.y, vector.z)


def _more_close(a, b, tolerance=1e-3):
    return all(abs(a[i] - b[i]) <= tolerance for i in range(3))


def _more_numbers(ctx, coordinates, unit):
    return tuple(ctx.number(c, unit) for c in coordinates)


# Lookups.

def _more_seed(ctx, reference):
    table = ctx.names if isinstance(reference, str) else ctx.objects
    if reference not in table:
        raise Unsupported('the repeated feature "%s" was not found' % reference)
    return table[reference]


def _more_edges(ctx, row):
    """The picked edges, in the order of the row."""
    points = row['edges']
    refs = row.get('edge_refs') or []
    if refs and len(refs) != len(points):
        raise Unsupported('the stored edge references do not match the picked edges')
    if not points:
        raise Unsupported('no edges are picked')
    return [ctx.edge_at(point, refs[i] if refs else None) for i, point in enumerate(points)]


def _more_sketch(ctx, sketch_id):
    """What core.py kept of a sketch it drew, and the sketch's saved data."""
    if sketch_id not in ctx.sketches:
        raise Unsupported('sketch %s was not built' % sketch_id)
    info = ctx.sketches[sketch_id]
    return info, info.row['sketch']


def _more_point_index(data, reference):
    """A point id, or <curve>.start|end|center."""
    for index, point in enumerate(data['points']):
        if point['id'] == reference:
            return index
    curve_id, _, role = str(reference).rpartition('.')
    for curve in data.get('curves', []):
        if curve['id'] == curve_id:
            if curve.get('reversed'):
                role = {'start': 'end', 'end': 'start'}.get(role, role)
            key = {'start': 'a', 'end': 'b', 'center': 'c'}.get(role)
            if key in curve:
                return curve[key]
    raise Unsupported('the sketch point "%s" was not found' % reference)


def _more_point(ctx, sketch_id, reference):
    """The model position (mm) and the Fusion point of a saved sketch point."""
    info, data = _more_sketch(ctx, sketch_id)
    index = _more_point_index(data, reference)
    return tuple(info.model(data['points'][index]['pos'])), info.points[index]


def _more_sketch_curve(ctx, sketch_id, curve_id):
    info = _more_sketch(ctx, sketch_id)[0]
    found = [curve for curve, name in info.entities if name == curve_id]
    if len(found) != 1:
        raise Unsupported('the sketch curve "%s" was not found' % curve_id)
    return found[0]


def _more_profiles(ctx, sketch_id, selection):
    return select_profiles(ctx, _more_sketch(ctx, sketch_id)[0], selection)


def _more_path(ctx, curves):
    # Features.createPath without chaining takes exactly the listed curves (unverified for
    # several of them).
    return ctx.root.features.createPath(ctx.collection(curves), False)


def _more_sketch_path(ctx, sketch_id, entries):
    curves = []
    for entry in entries:
        if isinstance(entry, str):
            curves.append(_more_sketch_curve(ctx, sketch_id, entry))
        else:
            _more_walk('path entry', entry, ('sketch', 'curve'))
            curves.append(_more_sketch_curve(ctx, entry['sketch'], entry['curve']))
    if not curves:
        raise Unsupported('a path has no curves')
    return _more_path(ctx, curves)


def _more_axis(ctx, origin, direction):
    """An axis entity through `origin`, and the sign its own direction has against `direction`."""
    if _more_close(origin, (0, 0, 0)):
        entities = (ctx.root.xConstructionAxis, ctx.root.yConstructionAxis,
                    ctx.root.zConstructionAxis)
        for axis, entity in zip(_MORE_AXES, entities):
            along = _more_dot(axis, direction)
            if abs(abs(along) - 1) < 1e-9:
                return entity, (1 if along > 0 else -1)
    return ctx.line3d(list(origin), list(direction), 'Axis or direction'), 1


def _more_participants(ctx, row):
    """The bodies the step is limited to, or None for Fusion's own choice."""
    names = row.get('participants') or []
    if '*' in names:
        # Every body, including any Fusion would skip on its own.
        return [body for body in ctx.root.bRepBodies if body.isSolid] or None
    if names:
        return [ctx.body(name) for name in names]
    return ctx.participants(row)


# Fillet and chamfer.

@_more_checked('fillet', ('edges', 'edge_refs', 'radius', 'style', 'tangent_chain', 'edge_radii',
                          'body', 'overflow'),
               {'faces': ([],), 'fit': ('exact',), 'corner': ('rolling',), 'setbacks': ([],),
                'turn': ('mitre', 'auto')})
def step_fillet(ctx, row):
    # "body" only narrows the edge picks. "overflow" and an "auto" turn matter only where a round
    # outgrows a face. Fusion has its own answer there, and nothing here can set it, so the
    # runner's comparison of the finished volume, area, and bounding box is what catches it.
    edges = _more_edges(ctx, row)
    style = row.get('style') or {'type': 'constant'}
    kind = style.get('type')
    chain = row.get('tangent_chain', True)
    radii = row.get('edge_radii') or []
    if radii and (len(radii) != len(edges) or kind != 'constant'):
        raise Unsupported('per-edge radii do not match the picked edges')
    features = ctx.root.features.filletFeatures
    inp = features.createInput()
    sets = inp.edgeSetInputs
    if kind in ('constant', 'curvature'):
        _more_walk('fillet style', style, ('type',))
        groups = ([([edge], radius) for edge, radius in zip(edges, radii)] if radii
                  else [(edges, row['radius'])])
        for group_edges, radius in groups:
            group = _more_ok(sets.addConstantRadiusEdgeSet(
                ctx.collection(group_edges), ctx.value(radius, 'mm'),
                chain))
            if kind == 'curvature':
                types = ctx.adsk.fusion.SurfaceContinuityTypes
                group.continuity = types.CurvatureSurfaceContinuityType
    elif kind == 'chord':
        _more_walk('fillet style', style, ('type',))
        # addChordLengthEdgeSet is unverified.
        _more_ok(sets.addChordLengthEdgeSet(
            ctx.collection(edges), ctx.value(row['radius'], 'mm'), chain))
    elif kind == 'variable':
        _more_walk('variable fillet', style, ('type', 'radius2', 'start'),
                   {'mid': ([],), 'smooth': (False,)})
        for edge in edges:
            # tangentiallyConnectedEdges is unverified.
            if chain and len(list(edge.tangentiallyConnectedEdges)) > 1:
                raise Unsupported('a variable fillet along a tangent chain is not supported yet')
            # "radius" is at the end of each edge nearest "start".
            start = _more_numbers(ctx, style['start'], 'mm')
            away = [math.sqrt(sum((end[i] - start[i]) ** 2 for i in range(3)))
                    for end in (_more_mm(edge.startVertex.geometry),
                                _more_mm(edge.endVertex.geometry))]
            if abs(away[0] - away[1]) < 1e-3:
                raise Unsupported('which end of an edge the variable radius starts at cannot '
                                  'be told')
            first, last = row['radius'], style['radius2']
            if away[1] < away[0]:
                first, last = last, first
            _more_ok(sets.addVariableRadiusEdgeSet(
                ctx.collection([edge]), ctx.value(first, 'mm'), ctx.value(last, 'mm'),
                chain))
    else:
        raise Unsupported('a "%s" fillet is not supported yet' % kind)
    return _more_add(ctx, features, inp)


def _more_first_face(ctx, edge, point, flip):
    """The face that takes the first distance: the one facing up most, the other with flip."""
    faces = list(edge.faces)
    if len(faces) != 2:
        raise Unsupported('a chamfered edge does not lie between two faces')
    ups = []
    for face in faces:
        ok, normal = face.evaluator.getNormalAtPoint(ctx.point(point))
        if not ok:
            raise Unsupported('the direction of a chamfered face could not be read')
        ups.append(normal.z)
    if abs(ups[0] - ups[1]) < 1e-6:
        raise Unsupported('unequal chamfers where both faces face up alike are not supported yet')
    first = 0 if ups[0] > ups[1] else 1
    return faces[1 - first if flip else first]


def _more_mitre(ctx, inp, row, edges):
    """SolidCraft closes a chamfered corner with a miter."""
    types = getattr(ctx.adsk.fusion, 'ChamferCornerTypes', None)
    miter = getattr(types, 'MiterChamferCornerType', None)
    if miter is not None and hasattr(inp, 'cornerType'):
        inp.cornerType = miter  # unverified
        return
    # Without the setting, only a chamfer with no three-edge corner is sure to match.
    chamfered = {}
    for edge in edges:
        chain = [edge]
        if row.get('tangent_chain', True):
            chain += list(edge.tangentiallyConnectedEdges)  # unverified
        for one in chain:
            chamfered[one.entityToken] = one
    corners = {}
    for edge in chamfered.values():
        for vertex in (edge.startVertex, edge.endVertex):
            at = tuple(round(c, 4) for c in _more_mm(vertex.geometry))
            corners[at] = corners.get(at, 0) + 1
    if any(count >= 3 for count in corners.values()):
        raise Unsupported('three chamfered edges meet at a corner, and this Fusion version '
                          'cannot be told to miter it')


def _more_same_sides(edges, firsts):
    """SolidCraft keeps a two-size chamfer on one side along a tangent chain."""
    for i, edge in enumerate(edges):
        tangent = [other.entityToken for other in edge.tangentiallyConnectedEdges]
        for j, other in enumerate(edges):
            if j <= i or other.entityToken not in tangent:
                continue
            others = [g.entityToken for g in other.faces]
            shared = [f.entityToken for f in edge.faces if f.entityToken in others]
            if any((face == firsts[i]) != (face == firsts[j]) for face in shared):
                raise Unsupported('a two-size chamfer whose sides change along a tangent chain '
                                  'is not supported yet')


@_more_checked('chamfer', ('edges', 'edge_refs', 'distance', 'distance2', 'angle', 'flip', 'body',
                           'tangent_chain', 'measure'), {'corner': ('mitre',)})
def step_chamfer(ctx, row):
    # "body" only narrows the edge picks. "measure" only differs where the faces meet at a knife
    # edge. An equal chamfer is the same with and without "flip".
    distance = row['distance']
    distance2 = row.get('distance2')
    angle = row.get('angle')
    chain = row.get('tangent_chain', True)
    if distance2 is not None and angle is not None:
        raise Unsupported('a chamfer has both a second distance and an angle')
    features = ctx.root.features.chamferFeatures
    if distance2 is None and angle is None:
        edges = _more_edges(ctx, row)
        inp = features.createInput2()
        _more_ok(inp.chamferEdgeSets.addEqualDistanceChamferEdgeSet(
            ctx.collection(edges), ctx.value(distance, 'mm'), chain))
        _more_mitre(ctx, inp, row, edges)
        return _more_add(ctx, features, inp)
    # Fusion has no "first face" setting, only a flip, so build, measure the setback on the face
    # that takes the first distance, and flip the edges that came out the other way round.
    wanted = ctx.number(distance, 'mm') / 10
    flips = [False] * len(row['edges'])
    for _ in range(2):
        edges = _more_edges(ctx, row)
        inp = features.createInput2()
        tokens = []
        for edge, point, flip in zip(edges, row['edges'], flips):
            tokens.append(_more_first_face(ctx, edge, point, row.get('flip', False)).entityToken)
            one = ctx.collection([edge])
            if distance2 is not None:
                _more_ok(inp.chamferEdgeSets.addTwoDistancesChamferEdgeSet(
                    one, ctx.value(distance, 'mm'), ctx.value(distance2, 'mm'),
                    flip, chain))
            else:
                _more_ok(inp.chamferEdgeSets.addDistanceAndAngleChamferEdgeSet(
                    one, ctx.value(distance, 'mm'), ctx.value(angle, 'deg'),
                    flip, chain))
        _more_same_sides(edges, tokens)
        _more_mitre(ctx, inp, row, edges)
        feature = _more_add(ctx, features, inp)
        wrong = []
        for index, (token, point) in enumerate(zip(tokens, row['edges'])):
            # findEntityByToken and measureMinimumDistance are unverified.
            found = list(ctx.design.findEntityByToken(token))
            if not found:
                raise Unsupported('a chamfered face was not found again')
            setback = min(ctx.app.measureManager.measureMinimumDistance(
                ctx.point(point), face).value for face in found)
            if abs(setback - wanted) > 1e-4:
                wrong.append(index)
        if not wrong:
            return feature
        feature.deleteMe()
        for index in wrong:
            flips[index] = not flips[index]
    raise Unsupported('the chamfer distances do not run along the saved faces')


# Shell and draft.

@_more_checked('shell', ('faces', 'thickness', 'body', 'direction', 'tangent_chain'))
def step_shell(ctx, row):
    faces = [ctx.face_at(point) for point in row['faces']]
    # With no open face the whole body is hollowed (passing a body here is unverified). With open
    # faces "body" only narrows the picks.
    if faces:
        entities = faces
    elif row.get('body') is not None:
        entities = [ctx.body(row['body'])]
    else:
        entities = [body for body in ctx.root.bRepBodies if body.isSolid]
        if len(entities) != 1:
            raise Unsupported('a closed shell does not say which body to hollow')
    features = ctx.root.features.shellFeatures
    inp = features.createInput(ctx.collection(entities), row.get('tangent_chain', False))
    direction = row.get('direction', '')
    if direction in ('', 'inside'):
        inp.insideThickness = ctx.value(row['thickness'], 'mm')
    elif direction == 'outside':
        inp.outsideThickness = ctx.value(row['thickness'], 'mm')
    elif direction == 'both':
        half = '(%s) / 2' % _more_source(ctx, row['thickness'])
        inp.insideThickness = ctx.value(half, 'mm')
        inp.outsideThickness = ctx.value(half, 'mm')
    else:
        raise Unsupported('a "%s" shell is not supported yet' % direction)
    return _more_add(ctx, features, inp)


@_more_checked('draft', ('faces', 'angle', 'neutral', 'pull', 'body'))
def step_draft(ctx, row):
    # "body" only narrows the face picks.
    pull = _more_unit(row['pull'])
    lean = ctx.number(row['angle'], 'deg')
    features = _more_features(ctx, 'draftFeatures')
    for flipped in (False, True):
        faces = [ctx.face_at(point) for point in row['faces']]
        # DraftFeatures is unverified. The faces are passed as a list.
        inp = features.createInput(faces, ctx.plane(row['neutral']), False)
        _more_ok(inp.setSingleAngle(False, ctx.value(row['angle'], 'deg')))
        inp.isDirectionFlipped = flipped
        feature = _more_add(ctx, features, inp)
        # A positive angle leans the faces in along the pull, so their outward normals tip
        # towards it.
        tips = []
        for face in feature.faces:
            ok, normal = face.evaluator.getNormalAtPoint(face.pointOnFace)
            if ok:
                tips.append(_more_dot(_more_dir(normal), pull))
        if tips and all(tip * lean > 0 for tip in tips):
            return feature
        feature.deleteMe()
    raise Unsupported('the drafted faces do not lean the saved way')


# Holes.

_MORE_HOLE_KINDS = {
    'simple': ('type',),
    'drilled': ('type', 'tip_angle'),
    'counterbore': ('type', 'cb_diameter', 'cb_depth', 'tip_angle'),
    'countersink': ('type', 'cs_diameter', 'cs_angle', 'tip_angle'),
}


# Holes at sketch points, placed as SolidCraft places them: the side from the material at the
# points, and each start moved along the axis onto the face it drills.

def _more_contains(ctx, body, point):
    # BRepBody.pointContainment is unverified.
    return body.pointContainment(ctx.point(list(point)))


def _more_ahead(ctx, bodies, spot, direction):
    """(distance in mm, body token) of each face of `bodies` along `direction` from `spot`."""
    tokens = set(body.entityToken for body in bodies)
    hits = ctx.adsk.core.ObjectCollection.create()
    # findBRepUsingRay is unverified.
    faces = ctx.root.findBRepUsingRay(
        ctx.point(list(spot)), ctx.vector(list(direction)),
        ctx.adsk.fusion.BRepEntityTypes.BRepFaceEntityType, -1.0, False, hits)
    found = []
    for face, hit in zip(faces, hits):
        along = _more_dot(_more_add3(_more_mm(hit), spot, -1.0), direction)
        if face.body.entityToken in tokens and along > 1e-4:
            found.append((along, face.body.entityToken))
    return found


def _more_drill_side(ctx, bodies, spots, normal):
    """The side the holes drill to, whatever direction the row saved."""
    inside = ctx.adsk.fusion.PointContainment.PointInsidePointContainment
    down = tuple(-c for c in normal)
    # Material that touches a point wins over material further away, the side below first.
    for side in (down, normal):
        for spot in spots:
            beside = _more_add3(spot, side, 0.01)
            if any(_more_contains(ctx, body, beside) == inside for body in bodies):
                return side

    def ahead(side):
        return any(_more_ahead(ctx, bodies, spot, side) for spot in spots)
    return down if ahead(down) or not ahead(normal) else normal


def _more_from_inside(row, sketch_row):
    """Whether a point inside a body moves back to its surface."""
    if row.get('old_surface_start'):
        return True
    plane = sketch_row.get('plane') or {'type': 'origin'}
    while plane.get('type') == 'flipped':
        plane = plane['base']
    return plane.get('type') in ('origin', 'face', 'custom', 'placed')


def _more_hole_start(ctx, bodies, spot, direction, from_inside):
    """How far along `direction` from its sketch point a hole starts, or None with no material."""
    types = ctx.adsk.fusion.PointContainment
    back = tuple(-c for c in direction)
    places = [_more_contains(ctx, body, spot) for body in bodies]
    within, outside = types.PointInsidePointContainment, types.PointOutsidePointContainment
    # A point that is neither inside nor outside a body lies on it.
    if (any(place not in (within, outside) for place in places)
            or (not from_inside and within in places)):
        return 0.0
    best, material = None, False
    for body, where in zip(bodies, places):
        inside = where == within
        hits = _more_ahead(ctx, [body], spot, back if inside else direction)
        material = material or inside or bool(hits)
        for distance, _ in hits:
            if best is None or distance < abs(best):
                best = -distance if inside else distance
    if best is None:
        return 0.0 if material else None
    return best


def _more_hole_gap(ctx, row, form, bodies, spots, direction, radius):
    """The air between the sketch points and where the holes start, 0 when they start there."""
    info = _more_sketch(ctx, row['points']['sketch'])[0]
    from_inside = _more_from_inside(row, info.row)
    starts = [_more_hole_start(ctx, bodies, spot, direction, from_inside) for spot in spots]
    if row.get('depth') is not None and None in starts:
        raise Unsupported('a blind hole has no material at one of its sketch points')
    starts = [start for start in starts if start is not None]
    if not starts:
        raise Unsupported('no material was found at the hole sketch points')
    if all(abs(start) <= 1e-4 for start in starts):
        return 0.0
    if min(starts) < 0:
        raise Unsupported('a hole whose sketch point lies inside the body it starts on is not '
                          'supported yet')
    if max(starts) - min(starts) > 1e-4:
        raise Unsupported('holes that start at different distances from their sketch are not '
                          'supported yet')
    if form.get('type') in ('counterbore', 'countersink'):
        raise Unsupported('a counterbore or countersink hole from a sketch off its face is not '
                          'supported yet')
    # Fusion drills from the sketch, so nothing may stand in the bore on the way.
    gap = starts[0]
    helper = (1.0, 0.0, 0.0) if abs(direction[0]) < 0.9 else (0.0, 1.0, 0.0)
    u = _more_unit(_more_cross(direction, helper))
    v = _more_cross(direction, u)
    inside = ctx.adsk.fusion.PointContainment.PointInsidePointContainment
    for spot in spots:
        for share in (0.1, 0.3, 0.5, 0.7, 0.9):
            for k in range(8):
                turn = math.pi * k / 4
                probe = _more_add3(_more_add3(spot, direction, gap * share),
                                   u, radius * 0.99 * math.cos(turn))
                probe = _more_add3(probe, v, radius * 0.99 * math.sin(turn))
                if any(_more_contains(ctx, body, probe) == inside for body in bodies):
                    raise Unsupported('something stands between the hole sketch and the face '
                                      'the holes start on')
    return gap


@_more_checked('hole', ('position', 'direction', 'diameter', 'depth', 'hole', 'points', 'to',
                        'thread', 'thread_depth', 'hand', 'thread_class', 'saved_drill_for',
                        'position_in_component', 'participants', 'clearance', 'hardware'),
               {'at': (None,), 'from_position': (False,), 'modeled': (False,),
                'auto_thread_diameter': (False,), 'to_ref': (None,), 'references': ([],),
                'measure_from': ('entry_face',), 'far': (None,),
                'old_surface_start': (False, True), 'mirror_outward': (False,)})
def step_hole(ctx, row):
    form = row.get('hole') or {'type': 'simple'}
    kind = form.get('type')
    if kind not in _MORE_HOLE_KINDS:
        raise Unsupported('a "%s" hole is not supported yet' % kind)
    _more_walk('%s hole' % kind, form, _MORE_HOLE_KINDS[kind])
    # A thread that is not modeled is a label and leaves the bore as it is, and so are
    # "thread_depth", "hand", "thread_class", and "saved_drill_for", which only describe it.
    if row.get('thread'):
        label = (row.get('name'), row['thread'])
        ctx.notes.append('%s: the thread label %s is not carried' % label)
    # "clearance" records the bolt the bore was sized for, and "hardware" the part pressed into a
    # plain hole of this diameter. Neither changes the cut.
    for key, what in (('clearance', 'the bolt clearance record'), ('hardware', 'the hardware')):
        if row.get(key) is not None:
            ctx.notes.append('%s: %s is not carried' % (row.get('name'), what))
    features = ctx.root.features.holeFeatures
    diameter = ctx.value(row['diameter'], 'mm')
    if kind == 'counterbore':
        inp = features.createCounterboreInput(
            diameter, ctx.value(form['cb_diameter'], 'mm'),
            ctx.value(form['cb_depth'], 'mm'))
    elif kind == 'countersink':
        inp = features.createCountersinkInput(
            diameter, ctx.value(form['cs_diameter'], 'mm'),
            ctx.value(form['cs_angle'], 'deg'))
    else:
        inp = features.createSimpleInput(diameter)
    selection = row.get('points')
    gap = 0.0
    if selection is not None:
        # As in SolidCraft, holes at sketch points take their places and side from the sketch, so
        # the saved "position" and "direction" are not read.
        _more_walk('hole points', selection, ('sketch', 'ids'),
                   {'flip': (False, True), 'single': (False,), 'legacy_face_roles': (False, True)})
        info = _more_sketch(ctx, selection['sketch'])[0]
        spots, points = [], []
        for reference in selection['ids']:
            spot, point = _more_point(ctx, selection['sketch'], reference)
            if not any(_more_close(spot, other) for other in spots):
                spots.append(spot)
                points.append(point)
        if not spots:
            raise Unsupported('the hole has no sketch points')
        normal = tuple(info.normal)
        radius = ctx.number(row['diameter'], 'mm') / 2
        bodies = _more_participants(ctx, row)
        if bodies is None:
            bodies = [b for b in ctx.root.bRepBodies if b.isSolid]
        direction = _more_drill_side(ctx, bodies, spots, normal)
        if selection.get('flip'):
            direction = tuple(-c for c in direction)
        gap = _more_hole_gap(ctx, row, form, bodies, spots, direction, radius)
        _more_ok(inp.setPositionBySketchPoints(ctx.collection(points)))
        # Fusion drills against the sketch normal unless told otherwise (isDefaultDirection and
        # the sketch's xDirection and yDirection are unverified).
        fusion_normal = _more_cross(_more_dir(info.sketch.xDirection),
                                    _more_dir(info.sketch.yDirection))
        if _more_dot(direction, fusion_normal) > 0:
            inp.isDefaultDirection = False
    else:
        # The start must be on a face of the design as built, so "position_in_component" and
        # "old_surface_start", which say how a start off a face moves, change nothing here.
        position = row['position']
        direction = _more_unit([ctx.number(c, '') for c in row['direction']])
        face = ctx.face_at(position)
        ok, outward = face.evaluator.getNormalAtPoint(ctx.point(position))
        if not ok or _more_dot(_more_dir(outward), direction) > -0.9999:
            raise Unsupported('a hole that is not square into its face is not supported yet')
        _more_ok(inp.setPositionByPoint(face, ctx.point(position)))
    depth, to = row.get('depth'), row.get('to')
    if to is not None and depth is not None:
        raise Unsupported('a hole has both a depth and an end face')
    if to is not None:
        inp.tipAngle = ctx.value(form.get('tip_angle') or '180', 'deg')
        _more_ok(inp.setOneSideToExtent(ctx.face_at(to), False))
    elif depth is not None:
        # SolidCraft's holes have a flat bottom unless a tip angle is saved.
        inp.tipAngle = ctx.value(form.get('tip_angle') or '180', 'deg')
        if gap:
            # The depth counts from the face, and Fusion counts from the sketch.
            depth = '(%s) + %r mm' % (_more_source(ctx, depth), round(gap, 6))
        _more_ok(inp.setDistanceExtent(ctx.value(depth, 'mm')))
    else:
        _more_ok(inp.setAllExtent(ctx.adsk.fusion.ExtentDirections.PositiveExtentDirection))
    bodies = _more_participants(ctx, row)
    if bodies is not None:
        inp.participantBodies = bodies  # unverified on holes
    return _more_add(ctx, features, inp)


# Patterns and mirrors.

def _more_entities(ctx, row):
    """The features or the bodies to repeat. Fusion takes one kind at a time."""
    features = row.get('features') or []
    bodies = row.get('bodies') or []
    if bool(features) == bool(bodies):
        raise Unsupported('repeating features and bodies in one step, or nothing, '
                          'is not supported yet')
    if bodies:
        return [ctx.body(name) for name in bodies]
    return [_more_seed(ctx, reference) for reference in features]


def _more_multiplier(alignment, index, reversed_):
    if alignment == 'left':
        value = -index
    elif alignment == 'center':
        value = -(index // 2) if index % 2 == 0 else (index + 1) // 2
    elif alignment == 'right':
        value = index
    else:
        raise Unsupported('a "%s" pattern alignment is not supported yet' % alignment)
    return -value if reversed_ else value


def _more_turn(point, origin, axis, angle):
    """Rotate a point about the line through `origin` along the unit `axis`."""
    v = _more_add3(point, origin, -1.0)
    c, s = math.cos(angle), math.sin(angle)
    turned = _more_add3(tuple(x * c for x in v), _more_cross(axis, v), s)
    turned = _more_add3(turned, axis, _more_dot(axis, v) * (1 - c))
    return _more_add3(origin, turned)


_MORE_PROBES = ((0.0, 0.0, 0.0), (10.0, 0.0, 0.0), (0.0, 10.0, 0.0))


def _more_faces(faces):
    """The centroid (mm) and area of each face. Fusion's face vectors have no count."""
    return [(_more_mm(face.centroid), face.area) for face in faces]  # unverified


def _more_source_faces(ctx, row):
    """The faces of what a pattern repeats. Read before the pattern is made."""
    return [face for entity in _more_entities(ctx, row) for face in _more_faces(entity.faces)]


def _more_fits(faces, wanted):
    """Whether every face in `faces` is its own one of the `wanted` faces."""
    left = list(wanted)
    for at, area in faces:
        for index, (center, size) in enumerate(left):
            if _more_close(at, center) and abs(size - area) <= 1e-6 * max(size, 1.0):
                del left[index]
                break
        else:
            return False
    return bool(faces)


def _more_slots(faces, moved):
    return [slot for slot, wanted in moved.items() if _more_fits(faces, wanted)]


def _more_place(ctx, feature, source, expected, suppress, doubted, known):
    """See where the copies stand and suppress the slots in `suppress`.

    False when that had to be told from the geometry and could not. PatternElement.transform
    does not say where a copy stands, so only faces are compared. patternElements must not be
    read while the timeline marker stands before the pattern: Fusion ends at once. This script
    never moves the marker."""
    if not suppress and not doubted:
        return True  # the measurements of the finished part decide
    moved = {}
    for slot, images in expected.items():
        motion = _more_rigid(images)
        moved[slot] = [(motion(at), area) for at, area in source]
    copies = set(expected) - {min(expected)}  # the first slot is the original
    elements = list(feature.patternElements)
    if len(elements) != len(expected):
        return False
    claims = {}
    for element in elements:
        slots = _more_slots(_more_faces(element.faces), moved)
        if len(slots) == 1:
            claims.setdefault(slots[0], []).append(element)
    paired = {slot: found[0] for slot, found in claims.items() if len(found) == 1}
    if doubted and not copies <= set(paired):
        # The new bodies can tell where the elements cannot.
        stood = [_more_slots(_more_faces(body.faces), moved)
                 for body in _more_new_bodies(ctx, known)]
        if not stood or any(len(slots) != 1 for slots in stood) \
                or {slots[0] for slots in stood} != copies:
            return False
    if any(slot not in paired for slot in suppress):
        return False
    for slot in suppress:
        paired[slot].isSuppressed = True  # unverified
    return True


def _more_skips(skip, columns, rows):
    """Skipped copies as grid slots. A step is [source pattern, first index, second index]."""
    slots = []
    for address in skip:
        if (not isinstance(address, list) or len(address) != 1
                or not isinstance(address[0], list) or len(address[0]) != 3 or address[0][0] != 0):
            raise Unsupported('this kind of skipped copy is not supported yet')
        slot = (address[0][1], address[0][2])
        if not (0 <= slot[0] < columns and 0 <= slot[1] < rows) or slot == (0, 0):
            raise Unsupported('a skipped copy is outside the pattern')
        slots.append(slot)
    return slots


def _more_count(ctx, expression):
    value = ctx.number(expression, '')
    if value < 1 or abs(value - round(value)) > 1e-9:
        raise Unsupported('a pattern quantity is not a whole number')
    return int(round(value))


def _more_rigid(images):
    """The motion that takes the probe points to `images`."""
    origin = images[0]
    x = tuple((images[1][i] - origin[i]) / 10 for i in range(3))
    y = tuple((images[2][i] - origin[i]) / 10 for i in range(3))
    z = _more_cross(x, y)

    def image(point):
        return tuple(origin[i] + x[i] * point[0] + y[i] * point[1] + z[i] * point[2]
                     for i in range(3))
    return image


# Names of copies. Fusion does not promise the order of new bodies, so each one is found by its
# place and volume and named as SolidCraft names that instance.

def _more_mass(ctx, body):
    accuracy = ctx.adsk.fusion.CalculationAccuracy.VeryHighCalculationAccuracy
    properties = body.getPhysicalProperties(accuracy)
    return _more_mm(properties.centerOfMass), properties.volume


def _more_new_bodies(ctx, known):
    return [body for body in ctx.root.bRepBodies if body.entityToken not in known]


def _more_unique(taken, base, first=None):
    """`base`, or else "base (2)" and so on; with `first`, the first free number from there."""
    base = base.strip() or 'Body'
    name, number = base, 2
    if first is not None:
        name, number = '%s (%d)' % (base, first), first + 1
    while name in taken:
        name = '%s (%d)' % (base, number)
        number += 1
    taken.add(name)
    return name


def _more_stored(row, slot):
    names = row.get('body_names') or []
    if slot is not None and slot < len(names) and names[slot].strip():
        return names[slot]
    return None


def _more_copy_name(row, taken, slot, source):
    stored = _more_stored(row, slot)
    if stored is not None:
        return _more_unique(taken, stored)
    prefix = source.strip() + ' ('
    after = [name[len(prefix):-1] for name in row.get('body_names') or []
             if name.startswith(prefix) and name.endswith(')')]
    numbers = [int(number) for number in after if number.isdigit()]
    return _more_unique(taken, source, max(numbers) + 1 if numbers else None)


def _more_record(ctx, named):
    for body, name in named:
        body.name = name
        ctx.bodies[name] = body
        ctx.uncertain.discard(name)
    # Ctx.finish then leaves the names as they are.
    ctx.names_bound = True


def _more_name_copies(ctx, new, copies):
    """Name `new` bodies. `copies` is (motion, source body, name) for each copy expected."""
    if len(new) != len(copies):
        raise Unsupported('which copy each new body is cannot be told')
    masses = [_more_mass(ctx, body) for body in new]
    named, used = [], set()
    for image, source, name in copies:
        at, volume = _more_mass(ctx, source)
        wanted = image(at)
        found = [i for i, (center, size) in enumerate(masses)
                 if _more_close(center, wanted) and abs(size - volume) <= 1e-6 * max(volume, 1.0)]
        if len(found) != 1 or found[0] in used:
            raise Unsupported('which copy each new body is cannot be told')
        used.add(found[0])
        named.append((new[found[0]], name))
    _more_record(ctx, named)


def _more_name_seed_copies(ctx, row, new, images):
    """New bodies of a repeated feature. Only one seed that made one body has a certain order."""
    references = row.get('features') or []
    seeds = list(_more_seed(ctx, references[0]).bodies) if len(references) == 1 else []
    if len(seeds) != 1 or any(image is None for image in images):
        raise Unsupported('naming the new bodies of these repeated features is not supported yet')
    taken = set(ctx.bodies)
    source = seeds[0].name
    copies = []
    for slot, image in enumerate(images):
        counted = source.startswith('Body') and source[4:].isdigit()
        if counted and _more_stored(row, slot) is None:
            ctx.body_number += 1
            name = _more_unique(taken, 'Body%d' % ctx.body_number)
        else:
            name = _more_copy_name(row, taken, slot, source)
        copies.append((image, seeds[0], name))
    _more_name_copies(ctx, new, copies)


def _more_name_body_copies(ctx, row, images):
    """Name the copies of picked bodies: source by source, then instance by instance."""
    sources = row['bodies']
    count = len(images)
    stored = len(row.get('body_names') or [])
    template = row.get('body_name_template')
    start = row.get('body_name_start')
    if template is not None and (not template.strip()
                                 or (len(sources) * count > 1 and '{i}' not in template)):
        raise Unsupported('the body name template does not number the copies')
    taken = set(ctx.bodies)
    copies = []
    for s, source in enumerate(sources):
        for k, image in enumerate(images):
            slot = s * count + k
            if template is not None:
                number = (1 if start is None else start) + slot
                name = template.replace('{i}', str(number)).replace('{j}', '1').strip()
                if name in taken:
                    raise Unsupported('the body name "%s" is already in use' % name)
                taken.add(name)
            else:
                # Names of several bodies are stored source by source.
                if (not row.get('pattern_names_in_order') and len(sources) > 1 and stored
                        and stored % len(sources) == 0):
                    per = stored // len(sources)
                    slot = s * per + k if k < per else None
                # A skipped copy still takes its name.
                name = _more_copy_name(row, taken, slot, source)
            if image is not None:
                copies.append((image, ctx.body(source), name))
    return copies


def _more_rectangular(ctx, row, layout):
    # As in SolidCraft, a distance mode reads only its own values: "spacing" or "extent".
    _more_walk('rectangular pattern', layout,
               ('type', 'dir1', 'count1', 'spacing1', 'dir2', 'count2', 'spacing2', 'skip',
                'alignment', 'alignment2', 'reversed', 'reversed2', 'distance1', 'distance2',
                'extent1', 'extent2'),
               {'reference1': (None,), 'reference2': (None,), 'skip_members': ([],),
                'copy_at_end1': (False,), 'copy_at_end2': (False,), 'spacing_list1': ([],),
                'spacing_list2': ([],)})
    directions = []
    for number in ('1', '2'):
        mode = layout.get('distance' + number, 'count_spacing')
        count = layout.get('count' + number)
        direction = layout.get('dir' + number)
        if mode == 'count_spacing':
            spacing = layout.get('spacing' + number)
        elif mode == 'count_extent':
            spacing = layout.get('extent' + number)
        else:
            raise Unsupported('a "%s" pattern distance is not supported yet' % mode)
        # SolidCraft leaves out a second direction that is not complete.
        if direction is None or count is None or spacing is None:
            if number == '1':
                raise Unsupported('the pattern has no first direction, quantity, or distance')
            break
        total = _more_count(ctx, count)
        if mode == 'count_extent':
            spacing = ('(%s) / ((%s) - 1)' % (_more_source(ctx, spacing), _more_source(ctx, count))
                       if total > 1 else spacing)
        alignment = layout.get('alignment' if number == '1' else 'alignment2', 'right')
        reversed_ = layout.get('reversed' if number == '1' else 'reversed2', False)
        # SolidCraft puts one more copy of an even centered quantity ahead than behind.
        # Fusion's symmetric pattern is even-handed, so it gets one more and drops the last.
        extra = 1 if alignment == 'center' and total % 2 == 0 else 0
        if extra:
            count = '(%s) + 1' % _more_source(ctx, count)
        directions.append((_more_unit(direction), total + extra, count, spacing, alignment,
                           reversed_, total))
    first = directions[0]
    second = directions[1] if len(directions) == 2 else None
    rows = second[1] if second else 1
    expected = {}
    for i in range(first[1]):
        for j in range(rows):
            step = ctx.number(first[3], 'mm') * _more_multiplier(first[4], i, first[5])
            move = tuple(c * step for c in first[0])
            if second:
                step = (ctx.number(second[3], 'mm')
                        * _more_multiplier(second[4], j, second[5]))
                move = _more_add3(move, second[0], step)
            expected[(i, j)] = [_more_add3(p, move) for p in _MORE_PROBES]
    wanted_rows = second[6] if second else 1
    skipped = _more_skips(layout.get('skip') or [], first[6], wanted_rows)
    dropped = [(i, j) for i in range(first[1]) for j in range(rows)
               if i >= first[6] or j >= wanted_rows]
    features = ctx.root.features.rectangularPatternFeatures
    spacing_type = ctx.adsk.fusion.PatternDistanceType.SpacingPatternDistanceType

    # A centered direction is symmetric in Fusion. Whether its quantity counts both sides or one
    # is unverified, so both are tried and the places of the copies decide.
    centered = any(d[4] == 'center' for d in directions)
    source, known = _more_source_faces(ctx, row), ctx.body_tokens()
    for halve in ((False, True) if centered else (False,)):
        def quantity(direction):
            if halve and direction[4] == 'center':
                return ctx.value('((%s) + 1) / 2' % _more_source(ctx, direction[2]), '')
            return ctx.value(direction[2], '')

        def placed(direction):
            axis, sign = _more_axis(ctx, (0.0, 0.0, 0.0), direction[0])
            if direction[4] != 'center' and (direction[4] == 'left') != direction[5]:
                sign = -sign
            spacing = direction[3] if sign > 0 else _more_negated(ctx, direction[3])
            return axis, ctx.value(spacing, 'mm')

        axis, distance = placed(first)
        inp = features.createInput(
            ctx.collection(_more_entities(ctx, row)), axis, quantity(first), distance,
            spacing_type)
        if first[4] == 'center':
            inp.isSymmetricInDirectionOne = True  # unverified
        if second:
            axis, distance = placed(second)
            inp.directionTwoEntity = axis
            inp.quantityTwo = quantity(second)
            inp.distanceTwo = distance
            if second[4] == 'center':
                inp.isSymmetricInDirectionTwo = True  # unverified
        else:
            inp.quantityTwo = ctx.value('1', '')
        feature = _more_add(ctx, features, inp)
        if _more_place(ctx, feature, source, expected, skipped + dropped, centered, known):
            images = [None if (i, j) in skipped else _more_rigid(expected[(i, j)])
                      for i in range(first[6]) for j in range(wanted_rows) if (i, j) != (0, 0)]
            return _more_healthy(ctx, feature), images
        feature.deleteMe()
    raise Unsupported('the pattern copies do not land at the saved places')


def _more_circular(ctx, row, layout):
    _more_walk('circular pattern', layout,
               ('type', 'origin', 'axis', 'count', 'angle', 'alignment', 'reversed', 'skip'),
               {'axis_ref': (None,), 'axis_feature': (None,), 'skip_members': ([],)})
    origin = _more_numbers(ctx, layout['origin'], 'mm')
    axis = _more_unit(layout['axis'])
    count = _more_count(ctx, layout['count'])
    total = ctx.number(layout['angle'], 'deg')
    alignment = layout.get('alignment', 'right')
    reversed_ = layout.get('reversed', False)
    full = abs(abs(total) - 360) < 1e-9
    step = total / count if full else (total / (count - 1) if count > 1 else 0.0)
    # Around a full circle every alignment fills the same places.
    centered = alignment == 'center' and not full
    extra = 1 if centered and count % 2 == 0 else 0
    if extra and abs(step) * count >= 360 - 1e-9:
        raise Unsupported('a centered pattern with an even quantity over this angle is not '
                          'supported yet')
    expected = {}
    for i in range(count + extra):
        angle = math.radians(step * _more_multiplier(alignment, i, reversed_))
        expected[(i, 0)] = [_more_turn(p, origin, axis, angle) for p in _MORE_PROBES]
    skipped = _more_skips(layout.get('skip') or [], count, 1)
    dropped = [(count, 0)] if extra else []
    quantity, sweep = layout['count'], layout['angle']
    if extra:
        quantity = '(%s) + 1' % _more_source(ctx, quantity)
        sweep = '(%s) * (%s) / ((%s) - 1)' % (_more_source(ctx, sweep),
                                              _more_source(ctx, layout['count']),
                                              _more_source(ctx, layout['count']))
    features = ctx.root.features.circularPatternFeatures
    source, known = _more_source_faces(ctx, row), ctx.body_tokens()
    for halve in ((False, True) if centered else (False,)):
        entity, sign = _more_axis(ctx, origin, axis)
        if not centered and (not full and alignment == 'left') != bool(reversed_):
            sign = -sign
        angle = sweep if sign > 0 else _more_negated(ctx, sweep)
        if halve:
            angle = '(%s) / 2' % _more_source(ctx, angle)
        inp = features.createInput(ctx.collection(_more_entities(ctx, row)), entity)
        inp.quantity = ctx.value(quantity, '')
        inp.totalAngle = ctx.value(angle, 'deg')
        inp.isSymmetric = centered
        feature = _more_add(ctx, features, inp)
        if _more_place(ctx, feature, source, expected, skipped + dropped, centered, known):
            images = [None if (i, 0) in skipped else _more_rigid(expected[(i, 0)])
                      for i in range(1, count)]
            return _more_healthy(ctx, feature), images
        feature.deleteMe()
    raise Unsupported('the pattern copies do not land at the saved places')


def _more_segment_ends(segment):
    return segment[1], segment[2]


def _more_reversed(segment):
    if segment[0] == 'line':
        return ('line', segment[2], segment[1])
    return ('arc', segment[2], segment[1], segment[3], segment[4], not segment[5])


def _more_chain(segments):
    """The segments in the direction of travel. As SolidCraft does, the first runs toward the
    second, and each next one starts where the one before ended."""
    segments = list(segments)

    def meets(point, segment):
        return any(_more_close(point, end, 1e-4) for end in _more_segment_ends(segment))

    if len(segments) > 1:
        first, last = _more_segment_ends(segments[0])
        if meets(first, segments[1]) and not meets(last, segments[1]):
            segments[0] = _more_reversed(segments[0])
    for i in range(1, len(segments)):
        end = segments[i - 1][2]
        if not meets(end, segments[i]):
            raise Unsupported('the path curves are not listed end to end')
        if _more_close(segments[i][2], end, 1e-4):
            segments[i] = _more_reversed(segments[i])
    if len(segments) > 1 and _more_close(segments[0][1], segments[-1][2], 1e-4):
        raise Unsupported('a path pattern around a closed chain is not supported yet')
    return segments


def _more_arc(segment):
    """The radius, the unit start direction, the turn axis, and the angle of an arc segment."""
    _, a, b, center, normal, backward = segment
    radial = _more_add3(a, center, -1.0)
    end = _more_add3(b, center, -1.0)
    axis = tuple(-c for c in normal) if backward else tuple(normal)
    angle = math.atan2(_more_dot(_more_cross(radial, end), axis),
                       _more_dot(radial, end)) % (2 * math.pi)
    return math.sqrt(_more_dot(radial, radial)), radial, axis, angle


def _more_length(segment):
    if segment[0] == 'line':
        delta = _more_add3(segment[2], segment[1], -1.0)
        return math.sqrt(_more_dot(delta, delta))
    radius, _, _, angle = _more_arc(segment)
    return radius * angle


def _more_station(segments, distance):
    """The point and the unit tangent `distance` mm along the chain. Past either end it runs
    on straight."""
    total = sum(_more_length(s) for s in segments)
    past = distance - min(max(distance, 0.0), total)
    left = distance - past
    for index, segment in enumerate(segments):
        length = _more_length(segment)
        if left <= length + 1e-9 or index + 1 == len(segments):
            break
        left -= length
    if segment[0] == 'line':
        tangent = _more_unit(_more_add3(segment[2], segment[1], -1.0))
        point = _more_add3(segment[1], tangent, left)
    else:
        radius, radial, axis, _ = _more_arc(segment)
        point = _more_turn(segment[1], segment[3], axis, left / radius)
        tangent = _more_unit(_more_cross(axis, _more_add3(point, segment[3], -1.0)))
    return _more_add3(point, tangent, past), tangent


def _more_nearest(segments, point):
    """How far along the chain the place nearest `point` is."""
    best, before = None, 0.0
    for segment in segments:
        length = _more_length(segment)
        if segment[0] == 'line':
            tangent = _more_unit(_more_add3(segment[2], segment[1], -1.0))
            found = [min(max(_more_dot(_more_add3(point, segment[1], -1.0), tangent), 0.0),
                         length)]
        else:
            radius, radial, axis, angle = _more_arc(segment)
            out = _more_add3(point, segment[3], -1.0)
            turned = math.atan2(_more_dot(_more_cross(radial, out), axis),
                                _more_dot(radial, out)) % (2 * math.pi)
            found = [turned * radius] if turned <= angle else [0.0, length]
        for along in found:
            gap = _more_add3(_more_station([segment], along)[0], point, -1.0)
            gap = _more_dot(gap, gap)
            if best is None or gap < best[0] - 1e-9:
                best = (gap, before + along)
        before += length
    return best[1]


def _more_path_curve(ctx, layout):
    """The path as (entities, segments, normal): lines, or a sketch's lines and arcs."""
    if layout.get('path_body') is not None:
        points = [_more_numbers(ctx, point, 'mm') for point in layout['path_edges']]
        if not points:
            raise Unsupported('a path has no curves')
        edges, segments = [], []
        for point in points:
            edge = ctx.edge_at(point)
            if edge.geometry.curveType != ctx.adsk.core.Curve3DTypes.Line3DCurveType:  # unverified
                raise Unsupported('a path pattern along a curved edge is not supported yet')
            edges.append(edge)
            segments.append(('line', _more_mm(edge.startVertex.geometry),
                             _more_mm(edge.endVertex.geometry)))
        # The path starts at the end nearest the first picked point.
        if len(segments) == 1:
            near = [math.sqrt(sum((e[i] - points[0][i]) ** 2 for i in range(3)))
                    for e in _more_segment_ends(segments[0])]
            if abs(near[0] - near[1]) < 1e-3:
                raise Unsupported('which end of its edge the path starts at cannot be told')
            if near[1] < near[0]:
                segments = [_more_reversed(segments[0])]
            return edges, segments, None
        segments = _more_chain(segments)
        near = [math.sqrt(sum((e[i] - points[0][i]) ** 2 for i in range(3)))
                for e in (segments[0][1], segments[-1][2])]
        if abs(near[0] - near[1]) < 1e-3:
            raise Unsupported('which end of its edges the path starts at cannot be told')
        if near[1] < near[0]:
            segments = [_more_reversed(s) for s in reversed(segments)]
        directions = [_more_unit(_more_add3(s[2], s[1], -1.0)) for s in segments]
        normals = [_more_cross(directions[0], d) for d in directions[1:]]
        normals = [_more_unit(n) for n in normals if _more_dot(n, n) > 1e-12]
        if any(abs(_more_dot(normals[0], d)) > 1e-6 for d in directions if normals):
            normals = []
        return edges, segments, normals[0] if normals else None
    entities, segments, planes = [], [], []
    for entry in layout['path']:
        sketch_id, curve_id = layout.get('path_sketch'), entry
        if not isinstance(curve_id, str):
            _more_walk('path entry', entry, ('sketch', 'curve'))
            sketch_id, curve_id = entry['sketch'], entry['curve']
        entities.append(_more_sketch_curve(ctx, sketch_id, curve_id))
        info, data = _more_sketch(ctx, sketch_id)
        curve = [c for c in data['curves'] if c['id'] == curve_id][0]

        def at(key):
            return tuple(info.model(data['points'][curve[key]]['pos']))

        if curve['type'] == 'line':
            segments.append(('line', at('a'), at('b')))
        elif curve['type'] == 'arc':
            segments.append(('arc', at('a'), at('b'), at('c'), tuple(info.normal), False))
        else:
            raise Unsupported('a path pattern along this kind of curve is not supported yet')
        planes.append(tuple(info.normal))
    if not segments:
        raise Unsupported('a path has no curves')
    return entities, _more_chain(segments), planes[0]


def _more_seed_center(ctx, row):
    """The middle of the box round what is repeated, which places it along the path."""
    if row.get('bodies'):
        boxes = [ctx.body(name).preciseBoundingBox for name in row['bodies']]
        ends = [(_more_mm(b.minPoint), _more_mm(b.maxPoint)) for b in boxes]
        return tuple(sum(low[i] + high[i] for low, high in ends) / (2 * len(ends))
                     for i in range(3))
    # Feature.faces and their boxes are unverified here.
    boxes = [face.boundingBox for reference in row.get('features') or []
             for face in getattr(_more_seed(ctx, reference), 'faces', None) or []]
    if not boxes:
        raise Unsupported('where the repeated features are cannot be told')
    low = [min(_more_mm(b.minPoint)[i] for b in boxes) for i in range(3)]
    high = [max(_more_mm(b.maxPoint)[i] for b in boxes) for i in range(3)]
    return tuple((low[i] + high[i]) / 2 for i in range(3))


def _more_path_motions(ctx, row, layout, shape, count, step):
    """Where SolidCraft puts each copy along the path."""
    segments, normal = shape
    if layout.get('flip', False):
        segments = [_more_reversed(s) for s in reversed(segments)]
    if len(segments) == 1 and segments[0][0] == 'line':
        # A straight path looks the same from every start, so "from_seed" moves nothing, and it
        # turns no copy, so neither do "orient" and "follow_frame".
        direction = _more_unit(_more_add3(segments[0][2], segments[0][1], -1.0))
        return [lambda p, i=i: _more_add3(p, direction, step * i) for i in range(1, count)]
    # Copies of features, and of bodies with "from_seed", are measured from where they sit.
    measured = bool(layout.get('from_seed')) or not row.get('bodies')
    start = _more_nearest(segments, _more_seed_center(ctx, row)) if measured else 0.0
    if not measured:
        total = sum(_more_length(s) for s in segments)
        last = step * (count - 1)
        if last > total + 1e-3 or last < -1e-3:
            raise Unsupported('the copies run past the end of the path')
    orient = layout.get('orient', False)
    if orient and normal is None:
        raise Unsupported('copies turning along a path outside one plane are not supported yet')
    p0, t0 = _more_station(segments, start)
    motions = []
    for i in range(1, count):
        point, tangent = _more_station(segments, start + step * i)
        move = _more_add3(point, p0, -1.0)
        if orient:
            # In one plane, "follow_frame" and the older turn about the normal are one motion.
            angle = math.atan2(_more_dot(_more_cross(t0, tangent), normal),
                               _more_dot(t0, tangent))
            motions.append(lambda p, a=angle, m=move: _more_add3(
                _more_turn(p, p0, normal, a), m))
        else:
            motions.append(lambda p, m=move: _more_add3(p, m))
    return motions


def _more_along_path(ctx, row, layout):
    _more_walk('path pattern', layout,
               ('type', 'path_sketch', 'path', 'path_body', 'path_edges', 'count', 'spacing',
                'extent', 'flip', 'orient', 'follow_frame', 'from_seed'),
               {'start': (None,), 'start_fraction': (None,), 'skip': ([],), 'skip_members': ([],),
                'straight_spacing': (False,)})
    count = _more_count(ctx, layout['count'])
    spacing = ctx.number(layout['spacing'], 'mm')
    extent = bool(layout.get('extent'))
    step = (spacing / (count - 1) if count > 1 else 0.0) if extent else spacing
    entities, segments, normal = _more_path_curve(ctx, layout)
    shape = (segments, normal)
    motions = _more_path_motions(ctx, row, layout, shape, count, step)
    expected = {0: list(_MORE_PROBES)}
    for i, motion in enumerate(motions, 1):
        expected[i] = [motion(p) for p in _MORE_PROBES]
    fusion = ctx.adsk.fusion
    distance_type = (fusion.PatternDistanceType.ExtentPatternDistanceType if extent
                     else fusion.PatternDistanceType.SpacingPatternDistanceType)
    features = _more_features(ctx, 'pathPatternFeatures')
    # PathPatternFeatures is unverified. Which way Fusion runs the path is not known, so both
    # are tried and the places of the copies decide.
    source, known = _more_source_faces(ctx, row), ctx.body_tokens()
    for flipped in (False, True):
        inp = features.createInput(
            ctx.collection(_more_entities(ctx, row)), _more_path(ctx, entities),
            ctx.value(layout['count'], ''), ctx.value(layout['spacing'], 'mm'), distance_type)
        inp.isFlipDirection = flipped
        inp.isOrientationAlongPath = bool(layout.get('orient', False))
        feature = _more_add(ctx, features, inp)
        if _more_place(ctx, feature, source, expected, [], count > 1, known):
            return _more_healthy(ctx, feature), motions
        feature.deleteMe()
    raise Unsupported('the pattern copies do not land at the saved places')


def _more_blends(ctx, references):
    """Whether a repeated feature is a fillet or chamfer, itself or through another copy."""
    for reference in references:
        for row in ctx.rows.values():
            if reference not in (row.get('id'), row.get('name')):
                continue
            if row.get('type') in ('fillet', 'chamfer'):
                return True
            if (row.get('type') in ('pattern', 'mirror')
                    and _more_blends(ctx, row.get('features') or [])):
                return True
    return False


@_more_checked('pattern', ('features', 'pattern', 'bodies', 'body_name_template',
                           'body_name_start', 'blend_copies_together'),
               {'faces': ([],), 'faces_body': (None,), 'placements': ([],), 'components': ([],),
                'occurrences': ([],), 'seeds': ([],), 'join': (False,)})
def step_pattern(ctx, row):
    layout = row['pattern']
    builders = {'rectangular': _more_rectangular, 'circular': _more_circular,
                'path': _more_along_path}
    kind = layout.get('type')
    if kind not in builders:
        raise Unsupported('a "%s" pattern is not supported yet' % kind)
    # "blend_copies_together" only changes how copied fillets and chamfers that meet are built.
    if row.get('blend_copies_together') and _more_blends(ctx, row.get('features') or []):
        raise Unsupported('repeating a fillet or chamfer with its copies blended together is '
                          'not supported yet')
    if row.get('features') and row.get('body_name_template') is not None:
        raise Unsupported('a body name template on repeated features is not supported yet')
    known = ctx.body_tokens()
    feature, images = builders[kind](ctx, row, layout)
    new = _more_new_bodies(ctx, known)
    if row.get('bodies'):
        _more_name_copies(ctx, new, _more_name_body_copies(ctx, row, images))
    elif new:
        _more_name_seed_copies(ctx, row, new, images)
    return feature


def _more_reflection(ctx, plane):
    origin, x, y = ctx.frame(plane)
    normal = _more_unit(_more_cross(x, y))

    def image(point):
        return _more_add3(point, normal, -2 * _more_dot(_more_add3(point, origin, -1.0), normal))
    return image


@_more_checked('mirror', ('features', 'plane', 'bodies', 'combine'), {'placements': ([],)})
def step_mirror(ctx, row):
    features = ctx.root.features.mirrorFeatures
    inp = features.createInput(
        ctx.collection(_more_entities(ctx, row)), ctx.plane(row['plane']))
    bodies = row.get('bodies') or []
    # As in SolidCraft, "combine" only joins mirrored bodies; repeated features ignore it.
    combine = bool(bodies and row.get('combine'))
    if combine:
        inp.isCombine = True  # unverified
    known = ctx.body_tokens()
    feature = _more_add(ctx, features, inp)
    new = _more_new_bodies(ctx, known)
    if not new:
        return feature
    if combine:
        raise Unsupported('a mirror that leaves its joined copy apart is not supported yet')
    image = _more_reflection(ctx, row['plane'])
    if not bodies:
        _more_name_seed_copies(ctx, row, new, [image])
        return feature
    taken = set(ctx.bodies)
    copies = [(image, ctx.body(source), _more_unique(taken, _more_stored(row, k) or source))
              for k, source in enumerate(bodies)]
    _more_name_copies(ctx, new, copies)
    return feature


# Moves and face edits.

@_more_checked('move', ('bodies', 'translate', 'rotate_axis', 'origin', 'angle', 'copy',
                        'copy_frames'),
               {'body_features': ([],), 'rotate_about': (None,), 'carry': ([],),
                'leave': ([],)})
def step_move(ctx, row):
    # "origin" and "rotate_axis" only say where a turn happens, so without "angle" they move
    # nothing.
    identity = [[float(r == c) for c in range(4)] for r in range(4)]
    if any(frame != identity for frame in row.get('copy_frames') or []):
        raise Unsupported('a copy placed by another component is not supported yet')
    bodies = [ctx.body(name) for name in row['bodies']]
    if not bodies:
        raise Unsupported('the move selects no bodies')
    feature = None
    if row.get('copy'):
        known = ctx.body_tokens()
        # CopyPasteBodies is unverified.
        feature = _more_add(ctx, _more_features(ctx, 'copyPasteBodies'), ctx.collection(bodies))
        new = [b for b in feature.bodies if b.entityToken not in known]
        taken = set(ctx.bodies)
        # Named while each copy still lies on its source.
        copies = [(lambda p: p, source, _more_unique(taken, _more_stored(row, k) or name))
                  for k, (name, source) in enumerate(zip(row['bodies'], bodies))]
        _more_name_copies(ctx, new, copies)
        bodies = [ctx.bodies[name] for _, _, name in copies]
    moves = ctx.root.features.moveFeatures
    angle = row.get('angle')
    # SolidCraft turns first, then moves. defineAsRotate and defineAsTranslateXYZ are unverified.
    if angle is not None and ctx.number(angle, 'deg') != 0:
        origin = (_more_numbers(ctx, row['origin'], 'mm') if row.get('origin') is not None
                  else (0.0, 0.0, 0.0))
        axis = _more_unit(row.get('rotate_axis') or (0.0, 0.0, 1.0))
        entity, sign = _more_axis(ctx, origin, axis)
        inp = moves.createInput2(ctx.collection(bodies))
        _more_ok(inp.defineAsRotate(
            entity, ctx.value(angle if sign > 0 else _more_negated(ctx, angle), 'deg')))
        feature = _more_add(ctx, moves, inp)
    translate = row['translate']
    if any(ctx.number(c, 'mm') != 0 for c in translate):
        inp = moves.createInput2(ctx.collection(bodies))
        x, y, z = [ctx.value(c, 'mm') for c in translate]
        _more_ok(inp.defineAsTranslateXYZ(x, y, z, True))
        feature = _more_add(ctx, moves, inp)
    if feature is None:
        raise Unsupported('a move that changes nothing is not supported yet')
    return feature


@_more_checked('offset_face', ('faces', 'distance', 'body'))
def step_offset_face(ctx, row):
    # "body" only narrows the face picks.
    features = _more_features(ctx, 'offsetFacesFeatures')
    faces = [ctx.face_at(point) for point in row['faces']]
    # OffsetFacesFeatures is unverified. A positive distance is outwards.
    inp = features.createInput(faces, ctx.value(row['distance'], 'mm'))
    return _more_add(ctx, features, inp)


@_more_checked('delete_face', ('faces', 'body', 'grow'), {'heal': (True,)})
def step_delete_face(ctx, row):
    # "body" only narrows the face picks. "grow" only takes effect where the plain pick cannot
    # heal, and Fusion refuses there.
    features = _more_features(ctx, 'deleteFaceFeatures')
    faces = [ctx.face_at(point) for point in row['faces']]
    return _more_add(ctx, features, ctx.collection(faces))  # unverified


@_more_checked('remove', ('bodies',), {'body_features': ([],)})
def step_remove(ctx, row):
    feature = None
    bodies = [(name, ctx.body(name)) for name in row['bodies']]
    for name, body in bodies:
        feature = _more_add(ctx, ctx.root.features.removeFeatures, body)
        del ctx.bodies[name]
    if feature is None:
        raise Unsupported('the step removes no bodies')
    return feature


# Splits.

@_more_checked('split', ('body', 'plane', 'keep_name_at', 'tool', 'tool_plane', 'tool_bodies'),
               {'plane_trim': (None,), 'tool_sheet': ('extended',), 'tool_faces': ([],),
                'tool_body_features': ([],), 'sketch': (None,), 'line': (None,),
                'curves': ([],), 'extend': (True,), 'whole_curves': (False,)})
def step_split(ctx, row):
    # With a tool face or body, "plane" is left over from the dialog. "tool_plane" asks for the
    # flat tool face's whole plane, which extending that face gives too.
    name = row['body']
    body = ctx.body(name)
    at = row.get('keep_name_at')
    tool_bodies = row.get('tool_bodies') or []
    planar = not tool_bodies and row.get('tool') is None
    if at is None and not planar:
        raise Unsupported('which piece of the split keeps the name "%s" is not certain' % name)
    if tool_bodies:
        if len(tool_bodies) != 1 or row.get('tool') is not None:
            raise Unsupported('splitting with several tools is not supported yet')
        tool = ctx.body(tool_bodies[0])
    elif row.get('tool') is not None:
        _more_walk('split tool', row['tool'], ('body', 'point'))
        tool = ctx.face_at(row['tool']['point'])
    else:
        tool = ctx.plane(row['plane'])
    other = _more_stored(row, 0) or '%s (1)' % name
    if other == name or other in ctx.bodies:
        raise Unsupported('the body name "%s" is already in use' % other)
    features = ctx.root.features.splitBodyFeatures
    inp = features.createInput(body, tool, True)
    known = ctx.body_tokens()
    feature = _more_add(ctx, features, inp)
    pieces = [body] + _more_new_bodies(ctx, known)
    if len(pieces) != 2:
        raise Unsupported('a split into %d pieces cannot be named for certain' % len(pieces))
    if at is not None:
        outside = ctx.adsk.fusion.PointContainment.PointOutsidePointContainment
        point = ctx.point(at)
        keep = [b for b in pieces if b.pointContainment(point) != outside]  # unverified
    else:
        # SolidCraft lists the piece on the side the plane's normal points to first, and the
        # first piece keeps the name.
        origin, x, y = ctx.frame(row['plane'])
        normal = _more_unit(_more_cross(x, y))
        sides = [_more_dot(_more_add3(_more_mass(ctx, b)[0], origin, -1.0), normal)
                 for b in pieces]
        if not (max(sides) > 1e-6 and min(sides) < -1e-6):
            raise Unsupported('which side of the plane each piece lies on cannot be told')
        keep = [b for b, side in zip(pieces, sides) if side > 0]
    if len(keep) != 1:
        raise Unsupported('the piece that keeps the body name is not unique')
    rest = [b for b in pieces if b.entityToken != keep[0].entityToken]
    # The piece giving up the name is renamed first.
    _more_record(ctx, [(rest[0], other), (keep[0], name)])
    return feature


@_more_checked('split_face', ('faces', 'body', 'plane', 'tool'),
               {'face_bodies': ([],), 'sketch': (None,), 'loops': (False,), 'wires': ([],),
                'direction': (None,), 'drawn_polylines': (False,)})
def step_split_face(ctx, row):
    # "body" only narrows the face picks, and with a tool face "plane" is left over.
    faces = [ctx.face_at(point) for point in row['faces']]
    if row.get('tool') is not None:
        _more_walk('split tool', row['tool'], ('body', 'point'))
        tool = ctx.face_at(row['tool']['point'])
    else:
        tool = ctx.plane(row['plane'])
    features = ctx.root.features.splitFaceFeatures
    inp = features.createInput(ctx.collection(faces), tool, True)
    return _more_add(ctx, features, inp)


# Loft, sweep, coil, and thread.

@_more_checked('loft', ('sections', 'operation', 'targets', 'rails', 'centerline', 'participants'),
               {'target_features': ([],), 'rail_fit': ('scale',), 'connectors': ([],),
                'leave': ([None, None],), 'continuity': (['g0', 'g0'],),
                'rails_leaning': (False,)})
def step_loft(ctx, row):
    # A section at a "point" has no regions, so its "profiles" are left over. "targets" and
    # "participants" mean nothing to a new body.
    features = ctx.root.features.loftFeatures
    inp = features.createInput(ctx.operation(row))
    for section in row['sections']:
        _more_walk('loft section', section, ('sketch', 'profiles', 'point'), {'tip': ('pointed',)})
        if section.get('point') is not None:
            entity = _more_point(ctx, section['sketch'], section['point'])[1]
        else:
            profiles = _more_profiles(ctx, section['sketch'], section['profiles'])
            if profiles.count != 1:
                raise Unsupported('a loft section with several regions is not supported yet')
            entity = profiles.item(0)
        inp.loftSections.add(entity)
    rails = row.get('rails') or []
    centerline = row.get('centerline')
    if rails and centerline:
        raise Unsupported('a loft with rails and a center line is not supported yet')
    for rail in rails:
        _more_walk('rail', rail, ('sketch', 'curves'))
        # centerLineOrRails is unverified.
        inp.centerLineOrRails.addRail(_more_sketch_path(ctx, rail['sketch'], rail['curves']))
    if centerline:
        _more_walk('center line', centerline, ('sketch', 'curves'))
        inp.centerLineOrRails.addCenterLine(
            _more_sketch_path(ctx, centerline['sketch'], centerline['curves']))
    inp.isSolid = True
    new = (row.get('operation') or 'new_body') == 'new_body'
    bodies = None if new else _more_participants(ctx, row)
    if bodies is not None:
        inp.participantBodies = bodies  # unverified on lofts
    return _more_add(ctx, features, inp)


@_more_checked('sweep', ('sketch', 'profiles', 'path_sketch', 'path', 'path_body', 'path_edges',
                         'orientation', 'twist', 'rails', 'operation', 'targets', 'participants'),
               {'scale': (None,), 'rail_fit': ('scale',), 'target_features': ([],),
                'whole_curves': (False, True)})
def step_sweep(ctx, row):
    # "whole_curves" only says how a wall is split into faces, and "path_body" only narrows the
    # edge picks. With edges picked, "path_sketch" and "path" are left over.
    if row.get('path_body') is not None and not row.get('path_edges'):
        raise Unsupported('a sweep along a whole body edge loop is not supported yet')
    profiles = _more_profiles(ctx, row['sketch'], row['profiles'])
    profile = profiles.item(0) if profiles.count == 1 else profiles
    if row.get('path_edges'):
        path = _more_path(ctx, [ctx.edge_at(p) for p in row['path_edges']])
    else:
        path = _more_sketch_path(ctx, row['path_sketch'], row['path'])
    features = ctx.root.features.sweepFeatures
    inp = features.createInput(profile, path, ctx.operation(row))
    orientation = row.get('orientation', 'perpendicular')
    if orientation == 'parallel':
        # SweepOrientationTypes is unverified.
        inp.orientation = ctx.adsk.fusion.SweepOrientationTypes.ParallelOrientationType
    elif orientation != 'perpendicular':
        raise Unsupported('a sweep with a fixed direction is not supported yet')
    if row.get('twist') is not None:
        inp.twistAngle = ctx.value(row['twist'], 'deg')  # unverified
    rails = row.get('rails') or []
    if len(rails) > 1:
        raise Unsupported('a sweep with several guide rails is not supported yet')
    for rail in rails:
        _more_walk('rail', rail, ('sketch', 'curves'))
        inp.guideRail = _more_sketch_path(ctx, rail['sketch'], rail['curves'])  # unverified
    new = (row.get('operation') or 'new_body') == 'new_body'
    bodies = None if new else _more_participants(ctx, row)
    if bodies is not None:
        inp.participantBodies = bodies  # unverified on sweeps
    return _more_add(ctx, features, inp)


def _more_internal(ctx, face, point):
    cylinder = face.geometry
    if cylinder.surfaceType != ctx.adsk.core.SurfaceTypes.CylinderSurfaceType:
        raise Unsupported('a thread needs a cylindrical face')
    delta = _more_add3(tuple(point), _more_mm(cylinder.origin), -1.0)
    axis = _more_unit(_more_dir(cylinder.axis))
    radial = _more_add3(delta, axis, -_more_dot(delta, axis))
    ok, normal = face.evaluator.getNormalAtPoint(ctx.point(point))
    if not ok:
        raise Unsupported('the direction of the threaded face could not be read')
    return _more_dot(radial, _more_dir(normal)) < 0


@_more_checked('thread', ('face', 'designation', 'length', 'offset', 'class', 'hand', 'form',
                          'body', 'additional_faces', 'continuous_flanks', 'old_auto_size',
                          'face_as_drawn', 'series_from_designation', 'single_face_selection',
                          'cone_tip', 'start_on_face', 'modeled'),
               {'from': (None,), 'up_to': (None,), 'starts': (1,),
                'ease_out': (None,),
                'to_bottom': (False,), 'tip': ('none',), 'chamfer_angle': (None,),
                'chamfer_depth': (None,), 'clearance': (None,), 'target_bodies': ([],)})
def step_thread(ctx, row):
    # "cone_tip", "start_on_face", "continuous_flanks", "old_auto_size", and "face_as_drawn"
    # shape only a modeled groove. Fusion cuts its own, so the check of the result decides
    # whether it is the same one. "series_from_designation" and
    # "single_face_selection" say how SolidCraft reads the row again when it is edited, and "body"
    # only narrows the face picks.
    designation = row.get('designation')
    if not designation:
        raise Unsupported('a thread sized from its face is not supported yet')
    unified = row.get('form') == 'unified' or ' UN' in designation
    if not unified and not designation.startswith('M'):
        raise Unsupported('the thread %s is not supported yet' % designation)
    if row.get('form') not in (None, 'unified', 'metric'):
        raise Unsupported('a "%s" thread form is not supported yet' % row['form'])
    if row.get('offset') is not None and row.get('length') is None:
        raise Unsupported('a thread offset without a length is not supported yet')
    points = [row['face']] + (row.get('additional_faces') or [])
    faces = [ctx.face_at(point) for point in points]
    sides = set(_more_internal(ctx, face, point) for face, point in zip(faces, points))
    if len(sides) != 1:
        raise Unsupported('threads inside and outside in one step are not supported yet')
    internal = sides.pop()
    profile = 'ANSI Unified Screw Threads' if unified else 'ISO Metric profile'
    if unified:
        thread_class = row.get('class') or ('2B' if internal else '2A')
    else:
        thread_class = row.get('class') or ('6H' if internal else '6g')
    right = row.get('hand', 'right') == 'right'
    features = ctx.root.features.threadFeatures
    fusion = ctx.adsk.fusion
    if hasattr(fusion, 'ThreadInfo') and hasattr(fusion.ThreadInfo, 'create'):
        info = fusion.ThreadInfo.create(False, internal, profile, designation, thread_class, right)
    else:
        info = features.createThreadInfo(internal, profile, designation, thread_class)
    if not info:
        raise Unsupported('Fusion has no thread %s of class %s' % (designation, thread_class))
    inp = features.createInput(ctx.collection(faces), info)
    inp.isModeled = bool(row.get('modeled'))
    if hasattr(info, 'isRightHanded'):
        info.isRightHanded = right
    else:
        inp.isRightHanded = right
    length = row.get('length')
    inp.isFullLength = length is None
    if length is not None:
        inp.threadLength = ctx.value(length, 'mm')
        inp.threadOffset = ctx.value(row.get('offset') or '0 mm', 'mm')
    return _more_add(ctx, features, inp)


# A coil. Fusion's CoilFeatures can list and read coils but has no call that makes one, so the
# section is swept along a helix wire, as SolidCraft's screw motion makes it.

def _more_coil_section(section, radius, size):
    """The section's corners (across the diameter, along the axis) and depth, none for a circle
    (crates/doc/src/eval.rs)."""
    half = size / 2
    if section == 'circular':
        return None, size
    if section == 'square':
        return [(radius - half, -half), (radius + half, -half), (radius + half, half),
                (radius - half, half)], size
    if section == 'triangle':
        depth = size * math.sqrt(3) / 2
        return [(radius - depth / 2, 0.0), (radius + depth / 2, -half),
                (radius + depth / 2, half)], depth
    raise Unsupported('a "%s" coil section is not supported yet' % section)


def _more_coil_plan(section, size, radius, turns):
    """The volume (mm3) of the coil, and section places just inside and just outside it."""
    corners, _ = _more_coil_section(section, radius, size)
    if corners is None:
        area, middle = math.pi * size * size / 4, (radius, 0.0)
        rim = [(radius + size / 2 * x, size / 2 * y)
               for x, y in ((1, 0), (0, 1), (-1, 0), (0, -1))]
    else:
        rim = corners
        middle = tuple(sum(c[i] for c in corners) / len(corners) for i in range(2))
        pairs = list(zip(corners, corners[1:] + corners[:1]))
        area = abs(sum(a[0] * b[1] - b[0] * a[1] for a, b in pairs)) / 2
    # A screw motion of a section in the axis plane sweeps its area round its middle's circle.
    volume = area * 2 * math.pi * middle[0] * turns
    places = [tuple(middle[i] + (corner[i] - middle[i]) * size_ for i in range(2))
              for corner in rim for size_ in (0.96, 1.04)]
    return volume, places


def _more_coil_wire(ctx, base, axis, start, pitch, turns, left):
    """A hidden body holding the helix from `start` about `axis`."""
    core, fusion = ctx.adsk.core, ctx.adsk.fusion
    manager = fusion.TemporaryBRepManager.get()
    heading = core.Vector3D.create(*axis)
    wire = manager.createHelixWire(ctx.point(list(base)), heading, ctx.point(list(start)),
                                   pitch / 10, turns, 0)
    if not wire:
        raise Unsupported('Fusion did not make the helix')

    def turning():
        """1 when the helix turns counterclockwise seen from the tip of its axis."""
        evaluator = wire.edges.item(0).evaluator
        ok, low, high = evaluator.getParameterExtents()
        ok, quarter = evaluator.getPointAtParameter(low + (high - low) / (4 * turns))
        first = _more_add3(start, base, -1.0)
        second = _more_add3(_more_mm(quarter), base, -1.0)
        return 1 if _more_dot(_more_cross(first, second), axis) > 0 else -1

    wanted = -1 if left else 1
    if turning() != wanted:
        # createHelixWire makes right-handed helices. A mirror in the plane of the axis and the
        # start keeps both and turns the helix the other way.
        normal = _more_unit(_more_cross(axis, _more_add3(start, base, -1.0)))
        mirror = core.Matrix3D.create()
        about = [c / 10 for c in base]
        for i in range(3):
            for j in range(3):
                mirror.setCell(i, j, (1 if i == j else 0) - 2 * normal[i] * normal[j])
            mirror.setCell(i, 3, 2 * normal[i] * _more_dot(normal, about))
        if not manager.transform(wire, mirror) or turning() != wanted:
            raise Unsupported('the helix could not be made to turn the saved way')
    holder = ctx.root.features.baseFeatures.add()
    holder.startEdit()
    body = ctx.root.bRepBodies.add(wire, holder)
    holder.finishEdit()
    body.isLightBulbOn = False
    ctx.helpers.add(body.entityToken)
    return body


@_more_checked('coil', ('base', 'axis', 'axis_ref', 'diameter', 'pitch', 'turns', 'section',
                        'section_size', 'position', 'start_angle', 'clockwise', 'reversed',
                        'operation', 'targets'),
               {'sketch': (None,), 'profiles': ({'type': 'all'},), 'end_cut': ('axial',),
                'target_features': ([],)})
def step_coil(ctx, row):
    if row.get('diameter') is None or row.get('section_size') is None:
        raise Unsupported('a coil without its own diameter and section size is not supported yet')
    if row.get('axis_ref') is not None:
        base, axis = ctx.axis_line(row['axis_ref'])
    else:
        base = _more_numbers(ctx, row['base'], 'mm')
        axis = _more_numbers(ctx, row.get('axis') or [0, 0, 1], '')
    k = _more_unit(axis)
    if row.get('reversed'):
        k = tuple(-c for c in k)
    diameter, size = ctx.number(row['diameter'], 'mm'), ctx.number(row['section_size'], 'mm')
    pitch, turns = ctx.number(row['pitch'], 'mm'), ctx.number(row['turns'], '')
    if not (diameter > 0 and size > 0 and turns > 0 and abs(pitch) > 0):
        raise Unsupported('the coil diameter, section size, pitch, and turns are not all positive')
    section = row.get('section') or 'circular'
    depth = _more_coil_section(section, 0.0, size)[1]
    radius = diameter / 2 + (row.get('position') or 0) * depth / 2
    if radius <= depth / 2:
        raise Unsupported('the section reaches the coil\'s axis')
    x0 = (1.0, 0.0, 0.0)
    if math.sqrt(_more_dot(_more_cross(k, x0), _more_cross(k, x0))) <= 1e-6:
        raise Unsupported('a coil about the X axis is not supported yet')
    x0 = _more_unit(_more_add3(x0, k, -_more_dot(k, x0)))
    angle = math.radians(ctx.number(row['start_angle'], 'deg')) if row.get('start_angle') else 0.0
    x = _more_add3(tuple(c * math.cos(angle) for c in x0), _more_cross(k, x0), math.sin(angle))
    left = bool(row.get('clockwise'))
    turn_axis = tuple(-c for c in k) if left else k
    volume, places = _more_coil_plan(section, size, radius, turns)

    info = helper_sketch(ctx, row, custom(list(base), list(x), list(k)))
    curves = info.sketch.sketchCurves
    corners = _more_coil_section(section, radius, size)[0]
    if corners is None:
        curves.sketchCircles.addByCenterRadius(sketch_point(ctx, info, [radius, 0.0]), size / 20)
    else:
        # Each line starts at the end of the one before, so the outline closes.
        made = [sketch_point(ctx, info, list(corner)) for corner in corners]
        lines = [curves.sketchLines.addByTwoPoints(made[0], made[1])]
        for point in made[2:]:
            lines.append(curves.sketchLines.addByTwoPoints(lines[-1].endSketchPoint, point))
        curves.sketchLines.addByTwoPoints(lines[-1].endSketchPoint, lines[0].startSketchPoint)
    profile = only_profile(info)
    wire = _more_coil_wire(ctx, base, k, _more_add3(base, x, radius), pitch, turns, left)
    features = ctx.root.features.sweepFeatures
    fusion = ctx.adsk.fusion

    def sweep(operation):
        inp = features.createInput(profile, _more_path(ctx, [wire.edges.item(0)]), operation)
        if (operation != fusion.FeatureOperations.NewBodyFeatureOperation
                and _more_participants(ctx, row) is not None):
            inp.participantBodies = _more_participants(ctx, row)  # unverified on sweeps
        return _more_add(ctx, features, inp)

    # Which way Fusion holds the section along a helix is unverified for square and triangular
    # ones, so the coil is built on its own first, then its size and section places are read.
    trial = sweep(fusion.FeatureOperations.NewBodyFeatureOperation)
    body = trial.bodies.item(0)
    accuracy = fusion.CalculationAccuracy.VeryHighCalculationAccuracy
    found = body.getPhysicalProperties(accuracy).volume * 1000
    if abs(found - volume) > 1e-4 * volume:
        raise Unsupported('the swept coil does not have the coil\'s volume')
    # BRepBody.pointContainment is unverified.
    outside = fusion.PointContainment.PointOutsidePointContainment
    within = fusion.PointContainment.PointInsidePointContainment
    for turn in (0.01, turns / 2, turns - 0.01):
        for index, (u, v) in enumerate(places):
            spot = _more_add3(_more_add3(base, x, u), k, v)
            spot = _more_turn(spot, base, turn_axis, 2 * math.pi * turn)
            spot = _more_add3(spot, k, pitch * turn)
            # Places alternate: just inside the section, then just outside it.
            if body.pointContainment(ctx.point(list(spot))) != (outside if index % 2 else within):
                raise Unsupported('the swept coil does not keep its section the saved way')
    ctx.notes.append('the coil "%s" is built from numbers, not from its parameters'
                     % (row.get('name') or 'coil'))
    if (row.get('operation') or 'new_body') == 'new_body':
        return trial
    if not trial.deleteMe():
        raise Unsupported('a trial of the coil could not be removed')
    return sweep(ctx.operation(row))


# The converter reads these lines to know which steps the script builds, so keep one per line.
HANDLERS['fillet'] = step_fillet
HANDLERS['chamfer'] = step_chamfer
HANDLERS['shell'] = step_shell
HANDLERS['draft'] = step_draft
HANDLERS['hole'] = step_hole
HANDLERS['pattern'] = step_pattern
HANDLERS['mirror'] = step_mirror
HANDLERS['move'] = step_move
HANDLERS['offset_face'] = step_offset_face
HANDLERS['delete_face'] = step_delete_face
HANDLERS['remove'] = step_remove
HANDLERS['split'] = step_split
HANDLERS['split_face'] = step_split_face
HANDLERS['loft'] = step_loft
HANDLERS['sweep'] = step_sweep
HANDLERS['thread'] = step_thread
HANDLERS['coil'] = step_coil
