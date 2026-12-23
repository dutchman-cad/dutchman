//! The solved sketches of a bundle, read over the authored ones.
//!
//! `features.json` states each sketch curve as it was last drawn. When a variable, a
//! configuration or an earlier feature drives a dimension, that record keeps the old size,
//! which can even be zero. `sketches.json` states the same curves, under the same ids, as
//! Onshape solved them. Where the two differ the solved record is the design.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use super::{coordinate, id, number, rows, sketch, text, Mapping};

/// How far apart two records of one coordinate may be and still agree: millimeters for a
/// position or a size, radians for an angle.
const AGREE: f64 = 1e-6;
/// Bundle coordinates are meters.
const MM: f64 = 1000.0;

/// A sketch entity whose solved geometry differs from the authored one: its history row id and
/// its solved geometry, in millimeters.
pub(super) type Moved = (String, Value);

/// The solved records of one sketch, by entity id.
type Records<'a> = BTreeMap<&'a str, &'a Value>;

enum Reading {
    /// Both records state the same geometry.
    Agrees,
    /// The solved record is missing, or in a form not read yet, but no stored point of the
    /// curve contradicts the authored one. It states why the report names the entity, or
    /// nothing for a spline whose solved ends are where it was drawn.
    Unproved(Option<&'static str>),
    /// The authored record rewritten with the solved geometry, and that geometry.
    Moved(Value, Value),
}

/// The entities that keep their drawn geometry, by the reason.
type Kept = BTreeMap<&'static str, BTreeSet<String>>;

/// What the solved record of one sketch changes.
#[derive(Default)]
struct Sketch {
    moved: Vec<(usize, Value, Value)>,
    kept: Kept,
}

/// A sketch whose entities keep their drawn geometry, and the note that says so.
pub(super) type Unread = (String, String);

const NOT_STATED: &str = "the solved sketch does not state the entity";
const NOT_READ: &str = "the solved form of the entity is not supported yet";
const NOT_SOLVED: &str = "the solved sketch is missing";

/// Rewrites the sketch entities of a `features.json` response with the geometry its
/// `sketches.json` response solved. A sketch whose solved records cannot be read completely
/// is left as it is, with its reason in `refused` by feature id.
pub(super) fn apply(
    features: &mut Value,
    sketches: &Value,
    refused: &mut BTreeMap<String, String>,
    unread: &mut Vec<Unread>,
) -> Vec<Moved> {
    let mut all = Vec::new();
    let Ok(solved) = rows(sketches, "sketches") else {
        return all;
    };
    let mut stored: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
    for sketch in solved {
        // Older records state only the attachment, which `sketch::frame` reads.
        if let (Ok(native), true) = (
            text(sketch, "featureId"),
            sketch.get("entities").is_some_and(Value::is_array),
        ) {
            stored.entry(native).or_default().push(sketch);
        }
    }
    let Some(features) = features.get_mut("features").and_then(Value::as_array_mut) else {
        return all;
    };
    for feature in features {
        let Ok(native) = text(feature, "featureId").map(str::to_owned) else {
            continue;
        };
        let changes = match stored.get(native.as_str()).map(Vec::as_slice) {
            // A bundle with no solved entities at all states the drawn sketches only.
            None if stored.is_empty() => continue,
            None => Ok(unsolved(feature)),
            Some([solved]) => changes(feature, solved),
            Some(_) => Err("the solved sketch is stored more than once; fetch a new bundle".into()),
        };
        match changes {
            Ok(Sketch { moved, kept }) => {
                note(feature, &native, kept, unread);
                let Some(entities) = feature.get_mut("entities").and_then(Value::as_array_mut)
                else {
                    continue;
                };
                for (index, entity, geometry) in moved {
                    let Some(slot) = entities.get_mut(index) else {
                        continue;
                    };
                    if let Ok(key) = text(&entity, "entityId") {
                        all.push((id("entity", &format!("{native}/{key}")), geometry));
                    }
                    *slot = entity;
                }
            }
            Err(reason) => {
                refused.insert(native, reason);
            }
        }
    }
    all
}

/// Every entity of a sketch that has no solved record of its own.
fn unsolved(feature: &Value) -> Sketch {
    let mut sketch = Sketch::default();
    if feature.get("btType").and_then(Value::as_str) == Some("BTMSketch-151") {
        for entity in rows(feature, "entities").into_iter().flatten() {
            if let Ok(key) = text(entity, "entityId") {
                sketch
                    .kept
                    .entry(NOT_SOLVED)
                    .or_default()
                    .insert(key.to_owned());
            }
        }
    }
    sketch
}

/// Names the entities that keep their drawn geometry. Onshape does not solve a suppressed
/// sketch, so there is nothing to compare there.
fn note(feature: &Value, native: &str, kept: Kept, unread: &mut Vec<Unread>) {
    if super::suppression(feature) == Ok(true) {
        return;
    }
    let subject = text(feature, "name").unwrap_or(native);
    for (reason, ids) in kept {
        let ids = ids.into_iter().collect::<Vec<_>>().join(", ");
        unread.push((
            subject.to_owned(),
            format!(
                "{reason}; kept the geometry of the last manual edit, which can be out of date, \
                 for {ids}. Compare these with the sketch in Onshape"
            ),
        ));
    }
}

/// What `solved` states of the entities of `feature`.
fn changes(feature: &Value, solved: &Value) -> Mapping<Sketch> {
    let Ok(entities) = rows(feature, "entities") else {
        // Not a sketch, or a malformed one, which its mapper names.
        return Ok(Sketch::default());
    };
    let mut records = Records::new();
    for row in rows(solved, "entities")? {
        if let Ok(key) = text(row, "sketchEntityId") {
            if records.insert(key, row).is_some() {
                return Err(format!(
                    "the solved sketch states entity {key} more than once; fetch a new bundle"
                ));
            }
        }
    }
    let mut moved = Vec::new();
    let mut kept = Kept::new();
    let mut unproved = None;
    for (index, entity) in entities.iter().enumerate() {
        // An entity whose authored form is not supported yet keeps its own reason.
        let Ok(key) = text(entity, "entityId") else {
            continue;
        };
        let Ok(authored) = sketch::geometry(entity) else {
            match records.get(key) {
                Some(row) if spline_in_place(entity, row, &records) => {}
                row => {
                    let reason = if row.is_some() { NOT_READ } else { NOT_STATED };
                    kept.entry(reason).or_default().insert(key.to_owned());
                }
            }
            continue;
        };
        match read(key, entity, &authored, &records)? {
            Reading::Agrees => {}
            Reading::Unproved(reason) => {
                unproved.get_or_insert(key);
                if let Some(reason) = reason {
                    kept.entry(reason).or_default().insert(key.to_owned());
                }
            }
            Reading::Moved(entity, geometry) => moved.push((index, entity, geometry)),
        }
    }
    match unproved {
        // Solved and authored curves in one sketch would no longer meet.
        Some(key) if !moved.is_empty() => Err(format!(
            "the solved sketch differs from the drawn one, and the solved form of entity {key} \
             is missing or not supported yet"
        )),
        _ => Ok(Sketch { moved, kept }),
    }
}

fn read(key: &str, entity: &Value, authored: &Value, records: &Records<'_>) -> Mapping<Reading> {
    let Some(row) = records.get(key) else {
        return Ok(Reading::Unproved(Some(NOT_STATED)));
    };
    // A record is read only where it says it solved the form that was drawn.
    if solved_form(entity)
        .is_some_and(|form| row.get("sketchEntityType").and_then(Value::as_str) != Some(form))
    {
        return Err(format!(
            "the solved form of sketch entity {key} is not supported yet: its record does not \
             state that it solved the drawn form"
        ));
    }
    let solved = rewritten(entity, row, records).and_then(|entity| {
        let geometry = sketch::geometry(&entity)?;
        if contradicted(&entity, &geometry, row, records) {
            return Err("its solved curve and solved points disagree".into());
        }
        Ok((entity, geometry))
    });
    match solved {
        Ok((_, geometry)) if same(authored, &geometry) => Ok(Reading::Agrees),
        Ok((entity, geometry)) => Ok(Reading::Moved(entity, geometry)),
        Err(_) if !contradicted(entity, authored, row, records) => Ok(Reading::Unproved(
            (!spline_in_place(entity, row, records)).then_some(NOT_READ),
        )),
        Err(reason) => Err(format!(
            "the solved form of sketch entity {key} is not supported yet: {reason}"
        )),
    }
}

/// Whether `entity` is a spline whose solved record states both its ends where it was drawn.
/// The record states no control points, so this is all that can be compared.
fn spline_in_place(entity: &Value, row: &Value, records: &Records<'_>) -> bool {
    let spline = matches!(
        entity.pointer("/geometry/btType").and_then(Value::as_str),
        Some("BTCurveGeometrySpline-118" | "BTCurveGeometryControlPointSpline-2197")
    ) && text(row, "sketchEntityType").is_ok_and(|form| form.contains("Spline"));
    let Some(controls) = entity
        .pointer("/geometry/controlPoints")
        .and_then(Value::as_array)
        .and_then(|values| values.iter().map(Value::as_f64).collect::<Option<Vec<_>>>())
    else {
        return false;
    };
    let ([x0, y0, ..], [.., x1, y1]) = (controls.as_slice(), controls.as_slice()) else {
        return false;
    };
    let at = |key: &str, x: f64, y: f64| {
        text(row, key)
            .ok()
            .filter(|id| !text(entity, key).is_ok_and(|drawn| drawn != *id))
            .and_then(|id| records.get(id))
            .and_then(|point| vector(point, "position2d").ok())
            .is_some_and(|[u, v]| (u - x).hypot(v - y) * MM <= AGREE)
    };
    spline && at("startPointId", *x0, *y0) && at("endPointId", *x1, *y1)
}

/// The `sketchEntityType` of a solved record of `entity`, for the forms that are read.
fn solved_form(entity: &Value) -> Option<&'static str> {
    let form = entity.get("btType").and_then(Value::as_str);
    if form == Some("BTMSketchPoint-158") {
        return Some("skPoint");
    }
    let whole = form == Some("BTMSketchCurve-4");
    match entity.pointer("/geometry/btType").and_then(Value::as_str)? {
        "BTCurveGeometryLine-117" if !whole => Some("skLineSegment"),
        "BTCurveGeometryCircle-115" if whole => Some("skCircle"),
        "BTCurveGeometryCircle-115" => Some("skArc"),
        _ => None,
    }
}

