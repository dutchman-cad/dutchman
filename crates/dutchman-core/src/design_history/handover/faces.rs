//! Steps that act on faces: move, offset, delete, replace, and split.
//!
//! Except for a split, they are read from the design and not from the projected row. The row
//! refuses a step as soon as one face is not on the stored shape, where here that one pick says
//! what is known about it.

use serde_json::{json, Map, Value};

use super::super::json::{at_input, kind, literal, payload, rows, state_input_after, text};
use super::super::{extent, ops};
use super::geometry::{self, field3};
use super::{bodies, loft, picks, repeat, spatial, Source};

/// The most faces, sets, or motions one step is read with.
const LIMIT: usize = 10_000;

/// Refuses a step read from the design for what refuses its row apart from its own operands.
pub(super) fn admitted(source: &Source<'_>, id: &str) -> Result<(), String> {
    let feature = source.plan.features.get(id).ok_or("it is not stated")?;
    super::super::suppressed(feature)?;
    let refusal = source.plan.order.refusals.get(id).cloned();
    match refusal.or_else(|| super::super::unsupported_envelope(feature)) {
        Some(reason) => Err(reason),
        None => Ok(()),
    }
}

/// [`admitted`], and refuses a step whose feature the reader marks as incomplete as well: an
/// operand that is missing there is unread, and not one the source leaves out.
pub(super) fn whole(source: &Source<'_>, id: &str) -> Result<(), String> {
    admitted(source, id)?;
    let incomplete = source
        .plan
        .features
        .get(id)
        .is_some_and(|feature| feature.get("unstated").is_some_and(ops::stated));
    if incomplete {
        return Err("the file states more about this step than is read".to_owned());
    }
    Ok(())
}

/// Refuses settings whose meaning isn't established: any of them can change the result.
pub(super) fn all_read(value: &Value) -> Result<(), String> {
    match value.get("native_options").and_then(Value::as_object) {
        Some(options) if !options.is_empty() => {
            let names: Vec<&str> = options.keys().take(8).map(String::as_str).collect();
            Err(format!(
                "it has settings that are not read: {}",
                names.join(", ")
            ))
        }
        _ => Ok(()),
    }
}

/// A move, an offset, a removal, or a replacement of faces.
pub(super) fn step(source: &Source<'_>, id: &str, raw: &Value) -> Result<Value, String> {
    admitted(source, id)?;
    let value = payload(raw);
    all_read(value)?;
    let known = |keys: &[&str]| {
        let keys: Vec<&str> = keys
            .iter()
            .copied()
            .chain(["native_options", "source_settings"])
            .collect();
        ops::refuse_stated(value, &keys, &[])
    };
    let faces = |key: &str, what: &str| picked(source, id, value.get(key), what);
    let mut out = match kind(raw) {
        Some("move_faces") => {
            known(&["faces", "transformation"])?;
            json!({"kind": "move_faces", "faces": faces("faces", "the faces it moves")?,
                "motions": motions(source, value.get("transformation"))?})
        }
        Some("offset") => {
            known(&["sets", "result"])?;
            if value.get("result").and_then(kind) != Some("move") {
                return Err(
                    "it makes a new body from offset faces, which dutchman.history/1 has no description for yet"
                        .to_owned(),
                );
            }
            let sets = value
                .get("sets")
                .and_then(Value::as_array)
                .filter(|sets| !sets.is_empty() && sets.len() <= LIMIT)
                .ok_or("the faces it offsets are not stated")?
                .iter()
                .map(|set| {
                    ops::refuse_stated(set, &["faces", "distance"], &[])?;
                    Ok(json!({
                        "faces": picked(source, id, set.get("faces"), "the faces it offsets")?,
                        "distance": source.stated(set.get("distance"), "mm")
                            .map_err(|why| format!("its offset distance: {why}"))?}))
                })
                .collect::<Result<Vec<_>, String>>()?;
            json!({"kind": "offset_faces", "sets": sets})
        }
        Some("delete_faces") => {
            known(&["faces", "heal"])?;
            json!({"kind": "delete_faces", "faces": faces("faces", "the faces it deletes")?,
                "gap": gap(value.get("heal"))?})
        }
        Some("replace_faces") => {
            known(&["faces", "replacement"])?;
            json!({"kind": "replace_faces", "faces": faces("faces", "the faces it replaces")?,
                "replacement": faces("replacement", "the faces it puts in their place")?})
        }
        _ => return Err("what it does to its faces is not known".to_owned()),
    };
    if let (Some(names), Some(fields)) = (loft::source_options(value), out.as_object_mut()) {
        fields.insert("source_options".into(), json!(names));
    }
    Ok(out)
}

