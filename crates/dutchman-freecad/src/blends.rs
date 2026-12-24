//! Saved fillets and chamfers as `PartDesign` fillets and chamfers.
//!
//! The rows keep the edges as points on them. The macro finds each edge on the body as it is at
//! that step, so this module only refuses what `PartDesign` would build differently, and renames
//! the rows so that no other input route reaches the added macro code.

use serde_json::Value;

use crate::kinds;
use crate::saved::{only, NEUTRAL};

/// The row types the macro code below takes.
pub(crate) const FILLET: &str = "saved_fillet";
pub(crate) const CHAMFER: &str = "saved_chamfer";

/// The most edges one step may name, as in SolidCraft.
const MAX_EDGES: usize = 1000;

fn points(row: &Value) -> Result<usize, String> {
    let edges = row
        .get("edges")
        .and_then(Value::as_array)
        .filter(|edges| !edges.is_empty())
        .ok_or("it names no edges")?;
    if edges.len() > MAX_EDGES {
        return Err("more than 1000 edges in one step are not supported yet".to_owned());
    }
    let point = |edge: &Value| {
        edge.as_array()
            .is_some_and(|xyz| xyz.len() == 3 && xyz.iter().all(Value::is_number))
    };
    if !edges.iter().all(point) {
        return Err("one of its edges is not a point".to_owned());
    }
    Ok(edges.len())
}

/// Checks an evaluated fillet or chamfer row and gives it the type the macro code takes. Any
/// other row is left alone.
pub(crate) fn prepare(row: &mut Value) -> Result<(), String> {
    let renamed = match row.get("type").and_then(Value::as_str) {
        // Left for `kinds`, which builds these styles itself.
        Some("fillet") if kinds::styled(row) => return Ok(()),
        Some("fillet") => {
            fillet(row)?;
            FILLET
        }
        Some("chamfer") => {
            chamfer(row)?;
            CHAMFER
        }
        _ => return Ok(()),
    };
    if let Some(fields) = row.as_object_mut() {
        fields.insert("type".into(), renamed.into());
    }
    Ok(())
}

fn fillet(row: &Value) -> Result<(), String> {
    match row.pointer("/style/type").and_then(Value::as_str) {
        None | Some("constant") => {}
        // FreeCAD's variable round runs the radius differently between the ends, so the part
        // would come out with another volume.
        Some("variable" | "spline") => {
            return Err("variable radius fillets are not supported yet".to_owned())
        }
        Some(other) => return Err(format!("{other} fillets are not supported yet")),
    }
    only(
        row,
        &[
            "edges",
            "radius",
            "edge_radii",
            "tangent_chain",
            "turn",
            "overflow",
            "body",
            "style",
        ],
        NEUTRAL,
    )?;
    let edges = points(row)?;
    match row.get("edge_radii").and_then(Value::as_array) {
        Some(radii) if !radii.is_empty() => {
            if radii.len() != edges {
                return Err("its radii do not match its edges".to_owned());
            }
        }
        _ => {
            if row.get("radius").is_none() {
                return Err("it has no radius".to_owned());
            }
        }
    }
    Ok(())
}

fn chamfer(row: &Value) -> Result<(), String> {
    only(
        row,
        &[
            "edges",
            "distance",
            "distance2",
            "angle",
            "flip",
            "body",
            "tangent_chain",
            "measure",
            "corner",
        ],
        NEUTRAL,
    )?;
    points(row)?;
    if row.get("distance").is_none() {
        return Err("it has no distance".to_owned());
    }
    Ok(())
}

/// Refuses a pattern that repeats a fillet or a chamfer, which the macro cannot do.
pub(crate) fn unrepeated(rows: &[Value]) -> Result<(), String> {
    let kind = |row: &Value| {
        row.get("type")
            .and_then(Value::as_str)
            .is_some_and(|kind| kind == FILLET || kind == CHAMFER)
    };
    let blends: Vec<&str> = rows
        .iter()
        .filter(|row| kind(row))
        .filter_map(|row| row.get("name").and_then(Value::as_str))
        .collect();
    for row in rows {
        let Some(seeds) = row.get("features").and_then(Value::as_array) else {
            continue;
        };
        if seeds
            .iter()
            .filter_map(Value::as_str)
            .any(|seed| blends.contains(&seed))
        {
            let name = row.get("name").and_then(Value::as_str).unwrap_or("pattern");
            return Err(format!(
                "feature {name:?}: patterns of fillets or chamfers are not supported yet"
            ));
        }
    }
    Ok(())
}