fn set(row: &mut Value, key: &str, value: Value) -> Mapping<()> {
    row.as_object_mut()
        .ok_or("a sketch entity record is not an object")?
        .insert(key.to_owned(), value);
    Ok(())
}

/// A stored two-component vector.
fn vector(row: &Value, key: &str) -> Mapping<[f64; 2]> {
    let vector = row
        .get(key)
        .filter(|vector| vector.is_object())
        .ok_or_else(|| format!("{key} is missing"))?;
    Ok([coordinate(vector, "x")?, coordinate(vector, "y")?])
}

/// The authored `entity` with the geometry `row` states, still in the authored form.
fn rewritten(entity: &Value, row: &Value, records: &Records<'_>) -> Mapping<Value> {
    let mut entity = entity.clone();
    if entity.get("btType").and_then(Value::as_str) == Some("BTMSketchPoint-158") {
        let [x, y] = vector(row, "position2d")?;
        set(&mut entity, "x", json!(x))?;
        set(&mut entity, "y", json!(y))?;
        return Ok(entity);
    }
    let whole = entity.get("btType").and_then(Value::as_str) == Some("BTMSketchCurve-4");
    let solved = row.get("geometry").ok_or("it has no solved geometry")?;
    let mut geometry = entity
        .get("geometry")
        .cloned()
        .ok_or("it has no authored geometry")?;
    match text(&geometry, "btType")? {
        "BTCurveGeometryLine-117" if !whole => {
            let [x, y] = vector(solved, "position2d")?;
            let [dx, dy] = vector(solved, "direction2d")?;
            for (key, value) in [("pntX", x), ("pntY", y), ("dirX", dx), ("dirY", dy)] {
                set(&mut geometry, key, json!(value))?;
            }
            for (key, stored) in [
                ("startParam", "startParameter"),
                ("endParam", "endParameter"),
            ] {
                let value = coordinate(row, stored)?;
                set(&mut entity, key, json!(value))?;
            }
        }
        "BTCurveGeometryCircle-115" => {
            let center = vector(solved, "center2d")?;
            let radius = number(solved, "radius")?;
            let clockwise = super::boolean_field(solved, "clockWise")?;
            let [x, y] = center;
            for (key, value) in [("xCenter", x), ("yCenter", y), ("radius", radius)] {
                set(&mut geometry, key, json!(value))?;
            }
            set(&mut geometry, "clockwise", json!(clockwise))?;
            if !whole {
                let [start, end] = arc(&entity, row, records, center, clockwise)?;
                // Parameters measured from the sketch's x axis, along the arc's direction.
                set(&mut geometry, "xDir", json!(1.0))?;
                set(&mut geometry, "yDir", json!(0.0))?;
                set(&mut entity, "startParam", json!(start))?;
                set(&mut entity, "endParam", json!(end))?;
            }
        }
        _ => return Err("this curve form is not read from the solved sketch".into()),
    }
    set(&mut entity, "geometry", geometry)?;
    Ok(entity)
}

