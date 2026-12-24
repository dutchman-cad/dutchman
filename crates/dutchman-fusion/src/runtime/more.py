# Handlers for the steps after the basics. This file follows core.py in the generated script, so
# HANDLERS, Unsupported, select_profiles, and remove_after are already defined there, and the runner names each
# feature, checks it, and records the bodies it made.
#
# Fusion calls marked "unverified" are not yet proven by a run on a real Fusion. Every handler
# refuses (and the runner brings in the finished shape) when such a call fails.
import math
import re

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
    if kind == 'two_distance':
        return _more_two_distance(ctx, row, edges, style)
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


_MORE_QUARTER = math.sqrt(2.0) - 1.0  # the rho of a conic that is a quarter of an ellipse


def _more_square_edge(ctx, edge):
    """A straight convex edge between two flat faces at a right angle: its start and end, and
    the directions that lead from the edge into each of the two faces."""
    if curve_kind(ctx, edge) != 'line':
        raise Unsupported('a two-distance fillet of a curved edge is not supported yet')
    start, end = mm(edge.startVertex.geometry), mm(edge.endVertex.geometry)
    middle = tuple((a + b) / 2 for a, b in zip(start, end))
    faces = list(edge.faces)
    if len(faces) != 2 or any(surface_of(ctx, face)[0] != 'plane' for face in faces):
        raise Unsupported('a two-distance fillet of an edge between anything but two flat '
                          'faces is not supported yet')
    normals = []
    for face in faces:
        ok, normal = face.evaluator.getNormalAtPoint(ctx.point(list(middle)))
        if not ok:
            raise Unsupported('a face of the filleted edge gave no normal')
        normals.append(_more_dir(normal))
    if abs(_more_dot(*normals)) > 1e-9:
        raise Unsupported('a two-distance fillet of faces that are not square to each other is '
                          'not supported yet')
    one, two = normals
    inside = ctx.adsk.fusion.PointContainment.PointInsidePointContainment
    within = _more_add3(_more_add3(middle, one, -1e-3), two, -1e-3)
    beside = _more_add3(_more_add3(middle, one, 1e-3), two, -1e-3)
    body = edge.body  # unverified: BRepEdge.body
    if _more_contains(ctx, body, within) != inside or _more_contains(ctx, body, beside) == inside:
        raise Unsupported('a two-distance fillet of an inside corner is not supported yet')
    negated = lambda v: tuple(-c for c in v)
    return start, end, negated(two), negated(one)


def _more_two_distance(ctx, row, edges, style):
    """A two-distance fillet as SolidCraft makes it on a square edge: the corner outside a
    quarter of an ellipse, cut away along the edge."""
    _more_walk('two-distance fillet', style, ('type', 'distance2'), {'flip': (False, True)})
    if len(edges) != 1:
        raise Unsupported('a two-distance fillet of several edges is not supported yet')
    if not ctx.stated or ctx.stated.get('center_mm') is None:
        raise Unsupported('which face takes which distance can only be proven with the '
                          'original\'s measures after this step, and there are none')
    sizes = [ctx.number(row['radius'], 'mm'), ctx.number(style['distance2'], 'mm')]
    if min(sizes) <= 0:
        raise Unsupported('a fillet distance is not greater than zero')
    name = row.get('name') or 'fillet'
    alike = abs(sizes[0] - sizes[1]) <= 1e-9
    for first, second in [sizes] if alike else [sizes, sizes[::-1]]:
        # Read again for each try: a removed cut leaves the earlier references unusable.
        edge = ctx.edge_at(row['edges'][0], (row.get('edge_refs') or [None])[0])
        start, end, into_one, into_two = _more_square_edge(ctx, edge)
        body = edge.body
        along = _more_unit(_more_add3(end, start, -1.0))
        info = helper_sketch(ctx, row, custom(list(start), list(into_one), list(into_two)))
        lines = info.sketch.sketchCurves.sketchLines
        place = lambda a, b: info.sketch.modelToSketchSpace(ctx.point(
            list(_more_add3(_more_add3(start, into_one, a), into_two, b))))
        one = lines.addByTwoPoints(place(0, 0), place(first, 0))
        two = lines.addByTwoPoints(one.startSketchPoint, place(0, second))
        info.sketch.sketchCurves.sketchConicCurves.add(  # this rho is elliptical on 2707.1.38
            one.endSketchPoint, two.endSketchPoint, place(0, 0), _MORE_QUARTER)
        features = ctx.root.features.extrudeFeatures
        inp = features.createInput(only_profile(info),
                                   ctx.adsk.fusion.FeatureOperations.CutFeatureOperation)
        way = ctx.adsk.fusion.ExtentDirections
        backward = (_more_dot(info.normal, along) < 0) != info.flip
        _more_ok(inp.setOneSideExtent(
            ctx.adsk.fusion.DistanceExtentDefinition.create(
                ctx.value(math.dist(start, end), 'mm')),
            way.NegativeExtentDirection if backward else way.PositiveExtentDirection,
            ctx.value('0 deg', 'deg')))
        inp.participantBodies = [body]
        made = _more_add(ctx, features, inp)
        if ctx.measures_like(ctx.stated):
            ctx.notes.append('the fillet "%s" is built as a cut of its cross-section (a conic) '
                             'along the edge; it is not a fillet in Fusion, and its sizes and '
                             'length do not follow the part' % name)
            return made
        if not made.deleteMe() or not info.sketch.deleteMe():
            raise Unsupported('a trial of the fillet could not be removed')
    raise Unsupported('the two-distance fillet does not measure like the original\'s')


def _more_first_face(ctx, edge, point, flip):
    """The face that takes the first distance: the one facing up most, the other with flip.
    None when both face up alike."""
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
        return None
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
            # Where a side is not told by its direction, the measures of the part decide.
            if j <= i or other.entityToken not in tangent or None in (firsts[i], firsts[j]):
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

    def build(flips):
        edges = _more_edges(ctx, row)
        inp = features.createInput2()
        tokens = []
        for edge, point, flip in zip(edges, row['edges'], flips):
            face = _more_first_face(ctx, edge, point, row.get('flip', False))
            tokens.append(None if face is None else face.entityToken)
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
        return _more_add(ctx, features, inp), tokens

    def settle(flips):
        """The chamfer with every edge whose first face is told the right way round."""
        flips = list(flips)
        for _ in range(2):
            feature, tokens = build(flips)
            wrong = []
            for index, (token, point) in enumerate(zip(tokens, row['edges'])):
                if token is None:
                    continue
                # measureMinimumDistance is unverified.
                found = list(ctx.design.findEntityByToken(token))
                if not found:
                    raise Unsupported('a chamfered face was not found again')
                setback = min(ctx.app.measureManager.measureMinimumDistance(
                    ctx.point(point), face).value for face in found)
                if abs(setback - wanted) > 1e-4:
                    wrong.append(index)
            if not wrong:
                return feature, flips
            feature.deleteMe()
            for index in wrong:
                flips[index] = not flips[index]
        raise Unsupported('the chamfer distances do not run along the saved faces')

    alike = [index for index, (edge, point) in enumerate(zip(_more_edges(ctx, row), row['edges']))
             if _more_first_face(ctx, edge, point, False) is None]
    if not alike:
        return settle([False] * len(row['edges']))[0]
    return settle(_more_alike_flips(ctx, len(row['edges']), alike, settle))[0]


def _more_alike_flips(ctx, count, alike, settle):
    """Which way round to chamfer the edges in `alike`, whose two faces face up alike: every way
    is built and measured against the original right after this step, and one alone may fit."""
    if not ctx.stated or ctx.stated.get('center_mm') is None:
        raise Unsupported('unequal chamfers where both faces face up alike need the original\'s '
                          'measures after this step, and there are none')
    if len(alike) > 4:
        raise Unsupported('unequal chamfers on more than four edges whose two faces face up '
                          'alike are not supported yet')
    fitting = []
    for tried in range(2 ** len(alike)):
        flips = [False] * count
        for bit, index in enumerate(alike):
            flips[index] = bool(tried >> bit & 1)
        feature, flips = settle(flips)
        if ctx.measures_like(ctx.stated):
            fitting.append(flips)
        if not feature.deleteMe():
            raise Unsupported('a trial of the chamfer could not be removed')
    if len(fitting) > 1:
        raise Unsupported('the chamfer measures the same either way round, so which face takes '
                          'which distance cannot be told')
    if not fitting:
        raise Unsupported('no way round makes the chamfer measure like the original')
    return fitting[0]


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
        # The faces are passed as a list.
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


def _more_hole_position(ctx, row, inp):
    """Place a hole that is not at sketch points: by its two edges, by a sketch that carries
    the formulas of "at", or at the point itself."""
    # The start must be on a face of the design as built, so "position_in_component" and
    # "old_surface_start", which say how a start off a face moves, change nothing here.
    at = row.get('at')
    position = [ctx.number(c, 'mm') for c in at] if at is not None else row['position']
    direction = _more_unit([ctx.number(c, '') for c in row['direction']])
    face = ctx.face_at(position)
    ok, outward = face.evaluator.getNormalAtPoint(ctx.point(position))
    if not ok or _more_dot(_more_dir(outward), direction) > -0.9999:
        raise Unsupported('a hole that is not square into its face is not supported yet')
    references = row.get('references') or []
    if references:
        if len(references) != 2 or any(one.get('circle') is not None for one in references):
            raise Unsupported('a hole placed by anything but two straight edges is not '
                              'supported yet')
        if at is not None:
            raise Unsupported('a hole placed by both formulas and edges is not supported yet')
        edges = []
        for one in references:
            _more_walk('hole reference', one, ('edge', 'distance'), {'circle': (None,)})
            edge = ctx.edge_at(one['edge'])
            if curve_kind(ctx, edge) != 'line':
                raise Unsupported('a hole placed from a curved edge is not supported yet')
            edges.append((edge, ctx.value(one['distance'], 'mm')))
        # Measured on 2707.1.38: each distance is from its edge, and the point is a guess.
        _more_ok(inp.setPositionByPlaneAndOffsets(
            face, ctx.point(position), edges[0][0], edges[0][1], edges[1][0], edges[1][1]))
        return
    if at is not None and _more_hole_formulas(ctx, row, inp, face, position, direction, at):
        return
    _more_ok(inp.setPositionByPoint(face, ctx.point(position)))


def _more_hole_formulas(ctx, row, inp, face, position, direction, at):
    """Place the hole by a sketch point on its face, dimensioned with the formulas of "at".
    False when no formula can be carried, so that the hole goes to the point itself."""
    name = row.get('name') or 'hole'
    normal = world_axis(direction)
    # The coordinate along the hole only says how far the point is from the face, and SolidCraft
    # moves the start onto the face whatever it says.
    # A sketch on a face has the design's origin, dropped onto the face, as its own, so each
    # coordinate along the face is also the distance from it.
    wanted = {axis: at[axis] for axis in range(3) if axis != normal and follows(ctx, at[axis])}
    if normal is None:
        wanted = {}
        if any(follows(ctx, expr) for expr in at):
            ctx.notes.append('%s: the formula of the hole position is lost, because its face '
                             'is slanted' % name)
    if not wanted:
        return False
    sketch = new_sketch(ctx, face, True)
    sketch.name = name + ' position'
    info = SketchInfo(sketch, {'sketch': {'points': [], 'curves': []}},
                      (position, [1, 0, 0], [0, 1, 0]))
    point = sketch.sketchPoints.add(sketch.modelToSketchSpace(ctx.point(position)))
    lost = place_by(ctx, info, sketch.originPoint, point, position, wanted)
    if len(lost) == len(wanted):
        sketch.deleteMe()
        ctx.notes.append('%s: the formula of the hole position is lost; the hole is at the '
                         'place it gives now' % name)
        return False
    if lost:
        ctx.notes.append('%s: the formula of the hole position is lost for %s'
                         % (name, ', '.join('XYZ'[axis] for axis in lost)))
    moved = scale(vector_list(sketch.sketchToModelSpace(point.geometry)), 10)
    if not _more_close(moved, position, 1e-6):
        raise Unsupported('the dimensions of the hole position move it off its place')
    _more_ok(inp.setPositionBySketchPoints(ctx.collection([point])))
    fusion_normal = _more_cross(_more_dir(sketch.xDirection), _more_dir(sketch.yDirection))
    if _more_dot(direction, fusion_normal) > 0:
        inp.isDefaultDirection = False
    return True