/// The steps the macro builds as several features, with what the report says about each.
pub(crate) fn split_steps(rows: &[Value]) -> Vec<(String, String)> {
    rows.iter()
        .filter(|row| row.get("type").and_then(Value::as_str) == Some(FILLET))
        .filter_map(|row| {
            let radii = row.get("edge_radii")?.as_array()?;
            let mut different: Vec<&Value> = Vec::new();
            for radius in radii {
                if !different.contains(&radius) {
                    different.push(radius);
                }
            }
            let count = different.len();
            if count < 2 {
                return None;
            }
            let name = row.get("name").and_then(Value::as_str).unwrap_or("fillet");
            let note =
                format!("this one saved step is {count} FreeCAD fillets, one for each radius");
            Some((name.to_owned(), note))
        })
        .collect()
}

/// Whether `rows` need [`MACRO`].
pub(crate) fn used_by(rows: &[Value]) -> bool {
    rows.iter().any(|row| {
        matches!(
            row.get("type").and_then(Value::as_str),
            Some(FILLET | CHAMFER)
        )
    })
}

/// Added in front of the rebuild steps of a macro that has a saved fillet or chamfer.
pub(crate) const MACRO: &str = r#"_rebuild_unblended = rebuild

def rebuild(row, body, objects, names, tip):
    if row['type'] in ('saved_fillet', 'saved_chamfer'):
        return blend(row, body, objects, names, tip)
    return _rebuild_unblended(row, body, objects, names, tip)

SMOOTH = math.radians(0.5)

def edge_faces(shape, edge):
    return shape.ancestorsOfType(edge, Part.Face)

def edge_middle(edge):
    return edge.valueAt((edge.FirstParameter + edge.LastParameter) / 2)

def normal_at(face, point):
    return face.normalAt(*face.Surface.parameter(point))

def sharp(shape, edge):
    # A seam or a join of tangent faces has no corner to blend.
    faces = edge_faces(shape, edge)
    if edge.Degenerated or len(faces) != 2:
        return False
    point = edge_middle(edge)
    return normal_at(faces[0], point).getAngle(normal_at(faces[1], point)) > SMOOTH

def edge_distance(edge, point):
    return edge.distToShape(point)[0]

def nearest_edge(shape, xyz):
    point = Part.Vertex(App.Vector(*xyz))
    return min((edge_distance(edge, point) for edge in shape.Edges if not edge.Degenerated), default=math.inf)

def within(box, at, slack):
    low, high = box
    return all(l - slack <= x <= h + slack for x, l, h in zip(at, low, high))

def on_round_axis(shape, at):
    for face in shape.Faces:
        if isinstance(face.Surface, Part.Cylinder):
            axis, radius = App.Vector(face.Surface.Axis).normalize(), face.Surface.Radius
            radial = at - face.Surface.Center
            if (radial - axis * radial.dot(axis)).Length < radius * 0.35 and face.BoundBox.isInside(at):
                return True
    return False