/// What closes the gap that deleted faces leave.
fn gap(heal: Option<&Value>) -> Result<Value, String> {
    let Some(heal) = heal.filter(|heal| !heal.is_null()) else {
        return Ok(json!({"kind": "not_stated"}));
    };
    Ok(match kind(heal) {
        Some("open") => json!({"kind": "left_open"}),
        Some("extend") => json!({"kind": "neighbors_extended"}),
        Some("fill") => {
            let tangent = match payload(heal).get("tangent").filter(|v| !v.is_null()) {
                None => None,
                Some(tangent) => Some(
                    literal(tangent)
                        .and_then(Value::as_bool)
                        .ok_or("whether its new face is tangent is bound to a parameter")?,
                ),
            };
            json!({"kind": "new_face", "tangent": tangent})
        }
        _ => return Err("how it closes the gap is not known".to_owned()),
    })
}

/// The value of a construction, when it is the same in every configuration.
pub(super) fn resolved<'a>(
    construction: Option<&'a Value>,
    what: &str,
) -> Result<&'a Value, String> {
    let construction = construction
        .filter(|v| !v.is_null())
        .ok_or_else(|| format!("{what} is not stated"))?;
    if construction.get("resolved_in").is_some_and(ops::stated) {
        return Err(format!(
            "{what} differs between configurations, which dutchman.history/1 has no description for yet"
        ));
    }
    construction
        .get("resolved")
        .filter(|v| !v.is_null())
        .ok_or_else(|| format!("{what} is not resolved"))
}

/// The motions of a transformation, in order. Its composed matrix is only a cache of them.
pub(super) fn motions(source: &Source<'_>, stated: Option<&Value>) -> Result<Vec<Value>, String> {
    let stated = stated.ok_or("its motion is not stated")?;
    ops::refuse_stated(stated, &["steps", "resolved"], &[])?;
    // A stored result has to be what the motions give, or one of the two is misread.
    if stated.get("resolved").is_some_and(|value| !value.is_null()) {
        super::super::body::motion(stated)?;
    }
    let steps = stated
        .get("steps")
        .and_then(Value::as_array)
        .filter(|steps| !steps.is_empty() && steps.len() <= LIMIT)
        .ok_or("its motion is not stated")?;
    let mut out = Vec::with_capacity(steps.len());
    for step in steps {
        let value = payload(step);
        match kind(step) {
            Some("translate") => {
                let direction = super::super::json::vector(resolved(
                    value.get("direction"),
                    "the direction it moves in",
                )?)
                .and_then(repeat::unit)
                .ok_or("the direction it moves in is not usable")?;
                out.push(json!({"kind": "translate", "direction": direction,
                    "distance": source.stated(value.get("distance"), "mm")
                        .map_err(|why| format!("how far it moves: {why}"))?}));
            }
            Some("components") => {
                let frame = resolved(value.get("frame"), "the frame it moves along")?;
                let deltas = value.get("delta").and_then(Value::as_array);
                let Some([x, y, z]) = deltas.map(Vec::as_slice) else {
                    return Err("how far it moves is not stated".to_owned());
                };
                for (key, delta) in [("x_axis", x), ("y_axis", y), ("z_axis", z)] {
                    let direction = field3(frame, key)
                        .and_then(repeat::unit)
                        .ok_or("the frame it moves along is not usable")?;
                    if delta.is_null() {
                        return Err(
                            "how far it moves along one axis of its frame is not stated".to_owned()
                        );
                    }
                    out.push(json!({"kind": "translate", "direction": direction,
                        "distance": source.stated(Some(delta), "mm")
                            .map_err(|why| format!("how far it moves: {why}"))?}));
                }
            }
            Some("point_to_point") => {
                let point = |key: &str| {
                    super::super::json::vector(resolved(value.get(key), "a point it moves by")?)
                        .ok_or_else(|| "a point it moves by is not usable".to_owned())
                };
                let by = geometry::along(point("to")?, point("from")?, -1.0);
                let distance = geometry::dot(by, by).sqrt();
                let direction = repeat::unit(by).ok_or("the two points it moves by are one")?;
                out.push(json!({"kind": "translate", "direction": direction,
                    "distance": source.dimension(distance, "mm", None)}));
            }
            Some("rotate") => {
                let axis = resolved(value.get("axis"), "the axis it turns about")?;
                let (Some(through), Some(direction)) = (
                    field3(axis, "origin"),
                    field3(axis, "direction").and_then(repeat::unit),
                ) else {
                    return Err("the axis it turns about is not usable".to_owned());
                };
                out.push(json!({"kind": "rotate",
                    "axis": {"through": through, "direction": direction},
                    "angle": source.stated(value.get("angle"), "rad")
                        .map_err(|why| format!("how far it turns: {why}"))?}));
            }
            _ => {
                return Err(
                    "its motion is not made of shifts and turns, which is all that dutchman.history/1 describes yet"
                        .to_owned(),
                )
            }
        }
    }
    Ok(out)
}