@_more_checked('hole', ('position', 'direction', 'diameter', 'depth', 'hole', 'points', 'to',
                        'thread', 'thread_depth', 'hand', 'thread_class', 'saved_drill_for',
                        'position_in_component', 'participants', 'clearance', 'hardware', 'at',
                        'references'),
               {'from_position': (False,), 'modeled': (False,),
                'auto_thread_diameter': (False,), 'to_ref': (None,),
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
        # Fusion drills against the sketch normal unless told otherwise (measured on 2707.1.38,
        # with the sketch's xDirection and yDirection; setting isDefaultDirection is
        # unverified).
        fusion_normal = _more_cross(_more_dir(info.sketch.xDirection),
                                    _more_dir(info.sketch.yDirection))
        if _more_dot(direction, fusion_normal) > 0:
            inp.isDefaultDirection = False
    else:
        _more_hole_position(ctx, row, inp)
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
    made = []
    for reference in _more_repeated(ctx, features):
        seed = _more_row(ctx, reference)
        # A pattern that leaves copies out, or is uneven, is built from several Fusion patterns.
        made.extend(ctx.copies.get(seed['id']) if seed and seed['id'] in ctx.copies
                    else [_more_seed(ctx, reference)])
    return made


def _more_repeated(ctx, references):
    """The steps SolidCraft copies for `references`, in its order. As there, a suppressed step
    is left out, a sketch picked with what is built from it is carried along, and the rest are
    taken in timeline order, however they were picked."""
    table = (ctx.names, ctx.objects)
    kept = [one for one in references
            if one not in ctx.suppressed or any(one in known for known in table)]
    if references and not kept:
        raise Unsupported('every step it repeats is suppressed, so it repeats nothing')
    rows = {one: _more_row(ctx, one) for one in kept}
    built = [one for one in kept if (rows[one] or {}).get('type') != 'sketch']
    if kept and not built:
        raise Unsupported('only sketches are picked to repeat, which repeats nothing: pick the '
                          'features built from them')
    for one in built:
        row = rows[one] or {}
        # A repeat of bodies has not been measured as something to repeat again.
        if row.get('type') in ('pattern', 'mirror') and row.get('bodies'):
            raise Unsupported('repeating the %s "%s" is not supported yet'
                              % (row['type'], row.get('name') or row['type']))
    # Fusion 2707.1.38 made the same shape with several features listed in either order.
    order = list(ctx.rows)
    steps, seen = [], set()
    for one in sorted(built, key=lambda one: order.index(rows[one]['id']) if rows[one]
                      else len(order)):
        key = rows[one]['id'] if rows[one] else one
        if key not in seen:
            seen.add(key)
            steps.append(one)
    return steps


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


# A face list can hold a whole merged wall after a join (measured on 2707.1.38), which matches
# no copy. So a match that fails does not say the copies are in the wrong places.
_MORE_UNPLACED = ('the pattern copies could not be matched to the saved places from the faces '
                  'Fusion lists')


def _more_faces(faces):
    """The centroid (mm) and area of each face. Fusion's face vectors have no count. A pattern
    element's faces, their centroids, and their areas were read on 2707.1.38."""
    return [(_more_mm(face.centroid), face.area) for face in faces]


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


def _more_place(ctx, feature, source, expected, doubted, known):
    """See where the copies stand, where that is in doubt.

    False when that had to be told from the geometry and could not. PatternElement.transform
    does not say where a copy stands, so only faces are compared."""
    if not doubted:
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
    for index, element in enumerate(elements):
        slots = _more_slots(_more_faces(element.faces), moved)
        if len(slots) == 1:
            claims.setdefault(slots[0], []).append(index)
    paired = {slot: found[0] for slot, found in claims.items() if len(found) == 1}
    if not copies <= set(paired):
        # The new bodies can tell where the elements cannot.
        stood = [_more_slots(_more_faces(body.faces), moved)
                 for body in _more_new_bodies(ctx, known)]
        if not stood or any(len(slots) != 1 for slots in stood) \
                or {slots[0] for slots in stood} != copies:
            return False
    return True


# A pattern that skips copies is built without suppressing any: each run of evenly spaced kept
# copies, counted from the original, is a pattern of its own, and each copy that moves in two
# directions at once is one more. We measured why on 2707.1.38: of four elements, setting
# isSuppressed on the first took the second copy, on the second took the fourth, and on the
# other two took none, every write raised, and setting False brought nothing back.

_MORE_MOST_RUNS = 100


def _more_runs(places):
    """`places`, the kept copies in spacings from the original, as (step, quantity) patterns."""
    left, runs = set(places), []
    for step in sorted(left, key=lambda place: (abs(place), -place)):
        if step not in left:
            continue
        quantity = 1
        while step * quantity in left:
            left.remove(step * quantity)
            quantity += 1
        runs.append((step, quantity))
    return runs


def _more_built_runs(ctx, row, features, inputs, note=None):
    """One pattern for each entry of `inputs`, a function of the entities that gives the
    input. Returns the first, which takes the step's name."""
    if len(inputs) > _MORE_MOST_RUNS:
        raise Unsupported('a pattern that skips this many copies is not supported yet')
    made = [_more_add(ctx, features, give(ctx.collection(_more_entities(ctx, row))))
            for give in inputs]
    name = row.get('name') or 'pattern'
    for number, feature in enumerate(made[1:], 2):
        feature.name = '%s (%d)' % (name, number)
    ctx.notes.append(note % name if note else
                     'the pattern "%s" is built from the copies it keeps (Fusion patterns: %d), '
                     'so changing its quantity does not change them' % (name, len(made)))
    if ctx.stated and ctx.stated.get('center_mm') is not None \
            and not ctx.measures_like(ctx.stated):
        raise Unsupported('the kept copies of the pattern do not measure like the original\'s')
    if row.get('features'):
        ctx.copies[row['id']] = made
    return made[0]


def _more_scaled(factor, expression):
    """`factor` times an expression."""
    if factor == 1:
        return expression
    return '(%d) * (%s)' % (factor, _more_source(None, expression))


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
    references = _more_repeated(ctx, row.get('features') or [])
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


def _more_along(ctx, direction, axis, sign, step, quantity):
    """The input of one pattern along one direction, `step` times that direction's spacing
    (its fourth item) apart."""
    features = ctx.root.features.rectangularPatternFeatures
    spacing_type = ctx.adsk.fusion.PatternDistanceType.SpacingPatternDistanceType

    def give(entities):
        inp = features.createInput(
            entities, axis, ctx.value(str(quantity), ''),
            ctx.value(_more_scaled(step * sign, direction[3]), 'mm'), spacing_type)
        inp.quantityTwo = ctx.value('1', '')
        return inp
    return give


def _more_listed(ctx, row, layout):
    """A pattern whose gaps come from a list, used in turn going out from the original: one
    Fusion pattern for each evenly spaced run of copies, each spacing a sum of the list's
    own expressions."""
    if layout.get('distance1') != 'count_list' or layout.get('spacing_list2') \
            or layout.get('distance2', 'count_spacing') != 'count_spacing':
        raise Unsupported('a list of spacings in this direction is not supported yet')
    if layout.get('dir2') is not None and layout.get('count2') is not None \
            and layout.get('spacing2') is not None and _more_count(ctx, layout['count2']) > 1:
        raise Unsupported('a list of spacings in a pattern of two directions is not supported '
                          'yet')
    gaps = layout.get('spacing_list1') or []
    if layout.get('dir1') is None or layout.get('count1') is None or not gaps:
        raise Unsupported('the pattern has no direction, quantity, or list of spacings')
    total = _more_count(ctx, layout['count1'])
    if total > MAX_ROWS or len(gaps) > MAX_ROWS:
        raise Unsupported('a pattern this large is not supported yet')
    sizes = [ctx.number(gap, 'mm') for gap in gaps]
    if min(sizes) <= 0:
        raise Unsupported('a spacing of the pattern is not greater than zero')
    alignment = layout.get('alignment', 'right')
    reversed_ = layout.get('reversed', False)
    skipped = _more_skips(layout.get('skip') or [], total, 1)

    def reach(steps):
        """How often each spacing of the list is in the way to the copy `steps` out."""
        whole, rest = divmod(steps, len(gaps))
        return tuple(whole + (1 if index < rest else 0) for index in range(len(gaps)))

    def length(times):
        return sum(n * size for n, size in zip(times, sizes))

    places = {}  # slot -> (side, times each spacing is taken)
    for i in range(1, total):
        multiplier = _more_multiplier(alignment, i, reversed_)
        places[i] = (1 if multiplier > 0 else -1, reach(abs(multiplier)))
    left = {place for i, place in places.items() if (i, 0) not in skipped}
    if not left:
        raise Unsupported('the pattern makes no copy, which is not supported yet')
    unit = _more_unit(layout['dir1'])
    axis, sign = _more_axis(ctx, (0.0, 0.0, 0.0), unit)
    inputs = []
    for side, times in sorted(left, key=lambda place: (length(place[1]), -place[0])):
        if (side, times) not in left:
            continue
        # A run holds the copies whose way is a whole multiple of the first one's, spacing by
        # spacing, so that they stay in place when the spacings change.
        quantity = 1
        while (side, tuple(quantity * n for n in times)) in left:
            left.remove((side, tuple(quantity * n for n in times)))
            quantity += 1
        spacing = ' + '.join(
            '%d * (%s)' % (n, _more_source(ctx, gap)) for n, gap in zip(times, gaps) if n)
        inputs.append(_more_along(ctx, (None, None, None, spacing), axis, sign * side, 1,
                                  quantity))
    images = []
    for i in range(1, total):
        side, times = places[i]
        move = tuple(c * side * length(times) for c in unit)
        images.append(None if (i, 0) in skipped else
                      _more_rigid([_more_add3(p, move) for p in _MORE_PROBES]))
    made = _more_built_runs(
        ctx, row, ctx.root.features.rectangularPatternFeatures, inputs,
        'the pattern "%%s" has a list of spacings, so it is built from one Fusion pattern for '
        'each distance from the original (%d); changing its quantity or adding a spacing does '
        'not change them' % len(inputs))
    return made, images


# Repeating a pattern. As SolidCraft does, a pattern or mirror of a pattern or mirror repeats all
# that the inner one copied, and not its original, at each of its own places. We measured on
# 2707.1.38 that Fusion does the same when the inner pattern or mirror is one of the entities:
# with a rectangular pattern or a mirror outside, over a pattern of one or two copies, one of two
# features, or a mirror; and with a circular pattern over one-copy patterns. So the Fusion entities
# are the row's own, and each pattern stays one that follows its spacing. Two directions and a
# third level matched too. Path patterns follow from the same rule but were not run, and every
# case is checked against the measures of the original.

def _more_inner(ctx, row):
    """Whether a step repeats a pattern or mirror. It is then checked, so it needs measures."""
    if not row.get('features'):
        return False
    inner = [one for one in _more_repeated(ctx, row['features'])
             if (_more_row(ctx, one) or {}).get('type') in ('pattern', 'mirror')]
    if inner and not (ctx.stated and ctx.stated.get('center_mm')):
        raise Unsupported('a pattern of a pattern can only be checked with the original\'s '
                          'measures after this step, and there are none')
    return bool(inner)


def _more_check_repeat(ctx, new):
    if new:
        raise Unsupported('naming the new bodies of a repeated pattern is not supported yet')
    if not ctx.measures_like(ctx.stated):
        raise Unsupported('the repeated copies do not measure like the original\'s')


def _more_one_copy(ctx, directions, slot):
    """The input of a pattern that makes only the copy at `slot` of a grid."""
    moved = [number for number in range(len(directions)) if slot[number]]
    steps = [_more_multiplier(d[4], slot[number], d[5]) for number, d in enumerate(directions)]
    if len(moved) == 1:
        direction = directions[moved[0]]
        axis, sign = _more_axis(ctx, (0.0, 0.0, 0.0), direction[0])
        return _more_along(ctx, direction, axis, sign, steps[moved[0]], 2)
    move = (0.0, 0.0, 0.0)
    for direction, step in zip(directions, steps):
        move = _more_add3(move, direction[0], step * ctx.number(direction[3], 'mm'))
    length = math.sqrt(_more_dot(move, move))
    if length <= 1e-9:
        raise Unsupported('a copy of the pattern lies on the original')
    axis, sign = _more_axis(ctx, (0.0, 0.0, 0.0), _more_unit(move))
    return _more_along(ctx, (None, None, None, '%r mm' % round(length, 9)), axis, sign, 1, 2)


def _more_rectangular(ctx, row, layout):
    # As in SolidCraft, a distance mode reads only its own values: "spacing" or "extent".
    _more_walk('rectangular pattern', layout,
               ('type', 'dir1', 'count1', 'spacing1', 'dir2', 'count2', 'spacing2', 'skip',
                'alignment', 'alignment2', 'reversed', 'reversed2', 'distance1', 'distance2',
                'extent1', 'extent2', 'spacing_list1', 'spacing_list2'),
               {'reference1': (None,), 'reference2': (None,), 'skip_members': ([],),
                'copy_at_end1': (False,), 'copy_at_end2': (False,)})
    if 'count_list' in (layout.get('distance1'), layout.get('distance2')):
        return _more_listed(ctx, row, layout)
    for number in ('1', '2'):
        if layout.get('spacing_list' + number):
            _more_walk('rectangular pattern', {'spacing_list' + number: True}, ())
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
        # Fusion's symmetric pattern is even-handed. In one direction the copies get patterns
        # of their own; in two, it gets one more and drops the last.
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

    kept = [(i, j) for i in range(first[6]) for j in range(wanted_rows)
            if (i, j) != (0, 0) and (i, j) not in skipped]
    if (skipped or dropped) and not kept:
        raise Unsupported('the pattern skips every copy, which is not supported yet')
    images = [None if (i, j) in skipped else _more_rigid(expected[(i, j)])
              for i in range(first[6]) for j in range(wanted_rows) if (i, j) != (0, 0)]
    if skipped or dropped:
        both = [slot for slot in kept if 0 not in slot]
        if both and not (ctx.stated and ctx.stated.get('center_mm')):
            raise Unsupported('a copy that moves in both directions can only be checked with '
                              'the original\'s measures after this step, and there are none')
        inputs = []
        for number, direction in enumerate(directions):
            places = [_more_multiplier(direction[4], slot[number], direction[5])
                      for slot in kept if slot not in both and slot[number]]
            if places:
                axis, sign = _more_axis(ctx, (0.0, 0.0, 0.0), direction[0])
                inputs.extend(_more_along(ctx, direction, axis, sign, *run)
                              for run in _more_runs(places))
        inputs.extend(_more_one_copy(ctx, directions, slot) for slot in both)
        note = None
        if both:
            note = ('the pattern "%%s" is built from the copies it keeps (Fusion patterns: %d), '
                    'so changing its quantity does not change them, and a copy that moves in '
                    'both directions does not follow the spacings' % len(inputs))
        return _more_built_runs(ctx, row, features, inputs, note), images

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
        if _more_place(ctx, feature, source, expected, centered, known):
            return _more_healthy(ctx, feature), images
        feature.deleteMe()
    raise Unsupported(_MORE_UNPLACED)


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
    expected = {}
    for i in range(count):
        angle = math.radians(step * _more_multiplier(alignment, i, reversed_))
        expected[(i, 0)] = [_more_turn(p, origin, axis, angle) for p in _MORE_PROBES]
    skipped = _more_skips(layout.get('skip') or [], count, 1)
    features = ctx.root.features.circularPatternFeatures
    # Fusion's symmetric pattern is even-handed, and an even quantity has one more copy ahead.
    if skipped or (centered and count % 2 == 0):
        kept = [i for i in range(1, count) if (i, 0) not in skipped]
        if not kept:
            raise Unsupported('the pattern skips every copy, which is not supported yet')
        entity, sign = _more_axis(ctx, origin, axis)
        total_source = _more_source(ctx, layout['angle'])
        parts = _more_source(ctx, layout['count'])
        if not full:
            parts = '(%s) - 1' % parts

        def around(place, many):
            def give(entities):
                inp = features.createInput(entities, entity)
                inp.quantity = ctx.value(str(many), '')
                inp.totalAngle = ctx.value('(%d) * (%s) / (%s)' % (
                    place * (many - 1) * sign, total_source, parts), 'deg')
                inp.isSymmetric = False
                return inp
            return give

        places = [_more_multiplier(alignment, i, reversed_) for i in kept]
        images = [None if (i, 0) in skipped else _more_rigid(expected[(i, 0)])
                  for i in range(1, count)]
        return _more_built_runs(ctx, row, features,
                                [around(*run) for run in _more_runs(places)]), images
    source, known = _more_source_faces(ctx, row), ctx.body_tokens()
    for halve in ((False, True) if centered else (False,)):
        entity, sign = _more_axis(ctx, origin, axis)
        if not centered and (not full and alignment == 'left') != bool(reversed_):
            sign = -sign
        angle = layout['angle'] if sign > 0 else _more_negated(ctx, layout['angle'])
        if halve:
            angle = '(%s) / 2' % _more_source(ctx, angle)
        inp = features.createInput(ctx.collection(_more_entities(ctx, row)), entity)
        inp.quantity = ctx.value(layout['count'], '')
        inp.totalAngle = ctx.value(angle, 'deg')
        inp.isSymmetric = centered
        feature = _more_add(ctx, features, inp)
        if _more_place(ctx, feature, source, expected, centered, known):
            images = [_more_rigid(expected[(i, 0)]) for i in range(1, count)]
            return _more_healthy(ctx, feature), images
        feature.deleteMe()
    raise Unsupported(_MORE_UNPLACED)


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


# The steps whose solid can be built once more on its own, and the extrude ends that reach
# for other geometry, which may have changed since.
_MORE_TRIALS = ('extrude', 'revolve', 'box', 'cylinder', 'sphere', 'torus')
_MORE_REACHING = ('to', 'to2', 'from', 'through_all', 'through_all2', 'to_snapped_face')


def _more_row(ctx, reference):
    """The saved row of a built step, by id or name."""
    if isinstance(reference, str):
        found = [row for row in ctx.rows.values() if row.get('name') == reference]
        return found[-1] if found else None
    return ctx.rows.get(reference)


def _more_tool_box(ctx, seed):
    """The corners (mm) of the boxes round the solids a step adds or removes. Fusion's
    Feature.faces is no guide: after a join it lists whole merged walls (measured on
    2707.1.38). So the step is built once more as bodies of its own, measured, and taken out."""
    kind, extent = seed.get('type'), seed.get('extent') or {}
    name = seed.get('name') or kind
    later = list(ctx.rows)[list(ctx.rows).index(seed['id']) + 1:]
    if (kind not in _MORE_TRIALS
            or any(extent.get(key) not in (None, False) for key in _MORE_REACHING)
            or any(ctx.rows[one].get('type') == 'move' for one in later)):
        raise Unsupported('the copies along a curved path are counted from where "%s" sits, '
                          'which cannot be told for this kind of step' % name)
    trial = {key: value for key, value in seed.items()
             if key not in ('targets', 'target_features', 'participants', 'body_names',
                            'requested_body_names')}
    trial['operation'] = 'new_body'
    count = ctx.design.timeline.count
    planes, notes = dict(ctx.planes), len(ctx.notes)
    dropped, kept = ctx.dropped, ctx.kept
    try:
        made = _more_healthy(ctx, HANDLERS[kind](ctx, trial))
        boxes = [body.preciseBoundingBox for body in made.bodies]
        ends = [(_more_mm(box.minPoint), _more_mm(box.maxPoint)) for box in boxes]
    finally:
        removed = remove_after(ctx.design, count)
        # What the trial made is gone, and what it had to say was said when the step was built.
        ctx.planes, ctx.dropped, ctx.kept = planes, dropped, kept
        del ctx.notes[notes:]
    if not removed or not ends:
        raise Unsupported('a trial of "%s" could not be measured and removed' % name)
    return ends


def _more_seed_center(ctx, row):
    """The middle of the box round what is repeated, which places it along the path."""
    if row.get('bodies'):
        boxes = [ctx.body(name).preciseBoundingBox for name in row['bodies']]
        ends = [(_more_mm(b.minPoint), _more_mm(b.maxPoint)) for b in boxes]
        return tuple(sum(low[i] + high[i] for low, high in ends) / (2 * len(ends))
                     for i in range(3))
    ends = []
    for reference in row.get('features') or []:
        seed = _more_row(ctx, reference)
        # As in SolidCraft, a fillet or chamfer says nothing about where the copies start.
        if seed is not None and seed.get('type') not in ('fillet', 'chamfer'):
            ends.extend(_more_tool_box(ctx, seed))
    if not ends:
        raise Unsupported('where the repeated features are cannot be told')
    low = [min(one[0][i] for one in ends) for i in range(3)]
    high = [max(one[1][i] for one in ends) for i in range(3)]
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
    # Measuring the repeated features builds and removes them, so the path is read again.
    entities = _more_path_curve(ctx, layout)[0]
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
        if _more_place(ctx, feature, source, expected, count > 1, known):
            return _more_healthy(ctx, feature), motions
        feature.deleteMe()
    raise Unsupported(_MORE_UNPLACED)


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
    nested = _more_inner(ctx, row)
    known = ctx.body_tokens()
    feature, images = builders[kind](ctx, row, layout)
    new = _more_new_bodies(ctx, known)
    if nested:
        _more_check_repeat(ctx, new)
    elif row.get('bodies'):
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
    nested = _more_inner(ctx, row)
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
    if nested:
        _more_check_repeat(ctx, new)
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
    # A positive distance is outwards from the solid (measured on 2707.1.38, on the faces of a
    # rod and of a hole).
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
        keep = [b for b in pieces if b.pointContainment(point) != outside]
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
                         'orientation', 'twist', 'scale', 'rails', 'operation', 'targets', 'participants'),
               {'rail_fit': ('scale',), 'target_features': ([],),
                'whole_curves': (False, True)})