def picked_edge(shape, xyz, name, ref, named):
    # The edge SolidCraft takes for a saved point: the nearest within a twentieth of the body's
    # diagonal, a sharp one rather than a seam or a smooth join that is as near.
    at = App.Vector(*xyz)
    point = Part.Vertex(at)
    bounds = shape.optimalBoundingBox(False)
    size = bounds.DiagonalLength
    reach, tie, tight = size * 0.05 + 1e-3, max(size * 1e-6, 1e-6), max(size * 2e-3, 1e-3)
    where = 'edge at (%g, %g, %g)' % tuple(xyz)
    near = []
    for i, edge in enumerate(shape.Edges):
        box = edge.BoundBox
        box.enlarge(reach)
        if not edge.Degenerated and box.isInside(at):
            near.append((edge_distance(edge, point), i))
    near = sorted(entry for entry in near if entry[0] <= reach)
    if not near:
        raise RuntimeError('%s: no %s' % (name, where))
    crisp = [(d, i) for d, i in near if sharp(shape, shape.Edges[i])]
    if not crisp or crisp[0][0] > near[0][0] + tie:
        raise RuntimeError('%s: the nearest %s is a seam or a smooth join' % (name, where))
    distance, index = crisp[0]
    if len(crisp) > 1 and crisp[1][0] <= distance + tie:
        raise RuntimeError('%s: more than one %s' % (name, where))
    # What was saved with the pick counts only when the pick lies in the box saved with it.
    trusted = None
    if ref:
        low, high = App.Vector(*ref['min']), App.Vector(*ref['max'])
        if within((low, high), at, max((high - low).Length * 1e-2, 1e-3)):
            trusted = ref
    if trusted and distance > tight:
        corners = (App.Vector(bounds.XMin, bounds.YMin, bounds.ZMin), App.Vector(bounds.XMax, bounds.YMax, bounds.ZMax))
        if any(App.Vector(*trusted[key]).distanceToPoint(corner) > tight for key, corner in zip(('min', 'max'), corners)):
            raise RuntimeError('%s: the body changed since the %s was picked' % (name, where))
    if trusted:
        saved = App.Vector(*trusted.get('dir', (0, 0, 0)))
        curve = shape.Edges[index].Curve
        if saved.Length >= 0.5 and not (isinstance(curve, Part.Line) and curve.Direction.cross(saved).Length < 1e-3):
            raise RuntimeError('%s: the %s does not run the way the picked edge ran' % (name, where))
    if not named and distance > tight and on_round_axis(shape, at):
        raise RuntimeError('%s: the %s was picked where a round has since taken its place' % (name, where))
    return index

def picked_edges(shape, row):
    refs, names = row.get('edge_refs') or [], row.get('edge_names') or []
    return [picked_edge(shape, xyz, row['name'], refs[i] if i < len(refs) else None, i < len(names) and bool(names[i]))
            for i, xyz in enumerate(row['edges'])]

def edge_again(shape, at, name):
    # A point taken from an edge of this body must still lie on exactly one.
    point = Part.Vertex(at)
    found = [i for i, edge in enumerate(shape.Edges) if sharp(shape, edge) and edge_distance(edge, point) <= 1e-4]
    if len(found) != 1:
        raise RuntimeError(name + ': an edge cannot be told apart after an earlier part of this step')
    return found[0]

def leaving(edge, vertex):
    first = edge.valueAt(edge.FirstParameter)
    if first.distanceToPoint(vertex.Point) <= edge.valueAt(edge.LastParameter).distanceToPoint(vertex.Point):
        return edge.tangentAt(edge.FirstParameter).normalize()
    return edge.tangentAt(edge.LastParameter).normalize() * -1

def convex(shape, edge):
    faces = edge_faces(shape, edge)
    point = edge_middle(edge)
    probe = point + (normal_at(faces[0], point) - normal_at(faces[1], point)) * 1e-4
    return not any(solid.isInside(probe, 1e-7, False) for solid in shape.Solids)

def same_vertex(edge, vertex):
    return any(other.isSame(vertex) for other in edge.Vertexes)

def tangent_chain(shape, picked, name):
    chain = list(picked)
    for index in chain:
        edge = shape.Edges[index]
        if len(edge.Vertexes) < 2:
            continue
        for vertex in edge.Vertexes:
            direction = leaving(edge, vertex)
            for other, candidate in enumerate(shape.Edges):
                if other in chain or not same_vertex(candidate, vertex) or not sharp(shape, candidate):
                    continue
                if direction.dot(leaving(candidate, vertex)) < -math.cos(SMOOTH):
                    if convex(shape, edge) != convex(shape, candidate):
                        raise RuntimeError(name + ': a tangent chain that turns from outside to inside is not supported yet')
                    chain.append(other)
    return chain

def meeting(shape, edges):
    # For each vertex of the edges, how many of them end there.
    found = []
    for index in edges:
        for vertex in shape.Edges[index].Vertexes if len(shape.Edges[index].Vertexes) > 1 else []:
            for entry in found:
                if entry[0].isSame(vertex):
                    entry[1].append(index)
                    break
            else:
                found.append((vertex, [index]))
    return found

