//! Construction planes, and the ways a saved extrude or hole may end: taper, thin walls, a start
//! offset or object, an end at a face, the intersect operation, counterbores, and countersinks.
//!
//! A row that needs more than the plain generator writes is marked with `ends`, and the macro
//! takes it through [`PRELUDE`]. The meanings follow SolidCraft: a positive taper grows the
//! profile away from its start, offsets to a face go on past it, and hole depths count from the
//! face the hole enters.

use std::collections::{HashMap, HashSet};

use serde_json::{json, Map, Value};

use crate::loops;
use crate::primitives::{self, add, dot, point, Vector};
use crate::saved::{millimeters, only, Frame, NEUTRAL};

/// The settings of an extrude that the plain generator does not write.
pub(crate) const EXTENT: [&str; 9] = [
    "taper",
    "taper2",
    "from",
    "from_ref",
    "to",
    "to_ref",
    "to_offset",
    "to_body_apart",
    "corner",
];

/// The settings of a counterbore or countersink.
pub(crate) const SEATS: [&str; 4] = ["cb_diameter", "cb_depth", "cs_diameter", "cs_angle"];

/// How far (mm) a face may be short of the finished box and still be its far side.
const ON_BOUNDS: f64 = 1e-3;

/// How deeply construction planes may be made from one another.
const MAX_PLANES: usize = 64;

/// What the steps before leave to read a step's ends by.
pub(crate) struct Context<'a> {
    /// The boxes and cylinders that added material.
    pub(crate) solids: &'a [Value],
    /// The sketch rows so far, by id.
    pub(crate) sketches: &'a HashMap<u64, Value>,
    /// The finished shape's box, when there is a finished shape.
    pub(crate) bounds: Option<[Vector; 2]>,
    /// The sketches that more than one step reads.
    pub(crate) shared: &'a HashSet<u64>,
    /// Whether a step before has moved faces or bodies.
    pub(crate) moved: bool,
}

const MOVED: &str = "an end at a face after faces or bodies have moved is not supported yet";

/// Whether the form of a hole has a counterbore or a countersink.
pub(crate) fn seated(row: &Value) -> bool {
    matches!(
        row.pointer("/hole/type").and_then(Value::as_str),
        Some("counterbore" | "countersink")
    )
}

/// The sketches that more than one step reads.
pub(crate) fn shared(rows: &[Value]) -> HashSet<u64> {
    let mut seen = HashSet::new();
    let mut shared = HashSet::new();
    for row in rows {
        let mut read = HashSet::new();
        references(row, &mut read);
        for id in read {
            if !seen.insert(id) {
                shared.insert(id);
            }
        }
    }
    shared
}

/// The sketches `value` names.
fn references(value: &Value, found: &mut HashSet<u64>) {
    match value {
        Value::Array(items) => {
            for item in items {
                references(item, found);
            }
        }
        Value::Object(fields) => {
            for (key, value) in fields {
                if matches!(key.as_str(), "sketch" | "path_sketch") {
                    if let Some(id) = value.as_u64() {
                        found.insert(id);
                    }
                }
                references(value, found);
            }
        }
        _ => {}
    }
}

/// `rows` without their construction planes, each use of one replaced by the plane it stands
/// for. A sketch on a construction plane is marked to hang from that plane in the macro.
pub(crate) fn planes(rows: Vec<Value>) -> Result<Vec<Value>, String> {
    let mut made: HashMap<u64, (Value, String)> = HashMap::new();
    let mut ready = Vec::with_capacity(rows.len());
    for mut row in rows {
        let name = row
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("feature")
            .to_owned();
        let named = |why: String| format!("feature {name:?}: {why}");
        if row.get("type").and_then(Value::as_str) == Some("construction_plane") {
            only(&row, &["plane"], NEUTRAL).map_err(named)?;
            let plane = row
                .get("plane")
                .ok_or_else(|| named("it has no plane".to_owned()))?;
            let plane = resolved(plane, &made, 0).map_err(named)?;
            if let Some(id) = row.get("id").and_then(Value::as_u64) {
                made.insert(id, (plane, name.clone()));
            }
            continue;
        }
        let hung = row
            .get("plane")
            .filter(|plane| plane.get("type").and_then(Value::as_str) == Some("construction"))
            .and_then(|plane| plane.get("feature"))
            .and_then(Value::as_u64);
        for pointer in [
            "/plane",
            "/extent/from_ref/plane",
            "/extent/to_ref/plane",
            "/to_ref/plane",
            "/neutral",
        ] {
            if let Some(slot) = row.pointer_mut(pointer) {
                *slot = resolved(slot, &made, 0).map_err(named)?;
            }
        }
        // The planes of a boundary fill, and the face target of a replaced face.
        if let Some(planes) = row.get_mut("planes").and_then(Value::as_array_mut) {
            for slot in planes {
                *slot = resolved(slot, &made, 0).map_err(named)?;
            }
        }
        if let Some(slot) = row.get_mut("target").filter(|target| target.is_object()) {
            *slot = resolved(slot, &made, 0).map_err(named)?;
        }
        let is_sketch = row.get("type").and_then(Value::as_str) == Some("sketch");
        if let (true, Some(feature)) = (is_sketch, hung) {
            if let (Some((_, label)), Some(fields)) = (made.get(&feature), row.as_object_mut()) {
                fields.insert(
                    "ends".into(),
                    json!({"datum": {"feature": feature, "name": label}}),
                );
            }
        }
        ready.push(row);
    }
    Ok(ready)
}