def step_sweep(ctx, row):
    # "whole_curves" only says how a wall is split into faces, and "path_body" only narrows the
    # edge picks. With edges picked, "path_sketch" and "path" are left over.
    if row.get('path_body') is not None and not row.get('path_edges'):
        raise Unsupported('a sweep along a whole body edge loop is not supported yet')
    if row.get('scale') is not None and abs(ctx.number(row['scale'], '') - 1) > 1e-12:
        return _more_tapered(ctx, row)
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


def _more_tapered(ctx, row):
    """A sweep that scales its profile, where that is a cone: one circle carried square to
    itself along one straight line from its center. It is an extrude with a taper."""
    other = 'a sweep with a scale is not supported yet for anything but one circle along a ' \
            'straight line from its center'
    if (row.get('twist') is not None or row.get('rails') or row.get('path_edges')
            or row.get('orientation', 'perpendicular') != 'perpendicular'
            or (row.get('profiles') or {}).get('type') != 'all' or len(row.get('path') or []) != 1 or row.get('path_sketch') is None
            or not isinstance(row['path'][0], str)):
        raise Unsupported(other)
    info, data = _more_sketch(ctx, row['sketch'])
    drawn = [curve for curve in data['curves'] if not is_reference(curve)]
    path_info, path_data = _more_sketch(ctx, row['path_sketch'])
    lines = [curve for curve in path_data['curves'] if curve['id'] == row['path'][0]]
    if len(drawn) != 1 or drawn[0]['type'] != 'circle' or len(lines) != 1 \
            or lines[0]['type'] != 'line':
        raise Unsupported(other)
    center = sketch_position(info, drawn[0]['c'])
    ends = [sketch_position(path_info, lines[0][key]) for key in ('a', 'b')]
    if _more_close(ends[1], center, 1e-6):
        ends.reverse()
    length = math.dist(*ends)
    if not _more_close(ends[0], center, 1e-6) or length <= 1e-9:
        raise Unsupported(other)
    way = _more_unit(_more_add3(ends[1], ends[0], -1.0))
    along = _more_dot(way, info.normal)
    if abs(abs(along) - 1) > 1e-9:
        raise Unsupported(other)
    factor = ctx.number(row['scale'], '')
    if factor <= 0:
        raise Unsupported('the end scale of the sweep is not greater than zero')
    radius = float(drawn[0]['r'])
    features = ctx.root.features.extrudeFeatures
    profiles = _more_profiles(ctx, row['sketch'], row['profiles'])
    inp = features.createInput(profiles.item(0), ctx.operation(row))
    sides = ctx.adsk.fusion.ExtentDirections
    backward = (along < 0) != info.flip
    taper = 'atan((%r mm) * ((%s) - 1) / (%r mm))' % (
        round(radius, 9), _more_source(ctx, row['scale']), round(length, 9))
    _more_ok(inp.setOneSideExtent(
        ctx.adsk.fusion.DistanceExtentDefinition.create(ctx.value(length, 'mm')),
        sides.NegativeExtentDirection if backward else sides.PositiveExtentDirection,
        ctx.value(taper, 'deg')))
    new = (row.get('operation') or 'new_body') == 'new_body'
    bodies = None if new else _more_participants(ctx, row)
    if bodies is not None:
        inp.participantBodies = bodies
    ctx.notes.append('the sweep "%s" is built as an extrude with a taper, so it does not follow '
                     'its path' % (row.get('name') or 'sweep'))
    return _more_add(ctx, features, inp)


# Emboss, pipe, scale, dome, and imported bodies.

@_more_checked('emboss', ('sketch', 'profiles', 'depth', 'deboss', 'face', 'targets'),
               {'target_features': ([],), 'offset_x': (None,), 'offset_y': (None,),
                'angle': (None,)})
def step_emboss(ctx, row):
    """An emboss on a flat face that the sketch is parallel to, or from the sketch itself, is
    an extrude: of the depth, out of the body, or into it with "deboss"."""
    info = _more_sketch(ctx, row['sketch'])[0]
    deboss = bool(row.get('deboss'))
    if ctx.number(row['depth'], 'mm') <= 0:
        raise Unsupported('the emboss depth is not greater than zero')
    profiles = _more_profiles(ctx, row['sketch'], row['profiles'])
    profile = profiles.item(0) if profiles.count == 1 else profiles
    target, offset = row.get('face'), 0.0
    if target is None:
        outward = info.normal
        bodies = [ctx.body(name) for name in row.get('targets') or []] or None
    else:
        _more_walk('emboss face', target, ('at', 'body'))
        face = ctx.face_at(target['at'])
        kind, surface = surface_of(ctx, face)
        if kind == 'cylinder':
            return _more_wrapped(ctx, row, ctx.body(target['body']), surface)
        if kind != 'plane':
            raise Unsupported('an emboss on a curved face that is not a round wall is not '
                              'supported yet')
        ok, normal = face.evaluator.getNormalAtPoint(ctx.point(_more_numbers(ctx, target['at'],
                                                                             'mm')))
        if not ok:
            raise Unsupported('the embossed face gave no normal')
        outward = _more_dir(normal)
        if abs(abs(_more_dot(outward, info.normal)) - 1) > 1e-9:
            raise Unsupported('an emboss from a sketch that is not parallel to its face is not '
                              'supported yet')
        at = _more_numbers(ctx, target['at'], 'mm')
        offset = _more_dot(_more_add3(at, info.origin, -1.0), info.normal)
        bodies = [ctx.body(target['body'])]
    way = tuple(-c for c in outward) if deboss else tuple(outward)
    features = ctx.root.features.extrudeFeatures
    kinds = ctx.adsk.fusion.FeatureOperations
    inp = features.createInput(
        profile, kinds.CutFeatureOperation if deboss else kinds.JoinFeatureOperation)
    sides = ctx.adsk.fusion.ExtentDirections
    backward = (_more_dot(way, info.normal) < 0) != info.flip
    _more_ok(inp.setOneSideExtent(
        ctx.adsk.fusion.DistanceExtentDefinition.create(ctx.value(row['depth'], 'mm')),
        sides.NegativeExtentDirection if backward else sides.PositiveExtentDirection,
        ctx.value('0 deg', 'deg')))
    if abs(offset) > 1e-9:
        # The start is on the face, however far the sketch is from it.
        inp.startExtent = ctx.adsk.fusion.OffsetStartDefinition.create(
            ctx.value(-offset if info.flip else offset, 'mm'))
    if bodies is not None:
        inp.participantBodies = bodies
    return _more_add(ctx, features, inp)


def _more_wrap_rectangle(ctx, row, origin, axis, radius):
    """The angles (radians) and heights (mm) a rectangle covers on the wall. SolidCraft wraps the
    sketch round the wall by arc length, from the line where the sketch plane touches it."""
    info, data = _more_sketch(ctx, row['sketch'])
    plain = 'only a rectangle along the axis can be embossed on a round wall yet'
    out = _more_dot(_more_add3(info.origin, origin, -1.0), info.normal)
    if (abs(_more_dot(info.normal, axis)) > 1e-9 or abs(out - radius) > 1e-6
            or (row['profiles'] or {}).get('type') != 'all'):
        raise Unsupported('this sketch does not lie against the round wall as needed to emboss it')
    tangent = _more_cross(axis, info.normal)
    lines = [curve for curve in data['curves'] if not is_reference(curve)]
    if len(lines) != 4 or any(curve['type'] != 'line' for curve in lines):
        raise Unsupported(plain)
    across, up, sides = [], [], []
    for curve in lines:
        ends = []
        for key in ('a', 'b'):
            place = _more_add3(info.model(data['points'][curve[key]]['pos']), origin, -1.0)
            ends.append((round(_more_dot(place, tangent), 6), round(_more_dot(place, axis), 6)))
        (u0, h0), (u1, h1) = ends
        if (u0 == u1) == (h0 == h1):
            raise Unsupported(plain)
        across += [u0, u1]
        up += [h0, h1]
        sides.append(tuple(sorted(ends)))
    left, right, low, high = min(across), max(across), min(up), max(up)
    wanted = {((left, low), (left, high)), ((right, low), (right, high)),
              ((left, low), (right, low)), ((left, high), (right, high))}
    if set(sides) != wanted or not right - left < 2 * math.pi * radius:
        raise Unsupported(plain)
    return (left / radius, right / radius), (low, high), tangent, info.normal