def into_face(face, point, tangent, distance):
    side = normal_at(face, point).cross(tangent).normalize()
    for sign in (1, -1):
        near = point + side * (sign * 1e-4)
        if face.isInside(face.Surface.value(*face.Surface.parameter(near)), 1e-6, True):
            return face.Surface.value(*face.Surface.parameter(point + side * (sign * distance)))
    raise RuntimeError('A face beside a chamfered edge is too narrow to check')

def side_of(shape, edge, sizes, flip):
    # What tells that the first distance went where SolidCraft puts it: on the face facing up
    # most, or down most when flipped. Edges whose faces face alike are told by the finished shape.
    distance, second, angle = sizes
    faces = edge_faces(shape, edge)
    point = edge_middle(edge)
    normals = [normal_at(face, point) for face in faces]
    if angle is not None:
        wedge = math.pi - normals[0].getAngle(normals[1])
        second = distance * math.sin(math.radians(angle)) / math.sin(math.radians(angle) + wedge)
    if abs(distance - second) <= 1e-9:
        return None
    lean = [normal.z * (-1 if flip else 1) for normal in normals]
    if abs(lean[0] - lean[1]) > 1e-6:
        first = 0 if lean[0] > lean[1] else 1
        middle = (distance + second) / 2
        spots = [into_face(face, point, edge.tangentAt((edge.FirstParameter + edge.LastParameter) / 2), middle) for face in faces]
        return ('face', spots, [(distance > second) == (i == first) for i in range(2)])
    if 'original' not in globals():
        raise RuntimeError('Without a finished shape it cannot be told which face takes the first distance')
    samples = []
    for part in (0.21, 0.37, 0.5, 0.63, 0.79):
        at = edge.FirstParameter + (edge.LastParameter - edge.FirstParameter) * part
        here = edge.valueAt(at)
        ends = [into_face(face, here, edge.tangentAt(at), 1.0) - here for face in faces]
        samples.append((here, ends))
    return ('finished', samples, (distance, second))

def off(shape, point):
    return Part.Compound(shape.Faces).distToShape(Part.Vertex(point))[0]

def placed_first(shape, edge, made, told):
    # Whether the chamfer on this edge of `shape` has its first distance on the right face.
    if told is None:
        return True
    kind, spots, expected = told
    if kind == 'face':
        return all((off(made, spot) > 1e-6) == gone for spot, gone in zip(spots, expected))
    faces = edge_faces(shape, edge)
    point = edge_middle(edge)
    # The finished shape keeps some of the chamfer face of the right choice and none of the other.
    finished = original.Shape
    score = [0, 0]
    for here, ends in spots:
        for swap in (0, 1):
            sizes = (expected[swap], expected[1 - swap])
            middle = here + (ends[0] * sizes[0] + ends[1] * sizes[1]) * 0.5
            if off(finished, middle) <= 1e-6:
                score[swap] += 1
    if (score[0] > 0) == (score[1] > 0):
        raise RuntimeError('The finished shape does not tell which face takes the first distance')
    right = 0 if score[0] else 1
    spot = into_face(faces[0], point, edge.tangentAt((edge.FirstParameter + edge.LastParameter) / 2), (expected[0] + expected[1]) / 2)
    first_is_bigger = expected[0] > expected[1]
    return (off(made, spot) > 1e-6) == (first_is_bigger == (right == 0))

def dress(body, tip, typename, label, edges, settings):
    body.Tip = tip
    obj = body.newObject('PartDesign::' + typename, typename)
    obj.Base = (tip, ['Edge%d' % (i + 1) for i in edges])
    for key, value in settings:
        setattr(obj, key, value)
    obj.Label = label
    doc.recompute()
    if not obj.isValid() or obj.Shape.isNull() or not obj.Shape.isValid() or len(obj.Shape.Solids) != len(tip.Shape.Solids):
        raise RuntimeError('Feature failed: ' + label)
    visible(tip, False)
    visible(obj, True)
    body.Tip = obj
    return obj