/// `plane` with every construction plane it is made from written out.
fn resolved(
    plane: &Value,
    made: &HashMap<u64, (Value, String)>,
    depth: usize,
) -> Result<Value, String> {
    if depth > MAX_PLANES {
        return Err("its plane is made from too many planes".to_owned());
    }
    match plane.get("type").and_then(Value::as_str) {
        Some("construction") => plane
            .get("feature")
            .and_then(Value::as_u64)
            .and_then(|id| made.get(&id))
            .map(|(plane, _)| plane.clone())
            .ok_or_else(|| "its construction plane is not supported yet".to_owned()),
        Some("offset") => {
            let mut plane = plane.clone();
            if let Some(base) = plane.get_mut("base") {
                *base = resolved(base, made, depth + 1)?;
            }
            Ok(plane)
        }
        _ => Ok(plane.clone()),
    }
}

/// Reads the ends of an adapted extrude or hole row, and marks it when the macro has to do
/// more than the plain generator writes.
pub(crate) fn finish(row: &mut Value, context: &Context<'_>) -> Result<(), String> {
    let kind = row.get("type").and_then(Value::as_str).map(str::to_owned);
    match kind.as_deref() {
        Some("extrude") => extrude(row, context),
        Some("hole") => hole(row, context),
        _ => Ok(()),
    }
}

/// The number of an evaluated length or angle.
fn amount(value: &Value) -> Option<f64> {
    value
        .as_str()?
        .split_whitespace()
        .next()?
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())
}

/// The point where the solid face that SolidCraft names `name` now is, taken from `at` along
/// `normal`, for a face of a box or cylinder.
fn on_solid(solids: &[Value], name: &str, at: Vector, normal: Vector) -> Option<Vector> {
    let (id, face) = name.strip_prefix('F')?.split_once(':')?;
    let id = id.parse::<u64>().ok()?;
    let solid = solids
        .iter()
        .find(|solid| solid.get("id").and_then(Value::as_u64) == Some(id))?;
    [normal, normal.map(|n| -n)]
        .into_iter()
        .filter_map(|outward| primitives::face(solid, outward, at))
        .find(|found| found.name == face)
        .map(|found| found.foot)
}

/// The origin and unit normal of the plane of the sketch `id`.
fn sketch_frame(id: Option<&Value>, context: &Context<'_>) -> Result<(Vector, Vector), String> {
    let plane = id
        .and_then(Value::as_u64)
        .and_then(|id| context.sketches.get(&id)?.get("plane"))
        .ok_or("its sketch is missing")?;
    let frame = Frame::of(plane)?;
    let normal = primitives::unit(frame.normal()).ok_or("its sketch plane has no normal")?;
    Ok((frame.origin, normal))
}