def _more_wrapped(ctx, row, body, surface):
    """An emboss of a rectangle on the outside of a round wall: a ring sector of the emboss's
    depth, turned about the wall's axis. Which way Fusion turns is told by the measures of the
    original after this step, and so is that the sector is the saved one."""
    if not (ctx.stated and ctx.stated.get('center_mm')):
        raise Unsupported('an emboss on a round wall can only be checked with the original\'s '
                          'measures after this step, and there are none')
    if row.get('offset_x') or row.get('offset_y') or row.get('angle'):
        raise Unsupported('a moved or turned emboss on a round wall is not supported yet')
    origin, axis = _more_mm(surface.origin), _more_unit(_more_dir(surface.axis))
    radius = surface.radius * 10
    angles, heights, tangent, radial = _more_wrap_rectangle(ctx, row, origin, axis, radius)
    depth = ctx.number(row['depth'], 'mm')
    deboss = bool(row.get('deboss'))
    inner, outer = (radius - depth, radius) if deboss else (radius, radius + depth)
    if not inner > 0:
        raise Unsupported('the emboss reaches the wall\'s axis')
    start = _more_add3(tuple(c * math.cos(angles[0]) for c in radial), tangent,
                       math.sin(angles[0]))
    turn = math.degrees(angles[1] - angles[0])
    kinds = ctx.adsk.fusion.FeatureOperations
    count = ctx.design.timeline.count
    name = body.name
    for sign in (1, -1):
        band = helper_sketch(ctx, row, custom(list(origin), list(start), list(axis)))
        lines = band.sketch.sketchCurves.sketchLines
        corners = [sketch_point(ctx, band, list(uv))
                   for uv in ((inner, heights[0]), (outer, heights[0]), (outer, heights[1]),
                              (inner, heights[1]))]
        made = [lines.addByTwoPoints(corners[0], corners[1])]
        for corner in corners[2:]:
            made.append(lines.addByTwoPoints(made[-1].endSketchPoint, corner))
        lines.addByTwoPoints(made[-1].endSketchPoint, made[0].startSketchPoint)
        features = ctx.root.features.revolveFeatures
        inp = features.createInput(
            only_profile(band), ctx.line3d(list(origin), list(axis), 'Emboss axis'),
            kinds.CutFeatureOperation if deboss else kinds.JoinFeatureOperation)
        _more_ok(inp.setAngleExtent(False, ctx.value('%r deg' % (sign * turn), 'deg')))
        inp.participantBodies = _more_named(ctx, [name])
        feature = _more_add(ctx, features, inp)
        if ctx.measures_like(ctx.stated):
            ctx.notes.append('the emboss "%s" is built from numbers, not from its sketch'
                             % (row.get('name') or 'emboss'))
            return feature
        if not remove_after(ctx.design, count):
            raise Unsupported('a trial of the emboss could not be removed')
    raise Unsupported('the wrapped emboss does not come out as the original\'s')


@_more_checked('pipe', ('path_sketch', 'path', 'path_body', 'path_edges', 'diameter', 'wall',
                        'operation', 'targets'), {'target_features': ([],)})
def step_pipe(ctx, row):
    if row.get('path_body') is not None and not row.get('path_edges'):
        raise Unsupported('a pipe along a whole body edge loop is not supported yet')
    if row.get('path_edges'):
        path = _more_path(ctx, [ctx.edge_at(p) for p in row['path_edges']])
    else:
        path = _more_sketch_path(ctx, row['path_sketch'], row['path'])
    diameter = ctx.number(row['diameter'], 'mm')
    wall = row.get('wall')
    if diameter <= 0 or (wall is not None and not 0 < ctx.number(wall, 'mm') < diameter / 2):
        raise Unsupported('the pipe needs a diameter, and a wall thinner than its radius')
    # Measured on 2707.1.38: a pipe has a round section unless told otherwise, and its wall
    # grows inward.
    features = _more_features(ctx, 'pipeFeatures')
    inp = features.createInput(path, ctx.operation(row))
    inp.sectionSize = ctx.value(row['diameter'], 'mm')
    if wall is not None:
        inp.isHollow = True
        inp.sectionThickness = ctx.value(wall, 'mm')
    new = (row.get('operation') or 'new_body') == 'new_body'
    bodies = None if new else _more_participants(ctx, row)
    if bodies is not None:
        inp.participantBodies = bodies
    return _more_add(ctx, features, inp)


@_more_checked('scale', ('bodies', 'origin', 'factor', 'factors'),
               {'body_features': ([],), 'about': (None,), 'keeps_thread_records': (False, True)})
def step_scale(ctx, row):
    bodies = [ctx.body(name) for name in row['bodies']]
    factors = row.get('factors')
    for factor in factors or [row['factor']]:
        if ctx.number(factor, '') <= 0:
            raise Unsupported('a scale factor is not greater than zero')
    origin = _more_numbers(ctx, row.get('origin') or [0, 0, 0], 'mm')
    if _more_close(origin, (0, 0, 0), 1e-9):
        point = ctx.root.originConstructionPoint
    else:
        info = helper_sketch(ctx, row, custom([0, 0, origin[2]], [1, 0, 0], [0, 1, 0]))
        point = info.sketch.sketchPoints.add(sketch_point(ctx, info, [origin[0], origin[1]]))
    # Measured on 2707.1.38: about the origin, about a sketch point, and by three factors.
    features = _more_features(ctx, 'scaleFeatures')
    first = factors[0] if factors else row['factor']
    inp = features.createInput(ctx.collection(bodies), point, ctx.value(first, ''))
    if factors:
        _more_ok(inp.setToNonUniform(*[ctx.value(factor, '') for factor in factors]))
    return _more_add(ctx, features, inp)


def _more_disc(ctx, face, at):
    """The center, radius (mm), and outward normal of a flat round face."""
    edges = list(face.edges)
    if surface_of(ctx, face)[0] != 'plane' or len(edges) != 1:
        raise Unsupported('a dome on anything but a flat round face is not supported yet')
    circle = edges[0].geometry
    if circle.curveType != ctx.adsk.core.Curve3DTypes.Circle3DCurveType:
        raise Unsupported('a dome on anything but a flat round face is not supported yet')
    ok, normal = face.evaluator.getNormalAtPoint(ctx.point(at))
    if not ok:
        raise Unsupported('the domed face gave no normal')
    return _more_mm(circle.center), circle.radius * 10, _more_dir(normal)


@_more_checked('dome', ('face', 'height', 'shape', 'body'), {'reverse': (False,)})
def step_dome(ctx, row):
    """A dome on a round face: half an ellipsoid, or with "spherical" the cap of the sphere
    through the rim and the top. Its section is revolved and joined."""
    shape = row.get('shape', 'elliptical')
    if shape not in ('elliptical', 'spherical'):
        raise Unsupported('a "%s" dome is not supported yet' % shape)
    at = _more_numbers(ctx, row['face'], 'mm')
    face = ctx.face_at(at)
    body = face.body
    center, radius, normal = _more_disc(ctx, face, at)
    height = ctx.number(row['height'], 'mm')
    if height <= 0:
        raise Unsupported('the dome height is not greater than zero')
    helper = (1.0, 0.0, 0.0) if abs(normal[0]) < 0.9 else (0.0, 1.0, 0.0)
    across = _more_unit(_more_cross(normal, helper))
    info = helper_sketch(ctx, row, custom(list(center), list(across), list(normal)))

    def place(u, v):
        return info.sketch.modelToSketchSpace(ctx.point(
            list(_more_add3(_more_add3(center, across, u), normal, v))))

    curves = info.sketch.sketchCurves
    base = curves.sketchLines.addByTwoPoints(place(0, 0), place(radius, 0))
    axis = curves.sketchLines.addByTwoPoints(base.startSketchPoint, place(0, height))
    if shape == 'elliptical':
        curves.sketchConicCurves.add(  # this rho made half an ellipse on 2707.1.38
            base.endSketchPoint, axis.endSketchPoint, place(radius, height), _MORE_QUARTER)
    else:
        # The sphere's center is on the axis, as far from the top as from the rim.
        size = (radius * radius + height * height) / (2 * height)
        middle = height - size
        turn = (math.atan2(-middle, radius) + math.pi / 2) / 2
        curves.sketchArcs.addByThreePoints(
            base.endSketchPoint, place(size * math.cos(turn), middle + size * math.sin(turn)),
            axis.endSketchPoint)
    if follows(ctx, row['height']):
        ctx.notes.append('%s: the dome does not follow its height parameter'
                         % (row.get('name') or 'dome'))
    features = ctx.root.features.revolveFeatures
    inp = features.createInput(only_profile(info), axis,
                               ctx.adsk.fusion.FeatureOperations.JoinFeatureOperation)
    _more_ok(inp.setAngleExtent(False, ctx.value('360 deg', 'deg')))
    inp.participantBodies = [body]
    return _more_add(ctx, features, inp)


@_more_checked('import', ('file', 'step', 'step_blob', 'components', 'made_component'),
               {'skip': (None, []), 'records': (None, []), 'body_index': (None,)})
def step_import(ctx, row):
    """The saved STEP body, kept as a base feature that the later steps can change."""
    text = row.get('step')
    # A row that still names a stored file is one whose text could not be read from the design.
    if row.get('step_blob') or not text:
        raise Unsupported('the imported file "%s" is not in the script'
                          % (row.get('file') or row.get('name') or 'import'))
    identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0]]
    for component in row.get('components') or []:
        if component.get('transform', identity) != identity:
            raise Unsupported('an import that moves its bodies is not supported yet')
    mark = import_mark(ctx)
    try:
        # Fusion puts an import into an occurrence of its own, so the bodies are copied out of
        # it, and it is removed. Measured on 2707.1.38, with a later hole on the kept body.
        manager = ctx.adsk.fusion.TemporaryBRepManager.get()
        copies = [manager.copy(body) for body in import_step(ctx, text)]
    finally:
        removed = remove_import(ctx, mark)
    if not removed:
        raise Unsupported('the import could not be taken out again')
    base = ctx.root.features.baseFeatures.add()
    _more_ok(base.startEdit())
    try:
        for copy in copies:
            if ctx.root.bRepBodies.add(copy, base) is None:
                raise Unsupported('Fusion did not take an imported body')
    finally:
        base.finishEdit()
    return base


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


def _more_keep_size(ctx, feature, tokens, radii, internal, before):
    """Fusion sizes a threaded face to its thread class, for a cosmetic thread too, which
    changes no shape in SolidCraft. Offset the faces back when that happened. Measured on
    2707.1.38 for M10x1.5: a rod of 5 mm radius became 4.925 and a hole of 4.25 became 4.263;
    the face was found by its token, the offset put the size back, and the thread stayed
    healthy."""
    if ctx.shape_is(before):
        return
    failed = ('Fusion sizes the threaded face to the thread class, and the saved size could not '
              'be put back, though a cosmetic thread changes no shape')
    faces, deltas = [], []
    for token, radius in zip(tokens, radii):
        found = list(ctx.design.findEntityByToken(token))
        if len(found) != 1:
            raise Unsupported(failed)
        faces.append(found[0])
        # A positive offset is outwards from the solid: toward the axis of a hole.
        deltas.append((radius - found[0].geometry.radius) * 10 * (-1 if internal else 1))
    if abs(deltas[0]) <= 1e-6 or any(abs(delta - deltas[0]) > 1e-6 for delta in deltas):
        raise Unsupported(failed)
    offsets = _more_features(ctx, 'offsetFacesFeatures')
    try:
        inp = offsets.createInput(faces, ctx.value('%.12g mm' % deltas[0], 'mm'))
        _more_add(ctx, offsets, inp)
    except RuntimeError:
        raise Unsupported(failed)
    if not ctx.shape_is(before):
        raise Unsupported(failed)
    _more_healthy(ctx, feature)
    ctx.notes.append('Fusion sizes a threaded face to the thread class, so an offset face step '
                     'after the thread puts the saved size back')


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
    modeled = bool(row.get('modeled'))
    before, tokens, radii = None, [], []
    if not modeled:
        before = ctx.shape()
        tokens = [face.entityToken for face in faces]
        radii = [face.geometry.radius for face in faces]
    inp = features.createInput(ctx.collection(faces), info)
    inp.isModeled = modeled
    if hasattr(info, 'isRightHanded'):
        info.isRightHanded = right
    else:
        inp.isRightHanded = right
    length = row.get('length')
    inp.isFullLength = length is None
    if length is not None:
        inp.threadLength = ctx.value(length, 'mm')
        inp.threadOffset = ctx.value(row.get('offset') or '0 mm', 'mm')
    feature = _more_add(ctx, features, inp)
    if not modeled:
        _more_keep_size(ctx, feature, tokens, radii, internal, before)
        return feature
    # Measured on 2707.1.38 for M10x1.5 along 20 mm: Fusion left 1264.931 mm3 with crests of
    # 9.85 mm, SolidCraft 1302.831 mm3 with crests of 10 mm, so the shapes do not agree.
    found = ctx.differs_here()
    if found:
        raise Unsupported('Fusion cuts its own thread, sized by the thread class, not the saved '
                          'groove, so the part differs in %s' % ', '.join(found))
    return feature