/// The start and end of a solved arc, as angles from the x axis along its direction. The solved
/// record measures its parameters from an axis it does not state, so the angles come from the
/// arc's solved end points; the parameters prove the sweep between them.
fn arc(
    entity: &Value,
    row: &Value,
    records: &Records<'_>,
    [cx, cy]: [f64; 2],
    clockwise: bool,
) -> Mapping<[f64; 2]> {
    let turn = std::f64::consts::TAU;
    let sign = if clockwise { -1.0 } else { 1.0 };
    let angle = |key: &str| -> Mapping<f64> {
        let point = records
            .get(text(entity, key)?)
            .ok_or("a solved arc end is missing")?;
        let [x, y] = vector(point, "position2d")?;
        Ok(sign * (y - cy).atan2(x - cx))
    };
    let start = angle("startPointId")?;
    let between = (angle("endPointId")? - start).rem_euclid(turn);
    let sweep = (number(row, "endParameter")? - number(row, "startParameter")?).abs();
    let off = (between - sweep).abs();
    if off.min((turn - off).abs()) > AGREE {
        return Err("its solved ends and solved sweep disagree".into());
    }
    Ok([start, start + sweep])
}

/// Whether a solved point, or a solved ellipse radius, is away from where `geometry` has it.
fn contradicted(entity: &Value, geometry: &Value, row: &Value, records: &Records<'_>) -> bool {
    let at = |point: Option<&Value>| Some([number(point?, "u").ok()?, number(point?, "v").ok()?]);
    let clockwise = entity
        .pointer("/geometry/clockwise")
        .and_then(Value::as_bool)
        == Some(true);
    let [start, end] = match geometry.get("kind").and_then(Value::as_str) {
        Some("line") => [at(geometry.get("start")), at(geometry.get("end"))],
        Some("arc") => {
            let [a, b] = [
                arc_end(geometry, "start_angle"),
                arc_end(geometry, "end_angle"),
            ];
            // A clockwise arc is stated from Onshape's end point to its start point.
            if clockwise {
                [b, a]
            } else {
                [a, b]
            }
        }
        Some("nurbs") => {
            let poles = geometry
                .pointer("/curve/poles/points")
                .and_then(Value::as_array);
            [
                at(poles.and_then(|poles| poles.first())),
                at(poles.and_then(|poles| poles.last())),
            ]
        }
        _ => [None, None],
    };
    let points = [
        ("startPointId", start),
        ("endPointId", end),
        ("centerId", at(geometry.get("center"))),
    ];
    let away = points.into_iter().any(|(key, stated)| {
        let solved = text(entity, key)
            .ok()
            .and_then(|key| records.get(key))
            .and_then(|point| vector(point, "position2d").ok());
        matches!((stated, solved), (Some([u, v]), Some([x, y]))
            if (u - x * MM).abs() > AGREE || (v - y * MM).abs() > AGREE)
    });
    let resized = [("major_radius", "radius"), ("minor_radius", "minorRadius")]
        .into_iter()
        .any(|(key, stored)| {
            matches!(
                (number(geometry, key), row.get("geometry").map(|g| number(g, stored))),
                (Ok(a), Some(Ok(b))) if (a - b * MM).abs() > AGREE
            )
        });
    away || resized
}