/// Puts the object that the `key` end of `extent` goes by into `extent[key]` as a point, and
/// says whether it is a face the macro has to find.
fn object(
    extent: &mut Map<String, Value>,
    key: &str,
    name: &str,
    normal: Vector,
    context: &Context<'_>,
) -> Result<bool, String> {
    let at = match extent.remove(&format!("{key}_ref")) {
        Some(reference) if !reference.is_null() => {
            if reference.get("type").and_then(Value::as_str) != Some("plane") {
                return Err(format!(
                    "a {key} object that is not a face, point, or plane is not supported yet"
                ));
            }
            let frame = Frame::of(reference.get("plane").ok_or("its plane is missing")?)?;
            let across = primitives::unit(frame.normal()).ok_or("its plane has no normal")?;
            if dot(across, normal).abs() < 1.0 - 1e-9 {
                return Err(format!(
                    "a {key} plane that is not parallel to the sketch is not supported yet"
                ));
            }
            extent.insert(key.to_owned(), json!(frame.origin));
            return Ok(false);
        }
        _ => point(extent.get(key)).ok_or_else(|| format!("its {key} point is missing"))?,
    };
    if name.is_empty() {
        return Ok(false);
    }
    if context.moved {
        return Err(MOVED.to_owned());
    }
    // A face keeps its name when it moves, and the saved point stays where it was picked.
    if let Some(foot) = on_solid(context.solids, name, at, normal) {
        extent.insert(key.to_owned(), json!(foot));
    } else if context.bounds.is_none() {
        return Err(format!(
            "a {key} face without a finished shape to check it is not supported yet"
        ));
    }
    Ok(true)
}

fn extrude(row: &mut Value, context: &Context<'_>) -> Result<(), String> {
    let thin = row.get("thin").is_some_and(|thin| !thin.is_null());
    let intersect = row.get("operation").and_then(Value::as_str) == Some("intersect");
    let names: Vec<String> = row
        .get("face_names")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|name| name.as_str().unwrap_or_default().to_owned())
        .collect();
    let sketch = row.get("sketch").cloned();
    let extent = row
        .get("extent")
        .and_then(Value::as_object)
        .ok_or("it has no extent")?;
    let has = |key: &str| extent.get(key).is_some_and(|value| !value.is_null());
    let length = |key: &str| extent.get(key).and_then(amount).unwrap_or(0.0);
    let tapered = length("taper") != 0.0 || length("taper2") != 0.0;
    let offset = length("start_offset") != 0.0;
    let (from, to) = (has("from"), has("to"));
    let through = extent.get("through_all").and_then(Value::as_bool) == Some(true);
    if extent
        .get("corner")
        .is_some_and(|corner| !corner.is_null() && corner != "preserve_curvature")
    {
        return Err("its way of closing taper corners is not supported yet".to_owned());
    }
    if has("to_offset") && !to {
        return Err("a to offset without a to object is not supported yet".to_owned());
    }
    if to && (has("distance2") || through || tapered) {
        return Err(
            "a to object with a second side, through all, or taper is not supported yet".to_owned(),
        );
    }
    if tapered && (through || thin) {
        return Err("a taper with through all or thin walls is not supported yet".to_owned());
    }
    if intersect && (from || to || through) {
        return Err("intersect with a from or to object is not supported yet".to_owned());
    }
    if !(tapered || offset || from || to || thin || intersect) {
        return Ok(());
    }
    if thin {
        wall(row, context)?;
    }
    let normal = if from || to {
        Some(sketch_frame(sketch.as_ref(), context)?.1)
    } else {
        None
    };
    let own = sketch
        .as_ref()
        .and_then(Value::as_u64)
        .is_some_and(|id| !context.shared.contains(&id));
    let mut ends = Map::new();
    ends.insert("own_sketch".into(), own.into());
    let extent = row
        .get_mut("extent")
        .and_then(Value::as_object_mut)
        .ok_or("it has no extent")?;
    extent.remove("corner");
    extent.remove("to_body_apart");
    if let Some(normal) = normal {
        // The To object's name comes first, when it is a face.
        let mut names = names.into_iter();
        let by_face = |extent: &Map<String, Value>, key: &str| {
            extent.contains_key(key) && extent.get(&format!("{key}_ref")).is_none_or(Value::is_null)
        };
        let to_name = if to && by_face(extent, "to") {
            names.next().unwrap_or_default()
        } else {
            String::new()
        };
        let from_name = names.next().unwrap_or_default();
        if to {
            let face = object(extent, "to", &to_name, normal, context)?;
            ends.insert("to_face".into(), face.into());
            // A to object takes the place of the direction and the distance.
            extent.insert("direction".into(), "positive".into());
        }
        if from {
            let face = object(extent, "from", &from_name, normal, context)?;
            ends.insert("from_face".into(), face.into());
        }
    }
    if let Some(fields) = row.as_object_mut() {
        fields.insert("ends".into(), ends.into());
    }
    Ok(())
}