def blend(row, body, objects, names, tip):
    name = row['name']
    if not tip:
        raise RuntimeError(name + ': there is no body to blend')
    shape = tip.Shape
    taken = picked_edges(shape, row)
    picked = []
    for index in taken:
        if index not in picked:
            picked.append(index)
    chain = tangent_chain(shape, picked, name)
    if not row.get('tangent_chain', True) and len(chain) != len(picked):
        raise RuntimeError(name + ': FreeCAD carries a blend along tangent edges, and this step leaves them sharp')
    corners = meeting(shape, chain)
    if row['type'] == 'saved_fillet':
        return fillet(row, body, objects, names, tip, taken, picked, corners)
    if any(len(edges) > 2 for _, edges in corners):
        raise RuntimeError(name + ': chamfers where three edges meet are not supported yet')
    distance = quantity(row['distance'])
    settings = [('Size', distance)]
    sizes = None
    if 'distance2' in row:
        sizes = (distance, quantity(row['distance2']), None)
        settings = [('ChamferType', 'Two distances'), ('Size', distance), ('Size2', sizes[1])]
    elif 'angle' in row:
        sizes = (distance, None, quantity(row['angle']))
        # The third kind of chamfer takes a distance with an angle.
        settings = [('ChamferType', 2), ('Size', distance), ('Angle', sizes[2])]
    if sizes is None:
        obj = dress(body, tip, 'Chamfer', name, picked, settings)
    else:
        told = {i: side_of(shape, shape.Edges[i], sizes, row.get('flip', False)) for i in chain}
        right = {i: [] for i in chain}
        for flip in (False, True):
            obj = dress(body, tip, 'Chamfer', name, picked, settings + [('FlipDirection', flip)])
            for i in chain:
                if placed_first(shape, shape.Edges[i], obj.Shape, told[i]):
                    right[i].append(flip)
            body.Tip = tip
            doc.removeObject(obj.Name)
            doc.recompute()
        if not all(right.values()):
            raise RuntimeError(name + ': FreeCAD cannot put the first distance on the face SolidCraft does')
        common = [flip for flip in (False, True) if all(flip in ways for ways in right.values())]
        groups = [(common[0], picked)] if common else [(flip, [i for i in picked if right[i][0] == flip]) for flip in (False, True)]
        if not common:
            if len(chain) != len(picked) or any(len({right[i][0] for i in edges}) > 1 for _, edges in corners):
                raise RuntimeError(name + ': edges that meet and need opposite directions are not supported yet')
        if len(groups) > 1:
            App.Console.PrintMessage(name + ': one saved step became two chamfers, one for each direction\n')
        middles = {i: edge_middle(shape.Edges[i]) for i in picked}
        made = tip
        for count, (flip, edges) in enumerate(groups):
            found = [edge_again(made.Shape, middles[i], name) for i in edges]
            made = dress(body, made, 'Chamfer', name if not count else '%s %d' % (name, count + 1), found, settings + [('FlipDirection', flip)])
        obj = made
    objects[row['id']] = obj
    names[name] = obj
    return obj

def fillet(row, body, objects, names, tip, taken, picked, corners):
    name = row['name']
    shape = tip.Shape
    radii = row.get('edge_radii') or []
    groups = []
    group_of = {}
    for number, index in enumerate(taken):
        radius = quantity(radii[number] if radii else row['radius'])
        if index in group_of:
            if groups[group_of[index]][0] != radius:
                raise RuntimeError(name + ': one edge has two radii')
            continue
        for place, group in enumerate(groups):
            if group[0] == radius:
                break
        else:
            place = len(groups)
            groups.append((radius, []))
        groups[place][1].append(index)
        group_of[index] = place
    for vertex, edges in corners:
        if len({group_of[i] for i in edges if i in group_of}) > 1:
            raise RuntimeError(name + ': edges of different radii that meet are not supported yet')
        if row.get('turn') == 'swept' and len(edges) == 2:
            if any(same_vertex(edge, vertex) and sharp(shape, edge) and i not in edges for i, edge in enumerate(shape.Edges)):
                raise RuntimeError(name + ': swept fillet corners are not supported yet')
    middles = {i: edge_middle(shape.Edges[i]) for i in picked}
    obj = tip
    for count, (radius, edges) in enumerate(groups):
        found = edges if not count else [edge_again(obj.Shape, middles[i], name) for i in edges]
        obj = dress(body, obj, 'Fillet', name if not count else '%s %d' % (name, count + 1), found, [('Radius', radius)])
    objects[row['id']] = obj
    names[name] = obj
    return obj