# A coil. Fusion's CoilFeatures can list and read coils but has no call that makes one, so the
# section is swept along a helix wire, as SolidCraft's screw motion makes it.

def _more_coil_section(section, radius, size):
    """The section's corners (across the diameter, along the axis) and depth, none for a circle."""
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


# Fusion's own helix wire is exact, but a section swept along it turned on the way, so we draw
# the helix ourselves: one spline of degree five that matches the true helix in place,
# direction, and bend at sixteen places a turn. Measured on 2707.1.38: it stays within
# 0.000002 mm at a radius of 15 mm, and sections of size 3 swept along it, held by a second
# such helix as a guide rail, gave 1998.594803 of 1998.594891 mm3 for a circle, 2544.689971
# of 2544.690050 for a square, and 1133.692022 of 1133.691739 for a triangle.

_MORE_COIL_PIECES = 16  # a turn
_MORE_COIL_MOST = 4000  # pieces in all


def _more_helix_poles(base, x, y, k, radius, pitch, turns):
    """The poles (mm) and knots of the helix from `base` + `radius` * `x`, turning from `x`
    toward `y` and rising by `pitch` along `k` each turn."""
    total = max(1, int(math.ceil(turns * _MORE_COIL_PIECES - 1e-9)))
    if total > _MORE_COIL_MOST:
        raise Unsupported('a coil of this many turns is not supported yet')
    step = 2 * math.pi * turns / total
    rise = pitch / (2 * math.pi)

    def at(t):
        """The place, direction, and bend of the helix at angle `t`."""
        across = _more_add3(tuple(c * math.cos(t) for c in x), y, math.sin(t))
        along = _more_add3(tuple(c * -math.sin(t) for c in x), y, math.cos(t))
        place = _more_add3(_more_add3(base, across, radius), k, rise * t)
        slope = _more_add3(tuple(c * radius for c in along), k, rise)
        return place, slope, tuple(-radius * c for c in across)

    poles = [at(0.0)[0]]
    for i in range(total):
        (a, va, ba), (b, vb, bb) = at(i * step), at((i + 1) * step)
        poles += [_more_add3(a, va, step / 5),
                  _more_add3(_more_add3(a, va, 2 * step / 5), ba, step * step / 20),
                  _more_add3(_more_add3(b, vb, -2 * step / 5), bb, step * step / 20),
                  _more_add3(b, vb, -step / 5), b]
    knots = [0.0] * 6
    for i in range(1, total):
        knots += [float(i)] * 5
    knots += [float(total)] * 6
    return poles, knots


def _more_helix(ctx, name, poles, knots):
    """A path along a helix drawn as a fixed spline."""
    sketch = ctx.root.sketches.add(ctx.root.xYConstructionPlane)
    sketch.name = name
    geometry = ctx.adsk.core.NurbsCurve3D.createNonRational(
        [sketch.modelToSketchSpace(ctx.point(list(pole))) for pole in poles], 5, knots, False)
    spline = sketch.sketchCurves.sketchFixedSplines.addByNurbsCurve(geometry)
    if spline is None:
        raise Unsupported('Fusion did not draw the helix')
    return ctx.root.features.createPath(spline, False)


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
    try:
        return _more_swept_coil(ctx, row, (base, x, k, turn_axis, left),
                                (section, size, radius, pitch, turns))
    except (Unsupported, AttributeError, RuntimeError, TypeError) as error:
        raise Unsupported("Fusion's API makes no coil feature, and a sweep along a helix did "
                          'not work here: %s' % error)


def _more_swept_coil(ctx, row, frame, form):
    """The coil as a sweep of its section along a helix, proved by its volume and by places
    just inside and outside the section."""
    base, x, k, turn_axis, left = frame
    section, size, radius, pitch, turns = form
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
    name = row.get('name') or 'coil'
    y = _more_cross(turn_axis, x)
    # The rail is a helix of the same pitch farther out, at the ratio we measured.
    path, rail = [
        _more_helix(ctx, name + suffix, *_more_helix_poles(base, x, y, k, out, pitch, turns))
        for suffix, out in ((' helix', radius), (' guide', radius * 4 / 3))]
    features = ctx.root.features.sweepFeatures
    fusion = ctx.adsk.fusion

    def sweep(operation):
        inp = features.createInput(profile, path, operation)
        inp.guideRail = rail
        inp.profileScaling = \
            fusion.SweepProfileScalingOptions.SweepProfileNoScalingOption
        if (operation != fusion.FeatureOperations.NewBodyFeatureOperation
                and _more_participants(ctx, row) is not None):
            inp.participantBodies = _more_participants(ctx, row)  # unverified on sweeps
        return _more_add(ctx, features, inp)

    # A coil keeps its section in the plane of the axis, so the coil is built on its own first,
    # then its size and section places are read.
    trial = sweep(fusion.FeatureOperations.NewBodyFeatureOperation)
    body = trial.bodies.item(0)
    accuracy = fusion.CalculationAccuracy.VeryHighCalculationAccuracy
    found = body.getPhysicalProperties(accuracy).volume * 1000
    # Fusion 2707.1.38 swept a square section without the rail 0.03 % short of the exact
    # volume, so only an exact sweep passes.
    if abs(found - volume) > RELATIVE_TOLERANCE * max(volume, 1.0):
        raise Unsupported('the swept coil is %.2g %% off the coil\'s volume (%.9g mm3, not %.9g)'
                          % (abs(found - volume) / volume * 100, found, volume))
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
# Surfaces and face edits.

def _more_extrude(ctx, info, profiles, operation, distance, against=False, bodies=None,
                  start=None):
    """Extrude `profiles` by `distance` along the normal of the sketch's plane, or `against`
    it, from the sketch or `start` along the normal."""
    fusion = ctx.adsk.fusion
    features = ctx.root.features.extrudeFeatures
    inp = features.createInput(profiles, operation)
    sides = fusion.ExtentDirections
    _more_ok(inp.setOneSideExtent(
        fusion.DistanceExtentDefinition.create(ctx.value(distance, 'mm')),
        sides.NegativeExtentDirection if against != info.flip else sides.PositiveExtentDirection,
        ctx.value('0 deg', 'deg')))
    if start is not None:
        inp.startExtent = fusion.OffsetStartDefinition.create(
            ctx.value(_more_negated(ctx, start) if info.flip else start, 'mm'))
    if bodies is not None:
        inp.participantBodies = bodies
    return _more_add(ctx, features, inp)


@_more_checked('surface_extrude', ('sketch', 'curves', 'extent', 'whole_curves'),
               {'profiles': (None,), 'to_next': (False,)})
def step_surface_extrude(ctx, row):
    extent = row['extent']
    _more_walk('surface extrude extent', extent, ('distance', 'convention', 'direction'))
    curves = [_more_sketch_curve(ctx, row['sketch'], name) for name in row.get('curves') or []]
    if not curves:
        raise Unsupported('a surface extrude with no curves is not supported yet')
    if ctx.number(extent['distance'], 'mm') <= 0:
        raise Unsupported('a surface extrude needs a distance greater than zero')
    info = _more_sketch(ctx, row['sketch'])[0]
    fusion = ctx.adsk.fusion
    # Measured on 2707.1.38: one straight line made the sheet that thickens to the original's
    # solid. A symmetric or negative extent is unverified.
    profile = ctx.root.createOpenProfile(ctx.collection(curves), False)
    features = ctx.root.features.extrudeFeatures
    inp = features.createInput(profile, fusion.FeatureOperations.NewBodyFeatureOperation)
    inp.isSolid = False
    direction = extent.get('direction') or 'positive'
    value = ctx.value(extent['distance'], 'mm')
    if direction == 'symmetric':
        _more_ok(inp.setSymmetricExtent(value, extent.get('convention') == 'total_distance'))
    elif direction in ('positive', 'negative'):
        sides = fusion.ExtentDirections
        _more_ok(inp.setOneSideExtent(
            fusion.DistanceExtentDefinition.create(value),
            sides.NegativeExtentDirection if (direction == 'negative') != info.flip
            else sides.PositiveExtentDirection, ctx.value('0 deg', 'deg')))
    else:
        raise Unsupported('a "%s" surface extrude is not supported yet' % direction)
    return _more_add(ctx, features, inp)


@_more_checked('thicken', ('bodies', 'thickness', 'symmetric', 'operation'),
               {'body_features': ([],), 'form_half_walls': (None,),
                'form_planar_walls': (None,), 'targets': ([],), 'target_features': ([],)})
def step_thicken(ctx, row):
    if (row.get('operation') or 'new_body') != 'new_body':
        raise Unsupported('a thicken that changes a body is not supported yet')
    if ctx.number(row['thickness'], 'mm') <= 0:
        raise Unsupported('a thickness that is not greater than zero is not supported yet')
    symmetric = bool(row.get('symmetric'))
    # Which side of the surface SolidCraft calls positive is not saved, so it is read from the
    # original's measures right after this step.
    if not symmetric and not (ctx.stated and ctx.stated.get('center_mm')):
        raise Unsupported('which side of the surface the wall goes on can only be proven with '
                          'the original\'s measures after this step, and there are none')
    # Measured on 2707.1.38 with one flat face and one side.
    features = _more_features(ctx, 'thickenFeatures')
    value = row['thickness']
    for distance in (value,) if symmetric else (value, _more_negated(ctx, value)):
        faces = [face for name in row['bodies'] for face in ctx.body(name).faces]
        inp = features.createInput(
            ctx.collection(faces), ctx.value(distance, 'mm'), symmetric,
            ctx.adsk.fusion.FeatureOperations.NewBodyFeatureOperation, False)
        feature = _more_add(ctx, features, inp)
        if symmetric or ctx.measures_like(ctx.stated):
            return feature
        feature.deleteMe()
    raise Unsupported('neither side of the surface gives the original\'s shape')


def _more_offset(ctx, face, distance):
    features = _more_features(ctx, 'offsetFacesFeatures')
    return _more_add(ctx, features, features.createInput([face], ctx.value(distance, 'mm')))


def _more_flat(ctx, at):
    """The flat face at a saved point, and its outward normal."""
    face = ctx.face_at(at)
    found = flat_face(ctx, face)
    if found is None:
        raise Unsupported('moving a curved face is not supported yet')
    return face, found[1]


def _more_one_face(row):
    if len(row['faces']) != 1:
        raise Unsupported('replacing several faces at once is not supported yet')
    return row['faces'][0]


@_more_checked('replace_face', ('faces', 'target', 'body'))
def step_replace_face(ctx, row):
    # "body" only narrows the face picks. A flat face put on a parallel plane is an offset of it.
    at = _more_one_face(row)
    face, normal = _more_flat(ctx, at)
    origin, x, y = ctx.frame(row['target'])
    if abs(abs(_more_dot(_more_unit(_more_cross(x, y)), normal)) - 1) > 1e-9:
        raise Unsupported('replacing a face with a plane that is not parallel to it is not '
                          'supported yet')
    distance = _more_dot(_more_add3(origin, _more_numbers(ctx, at, 'mm'), -1.0), normal)
    if abs(distance) <= 1e-9:
        raise Unsupported('the face already lies on the target')
    ctx.kept += 1
    return _more_offset(ctx, face, '%r mm' % distance)


@_more_checked('transform_face', ('face', 'body', 'translate', 'rotate_axis'),
               {'angle': (None, '0', '0 deg'), 'origin': (None,)})
def step_transform_face(ctx, row):
    # Moving a flat face within its own plane changes nothing, so a move without a turn is an
    # offset by the part along the face's normal.
    face, normal = _more_flat(ctx, row['face'])
    moved = [ctx.number(c, 'mm') for c in row['translate']]
    distance = _more_dot(moved, normal)
    if abs(distance) <= 1e-9:
        raise Unsupported('a face move that changes nothing is not supported yet')
    along = [i for i in range(3) if abs(normal[i]) > 1e-12]
    if len(along) == 1:
        # The saved formula stays.
        expression = row['translate'][along[0]]
        if normal[along[0]] < 0:
            expression = _more_negated(ctx, expression)
    else:
        ctx.kept += 1
        expression = '%r mm' % distance
    return _more_offset(ctx, face, expression)


# Vertex chamfers.

def _more_corner(ctx, at):
    """The body, the position (mm), and the far ends of the three edges of the corner at
    `at`."""
    position = _more_mm(vertex_at(ctx, at).geometry)
    found = []
    for body in ctx.root.bRepBodies:
        ends = []
        for edge in body.edges:
            pair = [_more_mm(v.geometry) for v in (edge.startVertex, edge.endVertex) if v]
            here = [i for i, p in enumerate(pair) if _more_close(p, position)]
            if here:
                if len(pair) != 2 or len(here) != 1 or curve_kind(ctx, edge) != 'line':
                    raise Unsupported('a vertex chamfer on a corner with a curved edge is not '
                                      'supported yet')
                ends.append(pair[1 - here[0]])
        if ends:
            found.append((body, ends))
    if len(found) != 1 or len(found[0][1]) != 3:
        raise Unsupported('only a corner of one body where three edges meet is chamfered')
    return found[0][0], position, found[0][1]