/// Refuses a thin wall that the macro cannot make: it takes one closed chain of curves, which
/// FreeCAD offsets with sharp corners, as SolidCraft does.
fn wall(row: &Value, context: &Context<'_>) -> Result<(), String> {
    let thin = row.get("thin").ok_or("it has no wall")?;
    only(
        thin,
        &["curves", "thickness", "thickness2", "side"],
        &["whole_curves"],
    )?;
    if !matches!(
        thin.get("side").and_then(Value::as_str),
        None | Some("center" | "inside" | "outside" | "two_sides")
    ) {
        return Err("this side of a thin wall is not supported yet".to_owned());
    }
    let sketch = row
        .get("sketch")
        .and_then(Value::as_u64)
        .and_then(|id| context.sketches.get(&id)?.get("sketch"))
        .ok_or("its sketch is missing")?;
    let mut sketch = sketch.clone();
    loops::join_ends(&mut sketch);
    let chosen: Vec<&str> = thin
        .get("curves")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if one_loop(&sketch, &chosen) {
        Ok(())
    } else {
        Err("thin walls along anything but one closed outline are not supported yet".to_owned())
    }
}

/// Whether the curves `chosen` of `sketch` make one closed loop.
fn one_loop(sketch: &Value, chosen: &[&str]) -> bool {
    let curves: Vec<&Value> = sketch
        .get("curves")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|curve| {
            curve
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| chosen.contains(&id))
        })
        .collect();
    if curves.len() != chosen.len() {
        return false;
    }
    let ends: Vec<(u64, u64)> = curves
        .iter()
        .filter_map(|curve| Some((curve.get("a")?.as_u64()?, curve.get("b")?.as_u64()?)))
        .collect();
    if ends.is_empty() {
        // A circle or an ellipse is a loop by itself.
        return curves.len() == 1
            && curves.iter().all(|curve| {
                matches!(
                    curve.get("type").and_then(Value::as_str),
                    Some("circle" | "ellipse")
                )
            });
    }
    if ends.len() != curves.len() {
        return false;
    }
    let mut touching: HashMap<u64, Vec<u64>> = HashMap::new();
    for &(a, b) in &ends {
        touching.entry(a).or_default().push(b);
        touching.entry(b).or_default().push(a);
    }
    if touching.values().any(|others| others.len() != 2) {
        return false;
    }
    let mut reached = HashSet::new();
    let mut left: Vec<u64> = ends.first().map(|&(a, _)| a).into_iter().collect();
    while let Some(at) = left.pop() {
        if reached.insert(at) {
            left.extend(touching.get(&at).into_iter().flatten());
        }
    }
    reached.len() == touching.len()
}

/// Gives a hole that ends at an object its depth, and marks a seated one.
fn hole(row: &mut Value, context: &Context<'_>) -> Result<(), String> {
    let to = row.get("to").is_some_and(|to| !to.is_null());
    let to_ref = row.get("to_ref").filter(|to| !to.is_null()).cloned();
    if to || to_ref.is_some() {
        let into = point(row.get("direction"))
            .and_then(primitives::unit)
            .ok_or("it has no direction")?;
        let (origin, _) = sketch_frame(row.pointer("/points/sketch"), context)?;
        let at = match &to_ref {
            Some(reference) => {
                if reference.get("type").and_then(Value::as_str) != Some("plane") {
                    return Err(
                        "a to object that is not a face, point, or plane is not supported yet"
                            .to_owned(),
                    );
                }
                let frame = Frame::of(reference.get("plane").ok_or("its plane is missing")?)?;
                let across = primitives::unit(frame.normal()).ok_or("its plane has no normal")?;
                if dot(across, into).abs() < 1.0 - 1e-9 {
                    return Err("a to plane across the hole at a slant is not supported yet".into());
                }
                frame.origin
            }
            None => {
                let at = point(row.get("to")).ok_or("its to point is missing")?;
                let name = row
                    .pointer("/face_names/0")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if context.moved && !name.is_empty() {
                    return Err(MOVED.to_owned());
                }
                match on_solid(context.solids, name, at, into) {
                    Some(foot) => foot,
                    None if context.bounds.is_some() => at,
                    None => {
                        return Err(
                            "a to face without a finished shape to check it is not supported yet"
                                .to_owned(),
                        )
                    }
                }
            }
        };
        let depth = dot(add(at, origin, -1.0), into);
        if depth <= 1e-6 {
            return Err("its to object is not ahead of the hole".to_owned());
        }
        // To the far side of the part is through all, which follows the part when it changes.
        let through = context.bounds.is_some_and(|[low, high]| {
            let far: f64 = into
                .into_iter()
                .zip(low)
                .zip(high)
                .map(|((d, l), h)| (d * l).max(d * h))
                .sum();
            dot(at, into) >= far - ON_BOUNDS
        });
        let fields = row.as_object_mut().ok_or("it is not a feature")?;
        for key in ["to", "to_ref", "depth"] {
            fields.remove(key);
        }
        if !through {
            fields.insert("depth".into(), format!("{depth} mm").into());
        }
    }
    if let Some(fields) = row.as_object_mut() {
        fields.remove("to");
        fields.remove("to_ref");
    }
    if seated(row) {
        let positive = |key: &str| {
            row.pointer(&format!("/hole/{key}"))
                .and_then(millimeters)
                .is_some_and(|value| value > 0.0)
        };
        let counterbore = row.pointer("/hole/type").and_then(Value::as_str) == Some("counterbore");
        let sized = if counterbore {
            positive("cb_diameter") && positive("cb_depth")
        } else {
            positive("cs_diameter") && row.pointer("/hole/cs_angle").and_then(amount).is_some()
        };
        if !sized {
            return Err("its counterbore or countersink is missing a size".to_owned());
        }
        if let Some(fields) = row.as_object_mut() {
            fields.insert("ends".into(), json!({}));
        }
    }
    Ok(())
}