if 'rebuild_bodies' in globals():
    _rebuild_bodies_unblended = rebuild_bodies

    def rebuild_bodies(row, states, sketch_rows):
        if row['type'] not in ('saved_fillet', 'saved_chamfer') or len(states) < 2:
            return _rebuild_bodies_unblended(row, states, sketch_rows)
        # Each pick goes to the body with the nearest edge, as SolidCraft chooses.
        owners = []
        for xyz in row['edges']:
            near = sorted((nearest_edge(state['tip'].Shape, xyz), i) for i, state in enumerate(states))
            if near[1][0] <= near[0][0] + 1e-6:
                raise RuntimeError(row['name'] + ': two bodies are equally near a picked edge')
            if near[0][1] not in owners:
                owners.append(near[0][1])
        if len(owners) != 1:
            raise RuntimeError(row['name'] + ': its edges are not all on one body')
        body_apply(row, states[owners[0]], sketch_rows)

"#;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use serde_json::json;

    use super::*;

    fn prepared(mut row: Value) -> Result<Value, String> {
        prepare(&mut row).map(|()| row)
    }

    fn round(extra: &Value) -> Value {
        let mut row = json!({"id": 2, "name": "Round", "type": "fillet", "radius": "3 mm",
            "edges": [[20.0, 15.0, 5.0]], "overflow": "keep_edges", "turn": "auto",
            "edge_names": ["F1:+x|F1:+y"], "edge_refs": [{}]});
        for (key, value) in extra.as_object().unwrap() {
            row[key.as_str()] = value.clone();
        }
        row
    }

    #[test]
    fn constant_and_per_edge_radii_are_taken() {
        assert_eq!(prepared(round(&json!({}))).unwrap()["type"], FILLET);
        let each = json!({"edge_radii": ["3 mm"], "tangent_chain": false});
        assert_eq!(prepared(round(&each)).unwrap()["type"], FILLET);
    }

    #[test]
    fn fillets_freecad_builds_differently_are_refused() {
        for (extra, why) in [
            (json!({"style": {"type": "variable"}}), "variable radius"),
            (json!({"style": {"type": "curvature"}}), "curvature fillets"),
            (json!({"fit": "taper"}), "fit"),
            (json!({"corner": "g2"}), "corner"),
            (json!({"setbacks": [{}]}), "setbacks"),
            (json!({"faces": [[0, 0, 0]]}), "faces"),
            (json!({"edge_radii": ["1 mm", "2 mm"]}), "do not match"),
            (json!({"edges": []}), "names no edges"),
        ] {
            let refused = prepared(round(&extra)).unwrap_err();
            assert!(refused.contains(why), "{refused}");
        }
    }

    #[test]
    fn every_saved_form_of_chamfer_is_taken() {
        for extra in [
            json!({}),
            json!({"distance2": "5 mm", "flip": true}),
            json!({"angle": "30 deg", "corner": "chamfer", "measure": "exact"}),
        ] {
            let mut row = json!({"id": 2, "name": "Bevel", "type": "chamfer",
                "distance": "2 mm", "edges": [[20.0, 15.0, 5.0]]});
            for (key, value) in extra.as_object().unwrap() {
                row[key.as_str()] = value.clone();
            }
            assert_eq!(prepared(row).unwrap()["type"], CHAMFER);
        }
    }

    #[test]
    fn only_a_step_with_different_radii_is_noted_as_several_features() {
        let row = |radii: Value| json!({"name": "Round", "type": FILLET, "edge_radii": radii});
        let noted = split_steps(&[row(json!(["2 mm", "4 mm", "2 mm"]))]);
        assert_eq!(noted.len(), 1);
        assert!(noted[0].1.contains("2 FreeCAD fillets"), "{}", noted[0].1);
        assert!(split_steps(&[row(json!(["2 mm", "2 mm"]))]).is_empty());
    }

    #[test]
    fn a_pattern_of_a_blend_is_refused() {
        let rows = [
            json!({"name": "Round", "type": FILLET}),
            json!({"name": "Row", "type": "pattern", "features": ["Round"]}),
        ];
        assert!(unrepeated(&rows).unwrap_err().contains("Row"));
        assert!(unrepeated(&rows[..1]).is_ok());
        assert!(used_by(&rows));
    }
}