/// Where the arc `geometry` is at its angle `key`.
fn arc_end(geometry: &Value, key: &str) -> Option<[f64; 2]> {
    let angle = number(geometry, key).ok()?;
    let radius = number(geometry, "radius").ok()?;
    let center = geometry.get("center")?;
    Some([
        number(center, "u").ok()? + radius * angle.cos(),
        number(center, "v").ok()? + radius * angle.sin(),
    ])
}

/// Whether two geometry rows state the same curve.
fn same(a: &Value, b: &Value) -> bool {
    let kind = |row: &Value| row.get("kind").and_then(Value::as_str) == Some("arc");
    if kind(a) && kind(b) {
        // The same arc can be stated a whole turn away.
        let facts = |row: &Value| {
            Some(json!([
                row.get("center"),
                row.get("radius"),
                arc_end(row, "start_angle")?,
                arc_end(row, "end_angle")?,
                number(row, "end_angle").ok()? - number(row, "start_angle").ok()?,
            ]))
        };
        return matches!((facts(a), facts(b)), (Some(a), Some(b)) if close(&a, &b));
    }
    close(a, b)
}

fn close(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a
            .as_f64()
            .zip(b.as_f64())
            .is_some_and(|(a, b)| (a - b).abs() <= AGREE),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| close(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, a)| b.get(key).is_some_and(|b| close(a, b)))
        }
        _ => a == b,
    }
}