/// What the macro does for marked rows, around the plain `rebuild`.
pub(crate) const PRELUDE: &str = r#"
plain_rebuild = rebuild

def ends_done(obj, row, body, objects, names, tip):
    obj.Label = row['name']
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

def ends_face(shape, point, normal):
    probe = Part.Vertex(point)
    for index, face in enumerate(shape.Faces):
        if not isinstance(face.Surface, Part.Plane):
            continue
        if abs(abs(face.normalAt(0, 0).dot(normal)) - 1) > 1e-7:
            continue
        if face.distToShape(probe)[0] < 1e-6:
            return 'Face%d' % (index + 1)
    return None

def ends_move(sketch_object, offset):
    if str(sketch_object.MapMode) == 'Deactivated':
        placement = sketch_object.Placement
        placement.Base += placement.Rotation.multVec(App.Vector(0, 0, offset))
        sketch_object.Placement = placement
    else:
        placement = sketch_object.AttachmentOffset
        placement.Base.z += offset
        sketch_object.AttachmentOffset = placement

def ends_follow(sketch_object, body, tip, face, normal, offset):
    # A datum plane on the face, which the sketch's position along its normal is bound to.
    for index, letter in enumerate('xyz'):
        if abs(abs(normal[index]) - 1) < 1e-9 and str(sketch_object.MapMode) == 'Deactivated':
            start = body.newObject('PartDesign::Plane', 'Start')
            start.AttachmentSupport = [(tip, face)]
            start.MapMode = 'FlatFace'
            visible(start, False)
            doc.recompute()
            sketch_object.setExpression('.Placement.Base.' + letter,
                '%s.Placement.Base.%s + (%.17g mm)' % (start.Name, letter, offset * normal[index]))
            doc.recompute()
            return True
    return False

def ends_nested(shape):
    # FreeCAD tapers a hole the way it tapers the outline, and SolidCraft the other way.
    if len(shape.Wires) < 2:
        return False
    faces = Part.makeFace(shape.Wires, 'Part::FaceMakerBullseye').Faces
    return any(len(face.Wires) > 1 for face in faces)

def ends_offset(source, value, fill):
    obj = doc.addObject('Part::Offset2D', 'WallOffset')
    attach(obj)
    obj.Source = source
    obj.Value = value
    obj.Fill = fill
    obj.Join = 'Intersection'
    doc.recompute()
    visible(obj, False)
    if 'Invalid' in obj.State or obj.Shape.isNull():
        raise RuntimeError('The thin wall could not be offset')
    return obj

def ends_strip(body, source, thickness):
    # The rectangle of half the thickness to each side of the line, ending where it ends.
    edge = source.Shape.Edges[0]
    ends = [source.Placement.inverse().multVec(v.Point) for v in edge.Vertexes]
    along = ends[1] - ends[0]
    aside = App.Vector(-along.y, along.x, 0).normalize() * (thickness / 2)
    corners = [ends[0] - aside, ends[1] - aside, ends[1] + aside, ends[0] + aside]
    strip = body.newObject('Sketcher::SketchObject', 'WallStrip')
    strip.Placement = source.Placement
    for i, corner in enumerate(corners):
        strip.addGeometry(Part.LineSegment(corner, corners[(i + 1) % 4]), False)
    doc.recompute()
    visible(strip, False)
    return strip