def _more_cut_corner(ctx, row, at):
    body, corner, ends = _more_corner(ctx, at)
    first = row['distance']
    given = [first, row.get('distance2') or first, row.get('distance3') or first]
    sizes = [ctx.number(d, 'mm') for d in given]
    ways = [_more_unit(_more_add3(end, corner, -1.0)) for end in ends]
    order = []
    if max(sizes) - min(sizes) <= 1e-9:
        order = [0, 1, 2]
    else:
        # The first distance goes to the edge most along X, the second to the one of the
        # others most along Y.
        for axis in (0, 1):
            left = sorted((i for i in range(3) if i not in order),
                          key=lambda i: -abs(ways[i][axis]))
            if len(left) > 1 and abs(ways[left[0]][axis]) - abs(ways[left[1]][axis]) <= 1e-6:
                raise Unsupported('which edge of the corner takes which distance cannot be '
                                  'told')
            order.append(left[0])
        order.extend(i for i in range(3) if i not in order)
    points = []
    for size, index in zip(sizes, order):
        length = math.sqrt(sum((a - b) ** 2 for a, b in zip(ends[index], corner)))
        if not 0 < size <= length + 1e-9:
            raise Unsupported('a chamfer distance does not fit on its edge')
        points.append(_more_add3(corner, ways[index], size))
    across = _more_unit(_more_add3(points[1], points[0], -1.0))
    normal = _more_unit(_more_cross(_more_add3(points[1], points[0], -1.0),
                                    _more_add3(points[2], points[0], -1.0)))
    height = _more_dot(_more_add3(corner, points[0], -1.0), normal)
    if height < 0:
        normal, height = tuple(-c for c in normal), -height
    foot = _more_add3(corner, normal, -height)
    for k in range(3):
        a, b, c = points[k], points[(k + 1) % 3], points[(k + 2) % 3]
        inward = _more_cross(normal, _more_add3(b, a, -1.0))
        if _more_dot(inward, _more_add3(foot, a, -1.0)) * _more_dot(
                inward, _more_add3(c, a, -1.0)) < 0:
            raise Unsupported('a chamfer on a corner this far from square is not supported yet')
    up = _more_cross(normal, across)
    info = helper_sketch(ctx, row, custom(list(points[0]), list(across), list(up)))
    uv = [(_more_dot(_more_add3(p, points[0], -1.0), across),
           _more_dot(_more_add3(p, points[0], -1.0), up)) for p in points]
    lines = info.sketch.sketchCurves.sketchLines
    one = lines.addByTwoPoints(sketch_point(ctx, info, uv[0]), sketch_point(ctx, info, uv[1]))
    two = lines.addByTwoPoints(one.endSketchPoint, sketch_point(ctx, info, uv[2]))
    lines.addByTwoPoints(two.endSketchPoint, one.startSketchPoint)
    before = ctx.shape()
    ctx.kept += 1
    feature = _more_extrude(
        ctx, info, only_profile(info), ctx.adsk.fusion.FeatureOperations.CutFeatureOperation,
        '%r mm' % height, bodies=[body])
    # The cut takes the corner's tetrahedron and nothing else.
    edges = [_more_add3(p, corner, -1.0) for p in points]
    wanted = abs(_more_dot(edges[0], _more_cross(edges[1], edges[2]))) / 6
    after = ctx.shape()
    taken = (before or NOTHING)['volume_mm3'] - (after or NOTHING)['volume_mm3']
    if abs(taken - wanted) > 1e-6 * max((before or NOTHING)['volume_mm3'], 1.0):
        raise Unsupported('cutting the corner would take more or less than the corner: only a '
                          'convex corner of flat faces is chamfered')
    return feature


@_more_checked('vertex_chamfer', ('vertices', 'distance', 'distance2', 'distance3', 'body'))
def step_vertex_chamfer(ctx, row):
    feature = None
    for at in row['vertices']:
        feature = _more_cut_corner(ctx, row, at)
    if feature is None:
        raise Unsupported('no vertex is picked')
    return feature


# Sheet metal, built as plain solids.

_MORE_SOLID_SHEET = 'sheet metal steps are built as plain solids: Fusion does not see them as sheet metal'


def _more_sheet_value(ctx, row, key):
    rule = row.get('sheet_rule')
    if not rule or not rule.get(key):
        raise Unsupported('the sheet rule of this step could not be read')
    value = rule[key]
    if key != 'thickness':
        value = re.sub(r'\bThickness\b', '(%s)' % rule.get('thickness'), value)
    return value


def _more_sheet_note(ctx):
    if _MORE_SOLID_SHEET not in ctx.notes:
        ctx.notes.append(_MORE_SOLID_SHEET)


@_more_checked('sheet_base', ('sketch', 'profiles', 'rule', 'flip', 'sheet_rule'))
def step_sheet_base(ctx, row):
    thickness = _more_sheet_value(ctx, row, 'thickness')
    if ctx.number(thickness, 'mm') <= 0:
        raise Unsupported('the sheet has no thickness')
    info = _more_sketch(ctx, row['sketch'])[0]
    profiles = _more_profiles(ctx, row['sketch'], row['profiles'])
    _more_sheet_note(ctx)
    return _more_extrude(
        ctx, info, profiles, ctx.adsk.fusion.FeatureOperations.NewBodyFeatureOperation,
        thickness, against=bool(row.get('flip')))


def _more_flange_edge(ctx, row, at, thickness):
    """The edge's ends (mm), the outward normals of the sheet's face and of the edge's face,
    and how far the sheet's face reaches in from the edge."""
    edge = ctx.edge_at(at)
    if curve_kind(ctx, edge) != 'line':
        raise Unsupported('a flange on a curved edge is not supported yet')
    ends = [_more_mm(v.geometry) for v in (edge.startVertex, edge.endVertex)]
    along = _more_unit(_more_add3(ends[1], ends[0], -1.0))

    def leaving(face, end):
        """The other edges of `face` at `end`, as directions and lengths."""
        found = []
        for other in face.edges:
            pair = [_more_mm(v.geometry) for v in (other.startVertex, other.endVertex) if v]
            here = [i for i, p in enumerate(pair) if _more_close(p, end)]
            if len(pair) != 2 or len(here) != 1 or other.entityToken == edge.entityToken:
                continue
            way = _more_add3(pair[1 - here[0]], end, -1.0)
            if curve_kind(ctx, other) != 'line' or abs(_more_dot(_more_unit(way), along)) > 1e-6:
                raise Unsupported('a flange on an edge whose ends are not square is not '
                                  'supported yet')
            found.append((_more_unit(way), math.sqrt(_more_dot(way, way))))
        if len(found) != 1:
            raise Unsupported('the faces beside the flanged edge could not be told apart')
        return found[0]

    sides, sheets = [], []
    for face in edge.faces:
        flat = flat_face(ctx, face)
        if flat is None:
            raise Unsupported('a flange beside a curved face is not supported yet')
        reach = [leaving(face, end) for end in ends]
        thin = all(abs(length - thickness) <= 1e-6 for _, length in reach)
        (sides if thin else sheets).append((flat[1], min(length for _, length in reach)))
    if len(sides) != 1 or len(sheets) != 1:
        raise Unsupported('the faces beside the flanged edge could not be told apart')
    return ends, sheets[0][0], sides[0][0], sheets[0][1]


def _more_flange_start(position, radius, thickness, angle):
    """How far inside the edge the bend starts."""
    half = math.tan(angle / 2)
    if position in ('inside', ''):
        return (radius + thickness) * half
    if position == 'outside':
        return 0.0
    if position in ('middle', 'mid'):
        return (radius + thickness) * half / 2
    if position == 'material_outside':
        return radius * half
    if position == 'tangent':
        return (radius + thickness) * (math.sin(angle) if angle < math.pi / 2 else 1.0)
    raise Unsupported('the bend position "%s" is not supported yet' % position)


def _more_flange_before_leg(measured_from, angle, radius, thickness):
    """How much of the height lies before the flat part past the bend."""
    half = math.tan(angle / 2)
    if measured_from in (None, 'outer'):
        return (radius + thickness) * half
    if measured_from == 'inner':
        return radius * half
    if measured_from == 'tangent':
        return (radius + thickness) * (half if angle <= math.pi / 2 else 1.0)
    raise Unsupported('a flange height measured from "%s" is not supported yet' % measured_from)


def _more_flange_profile(ctx, info, start, leg, radius, thickness, angle):
    """Draw the bend and the flat part past it, across the edge: u runs out from the edge, v
    from the far face of the sheet to the side the flange turns to."""
    turned = angle - math.pi / 2

    def on(r, phi):
        return (-start + r * math.cos(phi), thickness + radius + r * math.sin(phi))

    curves = info.sketch.sketchCurves

    def point(uv):
        return sketch_point(ctx, info, list(uv))

    def arc(r):
        ends = (on(r, -math.pi / 2), on(r, turned))
        made = curves.sketchArcs.addByThreePoints(
            point(ends[0]), point(on(r, (turned - math.pi / 2) / 2)), point(ends[1]))
        # Fusion may keep an arc's ends in either order.
        first = point(ends[0])
        pair = [made.startSketchPoint, made.endSketchPoint]
        if pair[1].geometry.distanceTo(first) < pair[0].geometry.distanceTo(first):
            pair.reverse()
        return pair, ends

    outer, outer_uv = arc(radius + thickness)
    inner, inner_uv = arc(radius)
    lines = curves.sketchLines
    lines.addByTwoPoints(inner[0], outer[0])
    if leg <= 1e-9:
        lines.addByTwoPoints(outer[1], inner[1])
        return
    way = (math.cos(angle) * leg, math.sin(angle) * leg)
    far = lines.addByTwoPoints(
        outer[1], point((outer_uv[1][0] + way[0], outer_uv[1][1] + way[1])))
    top = lines.addByTwoPoints(
        far.endSketchPoint, point((inner_uv[1][0] + way[0], inner_uv[1][1] + way[1])))
    lines.addByTwoPoints(top.endSketchPoint, inner[1])


def _more_flange(ctx, row, edge, plan):
    ends, face, side, size = plan
    thickness, radius, angle, start, leg = size
    at = _more_numbers(ctx, edge['point'], 'mm')
    body = ctx.edge_at(edge['point']).body
    # A flange turns toward the face picked, away from the sheet, unless flipped.
    up = tuple(-c for c in face) if row.get('flip') else face
    far = 0.0 if row.get('flip') else thickness
    along = _more_add3(ends[1], ends[0], -1.0)
    length = math.sqrt(_more_dot(along, along))
    normal = _more_cross(side, up)
    begin = ends[0] if _more_dot(along, normal) > 0 else ends[1]
    origin = _more_add3(begin, face, -far)
    info = helper_sketch(ctx, row, custom(list(origin), list(side), list(up)))
    kinds = ctx.adsk.fusion.FeatureOperations
    feature = None
    if start > 1e-9:
        strip = helper_sketch(ctx, row, custom(list(origin), list(side), list(up)))
        strip.sketch.sketchCurves.sketchLines.addTwoPointRectangle(
            sketch_point(ctx, strip, [-start, 0]), sketch_point(ctx, strip, [0, thickness]))
        _more_extrude(ctx, strip, only_profile(strip), kinds.CutFeatureOperation,
                      '%r mm' % length, bodies=[body])
    _more_flange_profile(ctx, info, start, leg, radius, thickness, angle)
    ctx.kept += 1
    feature = _more_extrude(ctx, info, only_profile(info), kinds.JoinFeatureOperation,
                            '%r mm' % length, bodies=[body])
    return feature


@_more_checked('sheet_flange', ('edges', 'height', 'angle', 'radius', 'position', 'flip', 'body',
                                'height_from', 'sheet_rule', 'corner_relief',
                                'corner_relief_shape', 'bend_relief_shape', 'k_factor',
                                'bend_allowance'))
def step_sheet_flange(ctx, row):
    # "body" only narrows the edge picks. The relief settings matter only where two bends meet,
    # which is refused, or beside a bend shorter than its edge, which this never makes. The
    # K-factor and bend allowance only say how the sheet unfolds.
    thickness = ctx.number(_more_sheet_value(ctx, row, 'thickness'), 'mm')
    radius = ctx.number(row['radius'] if row.get('radius') is not None
                        else _more_sheet_value(ctx, row, 'bend_radius'), 'mm')
    if not (thickness > 0 and radius > 0):
        raise Unsupported('a sheet bend needs a thickness and a radius')
    edges = []
    for edge in row['edges']:
        if not isinstance(edge, dict):
            edge = {'point': edge}
        _more_walk('flange edge', edge, ('point', 'angle', 'height'), {'segments': ([], None)})
        edges.append(edge)
    plans, corners = [], []
    # Every edge is read before the first flange changes the sheet.
    for edge in edges:
        angle = math.radians(ctx.number(edge.get('angle') or row['angle'], 'deg'))
        if not 1e-6 < angle < math.pi - 1e-6:
            raise Unsupported('a flange angle outside 0 to 180 degrees is not supported yet')
        height = ctx.number(edge.get('height') or row['height'], 'mm')
        start = _more_flange_start(row.get('position', 'inside'), radius, thickness, angle)
        leg = height - _more_flange_before_leg(row.get('height_from'), angle, radius, thickness)
        if leg < -1e-9:
            raise Unsupported('the flange is too low for its bend')
        ends, face, side, reach = _more_flange_edge(
            ctx, row, _more_numbers(ctx, edge['point'], 'mm'), thickness)
        if reach < start - 1e-6:
            raise Unsupported('the sheet does not reach far enough in from the edge for the bend')
        if any(_more_close(end, other) for end in ends for other in corners):
            raise Unsupported('flanges that meet at a corner are not supported yet')
        corners.extend(ends)
        plans.append((ends, face, side, (thickness, radius, angle, start, leg)))
    feature = None
    for edge, plan in zip(edges, plans):
        feature = _more_flange(ctx, row, edge, plan)
    if feature is None:
        raise Unsupported('no edges are picked')
    _more_sheet_note(ctx)
    return feature


# Bosses, dogbones, boundary fills, and parting drafts.

def _more_circles(ctx, row, origin, axis, circles, expression):
    """A sketch of circles (centers in mm) of one diameter on the plane through `origin`
    square to `axis`."""
    across = _more_unit(_more_cross(axis, (0, 1, 0) if abs(axis[0]) > 0.9 else (1, 0, 0)))
    up = _more_cross(axis, across)
    info = helper_sketch(ctx, row, custom(list(origin), list(across), list(up)))
    radius = ctx.number(expression, 'mm') / 2
    for center in circles:
        to = _more_add3(center, origin, -1.0)
        circle = info.sketch.sketchCurves.sketchCircles.addByCenterRadius(
            sketch_point(ctx, info, [_more_dot(to, across), _more_dot(to, up)]), radius / 10)
        dimension(ctx, lambda: info.sketch.sketchDimensions.addDiameterDimension(
            circle, ctx.adsk.core.Point3D.create(1, 1, 0)), expression)
    return info