// Test helpers outside `#[test]` functions are not covered by clippy.toml's test allowances.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn at(x: f64, y: f64) -> Value {
        json!({"btType": "BTVector2d-1812", "x": x, "y": y})
    }

    fn point(key: &str, x: f64, y: f64) -> Value {
        json!({"jsonType": "BTSketchPointInfo", "sketchEntityType": "skPoint",
            "sketchEntityId": key, "position2d": at(x, y)})
    }

    fn circle(key: &str, radius: f64) -> Value {
        json!({"btType": "BTMSketchCurve-4", "entityId": key, "centerId": format!("{key}.center"),
            "geometry": {"btType": "BTCurveGeometryCircle-115", "radius": radius,
                "clockwise": false, "xDir": 1.0, "yDir": 0.0, "xCenter": 0.0, "yCenter": 0.02}})
    }

    fn solved_circle(key: &str, y: f64, radius: f64) -> Value {
        json!({"jsonType": "BTSketchCurveInfo", "sketchEntityType": "skCircle",
            "sketchEntityId": key,
            "geometry": {"clockWise": false, "center2d": at(0.0, y), "radius": radius}})
    }

    fn features(entities: &[Value]) -> Value {
        json!({"features": [{"btType": "BTMSketch-151", "featureId": "drawn",
            "entities": entities}]})
    }

    fn solve(entities: &[Value], solved: &[Value]) -> (Vec<Value>, Vec<Moved>, Option<String>) {
        let mut response = features(entities);
        let mut refused = BTreeMap::new();
        let moved = apply(
            &mut response,
            &json!({"sketches": [{"featureId": "drawn", "entities": solved}]}),
            &mut refused,
            &mut Vec::new(),
        );
        let entities = response["features"][0]["entities"]
            .as_array()
            .unwrap()
            .clone();
        (entities, moved, refused.remove("drawn"))
    }

    fn assert_at(point: &Value, [u, v]: [f64; 2]) {
        for (key, expected) in [("u", u), ("v", v)] {
            let found = point[key].as_f64().unwrap();
            assert!((found - expected).abs() < 1e-9, "{key}: {found} {expected}");
        }
    }

    #[test]
    fn a_circle_drawn_without_a_radius_takes_its_solved_size_and_place() {
        let (entities, moved, refused) = solve(
            &[circle("hole", 0.0)],
            &[
                solved_circle("hole", 0.03, 0.004),
                point("hole.center", 0.0, 0.03),
            ],
        );
        assert_eq!(refused, None);
        assert_eq!(moved.len(), 1);
        assert_eq!(moved[0].0, "onshape:model:entity#drawn/hole");
        let geometry = sketch::geometry(&entities[0]).unwrap();
        assert_eq!(geometry["kind"], "circle");
        assert!((geometry["radius"].as_f64().unwrap() - 4.0).abs() < 1e-9);
        assert_at(&geometry["center"], [0.0, 30.0]);
    }

    #[test]
    fn records_that_agree_leave_the_authored_sketch_untouched() {
        let drawn = [circle("hole", 0.004)];
        for solved in [
            vec![
                solved_circle("hole", 0.02, 0.004),
                point("hole.center", 0.0, 0.02),
            ],
            // Nothing solved about the curve, and nothing against it.
            vec![point("other", 0.0, 0.0)],
        ] {
            let (entities, moved, refused) = solve(&drawn, &solved);
            assert_eq!(entities, drawn);
            assert!(moved.is_empty());
            assert_eq!(refused, None);
        }
    }

    #[test]
    fn solved_lines_and_points_replace_the_drawn_ones() {
        let line = json!({"btType": "BTMSketchCurveSegment-155", "entityId": "side",
            "startPointId": "side.start", "endPointId": "side.end",
            "startParam": 0.0, "endParam": 0.01,
            "geometry": {"btType": "BTCurveGeometryLine-117", "pntX": 0.0, "pntY": 0.0,
                "dirX": 1.0, "dirY": 0.0}});
        let mark = json!({"btType": "BTMSketchPoint-158", "entityId": "mark", "x": 0.0, "y": 0.0});
        let (entities, moved, refused) = solve(
            &[line, mark],
            &[
                json!({"jsonType": "BTSketchCurveSegmentInfo", "sketchEntityType": "skLineSegment",
                    "sketchEntityId": "side",
                    "startParameter": -0.002, "endParameter": 0.003,
                    "geometry": {"position2d": at(0.01, 0.005), "direction2d": at(0.0, 1.0)}}),
                point("side.start", 0.01, 0.003),
                point("side.end", 0.01, 0.008),
                point("mark", 0.007, -0.001),
            ],
        );
        assert_eq!(refused, None);
        assert_eq!(moved.len(), 2);
        let side = sketch::geometry(&entities[0]).unwrap();
        assert_at(&side["start"], [10.0, 3.0]);
        assert_at(&side["end"], [10.0, 8.0]);
        let mark = sketch::geometry(&entities[1]).unwrap();
        assert_at(&mark["position"], [7.0, -1.0]);
    }

    /// A quarter circle of radius 5 mm about (1, 2) mm, drawn at half the size.
    fn quarter(clockwise: bool, sweep: f64) -> (Vec<Value>, Vec<Moved>, Option<String>) {
        let drawn = json!({"btType": "BTMSketchCurveSegment-155", "entityId": "bend",
            "startPointId": "bend.start", "endPointId": "bend.end", "centerId": "bend.center",
            "startParam": 0.0, "endParam": std::f64::consts::FRAC_PI_2,
            "geometry": {"btType": "BTCurveGeometryCircle-115", "radius": 0.0025,
                "clockwise": clockwise, "xDir": 1.0, "yDir": 0.0, "xCenter": 0.001,
                "yCenter": 0.002}});
        let end = if clockwise { -0.003 } else { 0.007 };
        solve(
            &[drawn],
            &[
                json!({"jsonType": "BTSketchCurveSegmentInfo", "sketchEntityType": "skArc",
                    "sketchEntityId": "bend",
                    "startParameter": 1.0, "endParameter": 1.0 + sweep,
                    "geometry": {"clockWise": clockwise, "center2d": at(0.001, 0.002),
                        "radius": 0.005}}),
                point("bend.start", 0.006, 0.002),
                point("bend.end", 0.001, end),
                point("bend.center", 0.001, 0.002),
            ],
        )
    }

    #[test]
    fn solved_arcs_keep_their_direction_and_their_ends() {
        for clockwise in [false, true] {
            let (entities, moved, refused) = quarter(clockwise, std::f64::consts::FRAC_PI_2);
            assert_eq!(refused, None, "clockwise={clockwise}");
            assert_eq!(moved.len(), 1);
            let arc = sketch::geometry(&entities[0]).unwrap();
            assert!((arc["radius"].as_f64().unwrap() - 5.0).abs() < 1e-9);
            let from = arc["start_angle"].as_f64().unwrap();
            let to = arc["end_angle"].as_f64().unwrap();
            assert!((to - from - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
            // Stated counterclockwise, a clockwise quarter runs from its end up to its start.
            let expected = if clockwise {
                [[1.0, -3.0], [6.0, 2.0]]
            } else {
                [[6.0, 2.0], [1.0, 7.0]]
            };
            for (key, [u, v]) in ["start_angle", "end_angle"].into_iter().zip(expected) {
                let [x, y] = arc_end(&arc, key).unwrap();
                assert!(
                    (x - u).abs() < 1e-9 && (y - v).abs() < 1e-9,
                    "{key}: {x} {y}"
                );
            }
        }
    }

    #[test]
    fn a_solved_arc_whose_sweep_contradicts_its_ends_refuses_the_sketch() {
        let (_, moved, refused) = quarter(false, 1.0);
        assert!(moved.is_empty());
        let reason = refused.unwrap();
        assert!(
            reason.contains("bend") && reason.contains("sweep"),
            "{reason}"
        );
    }

    #[test]
    fn a_partly_readable_solved_sketch_is_refused_not_mixed() {
        let oval = json!({"btType": "BTMSketchCurve-4", "entityId": "oval",
            "geometry": {"btType": "BTCurveGeometryEllipse-1189", "radius": 0.01,
                "minorRadius": 0.005, "xDir": 1.0, "yDir": 0.0}});
        // Alone, or beside a circle that did not move, the authored oval stays.
        let (_, _, refused) = solve(
            &[oval.clone(), circle("hole", 0.004)],
            &[solved_circle("hole", 0.02, 0.004)],
        );
        assert_eq!(refused, None);
        let (entities, moved, refused) = solve(
            &[oval.clone(), circle("hole", 0.0)],
            &[solved_circle("hole", 0.02, 0.004)],
        );
        assert!(moved.is_empty());
        assert_eq!(entities, [oval, circle("hole", 0.0)]);
        assert!(refused.unwrap().contains("oval"));
    }

    #[test]
    fn a_sketch_solved_twice_is_refused() {
        let row = json!({"featureId": "drawn", "entities": [solved_circle("hole", 0.02, 0.004)]});
        let mut refused = BTreeMap::new();
        let moved = apply(
            &mut features(&[circle("hole", 0.0)]),
            &json!({"sketches": [row, row]}),
            &mut refused,
            &mut Vec::new(),
        );
        assert!(moved.is_empty());
        assert!(refused["drawn"].contains("more than once"));
    }

    #[test]
    fn a_solved_record_that_states_no_form_is_not_read() {
        let untyped = json!({"sketchEntityId": "hole",
            "geometry": {"clockWise": false, "center2d": at(0.0, 0.02), "radius": 0.004}});
        let (entities, moved, refused) = solve(
            &[circle("hole", 0.003)],
            &[untyped, point("hole.center", 0.0, 0.02)],
        );
        assert!(moved.is_empty());
        assert_eq!(entities, [circle("hole", 0.003)]);
        assert!(refused.unwrap().contains("drawn form"));
    }

    #[test]
    fn a_spline_that_cannot_be_read_is_named_unless_its_ends_are_in_place() {
        let spline = json!({"btType": "BTMSketchCurveSegment-155", "entityId": "wave",
            "startPointId": "wave.start", "endPointId": "wave.end",
            "startParam": 0.0, "endParam": 1.0,
            "geometry": {"btType": "BTCurveGeometrySpline-118",
                "controlPoints": [0.0, 0.0, 0.001, 0.002, 0.003, 0.0]}});
        for (end, suppressed, named) in [
            (0.003, false, false),
            (0.004, false, true),
            (0.004, true, false),
        ] {
            let mut response = features(std::slice::from_ref(&spline));
            response["features"][0]["suppressed"] = json!(suppressed);
            let row = json!({"sketchEntityId": "wave", "sketchEntityType": "skFitSpline",
                "startPointId": "wave.start", "endPointId": "wave.end"});
            let solved = [
                row,
                point("wave.start", 0.0, 0.0),
                point("wave.end", end, 0.0),
            ];
            let mut unread = Vec::new();
            apply(
                &mut response,
                &json!({"sketches": [{"featureId": "drawn", "entities": solved}]}),
                &mut BTreeMap::new(),
                &mut unread,
            );
            assert_eq!(
                unread.iter().any(|(_, detail)| detail.contains("wave")),
                named,
                "{end} {suppressed}: {unread:?}"
            );
        }
    }
}