def ends_wall(row, body, source, chosen):
    thin = row['thin']
    thickness = quantity(thin['thickness'])
    side = thin.get('side', 'center')
    edges = source.Shape.Edges
    # FreeCAD cannot offset a lone straight line, which lies in no one plane.
    lone = len(edges) == 1 and isinstance(edges[0].Curve, (Part.Line, Part.LineSegment))
    if lone and side == 'center':
        ring = ends_strip(body, source, thickness)
    elif side == 'center':
        inner = ends_offset(source, -thickness / 2, False)
        ring = ends_offset(inner, thickness, True)
    elif side == 'outside':
        ring = ends_offset(source, thickness, True)
    elif side == 'inside':
        ring = ends_offset(source, -thickness, True)
    else:
        inner = ends_offset(source, -thickness, False)
        ring = ends_offset(inner, thickness + quantity(thin['thickness2']), True)
    binder = body.newObject('PartDesign::SubShapeBinder', 'Wall')
    binder.Support = [(ring, ('',))]
    doc.recompute()
    visible(binder, False)
    return binder

def ends_extrude(row, body, objects, names, tip):
    extent = row['extent']
    op = row.get('operation', 'join')
    marked = row['ends']
    source = objects[row['sketch']]
    curves = objects[('data', row['sketch'])]['sketch']['curves']
    origin = App.Vector(source.Placement.Base)
    normal = source.Placement.Rotation.multVec(App.Vector(0, 0, 1))
    offset = quantity(extent.get('start_offset', '0 mm'))
    start, face = offset, None
    if 'from' in extent:
        level = (vector(extent['from']) - origin).dot(normal)
        if marked.get('from_face') and tip:
            face = ends_face(tip.Shape, vector(extent['from']), normal)
        start = level + offset
    chosen = None
    if 'thin' in row:
        chosen = set(row['thin']['curves'])
        solid = set(c['id'] for c in curves if not c.get('construction'))
        selected = source
        if solid != chosen:
            selected = profile({'sketch': row['sketch'], 'extent': {},
                'profiles': {'type': 'curves', 'loops': [row['thin']['curves']]}}, body, objects)
    else:
        selected = profile({'sketch': row['sketch'], 'extent': {},
            'profiles': row.get('profiles', {'type': 'all'})}, body, objects)
    if start != 0 and selected.Name == source.Name and not marked.get('own_sketch'):
        # Other steps read this sketch where it was drawn.
        ids = [c['id'] for c in curves if not c.get('construction')]
        selected = profile({'sketch': row['sketch'], 'extent': {},
            'profiles': {'type': 'curves', 'loops': [ids]}}, body, objects)
    if start != 0 or face is not None:
        if face is None or not ends_follow(selected, body, tip, face, normal, offset):
            ends_move(selected, start)
        doc.recompute()
    if 'thin' in row:
        selected = ends_wall(row, body, selected, chosen)
    cut = op == 'cut'
    direction = extent.get('direction', 'positive')
    symmetric = direction == 'symmetric'
    two = 'distance2' in extent
    sign = -1 if direction == 'negative' else 1
    end = None
    length = 0
    if 'to' in extent:
        level = (vector(extent['to']) - origin).dot(normal)
        beyond = quantity(extent.get('to_offset', '0 mm'))
        target = level + beyond if level >= start else level - beyond
        if (level - start) * (target - start) <= 0:
            raise RuntimeError('The to offset leaves nothing to extrude: ' + row['name'])
        sign = 1 if target > start else -1
        length = abs(target - start)
        # A face of another body cannot be reached from this one: the level stands for it.
        if marked.get('to_face') and tip:
            end = ends_face(tip.Shape, vector(extent['to']), normal)
    elif not extent.get('through_all'):
        length = quantity(extent['distance'])
        if length < 0:
            sign, length = -sign, -length
        if two and quantity(extent['distance2']) < 0:
            raise RuntimeError('A negative second distance is not supported yet')
    if tip:
        body.Tip = tip
    obj = body.newObject('PartDesign::Pocket' if cut else 'PartDesign::Pad', 'Feature')
    obj.Profile = selected
    if end is not None:
        obj.Type = 'UpToFace'
        obj.UpToFace = (tip, [end])
        obj.Offset = quantity(extent.get('to_offset', '0 mm'))
    elif extent.get('through_all'):
        obj.Type = 'ThroughAll' if cut else 'UpToLast'
    else:
        obj.Type = 'Length'
        obj.Length = length
    obj.SideType = 'Symmetric' if symmetric else ('Two sides' if two else 'One side')
    if two:
        obj.Type2 = 'Length'
        obj.Length2 = quantity(extent['distance2'])
    # A Pad runs along its profile's normal and a Pocket against it. A wall made from a
    # clockwise outline faces the other way than its sketch.
    against = False
    if 'thin' in row:
        against = selected.Shape.Faces[0].normalAt(0, 0).dot(normal) < 0
    obj.Reversed = ((sign < 0) != cut) != against
    taper = quantity(extent.get('taper', '0 deg'))
    second = quantity(extent['taper2']) if 'taper2' in extent else taper
    if taper or (two and second):
        if ends_nested(selected.Shape):
            raise RuntimeError('A taper on a profile with holes is not supported yet')
        obj.TaperAngle = taper
        if two:
            obj.TaperAngle2 = second
    lumps = len(tip.Shape.Solids) if tip else 0
    ends_done(obj, row, body, objects, names, tip)
    # SolidCraft keeps such a piece in the same body, which is not one solid in FreeCAD.
    if 'to' in extent and not cut and lumps and len(obj.Shape.Solids) > lumps:
        raise RuntimeError('An extrude to an object that leaves a separate piece is not supported yet: ' + row['name'])
    return obj