@_more_checked('boss', ('position', 'direction', 'diameter', 'height', 'hole_diameter',
                        'hole_depth', 'body', 'rib_thickness', 'rib_length', 'rib_offset'),
               {'draft': (None, '0', '0 deg'), 'fillet': (None, '0', '0 mm'),
                'ribs': (None, '0')})
def step_boss(ctx, row):
    at = _more_numbers(ctx, row['position'], 'mm')
    axis = _more_unit(row.get('direction') or (0.0, 0.0, 1.0))
    height = ctx.number(row['height'], 'mm')
    radius = ctx.number(row['diameter'], 'mm') / 2
    if not (height > 0 and radius > 0):
        raise Unsupported('the boss needs a diameter and a height')
    hole, depth = row.get('hole_diameter'), row.get('hole_depth') or row['height']
    if hole is not None:
        if not 0 < ctx.number(hole, 'mm') / 2 < radius:
            raise Unsupported('the boss hole does not fit inside the boss')
        if not 0 < ctx.number(depth, 'mm') <= height + 1e-9:
            raise Unsupported('a boss hole deeper than the boss is not supported yet')
    body = ctx.face_at(at).body
    kinds = ctx.adsk.fusion.FeatureOperations
    info = _more_circles(ctx, row, at, axis, [at], row['diameter'])
    feature = _more_extrude(ctx, info, only_profile(info), kinds.JoinFeatureOperation,
                            row['height'], bodies=[body])
    if hole is not None:
        info = _more_circles(ctx, row, at, axis, [at], hole)
        rest = height - ctx.number(depth, 'mm')
        start = ('(%s) - (%s)' % (ctx.value_source(row['height']), ctx.value_source(depth))
                 if rest > 1e-9 else None)
        feature = _more_extrude(ctx, info, only_profile(info), kinds.CutFeatureOperation,
                                depth, bodies=[body], start=start)
    return feature


def _more_inside_corners(ctx, face, normal, largest):
    """The inside corners at the vertices of a flat face: (position, the direction into the
    opening, the way the corner's edge runs from the face (1 along the normal, -1 against it),
    its length)."""
    body = face.body
    seen, found = [], []
    for side in face.edges:
        for vertex in (side.startVertex, side.endVertex):
            at = _more_mm(vertex.geometry)
            if any(_more_close(at, other) for other in seen):
                continue
            seen.append(at)
            walls = []
            for edge in face.edges:
                pair = [_more_mm(v.geometry) for v in (edge.startVertex, edge.endVertex)]
                here = [i for i, p in enumerate(pair) if _more_close(p, at)]
                if len(here) == 1:
                    walls.append((edge, _more_add3(pair[1 - here[0]], at, -1.0)))
            upright = []
            for edge in body.edges:
                pair = [_more_mm(v.geometry) for v in (edge.startVertex, edge.endVertex) if v]
                here = [i for i, p in enumerate(pair) if _more_close(p, at)]
                if len(pair) != 2 or len(here) != 1 or curve_kind(ctx, edge) != 'line':
                    continue
                way = _more_add3(pair[1 - here[0]], at, -1.0)
                if abs(abs(_more_dot(_more_unit(way), normal)) - 1) < 1e-9:
                    upright.append(way)
            if not upright:
                continue
            if len(upright) != 1 or len(walls) != 2:
                raise Unsupported('a corner where more than two walls meet is not supported yet')
            if any(curve_kind(ctx, edge) != 'line' for edge, _ in walls):
                raise Unsupported('a corner beside a curved wall is not supported yet')
            a, b = [_more_unit(way) for _, way in walls]
            angle = math.acos(max(-1.0, min(1.0, _more_dot(a, b))))
            if angle > largest + math.radians(0.01) or _more_close(a, tuple(-c for c in b), 1e-9):
                continue
            bisector = _more_unit(_more_add3(a, b))
            rise = 1 if _more_dot(upright[0], normal) > 0 else -1
            # Where walls rise from the face the opening lies over it, and where they drop
            # from it the opening is where the face is not.
            if on_face(ctx, face, _more_add3(at, bisector, 1e-2)) != (rise > 0):
                continue
            found.append((at, bisector, rise, math.sqrt(_more_dot(upright[0], upright[0]))))
    return found


@_more_checked('dogbone', ('faces', 'diameter', 'style', 'gap', 'max_angle', 'body'),
               {'edges': ([],), 'side': (None, 'longer'), 'along': (None,)})
def step_dogbone(ctx, row):
    diameter = ctx.number(row['diameter'], 'mm')
    if not diameter > 0:
        raise Unsupported('the bit needs a diameter greater than zero')
    style = row.get('style') or 'normal'
    reach = diameter / 2
    if style == 'minimal':
        reach += ctx.number(row['gap'], 'mm') if row.get('gap') is not None else 0.05 * diameter
    elif style != 'normal':
        raise Unsupported('a "%s" dogbone is not supported yet' % style)
    largest = math.radians(ctx.number(row['max_angle'], 'deg')
                           if row.get('max_angle') is not None else 90.0)
    groups = []
    for at in row.get('faces') or []:
        face, normal = _more_flat(ctx, at)
        corners = _more_inside_corners(ctx, face, normal, largest)
        if not corners:
            raise Unsupported('the picked face has no inside corner')
        for corner, bisector, rise, length in corners:
            way = tuple(c * rise for c in normal)
            height = _more_dot(corner, way)
            key = (face.body.entityToken, way, height, length)
            center = _more_add3(corner, bisector, reach)
            for group in groups:
                if group[0][0] == key[0] and _more_close(group[0][1], way, 1e-9) \
                        and abs(group[0][2] - height) < 1e-6 and abs(group[0][3] - length) < 1e-6:
                    group[2].append(center)
                    break
            else:
                groups.append((key, face.body, [center]))
    if not groups:
        raise Unsupported('the step picks no faces')
    feature = None
    for (_, way, _, length), body, centers in groups:
        info = _more_circles(ctx, row, centers[0], way, centers, row['diameter'])
        ctx.kept += 1
        feature = _more_extrude(
            ctx, info, ctx.collection(list(info.sketch.profiles)),
            ctx.adsk.fusion.FeatureOperations.CutFeatureOperation, '%r mm' % length,
            bodies=[body])
    return feature


def _more_vertices(body):
    return [_more_mm(v.geometry) for edge in body.edges
            for v in (edge.startVertex, edge.endVertex) if v]


def _more_cut_in_two(ctx, body, plane):
    """Split `body` by a plane: the pieces, the given body first."""
    features = ctx.root.features.splitBodyFeatures
    known = ctx.body_tokens()
    feature = _more_add(ctx, features, features.createInput(body, plane, True))
    return feature, [body] + _more_new_bodies(ctx, known)


@_more_checked('boundary_fill', ('tools', 'planes', 'cells', 'operation', 'remove_tools'),
               {'tool_features': ([],)})
def step_boundary_fill(ctx, row):
    # One tool body cut by planes, keeping the one cell picked, is a split of that body.
    if (row.get('operation') or 'new_body') != 'new_body':
        raise Unsupported('a boundary fill that changes a body is not supported yet')
    if len(row['tools']) != 1 or len(row['cells']) != 1:
        raise Unsupported('a boundary fill of several tools or cells is not supported yet')
    tool = ctx.body(row['tools'][0])
    planes = []
    for ref in row.get('planes') or []:
        origin, x, y = ctx.frame(ref)
        planes.append((ref, origin, _more_unit(_more_cross(x, y))))
    if not planes:
        raise Unsupported('a boundary fill without a plane is not supported yet')
    point = ctx.point(_more_numbers(ctx, row['cells'][0], 'mm'))
    known = ctx.body_tokens()
    if not row.get('remove_tools'):
        # CopyPasteBodies is unverified.
        copy = _more_add(ctx, _more_features(ctx, 'copyPasteBodies'), ctx.collection([tool]))
        made = [b for b in copy.bodies if b.entityToken not in known]
        if len(made) != 1:
            raise Unsupported('the tool body could not be copied')
        tool = made[0]
    inside = ctx.adsk.fusion.PointContainment.PointInsidePointContainment
    cell, feature = tool, None
    for ref, origin, normal in planes:
        sides = [_more_dot(_more_add3(v, origin, -1.0), normal) for v in _more_vertices(cell)]
        if not (sides and min(sides) < -1e-6 and max(sides) > 1e-6):
            raise Unsupported('a plane of the boundary fill does not cross the tool body')
        _, pieces = _more_cut_in_two(ctx, cell, ctx.plane(ref))
        kept = [b for b in pieces if b.pointContainment(point) == inside]
        if len(kept) != 1:
            raise Unsupported('the picked cell could not be told from the other pieces')
        cell = kept[0]
        for piece in pieces:
            if piece.entityToken != cell.entityToken:
                feature = _more_add(ctx, ctx.root.features.removeFeatures, piece)
    if row.get('remove_tools'):
        del ctx.bodies[row['tools'][0]]
    given = row.get('body_names') or row.get('requested_body_names') or []
    name = _more_unique(set(ctx.bodies), given[0] if given else 'Fill')
    _more_record(ctx, [(cell, name)])
    return feature


def _more_drafted(ctx, faces, neutral, angle, pull):
    """Draft `faces` so that they tip toward `pull`. DraftFeatures with a list of faces ran on
    2707.1.38, and the part matched."""
    features = _more_features(ctx, 'draftFeatures')
    for flipped in (False, True):
        inp = features.createInput(faces(), neutral, False)
        _more_ok(inp.setSingleAngle(False, ctx.value(angle, 'deg')))
        inp.isDirectionFlipped = flipped
        feature = _more_add(ctx, features, inp)
        tips = []
        for face in feature.faces:
            ok, normal = face.evaluator.getNormalAtPoint(face.pointOnFace)
            if ok:
                tips.append(_more_dot(_more_dir(normal), pull))
        if tips and all(tip > 1e-9 for tip in tips):
            return feature
        feature.deleteMe()
    raise Unsupported('the drafted walls do not lean away from the parting plane')


@_more_checked('parting_draft', ('plane', 'angle', 'method', 'normal', 'body'),
               {'split': (False,), 'exclude': ([],), 'keep': ([],)})
def step_parting_draft(ctx, row):
    method = row.get('method') or 'enlarge'
    if method not in ('enlarge', 'shrink'):
        raise Unsupported('a "%s" parting draft is not supported yet' % method)
    if ctx.number(row['angle'], 'deg') <= 0:
        raise Unsupported('the draft needs an angle greater than zero')
    if row.get('body') is not None:
        body = ctx.body(row['body'])
    else:
        solids = [b for b in ctx.root.bRepBodies if b.isSolid]
        if len(solids) != 1:
            raise Unsupported('which body the parting draft changes is not saved')
        body = solids[0]
    origin, x, y = ctx.frame(row['plane'])
    normal = _more_unit(row['normal'])
    if abs(abs(_more_dot(_more_unit(_more_cross(x, y)), normal)) - 1) > 1e-9:
        raise Unsupported('the parting plane turned since the draft was made')

    def walls(piece):
        found = []
        for face in piece.faces:
            flat = flat_face(ctx, face)
            if flat is None:
                raise Unsupported('a parting draft of a curved face is not supported yet')
            lean = abs(_more_dot(flat[1], normal))
            if lean < 1e-9:
                found.append(face)
            elif abs(lean - 1) > 1e-9:
                raise Unsupported('a parting draft of a slanted face is not supported yet')
        if not found:
            raise Unsupported('the body has no wall to draft')
        return found

    walls(body)
    heights = [_more_dot(_more_add3(v, origin, -1.0), normal) for v in _more_vertices(body)]
    low, high = min(heights), max(heights)
    if low > 1e-6 or high < -1e-6:
        raise Unsupported('the parting plane misses the body')
    both = low < -1e-6 and high > 1e-6
    pieces = [body]
    if both:
        pieces = _more_cut_in_two(ctx, body, ctx.plane(row['plane']))[1]
        if len(pieces) != 2:
            raise Unsupported('the parting plane cuts the body into more than two pieces')
    tallest, feature = max(high, -low), None
    for piece in pieces:
        heights = [_more_dot(_more_add3(v, origin, -1.0), normal) for v in _more_vertices(piece)]
        sign = 1 if max(heights) > -min(heights) else -1
        pull = tuple(c * sign for c in normal)
        # Shrink keeps the outline at the parting plane. Enlarge keeps it where the taller side
        # ends, the same distance out on both sides.
        if method == 'shrink':
            neutral = ctx.plane(row['plane'])
        else:
            neutral = ctx.plane(custom(list(_more_add3(origin, pull, tallest)), list(x), list(y)),
                                'Parting draft neutral plane')
            ctx.kept += 1
        feature = _more_drafted(ctx, lambda: walls(piece), neutral, row['angle'], pull)
    if both:
        features = ctx.root.features.combineFeatures
        inp = features.createInput(pieces[0], ctx.collection(pieces[1:]))
        inp.operation = ctx.adsk.fusion.FeatureOperations.JoinFeatureOperation
        feature = _more_add(ctx, features, inp)
    return feature


# Frame members.