/// A split of faces. `row` is the projected split, which has refused a stated choice of pieces
/// and every method but the plain intersection.
pub(super) fn split(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    let mode = payload(raw).get("mode").unwrap_or(&Value::Null);
    let extended = row
        .pointer("/method/extend")
        .and_then(Value::as_bool)
        .ok_or("whether its tool is extended is not stated")?;
    let tool = row
        .get("tool")
        .ok_or("its splitting tool is not resolved")?;
    let value = payload(tool);
    let stated = mode.pointer("/tools/tools");
    let tool = match kind(tool) {
        Some("plane") => {
            let step = text(value, "plane").ok_or("its splitting plane is not resolved")?;
            json!({"kind": "plane", "step": step})
        }
        Some("body") => {
            let named = bodies::bodies(source, id, stated);
            if text(&named, "stated") != Some("listed") {
                return Err("which bodies it splits with is not known".to_owned());
            }
            json!({"kind": "bodies", "bodies": named})
        }
        Some("faces") => json!({"kind": "faces",
            "faces": picked(source, id, stated, "the faces it splits with")?}),
        Some("path") => {
            let of = payload(value);
            match kind(value) {
                Some("sketch") => {
                    let sketch = of.as_str().ok_or("its splitting sketch is not resolved")?;
                    spatial::refuse(source, Some(sketch), "a splitting tool")?;
                    json!({"kind": "sketch", "sketch": sketch})
                }
                Some("sketch_curves") => {
                    let sketch =
                        text(of, "sketch").ok_or("its splitting sketch is not resolved")?;
                    spatial::refuse(source, Some(sketch), "a splitting tool")?;
                    // The row names the sketch of the first curve only.
                    let elsewhere = rows(of, "curves").filter_map(Value::as_str).any(|curve| {
                        source
                            .curves
                            .get(curve)
                            .is_some_and(|curve| text(curve, "sketch") != Some(sketch))
                    });
                    if elsewhere {
                        return Err(
                            "its splitting curves lie in more than one sketch, which is not described yet"
                                .to_owned(),
                        );
                    }
                    json!({"kind": "curves", "sketch": sketch, "curves": of.get("curves")})
                }
                _ => return Err("the curves it splits with are not resolved".to_owned()),
            }
        }
        _ => {
            return Err(
                "its splitting tool has no description in dutchman.history/1 yet".to_owned(),
            )
        }
    };
    Ok(json!({"kind": "split_faces",
        "faces": picked(source, id, mode.get("targets"), "the faces it splits")?,
        "tool": tool, "tool_extended": extended}))
}