def ends_intersect(row, body, objects, names, tip):
    if tip is None:
        raise RuntimeError('There is nothing to intersect with: ' + row['name'])
    tool = doc.addObject('PartDesign::Body', 'ToolBody')
    tool.Label = row['name'] + ' tool'
    attach(tool)
    source = objects[row['sketch']]
    data = dict(objects[('data', row['sketch'])])
    data.pop('ends', None)
    held = {}
    if row['ends'].get('own_sketch') and str(source.MapMode) == 'Deactivated':
        body.removeObject(source)
        tool.addObject(source)
        held[row['sketch']] = source
        held[('data', row['sketch'])] = data
    else:
        rebuild(data, tool, held, {}, None)
    inner = dict(row, operation='new_body', name=row['name'] + ' extrusion')
    ends_extrude(inner, tool, held, {}, None)
    body.Tip = tip
    obj = body.newObject('PartDesign::Boolean', 'Intersect')
    obj.setObjects([tool])
    obj.Type = 'Common'
    visible(tool, False)
    return ends_done(obj, row, body, objects, names, tip)

def ends_seat(obj, row):
    form = row['hole']
    if form['type'] == 'counterbore':
        obj.HoleCutType = 'Counterbore'
        obj.HoleCutDiameter = quantity(form['cb_diameter'])
        obj.HoleCutDepth = quantity(form['cb_depth'])
    else:
        obj.HoleCutType = 'Countersink'
        obj.HoleCutDiameter = quantity(form['cs_diameter'])
        obj.HoleCutCountersinkAngle = quantity(form['cs_angle'])
    if 'tip_angle' in form:
        obj.DrillPoint = 'Angled'
        obj.DrillPointAngle = quantity(form['tip_angle'])
        if hasattr(obj, 'DrillForDepth'):
            obj.DrillForDepth = False
    doc.recompute()
    if 'Invalid' in obj.State or obj.Shape.isNull() or not obj.Shape.isValid():
        raise RuntimeError('Feature failed: ' + row['name'])

def rebuild(row, body, objects, names, tip):
    marked = row.get('ends')
    if marked is None:
        return plain_rebuild(row, body, objects, names, tip)
    if row['type'] == 'extrude':
        build = ends_intersect if row.get('operation') == 'intersect' else ends_extrude
        return build(row, body, objects, names, tip)
    obj = plain_rebuild(row, body, objects, names, tip)
    if row['type'] == 'hole':
        ends_seat(objects[row['id']], row)
    elif row['type'] == 'sketch':
        made = objects[row['id']]
        key = ('plane', marked['datum']['feature'])
        if key not in objects:
            datum = body.newObject('PartDesign::Plane', 'ConstructionPlane')
            datum.Label = marked['datum']['name']
            datum.MapMode = 'Deactivated'
            datum.Placement = made.Placement
            visible(datum, False)
            objects[key] = datum
        made.AttachmentSupport = [(objects[key], '')]
        made.MapMode = 'ObjectXY'
        doc.recompute()
    return obj