def _more_rounded(ctx, info, width, height, radius):
    """A rectangle about the sketch origin with its corners rounded by `radius`."""
    curves = info.sketch.sketchCurves
    u, v = width / 2, height / 2

    def point(x, y):
        return sketch_point(ctx, info, [x, y])

    if radius <= 0:
        curves.sketchLines.addTwoPointRectangle(point(-u, -v), point(u, v))
        return
    slant = 1 - math.cos(math.pi / 4)
    ends = []
    for x, y in ((u, v), (-u, v), (-u, -v), (u, -v)):
        sx, sy = math.copysign(1, x), math.copysign(1, y)
        along = ((x, y - sy * radius), (x - sx * radius, y))
        # Counterclockwise, each corner starts on the side reached first.
        first, second = along if sx == sy else along[::-1]
        arc = curves.sketchArcs.addByThreePoints(
            point(*first), point(x - sx * radius * slant, y - sy * radius * slant),
            point(*second))
        # Fusion may keep an arc's ends in either order.
        start = point(*first)
        pair = [arc.startSketchPoint, arc.endSketchPoint]
        if pair[1].geometry.distanceTo(start) < pair[0].geometry.distanceTo(start):
            pair.reverse()
        ends.append(pair)
    for k in range(4):
        one, two = ends[k][1], ends[(k + 1) % 4][0]
        # A side as long as its two corners leaves no straight part.
        if one.geometry.distanceTo(two.geometry) > 1e-6:
            curves.sketchLines.addByTwoPoints(one, two)


def _more_section(ctx, info, profile):
    """Draw a library profile about the sketch origin. Returns how many loops it has and
    whether it looks the same after a quarter turn."""
    kind = profile.get('kind')

    def size(key, default=None):
        value = profile.get(key)
        if value is None:
            if default is None:
                raise Unsupported('the %s profile has no %s' % (kind, key))
            return default
        return ctx.number(value, 'mm')

    def circle(diameter, expression):
        made = info.sketch.sketchCurves.sketchCircles.addByCenterRadius(
            sketch_point(ctx, info, [0, 0]), diameter / 20)
        dimension(ctx, lambda: info.sketch.sketchDimensions.addDiameterDimension(
            made, ctx.adsk.core.Point3D.create(1, 1, 0)), expression)

    carried = {'round_bar': ('diameter',), 'round_tube': ('diameter', 'wall'),
               'bar': ('width', 'height', 'corner_radius'),
               'rect_tube': ('width', 'height', 'wall', 'outer_radius', 'inner_radius')}
    if kind not in carried:
        raise Unsupported('a "%s" frame profile is not supported yet' % kind)
    _more_walk('frame profile', profile, ('kind',) + carried[kind])
    if kind in ('round_bar', 'round_tube'):
        diameter = size('diameter')
        circle(diameter, profile['diameter'])
        if kind == 'round_bar':
            return 1, True
        wall = size('wall')
        if not 0 < wall < diameter / 2:
            raise Unsupported('the tube wall does not fit its diameter')
        circle(diameter - 2 * wall, '(%s) - 2 * (%s)' % (
            ctx.value_source(profile['diameter']), ctx.value_source(profile['wall'])))
        return 2, True
    width, height = size('width'), size('height')
    ctx.kept += 1
    if kind == 'bar':
        _more_rounded(ctx, info, width, height, size('corner_radius', 0.0))
        return 1, abs(width - height) < 1e-9
    wall = size('wall')
    if not 0 < wall < min(width, height) / 2:
        raise Unsupported('the tube wall does not fit its sides')
    outer = size('outer_radius', min(2 * wall, min(width, height) / 2))
    inner = size('inner_radius', outer - wall if outer - wall >= 0.01 else 0.0)
    _more_rounded(ctx, info, width, height, outer)
    _more_rounded(ctx, info, width - 2 * wall, height - 2 * wall, inner)
    return 2, abs(width - height) < 1e-9


@_more_checked('frame_member', ('path_sketch', 'lines', 'names', 'profile'),
               {'section_face_order': (True, False)})
def step_frame_member(ctx, row):
    # A straight member on its own line is its section extruded along the line.
    library = row['profile']
    _more_walk('frame member profile', library, ('profile',), {'source': ('library',)})
    lines = []
    for name in row['lines']:
        info, data = _more_sketch(ctx, row['path_sketch'])
        saved = [c for c in data['curves'] if c['id'] == name]
        if len(saved) != 1 or saved[0]['type'] != 'line':
            raise Unsupported('a frame member along a curve is not supported yet')
        # The saved order of the ends, whichever way Fusion keeps them.
        ends = [tuple(info.model(data['points'][saved[0][key]]['pos'])) for key in ('a', 'b')]
        if any(_more_close(end, other) for end in ends for _, pair in lines for other in pair):
            raise Unsupported('frame members that meet at a corner are not supported yet')
        lines.append((name, ends))
    if not lines:
        raise Unsupported('no lines are picked')
    feature, named = None, []
    for name, (start, end) in lines:
        along = _more_add3(end, start, -1.0)
        length = math.sqrt(_more_dot(along, along))
        way = _more_unit(along)
        # A profile's height stands as near upright as the line allows.
        if abs(way[2]) < 1 - 1e-6:
            upright = _more_unit(_more_add3((0.0, 0.0, 1.0), way, -way[2]))
            across = _more_cross(upright, way)
        else:
            across = (1.0, 0.0, 0.0)
            upright = _more_cross(way, across)
        info = helper_sketch(ctx, row, custom(list(start), list(across), list(upright)))
        loops, square = _more_section(ctx, info, library['profile'])
        if not square and abs(way[2]) >= 1 - 1e-6:
            raise Unsupported('how an upright member\'s profile is turned is not supported yet')
        found = [p for p in info.sketch.profiles if len(list(p.profileLoops)) == loops]
        if len(found) != 1:
            raise Unsupported('the frame profile is not one region')
        known = ctx.body_tokens()
        ctx.kept += 1
        feature = _more_extrude(
            ctx, info, found[0], ctx.adsk.fusion.FeatureOperations.NewBodyFeatureOperation,
            '%r mm' % length)
        new = _more_new_bodies(ctx, known)
        if len(new) != 1:
            raise Unsupported('a frame member did not make one body')
        given = (row.get('names') or {}).get(name) or name
        named.append((new[0], _more_unique(set(ctx.bodies) | {n for _, n in named}, given)))
    _more_record(ctx, named)
    return feature


# Ribs and webs. Fusion's API makes none, so each wall is built as SolidCraft makes it where its
# ends and faces allow: a band from the curve toward the part, less the part, keeping the piece
# that starts at the curve, joined on. Which side the part is on is told by the measures of the
# original after this step, and so is that the wall is the saved one. A rib along
# one line, and a web of two that names its body, were built this way on Fusion 2707.1.38.

def _more_named(ctx, names):
    """The bodies of these names as they are now. A removed trial may leave a reference read
    before it unusable."""
    found = {body.name: body for body in ctx.root.bRepBodies}
    return [found[name] for name in names]


def _more_rib_bands(ctx, info, ends, thickness, reach, normal_to_sketch, sign):
    """One solid for one straight curve of a rib (ends in model space, mm), and a point just
    inside it beside the curve."""
    start, end = ends
    along = _more_add3(end, start, -1.0)
    length = math.sqrt(_more_dot(along, along))
    if length <= 1e-6:
        raise Unsupported('a rib curve has no length')
    along = _more_unit(along)
    across = _more_unit(_more_cross(info.normal, along))
    if normal_to_sketch:
        # The wall's thickness lies in the sketch plane, and it runs square to the plane.
        origin, side, wide = _more_add3(start, across, -thickness / 2), across, thickness
        grow, distance, against = info.normal, reach, sign < 0
    else:
        # It runs in the sketch plane, square to the curve, and its thickness is about the plane.
        grow = tuple(sign * c for c in across)
        origin = _more_add3(start, info.normal, -sign * thickness / 2)
        side, wide = grow, reach
        distance, against = thickness, False
    row = {'name': 'Rib', 'type': 'rib'}
    band = helper_sketch(ctx, row, custom(list(origin), list(along), list(side)))
    lines = band.sketch.sketchCurves.sketchLines
    corners = [sketch_point(ctx, band, list(uv))
               for uv in ((0.0, 0.0), (length, 0.0), (length, wide), (0.0, wide))]
    made = [lines.addByTwoPoints(corners[0], corners[1])]
    for corner in corners[2:]:
        made.append(lines.addByTwoPoints(made[-1].endSketchPoint, corner))
    lines.addByTwoPoints(made[-1].endSketchPoint, made[0].startSketchPoint)
    operations = ctx.adsk.fusion.FeatureOperations
    feature = _more_extrude(ctx, band, only_profile(band), operations.NewBodyFeatureOperation,
                            '%r mm' % distance, against)
    step = min(thickness, length) * 1e-3
    probe = _more_add3(_more_add3(start, along, length / 2),
                       tuple(sign * c for c in info.normal) if normal_to_sketch else grow, step)
    return feature.bodies.item(0), probe


def _more_rib_wall(ctx, info, ends, form, sign, part):
    """The piece of one band that is left when the part is cut from it."""
    thickness, reach, normal_to_sketch = form
    band, probe = _more_rib_bands(ctx, info, ends, thickness, reach, normal_to_sketch, sign)
    known = ctx.body_tokens()
    combine = ctx.root.features.combineFeatures
    spec = combine.createInput(band, ctx.collection(part))
    spec.operation = ctx.adsk.fusion.FeatureOperations.CutFeatureOperation
    spec.isKeepToolBodies = True
    _more_add(ctx, combine, spec)
    pieces = [band] + _more_new_bodies(ctx, known)
    inside = ctx.adsk.fusion.PointContainment.PointInsidePointContainment
    kept = [one for one in pieces if one.pointContainment(ctx.point(list(probe))) == inside]
    if len(kept) != 1:
        raise Unsupported('the wall beside the rib curve could not be told apart')
    for piece in pieces:
        if piece.entityToken != kept[0].entityToken:
            _more_add(ctx, ctx.root.features.removeFeatures, piece)
    return kept[0]


@_more_checked('rib', ('sketch', 'curves', 'thickness', 'web', 'normal', 'flip', 'extend',
                       'whole_curves', 'participants'),
               {'symmetric': (False,), 'new_body': (False,), 'draft': (None,), 'depth': (None,),
                'pull': (None,)})
def step_rib(ctx, row):
    if row.get('whole_curves') is False:
        raise Unsupported('a rib of trimmed curves is not supported yet')
    if not (ctx.stated and ctx.stated.get('center_mm')):
        raise Unsupported('a rib can only be checked with the original\'s measures after this '
                          'step, and there are none')
    info, data = _more_sketch(ctx, row['sketch'])
    curves = {curve['id']: curve for curve in data['curves']}
    picked = row.get('curves') or []
    if not picked or any(curves.get(name, {}).get('type') != 'line' for name in picked):
        raise Unsupported('a rib of anything but straight lines is not supported yet')
    if len(picked) > 1 and not row.get('web'):
        raise Unsupported('a rib along a chain of lines is not supported yet')
    if len(picked) > _MORE_MOST_RUNS:
        raise Unsupported('a web of this many lines is not supported yet')
    thickness = ctx.number(row['thickness'], 'mm')
    if not thickness > 0:
        raise Unsupported('the rib thickness is not positive')
    lines = [[info.model(data['points'][curves[name][key]]['pos']) for key in ('a', 'b')]
             for name in picked]
    # As SolidCraft does it: every body stops the wall, and the participants take it.
    part = [body for body in ctx.root.bRepBodies if body.isSolid]
    targets = _more_participants(ctx, row) or part
    if len(targets) != 1:
        raise Unsupported('a rib that could join several bodies is not supported yet')
    corners = [_more_mm(point) for body in part
               for point in (body.preciseBoundingBox.minPoint,
                             body.preciseBoundingBox.maxPoint)]
    reach = 2 * sum(max(c[i] for c in corners) - min(c[i] for c in corners) for i in range(3))
    form = (thickness, reach, bool(row.get('normal')))
    count = ctx.design.timeline.count
    combine = ctx.root.features.combineFeatures
    every, target = [body.name for body in part], [targets[0].name]
    for sign in (1, -1):
        try:
            part = _more_named(ctx, every)
            walls = [_more_rib_wall(ctx, info, ends, form, sign, part) for ends in lines]
            spec = combine.createInput(_more_named(ctx, target)[0], ctx.collection(walls))
            spec.operation = ctx.adsk.fusion.FeatureOperations.JoinFeatureOperation
            feature = _more_add(ctx, combine, spec)
            if ctx.measures_like(ctx.stated):
                ctx.notes.append('the rib "%s" is built from numbers, not from its sketch and '
                                 'thickness' % (row.get('name') or 'rib'))
                return feature
        except (Unsupported, RuntimeError):
            pass  # The part is on the other side, or the wall is not the saved one.
        if not remove_after(ctx.design, count):
            raise Unsupported('a trial of the rib could not be removed')
    raise Unsupported('the wall does not come out as the original\'s: its ends or faces are of '
                      'a kind that is not supported yet')


# Each of these rebuilt a small design on Fusion 2707.1.38 that matched in volume, area, box,
# center of mass, and body count: boss, dogbone, scale, vertex_chamfer, frame_member, remove,
# boundary_fill, sheet_base, sheet_flange, and parting_draft. That covers the calls those
# designs made, and BRepBody.pointContainment among them.
# So did small designs with patterns of patterns (two directions and three levels deep), moved
# and replaced faces, extrudes to the next face, thin and of a face, domes, holes placed several
# ways, a two-distance fillet, an emboss and deboss, flat and round a wall, and straight ribs and
# webs.

HANDLERS['rib'] = step_rib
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
HANDLERS['emboss'] = step_emboss
HANDLERS['pipe'] = step_pipe
HANDLERS['scale'] = step_scale
HANDLERS['dome'] = step_dome
HANDLERS['import'] = step_import
HANDLERS['surface_extrude'] = step_surface_extrude
HANDLERS['thicken'] = step_thicken
HANDLERS['replace_face'] = step_replace_face
HANDLERS['transform_face'] = step_transform_face
HANDLERS['vertex_chamfer'] = step_vertex_chamfer
HANDLERS['sheet_base'] = step_sheet_base
HANDLERS['sheet_flange'] = step_sheet_flange
HANDLERS['boss'] = step_boss
HANDLERS['dogbone'] = step_dogbone
HANDLERS['boundary_fill'] = step_boundary_fill
HANDLERS['parting_draft'] = step_parting_draft
HANDLERS['frame_member'] = step_frame_member