/// The faces a selection of the design picks, each with how it is known. A step can't be rebuilt
/// when nothing is known about any of them, so that is refused with the first reason.
pub(super) fn picked(
    source: &Source<'_>,
    id: &str,
    selection: Option<&Value>,
    what: &str,
) -> Result<Vec<Value>, String> {
    let selection = selection.ok_or_else(|| format!("{what} are not stated"))?;
    let value = selection.pointer("/picks/value");
    let listed = match selection.pointer("/picks/kind").and_then(Value::as_str) {
        Some("named") => value,
        Some("rule") => value.and_then(|rule| rule.get("resolved")),
        _ => None,
    }
    .and_then(Value::as_array)
    .filter(|picks| !picks.is_empty() && picks.len() <= LIMIT)
    .ok_or_else(|| format!("{what} are not listed"))?;
    let state = input_state(source, id, selection.get("at"));
    let mut faces: Vec<Value> = Vec::new();
    for pick in listed {
        // Another pick of the same selection already names this face.
        if pick.pointer("/resolution/kind").and_then(Value::as_str) == Some("alias") {
            continue;
        }
        let face = match state {
            None => Err("the file stores no shape from before this step"),
            Some(state) => stored(source, id, state, pick)
                .ok_or("it is not found on the shape the file stores from before this step"),
        }
        .unwrap_or_else(|reason| described(pick, reason));
        // Two picks can name one face. Faces that aren't known stay apart: they may differ.
        let again = text(&face, "known") == Some("stored") && faces.contains(&face);
        if !again {
            faces.push(face);
        }
    }
    if faces.iter().all(|face| text(face, "known") == Some("no")) {
        let reason = faces
            .first()
            .and_then(|face| text(face, "reason"))
            .unwrap_or("none is named");
        return Err(format!("{what} are not known: {reason}"));
    }
    Ok(faces)
}

/// The one stored shape the picks anchored at `at` belong to.
fn input_state<'a>(source: &Source<'a>, id: &str, at: Option<&Value>) -> Option<&'a Value> {
    let at = at?;
    let plan = source.plan;
    let mut states = plan.input_topologies.iter().filter(|state| {
        text(state, "input_of") == Some(id)
            && match state.get("selection_at") {
                Some(pinned) => pinned == at,
                None => at_input(at, state_input_after(state)),
            }
    });
    states.next().filter(|_| states.next().is_none())
}

/// The face of the stored shape a pick names, by its identity or by a surface only one face has.
fn stored(source: &Source<'_>, id: &str, state: &Value, pick: &Value) -> Option<Value> {
    let one = json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": [pick]}});
    let state = source.plan.whole(state);
    let row = extent::input_faces(&one, id, std::slice::from_ref(state.as_ref())).ok()?;
    let mut faces = picks::of_row(source, id, &row, "face");
    faces
        .pop()
        .filter(|face| text(face, "known") == Some("stored"))
}