"#;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn sketch(curves: Value) -> Value {
        json!({"id": 1, "name": "S", "type": "sketch",
            "plane": {"type": "origin", "name": "XY"},
            "sketch": {"points": [{"pos": [0, 0]}, {"pos": [4, 0]}, {"pos": [0, 4]}],
                "curves": curves, "constraints": []}})
    }

    fn done(mut row: Value, sketch: Value, solids: &[Value]) -> Result<Value, String> {
        let sketches = HashMap::from([(1, sketch)]);
        let context = Context {
            solids,
            sketches: &sketches,
            bounds: Some([[-20.0, -15.0, 0.0], [20.0, 15.0, 10.0]]),
            shared: &HashSet::new(),
            moved: false,
        };
        finish(&mut row, &context).map(|()| row)
    }

    fn block() -> Value {
        json!({"id": 9, "type": "box", "corner": [-20, -15, 0], "length": "40 mm",
            "width": "30 mm", "height": "10 mm"})
    }

    fn extrude(extent: Value) -> Value {
        json!({"id": 2, "name": "E", "type": "extrude", "sketch": 1, "extent": extent})
    }

    #[test]
    fn a_plain_extrude_is_not_marked() {
        let row = extrude(json!({"distance": "1 mm", "taper": "0 deg"}));
        assert!(done(row, sketch(json!([])), &[])
            .unwrap()
            .get("ends")
            .is_none());
    }

    #[test]
    fn a_named_face_is_found_where_it_is_now() {
        let mut row = extrude(json!({"distance": "1 mm", "from": [1, 2, 4]}));
        row["face_names"] = json!(["F9:+z"]);
        let row = done(row, sketch(json!([])), &[block()]).unwrap();
        assert_eq!(row["extent"]["from"], json!([1.0, 2.0, 10.0]));
        assert_eq!(row["ends"]["from_face"], true);
    }

    #[test]
    fn a_taper_with_a_to_object_is_refused() {
        let row = extrude(json!({"distance": "1 mm", "taper": "5 deg", "to": [0, 0, 4]}));
        assert!(done(row, sketch(json!([])), &[])
            .unwrap_err()
            .contains("taper"));
    }

    #[test]
    fn a_thin_wall_takes_one_closed_outline() {
        let line = |id: &str, a: u64, b: u64| json!({"id": id, "type": "line", "a": a, "b": b});
        let triangle = json!([line("a", 0, 1), line("b", 1, 2), line("c", 2, 0)]);
        let walled = |curves: Value| {
            let mut row = extrude(json!({"distance": "1 mm"}));
            row["thin"] = json!({"curves": curves, "thickness": "1 mm"});
            done(row, sketch(triangle.clone()), &[])
        };
        assert!(walled(json!(["a", "b", "c"])).is_ok());
        assert!(walled(json!(["a", "b"]))
            .unwrap_err()
            .contains("closed outline"));
    }

    #[test]
    fn a_hole_to_the_far_side_goes_through_and_a_nearer_face_gives_its_depth() {
        let on_top = json!({"id": 1, "type": "sketch", "plane": {"type": "offset",
            "base": {"type": "origin", "name": "XY"}, "distance": "10 mm"}});
        let hole = |z: f64| {
            json!({"id": 2, "name": "H", "type": "hole", "direction": [0, 0, -1],
                "points": {"sketch": 1}, "to": [0, 0, z], "hole": {"type": "simple"}})
        };
        let through = done(hole(0.0), on_top.clone(), &[]).unwrap();
        assert!(through.get("depth").is_none() && through.get("to").is_none());
        let blind = done(hole(4.0), on_top, &[]).unwrap();
        assert_eq!(blind["depth"], "6 mm");
    }

    #[test]
    fn construction_planes_are_written_out_where_they_are_used() {
        let rows = vec![
            json!({"id": 1, "name": "Raised", "type": "construction_plane", "plane":
                {"type": "offset", "base": {"type": "origin", "name": "XY"}, "distance": "8 mm"}}),
            json!({"id": 2, "name": "S", "type": "sketch",
                "plane": {"type": "construction", "feature": 1}}),
        ];
        let rows = planes(rows).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["plane"]["type"], "offset");
        assert_eq!(rows[0]["ends"]["datum"]["name"], "Raised");
        let missing = vec![json!({"id": 3, "name": "T", "type": "sketch",
            "plane": {"type": "construction", "feature": 7}})];
        assert!(planes(missing).unwrap_err().contains("construction plane"));
    }
}