/// What a pick says about its face itself: the surface the face lies on, and a point.
fn described(pick: &Value, reason: &str) -> Value {
    let mut out = Map::new();
    out.insert("of".into(), json!("face"));
    out.insert("known".into(), json!("no"));
    out.insert("reason".into(), json!(reason));
    if let Some([face]) = pick
        .get("resolved")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
    {
        if let (Some("face"), Some(id)) = (kind(face), payload(face).as_str()) {
            out.insert("id".into(), json!(id));
        }
    }
    let witness = pick.get("witness").unwrap_or(&Value::Null);
    let mut face = Map::new();
    if let Some(surface) = witness.get("surface").filter(|v| v.is_object()) {
        let mut surface = geometry::surface(surface, false);
        if text(&surface, "kind") != Some("unread") {
            // The pick doesn't say on which side of the surface the body is.
            if let Some(fields) = surface.as_object_mut() {
                fields.remove("material");
            }
            face.insert("lies_on".into(), surface);
        }
    }
    if let Some(point) = field3(witness, "point") {
        face.insert("point".into(), json!(point));
    }
    if !face.is_empty() {
        out.insert("known".into(), json!("described"));
        out.insert("face".into(), Value::Object(face));
    }
    Value::Object(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::super::super::Plan;
    use super::*;
    use std::collections::BTreeMap;

    const STEP: &str = "step";

    fn xyz(x: f64, y: f64, z: f64) -> Value {
        json!({"x": x, "y": y, "z": z})
    }

    fn top() -> Value {
        json!({"kind": "plane", "origin": xyz(0.0, 0.0, 5.0), "normal": xyz(0.0, 0.0, 1.0),
            "u_axis": xyz(1.0, 0.0, 0.0)})
    }

    /// A step with a stored shape of the faces `f1`, a plane at z = 5, and `f2`, a cylinder.
    fn plan(operation: &Value) -> Plan<'static> {
        let mut plan = super::super::bare_plan();
        plan.features.insert(
            STEP.to_owned(),
            Box::leak(Box::new(
                json!({"id": STEP, "definition": {"operation": operation}}),
            )),
        );
        let cylinder = json!({"kind": "cylinder", "origin": xyz(0.0, 0.0, 0.0),
            "axis": xyz(0.0, 0.0, 1.0), "radius": 2.0});
        plan.input_topologies
            .push(json!({"id": "state", "input_of": STEP, "bodies": ["b"],
            "faces": ["f1", "f2"], "edges": [], "edge_geometry": [],
            "face_owners": [{"face": "f1", "body": "b"}, {"face": "f2", "body": "b"}],
            "face_geometry": [{"face": "f1", "surface": top(), "reversed": false},
                {"face": "f2", "surface": cylinder, "reversed": true}]}));
        plan
    }

    fn with_source<T>(plan: &Plan, run: impl FnOnce(&Source<'_>) -> T) -> T {
        let design = json!({});
        let values = BTreeMap::new();
        let unmoved = |_: &str, _: &str| true;
        let source = Source {
            space: super::super::Space::default(),
            design: &design,
            plan,
            unmoved: &unmoved,
            sketches: BTreeMap::new(),
            curves: BTreeMap::new(),
            values: &values,
        };
        run(&source)
    }

    fn described_step(operation: &Value) -> Result<Value, String> {
        with_source(&plan(operation), |source| step(source, STEP, operation))
    }

    fn lit(value: f64) -> Value {
        json!({"kind": "literal", "value": value})
    }

    fn pick(face: &str) -> Value {
        json!({"target": {"kind": "feature_result", "value": "earlier"},
            "resolved": [{"kind": "face", "value": face}]})
    }

    fn selection(picks: Vec<Value>) -> Value {
        json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": picks}})
    }

    fn built(resolved: Value) -> Value {
        json!({"inputs": [], "after": [], "resolved_in": {}, "resolved": resolved})
    }

    fn operation(name: &str, mut value: Value) -> Value {
        value["native_options"] = json!({});
        value["source_settings"] = json!({});
        json!({"kind": name, "value": value})
    }

    fn moving(steps: Value) -> Value {
        operation(
            "move_faces",
            json!({"faces": selection(vec![pick("f1")]), "transformation": {"steps": steps}}),
        )
    }

    fn up(distance: f64) -> Value {
        json!({"kind": "translate", "value": {"direction": built(xyz(0.0, 0.0, 1.0)),
            "distance": lit(distance)}})
    }

    #[test]
    fn a_move_lists_its_motions_in_order() {
        let turn = json!({"kind": "rotate", "value": {"angle": lit(0.5),
            "axis": built(json!({"origin": xyz(1.0, 0.0, 0.0), "direction": xyz(0.0, 1.0, 0.0)}))}});
        let raw = moving(json!([up(3.0), turn]));
        let out = described_step(&raw).unwrap();
        assert_eq!(out["kind"], "move_faces");
        assert_eq!(out["faces"][0]["known"], "stored");
        assert_eq!(out["faces"][0]["id"], "f1");
        assert_eq!(
            out["motions"],
            json!([{"kind": "translate", "direction": [0.0, 0.0, 1.0],
                    "distance": {"value": 3.0, "unit": "mm"}},
                {"kind": "rotate", "axis": {"through": [1.0, 0.0, 0.0], "direction": [0.0, 1.0, 0.0]},
                    "angle": {"value": 0.5, "unit": "rad"}}])
        );
    }

    #[test]
    fn a_move_from_point_to_point_and_along_a_frame_becomes_shifts() {
        let points = json!({"kind": "point_to_point", "value": {
            "from": built(xyz(1.0, 0.0, 0.0)), "to": built(xyz(1.0, 4.0, 0.0))}});
        let frame = built(
            json!({"origin": xyz(0.0, 0.0, 0.0), "x_axis": xyz(1.0, 0.0, 0.0),
            "y_axis": xyz(0.0, 1.0, 0.0), "z_axis": xyz(0.0, 0.0, 1.0)}),
        );
        let parts = json!({"kind": "components", "value": {"frame": frame,
            "delta": [lit(1.0), lit(0.0), lit(-2.0)]}});
        let out = described_step(&moving(json!([points, parts]))).unwrap();
        let motions = out["motions"].as_array().unwrap();
        assert_eq!(motions.len(), 4);
        assert_eq!(motions[0]["direction"], json!([0.0, 1.0, 0.0]));
        assert_eq!(motions[0]["distance"]["value"], 4.0);
        assert_eq!(motions[3]["direction"], json!([0.0, 0.0, 1.0]));
        assert_eq!(motions[3]["distance"]["value"], -2.0);
    }

    #[test]
    fn a_move_that_is_not_shifts_and_turns_is_refused() {
        let scale = json!({"kind": "scale", "value": {}});
        let open = json!({"kind": "translate", "value": {"distance": lit(1.0),
            "direction": {"inputs": [], "after": [], "resolved_in": {}}}});
        let mut configured = up(1.0);
        configured["value"]["direction"]["resolved_in"] = json!({"other": xyz(1.0, 0.0, 0.0)});
        let far = json!({"kind": "translate", "value": {"direction": built(xyz(0.0, 0.0, 1.0))}});
        for (steps, reason) in [
            (json!([]), "not stated"),
            (json!([scale]), "shifts and turns"),
            (json!([open]), "not resolved"),
            (json!([configured]), "configurations"),
            (json!([far]), "how far it moves"),
        ] {
            let why = described_step(&moving(steps)).unwrap_err();
            assert!(why.contains(reason), "{why}");
        }
        let mut raw = moving(json!([up(1.0)]));
        raw["value"]["native_options"] = json!({"test:mode": 1});
        let why = described_step(&raw).unwrap_err();
        assert!(why.contains("test:mode"), "{why}");
    }

    #[test]
    fn a_setting_without_a_meaning_for_the_design_is_named() {
        let mut raw = moving(json!([up(1.0)]));
        raw["value"]["source_settings"] = json!({"test:color": 1});
        let out = described_step(&raw).unwrap();
        assert_eq!(out["source_options"], json!(["test:color"]));
    }

    #[test]
    fn an_offset_keeps_each_set_with_its_signed_distance() {
        let raw = operation(
            "offset",
            json!({"result": {"kind": "move"}, "sets": [
                {"faces": selection(vec![pick("f1")]), "distance": lit(1.5)},
                {"faces": selection(vec![pick("f2")]), "distance": lit(-0.5)}]}),
        );
        let out = described_step(&raw).unwrap();
        assert_eq!(out["kind"], "offset_faces");
        assert_eq!(out["sets"][0]["distance"]["value"], 1.5);
        assert_eq!(out["sets"][1]["distance"]["value"], -0.5);
        assert_eq!(out["sets"][1]["faces"][0]["id"], "f2");
        for (key, value, reason) in [
            ("result", json!({"kind": "copy"}), "new body"),
            ("join", json!({"kind": "round"}), "join"),
            ("sets", json!([]), "not stated"),
        ] {
            let mut raw = raw.clone();
            raw["value"][key] = value;
            let why = described_step(&raw).unwrap_err();
            assert!(why.contains(reason), "{why}");
        }
    }

    #[test]
    fn a_deletion_says_what_becomes_of_the_gap() {
        for (heal, gap) in [
            (Value::Null, json!({"kind": "not_stated"})),
            (json!({"kind": "open"}), json!({"kind": "left_open"})),
            (
                json!({"kind": "extend"}),
                json!({"kind": "neighbors_extended"}),
            ),
            (
                json!({"kind": "fill", "value": {}}),
                json!({"kind": "new_face", "tangent": null}),
            ),
            (
                json!({"kind": "fill", "value": {"tangent": {"kind": "literal", "value": true}}}),
                json!({"kind": "new_face", "tangent": true}),
            ),
        ] {
            let raw = operation(
                "delete_faces",
                json!({"faces": selection(vec![pick("f2")]), "heal": heal}),
            );
            assert_eq!(described_step(&raw).unwrap()["gap"], gap);
        }
        let raw = operation(
            "delete_faces",
            json!({"faces": selection(vec![pick("f2")]),
                "heal": {"kind": "native", "value": "test:heal"}}),
        );
        assert!(described_step(&raw).unwrap_err().contains("gap"));
    }

    #[test]
    fn a_replacement_names_both_sides() {
        let raw = operation(
            "replace_faces",
            json!({"faces": selection(vec![pick("f1")]),
                "replacement": selection(vec![pick("f2")])}),
        );
        let out = described_step(&raw).unwrap();
        assert_eq!(out["faces"][0]["id"], "f1");
        assert_eq!(out["replacement"][0]["id"], "f2");
        let mut raw = raw;
        raw["value"]["replacement"] = selection(vec![pick("gone")]);
        let why = described_step(&raw).unwrap_err();
        assert!(why.contains("in their place are not known"), "{why}");
    }

    #[test]
    fn a_face_that_is_not_stored_keeps_what_its_pick_says() {
        let native =
            |witness: Value| json!({"target": {"kind": "native", "value": {}}, "witness": witness});
        // The surface alone tells which face it is.
        let found = native(json!({"curves": [], "surface": top()}));
        let mut elsewhere = top();
        elsewhere["origin"] = xyz(0.0, 0.0, 9.0);
        let far = native(json!({"curves": [], "surface": elsewhere, "point": xyz(1.0, 1.0, 9.0)}));
        let raw = operation(
            "delete_faces",
            json!({"faces": selection(vec![found, far, pick("gone")])}),
        );
        let out = described_step(&raw).unwrap();
        assert_eq!(out["faces"][0]["known"], "stored");
        assert_eq!(out["faces"][0]["id"], "f1");
        assert_eq!(out["faces"][1]["known"], "described");
        assert_eq!(
            out["faces"][1]["face"],
            json!({"lies_on": {"kind": "plane", "origin": [0.0, 0.0, 9.0], "normal": [0.0, 0.0, 1.0]},
                "point": [1.0, 1.0, 9.0]})
        );
        assert_eq!(out["faces"][2]["known"], "no");
        assert_eq!(out["faces"][2]["id"], "gone");
    }

    #[test]
    fn a_step_is_refused_when_none_of_its_faces_is_known() {
        let raw = operation(
            "delete_faces",
            json!({"faces": selection(vec![pick("gone")])}),
        );
        assert!(described_step(&raw).unwrap_err().contains("not found"));
        let mut other = raw.clone();
        other["value"]["faces"]["at"] = json!({"kind": "current"});
        assert!(described_step(&other).unwrap_err().contains("no shape"));
        let mut unread = raw;
        unread["value"]["faces"]["picks"] = json!({"kind": "unread"});
        assert!(described_step(&unread).unwrap_err().contains("not listed"));
    }

    #[test]
    fn a_split_names_its_faces_and_its_tool() {
        let raw = json!({"kind": "split", "value": {"mode": {"kind": "by_tools",
            "targets": selection(vec![pick("f1")]),
            "tools": {"kind": "geometry", "tools": selection(vec![pick("f2")])}}}});
        let run = |tool: Value| {
            let row = json!({"tool": tool,
                "method": {"kind": "surface_intersection", "extend": true}});
            with_source(&plan(&raw), |source| split(source, STEP, &row, &raw))
        };
        let out = run(json!({"kind": "plane", "value": {"plane": "datum-1"}})).unwrap();
        assert_eq!(out["kind"], "split_faces");
        assert_eq!(out["faces"][0]["id"], "f1");
        assert_eq!(out["tool"], json!({"kind": "plane", "step": "datum-1"}));
        assert_eq!(out["tool_extended"], true);
        let out = run(json!({"kind": "faces", "value": {"kind": "unresolved"}})).unwrap();
        assert_eq!(out["tool"]["faces"][0]["id"], "f2");
        let path = |of: Value| json!({"kind": "path", "value": of});
        let out = run(path(json!({"kind": "sketch", "value": "sketch-1"}))).unwrap();
        assert_eq!(out["tool"], json!({"kind": "sketch", "sketch": "sketch-1"}));
        let curves = json!({"kind": "sketch_curves",
            "value": {"sketch": "sketch-1", "curves": ["c1"]}});
        assert_eq!(
            run(path(curves)).unwrap()["tool"],
            json!({"kind": "curves", "sketch": "sketch-1", "curves": ["c1"]})
        );
        assert!(run(path(json!({"kind": "native"})))
            .unwrap_err()
            .contains("curves"));
        assert!(run(json!({"kind": "unresolved"}))
            .unwrap_err()
            .contains("tool"));
        // Bodies the shape before the step can't name.
        assert!(run(json!({"kind": "body", "value": {}}))
            .unwrap_err()
            .contains("bodies"));
    }

    #[test]
    fn a_split_with_curves_of_two_sketches_is_refused() {
        let raw = json!({"kind": "split", "value": {"mode": {"kind": "by_tools",
            "targets": selection(vec![pick("f1")])}}});
        let row = json!({"method": {"extend": false}, "tool": {"kind": "path", "value":
            {"kind": "sketch_curves", "value": {"sketch": "s1", "curves": ["c1", "c2"]}}}});
        let plan = plan(&raw);
        let other = json!({"sketch": "s2"});
        let design = json!({});
        let values = BTreeMap::new();
        let unmoved = |_: &str, _: &str| true;
        let source = Source {
            space: super::super::Space::default(),
            design: &design,
            plan: &plan,
            unmoved: &unmoved,
            sketches: BTreeMap::new(),
            curves: BTreeMap::from([("c2", &other)]),
            values: &values,
        };
        let why = split(&source, STEP, &row, &raw).unwrap_err();
        assert!(why.contains("more than one sketch"), "{why}");
    }

    #[test]
    fn a_move_whose_stored_result_disagrees_is_refused() {
        let mut raw = moving(json!([up(3.0)]));
        let shifted = |z: f64| {
            json!([
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, z]
            ])
        };
        raw["value"]["transformation"]["resolved"] = shifted(3.0);
        assert_eq!(described_step(&raw).unwrap()["kind"], "move_faces");
        raw["value"]["transformation"]["resolved"] = shifted(-3.0);
        let why = described_step(&raw).unwrap_err();
        assert!(why.contains("disagree"), "{why}");
    }

    #[test]
    fn a_pick_finds_its_face_in_a_stored_shape_with_shared_lists() {
        let raw = operation(
            "delete_faces",
            json!({"faces": selection(vec![pick("f1")])}),
        );
        let mut plan = plan(&raw);
        let mut state = plan.input_topologies.remove(0);
        plan.parts.share(&mut state);
        assert!(state["face_geometry"].get("parts").is_some());
        plan.input_topologies.push(state);
        let out = with_source(&plan, |source| step(source, STEP, &raw)).unwrap();
        assert_eq!(out["faces"][0]["known"], "stored");
        assert_eq!(out["faces"][0]["id"], "f1");
    }
}
